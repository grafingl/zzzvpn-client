//! Named destinations keep the tray, bottom bar and settings in sync.
use crate::{
    art::{CC, Canvas, Icon, LC},
    audio::Cue,
    controller::{Action, View},
    physics::Kind,
    scene::Fold,
    theme::*,
    visual::Face,
    widgets::Touch,
    window::{Page, Popup, Window},
};
use eframe::egui::*;
use zzzvpn_core::{
    config::Mode,
    ipc::{KillSwitch, Phase, Protection},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Section {
    Connection,
    Routing,
    Login,
    Zone,
    Diagnostics,
    Appearance,
    About,
}
const SECTIONS: [(Section, Icon, &str); 7] = [
    (Section::Connection, Icon::Connection, "Соединение"),
    (Section::Routing, Icon::Route, "Маршрутизация"),
    (Section::Login, Icon::Login, "Автозапуск и подключение"),
    (Section::Zone, Icon::Zone, "Часовой пояс"),
    (Section::Diagnostics, Icon::Diagnostics, "Диагностика"),
    (Section::Appearance, Icon::Sun, "Оформление, движение и звук"),
    (Section::About, Icon::Info, "О программе"),
];
const LIST_TOP: f32 = 62.;
// Even at the minimum height leave the first control below the last
// header visible, without moving an open header away from the mouse.
fn row_step(viewport: f32) -> f32 {
    ((viewport - LIST_TOP - 60.) / SECTIONS.len() as f32).clamp(47., 56.)
}
const LIST_BOTTOM: f32 = 12.;
const INNER_WIDTH: f32 = 376.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Confirm {
    Protection,
    Reset,
}

/// A pending choice is not a confirmed policy. Drop stale confirmations if
/// an elevation request, another session or recovery changed the actual mode.
#[derive(Clone, Copy)]
pub(crate) struct PolicyChange {
    pub from: KillSwitch,
    pub selected: KillSwitch,
}
impl Default for PolicyChange {
    fn default() -> Self {
        Self { from: KillSwitch::Off, selected: KillSwitch::Strict }
    }
}
impl PolicyChange {
    pub fn valid(self, status: Protection, applying: bool) -> bool {
        !applying && status.mode() == Some(self.from) && self.selected.enabled() && self.selected != self.from
    }
    pub fn action(self) -> &'static str {
        if crate::OFFLINE {
            "Проверить в демо"
        } else if self.from.enabled() {
            "Сменить режим"
        } else {
            "Включить защиту"
        }
    }
}

/// The status strip and the inline settings panel present the same warning.
/// Measure the actual lines before expanding the popover at any font scale.
pub(crate) struct ProtectionNotice {
    rows: Vec<(std::sync::Arc<Galley>, Ink, f32)>,
    pub height: f32,
}
impl ProtectionNotice {
    pub fn new(d: &Canvas, width: f32, mode: KillSwitch) -> Self {
        let detail = if mode == KillSwitch::Routed {
            "Без VPN работают только правила «Напрямую», пока запущен ZZZvpn. При выходе доступ закрывается."
        } else {
            "Без VPN интернет и LAN заблокированы. Профили с прямыми правилами недоступны."
        };
        let mut height = 0.;
        let mut rows = Vec::new();
        for (text, size, color) in [
            (detail, 14., d.c.text),
            ("Защита всего ПК сохранится после перезагрузки. Активный VPN переподключится.", 13.5, d.c.muted),
            ("Восстановление в PowerShell администратора", 13., d.c.muted),
            (crate::compact::RECOVERY, 13., d.c.text),
            ("Не включайте через удалённый рабочий стол.", 14., d.c.warning),
        ] {
            let g = d.p.layout(text.to_owned(), FontId::proportional(size * d.k * d.font), color, width * d.k);
            let line = g.size().y / d.k + 12.;
            rows.push((g, color, height));
            height += line;
        }
        Self { rows, height }
    }
    pub fn paint(&self, d: &Canvas, available: f32) {
        for (line, ink, y) in &self.rows {
            // Reveal each complete paragraph only after it clears the button row.
            let room = available - (*y + line.size().y / d.k);
            if room > 0. {
                d.fade(crate::scene::smooth(room / 10.)).p.galley(d.xy(0., *y), line.clone(), *ink);
            }
        }
    }
}

/// At most one inline group is open. Dialogs leave this state untouched.
pub(crate) struct Panels {
    pub(crate) expanded: Option<Section>,
    next_scroll: Option<f32>,
    scroll_from: Option<(f32, Fold)>,
    folds: Option<[Fold; SECTIONS.len()]>,
    heights: [f32; SECTIONS.len()],
    pub(crate) confirm: Option<Confirm>,
    protection: PolicyChange,
    previous: Option<(Page, Option<Popup>)>,
}

impl Default for Panels {
    fn default() -> Self {
        Self {
            expanded: Some(Section::Connection),
            next_scroll: Some(0.),
            scroll_from: None,
            folds: None,
            heights: [0.; SECTIONS.len()],
            confirm: None,
            protection: PolicyChange::default(),
            previous: None,
        }
    }
}
impl Panels {
    pub(crate) fn suspend(&mut self) {
        self.folds = None;
        self.scroll_from = None;
    }
    pub(crate) fn reveal_routing(&mut self, nested: bool, viewport: f32) {
        // Align an opened routing editor just under its own section title.
        let index = SECTIONS.iter().position(|(section, _, _)| *section == Section::Routing).unwrap_or_default();
        self.next_scroll = Some(if nested { LIST_TOP + index as f32 * row_step(viewport) - 5. } else { 0. });
    }
    fn toggle(&mut self, section: Section, index: usize, offset: f32, viewport: f32) {
        self.confirm = None;
        let opening = self.expanded != Some(section);
        self.expanded = opening.then_some(section);

        // All headers above the target are now collapsed. Keep the existing
        // position where possible. Clamp before the next layout so that a
        // long panel never leaves a blank frame while the scroll area shrinks.
        let step = row_step(viewport);
        let top = LIST_TOP + index as f32 * step;
        let collapsed_height = LIST_TOP + SECTIONS.len() as f32 * step + LIST_BOTTOM;
        let next = if opening {
            let max_scroll = (top - 5.).max(0.);
            offset.clamp(0., max_scroll)
        } else {
            offset.clamp(0., (collapsed_height - viewport).max(0.))
        };
        self.next_scroll = Some(next);
        self.scroll_from = ((next - offset).abs() > 1.).then_some((offset, Fold::at(false)));
    }
}

impl Window {
    /// Shortcuts and normal settings clicks use exactly the same controls.
    pub(crate) fn show_section(&mut self, section: Section) {
        if self.popup == Some(Popup::Import) {
            self.dismiss();
        }
        if self.page != Page::Settings {
            let previous = (self.page, self.popup);
            self.navigate(Page::Settings);
            self.panels.previous = Some(previous);
        } else {
            self.leave_panel();
        }
        self.panels.expanded = Some(section);
        self.panels.next_scroll = Some(0.);
        self.tip = None;
        self.toast = None;
    }
    fn return_from_settings(&mut self) {
        if let Some((page, popup)) = self.panels.previous.take() {
            self.navigate(page);
            if let Some(p) = popup {
                self.open(p);
            }
        }
    }
    pub(crate) fn settings_back(&mut self) -> bool {
        if self.panels.confirm.take().is_some() {
            return true;
        }
        if self.panels.expanded == Some(Section::Routing) && self.routing.back() {
            self.panels.next_scroll = Some(0.);
            return true;
        }
        if self.panels.previous.is_some() {
            self.return_from_settings();
            return true;
        }
        false
    }
    pub fn preferences(&mut self, ui: &mut Ui, d: &Canvas, v: &View) {
        let viewport = ui.max_rect().height() / d.k;
        let step = row_step(viewport);
        let mut scroll = ScrollArea::vertical().id_salt("preferences").auto_shrink(false);
        if let Some(y) = self.panels.next_scroll.take() {
            let mut target = y;
            if let Some((from, mut tween)) = self.panels.scroll_from.take()
                && !ui.input(|i| i.smooth_scroll_delta.y != 0. || i.pointer.primary_down())
                && tween.step(true, self.world.dt, self.settings.inertia)
            {
                target = from + (y - from) * tween.amount();
                self.panels.next_scroll = Some(y);
                self.panels.scroll_from = Some((from, tween));
                self.world.active = true;
            }
            scroll = scroll.vertical_scroll_offset(target * d.k);
        }
        let current = self.panels.expanded;
        let mut folds =
            self.panels.folds.unwrap_or_else(|| SECTIONS.map(|(section, _, _)| Fold::at(Some(section) == current)));
        for (f, (section, _, _)) in folds.iter_mut().zip(SECTIONS) {
            self.world.active |= f.step(Some(section) == current, self.world.dt, self.settings.inertia);
        }
        self.panels.folds = Some(folds);
        scroll.show(ui, |ui| {
            let p = Canvas { o: ui.max_rect().min, p: d.p.with_clip_rect(ui.clip_rect()), ..d.clone() };
            let c = p.c;
            let from_link = self.panels.previous.is_some();
            if from_link && self.icon_button(ui, &p, "settings-return", p.rect(13., 9., 40., 40.), Icon::Back, "Назад")
            {
                self.return_from_settings();
                return;
            }
            p.title(if from_link { 64. } else { 24. }, 30., "Настройки", 24., c.text, LC);
            let mut toggle = None;
            let mut y = LIST_TOP;
            for (index, (section, icon, text)) in SECTIONS.into_iter().enumerate() {
                let active = Some(section) == current;
                let icon = if section == Section::Appearance && c.light { Icon::Moon } else { icon };
                let r = p.rect(20., y, 408., step - 5.);
                let center = y + (step - 6.) * 0.5;
                let t = self.hit(ui, &p, ("settings", section), r, Kind::Nav, text);
                ui.ctx().accesskit_node_builder(t.res.id, |node| node.set_expanded(active));
                let color = if active && !c.light { YELLOW } else { c.text };
                let fold = folds[index];
                let indicator = std::f32::consts::PI * fold.rotation();
                let echo = self.world.recoil(r);
                let frame = r.translate(echo * p.k);
                t.panel(&p, frame, 14., if t.over() { c.raised } else { c.plate }, 2., 1.4);
                let symbol = t.icon(&p);
                if active || t.over() {
                    symbol.fin(symbol.rect(25., center - 16.5, 50., 34.), false, YELLOW, 1.35, false);
                }
                symbol.icon(icon, 47., center, 19.5, if active || t.over() { BLACK } else { c.text }, 0.);
                t.content(&p).word(82., center, text, 17.1 * p.font, 298., color, LC, Face::Heading);
                symbol.coin(402., center, 12.4, false);
                symbol.icon(Icon::Chevron, 402., center, 12., if active { YELLOW } else { PURE }, indicator);
                if t.clicked() {
                    toggle = Some((section, index, active));
                }
                y += step;
                if active || fold.amount() > 0. {
                    let back = p.p.add(Shape::Noop);
                    let estimate = self.panels.heights[index];
                    let reveal =
                        if fold.amount() >= 1. { viewport * 100. } else { fold.height(estimate + 12., viewport) };
                    let clip = ui.clip_rect().intersect(p.rect(17., y - 2., 414., reveal));
                    let mut panel = ui.new_child(UiBuilder::new().id_salt(("panel", section)).max_rect(ui.max_rect()));
                    panel.set_clip_rect(clip);
                    if !active || reveal < 15. {
                        panel.disable();
                    }
                    let ui = &mut panel;
                    let child = p.clip(clip).shift(35., y + 4. - (1. - fold.amount()) * 5.).fade(fold.row(0));
                    let height = match section {
                        Section::Connection => self.connection_settings(ui, &child, v),
                        Section::Routing => self.routing_panel(ui, &child, v, INNER_WIDTH),
                        Section::Diagnostics => self.diagnostics(ui, &child, v, INNER_WIDTH),
                        Section::Login => {
                            self.login_settings(ui, &child, v);
                            308.
                        }
                        Section::Zone => self.zone_settings(ui, &child, v),
                        Section::Appearance => self.appearance(ui, &child),
                        Section::About => self.about(ui, &child, v),
                    };
                    if active {
                        self.panels.heights[index] = height;
                    }
                    let visible = fold.height(self.panels.heights[index] + 12., viewport);
                    let bounds = p.rect(21., y - 2., 405., (visible - 3.).max(0.));
                    let bounds = bounds.translate(self.world.recoil(bounds) * p.k);
                    let inside = if c.light { rgb(0xedece9) } else { rgb(0x171619) };
                    p.p.set(
                        back,
                        Shape::Vec(vec![
                            Shape::rect_filled(bounds, 14. * p.k, inside),
                            Shape::rect_stroke(bounds, 14. * p.k, Stroke::new(1.6 * p.k, BLACK), StrokeKind::Inside),
                        ]),
                    );
                    y += visible;
                }
            }
            if let Some((section, index, active)) = toggle {
                self.leave_panel();
                self.panels.toggle(section, index, (d.o.y - p.o.y) / d.k, viewport);
                self.audio.play(if active { Cue::Collapse } else { Cue::Expand });
                ui.ctx().request_repaint();
            }
            ui.set_height((y + LIST_BOTTOM) * p.k);
        });
    }

    pub(crate) fn protection_choices(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        source: &'static str,
        current: KillSwitch,
        focus: Option<usize>,
    ) -> Option<KillSwitch> {
        let options = [KillSwitch::Strict, KillSwitch::Routed];
        let index = usize::from(current == KillSwitch::Routed);
        let faces = [d.rect(4., 4., 135., 36.), d.rect(139., 4., 233., 36.)];
        let hits = [0, 1].map(|i| {
            let label = options[i].label();
            let hit = self.segment_hit(ui, d, (source, i), faces[i], label);
            if ui.is_enabled() && focus == Some(i) {
                hit.res.request_focus();
            }
            hit.res.widget_info(|| WidgetInfo::selected(Role::RadioButton, hit.res.enabled(), i == index, label));
            hit
        });
        Touch::track(&hits, index, d, d.rect(0., 0., 376., 44.), d.c.bg, 1.8, 1.3);
        let face = faces[index];
        d.elastic(face, hits[index].pose, || d.fin(face, index == 1, YELLOW, 1.4, true));
        let mut clicked = None;
        for (i, option) in options.into_iter().enumerate() {
            let hit = &hits[i];
            let center = if i == 0 { 68. } else { 259. };
            let ink = if i == index {
                BLACK
            } else if hit.over() {
                d.c.text
            } else {
                d.c.muted
            };
            hit.content(d).word(
                center,
                22.,
                option.label(),
                15. * d.font,
                faces[i].width() / d.k - 28.,
                ink,
                CC,
                Face::Heading,
            );
            if hit.clicked() && !hit.res.double_clicked() && !hit.res.triple_clicked() && i != index {
                clicked = Some(option);
            }
        }
        clicked
    }

    fn connection_settings(&mut self, ui: &Ui, d: &Canvas, v: &View) -> f32 {
        let mode = self.pending_mode.map_or(v.mode, |m| m.0);
        let width = 376.;
        let c = d.c;
        d.word(0., 13., "Режим работы", 14.6 * d.font, 300., c.muted, LC, Face::Caption);
        let options = [(Mode::Tun, "TUN"), (Mode::Proxy, "Прокси")];
        let hits = [0, 1].map(|i| {
            let (value, label) = options[i];
            let r = d.rect(4. + i as f32 * 184., 38., 184., 38.);
            let hit = self.segment_hit(ui, d, ("mode", i), r, label);
            hit.res.widget_info(|| WidgetInfo::selected(Role::RadioButton, hit.res.enabled(), value == mode, label));
            hit
        });
        let index = usize::from(mode == Mode::Proxy);
        Touch::track(&hits, index, d, d.rect(0., 34., width, 46.), c.plate, 2., 1.6);
        for (i, (value, label)) in options.into_iter().enumerate() {
            let x = 4. + i as f32 * 184.;
            let t = &hits[i];
            let active = value == mode;
            if active {
                let r = d.rect(x, 38., 185., 37.5);
                d.elastic(r, t.pose, || d.fin(r, i == 1, YELLOW, 1.4, true));
            }
            t.content(d).word(
                x + 92.,
                57.,
                label,
                16. * d.font,
                136.,
                if active {
                    BLACK
                } else if t.over() {
                    c.text
                } else {
                    c.muted
                },
                CC,
                Face::Heading,
            );
            if t.clicked() {
                self.select_mode(value, v);
            }
        }
        let mut y = 87.;
        crate::compact::wrap(
            d,
            &mut y,
            width,
            if mode == Mode::Tun {
                "Туннель для всего компьютера с учётом правил маршрутизации."
            } else {
                "Системный прокси для приложений, которые используют настройки Windows."
            },
            13.6,
            c.muted,
        );
        y += 16.;
        d.icon(Icon::Shield, 11., y, 19., c.text, 0.);
        if v.applying || v.status.protection == Protection::Unknown {
            d.label(31., y, "Kill Switch", 16., c.text, LC);
            if self.button(
                ui,
                d,
                "protection-check",
                d.rect(195., y - 19., 181., 38.),
                if v.applying { "Проверка…" } else { "Диагностика" },
                false,
            ) {
                self.show_section(Section::Diagnostics);
            }
        } else {
            let on = v.status.protection.enabled();
            if self.switch(ui, d, (31., y, width - 31.), "Kill Switch", on) != on {
                if on {
                    self.send(Action::SetProtection(KillSwitch::Off));
                } else {
                    self.panels.protection = PolicyChange::default();
                    self.confirm_panel(Confirm::Protection);
                }
            }
        }
        y += 23.;
        crate::compact::wrap(
            d,
            &mut y,
            width,
            v.status.protection.label(),
            13.7,
            if v.status.protection.blocked() || v.status.protection == Protection::DirectOnly {
                c.warning
            } else {
                c.muted
            },
        );
        let confirmed = v.status.protection;
        if self.panels.confirm == Some(Confirm::Protection) && !self.panels.protection.valid(confirmed, v.applying) {
            self.panels.confirm = None;
        }
        if let Some(from) = confirmed.mode()
            && !v.applying
            && (from.enabled() || self.panels.confirm == Some(Confirm::Protection))
        {
            let pending = self.panels.confirm == Some(Confirm::Protection);
            let mode = if pending { self.panels.protection.selected } else { from };
            if let Some(selected) = self.protection_choices(ui, &d.shift(0., y + 3.), "settings-policy", mode, None) {
                self.panels.protection = PolicyChange { from, selected };
                self.panels.confirm = (selected != from).then_some(Confirm::Protection);
            }
            y += 55.;
            if self.panels.confirm == Some(Confirm::Protection) {
                y += self.confirmation_row(ui, &d.shift(0., y), Confirm::Protection);
            } else if from == KillSwitch::Routed {
                crate::compact::wrap(
                    d,
                    &mut y,
                    width,
                    if confirmed == Protection::DirectOnly {
                        "В трее правила продолжают работать. При выходе из ZZZvpn доступ закроется."
                    } else if confirmed == Protection::RoutedBlocked
                        && v.routing
                            .enabled
                            .and_then(|id| v.routing.get(id))
                            .is_some_and(|p| p.bundle.model.explicit_direct())
                    {
                        "Профиль выбран. Сеть закрыта, пока служба не подтвердит прямые правила."
                    } else if confirmed == Protection::RoutedBlocked {
                        "Прямой доступ закрыт. Включите профиль с правилами «Напрямую» в разделе «Маршрутизация»."
                    } else {
                        "При обрыве работают только правила «Напрямую», пока запущен ZZZvpn."
                    },
                    13.6,
                    c.muted,
                );
            }
        }
        y += 14.;
        if self.switch(ui, d, (0., y, width), "Обход локальной сети (LAN)", v.bypass_lan) != v.bypass_lan
        {
            self.send(Action::SetLan(!v.bypass_lan));
        }
        y += 24.;
        crate::compact::wrap(
            d,
            &mut y,
            width,
            if v.status.protection.mode() == Some(KillSwitch::Routed) {
                "Обход LAN действует при подключённом VPN. Без VPN нужны явные прямые правила."
            } else if v.status.protection.enabled() {
                "До подтверждения VPN доступ к локальной сети закрыт."
            } else {
                "Прямой доступ к устройствам в локальной сети."
            },
            13.6,
            c.muted,
        );
        y
    }
    fn zone_settings(&mut self, ui: &Ui, d: &Canvas, v: &View) -> f32 {
        let enable = self.switch(ui, d, (0., 21., 376.), "Часовой пояс по IP выхода", v.auto_zone);
        if enable != v.auto_zone {
            self.send(Action::AutoZone(enable));
        }
        let mut y = 49.;
        crate::compact::wrap(
            d,
            &mut y,
            376.,
            "В двойном VPN пояс определяет выход B. При отключении служба возвращает исходный пояс Windows.",
            14.,
            d.c.muted,
        );
        let text = if crate::OFFLINE {
            "Тестовые часы. Настройки Windows не меняются."
        } else if v.status.clock.state == zzzvpn_core::ipc::ClockState::Restoring {
            "Восстанавливаем исходный часовой пояс…"
        } else if let Some(reason) = v.status.clock.zone.reason() {
            reason
        } else if !v.auto_zone {
            "Автоматическая смена отключена."
        } else if v.status.clock.zone == zzzvpn_core::ipc::ZoneResult::Applied {
            "Часовой пояс подтверждён в Windows."
        } else if v.status.phase == Phase::Connected {
            "Ожидаем подтверждения выхода."
        } else {
            "Смена включена при подключении."
        };
        crate::compact::wrap(d, &mut y, 376., text, 14., d.c.text);
        self.clock_rows(ui, d, v, &mut y, 376.);
        y
    }
    fn appearance(&mut self, ui: &Ui, d: &Canvas) -> f32 {
        let w = 376.;
        let mut y = 23.;
        macro_rules! flip {
            ($key:ident,$label:expr) => {{
                self.settings.$key = self.switch(ui, d, (0., y, w), $label, self.settings.$key);
                y += 50.;
            }};
        }
        macro_rules! range {
            ($key:ident,$label:expr,$min:expr,$max:expr) => {{
                y += 21.;
                self.settings.$key = self.slider(ui, d, (0., y, w), $label, self.settings.$key, ($min, $max));
                y += 44.;
            }};
        }
        if self.switch(ui, d, (0., y, w), "Светлая тема", self.settings.light) != self.settings.light {
            self.theme(d, d.xy(w - 24., y));
        }
        y += 50.;
        let landscape = crate::layout::landscape(ui.ctx().viewport_rect().size());
        if self.switch(ui, d, (0., y, w), "Горизонтальное окно  ·  Ctrl+O", landscape) != landscape {
            self.rotate_window(ui.ctx());
        }
        y += 50.;
        range!(scale, "Масштаб текста", 0.85, 1.2);
        range!(decor, "Интенсивность фона", 0., 1.);
        flip!(grain, "Зерно и текстуры");
        flip!(eco, "Экономичный режим");
        d.title(0., y, "Движение", 17., d.c.text, LC);
        y += 47.;
        flip!(reduced, "Уменьшить движение");
        flip!(physics, "Физика элементов");
        range!(bounce, "Упругость", 0., 2.);
        range!(swing, "Раскачивание окна", 0., 2.);
        range!(inertia, "Инерция", 0.4, 1.8);
        range!(speed, "Скорость анимаций", 0.5, 1.8);
        range!(alarm, "Эффект ошибки", 0., 1.);
        d.title(0., y, "Звук", 17., d.c.text, LC);
        y += 42.;
        flip!(mute, "Отключить все звуки");
        flip!(hover, "Звук наведения");
        for (i, label) in ["Общая громкость", "Кнопки", "Уведомления", "Соединение", "Ошибки"].into_iter().enumerate()
        {
            y += 22.;
            self.settings.volume[i] = self.slider(ui, d, (0., y, w), label, self.settings.volume[i], (0., 1.));
            y += 44.;
        }
        if self.button(ui, d, "preview-cue", d.rect(0., y, w, 42.), "Прослушать", false) {
            self.audio.play(Cue::Online);
        }
        if self.action_button(ui, d, "reset", d.rect(0., y + 54., w, 42.), Icon::Reset, "Сбросить настройки", false)
        {
            self.confirm_panel(Confirm::Reset);
        }
        y += 109.;
        if self.panels.confirm == Some(Confirm::Reset) {
            y += self.confirmation_row(ui, &d.shift(0., y), Confirm::Reset);
        }
        y
    }
    fn confirm_panel(&mut self, what: Confirm) {
        self.panels.confirm = (self.panels.confirm != Some(what)).then_some(what);
    }
    fn confirmation_row(&mut self, ui: &Ui, d: &Canvas, what: Confirm) -> f32 {
        let mut y = 6.;
        let c = d.c;
        let width = INNER_WIDTH;
        let action = match what {
            Confirm::Protection => {
                let warning = ProtectionNotice::new(d, width, self.panels.protection.selected);
                warning.paint(&d.shift(0., y), warning.height);
                y += warning.height;
                self.panels.protection.action()
            }
            Confirm::Reset => {
                crate::compact::wrap(
                    d,
                    &mut y,
                    width,
                    "Вернуть оформление, движение и звук по умолчанию? Серверы и маршрут сохранятся.",
                    14.,
                    c.text,
                );
                "Сбросить"
            }
        };
        let ok = self.button(ui, d, "settings-accept", d.rect(0., y, 239., 43.), action, true);
        let cancel = self.button(ui, d, "settings-cancel", d.rect(249., y, width - 249., 43.), "Отмена", false);
        if ok || cancel {
            self.panels.confirm = None;
        }
        if ok {
            match what {
                Confirm::Protection => self.send(Action::SetProtection(self.panels.protection.selected)),
                Confirm::Reset => self.reset_ui(),
            }
        }
        y + 58.
    }
    fn about(&mut self, ui: &Ui, d: &Canvas, v: &View) -> f32 {
        d.p.image(
            self.assets.logo.id(),
            d.rect(113., 12., 150., 128.),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            PURE,
        );
        d.heavy(188., 165., "ZZZvpn", 26., d.c.text, CC);
        d.label(
            188.,
            200.,
            format!("Версия {}  ·  mihomo {}", zzzvpn_core::display_version(), zzzvpn_core::mihomo::VERSION),
            14.,
            d.c.muted,
            CC,
        );
        let mut y = 231.;
        for line in [
            "Список серверов и подписки защищены Windows DPAPI.",
            "Ctrl + Enter    Подключить или отключить\nCtrl + 1–4        Перейти в раздел\nCtrl + O             Повернуть окно\nEsc                    Назад или отмена",
            "Звук · Kenney, CC0\nФлаги · flag-icons, MIT\nRusso One, Golos Text, Unbounded · OFL\nСетевое ядро · mihomo, GPL-3.0",
        ] {
            crate::compact::wrap(d, &mut y, 376., line, 14., d.c.muted);
        }
        #[cfg(feature = "demo-only")]
        if self.button(ui, d, "test-events", d.rect(0., y, 376., 41.), "Тестовые события", false) {
            self.open(Popup::Demo);
        }
        if crate::OFFLINE {
            y += 50.;
        }
        if self.button(ui, d, "diag-about", d.rect(0., y, 211., 43.), "Диагностика", false) {
            self.show_section(Section::Diagnostics);
        }
        if self.button(ui, d, "quit", d.rect(222., y, 154., 43.), "Выйти", false) {
            self.quit(ui.ctx());
        }
        y += 57.;
        if v.status.phase.is_active() {
            crate::compact::wrap(d, &mut y, 376., "При выходе соединение завершится.", 14., d.c.muted);
        }
        y
    }
    pub(crate) fn reset_ui(&mut self) {
        let stars = std::mem::take(&mut self.settings.stars);
        self.settings = crate::settings::Settings {
            stars,
            demo_zone: self.settings.demo_zone,
            demo_pair: self.settings.demo_pair,
            bounds: self.settings.bounds,
            alternate_bounds: self.settings.alternate_bounds,
            order: std::mem::take(&mut self.settings.order),
            demo_mode: self.settings.demo_mode,
            demo_server: self.settings.demo_server,
            demo_lan: self.settings.demo_lan,
            demo_double: self.settings.demo_double,
            demo_protection: self.settings.demo_protection,
            demo_routed: self.settings.demo_routed,
            demo_entry: self.settings.demo_entry,
            launch_at_login: self.settings.launch_at_login,
            connect_at_login: self.settings.connect_at_login,
            collapsed: std::mem::take(&mut self.settings.collapsed),
            demo_order: std::mem::take(&mut self.settings.demo_order),
            ..Default::default()
        };
        self.notify("Настройки восстановлены", false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_click_closes_each_inline_section_and_allows_reopening() {
        let mut panels = Panels::default();
        assert_eq!(panels.expanded, Some(Section::Connection));
        panels.toggle(Section::Connection, 0, 0., 758.);
        assert!(panels.expanded.is_none());
        for (i, (section, _, _)) in SECTIONS.into_iter().enumerate() {
            for _ in 0..2 {
                panels.toggle(section, i, 0., 758.);
                assert_eq!(panels.expanded, Some(section));
                assert_eq!(panels.next_scroll, Some(0.));
                panels.toggle(section, i, 0., 758.);
                assert_eq!(panels.expanded, None);
                assert_eq!(panels.next_scroll, Some(0.));
            }
        }
    }

    #[test]
    fn opening_another_panel_replaces_the_old_one_and_does_not_force_a_top_jump() {
        let mut panels = Panels::default();
        panels.toggle(Section::Login, 2, 0., 758.);
        panels.toggle(Section::Zone, 3, 0., 758.);
        assert_eq!(panels.expanded, Some(Section::Zone));
        assert_eq!(panels.next_scroll, Some(0.));
        for height in [454., 477., 510., 640., 758.] {
            assert!(LIST_TOP + SECTIONS.len() as f32 * row_step(height) <= height - 59.);
            panels.expanded = None;
            for (i, (section, _, _)) in SECTIONS.into_iter().enumerate() {
                panels.toggle(section, i, 0., height);
                assert_eq!(panels.expanded, Some(section));
                assert_eq!(panels.next_scroll, Some(0.));
                panels.toggle(section, i, 0., height);
                assert_eq!(panels.expanded, None);
                assert_eq!(panels.next_scroll, Some(0.));
            }
        }
        panels.toggle(Section::Appearance, 5, 120., 454.);
        assert_eq!(panels.next_scroll, Some(120.));
        panels.toggle(Section::Appearance, 5, 120., 454.);
        assert_eq!(panels.next_scroll, Some(0.));
    }
}
