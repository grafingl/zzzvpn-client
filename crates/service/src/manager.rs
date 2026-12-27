//! Управление подключением.
//!
//! Все изменения выполняет один поток по очереди. Новая команда прерывает текущую:
//! кнопка «Отключить» срабатывает и во время подключения.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use zonevpn_core::config::Mode;
use zonevpn_core::failure::Failure;
use zonevpn_core::geo::{self, Exit};
use zonevpn_core::http;
use zonevpn_core::ipc::{Phase, Request, Status};
use zonevpn_core::server::Server;

use crate::core_process::{self, Core};
use crate::leak_guard::LeakGuard;
use crate::settings::Settings;
use crate::timezone;

/// Страницы для проверки связи: крошечные, доступны во всём мире, у разных владельцев.
const PROBES: [&str; 3] = [
    "http://cp.cloudflare.com/generate_204",
    "http://www.gstatic.com/generate_204",
    "http://www.msftconnecttest.com/connecttest.txt",
];
const PROBE_TIMEOUT: Duration = Duration::from_secs(6);
const PROBE_PAUSE: Duration = Duration::from_millis(700);
const CHECK_TIMEOUT: Duration = Duration::from_secs(18);
/// Столько раз подряд сервер должен молча разорвать связь, чтобы считать это отказом.
const SILENT_REFUSALS: u32 = 4;

/// Первый запуск дольше остальных: Windows устанавливает драйвер туннеля.
const TUNNEL_TIMEOUT: Duration = Duration::from_secs(30);
const GEO_TIMEOUT: Duration = Duration::from_secs(10);

/// Паузы между повторами: последняя используется дальше без ограничения числа попыток.
const RETRY_PAUSES: [Duration; 5] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

const POLL: Duration = Duration::from_millis(100);
const WATCH_INTERVAL: Duration = Duration::from_secs(1);
const RESTORE_INTERVAL: Duration = Duration::from_secs(5);

const RECONNECTING: &str = "Связь прервалась, восстанавливаю подключение";
const LOCATING: &str = "Определяю страну и часовой пояс";
const LOCATION_UNKNOWN: &str = "Часовой пояс пока не определён, пробую ещё раз";
const TIMEZONE_NOT_SET: &str = "Не удалось сменить часовой пояс Windows";

pub type ClientId = u64;

enum Message {
    Connect {
        intent: u64,
        mode: Mode,
        server: Server,
    },
    Disconnect {
        intent: u64,
    },
    Located {
        intent: u64,
        exit: Option<Exit>,
    },
    /// Кто-то вошёл в Windows: возможно, пора вернуть его настройки.
    SessionChanged,
    Stop,
}

#[derive(Default)]
struct Shared {
    status: Mutex<Status>,
    /// Номер последней команды. По нему выполняющаяся работа узнаёт, что устарела.
    intent: AtomicU64,
    /// Окно, которое включило VPN: когда оно закроется, VPN выключится.
    owner: Mutex<Option<ClientId>>,
}

impl Shared {
    fn is_current(&self, intent: u64) -> bool {
        self.intent.load(Ordering::SeqCst) == intent
    }

    fn next_intent(&self) -> u64 {
        self.intent.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn update(&self, change: impl FnOnce(&mut Status)) {
        change(&mut lock(&self.status));
    }

    fn enter(&self, phase: Phase, message: Option<String>) {
        self.update(|status| *status = Status { phase, message, ..Default::default() });
    }
}

/// Доступ к управлению из других потоков службы.
#[derive(Clone)]
pub struct Handle {
    sender: Sender<Message>,
    shared: Arc<Shared>,
}

impl Handle {
    pub fn request(&self, client: ClientId, request: Request) -> Status {
        match request {
            Request::Status => {}
            Request::Connect { mode, server } => {
                *lock(&self.shared.owner) = Some(client);
                let intent = self.shared.next_intent();
                self.shared.enter(Phase::Connecting, None);
                self.send(Message::Connect { intent, mode, server });
            }
            Request::Disconnect => self.disconnect(),
        }
        Status { timezone: timezone::current(), ..lock(&self.shared.status).clone() }
    }

    pub fn client_gone(&self, client: ClientId) {
        if lock(&self.shared.owner).take_if(|owner| *owner == client).is_some() {
            self.disconnect();
        }
    }

    pub fn session_changed(&self) {
        self.send(Message::SessionChanged);
    }

    pub fn stop(&self) {
        self.shared.next_intent();
        self.send(Message::Stop);
    }

    fn disconnect(&self) {
        let intent = self.shared.next_intent();
        self.shared.enter(Phase::Disconnecting, None);
        self.send(Message::Disconnect { intent });
    }

    fn send(&self, message: Message) {
        // Получатель исчезает, только когда служба уже останавливается.
        _ = self.sender.send(message);
    }
}

enum Interrupted {
    /// Пришла новая команда, она и решит, что делать дальше.
    Cancelled,
    Failed(Failure),
}

impl From<Failure> for Interrupted {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

struct Target {
    intent: u64,
    mode: Mode,
    server: Server,
}

struct Manager {
    shared: Arc<Shared>,
    sender: Sender<Message>,
    settings: Settings,
    guard: Option<LeakGuard>,
    core: Option<(Core, Mode)>,
    /// Подключение, которое нужно поддерживать.
    target: Option<Target>,
}

/// Запускает поток управления. Он завершается после команды `stop`, вернув все настройки.
pub fn start(settings: Settings) -> (Handle, thread::JoinHandle<()>) {
    let (sender, receiver) = channel();
    let shared = Arc::<Shared>::default();
    let handle = Handle { sender: sender.clone(), shared: Arc::clone(&shared) };
    let manager = Manager { shared, sender, settings, guard: None, core: None, target: None };
    (handle, thread::spawn(move || manager.run(&receiver)))
}

impl Manager {
    fn run(mut self, receiver: &Receiver<Message>) {
        // Журнал мог остаться после сбоя или внезапной перезагрузки.
        self.settings.restore();
        loop {
            match receiver.recv_timeout(self.idle_time()) {
                Ok(Message::Connect { intent, mode, server }) => self.connect(Target { intent, mode, server }),
                Ok(Message::Disconnect { intent }) => {
                    self.tear_down();
                    if self.shared.is_current(intent) {
                        self.shared.enter(Phase::Disconnected, None);
                    }
                }
                Ok(Message::Located { intent, exit }) => self.located(intent, exit),
                Ok(Message::SessionChanged) => self.restore_leftovers(),
                Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    self.restore_leftovers();
                    self.revive_core();
                }
            }
        }
        self.tear_down();
    }

    fn idle_time(&self) -> Duration {
        match self.target {
            Some(_) => WATCH_INTERVAL,
            None if self.settings.needs_restore() => RESTORE_INTERVAL,
            None => Duration::MAX,
        }
    }

    fn restore_leftovers(&mut self) {
        if self.target.is_none() && self.settings.needs_restore() {
            self.settings.restore();
        }
    }

    fn connect(&mut self, target: Target) {
        let intent = target.intent;
        let result = self.establish(&target);
        self.target = Some(target);
        match result {
            Ok(()) | Err(Interrupted::Cancelled) => {}
            Err(Interrupted::Failed(failure)) => {
                self.tear_down();
                if self.shared.is_current(intent) {
                    self.shared.enter(Phase::Failed, Some(failure.to_string()));
                }
            }
        }
    }

    /// Поднимает ядро заново, если оно завершилось само.
    fn revive_core(&mut self) {
        let crashed = self.core.as_mut().is_none_or(|(core, _)| !core.is_running());
        let Some(target) = self.target.take_if(|_| crashed) else {
            return;
        };
        for attempt in 0.. {
            if !self.shared.is_current(target.intent) {
                break;
            }
            self.shared.enter(Phase::Connecting, Some(RECONNECTING.into()));
            match self.establish(&target) {
                Ok(()) | Err(Interrupted::Cancelled) => break,
                Err(Interrupted::Failed(_)) => self.stop_core(),
            }
            self.pause(target.intent, retry_pause(attempt));
        }
        self.target = Some(target);
    }

    fn establish(&mut self, target: &Target) -> Result<(), Interrupted> {
        let shared = Arc::clone(&self.shared);
        let cancelled = || !shared.is_current(target.intent);
        let proceed = || if cancelled() { Err(Interrupted::Cancelled) } else { Ok(()) };
        proceed()?;

        let reusable = self.core.as_mut().is_some_and(|(core, mode)| *mode == target.mode && core.is_running());
        if !reusable {
            self.start_core(target, &cancelled)?;
            proceed()?;
        } else if let Some((core, _)) = &mut self.core {
            core.switch(&target.server, target.mode)?;
        }
        let Some((core, _)) = &mut self.core else {
            return Err(Failure::CoreNotStarted.into());
        };
        if let (Mode::Tun, Some(guard)) = (target.mode, &mut self.guard) {
            open_tunnel(guard, core, &cancelled)?;
            proceed()?;
        }
        check_connection(core, &cancelled)?;
        let port = core.proxy_port();
        if target.mode == Mode::Proxy {
            self.settings.set_proxy(port).map_err(|_| Failure::SystemProxy)?;
            self.guard = None;
        }
        proceed()?;

        self.shared.update(|status| {
            *status = Status {
                phase: Phase::Connected,
                message: Some(LOCATING.into()),
                proxy_port: Some(port),
                ..Default::default()
            };
        });
        self.locate(target.intent, port);
        Ok(())
    }

    fn start_core(&mut self, target: &Target, cancelled: &dyn Fn() -> bool) -> Result<(), Failure> {
        if target.mode == Mode::Tun {
            self.settings.restore_proxies();
        }
        self.stop_core();
        if target.mode == Mode::Tun && self.guard.is_none() {
            let core = core_process::executable().map_err(|_| Failure::DamagedInstallation)?;
            self.guard = Some(LeakGuard::engage(&core).map_err(|_| Failure::LeakProtection)?);
        }
        let core = Core::start(&target.server, target.mode)?;
        let (core, _) = self.core.insert((core, target.mode));
        core.wait_ready(cancelled)
    }

    fn stop_core(&mut self) {
        if let Some((core, _)) = self.core.take() {
            core.stop();
        }
    }

    /// Выключает VPN и возвращает Windows в исходное состояние.
    fn tear_down(&mut self) {
        self.target = None;
        // Сначала прокси: программы перестанут обращаться к порту, который сейчас закроется.
        self.settings.restore_proxies();
        self.stop_core();
        self.guard = None;
        if self.settings.needs_restore() {
            self.settings.restore();
        }
    }

    /// Узнаёт страну в отдельном потоке: подключение уже работает и ждать его не нужно.
    fn locate(&self, intent: u64, port: u16) {
        let shared = Arc::clone(&self.shared);
        let sender = self.sender.clone();
        thread::spawn(move || {
            let agent = http::agent(Some(port), GEO_TIMEOUT, geo::USER_AGENT);
            for attempt in 0.. {
                let exit = geo::locate(|url| http::get(&agent, url, "").map(|page| page.body));
                let done = exit.is_some();
                if !shared.is_current(intent) || sender.send(Message::Located { intent, exit }).is_err() || done {
                    return;
                }
                thread::sleep(retry_pause(attempt));
                if !shared.is_current(intent) {
                    return;
                }
            }
        });
    }

    fn located(&mut self, intent: u64, exit: Option<Exit>) {
        if !self.shared.is_current(intent) || self.target.is_none() {
            return;
        }
        let message = match &exit {
            None => Some(LOCATION_UNKNOWN),
            Some(exit) if self.settings.set_timezone(&exit.timezone).is_err() => Some(TIMEZONE_NOT_SET),
            Some(_) => None,
        };
        self.shared.update(|status| {
            if status.phase == Phase::Connected {
                status.message = message.map(str::to_owned);
                status.exit = exit;
            }
        });
    }

    fn pause(&self, intent: u64, duration: Duration) {
        let end = Instant::now() + duration;
        while self.shared.is_current(intent) && Instant::now() < end {
            thread::sleep(POLL);
        }
    }
}

/// Ждёт, пока ядро создаст туннель, и открывает путь через него.
fn open_tunnel(guard: &mut LeakGuard, core: &mut Core, cancelled: &dyn Fn() -> bool) -> Result<(), Failure> {
    let deadline = Instant::now() + TUNNEL_TIMEOUT;
    while !cancelled() {
        if core.tunnel_ready() {
            return guard.open_tunnel().map_err(|_| Failure::LeakProtection);
        }
        let failed = core.problem() == Some(Failure::CoreNotStarted) || !core.is_running();
        if failed || Instant::now() > deadline {
            return Err(Failure::CoreNotStarted);
        }
        thread::sleep(POLL);
    }
    Ok(())
}

/// Проверяет, что через сервер действительно открываются сайты.
fn check_connection(core: &Core, cancelled: &dyn Fn() -> bool) -> Result<(), Interrupted> {
    let agent = http::plain_agent(Some(core.proxy_port()), PROBE_TIMEOUT);
    let deadline = Instant::now() + CHECK_TIMEOUT;
    let mut refusals = 0;
    for page in PROBES.iter().cycle() {
        let (sender, answer) = channel();
        let agent = agent.clone();
        thread::spawn(move || sender.send(agent.get(*page).call().map(drop)));
        let result = loop {
            if cancelled() {
                return Err(Interrupted::Cancelled);
            }
            match answer.recv_timeout(POLL) {
                Ok(result) => break result,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(Failure::CoreNotStarted.into()),
            }
        };
        let Err(error) = result else {
            return Ok(());
        };
        let problem = core.problem();
        if let Some(problem) = problem.filter(|problem| problem.is_final()) {
            return Err(problem.into());
        }
        // Ядро сразу ответило отказом и не назвало причину: сервер сам закрыл соединение.
        if problem.is_none() && matches!(error, ureq::Error::StatusCode(_)) {
            refusals += 1;
        }
        if refusals >= SILENT_REFUSALS {
            return Err(Failure::Rejected.into());
        }
        if Instant::now() > deadline {
            return Err(problem.unwrap_or(Failure::Unreachable).into());
        }
        thread::sleep(PROBE_PAUSE);
    }
    Err(Failure::Unreachable.into())
}

fn retry_pause(attempt: usize) -> Duration {
    RETRY_PAUSES[attempt.min(RETRY_PAUSES.len() - 1)]
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
