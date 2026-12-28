//! Связь между оконным циклом и независимым от графики контроллером.
use crate::{
    art::{Assets, Canvas},
    audio::{Audio, Cue},
    controller::{self, Action, Notice, SharedView, View},
    instance::Instance,
    metrics::Metrics,
    physics::{Native, Spring, World},
    settings::Settings,
    theme::{self, Wave},
    tray::{Command, Tray},
};
use eframe::{CreationContext, NativeOptions, egui::*};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    time::{Duration, Instant},
};
use zzzvpn_core::{APP_NAME, ipc::Phase, profile::Id as ServerId};

#[derive(Default)]
struct Requests {
    show: AtomicBool,
    quit: AtomicBool,
    routing: AtomicBool,
    device: AtomicBool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Servers,
    Stars,
    Stats,
    Settings,
    About,
}
pub const PAGES: [Page; 6] = [Page::Home, Page::Servers, Page::Stars, Page::Stats, Page::Settings, Page::About];
impl Page {
    pub fn name(self) -> &'static str {
        match self {
            Self::Home => "Главная",
            Self::Servers => "Серверы",
            Self::Stars => "Избранное",
            Self::Stats => "Статистика",
            Self::Settings => "Настройки",
            Self::About => "О программе",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Popup {
    Device,
    Routing,
    Quick,
    Pick(crate::groups::Hop),
    Manage(ServerId),
    DeleteGroup(ServerId),
    Details(ServerId),
    Protection,
    Import,
    Delete(ServerId, Option<ServerId>),
    Fault,
    Diagnostics,
    Demo,
    Reset,
}
pub struct Toast {
    pub text: String,
    pub error: bool,
    pub age: f32,
}
pub struct Window {
    shared: SharedView,
    actions: Sender<Action>,
    tray: Tray,
    requests: Arc<Requests>,
    close_clicked: bool,
    closing: Option<Instant>,
    hidden: bool,
    last: Instant,
    phase: Phase,
    last_notice: Option<Notice>,
    work_at: f32,
    pub demo: bool,
    pub settings: Settings,
    layout: crate::layout::Layout,
    pub(crate) rotate_pending: bool,
    saved: Settings,
    pub audio: Audio,
    pub assets: Assets,
    pub world: World,
    pub native: Native,
    pub wave: Wave,
    pub metrics: Metrics,
    pub mask: crate::mask::Mask,
    pub bg_springs: crate::backdrop::Backdrop,
    pub pending_route: Option<u64>,
    pub pending_mode: Option<(zzzvpn_core::config::Mode, u64)>,
    pub page: Page,
    pub target: Page,
    pub tab: usize,
    pub query: String,
    pub input: String,
    pub popup: Option<Popup>,
    details_parent: Option<Popup>,
    pub pop_age: f32,
    pub toast: Option<Toast>,
    pub elapsed: f32,
    pub phase_age: f32,
    pub page_age: f32,
    pub time: f32,
    pub(crate) accents: crate::accents::ButtonMotion,
    pub(crate) power_fx: crate::power_fx::PowerFx,
    pub side: Spring,
    pub marker: Spring,
    pub impact: Spring,
    pub spin: f32,
    pub unlock: Spring,
    pub prev_timer: String,
    pub roll_age: f32,
    pub timer: String,
    pub old_rate: [f32; 2],
    pub rate_age: f32,
    pub attempted: bool,
    pub lost: bool,
    pub tip: Option<(Rect, String)>,
    pub preview_age: f32,
    pub last_error: String,
    pub pending_import: Option<u64>,
    pub import_id: u64,
    pub import_error: Option<String>,
    pub show_link: bool,
    pub focus_link: bool,
    clear_link_history: bool,
    pub directory: crate::groups::Directory,
    pub checks: crate::checks::Checks,
    pub sort_open: Option<usize>,
    pub routing: crate::routing_ui::Panel,
    pub device: crate::device_ui::Panel,
    pub adapter: Option<crate::device_ui::Adapter>,
    pub chain: Spring,
    reveal_error: bool,
}
pub fn run(instance: Instance, plan: crate::login::Launch, prefs: Settings) -> eframe::Result {
    let demo = plan.demo;
    let title = if demo { "ZZZvpn · ДЕМО" } else { APP_NAME };
    let artwork = crate::art::png(include_bytes!("../assets/ZZZvpn-alpha.png"));
    let icon = IconData {
        width: artwork.resolution()[0] as _,
        height: artwork.resolution()[1] as _,
        rgba: artwork.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect(),
    };
    let viewport = ViewportBuilder::default()
        .with_title(title)
        .with_transparent(true)
        .with_visible(!plan.hidden)
        .with_icon(icon)
        .with_decorations(false)
        .with_inner_size(crate::layout::preferred(prefs.vertical))
        .with_min_inner_size(crate::layout::minimum(prefs.vertical))
        .with_resizable(true);
    // DirectComposition keeps the GPU surface independent from HWND translation.
    // egui-wgpu falls back to its normal surface on unsupported adapters.
    let config = egui_wgpu::WgpuConfiguration { present_above_child_windows: true, ..Default::default() };
    let options = NativeOptions { viewport, wgpu_options: config, centered: true, ..Default::default() };
    eframe::run_native(title, options, Box::new(move |cc| Ok(Box::new(Window::new(cc, instance, plan, prefs)?))))
}
impl Window {
    fn new(
        cc: &CreationContext,
        instance: Instance,
        plan: crate::login::Launch,
        settings: Settings,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let ctx = cc.egui_ctx.clone();
        let demo = plan.demo;
        theme::install(&ctx);
        ctx.set_theme(if settings.light { Theme::Light } else { Theme::Dark });
        let wake = ctx.clone();
        let repaint = move || wake.request_repaint();
        let adapter = if demo { None } else { cc.wgpu_render_state.as_ref().map(crate::device_ui::Adapter::read) };
        let (actions, shared) = if demo {
            crate::demo::start(repaint, &settings, plan.connect)
        } else {
            controller::start(repaint, plan.connect, adapter.as_ref().map(|a| a.max_texture))
        };
        let requests = Arc::<Requests>::default();
        let (show, context) = (requests.clone(), ctx.clone());
        let (stop, refresh) = (requests.clone(), ctx.clone());
        instance.on_show_request(
            move || {
                show.show.store(true, Ordering::SeqCst);
                context.request_repaint();
            },
            move || {
                stop.quit.store(true, Ordering::SeqCst);
                refresh.request_repaint();
            },
        );
        let (req, sender, wake) = (requests.clone(), actions.clone(), ctx.clone());
        let tray = Tray::new(demo, move |command| {
            match command {
                Command::Show => req.show.store(true, Ordering::SeqCst),
                Command::Device => {
                    req.show.store(true, Ordering::SeqCst);
                    req.device.store(true, Ordering::SeqCst);
                }
                Command::Routing => {
                    req.show.store(true, Ordering::SeqCst);
                    req.routing.store(true, Ordering::SeqCst);
                }
                Command::Quit => req.quit.store(true, Ordering::SeqCst),
                Command::Toggle => _ = sender.send(Action::Toggle),
            }
            wake.request_repaint();
        })
        .map_err(|e| e.to_string())?;
        let mut initial_audio = settings.clone();
        if plan.hidden {
            initial_audio.mute = true;
        }
        let audio = Audio::new(&initial_audio);
        let side = Spring::at(f32::from(settings.expanded));
        let assets = Assets::new(&ctx);
        Ok(Self {
            shared,
            layout: Default::default(),
            rotate_pending: false,
            actions,
            tray,
            requests,
            close_clicked: plan.hidden,
            closing: None,
            hidden: plan.hidden,
            reveal_error: plan.connect,
            directory: Default::default(),
            chain: Spring::default(),
            last: Instant::now(),
            phase: Phase::Disconnected,
            last_notice: None,
            work_at: 0.,
            demo,
            saved: settings.clone(),
            settings,
            audio,
            assets,
            native: Native::default(),
            world: World::default(),
            wave: Wave::default(),
            metrics: Metrics::default(),
            mask: Default::default(),
            bg_springs: Default::default(),
            pending_route: None,
            pending_mode: None,
            page: Page::Home,
            target: Page::Home,
            tab: 0,
            query: String::new(),
            input: String::new(),
            popup: None,
            details_parent: None,
            pop_age: 0.,
            toast: None,
            elapsed: 0.,
            phase_age: 10.,
            page_age: 0.,
            time: 0.,
            accents: Default::default(),
            power_fx: Default::default(),
            side,
            marker: Spring::at(166.),
            impact: Spring::default(),
            spin: 0.,
            unlock: Spring::default(),
            timer: "00:00:00".into(),
            prev_timer: String::new(),
            roll_age: 1.,
            old_rate: [0.; 2],
            rate_age: 1.,
            attempted: false,
            lost: false,
            tip: None,
            preview_age: 10.,
            last_error: String::new(),
            pending_import: None,
            import_id: 0,
            import_error: None,
            show_link: false,
            focus_link: false,
            clear_link_history: false,
            checks: Default::default(),
            sort_open: None,
            routing: Default::default(),
            device: Default::default(),
            adapter,
        })
    }
    pub fn route_action(&mut self, v: &View, a: Action) {
        self.pending_route = Some(self.pending_route.unwrap_or(v.route_epoch).wrapping_add(1));
        self.mask.clear();
        self.send(a);
    }
    pub fn send(&self, a: Action) {
        let _ = self.actions.send(a);
    }
    pub fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.toast = Some(Toast { text: text.into(), error, age: 0. });
        self.audio.play(if error { Cue::Jam } else { Cue::Notify });
    }
    pub fn navigate(&mut self, page: Page) {
        if self.target != page {
            self.audio.play(Cue::Nav(page as usize));
            self.target = page;
            self.mask.clear();
            self.page_age = 0.;
            self.directory.drag = None;
            if !self.settings.pinned {
                self.settings.expanded = false;
            }
        }
        self.dismiss();
    }
    pub fn dismiss(&mut self) {
        if let Some(p) = self.popup.take() {
            if matches!(p, Popup::Details(_))
                && let Some(parent) = self.details_parent.take()
            {
                self.popup = Some(parent);
                self.pop_age = 1.;
            }
            if p == Popup::Device {
                self.device.clean();
                self.clear_link_history = true;
            }
            if p == Popup::Routing {
                self.routing = Default::default();
                self.clear_link_history = true;
            }
            if p == Popup::Import {
                self.clear_link_history = true;
                self.input = String::new();
                self.focus_link = false;
                self.show_link = false;
                self.import_error = None;
                self.pending_import = None;
            }
            self.audio.play(Cue::Close);
        }
    }
    pub fn details_role(&self, v: &View, row: &controller::Row) -> zzzvpn_core::probe::Role {
        if self.details_parent.is_some() || matches!(self.page, Page::Servers | Page::Stars) {
            crate::checks::list_role(v, self.details_parent)
        } else {
            crate::checks::home_role(v, row)
        }
    }
    pub fn open(&mut self, p: Popup) {
        if matches!(p, Popup::Details(_)) {
            self.details_parent = self.popup.filter(|p| matches!(p, Popup::Pick(_) | Popup::Quick));
        } else {
            self.details_parent = None;
        }
        if matches!(self.popup, Some(Popup::Import | Popup::Routing | Popup::Device)) && self.popup != Some(p) {
            self.dismiss();
        }
        if matches!(p, Popup::Protection | Popup::Import) {
            self.toast = None;
        }
        if p == Popup::Import {
            self.directory.client = Default::default();
            self.focus_link = true;
        }
        self.popup = Some(p);
        self.pop_age = 0.;
        if p != Popup::Fault {
            self.audio.play(Cue::Open);
        }
    }
    pub fn toggle(&mut self, v: &View) {
        self.power_fx.command();
        self.dismiss();
        if v.auto_pending {
            self.send(Action::Toggle);
            return;
        }
        if v.status.phase == Phase::Disconnecting {
            return;
        }
        if v.rows.is_empty() && !v.status.phase.is_active() {
            self.navigate(Page::Servers);
            self.open(Popup::Import);
            return;
        }
        if !v.status.phase.is_active() && v.selected().is_none() {
            if v.double {
                self.open(Popup::Pick(crate::groups::Hop::Exit));
            } else {
                self.navigate(Page::Servers);
            }
            return;
        }
        if v.double && !v.status.phase.is_active() && v.entry_row().is_none() {
            self.open(Popup::Pick(crate::groups::Hop::Entry));
            return;
        }
        self.attempted = true;
        if v.status.phase == Phase::Failed && self.last_error.contains("Служба") {
            self.open(Popup::Fault);
        }
        self.send(Action::Toggle);
    }
    pub fn theme(&mut self, d: &Canvas, center: Pos2) {
        self.audio.play(if self.settings.light { Cue::Dark } else { Cue::Light });
        self.wave.start(d.p.ctx(), center, self.settings.reduced, &mut self.settings.light);
    }
    pub fn star(&mut self, id: ServerId) {
        self.directory.invalidate();
        let now = self.settings.stars.insert(id);
        if !now {
            self.settings.stars.remove(&id);
        }
        self.audio.play(Cue::Favorite(now));
    }
    fn observe(&mut self, v: &View, now: Instant, minimized: bool) {
        if self.pending_route == Some(v.route_epoch) {
            self.pending_route = None;
        }
        if let Some((_, epoch)) = self.pending_mode
            && v.mode_epoch == epoch
        {
            self.pending_mode = None;
        }
        let phase = v.status.phase;
        let old = self.phase;
        if self.demo
            && let Some(row) = v.rows.iter().find(|r| r.is_selected)
        {
            self.settings.demo_double = v.double;
            if !self.settings.demo_order.iter().copied().eq(v.groups.iter().map(|g| g.id)) {
                self.settings.demo_order = v.groups.iter().map(|g| g.id).collect();
            }
            self.settings.demo_entry = v.entry;
            self.settings.demo_server = row.id;
            self.settings.demo_mode = v.mode;
            self.settings.demo_lan = v.bypass_lan;
            self.settings.demo_protection = v.status.protection.enabled();
        }
        let new_error = phase == Phase::Failed && v.status.message.as_ref().is_some_and(|s| *s != self.last_error);
        let visible = !self.hidden && !minimized && self.page == Page::Home && self.target == Page::Home;
        self.power_fx.observe(v, new_error, visible);
        if phase != old || new_error {
            self.phase_age = 0.;
            self.phase = phase;
            if old == Phase::Connecting {
                self.audio.stop_work();
            }
            match phase {
                Phase::Connecting => {
                    self.work_at = 0.36;
                    self.lost = old == Phase::Connected
                        && v.status.message.as_deref().is_some_and(|s| s.contains("прервалась"));
                    if self.lost {
                        self.notify("Связь прервалась. Восстанавливаем соединение…", true);
                        self.audio.play(Cue::Lost);
                    } else {
                        self.audio.play(if old == Phase::Failed { Cue::Retry } else { Cue::Power });
                    }
                    if self.popup == Some(Popup::Fault) {
                        self.popup = None;
                    }
                }
                Phase::Connected => {
                    self.last_error.clear();
                    self.audio.play(Cue::Online);
                    if visible {
                        self.impact.kick(17.);
                    }
                    self.spin = 0.;
                    self.lost = false;
                }
                Phase::Disconnecting => self.audio.play(if old == Phase::Connecting { Cue::Cancel } else { Cue::Off }),
                Phase::Disconnected => {
                    if old == Phase::Connected {
                        self.audio.play(Cue::Off);
                    }
                    self.attempted = false;
                }
                Phase::Failed => {
                    self.last_error = v.status.message.clone().unwrap_or_else(|| "Связь прервалась".into());
                    self.lost = self.last_error.contains("прервалась")
                        || self.last_error.contains("сбоя")
                        || (!self.demo && old == Phase::Connected);
                    if !v.auto_pending && (self.attempted || !self.last_error.contains("Служба") || old.is_active())
                    {
                        self.open(Popup::Fault);
                        self.audio.play(Cue::Jam);
                        self.audio.play(if self.lost { Cue::Lost } else { Cue::Error });
                        if visible {
                            self.impact.kick(-21.);
                        }
                    }
                }
            }
        }
        let speeds = self.metrics.speed;
        self.metrics.sample(&v.status, now);
        if self.metrics.speed != speeds {
            self.old_rate = speeds;
            self.rate_age = 0.;
        }
        let timer = if phase == Phase::Connected { self.metrics.timer() } else { "00:00:00".into() };
        if timer != self.timer {
            self.prev_timer = std::mem::replace(&mut self.timer, timer);
            self.roll_age = 0.;
        }
        if self.last_notice != v.notice {
            self.last_notice = v.notice.clone();
            if let Some(n) = &v.notice {
                self.notify(&n.text, n.is_error);
            }
        }
        if let (Some(wait), Some(result)) = (self.pending_import, &v.imported)
            && result.id == wait
            && self.popup == Some(Popup::Import)
        {
            self.pending_import = None;
            if result.error.as_deref() == Some(controller::ROUTE_OFFER) {
                self.offer_routing();
                self.toast = None;
            } else if let Some(message) = &result.error {
                self.import_error = Some(message.clone());
                self.toast = None;
                self.audio.play(Cue::Error);
            } else {
                self.dismiss();
            }
        }
    }
    fn save(&mut self) {
        if self.saved != self.settings {
            if self.settings.save(self.demo).is_err() {
                self.notify("Не удалось сохранить настройки", true);
            }
            self.saved = self.settings.clone();
        }
    }
    fn keys(&mut self, ui: &Ui, v: &View) {
        if ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O)) {
            self.rotate(ui.ctx());
            return;
        }
        if self.sort_open.is_some() {
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                self.sort_open = None;
                self.audio.play(Cue::Close);
            }
            return;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            if self.popup == Some(Popup::Device) && self.device.back(ui.ctx()) {
                self.audio.play(Cue::Cancel);
            } else if self.popup.is_some() {
                self.dismiss();
            } else if v.auto_pending || v.status.phase == Phase::Connecting {
                self.toggle(v);
            } else if self.directory.drag.take().is_some() {
                self.audio.play(Cue::Cancel);
            } else if self.page == Page::Stars && !self.directory.queries[0].is_empty() {
                self.directory.queries[0].clear();
            } else if self.page == Page::Servers && !self.query.is_empty() {
                self.query.clear();
            } else {
                self.navigate(Page::Home);
            }
            return;
        }
        if self.popup.is_some() {
            return;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::I)) {
            self.open(Popup::Device);
            return;
        }
        for (page, key) in PAGES.into_iter().zip([Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6]) {
            if ui.input(|i| i.modifiers.ctrl && i.key_pressed(key)) {
                self.navigate(page);
            }
        }
        if ui.input(|i| i.modifiers.ctrl && i.key_pressed(Key::B)) {
            self.expand();
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter)) {
            self.toggle(v);
        }
        if self.page == Page::Home && ui.input(|i| i.key_pressed(Key::Space)) && ui.memory(|m| m.focused().is_none()) {
            self.toggle(v);
        }
        if self.demo && ui.input(|i| i.key_pressed(Key::F8)) {
            self.open(Popup::Demo);
        }
    }
    fn render(&mut self, ui: &mut Ui, frame: &mut eframe::Frame, v: &View, dt: f32) {
        if std::mem::take(&mut self.rotate_pending) {
            self.settings.vertical = !self.settings.vertical;
        }
        self.layout.update(ui.ctx(), frame, &mut self.settings, &mut self.native);
        let force = self.native.sample(ui.ctx(), frame, dt);
        self.power_fx.begin(
            ui.ctx().cumulative_frame_nr(),
            dt,
            force,
            self.page == Page::Home && self.target == Page::Home,
        );
        self.world.begin(dt, force, &self.settings);
        self.accents.advance(dt, &self.settings);
        self.tip = None;
        let step = dt.min(0.06) * self.settings.speed;
        self.time += if dt > 0.4 { 0. } else { dt * self.settings.speed };
        self.elapsed += step;
        self.page_age += step;
        self.pop_age += step;
        self.preview_age += step;
        self.phase_age += dt;
        self.roll_age += step;
        self.rate_age += step;
        if let Some(t) = &mut self.toast {
            t.age += dt;
            if t.age > 4.5 {
                self.toast = None;
            }
        }
        if v.status.phase == Phase::Connecting && self.phase_age >= self.work_at {
            self.work_at = self.phase_age + 1.3;
            self.audio.play(Cue::Working);
        }
        let goal = match v.status.phase {
            Phase::Connecting => 1.,
            Phase::Disconnecting => 0.7,
            _ => 0.,
        };
        self.unlock.step(goal, self.world.dt, 1.3, 210., 22.);
        self.impact.step(0., self.world.dt, 1.1, 340., 20.);
        if v.status.phase == Phase::Connecting {
            self.spin += step * (1. + self.phase_age.min(1.7) * 3.);
        }
        if v.status.phase == Phase::Disconnecting {
            self.spin += step * 4. * (1. - self.phase_age).max(0.);
        }
        if v.status.phase == Phase::Disconnected {
            self.spin *= (-step * 11.).exp();
        }
        self.chain.step(f32::from(v.double), self.world.dt, 1.3, 350., 31.);
        self.side.step(f32::from(self.settings.expanded), self.world.dt, 1.25, 370., 30.);
        self.wave.update(ui.ctx(), step, &mut self.settings.light);
        if ui.ctx().theme() == Theme::Light && !self.settings.light
            || ui.ctx().theme() == Theme::Dark && self.settings.light
        {
            ui.ctx().set_theme(if self.settings.light { Theme::Light } else { Theme::Dark });
        }
        self.keys(ui, v);
        let screen = ui.max_rect();
        let vertical = self.settings.vertical;
        let d = Canvas::new(ui, &self.settings);
        let cursor = ui
            .input(|i| i.pointer.hover_pos().filter(|_| i.focused && !i.pointer.any_down()))
            .map(|p| (p - screen.min) / screen.size() * vec2(1120., 700.));
        let offset = force.at(Vec2::splat(0.52)) * self.settings.swing;
        let planes = self.bg_springs.tick(dt, &self.settings, cursor, offset);
        let pulse = match v.status.phase {
            Phase::Connecting => Some(self.phase_age / 0.85),
            Phase::Connected => Some(0.65 + self.phase_age * 0.65),
            Phase::Disconnecting => Some(1. - self.phase_age / 0.8),
            _ => None,
        };
        d.background(
            screen,
            &self.settings,
            &self.assets,
            crate::art::Background {
                time: self.time,
                offset,
                planes: Some(planes),
                pulse,
                connected: v.status.phase == Phase::Connected,
                target: Some(if vertical {
                    d.xy(224., 273.)
                } else {
                    d.xy(crate::home::CENTER_X + self.side.x * 78., 220.)
                }),
            },
        );
        let mut main = ui.new_child(UiBuilder::new().id_salt("main-surface").max_rect(screen));
        if self.sort_open.is_some() {
            main.disable();
        }
        if vertical {
            self.tall_header(&mut main, frame, &d, v, screen)
        } else {
            self.header(&main, frame, &d, v, screen);
        }
        let mut layer = main.new_child(UiBuilder::new().id_salt("content").max_rect(screen));
        if self.popup.is_some() {
            layer.disable();
        }
        if !vertical {
            self.sidebar(&layer, &d);
        }
        let leave = self.page != self.target;
        let reduced = self.settings.reduced;
        if leave && (self.page_age >= 0.105 || reduced) {
            self.page = self.target;
            self.page_age = 0.;
        }
        let leaving = self.page != self.target;
        let t = if reduced {
            1.
        } else if leaving {
            1. - self.page_age / 0.106
        } else {
            (self.page_age / 0.34).min(1.)
        };
        let content = d
            .shift(
                (if vertical { 0. } else { self.side.x * 78. }) + if leaving { -42. } else { 38. } * (1. - t).powi(3),
                0.,
            )
            .fade((t * 1.6).min(1.));
        if leaving {
            layer.disable();
        }
        if vertical {
            self.tall_page(&mut layer, &content, v, screen);
        } else {
            match self.page {
                Page::Home => self.home(&layer, &content, v),
                Page::Servers | Page::Stars => self.servers(&mut layer, &content, v, false),
                Page::Stats => self.stats(&layer, &content, v),
                Page::Settings => self.preferences(&layer, &content, v),
                Page::About => self.about(&layer, &content, v),
            }
        }
        if let Some(popup) = self.popup {
            if vertical {
                self.tall_dialog(&mut main, &d, v, popup, screen);
            } else {
                self.dialog(&mut main, &d, v, popup, screen);
            }
        }
        if let Some(scope) = self.sort_open {
            self.sort_menu(ui, &d, v, scope, screen);
        }
        self.overlays(&d, screen);
        self.wave.draw(&d.p, screen);
        self.audio.sync(&self.settings);
        if !ui.input(|i| i.pointer.any_down()) {
            self.save();
        }
        let fast = self.chain.moving()
            || self.world.active
            || self.side.moving()
            || self.marker.moving()
            || self.impact.moving()
            || self.unlock.moving()
            || self.page_age < 0.56
            || self.elapsed < 0.85
            || self.pop_age < 1.15
            || self.preview_age < 1.2
            || self.toast.as_ref().is_some_and(|t| t.age < 0.4 || t.age > 4.26)
            || v.status.phase == Phase::Connecting
            || v.status.phase == Phase::Disconnecting
            || (v.status.phase == Phase::Connected
                && (self.rate_age < 0.44 || self.roll_age < 0.26 || self.phase_age < 1.));
        let live_backdrop = self.settings.decor > 0.001 && !self.settings.reduced && !self.settings.eco;
        // Visible button decorations request their own frames, even if the
        // background is off. No busy loop for pages without animated marks.
        if self.native.dragging() || live_backdrop || (fast && !self.settings.eco) {
            ui.ctx().request_repaint();
        } else {
            let ms = if fast {
                33
            } else if self.settings.eco || self.settings.reduced {
                1000
            } else {
                600
            };
            ui.ctx().request_repaint_after(Duration::from_millis(ms));
        }
    }
}
impl eframe::App for Window {
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        let v = controller::read(&self.shared);
        self.tray.show_phase(&v.status, &crate::device_ui::caption(&v));
        if !ctx.input(|i| i.focused) {
            self.device.mask();
        }
        if let Some(token) = self.checks.tick(&v, ctx.input(|i| i.pointer.any_down())) {
            self.send(Action::CancelMeasure(token));
        }
        if let Some(request) = self.checks.take_request() {
            self.send(request);
        }
        if self.hidden && v.status.phase.is_active() {
            ctx.request_repaint_after(Duration::from_secs(15));
        }
        if self.requests.quit.load(Ordering::SeqCst) {
            if self.closing.is_none() {
                self.save();
                self.closing = Some(Instant::now());
                if !self.demo {
                    self.send(Action::Shutdown);
                }
            }
            if self.demo || v.stopped || self.closing.is_some_and(|t| t.elapsed() > Duration::from_secs(24)) {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            } else {
                ctx.request_repaint_after(Duration::from_millis(90));
            }
            return;
        }
        if self.reveal_error && v.startup_failed {
            self.reveal_error = false;
            self.close_clicked = false;
            self.requests.show.store(true, Ordering::SeqCst);
            self.navigate(Page::Servers);
            self.notify("Маршрут не восстановлен. Проверьте выбор серверов и состояние службы.", true);
        }
        if self.requests.device.swap(false, Ordering::SeqCst) {
            self.open(Popup::Device);
        }
        if self.requests.routing.swap(false, Ordering::SeqCst) {
            self.open(Popup::Routing);
        }
        if self.requests.show.swap(false, Ordering::SeqCst) {
            self.hidden = false;
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        if std::mem::take(&mut self.close_clicked) {
            self.hidden = true;
            if self.popup == Some(Popup::Device) {
                self.dismiss();
            }
            self.save();
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
        self.observe(&v, Instant::now(), ctx.input(|i| i.viewport().minimized == Some(true)));
        if std::mem::take(&mut self.clear_link_history) {
            crate::edit::clear_history(ctx);
            crate::device_ui::clear_history(ctx);
            TextEdit::store_state(ctx, Id::unique("routing-secret"), Default::default());
        }
    }
    fn raw_input_hook(&mut self, _: &Context, input: &mut RawInput) {
        if self.requests.quit.load(Ordering::SeqCst) {
            return;
        }
        if let Some(v) = input.viewports.get_mut(&ViewportId::ROOT) {
            let count = v.events.len();
            v.events.retain(|e| *e != ViewportEvent::Close);
            self.close_clicked |= count != v.events.len();
        }
    }
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        if self.closing.is_some() {
            return;
        }
        if self.hidden || ui.input(|i| !i.focused || i.viewport().minimized == Some(true)) {
            self.show_link = false;
        }
        if self.hidden || ui.input(|i| i.viewport().minimized == Some(true)) {
            self.native.suspend();
            self.power_fx.hide();
            self.impact = Spring::default();
            self.mask.clear();
            self.last = Instant::now();
            return;
        }
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32();
        self.last = now;
        let v = controller::read(&self.shared);
        CentralPanel::default().frame(Frame::NONE).show(ui, |ui| self.render(ui, frame, &v, dt));
    }
}
impl Window {
    pub fn hide(&mut self, ctx: &Context) {
        self.close_clicked = true;
        ctx.request_repaint();
    }
    pub fn quit(&self, ctx: &Context) {
        self.requests.quit.store(true, Ordering::SeqCst);
        ctx.request_repaint();
    }
}
