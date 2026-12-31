//! Mechanical coordinates use a 119-unit radius. Animation time is local to
//! the displayed mechanism; changing light or phase never recreates its dust.
use super::{
    Pointer, Reaction,
    model::{Kind, cap, smooth},
};
use crate::{physics::Spring, scene::pulse, settings::Settings};
use eframe::egui::{Vec2, vec2};
use zzzvpn_core::ipc::Phase;

pub(super) const R: f32 = 119.;
// Do not promote the rounded f32 tick into the f64 accumulators: that
// loses one tick at 144 Hz on otherwise identical input.
pub(super) const TICK: f64 = 1. / 120.;
pub(super) const STEP: f32 = TICK as f32;
const CIRCUIT: f32 = 2.95;
pub(super) const BREAKS: [f32; 8] = [0., 41.25, 83.5, 133., 180., 228., 277., 315.];
pub(super) fn burst(t: f32) -> f32 {
    pulse(t, 0., 0.22)
}
pub(super) fn radial(deg: f32) -> Vec2 {
    let (x, y) = deg.to_radians().sin_cos();
    vec2(x, -y)
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Light {
    pub core: f32,
    pub grooves: f32,
    pub ticks: f32,
    pub halo: f32,
    pub touch: f32,
    pub glint: f32,
}

/// A finite rise and fall, with a dwell at the dark end. Each band samples
/// the same pulse at a later time. Changing direction never resets this clock.
#[derive(Clone, Copy, Default)]
pub(super) struct Breath {
    elapsed: f64,
    cycle: u32,
    impact: f64,
    mark: u32,
}

impl Breath {
    fn rise(self) -> f32 {
        3.55 + 0.38 * (self.cycle as f32 * 2.39).sin()
    }
    fn fall(self) -> f32 {
        4.94 + 0.68 * (self.cycle as f32 * 1.72 + 0.71).cos()
    }
    fn duration(self) -> f32 {
        self.rise() + self.fall() + 1.83 + 0.29 * (self.cycle as f32 * 4.3).sin()
    }
    fn interval(self) -> f64 {
        18.5 + 3.1 * (self.mark as f64 * 2.484).sin()
    }
    pub fn strike_dir(self) -> Vec2 {
        radial(333. + 137.508 * self.mark as f32)
    }
    pub fn reflection(self) -> Vec2 {
        // Start where the grain touches, then cross three tick intervals.
        let sweep = smooth(0., 0.59, (self.impact - self.interval()) as f32);
        radial(333. + 137.508 * self.mark as f32 + 22.5 * sweep)
    }
    fn curve(self, delay: f32) -> f32 {
        let t = self.elapsed as f32 - delay;
        let up = self.rise();
        if t < up { smooth(0., up, t) } else { 1. - smooth(0., self.fall(), t - up) }
    }
    pub fn light(self) -> Light {
        let t = (self.impact - self.interval()) as f32;
        Light {
            core: self.curve(0.),
            grooves: self.curve(0.31),
            ticks: self.curve(0.57),
            halo: self.curve(0.81),
            touch: t,
            glint: pulse(t, -0.05, 0.64),
        }
    }
    fn advance(&mut self, dt: f32) {
        self.elapsed += dt as f64;
        if self.elapsed >= self.duration() as f64 {
            self.elapsed -= self.duration() as f64;
            self.cycle = self.cycle.wrapping_add(1);
        }
        self.impact += dt as f64;
        if self.impact > self.interval() + 1.1 {
            self.impact -= self.interval();
            self.mark = self.mark.wrapping_add(1);
        }
    }
}

#[derive(Default)]
pub(super) struct Rig {
    pub phase: Option<Phase>,
    // The local view can already show a pending reconnect while the
    // service still says Connected. Only actual consecutive reports can seal.
    pub reported: Option<Phase>,
    previous_report: Option<Phase>,
    pub age: f32,
    pub time: f64,
    hand_turns: f64,
    hand_hz: f64,
    pub breath: Breath,
    pub light: Light,
    pub hover: Spring,
    lean: [Spring; 2],
    pub tilt: Vec2,
    pub aim: Vec2,
    pub pressure: Vec2,
    pub shock_age: f32,
    pub seal: bool,
    pub broken: bool,
    pub cancel: bool,
    pub retry: bool,
    pub enabled: bool,
    pub keyboard: bool,
    pub double: bool,
    pub automatic: bool,
    pub moving: bool,
    pub quiet: bool,
    #[cfg(feature = "ui-audit")]
    pub still: bool,
    pub power: f32,
    pub easing: f32,
    pub stem: Spring,
    pub shoe: Spring,
    delayed: [f32; 5],
    slot: usize,
    pub segments: [Spring; 8],
    subframe: f64,
    after_cancel: f32,
    local_start: f32,
    tap: f32,
    incident: f32,
}

impl Rig {
    pub fn sleep(&mut self) {
        let resting = (self.breath, self.time, self.light, self.hand_turns);
        *self =
            Self { breath: resting.0, time: resting.1, light: resting.2, hand_turns: resting.3, ..Default::default() };
    }

    pub fn lit(&self) -> bool {
        matches!(self.phase, Some(Phase::Disconnected | Phase::Failed)) && self.enabled
    }
    pub fn following_pointer(&self) -> bool {
        self.hover.moving() || self.lean.iter().any(Spring::moving)
    }
    pub fn cancelling(&self) -> bool {
        self.cancel || self.after_cancel > 0.
    }
    pub fn escaping(&self) -> f32 {
        (self.after_cancel / 0.85).clamp(0., 1.)
    }
    pub fn success(&self) -> f32 {
        if self.seal && self.moving { pulse(self.age, 0., 0.74) } else { 0. }
    }
    pub fn closure(&self) -> f32 {
        if !self.seal || !self.moving {
            return 0.;
        }
        smooth(0., 0.105, self.age) * (1. - smooth(0.235, 0.55, self.age))
    }
    pub fn fault(&self) -> f32 {
        if !self.broken || !self.moving {
            return 0.;
        }
        (1. - smooth(0., 0.41, self.age)) * self.incident
    }
    pub fn shake(&self) -> f32 {
        if !self.broken || !self.moving {
            return 0.;
        }
        (self.age * 39.).sin() * (-self.age * 12.).exp() * (1. - smooth(0.13, 0.23, self.age)) * 5.2 * self.incident
    }
    pub fn shock(&self) -> f32 {
        if self.moving && self.enabled { 1. - smooth(0.055, 0.50, self.shock_age) } else { 0. }
    }
    pub fn release(&self, i: usize) -> f32 {
        if self.phase != Some(Phase::Disconnecting) || !self.moving {
            0.
        } else {
            smooth(0., 0.41, self.age - 0.051 * (7 - i) as f32)
        }
    }
    pub fn impulse(&self, i: usize) -> f32 {
        if self.phase != Some(Phase::Connecting) || self.cancelling() || !self.moving {
            return 0.;
        }
        let n = i as f32;
        let cycle = ((self.age - 0.82) / CIRCUIT - n / 8. + 0.5).rem_euclid(1.) - 0.5;
        let circulating = 0.64 * (-cycle * cycle / 0.029).exp();
        if self.retry {
            return circulating * (0.6 + 0.4 * smooth(0., 0.44, self.age));
        }
        let first = pulse(self.age, 0.067 * n - 0.042, 0.30);
        let second = if self.double { pulse(self.age, 0.32 + 0.067 * n, 0.30) * 0.90 } else { 0. };
        let u = smooth(if self.double { 0.8 } else { 0.51 }, if self.double { 1.18 } else { 0.9 }, self.age);
        ((first + second) * (1. - 0.5 * u) + circulating * u).min(1.)
    }
    pub fn wave(&self) -> f32 {
        if self.seal && self.moving { self.age } else { 10. }
    }
    /// Independent, bounded waves. A phase offset makes the second cut
    /// follow the leading one, without a kick or a reset at a digit carry.
    fn twin(turns: f64) -> [f32; 4] {
        let a = (turns.rem_euclid(1.) * std::f64::consts::TAU) as f32;
        let (lead, lit) = (a + 0.235).sin_cos();
        let (tail, dim) = (a - 0.235).sin_cos();
        [tail, lead, 0.5 + 0.5 * dim, 0.5 + 0.5 * lit]
    }

    pub fn timer_ticks(&self) -> [f32; 4] {
        if self.quiet {
            return [0.; 4];
        }
        Self::twin(self.time / 1.76 + 0.14)
    }

    pub fn rim_ticks(&self) -> [f32; 4] {
        if self.quiet || !self.enabled {
            return [0.; 4];
        }
        Self::twin(self.hand_turns)
    }

    fn advance_ticks(&mut self, phase: Phase, delta: f64) {
        let goal = match phase {
            Phase::Connecting => 1.36,
            Phase::Disconnecting => 0.89,
            Phase::Connected => 0.56,
            Phase::Disconnected => 0.40,
            Phase::Failed => 0.27,
        };
        // Integrate a first-order drive so a phase change adjusts speed,
        // never the position. It yields the same travel at 30 and 144 Hz.
        let error = self.hand_hz - goal;
        let remaining = (-delta * 8.).exp();
        self.hand_hz = goal + error * remaining;
        self.hand_turns = (self.hand_turns + goal * delta + error * (1. - remaining) / 8.).rem_euclid(1.);
    }

    pub fn drift(&self, period: f32, offset: f32) -> f32 {
        (self.time * std::f64::consts::TAU / period as f64 + offset as f64).sin() as f32
    }
    fn change(&mut self, phase: Phase, event: Reaction, alarm: f32) {
        let before = self.phase.replace(phase);
        let reported = self.reported.take().unwrap_or(phase);
        let prior_report = self.previous_report.replace(reported);
        let error = event.wave == Some(Kind::Break);
        if before == Some(phase) && (!error || self.age < 0.08) {
            return;
        }
        let first = before.is_none();
        let aborted = before == Some(Phase::Connecting) && matches!(phase, Phase::Disconnected | Phase::Disconnecting);
        if aborted {
            self.after_cancel = 0.85;
        }
        self.cancel = aborted && phase == Phase::Disconnecting;
        self.seal = phase == Phase::Connected
            && reported == Phase::Connected
            && prior_report == Some(Phase::Connecting)
            && before == Some(Phase::Connecting)
            && !self.cancelling();
        self.broken = phase == Phase::Failed && !first;
        self.incident = alarm;
        self.retry = phase == Phase::Connecting
            && (first
                || (self.local_start <= 0.
                    && (self.automatic
                        || matches!(before, Some(Phase::Connected | Phase::Failed))
                        || event.side != 0.)));
        self.age = if first { 10. } else { 0. };
        if first || self.retry || phase != Phase::Connecting || self.local_start <= 0. {
            self.shock_age = 10.;
        }
        if phase == Phase::Connecting && !first {
            self.after_cancel = 0.;
            self.local_start = 0.;
        }
        if phase == Phase::Failed || phase == Phase::Connected {
            self.after_cancel = 0.;
            self.local_start = 0.;
        }
        self.easing = if first { 1. } else { 0. };
    }

    pub fn frame(&mut self, phase: Phase, event: Reaction, input: Pointer, activated: bool, dt: f32, s: &Settings) {
        self.change(phase, event, s.alarm);
        self.enabled = input.enabled;
        self.moving = s.motion();
        self.quiet = !self.moving || s.eco;
        #[cfg(feature = "ui-audit")]
        {
            self.quiet |= self.still;
        }
        self.keyboard = activated && !input.mouse_click && input.press.is_none() && input.enabled;
        let delta = dt.clamp(0., 0.10) * s.speed;
        self.easing = (self.easing + delta / 0.165).min(1.);
        if activated && input.enabled && matches!(phase, Phase::Disconnected | Phase::Failed) {
            self.local_start = 1.5;
        }
        if activated && phase == Phase::Connecting {
            self.shock_age = 10.;
            self.after_cancel = 0.85;
        }
        if !self.moving {
            self.hover = Spring::default();
            self.tilt = Vec2::ZERO;
            self.lean = Default::default();
            self.stem = Spring::default();
            self.shoe = Spring::default();
            self.delayed.fill(0.);
            self.tap = 0.;
            self.segments.fill(Spring::default());
            self.seal = false;
            self.broken = false;
            self.shock_age = 10.;
        } else if input.enabled
            && let Some(at) = input.press.or_else(|| self.keyboard.then_some(Vec2::ZERO))
        {
            self.pressure = cap(at, R);
            self.shock_age = if phase == Phase::Connecting { 10. } else { 0. };
            self.tap = 0.055;
        }
        self.local_start = (self.local_start - delta).max(0.);
        self.after_cancel = (self.after_cancel - delta).max(0.);
        if !self.quiet {
            self.time += delta as f64;
            if self.enabled {
                self.advance_ticks(phase, delta as f64);
            }
            if self.lit() {
                self.breath.advance(delta);
            }
        }
        self.subframe += delta as f64;
        while self.subframe >= TICK - 1e-8 {
            self.subframe -= TICK;
            self.age = (self.age + STEP).min(60.);
            if phase == Phase::Connecting && self.age > 31. {
                self.age -= 10. * CIRCUIT; // Ten complete circuits. Keep sub-frame precision.
            }
            self.shock_age = (self.shock_age + STEP).min(10.);
            if self.moving {
                self.contact(input, s);
            }
        }
        self.light = if self.lit() && !self.quiet {
            let mut l = self.breath.light();
            // The retry button keeps its red warning and a subdued reflection.
            let gain = smooth(0., 1., self.easing) * if phase == Phase::Failed { 0.42 } else { 1. };
            l.core *= gain;
            l.grooves *= gain;
            l.ticks *= gain;
            l.glint *= gain;
            l
        } else {
            // Fixed still life in low motion; a disabled control has no invitation.
            let k = if self.lit() { 0.42 } else { 0. };
            Light { core: k, grooves: k, ticks: k, halo: k, touch: -100., glint: 0. }
        };
        let goal = match phase {
            Phase::Disconnected if !input.enabled => 0.,
            Phase::Disconnected => 0.19 + 0.81 * self.light.halo,
            Phase::Connected => 0.51 + 0.49 * self.success(),
            Phase::Connecting => 0.58,
            Phase::Disconnecting => 0.62 - 0.46 * smooth(0., 0.88, self.age),
            Phase::Failed => 0.22 + 0.6 * self.fault() + 0.14 * self.light.halo,
        };
        self.power = if self.quiet || self.easing == 0. && self.age >= 9. {
            goal
        } else {
            self.power + (goal - self.power) * (1. - (-delta * 13.).exp())
        };
    }

    fn contact(&mut self, input: Pointer, s: &Settings) {
        let speed = 1. / s.inertia.sqrt();
        let light = input.near.filter(|_| input.enabled).unwrap_or_default();
        let dist = light.length();
        let proximity = if input.enabled && input.near.is_some() { 1. - smooth(R * 0.98, R * 1.28, dist) } else { 0. };
        self.hover.follow(proximity, STEP, 28. * speed, 0.90);
        let goal = cap(light / R, 1.) * proximity;
        self.tilt = vec2(
            self.lean[0].follow(goal.x, STEP, 27. * speed, 0.81),
            self.lean[1].follow(goal.y, STEP, 27. * speed, 0.81),
        );
        // Preserve the bearing outside the rim. Near the axis the lever
        // itself goes to zero so the reflection cannot flip across the hub.
        let dead_zone = 0.32 * self.hover.x.clamp(0.06, 1.);
        self.aim = self.tilt / self.tilt.length().max(dead_zone);
        let down = input.enabled && (input.button && input.capture || self.tap > 0.);
        let load = f32::from(down) * s.bounce.min(1.3);
        self.tap = (self.tap - STEP).max(0.);
        let past = self.delayed[self.slot];
        self.delayed[self.slot] = load;
        self.slot = (self.slot + 1) % self.delayed.len();
        self.stem.follow(load, STEP, 60. * speed, 0.76);
        self.shoe.follow(past, STEP, 60. * speed, 0.76);
        let bearing = self.pressure / self.pressure.length().max(40.);
        let previous = self.segments.map(|a| a.x);
        for (i, spring) in self.segments.iter_mut().enumerate() {
            let end = if i == 7 { 360. } else { BREAKS[i + 1] };
            let normal = radial((BREAKS[i] + end) * 0.5);
            let incidence = normal.dot(bearing).max(0.);
            let direct = load * (0.18 + 0.83 * incidence.powi(9));
            let adjacent = 0.19 * (previous[(i + 7) % 8] + previous[(i + 1) % 8]);
            spring.follow(direct + adjacent, STEP, 34. * speed, 0.79);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Phase::{Connected, Connecting, Disconnected, Disconnecting, Failed};

    fn sample(r: &mut Rig, phase: Phase, press: Option<Vec2>, activate: bool, dt: f32) {
        let input = Pointer { enabled: true, press, near: press, ..Default::default() };
        r.frame(phase, Reaction::default(), input, activate, dt, &Settings::default());
    }

    #[test]
    fn idle_delays_hold_and_hit_are_independent() {
        let mut b = Breath::default();
        for n in 0..128 {
            b.cycle = n;
            b.mark = n;
            assert!((3.0..=4.0).contains(&b.rise()));
            assert!((4.0..=6.0).contains(&b.fall()));
            assert!((15.0..=25.0).contains(&b.interval()));
            b.elapsed = 2.;
            let l = b.light();
            assert!(l.core > l.grooves && l.grooves > l.ticks && l.ticks > l.halo && l.halo > 0.);
            b.elapsed = (b.rise() + b.fall() + 0.02) as f64;
            let l = b.light();
            assert_eq!(l.core, 0.);
            assert!(l.halo > l.ticks && l.ticks > l.grooves);
            b.elapsed = b.duration() as f64 - 0.60;
            assert_eq!(b.light().halo, 0.);
            b.impact = b.interval();
            assert!((b.reflection() - b.strike_dir()).length() < 0.0001);
            b.impact += 0.55;
            assert!((b.reflection() - b.strike_dir()).length() > 0.36);
        }
    }

    #[test]
    fn distinct_delay_and_load_on_the_nearest_segment() {
        let mut r = Rig::default();
        let pos = radial(20.) * 111.;
        let mut input = Pointer {
            enabled: true,
            button: true,
            capture: true,
            near: Some(pos),
            press: Some(pos),
            ..Default::default()
        };
        let mut bar = None;
        let mut bow = None;
        let mut max_diff = 0.0f32;
        for i in 0..72 {
            r.frame(Disconnected, Reaction::default(), input, false, STEP, &Settings::default());
            input.press = None;
            if r.stem.x >= 0.35 {
                bar.get_or_insert(i);
            }
            if r.shoe.x >= 0.35 {
                bow.get_or_insert(i);
            }
            max_diff = max_diff.max((r.stem.x - r.shoe.x).abs() * 0.74);
            if i == 10 {
                assert!(r.segments[0].x > r.segments[1].x && r.segments[1].x > r.segments[4].x);
            }
        }
        let delay = (bow.unwrap() - bar.unwrap()) as f32 * STEP;
        assert!((0.030..=0.050).contains(&delay));
        assert!((0.4..=1.).contains(&max_diff));
        let phase = r.breath.elapsed;
        for _ in 0..55 {
            sample(&mut r, Disconnected, None, false, STEP);
        }
        assert!(r.stem.x.abs() + r.shoe.x.abs() + r.hover.x.abs() < 0.001);
        assert!(r.breath.elapsed > phase + 0.4);
    }

    #[test]
    fn startup_cancel_retry_and_pending_view_do_not_invent_success() {
        let mut r = Rig::default();
        sample(&mut r, Connected, None, false, STEP);
        assert!(!r.seal);
        r.reported = Some(Connected);
        sample(&mut r, Connecting, None, false, STEP);
        sample(&mut r, Connected, None, false, STEP);
        assert!(!r.seal);
        sample(&mut r, Connecting, None, false, STEP);
        assert!(r.retry && r.shock() == 0.);
        sample(&mut r, Connecting, None, true, STEP);
        sample(&mut r, Disconnecting, None, false, STEP);
        assert!(r.cancelling());
        sample(&mut r, Disconnected, None, false, STEP);
        assert!(r.cancelling() && !r.broken && !r.seal);
        sample(&mut r, Disconnected, None, true, STEP);
        assert!(r.keyboard && r.pressure == Vec2::ZERO);
        sample(&mut r, Connecting, None, false, STEP);
        assert!(!r.retry && !r.cancelling());
        sample(&mut r, Connected, None, false, 0.07);
        sample(&mut r, Connected, None, false, 0.07);
        assert_eq!(r.closure(), 1.);
        for _ in 0..20 {
            sample(&mut r, Connected, None, false, 0.05);
        }
        assert_eq!(r.success() + r.closure(), 0.);
        sample(&mut r, Failed, None, false, 0.04);
        assert!(r.shake() > 1. && !r.seal && r.closure() == 0.);
        sample(&mut r, Connecting, None, false, 0.04);
        assert_eq!(r.shake(), 0.);
        assert!(r.retry && r.shock() == 0.);
        r.sleep();
        sample(&mut r, Connected, None, false, 0.);
        assert_eq!(r.success() + r.closure(), 0.);
    }

    #[test]
    fn prolonged_wait_never_jumps_or_repeats_attack() {
        let mut r = Rig { double: true, ..Default::default() };
        sample(&mut r, Disconnected, None, false, STEP);
        let mut last = [0.; 8];
        for i in 0..120 * 96 {
            sample(&mut r, Connecting, None, false, STEP);
            for (j, prior) in last.iter_mut().enumerate() {
                let v = r.impulse(j);
                if i > 120 * 2 {
                    assert!(v <= 0.641 && (v - *prior).abs() < 0.013, "{i} {j} {v} {prior}");
                }
                *prior = v;
            }
        }
    }
}

#[cfg(test)]
mod index_tests {
    use super::*;
    #[test]
    fn paired_marks_do_not_collide_or_enter_the_lamps() {
        let mut motor = Rig { enabled: true, ..Default::default() };
        for i in 0..1200 {
            motor.hand_turns = i as f64 / 1200.;
            motor.time = 1.76 * motor.hand_turns;
            let [a, b, _, _] = motor.rim_ticks();
            let left = 0.678 + 0.051 * a;
            let right = 0.756 + 0.051 * b;
            assert!(left.to_degrees() > 34. && right.to_degrees() < 48.);
            assert!((right - left) * 110. > 5.5);
            let [a, b, _, _] = motor.timer_ticks();
            assert!(61. + 3.45 * a - 6.6 > 50.);
            assert!(8.1 + 3.45 * (b - a) > 6.4);
        }
        motor.quiet = true;
        assert_eq!(motor.rim_ticks(), [0.; 4]);
        assert_eq!(motor.timer_ticks(), [0.; 4]);
    }
    #[test]
    fn switching_speeds_preserves_position_at_different_frame_rates() {
        let sample = |fps| {
            let mut motor = Rig::default();
            for state in [Phase::Disconnected, Phase::Connecting, Phase::Connected, Phase::Disconnecting] {
                for _ in 0..fps {
                    motor.advance_ticks(state, 1. / fps as f64);
                }
                let before = motor.hand_turns;
                motor.advance_ticks(Phase::Connected, 0.);
                assert!((motor.hand_turns - before).abs() < 0.000001);
            }
            motor.hand_turns
        };
        assert!((sample(30) - sample(144)).abs() < 0.00001);
    }
}
