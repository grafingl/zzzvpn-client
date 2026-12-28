//! Управление подключением.
//!
//! Все изменения выполняет один поток по очереди. Новая команда прерывает текущую:
//! кнопка «Отключить» срабатывает и во время подключения.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use zzzvpn_core::config::Mode;
use zzzvpn_core::failure::Failure;
use zzzvpn_core::geo::{self, Exit};
use zzzvpn_core::http;
use zzzvpn_core::ipc::{ClockProof, ClockReport, ClockState, Phase, Protection, Request, Status, Traffic};
use zzzvpn_core::server::Route;

use crate::bootstrap::Endpoint;
use crate::core_process::{self, Core};
use crate::leak_guard::{self, LeakGuard};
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
const HOME_KEPT: &str = "Не удалось безопасно заменить часы панели. Домашний пояс Windows сохранён.";
const RESTORING: &str = "Возвращаю домашний пояс и автоматическое определение Windows";

pub type ClientId = u64;

enum Message {
    Exited(u64),
    Sleep(bool),
    Policy {
        enabled: bool,
        reply: Sender<bool>,
        deadline: Instant,
    },
    Connect {
        bypass_lan: bool,
        intent: u64,
        mode: Mode,
        route: Route,
    },
    Disconnect {
        intent: u64,
    },
    Located {
        intent: u64,
        generation: u64,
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
    proof: Mutex<Option<(u64, ClockProof, Instant)>>,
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
        self.update(|status| {
            let protection =
                if status.protection == Protection::Guarded { Protection::Unknown } else { status.protection };
            let clock = status.clock.clone();
            *status = Status { phase, message, protection, clock, ..Default::default() };
        });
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
            Request::Clock { generation, proof } => {
                if *lock(&self.shared.owner) == Some(client)
                    && generation != 0
                    && lock(&self.shared.status).clock.generation == generation
                {
                    *lock(&self.shared.proof) = Some((generation, proof, Instant::now()));
                }
            }
            Request::SetProtection { enabled } => {
                let (tx, rx) = channel();
                self.send(Message::Policy { enabled, reply: tx, deadline: Instant::now() + Duration::from_secs(8) });
                if rx.recv_timeout(Duration::from_secs(25)) != Ok(true) {
                    return Status {
                        phase: Phase::Failed,
                        message: Some("Не удалось применить правила защиты. Откройте диагностику.".into()),
                        ..Default::default()
                    };
                }
            }
            Request::Connect { mode, server, bypass_lan } => {
                return self.request(client, Request::ConnectRoute { mode, route: Route::single(server), bypass_lan });
            }
            Request::ConnectRoute { mode, route, bypass_lan } => {
                if zzzvpn_core::installed::removing() {
                    return Status { phase: Phase::Disconnecting, ..Default::default() };
                }
                *lock(&self.shared.owner) = Some(client);
                let intent = self.shared.next_intent();
                self.shared.enter(Phase::Connecting, None);
                self.send(Message::Connect { intent, mode, route, bypass_lan });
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

    pub fn sleeping(&self, sleep: bool) {
        self.send(Message::Sleep(sleep));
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
    bypass_lan: bool,
    intent: u64,
    mode: Mode,
    route: Route,
}

struct Manager {
    shared: Arc<Shared>,
    sender: Sender<Message>,
    settings: Settings,
    guard: Option<LeakGuard>,
    policy: Option<bool>,
    awake: bool,
    sequence: u64,
    location_epoch: u64,
    home: Option<zzzvpn_core::journal::SavedTimezone>,
    clock_deadline: Option<Instant>,
    routes: Option<crate::routes::Snapshot>,
    next_retry: Instant,
    failures: usize,
    next_probe: Instant,
    probe: Option<thread::JoinHandle<bool>>,
    gate: Option<LeakGuard>,
    core: Option<(Core, Mode)>,
    /// Подключение, которое нужно поддерживать.
    target: Option<Target>,
    sample: Option<thread::JoinHandle<Option<Traffic>>>,
    baseline: Option<Traffic>,
}

/// Запускает поток управления. Он завершается после команды `stop`, вернув все настройки.
pub fn start(settings: Settings) -> (Handle, thread::JoinHandle<()>) {
    let (sender, receiver) = channel();
    let shared = Arc::<Shared>::default();
    let handle = Handle { sender: sender.clone(), shared: Arc::clone(&shared) };
    let manager = Manager {
        shared,
        sender,
        settings,
        policy: None,
        awake: true,
        sequence: 0,
        location_epoch: 0,
        home: None,
        clock_deadline: None,
        routes: None,
        next_retry: Instant::now(),
        failures: 0,
        next_probe: Instant::now(),
        probe: None,
        gate: None,
        guard: None,
        core: None,
        target: None,
        sample: None,
        baseline: None,
    };
    (handle, thread::spawn(move || manager.run(&receiver)))
}

impl Manager {
    fn run(mut self, receiver: &Receiver<Message>) {
        // Журнал мог остаться после сбоя или внезапной перезагрузки.
        self.refresh_protection();
        self.settings.restore();
        loop {
            match receiver.recv_timeout(self.idle_time()) {
                Ok(Message::Sleep(sleep)) => {
                    if sleep {
                        self.keep_home();
                    }
                    if sleep && self.guard.as_ref().is_some_and(LeakGuard::strict) {
                        self.invalidate();
                    }
                    self.awake = !sleep;
                    if !sleep {
                        self.refresh_protection();
                        self.revive_core();
                        if let (Some(t), Some((core, _))) = (&self.target, &self.core) {
                            self.locate(t.intent, core.proxy_port());
                        }
                    }
                }
                Ok(Message::Exited(generation)) => {
                    if generation == self.sequence && self.target.is_some() {
                        self.invalidate();
                        self.revive_core();
                    }
                }
                Ok(Message::Connect { intent, mode, route, bypass_lan }) => {
                    if !self.shared.is_current(intent) {
                        continue;
                    }
                    self.connect(Target { intent, mode, route, bypass_lan })
                }
                Ok(Message::Policy { enabled, reply, deadline }) => {
                    if Instant::now() > deadline
                        || matches!(lock(&self.shared.status).phase, Phase::Connecting | Phase::Disconnecting)
                    {
                        let _ = reply.send(false);
                    } else {
                        self.change_policy(enabled, reply);
                    }
                }
                Ok(Message::Disconnect { intent }) => {
                    if !self.shared.is_current(intent) {
                        continue;
                    }
                    self.tear_down();
                    if self.shared.is_current(intent) {
                        self.shared.enter(Phase::Disconnected, None);
                    }
                }
                Ok(Message::Located { intent, generation, exit }) => {
                    if generation == self.location_epoch {
                        self.located(intent, exit);
                    }
                }
                Ok(Message::SessionChanged) => {
                    self.keep_home();
                    self.restore_leftovers();
                }
                Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    self.restore_leftovers();
                    self.check_clock();
                    self.check_path();
                    self.revive_core();
                    self.refresh_protection();
                    self.poll_counters();
                }
            }
        }
        self.tear_down();
    }

    fn refresh_protection(&mut self) {
        let actual = leak_guard::read_policy();
        self.policy = actual.as_ref().ok().copied();
        let allows = self.guard.as_ref().is_some_and(LeakGuard::strict) && self.gate.is_none();
        self.shared.update(|s| {
            s.protection = if allows && s.phase != Phase::Connected {
                Protection::Unknown
            } else {
                leak_guard::confirmed(actual, allows && s.phase == Phase::Connected)
            };
        });
    }

    fn change_policy(&mut self, on: bool, reply: Sender<bool>) {
        if self.policy == Some(on) {
            self.refresh_protection();
            let _ = reply.send(self.policy == Some(on));
            return;
        }
        let current = self.target.take();
        // Install persistent denies before revoking old ordinary TUN exceptions.
        // On disable, close session grants before deleting the private sublayer.
        if on && leak_guard::set_policy(true).is_err() {
            self.target = current;
            self.refresh_protection();
            let _ = reply.send(false);
            return;
        }
        if current.is_some() {
            self.shared.enter(Phase::Connecting, Some("Перенастройка защиты".into()));
        }
        self.tear_down();
        let result = on || leak_guard::set_policy(false).is_ok();
        self.refresh_protection();
        let success = result && self.policy == Some(on);
        let _ = reply.send(success);
        if let Some(target) = current
            && self.shared.is_current(target.intent)
        {
            self.connect(target);
        }
    }

    fn poll_counters(&mut self) {
        let Some((core, _)) = self.core.as_ref() else { return };
        if self.sample.as_ref().is_some_and(|job| !job.is_finished()) {
            return;
        }
        let current = self.sample.take().and_then(|job| job.join().ok().flatten());
        let delta = current.map(|n| {
            let start = self.baseline.get_or_insert(n);
            Traffic {
                download_total: n.download_total.saturating_sub(start.download_total),
                upload_total: n.upload_total.saturating_sub(start.upload_total),
                sample_ms: n.sample_ms.saturating_sub(start.sample_ms),
            }
        });
        self.shared.update(|s| {
            if s.phase == Phase::Connected {
                s.traffic = delta;
            }
        });
        self.sample = Some(core.counters());
    }

    fn idle_time(&self) -> Duration {
        match self.target {
            Some(_) => WATCH_INTERVAL,
            None if self.settings.needs_restore() => RESTORE_INTERVAL,
            None => Duration::from_secs(5),
        }
    }

    fn restore_leftovers(&mut self) {
        if self.target.is_none() && self.settings.needs_restore() {
            self.settings.restore();
        }
    }

    fn connect(&mut self, target: Target) {
        let intent = target.intent;
        self.failures = 0;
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

    /// Revoke dynamic permits first. A failed or delayed retry never lifts the
    /// persistent deny layer. Keep the manager responsive during retry backoff.
    fn invalidate(&mut self) {
        if !self.target.as_ref().is_some_and(|t| self.shared.is_current(t.intent)) {
            return;
        }
        if self.guard.as_ref().is_some_and(LeakGuard::strict) {
            self.guard = None;
        }
        self.keep_home();
        self.shared.enter(Phase::Connecting, Some(RECONNECTING.into()));
        self.stop_core();
        self.refresh_protection();
        self.next_retry = Instant::now();
        self.failures = 0;
    }
    fn check_path(&mut self) {
        if !self.awake || !self.guard.as_ref().is_some_and(LeakGuard::strict) {
            return;
        }
        let routes = crate::routes::snapshot().ok();
        if self.routes != routes || !self.guard.as_ref().is_some_and(LeakGuard::interface_current) {
            self.invalidate();
            return;
        }
        if self.probe.as_ref().is_some_and(|h| h.is_finished()) && !self.probe.take().unwrap().join().unwrap_or(false) {
            self.invalidate();
            return;
        }
        if self.probe.is_none()
            && Instant::now() >= self.next_probe
            && let Some((core, _)) = &self.core
        {
            let port = core.proxy_port();
            self.next_probe = Instant::now() + Duration::from_secs(20);
            self.probe = Some(thread::spawn(move || {
                let client = http::plain_agent(Some(port), Duration::from_secs(3));
                PROBES.iter().any(|url| client.get(*url).call().is_ok())
            }));
        }
    }

    fn revive_core(&mut self) {
        if !self.awake || Instant::now() < self.next_retry {
            return;
        }
        if self.core.as_mut().is_some_and(|(core, _)| core.is_running()) {
            return;
        }
        let Some(target) = self.target.take() else { return };
        if !self.shared.is_current(target.intent) {
            return;
        }
        if self.guard.as_ref().is_some_and(LeakGuard::strict) {
            self.guard = None;
        }
        self.shared.enter(Phase::Connecting, Some(RECONNECTING.into()));
        match self.establish(&target) {
            Ok(()) => self.failures = 0,
            Err(Interrupted::Cancelled) => {}
            Err(Interrupted::Failed(_)) => {
                self.stop_core();
                self.shared.enter(Phase::Connecting, Some(RECONNECTING.into()));
                self.next_retry = Instant::now() + retry_pause(self.failures);
                self.failures = self.failures.saturating_add(1);
            }
        }
        self.target = Some(target);
    }

    fn establish(&mut self, target: &Target) -> Result<(), Interrupted> {
        self.keep_home();
        if self.home.is_none() {
            self.home = self.settings.home_zone().ok();
        }
        let shared = Arc::clone(&self.shared);
        let cancelled = || !shared.is_current(target.intent);
        let proceed = || if cancelled() { Err(Interrupted::Cancelled) } else { Ok(()) };
        proceed()?;

        self.refresh_protection();
        let strict = self.policy.ok_or(Failure::LeakProtection)?;
        self.sample = None;
        self.baseline = None;
        let stage = |text: &str| {
            shared.update(|s| {
                if !cancelled() && s.phase == Phase::Connecting {
                    s.message = Some(text.into());
                }
            })
        };
        stage("Запуск ядра");
        let reusable = !strict
            && self.guard.as_ref().is_none_or(|g| !g.strict() && g.bypass() == target.bypass_lan)
            && self.core.as_mut().is_some_and(|(core, mode)| *mode == target.mode && core.is_running());
        if !reusable {
            self.start_core(target, strict, &cancelled)?;
            proceed()?;
        } else if let Some((core, _)) = &mut self.core {
            core.switch(&target.route, target.mode, target.bypass_lan)?;
        }
        let Some((core, _)) = &mut self.core else {
            return Err(Failure::CoreNotStarted.into());
        };
        if let (Mode::Tun, Some(guard)) = (target.mode, &mut self.guard) {
            stage("Настройка туннеля");
            open_tunnel(guard, core, &cancelled)?;
            proceed()?;
        }
        stage(if target.route.is_double() {
            "Проверка всего маршрута"
        } else {
            "Проверка связи с сервером"
        });
        let latency = check_connection(core, &cancelled)?;
        let port = core.proxy_port();
        if target.mode == Mode::Proxy {
            self.settings.set_proxy(port, target.bypass_lan).map_err(|_| Failure::SystemProxy)?;
            if !strict {
                self.guard = None;
            }
        }
        proceed()?;
        if !core.is_running() {
            return Err(Failure::CoreNotStarted.into());
        }
        if strict {
            self.routes = Some(crate::routes::snapshot().map_err(|_| Failure::LeakProtection)?);
            self.next_probe = Instant::now() + Duration::from_secs(20);
            if leak_guard::read_policy().ok() != Some(true) {
                return Err(Failure::LeakProtection.into());
            }
            let guard = self.guard.as_ref().ok_or(Failure::LeakProtection)?;
            guard.authorize().map_err(|_| Failure::LeakProtection)?;
            self.gate = None;
        }
        proceed()?;

        self.shared.update(|status| {
            if cancelled() {
                return;
            }
            *status = Status {
                phase: Phase::Connected,
                clock: ClockReport {
                    home: self.home.clone(),
                    state: if self.settings.zone_pending() { ClockState::Restoring } else { ClockState::Idle },
                    ..Default::default()
                },
                active_mode: Some(target.mode),
                active_double: target.route.is_double(),
                active_lan: Some(target.bypass_lan),
                protection: if strict { Protection::Guarded } else { Protection::Off },
                message: Some(LOCATING.into()),
                proxy_port: Some(port),
                latency_ms: Some(latency),
                ..Default::default()
            };
        });
        self.poll_counters();
        self.locate(target.intent, port);
        Ok(())
    }

    fn start_core(&mut self, target: &Target, strict: bool, cancelled: &dyn Fn() -> bool) -> Result<(), Failure> {
        if self.guard.as_ref().is_some_and(LeakGuard::strict) {
            self.guard = None;
        }
        if target.mode == Mode::Tun {
            self.settings.restore_proxies();
        }
        self.stop_core();
        let exe = core_process::executable().map_err(|_| Failure::DamagedInstallation)?;
        let endpoint = if strict {
            self.guard = None;
            let resolved = Endpoint::resolve(target.route.first())?;
            if cancelled() {
                return Ok(());
            }
            self.guard = Some(
                LeakGuard::endpoint(&exe, &resolved.ips, &resolved.ports, target.bypass_lan)
                    .map_err(|_| Failure::LeakProtection)?,
            );
            Some(resolved)
        } else {
            if target.mode == Mode::Tun && self.guard.as_ref().is_none_or(|g| g.bypass() != target.bypass_lan) {
                // Новый сеанс защиты ставится до закрытия старого.
                self.guard = Some(LeakGuard::engage(&exe, target.bypass_lan).map_err(|_| Failure::LeakProtection)?);
            }
            None
        };
        let (core, gate) = Core::start(&target.route, target.mode, target.bypass_lan, endpoint.as_ref())?;
        self.gate = gate;
        let generation = self.sequence;
        let notifications = self.sender.clone();
        core.on_exit(move || {
            let _ = notifications.send(Message::Exited(generation));
        });
        let (core, _) = self.core.insert((core, target.mode));
        core.wait_ready(cancelled)
    }

    fn stop_core(&mut self) {
        self.sequence = self.sequence.wrapping_add(1);
        self.probe = None;
        self.routes = None;
        self.sample = None;
        self.baseline = None;
        if let Some((core, _)) = self.core.take() {
            core.stop();
        }
        self.gate = None;
        if self.guard.as_ref().is_some_and(LeakGuard::strict) {
            self.guard = None;
        }
    }

    /// Выключает VPN и возвращает Windows в исходное состояние.
    fn tear_down(&mut self) {
        self.target = None;
        self.keep_home();
        if !self.settings.zone_pending() {
            self.home = None;
            self.shared.update(|s| s.clock = ClockReport::default());
        }
        if self.guard.as_ref().is_some_and(LeakGuard::strict) {
            self.guard = None;
        }
        // Сначала прокси: программы перестанут обращаться к порту, который сейчас закроется.
        self.settings.restore_proxies();
        self.stop_core();
        self.guard = None;
        self.refresh_protection();
        if self.settings.needs_restore() {
            self.settings.restore();
        }
    }

    /// Узнаёт страну в отдельном потоке: подключение уже работает и ждать его не нужно.
    fn locate(&mut self, intent: u64, port: u16) {
        self.location_epoch = self.location_epoch.wrapping_add(1).max(1);
        let generation = self.location_epoch;
        let shared = Arc::clone(&self.shared);
        let sender = self.sender.clone();
        thread::spawn(move || {
            let agent = http::agent(Some(port), GEO_TIMEOUT, geo::USER_AGENT);
            for attempt in 0.. {
                let exit = geo::locate(|url| http::get(&agent, url, "").map(|page| page.body));
                let done = exit.is_some();
                if !shared.is_current(intent)
                    || sender.send(Message::Located { intent, generation, exit }).is_err()
                    || done
                {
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
        if !self.awake || !self.shared.is_current(intent) || self.target.as_ref().is_none_or(|t| t.intent != intent) {
            return;
        }
        let (mode, message) = match (&exit, self.home.as_ref()) {
            (None, _) => (ClockState::Idle, Some(LOCATION_UNKNOWN)),
            _ if self.settings.zone_pending() => (ClockState::Restoring, Some(RESTORING)),
            (Some(location), Some(home)) if location.timezone == home.key => (ClockState::Same, None),
            (Some(_), Some(_)) => {
                self.clock_deadline = Some(Instant::now() + Duration::from_secs(5));
                (ClockState::Waiting, Some("Подготовка домашних часов"))
            }
            _ => (ClockState::Preserved, Some(HOME_KEPT)),
        };
        *lock(&self.shared.proof) = None;
        self.shared.update(|s| {
            if s.phase == Phase::Connected && self.shared.is_current(intent) {
                s.clock = ClockReport { generation: self.location_epoch, state: mode, home: self.home.clone() };
                s.exit = exit;
                s.message = message.map(str::to_owned);
            }
        });
    }

    /// The provider cannot request a zone change. Wait for the client that
    /// owns this route to report a functioning home clock for this generation.
    fn check_clock(&mut self) {
        let snapshot = lock(&self.shared.status).clone();
        if snapshot.clock.state == ClockState::Restoring {
            self.keep_home();
            return;
        }
        let Some(target) = &self.target else { return };
        if !self.shared.is_current(target.intent)
            || snapshot.phase != Phase::Connected
            || !snapshot.clock.state.needs_display()
        {
            return;
        }
        let now = Instant::now();
        let decision = clock_decision(
            snapshot.clock.state,
            snapshot.clock.generation,
            *lock(&self.shared.proof),
            self.clock_deadline,
            now,
        );
        if decision == ClockState::Waiting {
            return;
        }
        if decision == ClockState::Preserved || !self.awake {
            self.keep_home();
            return;
        }
        let (Some(exit), Some(home)) = (snapshot.exit, self.home.as_ref()) else {
            self.keep_home();
            return;
        };
        if snapshot.clock.state == ClockState::Waiting {
            // The system zone is machine-wide. A single desktop cannot vouch for
            // another logged-in user's taskbar, even across a fast user switch.
            if !crate::session::UserSession::all().is_ok_and(|users| users.len() == 1 && users[0].is_active) {
                self.keep_home();
                return;
            }
            if self.settings.set_timezone(&exit.timezone, home).is_err() || !self.shared.is_current(target.intent) {
                self.keep_home();
                return;
            }
        } else if timezone::current().name != exit.timezone {
            self.keep_home();
            return;
        }
        self.shared.update(|s| {
            if s.clock.generation == snapshot.clock.generation && s.phase == Phase::Connected {
                s.clock.state = decision;
                s.message = None;
            }
        });
    }

    fn keep_home(&mut self) {
        self.clock_deadline = None;
        *lock(&self.shared.proof) = None;
        self.location_epoch = self.location_epoch.wrapping_add(1).max(1);
        self.settings.restore_timezone();
        let pending = self.settings.zone_pending();
        self.shared.update(|s| {
            if pending {
                s.clock.state = ClockState::Restoring;
                s.message = Some(RESTORING.into());
            } else if s.clock.state.needs_display() {
                s.clock.state = ClockState::Preserved;
                if s.phase == Phase::Connected {
                    s.message = Some(HOME_KEPT.into());
                }
            }
        });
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
fn check_connection(core: &Core, cancelled: &dyn Fn() -> bool) -> Result<u32, Interrupted> {
    let agent = http::plain_agent(Some(core.proxy_port()), PROBE_TIMEOUT);
    let deadline = Instant::now() + CHECK_TIMEOUT;
    let mut refusals = 0;
    for page in PROBES.iter().cycle() {
        let start = Instant::now();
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
            return Ok(start.elapsed().as_millis() as u32);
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

#[test]
fn ipc_preserves_hops_and_cancels_stale_intents() {
    let (sender, inbox) = channel();
    let service = Handle { sender, shared: Arc::<Shared>::default() };
    let a = zzzvpn_core::link::parse("trojan://synthetic@a.invalid:443#Москва").unwrap();
    let b = zzzvpn_core::link::parse("trojan://synthetic@b.invalid:443#Москва").unwrap();
    let mut previous = 0;
    for (mode, first, last, lan) in [(Mode::Proxy, &a, &b, false), (Mode::Tun, &b, &a, true)] {
        let route = Route::double(first.clone(), last.clone()).unwrap();
        let request = Request::ConnectRoute { mode, route, bypass_lan: lan };
        let request: Request = serde_json::from_slice(&serde_json::to_vec(&request).unwrap()).unwrap();
        assert_eq!(service.request(4, request).phase, Phase::Connecting);
        let Message::Connect { intent, mode: actual, route, bypass_lan } = inbox.try_recv().unwrap() else {
            panic!("no command")
        };
        assert_eq!((actual, bypass_lan), (mode, lan));
        assert!(route.via() == Some(first) && route.exit() == last);
        assert!(service.shared.is_current(intent));
        assert!(!service.shared.is_current(previous));
        previous = intent;
    }
    service.client_gone(5);
    assert!(inbox.try_recv().is_err());
    service.client_gone(4);
    assert!(matches!(inbox.try_recv(), Ok(Message::Disconnect { .. })));
    assert!(!service.shared.is_current(previous));
    assert_eq!(
        service.request(6, Request::Connect { mode: Mode::Proxy, server: a, bypass_lan: false }).phase,
        Phase::Connecting
    );
    assert!(matches!(inbox.try_recv(), Ok(Message::Connect {route, ..}) if !route.is_double()));
    service.request(6, Request::Disconnect);
    assert!(matches!(inbox.try_recv(), Ok(Message::Disconnect { .. })));
}

fn clock_decision(
    state: ClockState,
    generation: u64,
    proof: Option<(u64, ClockProof, Instant)>,
    deadline: Option<Instant>,
    now: Instant,
) -> ClockState {
    let fresh =
        proof.filter(|(e, _, at)| *e == generation && now.saturating_duration_since(*at) < Duration::from_secs(3));
    match fresh.map(|(_, p, _)| p) {
        Some(ClockProof::Covered) => ClockState::Covered,
        Some(ClockProof::AlreadyHidden) => ClockState::AlreadyHidden,
        None if state == ClockState::Waiting && deadline.is_some_and(|d| now < d) => ClockState::Waiting,
        _ => ClockState::Preserved,
    }
}
#[test]
fn no_zone_change_without_fresh_coverage() {
    let now = Instant::now();
    let deadline = Some(now + Duration::from_secs(4));
    let check = |p| clock_decision(ClockState::Waiting, 8, p, deadline, now);
    assert_eq!(check(None), ClockState::Waiting);
    assert_eq!(check(Some((7, ClockProof::Covered, now))), ClockState::Waiting);
    assert_eq!(check(Some((8, ClockProof::Unsupported, now))), ClockState::Preserved);
    assert_eq!(check(Some((8, ClockProof::Covered, now))), ClockState::Covered);
    assert_eq!(check(Some((8, ClockProof::AlreadyHidden, now))), ClockState::AlreadyHidden);
    assert_eq!(
        clock_decision(
            ClockState::Covered,
            8,
            Some((8, ClockProof::Covered, now)),
            deadline,
            now + Duration::from_secs(4)
        ),
        ClockState::Preserved
    );
    assert_eq!(
        clock_decision(ClockState::Waiting, 8, None, deadline, now + Duration::from_secs(5)),
        ClockState::Preserved
    );
}
