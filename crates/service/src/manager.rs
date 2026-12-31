//! Управление подключением.
//!
//! Все изменения выполняет один поток по очереди. Новая команда прерывает текущую:
//! кнопка «Отключить» срабатывает и во время подключения.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use std::sync::atomic::AtomicBool;
use zzzvpn_core::config::Mode;
use zzzvpn_core::journal::Owner;
mod direct;
mod zone;
use direct::{Clients, Standby};
use zzzvpn_core::failure::Failure;
use zzzvpn_core::geo::{self, Exit};
use zzzvpn_core::http;
use zzzvpn_core::ipc::{ClockProof, ClockReport, ClockState, KillSwitch, Phase, Protection, Request, Status};
use zzzvpn_core::server::Route;
use zzzvpn_core::{
    probe::{Batch, Catalog, Node, Outcome, Progress},
    routing::{Plan, RoutingSelection, Stamp},
};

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
use zzzvpn_core::ipc::ZoneResult;
const RESTORING: &str = "Возвращаю домашний пояс и автоматическое определение Windows";

pub type ClientId = u64;

type Applied = Box<(Stamp, Plan)>;
enum Message {
    AutoZone {
        intent: u64,
        enabled: bool,
        reply: Sender<bool>,
        deadline: Instant,
    },
    Apply {
        intent: u64,
        requested: Option<Box<RoutingSelection>>,
        reply: Sender<Result<(), String>>,
    },
    Check {
        owner: ClientId,
        batch: Batch,
        intent: u64,
    },
    Exited(u64),
    Sleep(bool),
    DirectAccess {
        actor: Owner,
        intent: u64,
        mode: Mode,
        bypass_lan: bool,
        routing: Option<Box<RoutingSelection>>,
        reply: Sender<Result<(), String>>,
    },
    Policy {
        mode: KillSwitch,
        reply: Sender<bool>,
        deadline: Instant,
    },
    Connect {
        actor: Owner,
        auto_zone: bool,
        bypass_lan: bool,
        intent: u64,
        mode: Mode,
        route: Route,
        routing: Option<Applied>,
        catalog: Vec<Node>,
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
    clients: Clients,
    suspended: AtomicBool,
    direct: Mutex<Option<leak_guard::DirectGrant>>,
    /// Номер последней команды. По нему выполняющаяся работа узнаёт, что устарела.
    intent: AtomicU64,
    location_ticket: AtomicU64,
    /// Окно, которое включило VPN: когда оно закроется, VPN выключится.
    owner: Mutex<Option<ClientId>>,
    actor: Mutex<Option<Owner>>,
    proof: Mutex<Option<(u64, ClockProof, Instant)>>,
    results: Mutex<Option<(ClientId, Progress)>>,
}

impl Shared {
    fn invalidate_observations(&self) -> u64 {
        self.location_ticket.fetch_add(1, Ordering::SeqCst).wrapping_add(1)
    }
    fn current_observation(&self, intent: u64, epoch: u64) -> bool {
        self.is_current(intent) && epoch != 0 && self.location_ticket.load(Ordering::SeqCst) == epoch
    }
    fn is_current(&self, intent: u64) -> bool {
        self.intent.load(Ordering::SeqCst) == intent
    }

    fn progress(&self, owner: ClientId, token: u64, f: impl FnOnce(&mut Progress)) {
        if let Some((id, p)) = lock(&self.results).as_mut()
            && *id == owner
            && p.token == token
            && !p.finished
        {
            f(p);
        }
    }
    fn cancel(&self, client: Option<ClientId>, token: Option<u64>) {
        if let Some((id, p)) = lock(&self.results).as_mut()
            && client.is_none_or(|x| *id == x)
            && token.is_none_or(|x| p.token == x)
            && !p.finished
        {
            p.error = Some(Outcome::Cancelled);
            p.finished = true;
        }
    }

    fn next_intent(&self) -> u64 {
        self.cancel(None, None);
        let next = self.intent.fetch_add(1, Ordering::SeqCst) + 1;
        self.revoke_direct();
        next
    }

    fn update(&self, change: impl FnOnce(&mut Status)) {
        change(&mut lock(&self.status));
    }

    fn enter(&self, phase: Phase, message: Option<String>) {
        self.update(|status| {
            let protection = match status.protection {
                Protection::Guarded => Protection::Unknown,
                Protection::DirectOnly | Protection::RoutedGuarded => Protection::RoutedBlocked,
                other => other,
            };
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
    #[cfg(test)]
    pub fn request(&self, client: ClientId, request: Request) -> Status {
        self.request_for(client, Owner { sid: "test".into(), session: 1 }, request)
    }
    pub fn request_for(&self, client: ClientId, actor: Owner, request: Request) -> Status {
        let response = self.dispatch(client, actor.clone(), request);
        // Never reveal another Windows session's exit, measurements or home zone.
        if lock(&self.shared.actor).as_ref().is_some_and(|who| who != &actor) {
            return Status {
                phase: response.phase,
                protection: response.protection,
                message: (response.phase == Phase::Failed).then(|| "VPN принадлежит другому сеансу Windows.".into()),
                ..Default::default()
            };
        }
        response
    }
    fn dispatch(&self, client: ClientId, actor: Owner, request: Request) -> Status {
        {
            let active = lock(&self.shared.actor);
            if active.as_ref().is_some_and(|who| who != &actor) {
                let status = lock(&self.shared.status);
                if status.phase.is_active() || status.phase == Phase::Disconnecting || status.direct_access.is_some() {
                    return Status {
                        phase: Phase::Failed,
                        message: Some("VPN принадлежит другому сеансу Windows.".into()),
                        ..Default::default()
                    };
                }
                if matches!(request, Request::Status) {
                    return Status { phase: status.phase, protection: status.protection, ..Default::default() };
                }
            }
        }
        match request {
            Request::SetAutoZone { enabled } => {
                let intent = self.shared.intent.load(Ordering::SeqCst);
                let (tx, rx) = channel();
                if *lock(&self.shared.owner) == Some(client) && lock(&self.shared.status).phase == Phase::Connected {
                    self.send(Message::AutoZone {
                        intent,
                        enabled,
                        reply: tx,
                        deadline: Instant::now() + Duration::from_secs(8),
                    });
                    if rx.recv_timeout(Duration::from_secs(25)) != Ok(true) {
                        return Status {
                            timezone: timezone::current(),
                            message: Some("Служба не подтвердила настройку часового пояса.".into()),
                            ..lock(&self.shared.status).clone()
                        };
                    }
                }
            }
            Request::Status => {}
            Request::Clock { generation, proof } => {
                if *lock(&self.shared.owner) == Some(client)
                    && generation != 0
                    && lock(&self.shared.status).clock.generation == generation
                {
                    *lock(&self.shared.proof) = Some((generation, proof, Instant::now()));
                }
            }
            Request::ApplyRouting { routing } => {
                let intent = self.shared.intent.load(Ordering::SeqCst);
                let (tx, rx) = channel();
                let result = if *lock(&self.shared.owner) == Some(client)
                    && lock(&self.shared.status).phase == Phase::Connected
                {
                    self.send(Message::Apply { intent, requested: routing, reply: tx });
                    rx.recv_timeout(Duration::from_secs(55))
                        .unwrap_or_else(|_| Err("Служба не подтвердила смену правил.".into()))
                } else {
                    Err("Соединение изменилось. Откройте профиль ещё раз.".into())
                };
                if let Err(message) = result {
                    return Status {
                        timezone: timezone::current(),
                        routing_error: Some(message),
                        ..lock(&self.shared.status).clone()
                    };
                }
            }
            Request::Measure { batch } => {
                let mut results = lock(&self.shared.results);
                if results.as_ref().is_some_and(|(_, p)| !p.finished) {
                    return Status {
                        timezone: timezone::current(),
                        measurement: Some(Progress {
                            token: batch.token,
                            finished: true,
                            error: Some(Outcome::Busy),
                            ..Default::default()
                        }),
                        ..lock(&self.shared.status).clone()
                    };
                }
                *results = Some((client, Progress { token: batch.token, ..Default::default() }));
                drop(results);
                self.send(Message::Check { owner: client, batch, intent: self.shared.intent.load(Ordering::SeqCst) });
            }
            Request::CancelMeasure { token } => self.shared.cancel(Some(client), Some(token)),
            Request::DirectAccess { mode, bypass_lan, routing } => {
                if let Err(message) = self.request_direct(client, actor, mode, bypass_lan, routing) {
                    return Status {
                        timezone: timezone::current(),
                        routing_error: Some(message),
                        ..lock(&self.shared.status).clone()
                    };
                }
            }
            Request::SetProtection { enabled } => {
                let mode = if enabled { KillSwitch::Strict } else { KillSwitch::Off };
                return self.dispatch(client, actor, Request::SetKillSwitch { mode });
            }
            Request::SetKillSwitch { mode } => {
                let (tx, rx) = channel();
                self.send(Message::Policy { mode, reply: tx, deadline: Instant::now() + Duration::from_secs(8) });
                if rx.recv_timeout(Duration::from_secs(25)) != Ok(true) {
                    return Status {
                        phase: Phase::Failed,
                        message: Some("Не удалось применить правила защиты. Откройте диагностику.".into()),
                        ..Default::default()
                    };
                }
            }
            Request::Connect { mode, server, bypass_lan } => {
                return self.request_for(
                    client,
                    actor,
                    Request::ConnectRoute { mode, route: Route::single(server), bypass_lan },
                );
            }
            Request::ConnectRoute { mode, route, bypass_lan } => {
                return self.request_for(
                    client,
                    actor,
                    Request::ConnectConfigured {
                        mode,
                        route,
                        bypass_lan,
                        routing: None,
                        catalog: vec![],
                        auto_zone: true,
                    },
                );
            }
            Request::ConnectConfigured { mode, route, bypass_lan, routing, catalog, auto_zone } => {
                let routing = match routing.map(|selection| prepare(&selection, &route, bypass_lan)).transpose() {
                    Ok(v) => v,
                    Err(e) => return Status { routing_error: Some(e), ..lock(&self.shared.status).clone() },
                };
                if zzzvpn_core::installed::removing() {
                    return Status { phase: Phase::Disconnecting, ..Default::default() };
                }
                let mut claimed = lock(&self.shared.actor);
                if claimed.as_ref().is_some_and(|a| a != &actor) && lock(&self.shared.status).phase.is_active() {
                    return Status {
                        phase: Phase::Failed,
                        message: Some("VPN используется другим сеансом.".into()),
                        ..Default::default()
                    };
                }
                *claimed = Some(actor.clone());
                *lock(&self.shared.owner) = Some(client);
                let intent = self.shared.next_intent();
                self.shared.enter(Phase::Connecting, None);
                self.send(Message::Connect { intent, mode, route, bypass_lan, routing, catalog, actor, auto_zone });
            }
            Request::Disconnect => self.disconnect(),
        }
        let measurement = lock(&self.shared.results).as_ref().filter(|(id, _)| *id == client).map(|(_, p)| p.clone());
        Status { timezone: timezone::current(), measurement, ..lock(&self.shared.status).clone() }
    }

    pub fn client_gone(&self, client: ClientId) {
        lock(&self.shared.clients).remove(&client);
        self.shared.cancel(Some(client), None);
        let mut owner = lock(&self.shared.owner);
        if owner.take_if(|owner| *owner == client).is_some() {
            self.disconnect();
        }
    }

    pub fn sleeping(&self, sleep: bool) {
        self.shared.invalidate_observations();
        self.shared.suspended.store(sleep, Ordering::SeqCst);
        if sleep {
            self.shared.revoke_direct();
        }
        self.send(Message::Sleep(sleep));
    }

    pub fn session_changed(&self) {
        self.shared.invalidate_observations();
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

fn prepare(selection: &RoutingSelection, route: &Route, lan: bool) -> Result<Applied, String> {
    let policy = leak_guard::read_mode().map_err(|_| "Неизвестно состояние защиты.")?.routing_policy(lan);
    let plan = Plan::from_selection(selection, policy)?;
    plan.check_route(route)?;
    Ok(Box::new((selection.stamp(), plan)))
}

struct Target {
    actor: Owner,
    auto_zone: bool,
    routing: Option<Applied>,
    catalog: Catalog,
    bypass_lan: bool,
    intent: u64,
    mode: Mode,
    route: Route,
}

impl Target {
    fn recoverable(&self, old: &Self) -> Option<zzzvpn_core::ipc::RecoveredRoute> {
        if self.auto_zone != old.auto_zone
            || self.actor != old.actor
            || self.route.is_double() != old.route.is_double()
            || self.bypass_lan != old.bypass_lan
            || self.mode != old.mode
            || self.routing.as_ref().map(|p| &p.0) != old.routing.as_ref().map(|p| &p.0)
            || (self.route.first().options() == old.route.first().options()
                && self.route.exit().options() == old.route.exit().options())
        {
            return None;
        }
        let entry = if let Some(a) = old.route.via() { Some(self.catalog.unique_id(a)?) } else { None };
        let exit = self.catalog.unique_id(old.route.exit())?;
        Some(zzzvpn_core::ipc::RecoveredRoute { sequence: self.intent, entry, exit })
    }
}
struct CheckRun {
    cancel: Arc<AtomicBool>,
    job: thread::JoinHandle<()>,
    // Drop kills the job and closes only the temporary controller.
    _idle: Option<Core>,
}
impl Drop for CheckRun {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
struct Manager {
    manual_zone: bool,
    checking: Option<CheckRun>,
    shared: Arc<Shared>,
    sender: Sender<Message>,
    settings: Settings,
    guard: Option<LeakGuard>,
    policy: Option<KillSwitch>,
    standby: Option<Standby>,
    awake: bool,
    sequence: u64,
    location_epoch: u64,
    home: Option<zzzvpn_core::journal::SavedTimezone>,
    home_auto: Option<Option<u32>>,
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
}

/// Запускает поток управления. Он завершается после команды `stop`, вернув все настройки.
pub fn start(settings: Settings) -> (Handle, thread::JoinHandle<()>) {
    let (sender, receiver) = channel();
    let shared = Arc::<Shared>::default();
    let handle = Handle { sender: sender.clone(), shared: Arc::clone(&shared) };
    let manager = Manager {
        manual_zone: false,
        checking: None,
        shared,
        sender,
        settings,
        policy: None,
        standby: None,
        awake: true,
        sequence: 0,
        location_epoch: 0,
        home: None,
        home_auto: Default::default(),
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
                        self.stop_standby();
                        self.end_measure();
                        self.invalidate_location();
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
                Ok(Message::Check { owner, batch, intent }) => self.begin_measure(owner, batch, intent),
                Ok(Message::Apply { intent, requested, reply }) => {
                    let result = self.apply_plan(intent, requested.as_deref());
                    let _ = reply.send(result);
                }
                Ok(Message::AutoZone { intent, enabled, reply, deadline }) => {
                    let result = Instant::now() < deadline && self.set_auto_zone(intent, enabled);
                    let _ = reply.send(result);
                }
                Ok(Message::Connect { intent, mode, route, bypass_lan, routing, catalog, actor, auto_zone }) => {
                    if !self.shared.is_current(intent) {
                        continue;
                    }
                    self.end_measure();
                    self.connect(Target {
                        intent,
                        mode,
                        route,
                        bypass_lan,
                        routing,
                        catalog: Catalog::new(catalog),
                        actor,
                        auto_zone,
                    })
                }
                Ok(Message::DirectAccess { actor, intent, mode, bypass_lan, routing, reply }) => {
                    let result = self.direct_access(intent, &actor, mode, bypass_lan, routing.as_deref());
                    self.refresh_protection();
                    let _ = reply.send(result);
                }
                Ok(Message::Policy { mode, reply, deadline }) => {
                    if Instant::now() > deadline
                        || matches!(lock(&self.shared.status).phase, Phase::Connecting | Phase::Disconnecting)
                    {
                        let _ = reply.send(false);
                    } else {
                        self.change_policy(mode, reply);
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
                    if generation == self.location_epoch && self.shared.current_observation(intent, generation) {
                        self.located(intent, exit);
                    }
                }
                Ok(Message::SessionChanged) => {
                    self.check_direct_session();
                    self.restore_leftovers();
                    if self.awake
                        && let (Some(t), Some((core, _))) = (&self.target, &self.core)
                    {
                        self.locate(t.intent, core.proxy_port());
                    }
                }
                Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    self.collect_measure();
                    self.restore_leftovers();
                    self.check_clock();
                    self.check_path();
                    self.revive_core();
                    self.refresh_protection();
                }
            }
        }
        self.tear_down();
    }

    fn apply_plan(&mut self, intent: u64, requested: Option<&RoutingSelection>) -> Result<(), String> {
        if !self.awake || !self.shared.is_current(intent) || lock(&self.shared.status).phase != Phase::Connected {
            return Err("Дождитесь подключения к VPN.".into());
        }
        let target = self.target.as_ref().ok_or("Нет действующего маршрута.")?;
        let next = requested.map(|s| prepare(s, &target.route, target.bypass_lan)).transpose()?;
        if !self.shared.is_current(intent) {
            return Err("Маршрут изменился.".into());
        }
        self.end_measure();
        let policy = leak_guard::read_mode().map_err(|_| "Не удалось проверить Kill Switch.")?;
        if self.policy != Some(policy) {
            return Err("Политика защиты изменилась.".into());
        }
        let routed = policy == KillSwitch::Routed;
        let target = self.target.as_mut().ok_or("Нет действующего маршрута.")?;
        let (core, _) = self.core.as_mut().ok_or("Ядро не запущено.")?;
        self.shared.revoke_direct();
        let applied = core.set_plan(&target.route, next.as_ref().map(|p| &p.1), routed).is_ok();
        if !self.shared.is_current(intent) {
            return Err("Маршрут изменился во время проверки.".into());
        }
        // A failed reload is eligible for a new grant only if the previous
        // configuration was read back successfully. Never reuse the old grant.
        let current = if applied { &next } else { &target.routing };
        let explicit = current.as_ref().is_some_and(|p| p.1.explicit_direct());
        if routed
            && (!core.is_running()
                || (!applied && core.confirm_current().is_err())
                || self.guard.as_ref().is_none_or(|guard| {
                    !guard.interface_current() || (explicit && self.shared.allow_direct(intent, guard, false).is_err())
                }))
        {
            self.invalidate();
            return Err("Прямой доступ закрыт. Восстанавливаю предыдущий маршрут.".into());
        }
        if !applied {
            return Err("Ядро не подтвердило новые правила. Сохранена предыдущая версия.".into());
        }
        target.routing = next;
        self.shared.update(|s| {
            if self.shared.is_current(intent) {
                s.active_routing = target.routing.as_ref().map(|p| p.0.clone());
                s.active_direct =
                    if routed { explicit } else { target.routing.as_ref().is_some_and(|p| p.1.has_direct()) };
            }
        });
        let port = core.proxy_port();
        self.invalidate_location();
        self.locate(intent, port);
        Ok(())
    }

    fn end_measure(&mut self) {
        self.shared.cancel(None, None);
        self.checking = None;
    }
    fn collect_measure(&mut self) {
        if let Some(job) = &self.checking {
            if job.job.is_finished() {
                self.checking = None;
            } else if lock(&self.shared.results).as_ref().is_none_or(|(_, p)| p.finished) {
                job.cancel.store(true, Ordering::Release);
            }
        }
    }
    fn begin_measure(&mut self, owner: ClientId, batch: Batch, intent: u64) {
        self.collect_measure();
        let token = batch.token;
        let failure = |reason| {
            self.shared.progress(owner, token, |p| {
                p.finished = true;
                p.error = Some(reason);
            })
        };
        if !self.shared.is_current(intent)
            || !self.awake
            || self.checking.is_some()
            || batch.ids.is_empty()
            || batch.ids.len() > zzzvpn_core::probe::CAP
            || batch.nodes.len() > zzzvpn_core::probe::CAP
        {
            failure(Outcome::Busy);
            return;
        }
        if lock(&self.shared.results).as_ref().is_none_or(|(id, p)| *id != owner || p.token != token || p.finished) {
            return;
        }
        let strict = leak_guard::read_policy().unwrap_or(true);
        let phase = lock(&self.shared.status).phase;
        let (paths, api, idle) = match (&self.target, &self.core, phase) {
            (Some(t), Some((core, _)), Phase::Connected) if *lock(&self.shared.owner) == Some(owner) => {
                (t.catalog.paths(&batch, Some(&t.route), strict), core.probe_api(), None)
            }
            (None, None, Phase::Disconnected | Phase::Failed) => {
                if strict {
                    failure(Outcome::Protected);
                    return;
                }
                let catalog = Catalog::new(batch.nodes.clone());
                let paths = catalog.paths(&batch, None, false);
                if paths.iter().all(|(_, p)| p.is_err()) {
                    self.shared.progress(owner, token, |p| {
                        p.done.extend(paths.into_iter().map(|(i, r)| (i, r.unwrap_err(), unix_now())));
                        p.finished = true;
                    });
                    return;
                }
                let Ok(check) = Core::measurement_only(&catalog) else {
                    failure(Outcome::Unavailable);
                    return;
                };
                (paths, check.probe_api(), Some(check))
            }
            _ => {
                failure(Outcome::Busy);
                return;
            }
        };
        let shared = Arc::clone(&self.shared);
        let cancel = Arc::<AtomicBool>::default();
        let stop = cancel.clone();
        let job = thread::spawn(move || {
            let tasks = Mutex::new(paths.into_iter());
            thread::scope(|scope| {
                for slot in 0..zzzvpn_core::probe::SLOTS {
                    let tasks = &tasks;
                    let shared = &shared;
                    let stop = &stop;
                    let api = &api;
                    scope.spawn(move || {
                        loop {
                            if stop.load(Ordering::Acquire)
                                || !shared.is_current(intent)
                                || lock(&shared.results)
                                    .as_ref()
                                    .is_none_or(|(id, p)| *id != owner || p.token != token || p.finished)
                            {
                                return;
                            }
                            let Some((id, path)) = lock(tasks).next() else { return };
                            let outcome = match path {
                                Ok(path) => api.measure(slot, &path),
                                Err(reason) => reason,
                            };
                            shared.progress(owner, token, |p| p.done.push((id, outcome, unix_now())));
                        }
                    });
                }
            });
            shared.progress(owner, token, |p| p.finished = true);
        });
        self.checking = Some(CheckRun { job, cancel, _idle: idle });
    }

    fn refresh_protection(&mut self) {
        self.policy = leak_guard::read_mode().ok();
        self.check_standby();
        if self.policy != Some(KillSwitch::Routed) && lock(&self.shared.direct).is_some() {
            self.shared.revoke_direct();
        }
        let allows = self.guard.as_ref().is_some_and(LeakGuard::strict) && self.gate.is_none();
        let direct = lock(&self.shared.direct).is_some();
        self.shared.update(|s| {
            let connected = s.phase == Phase::Connected && allows;
            s.protection = match self.policy {
                Some(KillSwitch::Off) if allows => Protection::Unknown,
                Some(KillSwitch::Routed) if connected && s.active_direct && !direct => Protection::Unknown,
                Some(_) if allows && !connected && !direct => Protection::Unknown,
                Some(m) if m.enabled() && s.phase == Phase::Connected && !allows => Protection::Unknown,
                Some(m) => m.confirmed(connected, direct),
                None => Protection::Unknown,
            };
        });
    }

    fn change_policy(&mut self, mode: KillSwitch, reply: Sender<bool>) {
        if mode == KillSwitch::Strict
            && (self.standby.is_some()
                || self.target.as_ref().and_then(|t| t.routing.as_ref()).is_some_and(|p| p.1.has_direct()))
        {
            let _ = reply.send(false);
            return;
        }
        self.end_measure();
        if self.policy == Some(mode) {
            self.refresh_protection();
            let _ = reply.send(self.policy == Some(mode));
            return;
        }
        let current = self.target.take();
        self.shared.revoke_direct();
        self.stop_standby();
        // Both enabled modes share the permanent denies. Changing between
        // them only changes a restrictive marker inside a WFP transaction.
        if mode.enabled() && leak_guard::set_mode(mode).is_err() {
            self.target = current;
            self.refresh_protection();
            let _ = reply.send(false);
            return;
        }
        // Protection changes preserve the original clock snapshot.
        if current.is_some() {
            self.shared.enter(Phase::Connecting, Some("Перенастройка защиты".into()));
            self.invalidate_location();
            self.guard = None;
            self.settings.restore_proxies();
            self.stop_core();
        } else {
            self.tear_down();
        }
        let result = mode.enabled() || leak_guard::set_mode(mode).is_ok();
        self.refresh_protection();
        let success = result && self.policy == Some(mode);
        let _ = reply.send(success);
        if let Some(target) = current
            && self.shared.is_current(target.intent)
        {
            self.connect(target);
        }
    }

    fn idle_time(&self) -> Duration {
        if self.standby.is_some() {
            return WATCH_INTERVAL;
        }
        if self.checking.is_some() {
            return Duration::from_millis(180);
        }
        match self.target {
            Some(_) => WATCH_INTERVAL,
            None if self.settings.needs_restore() => RESTORE_INTERVAL,
            None => Duration::from_secs(5),
        }
    }

    fn restore_leftovers(&mut self) {
        if self.target.is_none() && self.standby.is_none() && self.settings.needs_restore() {
            self.settings.restore();
            if !self.settings.zone_pending() {
                self.home = None;
                self.shared.update(|s| s.clock = ClockReport::default());
            }
        }
    }

    fn connect(&mut self, target: Target) {
        let has_plan = target.routing.is_some();
        let intent = target.intent;
        self.failures = 0;
        let previous = self.target.take();
        match self.establish(&target) {
            Ok(()) => self.target = Some(target),
            Err(Interrupted::Cancelled) => self.target = previous.or(Some(target)),
            Err(Interrupted::Failed(failure)) => {
                // A failed server switch may return to a confirmed route of
                // the same shape. Never downgrade a chain, change protections
                // or reuse a subscription entry removed from the current list.
                if self.shared.is_current(intent)
                    && !matches!(failure, Failure::LeakProtection | Failure::SystemProxy | Failure::DamagedInstallation)
                    && let Some(mut old) = previous
                    && let Some(restored) = target.recoverable(&old)
                {
                    self.shared.enter(Phase::Connecting, Some("Возвращаю последний рабочий маршрут".into()));
                    old.intent = intent;
                    old.catalog = target.catalog.clone();
                    match self.establish(&old) {
                        Ok(()) => {
                            self.target = Some(old);
                            self.shared.update(|s| {
                                if self.shared.is_current(intent) && s.phase == Phase::Connected {
                                    s.recovered_route = Some(restored);
                                }
                            });
                            return;
                        }
                        Err(Interrupted::Cancelled) => {
                            self.target = Some(old);
                            return;
                        }
                        Err(Interrupted::Failed(_)) => {}
                    }
                }
                self.target = Some(target);
                self.tear_down();
                if self.shared.is_current(intent) {
                    self.shared.enter(Phase::Failed, Some(failure.to_string()));
                    if has_plan && matches!(failure, Failure::BadServer | Failure::Routing) {
                        self.shared.update(|s| {
                            if self.shared.is_current(intent) {
                                s.routing_rejected = true;
                            }
                        });
                    }
                }
            }
        }
    }

    /// Revoke dynamic permits first. A failed or delayed retry never lifts the
    /// persistent deny layer. Keep the manager responsive during retry backoff.
    fn invalidate(&mut self) {
        self.shared.revoke_direct();
        self.end_measure();
        if !self.target.as_ref().is_some_and(|t| self.shared.is_current(t.intent)) {
            return;
        }
        if self.guard.as_ref().is_some_and(LeakGuard::strict) {
            self.guard = None;
        }
        self.invalidate_location();
        self.shared.enter(Phase::Connecting, Some(RECONNECTING.into()));
        self.stop_core();
        self.refresh_protection();
        self.next_retry = Instant::now();
        self.failures = 0;
    }
    fn check_path(&mut self) {
        let strict = self.guard.as_ref().is_some_and(LeakGuard::strict);
        if !self.awake || !strict || self.core.is_none() {
            return;
        }
        let missing_grant = self.policy == Some(KillSwitch::Routed)
            && self.target.as_ref().and_then(|t| t.routing.as_ref()).is_some_and(|p| p.1.explicit_direct())
            && lock(&self.shared.direct).is_none();
        if missing_grant
            || self.routes != crate::routes::snapshot().ok()
            || !self.guard.as_ref().is_some_and(LeakGuard::interface_current)
        {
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
        if self.standby.is_none() {
            self.shared.enter(Phase::Connecting, Some(RECONNECTING.into()));
        }
        match self.establish(&target) {
            Ok(()) => self.failures = 0,
            Err(Interrupted::Cancelled) => {}
            Err(Interrupted::Failed(_)) => {
                if self.standby.is_none() {
                    self.stop_core();
                    self.shared.enter(Phase::Connecting, Some(RECONNECTING.into()));
                } else {
                    self.shared.update(|s| {
                        if self.shared.is_current(target.intent) {
                            s.message = Some(RECONNECTING.into());
                        }
                    });
                }
                self.next_retry = Instant::now() + retry_pause(self.failures);
                self.failures = self.failures.saturating_add(1);
                // Keep exactly this confirmed selection alive during backoff.
                if self.standby.is_none()
                    && self.policy == Some(KillSwitch::Routed)
                    && let Some(plan) = &target.routing
                    && plan.1.explicit_direct()
                {
                    let _ = self.start_standby(target.intent, &target.actor, target.mode, target.bypass_lan, plan);
                }
            }
        }
        self.target = Some(target);
    }

    fn establish(&mut self, target: &Target) -> Result<(), Interrupted> {
        // A new command revokes its predecessor in next_intent. During an
        // automatic retry the same verified direct-only session may stay alive
        // until we are actually ready to start the next core.
        if self.standby.is_none() {
            self.shared.revoke_direct();
        }
        self.invalidate_location();
        if !target.auto_zone && self.settings.zone_pending() {
            self.settings.restore_timezone();
        }
        if self.home.is_none() {
            self.home = self.settings.home_zone().ok();
            self.home_auto = match self.settings.journal.auto_timezone {
                Some(start) => Some(Some(start)),
                None => crate::auto_timezone::enabled_start_type().ok(),
            };
        }
        let shared = Arc::clone(&self.shared);
        let cancelled = || !shared.is_current(target.intent);
        let proceed = || if cancelled() { Err(Interrupted::Cancelled) } else { Ok(()) };
        proceed()?;

        self.refresh_protection();
        let policy = self.policy.ok_or(Failure::LeakProtection)?;
        let strict = policy.enabled();
        let routed = policy == KillSwitch::Routed;
        let explicit = routed && target.routing.as_ref().is_some_and(|p| p.1.explicit_direct());
        if policy == KillSwitch::Strict && target.routing.as_ref().is_some_and(|p| p.1.has_direct()) {
            return Err(Failure::Routing.into());
        }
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
            // A malformed *unselected* subscription entry must not break the
            // chosen path. Retry only the same VPN route, with identical rules
            // and protection, without registering optional delay adapters.
            if let Err(failure) = self.start_core(target, strict, &cancelled, &target.catalog) {
                proceed()?;
                if !matches!(failure, Failure::BadServer | Failure::CoreNotStarted) || target.catalog.is_empty() {
                    return Err(failure.into());
                }
                self.start_core(target, strict, &cancelled, &Catalog::default())?;
            }
            proceed()?;
        } else if let Some((core, _)) = &mut self.core {
            let mut replace = |catalog: &Catalog| {
                core.switch(
                    &target.route,
                    target.mode,
                    target.bypass_lan,
                    target.routing.as_ref().map(|p| &p.1),
                    catalog,
                )
            };
            match replace(&target.catalog) {
                Err(Failure::BadServer) if !target.catalog.is_empty() => {
                    proceed()?;
                    replace(&Catalog::default())?;
                }
                result => result?,
            }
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
        if target.routing.is_some() || target.route.is_double() {
            core.confirm_current()?;
        }
        let port = core.proxy_port();
        if explicit {
            // Initial rules reject VPN destinations except the fixed health
            // probes. Make only the confirmed direct rules available meanwhile.
            if target.mode == Mode::Proxy {
                self.settings.set_proxy(&target.actor, port, false).map_err(|_| Failure::SystemProxy)?;
            }
            shared.allow_direct(target.intent, self.guard.as_ref().ok_or(Failure::LeakProtection)?, true)?;
            self.gate = None;
            shared.update(|s| {
                if !cancelled() {
                    s.protection = Protection::DirectOnly;
                }
            });
        }
        let latency = check_connection(core, &cancelled)?;
        proceed()?;
        if explicit {
            shared.revoke_direct();
            core.set_plan(&target.route, target.routing.as_ref().map(|p| &p.1), true)?;
            let guard = self.guard.as_mut().ok_or(Failure::LeakProtection)?;
            if target.mode == Mode::Tun {
                open_tunnel(guard, core, &cancelled)?;
            }
            proceed()?;
            shared.allow_direct(target.intent, guard, false)?;
        }
        if target.mode == Mode::Proxy {
            self.settings.set_proxy(&target.actor, port, target.bypass_lan).map_err(|_| Failure::SystemProxy)?;
            if !strict {
                self.guard = None;
            }
        }
        proceed()?;
        if !core.is_running() {
            return Err(Failure::CoreNotStarted.into());
        }
        self.probe = None;
        self.next_probe = Instant::now() + Duration::from_secs(45);
        if strict {
            self.routes = Some(crate::routes::snapshot().map_err(|_| Failure::LeakProtection)?);
            self.next_probe = Instant::now() + Duration::from_secs(20);
            if leak_guard::read_mode().ok() != Some(policy) {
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
                connected_since_ms: Some(zzzvpn_core::ipc::uptime_ms()),
                active_auto_zone: Some(target.auto_zone),
                active_direct: target
                    .routing
                    .as_ref()
                    .is_some_and(|p| if routed { p.1.explicit_direct() } else { p.1.has_direct() }),
                clock: ClockReport { home: self.home.clone(), state: ClockState::Idle, ..Default::default() },
                active_routing: target.routing.as_ref().map(|p| p.0.clone()),
                active_mode: Some(target.mode),
                active_double: target.route.is_double(),
                active_lan: Some(target.bypass_lan),
                protection: policy.confirmed(true, explicit),
                message: Some(LOCATING.into()),
                proxy_port: Some(port),
                latency_ms: Some(latency),
                ..Default::default()
            };
        });
        self.locate(target.intent, port);
        Ok(())
    }

    fn start_core(
        &mut self,
        target: &Target,
        strict: bool,
        cancelled: &dyn Fn() -> bool,
        catalog: &Catalog,
    ) -> Result<(), Failure> {
        if self.guard.as_ref().is_some_and(LeakGuard::strict) {
            self.guard = None;
        }
        // The service's endpoint lookup never uses the system proxy. A TUN
        // can intercept that lookup, so close it before resolving a hostname.
        let resolved = if strict && target.mode == Mode::Proxy && self.standby.is_some() {
            let ep = Endpoint::resolve(target.route.first())?;
            if cancelled() {
                return Ok(());
            }
            Some(ep)
        } else {
            None
        };
        self.stop_standby();
        if target.mode == Mode::Tun {
            self.settings.restore_proxies();
        }
        self.stop_core();
        let exe = core_process::executable().map_err(|_| Failure::DamagedInstallation)?;
        let endpoint = if strict {
            self.guard = None;
            let resolved = match resolved {
                Some(e) => e,
                None => Endpoint::resolve(target.route.first())?,
            };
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
        let (core, gate) = Core::start(
            &target.route,
            target.mode,
            target.bypass_lan,
            endpoint.as_ref(),
            target.routing.as_ref().map(|p| &p.1),
            catalog,
            self.policy == Some(KillSwitch::Routed),
        )?;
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
        self.shared.revoke_direct();
        self.sequence = self.sequence.wrapping_add(1);
        self.probe = None;
        self.routes = None;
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
        self.shared.revoke_direct();
        self.stop_standby();
        self.end_measure();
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
        self.manual_zone = false;
    }

    /// Узнаёт страну в отдельном потоке: подключение уже работает и ждать его не нужно.
    fn locate(&mut self, intent: u64, port: u16) {
        self.location_epoch = self.shared.invalidate_observations();
        let generation = self.location_epoch;
        let shared = Arc::clone(&self.shared);
        let sender = self.sender.clone();
        thread::spawn(move || {
            let agent = http::agent(Some(port), GEO_TIMEOUT, geo::USER_AGENT);
            for attempt in 0.. {
                let valid = || shared.current_observation(intent, generation);
                if !valid() {
                    return;
                }
                let exit = geo::public_exit(|url| {
                    if !valid() {
                        return None;
                    }
                    http::exit_answer(&agent, url)
                });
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

    fn check_clock(&mut self) {
        let snapshot = lock(&self.shared.status).clone();
        if snapshot.clock.state == ClockState::Restoring && self.target.is_none() {
            self.keep_home();
            return;
        }
        let Some(target) = &self.target else { return };
        if !self.awake || !self.shared.is_current(target.intent) || snapshot.phase != Phase::Connected {
            return;
        }
        if !target.auto_zone {
            if self.settings.zone_pending() {
                self.restore_home_clock();
            }
            return;
        }
        let Some(exit) = &snapshot.exit else { return };
        let now = Instant::now();
        let retry = snapshot.clock.state == ClockState::InApp
            && self.clock_deadline.is_some_and(|t| now.saturating_duration_since(t) > Duration::from_secs(30));
        if retry {
            self.clock_deadline = Some(now + Duration::from_secs(4));
            *lock(&self.shared.proof) = None;
        }
        let decision = clock_decision(
            if retry { ClockState::Waiting } else { snapshot.clock.state },
            snapshot.clock.generation,
            *lock(&self.shared.proof),
            self.clock_deadline,
            Instant::now(),
        );
        let changed = snapshot.clock.zone == ZoneResult::Applied
            && timezone::current().name != snapshot.clock.expected.as_deref().unwrap_or(&exit.timezone);
        self.shared.update(|s| {
            if s.clock.generation == snapshot.clock.generation && s.phase == Phase::Connected {
                s.clock.state = decision;
                if changed {
                    s.clock.zone = ZoneResult::Changed;
                    self.manual_zone = true;
                    s.message = s.clock.zone.reason().map(str::to_owned);
                }
            }
        });
    }

    fn invalidate_location(&mut self) {
        self.clock_deadline = None;
        *lock(&self.shared.proof) = None;
        self.location_epoch = self.shared.invalidate_observations();
        self.shared.update(|s| {
            s.exit = None;
        });
    }
    fn keep_home(&mut self) {
        self.invalidate_location();
        self.settings.restore_timezone();
        let pending = self.settings.zone_pending();
        self.shared.update(|s| {
            if pending {
                s.clock.state = ClockState::Restoring;
                s.message = Some(RESTORING.into());
            } else {
                s.clock = ClockReport::default();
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

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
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
        let Message::Connect { intent, mode: actual, route, bypass_lan, .. } = inbox.try_recv().unwrap() else {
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

fn verify_session(
    expected: &str,
    interactive: Option<&zzzvpn_core::timezone::CurrentZone>,
    system: &zzzvpn_core::timezone::CurrentZone,
) -> ZoneResult {
    if interactive == Some(system) && system.name == expected && !expected.is_empty() {
        ZoneResult::Applied
    } else {
        ZoneResult::Unverified
    }
}

fn display_request(home: Option<&str>, exit: &str, zone: ZoneResult) -> ClockState {
    match home {
        None => ClockState::Idle,
        Some(key) if key == exit && zone == ZoneResult::Applied => ClockState::Same,
        _ => ClockState::Waiting,
    }
}

fn clock_decision(
    state: ClockState,
    generation: u64,
    proof: Option<(u64, ClockProof, Instant)>,
    deadline: Option<Instant>,
    now: Instant,
) -> ClockState {
    if !state.needs_display() || state == ClockState::Restoring {
        return state;
    }
    let fresh =
        proof.filter(|(e, _, at)| *e == generation && now.saturating_duration_since(*at) < Duration::from_secs(3));
    match fresh.map(|(_, p, _)| p) {
        Some(ClockProof::Covered) => ClockState::Covered,
        Some(ClockProof::AlreadyHidden) => ClockState::AlreadyHidden,
        None if state == ClockState::Waiting && deadline.is_some_and(|d| now < d) => ClockState::Waiting,
        _ => ClockState::InApp,
    }
}
#[test]
fn loss_of_taskbar_coverage_only_changes_presentation() {
    let now = Instant::now();
    let deadline = Some(now + Duration::from_secs(4));
    let check = |p| clock_decision(ClockState::Waiting, 8, p, deadline, now);
    assert_eq!(check(None), ClockState::Waiting);
    assert_eq!(check(Some((7, ClockProof::Covered, now))), ClockState::Waiting);
    assert_eq!(check(Some((8, ClockProof::Unsupported, now))), ClockState::InApp);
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
        ClockState::InApp
    );
    assert_eq!(clock_decision(ClockState::Waiting, 8, None, deadline, now + Duration::from_secs(5)), ClockState::InApp);
}

#[test]
fn same_zone_and_rejected_change_are_not_confused() {
    assert_eq!(display_request(Some("A"), "B", ZoneResult::Applied), ClockState::Waiting);
    assert_eq!(display_request(Some("A"), "A", ZoneResult::Applied), ClockState::Same);
    assert_ne!(display_request(Some("A"), "A", ZoneResult::Rejected), ClockState::Same);
    assert!(ZoneResult::Unverified.reason().is_some());
    assert!(ZoneResult::Applied.reason().is_none());
}

#[test]
fn application_needs_matching_interactive_key_and_offset() {
    use zzzvpn_core::timezone::CurrentZone;
    let home = CurrentZone { name: "Nepal Standard Time".into(), utc_offset_minutes: 345 };
    let b = CurrentZone { name: "Newfoundland Standard Time".into(), utc_offset_minutes: -210 };
    assert_eq!(verify_session(&b.name, Some(&home), &b), ZoneResult::Unverified);
    assert_eq!(verify_session(&b.name, None, &b), ZoneResult::Unverified);
    assert_eq!(verify_session(&b.name, Some(&b), &b), ZoneResult::Applied);
    let dst = CurrentZone { utc_offset_minutes: -150, ..b.clone() };
    assert_eq!(verify_session(&b.name, Some(&dst), &b), ZoneResult::Unverified);
}

#[test]
fn failed_switch_only_restores_a_still_configured_same_scope_route() {
    let node = |id| Node {
        id,
        server: zzzvpn_core::link::parse(&format!("trojan://synthetic@node{id}.invalid:443#lab")).unwrap(),
    };
    let a = node(1);
    let b = node(2);
    let c = node(3);
    let target = |exit: &Node| Target {
        actor: Owner { sid: "session-test".into(), session: 17 },
        auto_zone: true,
        routing: None,
        catalog: Catalog::new(vec![a.clone(), b.clone(), c.clone()]),
        bypass_lan: false,
        intent: 11,
        mode: Mode::Tun,
        route: Route::double(a.server.clone(), exit.server.clone()).unwrap(),
    };
    let old = target(&b);
    let mut next = target(&c);
    let found = next.recoverable(&old).unwrap();
    assert_eq!((found.entry, found.exit), (Some(1), 2));
    next.actor.session = 18;
    assert!(next.recoverable(&old).is_none());
    next.actor.session = 17;
    next.mode = Mode::Proxy;
    assert!(next.recoverable(&old).is_none());
    next.mode = Mode::Tun;
    next.catalog = Catalog::new(vec![a.clone(), c.clone()]);
    assert!(next.recoverable(&old).is_none());
    next.catalog = Catalog::new(vec![a.clone(), b.clone(), c.clone(), Node { id: 4, server: b.server.clone() }]);
    assert!(next.recoverable(&old).is_none());
    next = target(&c);
    next.route = Route::single(c.server.clone());
    assert!(next.recoverable(&old).is_none());
}

#[test]
fn session_ownership_and_stale_client_actions() {
    let (sender, inbox) = channel();
    let service = Handle { sender, shared: Arc::default() };
    let user = Owner { sid: "one".into(), session: 5 };
    let other = Owner { sid: "one".into(), session: 8 };
    let server = zzzvpn_core::link::parse("trojan://test@example.invalid:443#synthetic").unwrap();
    let new = || Request::ConnectConfigured {
        mode: Mode::Tun,
        route: Route::single(server.clone()),
        bypass_lan: false,
        routing: None,
        catalog: vec![],
        auto_zone: false,
    };
    let pending = service.request_for(11, user.clone(), new());
    assert_eq!(pending.phase, Phase::Connecting);
    let Message::Connect { actor, intent, auto_zone: false, .. } = inbox.try_recv().unwrap() else {
        panic!("missing connection")
    };
    assert_eq!(actor, user);
    let rejected = service.request_for(42, other.clone(), Request::Status);
    assert!(rejected.exit.is_none() && rejected.clock.home.is_none());
    assert_eq!(service.request_for(42, other, new()).phase, Phase::Failed);
    service.request_for(11, user.clone(), new());
    let Message::Connect { intent: second, .. } = inbox.try_recv().unwrap() else { panic!("missing new activation") };
    assert!(service.shared.is_current(second) && !service.shared.is_current(intent));
    service.request_for(11, user, Request::Disconnect);
    assert!(!service.shared.is_current(second));
}

#[test]
fn sleep_session_change_and_two_fast_reconnects_drop_all_earlier_locations() {
    let (sender, _inbox) = channel();
    let service = Handle { sender, shared: Arc::default() };
    let s = &service.shared;
    let first = s.next_intent();
    let old = s.invalidate_observations();
    assert!(s.current_observation(first, old));
    service.sleeping(true);
    assert!(!s.current_observation(first, old));
    service.sleeping(false);
    let awake = s.invalidate_observations();
    service.session_changed();
    assert!(!s.current_observation(first, awake));
    let active = s.invalidate_observations();
    let second = s.next_intent();
    let second_exit = s.invalidate_observations();
    let third = s.next_intent();
    let fresh = s.invalidate_observations();
    assert!(!s.current_observation(first, active));
    assert!(!s.current_observation(second, second_exit));
    assert!(!s.current_observation(third, second_exit));
    assert!(s.current_observation(third, fresh));
}
