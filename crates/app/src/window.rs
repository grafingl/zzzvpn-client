//! Связь между оконным циклом и независимым от графики контроллером.
use crate::{
    art::{Assets, Canvas},
    audio::{Audio, Cue},
    controller::{self, Action, Notice, SharedView, View},
    instance::Instance,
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
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Servers,
    Stars,
    Settings,
}
pub const PAGES: [Page; 4] = [Page::Home, Page::Servers, Page::Stars, Page::Settings];
impl Page {
    pub fn name(self) -> &'static str {
        match self {
            Self::Home => "Главная",
            Self::Servers => "Серверы",
            Self::Stars => "Избранное",
            Self::Settings => "Настройки",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Popup {
    Quick,
    Pick(crate::groups::Hop),
    Manage(ServerId),
    DeleteGroup(ServerId),
    Details(ServerId),
    RenameManual(Option<ServerId>),
    Import,
    Delete(ServerId, Option<ServerId>),
    Fault,
    #[cfg(feature = "demo-only")]
    Demo,
}
pub struct Toast {
    pub text: String,
    pub error: bool,
    pub age: f32,
}
pub struct Window {
    #[cfg(feature = "demo-only")]
    snapshot: Option<crate::snapshot::Snapshot>,
    pub(crate) shared: SharedView,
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
    pub settings: Settings,
    layout: crate::layout::Layout,
    saved: Settings,
    save_retry: Option<Instant>,
    pub audio: Audio,
    pub assets: Assets,
    pub world: World,
    pub(crate) scene: crate::scene::Scene,
    pub native: Native,
    pub wave: Wave,
    pub(crate) dimming: crate::backdrop::Dimming,
    pub mask: crate::mask::Mask,
    pub pending_route: Option<u64>,
    pub pending_mode: Option<(zzzvpn_core::config::Mode, u64)>,
    pub page: Page,
    pub target: Page,
    pub(crate) panels: crate::pages::Panels,
    #[cfg(feature = "ui-audit")]
    pub qa: crate::fixture::Fixture,
    pub input: String,
    pub popup: Option<Popup>,
    pub parents: Vec<Popup>,
    pub pop_age: f32,
    pub toast: Option<Toast>,
    pub elapsed: f32,
    pub phase_age: f32,
    pub(crate) session: crate::session::SessionClock,
    pub page_age: f32,
    pub time: f32,
    pub(crate) power_fx: crate::power_fx::PowerFx,
    pub impact: Spring,
    pub unlock: Spring,
    pub attempted: bool,
    pub lost: bool,
    pub tip: Option<(Rect, String)>,
    pub last_error: String,
    pub pending_import: Option<u64>,
    pub(crate) browse_configs: bool,
    pub(crate) file_import: bool,
    pub import_id: u64,
    pub import_error: Option<String>,
    pub show_link: bool,
    pub focus_link: bool,
    clear_link_history: bool,
    pub directory: crate::groups::Directory,
    pub checks: crate::checks::Checks,
    pub sort_open: Option<usize>,
    pub routing: crate::routing_ui::Panel,
    reveal_error: bool,
}
pub fn run(instance: Instance, plan: crate::login::Launch, prefs: Settings) -> eframe::Result {
    let demo = crate::OFFLINE;
    let title = if demo { "ZZZvpn · ДЕМО" } else { APP_NAME };
    let artwork = crate::art::png(include_bytes!("../assets/ZZZvpn-Client.png"));
    let icon = IconData {
        width: artwork.resolution()[0] as _,
        height: artwork.resolution()[1] as _,
        rgba: artwork.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect(),
    };
    let viewport = ViewportBuilder::default()
        .with_title(title)
        .with_transparent(true)
        .with_visible(!plan.hidden)
        .with_drag_and_drop(true)
        .with_icon(icon)
        .with_decorations(false)
        .with_inner_size(crate::layout::preferred())
        .with_min_inner_size(crate::layout::minimum())
        .with_resizable(true);
    #[cfg(feature = "demo-only")]
    let viewport = if cfg!(feature = "ui-audit") || std::env::args_os().any(|a| a == "--capture") {
        viewport
            .with_title("ZZZvpn · Проверка")
            .with_active(false)
            .with_mouse_passthrough(true)
            .with_window_level(WindowLevel::AlwaysOnBottom)
    } else {
        viewport
    };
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
        theme::install(&ctx);
        ctx.set_theme(if settings.light { Theme::Light } else { Theme::Dark });
        let wake = ctx.clone();
        let repaint = move || wake.request_repaint();
        let (actions, shared) = match crate::OFFLINE {
            #[cfg(feature = "demo-only")]
            true => crate::demo::start(repaint, &settings, plan.connect),
            _ => controller::start(repaint, plan.connect),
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
        let tray = Tray::new(move |command| {
            match command {
                Command::Show => req.show.store(true, Ordering::SeqCst),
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
        let assets = Assets::new(&ctx);
        Ok(Self {
            #[cfg(feature = "demo-only")]
            snapshot: std::env::args_os().any(|a| a == "--capture").then(crate::snapshot::Snapshot::default),
            shared,
            layout: Default::default(),
            actions,
            tray,
            requests,
            close_clicked: plan.hidden,
            closing: None,
            hidden: plan.hidden,
            reveal_error: plan.connect,
            directory: Default::default(),
            last: Instant::now(),
            phase: Phase::Disconnected,
            last_notice: None,
            work_at: 0.,
            saved: settings.clone(),
            save_retry: None,
            settings,
            audio,
            assets,
            native: Native::default(),
            world: World::default(),
            wave: Wave::default(),
            dimming: Default::default(),
            mask: Default::default(),
            pending_route: None,
            pending_mode: None,
            page: Page::Home,
            target: Page::Home,
            panels: Default::default(),
            #[cfg(feature = "ui-audit")]
            qa: crate::fixture::Fixture::start(),
            input: String::new(),
            popup: None,
            parents: Vec::new(),
            pop_age: 0.,
            toast: None,
            elapsed: 0.,
            phase_age: 10.,
            session: Default::default(),
            page_age: 0.,
            time: 0.,
            power_fx: crate::power_fx::PowerFx::new(cc),
            scene: crate::scene::Scene { phase_time: 10., menu_age: 1., ..Default::default() },
            impact: Spring::default(),
            unlock: Spring::default(),
            attempted: false,
            lost: false,
            tip: None,
            last_error: String::new(),
            pending_import: None,
            browse_configs: false,
            file_import: false,
            import_id: 0,
            import_error: None,
            show_link: false,
            focus_link: false,
            clear_link_history: false,
            checks: Default::default(),
            sort_open: None,
            routing: Default::default(),
        })
    }
    pub fn route_action(&mut self, v: &View, a: Action) {
        self.pending_route = if matches!(a, Action::Draft(..)) {
            None
        } else {
            Some(self.pending_route.unwrap_or(v.route_epoch).wrapping_add(1))
        };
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
    pub(crate) fn clear_routing_history(&mut self) {
        self.clear_link_history = true;
    }
    pub(crate) fn leave_panel(&mut self) {
        if self.panels.expanded == Some(crate::pages::Section::Routing) {
            self.routing.close_editor();
            self.clear_link_history = true;
        }
        self.panels.confirm = None;
        self.settings.masked = true;
        self.mask.clear();
    }
    pub fn navigate(&mut self, page: Page) {
        self.scene.mode_picker.dismiss();
        self.sort_open = None;
        while self.popup.is_some() {
            self.dismiss();
        }
        self.directory.drag = None;
        self.mask.clear();
        if self.page == Page::Settings || page == Page::Settings {
            self.leave_panel();
            self.panels = Default::default();
        }
        self.tip = None;
        if self.target != page {
            self.audio.play(Cue::Nav(page as usize));
            self.target = page;
            self.page = page;
            self.page_age = 0.;
        }
    }
    pub fn dismiss(&mut self) {
        if let Some(p) = self.popup.take() {
            self.directory.hide_sensitive();
            if matches!(p, Popup::Manage(_) | Popup::Import | Popup::RenameManual(_)) {
                use zeroize::Zeroize;
                self.directory.alias.zeroize();
                self.clear_link_history = true;
                self.input.zeroize();
                self.focus_link = false;
                self.show_link = false;
                self.import_error = None;
                self.pending_import = None;
                self.browse_configs = false;
                self.file_import = false;
            }
            self.mask.clear();
            self.settings.masked = true;
            self.popup = self.parents.pop();
            self.pop_age = 1.;
            self.audio.play(Cue::Close);
        }
    }
    pub fn details_role(&self, v: &View, row: &controller::Row) -> zzzvpn_core::probe::Role {
        let picker = self.parents.iter().rev().find(|p| matches!(p, Popup::Pick(_) | Popup::Quick)).copied();
        if picker.is_some() || matches!(self.page, Page::Servers | Page::Stars) {
            crate::checks::list_role(v, picker)
        } else {
            crate::checks::home_role(v, row)
        }
    }
    pub fn open(&mut self, p: Popup) {
        if self.popup == Some(p) {
            return;
        }
        if self.popup == Some(Popup::Import) {
            self.dismiss();
        }
        if let Some(current) = self.popup {
            self.parents.push(current);
        }
        self.directory.hide_sensitive();
        self.settings.masked = true;
        self.tip = None;
        self.toast = None;
        if p == Popup::Import {
            self.directory.client = Default::default();
            self.focus_link = true;
        }
        self.popup = Some(p);
        self.start_menu();
        self.pop_age = 0.;
        self.audio.play(Cue::Open);
    }
    pub(crate) fn start_menu(&mut self) {
        self.scene.mode_picker.dismiss();
        self.scene.menu_age = 0.;
        self.scene.menu_origin = self.scene.trigger.take();
    }
    pub fn toggle(&mut self, v: &View) {
        self.dismiss();
        if !v.auto_pending && v.status.phase == Phase::Disconnecting {
            return;
        }
        if !v.auto_pending && !v.status.phase.is_active() {
            if v.selected().is_none() {
                self.open(if v.double { Popup::Pick(crate::groups::Hop::Exit) } else { Popup::Quick });
                return;
            }
            if v.double && v.entry_row().is_none() {
                self.open(Popup::Pick(crate::groups::Hop::Entry));
                return;
            }
        }
        if !v.auto_pending {
            self.attempted = true;
        }
        // Opening a picker is not a request for a VPN state transition.
        self.power_fx.command();
        #[cfg(feature = "ui-audit")]
        {
            self.qa.toggle_commands += 1;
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
    fn observe(&mut self, v: &View, minimized: bool) {
        if self.pending_route == Some(v.route_epoch) {
            self.pending_route = None;
        }
        if let Some((_, epoch)) = self.pending_mode
            && v.mode_epoch == epoch
        {
            self.pending_mode = None;
        }
        let phase = v.status.phase;
        self.session.observe(phase, v.status.connected_since_ms, zzzvpn_core::ipc::uptime_ms());
        let old = self.phase;
        #[cfg(feature = "demo-only")]
        if let Some(row) = v.rows.iter().find(|r| r.is_selected) {
            self.settings.demo_double = v.double;
            self.settings.demo_zone = v.auto_zone;
            self.settings.demo_pair = v.saved_pair;
            if !self.settings.demo_order.iter().copied().eq(v.groups.iter().map(|g| g.id)) {
                self.settings.demo_order = v.groups.iter().map(|g| g.id).collect();
            }
            self.settings.demo_entry = v.entry;
            self.settings.demo_server = row.id;
            self.settings.demo_mode = v.mode;
            self.settings.demo_lan = v.bypass_lan;
            self.settings.demo_protection = v.status.protection.enabled();
            self.settings.demo_routed = v.status.protection.mode() == Some(zzzvpn_core::ipc::KillSwitch::Routed);
        }
        let new_error = phase == Phase::Failed && v.status.message.as_ref().is_some_and(|s| *s != self.last_error);
        let visible =
            !self.hidden && !minimized && self.page == Page::Home && self.popup.is_none() && self.sort_open.is_none();
        let dial_visible = visible
            || (!self.hidden
                && !minimized
                && self.popup.is_none()
                && self.sort_open.is_none()
                && self.power_fx.was_drawn());
        self.power_fx.observe(v, new_error, dial_visible);
        if phase != old || new_error {
            self.phase_age = 0.;
            self.scene.was_online = old == Phase::Connected;
            self.scene.phase_time =
                if minimized || self.hidden || (phase == Phase::Connected && old != Phase::Connecting) {
                    10.
                } else {
                    0.
                };
            self.impact = Spring::default();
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
                        self.dismiss();
                    }
                }
                Phase::Connected => {
                    self.last_error.clear();
                    self.audio.play(Cue::Online);
                    if visible && old == Phase::Connecting {
                        self.impact.kick(17.);
                    }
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
                        || (!crate::OFFLINE && old == Phase::Connected);
                    if !v.auto_pending && (self.attempted || !self.last_error.contains("Служба") || old.is_active())
                    {
                        self.audio.play(Cue::Jam);
                        self.audio.play(if self.lost { Cue::Lost } else { Cue::Error });
                        if visible {
                            self.impact.kick(-21. * self.settings.alarm);
                        }
                    }
                }
            }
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
    /// A failed atomic rename must keep the new choices dirty. Delay retries
    /// during rendering and make one immediate attempt on hide or exit.
    fn save(&mut self, active: Option<&Context>) {
        if self.saved == self.settings {
            self.save_retry = None;
            return;
        }
        if active.is_some() && self.save_retry.is_some_and(|due| Instant::now() < due) {
            return;
        }
        if self.settings.save(crate::OFFLINE).is_ok() {
            self.saved = self.settings.clone();
            self.save_retry = None;
            return;
        }
        let delay = if self.save_retry.is_none() {
            self.notify("Не удалось сохранить настройки. Повторим попытку.", true);
            Duration::from_secs(2)
        } else {
            Duration::from_secs(15)
        };
        self.save_retry = Some(Instant::now() + delay);
        if let Some(ctx) = active {
            ctx.request_repaint_after(delay);
        }
    }
    pub(crate) fn rotate_window(&mut self, ctx: &Context) {
        self.layout.turn(ctx);
        self.tip = None;
        self.audio.play(Cue::Tab);
    }
    fn keys(&mut self, ui: &Ui, v: &View) {
        if ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O)) {
            self.rotate_window(ui.ctx());
            return;
        }
        if self.status_keys(ui, v) {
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
            let scope = self.list_scope();
            if matches!(self.popup, Some(Popup::Quick | Popup::Pick(_)))
                && self.directory.opened[scope].take().is_some()
            {
                self.audio.play(Cue::Close);
            } else if self.popup.is_some() {
                self.dismiss();
            } else if self.page == Page::Settings && self.settings_back() {
                self.audio.play(Cue::Close);
            } else if v.auto_pending || v.status.phase == Phase::Connecting {
                self.toggle(v);
            } else if self.directory.drag.take().is_some()
                || matches!(self.page, Page::Servers | Page::Stars)
                    && self.directory.clear_search(usize::from(self.page == Page::Stars))
            {
                self.audio.play(Cue::Cancel);
            } else {
                self.navigate(Page::Home);
            }
            return;
        }
        if self.popup.is_some() {
            return;
        }
        for (page, key) in PAGES.into_iter().zip([Key::Num1, Key::Num2, Key::Num3, Key::Num4]) {
            if ui.input(|i| i.modifiers.ctrl && i.key_pressed(key)) {
                self.navigate(page);
            }
        }
        if self.page == Page::Settings
            && self.panels.expanded == Some(crate::pages::Section::Routing)
            && self.routing.editing()
        {
            return;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter)) {
            self.toggle(v);
        }
        if self.page == Page::Home && ui.input(|i| i.key_pressed(Key::Space)) && ui.memory(|m| m.focused().is_none()) {
            self.toggle(v);
        }
        #[cfg(feature = "demo-only")]
        if ui.input(|i| i.key_pressed(Key::F8)) {
            self.open(Popup::Demo);
        }
    }
    fn render(&mut self, ui: &mut Ui, frame: &mut eframe::Frame, v: &View, dt: f32) {
        self.layout.update(ui.ctx(), frame, &mut self.settings, &mut self.native);
        let force = self.native.sample(ui.ctx(), frame, dt);
        self.power_fx.begin(
            ui.ctx().cumulative_frame_nr(),
            dt,
            force,
            (self.page == Page::Home || crate::layout::landscape(ui.max_rect().size()))
                && self.popup.is_none()
                && self.sort_open.is_none(),
        );
        self.world.begin(dt, force, &self.settings);
        self.world.pointer(ui.ctx(), dt);
        self.tip = None;
        let step = dt.min(0.06) * self.settings.speed;
        self.time += if dt > 0.4 { 0. } else { dt * self.settings.speed };
        self.elapsed += step;
        self.page_age += step;
        self.pop_age += step;
        self.phase_age += dt;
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
        self.wave.update(ui.ctx(), step, &mut self.settings.light);
        if ui.ctx().theme() == Theme::Light && !self.settings.light
            || ui.ctx().theme() == Theme::Dark && self.settings.light
        {
            ui.ctx().set_theme(if self.settings.light { Theme::Light } else { Theme::Dark });
        }
        self.scene.trigger = None;
        self.keys(ui, v);
        let dt_visual = if dt > 0.3 { -1. } else { self.world.dt };
        if !self.settings.reduced && !self.settings.eco {
            self.scene.idle += step;
        }
        #[cfg(feature = "ui-audit")]
        if let Some(t) = self.qa.background_time {
            self.scene.idle = t;
        }
        if dt_visual < 0. {
            self.scene.phase_time = 10.;
            self.scene.menu_age = 1.;
        } else {
            self.scene.phase_time += dt_visual;
            self.scene.menu_age += dt_visual;
        }
        self.world.active |= self.scene.nav.step(self.page, dt_visual, &self.settings);
        self.world.active |=
            self.scene.route.step(v.double, v.entry, v.selected().map(|r| r.id), dt_visual, &self.settings);
        self.scene
            .folds
            .retain(|key, fold| fold.step(!self.settings.collapsed.contains(key), dt_visual, self.settings.inertia));
        self.world.active |= !self.scene.folds.is_empty();
        let fading = self.dimming.update(
            self.page != Page::Home || self.popup.is_some(),
            self.sort_open.is_some(),
            step,
            self.settings.reduced,
        );
        let screen = ui.max_rect();
        let d = Canvas::new(ui, &self.settings);
        self.surface(ui, frame, &d, v, screen);
        self.application_files(ui.ctx(), frame, v);
        self.config_files(ui.ctx(), frame);
        self.wave.draw(&d.p, screen);
        self.audio.sync(&self.settings);
        if !ui.input(|i| i.pointer.any_down()) {
            self.save(Some(ui.ctx()));
        }
        let fast = fading
            || self.world.active
            || self.impact.moving()
            || self.unlock.moving()
            || self.page_age < 0.56
            || self.elapsed < 0.85
            || self.pop_age < 1.15
            || self.toast.as_ref().is_some_and(|t| t.age < 0.4 || t.age > 4.26)
            || v.status.phase == Phase::Connecting
            || v.status.phase == Phase::Disconnecting
            || (v.status.phase == Phase::Connected && self.scene.phase_time < 1.)
            || (v.status.phase == Phase::Failed && self.scene.phase_time < 0.35)
            || (self.sort_open.is_some() && self.scene.menu_age < 0.24);
        if self.native.dragging() || (fast && !self.settings.eco && !self.settings.reduced) {
            ui.ctx().request_repaint();
        } else {
            let delay = if fast {
                33
            } else if self.toast.is_some() {
                200
            } else {
                15000
            };
            ui.ctx().request_repaint_after(Duration::from_millis(delay));
        }
    }
}
impl eframe::App for Window {
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        #[cfg(feature = "ui-audit")]
        self.qa.schedule(ctx);
        let v = controller::read(&self.shared);
        #[cfg(feature = "ui-audit")]
        let v = self.qa.power_view(v);
        self.tray.show_phase(&v.status);
        if !ctx.input(|i| i.focused && i.viewport().minimized != Some(true)) {
            self.directory.hide_sensitive();
            self.settings.masked = true;
            self.show_link = false;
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
                self.save(None);
                self.closing = Some(Instant::now());
                if !crate::OFFLINE {
                    self.send(Action::Shutdown);
                }
            }
            if crate::OFFLINE || v.stopped || self.closing.is_some_and(|t| t.elapsed() > Duration::from_secs(24)) {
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
        if self.requests.routing.swap(false, Ordering::SeqCst) {
            self.show_section(crate::pages::Section::Routing);
        }
        if self.requests.show.swap(false, Ordering::SeqCst) {
            self.hidden = false;
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            #[cfg(not(feature = "ui-audit"))]
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        if std::mem::take(&mut self.close_clicked) {
            self.hidden = true;
            self.directory.hide_sensitive();
            self.settings.masked = true;
            self.show_link = false;
            self.save(None);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
        self.observe(&v, ctx.input(|i| i.viewport().minimized == Some(true)));
        if std::mem::take(&mut self.clear_link_history) {
            crate::edit::clear_history(ctx);
            TextEdit::store_state(ctx, Id::unique("manual-title"), Default::default());
            TextEdit::store_state(ctx, Id::unique("routing-secret"), Default::default());
        }
    }
    fn raw_input_hook(&mut self, _ctx: &Context, input: &mut RawInput) {
        #[cfg(feature = "ui-audit")]
        self.inject(_ctx, input);
        #[cfg(feature = "demo-only")]
        if self.snapshot.is_some() {
            return;
        }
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
            self.scene.mode_picker.dismiss();
        }
        if self.hidden || ui.input(|i| i.viewport().minimized == Some(true)) {
            self.native.suspend();
            self.world.suspend();
            self.panels.suspend();
            self.scene = crate::scene::Scene { phase_time: 10., menu_age: 1., ..Default::default() };
            self.power_fx.hide();
            self.impact = Spring::default();
            self.mask.clear();
            self.last = Instant::now();
            return;
        }
        #[cfg(feature = "ui-audit")]
        self.qa.rendering();
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32();
        self.last = now;
        let v = controller::read(&self.shared);
        #[cfg(feature = "ui-audit")]
        let v = self.qa.power_view(v);
        CentralPanel::default().frame(Frame::NONE).show(ui, |ui| self.render(ui, frame, &v, dt));
        #[cfg(feature = "ui-audit")]
        self.qa.measure(ui.ctx(), now, dt, &self.dimming, &self.scene, &v, &self.power_fx);
        #[cfg(feature = "demo-only")]
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.update(ui.ctx(), self.elapsed);
        }
    }
}
impl Window {
    #[cfg(feature = "ui-audit")]
    pub(crate) fn audit_show_request(&self) -> impl FnOnce() + Send + 'static {
        let request = self.requests.clone();
        move || request.show.store(true, Ordering::SeqCst)
    }
    pub fn hide(&mut self, ctx: &Context) {
        self.close_clicked = true;
        ctx.request_repaint();
    }
    pub fn quit(&self, ctx: &Context) {
        self.requests.quit.store(true, Ordering::SeqCst);
        ctx.request_repaint();
    }
}
