//! Действия пользователя, связь со службой и обновление подписок.
//!
//! Работает в отдельном потоке: окно остаётся отзывчивым и может быть скрыто.

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

use zonevpn_core::config::Mode;
use zonevpn_core::country::flags_to_codes;
use zonevpn_core::import::{self, ImportError};
use zonevpn_core::ipc::{Phase, Request, Status};
use zonevpn_core::profile::{Id, Profile};
use zonevpn_core::server::Server;
use zonevpn_core::{http, mihomo, subscription};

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
const NO_SERVERS_INSIDE: &str = "В подписке нет подходящих серверов";
const NOT_SAVED: &str = "Не удалось сохранить список серверов";
const SERVICE_MISSING: &str = "Служба программы не отвечает. Перезагрузите компьютер или установите программу заново";
const SERVICE_CRASHED: &str = "VPN отключился из-за сбоя. Нажмите «Подключить»";

pub enum Action {
    Toggle,
    Select(Id),
    SetMode(Mode),
    AddFromClipboard,
    Add(String),
    CloseInput,
    RemoveServer(Id),
    RemoveSubscription(Id),
    Downloaded(Download),
}

pub struct Download {
    url: String,
    /// `None` — подписку добавляет пользователь, иначе это обновление существующей.
    existing: Option<Id>,
    result: Result<(Vec<Server>, Duration), &'static str>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: Id,
    pub name: String,
    pub subscription: Option<Id>,
    pub is_selected: bool,
}

/// Всё, что нужно окну для отображения.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    pub rows: Vec<Row>,
    pub mode: Mode,
    pub status: Status,
    pub notice: Option<Notice>,
    pub input_visible: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub text: String,
    pub is_error: bool,
}

pub type SharedView = Arc<Mutex<View>>;

struct Controller {
    sender: Sender<Action>,
    profile: Profile,
    storage: Option<Storage>,
    service: Service,
    service_failures: u32,
    status: Status,
    notice: Option<Notice>,
    input_visible: bool,
    updating: HashSet<Id>,
}

/// Запускает поток управления. `repaint` вызывается, когда меняется содержимое окна.
pub fn start(repaint: impl Fn() + Send + 'static) -> (Sender<Action>, SharedView) {
    let (sender, receiver) = channel();
    let view = SharedView::default();
    let storage = Storage::open().ok();
    let profile = storage.as_ref().and_then(|storage| storage.load().ok()).unwrap_or_default();
    let controller = Controller {
        sender: sender.clone(),
        profile,
        storage,
        service: Service::default(),
        service_failures: 0,
        status: Status::default(),
        notice: None,
        input_visible: false,
        updating: HashSet::new(),
    };
    let shared = Arc::clone(&view);
    thread::spawn(move || controller.run(&receiver, &shared, &repaint));
    (sender, view)
}

pub fn read(view: &SharedView) -> View {
    view.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

impl Controller {
    fn run(mut self, receiver: &Receiver<Action>, shared: &SharedView, repaint: &dyn Fn()) {
        let subscriptions: Vec<_> = self
            .profile
            .subscriptions()
            .iter()
            .map(|subscription| (subscription.id, subscription.url.clone()))
            .collect();
        self.refresh_status();
        self.publish(shared, repaint);
        self.update(subscriptions);
        loop {
            let pause = match self.status.phase {
                Phase::Connecting | Phase::Disconnecting => BUSY_POLL,
                _ => CALM_POLL,
            };
            match receiver.recv_timeout(pause) {
                Ok(action) => self.handle(action),
                Err(RecvTimeoutError::Timeout) => self.update(self.profile.due_subscriptions(SystemTime::now())),
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.refresh_status();
            self.publish(shared, repaint);
        }
    }

    fn handle(&mut self, action: Action) {
        if !matches!(action, Action::Downloaded(_)) {
            self.notice = None;
        }
        match action {
            Action::Toggle => match self.status.phase {
                Phase::Connecting | Phase::Connected => self.send(&Request::Disconnect),
                Phase::Disconnected | Phase::Failed => self.connect(),
                Phase::Disconnecting => {}
            },
            Action::Select(id) => self.change(|profile| profile.select(id)),
            Action::SetMode(mode) => self.change(|profile| profile.mode = mode),
            Action::AddFromClipboard => {
                let text = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_text()).unwrap_or_default();
                match import::recognize(&text) {
                    Err(ImportError::Nothing) => self.input_visible = true,
                    result => self.add(result),
                }
            }
            Action::Add(text) => self.add(import::recognize(&text)),
            Action::CloseInput => self.input_visible = false,
            Action::RemoveServer(id) => self.change(|profile| profile.remove_server(id)),
            Action::RemoveSubscription(id) => self.change(|profile| profile.remove_subscription(id)),
            Action::Downloaded(download) => self.finish_download(download),
        }
    }

    /// Меняет список или режим. Если VPN включён, он сразу переключается на новый выбор,
    /// а прошлая ошибка к новому выбору уже не относится.
    fn change(&mut self, change: impl FnOnce(&mut Profile)) {
        let choice = |profile: &Profile| (profile.selected().map(|entry| entry.server.clone()), profile.mode);
        let before = choice(&self.profile);
        change(&mut self.profile);
        self.save();
        let after = choice(&self.profile);
        if before == after {
            return;
        }
        match self.status.phase {
            Phase::Connecting | Phase::Connected if after.0.is_some() => self.connect(),
            Phase::Connecting | Phase::Connected | Phase::Failed => self.send(&Request::Disconnect),
            Phase::Disconnected | Phase::Disconnecting => {}
        }
    }

    fn connect(&mut self) {
        match self.profile.selected() {
            Some(entry) => {
                let request = Request::Connect { mode: self.profile.mode, server: entry.server.clone() };
                self.send(&request);
            }
            None => self.fail(NO_SERVERS),
        }
    }

    fn add(&mut self, import: Result<import::Import, ImportError>) {
        let import = match import {
            Ok(import) => import,
            Err(error) => return self.fail(&error.to_string()),
        };
        self.input_visible = false;
        if !import.servers.is_empty() {
            self.change(|profile| profile.add_servers(import.servers));
        }
        if !import.subscriptions.is_empty() {
            self.notice = Some(Notice { text: LOADING.into(), is_error: false });
        }
        for url in import.subscriptions {
            self.download(url, None);
        }
    }

    fn update(&mut self, subscriptions: Vec<(Id, String)>) {
        for (id, url) in subscriptions {
            if self.updating.insert(id) {
                self.download(url, Some(id));
            }
        }
    }

    /// Загружает подписку через VPN, если он включён, а если не получилось — обычным путём.
    fn download(&self, url: String, existing: Option<Id>) {
        let sender = self.sender.clone();
        let vpn_port = self.status.proxy_port;
        thread::spawn(move || {
            let page = vpn_port.map(Some).into_iter().chain([None]).find_map(|port| {
                let agent = http::agent(port, DOWNLOAD_TIMEOUT, &mihomo::user_agent());
                http::get(&agent, &url, subscription::INTERVAL_HEADER)
            });
            let result = page.ok_or(NOT_LOADED).and_then(|page| {
                let servers = subscription::parse(&page.body).map_err(|_| NO_SERVERS_INSIDE)?;
                Ok((servers, subscription::interval(page.header())))
            });
            _ = sender.send(Action::Downloaded(Download { url, existing, result }));
        });
    }

    fn finish_download(&mut self, download: Download) {
        let now = SystemTime::now();
        if let Some(id) = download.existing {
            self.updating.remove(&id);
            // Включённый VPN обновление не трогает: новые параметры понадобятся при следующем подключении.
            match download.result {
                Ok((servers, interval)) => self.profile.update_subscription(id, servers, interval, now),
                Err(_) => self.profile.postpone_update(id, now),
            }
            self.save();
            return;
        }
        self.notice = None;
        match download.result {
            Ok((servers, interval)) => {
                self.change(|profile| profile.add_subscription(download.url, servers, interval, now));
            }
            Err(reason) => self.fail(reason),
        }
    }

    fn save(&mut self) {
        if !self.storage.as_ref().is_some_and(|storage| storage.save(&self.profile).is_ok()) {
            self.fail(NOT_SAVED);
        }
    }

    fn fail(&mut self, text: &str) {
        self.notice = Some(Notice { text: text.into(), is_error: true });
    }

    fn refresh_status(&mut self) {
        self.send(&Request::Status);
    }

    fn send(&mut self, request: &Request) {
        match self.service.request(request) {
            Ok(status) => {
                self.service_failures = 0;
                self.status = status;
            }
            Err(_) => {
                if self.status.phase.is_active() {
                    self.fail(SERVICE_CRASHED);
                    self.status = Status { timezone: self.status.timezone.clone(), ..Default::default() };
                }
                self.service_failures += 1;
                if self.service_failures >= SERVICE_FAILURES {
                    self.status =
                        Status { phase: Phase::Failed, message: Some(SERVICE_MISSING.into()), ..Default::default() };
                }
            }
        }
    }

    fn publish(&self, shared: &SharedView, repaint: &dyn Fn()) {
        let selected = self.profile.selected().map(|entry| entry.id);
        let view = View {
            rows: self
                .profile
                .entries()
                .iter()
                .map(|entry| Row {
                    id: entry.id,
                    name: flags_to_codes(entry.server.name()),
                    subscription: entry.subscription,
                    is_selected: selected == Some(entry.id),
                })
                .collect(),
            mode: self.profile.mode,
            status: self.status.clone(),
            notice: self.notice.clone(),
            input_visible: self.input_visible,
        };
        let mut current = shared.lock().unwrap_or_else(PoisonError::into_inner);
        if *current != view {
            *current = view;
            drop(current);
            repaint();
        }
    }
}
