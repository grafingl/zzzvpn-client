//! One window column. The header and bottom controls have their own fixed
//! layout slots. All pages, pickers and modal scroll areas use the same body.
use crate::{
    art::{CC, Canvas, Icon, LC},
    audio::Cue,
    controller::{Action, View},
    physics::Kind,
    theme::*,
    visual::Face,
    window::{PAGES, Page, Popup, Window},
};
use eframe::egui::*;
use zzzvpn_core::{config::Mode, ipc::Protection};

pub const TOP: f32 = 56.;
pub const BOTTOM: f32 = 139.;

impl Window {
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

    pub fn surface(&mut self, ui: &mut Ui, frame: &eframe::Frame, d: &Canvas, v: &View, screen: Rect) {
        // Preserve the artwork at t=0. Each fragment keeps its own phase and
        // pauses near its turning points. No pointer data enters the drift.
        let time = self.time * 2.64;
        #[cfg(feature = "ui-audit")]
        let time = self.qa.background_time.unwrap_or(time);
        d.background(screen, &self.settings, &self.assets, time, self.dimming.page_opacity());
        let h = screen.height() / d.k;
        let width = screen.width() / d.k;
        let landscape = crate::layout::landscape(screen.size());
        let delta = if landscape { (width * 0.25).clamp(227., 298.) } else { 0. };
        let height = (h - TOP - BOTTOM).max(1.);
        let bounds = d.rect(delta, TOP, 448., height);
        let menu_dim = self.dimming.menu_opacity();
        if menu_dim > 0. {
            d.fill(bounds, 0., alpha(d.c.bg, menu_dim));
        }
        let body = d.shift(delta, TOP).clip(bounds);
        let mut main = ui.new_child(UiBuilder::new().id_salt("column").max_rect(screen));
        self.title_bar(&mut main, frame, d, screen);
        if landscape {
            let left = d.rect(-delta, TOP, 448., height);
            let mut dial = main.new_child(UiBuilder::new().id_salt("power-area").max_rect(left));
            dial.set_clip_rect(left);
            if self.popup.is_some() || self.sort_open.is_some() {
                dial.disable();
            }
            self.wide_power(&dial, &d.shift(-delta, TOP).clip(left), v, height);
        }
        let mut content = main.new_child(UiBuilder::new().id_salt("body").max_rect(bounds));
        content.set_clip_rect(bounds);
        // Move only the frame being painted. Scroll IDs, access keys, focus
        // and the layout viewport never depend on the navigation spring.
        let menu = self.sort_open.is_some() || self.popup.is_some();
        let age = self.scene.menu_age;
        let origin = self.scene.menu_origin.unwrap_or(bounds.center());
        let offset = self.scene.nav.offset(false) * d.k;
        let lag = self.scene.nav.offset(true) * d.k;
        let transitioning =
            self.settings.motion() && if menu { age < 0.24 } else { lag.x.abs() + offset.x.abs() > 0.05 };
        let start = transitioning.then(|| d.p.ctx().graphics_mut(|g| g.entry(d.p.layer_id()).next_idx()));
        if let Some(scope) = self.sort_open {
            self.sort_menu(&mut content, &body, v, scope, bounds);
        } else {
            match self.popup {
                Some(Popup::Pick(_) | Popup::Quick) => self.list(&mut content, &body, v, true),
                Some(p) => self.dialog(&mut content, &body, v, p, bounds),
                None => match self.page {
                    Page::Servers | Page::Stars => self.list(&mut content, &body, v, false),
                    Page::Settings => self.preferences(&mut content, &body, v),
                    Page::Home => self.home(&mut content, &body, v, landscape),
                },
            }
        }
        if let Some(start) = start {
            use emath::TSTransform;
            let expand = crate::scene::smooth(age / 0.23);
            let scale = 0.935 + 0.065 * expand;
            let toward = TSTransform { scaling: scale, translation: origin.to_vec2() * (1. - scale) };
            let heading = TSTransform::from_translation(offset);
            let panels = TSTransform::from_translation(lag);
            let cut = bounds.top() + d.k * 57.;
            d.p.ctx().graphics_mut(|graphics| {
                let list = graphics.entry(d.p.layer_id());
                for i in start.0..list.next_idx().0 {
                    list.mutate_shape(layers::ShapeIdx(i), |s| {
                        let t = if menu {
                            toward
                        } else if s.shape.visual_bounding_rect().center().y < cut {
                            heading
                        } else {
                            panels
                        };
                        s.clip_rect = t.mul_rect(s.clip_rect).intersect(bounds);
                        s.transform_after_tessellation = t * s.transform_after_tessellation;
                    });
                }
            });
        }
        self.bottom_bar(&main, d, v, h - BOTTOM);
        self.overlays(&d.shift(delta, 0.), screen);
        d.border(screen, 0., 1., if d.c.light { alpha(BLACK, 0.65) } else { BLACK });
    }
    fn title_bar(&mut self, ui: &mut Ui, frame: &eframe::Frame, d: &Canvas, screen: Rect) {
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        // Caption controls stay on the physical window edge, even when snapped.
        let aligned = Canvas { o: screen.min, ..d.clone() };
        let d = &aligned;
        let width = screen.width() / d.k;
        let logo = self.hit(ui, d, "wordmark", d.rect(16., 5., 136., 45.), Kind::Sticker, "ZZZvpn · На главную");
        logo.content(d).wordmark(85., 28.5, 0.85 * logo.pose.scale(), logo.pose.angle);
        if logo.clicked() {
            self.navigate(Page::Home);
        }
        #[cfg(feature = "demo-only")]
        {
            let tag = self.hit(ui, d, "audit-tag", d.rect(155., 10., 66., 36.), Kind::Nav, "Сценарии проверки");
            d.test_badge(188., 27.9, tag.over());
            if tag.clicked() {
                self.open(Popup::Demo);
            }
        }
        let drag = ui.interact(
            d.rect(if crate::OFFLINE { 221. } else { 153. }, 5., width - if crate::OFFLINE { 351. } else { 283. }, 44.),
            Id::unique("title-drag"),
            Sense::click_and_drag(),
        );
        if drag.double_clicked() {
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
        } else if drag.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
            if max {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            } else {
                self.native.begin(frame);
            }
            ui.ctx().request_repaint();
        }
        for (i, (icon, title)) in [
            (Icon::Minus, "Свернуть"),
            (if max { Icon::Restore } else { Icon::Max }, if max { "Восстановить" } else { "Развернуть" }),
            (Icon::Close, "Скрыть в трей"),
        ]
        .into_iter()
        .enumerate()
        {
            let x = width - [109., 69., 26.5][i];
            let t = self.hit(ui, d, ("caption", i), d.rect(x - 19.75, 5., 39.5, 41.), Kind::Nav, title);
            if icon == Icon::Close || t.over() {
                let r = d.rect(x - 13., 12.5, 26., 26.);
                d.elastic(r, t.pose, || d.window_control(icon, x, 25.5, t.over()));
            } else {
                t.icon(d).window_control(icon, x, 25.5, false);
            }
            self.tooltip(&t, title);
            if t.clicked() {
                match i {
                    0 => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
                    1 => ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max)),
                    _ => self.hide(ui.ctx()),
                }
            }
        }
        if !max {
            self.resize(ui, screen, frame);
        }
    }

    fn bottom_bar(&mut self, ui: &Ui, root: &Canvas, v: &View, y: f32) {
        let viewport = ui.max_rect();
        let wide = crate::layout::landscape(viewport.size());
        let extra = if wide { (viewport.width() / root.k - 448.).min(690.) } else { 0. };
        let d = &root.shift(-extra * 0.5, y);
        let c = d.c;
        let mode = self.pending_mode.map_or(v.mode, |m| m.0);
        let mode_text = if mode == Mode::Tun { "TUN" } else { "Прокси" };
        let protection = if v.applying {
            "Проверка…"
        } else {
            match v.status.protection {
                Protection::Off => "Выкл.",
                Protection::Unknown => "Нет данных",
                Protection::Guarded => "Вкл.",
                Protection::Blocked => "Сеть закрыта",
            }
        };
        let tint = match v.status.protection {
            Protection::Blocked => c.warning,
            Protection::Guarded if !c.light => LIME,
            Protection::Guarded => rgb(0x397900),
            _ => c.muted,
        };
        let net_w = if mode == Mode::Tun { 92.5 } else { 112. };
        let t = self.hit(ui, d, "network-mode", d.rect(14., 1., net_w, 41.), Kind::Nav, "Настройки TUN и прокси");
        let tag = d.rect(12.5, 2.8, net_w + 1.4, 34.8);
        d.elastic(tag, t.pose, || d.tag(tag, if t.over() { c.raised } else { c.plate }, 1.6, 2.));
        t.icon(d).icon(Icon::Connection, 40., 20.2, 19.5, if c.light { BLACK } else { YELLOW }, 0.);
        t.content(d).word(55.6, 20.2, mode_text, 13.8 * d.font, net_w - 55., c.text, LC, Face::Heading);
        self.tooltip(&t, "Режим соединения");
        if t.clicked() {
            self.open_connection(false);
        }
        let full = format!("Kill Switch · {protection}");
        let fs = 14. * d.font.min(1.14);
        let width = (d.lettering(&full, Face::Control, fs, 260.).mesh_bounds.width() / d.k + 53.)
            .clamp(191., (409. - net_w).min(270.));
        let x = 436. + extra - width;
        let t = self.hit(ui, d, "kill-switch", d.rect(x, 1., width, 41.), Kind::Nav, &full);
        let tag = d.rect(x - 1.5, 2.8, width + 2.6, 34.8);
        d.elastic(tag, t.pose, || d.tag(tag, if t.over() { c.raised } else { c.plate }, 1.6, 2.));
        t.icon(d).icon(Icon::Shield, x + 28., 20., 20.2, if v.status.protection.enabled() { tint } else { c.text }, 0.);
        let w = width - 55.;
        let left = "Kill Switch";
        let value = format!("· {protection}");
        let a = d.lettering(left, Face::Heading, fs, 280.).mesh_bounds.width() / d.k;
        let b = d.lettering(&value, Face::Control, fs, 280.).mesh_bounds.width() / d.k;
        let fit = (w / (a + b + 5.)).min(1.);
        t.content(d).word(x + 46., 20., left, fs * fit, a * fit + 1., c.text, LC, Face::Heading);
        t.content(d).word(x + 46. + (a + 5.) * fit, 20., &value, fs * fit, b * fit + 1., tint, LC, Face::Control);
        self.tooltip(&t, v.status.protection.label());
        if t.clicked() {
            self.open_connection(true);
        }
        let screen = ui.max_rect();
        let nav = Rect::from_min_max(pos2(screen.left(), d.xy(0., 45.5).y), screen.max);
        d.fill(nav, 0., if c.light { rgb(0xfffefd) } else { rgb(0x0d0d0e) });
        let size = 108.1 + extra / 4.;
        let slot = |i: f32| 62.4 + extra / 8. + size * i - 1.5 * (i - 2.).clamp(0., 1.);
        let at = slot(self.scene.nav.index());
        let landing = self.scene.nav.landing() * self.settings.bounce;
        let tabs = [0, 1, 2, 3].map(|i| {
            let x = slot(i as f32);
            let t = self.hit(
                ui,
                d,
                ("nav", i),
                d.rect(x - size / 2. + 1., 47., size - 2., 88.),
                Kind::Nav,
                PAGES[i].name(),
            );
            t.res.widget_info(|| {
                WidgetInfo::selected(Role::RadioButton, t.res.enabled(), self.target == PAGES[i], PAGES[i].name())
            });
            t
        });
        let r = d.rect(at - 38. - landing * 1.35, 58.7 + landing * 1.8, 73. + landing * 2.7, 39. - landing * 1.65);
        let active = &tabs[self.target as usize];
        let echo = self.world.recoil(r);
        let r = r.translate(echo * d.k);
        d.elastic(r, active.pose, || {
            d.fin(r, false, YELLOW, 2.15, false);
            if self.settings.motion() && !self.settings.eco {
                d.cut_light(r, false, self.scene.idle + 5.25, 18.75);
            }
        });
        for (i, (page, icon)) in PAGES.into_iter().zip([Icon::Home, Icon::Server, Icon::Star, Icon::Gear]).enumerate() {
            let t = &tabs[i];
            let x = slot(i as f32);
            let on = self.target == page;
            let hot = t.over();
            let text = if on && !c.light {
                YELLOW
            } else if on || hot {
                c.text
            } else if c.light {
                rgb(0x343335)
            } else {
                rgb(0xe4e2e5)
            };
            let ink = if hot && !c.light && !on {
                YELLOW
            } else if on && !c.light {
                rgb(0xe4e2e5)
            } else {
                text
            };
            let icon_sz = [26.6, 28., 27.5, 29.3][i];
            let seat = crate::scene::smooth(1. - (at - x).abs() / 41.);
            let plate = t.icon(d);
            let mark = |p: &Canvas, c| {
                p.icon(icon, x - 2.6 * seat, 78.3 + 2.4 * landing * seat, icon_sz * t.pose.scale(), c, 0.)
            };
            // Match the contrast on both sides while a fin crosses an icon.
            if (at - x).abs() < 9. {
                mark(&plate, BLACK);
            } else if (at - x).abs() > 58. {
                mark(&plate, ink);
            } else {
                let left = at - 34.;
                let right = at + 26.;
                for (a, b, col) in [(0., left, ink), (left, right, BLACK), (right, 448. + extra, ink)] {
                    if a < x + 24. && b > x - 24. {
                        mark(&plate.clip(d.rect(a, 49., b - a, 58.)), col);
                    }
                }
            }
            d.word(
                x,
                115.4,
                page.name(),
                15. * d.font.min(1.14),
                size - 6.,
                text,
                CC,
                if on { Face::Strong } else { Face::Caption },
            );
            self.tooltip(t, format!("{} · Ctrl+{}", page.name(), i + 1));
            if t.clicked() {
                self.navigate(page);
            }
        }
    }

    fn overlays(&self, d: &Canvas, screen: Rect) {
        if let Some(t) = &self.toast
            && self.sort_open.is_none()
            && (self.popup.is_none() || t.error || self.checks.has_run())
        {
            let g = d.p.layout(t.text.clone(), FontId::proportional(14. * d.k * d.font), WHITE, 350. * d.k);
            let h = g.size().y / d.k + 24.;
            let y = screen.height() / d.k - BOTTOM - h - 9.;
            let r = d.rect(20., y, 408., h);
            d.panel(r, 14., if t.error { rgb(0x52241e) } else { rgb(0x232225) }, 2.3, 2.);
            d.border(r, 14., 1.25, if t.error { CORAL } else { alpha(YELLOW, 0.60) });
            d.icon(if t.error { Icon::Warn } else { Icon::Info }, 44., y + h / 2., 18., YELLOW, 0.);
            d.p.galley(r.left_top() + vec2(43., 12.) * d.k, g, WHITE);
        }
        if let Some((r, text)) = &self.tip
            && d.p
                .ctx()
                .input(|i| !i.pointer.any_down() && i.pointer.is_still() && i.pointer.time_since_last_movement() > 0.45)
        {
            crate::marquee::tooltip(d, screen, *r, text);
        }
    }
}
