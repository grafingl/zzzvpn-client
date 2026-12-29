//! Действия пользователя, связь со службой и обновление подписок.
//!
//! Работает в отдельном потоке: окно остаётся отзывчивым и может быть скрыто.

use crate::login::{Retry, Step};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use zzzvpn_core::config::Mode;
use zzzvpn_core::import::{self, ImportError};
use zzzvpn_core::ipc::{KillSwitch, Phase, Protection, Request, Status};
use zzzvpn_core::profile::{Id, Profile};
use zzzvpn_core::{
    http,
    subscription::{self, Client, Feed, Metadata},
};
use zzzvpn_core::{
    probe::{self, Batch, Node, Role},
    routing::{Library, Plan, Policy, Selection},
};

use crate::service::Service;
use crate::storage::Storage;

const BUSY_POLL: Duration = Duration::from_millis(200);
const CALM_POLL: Duration = Duration::from_secs(1);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(20);

/// Столько раз подряд служба должна не ответить, прежде чем об этом узнает пользователь:
/// короткая пауза бывает при её перезапуске.
const SERVICE_FAILURES: u32 = 4;

const NO_SERVERS: &str = "Сначала добавьте сервер: скопируйте ссылку и нажмите «Добавить сервер»";
const LOADING: &str = "Загружаю подписку…";
const NOT_LOADED: &str = "Не удалось загрузить подписку. Проверьте интернет и ссылку";
pub const ROUTE_OFFER: &str = "Получен профиль маршрутизации. Проверьте правила перед установкой.";
pub(crate) const HAPP_UNSUPPORTED: &str = "В ответе для Happ нет поддерживаемых серверов.";
const NO_SERVERS_INSIDE: &str = "Неподдерживаемый формат подписки или нет доступных серверов";
const NOT_SAVED: &str = "Не удалось сохранить список серверов";
const SERVICE_MISSING: &str = "Служба программы не отвечает. Перезагрузите компьютер или установите программу заново";
const SERVICE_CRASHED: &str = "VPN отключился из-за сбоя. Нажмите «Подключить»";

#[derive(Clone, Copy)]
pub enum Reveal {
    Subscription(Id),
    Server(Id),
}

pub enum Action {
    AutoZone(bool),
    Reveal(Reveal, Sender<zeroize::Zeroizing<String>>),
    Draft(Option<Id>, Option<Id>),
    Measure(u64, Role, Vec<Id>),
    CancelMeasure(u64),
    Routing(u64, Box<Library>),
    Toggle,
    Shutdown,
    #[cfg(any(test, feature = "demo-only"))]
    Simulate(crate::demo::Fault),
    Select(Id),
    Pair(Id, Id),
    Single,
    Rename(Id, Option<String>),
    RenameManual(Option<Id>, Option<String>),
    Client(Id, Client),
    Refresh(Id, Option<Client>),
    MoveGroup(Id, Option<Id>),
    SetMode(Mode),
    SetLan(bool),
    SetProtection(KillSwitch),
    PolicyFinished(Result<(), &'static str>),
    ImportPrevious,
    Add(String, Client, u64),
    AddConfigs(Vec<std::path::PathBuf>, u64),
    RemoveServer(Id),
    RemoveSubscription(Id),
    Downloaded(Download),
}

fn parse_reply(body: &str, fields: &http::Headers, client: Client, new: bool) -> Result<Feed, &'static str> {
    if new && zzzvpn_core::routing::looks_like(body) {
        return Err(ROUTE_OFFER);
    }
    subscription::parse_feed(body, fields).map_err(|_| match client {
        Client::Happ => HAPP_UNSUPPORTED,
        Client::Standard => NO_SERVERS_INSIDE,
    })
}

pub struct Download {
    url: String,
    existing: Option<Id>,
    client: Client,
    ticket: u64,
    result: Result<Feed, &'static str>,
}
#[derive(Default)]
struct ImportBatch {
    id: u64,
    outstanding: std::collections::BTreeSet<u64>,
    error: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ImportOutcome {
    pub id: u64,
    pub error: Option<String>,
}
#[derive(Default)]
struct Transfers {
    serial: u64,
    current: HashMap<String, (u64, Client)>,
}
impl Transfers {
    fn begin(&mut self, url: &str, client: Client) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.current.insert(url.into(), (self.serial, client));
        self.serial
    }
    fn accept(&mut self, url: &str, ticket: u64, client: Client) -> bool {
        if self.current.get(url) != Some(&(ticket, client)) {
            return false;
        }
        self.current.remove(url);
        true
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub id: Id,
    pub name: String,
    pub alias: Option<String>,
    pub client: Client,
    pub info: Metadata,
    pub updated: Option<SystemTime>,
    pub failed: bool,
    pub loading: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub hop: zzzvpn_core::server::Hop,
    pub country: &'static str,
    pub version: u64,
    pub id: Id,
    pub name: String,
    pub subscription: Option<Id>,
    pub is_selected: bool,
    pub details: zzzvpn_core::server::Details,
}

/// Всё, что нужно окну для отображения.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    pub saved_pair: Option<(Id, Id)>,
    pub auto_zone: bool,
    pub staging: bool,
    pub routing: Arc<Library>,
    pub route_result: Option<(u64, Result<(), String>)>,
    pub rows: Arc<Vec<Row>>,
    pub route_epoch: u64,
    pub revision: u64,
    pub groups: Vec<Group>,
    pub manual_name: Option<String>,
    pub double: bool,
    pub entry: Option<Id>,
    pub startup_failed: bool,
    pub stopped: bool,
    pub auto_pending: bool,
    pub mode: Mode,
    pub mode_epoch: u64,
    pub bypass_lan: bool,
    pub applying: bool,
    pub status: Status,
    pub notice: Option<Notice>,
    pub imported: Option<ImportOutcome>,
    pub can_import: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub text: String,
    pub is_error: bool,
}

impl View {
    pub fn compatible(&self, a: Id, b: Id) -> Result<(), zzzvpn_core::server::RouteError> {
        use zzzvpn_core::server::RouteError;
        let entry = self.rows.iter().find(|r| r.id == a).ok_or(RouteError::MissingEntry)?;
        let exit = self.rows.iter().find(|r| r.id == b).ok_or(RouteError::MissingExit)?;
        entry.hop.check(exit.hop)
    }
    pub fn split(&self) -> bool {
        self.status.phase == Phase::Connected && (self.status.active_direct || self.status.active_lan == Some(true))
    }
    pub fn double_action(&self) -> Action {
        let b = self.selected().map(|r| r.id);
        if let Some((a, saved)) = self.saved_pair
            && Some(saved) == b
            && self.compatible(a, saved).is_ok()
        {
            Action::Pair(a, saved)
        } else {
            Action::Draft(None, b)
        }
    }

    pub fn manual_title(&self) -> &str {
        self.manual_name.as_deref().unwrap_or("Мои серверы")
    }
    pub fn source(&self, row: &Row) -> &str {
        self.groups.iter().find(|g| Some(g.id) == row.subscription).map_or(self.manual_title(), |g| g.name.as_str())
    }
    pub fn selected(&self) -> Option<&Row> {
        self.rows.iter().find(|row| row.is_selected)
    }
    pub fn entry_row(&self) -> Option<&Row> {
        self.rows.iter().find(|row| self.entry == Some(row.id))
    }
}
pub type SharedView = Arc<Mutex<Arc<View>>>;

/// Only send a full routing library entry when the confirmed selection, LAN
/// policy or adapter changed. Never rehash a large GeoSite database per poll.
#[derive(Default)]
struct DirectSync {
    stamp: Option<(u64, Option<zzzvpn_core::routing::Stamp>)>,
    retry: Option<(Instant, Mode, bool)>,
}
impl DirectSync {
    fn request(&mut self, profile: &Profile, revision: u64, status: &Status, now: Instant) -> Option<Request> {
        if status.protection.mode() != Some(KillSwitch::Routed)
            || !matches!(status.phase, Phase::Disconnected | Phase::Failed)
        {
            return None;
        }
        let library = &profile.routing;
        let mode = profile.mode;
        let bypass_lan = profile.bypass_lan;
        if self.stamp.as_ref().is_none_or(|(r, _)| *r != revision) {
            let stamp = library
                .enabled
                .and_then(|id| library.get(id))
                .filter(|s| s.bundle.model.explicit_direct())
                .map(|s| s.stamp());
            self.stamp = Some((revision, stamp));
            self.retry = None;
        }
        let wanted = self.stamp.as_ref()?.1.as_ref();
        if wanted == status.direct_access.as_ref()
            && (wanted.is_none() || (status.direct_mode == Some(mode) && status.direct_lan == Some(bypass_lan)))
        {
            self.retry = None;
            return None;
        }
        if self.retry.is_some_and(|(next, m, l)| now < next && m == mode && l == bypass_lan) {
            return None;
        }
        self.retry = Some((now + Duration::from_secs(12), mode, bypass_lan));
        let routing = wanted.and_then(|_| library.selected()).map(Box::new);
        Some(Request::DirectAccess { mode, bypass_lan, routing })
    }
}

struct Controller {
    // While an existing single route stays online, a new pair is only a draft.
    staged_exit: Option<Id>,
    route_result: Option<(u64, Result<(), String>)>,
    sender: Sender<Action>,
    profile: Profile,
    storage: Option<Storage>,
    service: Service,
    service_failures: u32,
    direct_sync: DirectSync,
    route_epoch: u64,
    mode_epoch: u64,
    applying: bool,
    status: Status,
    notice: Option<Notice>,
    imported: Option<ImportOutcome>,
    importing: Option<ImportBatch>,
    revision: u64,
    transfers: Transfers,
    auto: Option<Retry>,
    startup_failed: bool,
    clock: crate::clock::HomeClock,
    clock_explained: bool,
    stopped: bool,
}

/// Запускает поток управления. `repaint` вызывается, когда меняется содержимое окна.
pub fn start(repaint: impl Fn() + Send + 'static, auto_connect: bool) -> (Sender<Action>, SharedView) {
    let (sender, receiver) = channel();
    let view = SharedView::default();
    let (storage, profile, notice) = match Storage::open().and_then(|store| {
        let profile = store.load_or_empty()?;
        Ok((store, profile))
    }) {
        Ok((store, profile)) => (Some(store), profile, None),
        Err(_) => (
            None,
            Profile::default(),
            Some(Notice {
                text:
                    "Не удалось открыть хранилище серверов. Исходный файл сохранён. Проверьте учётную запись Windows."
                        .into(),
                is_error: true,
            }),
        ),
    };
    let controller = Controller {
        staged_exit: None,
        sender: sender.clone(),
        profile,
        storage,
        service: Service::default(),
        service_failures: 0,
        direct_sync: DirectSync::default(),
        route_epoch: 0,
        mode_epoch: 0,
        applying: false,
        status: Status::default(),
        notice,
        imported: None,
        importing: None,
        revision: 1,
        transfers: Default::default(),
        auto: auto_connect.then(|| Retry::new(Instant::now())),
        startup_failed: false,
        clock: Default::default(),
        clock_explained: false,
        route_result: None,
        stopped: false,
    };
    let shared = Arc::clone(&view);
    thread::spawn(move || controller.run(&receiver, &shared, &repaint));
    (sender, view)
}

pub fn read(view: &SharedView) -> Arc<View> {
    view.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

impl Controller {
    fn run(mut self, receiver: &Receiver<Action>, shared: &SharedView, repaint: &dyn Fn()) {
        self.refresh_status();
        loop {
            self.settle_draft();
            self.autostart();
            self.refresh_due(SystemTime::now());
            self.publish(shared, repaint);
            let delay = if matches!(self.status.phase, Phase::Connecting | Phase::Disconnecting)
                || self.status.measurement.as_ref().is_some_and(|p| !p.finished)
            {
                BUSY_POLL
            } else {
                CALM_POLL
            };
            match receiver.recv_timeout(delay) {
                Ok(Action::Shutdown) => {
                    self.auto = None;
                    if self.status.phase.is_active()
                        || self.status.direct_access.is_some()
                        || self.status.clock.state.needs_display()
                        || self.clock.awaiting_restore()
                    {
                        self.send(&Request::Disconnect);
                        let deadline = Instant::now() + Duration::from_secs(22);
                        while Instant::now() < deadline
                            && (self.status.clock.state.needs_display()
                                || self.status.phase == Phase::Disconnecting
                                || self.clock.awaiting_restore())
                        {
                            thread::sleep(Duration::from_millis(100));
                            self.send(&Request::Status);
                        }
                    }
                    self.clock = Default::default();
                    self.settle_draft();
                    self.stopped = true;
                    self.publish(shared, repaint);
                    return;
                }
                Ok(action) => self.handle(action),
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.refresh_status();
        }
    }
    /// Keep the persisted schedule across process launches. A delayed service,
    /// sign-in or a blocked route must not count as a provider failure.
    fn refresh_due(&mut self, now: SystemTime) {
        if self.auto.is_none() && subscription_port(&self.status).is_ok() {
            self.update(self.profile.due_subscriptions(now));
        }
    }

    fn autostart(&mut self) {
        if zzzvpn_core::installed::removing() {
            self.auto = None;
            return;
        }
        let Some(retry) = self.auto.as_mut() else { return };
        let ready = self.service_failures == 0
            && self.status.protection != Protection::Unknown
            && crate::login::adapter_ready();
        let decision = retry.next(Instant::now(), self.profile.route().is_ok(), ready, self.status.phase);
        match decision {
            Step::Wait => return,
            Step::Connect => {
                self.connect();
                return;
            }
            Step::Done => {}
            Step::Missing => {
                self.startup_failed = true;
                self.fail("Маршрут неполный. Выберите недостающий сервер.");
            }
            Step::Exhausted => {
                self.startup_failed = true;
                self.fail("Автоподключение остановлено. Проверьте сеть и службу, затем повторите.");
            }
        }
        self.auto = None;
    }
    fn handle(&mut self, action: Action) {
        if matches!(action, Action::Draft(..) | Action::Pair(..) | Action::Single | Action::Select(_)) {
            self.route_epoch = self.route_epoch.wrapping_add(1);
        }
        if matches!(
            action,
            Action::Toggle
                | Action::Select(_)
                | Action::SetMode(_)
                | Action::SetLan(_)
                | Action::Draft(..)
                | Action::Pair(..)
                | Action::Single
                | Action::RemoveServer(_)
                | Action::RemoveSubscription(_)
                | Action::Add(..)
                | Action::AddConfigs(..)
                | Action::ImportPrevious
        ) {
            self.startup_failed = false;
            if let Some(mut pending) = self.auto.take() {
                pending.cancel();
                if matches!(action, Action::Toggle) && !self.status.phase.is_active() {
                    self.notice = Some(Notice {
                        text: "Автоподключение отменено".into(), is_error: false
                    });
                    return;
                }
            }
        }
        if !matches!(action, Action::Downloaded(_)) {
            self.notice = None;
        }
        match action {
            Action::Shutdown => {}
            #[cfg(any(test, feature = "demo-only"))]
            Action::Simulate(_) => {}
            Action::Measure(token, role, ids) => {
                let mut wanted: std::collections::BTreeSet<_> = ids.iter().copied().collect();
                if let Some(fixed) = role.fixed() {
                    wanted.insert(fixed);
                }
                let nodes = self
                    .profile
                    .entries()
                    .iter()
                    .filter(|e| {
                        wanted.contains(&e.id)
                            && serde_json::to_vec(&e.server).is_ok_and(|bytes| bytes.len() <= 16 << 10)
                    })
                    .map(|e| Node { id: e.id, server: e.server.clone() })
                    .collect();
                self.send(&Request::Measure { batch: Batch { token, role, ids, nodes } });
            }
            Action::CancelMeasure(token) => self.send(&Request::CancelMeasure { token }),
            Action::AutoZone(enabled) => self.auto_zone(enabled),
            Action::Reveal(what, reply) => {
                let value = match what {
                    Reveal::Subscription(id) => {
                        self.profile.subscriptions().iter().find(|s| s.id == id).map(|s| s.url.clone())
                    }
                    Reveal::Server(id) => self
                        .profile
                        .get(id)
                        .filter(|e| e.subscription.is_none())
                        .map(|e| e.server.endpoint().0)
                        .filter(|host| zzzvpn_core::server::valid_host(host)),
                };
                if let Some(value) = value {
                    let _ = reply.send(zeroize::Zeroizing::new(value));
                } else {
                    self.fail("Адрес недоступен.");
                }
            }
            Action::Draft(a, b) => self.draft(a, b),
            Action::Routing(ticket, next) => {
                let result = self.change_routing(*next);
                self.route_result = Some((ticket, result));
            }
            Action::SetLan(value) => {
                if let Some(profile) = self.profile.routing.selected()
                    && let Err(reason) = Plan::compile(
                        &profile.bundle,
                        Policy {
                            allow_lan: value,
                            kill_switch: self.status.protection.mode().unwrap_or(KillSwitch::Strict),
                        },
                    )
                {
                    self.fail(&reason);
                    return;
                }
                self.change(|profile| profile.bypass_lan = value);
            }
            Action::SetProtection(mode) => {
                if mode == KillSwitch::Strict
                    && self
                        .profile
                        .routing
                        .enabled
                        .and_then(|id| self.profile.routing.get(id))
                        .is_some_and(|p| p.bundle.model.has_direct())
                {
                    self.fail("Сначала отключите профиль с прямыми правилами или выберите «С маршрутизацией».");
                    return;
                }
                if self.applying || self.status.protection.mode().is_none_or(|active| active == mode) {
                    return;
                }
                self.applying = true;
                let sender = self.sender.clone();
                thread::spawn(move || {
                    let res = crate::elevation::run(match mode {
                        KillSwitch::Off => "--protection-off",
                        KillSwitch::Strict => "--protection-on",
                        KillSwitch::Routed => "--protection-routed",
                    });
                    let result = match res {
                        Ok(0) => Ok(()),
                        Err(e) if e.raw_os_error() == Some(1223) => Err("Изменение отменено в окне Windows"),
                        _ => Err("Служба не подтвердила изменение защиты. Проверьте диагностику."),
                    };
                    let _ = sender.send(Action::PolicyFinished(result));
                });
            }
            Action::PolicyFinished(result) => {
                self.applying = false;
                if let Err(message) = result {
                    self.fail(message);
                }
            }
            Action::ImportPrevious => {
                if !self.profile.entries().is_empty()
                    || !self.profile.subscriptions().is_empty()
                    || self.status.phase.is_active()
                {
                    return;
                }
                match self.storage.as_ref().and_then(|store| store.import_previous().ok()) {
                    Some(profile) => {
                        self.revision = self.revision.wrapping_add(1);
                        self.profile = profile;
                        self.notice = Some(Notice {
                            text: "Профиль скопирован. Перед подключением отключите прежний VPN.".into(),
                            is_error: false,
                        });
                    }
                    None => self.fail("Не удалось скопировать профиль. Проверьте учётную запись Windows."),
                }
            }
            Action::Toggle => match self.status.phase {
                Phase::Connecting | Phase::Connected => self.send(&Request::Disconnect),
                Phase::Disconnected | Phase::Failed => self.connect(),
                Phase::Disconnecting => {}
            },
            Action::Select(id) if self.staged_exit.is_some() => self.draft(None, Some(id)),
            Action::Select(id) => {
                if self.profile.double
                    && let Some(a) = self.profile.entry
                {
                    self.choose(a, id);
                } else {
                    self.change(|profile| profile.select(id));
                }
            }
            Action::Pair(a, b) => self.choose(a, b),
            Action::Single => {
                let staged = self.staged_exit.take();
                self.change(|p| {
                    p.single();
                    if let Some(b) = staged {
                        p.select(b);
                    }
                });
            }
            Action::Client(id, client) => {
                if let Some(s) = self.profile.subscriptions().iter().find(|s| s.id == id) {
                    self.transfers.current.remove(&s.url);
                }
                self.profile.set_client(id, client);
                self.save();
            }
            Action::Rename(id, name) => {
                self.profile.rename(id, name);
                self.save();
            }
            Action::RenameManual(id, name) => {
                let old = self.profile.manual_alias(id).map(str::to_owned);
                if !self.profile.rename_manual(id, name) {
                    self.fail("Не удалось переименовать. Проверьте название и наличие сервера.");
                } else if self.persist() {
                    self.revision = self.revision.wrapping_add(1);
                } else {
                    self.profile.rename_manual(id, old);
                    self.fail(NOT_SAVED);
                }
            }
            Action::MoveGroup(id, before) => {
                if self.profile.move_subscription(id, before) {
                    self.save();
                }
            }
            Action::Refresh(id, client) => {
                if let Some(sub) = self.profile.subscriptions().iter().find(|s| s.id == id)
                    && let Some((_, in_flight)) = self.transfers.current.get(&sub.url)
                    && client.is_none_or(|value| value == *in_flight)
                {
                    return;
                }
                if let Some(value) = client {
                    self.profile.set_client(id, value);
                    self.save();
                }
                if let Some(s) = self.profile.subscriptions().iter().find(|s| s.id == id) {
                    self.download(s.url.clone(), Some(id), s.client);
                }
            }
            Action::SetMode(mode) => {
                self.change(|profile| profile.mode = mode);
                self.mode_epoch = self.mode_epoch.wrapping_add(1);
            }
            Action::Add(text, client, op) => self.add_clipboard_text(&zeroize::Zeroizing::new(text), client, op),
            Action::AddConfigs(files, op) => match crate::config_import::read_files(&files) {
                Ok(import) => self.add(Ok(import), Client::Standard, op),
                Err(message) => self.imported = Some(ImportOutcome { id: op, error: Some(message) }),
            },
            Action::RemoveServer(id) => {
                self.change(|profile| profile.remove_server(id));
            }
            Action::RemoveSubscription(id) => {
                if let Some(s) = self.profile.subscriptions().iter().find(|s| s.id == id) {
                    self.transfers.current.remove(&s.url);
                }
                self.change(|p| p.remove_subscription(id));
            }
            Action::Downloaded(download) => self.finish_download(download),
        }
    }

    fn add_clipboard_text(&mut self, text: &str, client: Client, op: u64) {
        if zzzvpn_core::routing::looks_like(text) {
            self.imported = Some(ImportOutcome { id: op, error: Some(ROUTE_OFFER.into()) });
            return;
        }
        self.add(import::recognize(text), client, op);
    }
    fn choose(&mut self, a: Id, b: Id) {
        let (Some(entry), Some(exit)) = (self.profile.get(a), self.profile.get(b)) else {
            self.fail("Список обновился. Выберите сервер заново.");
            return;
        };
        if let Err(e) = zzzvpn_core::server::Route::check(&entry.server, &exit.server) {
            self.fail(&e.to_string());
            return;
        }
        self.staged_exit = None;
        self.change(|profile| {
            let _ = profile.set_pair(a, b);
        });
    }
    /// Меняет список или режим. Если VPN включён, он сразу переключается на новый выбор,
    /// а прошлая ошибка к новому выбору уже не относится.
    /// Return whether the profile was saved. A separate connection warning
    /// (e.g. the selected endpoint was removed) is not an import failure.
    fn change(&mut self, change: impl FnOnce(&mut Profile)) -> bool {
        let choice = |profile: &Profile| (profile.route().ok(), profile.mode, profile.bypass_lan);
        let before = choice(&self.profile);
        change(&mut self.profile);
        if self.staged_exit.is_some_and(|id| self.profile.get(id).is_none()) {
            self.staged_exit = self.profile.selected().map(|e| e.id);
        }
        let saved = self.save();
        let after = choice(&self.profile);
        if before == after
            || (before.1 == after.1
                && before.2 == after.2
                && matches!((&before.0,&after.0),(Some(a),Some(b)) if a.exit().options()==b.exit().options()&&a.via().map(|s|s.options())==b.via().map(|s|s.options())))
        {
            return saved;
        }
        if saved && after.0.is_none() && before.0.is_some() {
            self.fail("Выбранный узел удалён или неоднозначен. Выберите замену.");
        }
        match self.status.phase {
            Phase::Connecting | Phase::Connected if after.0.is_some() => self.connect(),
            Phase::Connecting | Phase::Connected | Phase::Failed => self.send(&Request::Disconnect),
            Phase::Disconnected | Phase::Disconnecting => {}
        }
        saved
    }

    fn service_plan(&mut self, selection: Option<Selection>) -> Result<(), String> {
        let expected = selection.as_ref().map(Selection::stamp);
        let status = self
            .service
            .request(&Request::ApplyRouting { routing: selection.map(Box::new) })
            .map_err(|_| "Служба не ответила. Выбор профиля не сохранён.")?;
        if let Some(reason) = status.routing_error {
            return Err(reason);
        }
        if status.phase != Phase::Connected || status.active_routing != expected {
            return Err("Подтверждение маршрутизации не совпало с запросом.".into());
        }
        self.status = status;
        Ok(())
    }
    fn auto_zone(&mut self, enabled: bool) {
        if matches!(self.status.phase, Phase::Connecting | Phase::Disconnecting) {
            self.fail("Дождитесь завершения смены подключения.");
            return;
        }
        let previous = self.profile.auto_zone;
        let live = self.status.phase == Phase::Connected;
        if live {
            self.send(&Request::SetAutoZone { enabled });
            if self.status.active_auto_zone != Some(enabled) {
                self.fail("Служба не подтвердила настройку часового пояса.");
                return;
            }
        }
        self.profile.auto_zone = enabled;
        if !self.persist() {
            self.profile.auto_zone = previous;
            if live {
                self.send(&Request::SetAutoZone { enabled: previous });
            }
            self.fail("Не удалось сохранить настройку часового пояса.");
        }
    }

    fn draft(&mut self, a: Option<Id>, b: Option<Id>) {
        if let (Some(a), Some(b)) = (a, b) {
            self.choose(a, b);
            return;
        }
        if self.status.phase.is_active() {
            if !self.profile.double && a.is_none() && b.is_some_and(|id| self.profile.get(id).is_some()) {
                self.staged_exit = b;
                self.save();
            }
            return;
        }
        if let Err(e) = self.profile.draft(a, b) {
            self.fail(&e.to_string());
            return;
        }
        self.save();
    }

    fn settle_draft(&mut self) {
        if self.status.phase.is_active() || self.status.phase == Phase::Disconnecting {
            return;
        }
        if let Some(b) = self.staged_exit.take() {
            self.draft(None, self.profile.get(b).map(|row| row.id));
        }
    }
    fn change_routing(&mut self, mut next: Library) -> Result<(), String> {
        if self.applying || matches!(self.status.phase, Phase::Connecting | Phase::Disconnecting) {
            return Err("Дождитесь завершения смены подключения.".into());
        }
        let current = self.profile.routing.selected();
        let wanted = next.selected();
        let switching = current != wanted;
        if switching && let Some(s) = &wanted {
            let plan = Plan::compile(
                &s.bundle,
                Policy {
                    allow_lan: self.profile.bypass_lan,
                    kill_switch: self.status.protection.mode().unwrap_or(KillSwitch::Strict),
                },
            )?;
            if let Ok(route) = self.profile.route() {
                plan.check_route(&route)?;
            }
        }
        let live = switching && self.status.phase == Phase::Connected;
        if live {
            self.service_plan(wanted)?;
        }
        if switching {
            next.stage(&self.profile.routing, live);
        }
        let previous = std::mem::replace(&mut self.profile.routing, next);
        if !self.persist() {
            self.profile.routing = previous;
            if live {
                self.service_plan(current)?;
            }
            return Err("Не удалось сохранить зашифрованные профили.".into());
        }
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
    fn connect(&mut self) {
        match self.profile.route() {
            Ok(route) => {
                let mode = self.profile.mode;
                let bypass_lan = self.profile.bypass_lan;
                let routing = self.profile.routing.selected().map(Box::new);
                if self.profile.routing.enabled.is_some() && routing.is_none() {
                    self.fail("Установленный профиль не найден. Проверьте маршрутизацию.");
                    return;
                }
                let mut size = 0usize;
                let catalog = self
                    .profile
                    .entries()
                    .iter()
                    .take(probe::CAP)
                    .filter_map(|e| {
                        let len = serde_json::to_vec(&e.server).ok()?.len();
                        if size + len > 2 << 20 || len > 16 << 10 {
                            return None;
                        }
                        size += len;
                        Some(Node { id: e.id, server: e.server.clone() })
                    })
                    .collect();
                self.send(&Request::ConnectConfigured {
                    mode,
                    bypass_lan,
                    route,
                    routing,
                    catalog,
                    auto_zone: self.profile.auto_zone,
                });
            }
            Err(err) => {
                if self.profile.entries().is_empty() {
                    self.fail(NO_SERVERS)
                } else {
                    self.fail(&err.to_string())
                }
            }
        }
    }
    fn add(&mut self, import: Result<import::Import, ImportError>, client: Client, id: u64) {
        let mut batch = ImportBatch { id, ..Default::default() };
        self.imported = None;
        match import {
            Err(error) => batch.error = Some(error.to_string()),
            Ok(import) => {
                if !import.servers.is_empty() {
                    let preserve =
                        self.status.phase.is_active().then(|| self.profile.selected().map(|r| r.id)).flatten();
                    self.change(|profile| {
                        profile.add_servers(import.servers);
                        if let Some(id) = preserve {
                            profile.select(id);
                        }
                    });
                    if let Some(n) = &self.notice
                        && n.is_error
                    {
                        batch.error = Some(n.text.clone());
                    }
                }
                let mut unique = std::collections::HashSet::new();
                for url in import.subscriptions {
                    if !unique.insert(url.clone()) {
                        continue;
                    }
                    let existing = self.profile.subscriptions().iter().find(|s| s.url == url).map(|s| s.id);
                    if let Some((ticket, in_flight)) = self.transfers.current.get(&url)
                        && *in_flight == client
                    {
                        batch.outstanding.insert(*ticket);
                        continue;
                    }
                    // A re-import is a trial. Commit the new client with the first
                    // usable reply, preserving a working subscription on failure.
                    batch.outstanding.insert(self.download(url, existing, client));
                }
            }
        }
        if !batch.outstanding.is_empty() {
            self.notice = Some(Notice { text: LOADING.into(), is_error: false });
        }
        self.importing = Some(batch);
        self.complete_import();
    }
    fn complete_import(&mut self) {
        if self.importing.as_ref().is_some_and(|b| b.outstanding.is_empty()) {
            let batch = self.importing.take().unwrap();
            self.imported = Some(ImportOutcome { id: batch.id, error: batch.error });
        }
    }
    fn update(&mut self, subscriptions: Vec<(Id, String)>) {
        for (id, url) in subscriptions {
            if !self.transfers.current.contains_key(&url)
                && let Some(s) = self.profile.subscriptions().iter().find(|s| s.id == id)
            {
                self.download(url, Some(id), s.client);
            }
        }
    }
    fn download(&mut self, url: String, existing: Option<Id>, client: Client) -> u64 {
        let ticket = self.transfers.begin(&url, client);
        let sender = self.sender.clone();
        let transport = subscription_port(&self.status);
        thread::spawn(move || {
            let result = transport.and_then(|port| {
                let agent = http::agent(port, DOWNLOAD_TIMEOUT, &client.agent());
                let page = http::fetch(&agent, &url, subscription::INTERVAL_HEADER).map_err(|e| match e {
                    http::FetchError::Auth => "Провайдер требует авторизацию или отклонил запрос",
                    http::FetchError::TooLarge => "Слишком большой ответ провайдера",
                    http::FetchError::Unavailable => NOT_LOADED,
                })?;
                parse_reply(&page.body, &page.fields, client, existing.is_none())
            });
            let _ = sender.send(Action::Downloaded(Download { url, existing, client, ticket, result }));
        });
        ticket
    }
    fn finish_download(&mut self, d: Download) {
        let belongs = self.importing.as_mut().is_some_and(|b| b.outstanding.remove(&d.ticket));
        let current = self.transfers.accept(&d.url, d.ticket, d.client)
            && d.existing.is_none_or(|id| self.profile.subscriptions().iter().any(|s| s.id == id && s.url == d.url));
        let result = if current {
            self.apply_download(d)
        } else {
            Err("Настройки изменились. Повторите добавление.")
        };
        if belongs {
            if let Err(error) = result
                && let Some(batch) = &mut self.importing
            {
                batch.error = Some(error.into());
            }
            self.complete_import();
        }
    }

    fn apply_download(&mut self, d: Download) -> Result<(), &'static str> {
        let now = SystemTime::now();
        self.notice = None;
        match d.result {
            Ok(feed) => {
                self.notice = Some(Notice {
                    text: if d.existing.is_some() {
                        "Подписка обновлена"
                    } else {
                        "Подписка добавлена"
                    }
                    .into(),
                    is_error: false,
                });
                let saved = self.change(|p| {
                    p.apply_feed(d.url, feed, d.client, now);
                });
                if saved { Ok(()) } else { Err(NOT_SAVED) }
            }
            Err(reason) => {
                if let Some(id) = d.existing
                    && self.profile.subscriptions().iter().any(|s| s.id == id && s.client == d.client)
                {
                    self.profile.postpone_update(id, now);
                    self.save();
                }
                self.fail(reason);
                Err(reason)
            }
        }
    }
    /// The active single connection may still be serving traffic while a
    /// second hop is being chosen. Persist the requested mode even then, so
    /// an interrupted edit cannot autostart a single connection next login.
    fn persist(&self) -> bool {
        let Some(store) = &self.storage else {
            return false;
        };
        if let Some(b) = self.staged_exit {
            let mut draft = self.profile.clone();
            return draft.draft(None, Some(b)).is_ok() && store.save(&draft).is_ok();
        }
        store.save(&self.profile).is_ok()
    }
    fn save(&mut self) -> bool {
        self.revision = self.revision.wrapping_add(1);
        let saved = self.persist();
        if !saved {
            self.fail(NOT_SAVED);
        }
        saved
    }

    fn fail(&mut self, text: &str) {
        self.notice = Some(Notice { text: text.into(), is_error: true });
    }

    fn sync_direct(&mut self) {
        if self.applying
            || self.stopped
            || self.service_failures != 0
            || self.status.protection.mode() != Some(KillSwitch::Routed)
            || !matches!(self.status.phase, Phase::Disconnected | Phase::Failed)
        {
            self.direct_sync.retry = None;
            return;
        }
        let Some(request) = self.direct_sync.request(&self.profile, self.revision, &self.status, Instant::now()) else {
            return;
        };
        self.send(&request);
    }

    fn refresh_status(&mut self) {
        let request = if self.service_failures > 0 && self.clock.awaiting_restore() {
            Request::Status
        } else {
            self.clock.poll(&self.status.clock)
        };
        self.send(&request);
        self.sync_direct();
    }

    fn sync_recovered_route(&mut self, route: zzzvpn_core::ipc::RecoveredRoute) -> bool {
        if self.profile.double != route.entry.is_some() || self.profile.get(route.exit).is_none() {
            return false;
        }
        if let Some(a) = route.entry {
            if self.profile.set_pair(a, route.exit).is_err() {
                return false;
            }
        } else {
            self.profile.select(route.exit);
        }
        self.route_epoch = self.route_epoch.wrapping_add(1);
        self.save();
        self.fail("Новый сервер не ответил. Служба вернула последний рабочий маршрут и перепроверяет выход.");
        true
    }
    fn send(&mut self, request: &Request) {
        match self.service.request(request) {
            Ok(mut status) => {
                if let Some(reason) = status.routing_error.take() {
                    if matches!(request, Request::DirectAccess { .. }) {
                        self.status = status;
                    }
                    if matches!(request, Request::ConnectConfigured { .. }) && self.profile.routing.rollback() {
                        self.auto = None;
                        self.save();
                    }
                    self.fail(&reason);
                    return;
                }
                if status.phase == Phase::Failed
                    && status.message.as_deref().is_some_and(|m| m.contains("Проверьте интернет"))
                    && crate::service::no_network()
                {
                    status.message =
                        Some("Windows не видит подключения к интернету. Проверьте Wi-Fi или сетевой кабель.".into());
                }
                if status.phase == Phase::Connected
                    && status.recovered_route != self.status.recovered_route
                    && let Some(route) = status.recovered_route
                    && !self.sync_recovered_route(route)
                {
                    self.send(&Request::Disconnect);
                    self.fail("Прежний маршрут больше недоступен. Выберите сервер заново.");
                    return;
                }
                if status.phase == Phase::Connected
                    && (status.active_mode != Some(self.profile.mode)
                        || status.active_lan != Some(self.profile.bypass_lan)
                        || status.active_double != self.profile.double)
                {
                    status = Status {
                        phase: Phase::Failed,
                        protection: Protection::Unknown,
                        message: Some("Служба не подтвердила режим соединения. Обновите клиент и службу.".into()),
                        ..Default::default()
                    };
                }
                self.service_failures = 0;
                if status.phase == Phase::Failed && status.routing_rejected && self.profile.routing.rollback() {
                    self.auto = None;
                    self.save();
                    self.fail("Профиль не подтверждён. Возвращён прежний выбор. Проверьте правила перед подключением.");
                }
                if status.phase == Phase::Connected && self.profile.routing.confirm(status.active_routing.as_ref()) {
                    self.save();
                }
                if status.phase == Phase::Connected {
                    if status.clock.zone != self.status.clock.zone
                        && let Some(reason) = status.clock.zone.reason()
                    {
                        self.fail(reason);
                    } else if !self.clock_explained
                        && status.clock.state == zzzvpn_core::ipc::ClockState::InApp
                        && status.clock.zone == zzzvpn_core::ipc::ZoneResult::Applied
                    {
                        self.clock_explained = true;
                        self.notice = Some(Notice {
                            text: "Панель Windows может показывать время выхода. Домашнее время — в клиенте и трее."
                                .into(),
                            is_error: false,
                        });
                    }
                }
                self.status = status;
            }
            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
                if matches!(request, Request::DirectAccess { routing: Some(_), .. }) {
                    // A too-large replacement must never leave the old list open.
                    self.send(&Request::DirectAccess {
                        mode: self.profile.mode,
                        bypass_lan: self.profile.bypass_lan,
                        routing: None,
                    });
                    self.fail("Профиль слишком большой для службы. Прямые правила не открыты.");
                } else {
                    self.fail("Данные команды слишком велики. Текущий маршрут сохранён.");
                }
            }
            Err(_) => {
                self.status.protection = Protection::Unknown;
                let crashed = self.status.phase.is_active();
                if crashed {
                    self.fail(SERVICE_CRASHED);
                    self.status = Status { timezone: self.status.timezone.clone(), ..Default::default() };
                }
                self.service_failures = self.service_failures.saturating_add(1);
                if crashed || self.service_failures >= SERVICE_FAILURES || !matches!(request, Request::Status) {
                    self.status = Status {
                        phase: Phase::Failed,
                        message: Some(if crashed { SERVICE_CRASHED } else { SERVICE_MISSING }.into()),
                        ..Default::default()
                    };
                }
            }
        }
    }

    fn publish(&self, shared: &SharedView, repaint: &dyn Fn()) {
        let selected = self.staged_exit.or_else(|| self.profile.selected().map(|entry| entry.id));
        let mut endpoints = HashMap::new();
        let previous = read(shared);
        let mut titles = HashMap::<String, usize>::new();
        for sub in self.profile.subscriptions() {
            *titles.entry(sub.title()).or_default() += 1;
        }
        let view = View {
            saved_pair: self.profile.matching_pair(),
            manual_name: self.profile.manual_alias(None).and_then(subscription::safe_title),
            auto_zone: self.profile.auto_zone,
            staging: self.staged_exit.is_some(),
            routing: if previous.revision == self.revision {
                previous.routing.clone()
            } else {
                Arc::new(self.profile.routing.clone())
            },
            route_result: self.route_result.clone(),
            revision: self.revision,
            route_epoch: self.route_epoch,
            double: self.profile.double || self.staged_exit.is_some(),
            entry: self.profile.entry,
            auto_pending: self.auto.is_some(),
            startup_failed: self.startup_failed,
            stopped: self.stopped,
            groups: self
                .profile
                .subscriptions()
                .iter()
                .map(|s| Group {
                    id: s.id,
                    name: {
                        let name =
                            subscription::safe_title(&s.title()).unwrap_or_else(|| format!("Подписка №{}", s.id));
                        if titles.get(&name).copied().unwrap_or_default() > 1 {
                            format!("№{} · {name}", s.id)
                        } else {
                            name
                        }
                    },
                    alias: s.alias.as_deref().and_then(subscription::safe_title),
                    client: s.client,
                    info: s.info.clone(),
                    updated: s.updated,
                    failed: s.failed,
                    loading: self.transfers.current.contains_key(&s.url),
                })
                .collect(),
            rows: if previous.revision == self.revision {
                Arc::clone(&previous.rows)
            } else {
                Arc::new(
                    self.profile
                        .entries()
                        .iter()
                        .map(|entry| Row {
                            id: entry.id,
                            name: entry
                                .manual_alias()
                                .and_then(subscription::safe_title)
                                .unwrap_or_else(|| safe_server_caption(&entry.server)),
                            country: entry
                                .manual_alias()
                                .and_then(zzzvpn_core::country::code)
                                .or_else(|| zzzvpn_core::country::code(entry.server.name()))
                                .unwrap_or(""),
                            hop: {
                                let next = endpoints.len() as u64 + 1;
                                zzzvpn_core::server::Hop::from_server(
                                    &entry.server,
                                    *endpoints.entry(entry.server.endpoint()).or_insert(next),
                                )
                            },
                            version: probe::version(&entry.server),
                            details: entry.server.details(),
                            subscription: entry.subscription,
                            is_selected: selected == Some(entry.id),
                        })
                        .collect(),
                )
            },
            mode: self.profile.mode,
            mode_epoch: self.mode_epoch,
            bypass_lan: self.profile.bypass_lan,
            applying: self.applying,
            status: self.status.clone(),
            notice: self.notice.clone(),
            imported: self.imported.clone(),
            can_import: self.profile.entries().is_empty()
                && self.profile.subscriptions().is_empty()
                && self.storage.as_ref().is_some_and(Storage::can_import),
        };
        let mut current = shared.lock().unwrap_or_else(PoisonError::into_inner);
        if **current != view {
            *current = Arc::new(view);
            drop(current);
            repaint();
        }
    }
}

fn safe_server_caption(node: &zzzvpn_core::server::Server) -> String {
    let name = node.name();
    if node.options().get("server").and_then(|v| v.as_str()).is_some_and(|address| name.eq_ignore_ascii_case(address)) {
        return "Сервер".into();
    }
    display_name(name)
}
/// Never expose addresses or secrets through a provider's label.
fn display_name(name: &str) -> String {
    subscription::safe_title(name).unwrap_or_else(|| "Сервер".into())
}
#[test]
fn captions_do_not_echo_links() {
    assert_eq!(display_name("https://example.invalid/synthetic"), "Сервер");
    assert_eq!(display_name("Token=synthetic"), "Сервер");
    for text in ["DE 192.0.2.1:8080", "host=2001:db8::1", "00000000-0000-4000-8000-000000000001"] {
        assert_eq!(display_name(text), "Сервер");
    }
    assert_eq!(display_name("🇩🇪 Frankfurt"), "🇩🇪 Frankfurt");
}

/// Never retry an active route via the plain network, including on failure.
pub fn subscription_port(status: &Status) -> Result<Option<u16>, &'static str> {
    match (status.phase, status.proxy_port, status.protection) {
        (Phase::Connected, Some(port), _) => Ok(Some(port)),
        (Phase::Disconnected, None, Protection::Off) => Ok(None),
        _ => Err("Обновление отложено до доступности безопасного маршрута"),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_download_cannot_overwrite_a_newer_result() {
        let mut queue = Transfers::default();
        let old = queue.begin("test", Client::Standard);
        let new = queue.begin("test", Client::Standard);
        assert!(!queue.accept("test", old, Client::Standard));
        assert!(!queue.accept("test", new, Client::Happ));
        assert!(queue.accept("test", new, Client::Standard));
        assert!(!queue.accept("test", old, Client::Standard));
        let next = queue.begin("test", Client::Standard);
        queue.current.remove("test");
        assert!(!queue.accept("test", next, Client::Standard));
    }
    #[test]
    fn no_fallback_on_active_failed_or_unknown_route() {
        for phase in [Phase::Connecting, Phase::Disconnecting, Phase::Failed, Phase::Connected] {
            assert!(subscription_port(&Status { phase, protection: Protection::Off, ..Default::default() }).is_err());
        }
        assert!(subscription_port(&Status::default()).is_err());
        assert_eq!(
            subscription_port(&Status {
                phase: Phase::Connected,
                active_double: true,
                proxy_port: Some(1080),
                ..Default::default()
            }),
            Ok(Some(1080))
        );
    }
}

#[cfg(feature = "ui-audit")]
#[path = "../../../tools/ui-audit/profile.rs"]
pub(crate) mod fixture_profile;

#[cfg(any(test, feature = "ui-audit"))]
fn test_controller() -> (Controller, Receiver<Action>) {
    let (sender, inbox) = channel();
    let c = Controller {
        staged_exit: None,
        sender,
        profile: Profile::default(),
        storage: None,
        service: Service::default(),
        service_failures: 0,
        direct_sync: DirectSync::default(),
        mode_epoch: 0,
        route_epoch: 0,
        applying: false,
        status: Status::default(),
        notice: None,
        imported: None,
        importing: None,
        revision: 1,
        transfers: Transfers::default(),
        auto: None,
        startup_failed: false,
        clock: Default::default(),
        clock_explained: false,
        route_result: None,
        stopped: false,
    };
    (c, inbox)
}

#[test]
fn reveal_personal_host_only_on_demand_and_without_credentials() {
    let (mut owner, inbox) = test_controller();
    for (authority, expected) in
        [("192.0.2.65", "192.0.2.65"), ("[2001:db8::1]", "2001:db8::1"), ("Example.INVALID.", "example.invalid")]
    {
        let link = format!("trojan://fake-credential@{authority}:443#Тест");
        let node = zzzvpn_core::link::parse(&link).unwrap();
        owner.profile.add_servers(vec![node]);
        let id = owner.profile.selected().unwrap().id;
        let (tx, rx) = channel();
        owner.handle(Action::Reveal(Reveal::Server(id), tx));
        assert_eq!(rx.recv().unwrap().as_str(), expected);
        let shared = SharedView::default();
        owner.publish(&shared, &|| {});
        let view = format!("{:?}", read(&shared));
        assert!(!view.contains(expected) && !view.contains("fake-credential"));
        let previous = owner.profile.clone();
        let epoch = owner.route_epoch;
        owner.handle(Action::RenameManual(Some(id), Some("Новое имя".into())));
        assert_eq!(owner.profile, previous); // unavailable storage must roll back a label
        assert_eq!(owner.route_epoch, epoch);
        assert!(owner.notice.as_ref().is_some_and(|n| n.is_error));
    }
    let body = "trojan://fixture@foreign.invalid:443#Из подписки";
    owner.profile.add_subscription(
        "https://feed.invalid".into(),
        subscription::parse(body).unwrap(),
        Duration::from_secs(3600),
        SystemTime::now(),
    );
    let foreign = owner.profile.entries().last().unwrap().id;
    let (tx, rx) = channel();
    owner.handle(Action::Reveal(Reveal::Server(foreign), tx));
    assert!(rx.recv().is_err());
    assert!(inbox.try_recv().is_err());
    for bad in ["u:p@a.invalid", "https://host.invalid", "key=foo", "host.invalid/view", "one\ntwo"] {
        assert!(!zzzvpn_core::server::valid_host(bad));
    }
}

#[test]
fn failed_trial_never_changes_a_working_profile_or_retries_as_another_client() {
    let (mut c, inbox) = test_controller();
    let url = "https://feed.invalid/trial";
    c.profile.add_subscription(
        url.into(),
        subscription::parse("trojan://test@example.invalid:443#Сервер").unwrap(),
        Duration::from_secs(3600),
        SystemTime::now(),
    );
    let before = c.profile.clone();
    c.handle(Action::Add(url.to_owned(), Client::Happ, 1));
    let Action::Downloaded(mut d) = inbox.recv_timeout(Duration::from_secs(2)).unwrap() else { panic!() };
    assert_eq!(d.client, Client::Happ);
    assert_eq!(c.profile, before);
    d.result = parse_reply(r#"{"outbounds":[{"protocol":"blackhole"}]}"#, &Default::default(), d.client, false);
    c.handle(Action::Downloaded(d));
    assert_eq!(c.imported.as_ref().unwrap().error.as_deref(), Some(HAPP_UNSUPPORTED));
    assert!(inbox.try_recv().is_err() && c.transfers.current.is_empty());
    assert_eq!(c.profile, before);
}

#[test]
fn subscription_lifecycle_keeps_agent_metadata_and_selection() {
    use zzzvpn_core::subscription::Client::{Happ, Standard};
    let (mut c, inbox) = test_controller();
    // With no confirmed service, no network request will be sent. Substitute the
    // provider response on the receive side to exercise the controller state machine.
    let receive = || {
        let Action::Downloaded(d) = inbox.recv_timeout(Duration::from_secs(2)).unwrap() else {
            panic!("unexpected action")
        };
        assert!(d.result.is_err());
        d
    };
    let feed = |name: &str| {
        subscription::parse_feed(&format!("#profile-title: Север\n#subscription-userinfo: upload=1; download=2; total=5\ntrojan://sample@{name}.invalid:443#Москва"),&Default::default()).unwrap()
    };
    c.add_clipboard_text("https://a.invalid/demo", Happ, 1);
    let mut first = receive();
    assert_eq!(first.client, Happ);
    assert_eq!(first.existing, None);
    first.result = Ok(feed("one"));
    c.handle(Action::Downloaded(first));
    c.handle(Action::Add("https://b.invalid/demo".into(), Standard, 2));
    let mut second = receive();
    assert_eq!(second.client, Standard);
    second.result = Ok(feed("two"));
    c.handle(Action::Downloaded(second));
    let a = c.profile.subscriptions()[0].id;
    let b = c.profile.subscriptions()[1].id;
    let left = c.profile.entries()[0].id;
    let right = c.profile.entries()[1].id;
    c.handle(Action::Pair(left, right));
    c.handle(Action::Rename(a, Some("Мой север".into())));
    c.handle(Action::Refresh(a, None));
    let stale = receive();
    assert_eq!(stale.client, Happ);
    c.handle(Action::Refresh(a, Some(Standard)));
    let failure = receive();
    assert_eq!(failure.client, Standard);
    c.handle(Action::Downloaded(stale));
    c.handle(Action::Downloaded(failure));
    assert_eq!(c.profile.subscriptions()[0].title(), "Мой север");
    assert!(c.profile.subscriptions()[0].failed);
    assert_eq!(c.profile.subscriptions()[0].info.used(), Some(3));
    c.handle(Action::Client(b, Happ));
    c.profile = serde_json::from_slice(&serde_json::to_vec(&c.profile).unwrap()).unwrap();
    let after = SystemTime::now() + Duration::from_secs(8 * 86400);
    c.update(c.profile.due_subscriptions(after));
    for _ in 0..2 {
        let download = receive();
        assert_eq!(download.client, if download.existing == Some(b) { Happ } else { Standard });
    }
    assert_eq!((c.profile.entry, c.profile.selected().unwrap().id), (Some(left), right));
    c.handle(Action::RemoveSubscription(a));
    assert_eq!(c.profile.subscriptions().len(), 1);
    assert_eq!(c.profile.selected().unwrap().id, right);
    assert!(c.profile.route().is_err());
}

#[cfg(test)]
#[path = "subscription_test.rs"]
mod subscription_test;

#[test]
fn routing_import_never_uses_subscription_parser_or_provider_agent() {
    let (mut c, inbox) = test_controller();
    for input in [
        include_str!("../../core/tests/fixtures/routing/HAPP/DEFAULT.JSON"),
        include_str!("../../core/tests/fixtures/routing/INCY/WHITELIST.DEEPLINK"),
        "https://github.com/hydraponique/roscomvpn-routing",
        "https://github.com/hydraponique/roscomvpn-routing/blob/main/HAPP/DEFAULT.JSON",
        "happ://routing/onadd/invalid",
    ] {
        for kind in [Client::Happ, Client::Standard] {
            c.handle(Action::Add(input.into(), kind, 9));
            assert_eq!(c.imported.as_ref().and_then(|op| op.error.as_deref()), Some(ROUTE_OFFER));
            assert!(c.profile.subscriptions().is_empty() && c.profile.entries().is_empty());
            assert!(inbox.try_recv().is_err());
        }
    }
}
#[test]
fn save_failure_does_not_replace_the_choice_or_touch_the_servers() {
    use zzzvpn_core::routing::load_with;
    let (mut c, _) = test_controller();
    let saved = c.profile.clone();
    let doc = r#"{"Name":"Другой профиль","RouteOrder":"block-proxy-direct","GlobalProxy":true,"DirectSites":["work.example"]}"#;
    let item = load_with(doc, None, |_, _| panic!("local profile cannot fetch")).unwrap();
    let mut library = Library::default();
    library.enabled = Some(library.install(item, None).unwrap());
    assert!(c.change_routing(library).is_err());
    assert_eq!(c.profile, saved);
    let name = "Выход с очень длинным названием в каталоге ".repeat(18) + "КОНЕЦ";
    assert!(display_name(&name).ends_with("КОНЕЦ"));
    assert_eq!(subscription::safe_title(&name).unwrap(), name);
}

#[test]
fn incomplete_pair_never_interrupts_active_single_or_connects_by_itself() {
    let (mut c, _) = test_controller();
    c.profile.add_servers(
        ["a", "b"]
            .into_iter()
            .map(|n| zzzvpn_core::link::parse(&format!("trojan://fake@{n}.invalid:443#lab")).unwrap())
            .collect(),
    );
    c.status.phase = Phase::Connected;
    c.handle(Action::Draft(None, Some(2)));
    assert_eq!(c.staged_exit, Some(2));
    assert_eq!(c.profile.selected().unwrap().id, 1);
    assert!(!c.profile.double);
    assert_eq!(c.status.phase, Phase::Connected);
    c.status.phase = Phase::Disconnected;
    c.settle_draft();
    assert_eq!(c.profile.selected().unwrap().id, 2);
    assert!(c.profile.route().is_err() && c.profile.double);
    c.handle(Action::Toggle);
    assert_eq!(c.status.phase, Phase::Disconnected);
    c.handle(Action::Pair(1, 2));
    assert!(c.profile.route().unwrap().is_double());
    c.handle(Action::Single);
    assert_eq!(c.profile.matching_pair(), Some((1, 2)));
}

#[test]
fn failed_write_reverts_clock_preference() {
    let (mut c, _) = test_controller();
    c.handle(Action::AutoZone(false));
    assert!(c.profile.auto_zone);
    assert!(c.notice.is_some_and(|n| n.is_error));
}

#[test]
fn staged_exit_is_saved_as_incomplete_without_changing_the_live_single() {
    let dir = std::env::temp_dir().join(format!(
        "ZZZvpn-draft-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("servers.dat");
    let (mut owner, _) = test_controller();
    owner.storage = Some(Storage::isolated(path.clone()));
    owner.profile.add_servers(
        ["se", "de"]
            .into_iter()
            .map(|n| zzzvpn_core::link::parse(&format!("trojan://synthetic@{n}.invalid:443#{n}")).unwrap())
            .collect(),
    );
    owner.status.phase = Phase::Connected;
    owner.handle(Action::Draft(None, Some(2)));
    assert_eq!(owner.profile.selected().unwrap().id, 1);
    let restored = owner.storage.as_ref().unwrap().load().unwrap();
    assert!(restored.double && restored.entry.is_none() && restored.route().is_err());
    assert_eq!(restored.selected().unwrap().id, 2);
    owner.handle(Action::Pair(2, 2));
    assert_eq!(owner.staged_exit, Some(2));
    assert_eq!(owner.profile.selected().unwrap().id, 1);
    assert_eq!(owner.storage.as_ref().unwrap().load().unwrap(), restored);
    owner.status.phase = Phase::Disconnected;
    owner.settle_draft();
    assert_eq!(owner.profile, restored);
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn direct_sync_follows_only_the_active_explicit_selection_without_granting_a_vpn_port() {
    let mut profile = Profile::default();
    let mut sync = DirectSync::default();
    let mut s = Status { protection: Protection::RoutedBlocked, ..Default::default() };
    let now = Instant::now();
    let install = zzzvpn_core::routing::load_with(
        r#"{"Name":"local","GlobalProxy":false,"RouteOrder":"block-proxy-direct","DirectSites":["full:allow.test"]}"#,
        None,
        |_, _| panic!("local profile"),
    )
    .unwrap();
    let id = profile.routing.install(install, None).unwrap();
    assert!(sync.request(&profile, 0, &s, now).is_none());
    profile.routing.enabled = Some(id);
    for mode in [Protection::Unknown, Protection::Off, Protection::Blocked, Protection::Guarded] {
        s.protection = mode;
        assert!(sync.request(&profile, 1, &s, now).is_none());
    }
    s.protection = Protection::RoutedBlocked;
    assert!(matches!(sync.request(&profile, 1, &s, now), Some(Request::DirectAccess { routing: Some(_), .. })));
    assert!(sync.request(&profile, 1, &s, now).is_none());
    s.direct_access = profile.routing.selected().map(|p| p.stamp());
    s.direct_mode = Some(profile.mode);
    s.direct_lan = Some(profile.bypass_lan);
    s.protection = Protection::DirectOnly;
    assert!(sync.request(&profile, 1, &s, now).is_none());
    assert!(subscription_port(&s).is_err());
    profile.mode = Mode::Proxy;
    assert!(matches!(sync.request(&profile, 2, &s, now), Some(Request::DirectAccess { mode: Mode::Proxy, .. })));
    s.direct_mode = Some(profile.mode);
    profile.bypass_lan = !profile.bypass_lan;
    assert!(matches!(sync.request(&profile, 3, &s, now), Some(Request::DirectAccess { routing: Some(_), .. })));
    s.phase = Phase::Connected;
    assert!(sync.request(&profile, 4, &s, now).is_none());
    s.phase = Phase::Failed;
    profile.routing.profiles[0].bundle.model.direct_sites.clear();
    assert!(matches!(sync.request(&profile, 5, &s, now), Some(Request::DirectAccess { routing: None, .. })));
    profile.routing.enabled = None;
    assert!(matches!(sync.request(&profile, 6, &s, now), Some(Request::DirectAccess { routing: None, .. })));
    s.direct_access = None;
    assert!(sync.request(&profile, 6, &s, now).is_none());
}
