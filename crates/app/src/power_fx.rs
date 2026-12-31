//! Single per-window power-button effect. Inputs are observational: the
//! original controls are still the only owners of activation and audio.
mod air;
mod rig;
#[cfg(feature = "ui-audit")]
#[path = "../../../tools/ui-audit/rotor.rs"]
mod rotor;
mod steel;
pub(crate) use steel::Layers;
mod model;
mod paint;
#[cfg(test)]
mod tests;

use crate::{
    art::Canvas,
    controller::View,
    physics::{Forces, power_contains},
    settings::Settings,
    widgets::Touch,
    window::{Page, Window},
};
use eframe::egui::{Event, PointerButton, Pos2, Rect, Ui, Vec2};
use model::{Kind, MASK, Motion, Simulation, cap};
use zzzvpn_core::{config::Mode, ipc::Phase};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Selection {
    mode: Mode,
    entry: Option<(u64, u64)>,
    exit: Option<(u64, u64)>,
    double: bool,
}
impl Selection {
    fn read(v: &View) -> Self {
        Self {
            mode: v.mode,
            double: v.double,
            entry: v.entry_row().map(|r| (r.id, r.version)).filter(|_| v.double),
            exit: v.selected().map(|r| (r.id, r.version)),
        }
    }
    fn direction(self, old: Self) -> f32 {
        if self.mode != old.mode {
            if self.mode == Mode::Tun { 1. } else { -1. }
        } else if (self.exit, self.entry, self.double) > (old.exit, old.entry, old.double) {
            1.
        } else {
            -1.
        }
    }
}
#[derive(Clone, Copy, Default)]
struct Reaction {
    wave: Option<Kind>,
    side: f32,
}
#[derive(Default)]
struct Signals {
    phase: Phase,
    last: Option<Selection>,
    expected: Option<(Phase, f32)>,
    queued: Reaction,
    recent: bool,
}
impl Signals {
    fn cancel(&mut self) {
        self.queued = Reaction::default();
        self.expected = None;
        self.recent = false;
    }
    fn local(&mut self, phase: Phase) {
        let next = if phase.is_active() { Phase::Disconnecting } else { Phase::Connecting };
        self.expected = Some((next, 1.35));
    }
    fn observe(&mut self, phase: Phase, selection: Option<Selection>, new_error: bool, visible: bool) {
        let previous = std::mem::replace(&mut self.phase, phase);
        let side = selection.and_then(|selected| {
            let old = self.last.replace(selected)?;
            (old != selected && selected.exit.is_some() && (!selected.double || selected.entry.is_some()))
                .then(|| selected.direction(old))
        });
        if !visible {
            self.cancel();
            return;
        }
        if let Some(dx) = side {
            self.queued.side = dx;
            // A route change may arrive just before the reconnect phase.
            if phase == Phase::Connected {
                self.expected = Some((Phase::Connecting, 1.35));
            }
        }
        if phase == previous && !new_error {
            return;
        }
        self.recent = true;
        let acknowledged = self.expected.take().is_some_and(|(next, _)| phase == next);
        self.queued.wave = match phase {
            Phase::Connecting | Phase::Disconnecting if !acknowledged && self.queued.side == 0. => Some(Kind::Press),
            Phase::Connected if previous == Phase::Connecting => Some(Kind::Seal),
            Phase::Failed => Some(Kind::Break),
            _ => None,
        };
    }
    fn consume(&mut self, dt: f32) -> Reaction {
        if let Some((phase, left)) = self.expected {
            self.expected = (left > dt).then_some((phase, left - dt));
        }
        std::mem::take(&mut self.queued)
    }
}

#[derive(Default)]
struct Frame {
    id: Option<u64>,
    dt: f32,
    forces: Forces,
    drawn: bool,
}
#[derive(Default)]
pub(crate) struct PowerFx {
    format: Option<egui_wgpu::wgpu::TextureFormat>,
    rig: rig::Rig,
    air: air::Air,
    pub units: f32,
    #[cfg(feature = "ui-audit")]
    probe: rotor::Probe,
    sim: Simulation,
    frame: Frame,
    signals: Signals,
    command: bool,
    held: Option<Vec2>,
    placement: Option<(f32, f32)>,
    asleep: bool,
}
#[derive(Clone, Copy, Default)]
struct Pointer {
    near: Option<Vec2>,
    capture: bool,
    pos: Option<Vec2>,
    press: Option<Vec2>,
    button: bool,
    mouse_click: bool,
    focus: bool,
    enabled: bool,
}
// An incomplete route still has a live action: the same disc opens the
// server picker. Only unavailable or covered controls lose their response.
fn actionable(v: &View) -> bool {
    !v.stopped && !v.applying && v.status.phase != Phase::Disconnecting
}

fn local(pos: Pos2, o: Pos2, k: f32) -> Vec2 {
    (pos - o) / k
}
fn sample(ui: &Ui, d: &Canvas, hit: &Touch, available: bool) -> Pointer {
    let primary = PointerButton::Primary;
    let enabled = available && hit.res.enabled() && ui.is_enabled();
    if !enabled {
        return Pointer::default();
    }
    let clicked = hit.clicked() && hit.res.clicked_by(primary);
    let focus = hit.res.has_focus() && !hit.res.hovered();
    let captured = hit.pose.held || hit.res.is_pointer_button_down_on();
    let accepted = hit.pose.pushed || captured || clicked;
    let area = ui.clip_rect().intersect(d.p.clip_rect());
    ui.input(|input| {
        let pointer = &input.pointer;
        let valid = |p: Pos2| area.contains(p) && power_contains(hit.res.rect, p);
        // The larger optical field cannot claim the pointer or a click.
        // Windows delivers hover before keyboard focus. Let real pointer
        // motion drive the light there, without creating a press or capture.
        let near = pointer
            .hover_pos()
            .filter(|&p| (area.contains(p) || captured) && (!pointer.any_down() || captured && input.focused))
            .map(|p| local(p, d.o, d.k))
            .filter(|p| p.length_sq() < (rig::R * 1.28).powi(2));
        if !input.focused {
            return Pointer { enabled, near, ..Default::default() };
        }
        let pos = pointer
            .latest_pos()
            .filter(|&p| valid(p) && (!pointer.any_down() || captured))
            .map(|p| local(p, d.o, d.k))
            .filter(|p| p.length_sq() <= 121. * 121.);
        let down = input.events.iter().find_map(|e| match *e {
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } => Some(pos),
            _ => None,
        });
        let press = down
            .or_else(|| hit.pose.pushed.then(|| pointer.press_origin()).flatten())
            .filter(|&p| accepted && valid(p))
            .map(|p| local(p, d.o, d.k));
        Pointer {
            near,
            capture: captured && pointer.press_origin().is_some_and(valid),
            pos,
            press,
            button: pointer.primary_down(),
            mouse_click: clicked,
            focus,
            enabled,
        }
    })
}

impl PowerFx {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self { format: cc.wgpu_render_state.as_ref().map(|state| state.target_format), units: 1., ..Default::default() }
    }
    pub(crate) fn timer_ticks(&self) -> [f32; 4] {
        self.rig.timer_ticks()
    }
    pub(crate) fn rim_ticks(&self) -> [f32; 4] {
        self.rig.rim_ticks()
    }
    pub fn was_drawn(&self) -> bool {
        self.frame.drawn && !self.asleep
    }
    pub fn keyboard_impulse(&self) -> bool {
        self.rig.keyboard
    }
    pub fn observe(&mut self, v: &View, new_error: bool, visible: bool) {
        if new_error || self.signals.phase != v.status.phase {
            // Discard the previous light front, not the motion of the
            // particles carrying it.
            self.sim.water.waves.clear();
            self.held = None;
            self.signals.queued = Reaction::default();
        }
        let active = visible && !self.asleep;
        self.rig.automatic = v.auto_pending;
        if !active {
            self.signals.last = None;
        }
        let route = (active && (v.revision != 0 || !v.rows.is_empty())).then(|| Selection::read(v));
        self.signals.observe(v.status.phase, route, new_error, active);
    }
    pub fn command(&mut self) {
        if !self.frame.drawn {
            self.command = true;
        }
    }
    pub fn show_transition(&self) -> bool {
        self.signals.recent
    }
    pub fn hide(&mut self) {
        if !self.asleep {
            self.sim.suspend();
            self.rig.sleep();
            self.air.pause();
            self.placement = None;
        }
        self.signals.cancel();
        self.held = None;
        self.command = false;
        self.asleep = true;
    }
    pub fn begin(&mut self, id: u64, dt: f32, force: Forces, visible: bool) {
        if self.frame.id == Some(id) {
            return;
        }
        if !visible || self.frame.id.is_some() && !self.frame.drawn || !(0.0..=0.20).contains(&dt) {
            self.hide();
        }
        self.frame = Frame { id: Some(id), dt: if self.asleep { 0. } else { dt }, forces: force, drawn: false };
    }
    pub fn paint(&self, d: &Canvas, phase: Phase) {
        self.sim.paint(&d.fade(0.52), phase);
    }
    fn react(&mut self, input: Pointer, phase: Phase, force: Vec2, s: &Settings) {
        let dt = self.frame.dt;
        self.sim.settings(s);
        let event = self.signals.consume(dt);
        let activated = std::mem::take(&mut self.command);
        self.rig.frame(phase, event, input, activated, dt, s);
        self.air.advance(&self.rig, input, force, dt.clamp(0., 0.1) * s.speed);
        if !s.motion() {
            self.held = None;
            self.signals.cancel();
        }
        if input.enabled && s.motion() {
            if let Some(pos) = input.press {
                let origin = cap(pos, MASK - 0.8);
                self.held = Some(origin);
                self.sim.pulse(Kind::Press, origin, s);
            }
            if activated {
                if !input.mouse_click && input.press.is_none() {
                    self.sim.pulse(Kind::Press, Vec2::ZERO, s);
                }
                self.signals.local(self.signals.phase);
            }
        }
        if !input.enabled || !input.button || input.pos.is_none() {
            self.held = None;
        }
        if event.side != 0. {
            self.sim.nudge(event.side, s);
        }
        if let Some(kind) = event.wave {
            let origin = if kind == Kind::Break { Vec2::angled(-0.25) * 75. } else { Vec2::ZERO };
            if (kind != Kind::Seal || self.rig.seal)
                && (kind != Kind::Press || (!activated && input.press.is_none() && !self.rig.retry))
            {
                self.sim.pulse(kind, origin, s);
            }
        }
        let env = Motion { pointer: input.pos, held: self.held, focus: input.focus, force };
        self.sim.advance(dt, env, phase, s);
    }

    fn prepare(&mut self, dpi: f32, k: f32, view: Rect, origin: Pos2) -> Option<Vec2> {
        if self.frame.drawn {
            return None;
        }
        self.frame.drawn = true;
        let reset = self.asleep
            || self.placement.is_some_and(|(scale, zoom)| (scale - dpi).abs() > 0.002 || (zoom / k - 1.).abs() > 0.22);
        self.asleep = false;
        self.placement = Some((dpi, k));
        if reset {
            self.sim.reset_pointer();
            self.held = None;
            return Some(Vec2::ZERO);
        }
        let position = (origin - view.min) / view.size().max(Vec2::splat(1.));
        Some(self.frame.forces.at(position) / k.max(0.65))
    }
}
impl Window {
    pub(crate) fn power_available(&self, ui: &Ui, v: &View) -> bool {
        !self.scene.mode_picker.open()
            && self.popup.is_none()
            && self.sort_open.is_none()
            && (self.target == Page::Home || crate::layout::landscape(ui.ctx().viewport_rect().size()))
            && actionable(v)
    }
    pub(crate) fn update_power(&mut self, ui: &Ui, d: &Canvas, hit: &Touch, v: &View, phase: Phase, available: bool) {
        if d.k <= 0. || !d.p.clip_rect().intersects(d.rect(-82., -82., 164., 164.)) {
            self.power_fx.hide();
            return;
        }
        let ctx = ui.ctx();
        let Some(force) = self.power_fx.prepare(ctx.pixels_per_point(), d.k, ctx.viewport_rect(), d.o) else {
            return;
        };
        let input = sample(ui, d, hit, available);
        self.power_fx.rig.reported = Some(v.status.phase);
        self.power_fx.rig.double = v.double && v.entry_row().is_some() && !v.staging;
        #[cfg(feature = "ui-audit")]
        {
            self.power_fx.rig.still = self.qa.still_dial;
            self.power_fx.record_geometry(d, hit);
        }
        self.power_fx.react(input, phase, force, &self.settings);
        let rig = &self.power_fx.rig;
        if rig.easing < 1.
            || rig.following_pointer()
            || rig.segments.iter().any(crate::physics::Spring::moving)
            || rig.stem.moving()
            || rig.shoe.moving()
            || rig.shock() > 0.
            || rig.escaping() > 0.
        {
            self.world.active = true;
        }
        if self.settings.motion() && !self.settings.eco {
            let delay = if rig.enabled && input.near.is_some() { 16 } else { 32 };
            ctx.request_repaint_after(std::time::Duration::from_millis(delay));
        }
    }
}
