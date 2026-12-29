use crate::{
    art::{Canvas, Icon},
    audio::Cue,
    physics::{Contact, Kind, Pose},
    theme::*,
    visual::{ButtonTone, Face},
    window::Window,
};
use eframe::egui::*;
use std::hash::Hash;

/// Expose the same percentage shown in the UI to keyboard and Windows UI
/// Automation users. A focus-only request never modifies the slider.
pub fn percent_slider(ui: &Ui, r: &Response, label: &str, value: f32, min: f32, max: f32) -> f32 {
    use eframe::egui::accesskit::{Action, ActionData};
    let mut next = value;
    let focused = r.has_focus();
    if r.enabled() {
        ui.input(|input| {
            if input.accesskit_action_requests(r.id, Action::Increment).next().is_some() {
                next += 1.;
            }
            if input.accesskit_action_requests(r.id, Action::Decrement).next().is_some() {
                next -= 1.;
            }
            for req in input.accesskit_action_requests(r.id, Action::SetValue) {
                if let Some(ActionData::NumericValue(n)) = req.data
                    && n.is_finite()
                {
                    next = n as f32;
                }
            }
            if focused {
                if input.key_pressed(Key::Home) {
                    next = min;
                }
                if input.key_pressed(Key::End) {
                    next = max;
                }
            }
        });
    }
    let next = next.round().clamp(min, max);
    r.widget_info(|| WidgetInfo::slider(r.enabled(), next as f64, label));
    ui.ctx().accesskit_node_builder(r.id, |node| {
        node.set_min_numeric_value(min as f64);
        node.set_max_numeric_value(max as f64);
        node.set_numeric_value_step(1.);
        if r.enabled() {
            node.add_action(Action::SetValue);
            if next < max {
                node.add_action(Action::Increment);
            }
            if next > min {
                node.add_action(Action::Decrement);
            }
        }
    });
    next
}
pub struct Touch {
    pub res: Response,
    pub pose: Pose,
    pub rect: Rect,
}
impl Touch {
    pub fn clicked(&self) -> bool {
        self.res.clicked() && !(self.pose.cancelled && self.res.clicked_by(PointerButton::Primary))
    }
    fn focus_ring(&self, d: &Canvas) {
        if self.res.has_focus() && !self.res.hovered() {
            d.border(self.res.rect.expand(d.k * 2.), 12., 2., ORANGE);
        }
    }
    /// Both targets must exist before painting their common background.
    /// Draw keyboard focus over it, just behind the selected chip.
    pub(crate) fn track(hits: &[Self; 2], selected: usize, d: &Canvas, r: Rect, fill: Ink, stroke: f32, depth: f32) {
        let inactive = &hits[1 - selected];
        let base = if inactive.over() { d.c.raised } else { fill };
        inactive.panel(d, r, r.height() * 0.5 / d.k, base, stroke, depth);
        for hit in hits {
            hit.focus_ring(d);
        }
    }
    pub(crate) fn panel(&self, d: &Canvas, r: Rect, radius: f32, fill: Ink, weight: f32, depth: f32) {
        // The entire row can operate a small switch, and two radio options
        // can share one track. Project the pressure onto its actual face.
        let mut pose = self.pose;
        let at = self.res.rect.center() + pose.anchor * self.res.rect.size() * 0.5;
        pose.anchor = (r.clamp(at) - r.center()) * 2. / r.size().max(Vec2::splat(1.));
        d.elastic(r, pose, || d.panel(r, radius, fill, weight, depth));
    }
    pub(crate) fn content(&self, d: &Canvas) -> Canvas {
        let offset = self.pose.content();
        d.shift(offset.x, offset.y)
    }
    pub(crate) fn icon(&self, d: &Canvas) -> Canvas {
        let offset = self.pose.delta + self.pose.icon;
        d.shift(offset.x, offset.y)
    }
    pub fn over(&self) -> bool {
        self.pose.held || self.res.hovered() || self.res.has_focus()
    }
}
impl Window {
    pub fn body(&mut self, key: impl Hash + std::fmt::Debug, kind: Kind) -> Pose {
        self.world.pose(Id::unique(key), kind, Vec2::splat(0.5), (false, false, Vec2::ZERO), &self.settings)
    }
    pub fn hit(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        key: impl Hash + std::fmt::Debug,
        r: Rect,
        kind: Kind,
        label: &str,
    ) -> Touch {
        let t = self.touch(ui, d, key, r, kind, label, true);
        t.focus_ring(d);
        t
    }
    pub(crate) fn segment_hit(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        key: impl Hash + std::fmt::Debug,
        r: Rect,
        label: &str,
    ) -> Touch {
        self.touch(ui, d, key, r, Kind::Toggle, label, true)
    }
    pub(crate) fn power_hit(&mut self, ui: &Ui, d: &Canvas, r: Rect, label: &str, active: bool) -> Touch {
        self.touch(ui, d, "power", r, Kind::Power, label, active && ui.is_enabled())
    }
    #[allow(clippy::too_many_arguments)]
    fn touch(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        key: impl Hash + std::fmt::Debug,
        r: Rect,
        kind: Kind,
        label: &str,
        active: bool,
    ) -> Touch {
        #[cfg(feature = "ui-audit")]
        if ui.is_enabled() && ui.clip_rect().contains(r.center()) {
            self.qa.targets.push((label.to_owned(), r.center()));
        }
        let id = ui.make_persistent_id(key);
        #[cfg(feature = "ui-audit")]
        if matches!(kind, Kind::Power) {
            ui.ctx().data_mut(|d| d.insert_temp(Id::unique("qa-power"), id));
        }
        let view = ui.ctx().viewport_rect();
        // Animation is visual only. Repeated clicks always address the same logical control.
        let mut res = ui.interact(r, id, Sense::click());
        let over = res.hover_pos().filter(|p| !matches!(kind, Kind::Power) || crate::physics::power_contains(r, *p));
        if !matches!(kind, Kind::Power) || over.is_some() {
            res = res.on_hover_cursor(CursorIcon::PointingHand);
        }
        res.widget_info(|| WidgetInfo::labeled(Role::Button, res.enabled(), label));
        let hit = Contact {
            rect: r,
            scale: d.k,
            over,
            clicked: res.clicked(),
            owns_press: res.enabled() && (res.is_pointer_button_down_on() || res.clicked_by(PointerButton::Primary)),
        };
        let mut pose =
            if active { self.world.control(id, kind, view, hit, &self.settings) } else { self.world.passive_power(id) };
        if !res.enabled() {
            pose.glint = Default::default();
        }
        if pose.entered && self.settings.hover {
            self.audio.play(Cue::Hover);
        }
        if pose.pushed {
            self.audio.play(Cue::Down);
        }
        if pose.released {
            self.audio.play(Cue::Up);
        }
        let rect = r.translate(pose.content() * d.k);
        let t = Touch { res, pose, rect };
        #[cfg(feature = "ui-audit")]
        {
            if pose.edge.length_sq() > self.qa.edge.length_sq() {
                self.qa.edge = pose.edge;
            }
            self.qa.clicks += u64::from(t.clicked());
        }
        if t.clicked() {
            self.scene.trigger = Some(r.center());
        }
        t
    }
    pub fn tooltip(&mut self, t: &Touch, label: impl Into<String>) {
        if t.over() {
            if t.res.hovered() && t.res.ctx.input(|i| i.pointer.time_since_last_movement() < 0.46) {
                t.res.ctx.request_repaint_after(std::time::Duration::from_millis(475));
            }
            self.tip = Some((t.rect, label.into()));
        }
    }
    pub fn danger_button(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        key: impl Hash + std::fmt::Debug,
        r: Rect,
        label: &str,
        _primary: bool,
    ) -> bool {
        let t = self.hit(ui, d, key, r, Kind::Card, label);
        let tone = if !t.res.enabled() { ButtonTone::Disabled } else { ButtonTone::Destructive };
        d.live_button(r, Some(Icon::Trash), label, tone, t.over(), false, t.pose);
        t.clicked()
    }
    pub fn button(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        key: impl Hash + std::fmt::Debug,
        r: Rect,
        label: &str,
        primary: bool,
    ) -> bool {
        self.paint_button(ui, d, key, r, None, label, primary)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn action_button(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        key: impl Hash + std::fmt::Debug,
        r: Rect,
        icon: Icon,
        label: &str,
        primary: bool,
    ) -> bool {
        self.paint_button(ui, d, key, r, Some(icon), label, primary)
    }
    #[allow(clippy::too_many_arguments)]
    fn paint_button(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        key: impl Hash + std::fmt::Debug,
        r: Rect,
        icon: Option<Icon>,
        label: &str,
        primary: bool,
    ) -> bool {
        let t = self.hit(ui, d, key, r, Kind::Card, label);
        let tone = if !t.res.enabled() {
            ButtonTone::Disabled
        } else if primary {
            ButtonTone::Primary
        } else {
            ButtonTone::Neutral
        };
        d.live_button(r, icon, label, tone, t.over(), false, t.pose);
        t.clicked()
    }
    pub fn switch(&mut self, ui: &Ui, d: &Canvas, row_pos: (f32, f32, f32), label: &str, on: bool) -> bool {
        let (x, y, w) = row_pos;
        let row = d.rect(x, y - 20., w, 40.);
        let t = self.hit(ui, d, ("switch", label), row, Kind::Toggle, label);
        t.res.widget_info(|| WidgetInfo::selected(Role::Switch, t.res.enabled(), on, label));
        let position = self.world.value(t.res.id.with("handle"), f32::from(on));
        d.word(
            x,
            y,
            label,
            15.9 * d.font,
            w - 61.,
            if t.res.enabled() { d.c.text } else { d.c.muted },
            Align2::LEFT_CENTER,
            Face::Caption,
        );
        let cx = x + w - 25.;
        let cy = y;
        let rect = d.rect(cx - 24., cy - 12.5, 48., 25.);
        t.panel(d, rect, 13., if on { YELLOW } else { d.c.raised }, 1.95, 1.4);
        let d = &t.icon(d);
        let sx = cx - 11.35 + 22.7 * position.clamp(-0.035, 1.035);
        d.dot(sx, cy, 8.35, if on || d.c.light { BLACK } else { PURE });
        if on {
            d.line((sx - 1.6, cy + 3.), (sx + 1.6, cy - 3.), 1.8, YELLOW);
        }
        if t.over() {
            d.border(rect.expand(d.k * 1.6), 16., 1., d.c.accent);
        }
        if t.clicked() {
            self.audio.play(Cue::Switch(!on));
            !on
        } else {
            on
        }
    }
    pub fn slider(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        row_pos: (f32, f32, f32),
        label: &str,
        value: f32,
        range: (f32, f32),
    ) -> f32 {
        let (x, y, w) = row_pos;
        let (left, length) = (0., 0.78);
        let title_y = y - 22.;
        let track = d.rect(x + w * left, y - 15., w * length, 30.);
        let id = ui.make_persistent_id(("scale", label));
        let r = ui
            .interact(track.expand2(vec2(d.k * 7., 0.)), id, Sense::click_and_drag())
            .on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
        let mut v = value;
        if let Some(pos) = r.interact_pointer_pos() {
            v = range.0 + (range.1 - range.0) * (pos.x - track.left()) / track.width();
        }
        if r.has_focus() {
            v += ui.input(|i| {
                (i32::from(i.key_pressed(Key::ArrowRight)) - i32::from(i.key_pressed(Key::ArrowLeft))) as f32
            }) * 0.05;
        }
        v = percent_slider(ui, &r, label, v * 100., range.0 * 100., range.1 * 100.) / 100.;
        if (v - value).abs() > 0.0001 {
            self.audio.play(Cue::Slide);
        }
        let t = self.world.value(id, (v - range.0) / (range.1 - range.0));
        let a = x + w * left;
        let b = a + w * length * t;
        d.word(x, title_y, label, 15.1 * d.font, w - 3., d.c.text, Align2::LEFT_CENTER, Face::Caption);
        d.panel(d.rect(a - 2., y - 4.3, w * length + 4., 8.6), 4.3, d.c.raised, 1.35, 0.85);
        d.fill(d.rect(a, y - 2.6, (b - a).max(0.), 5.2), 2.6, YELLOW);
        d.coin(b, y, if r.dragged() { 8.1 } else { 9.5 }, true);
        d.dot(b, y, 4.4, BLACK);
        if r.hovered() || r.has_focus() {
            d.ring(b, y, 11.3, 1.4, d.c.accent);
        }
        d.tag(d.rect(x + w - 65., y - 13., 65., 26.), d.c.raised, 1.55, 0.8);
        d.word(
            x + w - 32.5,
            y,
            &format!("{:.0}%", v * 100.),
            13.85,
            50.,
            d.c.text,
            Align2::CENTER_CENTER,
            Face::Heading,
        );
        v
    }
    pub fn icon_button(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        key: impl Hash + std::fmt::Debug,
        r: Rect,
        what: Icon,
        label: &str,
    ) -> bool {
        let t = self.hit(ui, d, key, r, Kind::Nav, label);
        let center = (r.center() - d.o) / d.k;
        let close = what == Icon::Close;
        let radius = r.height() * 0.375 / d.k;
        if close {
            let face = d.rect(center.x - 11., center.y - 11., 22., 22.);
            d.elastic(face, t.pose, || d.window_control(Icon::Close, center.x, center.y, t.over()));
        } else {
            d.elastic(r, t.pose, || d.coin(center.x, center.y, radius, t.over()));
            let d = &t.icon(d);
            d.icon(
                what,
                center.x,
                center.y,
                r.height() * 0.435 / d.k * t.pose.scale(),
                if t.over() { BLACK } else { PURE },
                t.pose.angle,
            );
        }
        self.tooltip(&t, label);
        t.clicked()
    }
}

#[test]
fn slider_roundtrips_without_nested_context_locks() {
    let ctx = Context::default();
    let mut frame = ctx.run_ui(RawInput::default(), |ui| {
        let hit = ui.interact(ui.max_rect(), Id::unique("mock-level"), Sense::click_and_drag());
        hit.request_focus();
        assert_eq!(percent_slider(ui, &hit, "Музыка", 5., 0., 100.), 5.);
        assert_eq!(percent_slider(ui, &hit, "Музыка", 120., 0., 100.), 100.);
    });
    frame.textures_delta.clear();
}
