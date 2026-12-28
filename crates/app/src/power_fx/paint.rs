//! One translucent triangle mesh, in the same wgpu pass as the dial.
//! Feather and glow are mesh vertices too. Since the disc is convex, keeping
//! every vertex inside it also bounds every interpolated fragment.
use super::model::{JOINTS, Kind, MASK, Mote, Ribbon, Simulation, cap, smooth};
use crate::{
    art::Canvas,
    theme::{Ink, LIME, ORANGE, PURE, RED, alpha, rgb},
};
use eframe::egui::{Mesh, Pos2, Vec2, vec2};
use std::f32::consts::TAU;
use zzzvpn_core::ipc::Phase;

const SILVER: Ink = rgb(0xd7dce5);
const PEARL: Ink = rgb(0xb9c0cf);
const DARK: Ink = rgb(0x08080d);

struct Disc {
    mesh: Mesh,
    center: Pos2,
    k: f32,
    phase: Phase,
}
impl Disc {
    fn new(center: Pos2, k: f32, phase: Phase, eco: bool) -> Self {
        let mut mesh = Mesh::default();
        mesh.vertices.reserve(if eco { 890 } else { 2100 });
        mesh.indices.reserve(if eco { 3600 } else { 9100 });
        Self { mesh, center, k, phase }
    }
    fn vertex(&mut self, local: Vec2, ink: Ink, opacity: f32) {
        let radius2 = local.length_sq();
        let opacity = if radius2 > 73. * 73. { opacity * (1. - smooth(73., 80.9, radius2.sqrt())) } else { opacity };
        let behind_marks = (1. - smooth(12., 23., local.x.abs())) * (1. - smooth(4., 12., (local.y - 64.).abs()));
        let mut gain = (1. - 0.89 * behind_marks) * opacity;
        if self.phase == Phase::Failed && radius2 < 52. * 52. {
            gain *= 0.12 + 0.88 * smooth(38., 52., radius2.sqrt());
        }
        let p = cap(local, MASK - 0.09);
        self.mesh.colored_vertex(self.center + p * self.k, alpha(ink, gain.clamp(0., 1.)));
    }
    fn strip(&mut self, start: u32, n: u32) {
        for i in start..start + n - 1 {
            self.mesh.add_triangle(i - n, i, i + 1);
            self.mesh.add_triangle(i - n, i + 1, i + 1 - n);
        }
    }
    fn dot(&mut self, center: Vec2, r: f32, c: Ink, opacity: f32) {
        // A feathered octagon (one opaque vertex), no square sprite corners.
        const OCT: [Vec2; 8] = [
            vec2(1., 0.),
            vec2(0.707, 0.707),
            vec2(0., 1.),
            vec2(-0.707, 0.707),
            vec2(-1., 0.),
            vec2(-0.707, -0.707),
            vec2(0., -1.),
            vec2(0.707, -0.707),
        ];
        let base = self.mesh.vertices.len() as u32;
        self.vertex(center, c, opacity);
        for (i, n) in OCT.iter().enumerate() {
            self.vertex(center + *n * r, c, 0.);
            self.mesh.add_triangle(base, base + 1 + i as u32, base + 1 + ((i as u32 + 1) & 7));
        }
    }
    fn dash(&mut self, tip: Vec2, tail: Vec2, r: f32, c: Ink, opacity: f32) {
        let axis = tip - tail;
        if axis.length_sq() < 0.18 {
            return;
        }
        let tangent = axis.normalized();
        let normal = vec2(-tangent.y, tangent.x);
        for (i, (p, width, intensity)) in
            [(tail, 0.17, 0.01), (tail + axis * 0.68, 0.85, 0.69), (tip, 1., 1.), (tip + tangent * r, 0.72, 0.)]
                .into_iter()
                .enumerate()
        {
            let v = self.mesh.vertices.len() as u32;
            let n = normal * (r * width);
            self.vertex(p + n, c, 0.);
            self.vertex(p, c, intensity * opacity);
            self.vertex(p - n, c, 0.);
            if i > 0 {
                self.strip(v, 3);
            }
        }
    }
    fn tone(&self, accent: bool) -> Ink {
        if !accent {
            return SILVER;
        }
        match self.phase {
            Phase::Connecting | Phase::Disconnecting => ORANGE,
            Phase::Connected => LIME,
            Phase::Failed => RED,
            Phase::Disconnected => PURE,
        }
    }
    fn mote(&mut self, fx: &Simulation, m: &Mote) {
        let pos = m.body.at(fx.mix);
        let c = if m.depth < 0.37 && !m.accent { PEARL } else { self.tone(m.accent) };
        let shimmer = fx.water.cycle(0.88 + m.depth * 0.43, m.seed);
        let intensity = m.intensity * (0.91 + 0.09 * shimmer);
        let width = m.width.max(0.96 / self.k.max(0.84));
        if m.near {
            let history = m.previous_trail + (m.trail - m.previous_trail) * fx.mix;
            let tail = pos - history * if fx.eco { 0.62 } else { 1. };
            if !fx.eco {
                self.dash(pos, tail, width * 1.94, c, intensity * 0.21);
            }
            self.dash(pos, tail, width * 0.78, c, intensity);
            self.dot(pos, width * 0.82, c, intensity);
        } else {
            if !fx.eco && m.depth > 0.42 && m.trail.length_sq() > 3.5 {
                self.dash(pos, pos - m.trail, width * 0.92, c, intensity * 0.73);
            }
            self.dot(pos, width, c, intensity);
        }
    }
    fn ribbon(&mut self, fx: &Simulation, r: &Ribbon) {
        let pts = r.knots.map(|k| k.at(fx.mix));
        let color = self.tone(r.accent);
        let opacity = if r.accent {
            0.80
        } else if r.width < 1.3 {
            0.39
        } else {
            0.58
        };
        let lift = fx.water.cycle(0.92, r.seed) * 0.07;
        let stride = if fx.eco { 2 } else { 1 };
        for i in (0..JOINTS).step_by(stride) {
            let t = i as f32 / (JOINTS - 1) as f32;
            let tangent = (pts[(i + 1).min(JOINTS - 1)] - pts[i.saturating_sub(1)]).normalized();
            let normal = vec2(-tangent.y, tangent.x);
            let mut p = pts[i];
            let taper = (1. - t).sqrt() * (0.79 + 0.21 * smooth(0., 0.12, t));
            let w = (0.5 * r.width * taper).max(0.10);
            let bright = opacity * (0.52 + 0.48 * taper + lift) * (1. - smooth(0.67, 1., t));
            let first = self.mesh.vertices.len() as u32;
            let edge = |offset: f32| normal * offset + tangent * (if i == 0 { offset * 0.56 } else { 0. });
            if fx.eco {
                self.vertex(p + edge(w + 0.53), color, 0.);
                self.vertex(p, color, bright);
                self.vertex(p - edge(w + 0.53), color, 0.);
                if i > 0 {
                    self.strip(first, 3);
                }
            } else {
                let feather = 0.56 / self.k.max(0.68);
                // Diffuse shoulders, tapered bright spine and sharp oblique tip.
                let shoulder = w + feather;
                let half = (w - 0.46 * feather).max(0.05);
                p += normal * 0.06;
                for (offset, gain) in [
                    (-shoulder - 2.55, 0.),
                    (-shoulder, 0.14),
                    (-half, 0.78),
                    (half, 1.),
                    (shoulder, 0.13),
                    (shoulder + 2.55, 0.),
                ] {
                    self.vertex(p + edge(offset), color, gain * bright);
                }
                if i > 0 {
                    self.strip(first, 6);
                }
            }
        }
        if !fx.eco {
            self.dot(pts[0], r.width * 2.9, color, opacity * 0.19);
            self.dot(pts[0], r.width * 0.8, self.tone(r.accent), opacity * 0.77);
        }
    }
    fn ripple(&mut self, center: Vec2, r: f32, c: Ink, opacity: f32, soft: f32, eco: bool) {
        if opacity < 0.003 || r <= 0.01 {
            return;
        }
        let segments = (r * if eco { 0.78 } else { 1.4 }).clamp(28., 188.) as usize;
        let increment = Vec2::angled(TAU / segments as f32);
        let mut n = Vec2::X;
        let mut last = false;
        for i in 0..=segments {
            if i == segments {
                n = Vec2::X;
            }
            let p = center + n * r;
            if p.length_sq() > (MASK + soft + 10.).powi(2) {
                last = false;
            } else {
                let base = self.mesh.vertices.len() as u32;
                for (dist, light) in [(-soft * 1.7, 0.), (-1.35, 0.17), (0., 1.), (1.05, 0.22), (soft, 0.)] {
                    self.vertex(center + n * (r + dist).max(0.), c, opacity * light);
                }
                if last {
                    self.strip(base, 5);
                }
                last = true;
            }
            n = vec2(n.x * increment.x - n.y * increment.y, n.y * increment.x + n.x * increment.y);
        }
    }
    fn surface(&mut self, fx: &Simulation) {
        let light = self.tone(true);
        let flow = &fx.water;
        if !fx.eco {
            for w in &flow.wakes {
                if w.intensity > 0.075 {
                    self.dash(w.p, w.p - w.v * 0.010, 1.3, light, 0.23 * w.intensity);
                }
            }
        }
        let dimple = flow.dimple(fx.mix);
        if dimple.abs() > 0.012 {
            let at = flow.dent_point;
            self.dot(at, 20., DARK, dimple.max(0.) * 0.82);
            self.ripple(at + vec2(0., 2.7 * dimple), 13. - 1.4 * dimple, light, 0.31 * dimple.abs(), 4., fx.eco);
        }
        for &wave in &flow.waves {
            let strength = match wave.kind {
                Kind::Press => 0.73,
                Kind::Seal => 0.74,
                Kind::Break => 0.55,
            };
            self.ripple(wave.origin, wave.radius(), light, strength * wave.strength(), 6., fx.eco);
        }
        let focus = if fx.reduced || !fx.physics { f32::from(fx.focused) } else { flow.glow(fx.mix) };
        self.ripple(Vec2::ZERO, 75.2, light, focus * 0.99, 4., fx.eco);
    }
}
impl Simulation {
    pub fn mesh(&self, center: Pos2, k: f32, phase: Phase) -> Mesh {
        let mut d = Disc::new(center, k, phase, self.eco);
        for m in self.visible_motes().filter(|m| !m.near) {
            d.mote(self, m);
        }
        for line in &self.ribbons {
            d.ribbon(self, line);
        }
        for m in self.visible_motes().filter(|m| m.near) {
            d.mote(self, m);
        }
        d.surface(self);
        d.mesh
    }
    pub fn paint(&self, d: &Canvas, phase: Phase) {
        if d.k > 0. && d.p.clip_rect().intersects(d.rect(-MASK, -MASK, 2. * MASK, 2. * MASK)) {
            d.p.add(self.mesh(d.o, d.k, phase));
        }
    }
}
