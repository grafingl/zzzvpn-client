//! Continuous local time for the route switch. The saved state belongs to
//! its egui context, so clearing page-transition state cannot reset the orbit.
use super::{Flow, HALF, YELLOW, smooth};
use crate::{
    physics::Spring,
    theme::{Ink, rgb},
};
use eframe::egui::{Context, Id, Vec2, vec2};
use std::f32::consts::{PI, TAU};
use std::time::Duration;

pub(super) const N: usize = 14;
const LAP: f64 = 7.65;

fn fade(a: f32, b: f32, x: f32) -> f32 {
    smooth((x - a) / (b - a))
}
fn lerp(a: f32, b: f32, x: f32) -> f32 {
    a + (b - a) * x
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Pose {
    pub core: Vec2,
    pub disk: Vec2,
    pub load: [f32; 2],
    pub boost: f32,
    pub live: bool,
}

#[derive(Clone, Copy, Default)]
struct Wave {
    at: f32,
    width: f32,
    weight: f32,
}

/// Each wave is born off the outer cap before the previous wave reaches
/// the core. The two sides share a clock but never peak in unison.
#[derive(Clone, Copy, Default)]
pub(super) struct Current {
    waves: [Wave; 2],
    pub pressure: f32,
    pub sign: f32,
}
impl Current {
    fn at(clock: f64, side: usize) -> Self {
        let sign = if side == 0 { -1. } else { 1. };
        let period = 2.24;
        let wobble = 0.105 * (clock * 0.49 + sign as f64).sin();
        let phase = (clock + if side == 0 { 1.16 } else { 2.27 } + wobble).rem_euclid(period);
        let mut pressure = 0.;
        let waves = std::array::from_fn(|i| {
            let age = (phase + period * i as f64) as f32;
            let u = (age / 4.42).min(1.);
            let at = 6.66 - 7.22 * (0.39 * u + 0.61 * u * u * u);
            let weight = fade(0., 0.46, age) * (1. - fade(4.08, 4.42, age));
            let width = 0.48 + 0.87 * fade(0.23, 4.85, at);
            // The crest disappears first. Release the lip slightly later,
            // without multiplying two steep falloffs on the final frames.
            pressure += (1. - smooth((at - 0.90).max(0.) / 1.51)) * (1. - fade(4.0, 4.46, age));
            Wave { at, width, weight }
        });
        Self { waves, pressure: pressure.min(1.), sign }
    }

    /// The leading shoulder bends up on the left and down on the right.
    /// The narrow leading stroke travels with the broad fill.
    pub fn pigment(self, x: f32, y: f32) -> f32 {
        let bend = 1. - fade(0.62, 2.52, x);
        let v = self.sign * y;
        let shear = v * (0.62 + 1.23 * bend) + (0.25 - y * y) * (0.86 + 0.70 * bend);
        let mut value = 0.0f32;
        for wave in self.waves {
            if wave.weight == 0. {
                continue;
            }
            let dx = (x + shear - wave.at) / wave.width;
            let body = 1. - fade(0.13, 1., (dx * if dx < 0. { 1.19 } else { 0.91 }).abs());
            let lead = 1. - smooth((dx + 0.58).abs() / 0.147);
            let contour = 1. - smooth((dx - 0.77).abs() / 0.31);
            value = value.max((0.78 * body + 0.485 * lead + 0.135 * contour) * wave.weight);
        }
        value.min(1.)
    }
    /// The small highlight samples the same crest as the incoming surface.
    /// Its local progress can only go toward the core.
    pub fn incoming(self) -> f32 {
        let at = self.waves[1].at;
        fade(1.86, -0.41, at)
    }
    pub fn paint(self, x: f32, y: f32, gold: bool, light: bool) -> Ink {
        let amount = self.pigment(x, y);
        if gold {
            YELLOW.lerp_to_gamma(rgb(0xffff91), amount)
        } else if light {
            rgb(0x28272c).lerp_to_gamma(rgb(0x5d5a62), amount)
        } else {
            rgb(0x19181b).lerp_to_gamma(rgb(0x4c4952), amount)
        }
    }
}

fn noise(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed >> 8) as f32 / 16_777_216.
}

#[derive(Clone, Copy, Default)]
pub(super) struct Grain {
    pub side: usize,
    pub generation: u32,
    pub progress: f32,
    pub life: f32,
    origin: f32,
    pub depth: f32,
    lane: f32,
    wave: f32,
    pub spark: bool,
}
impl Grain {
    fn new(index: usize, generation: u32) -> Self {
        // Independent streams keep the next birth invariant if two particles
        // reach the rim within the same frame at one refresh rate.
        let mut state = 0x9c6a9d85u32 ^ (index as u32).wrapping_mul(0x9e3779b9) ^ generation.wrapping_mul(0x85ebca6b);
        let seed = &mut state;
        let side = index % 2;
        let local = index / 2;
        let close = local >= 5;
        let origin = if close { 1.62 + noise(seed) * 1.12 } else { 4.68 + noise(seed) * 0.46 };
        let life = if close { 2.17 + 1.31 * noise(seed) } else { 5.75 + 2.10 * noise(seed) };
        // Keep the near lanes free to turn upward on the left and
        // down on the right, and vary the long approaches.
        let top = if close { side == 1 } else { noise(seed) < 0.48 };
        Self {
            side,
            generation,
            life,
            origin,
            progress: if generation == 0 {
                let t = if close { (local - 5) as f32 * 0.50 + 0.22 } else { local as f32 * 0.193 + 0.045 };
                t + noise(seed) * 0.048 + side as f32 * 0.084
            } else {
                -0.018 - 0.036 * noise(seed)
            },
            depth: 0.22 + 0.78 * noise(seed),
            lane: if top { -0.394 + noise(seed) * 0.037 } else { 0.324 + noise(seed) * 0.065 },
            wave: noise(seed) * TAU,
            spark: (index + generation as usize * 3) % 5 == 2 || noise(seed) > 0.92,
        }
    }

    pub fn radius(self, p: f32) -> f32 {
        let t = p.clamp(0., 1.);
        let end = if self.side == 0 { 0.212 } else { 0.347 };
        lerp(self.origin, end, 0.31 * t + 0.69 * t * t * t)
    }

    pub fn point(self, s: Flow, p: f32) -> Vec2 {
        let x = self.radius(p);
        let wiggle = (self.wave + p * 8.15).sin() * 0.028 + (self.wave * 2.7 + p * 13.4).sin() * 0.011;
        let y = self.lane + wiggle;
        let core = s.pose.core;
        if self.side == 0 {
            // The upper return path is behind the opaque core.
            let turn = fade(1.38, 0.23, x);
            let top = if y < 0. { -0.417 } else { -0.394 };
            let y = lerp(y, top, turn) + 0.029 * (turn * PI).sin();
            vec2(-x, y) + core * turn
        } else {
            // Tangent to the lower, visible side of the actual ribbon.
            let approach = fade(1.18, 0.74, x);
            let bend = fade(0.87, 0.36, x);
            let edge = super::stream(s, x + core.x * bend);
            let from = lerp(y, if y < 0. { -0.057 } else { 0.244 }, approach);
            let to = lerp(edge.top, edge.bottom, 0.59 - 0.53 * bend);
            vec2(x + core.x * bend, lerp(from, to, bend))
        }
    }

    pub fn alpha(self, at: Vec2) -> f32 {
        let p = self.progress;
        let life = fade(0., 0.071, p) * (1. - fade(1. - 0.094 / self.life, 1., p));
        // Reserve the entire symbol/text area, including larger fonts.
        let x = at.x.abs();
        let edge = if at.y < 0. { 0.269 } else { 0.225 };
        let safe = fade(edge, edge + 0.078, at.y.abs());
        let protect = fade(1.10, 1.27, x) * (1. - fade(4.80, 5.04, x));
        let content = lerp(1., safe, protect);
        let radius = if self.side == 0 { 4.225 } else { 1.498 };
        let avoid = fade(0.303, 0.367, vec2(x - radius, at.y + 0.053).length());
        let end_mask = fade(0., 0.075, 0.494 - vec2((x - HALF + 0.5).max(0.), at.y).length());
        life * content * avoid * end_mask * (0.58 + 0.39 * self.depth)
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Impact {
    pub spark: Grain,
    pub age: f32,
    pub energy: f32,
}

#[derive(Clone)]
struct Simulation {
    seen: Option<(u64, f64, bool)>,
    clock: f64,
    transport: f64,
    boost: Spring,
    grains: [Grain; N],
    hits: [Impact; 4],
    slot: usize,
}
impl Default for Simulation {
    fn default() -> Self {
        let grains = std::array::from_fn(|i| Grain::new(i, 0));
        Self {
            seen: None,
            clock: 0.,
            transport: 0.,
            boost: Spring::default(),
            grains,
            hits: Default::default(),
            slot: 0,
        }
    }
}
impl Simulation {
    fn advance(&mut self, dt: f32, pull: f32) {
        if dt <= 0. {
            return;
        }
        let steps = (dt * 120.).ceil().max(1.) as usize;
        let h = dt / steps as f32;
        self.clock += dt as f64;
        for _ in 0..steps {
            let boost = self.boost.follow(pull, h, 19.5, 0.88).clamp(0., 1.);
            self.transport += f64::from(h * (1. + 0.61 * boost));
            for hit in &mut self.hits {
                if hit.energy > 0. {
                    hit.age += h;
                    if hit.age >= 0.39 {
                        hit.energy = 0.;
                    }
                }
            }
            for (i, g) in self.grains.iter_mut().enumerate() {
                let speed = 1. + boost * (0.42 + 0.54 * g.progress.max(0.));
                // No resetting or mirroring of existing particles on clicks.
                let next = g.progress + h * speed / g.life;
                if g.spark && g.progress < 1. - 0.045 / g.life && next >= 1. - 0.045 / g.life {
                    self.hits[self.slot] = Impact { spark: *g, energy: 0.63 + 0.37 * g.depth, age: 0. };
                    self.slot = (self.slot + 1) % self.hits.len();
                }
                if next >= 1. {
                    let remainder = (next - 1.) * g.life;
                    *g = Grain::new(i, g.generation.wrapping_add(1));
                    g.progress += remainder / g.life;
                } else {
                    g.progress = next;
                }
            }
        }
    }
    fn sample(&mut self, id: u64, now: f64, live: bool, speed: f32, pull: f32) {
        if self.seen.is_some_and(|(previous, _, _)| previous == id) {
            return;
        }
        let prev = self.seen.replace((id, now, live));
        if live
            && let Some((before, last, true)) = prev
            && before.wrapping_add(1) == id
        {
            let delta = now - last;
            if (0.0..=0.17).contains(&delta) {
                self.advance(delta as f32 * speed, pull);
            }
        }
    }
    fn snapshot(&self, moving: bool) -> Frame {
        let time = self.clock;
        let currents = if moving {
            [Current::at(self.transport, 0), Current::at(self.transport, 1)]
        } else {
            [Current::default(); 2]
        };
        let orbit = |lag: f64| {
            let a = ((time - lag).rem_euclid(LAP) * std::f64::consts::TAU / LAP) as f32;
            vec2(0.0245 * a.cos(), 0.0146 * a.sin())
        };
        let pose = if moving {
            Pose {
                core: orbit(0.),
                disk: orbit(0.214),
                load: currents.map(|c| c.pressure),
                boost: self.boost.x.clamp(0., 1.),
                live: true,
            }
        } else {
            Pose::default()
        };
        Frame {
            pose,
            currents,
            grains: self.grains,
            hits: self.hits,
            #[cfg(feature = "ui-audit")]
            time,
            dust: moving,
        }
    }
}

pub(super) struct Frame {
    pub pose: Pose,
    pub currents: [Current; 2],
    pub grains: [Grain; N],
    pub hits: [Impact; 4],
    #[cfg(feature = "ui-audit")]
    pub time: f64,
    pub dust: bool,
}

impl Frame {
    pub fn read(ctx: &Context, visible: bool, moving: bool, speed: f32, pull: f32) -> Self {
        let id = Id::unique("zzzvpn-route-hole");
        let nr = ctx.cumulative_frame_nr();
        let now = ctx.input(|i| i.time);
        if moving && visible {
            ctx.request_repaint_after(Duration::from_millis(32));
        }
        ctx.data_mut(|memory| {
            let state = memory.get_temp_mut_or_default::<Simulation>(id);
            state.sample(nr, now, moving && visible, speed, pull);
            state.snapshot(moving)
        })
    }

    #[cfg(feature = "ui-audit")]
    pub fn with_dust(mut self, show: bool) -> Self {
        self.dust &= show;
        self
    }
    pub fn compose(&self, mut s: Flow) -> Flow {
        s.pose = self.pose;
        if !self.pose.live {
            return s;
        }
        for (i, a) in s.arms.iter_mut().enumerate() {
            let feed = self.pose.load[i];
            let across = self.pose.load[1 - i];
            let stretch =
                (0.026 * feed + 0.047 * across + 0.018 * self.pose.boost) * (1. - a.open) * (1. - 0.54 * s.pull);
            a.join += stretch;
            a.end = (a.end + stretch).min(HALF);
            a.draw += (1. - a.draw) * (0.115 + 0.23 * feed + 0.042 * across);
        }
        s
    }
}

#[cfg(feature = "ui-audit")]
impl Frame {
    pub fn observe(&self, qa: &mut crate::fixture::Fixture, flow: Flow, visible: bool) {
        if !qa.flow_live {
            return;
        }
        let m = self.pose;
        let energy = |side: usize| {
            if !self.dust {
                return 0.;
            }
            self.hits
                .iter()
                .filter(|h| h.spark.side == side)
                .map(|h| h.energy * (1. - smooth(h.age / 0.385)))
                .fold(0., f32::max)
        };
        qa.stream_sample(
            self.time,
            [
                m.core.x,
                m.core.y,
                m.disk.x,
                m.disk.y,
                m.load[0],
                m.load[1],
                m.boost,
                self.currents[0].incoming(),
                self.currents[1].incoming(),
                energy(0),
                energy(1),
                f32::from(m.live),
                f32::from(self.dust),
                f32::from(visible),
                flow.p,
                flow.arms[0].join,
                flow.arms[1].join,
            ],
            self.grains.iter().map(|g| {
                let p = g.point(flow, g.progress);
                let alpha = if self.dust { g.alpha(p) } else { 0. };
                [g.generation as f32, g.progress, p.x, p.y, alpha, g.depth, f32::from(g.spark), g.life]
            }),
        );
    }
}

#[cfg(test)]
mod tests;
