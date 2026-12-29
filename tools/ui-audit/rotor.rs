//! Audit-only measurements of the same frame and controls rendered by WGPU.
use super::{PowerFx, air::COUNT};
use crate::{art::Canvas, scene::Scene, widgets::Touch};
use eframe::egui::{Pos2, Vec2};
use std::io::Write;

#[derive(Default)]
pub(super) struct Probe {
    pos: Pos2,
    radius: f32,
    travel: Vec2,
    held: bool,
    cancelled: bool,
}
impl PowerFx {
    pub(super) fn record_geometry(&mut self, d: &Canvas, hit: &Touch) {
        self.probe = Probe {
            pos: d.o,
            radius: d.k * 119.,
            travel: hit.pose.pull,
            held: hit.pose.held,
            cancelled: hit.pose.cancelled,
        };
    }
    pub(crate) fn trace_dial(&self, out: &mut impl Write, scene: &Scene) {
        let r = &self.rig;
        let p = &self.probe;
        let mut particles = [[0.; 4]; 2 * (COUNT + 1)];
        let total = self.air.write(r, &mut particles) as usize;
        let mut avg = Vec2::ZERO;
        let mut tangential = 0.;
        let mut radial = 0.;
        let mut speed = 0.;
        let mut visible = 0.;
        for pair in particles[..2 * total].as_chunks::<2>().0 {
            let at = Vec2::new(pair[0][0], pair[0][1]);
            let len = at.length();
            if pair[0][3] < 0.04 || at.y > 122. || len > 187. || !(67.0..97.).contains(&len) && len < 120. {
                continue;
            }
            let v = Vec2::new(pair[1][0], pair[1][1]) / 0.024;
            let unit = at.normalized();
            avg += v;
            speed += v.length();
            tangential += unit.rot90().dot(v).abs();
            radial += unit.dot(v);
            visible += 1.;
        }
        let count = f32::max(visible, 1.);
        let values = [
            p.pos.x,
            p.pos.y,
            p.radius,
            p.travel.x,
            p.travel.y,
            f32::from(p.held),
            f32::from(p.cancelled),
            f32::from(r.enabled),
            r.time as f32,
            r.age,
            r.light.core,
            r.light.grooves,
            r.light.ticks,
            r.power,
            r.light.glint,
            r.hover.x,
            r.tilt.x,
            r.tilt.y,
            scene.center.x,
            scene.rim.x,
            r.stem.x,
            r.shoe.x,
            r.pressure.x,
            r.pressure.y,
            r.shock(),
            r.closure(),
            r.success(),
            r.shake(),
            f32::from(r.retry),
            r.escaping(),
            total as f32,
            visible,
            avg.x / count,
            avg.y / count,
            tangential / count,
            radial / count,
            speed / count,
            r.impulse(0),
            r.impulse(4),
            r.impulse(7),
            r.segments[0].x,
            r.segments[1].x,
            r.segments[4].x,
        ];
        for (i, n) in values.into_iter().enumerate() {
            if i != 0 {
                write!(out, ",").unwrap();
            }
            write!(out, "{n:.6}").unwrap();
        }
        writeln!(out).unwrap();
    }
}
