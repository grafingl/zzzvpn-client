//! Button decorations share one clock per window. State, focus and pointer
//! capture change their colour or parent transform, never their phase.
use crate::{
    art::Canvas,
    settings::Settings,
    theme::{BLACK, Ink, YELLOW, alpha},
};
use eframe::egui::Rect;
use std::{f64::consts::TAU, time::Duration};

// The original three indicators used sin(2 * time - 0.7 * index).
// Use the original cadence for displacement and keep the ink opaque.
const RATE: f64 = 2.;
const STAGGER: f64 = 0.7;
const LIFT: f32 = 2.85;
const SLOPE: f32 = 0.55;

#[derive(Default)]
pub(crate) struct ButtonMotion {
    angle: f64,
    wave: [f32; 4],
    power_offsets: [f32; 3],
    repaint: Option<Duration>,
}

impl ButtonMotion {
    pub fn advance(&mut self, dt: f32, settings: &Settings) {
        if settings.reduced {
            // Freeze the current pose. A first launch in reduced motion
            // has the neutral, level row from Default.
            self.repaint = None;
            return;
        }
        self.repaint = Some(if settings.eco { Duration::from_millis(32) } else { Duration::ZERO });
        // Do not catch up time spent in the tray, asleep or under a debugger.
        if dt.is_finite() && (0.0..=0.4).contains(&dt) {
            let step = f64::from(dt.min(0.1)) * f64::from(settings.speed);
            self.angle = (self.angle + RATE * step).rem_euclid(TAU);
        }
        self.wave = std::array::from_fn(|i| (self.angle - i as f64 * STAGGER).sin() as f32);
    }

    fn keep_visible(&self, d: &Canvas, area: Rect) {
        if let Some(wait) = self.repaint
            && d.p.clip_rect().intersects(area)
        {
            d.p.ctx().request_repaint_after(wait);
        }
    }

    /// Fixed-step, contact-only displacement. Other decorations still share
    /// the original clock and never see these offsets.
    pub(crate) fn set_power_offsets(&mut self, offsets: [f32; 3]) {
        self.power_offsets = offsets;
    }
    /// The final layer of the power button, after the ring and the centre icon.
    pub fn power(&self, d: &Canvas, ink: Ink) {
        self.keep_visible(d, d.rect(-82., -82., 164., 164.));
        for (i, wave) in self.wave[..3].iter().enumerate() {
            let x = -13. + i as f32 * 9.;
            let y = 64. - LIFT * wave + self.power_offsets[i];
            d.poly(&[(x, y + 2.3), (x + 1.6, y - 2.3), (x + 8., y - 2.3), (x + 6.4, y + 2.3)], ink);
        }
    }

    fn offset(&self, i: usize, amplitude: f32) -> (f32, f32) {
        let dy = self.wave[i] * amplitude;
        (-SLOPE * dy, dy)
    }

    /// Keep each coloured mark registered with its dark underlay.
    pub fn connected_marks(&self, d: &Canvas) {
        for i in 0..2 {
            let (dx, dy) = self.offset(i, 1.55);
            d.stripes(66. + i as f32 * 7.2 + dx, -84. + dy, 1, 9., BLACK);
            d.stripes(66. + i as f32 * 6.24 + dx, -83. + dy, 1, 7.8, YELLOW);
        }
    }

    fn slashes(&self, d: &Canvas, x: f32, y: f32, count: usize, size: f32, ink: Ink) {
        self.keep_visible(d, d.rect(x - size, y - size, (count + 2) as f32 * size, size * 3.));
        for i in 0..count {
            let (dx, dy) = self.offset(i, size * 0.25);
            d.stripes(x + i as f32 * size * 0.8 + dx, y + dy, 1, size, ink);
        }
    }

    /// An interactive card keeps its decoration when its spring compresses
    /// the face below the normal size threshold for passive panels.
    pub fn card(&self, d: &Canvas, r: Rect, radius: f32, fill: Ink, depth: f32) {
        d.plate_surface(r, radius, fill, depth);
        let at = Canvas { o: r.max, ..d.clone() };
        let ink = alpha(if fill == YELLOW { BLACK } else { d.c.text }, 0.22);
        self.slashes(&at, -55., -9., 4, 5.6, ink);
    }

    #[cfg(any(feature = "installer", feature = "uninstaller", test))]
    pub fn action(&self, d: &Canvas, face: Rect, size: f32, ink: Ink) {
        let half = face.width() / d.k / 2.;
        self.slashes(d, -half + 18., -size * 0.5, 3, size, ink);
        self.slashes(d, half - 24. - size * 2.7, -size * 0.5, 3, size, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{LIME, ORANGE, PURE, Palette, RED};
    use eframe::egui::{Context, Shape, pos2, vec2};
    use std::f64::consts::PI;

    #[test]
    fn original_cadence_is_frame_rate_independent_and_wraps() {
        for hz in [24, 30, 60, 75, 120, 144, 240] {
            let prefs = Settings::default();
            let mut motion = ButtonMotion::default();
            for frame in 1..=hz * 20 {
                motion.advance(1. / hz as f32, &prefs);
                let seconds = frame as f64 / hz as f64;
                assert!((0.0..TAU).contains(&motion.angle));
                for (i, wave) in motion.wave.iter().enumerate() {
                    let original = (seconds * 2. - 0.7 * i as f64).sin();
                    assert!((f64::from(*wave) - original).abs() < 0.00001);
                }
            }
        }
        let mut motion = ButtonMotion { angle: TAU - 0.01, ..Default::default() };
        motion.advance(0.01, &Settings::default());
        assert!((motion.angle - 0.01).abs() < 0.000001);
    }

    #[test]
    fn accents_are_bounded_continuous_and_fixed_in_reduced_mode() {
        let mut motion = ButtonMotion::default();
        let mut prefs = Settings { reduced: true, ..Default::default() };
        motion.advance(0.1, &prefs);
        assert_eq!(motion.wave, [0.; 4]);
        assert_eq!(motion.repaint, None);
        prefs.reduced = false;
        motion.advance(0., &prefs);
        let mut extrema = [[0f32; 2]; 4];
        for _ in 0..900 {
            let before = motion.wave;
            motion.advance(1. / 75., &prefs);
            for (i, &sample) in motion.wave.iter().enumerate() {
                assert!((sample - before[i]).abs() < 0.027);
                extrema[i][0] = extrema[i][0].min(sample);
                extrema[i][1] = extrema[i][1].max(sample);
                let (dx, dy) = motion.offset(i, 3.25);
                assert!((dx + 0.55 * dy).abs() < 0.00001);
                assert!(dy.abs() <= 3.25);
            }
        }
        for [low, high] in extrema {
            assert!(low < -0.999 && high > 0.999)
        }
        let still = motion.wave;
        prefs.reduced = true;
        for _ in 0..900 {
            motion.advance(1. / 60., &prefs);
            assert_eq!(motion.wave, still);
        }
        assert_eq!(motion.repaint, None);
        prefs.reduced = false;
        prefs.eco = true;
        prefs.decor = 0.;
        motion.advance(30., &prefs);
        assert_eq!(motion.wave, still);
        motion.advance(1. / 30., &prefs);
        assert_ne!(motion.wave, still);
        assert_eq!(motion.repaint, Some(Duration::from_millis(32)));
    }

    #[test]
    fn strokes_slow_to_zero_at_both_ends() {
        for center in [PI / 2., 3. * PI / 2.] {
            for index in 0..4 {
                let sample = |delta| {
                    let mut motion =
                        ButtonMotion { angle: center + STAGGER * index as f64 + delta, ..Default::default() };
                    motion.advance(0., &Settings::default());
                    motion.offset(index, 3.25)
                };
                let (x, y) = sample(0.);
                let (a, b) = sample(-0.02);
                let (c, d) = sample(0.02);
                assert!((a - c).abs() < 0.00001 && (b - d).abs() < 0.00001);
                assert!((a - x).abs() < 0.001 && (b - y).abs() < 0.001);
            }
        }
    }

    #[test]
    fn every_frame_has_three_opaque_marks_six_slashes_and_four_card_strokes() {
        let ctx = Context::default();
        let mut motion = ButtonMotion::default();
        let mut prefs = Settings::default();
        for step in 0..960 {
            let ink = [PURE, ORANGE, LIME, ORANGE, PURE, ORANGE, RED, PURE][step / 120];
            let plate_ink = if step % 4 == 0 { Palette::new(false).muted } else { BLACK };
            let scale = match step % 4 {
                0 => 1.,
                1 => 1.025,
                2 => 0.925,
                _ => 0.88,
            };
            let k = [0.7, 1., 1.2, 1.5][(step / 32) % 4];
            prefs.reduced = (630..690).contains(&step);
            prefs.eco = (300..500).contains(&step);
            motion.advance(1. / 75., &prefs);
            let mut output = ctx.run_ui(Default::default(), |ui| {
                let d = Canvas { p: ui.painter().clone(), o: pos2(370., 220.), k, c: Palette::new(false), font: 1. };
                motion.power(&d, ink);
                let button = d.shift(0., 130.);
                let face = Rect::from_center_size(button.o, vec2(390., 60.) * k * scale);
                motion.action(&button, face, 13., plate_ink);
                let button = d.shift(0., 210.);
                let face = Rect::from_center_size(button.o, vec2(484., 68.) * k * scale);
                motion.card(&button, face, 23., d.c.plate, 3.);
            });
            output.textures_delta.clear();
            let quads: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    Shape::Path(p) if p.closed && p.points.len() == 4 => Some(p),
                    _ => None,
                })
                .collect();
            assert_eq!(quads.len(), 13, "frame {step}");
            for path in &quads[..3] {
                assert_eq!(path.fill, ink);
                assert_eq!(path.fill.a(), 255);
                let center = Rect::from_points(&path.points).center();
                assert!(((center.y - 220.) / k - 64.).abs() <= LIFT + 0.001);
            }
            for path in &quads[3..9] {
                assert_eq!(path.fill, plate_ink);
                let x = (Rect::from_points(&path.points).center().x - 370.).abs() / k;
                assert!((95.0..195. * scale).contains(&x));
            }
            assert!(quads[9..].iter().all(|q| q.fill.a() > 0));
        }
    }
}
