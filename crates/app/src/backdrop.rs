//! Geometry for drawing and hit testing comes from the same artwork.
//! Joined facets share one displacement, so their common edges cannot split.
use crate::{physics::Spring, settings::Settings};
use eframe::egui::{Vec2, vec2};
pub const N: usize = 17;
type Point = (f32, f32);
pub struct Facet(pub usize, pub &'static [Point], pub f32);
pub const SHAPES: &[Facet] = &[
    Facet(1, &[(0., 235.), (324., 138.), (265., 191.), (80., 259.)], 0.042),
    Facet(1, &[(78., 235.), (519., 137.), (209., 235.)], 0.044),
    Facet(2, &[(0., 235.), (460., 232.), (192., 327.), (0., 353.)], 0.083),
    Facet(2, &[(0., 547.), (192., 327.), (460., 232.), (166., 555.), (0., 562.)], 0.083),
    Facet(2, &[(0., 561.), (166., 555.), (436., 535.), (372., 628.), (0., 679.)], 0.083),
    Facet(13, &[(0., 418.), (91., 390.), (0., 463.)], 0.035),
    Facet(14, &[(166., 555.), (258., 453.), (493., 402.)], 0.022),
    Facet(3, &[(842., 0.), (1120., 0.), (1010., 56.), (808., 63.)], 0.074),
    Facet(3, &[(997., 56.), (1120., 0.), (1120., 65.), (957., 207.), (702., 308.)], 0.074),
    Facet(3, &[(957., 207.), (1120., 171.), (1120., 257.), (702., 308.)], 0.074),
    Facet(15, &[(1026., 269.), (1120., 257.), (1120., 298.), (896., 389.)], 0.032),
    Facet(4, &[(598., 207.), (842., 115.), (782., 196.), (654., 227.)], 0.034),
    Facet(16, &[(711., 484.), (1120., 375.), (953., 459.)], 0.046),
    Facet(5, &[(748., 468.), (1065., 457.), (905., 525.), (698., 553.)], 0.082),
    Facet(5, &[(899., 526.), (1065., 457.), (881., 670.), (755., 700.), (694., 700.)], 0.08),
    Facet(5, &[(880., 670.), (1120., 628.), (1120., 700.), (755., 700.)], 0.08),
    Facet(6, &[(493., 112.), (616., 0.), (679., 0.)], 0.028),
    Facet(7, &[(651., 113.), (745., 20.), (756., 19.), (660., 112.)], 0.087),
    Facet(8, &[(686., 106.), (795., 8.), (806., 7.), (695., 105.)], 0.087),
    Facet(9, &[(344., 701.), (436., 616.), (447., 615.), (353., 700.)], 0.087),
    Facet(10, &[(372., 699.), (481., 596.), (492., 595.), (381., 698.)], 0.087),
    Facet(11, &[(318., 227.), (402., 215.), (413., 214.), (327., 226.)], 0.087),
    Facet(12, &[(688., 453.), (882., 373.), (893., 372.), (697., 452.)], 0.087),
];

pub fn drift(i: usize, time: f32) -> Vec2 {
    let seed = i as f32;
    let rate = 0.11 + 0.013 * (seed * 3.7).rem_euclid(9.);
    let a = time * rate + 2.123 * seed;
    let b = time * (rate * 0.739 + 0.017) + 3.693 * seed;
    let scale = if (7..=12).contains(&i) { 1.19 } else { 0.96 };
    vec2(9.8 * a.sin() + 5.7 * b.cos(), -5.3 * a.sin() + 6.4 * (b + 0.51).sin()) * scale
}

fn target(pos: Vec2, origin: [Vec2; N]) -> [Vec2; N] {
    let mut limits = [f32::MAX; N];
    let mut directions = [Vec2::ZERO; N];
    for &Facet(i, points, _) in SHAPES {
        let p = pos - origin[i];
        let first = points[0];
        let mut start = vec2(first.0, first.1);
        for &(x, y) in points[1..].iter().chain(std::iter::once(&first)) {
            let end = vec2(x, y);
            let dir = end - start;
            let near = start + dir * ((p - start).dot(dir) / dir.length_sq().max(0.01)).clamp(0., 1.);
            let r = (near - p).length_sq();
            if r < limits[i] {
                limits[i] = r;
                // The inward bias keeps the side stable when crossing the outline.
                let middle = points.iter().fold(Vec2::ZERO, |a, &(x, y)| a + vec2(x, y)) / points.len() as f32;
                let axis = middle - near;
                let bias = axis / axis.length().max(12.) * 23.;
                let mut pull = near - p;
                if pull.dot(axis) < 0. {
                    pull = Vec2::ZERO;
                }
                let vector = pull + bias;
                directions[i] = vector / vector.length().max(8.);
            }
            start = end;
        }
    }
    std::array::from_fn(|i| {
        let reach = if (7..=12).contains(&i) { 97. } else { 148. };
        let u = (1. - limits[i].sqrt() / reach).clamp(0., 1.);
        directions[i] * u * u * (3. - 2. * u) * if (7..=12).contains(&i) { 23. } else { 18. }
    })
}

#[derive(Default)]
pub struct Backdrop {
    axes: [[Spring; 2]; N],
    time: f32,
}
impl Backdrop {
    pub fn tick(&mut self, dt: f32, s: &Settings, cursor: Option<Vec2>, inertia: Vec2) -> [Vec2; N] {
        if s.eco || s.reduced || s.decor <= 0.001 {
            self.axes = Default::default();
            return [Vec2::ZERO; N];
        }
        let dt = if dt > 0.25 { 0. } else { dt.clamp(0., 0.055) * s.speed };
        self.time += dt;
        let base = std::array::from_fn(|i| drift(i, self.time) * s.decor);
        let wanted = cursor.map_or([Vec2::ZERO; N], |p| target(p, base));
        std::array::from_fn(|i| {
            let spring = &mut self.axes[i];
            let weight = if (7..=12).contains(&i) { 0.52 } else { 0.21 };
            let pull = wanted[i] + inertia * weight;
            let h = if s.motion() { dt } else { -1. };
            let x = spring[0].step(pull.x, h, 1.08, 141., 20.);
            let y = spring[1].step(pull.y, h, 1.08, 141., 20.);
            base[i] + vec2(x, y) * s.decor
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_is_local_and_planes_return_smoothly() {
        let mut scene = Backdrop::default();
        let mut rest = Backdrop::default();
        let settings = Settings::default();
        let mut peak = 0f32;
        for n in 0..400 {
            let p = if n < 96 { Some(vec2(440., 233.)) } else { None };
            let a = scene.tick(1. / 75., &settings, p, Vec2::ZERO);
            let b = rest.tick(1. / 75., &settings, None, Vec2::ZERO);
            assert!((a[3] - b[3]).length() < 0.001);
            peak = peak.max((a[2] - b[2]).length());
            if n == 399 {
                assert!((a[2] - b[2]).length() < 0.01);
            }
        }
        assert!(peak > 5.);
        assert_ne!(drift(1, 0.), drift(1, 7.));
        assert_ne!(drift(1, 7.), drift(2, 7.));
        for (eco, reduced) in [(true, false), (false, true)] {
            let quiet = Settings { eco, reduced, ..Default::default() };
            assert_eq!(scene.tick(0.01, &quiet, Some(Vec2::ZERO), Vec2::ZERO), [Vec2::ZERO; N]);
        }
    }
    #[test]
    fn parallel_slashes_separate() {
        let out = target(vec2(718., 70.), [Vec2::ZERO; N]);
        assert!(out[7].dot(out[8]) < 0.);
        assert!(out[7].length() > 3. && out[8].length() > 3.);
    }
}
