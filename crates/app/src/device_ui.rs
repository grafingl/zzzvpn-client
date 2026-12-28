//! Device privacy panel. UI state and secrets are separate from View, the
//! protected profile library and the service protocol.
use crate::{
    art::{CC, Canvas, Icon, LC},
    audio::Cue,
    controller::{Action, View},
    theme::*,
    window::{Popup, Window},
};
use eframe::egui::*;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc::Receiver,
};
use zzzvpn_core::{
    device::{
        self, DeviceProfile, Field, Library, Mode, Rule,
        report::{Network, ResultCode, State},
    },
    ipc::Phase,
};
mod editor;
mod review;
mod transfer;
mod verify;

static TICKET: AtomicU64 = AtomicU64::new(1);

pub struct Adapter {
    name: String,
    details: String,
    features: String,
    limits: String,
    pub(crate) max_texture: u32,
}
impl Adapter {
    pub fn read(render: &egui_wgpu::RenderState) -> Self {
        let a = &render.adapter;
        let info = a.get_info();
        let limits = a.limits();
        Self {
            name: info.name,
            details: format!("{:?} · {:?} · {}", info.backend, info.device_type, info.driver),
            features: format!("{:?}", a.features()).replace(" | ", ", "),
            limits: format!("{limits:#?}"),
            max_texture: limits.max_texture_dimension_2d,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Default, Debug, Hash)]
enum Page {
    #[default]
    Library,
    Edit,
    Field(Field),
    Regions,
    Adapter,
    Review,
    Confirm,
    Verify,
    File(bool),
    Help,
}
#[derive(Clone, Copy, Default, PartialEq)]
enum Source {
    #[default]
    Edit,
    New,
    Copy,
    Variant,
    Import,
    Rename,
}
struct Proposal {
    title: String,
    next: Library,
    before: Library,
    origin: Page,
    detail: String,
}
#[derive(Default)]
pub struct Panel {
    page: Page,
    epoch: u64,
    group: usize,
    draft: DeviceProfile,
    edit_id: Option<u64>,
    source: Source,
    original: Option<DeviceProfile>,
    proposal: Option<Proposal>,
    undo: Option<Library>,
    saving: Option<Library>,
    pending: Option<u64>,
    file: transfer::Form,
    worker: Option<Receiver<Result<Option<DeviceProfile>, String>>>,
    message: Option<(String, bool)>,
    show: bool,
    expanded: bool,
    rule_page: usize,
    cards: bool,
    columns: usize,
    last_panel: Option<(Page, u64, bool)>,
    country: String,
    language: String,
    roll: usize,
}
fn pick(list: &Library) -> Option<&DeviceProfile> {
    list.entries.get(&list.selected)
}
fn state(v: &View) -> &'static str {
    let live = v.status.device.state;
    match live {
        State::Restoring | State::Failed => live.label(),
        _ if !v.device.enabled => "Выключен",
        State::Restored if v.status.device.id != Some(v.device.selected) => "При подключении",
        State::Off if !v.status.phase.is_active() => "При подключении",
        State::Off => "Не подтверждён",
        _ => live.label(),
    }
}
fn name(v: &View) -> &str {
    let active = &v.status.device;
    if active.id.is_some() && !active.name.is_empty() && v.status.phase.is_active() {
        return &active.name;
    }
    pick(&v.device).map_or("Нет профиля", |p| p.name.as_str())
}
pub fn caption(v: &View) -> String {
    format!("{} · {}", name(v), state(v))
}
fn tint(v: &View, d: &Canvas) -> Ink {
    match v.status.device.state {
        State::Failed | State::Restoring => d.c.warning,
        State::Partial | State::Waiting | State::Applying => {
            if d.c.light {
                rgb(0x9c4800)
            } else {
                ORANGE
            }
        }
        State::Applied => {
            if d.c.light {
                rgb(0x376d00)
            } else {
                LIME
            }
        }
        _ => d.c.muted,
    }
}
pub(crate) fn split(v: &View) -> bool {
    if !v.device.enabled || v.status.phase != Phase::Connected {
        return false;
    }
    let current = network(v);
    current.lan || current.direct
}
fn network(v: &View) -> Network {
    let selected =
        v.routing.enabled.and_then(|id| v.routing.profiles.iter().find(|p| p.id == id)).map(|p| &p.bundle.model);
    Network {
        tun: v.mode == zzzvpn_core::config::Mode::Tun,
        double: v.double,
        lan: v.bypass_lan,
        direct: selected.is_some_and(|p| p.has_direct()),
        blocked: selected.is_some_and(|p| !p.block_ip.is_empty() || !p.block_sites.is_empty()),
        guarded: v.status.protection.enabled(),
    }
}
pub fn clear_history(ctx: &Context) {
    for label in ["fp-password", "fp-repeat", "fp-location", "fp-name", "fp-value", "fp-cc", "fp-tag"] {
        let id = Id::unique(label);
        ctx.memory_mut(|m| m.surrender_focus(id));
        TextEdit::store_state(ctx, id, Default::default());
    }
}

struct Body<'a> {
    app: &'a mut Window,
    ui: &'a mut Ui,
    d: Canvas,
    v: &'a View,
    width: f32,
    y: f32,
}
impl Body<'_> {
    fn small(&self) -> bool {
        self.width < 555.
    }
    fn text(&mut self, text: impl Into<String>, size: f32, ink: Ink) {
        let d = &self.d;
        let g = d.p.layout(text.into(), FontId::proportional(size * d.k * d.font), ink, (self.width - 4.) * d.k);
        let height = g.size().y / d.k;
        d.p.galley(d.xy(0., self.y), g, ink);
        self.y += height + 9.;
    }
    fn note(&mut self, text: impl Into<String>) {
        self.text(text, 13.4, self.d.c.muted);
    }
    fn section(&mut self, title: &str) {
        self.y += 6.;
        self.d.heavy(0., self.y + 11., title, if self.small() { 15.2 } else { 16.6 }, self.d.c.text, LC);
        self.y += 33.;
    }
    fn buttons(&mut self, id: &str, items: &[&str], columns: usize, primary: Option<usize>) -> Option<usize> {
        let cols = columns.min(items.len()).max(1);
        let width = (self.width - 11. * (cols - 1) as f32) / cols as f32;
        let mut choice = None;
        for (i, &item) in items.iter().enumerate() {
            let r = self.d.rect((i % cols) as f32 * (width + 11.), self.y + (i / cols) as f32 * 49., width, 38.);
            if self.app.button(self.ui, &self.d, ("device", id, i), r, item, primary == Some(i)) {
                choice = Some(i);
            }
        }
        self.y += items.len().div_ceil(cols) as f32 * 49.;
        choice
    }
    fn button(&mut self, id: &str, title: &str, primary: bool) -> bool {
        self.buttons(id, &[title], 1, primary.then_some(0)).is_some()
    }
    fn toggle(&mut self, label: &str, on: bool) -> bool {
        let mut d = self.d.clone();
        if self.small() {
            d.font = d.font.min(0.98)
        }
        let next = self.app.switch(self.ui, &d, (0., self.y + 21., self.width), label, on);
        self.y += 45.;
        next != on
    }
    fn input(&mut self, id: &'static str, value: &mut String, hint: &str, secret: bool, max: usize) {
        let d = &self.d;
        let r = d.rect(0., self.y, self.width, 42.);
        d.fill(r, 12., d.c.bg);
        let rect = r.shrink2(vec2(12., 9.) * d.k);
        let res = self.ui.put(
            rect,
            TextEdit::singleline(value)
                .id(Id::unique(id))
                .password(secret)
                .hint_text(hint)
                .char_limit(max)
                .text_color(d.c.text)
                .frame(Frame::NONE)
                .font(FontId::proportional(15.3 * d.k * d.font))
                .desired_width(rect.width()),
        );
        d.border(r, 12., if res.has_focus() { 2. } else { 1. }, if res.has_focus() { ORANGE } else { d.c.edge });
        crate::edit::feedback(&mut self.app.audio, &res);
        self.y += 52.;
    }
    fn item(&mut self, id: impl std::hash::Hash + std::fmt::Debug, title: &str, summary: &str, selected: bool) -> bool {
        let d = &self.d;
        let r = d.rect(0., self.y, self.width, 58.);
        let touch =
            self.app.hit(self.ui, d, ("fp-item", &id), r, crate::physics::Kind::Nav, &format!("{title}. {summary}"));
        let c = d.c;
        let hot = touch.over();
        let p = Canvas { o: touch.rect.left_top(), ..d.clone() };
        let ink = if hot { BLACK } else { c.text };
        p.fill(touch.rect, 14., if hot { YELLOW } else { c.raised });
        if selected {
            p.border(touch.rect, 14., 1.7, if c.light { BLACK } else { YELLOW });
        }
        p.dot(
            18.,
            28.,
            4.7,
            if hot {
                BLACK
            } else if selected {
                if c.light { BLACK } else { YELLOW }
            } else {
                c.muted
            },
        );
        self.app.marquee(
            self.ui,
            &p,
            ("fp-title", &id),
            (33., 18., self.width - 78.),
            title,
            15.2,
            ink,
            true,
            touch.res.has_focus(),
        );
        self.app.marquee(
            self.ui,
            &p,
            ("fp-sub", &id),
            (33., 40., self.width - 78.),
            summary,
            12.4,
            if hot { BLACK } else { c.muted },
            false,
            touch.res.has_focus(),
        );
        p.icon(Icon::Chevron, self.width - 21., 29., 14., ink, -std::f32::consts::FRAC_PI_2);
        self.y += 67.;
        touch.clicked()
    }
}
impl Panel {
    pub fn mask(&mut self) {
        self.show = false;
    }
    fn go(&mut self, page: Page) {
        self.epoch = self.epoch.wrapping_add(1);
        self.page = page;
        self.message = None;
        self.show = false;
        self.rule_page = 0;
        self.expanded = false;
    }
    pub fn back(&mut self, ctx: &Context) -> bool {
        if self.page == Page::File(false) && self.worker.is_some() {
            // Cancelling a password check drops its channel. A late decrypted
            // profile can never reach the editor or alter the selected entry.
            self.worker = None;
        }
        if self.pending.is_some() || self.worker.is_some() {
            return true;
        }
        let page = match self.page {
            Page::Library => return false,
            Page::Field(_) | Page::Regions | Page::Adapter => Page::Edit,
            Page::Review if !matches!(self.source, Source::Import | Source::Variant) => Page::Edit,
            Page::Confirm => self.proposal.take().map_or(Page::Library, |p| p.origin),
            _ => Page::Library,
        };
        self.file = Default::default();
        clear_history(ctx);
        self.go(page);
        true
    }
    pub fn clean(&mut self) {
        let undo = self.undo.take();
        *self = Self { undo, ..Default::default() };
    }
    fn tell(&mut self, text: impl Into<String>, bad: bool) {
        self.message = Some((text.into(), bad));
    }
    fn begin(&mut self, b: &Body<'_>, source: Source, p: DeviceProfile) {
        self.source = source;
        self.edit_id = pick(&b.v.device).map(|_| b.v.device.selected);
        self.original = None;
        self.draft = p;
        self.group = 0;
        self.go(if matches!(source, Source::Variant | Source::Import) { Page::Review } else { Page::Edit });
    }
    fn propose(&mut self, b: &Body<'_>, title: &str, next: Library, detail: &str) {
        if let Err(message) = next.validate() {
            self.tell(message, true);
            return;
        }
        self.proposal = Some(Proposal {
            title: title.into(),
            next,
            before: (*b.v.device).clone(),
            origin: self.page,
            detail: detail.into(),
        });
        self.go(Page::Confirm);
    }
    fn commit(&mut self, b: &Body<'_>, next: Library) {
        let id = TICKET.fetch_add(1, Ordering::Relaxed);
        self.saving = Some((*b.v.device).clone());
        self.pending = Some(id);
        b.app.send(Action::Device(id, Box::new(next)));
    }
    fn poll(&mut self, w: &mut Window, v: &View) {
        self.poll_file(v);
        if let Some((id, result)) = &v.device_result
            && Some(*id) == self.pending
        {
            self.pending = None;
            let previous = self.saving.take();
            match result {
                Ok(()) => {
                    if let Some(prev) = previous {
                        self.undo = Some(prev);
                        self.proposal = None;
                        self.go(Page::Library);
                        self.tell(
                            if w.demo {
                                "Сохранено в памяти демо."
                            } else {
                                "Настройки сохранены."
                            },
                            false,
                        );
                    } else {
                        self.tell(
                            if w.demo {
                                "Демонстрационные данные обновлены."
                            } else {
                                "Параметры перечитаны в сеансе Windows."
                            },
                            false,
                        );
                    }
                    w.audio.play(Cue::Notify);
                }
                Err(error) => {
                    self.tell(error, true);
                    w.audio.play(Cue::Error);
                }
            }
        }
    }
    fn title(&self) -> &'static str {
        match self.page {
            Page::Library => "Отпечаток устройства",
            Page::Edit => match self.source {
                Source::New => "Создать профиль",
                Source::Copy => "Дублировать профиль",
                Source::Rename => "Переименовать",
                _ => "Изменить профиль",
            },
            Page::Field(_) => "Параметр профиля",
            Page::Regions => "Языки по регионам",
            Page::Adapter => "Графический адаптер",
            Page::Review => "Сравнение профилей",
            Page::Confirm => "Подтверждение",
            Page::Verify => "Проверить отпечаток",
            Page::File(true) => "Сохранить в файл",
            Page::File(false) => "Загрузить из файла",
            Page::Help => "Область действия",
        }
    }

    fn draw(&mut self, w: &mut Window, ui: &mut Ui, d: &Canvas, v: &View, screen: Rect) {
        self.poll(w, v);
        let span = (screen.width() / d.k - 24.).min(if self.page == Page::Verify { 1010. } else { 800. });
        let height = (screen.height() / d.k - 32.).min(if span < 500. { 850. } else { 642. });
        let shift = if w.settings.reduced { 0. } else { (1. - (w.pop_age * 4.4).min(1.)).powi(3) * -40. };
        let a = Canvas {
            o: screen.center() - vec2(span / 2., height / 2. - shift) * d.k,
            font: d.font.min(1.11),
            ..d.clone()
        };
        let c = d.c;
        d.fill(screen, 0., alpha(BLACK, 0.70));
        a.plate(a.rect(0., 0., span, height), 25., c.plate, 7.);
        let busy = self.pending.is_some() || self.worker.is_some();
        let small = span < 555.;
        let pad = if small { 18. } else { 28. };
        if self.page != Page::Library {
            if w.button(ui, &a, "fp-back", a.rect(14., 17., 46., 39.), "‹", false) {
                self.back(ui.ctx());
                w.audio.play(Cue::Cancel);
                return;
            }
        } else {
            a.stripes(pad, 29., 3, 15., if c.light { BLACK } else { YELLOW });
        }
        let x = if small { 72. } else { 82. };
        a.label(x, 20., if w.demo { "ПРИВАТНОСТЬ    /    ДЕМО" } else { "ПРИВАТНОСТЬ" }, 10.5, c.muted, LC);
        a.title(x, 44., self.title(), if small { 16.9 } else { 22. }, c.text, LC);
        if w.icon_button(ui, &a, "fp-close", a.rect(span - 54., 16., 38., 38.), Icon::Close, "Закрыть")
            && (!busy || self.page == Page::File(false))
        {
            clear_history(ui.ctx());
            w.dismiss();
            return;
        }
        let bottom = if busy {
            65.
        } else if let Some((msg, _)) = &self.message {
            31. + a
                .p
                .layout(msg.clone(), FontId::proportional(13.2 * d.k * a.font), c.text, (span - 2. * pad) * a.k)
                .size()
                .y
                / a.k
        } else {
            15.
        };
        let bounds = a.rect(pad, 76., span - 2. * pad, height - 76. - bottom);
        let visible = (self.page, self.epoch, small);
        let reset = self.last_panel.replace(visible) != Some(visible);
        let mut front = ui.new_child(UiBuilder::new().id_salt(("fp", self.page, small)).max_rect(bounds));
        front.set_clip_rect(bounds);
        if busy {
            front.disable();
        }
        let mut scroll = ScrollArea::vertical().id_salt("fp-scroll").auto_shrink(false);
        if reset {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show(&mut front, |ui| {
            let d = Canvas { o: ui.max_rect().min, p: a.p.with_clip_rect(ui.clip_rect()), ..a.clone() };
            let width = (bounds.width() / d.k - 13.).max(200.);
            let mut b = Body { app: w, ui, d, v, width, y: 4. };
            match self.page {
                Page::Library => self.library(&mut b),
                Page::Edit => self.editor(&mut b),
                Page::Field(f) => self.field(&mut b, f),
                Page::Adapter => self.adapter(&mut b),
                Page::Regions => self.regions(&mut b),
                Page::Review => self.review(&mut b),
                Page::Confirm => self.confirm(&mut b),
                Page::Verify => self.verify(&mut b),
                Page::File(save) => self.file_panel(&mut b, save),
                Page::Help => self.help(&mut b),
            }
            b.ui.set_height((b.y + 9.) * b.d.k);
        });
        if busy {
            a.label(
                span * 0.5,
                height - 36.,
                if self.pending.is_some() {
                    "Ожидание подтверждения…"
                } else {
                    "Проверка защищённого файла…"
                },
                14.,
                c.text,
                CC,
            );
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        } else if let Some((text, error)) = &self.message {
            a.line((pad, height - bottom + 2.), (span - pad, height - bottom + 2.), 1., c.edge);
            a.wrap(pad, height - bottom + 12., span - 2. * pad, text, 13.2, if *error { c.warning } else { c.text });
        }
    }

    fn library(&mut self, b: &mut Body<'_>) {
        let v = b.v;
        let list = &*v.device;
        let c = b.d.c;
        let selected = pick(list);
        let small = b.small();
        let h = if small { 107. } else { 80. };
        b.d.fill(b.d.rect(0., b.y, b.width, h), 17., c.raised);
        let color = tint(v, &b.d);
        b.d.dot(18., b.y + 22., 4.7, color);
        b.d.label(32., b.y + 22., format!("Профиль   /   {}", state(v)), 13., color, LC);
        let avail = if small { b.width - 42. } else { b.width - 296. };
        b.app.marquee(b.ui, &b.d, "fp-current", (17., b.y + 51., avail), name(v), 19., c.text, true, false);
        let r = if small {
            b.d.rect(15., b.y + 68., b.width - 30., 30.)
        } else {
            b.d.rect(b.width - 253., b.y + 19., 235., 41.)
        };
        if b.app.button(b.ui, &b.d, "fp-verify", r, "Проверить отпечаток", true) {
            self.open_verify(b);
            return;
        }
        b.y += h + 9.;
        if let Some(profile) = selected {
            if b.toggle("Применять при подключении VPN", list.enabled) {
                let mut next = list.clone();
                next.enabled = !next.enabled;
                self.propose(b, if next.enabled { "Включить профиль" } else { "Отключить профиль" }, next, "");
                return;
            }
            if v.status.phase == Phase::Connected && list.enabled || v.status.device.state == State::Restoring {
                b.text(&v.status.device.note, 13.4, c.text);
                if v.status.device.multiple_users {
                    b.text("Несколько сеансов Windows. Пояс общий для всех.", 13.5, c.warning);
                }
            }
            b.note(format!(
                "{}  ·  {}",
                network(v).coverage(),
                if v.double { "Цепочка через A до выхода B" } else { "Один сервер" }
            ));
            b.section("Выбранный профиль");
            match b.buttons(
                "actions",
                &["Изменить", "Переименовать", "Дублировать", "Сменить отпечаток"],
                if small { 2 } else { 4 },
                None,
            ) {
                Some(0) => self.begin(b, Source::Edit, profile.clone()),
                Some(1) => self.begin(b, Source::Rename, profile.clone()),
                Some(2) => {
                    let mut p = profile.clone();
                    p.name = copy_name(&p.name, "копия");
                    self.begin(b, Source::Copy, p);
                }
                Some(3) => {
                    self.roll = self.roll.wrapping_add(1);
                    if let Some(variant) = profile.variant(self.roll) {
                        self.begin(b, Source::Variant, variant)
                    } else {
                        self.tell("Менять нечего. Для варианта задайте вручную регион, форматы или пояс и снимите закрепление.",false)
                    }
                }
                _ => {}
            }
            if let Some(i) = b.buttons("files", &["Сохранить в файл", "Загрузить из файла"], 2, None)
            {
                self.file = Default::default();
                self.go(Page::File(i == 0));
            }
        }
        if selected.is_none() && b.button("file-first", "Загрузить из файла", false) {
            self.go(Page::File(false));
        }
        b.section(&format!("Мои профили   /   {}", list.entries.len()));
        if b.button("new", "Создать", false) {
            self.begin(
                b,
                Source::New,
                DeviceProfile { name: format!("Профиль {}", list.entries.len() + 1), ..Default::default() },
            );
        }
        for (&id, p) in &list.entries {
            let active = id == list.selected;
            let info = if active {
                "Выбран · открыть редактор"
            } else {
                "Сравнить и выбрать"
            };
            if b.item(("profile", id), &p.name, info, active) {
                if active {
                    self.begin(b, Source::Edit, p.clone())
                } else {
                    let mut next = list.clone();
                    next.selected = id;
                    self.propose(b, "Выбрать профиль", next, "");
                }
            }
        }
        if let Some(old) = self.undo.clone()
            && b.button("undo", "Вернуться к предыдущему", false)
        {
            self.propose(
                b,
                "Вернуться к предыдущему",
                old,
                "Будет возвращён предыдущий список профилей. Подписки и серверы сохранятся.",
            );
        }
        b.section("Совместимые приложения");
        if b.toggle("Временные политики браузеров", list.browser_consent) {
            let mut next = list.clone();
            next.browser_consent = !next.browser_consent;
            self.propose(b,"Политики браузеров",next,"Разрешение действует только на этом компьютере. Сайтам не выдаются разрешения на камеру, микрофон или местоположение.");
        }
        b.note("По отдельному согласию ZZZvpn меняет поддерживаемые политики Edge, Chrome и Firefox в вашей учётной записи Windows.");
        if b.button("help", "Границы защиты и маршруты", false) {
            self.go(Page::Help);
        }
        if let Some(profile) = selected
            && b.app.danger_button(b.ui, &b.d, "fp-delete", b.d.rect(0., b.y, b.width, 38.), "Удалить", false)
        {
            let mut next = list.clone();
            next.remove(list.selected);
            self.propose(
                b,
                "Удалить профиль",
                next,
                &format!(
                    "Профиль «{}» будет удалён из локальной библиотеки. Экспортированные файлы сохранятся.",
                    profile.name
                ),
            );
        }
        b.y += 51.;
    }
}
fn copy_name(name: &str, tail: &str) -> String {
    let base = name.chars().take(60usize.saturating_sub(tail.chars().count())).collect::<String>();
    format!("{} · {tail}", base.trim())
}
impl Window {
    pub fn device_dialog(&mut self, ui: &mut Ui, d: &Canvas, v: &View, screen: Rect) {
        let mut panel = std::mem::take(&mut self.device);
        panel.draw(self, ui, d, v, screen);
        if self.popup != Some(Popup::Device) {
            panel.clean();
        }
        self.device = panel;
    }
    pub fn device_shortcut(&mut self, ui: &Ui, d: &Canvas, v: &View, r: Rect) {
        let label = caption(v);
        let t =
            self.hit(ui, d, "device-shortcut", r, crate::physics::Kind::Nav, &format!("Отпечаток устройства. {label}"));
        let p = Canvas { o: t.rect.left_center(), ..d.clone() };
        let width = t.rect.width() / d.k;
        let over = t.over();
        let color = if over { BLACK } else { d.c.text };
        p.fill(t.rect, 16., if over { YELLOW } else { d.c.plate });
        p.icon(Icon::Eye, 19., 0., 16.8, color, t.pose.angle);
        self.marquee(ui, &p, "fp-home", (36., -8., width - 45.), name(v), 13.1, color, true, t.res.has_focus());
        self.marquee(
            ui,
            &p,
            "fp-state",
            (36., 9., width - 45.),
            state(v),
            11.7,
            if over { BLACK } else { tint(v, d) },
            false,
            t.res.has_focus(),
        );
        self.tooltip(&t, format!("Отпечаток устройства   ·   Ctrl+I\n{label}\n{}", v.status.device.note));
        if t.clicked() {
            self.open(Popup::Device);
        }
    }
}
