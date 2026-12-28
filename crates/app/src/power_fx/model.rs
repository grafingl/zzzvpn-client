//! All positions, velocities, and widths are in the rotor's own coordinates.
//! No window handles, textures, VPN commands, clocks, or random I/O here.
use crate::settings::Settings;
use eframe::egui::{Vec2, vec2};
use std::f32::consts::TAU;
use zzzvpn_core::ipc::Phase;

pub(super) const MASK: f32 = 81.;
pub(super) const HZ: f64 = 120.;
const STEP: f32 = 1. / HZ as f32;
const DUST: usize = 54;
const MID: usize = 23;
const COUNT: usize = DUST + MID + 13;
const LANES: usize = 5;
pub(super) const JOINTS: usize = 15;
const TRACK: usize = 14;

pub(super) fn cap(v: Vec2, limit: f32) -> Vec2 {
    let l = v.length_sq();
    if l > limit * limit { v * (limit / l.sqrt()) } else { v }
}
fn perp(v: Vec2) -> Vec2 {
    vec2(-v.y, v.x)
}
pub(super) fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let u = ((x - a) / (b - a)).clamp(0., 1.);
    u * u * (3. - 2. * u)
}
fn weight(d2: f32, radius: f32) -> f32 {
    let k = (1. - d2 / (radius * radius)).max(0.);
    k * k
}
fn avoid_edge(p: Vec2, v: &mut Vec2, radius: f32) {
    let dist = p.length_sq();
    if dist > (radius - 10.).powi(2) {
        let n = p / dist.sqrt();
        let outward = v.dot(n).max(0.);
        let near = smooth(radius - 10., radius, dist.sqrt());
        let tangent = perp(n);
        let sign = (v.dot(tangent) * 0.12).clamp(-1., 1.);
        // Steer the outward component along the rim before reaching the limit.
        *v += (tangent * (0.43 * sign) - n) * (outward * near);
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Motion {
    pub pointer: Option<Vec2>,
    pub force: Vec2,
    pub focus: bool,
    pub held: Option<Vec2>,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) struct Point {
    pub p: Vec2,
    pub prev: Vec2,
    pub v: Vec2,
}
impl Point {
    fn new(p: Vec2) -> Self {
        Self { p, prev: p, v: Vec2::ZERO }
    }
    pub fn at(self, t: f32) -> Vec2 {
        self.prev + (self.p - self.prev) * t
    }
    fn update(&mut self, acceleration: Vec2, speed: f32, limit: f32) {
        self.prev = self.p;
        self.v = cap(self.v + acceleration * STEP, speed);
        avoid_edge(self.p, &mut self.v, limit);
        self.p = cap(self.p + self.v * STEP, limit);
    }
}

#[derive(Clone, Copy)]
pub(super) struct Mote {
    pub body: Point,
    pub depth: f32,
    pub seed: f32,
    pub width: f32,
    pub intensity: f32,
    pub mass: f32,
    pub drag: f32,
    pub near: bool,
    pub accent: bool,
    pub economical: bool,
    pub trail: Vec2,
    pub previous_trail: Vec2,
    radius: f32,
    rate: f32,
}

impl Mote {
    fn new(i: usize, noise: &mut impl FnMut() -> f32) -> Self {
        let near = i >= DUST + MID;
        let background = i < DUST;
        let depth = if near {
            0.80 + noise() * 0.20
        } else if background {
            0.12 + noise() * 0.25
        } else {
            0.43 + noise() * 0.27
        };
        let radius = if near {
            51. + 23. * noise()
        } else if background {
            74. * ((i as f32 + noise()) / DUST as f32).sqrt()
        } else {
            73. * noise().sqrt()
        };
        let direction = Vec2::angled(i as f32 * 2.3999631 + 0.25 * noise());
        let seed = TAU * noise();
        let rate = if near { 0.37 + noise() * 0.42 } else { 0.06 + depth * 0.30 + 0.10 * noise() };
        let mut body = Point::new(direction * radius);
        body.v = perp(body.p) * rate;
        Self {
            body,
            depth,
            seed,
            rate,
            radius,
            width: if near {
                1.48 + noise() * 0.84
            } else if background {
                0.86 + noise() * 0.85
            } else {
                1.12 + noise() * 0.93
            },
            intensity: if near {
                0.62 + noise() * 0.29
            } else if background {
                0.16 + noise() * 0.21
            } else {
                0.35 + noise() * 0.25
            },
            mass: 0.65 + 0.95 * depth + noise() * 0.18,
            drag: 11.5 - 4.3 * depth + noise() * 1.8,
            near,
            accent: if near { i.is_multiple_of(3) } else { i.is_multiple_of(7) },
            economical: near || if background { i.is_multiple_of(3) } else { i.is_multiple_of(2) },
            trail: body.v * 0.049,
            previous_trail: body.v * 0.049,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Press,
    Seal,
    Break,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Wave {
    pub origin: Vec2,
    pub age: f32,
    pub kind: Kind,
}
impl Wave {
    pub fn radius(self) -> f32 {
        self.age
            * match self.kind {
                Kind::Press => 220.,
                Kind::Seal => 168.,
                Kind::Break => 205.,
            }
    }
    pub fn strength(self) -> f32 {
        let span = match self.kind {
            Kind::Break => 88.,
            _ => MASK + self.origin.length(),
        };
        let radius = self.radius();
        if self.kind == Kind::Press {
            // The far side of the button should still feel and show the crest.
            // Start the final fade only as it enters the feather of the mask.
            (1. - 0.43 * smooth(0., span, radius)) * (1. - smooth(span - 8., span + 9., radius))
        } else {
            1. - smooth(0.46 * span, span + 12., radius)
        }
    }
    fn push(self, p: Vec2) -> Vec2 {
        let r = p - self.origin;
        let r2 = r.length_sq();
        let radius = self.radius();
        if r2 > (radius + 12.).powi(2) || r2 < (radius - 12.).max(0.).powi(2) {
            return Vec2::ZERO;
        }
        let dist = r2.sqrt();
        let d = dist - radius;
        let force = match self.kind {
            Kind::Press => 1380.,
            Kind::Seal => 970.,
            Kind::Break => 1740.,
        };
        r * (weight(d * d, 12.) * force * self.strength() / dist.max(1.))
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Wake {
    pub p: Vec2,
    pub v: Vec2,
    pub intensity: f32,
}

#[derive(Clone, Copy, Default)]
struct Spring {
    x: f32,
    v: f32,
    prev: f32,
}
impl Spring {
    fn update(&mut self, goal: f32, mass: f32, k: f32, c: f32) {
        self.prev = self.x;
        self.v += ((goal - self.x) * k - self.v * c) / mass * STEP;
        self.x += self.v * STEP;
        if self.x.abs() < 0.0001 && self.v.abs() < 0.0005 && goal == 0. {
            self.x = 0.;
            self.v = 0.;
        }
    }
    fn at(self, t: f32) -> f32 {
        self.prev + (self.x - self.prev) * t
    }
}

#[derive(Default)]
pub(super) struct Water {
    pub waves: Vec<Wave>,
    pub wakes: [Wake; TRACK],
    wake_slot: usize,
    last_wake: Option<Vec2>,
    cursor: Option<Vec2>,
    cursor_v: Vec2,
    pub dent_point: Vec2,
    dent: Spring,
    swirl: f32,
    stretch: f32,
    pan: Point,
    steady: Vec2,
    lateral: Spring,
    focus: Spring,
    marks: [Spring; 3],
    time: f64,
    drift: Vec2,
    turn: Vec2,
    pub pressing: bool,
}

impl Water {
    fn trigger(&mut self, kind: Kind, origin: Vec2, bounce: f32) {
        if self.waves.len() == 3 {
            self.waves.remove(0);
        }
        let at = cap(origin, MASK - 0.8);
        self.waves.push(Wave { kind, origin: at, age: 0. });
        if kind == Kind::Press {
            self.dent_point = at;
            self.dent.v = (self.dent.v + 24. * bounce).min(30.);
        }
    }
    fn clear_forces(&mut self) {
        self.waves.clear();
        self.clear_pointer();
        self.steady = Vec2::ZERO;
        self.pan = Point::default();
        self.lateral = Spring::default();
        self.dent = Spring::default();
        self.marks = [Spring::default(); 3];
    }
    fn clear_pointer(&mut self) {
        self.cursor = None;
        self.cursor_v = Vec2::ZERO;
        self.last_wake = None;
        self.wakes.fill(Wake::default());
        self.pressing = false;
    }
    fn cursor_step(&mut self, cursor: Option<Vec2>, eco: bool) {
        let change = cursor.zip(self.cursor).map_or(Vec2::ZERO, |(q, p)| q - p);
        self.cursor_v += (cap(change / STEP, 820.) - self.cursor_v) * 0.32;
        self.cursor = cursor;
        for wake in &mut self.wakes {
            if wake.intensity > 0.02 {
                wake.p += wake.v * (STEP * 0.045);
                wake.intensity *= 0.941;
            } else {
                wake.intensity = 0.;
            }
        }
        let Some(p) = cursor else {
            self.last_wake = None;
            return;
        };
        let speed = self.cursor_v.length();
        if speed > 37. && change.length_sq() > 0.012 && self.last_wake.is_none_or(|last| (p - last).length_sq() > 11.) {
            self.wakes[self.wake_slot] = Wake { p, v: self.cursor_v, intensity: smooth(30., 440., speed) };
            self.wake_slot = (self.wake_slot + 1) % if eco { 6 } else { TRACK };
            self.last_wake = Some(p);
        }
    }
    fn step(&mut self, env: Motion, phase: Phase, s: &Settings) {
        self.time += STEP as f64;
        // Long, incommensurate phases are evaluated in f64. Local coordinates
        // stay small even after hours of idle animation.
        let wave = |rate: f64| (self.time * rate).sin() as f32;
        self.drift = vec2(wave(0.677), wave(0.517) + 0.4 * wave(1.323));
        self.turn = vec2(wave(0.311), wave(0.419));
        let (swirl, stretch) = match phase {
            Phase::Connecting => (1.32, 1.),
            Phase::Connected => (0.31, 0.42),
            Phase::Disconnecting => (-0.13, 0.02),
            Phase::Failed => (-0.18, 0.),
            Phase::Disconnected => (0., 0.),
        };
        self.swirl += (swirl - self.swirl) * (STEP * 4.2);
        self.stretch += (stretch - self.stretch) * (STEP * 5.4);
        self.focus.update(f32::from(env.focus), 1., 187., 26.);
        if !s.physics {
            return;
        }
        self.cursor_step(env.pointer, s.eco);
        for w in &mut self.waves {
            w.age += STEP
        }
        self.waves.retain(|w| w.strength() > 0.001);
        let held = env.held.is_some();
        if let Some(at) = env.held {
            self.dent_point = cap(at, MASK - 0.8);
        }
        if self.pressing && !held {
            self.dent.v -= 4.2 * s.bounce;
        }
        self.pressing = held;
        self.dent.update(f32::from(held) * 0.83, s.inertia, 410., 19.);
        // The native sample includes a constant-velocity component. Reject
        // that component so translation settles while the window keeps moving.
        let f = cap(env.force, 24.);
        self.steady += (f - self.steady) * (5.7 * STEP);
        let goal = cap((f - self.steady) * s.swing * 1.38, 19.);
        let follow = ((goal - self.pan.p) * 318. - self.pan.v * 20.) / s.inertia;
        self.pan.update(follow, 188., 16.);
        self.lateral.update(0., s.inertia, 158., 14.);
        for i in 0..3 {
            let p = vec2(-9. + 9. * i as f32, 64.);
            let mut wind = self.local(p) * 0.00225;
            if held {
                wind.y += weight((p - self.dent_point).length_sq(), 46.) * 1.1;
            }
            let mut target = wind.y + wind.x * (i as f32 - 1.) * 0.18;
            target += self.pan.p.y * 0.1 + self.pan.p.x * (i as f32 - 1.) * 0.044;
            target += self.lateral.x * (i as f32 - 1.) * 0.11;
            let stiffness = 362. + i as f32 * 23.;
            self.marks[i].update(
                target.clamp(-2.8, 2.8) * s.bounce,
                s.inertia * (0.82 + i as f32 * 0.13),
                stiffness,
                18.,
            );
        }
    }

    // A compactly supported displacement, plus the nearest moving part of
    // the wake. A pointer on the left has no direct force on the right.
    fn local(&self, pos: Vec2) -> Vec2 {
        let mut acc = Vec2::ZERO;
        if let Some(q) = self.cursor {
            let d = pos - q;
            let ds = d.length_sq();
            let reach = if self.pressing { 47. } else { 37. };
            if ds < reach * reach {
                let n = d / (ds + 1.6).sqrt();
                let w = weight(ds, reach);
                let carry = self.cursor_v;
                let push = if self.pressing { 1570. } else { 1080. };
                acc += (n * (push + carry.length() * 1.15) + carry * 1.12) * w;
            }
        }
        let mut blend = Vec2::ZERO;
        let mut mass = 0.;
        let mut peak = 0f32;
        for wake in &self.wakes {
            if wake.intensity <= 0.01 {
                continue;
            }
            let d = pos - wake.p;
            let w = weight(d.length_sq(), 34.) * wake.intensity;
            if w <= 0. {
                continue;
            }
            let normal = perp(wake.v.normalized());
            let side = normal.dot(d);
            let roll = perp(d) * (-side * 3.1).clamp(-39., 39.);
            let weight = w * w;
            blend += (wake.v * 1.05 + roll + normal * (side * 15.)) * weight;
            mass += weight;
            peak = peak.max(w);
        }
        // Blend adjacent contributions instead of abruptly selecting the
        // closest eddy when two footprints overlap.
        acc += blend * (peak / mass.max(0.0001));
        for &pulse in &self.waves {
            acc += pulse.push(pos);
        }
        cap(acc, 2730.)
    }
    fn flow(&self, p: Vec2) -> Vec2 {
        let m = self.turn;
        let x = p.x / 75.;
        let y = p.y / 75.;
        let vortices = vec2(2. * x * y * m.x + (x * x - y * y) * m.y, (y * y - x * x) * m.x + 2. * x * y * m.y);
        self.drift * 5.2 + vortices * 6.8 + perp(p) * (self.swirl + 0.075 * m.x)
    }
    pub fn glow(&self, t: f32) -> f32 {
        self.focus.at(t).clamp(0., 1.)
    }
    pub fn dimple(&self, t: f32) -> f32 {
        self.dent.at(t).clamp(-0.4, 1.3)
    }
    pub fn marks(&self, t: f32) -> [f32; 3] {
        self.marks.map(|sp| sp.at(t).clamp(-2.2, 2.2))
    }
    pub fn cycle(&self, speed: f32, offset: f32) -> f32 {
        (self.time * speed as f64 + offset as f64).sin() as f32
    }
}

#[derive(Clone, Copy)]
struct Lane {
    phase: f32,
    radius: f32,
    length: f32,
    rate: f32,
    width: f32,
}
const PATHS: [Lane; LANES] = [
    Lane { phase: -0.31, radius: 66., length: 55., rate: 0.61, width: 2.24 },
    Lane { phase: 1.04, radius: 71., length: 30., rate: 0.39, width: 1.53 },
    Lane { phase: 2.72, radius: 59., length: 44., rate: 0.72, width: 1.87 },
    Lane { phase: 4.44, radius: 73., length: 61., rate: 0.47, width: 1.52 },
    Lane { phase: 5.22, radius: 56., length: 24., rate: 0.52, width: 1.19 },
];

pub(super) struct Ribbon {
    pub knots: [Point; JOINTS],
    pub width: f32,
    pub seed: f32,
    pub accent: bool,
    lane: Lane,
    angle: f64,
    pub spacing: f32,
}
impl Ribbon {
    fn new(index: usize) -> Self {
        let lane = PATHS[index];
        let spacing = lane.length / (JOINTS - 1) as f32;
        let knots = std::array::from_fn(|j| {
            let p = Vec2::angled(lane.phase - j as f32 * spacing / lane.radius) * lane.radius;
            let mut k = Point::new(p);
            k.v = perp(p) * lane.rate;
            k
        });
        Self {
            knots,
            width: lane.width,
            seed: lane.phase,
            accent: matches!(index, 0 | 3),
            lane,
            angle: lane.phase as f64,
            spacing,
        }
    }
    fn step(&mut self, water: &Water, s: &Settings, id: usize) {
        let lane = self.lane;
        let time = water.time;
        let tempo = water.cycle(0.61 + id as f32 * 0.047, self.seed * 1.7);
        let speed = lane.rate * (1. + 0.26 * tempo) + water.swirl * (0.62 + id as f32 * 0.036);
        self.angle = (self.angle + speed as f64 * STEP as f64).rem_euclid(std::f64::consts::TAU);
        let wobble = (time * 1.18 + id as f64 * 4.32).sin() as f32;
        let normal = Vec2::angled(self.angle as f32);
        let mut guide = normal * (lane.radius + 3.45 * wobble + 2.6 * tempo);
        if id == 2 {
            // A flattened segment steers the leading end behind the emblem.
            // No layer swap or disappearance of the rest of the chain.
            let axis = vec2(0.42, 0.9075);
            let across = smooth(0.20, 0.98, water.cycle(0.553, -1.23));
            guide -= axis * (guide.dot(axis) * across * 0.94);
        }
        let inertia = s.inertia;
        let offset = water.pan.p * (0.45 + lane.width * 0.18) + vec2(water.lateral.x, 0.) * (0.55 + id as f32 * 0.115);
        guide = cap(guide + offset, 74.9);
        let old = self.knots;
        let pull = water.stretch + f32::from(water.pressing) * 0.4;
        self.spacing = lane.length * (1. + 0.21 * pull) / (JOINTS - 1) as f32;
        for (i, k) in self.knots.iter_mut().enumerate() {
            let xy = k.p;
            let f = i as f32 / (JOINTS - 1) as f32;
            let local = water.local(xy) * (0.97 + 0.27 * f);
            let accel = if i == 0 {
                // Only the leader follows the moving guide. Its tangential
                // feed-forward prevents lag building up during acceleration.
                (guide - xy) * 121. + (perp(guide) * speed - k.v) * 18. + water.flow(xy) * 2.1 + local * 2.7
            } else {
                let ahead = old[i - 1];
                let lane_speed = perp(xy) * lane.rate;
                let stream = water.flow(xy) + lane_speed;
                let curve = if let Some(back) = old.get(i + 1) {
                    (ahead.p + back.p - 2. * xy) * (515. + pull * 280.)
                } else {
                    (2. * ahead.p - old[i - 2].p - xy) * 140.
                };
                let follow = (ahead.v - k.v) * (10. - f * 2.);
                let normal = xy.normalized();
                let drift = normal * ((lane.radius - xy.length()) * (5.2 + pull * 1.9));
                curve
                    + follow
                    + (stream - k.v) * 4.
                    + drift
                    + local * 1.6
                    + vec2(water.lateral.x * 20., 0.)
                    + water.pan.v * (1.9 + f)
            };
            k.update(cap(accel, 5800.) / inertia, 231., 76.);
        }
        // Alternating constraints distribute tension from the held tip to
        // the free end. Reconstruct velocities from corrected displacements.
        for pass in 0..6 {
            // Project only excessive curvature. Ordinary bends are handled by
            // the elastic term above, so a moving tail retains its momentum.
            if pass < 4 {
                for i in 1..JOINTS - 1 {
                    let bend = (self.knots[i - 1].p + self.knots[i + 1].p) * 0.5 - self.knots[i].p;
                    let limit = self.spacing * 0.17;
                    if bend.length_sq() > limit * limit {
                        let shift = bend * (0.39 * (1. - limit / bend.length()));
                        self.knots[i].p += shift;
                        self.knots[i - 1].p -= shift * 0.36;
                        self.knots[i + 1].p -= shift * 0.36;
                    }
                }
            }
            for j in 1..JOINTS {
                let i = if pass % 2 == 0 { j } else { JOINTS - j };
                let delta = self.knots[i].p - self.knots[i - 1].p;
                let length = delta.length();
                let correction = if length > 0.001 {
                    delta * ((length - self.spacing) / length)
                } else {
                    perp(normal) * self.spacing
                };
                let share = if i == 1 { 0.12 } else { 0.46 };
                self.knots[i - 1].p += correction * share;
                self.knots[i].p -= correction * (1. - share);
            }
            for k in &mut self.knots {
                k.p = cap(k.p, 76.);
            }
        }
        for k in &mut self.knots {
            k.v = cap((k.p - k.prev) / STEP, 240.);
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Bend {
    p: Vec2,
    v: Vec2,
    strength: f32,
}
const MAX_BENDS: usize = LANES * 4;
#[derive(Default)]
struct Bends {
    samples: [Bend; MAX_BENDS],
    count: usize,
}
impl Bends {
    fn note(&mut self, line: &Ribbon) {
        for i in [2, 5, 8, 11] {
            let k = line.knots[i];
            let curve = line.knots[i - 2].p + line.knots[i + 2].p - 2. * k.p;
            let strength = smooth(0.10, 1.45, curve.length() / line.spacing);
            if strength > 0.01 {
                self.samples[self.count] = Bend { p: k.p, v: k.v, strength };
                self.count += 1;
            }
        }
    }
    fn carry(&self, point: Point) -> Vec2 {
        let mut sum = Vec2::ZERO;
        for b in &self.samples[..self.count] {
            let w = weight((point.p - b.p).length_sq(), 15.5) * b.strength;
            sum += (b.v - point.v) * w;
        }
        cap(sum * 4.9, 590.)
    }
}

impl Mote {
    fn step(&mut self, water: &Water, bends: &Bends, inertia: f32) {
        let p = self.body.p;
        let dist = p.length();
        let outward = if dist > 0.01 { p / dist } else { Vec2::angled(self.seed) };
        let wobble = water.cycle(0.59 + self.seed * 0.041, self.seed * 1.53);
        let lane = self.radius + wobble * (3.6 + self.depth * 3.8);
        let orbit = perp(p) * self.rate * (1. + 0.24 * wobble);
        let flow = water.flow(p) * (0.42 + 0.54 * self.depth);
        let drift = vec2(water.cycle(0.51, self.seed), water.cycle(0.413, self.seed * 1.72)) * 4.8;
        let target = orbit + flow + drift + outward * ((lane - dist) * if self.near { 1.18 } else { 0.65 });
        let dx = water.pan.p - water.pan.prev;
        let influence = self.depth * self.depth;
        let push = water.local(p) * (0.72 + 1.48 * influence);
        let shift = vec2(water.lateral.x * 17., 0.) * (0.48 + self.depth);
        self.body.p += dx * (0.11 + 0.95 * influence);
        let acc = (target - self.body.v) * self.drag + push + bends.carry(self.body) * (0.4 + self.depth) + shift;
        self.body.update(acc / (self.mass * inertia), 208., 77.);
        self.body.prev = p;
        self.previous_trail = self.trail;
        let speed = self.body.v.length();
        let duration = if self.near { 0.064 } else { 0.021 };
        let tail = cap(self.body.v * (duration * (0.5 + smooth(0., 111., speed))), if self.near { 15. } else { 5. });
        self.trail += (tail - self.trail) * 0.203;
    }
}

pub(super) struct Simulation {
    pub motes: [Mote; COUNT],
    pub ribbons: [Ribbon; LANES],
    pub water: Water,
    pub mix: f32,
    pub eco: bool,
    pub focused: bool,
    pub reduced: bool,
    pub physics: bool,
    sample: Motion,
    remainder: f64,
    pub ticks: u64,
}

impl Default for Simulation {
    fn default() -> Self {
        // A reproducible distribution, independent of OS, display and clocks.
        let mut seed = 0x5d1e_8fa3u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / 16_777_216.
        };
        Self {
            motes: std::array::from_fn(|i| Mote::new(i, &mut random)),
            ribbons: std::array::from_fn(Ribbon::new),
            water: Water::default(),
            mix: 1.,
            eco: false,
            focused: false,
            reduced: false,
            physics: true,
            sample: Motion::default(),
            remainder: 0.,
            ticks: 0,
        }
    }
}

impl Simulation {
    pub fn suspend(&mut self) {
        self.sample = Motion::default();
        self.remainder = 0.;
        self.water.clear_forces();
        self.water.focus = Spring::default();
        self.focused = false;
    }
    pub fn reset_pointer(&mut self) {
        self.sample.pointer = None;
        self.sample.held = None;
        self.sample.force = Vec2::ZERO;
        self.water.clear_pointer();
        self.water.steady = Vec2::ZERO;
    }
    pub fn settings(&mut self, s: &Settings) {
        if self.reduced != s.reduced || self.physics != s.physics {
            // A frozen presentation is never a queue of deferred impulses.
            self.remainder = 0.;
            self.sample = Motion::default();
            if !s.reduced {
                self.water.clear_forces();
            }
        }
        self.reduced = s.reduced;
        self.physics = s.physics;
        if !self.reduced {
            self.eco = s.eco;
        }
    }
    pub fn pulse(&mut self, kind: Kind, at: Vec2, s: &Settings) {
        if s.motion() {
            self.water.trigger(kind, at, s.bounce);
        }
    }
    pub fn nudge(&mut self, direction: f32, s: &Settings) {
        if s.motion() {
            self.water.lateral.v = (self.water.lateral.v + direction * 103. * s.bounce).clamp(-156., 156.);
        }
    }
    pub fn offsets(&self) -> [f32; 3] {
        if self.physics { self.water.marks(self.mix) } else { [0.; 3] }
    }
    pub fn visible_motes(&self) -> impl Iterator<Item = &Mote> {
        self.motes.iter().filter(|m| !self.eco || m.economical)
    }
    pub fn advance(&mut self, dt: f32, mut motion: Motion, phase: Phase, s: &Settings) {
        self.settings(s);
        self.focused = motion.focus;
        if s.reduced {
            return;
        }
        if !(0.0..=0.20).contains(&dt) {
            self.suspend();
            return;
        }
        if !s.physics {
            motion.pointer = None;
            motion.held = None;
            motion.force = Vec2::ZERO;
        }
        // Keep substep input on the same timeline at 30, 60 and 120 fps.
        let duration = f64::from(dt.min(0.1)) * f64::from(s.speed);
        if duration <= 0. {
            return;
        }
        let old = self.sample;
        self.sample = motion;
        let mut offset = 1. / HZ - self.remainder;
        self.remainder += duration;
        while self.remainder + 1e-10 >= 1. / HZ {
            let f = (offset / duration).clamp(0., 1.) as f32;
            let position = match (old.pointer, motion.pointer) {
                (Some(a), Some(b)) => Some(a + (b - a) * f),
                _ => motion.pointer,
            };
            let force = old.force + (motion.force - old.force) * f;
            // Canonicalise resampled inputs below the pixel scale. A few
            // ulps of interpolation error must not choose a different side
            // of a moving contact in a many-joint constraint solve.
            let fixed = |v: Vec2| vec2((v.x * 256.).round(), (v.y * 256.).round()) / 256.;
            let sample = Motion { pointer: position.map(fixed), force: fixed(force), ..motion };
            self.water.step(sample, phase, s);
            let mut bends = Bends::default();
            for (i, r) in self.ribbons.iter_mut().enumerate() {
                r.step(&self.water, s, i);
                if s.physics {
                    bends.note(r);
                }
            }
            for particle in &mut self.motes {
                if !self.eco || particle.economical {
                    particle.step(&self.water, &bends, s.inertia);
                }
            }
            self.remainder -= 1. / HZ;
            offset += 1. / HZ;
            self.ticks = self.ticks.wrapping_add(1);
        }
        self.mix = (self.remainder * HZ).clamp(0., 1.) as f32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stopped_window_overshoots_but_a_steady_drag_settles() {
        let mut sim = Simulation::default();
        let s = Settings::default();
        let mut low = 0f32;
        let mut high = 0f32;
        let mut cruise = 0.;
        let mut crossing = false;
        for i in 0..320 {
            let force = match i {
                0..=4 => -20.,
                5..=145 => -4.1,
                146..=150 => 16.,
                _ => 0.,
            };
            let m = Motion { force: vec2(force, 0.), ..Default::default() };
            sim.advance(STEP, m, Phase::Disconnected, &s);
            let d = sim.water.pan.p.x;
            if i < 32 {
                low = low.min(d);
            }
            if i == 145 {
                cruise = d;
            }
            if i > 145 {
                high = high.max(d);
            }
            if i > 163 && d < -0.02 {
                crossing = true;
            }
        }
        let end = sim.water.pan.p.x;
        println!("window_start={low:.4} cruise={cruise:.4} braking={high:.4} end={end:.4}");
        assert!(low < -3. && high > 3. && crossing);
        assert!(cruise.abs() < 0.08 && end.abs() < 0.05);
    }
    #[test]
    fn local_interaction_is_directional_and_the_shock_reaches_the_opposite_edge() {
        let mut water = Water { cursor: Some(vec2(-53., 1.)), ..Default::default() };
        assert!(water.local(vec2(-46., 1.)).x > 400.);
        assert_eq!(water.local(vec2(53., 1.)), Vec2::ZERO);
        water.cursor_v = vec2(360., 0.);
        let forward = water.local(vec2(-53., 14.));
        water.cursor_v.x = -360.;
        let reverse = water.local(vec2(-53., 14.));
        assert!(forward.x > 100. && reverse.x < -100.);
        water.clear_pointer();
        let mut wave = Wave { origin: vec2(-80., 0.), age: 0., kind: Kind::Press };
        let remote = vec2(74., 0.);
        let mut peak = 0f32;
        let mut at = 0;
        for tick in 0..120 {
            wave.age = tick as f32 * STEP;
            let response = wave.push(remote);
            if tick < 74 {
                assert_eq!(response, Vec2::ZERO);
            }
            if response.x > peak {
                peak = response.x;
                at = tick;
            }
        }
        println!("edge_wave_arrival_ms={:.1} remote_acceleration_peak={peak:.2}", at as f32 * 1000. / 120.);
        assert!((78..=89).contains(&at) && peak > 40.);
        assert_eq!(wave.push(remote), Vec2::ZERO);
        wave.age = 154. / 220.;
        assert!(wave.strength() > 0.50, "visibly reaches the opposite side");
    }
    #[test]
    fn a_bend_entrains_only_nearby_particles() {
        let mut ribbon = Ribbon::new(1);
        let mut bends = Bends::default();
        let p = ribbon.knots[5].p;
        ribbon.knots[5].p += vec2(4., 2.);
        ribbon.knots[5].v = vec2(72., 20.);
        bends.note(&ribbon);
        assert!(bends.carry(Point::new(p)).x > 30.);
        assert_eq!(bends.carry(Point::new(-p)), Vec2::ZERO);
    }
    #[test]
    fn held_pointer_makes_room_then_releases_the_flow() {
        let mut sim = Simulation::default();
        let mut quiet = Simulation::default();
        let settings = Settings::default();
        let pos = vec2(-60., 0.);
        let mut separation = 0f32;
        let mut free = 0;
        let mut returning = 0;
        for tick in 0..480 {
            let touching = tick < 180;
            let input =
                Motion { pointer: touching.then_some(pos), held: touching.then_some(pos), ..Default::default() };
            sim.advance(STEP, input, Phase::Disconnected, &settings);
            quiet.advance(STEP, Motion::default(), Phase::Disconnected, &settings);
            if tick == 30 {
                let mut count = 0;
                for (p, q) in sim.motes.iter().zip(&quiet.motes) {
                    let d = (q.body.p - pos).length();
                    if d < 27. {
                        separation += (p.body.p - q.body.p).length();
                        count += 1;
                    }
                    if d > 113. {
                        assert!((p.body.p - q.body.p).length() < 0.12);
                    }
                }
                separation /= count.max(1) as f32;
            }
            let empty = sim.motes.iter().all(|m| (m.body.p - pos).length() > 12.);
            if (90..180).contains(&tick) && empty {
                free += 1;
            }
            if tick > 245 && !empty {
                returning += 1;
            }
        }
        println!("near_mean_displacement={separation:.3} hole_frames={free}/90 refill_frames={returning}/234");
        assert!(free >= 76 && returning >= 28 && separation > 4.);
    }
}
