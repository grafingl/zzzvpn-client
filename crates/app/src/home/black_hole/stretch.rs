//! The two sprung faces share one painted rim. Bend the material, including
//! its shadows and print, while the interaction rectangles stay in place.
use super::{Band, Canvas, HEIGHT, JOIN, WIDTH, X, smooth, surface};
use crate::{physics::Pose, theme::BLACK};
use eframe::egui::{Pos2, Rect, Shape, Vec2, layers};
use std::sync::Arc;

#[derive(Clone, Copy, Default)]
struct Pull {
    force: Vec2,
    grab: f32,
    tilt: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Stretch([Pull; 2]);

impl Stretch {
    pub fn from_poses(poses: [Pose; 2]) -> Self {
        Self([0, 1].map(|i| {
            let p = poses[i];
            let sign = if i == 0 { -1. } else { 1. };
            // Reuse the physical grip and its release spring. Hover alone
            // keeps the original unbroken silhouette and moving glint.
            let pressure = (p.edge - p.pull) * p.press.clamp(0., 1.);
            let force = crate::physics::limit(p.pull * 1.14 + pressure, 9.4);
            Pull { force, grab: (1. + sign * p.anchor.x) * WIDTH * 0.25, tilt: p.anchor.y }
        }))
    }

    fn offset(&self, x: f32, y: f32) -> Vec2 {
        let local = x - JOIN;
        let side = self.0[usize::from(local > 0.)];
        if side.force.length_sq() < 0.0001 {
            return Vec2::ZERO;
        }
        let distance = local.abs();
        // Pin both feeds near the event horizon. The grip falls off toward
        // the opposite edge without tearing the continuous yellow ribbon.
        let root = smooth((distance - HEIGHT * 0.57) / 67.);
        let spread = (distance - side.grab).abs() / 130.;
        let contact = 1. - 0.45 * smooth(spread);
        let edge = 1. + 0.10 * side.tilt * (y / (HEIGHT * 0.5)).clamp(-1., 1.);
        side.force * (root * contact * edge)
    }

    pub fn label(&self, layout: &Canvas, side: usize) -> Canvas {
        let drift = self.offset(if side == 0 { 119. } else { 341. }, 0.) * 0.84;
        layout.shift(drift.x, drift.y)
    }

    pub fn paint(&self, layout: &Canvas, track: Rect, material: impl FnOnce()) {
        let radius = HEIGHT * 0.5 + 1.6;
        if self.0.iter().all(|p| p.force.length_sq() < 0.0001) {
            layout.fill(track, radius, BLACK);
            material();
            return;
        }
        let ctx = layout.p.ctx();
        let layer = layout.p.layer_id();
        let start = ctx.graphics_mut(|g| g.entry(layer).next_idx().0);
        // A rounded rectangle has no samples along its straight sections.
        // A fine strip keeps the backing precisely under the flexible faces.
        let base = (0..=208).map(|i| {
            let x = WIDTH * i as f32 / 208.;
            let dx = (radius - x.min(WIDTH - x)).max(0.);
            let h = (radius * radius - dx * dx).max(0.).sqrt();
            Band::new(X + x, -h, h)
        });
        surface::shade::<1>(layout, base, |_, _| BLACK);
        material();
        let bend = |p: &mut Pos2| {
            let at = (*p - layout.o) / layout.k;
            *p += self.offset(at.x, at.y) * layout.k;
        };
        ctx.graphics_mut(|graphics| {
            let list = graphics.entry(layer);
            for i in start..list.next_idx().0 {
                list.mutate_shape(layers::ShapeIdx(i), |s| match &mut s.shape {
                    Shape::Mesh(m) => Arc::make_mut(m).vertices.iter_mut().for_each(|v| bend(&mut v.pos)),
                    Shape::Path(p) => p.points.iter_mut().for_each(bend),
                    Shape::Circle(c) => bend(&mut c.center),
                    Shape::LineSegment { points, .. } => points.iter_mut().for_each(bend),
                    _ => {}
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;
    #[test]
    fn only_the_grabbed_side_moves_and_the_join_remains_continuous() {
        for index in 0..2 {
            for sign in [-1., 1.] {
                let mut pose = [Pose::default(); 2];
                pose[index] =
                    Pose { pull: vec2(4., 6.), edge: vec2(4., 6.), anchor: vec2(sign, 1.), ..Default::default() };
                let grip = Stretch::from_poses(pose);
                for i in 0..=416 {
                    let x = X + i as f32;
                    let shift = grip.offset(x, 19.);
                    assert!(shift.length() < 10.5);
                    assert!((shift - grip.offset(x + 1., 19.)).length() < 0.33);
                    if (x - JOIN).abs() < 21. || usize::from(x > JOIN) != index {
                        assert_eq!(shift, Vec2::ZERO);
                    }
                }
                assert!(grip.offset([115., 335.][index], 0.).y > 3.);
            }
        }
        let neutral = Stretch::from_poses([Pose::default(); 2]);
        assert_eq!(neutral.offset(122., 0.), Vec2::ZERO);
    }
}
