//! Air above the socket and the narrow space underneath the bezel.
//! All positions are local; no per-frame particle allocation or respawn on state changes.
use super::{
    Pointer,
    model::{cap, smooth},
    rig::{BREAKS, R, Rig, STEP, TICK, radial},
};
use eframe::egui::{Vec2, vec2};
use std::f32::consts::TAU;
use zzzvpn_core::ipc::Phase;

pub(super) const COUNT: usize = 64;

#[derive(Clone, Copy, Default)]
struct Grain {
    p: Vec2,
    prev: Vec2,
    v: Vec2,
    layer: f32,
    age: f32,
    life: f32,
    seed: f32,
    size: f32,
    alpha: f32,
    spark: f32,
    inside: bool,
    alive: bool,
}

fn noise(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed >> 8) as f32 / 16_777_216.
}

impl Grain {
    fn new(index: usize, seed: &mut u32, initial: bool, phase: Phase) -> Self {
        let inside = index % 4 == 0;
        let layer = if inside { 0.12 + noise(seed) * 0.27 } else { 0.40 + noise(seed) * 0.6 };
        let angle = if initial { index as f32 * 2.399963 + noise(seed) * 0.42 } else { TAU * noise(seed) };
        let n = Vec2::angled(angle);
        let age = if initial { 0.05 + 0.86 * noise(seed) } else { 0. };
        let radius = if inside {
            70. + noise(seed) * 28.
        } else if initial {
            117. + age * 54.
        } else if phase == Phase::Connecting {
            135. + noise(seed) * 22.
        } else {
            112. + noise(seed) * 7.
        };
        let p = n * radius;
        let life = 5.8 + noise(seed) * 5.1;
        Self {
            p,
            prev: p,
            v: n * (1.4 + layer * 2.2) - Vec2::Y * (1.7 + layer * 4.4),
            age: age * life,
            life,
            layer,
            seed: noise(seed) * TAU,
            size: 0.22 + layer * 0.52 + noise(seed) * 0.30,
            alpha: 0.33 + noise(seed) * 0.62,
            inside,
            alive: true,
            spark: 0.,
        }
    }
    fn step(&mut self, rig: &Rig, pointer: Option<Vec2>, force: Vec2, phase: Phase) {
        self.prev = self.p;
        self.age += STEP;
        self.spark = (self.spark - STEP * 1.65).max(0.);
        let r = self.p.length().max(0.01);
        let n = self.p / r;
        let t = vec2(-n.y, n.x);
        let drift = rig.drift(5.1 + 0.78 * self.seed, self.seed);
        let afloat = n * (1.6 + self.layer * 2.7)
            + t * (1.5 * drift + 1.6 * self.seed.sin())
            + vec2(1.7 * rig.drift(6.7, self.seed * 1.6), -3.1 - 6.1 * self.layer);
        let track = 79. + self.seed.sin() * 10.;
        let mut acc = Vec2::ZERO;
        let (goal, drag) = match phase {
            Phase::Disconnected | Phase::Failed => {
                let v = if self.inside { t * (2.5 + drift * 2.3) + n * ((track - r) * 0.9) } else { afloat };
                (v, if rig.escaping() > 0. { 1.8 } else { 2.7 })
            }
            Phase::Connecting if !rig.cancelling() => {
                // A smooth field around each slot bends a shallow incoming
                // stream without trapping the outer orbit at any one seam.
                let mut funnel = 0.0f32;
                let mut bend = 0.;
                for degrees in BREAKS {
                    let slot = radial(degrees);
                    let weight = (44. * (slot.dot(n) - 1.)).exp();
                    funnel = funnel.max(weight);
                    bend += slot.dot(t) * weight;
                }
                let radius = if self.inside {
                    track
                } else if self.layer > 0.61 {
                    138.5 + 7.3 * self.seed.sin() + 6.8 * drift - 19. * funnel
                } else {
                    91. + 7.4 * drift
                };
                let turn = if self.inside { 37. } else { 54. + self.seed.cos() * 9. };
                let inlet = if rig.retry { 0. } else { 1. - smooth(0.08, 0.62, rig.age) };
                let velocity =
                    t * (turn + 127. * bend + drift * 7.) + n * ((radius - r) * 1.64 - 17. * inlet).clamp(-64., 29.);
                (velocity, 3.8 + 1.7 * self.layer)
            }
            Phase::Connected => {
                let lane = if self.inside {
                    track
                } else if self.seed > 3.1 {
                    130. + 9. * drift
                } else {
                    93. + 5. * drift
                };
                let velocity = t * (8.5 + 10.5 * self.layer + 2.3 * drift) + n * ((lane - r) * 0.51);
                if rig.seal {
                    acc += n * (780. * super::rig::burst(rig.age) * self.layer);
                }
                (velocity, 2.4)
            }
            Phase::Disconnecting if !rig.cancelling() => {
                // Let angular momentum decay before falling into the socket.
                let lane = if self.inside { 60. } else { 110. };
                let sinking = 0.86 + 1.76 * smooth(0., 0.87, rig.age);
                let velocity = n * ((lane - r) * sinking).clamp(-44., 33.) + vec2(0., 13.4 + 6.6 * self.layer);
                (velocity, 2.1 + smooth(0.18, 0.82, rig.age) * 2.3)
            }
            _ => (afloat, 1.22),
        };
        if let Some(q) = pointer {
            let from = self.p - q;
            let l = from.length();
            let strength = 1. - smooth(0., 32. + 12. * self.layer, l);
            let dir = from / l.max(2.);
            acc += (dir * 260. + vec2(-dir.y, dir.x) * 138.) * (strength * self.layer * rig.hover.x.max(0.));
        }
        let from = self.p - rig.pressure;
        let l = from.length().max(0.5);
        let crest = (l - rig.shock_age * 455.) / 13.;
        acc += from / l * (490. * (-crest * crest).exp() * rig.shock() * self.layer);
        acc += force * (2.3 * self.layer);
        self.v = cap(self.v + ((goal - self.v) * drag + acc) * STEP, 148.);
        self.p += self.v * STEP;
        if self.age >= self.life || self.p.length_sq() > 214. * 214. {
            self.alive = false;
        }
    }
}

pub(super) struct Air {
    grains: [Grain; COUNT],
    seed: u32,
    carry: f64,
    births: f32,
    mix: f32,
    last: Option<Phase>,
}

impl Default for Air {
    fn default() -> Self {
        let mut seed = 0x9c0062ab;
        let mut grains = std::array::from_fn(|i| Grain::new(i, &mut seed, true, Phase::Disconnected));
        // Reserve headroom for transient increases in the birth rate.
        for g in &mut grains[49..] {
            g.alive = false;
        }
        Self { grains, seed, carry: 0., births: 0., mix: 1., last: None }
    }
}

impl Air {
    pub fn pause(&mut self) {
        self.carry = 0.;
        self.last = None;
    }
    pub fn advance(&mut self, rig: &Rig, input: Pointer, force: Vec2, dt: f32) {
        let phase = rig.phase.unwrap_or_default();
        let change = self.last.replace(phase) != Some(phase);
        if rig.quiet || dt <= 0. {
            return;
        }
        if change && rig.broken {
            let mut torn = 0;
            for g in &mut self.grains {
                let r = g.p.length();
                if g.alive && !g.inside && (97.0..151.).contains(&r) && g.p.y < 83. && torn < 6 {
                    let n = g.p / r;
                    g.v = cap(g.v + n * (50. + 5. * g.seed) - Vec2::Y * 12., 125.);
                    g.spark = 0.74 + 0.24 * g.seed.sin().abs();
                    torn += 1;
                }
            }
        }
        self.carry += dt as f64;
        while self.carry >= TICK - 1e-8 {
            self.carry -= TICK;
            let rate = if !rig.enabled && phase == Phase::Disconnected {
                2.6
            } else if rig.cancelling() {
                4.0
            } else {
                match phase {
                    Phase::Connecting => 10.8,
                    Phase::Connected => 4.6,
                    Phase::Disconnected => 5.9,
                    Phase::Disconnecting => 0.45,
                    Phase::Failed => 2.8,
                }
            };
            self.births = (self.births + STEP * rate).min(1.5);
            for (i, g) in self.grains.iter_mut().enumerate() {
                if g.alive {
                    g.step(rig, input.near, force, phase);
                } else if self.births >= 1. {
                    *g = Grain::new(i, &mut self.seed, false, phase);
                    self.births -= 1.;
                }
            }
        }
        self.mix = (self.carry / TICK).clamp(0., 1.) as f32;
    }

    /// The hardware renders each live grain on one feathered quad. Brightness
    /// is sampled independently of age, so an already airborne mote catches light.
    pub fn write(&self, rig: &Rig, out: &mut [[f32; 4]]) -> u32 {
        let phase = rig.phase.unwrap_or_default();
        let mut count = 0;
        for (i, g) in self.grains.iter().enumerate() {
            if !g.alive || rig.quiet && !i.is_multiple_of(3) {
                continue;
            }
            let p = g.prev + (g.p - g.prev) * self.mix;
            let life = smooth(0., 0.65, g.age) * (1. - smooth(g.life - 1.6, g.life, g.age));
            let gain = match phase {
                Phase::Disconnected if !rig.enabled => 0.15,
                Phase::Disconnected => 0.42 + rig.light.halo * 0.76,
                Phase::Connecting => 1.15,
                Phase::Connected => 0.56 + rig.success() * 0.64,
                Phase::Disconnecting if rig.cancelling() => 0.48,
                Phase::Disconnecting => 1. - 0.79 * smooth(0.19, 0.95, rig.age),
                Phase::Failed => 0.27 + g.spark * rig.fault(),
            };
            let twinkle = 0.82 + 0.18 * rig.drift(3.9 + g.seed, g.seed);
            let alpha = (life * g.alpha * gain * twinkle * (0.62 + g.layer * 0.60)).min(1.);
            if alpha < 0.008 {
                continue;
            }
            let v = if rig.quiet { Vec2::ZERO } else { cap(g.v * 0.024, 2.8) };
            out[2 * count] = [p.x, p.y, g.size, alpha];
            out[2 * count + 1] = [v.x, v.y, g.layer, g.spark];
            count += 1;
        }
        let t = rig.light.touch;
        if (-2.4..0.72).contains(&t) {
            let distance = R + 1.5 + if t < 0. { -15. * t } else { 6. * t };
            let p = rig.breath.strike_dir() * distance;
            let alpha = smooth(-2.4, -1.45, t) * (1. - smooth(0., 0.69, t)) * (1. - rig.hover.x.clamp(0., 1.));
            out[count * 2] = [p.x, p.y, 0.92, alpha * 0.94];
            out[count * 2 + 1] = [0., 0., 0.96, 0.];
            count += 1;
        }
        count as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{power_fx::Reaction, settings::Settings};
    use Phase::{Connected, Connecting, Disconnected, Disconnecting, Failed};

    struct Snapshot {
        light: [f32; 9],
        pose: [Vec2; COUNT],
        visible: usize,
    }

    fn perform(hz: usize) -> Vec<Snapshot> {
        let mut a = Air::default();
        let mut r = Rig::default();
        let mut log = Vec::new();
        let mut out = [[0.; 4]; 2 * (COUNT + 1)];
        let dt = 1. / hz as f32;
        let s = Settings::default();
        for n in 0..hz * 13 {
            let time = n * 6 / hz;
            let phase = match time {
                0..=23 | 60.. => Disconnected,
                24..=41 => Connecting,
                42..=53 => Connected,
                54..=59 => Disconnecting,
            };
            let grab = time == 21;
            let q = vec2(98., -41.);
            let input = Pointer {
                enabled: true,
                button: grab,
                capture: grab,
                press: (n == hz * 7 / 2).then_some(q),
                near: (20..=21).contains(&time).then_some(q),
                ..Default::default()
            };
            r.frame(phase, Reaction::default(), input, false, dt, &s);
            a.advance(&r, input, Vec2::ZERO, dt);
            if (n + 1) % (hz / 6) == 0 {
                let count = a.write(&r, &mut out) as usize;
                assert!((1..=COUNT + 1).contains(&count));
                for g in &a.grains {
                    assert!(g.p.is_finite() && g.v.length() < 149. && g.p.length() < 216.);
                }
                log.push(Snapshot {
                    light: [
                        r.light.core,
                        r.light.ticks,
                        r.hover.x,
                        r.tilt.x,
                        r.stem.x,
                        r.shoe.x,
                        r.segments[0].x,
                        r.impulse(1),
                        r.closure(),
                    ],
                    pose: a.grains.map(|g| g.p),
                    visible: count,
                });
            }
        }
        log
    }

    #[test]
    fn same_clock_and_trajectories_at_30_60_144_hz() {
        let reference = perform(60);
        for hz in [30, 144] {
            let frames = perform(hz);
            assert_eq!(frames.len(), reference.len());
            let mut max_error = 0.0f32;
            for (i, (a, b)) in frames.iter().zip(&reference).enumerate() {
                for (j, (x, y)) in a.light.iter().zip(b.light).enumerate() {
                    assert!((*x - y).abs() < 0.001, "{hz} Hz, frame {i}, signal {j}: {x} vs {y}");
                }
                assert!(a.visible.abs_diff(b.visible) <= 1);
                for (p, q) in a.pose.iter().zip(b.pose) {
                    max_error = max_error.max((*p - q).length());
                }
            }
            assert!(max_error < 2.0, "{hz} Hz, largest particle error {max_error}");
        }
    }

    #[test]
    fn phase_edges_preserve_air_and_reduced_motion_freezes_it() {
        let mut a = Air::default();
        let mut r = Rig::default();
        let input = Pointer { enabled: true, ..Default::default() };
        let mut s = Settings::default();
        for phase in [Disconnected, Connecting, Connected, Disconnecting, Disconnected, Connecting, Failed] {
            let before = a.grains.map(|g| (g.p, g.v));
            r.frame(phase, Reaction::default(), input, false, 0., &s);
            a.advance(&r, input, Vec2::ZERO, 0.);
            assert_eq!(before, a.grains.map(|g| (g.p, g.v)));
            for _ in 0..20 {
                r.frame(phase, Reaction::default(), input, false, STEP, &s);
                a.advance(&r, input, Vec2::ZERO, STEP);
            }
        }
        let before = a.grains.map(|g| (g.p, g.v));
        s.reduced = true;
        for phase in [Connecting, Connected, Disconnecting, Failed] {
            for _ in 0..45 {
                r.frame(phase, Reaction::default(), input, false, STEP, &s);
                a.advance(&r, input, Vec2::ZERO, STEP);
                assert_eq!(r.success() + r.closure() + r.shake() + r.shock() + r.impulse(0), 0.);
                assert_eq!(before, a.grains.map(|g| (g.p, g.v)));
            }
        }
    }
}
