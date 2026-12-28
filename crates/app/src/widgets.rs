use crate::{
    art::{Canvas, Icon},
    audio::Cue,
    physics::{Kind, Pose},
    theme::*,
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
        self.res.clicked()
    }
    pub fn over(&self) -> bool {
        self.res.hovered() || self.res.has_focus()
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
        let id = ui.make_persistent_id(key);
        let view = ui.ctx().viewport_rect();
        let position = (r.center() - view.min) / view.size();
        let zone = r.translate(self.world.offset(id) * d.k);
        let res = ui.interact(zone, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        res.widget_info(|| WidgetInfo::labeled(Role::Button, res.enabled(), label));
        let offset = res.hover_pos().map_or(Vec2::ZERO, |p| (p - r.center()) / r.size() * 2.);
        let pose = self.world.pose(
            id,
            kind,
            position,
            (res.hovered(), res.is_pointer_button_down_on(), offset),
            &self.settings,
        );
        if pose.entered && self.settings.hover {
            self.audio.play(Cue::Hover);
        }
        if pose.pushed {
            self.audio.play(Cue::Down);
        }
        if pose.released {
            self.audio.play(Cue::Up);
        }
        let rect = Rect::from_center_size(r.center() + pose.delta * d.k, r.size() * pose.scale());
        if res.has_focus() && !res.hovered() && !matches!(kind, Kind::Power) {
            d.border(r.expand(d.k * 2.), 12., 2., ORANGE);
        }
        Touch { res, pose, rect }
    }
    pub fn tooltip(&mut self, t: &Touch, label: impl Into<String>) {
        if t.over() {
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
        d.sticker(t.rect, if t.over() { RED } else { d.c.raised }, 2.4 - t.pose.press * 2.);
        let at = Canvas { o: t.rect.center(), ..d.clone() };
        at.title(
            0.,
            0.,
            label,
            15. / d.font.max(1.),
            if t.over() { BLACK } else { d.c.warning },
            Align2::CENTER_CENTER,
        );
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
        let t = self.hit(ui, d, key, r, Kind::Card, label);
        let col = if primary || t.over() { YELLOW } else { d.c.raised };
        let ink = if col == YELLOW {
            BLACK
        } else if col == BLACK {
            WHITE
        } else {
            d.c.text
        };
        d.sticker(t.rect, col, 3. + t.pose.hover * 2. - t.pose.press * 3.);
        let ctr = t.rect.center();
        let size = (r.width() / d.k / (label.chars().count() as f32 * 0.63 + 1.6) / d.font).min(16.);
        let local = Canvas { o: ctr, ..d.clone() };
        local.title(0., t.pose.lag * 0.38, label, size, ink, Align2::CENTER_CENTER);
        t.clicked()
    }
    pub fn switch(&mut self, ui: &Ui, d: &Canvas, row_pos: (f32, f32, f32), label: &str, on: bool) -> bool {
        let (x, y, w) = row_pos;
        let row = d.rect(x, y - 20., w, 40.);
        let t = self.hit(ui, d, ("switch", label), row, Kind::Toggle, label);
        t.res.widget_info(|| WidgetInfo::selected(Role::Switch, t.res.enabled(), on, label));
        let position = self.world.value(t.res.id.with("handle"), f32::from(on));
        d.label(x, y, label, 16., if t.over() { d.c.text } else { alpha(d.c.text, 0.9) }, Align2::LEFT_CENTER);
        let cx = x + w - 25. + t.pose.delta.x;
        let cy = y + t.pose.delta.y * 0.6;
        let rect = d.rect(cx - 24., cy - 12., 48., 24.);
        d.fill(rect, 14., if on { YELLOW } else { d.c.edge });
        if d.c.light {
            d.border(rect, 14., 1.4, BLACK);
        }
        d.dot(cx - 12. + 24. * position, cy, 9.3, if on || d.c.light { BLACK } else { WHITE });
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
        let compact = self.settings.vertical;
        let (left, length) = if compact { (0., 0.78) } else { (0.48, 0.38) };
        let title_y = if compact { y - 22. } else { y };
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
        let color = if d.c.light { BLACK } else { YELLOW };
        d.label(x, title_y, label, 15., d.c.text, Align2::LEFT_CENTER);
        d.fill(d.rect(a, y - 3., w * length, 6.), 3., d.c.edge);
        d.fill(d.rect(a, y - 3., (b - a).max(0.), 6.), 3., color);
        d.dot(b, y, if r.dragged() { 8. } else { 10. }, if r.hovered() || r.has_focus() { ORANGE } else { color });
        d.dot(b, y, 4., if d.c.light { YELLOW } else { BLACK });
        d.title(x + w, y, format!("{:.0}%", v * 100.), 14., d.c.muted, Align2::RIGHT_CENTER);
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
        let center = (t.rect.center() - d.o) / d.k;
        if t.over() {
            d.fill(t.rect, 50., if what == Icon::Close { RED } else { YELLOW });
        }
        d.icon(
            what,
            center.x,
            center.y,
            r.height() * 0.54 / d.k * t.pose.scale(),
            if t.over() { BLACK } else { d.c.text },
            t.pose.angle,
        );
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
