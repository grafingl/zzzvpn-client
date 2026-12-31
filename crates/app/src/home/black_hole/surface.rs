//! Coloured meshes for the two feeds and a small, local falloff at the rim.
//! Positions are in switch-height units. Nothing here participates in input.
use super::{
    Arm, Band, Flow, HALF, YELLOW, bezier, fill,
    idle::{Current, Frame, Grain},
    smooth, stream,
};
use crate::{
    art::Canvas,
    theme::{Ink, alpha, rgb},
};
use eframe::egui::{Color32, Pos2, Shape, Stroke, Vec2, epaint::Mesh};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// Shared tessellation for both flat bands and curved colour fields. A
/// column of interior samples can carry the dye into a bend; the outer
/// vertices always cover just one physical pixel of antialiasing.
pub(super) fn shade<const SUB: usize>(d: &Canvas, rows: impl Iterator<Item = Band>, pigment: impl Fn(f32, f32) -> Ink) {
    let stride = SUB + 3;
    let half = 0.5 / (d.p.ctx().pixels_per_point() * d.k);
    let mut m = Mesh::default();
    let count = rows.size_hint().0;
    m.vertices.reserve(count * stride);
    m.indices.reserve(6 * count * (stride - 1));
    for b in rows {
        let at = m.vertices.len() as u32;
        let h = (0.5 * b.height()).max(0.);
        let inset = half.min(h);
        m.colored_vertex(d.xy(b.x, b.top - half), Color32::TRANSPARENT);
        for j in 0..=SUB {
            let y = b.top + inset + 2. * (h - inset) * j as f32 / SUB as f32;
            let col = pigment(b.x, y);
            m.colored_vertex(d.xy(b.x, y), if h < half { alpha(col, h / half) } else { col });
        }
        m.colored_vertex(d.xy(b.x, b.bottom + half), Color32::TRANSPARENT);
        stitch(&mut m, at, stride as u32);
    }
    d.p.add(Shape::mesh(m));
}

pub(super) fn plate(d: &Canvas, s: Flow, a: Arm, c: Current) {
    let sign = a.sign;
    let columns = (0..=108).map(|i| {
        let x = (HALF - 0.5) * i as f32 / 108.;
        // The graphite surface contracts at its own inlet, even when
        // all dust is disabled. Outside the throat the edge stays fixed.
        let tension = (1. - smooth((x - 0.4) / 1.01)) * (0.07 + 0.22 * c.pressure) * f32::from(s.pose.live);
        let y = sign * tension * 0.52;
        Band::new(sign * x, -0.5 + tension + y, 0.5 - tension + y)
    });
    let edge = (1..=24).map(|i| {
        let a = i as f32 / 24. * FRAC_PI_2;
        Band::new(sign * (HALF - 0.5 + 0.5 * a.sin()), -0.5 * a.cos(), 0.5 * a.cos())
    });
    shade::<20>(d, columns.chain(edge), |x, y| c.paint(x.abs(), y, false, d.c.light));
    if a.open < 0.0001 {
        return;
    }
    let h = a.open * 0.5;
    let from = s.wing(a, 1.);
    let wing = (0..=28).map(|i| s.wing(a, i as f32 / 28.));
    let span = (a.end - h - a.join).max(0.);
    let n = (span * 22.).ceil().max(1.) as usize;
    let stretch = (1..=n).map(|j| {
        let x = a.sign * (a.join + span * j as f32 / n as f32);
        Band::new(x, from.top, from.bottom)
    });
    let end = (1..=24).map(|j| {
        let angle = j as f32 / 24. * FRAC_PI_2;
        let x = a.sign * (a.end - h + h * angle.sin());
        Band::new(x, from.top * angle.cos(), from.bottom * angle.cos())
    });
    shade::<20>(d, wing.chain(stretch).chain(end), |x, y| c.paint(x.abs(), y, true, d.c.light));
}

fn stitch(m: &mut Mesh, start: u32, stride: u32) {
    if start == 0 {
        return;
    }
    for j in 0..stride - 1 {
        let p = start + j;
        m.add_triangle(p - stride, p + 1 - stride, p);
        m.add_triangle(p, p + 1 - stride, p + 1);
    }
}

/// Golden light only on the short shoulder outside the engraved arc.
/// The opaque core is composited after the light.
pub(super) fn glow(d: &Canvas, s: Flow, path: &[Pos2]) {
    let mut m = Mesh::default();
    let center = d.o + s.pose.disk * d.k;
    m.vertices.reserve((path.len() + 1) * 4);
    m.indices.reserve(path.len() * 18);
    for &p in path.iter().chain(path.first()) {
        let n = (p - center).normalized();
        let k = usize::from(n.x >= 0.);
        let side = s.pose.load[k];
        let strong = 0.37 + 0.15 * side + 0.18 * s.pose.boost;
        let gain = strong * (0.50 + 0.50 * (0.5 - 0.5 * n.y)) * (1. - 0.66 * s.arms[k].open * n.x.abs());
        let index = m.vertices.len() as u32;
        for (off, power) in [(0., 1.), (0.027, 0.55), (0.059, 0.17), (0.106, 0.)] {
            m.colored_vertex(p + n * (off * d.k), alpha(rgb(0xffc127), gain * power));
        }
        stitch(&mut m, index, 4);
    }
    d.p.add(Shape::mesh(m));
}

fn bloom(d: &Canvas, center: Vec2, r: f32, gain: f32) {
    if gain < 0.005 {
        return;
    }
    let mut m = Mesh::default();
    for i in 0..=16 {
        let n = Vec2::angled(TAU * i as f32 / 16.);
        let index = m.vertices.len() as u32;
        for (distance, col) in
            [(0., alpha(rgb(0xffffcc), gain)), (0.35, alpha(rgb(0xffd54e), gain * 0.38)), (1., Color32::TRANSPARENT)]
        {
            let q = center + n * (distance * r);
            m.colored_vertex(d.xy(q.x, q.y), col);
        }
        stitch(&mut m, index, 3);
    }
    d.p.add(Shape::mesh(m));
}

pub(super) fn impact(d: &Canvas, s: Flow, idle: &Frame, side: usize) {
    if !idle.dust {
        return;
    }
    for hit in idle.hits.iter().filter(|h| h.spark.side == side && h.energy > 0.) {
        let t = hit.age;
        let power = hit.energy * (1. - smooth(t / 0.385)) * (0.66 + 0.34 * smooth(t / 0.035));
        // Follow the particle's own point of contact after it vanishes.
        let at = hit.spark.point(s, 1. - 0.045 / hit.spark.life);
        bloom(d, at, 0.105, power * 0.78);
    }
}

/// The far particles pass under the arc. Near grains are drawn on their
/// own surface before the core or just over the leading edge of the ribbon.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Layer {
    Back,
    Upper,
    Front,
}

fn grain_ink(light: bool, s: Flow, g: Grain, p: Vec2) -> Ink {
    let a = s.arms[g.side];
    let x = p.x.abs();
    let on_plate = smooth((a.limit(p.y) - x + 0.039) / 0.078);
    // Silver on the cut-out until it reaches the actual yellow arc. On
    // the other side the foreground ribbon itself defines the change.
    let gold = if g.side == 0 {
        let q = p - s.pose.disk;
        let n = q.normalized();
        let rim = super::limb(s, n, 0.);
        let arc = smooth(0.5 + (rim.length() - q.length()) / 0.06);
        let fade = smooth((x - 0.79) / 0.22);
        arc + (on_plate - arc) * fade
    } else {
        let b = stream(s, p.x);
        let inner = smooth(0.5 + (p.y - b.top).min(b.bottom - p.y) / 0.04);
        let fade = smooth((x - 0.65) / 0.42);
        inner + (on_plate - inner) * fade
    };
    let graphite = if light { rgb(0x5d576a) } else { rgb(0xe4e1eb) };
    let chosen = if g.spark { rgb(0xffffef) } else { rgb(0x30200c) };
    let body = graphite.lerp_to_gamma(chosen, gold);
    if g.side == 1 && x < 1.38 {
        // A foreground shard can fully occlude the narrowest part. Let it
        // catch the strip's amber light on approach, including its short tail.
        let band = stream(s, p.x);
        let margin = (p.y - band.top).min(band.bottom - p.y);
        let shoulder = 1. - smooth((x - 1.0) / 0.38);
        let narrow = 1. - smooth((band.height() - 0.14) / 0.15);
        let reflection = if g.spark { rgb(0xfff699) } else { rgb(0xffcd39) };
        body.lerp_to_gamma(reflection, shoulder * narrow * smooth((margin + 0.085) / 0.075))
    } else {
        body
    }
}

pub(super) fn dust(d: &Canvas, s: Flow, idle: &Frame, layer: Layer) {
    if !idle.dust {
        return;
    }
    for &g in &idle.grains {
        let plane = if g.depth < 0.49 && !g.spark {
            Layer::Back
        } else if g.side == 0 {
            Layer::Upper
        } else {
            Layer::Front
        };
        if layer != plane {
            continue;
        }
        let p = g.point(s, g.progress);
        let opacity = g.alpha(p);
        if opacity < 0.035 {
            continue;
        }
        let near = 1. - smooth((p.x.abs() - 0.45) / 1.26);
        let pixel = 1. / (d.p.ctx().pixels_per_point() * d.k);
        let size = (0.010 + 0.017 * g.depth + if g.spark { 0.005 } else { 0. }).max(pixel * 0.59);
        let speed = (1. + s.pose.boost * (0.42 + 0.54 * g.progress)) / g.life;
        let old = g.point(s, (g.progress - 0.032 * speed).max(0.));
        let delta = p - old;
        let shift = (delta.normalized() * delta.length().min(0.119)) * (0.035 + 0.965 * near);
        let col = grain_ink(d.c.light, s, g, p);
        if g.spark && near > 0.01 {
            bloom(d, p, size * 2.35, near * opacity * 0.46);
        }
        if shift.length_sq() > (0.35 * pixel).powi(2) {
            let a = p - shift;
            d.p.line_segment(
                [d.xy(a.x, a.y), d.xy(p.x, p.y)],
                Stroke::new(size * d.k * 1.25, alpha(col, opacity * 0.81)),
            );
        }
        d.dot(p.x, p.y, size, alpha(col, opacity));
    }
}

// A short lick of the same colour curves over the far arc or below the
// front edge. Its centre always runs from an arm to the horizon.
pub(super) fn inlet(d: &Canvas, s: Flow, frame: &Frame, side: usize) {
    if !s.pose.live {
        return;
    }
    let c = frame.currents[side];
    let sign = if side == 0 { -1. } else { 1. };
    let a = s.arms[side];
    for edge in [false, true] {
        let fold = |t: f32| {
            let x = 0.32 + if side == 0 { 1.11 * t } else { 1.32 * t };
            let axis =
                if side == 0 { bezier(-0.334, -0.521, -0.153, -0.31, t) } else { bezier(0.135, 0.27, 0.438, 0.306, t) };
            let wave = c.pigment(x, 0.61 * axis);
            let bend = (0.045 * c.pressure + 0.036 * wave) * sign * (t * PI).sin();
            let y = axis + bend + if edge { sign * 0.066 } else { 0. };
            let taper = (t * PI).sin().max(0.);
            let half = taper * (0.010 + 0.098 * wave + 0.022 * c.pressure) * if edge { 0.22 } else { 1. };
            Band::new(sign * x, y - half, y + half)
        };
        let ct = if edge { rgb(0x777481) } else { rgb(0x504e57) };
        let ink = ct.lerp_to_gamma(if edge { rgb(0xffe929) } else { rgb(0xffff8c) }, a.open);
        fill(d, (0..=38).map(|i| fold(i as f32 / 38.)), ink);
    }
}

/// Sample the same field on both sides of the joint. A single colour per
/// vertical slice leaves a visible seam where a crest enters the ribbon.
pub(super) fn ribbon(d: &Canvas, s: Flow, frame: &Frame, rows: impl Iterator<Item = Band>) {
    shade::<14>(d, rows, |x, y| {
        let side = usize::from(x >= s.pose.disk.x);
        let col = frame.currents[side].paint(x.abs(), y, true, d.c.light);
        YELLOW.lerp_to_gamma(col, smooth((x.abs() - 0.05) / 0.71))
    });
}

#[test]
fn foreground_grains_cannot_break_the_tapered_ribbon() {
    let mut grain = Grain::default();
    grain.side = 1;
    grain.depth = 0.84;
    for light in [false, true] {
        for step in 0..=50 {
            let flow = Flow::at(step as f32 / 50., 1.35);
            for i in 36..=95 {
                let x = i as f32 * 0.01;
                let b = stream(flow, x);
                if b.height() > 0.13 {
                    continue;
                }
                let color = grain_ink(light, flow, grain, eframe::egui::vec2(x, b.top + 0.58 * b.height()));
                assert!(color.r() > 190 && color.g() > 160 && color.b() < 180, "x={x} color={color:?}");
            }
        }
    }
}
