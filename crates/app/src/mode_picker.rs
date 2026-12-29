//! Quick transport choice on the status strip. Only Window::select_mode may
//! change the mode. Moving the highlight or dismissing the picker never does.
use crate::{
    art::{CC, Canvas, Icon, LC},
    audio::Cue,
    controller::View,
    physics::{Kind, Spring},
    scene::{smooth, stiffness},
    settings::Settings,
    theme::*,
    visual::Face,
    window::Window,
};
use eframe::egui::*;
use std::f32::consts::PI;
use zzzvpn_core::config::Mode;

const OPTIONS: [(Mode, &str); 2] = [(Mode::Tun, "TUN"), (Mode::Proxy, "Прокси")];

#[derive(Default)]
pub(crate) struct Picker {
    open: bool,
    lift: Spring,
    selection: Option<Spring>,
    keyboard: Option<Mode>,
    restore_focus: bool,
}

impl Picker {
    pub fn open(&self) -> bool {
        self.open
    }
    pub fn visible(&self) -> bool {
        self.open || self.lift.x > 0.003
    }
    pub fn dismiss(&mut self) {
        self.open = false;
        self.keyboard = None;
        self.restore_focus = false;
    }
    fn step(&mut self, current: Mode, dt: f32, s: &Settings) -> bool {
        let proxy = f32::from(current == Mode::Proxy);
        let speed = stiffness(s);
        let damping = 0.99 - 0.21 * s.bounce.min(1.4);
        let selection = self.selection.get_or_insert_with(|| Spring::at(proxy));
        selection.follow(proxy, dt, 38. * speed, damping);
        // Keep the velocity on a second click. No delayed actions on close.
        let (rate, damp) = if self.open { (25., damping) } else { (21., 0.93) };
        self.lift.follow(f32::from(self.open), dt, rate * speed, damp);
        self.lift.moving() || selection.moving()
    }
    fn proxy(&self) -> f32 {
        self.selection.map_or(0., |p| p.x).clamp(0., 1.)
    }
}

impl Window {
    fn close_picker(&mut self, ctx: &Context, focus: bool) {
        self.scene.mode_picker.dismiss();
        self.scene.mode_picker.restore_focus = focus;
        self.audio.play(Cue::Close);
        ctx.request_repaint();
    }

    /// Escape belongs to the topmost control, including during a connection
    /// attempt or over a server picker. Do not send it to the page underneath.
    pub(crate) fn mode_keys(&mut self, ui: &Ui, v: &View) -> bool {
        if !self.scene.mode_picker.open {
            return false;
        }
        // Preserve the application's existing page and power shortcuts.
        if ui.input(|i| {
            i.modifiers.ctrl
                && [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Enter].iter().any(|key| i.key_pressed(*key))
        }) {
            self.scene.mode_picker.dismiss();
            return false;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.close_picker(ui.ctx(), self.scene.mode_picker.keyboard.is_some());
            return true;
        }
        let current = self.pending_mode.map_or(v.mode, |m| m.0);
        let focused = self.scene.mode_picker.keyboard.unwrap_or(current);
        let key = ui.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowLeft) || i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                Some(Mode::Tun)
            } else if i.consume_key(Modifiers::NONE, Key::ArrowRight) || i.consume_key(Modifiers::NONE, Key::ArrowDown)
            {
                Some(Mode::Proxy)
            } else if i.consume_key(Modifiers::NONE, Key::Tab) || i.consume_key(Modifiers::SHIFT, Key::Tab) {
                Some(if focused == Mode::Tun { Mode::Proxy } else { Mode::Tun })
            } else {
                None
            }
        });
        if let Some(key) = key {
            self.scene.mode_picker.keyboard = Some(key);
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Space)) {
            self.select_mode(self.scene.mode_picker.keyboard.unwrap_or(current), v);
            self.close_picker(ui.ctx(), true);
        }
        true
    }

    pub(crate) fn mode_button(&mut self, ui: &Ui, d: &Canvas, v: &View) -> f32 {
        let mode = self.pending_mode.map_or(v.mode, |m| m.0);
        let label = OPTIONS[usize::from(mode == Mode::Proxy)].1;
        let width = if mode == Mode::Tun { 110. } else { 129.5 };
        let area = d.rect(14., 1., width, 41.);
        let t = self.hit(ui, d, "network-mode", area, Kind::Nav, &format!("Режим соединения · {label}"));
        let picker = &mut self.scene.mode_picker;
        if std::mem::take(&mut picker.restore_focus) {
            t.res.request_focus();
        }
        if t.clicked() {
            if picker.open {
                picker.dismiss();
                self.audio.play(Cue::Close);
            } else {
                picker.open = true;
                picker.keyboard = (!t.res.clicked_by(PointerButton::Primary)).then_some(mode);
                t.res.surrender_focus();
                self.audio.play(Cue::Open);
            }
            ui.ctx().request_repaint();
        }
        ui.ctx().accesskit_node_builder(t.res.id, |node| node.set_expanded(picker.open));
        self.world.active |= picker.step(mode, self.world.dt, &self.settings);
        let lift = picker.lift.x;
        let fill = smooth(lift);
        let w = 110. + 19.5 * picker.proxy();
        // Shade the uninterrupted artwork before painting the status strip.
        // Clipping this wash to the content column would leave horizontal seams.
        if fill > 0. {
            let shade = if d.c.light { 0.14 } else { 0.23 };
            d.fill(ui.max_rect(), 0., alpha(BLACK, shade * fill));
        }
        let tag = d.rect(12.5, 2.8, w + 1.4, 34.8);
        let base = if t.over() { d.c.raised } else { d.c.plate };
        d.elastic(tag, t.pose, || d.tag(tag, base.lerp_to_gamma(YELLOW, fill), 1.6, 2.));
        let dark_ink = d.c.light || fill >= 0.43;
        let ink = if dark_ink { BLACK } else { d.c.text };
        let icon = t.icon(d);
        icon.icon(Icon::Connection, 39., 20.2, 19.5, if dark_ink { BLACK } else { YELLOW }, 0.);
        icon.icon(Icon::Chevron, w - 6.5, 20.5, 10.8, ink, PI * (1. - lift));
        // Change the lettering only when the widening tag can hold the
        // complete word. The selected mode and accessible name are immediate.
        let proxy = picker.proxy() >= 0.65;
        t.content(d).word(
            53.,
            20.2,
            OPTIONS[usize::from(proxy)].1,
            13.8 * d.font,
            if proxy { 56. } else { 38. },
            ink,
            LC,
            Face::Heading,
        );
        if picker.visible() {
            self.mode_panel(ui, d, v, mode, area);
        }
        width
    }

    fn mode_panel(&mut self, ui: &Ui, d: &Canvas, v: &View, mode: Mode, trigger: Rect) {
        let screen = ui.max_rect();
        let cover = Rect::from_min_max(
            pos2(screen.left(), screen.top() + crate::shell::TOP * d.k),
            pos2(screen.right(), d.o.y),
        );
        let lift = self.scene.mode_picker.lift.x;
        let open = self.scene.mode_picker.open;
        let opacity = smooth(lift * 2.);
        let anchor_x = trigger.center().x;
        let short = crate::layout::landscape(screen.size());
        let compact = !short && screen.height() / d.k < 790.;
        let extra = 120. * (d.font - 1.).max(0.) + if compact { 32. } else { 0. };
        let height = if short { 57. } else { 84. };
        let panel = d.rect(13., -height - 12., 266. + extra, height);
        // The separate foreground layer consumes an outside click, even when
        // the cursor is over the power disk, a scroll area or a list action.
        let area = Area::new(Id::unique("mode-picker"))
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
            let panel_surface = Canvas { p: overlay.painter().clone(), ..d.clone() };
            let d = &panel_surface;
            let scene = overlay.ctx().graphics_mut(|g| g.entry(overlay.layer_id()).next_idx());
            let echo = self.world.recoil(panel);
            let layer = d.fade(opacity).shift(echo.x, echo.y);
            let body = &layer;
            let r = panel.translate(echo * d.k);
            let tail = (anchor_x - d.o.x) / d.k;
            for (spread, ink) in [(6., 0.10), (3., 0.19)] {
                body.fill(r.expand(spread * d.k).translate(vec2(0., 3.5 * d.k)), 18. + spread, alpha(BLACK, ink));
            }
            body.panel(r, 18., d.c.plate, 2.1, 2.2);
            let tip = [body.xy(tail - 10., -14.2), body.xy(tail, -3.6), body.xy(tail + 10., -14.2)];
            body.p.add(Shape::convex_polygon(tip.to_vec(), d.c.plate, Stroke::NONE));
            body.p.add(Shape::line(tip.to_vec(), Stroke::new(1.9 * d.k, BLACK)));
            if !short {
                body.word(31., -75.8, "Режим работы", 15.6 * d.font, 228. + extra, d.c.text, LC, Face::Heading);
            }
            if !open || lift < 0.44 {
                overlay.disable();
            }
            let choice = self.mode_choices(overlay, body, mode, extra);
            let pivot = pos2(anchor_x, d.o.y);
            let scale = 0.64 + lift * 0.36;
            let transform = emath::TSTransform { scaling: scale, translation: pivot.to_vec2() * (1. - scale) };
            overlay.ctx().graphics_mut(|g| {
                let items = g.entry(overlay.layer_id());
                items.transform_after_rounding_range(scene, items.next_idx(), transform);
            });
            if open {
                if let Some(chosen) = choice {
                    self.select_mode(chosen, v);
                    self.close_picker(overlay.ctx(), false);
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

    fn mode_choices(&mut self, ui: &Ui, d: &Canvas, current: Mode, extra: f32) -> Option<Mode> {
        let half = 122. + extra * 0.5;
        let track = d.rect(24., -59., half * 2., 37.);
        let hits = OPTIONS.map(|(mode, label)| {
            let x = if mode == Mode::Tun { 24. } else { 24. + half };
            let t = self.hit(
                ui,
                d,
                ("mode-option", mode == Mode::Proxy),
                d.rect(x, -60., half, 39.),
                Kind::Toggle,
                &format!("Выбрать {label}"),
            );
            t.res.widget_info(|| WidgetInfo::selected(Role::RadioButton, t.res.enabled(), mode == current, label));
            if ui.is_enabled() && self.scene.mode_picker.keyboard == Some(mode) {
                t.res.request_focus();
            }
            t
        });
        let index = usize::from(current == Mode::Proxy);
        let active = &hits[index];
        let inactive = &hits[1 - index];
        let t = self.scene.mode_picker.proxy();
        let x = 26. + (half - 5.) * t;
        let chip = d.rect(x, -57., half + 1., 33.);
        let mut contact = inactive.pose;
        // The unselected half shares the track. Map its contact back to
        // the whole track so the highlight stays under the pointer.
        let side = if index == 0 { 1. } else { -1. };
        contact.glint.x = (contact.glint.x + side) * 0.5;
        contact.anchor.x = (contact.anchor.x + side) * 0.5;
        d.elastic(track, contact, || d.panel(track, 18.5, if inactive.over() { d.c.raised } else { d.c.bg }, 1.6, 0.8));
        d.elastic(chip, active.pose, || {
            d.sliding_fin(chip, t, YELLOW, 1.65, true);
            if self.settings.motion() && !self.settings.eco && (t == 0. || t == 1.) {
                d.cut_light(chip, t > 0.5, self.scene.idle + 3.5, 14.4);
            }
        });
        for (i, (_, label)) in OPTIONS.into_iter().enumerate() {
            let item = &hits[i];
            let tick = if i == 0 { 1. - t } else { t };
            let center = 24. + (i as f32 + 0.5) * half;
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
            for (l, r, color) in [(16., left, ink), (left, right, BLACK), (right, 275. + extra, ink)] {
                if l < center + 51. && r > center - 50. {
                    let clip = d.rect(l, -60., r - l, 40.);
                    text.clip(clip).word(cx, -40.5, label, size, max_text, color, CC, Face::Heading);
                    if tick > 0.001 {
                        icon.clip(clip).icon(Icon::Save, mark, -40.5, 12., alpha(color, tick), 0.);
                    }
                }
            }
        }
        // Paint both labels even on the last interactive frame.
        OPTIONS.into_iter().zip(&hits).find_map(|((mode, _), t)| t.clicked().then_some(mode))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picker_is_frame_independent_and_reverses_without_resetting() {
        let s = Settings::default();
        let mut samples = Vec::new();
        for hz in [30, 60, 144] {
            let dt = 1. / hz as f32;
            let mut picker = Picker::default();
            assert!(!picker.step(Mode::Tun, dt, &s));
            picker.open = true;
            for _ in 0..hz / 6 {
                picker.step(Mode::Tun, dt, &s);
            }
            samples.push(picker.lift.x);
            assert!(picker.lift.x > 0.97 && picker.lift.x < 1.04);
            picker.dismiss();
            picker.step(Mode::Proxy, dt, &s);
            let before = picker.lift.x;
            picker.open = true;
            picker.step(Mode::Proxy, 0., &s);
            assert_eq!(picker.lift.x, before);
            picker.step(Mode::Proxy, 0.001, &s);
            assert!(picker.lift.x < before);
            picker.dismiss();
            for _ in 0..hz {
                picker.step(Mode::Proxy, dt, &s);
            }
            assert!(!picker.visible());
            assert_eq!(picker.proxy(), 1.);
            assert!(!picker.step(Mode::Proxy, dt, &s));
        }
        assert!(samples.iter().all(|x| (x - samples[0]).abs() < 0.0001));
    }

    #[test]
    fn picker_obeys_reduced_motion_and_starts_in_the_saved_mode() {
        let mut picker = Picker::default();
        let s = Settings { reduced: true, ..Default::default() };
        assert!(!picker.step(Mode::Proxy, -1., &s));
        assert_eq!(picker.proxy(), 1.);
        picker.open = true;
        picker.keyboard = Some(Mode::Tun);
        assert!(!picker.step(Mode::Proxy, -1., &s));
        assert_eq!(picker.lift.x, 1.);
        picker.dismiss();
        assert!(!picker.step(Mode::Tun, -1., &s));
        assert_eq!(picker.proxy(), 0.);
        assert!(!picker.visible() && picker.keyboard.is_none());
    }
}
