//! Пружины в логических координатах окна. События меняют цель, не сбрасывая скорость.
use crate::settings::Settings;
use eframe::egui::{Context, Event, Id, PointerButton, Pos2, Rect, Vec2, vec2};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::HashMap;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    UI::WindowsAndMessaging::{
        GetCursorPos, GetWindowRect, IsZoomed, SWP_NOACTIVATE, SWP_NOCOPYBITS, SWP_NOREDRAW, SWP_NOSENDCHANGING,
        SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    },
};

#[derive(Default, Debug, Clone, Copy)]
pub struct Spring {
    pub x: f32,
    v: f32,
}
impl Spring {
    pub fn at(x: f32) -> Self {
        Self { x, v: 0. }
    }
    pub fn kick(&mut self, v: f32) {
        self.v += v;
    }
    pub fn step(&mut self, goal: f32, dt: f32, mass: f32, k: f32, damping: f32) -> f32 {
        if self.x == goal && self.v == 0. {
            return goal;
        }
        if dt < 0. || dt > 0.3 {
            *self = Self::at(goal);
            return goal;
        }
        let count = (dt * 240.).ceil().max(1.) as usize;
        let h = dt / count as f32;
        for _ in 0..count {
            self.v += ((goal - self.x) * k - self.v * damping) * h / mass;
            self.x += self.v * h;
        }
        if (goal - self.x).abs() < 0.0007 && self.v.abs() < 0.015 {
            *self = Self::at(goal);
        }
        self.x
    }
    /// Closed form for a damped, under-critical spring. This keeps both the
    /// displacement and its derivative when a target changes mid-flight.
    pub(crate) fn follow(&mut self, goal: f32, dt: f32, omega: f32, damping: f32) -> f32 {
        if dt < 0. || dt > 0.30 {
            *self = Self::at(goal);
        } else if (self.x != goal || self.v != 0.) && dt > 0. {
            let z = damping.clamp(0.35, 0.999);
            let d = omega * z;
            let w = omega * (1. - z * z).sqrt();
            let (sin, cos) = (w * dt).sin_cos();
            let e = (-d * dt).exp();
            let y = self.x - goal;
            self.x = goal + e * (y * cos + (self.v + d * y) * sin / w);
            self.v = e * (self.v * cos - (d * self.v + omega * omega * y) * sin / w);
            if (self.x - goal).abs() < 0.0007 && self.v.abs() < 0.015 {
                *self = Self::at(goal);
            }
        }
        self.x
    }
    pub(crate) fn velocity(self) -> f32 {
        self.v
    }
    pub fn moving(&self) -> bool {
        self.v != 0.
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Forces {
    pub near: Vec2,
    pub far: Vec2,
}
impl Forces {
    pub fn at(self, position: Vec2) -> Vec2 {
        self.near + (self.far - self.near) * position.clamp(Vec2::ZERO, Vec2::splat(1.))
    }
}
#[derive(Clone, Copy)]
struct Bounds {
    min: Vec2,
    max: Vec2,
    dpi: f32,
}
#[derive(Default)]
struct Motion {
    last: Option<Bounds>,
    origin: Option<Bounds>,
    still: f32,
    velocities: Forces,
    pulse: Forces,
}
impl Motion {
    fn sample(&mut self, now: Bounds, dt: f32) -> Forces {
        let size = now.max - now.min;
        if size.x <= 0. || size.y <= 0. || now.min.x < -30000. || now.min.y < -30000. || now.dpi <= 0. {
            *self = Self::default();
            return Forces::default();
        }
        let Some(last) = self.last.replace(now) else { return Forces::default() };
        if (last.dpi - now.dpi).abs() > 0.01 {
            *self = Self { last: Some(now), ..Self::default() };
            return Forces::default();
        }
        let dt = dt.clamp(1. / 300., 0.05);
        let a = (now.min - last.min) / now.dpi;
        let b = (now.max - last.max) / now.dpi;
        let changed = (b - a).length_sq() > 0.001;
        if changed {
            self.still = 0.;
            self.origin.get_or_insert(last);
        } else {
            self.still += dt;
            if self.still > 0.085 {
                self.origin = None;
            }
        }
        let base = self.origin.unwrap_or(now);
        // Translation is common to both edges. Count it once, never as stretch.
        let span = (base.max - base.min).max(Vec2::splat(1.));
        let scale = (size - span) / span;
        let common = |x: f32, y: f32| if x * y > 0. { x.abs().min(y.abs()).copysign(x) } else { 0. };
        let common_vec = |a: Vec2, b: Vec2| vec2(common(a.x, b.x), common(a.y, b.y));
        let displacement = common_vec(a, b);
        let skipped = displacement.length() > 540. && !changed;
        let start = now.min - base.min;
        let end = now.max - base.max;
        let translation = common_vec(start, end);
        let edge = |delta: Vec2, offset: Vec2, speed: &mut Vec2, pulse: &mut Vec2| {
            let prev = *speed;
            let filtered = if skipped { Vec2::ZERO } else { limit(delta / dt, 3700.) };
            *speed += (filtered - *speed) * (1. - (-dt * 32.).exp());
            let accel = (*speed - prev) / dt;
            let e = (offset - translation) / span;
            let ext = vec2(e.x.signum() * scale.x.abs().min(e.x.abs()), e.y.signum() * scale.y.abs().min(e.y.abs()));
            let travel = limit(-ext * 26., 14.);
            // A snap can complete in one frame. Preserve its impulse after the jump.
            if changed && (delta - displacement).length() > 38. {
                *pulse = limit(*pulse - (delta - displacement) * 0.041, 16.);
            }
            *pulse *= (-dt * 12.).exp();
            limit(-accel * 0.00034 - *speed * 0.0038 + travel + *pulse, 24.)
        };
        Forces {
            near: edge(a, start, &mut self.velocities.near, &mut self.pulse.near),
            far: edge(b, end, &mut self.velocities.far, &mut self.pulse.far),
        }
    }
    fn active(&self) -> bool {
        self.origin.is_some()
            || self.velocities.near.length_sq() + self.velocities.far.length_sq() > 0.5
            || self.pulse.near.length_sq() + self.pulse.far.length_sq() > 0.0001
    }
}
struct Gesture {
    cursor: POINT,
    dpi: Option<f32>,
    rect: RECT,
    edge: Option<eframe::egui::ResizeDirection>,
}
#[derive(Default)]
pub struct Native {
    pub min_size: Option<Vec2>,
    #[cfg(any(feature = "installer", feature = "uninstaller"))]
    pub min_aspect: Option<f32>,
    drag: Option<Gesture>,
    motion: Motion,
}
impl Native {
    pub fn begin(&mut self, frame: &eframe::Frame) {
        self.grab(frame, None);
    }
    pub fn grab(&mut self, frame: &eframe::Frame, edge: Option<eframe::egui::ResizeDirection>) {
        let Some(hwnd) = handle(frame) else { return };
        let mut cursor = POINT::default();
        let mut rect = RECT::default();
        unsafe {
            if IsZoomed(hwnd) == 0 && GetWindowRect(hwnd, &mut rect) != 0 && GetCursorPos(&mut cursor) != 0 {
                self.drag = Some(Gesture { cursor, rect, edge, dpi: None });
            }
        }
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn suspend(&mut self) {
        *self = Self::default();
    }
    /// Both gestures stay in the normal winit pump. The physical Win32 rectangle,
    /// not the requested position, drives every sample (including maximize/Snap).
    pub fn sample(&mut self, ctx: &Context, frame: &eframe::Frame, dt: f32) -> Forces {
        let Some(hwnd) = handle(frame) else { return Forces::default() };
        if !ctx.input(|i| i.pointer.primary_down() && i.focused) {
            self.drag = None;
        }
        let dpi = ctx.pixels_per_point();
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
            self.suspend();
            return Forces::default();
        }
        if let Some(g) = &mut self.drag {
            use eframe::egui::ResizeDirection::*;
            let mut cursor = POINT::default();
            if unsafe { GetCursorPos(&mut cursor) } != 0 {
                if g.dpi.replace(dpi).is_some_and(|last| (last - dpi).abs() > 0.01) {
                    g.rect = rect;
                    g.cursor = cursor;
                }
                let dx = cursor.x - g.cursor.x;
                let dy = cursor.y - g.cursor.y;
                let mut r = g.rect;
                let small = self.min_size.unwrap_or_else(crate::layout::minimum);
                let (minw, minh) = ((small.x * dpi).ceil() as i32, (small.y * dpi).ceil() as i32);
                if let Some(edge) = g.edge {
                    if matches!(edge, West | NorthWest | SouthWest) {
                        r.left = (r.left + dx).min(r.right - minw);
                    }
                    if matches!(edge, East | NorthEast | SouthEast) {
                        r.right = (r.right + dx).max(r.left + minw);
                    }
                    if matches!(edge, North | NorthWest | NorthEast) {
                        r.top = (r.top + dy).min(r.bottom - minh);
                    }
                    if matches!(edge, South | SouthWest | SouthEast) {
                        r.bottom = (r.bottom + dy).max(r.top + minh);
                        #[cfg(any(feature = "installer", feature = "uninstaller"))]
                        if let Some(aspect) = self.min_aspect {
                            let limit = ((r.right - r.left) as f32 / aspect).floor() as i32;
                            r.bottom = r.bottom.min(r.top + limit.max(minh));
                        }
                    }
                } else {
                    r.left += dx;
                    r.top += dy;
                }
                if changed_bounds(&rect, &r, g.edge.is_some())
                    && unsafe {
                        SetWindowPos(
                            hwnd,
                            std::ptr::null_mut(),
                            r.left,
                            r.top,
                            r.right - r.left,
                            r.bottom - r.top,
                            // The composited surface supplies the complete next frame. A pure
                            // translation must not also copy and synchronously repaint the old one.
                            SWP_NOZORDER
                                | SWP_NOACTIVATE
                                | if g.edge.is_none() {
                                    SWP_NOSIZE | SWP_NOCOPYBITS | SWP_NOREDRAW | SWP_NOSENDCHANGING
                                } else {
                                    0
                                },
                        ) != 0
                    }
                {
                    unsafe {
                        GetWindowRect(hwnd, &mut rect);
                    }
                }
            }
            ctx.request_repaint();
        }
        let f = self.motion.sample(
            Bounds {
                min: vec2(rect.left as f32, rect.top as f32),
                max: vec2(rect.right as f32, rect.bottom as f32),
                dpi,
            },
            dt,
        );
        if self.motion.active() {
            ctx.request_repaint();
        }
        f
    }
}

fn changed_bounds(real: &RECT, requested: &RECT, resize: bool) -> bool {
    (real.left, real.top) != (requested.left, requested.top)
        || (resize && (real.right, real.bottom) != (requested.right, requested.bottom))
}
#[test]
fn no_window_write_when_position_is_unchanged() {
    let a = RECT { left: 10, top: 15, right: 1100, bottom: 750 };
    let mut b = a;
    assert!(!changed_bounds(&a, &b, false) && !changed_bounds(&a, &b, true));
    b.bottom += 1;
    assert!(!changed_bounds(&a, &b, false) && changed_bounds(&a, &b, true));
    b.left += 1;
    assert!(changed_bounds(&a, &b, false) && changed_bounds(&a, &b, true));
}

pub(crate) fn limit(v: Vec2, m: f32) -> Vec2 {
    v * (m / v.length().max(m))
}
pub(crate) fn handle(frame: &eframe::Frame) -> Option<HWND> {
    match frame.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}
#[derive(Clone, Copy)]
pub enum Kind {
    Nav,
    Power,
    Core,
    Card,
    Toggle,
    Sticker,
    Text,
}
impl Kind {
    fn spec(self) -> (f32, f32, f32, f32) {
        match self {
            Self::Nav => (0.75, 510., 26., 0.85),
            Self::Power => (2.2, 410., 39., 1.05),
            Self::Core => (1.25, 340., 22., 1.36),
            Self::Card => (1.25, 440., 32., 0.91),
            Self::Toggle => (0.65, 660., 23., 0.77),
            Self::Sticker => (0.95, 255., 15., 1.65),
            Self::Text => (0.85, 480., 29., 0.61),
        }
    }
}
/// One capture for the primary pointer. Watch *all* input samples, including
/// a trip outside and back between two frames. Ownership still comes from egui.
#[derive(Default)]
struct Grip {
    owner: Option<Id>,
    origin: Pos2,
    point: Pos2,
    velocity: Vec2,
    held: bool,
    drag: bool,
    released: bool,
    cancelled: bool,
}
/// Match the original circular click target, including its 2% rim allowance.
/// The larger optical field never owns input. Test the original press, not
/// the moving edge, so a captured drag can travel into a corner and back.
pub(crate) fn power_contains(rect: Rect, point: Pos2) -> bool {
    rect.contains(point) && point.distance_sq(rect.center()) <= (rect.width() * 0.51).powi(2)
}

impl Grip {
    fn sample(&mut self, events: &[Event], focused: bool, down: bool, dt: f32) {
        self.released = false;
        if !focused {
            *self = Self { cancelled: true, ..Default::default() };
            return;
        }
        if self.cancelled
            && !down
            && !events
                .iter()
                .any(|e| matches!(e, Event::PointerButton { button: PointerButton::Primary, pressed: false, .. }))
        {
            self.cancelled = false;
        }
        let mut last = self.point;
        for event in events {
            match *event {
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } => {
                    *self = Self { origin: pos, point: pos, held: true, ..Default::default() };
                    last = pos;
                }
                Event::PointerMoved(pos) if self.held => self.track(pos),
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. } if self.held => {
                    self.track(pos);
                    self.held = false;
                    self.released = true;
                }
                Event::WindowFocused(false) => *self = Self { cancelled: true, ..Default::default() },
                _ => {}
            }
        }
        if self.held && !down {
            *self = Self { cancelled: true, ..Default::default() };
        }
        if self.held || self.released {
            let h = dt.clamp(1. / 360., 0.075);
            self.velocity += (limit((self.point - last) / h, 2500.) - self.velocity) * (1. - (-h * 33.).exp());
        } else {
            self.owner = None;
        }
    }
    fn track(&mut self, p: Pos2) {
        self.point = p;
        self.drag |= self.point.distance_sq(self.origin) >= 5.0 * 5.0;
    }
}
#[derive(Default)]
struct PairSpring([Spring; 2]);
impl PairSpring {
    fn impulse(&mut self, v: Vec2) {
        self.0[0].kick(v.x);
        self.0[1].kick(v.y);
    }
    fn step(&mut self, goal: Vec2, dt: f32, hz: f32, damping: f32) -> Vec2 {
        vec2(self.0[0].follow(goal.x, dt, hz, damping), self.0[1].follow(goal.y, dt, hz, damping))
    }
    fn active(&self) -> bool {
        self.0.iter().any(Spring::moving)
    }
}
#[derive(Default)]
struct Skin {
    anchor: Vec2,
    pull: PairSpring,
    insert: PairSpring,
    glint: PairSpring,
    dragging: bool,
}
#[derive(Default)]
struct Echo {
    origin: Pos2,
    spring: PairSpring,
    offset: Vec2,
}
#[derive(Clone, Copy)]
pub(crate) struct Contact {
    pub rect: Rect,
    pub scale: f32,
    pub over: Option<Pos2>,
    pub owns_press: bool,
    pub clicked: bool,
}
#[derive(Default)]
struct Body {
    hover: Spring,
    press: Spring,
    x: Spring,
    y: Spring,
    tilt: Spring,
    inner: Spring,
    was_hover: bool,
    was_down: bool,
    seen: u64,
    skin: Skin,
}
/// The painted face may cover only part of a clickable row, or span
/// multiple targets. Keep the reflection in the same points as the painter.
#[derive(Default, Clone, Copy, Debug)]
pub(crate) struct Glint {
    pub pos: Pos2,
    pub strength: f32,
}
#[derive(Default, Clone, Copy)]
pub struct Pose {
    pub delta: Vec2,
    pub angle: f32,
    pub hover: f32,
    pub press: f32,
    pub lag: f32,
    pub entered: bool,
    pub pushed: bool,
    pub released: bool,
    pub(crate) anchor: Vec2,
    pub(crate) edge: Vec2,
    pub(crate) pull: Vec2,
    pub(crate) icon: Vec2,
    pub(crate) glint: Glint,
    pub(crate) cancelled: bool,
    pub(crate) held: bool,
    pub(crate) tap: bool,
}
impl Pose {
    /// Rigidity varies across the plate. Even a diagonal pull at the right
    /// edge leaves the left side in place. Content is only translated.
    pub(crate) fn weight(self, local: Vec2) -> f32 {
        let n = self.anchor;
        let axis = vec2(n.x.powi(3), n.y.powi(3));
        let span = (axis.x.abs() + axis.y.abs()).max(0.16);
        0.5 + 0.5 * (local.dot(axis) / span).clamp(-1., 1.)
    }
    pub(crate) fn content(self) -> Vec2 {
        self.delta + self.edge * 0.31
    }
    pub fn scale(self) -> f32 {
        1. + self.hover * 0.025 - self.press * 0.075
    }
}
#[derive(Default)]
pub struct World {
    bodies: HashMap<Id, Body>,
    sliders: HashMap<Id, Spring>,
    force: Forces,
    tick: u64,
    pub dt: f32,
    pub active: bool,
    grip: Grip,
    echo: Echo,
}
impl World {
    pub fn begin(&mut self, dt: f32, force: Forces, s: &Settings) {
        self.dt = if s.motion() { dt.min(0.044) * s.speed } else { -1. };
        self.force = if s.motion() { force } else { Forces::default() };
        self.tick += 1;
        self.active = false;
        if self.tick.is_multiple_of(150) {
            self.bodies.retain(|_, b| b.seen + 150 >= self.tick);
        }
    }
    pub(crate) fn suspend(&mut self) {
        self.grip = Grip { cancelled: true, ..Default::default() };
        self.echo = Echo::default();
        self.bodies.clear();
        self.sliders.clear();
    }
    pub(crate) fn pointer(&mut self, ctx: &Context, dt: f32) {
        ctx.input(|i| self.grip.sample(&i.events, i.focused, i.pointer.primary_down(), dt));
        self.echo.offset = self.echo.spring.step(Vec2::ZERO, self.dt, 30., 0.63);
        self.active |= self.echo.spring.active();
    }
    /// The frame next to the release takes a small, short-lived impulse.
    pub(crate) fn recoil(&self, r: Rect) -> Vec2 {
        let distance = r.distance_to_pos(self.echo.origin);
        self.echo.offset * (1. - distance / 105.).clamp(0., 1.).powi(2)
    }
    pub fn value(&mut self, id: Id, goal: f32) -> f32 {
        let sp = self.sliders.entry(id).or_insert(Spring::at(goal));
        let v = sp.step(goal, self.dt, 0.65, 545., 25.);
        self.active |= sp.moving();
        v
    }
    pub fn pose(&mut self, id: Id, kind: Kind, position: Vec2, input: (bool, bool, Vec2), s: &Settings) -> Pose {
        let (over, down, pointer) = input;
        let b = self.bodies.entry(id).or_default();
        b.seen = self.tick;
        let (mass, k, c, strength) = kind.spec();
        let m = mass * s.inertia;
        let push = if s.motion() { s.bounce } else { 0. };
        let (entered, pushed, released) = (over && !b.was_hover, down && !b.was_down, !down && b.was_down);
        b.was_hover = over;
        b.was_down = down;
        let hover = b.hover.step(f32::from(over), self.dt, m, k, c);
        let press = b.press.step(f32::from(down), self.dt, m * 0.7, k * 1.35, c);
        let tilt = if over { pointer.clamp(Vec2::splat(-1.), Vec2::splat(1.)) * push } else { Vec2::ZERO };
        let d = self.force.at(position) * strength * s.swing * s.bounce.sqrt();
        let x = b.x.step(d.x + tilt.x * 2.7, self.dt, m, k, c);
        let y = b.y.step(d.y + tilt.y * 2., self.dt, m, k, c);
        let angle = b.tilt.step((d.x * 0.006 + tilt.x * 0.049).clamp(-0.15, 0.15), self.dt, m * 1.3, k, c);
        let lag = b.inner.step((press * 4. - hover * 2.) * push, self.dt, m * 1.45, k, c);
        self.active |= [b.hover, b.press, b.x, b.y, b.tilt, b.inner].iter().any(Spring::moving);
        Pose {
            delta: limit(vec2(x, y + (3.8 * press - 2.6 * hover) * push), 15. * strength),
            angle: angle.clamp(-0.15, 0.15),
            hover: hover * push,
            press: press * push,
            lag,
            entered,
            pushed,
            released,
            ..Default::default()
        }
    }
    // Covered and temporarily unavailable discs cannot capture a drag
    // or send a recoil to the rest of the window.
    pub(crate) fn passive_power(&mut self, id: Id) -> Pose {
        self.bodies.remove(&id);
        Pose {
            cancelled: self.grip.cancelled || self.grip.drag && (self.grip.held || self.grip.released),
            ..Default::default()
        }
    }
    pub(crate) fn control(&mut self, id: Id, kind: Kind, view: Rect, hit: Contact, s: &Settings) -> Pose {
        let r = hit.rect;
        let k = hit.scale.max(0.1);
        let unit =
            |p: Pos2| ((p - r.center()) * 2. / r.size().max(Vec2::splat(1.))).clamp(-Vec2::splat(1.), Vec2::splat(1.));
        let g = &mut self.grip;
        if hit.owns_press && g.owner.is_none() && (g.held || g.released) {
            g.owner = Some(id);
        }
        let grabbed = g.owner == Some(id);
        let missed = matches!(kind, Kind::Power) && grabbed && !power_contains(r, g.origin);
        let down = grabbed && g.held && !missed;
        let dropped = grabbed && g.released;
        let dragging = grabbed && g.drag && !missed;
        let cancelled = g.cancelled || missed || dragging || (g.owner.is_some() && !grabbed);
        let anchor = unit(g.origin);
        let travel = (g.point - g.origin) / k;
        let speed = g.velocity / k;
        let pos = (r.center() - view.min) / view.size().max(Vec2::splat(1.));
        // Hidden controls come back at rest, never halfway through a stale
        // press. Leave the installer's independent pose path unchanged.
        if let Some(b) = self.bodies.get_mut(&id)
            && b.seen + 1 < self.tick
        {
            *b = Body::default();
        }
        // egui removes hover after the pointer has crossed its drag threshold.
        // Our surface retains contact until release, independently of activation.
        let tapped = hit.clicked && !cancelled && !down && !self.bodies.get(&id).is_some_and(|b| b.was_down);
        if tapped && s.motion() {
            self.bodies.entry(id).or_default().press.kick(22.);
        }
        let mut pose = self.pose(id, kind, pos, (hit.over.is_some() || down, down, Vec2::ZERO), s);
        pose.cancelled = cancelled;
        pose.held = down;
        pose.tap = tapped;
        let body = self.bodies.get_mut(&id).unwrap();
        let b = &mut body.skin;
        // The conventional all-over lift is replaced by local pressure.
        pose.delta.y -= 3.8 * pose.press - 2.6 * pose.hover;
        if !s.motion() || self.grip.cancelled {
            *b = Skin::default();
            pose.press = 0.;
            pose.hover = 0.;
            // A static highlight does not move the material or start a spring.
            if !cancelled && let Some(pos) = hit.over {
                pose.glint = Glint { pos, strength: 1. };
            }
            return pose;
        }
        let heavy = matches!(kind, Kind::Power);
        let softness = match kind {
            Kind::Power => 0.96,
            Kind::Nav | Kind::Toggle => 0.90,
            _ => 1.,
        };
        let reach = (r.size().min_elem() / (k * 6.)).clamp(2.1, 8.65) * softness;
        let compliance = s.bounce.clamp(0., 1.18);
        let freq = (if heavy { 32. } else { 48. }) / s.inertia.sqrt();
        let pointer = hit.over.map(unit);
        if tapped && !dropped {
            b.anchor = Vec2::ZERO;
        } else if pose.pushed || dropped && !pose.released {
            b.anchor = anchor;
        } else if !down
            && !dropped
            && !b.dragging
            && let Some(local) = pointer
        {
            b.anchor = local;
        }
        if dropped && dragging {
            // A fast flick has a carry. A stationary or slowly returning hand
            // contributes almost no energy even after a long hold.
            b.pull.impulse(limit(speed * 0.22, reach * 23.) * compliance);
            self.echo.origin = r.center();
            self.echo.spring = PairSpring::default();
            self.echo.spring.impulse(limit(speed * 0.055 + limit(travel, 28.) * 0.72, 50.) * compliance);
            self.active = true;
        }
        let amount = (travel.length() - 3.).max(0.);
        let pull = if down && dragging {
            travel.normalized() * (reach * (amount / (2.65 * reach + 6.)).tanh() * compliance)
        } else {
            Vec2::ZERO
        };
        let target = b.pull.step(pull, self.dt, if down { freq } else { freq * 0.64 }, if down { 0.88 } else { 0.575 });
        b.dragging = dragging || b.dragging && b.pull.active();
        let local = if b.dragging || down { b.anchor } else { pointer.unwrap_or(b.anchor) };
        // Enter at the pointer, not at the middle of a long row. Once inside
        // the same spring follows the mouse and settles after a release.
        let g = b.glint.step(local, if pose.entered && !b.dragging { -1. } else { self.dt }, 39., 0.89);
        pose.anchor = if b.dragging || down { b.anchor } else { g };
        pose.glint = Glint {
            pos: r.center() + g * r.size() * 0.5,
            strength: body.hover.x.clamp(0., 1.) * if cancelled { 0.24 } else { 1. },
        };
        let depth = (reach / 7.).min(1.);
        let lift = vec2(0.56 * g.x, -1.32 + g.y * 0.38) * pose.hover;
        let indent = vec2(-0.88 * b.anchor.x, 2.65 - b.anchor.y * 0.92) * pose.press;
        let pressure = (lift + indent) * depth * if b.dragging { 0.20 } else { 1. };
        // The rotor has its own pressure and tilt rig. Only its stretch
        // accompanies the machined surface; generic buttons use both.
        pose.pull = limit(target, reach * 1.15);
        pose.edge = limit(target + pressure, reach * 1.15);
        pose.icon = b.insert.step(pose.edge * 0.55 + vec2(0., pose.press * depth), self.dt, freq * 0.58, 0.73);
        self.active |= b.pull.active() || b.insert.active() || b.glint.active();
        pose
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_and_frame_independent() {
        let mut results = vec![];
        for hz in [30, 60, 120, 144, 240] {
            let mut spring = Spring::default();
            for _ in 0..(hz / 6) {
                spring.step(1., 1. / hz as f32, 1., 400., 25.);
            }
            results.push(spring.x);
            for _ in 0..hz {
                spring.step(0., 1. / hz as f32, 1., 400., 25.);
            }
            assert!(!spring.moving());
            assert_eq!(spring.x, 0.);
        }
        assert!(results.iter().all(|n| (n - results[0]).abs() < 0.02));
    }
    #[test]
    fn reversal_keeps_momentum() {
        let mut s = Spring::default();
        s.step(1., 0.05, 1., 355., 21.);
        let x = s.x;
        assert!(s.step(0., 0.003, 1., 355., 21.) > x);
    }
    use eframe::egui::{Modifiers, pos2};

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }
    fn simulate(w: &mut World, dt: f32, events: &[Event], down: bool, width: f32, settings: &Settings) -> Pose {
        w.begin(dt, Forces::default(), settings);
        w.grip.sample(events, true, down, dt);
        let hit = Contact {
            rect: Rect::from_min_size(Pos2::ZERO, vec2(width, width.min(66.))),
            scale: 1.,
            over: None,
            owns_press: events.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. })),
            clicked: events.iter().any(|e| matches!(e, Event::PointerButton { pressed: false, .. })),
        };
        w.control(Id::unique("surface"), Kind::Card, hit.rect, hit, settings)
    }
    #[test]
    fn glint_starts_at_the_pointer_tracks_it_and_fades_without_a_click() {
        let settings = Settings::default();
        for hz in [30, 60, 144] {
            let mut world = World::default();
            let rect = Rect::from_min_size(pos2(675., 192.), vec2(170., 36.));
            let dt = 1. / hz as f32;
            let mut frame = |over| {
                world.begin(dt, Forces::default(), &settings);
                let hit = Contact { rect, over, scale: 0.925, owns_press: false, clicked: false };
                world.control(Id::unique("option"), Kind::Toggle, rect, hit, &settings)
            };
            let first = pos2(710., 201.);
            let last = pos2(796., 220.);
            let enter = frame(Some(first));
            assert!(enter.entered && enter.glint.pos.distance(first) < 0.01);
            let mut moved = frame(Some(last));
            assert!(moved.glint.pos.x > first.x && moved.glint.pos.x < last.x);
            for _ in 0..hz / 2 {
                moved = frame(Some(last));
            }
            assert!(moved.glint.pos.distance(last) < 0.1 && moved.glint.strength > 0.99);
            assert!(!moved.tap && !moved.held && moved.press == 0.);
            for _ in 0..hz {
                frame(None);
            }
            assert_eq!(frame(None).glint.strength, 0.);
        }
    }

    #[test]
    fn static_pointer_feedback_stops_immediately_on_exit_or_focus_loss() {
        for settings in
            [Settings { reduced: true, ..Default::default() }, Settings { physics: false, ..Default::default() }]
        {
            let mut world = World::default();
            let rect = Rect::from_min_size(pos2(32., 40.), vec2(350., 38.));
            let pos = pos2(65., 53.);
            let mut frame = |over, focused| {
                world.begin(0.016, Forces::default(), &settings);
                world.grip.sample(&[], focused, false, 0.016);
                let hit = Contact { rect, over, scale: 1., owns_press: false, clicked: false };
                world.control(Id::unique("static"), Kind::Card, rect, hit, &settings)
            };
            let on = frame(Some(pos), true);
            assert_eq!((on.glint.pos, on.glint.strength), (pos, 1.));
            assert_eq!((on.edge, on.delta, on.scale()), (Vec2::ZERO, Vec2::ZERO, 1.));
            assert_eq!(frame(None, true).glint.strength, 0.);
            assert_eq!(frame(Some(pos), false).glint.strength, 0.);
            assert!(!world.active);
        }
    }

    #[test]
    fn drag_is_bounded_at_the_near_edge_and_cannot_turn_back_into_a_click() {
        for hz in [30, 60, 144] {
            for width in [24., 400.] {
                let mut world = World::default();
                let s = Settings::default();
                let dt = 1. / hz as f32;
                let origin = pos2(width - 2., width.min(66.) * 0.5);
                let mut next = |events: &[Event], down| simulate(&mut world, dt, events, down, width, &s);
                next(&[button(origin, true)], true);
                let mut held = Pose::default();
                for _ in 0..hz / 3 {
                    held = next(&[Event::PointerMoved(origin + vec2(130., 75.))], true);
                }
                assert!(held.held && held.hover > 0.8 && held.cancelled);
                let near = held.edge * held.weight(vec2(1., 0.));
                let far = held.edge * held.weight(vec2(-1., 0.));
                assert!(near.y > 0.5 && far.length() < 0.25);
                assert!(if width > 50. {
                    (6.0..=10.).contains(&near.length())
                } else {
                    (1.0..=4.7).contains(&near.length())
                });
                assert!(next(&[Event::PointerMoved(origin)], true).cancelled);
                assert!(next(&[button(origin, false)], false).cancelled);
                next(&[button(origin, true)], true);
                assert!(!next(&[button(origin, false)], false).cancelled);
            }
        }
    }

    #[test]
    fn tap_within_one_frame_has_one_press_and_keeps_keyboard_activation() {
        let s = Settings::default();
        for hz in [30, 60, 144] {
            let dt = 1. / hz as f32;
            let mut world = World::default();
            let p = pos2(185., 32.);
            let tap = simulate(&mut world, dt, &[button(p, true), button(p, false)], false, 200., &s);
            assert!(tap.tap && !tap.held && !tap.cancelled && tap.press > 0.05);
            let next = simulate(&mut world, dt, &[], false, 200., &s);
            assert!(!next.tap && !next.held);
            let key = Contact {
                rect: Rect::from_min_size(Pos2::ZERO, vec2(200., 50.)),
                scale: 1.,
                over: None,
                owns_press: false,
                clicked: true,
            };
            let pose = world.control(Id::unique("keyboard"), Kind::Nav, key.rect, key, &s);
            assert!(pose.tap && !pose.cancelled && pose.press > 0.05);
        }
    }

    #[test]
    fn click_guard_survives_reduced_motion_lost_focus_and_coalesced_events() {
        let s = Settings { reduced: true, ..Default::default() };
        let mut world = World::default();
        let p = pos2(43., 23.);
        let coalesced = [button(p, true), Event::PointerMoved(p + vec2(13., 0.)), button(p, false)];
        let pose = simulate(&mut world, 0.016, &coalesced, false, 160., &s);
        assert!(pose.cancelled);
        assert_eq!(pose.edge, Vec2::ZERO);
        simulate(&mut world, 0.016, &[button(p, true)], true, 160., &s);
        assert!(world.grip.owner.is_some());
        world.grip.sample(&[], false, true, 0.016);
        assert!(world.grip.owner.is_none() && !world.grip.held);
        assert!(simulate(&mut world, 0.016, &[], true, 160., &s).cancelled);
    }
    #[test]
    fn flick_has_more_carry_than_a_slow_release_but_settles() {
        for hz in [30, 60, 144] {
            let dt = 1. / hz as f32;
            let response = |flick: bool| {
                let s = Settings::default();
                let mut w = World::default();
                let p = pos2(196., 33.);
                let mut next = |events: &[Event], down| simulate(&mut w, dt, events, down, 200., &s);
                next(&[button(p, true)], true);
                for _ in 0..hz / 3 {
                    next(&[Event::PointerMoved(p + vec2(35., 0.))], true);
                }
                let pose = next(&[button(p + vec2(if flick { 90. } else { 35. }, 0.), false)], false);
                let mut min = 0f32;
                for _ in 0..hz {
                    min = min.min(next(&[], false).edge.x);
                }
                assert!(min < -0.15 && min > -2. && next(&[], false).edge.length() < 0.01);
                pose.edge.x
            };
            assert!(response(true) > response(false) + 0.15);
        }
    }
}

#[cfg(test)]
mod resize_tests {
    use super::*;
    fn rect(l: f32, t: f32, r: f32, b: f32) -> Bounds {
        Bounds { min: vec2(l, t), max: vec2(r, b), dpi: 1. }
    }
    fn sweep(growth: f32, frames: u32) -> Forces {
        let mut m = Motion::default();
        let mut f = Forces::default();
        for n in 0..=frames {
            f = m.sample(rect(0., 0., 1000. + growth * n as f32 / frames as f32, 700.), 1. / 60.);
        }
        f
    }
    #[test]
    fn slow_size_change_accumulates_and_speed_matters() {
        let small = sweep(4., 120);
        let large = sweep(500., 120);
        let fast = sweep(500., 18);
        assert!(large.far.x.abs() > small.far.x.abs() * 15.);
        assert!(large.far.x < 0. && fast.far.x < large.far.x);
        assert_eq!(fast.near.x, 0.);
        assert!(sweep(-300., 30).far.x > 0.);
    }
    #[test]
    fn all_edges_settle_and_reverse() {
        for hz in [30, 60, 144, 240] {
            let dt = 1. / hz as f32;
            for (l, t, r, b) in [
                (-220., 0., 0., 0.),
                (0., 0., 220., 0.),
                (0., -220., 0., 0.),
                (0., 0., 0., 220.),
                (-160., -190., 0., 0.),
                (0., -190., 160., 0.),
                (-160., 0., 0., 190.),
                (0., 0., 160., 190.),
            ] {
                let mut m = Motion::default();
                m.sample(rect(0., 0., 1000., 700.), dt);
                let current = rect(l, t, 1000. + r, 700. + b);
                let f = m.sample(current, dt);
                assert!(f.near.dot(vec2(l, t)) + f.far.dot(vec2(r, b)) < 0.);
                assert!(f.far.length() < 24.01 && f.near.length() < 24.01);
                m.sample(rect(0., 0., 1000., 700.), dt);
                for _ in 0..hz * 2 {
                    m.sample(current, dt);
                }
                assert!(!m.active());
            }
        }
    }
    #[test]
    fn translation_and_dpi_do_not_stretch() {
        let mut m = Motion::default();
        m.sample(rect(0., 0., 1000., 700.), 0.015);
        let f = m.sample(rect(25., 10., 1025., 710.), 0.015);
        assert_eq!(f.near, f.far);
        let b = Bounds { dpi: 2., ..rect(0., 0., 2000., 1400.) };
        assert_eq!(m.sample(b, 0.015).far, Vec2::ZERO);
        m.sample(rect(-32000., -32000., -32000., -32000.), 0.02);
        assert_eq!(m.sample(b, 0.015).near, Vec2::ZERO);
    }
}
