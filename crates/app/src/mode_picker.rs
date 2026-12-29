//! Two anchored choices on the status strip. Selection is read from the
//! controller; highlights and closing animations never issue commands.
use crate::{
    art::{CC, Canvas, Icon, LC, RC},
    audio::Cue,
    controller::{Action, View},
    pages::{Confirm, PolicyChange, ProtectionNotice},
    physics::{Kind, Spring},
    scene::{smooth, stiffness},
    settings::Settings,
    theme::*,
    visual::{ButtonTone, Face},
    widgets::Touch,
    window::Window,
};
use eframe::egui::*;
use std::f32::consts::PI;
use zzzvpn_core::{
    config::Mode,
    ipc::{KillSwitch, Protection},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Menu {
    #[default]
    Mode,
    Protection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Side {
    Left,
    Right,
}

impl Side {
    fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
    fn mode(m: Mode) -> Self {
        if m == Mode::Tun { Self::Left } else { Self::Right }
    }
    fn policy(p: Protection, applying: bool) -> Option<Self> {
        if applying || p == Protection::Unknown {
            None
        } else if p.enabled() {
            Some(Self::Left)
        } else {
            Some(Self::Right)
        }
    }
}

impl Menu {
    fn labels(self) -> [&'static str; 2] {
        match self {
            Self::Mode => ["TUN", "Прокси"],
            Self::Protection => ["Вкл.", "Выкл."],
        }
    }
    fn current(self, mode: Mode, v: &View) -> Option<Side> {
        match self {
            Self::Mode => Some(Side::mode(mode)),
            Self::Protection => Side::policy(v.status.protection, v.applying),
        }
    }
}

#[derive(Debug, PartialEq)]
enum Intent {
    Ignore,
    Close,
    Mode(Mode),
    Warn,
    Disable,
}

fn intent(menu: Menu, current: Option<Side>, side: Side) -> Intent {
    let Some(value) = current else { return Intent::Ignore };
    if value == side {
        return Intent::Close;
    }
    match (menu, side) {
        (Menu::Mode, Side::Left) => Intent::Mode(Mode::Tun),
        (Menu::Mode, Side::Right) => Intent::Mode(Mode::Proxy),
        (Menu::Protection, Side::Left) => Intent::Warn,
        (Menu::Protection, Side::Right) => Intent::Disable,
    }
}

#[derive(Default)]
pub(crate) struct Picker {
    menu: Menu,
    open: bool,
    warning: bool,
    change: PolicyChange,
    mode_focus: Option<Side>,
    lift: Spring,
    shade: Spring,
    expand: Spring,
    policy_width: Option<Spring>,
    selection: [Option<Spring>; 2],
    keyboard: Option<Side>,
    restore_focus: Option<Menu>,
}

impl Picker {
    pub fn open(&self) -> bool {
        self.open
    }
    pub fn is_open(&self, menu: Menu) -> bool {
        self.open && self.menu == menu
    }
    pub fn visible(&self) -> bool {
        self.open || self.lift.x > 0.003
    }
    pub fn confirming(&self) -> bool {
        self.is_open(Menu::Protection) && self.warning
    }
    pub fn dismiss(&mut self) {
        self.open = false;
        self.warning = false;
        self.mode_focus = None;
        self.keyboard = None;
        self.restore_focus = None;
    }
    fn show(&mut self, menu: Menu, keyboard: Option<Side>) {
        if self.menu != menu {
            // The new menu grows from its own badge. The common shade is
            // continuous, even if the previous menu was still closing.
            self.lift = Spring::default();
            self.expand = Spring::default();
        }
        self.menu = menu;
        self.open = true;
        self.change = PolicyChange::default();
        self.warning = false;
        self.mode_focus = None;
        self.keyboard = keyboard;
        self.restore_focus = None;
    }
    fn propose(&mut self, from: KillSwitch, selected: KillSwitch) {
        self.change = PolicyChange { from, selected };
        self.warning = selected != from;
        self.keyboard = None;
        self.mode_focus = None;
    }
    fn step(&mut self, mode: Mode, policy: Option<Side>, dt: f32, s: &Settings) -> bool {
        let speed = stiffness(s);
        let damping = 0.99 - 0.21 * s.bounce.min(1.4);
        for (index, side) in [Some(Side::mode(mode)), policy].into_iter().enumerate() {
            if let Some(side) = side {
                let goal = f32::from(side == Side::Right);
                self.selection[index].get_or_insert_with(|| Spring::at(goal)).follow(goal, dt, 38. * speed, damping);
            } else {
                self.selection[index] = None;
            }
        }
        let (rate, damp) = if self.open { (25., damping) } else { (21., 0.93) };
        self.lift.follow(f32::from(self.open), dt, rate * speed, damp);
        self.shade.follow(f32::from(self.open), dt, rate * speed, damp);
        // Fold the notice together with the menu instead of flashing the
        // choices again while the old panel disappears.
        if self.open {
            self.expand.follow(f32::from(self.warning), dt, 24. * speed, 0.93);
        } else if !self.visible() {
            self.expand = Spring::default();
        }
        self.lift.moving()
            || self.shade.moving()
            || self.open && self.expand.moving()
            || self.selection.iter().flatten().any(Spring::moving)
    }
    fn position(&self, menu: Menu) -> f32 {
        self.selection[menu as usize].map_or(0., |p| p.x).clamp(0., 1.)
    }
    fn ready(&self) -> bool {
        self.open && self.lift.x >= 0.44 && if self.warning { self.expand.x >= 0.99 } else { self.expand.x < 0.01 }
    }
}

impl Window {
    fn chosen_mode(&self, v: &View) -> Mode {
        self.pending_mode.map_or(v.mode, |m| m.0)
    }
    fn close_picker(&mut self, ctx: &Context, focus: bool) {
        let picker = &mut self.scene.mode_picker;
        picker.dismiss();
        picker.restore_focus = focus.then_some(picker.menu);
        self.audio.play(Cue::Close);
        ctx.request_repaint();
    }
    fn pick(&mut self, ctx: &Context, v: &View, side: Side, keyboard: bool) {
        let p = &self.scene.mode_picker;
        if !p.ready() {
            return;
        }
        let current = p.menu.current(self.chosen_mode(v), v);
        if p.confirming() {
            if side == Side::Right && p.change.valid(v.status.protection, v.applying) {
                self.send(Action::SetProtection(p.change.selected));
            }
            self.close_picker(ctx, keyboard);
            return;
        }
        match intent(p.menu, current, side) {
            Intent::Ignore => return,
            Intent::Close => {}
            Intent::Mode(mode) => self.select_mode(mode, v),
            Intent::Warn => {
                let p = &mut self.scene.mode_picker;
                p.propose(KillSwitch::Off, KillSwitch::Strict);
                p.keyboard = keyboard.then_some(Side::Left);
                self.audio.play(Cue::Expand);
                ctx.request_repaint();
                return;
            }
            Intent::Disable => self.send(Action::SetProtection(KillSwitch::Off)),
        }
        self.close_picker(ctx, keyboard);
    }

    pub(crate) fn status_keys(&mut self, ui: &Ui, v: &View) -> bool {
        if !self.scene.mode_picker.open {
            return false;
        }
        if ui.input(|i| {
            i.modifiers.ctrl
                && [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Enter].iter().any(|key| i.key_pressed(*key))
        }) {
            self.scene.mode_picker.dismiss();
            return false;
        }
        let picker = &self.scene.mode_picker;
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.close_picker(ui.ctx(), picker.keyboard.is_some());
            return true;
        }
        let current = picker.menu.current(self.chosen_mode(v), v);
        let Some(current) = current else {
            return true;
        };
        if picker.menu == Menu::Protection && (picker.warning || current == Side::Left) {
            let from = v.status.protection.mode().unwrap_or_default();
            let selected = if picker.warning { picker.change.selected } else { from };
            let focus = picker.mode_focus;
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) {
                let p = &mut self.scene.mode_picker;
                p.mode_focus = Some(if selected == KillSwitch::Routed { Side::Right } else { Side::Left });
                p.keyboard = None;
                return true;
            }
            if let Some(side) = focus {
                let p = &mut self.scene.mode_picker;
                if ui.input_mut(|i| {
                    i.consume_key(Modifiers::NONE, Key::ArrowDown) || i.consume_key(Modifiers::NONE, Key::Tab)
                }) {
                    p.mode_focus = None;
                    p.keyboard = Some(Side::Left);
                } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowLeft)) {
                    p.mode_focus = Some(Side::Left);
                } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowRight)) {
                    p.mode_focus = Some(Side::Right);
                } else if ui.input_mut(|i| {
                    i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Space)
                }) && p.ready()
                {
                    p.propose(from, if side == Side::Right { KillSwitch::Routed } else { KillSwitch::Strict });
                    p.keyboard = Some(Side::Left);
                }
                return true;
            }
        }
        let focused = picker.keyboard.unwrap_or(if picker.warning { Side::Left } else { current });
        let (key, activate) = ui.input_mut(|i| {
            let key = if i.consume_key(Modifiers::NONE, Key::ArrowLeft) || i.consume_key(Modifiers::NONE, Key::ArrowUp)
            {
                Some(Side::Left)
            } else if i.consume_key(Modifiers::NONE, Key::ArrowRight) || i.consume_key(Modifiers::NONE, Key::ArrowDown)
            {
                Some(Side::Right)
            } else if i.consume_key(Modifiers::NONE, Key::Tab) || i.consume_key(Modifiers::SHIFT, Key::Tab) {
                Some(focused.other())
            } else {
                None
            };
            let fresh = i
                .events
                .iter()
                .any(|e| matches!(e, Event::Key { key: Key::Enter | Key::Space, pressed: true, repeat: false, .. }));
            let confirm = i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Space);
            (key, confirm && fresh)
        });
        if let Some(key) = key {
            self.scene.mode_picker.keyboard = Some(key);
        }
        if activate {
            self.pick(ui.ctx(), v, key.unwrap_or(focused), true);
        }
        true
    }

    pub(crate) fn status_buttons(&mut self, ui: &Ui, d: &Canvas, v: &View, extra: f32) {
        let mode = self.chosen_mode(v);
        let label = Menu::Mode.labels()[Side::mode(mode) as usize];
        let policy = Side::policy(v.status.protection, v.applying);
        let protection = if v.applying {
            "Проверка…"
        } else {
            match v.status.protection {
                Protection::Off => "Выкл.",
                Protection::Unknown => "Нет данных",
                Protection::Guarded => "Вкл.",
                Protection::Blocked | Protection::RoutedBlocked => "Сеть закрыта",
                Protection::RoutedGuarded => "Маршруты",
                Protection::DirectOnly => "Только прямые",
            }
        };
        let full = format!("Kill Switch · {protection}");
        let mode_width: f32 = if mode == Mode::Tun { 110. } else { 129.5 };
        let fs = 14. * d.font.min(1.14);
        let width = (d.lettering(&full, Face::Control, fs, 260.).mesh_bounds.width() / d.k + 78.)
            .clamp(if policy == Some(Side::Left) { 226. } else { 210. }, (409. - mode_width).min(270.));
        let x = 436. + extra - width;
        let mode_hit = self.hit(
            ui,
            d,
            "network-mode",
            d.rect(14., 1., mode_width, 41.),
            Kind::Nav,
            &format!("Режим соединения · {label}"),
        );
        let kill_hit = self.hit(ui, d, "kill-switch", d.rect(x, 1., width, 41.), Kind::Nav, &full);
        let p = &mut self.scene.mode_picker;
        if p.confirming() && !p.change.valid(v.status.protection, v.applying) {
            p.dismiss();
        }
        for (menu, t) in [(Menu::Mode, &mode_hit), (Menu::Protection, &kill_hit)] {
            if p.restore_focus == Some(menu) {
                t.res.request_focus();
                p.restore_focus = None;
            }
            if t.clicked() {
                if p.is_open(menu) {
                    p.dismiss();
                    self.audio.play(Cue::Close);
                } else {
                    if menu == Menu::Protection && self.panels.confirm == Some(Confirm::Protection) {
                        self.panels.confirm = None;
                    }
                    let key = if t.res.clicked_by(PointerButton::Primary) { None } else { menu.current(mode, v) };
                    p.show(menu, key);
                    t.res.surrender_focus();
                    self.audio.play(Cue::Open);
                }
                ui.ctx().request_repaint();
            }
        }
        for (menu, t) in [(Menu::Mode, &mode_hit), (Menu::Protection, &kill_hit)] {
            ui.ctx().accesskit_node_builder(t.res.id, |node| node.set_expanded(p.is_open(menu)));
        }
        self.world.active |= p.step(mode, policy, self.world.dt, &self.settings);
        if p.shade.x > 0. {
            let shade = if d.c.light { 0.14 } else { 0.23 };
            d.fill(ui.max_rect(), 0., alpha(BLACK, shade * smooth(p.shade.x)));
        }

        let proxy = p.position(Menu::Mode);
        let w = 110. + 19.5 * proxy;
        let (ink, accent) = draw_badge(
            d,
            &mode_hit,
            d.rect(12.5, 2.8, w + 1.4, 34.8),
            if p.menu == Menu::Mode { p.lift.x } else { 0. },
            if d.c.light { BLACK } else { YELLOW },
        );
        mode_hit.icon(d).icon(Icon::Connection, 39., 20.2, 19.5, accent, 0.);
        mode_hit.content(d).word(
            53.,
            20.2,
            Menu::Mode.labels()[usize::from(proxy >= 0.65)],
            13.8 * d.font,
            if proxy >= 0.65 { 56. } else { 38. },
            ink,
            LC,
            Face::Heading,
        );

        // The left edge of the badge and the tail of the popover track the
        // width of the confirmed label together. Keep the hit rectangle fixed.
        let width_spring = p.policy_width.get_or_insert_with(|| Spring::at(width));
        let width = width_spring.follow(width, self.world.dt, 32. * stiffness(&self.settings), 0.94);
        self.world.active |= width_spring.moving();
        let x = 436. + extra - width;
        let tint = match v.status.protection {
            Protection::Blocked | Protection::RoutedBlocked | Protection::DirectOnly => d.c.warning,
            Protection::Guarded | Protection::RoutedGuarded if !d.c.light => LIME,
            Protection::Guarded | Protection::RoutedGuarded => rgb(0x397900),
            _ => d.c.muted,
        };
        let (ink, accent) = draw_badge(
            d,
            &kill_hit,
            d.rect(x - 1.5, 2.8, width + 2.6, 34.8),
            if p.menu == Menu::Protection { p.lift.x } else { 0. },
            if v.applying { d.c.muted } else { tint },
        );
        kill_hit.icon(d).icon(
            Icon::Shield,
            x + 27.,
            20.,
            20.2,
            if policy == Some(Side::Left) { accent } else { ink },
            0.,
        );
        let left = "Kill Switch";
        let value = format!("· {protection}");
        let a = d.lettering(left, Face::Heading, fs, 280.).mesh_bounds.width() / d.k;
        let b = d.lettering(&value, Face::Control, fs, 280.).mesh_bounds.width() / d.k;
        let fit = ((width - 75.) / (a + b + 5.)).min(1.);
        let text = kill_hit.content(d);
        text.word(x + 44., 20., left, fs * fit, a * fit + 1., ink, LC, Face::Heading);
        text.word(x + 44. + (a + 5.) * fit, 20., &value, fs * fit, b * fit + 1., accent, LC, Face::Control);
        if p.visible() {
            let trigger = match p.menu {
                Menu::Mode => mode_hit.res.rect,
                Menu::Protection => d.rect(x, 1., width, 41.),
            };
            self.status_panel(ui, d, v, trigger, extra);
        } else {
            self.tooltip(&kill_hit, v.status.protection.label());
        }
    }

    fn status_panel(&mut self, ui: &Ui, d: &Canvas, v: &View, trigger: Rect, extra: f32) {
        let screen = ui.max_rect();
        let cover = Rect::from_min_max(
            pos2(screen.left(), screen.top() + crate::shell::TOP * d.k),
            pos2(screen.right(), d.o.y),
        );
        let p = &self.scene.mode_picker;
        let (menu, open, lift) = (p.menu, p.open, p.lift.x);
        let current = menu.current(self.chosen_mode(v), v);
        let reveal = p.expand.x.clamp(0., 1.);
        let detail = p.warning || reveal > 0.001;
        let short = crate::layout::landscape(screen.size()) && current.is_some();
        let compact = !short && screen.height() / d.k < 790.;
        let choose_mode = menu == Menu::Protection && current == Some(Side::Left);
        let padding = if choose_mode { 132. } else { 120. * (d.font - 1.).max(0.) + if compact { 32. } else { 0. } };
        let width = 266. + padding;
        let height = (if short { 57. } else { 84. }) + if choose_mode { 51. } else { 0. };
        let notice = detail.then(|| ProtectionNotice::new(d, 376., p.change.selected));
        let full_h = notice.as_ref().map_or(height, |n| n.height + 153.);
        let panel_width = lerp(width..=410., smooth(reveal / 0.61));
        let panel_height = lerp(height..=full_h, reveal);
        let origin = match menu {
            Menu::Mode => 13.,
            Menu::Protection => 436. + extra - panel_width,
        };
        let panel = d.rect(origin, -panel_height - 12., panel_width, panel_height);
        let pivot = pos2(trigger.center().x, d.o.y);
        let area = Area::new(Id::unique("status-picker"))
            .fixed_pos(cover.min)
            .default_size(cover.size())
            .order(Order::Foreground)
            .interactable(open)
            .constrain(false)
            .movable(false)
            .fade_in(false)
            .sense(Sense::hover());
        area.show(ui.ctx(), |overlay| {
            overlay.set_min_size(cover.size());
            overlay.set_clip_rect(cover);
            if open {
                overlay.interact(cover, overlay.scope_id().with("outside"), Sense::CLICK | Sense::DRAG);
            }
            let surface = Canvas { p: overlay.painter().clone(), ..d.clone() };
            let start = overlay.ctx().graphics_mut(|g| g.entry(overlay.layer_id()).next_idx());
            let echo = self.world.recoil(panel);
            let body = surface.fade(smooth(lift * 2.)).shift(origin + echo.x, echo.y);
            let r = panel.translate(echo * d.k);
            let tail = (pivot.x - d.o.x) / d.k - origin;
            for (spread, ink) in [(6., 0.10), (3., 0.19)] {
                body.fill(r.expand(spread * d.k).translate(vec2(0., 3.5 * d.k)), 18. + spread, alpha(BLACK, ink));
            }
            body.panel(r, 18., d.c.plate, 2.1, 2.2);
            let tip = [body.xy(tail - 10., -14.2), body.xy(tail, -3.6), body.xy(tail + 10., -14.2)];
            body.p.add(Shape::convex_polygon(tip.to_vec(), d.c.plate, Stroke::NONE));
            body.p.add(Shape::line(tip.to_vec(), Stroke::new(1.9 * d.k, BLACK)));
            let picker = &self.scene.mode_picker;
            if !picker.ready() || current.is_none() || detail && !picker.warning {
                overlay.disable();
            }
            let choice = if let Some(notice) = notice {
                if reveal < 0.30 {
                    let before = body.shift(panel_width - width, 0.).fade(1. - smooth(reveal / 0.30));
                    if !short {
                        before.word(
                            18.,
                            if choose_mode { -126.8 } else { -75.8 },
                            "Kill Switch",
                            15.6 * d.font,
                            228. + padding,
                            d.c.text,
                            LC,
                            Face::Heading,
                        );
                    }
                    self.status_choices(overlay, &before, menu, current, padding);
                }
                let content = body.clip(r.shrink(2. * d.k));
                self.confirm_policy(overlay, &content, &notice, panel_height, reveal)
            } else {
                if !short {
                    let title = match menu {
                        Menu::Mode => "Режим работы",
                        Menu::Protection if v.applying => "Изменяем защиту…",
                        Menu::Protection if current.is_none() => "Нет данных от службы",
                        Menu::Protection => "Kill Switch",
                    };
                    let title_y = if choose_mode { -126.8 } else { -75.8 };
                    body.word(18., title_y, title, 15.6 * d.font, 228. + padding, d.c.text, LC, Face::Heading);
                    if menu == Menu::Protection
                        && !v.applying
                        && (v.status.protection.blocked() || v.status.protection == Protection::DirectOnly)
                    {
                        body.word(
                            width - 18.,
                            title_y,
                            if v.status.protection == Protection::DirectOnly {
                                "Только прямые"
                            } else {
                                "Сеть закрыта"
                            },
                            13.1 * d.font,
                            110. + padding,
                            d.c.warning,
                            RC,
                            Face::Caption,
                        );
                    }
                }
                if choose_mode
                    && let Some(from) = v.status.protection.mode()
                    && let Some(selected) = self.policy_options(overlay, &body.shift(11., -109.), from)
                {
                    self.scene.mode_picker.propose(from, selected);
                    self.audio.play(Cue::Expand);
                    overlay.ctx().request_repaint();
                }
                self.status_choices(overlay, &body, menu, current, padding)
            };
            let scale = 0.64 + lift * 0.36;
            let transform = emath::TSTransform { scaling: scale, translation: pivot.to_vec2() * (1. - scale) };
            overlay.ctx().graphics_mut(|g| {
                let items = g.entry(overlay.layer_id());
                items.transform_after_rounding_range(start, items.next_idx(), transform);
            });
            if open {
                if let Some(side) = choice {
                    self.pick(overlay.ctx(), v, side, false);
                } else if overlay.input(|i| {
                    let p = &i.pointer;
                    p.any_click()
                        && p.interact_pos().is_some_and(|point| !trigger.contains(point) && !panel.contains(point))
                }) {
                    self.close_picker(overlay.ctx(), false);
                }
            }
        });
    }

    fn policy_options(&mut self, ui: &Ui, d: &Canvas, selected: KillSwitch) -> Option<KillSwitch> {
        let focus = self.scene.mode_picker.mode_focus.map(|v| v as usize);
        self.protection_choices(ui, d, "picker-policy", selected, focus)
    }
    fn confirm_policy(
        &mut self,
        ui: &Ui,
        layer: &Canvas,
        notice: &ProtectionNotice,
        height: f32,
        reveal: f32,
    ) -> Option<Side> {
        let d = &layer.fade(smooth((reveal - 0.18) / 0.38));
        let top = -height - 12.;
        d.icon(Icon::Shield, 28., top + 23., 21., if d.c.light { BLACK } else { YELLOW }, 0.);
        let change = self.scene.mode_picker.change;
        let title = if change.from.enabled() {
            "Сменить режим Kill Switch?"
        } else {
            "Включить Kill Switch?"
        };
        d.word(47., top + 23., title, 18. * d.font, 340., d.c.text, LC, Face::Heading);
        if reveal < 0.61 {
            return None;
        }
        let d = &layer.fade(smooth((reveal - 0.61) / 0.25));
        if let Some(selected) = self.policy_options(ui, &d.shift(17., top + 39.), change.selected) {
            self.scene.mode_picker.propose(change.from, selected);
            ui.ctx().request_repaint();
        }
        notice.paint(&d.shift(17., top + 91.), height - 153.);
        let mut choice = None;
        for (side, x, w, label, tone) in [
            (Side::Left, 14., 151., "Отмена", ButtonTone::Neutral),
            (Side::Right, 175., 221., change.action(), ButtonTone::Primary),
        ] {
            let r = d.rect(x, -69., w, 44.);
            let hit = self.hit(ui, d, ("confirm-protection", side), r, Kind::Card, label);
            if ui.is_enabled() && self.scene.mode_picker.keyboard == Some(side) {
                hit.res.request_focus();
            }
            d.live_button(r, None, label, tone, hit.over(), false, hit.pose);
            if hit.clicked() && (side == Side::Left || (!hit.res.double_clicked() && !hit.res.triple_clicked())) {
                choice = Some(side);
            }
        }
        choice
    }

    fn status_choices(&mut self, ui: &Ui, d: &Canvas, menu: Menu, current: Option<Side>, extra: f32) -> Option<Side> {
        let half = 122. + extra * 0.5;
        let track = d.rect(11., -59., half * 2., 37.);
        let sides = [Side::Left, Side::Right];
        let labels = menu.labels();
        if current.is_none() {
            d.panel(track, 18.5, d.c.bg, 1.6, 0.8);
            for (i, label) in labels.into_iter().enumerate() {
                d.word(
                    11. + (i as f32 + 0.5) * half,
                    -40.5,
                    label,
                    15.3 * d.font,
                    half - 45.,
                    alpha(d.c.muted, 0.65),
                    CC,
                    Face::Heading,
                );
            }
            return None;
        }
        let hits = sides.map(|side| {
            let x = 11. + side as usize as f32 * half;
            let label = labels[side as usize];
            let hit = self.segment_hit(
                ui,
                d,
                ("strip-option", menu, side),
                d.rect(x, -60., half, 39.),
                &format!("Выбрать {label}"),
            );
            hit.res.widget_info(|| {
                WidgetInfo::selected(Role::RadioButton, hit.res.enabled(), Some(side) == current, label)
            });
            if ui.is_enabled() && self.scene.mode_picker.keyboard == Some(side) {
                hit.res.request_focus();
            }
            hit
        });
        let index = usize::from(current == Some(Side::Right));
        let active = &hits[index];
        let t = self.scene.mode_picker.position(menu);
        let x = 13. + (half - 5.) * t;
        let chip = d.rect(x, -57., half + 1., 33.);
        Touch::track(&hits, index, d, track, d.c.bg, 1.6, 0.8);
        d.elastic(chip, active.pose, || {
            d.sliding_fin(chip, t, YELLOW, 1.65, true);
            if self.settings.motion() && !self.settings.eco && (t == 0. || t == 1.) {
                d.cut_light(chip, t > 0.5, self.scene.idle + 3.5, 14.4);
            }
        });
        for (i, label) in labels.into_iter().enumerate() {
            let item = &hits[i];
            let tick = if i == 0 { 1. - t } else { t };
            let center = 11. + (i as f32 + 0.5) * half;
            let ink = if item.over() { d.c.text } else { d.c.muted };
            let text = item.content(d);
            let icon = item.icon(d);
            let tick = smooth((tick - 0.56) / 0.44);
            let cx = center + tick * if i == 0 { 5. } else { 11. };
            let size = 15.3 * d.font;
            let max_text = half - 45.;
            let glyphs = d.lettering(label, Face::Heading, size, max_text);
            let mark = cx - glyphs.mesh_bounds.width() / (2. * d.k) - 13.;
            let left = x + 7. * t;
            let right = left + half - 6.;
            for (l, r, color) in [(3., left, ink), (left, right, BLACK), (right, 262. + extra, ink)] {
                if l < center + 51. && r > center - 50. {
                    let clip = d.rect(l, -60., r - l, 40.);
                    text.clip(clip).word(cx, -40.5, label, size, max_text, color, CC, Face::Heading);
                    if tick > 0.001 {
                        icon.clip(clip).icon(Icon::Save, mark, -40.5, 12., alpha(color, tick), 0.);
                    }
                }
            }
        }
        sides.into_iter().zip(&hits).find_map(|(side, hit)| hit.clicked().then_some(side))
    }
}

fn draw_badge(d: &Canvas, t: &Touch, r: Rect, lift: f32, accent: Ink) -> (Ink, Ink) {
    let fill = smooth(lift);
    let base = if t.over() { d.c.raised } else { d.c.plate };
    d.elastic(r, t.pose, || d.tag(r, base.lerp_to_gamma(YELLOW, fill), 1.6, 2.));
    let ink = if fill >= 0.43 { BLACK } else { d.c.text };
    let x = (r.right() - d.o.x) / d.k - 20.4;
    t.icon(d).icon(Icon::Chevron, x, 20.5, 10.8, ink, PI * (1. - lift));
    (ink, if fill >= 0.43 { BLACK } else { accent })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_require_a_current_confirmed_policy() {
        let off = Side::policy(Protection::Off, false);
        assert_eq!(intent(Menu::Protection, off, Side::Left), Intent::Warn);
        assert_eq!(intent(Menu::Protection, off, Side::Right), Intent::Close);
        for state in [
            Protection::Guarded,
            Protection::Blocked,
            Protection::RoutedGuarded,
            Protection::RoutedBlocked,
            Protection::DirectOnly,
        ] {
            let on = Side::policy(state, false);
            assert_eq!(intent(Menu::Protection, on, Side::Left), Intent::Close);
            assert_eq!(intent(Menu::Protection, on, Side::Right), Intent::Disable);
            assert!(!PolicyChange::default().valid(state, false));
            for selected in [KillSwitch::Off, KillSwitch::Strict, KillSwitch::Routed] {
                let from = state.mode().unwrap();
                let change = PolicyChange { from, selected };
                assert_eq!(change.valid(state, false), selected.enabled() && selected != from);
                assert!(!change.valid(Protection::Off, false));
                assert!(!change.valid(Protection::Unknown, false));
                assert!(!change.valid(state, true));
            }
            for side in [Side::Left, Side::Right] {
                assert_eq!(intent(Menu::Protection, Side::policy(state, true), side), Intent::Ignore);
                assert_eq!(intent(Menu::Protection, Side::policy(Protection::Unknown, false), side), Intent::Ignore);
            }
        }
        assert!(PolicyChange::default().valid(Protection::Off, false));
    }

    #[test]
    fn switching_between_badges_preserves_dimming_and_discards_the_warning() {
        let mut p = Picker::default();
        p.show(Menu::Protection, None);
        p.warning = true;
        let s = Settings::default();
        for _ in 0..28 {
            p.step(Mode::Tun, Some(Side::Right), 1. / 60., &s);
        }
        assert!(p.ready() && p.confirming());
        let shade = p.shade.x;
        p.show(Menu::Mode, None);
        assert!(!p.confirming() && p.is_open(Menu::Mode));
        assert_eq!(p.expand.x, 0.);
        assert_eq!(p.lift.x, 0.);
        assert_eq!(p.shade.x, shade);
        p.show(Menu::Protection, None);
        assert!(!p.confirming());
    }
    #[test]
    fn picker_is_frame_independent_and_reverses_without_resetting() {
        let s = Settings::default();
        let mut samples = Vec::new();
        for hz in [30, 60, 144] {
            let dt = 1. / hz as f32;
            let mut picker = Picker::default();
            assert!(!picker.step(Mode::Tun, Some(Side::Left), dt, &s));
            picker.open = true;
            for _ in 0..hz / 6 {
                picker.step(Mode::Tun, Some(Side::Left), dt, &s);
            }
            samples.push(picker.lift.x);
            assert!(picker.lift.x > 0.97 && picker.lift.x < 1.04);
            picker.dismiss();
            picker.step(Mode::Proxy, Some(Side::Right), dt, &s);
            let before = picker.lift.x;
            picker.open = true;
            picker.step(Mode::Proxy, Some(Side::Right), 0., &s);
            assert_eq!(picker.lift.x, before);
            picker.step(Mode::Proxy, Some(Side::Right), 0.001, &s);
            assert!(picker.lift.x < before);
            picker.dismiss();
            for _ in 0..hz {
                picker.step(Mode::Proxy, Some(Side::Right), dt, &s);
            }
            assert!(!picker.visible());
            assert_eq!(picker.position(Menu::Mode), 1.);
            assert!(!picker.step(Mode::Proxy, Some(Side::Right), dt, &s));
        }
        assert!(samples.iter().all(|x| (x - samples[0]).abs() < 0.0001));
    }

    #[test]
    fn picker_obeys_reduced_motion_and_starts_in_the_saved_mode() {
        let mut picker = Picker::default();
        let s = Settings { reduced: true, ..Default::default() };
        assert!(!picker.step(Mode::Proxy, Some(Side::Right), -1., &s));
        assert_eq!(picker.position(Menu::Mode), 1.);
        picker.open = true;
        picker.keyboard = Some(Side::Left);
        assert!(!picker.step(Mode::Proxy, Some(Side::Right), -1., &s));
        assert_eq!(picker.lift.x, 1.);
        picker.dismiss();
        assert!(!picker.step(Mode::Tun, Some(Side::Left), -1., &s));
        assert_eq!(picker.position(Menu::Mode), 0.);
        assert!(!picker.visible() && picker.keyboard.is_none());
    }
}
