use crate::controller::Action;
use crate::{
    art::{Canvas, Icon},
    audio::Cue,
    controller::View,
    physics::Kind,
    theme::*,
    window::{PAGES, Page, Popup, Window},
};
use eframe::egui::*;
use std::f32::consts::TAU;
use zzzvpn_core::{
    config::Mode,
    ipc::{Phase, Protection},
};

impl Window {
    pub fn expand(&mut self) {
        self.settings.expanded = !self.settings.expanded;
        self.audio.play(if self.settings.expanded { Cue::Expand } else { Cue::Collapse });
    }
    pub fn select_mode(&mut self, mode: Mode, v: &View) {
        let selected = self.pending_mode.map_or(v.mode, |p| p.0);
        if selected != mode {
            // Even a quick A → B → A must wait for the newest command's acknowledgement.
            let expected = self.pending_mode.map_or(v.mode_epoch, |p| p.1).wrapping_add(1);
            self.pending_mode = Some((mode, expected));
            self.mask.clear();
            self.send(Action::SetMode(mode));
            self.audio.play(Cue::Switch(mode == Mode::Tun));
        }
    }
    pub(crate) fn mode_pill(&mut self, ui: &Ui, d: &Canvas, x: f32, v: &View) {
        let selected = self.pending_mode.map_or(v.mode, |p| p.0);
        let busy = self.pending_mode.is_some() || v.status.phase == Phase::Connecting;
        let p = self.body("mode-pill", Kind::Nav);
        let a = d.shift(p.delta.x, p.delta.y);
        let plate = a.rect(x, 12., 177., 37.);
        a.plate(plate, 20., a.c.plate, 3.);
        let position = self.world.value(Id::unique("header-mode"), f32::from(selected == Mode::Tun));
        let fill = if busy { ORANGE } else { YELLOW };
        a.fill(a.rect(x + 3. + position * 85.5, 15., 85.5, 31.), 18., fill);
        for (i, (mode, name, tip)) in [
            (Mode::Proxy, "Прокси", "Только программы с системным прокси"),
            (Mode::Tun, "TUN", "Трафик компьютера через туннель"),
        ]
        .into_iter()
        .enumerate()
        {
            let cx = x + 45.75 + i as f32 * 85.5;
            let target = self.hit(ui, &a, ("header-mode", i), a.rect(cx - 42.5, 13., 85., 35.), Kind::Toggle, name);
            let col = if mode == selected {
                BLACK
            } else if target.over() {
                ORANGE
            } else {
                d.c.text
            };
            a.title(cx, 30. + target.pose.lag * 0.25, name, 14. / d.font.max(1.), col, Align2::CENTER_CENTER);
            self.tooltip(&target, tip);
            if target.clicked() {
                self.select_mode(mode, v);
            }
        }
    }
    pub fn header(&mut self, ui: &Ui, frame: &eframe::Frame, d: &Canvas, v: &View, screen: Rect) {
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        let header = Canvas { o: screen.min, ..d.clone() };
        let width = screen.width() / d.k;

        let top = &header;
        let logo = self.hit(ui, top, "logo", top.rect(19., 9., 163., 46.), Kind::Sticker, "ZZZvpn · На главную");
        let p = logo.pose;
        let assemble = if self.settings.reduced { 1. } else { (self.elapsed * 2.7).min(1.) };
        top.wordmark(99. + p.delta.x, 32. + p.delta.y - 50. * (1. - assemble).powi(3), p.scale(), p.angle);
        if logo.clicked() {
            self.navigate(Page::Home);
        }
        let start = if self.demo {
            let tag = self.hit(ui, d, "demo", top.rect(201., 17., 211., 30.), Kind::Sticker, "Сценарии демо");
            top.fill(tag.rect, 16., if tag.over() { YELLOW } else { top.c.text });
            let a = Canvas { o: tag.rect.center(), ..top.clone() };
            a.title(
                0.,
                0.,
                "ДЕМО  /  БЕЗ VPN   F8",
                13.,
                if tag.over() { BLACK } else { d.c.bg },
                Align2::CENTER_CENTER,
            );
            if tag.clicked() {
                self.open(Popup::Demo);
            }
            418.
        } else {
            190.
        };
        if !self.demo && v.status.phase == Phase::Failed && self.last_error.contains("Служба") {
            top.label(198., 31., "Служба недоступна", 14., d.c.warning, Align2::LEFT_CENTER);
        }
        let show_mode = self.page == Page::Home;
        if show_mode && self.popup.is_none() {
            top.label(
                width - 510.,
                30.,
                crate::clock::home_label(&v.status, self.demo),
                14. / d.font.max(1.),
                d.c.text,
                Align2::CENTER_CENTER,
            );
            self.mode_pill(ui, top, width - 435., v);
        }
        if self.popup.is_none() && v.status.protection != Protection::Off {
            let text = if v.applying { "Проверка защиты…" } else { v.status.protection.label() };
            let ink = if v.status.protection == Protection::Guarded {
                if d.c.light { BLACK } else { d.c.green }
            } else {
                d.c.warning
            };
            if show_mode {
                let position = d.xy(crate::home::CENTER_X + self.side.x * 78., 74.);
                let axis = Canvas { o: position, ..d.clone() };
                axis.label(0., 0., text, 13. / d.font.max(1.), ink, Align2::CENTER_CENTER);
            } else {
                let left = if !self.demo && v.status.phase == Phase::Failed && self.last_error.contains("Служба")
                {
                    404.
                } else {
                    start
                };
                top.label((left + width - 211.) * 0.5, 30., text, 13. / d.font.max(1.), ink, Align2::CENTER_CENTER);
            }
        }
        self.turn_button(ui, top, top.rect(width - 244., 10., 39., 39.));
        let end = if show_mode { width - 444. } else { width - 251. };
        let drag = top.rect(start, 6., end - start, 54.);
        let bar = ui.interact(drag, Id::unique("title-drag"), Sense::click_and_drag());
        if bar.double_clicked() {
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
        } else if bar.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
            self.native.begin(frame);
            ui.ctx().request_repaint();
        }
        for (i, (icon, label)) in [
            (if d.c.light { Icon::Moon } else { Icon::Sun }, "Сменить тему"),
            (Icon::Minus, "Свернуть"),
            (Icon::Max, if max { "Восстановить" } else { "Развернуть" }),
            (Icon::Close, "Скрыть в трей"),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = top.rect(width - 197. + i as f32 * 48., 10., 39., 39.);
            if self.icon_button(ui, d, ("top", i), rect, icon, label) {
                match i {
                    0 => self.theme(d, ui.input(|i| i.pointer.hover_pos()).unwrap_or(rect.center())),
                    1 => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
                    2 => ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max)),
                    _ => self.hide(ui.ctx()),
                }
            }
        }
        if !max {
            self.resize(ui, screen, frame);
        }
    }
    pub(crate) fn resize(&mut self, ui: &Ui, r: Rect, frame: &eframe::Frame) {
        let Some(p) = ui.input(|i| i.pointer.hover_pos()) else { return };
        if r.shrink(5.).contains(p) || !r.contains(p) {
            return;
        }
        use ResizeDirection::*;
        let edge = match (p.x < r.left() + 10., p.x > r.right() - 10., p.y < r.top() + 10., p.y > r.bottom() - 10.) {
            (true, _, true, _) => NorthWest,
            (true, _, _, true) => SouthWest,
            (_, true, true, _) => NorthEast,
            (_, true, _, true) => SouthEast,
            (true, _, _, _) => West,
            (_, true, _, _) => East,
            (_, _, true, _) => North,
            _ => South,
        };
        ui.ctx().set_cursor_icon(match edge {
            NorthWest | SouthEast => CursorIcon::ResizeNwSe,
            NorthEast | SouthWest => CursorIcon::ResizeNeSw,
            North | South => CursorIcon::ResizeVertical,
            _ => CursorIcon::ResizeHorizontal,
        });
        if ui.input(|i| i.pointer.primary_pressed()) {
            self.native.grab(frame, Some(edge));
            ui.ctx().request_repaint();
        }
    }
    pub fn sidebar(&mut self, ui: &Ui, d: &Canvas) {
        let s = self.side.x;
        let width = 56. + 159. * s;
        if s > 0.02 {
            let panel = d.rect(13., 74., width + 8., 575.);
            d.plate(panel, 30., alpha(d.c.plate, s * 0.97), 5.);
        }
        let menu = self.hit(ui, d, "menu", d.rect(18., 82., 50., 45.), Kind::Nav, "Меню");
        let p = menu.pose;
        let mut col = d.c.text;
        if menu.over() {
            d.fill(menu.rect, 28., YELLOW);
            col = BLACK;
        }
        d.icon(Icon::Menu, 43. + p.delta.x, 105. + p.delta.y, 24. * p.scale(), col, p.angle + s * TAU * 0.5);
        if menu.clicked() {
            self.expand();
        }
        self.tooltip(&menu, "Меню  ·  Ctrl+B");
        if s > 0.8 {
            let pin = self.hit(ui, d, "pin", d.rect(width - 28., 87., 36., 36.), Kind::Toggle, "Закрепить панель");
            if self.settings.pinned {
                d.fill(pin.rect, 20., YELLOW);
            }
            d.icon(
                Icon::Pin,
                width - 10. + pin.pose.delta.x,
                105. + pin.pose.delta.y,
                18.,
                if self.settings.pinned { BLACK } else { d.c.text },
                pin.pose.angle + if self.settings.pinned { 0. } else { 0.7 },
            );
            self.tooltip(
                &pin,
                if self.settings.pinned {
                    "Открепить панель"
                } else {
                    "Закрепить панель"
                },
            );
            if pin.clicked() {
                self.settings.pinned = !self.settings.pinned;
                self.audio.play(Cue::Switch(self.settings.pinned));
            }
        }
        let positions = [166., 230., 293., 355., 557., 616.];
        let icons = [Icon::Home, Icon::Server, Icon::Star, Icon::Bars, Icon::Gear, Icon::Info];
        let pos = self.marker.step(positions[self.target as usize], self.world.dt, 1., 460., 31.);
        if s > 0.05 {
            d.sticker(d.rect(19., pos - 23., width - 4., 46.), alpha(YELLOW, s), 3.);
        }
        d.fill(d.rect(0., pos - 16., 4.5, 32.), 4., if d.c.light { BLACK } else { YELLOW });
        for (i, page) in PAGES.iter().copied().enumerate() {
            let y = positions[i];
            let t = self.hit(ui, d, ("nav", i), d.rect(18., y - 25., width, 50.), Kind::Nav, page.name());
            let active = self.target == page;
            let pose = t.pose;
            let delay =
                if self.settings.reduced { 1. } else { ((self.elapsed - i as f32 * 0.044) * 3.9).clamp(0., 1.) };
            let a = d.shift(-42. * (1. - delay).powi(2) + pose.delta.x, pose.delta.y);
            let ink = if active && s > 0.55 {
                BLACK
            } else if active {
                YELLOW
            } else if t.over() {
                if d.c.light { BLACK } else { YELLOW }
            } else {
                alpha(d.c.text, 0.93)
            };
            if t.over() && !active {
                a.fill(a.rect(19., y - 22., width - 5., 44.), 22., alpha(d.c.text, 0.095));
            }
            let zoom = pose.scale();
            let x = 43.;
            let h = y + pose.lag * 0.47 - if i == 0 { pose.hover * 2. } else { 0. };
            let angle = pose.angle + pose.hover * [0., -0.09, 0.32, 0., 0.84, -0.23][i];
            if active && d.c.light && s < 0.56 {
                for (dx, dy) in [(0., 1.45), (0., -1.45), (-1.45, 0.), (1.45, 0.)] {
                    a.icon(icons[i], x + dx, h + dy, 26.8 * zoom, BLACK, angle);
                }
            }
            a.icon(icons[i], x, h, 25.6 * zoom, ink, angle);
            if s > 0.2 {
                let progress = ((s - 0.2 - i as f32 * 0.061) * 2.1).clamp(0., 1.);
                let text = a.clip(a.rect(62., y - 24., (width - 46.).max(0.), 48.));
                text.title(
                    75. + (1. - progress) * 17.,
                    y,
                    page.name(),
                    16. / d.font.max(1.),
                    alpha(ink, progress),
                    Align2::LEFT_CENTER,
                );
            } else {
                self.tooltip(&t, format!("{}  ·  Ctrl+{}", page.name(), i + 1));
            }
            if t.clicked() {
                self.navigate(page);
            }
        }
    }
    pub fn overlays(&self, d: &Canvas, screen: Rect) {
        let center = Align2::CENTER_CENTER;
        if let Some(t) = &self.toast
            && (self.popup.is_none()
                || t.error && matches!(self.popup, Some(Popup::Pick(_) | Popup::Quick | Popup::Details(_))))
            && self.sort_open.is_none()
        {
            let n = if self.settings.reduced { 1. } else { (t.age * 5.).min(1.).min((4.5 - t.age) * 5.) };
            if self.settings.vertical {
                let w = 404.;
                let g = d.p.layout(t.text.clone(), FontId::proportional(14. * d.k * d.font), WHITE, (w - 54.) * d.k);
                let h = g.size().y / d.k + 24.;
                let r = d.rect(22., screen.height() / d.k - h - 15., w, h);
                d.plate(r, 18., if t.error { rgb(0x5c1118) } else { BLACK }, 4.);
                d.icon(
                    if t.error { Icon::Warn } else { Icon::Info },
                    46.,
                    screen.height() / d.k - h / 2. - 15.,
                    18.,
                    YELLOW,
                    0.,
                );
                d.p.galley(r.left_top() + vec2(42., 12.) * d.k, g, WHITE);
            } else {
                let below = matches!(self.page, Page::Servers | Page::Stars | Page::Home) && self.popup.is_none();
                let a = d.shift(
                    0.,
                    (if below { 570. + 82. * (1. - n).powi(3) } else { -82. * (1. - n).powi(3) })
                        + 3.5 * (n * std::f32::consts::PI).sin(),
                );
                let w = (t.text.chars().count() as f32 * 8.7 * d.font + 66.).clamp(280., 720.);
                let r = a.rect(560. - w / 2., 64., w, 56.);
                a.plate(r, 21., if t.error { rgb(0x5c1118) } else { BLACK }, 6.);
                a.icon(
                    if t.error { Icon::Warn } else { Icon::Info },
                    585. - w / 2.,
                    92.,
                    21.,
                    if t.error { RED } else { YELLOW },
                    0.,
                );
                let g = a.p.layout(t.text.clone(), FontId::proportional(14. * d.k * d.font), WHITE, (w - 65.) * d.k);
                a.p.galley(center.anchor_size(a.xy(575., 92.), g.size()).min, g, WHITE);
            }
        }
        if let Some((r, text)) = &self.tip {
            let g = d.p.layout(
                text.clone(),
                FontId::proportional(14. * d.k),
                WHITE,
                (screen.width() - 48. * d.k).min(510. * d.k),
            );
            let size = (g.size() + vec2(26., 15.) * d.k).min(screen.size() - vec2(16., 16.));
            let pos = if r.center().y < screen.top() + 72. * d.k {
                r.center_bottom() + vec2(-size.x * 0.5, 6. * d.k)
            } else if r.left() < d.xy(110., 0.).x {
                r.right_center() + vec2(10. * d.k, -size.y / 2.)
            } else {
                r.center_top() - vec2(size.x / 2., size.y + 8. * d.k)
            };
            let pos = pos.clamp(screen.min + Vec2::splat(6.), screen.max - size - Vec2::splat(6.));
            let bounds = Rect::from_min_size(pos, size);
            d.plate(bounds, 11., BLACK, 3.);
            d.border(bounds, 11., 1., alpha(WHITE, 0.24));
            d.p.with_clip_rect(bounds.shrink(4. * d.k)).galley(bounds.min + vec2(13., 7.) * d.k, g, WHITE);
        }
    }
}
