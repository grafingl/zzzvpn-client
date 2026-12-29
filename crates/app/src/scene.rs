//! Only visual state lives here. The selected route and connection phase are
//! read from the current view, never inferred from a timer or a completed tween.
use crate::{physics::Spring, settings::Settings, window::Page};
use eframe::egui::{Pos2, Vec2, vec2};
use std::f32::consts::PI;
use zzzvpn_core::ipc::Phase;

pub(crate) fn smooth(x: f32) -> f32 {
    let t = x.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
pub(crate) fn pulse(t: f32, start: f32, duration: f32) -> f32 {
    (PI * ((t - start) / duration).clamp(0., 1.)).sin().max(0.).powi(2)
}
pub(crate) fn stiffness(s: &Settings) -> f32 {
    1. / s.inertia.sqrt()
}

#[derive(Default)]
pub(crate) struct Scene {
    pub route: Route,
    pub mode_picker: crate::mode_picker::Picker,
    pub folds: std::collections::HashMap<u64, Fold>,
    pub nav: Navigation,
    pub trigger: Option<Pos2>,
    pub menu_origin: Option<Pos2>,
    pub menu_age: f32,
    pub idle: f32,
    pub phase_time: f32,
    pub was_online: bool,
    pub rim: Spring,
    pub center: Spring,
}

/// A fixed-time aperture. The first screenful opens independent of how
/// many rows follow it. No deferred per-row animations or timers.
#[derive(Clone, Copy, Default)]
pub(crate) struct Fold(f32);
impl Fold {
    pub fn at(open: bool) -> Self {
        Self(f32::from(open))
    }
    pub fn step(&mut self, open: bool, dt: f32, inertia: f32) -> bool {
        let target = f32::from(open);
        if dt < 0. {
            self.0 = target;
        } else {
            let advance = dt / (0.218 * inertia.sqrt());
            self.0 += (target - self.0).clamp(-advance, advance);
        }
        self.0 != target
    }
    pub fn amount(self) -> f32 {
        smooth(self.0)
    }
    pub fn rotation(self) -> f32 {
        smooth(self.0 * 1.35)
    }
    pub fn height(self, total: f32, viewport: f32) -> f32 {
        let top = total.min(viewport.max(1.));
        let p = self.amount();
        top * p + (total - top) * p.powi(15)
    }
    pub fn row(self, visible: usize) -> f32 {
        let lag = visible.min(6) as f32 * 0.06;
        smooth((self.0 - lag) / 0.55)
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Route {
    /// Each spring has a fixed physical end (left / right). The leading
    /// edge changes on reversal, while both velocities remain continuous.
    left: Spring,
    right: Spring,
    layout: Spring,
    exchange: Spring,
    flipped: bool,
    last: Option<(Option<u64>, Option<u64>)>,
    pub entry: Option<u64>,
}
impl Route {
    pub fn step(&mut self, double: bool, a: Option<u64>, b: Option<u64>, dt: f32, s: &Settings) -> bool {
        let goal = f32::from(double);
        let dt = if self.last.is_none() || !s.motion() { -1. } else { dt };
        let pair = (a, b);
        if double && a.is_some() && b.is_some() && a != b && self.last == Some((b, a)) {
            self.flipped = !self.flipped;
        } else if self.last != Some(pair) && double {
            self.flipped = false;
            self.exchange = Spring::default();
        }
        self.last = Some(pair);
        let rate = stiffness(s);
        let decay = 0.98 - 0.177 * s.bounce.min(1.6);
        let (l, r) = if double { (16., 28.) } else { (28., 16.) };
        self.left.follow(goal, dt, l * rate, decay);
        self.right.follow(goal, dt, r * rate, decay);
        self.layout.follow(goal, dt, 17.1 * rate, 0.985 - 0.115 * s.bounce.min(1.6));
        self.exchange.follow(f32::from(self.flipped), dt, 15.8 * rate, 0.875);
        if double || self.layout.x == 0. {
            self.entry = a.filter(|_| double);
        }
        [self.left, self.right, self.layout, self.exchange].iter().any(Spring::moving)
    }
    pub fn layout(self) -> f32 {
        self.layout.x.clamp(-0.02, 1.02)
    }
    pub fn plate(self) -> (f32, f32, f32) {
        let x = self.left.x.clamp(-0.015, 1.015);
        let y = self.right.x.clamp(-0.015, 1.015);
        (20.7 + 199.3 * x, 231. + 199.3 * y, smooth((x + y) * 0.5))
    }
    /// Distance from each new position and signed lateral excursion. The
    /// same physical card stays in front if the user reverses mid-exchange.
    pub fn swap_angle(self) -> f32 {
        self.exchange.x * PI
    }
    pub fn swap(self) -> (f32, f32) {
        let t = self.exchange.x.clamp(0., 1.);
        let arc = (PI * t).sin().max(0.);
        if self.flipped { (1. - t, arc) } else { (t, -arc) }
    }
}

#[derive(Default)]
pub(crate) struct Navigation {
    indicator: Spring,
    page: Spring,
    panel: Spring,
    current: Option<usize>,
    age: f32,
    distance: f32,
}
impl Navigation {
    pub fn step(&mut self, page: Page, dt: f32, s: &Settings) -> bool {
        let i = page as usize;
        let goal = i as f32;
        let dt = if self.current.is_none() || !s.motion() { -1. } else { dt };
        if self.current.replace(i) != Some(i) {
            self.age = 0.;
            self.distance = (self.indicator.x - goal).abs();
        }
        let rate = stiffness(s);
        self.age = if dt < 0. { 1. } else { self.age + dt * rate };
        let damping = 0.99 - 0.19 * s.bounce.min(1.35);
        self.indicator.follow(goal, dt, 21. * rate, damping);
        self.page.follow(goal, dt, 24. * rate, 0.975);
        self.panel.follow(goal, dt, 18.5 * rate, 0.956);
        self.page.moving() || self.indicator.moving() || self.panel.moving()
    }
    pub fn index(&self) -> f32 {
        self.indicator.x.clamp(-0.05, 3.05)
    }
    pub fn landing(&self) -> f32 {
        pulse(self.age, 0.122, 0.138) * self.distance.min(1.)
    }
    pub fn offset(&self, panel: bool) -> Vec2 {
        let target = self.current.unwrap_or_default() as f32;
        let pos = if panel { self.panel.x } else { self.page.x };
        vec2((pos - target).tanh() * if panel { 13. } else { 10. }, 0.)
    }
}

/// Sample the current authoritative phase. A phase change discards every
/// pending beat at once, including beats that would have hit a card later.
#[derive(Clone, Copy, Default)]
pub(crate) struct Signal {
    pub phase: Phase,
    pub age: f32,
    pub moving: bool,
    pub from_online: bool,
    pub idle: Option<f32>,
}
impl Signal {
    pub fn status(self) -> f32 {
        if self.moving && self.phase == Phase::Connected { pulse(self.age, 0.10, 0.23) } else { 0. }
    }
    pub fn card(self, exit: bool) -> f32 {
        if !self.moving {
            return 0.;
        }
        let lag = if exit { 0.23 } else { 0. };
        match self.phase {
            Phase::Connecting => {
                let t = self.age - 0.44 - lag;
                if t < 0. {
                    0.
                } else if t < 1.6 {
                    pulse(t, 0., 0.46)
                } else {
                    0.40 * pulse((t - 1.6).rem_euclid(2.85), 0., 0.71)
                }
            }
            Phase::Connected => pulse(self.age, 0.23 + lag * 0.68, 0.32),
            _ => 0.,
        }
    }
    pub fn closure(self) -> f32 {
        if self.phase == Phase::Connected && self.moving {
            smooth(self.age / 0.105) * (1. - smooth((self.age - 0.235) / 0.315))
        } else {
            0.
        }
    }
    pub fn release(self, segment: usize) -> f32 {
        if self.phase == Phase::Disconnecting && self.moving {
            smooth((self.age - (7 - segment) as f32 * 0.055) / 0.38)
        } else {
            0.
        }
    }
    pub fn impulse(self, segment: usize) -> f32 {
        if self.phase != Phase::Connecting || !self.moving {
            return 0.;
        }
        // One brisk pass, then a soft cyclic glow. No accumulated percentage.
        let turns = self.age / 2.85 + 0.96 * (1. - (-self.age * 2.7).exp());
        let delta = (turns - segment as f32 / 8. + 0.5).rem_euclid(1.) - 0.5;
        let calm = smooth((self.age - 0.9) / 1.1);
        (-delta.powi(2) / (0.023 + 0.013 * calm)).exp() * (1. - 0.39 * calm)
    }
    pub fn tick(self, i: usize) -> f32 {
        let Some(idle) = self.idle else {
            return 0.;
        };
        let u = (idle.rem_euclid(8.9) - 0.25) / 1.60;
        if !(0.0..1.).contains(&u) || !matches!(self.phase, Phase::Disconnected | Phase::Connected) {
            return 0.;
        }
        let distance = (i as f32 / 48. - u + 0.75).rem_euclid(1.) - 0.5;
        0.5 * (PI * u).sin() * (-distance.powi(2) / 0.0048).exp()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sweep(hz: usize) -> Vec<f32> {
        let s = Settings::default();
        let mut r = Route::default();
        let dt = 1. / hz as f32;
        r.step(false, None, Some(3), dt, &s);
        let mut out = vec![];
        for i in 1..=hz {
            r.step(true, None, Some(3), dt, &s);
            let (a, b, _) = r.plate();
            assert!(a >= 17.5 && b <= 433.5 && b - a > 205.);
            if i == hz / 6 || i == hz / 3 || i == hz / 2 {
                out.push(r.layout());
            }
        }
        assert_eq!(r.layout(), 1.);
        assert!(out[2] > 0.997 && out[2] < 1.003);
        out
    }
    #[test]
    fn layout_is_frame_rate_independent() {
        let a = sweep(30);
        for hz in [60, 144] {
            for (p, q) in a.iter().zip(sweep(hz)) {
                assert!((p - q).abs() < 0.0001);
            }
        }
    }
    #[test]
    fn rapid_reversal_keeps_position_velocity_and_does_not_invent_an_entry() {
        let s = Settings::default();
        for hz in [30, 60, 144] {
            let dt = 1. / hz as f32;
            let mut r = Route::default();
            r.step(false, None, Some(3), dt, &s);
            for _ in 0..hz / 10 {
                r.step(true, None, Some(3), dt, &s);
            }
            assert!(r.plate().1 - r.plate().0 > 240.);
            let before = r.layout();
            r.step(false, None, Some(3), 0., &s);
            assert_eq!(before, r.layout());
            r.step(false, None, Some(3), 0.002, &s);
            assert!(r.layout() > before && r.layout() - before < 0.02);
            for _ in 0..hz {
                r.step(false, None, Some(3), dt, &s);
            }
            assert_eq!(r.layout(), 0.);
            assert!(r.entry.is_none());
        }
    }
    #[test]
    fn swap_follows_the_same_server_in_both_directions() {
        let mut r = Route::default();
        let s = Settings::default();
        r.step(true, Some(4), Some(17), 0., &s);
        r.step(true, Some(17), Some(4), 0.11, &s);
        let (a, b) = r.swap();
        r.step(true, Some(4), Some(17), 0., &s);
        let (x, y) = r.swap();
        assert!((x + a - 1.).abs() < 0.001 && (b + y).abs() < 0.001);
        assert!(b > 0.8);
        let s = Settings { reduced: true, ..s };
        assert!(!r.step(false, None, Some(4), 0.01, &s));
        assert_eq!(r.layout(), 0.);
    }

    #[test]
    fn cancellation_and_failure_abort_all_old_beats_immediately() {
        let signal = |phase, age| Signal { phase, age, moving: true, ..Default::default() };
        for hz in [30, 60, 144] {
            let mut first = 0.;
            let mut last = 0.;
            for i in 0..hz * 5 {
                let t = i as f32 / hz as f32;
                let start = signal(Phase::Connecting, t);
                assert_eq!(start.closure(), 0.);
                if start.card(false) > 0.9 && first == 0. {
                    first = t;
                }
                if start.card(true) > 0.9 && last == 0. {
                    last = t;
                }
                for phase in [Phase::Disconnecting, Phase::Disconnected, Phase::Failed] {
                    let stopped = signal(phase, t);
                    assert_eq!(stopped.status() + stopped.card(true) + stopped.card(false) + stopped.closure(), 0.);
                    assert!((0..8).all(|n| stopped.impulse(n) == 0.));
                }
            }
            assert!(first > 0. && last > first + 0.19);
            assert!(signal(Phase::Connected, 0.21).status() > 0.93);
            assert_eq!(signal(Phase::Connected, 0.16).closure(), 1.);
            assert_eq!(signal(Phase::Connected, 2.).closure(), 0.);
            assert_eq!(signal(Phase::Connected, 2.).card(true), 0.);
        }
    }

    #[test]
    fn one_row_and_ten_thousand_rows_finish_together_and_reverse_in_place() {
        for hz in [30, 60, 144] {
            let mut f = Fold::at(false);
            let dt = 1. / hz as f32;
            for _ in 0..hz / 10 {
                f.step(true, dt, 1.);
            }
            let h = f.height(680000., 600.);
            assert!(h > 100. && h < 520. && f.row(0) > f.row(5));
            f.step(false, 0., 1.);
            assert_eq!(f.height(680000., 600.), h);
            for _ in 0..hz / 3 {
                f.step(true, dt, 1.);
            }
            assert_eq!(f.height(680000., 600.), 680000.);
            assert_eq!(f.height(68., 600.), 68.);
            assert_eq!(f.row(500), 1.);
            f.step(false, -1., 1.);
            assert_eq!(f.height(680000., 600.), 0.);
        }
    }
}
