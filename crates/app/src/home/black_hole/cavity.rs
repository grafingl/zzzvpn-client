//! An illuminated, faceted dome just behind the live foreground ribbon.
//! Geometry is local to the moving centre, in units of one switch height.
use super::{Band, Canvas, Flow, idle, smooth, surface};
use crate::theme::{Ink, PURE, alpha, rgb};
use eframe::egui::{Shape, Vec2, epaint::Mesh, vec2};
use std::f32::consts::FRAC_PI_2;

const RX: f32 = 0.531;
const SKY: f32 = 0.537;
const BASE: f32 = 0.428;

fn triangle(mesh: &mut Mesh, d: &Canvas, points: [Vec2; 3], pigment: Ink) {
    let idx = mesh.vertices.len() as u32;
    for p in points {
        mesh.colored_vertex(d.xy(p.x, p.y), pigment);
    }
    mesh.add_triangle(idx, idx + 1, idx + 2);
}

fn shell(d: &Canvas, phase: f32, flare: f32) {
    // Dense sampling near either flank prevents visible steps at small DPI.
    let bands = (0..=48).map(|i| {
        let a = (i as f32 / 24. - 1.) * FRAC_PI_2;
        Band::new(RX * a.sin(), -SKY * a.cos(), BASE * a.cos())
    });
    let tide = phase.sin();
    let mist = (phase * 1.63).cos();
    surface::shade::<24>(d, bands, |x, y| {
        let u = x / RX;
        let v = y / SKY;
        let edge = (u * u + v * v).clamp(0., 1.);
        let sky = rgb(0x171436).lerp_to_gamma(rgb(0x393279), smooth(edge * 0.92));
        let dusk = sky.lerp_to_gamma(rgb(0x623d8a), smooth(-v) * 0.45);
        let sun = (u - 0.18 * tide).powi(2) * 0.72 + (v - 0.49 - 0.075 * mist).powi(2) * 1.3;
        let light = (1. - smooth(sun)).powi(2);
        let atmosphere = dusk.lerp_to_gamma(rgb(0x245e9e), smooth(v + 0.93) * 0.91);
        let horizon = atmosphere.lerp_to_gamma(rgb(0x38f5ff), (light * (0.94 + 0.19 * flare)).min(1.));
        horizon.lerp_to_gamma(rgb(0x17102f), smooth((v - 0.19) * 1.7))
    });

    // A connected triangular field, never a texture pasted onto the control.
    // Neighbours share the same slow parallax and catch light at different times.
    let mut mesh = Mesh::default();
    let vertex = |i: usize, j: usize| {
        let a = (i * 37 + j * 19) as f32;
        let u = (i as f32 - 3.) / 3.;
        let v = j as f32 / 4.;
        let x = 0.95 * u + (1. - u.abs()) * (0.14 * (a * 0.73).sin() + 0.065 * (phase * 0.65 + a).sin());
        let y = -0.95 + 1.18 * v + (v * (1. - v)) * (0.33 * (a * 0.7).cos() + 0.19 * (phase + a).cos());
        vec2(x * RX, SKY * y * (1. - x * x).max(0.).sqrt())
    };
    for j in 0..4 {
        for i in 0..6 {
            let (a, b, c, e) = (vertex(i, j), vertex(i + 1, j), vertex(i, j + 1), vertex(i + 1, j + 1));
            let shapes = if (i + j) % 2 == 0 { [[a, b, c], [c, b, e]] } else { [[a, b, e], [a, e, c]] };
            for (k, points) in shapes.into_iter().enumerate() {
                let key = (i * 17 + j * 31 + k * 11) as f32;
                let lit = (phase * 1.28 + key).sin();
                let pigment = if key.sin() > 0. { rgb(0x91bdff) } else { rgb(0x060825) };
                triangle(&mut mesh, d, points, alpha(pigment, (0.096 + 0.068 * lit) * (1. - 0.16 * j as f32)));
            }
        }
    }

    // A few suspended shards silhouetted against the cyan underside.
    for (i, (x, y, r)) in [
        (-0.355, -0.05, 0.051),
        (-0.23, 0.03, 0.027),
        (0.287, 0.048, 0.039),
        (0.413, -0.04, 0.058),
        (0.12, -0.18, 0.018),
        (-0.07, -0.27, 0.012),
    ]
    .into_iter()
    .enumerate()
    {
        let age = phase * 1.54 + i as f32 * 2.7;
        let center = vec2(x + age.sin() * 0.024, y + 0.048 * (age * 0.74).cos());
        let a = Vec2::angled(age * 0.69) * r;
        let b = a.rot90() * 0.82;
        triangle(&mut mesh, d, [center + a, center + b, center - a], alpha(rgb(0x140b3a), 0.84));
        triangle(&mut mesh, d, [center + a, center - a, center - b], alpha(rgb(0x84a8eb), 0.73));
    }
    d.p.add(Shape::mesh(mesh));
}

fn spectrum(angle: f32, phase: f32) -> Ink {
    let t = angle + 0.155 * (phase * 0.83).sin();
    let a = rgb(0x765bff).lerp_to_gamma(rgb(0xff32d5), smooth((t + 1.50) * 1.56));
    let b = a.lerp_to_gamma(rgb(0xff765f), smooth((t + 0.81) * 1.25));
    let c = b.lerp_to_gamma(rgb(0x59fcff), smooth((t - 0.05) * 3.35));
    let d = c.lerp_to_gamma(rgb(0xff69bd), smooth((t - 0.43) * 2.65));
    d.lerp_to_gamma(rgb(0x00dfff), smooth((t - 0.81) * 2.35))
}

fn corona(d: &Canvas, phase: f32, flare: f32) {
    let mut m = Mesh::default();
    // At low resolution maintain one continuous luminous edge. Several
    // translucent bands separate its cool outer haze and hot inner wall.
    let unit = (1. / (d.k * d.p.ctx().pixels_per_point())).max(0.022);
    let sweep = (phase * 1.35).sin() * 1.27;
    let steps = 88;
    for i in 0..=steps {
        let a = (i as f32 / (steps as f32) - 0.5) * 3.87;
        let n = vec2(a.sin(), -a.cos());
        let point = n * vec2(RX, SKY);
        let hot = 1. - smooth((a - sweep).abs() * 3.);
        let strength = 1. - smooth((a.abs() - 1.36) / 0.575);
        let edge = spectrum(a, phase);
        let light = edge.lerp_to_gamma(PURE, 0.73 + 0.24 * hot);
        let intensity = 0.96 + 0.25 * hot + 0.23 * flare;
        let layers = [
            (-0.164, edge, 0.),
            (-0.080, edge, 0.23),
            (-1.51 * unit, edge, 0.72),
            (-0.55 * unit, light, 0.99),
            (0., PURE, 1.),
            (0.58 * unit, light, 0.97),
            (1.34 * unit, edge, 0.81),
            (0.083, edge, 0.38),
            (0.129, edge, 0.16),
            (0.208 + 0.061 * hot + 0.055 * flare, edge, 0.),
        ];
        let stride = layers.len() as u32;
        let index = m.vertices.len() as u32;
        for (off, col, opacity) in layers {
            let p = point + n * off;
            m.colored_vertex(d.xy(p.x, p.y), alpha(col, (strength * intensity * opacity).min(1.)));
        }
        if i > 0 {
            for j in index..index + stride - 1 {
                m.add_triangle(j - stride, j + 1 - stride, j);
                m.add_triangle(j, j + 1 - stride, j + 1);
            }
        }
    }
    d.p.add(Shape::mesh(m));
}

pub(super) fn draw(surface: &Canvas, flow: Flow, idle: &idle::Frame) {
    let center = flow.pose.core;
    let d = &surface.shift(center.x, center.y - 0.008);
    let phase = if flow.pose.live { (idle.time * 1.3) as f32 } else { 0. };
    let flare = (0.62 * flow.pull + 0.42 * flow.pose.boost).min(1.);
    shell(d, phase, flare);
    corona(d, phase, flare);
}
