//! Shared physical dial in 119-point radius coordinates.
use crate::{
    art::{Canvas, Icon},
    theme::*,
};
use eframe::egui::*;
use std::f32::consts::{FRAC_PI_2, TAU};
use zzzvpn_core::ipc::Phase;

fn lathe(d: &Canvas, profile: &[(f32, Ink)]) {
    // Radial bands use shared vertices, so the machining remains circular at
    // every scale, including fractional Windows DPI settings.
    let mut m = Mesh::default();
    let count = (d.k * 105.).clamp(96., 270.) as u32;
    for i in 0..=count {
        let theta = TAU * i as f32 / count as f32;
        let dir = Vec2::angled(theta);
        let width = profile.len() as u32;
        for (r, ink) in profile {
            let brushed = if *r > 65. && *r < 115. {
                let band = (0.5 + 0.5 * (theta + 2.35).cos()).powi(5);
                let grain = (theta * 81.).cos() * (theta * 43.).sin() + 0.3 * (theta * 165.).sin();
                ink.lerp_to_gamma(PURE, (0.009 * band + 0.004 * grain).max(0.))
            } else {
                *ink
            };
            m.colored_vertex(d.o + dir * (*r * d.k), brushed);
        }
        if i > 0 {
            for j in 0..width - 1 {
                let b = i * width + j;
                m.add_triangle(b - width, b - width + 1, b);
                m.add_triangle(b, b - width + 1, b + 1);
            }
        }
    }
    d.p.add(m);
}

pub(crate) fn draw(d: &Canvas, ink: Ink, phase: Phase, spin: f32, age: f32, hover: f32, press: f32) {
    let online = phase == Phase::Connected;
    let active = matches!(phase, Phase::Connecting | Phase::Disconnecting);
    let broken = phase == Phase::Failed;
    let shade = if d.c.light { 0.20 } else { 0.49 };
    for (ofs, r, t) in [(6., 120., 0.20), (4., 119.9, 0.44), (2.6, 119., 0.88)] {
        d.dot(0., ofs - press * 2., r, alpha(BLACK, shade * t));
    }
    lathe(
        d,
        &[
            (0., rgb(0x121213)),
            (38., rgb(0x131314)),
            (54., rgb(0x141416)),
            (60., rgb(0x141416)),
            (65., rgb(0x070709)),
            (66., rgb(0x1d1c1e)),
            (85., rgb(0x161618)),
            (93., rgb(0x151517)),
            (101., rgb(0x1a191c)),
            (103., rgb(0x0d0d0e)),
            (107., rgb(0x171719)),
            (112., rgb(0x151517)),
            (115., rgb(0x080809)),
            (117., rgb(0x19191b)),
            (118., rgb(0x040404)),
            (119., rgb(0x020203)),
        ],
    );
    d.ring(0., 0., 118.8, 1.45, rgb(0x020202));
    for (r, w, amt) in
        [(114.5, 0.73, 0.25), (113., 0.6, 0.4), (108., 0.7, 0.3), (103.3, 1., 0.52), (94., 0.9, 0.48), (66., 0.8, 0.6)]
    {
        d.ring(0., 0., r, w, alpha(BLACK, amt));
    }
    for i in 0..13 {
        let r = 67.2 + 2.18 * i as f32;
        d.ring(0., 0., r, 0.70, alpha(PURE, 0.016 + 0.009 * hover));
        d.ring(0., 0., r + 0.91, 0.80, alpha(BLACK, 0.17));
    }
    d.arc(0., 0., 116.8, -2.62, 1.79, 0.7, alpha(PURE, 0.065));
    d.arc(0., 0., 66.2, -2.38, 1.6, 0.7, alpha(PURE, 0.062));
    for i in 0..48 {
        let v = Vec2::angled(TAU * i as f32 / 48.);
        let major = i % 4 == 0;
        let (inner, outer, w) = if major { (94., 101., 2.55) } else { (95.8, 100.1, 0.96) };
        let paint = if major && online {
            ink
        } else if major {
            rgb(0xa6a5a8)
        } else {
            rgb(0x656467)
        };
        let origin = (v.x * inner, v.y * inner);
        let end = (v.x * outer, v.y * outer);
        d.line((origin.0 + 0.45, origin.1 + 0.7), (end.0 + 0.45, end.1 + 0.7), w + 0.85, BLACK);
        d.line(origin, end, w, paint);
    }
    // A longer sweep across each horizontal axis leaves the two short yellow indices clear.
    let stops = [
        (6.65, 32.0, 110.95),
        (50.3, 75.0, 109.60),
        (84.8, 131.35, 109.65),
        (143.0, 173.3, 111.1),
        (185.55, 217.2, 110.75),
        (228.5, 275.35, 109.36),
        (285.0, 308.9, 109.48),
        (318.1, 354.7, 110.72),
    ];
    let rim = d.shift(-0.81, -1.23);
    for (index, (start, end, radius)) in stops.into_iter().enumerate() {
        let sign = if phase == Phase::Disconnecting { -1. } else { 1. };
        let turn = if active { sign * spin * 0.15 } else { 0. };
        let a = start * TAU / 360. - FRAC_PI_2 + turn;
        let sweep = (end - start) * TAU / 360.;
        let c = if active {
            let t = (age * 1.1 - sign * index as f32 / 8.).rem_euclid(1.);
            if t < 0.58 { ink.lerp_to_gamma(rgb(0x614529), t * 1.5) } else { rgb(0x533822) }
        } else if broken && (index == 2 || index == 6) {
            rgb(0x5c2226)
        } else {
            ink
        };
        let width = if active || online { 5.8 } else { 5.24 };
        let stroke = |dy: f32, w: f32, col| {
            // A short fillet on the face of each machined segment.
            rim.arc(0., dy, radius, a, sweep, w, col);
            for t in [a, a + sweep] {
                let v = Vec2::angled(t);
                let corner = w * 0.235;
                let inner = v * (radius - w * 0.5 + corner);
                let outer = v * (radius + w * 0.5 - corner);
                rim.line((inner.x, dy + inner.y), (outer.x, dy + outer.y), 2. * corner, col);
                for p in [inner, outer] {
                    rim.dot(p.x, dy + p.y, corner, col);
                }
            }
        };
        stroke(0.84, width + 1.4, BLACK);
        stroke(0., width, c);
    }
    for degree in [35.55, 39.7] {
        let a = degree * TAU / 360. - FRAC_PI_2;
        let v = Vec2::angled(a);
        d.line((v.x * 105.3, v.y * 105.3), (v.x * 113.7, v.y * 113.7), 3.7, if broken { RED } else { YELLOW });
    }
}
pub(crate) fn symbol(d: &Canvas, phase: Phase, ink: Ink, offset: Vec2, angle: f32, push: f32) {
    let (x, y) = (offset.x + 0.70, offset.y + 2.83);
    if phase == Phase::Failed {
        d.icon(Icon::Warn, x, y, 84., RED, angle);
        return;
    }
    let path = |dy: f32, stroke: f32, color| {
        let a = -FRAC_PI_2 + 0.682 + angle;
        let span = TAU - 1.364;
        let r = 35.75;
        d.arc(x, y + dy, r, a, span, stroke, color);
        for b in [a, a + span] {
            d.dot(x + r * b.cos(), y + dy + r * b.sin(), stroke * 0.50, color);
        }
        let axis = Vec2::angled(angle - FRAC_PI_2);
        let stem = |h: f32| (x + axis.x * h, y + dy + axis.y * h);
        let p = stem(45.8 + push * 1.4);
        let q = stem(8.7);
        let stem_width = stroke * 0.977;
        d.line(p, q, stem_width, color);
        for (xx, yy) in [p, q] {
            d.dot(xx, yy, stem_width * 0.5, color);
        }
    };
    path(2.6, 18.3, alpha(BLACK, 0.4));
    path(1.55, 16.9, rgb(0x060607));
    let white = matches!(phase, Phase::Disconnected | Phase::Connected);
    if phase == Phase::Connected {
        path(0., 17.65, ink);
    }
    path(0., 14.7, if white { PURE } else { ink });
}
