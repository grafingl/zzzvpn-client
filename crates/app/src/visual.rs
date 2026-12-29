//! Shared material, silhouettes and lettering for the client and maintenance UI.
use crate::{
    art::{Canvas, Icon},
    theme::*,
};
use eframe::egui::{text::LayoutJob, *};
use std::f32::consts::TAU;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Face {
    Status,
    Heading,
    Caption,
    Strong,
    Control,
}

impl Face {
    fn family(self) -> &'static str {
        match self {
            Self::Status => "speed",
            Self::Heading | Self::Strong => "black",
            Self::Control | Self::Caption => "bold",
        }
    }
    fn slant(self) -> f32 {
        match self {
            Self::Status => 0.39,
            Self::Heading => 0.30,
            Self::Control => 0.27,
            _ => 0.,
        }
    }
}
/// Scalable lettering. The font still provides Unicode layout, hinting and glyph fallback.
/// Applying the slope around the actual ink centre keeps a Cyrillic line optically aligned.
impl Canvas {
    pub(crate) fn lettering(&self, text: &str, face: Face, sz: f32, width: f32) -> Arc<Galley> {
        let size = sz * self.k;
        let mut job = LayoutJob::simple_singleline(
            text.to_owned(),
            FontId::new(size, FontFamily::Name(face.family().into())),
            Color32::PLACEHOLDER,
        );
        if face == Face::Status {
            job.sections[0].format.extra_letter_spacing = 0.015 * size;
        }
        let mut line = self.p.layout_job(job);
        let b = line.mesh_bounds;
        if !b.is_positive() {
            return line;
        }
        let slant = face.slant();
        let wide = if face == Face::Status { 1.145 } else { 1. };
        let fit = (width * self.k / (b.width() * wide + b.height() * slant)).clamp(0.01, 1.);
        if slant != 0. || fit < 1. {
            let g = Arc::make_mut(&mut line);
            let mut extent = Rect::NOTHING;
            for row in &mut g.rows {
                let visuals = &mut Arc::make_mut(&mut row.row).visuals;
                let center = b.center() - row.pos.to_vec2();
                for v in &mut visuals.mesh.vertices {
                    let delta = v.pos - center;
                    v.pos = center + vec2(delta.x * wide - delta.y * slant, delta.y) * fit;
                }
                visuals.mesh_bounds = visuals.mesh.calc_bounds();
                extent = extent.union(visuals.mesh_bounds.translate(row.pos.to_vec2()));
            }
            g.mesh_bounds = extent;
        }
        line
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn word(
        &self,
        x: f32,
        y: f32,
        text: &str,
        sz: f32,
        width: f32,
        ink: Ink,
        align: Align2,
        face: Face,
    ) -> Rect {
        let g = self.lettering(text, face, sz, width);
        if !g.mesh_bounds.is_positive() {
            return Rect::from_min_size(self.xy(x, y), Vec2::ZERO);
        }
        let r = align.anchor_size(self.xy(x, y), g.mesh_bounds.size());
        let anchor = r.min - g.mesh_bounds.min.to_vec2();
        let stamp = |dx: f32, dy: f32, color| self.p.galley(anchor + vec2(dx, dy) * self.k, g.clone(), color);
        let contrast = ink.r() > 115 || ink.g() > 145;
        if face == Face::Status {
            let border = if self.c.light { PURE } else { BLACK };
            let k = (sz / 30.).clamp(0.64, 1.35);
            let outline = if self.c.light { 1.38 } else { 2.1 } * k;
            for i in 0..12 {
                let t = Vec2::angled(TAU * i as f32 / 12.);
                stamp(
                    t.x * outline + 0.35 * k,
                    t.y * outline + 1.5 * k,
                    alpha(BLACK, if self.c.light { 0.12 } else { 0.86 }),
                );
            }
            for i in 0..12 {
                let t = Vec2::angled(TAU * i as f32 / 12.) * outline;
                stamp(t.x, t.y, border);
            }
            let device = sz * self.k * self.p.ctx().pixels_per_point();
            if device >= 37. {
                for (dx, dy) in [(-0.49, 0.), (0.49, 0.), (0., -0.47), (0., 0.47)] {
                    stamp(dx * k, dy * k, ink);
                }
            }
        } else if contrast && !self.c.light && face != Face::Caption {
            stamp(0.3, 1.1, alpha(BLACK, 0.93));
        }
        stamp(0., 0., ink);
        r
    }
    pub(crate) fn panel(&self, r: Rect, radius: f32, ink: Ink, weight: f32, depth: f32) {
        let spread = if self.c.light { 0.32 } else { 0.84 };
        if depth > 0. {
            self.fill(r.translate(vec2(0., depth * self.k)), radius, alpha(BLACK, spread));
        }
        self.fill(r, radius, ink);
        self.border(r, radius, weight, BLACK);
    }
    /// Rounded convex corners, including acute cut ends. Preserve a shared border
    /// width by building the contour in device coordinates.
    pub(crate) fn rounded(&self, r: Rect, points: &[(f32, f32)], radius: f32, ink: Ink, edge: f32) {
        let mut path = Vec::with_capacity(points.len() * 8);
        let pt = |i: usize| {
            let (u, v) = points[i % points.len()];
            r.min + vec2(u * r.width(), v * r.height())
        };
        for i in 0..points.len() {
            let p = pt(i);
            let a = pt(i + points.len() - 1) - p;
            let b = pt(i + 1) - p;
            let n = (radius * self.k).min(a.length() * 0.49).min(b.length() * 0.49);
            let start = a.normalized() * n;
            let end = b.normalized() * n;
            for j in 0..=7 {
                let t = j as f32 / 7.;
                path.push(p + start * (1. - t).powi(2) + end * t * t);
            }
        }
        self.p.add(Shape::convex_polygon(path, ink, Stroke::new(edge * self.k, BLACK)));
    }
    pub(crate) fn tag(&self, r: Rect, fill: Ink, border: f32, depth: f32) {
        let cut = (r.height() / r.width() * 0.385).min(0.30);
        let points = [(cut, 0.), (1., 0.), (1. - cut, 1.), (0., 1.)];
        if depth > 0. {
            self.rounded(
                r.translate(vec2(0., depth * self.k)),
                &points,
                8.,
                alpha(BLACK, if self.c.light { 0.4 } else { 0.88 }),
                0.,
            );
        }
        self.rounded(r, &points, 8., fill, border);
    }
    /// A single round end, with a second, slanted end. The selected VPN mode
    /// mirrors this shape, the notches and halftone together.
    pub(crate) fn fin(&self, r: Rect, mirror: bool, fill: Ink, outline: f32, print: bool) {
        let w = r.width();
        let h = r.height();
        let radius = h / 2.;
        let cut = 0.46 * h;
        let corner = if print { 0.276 * h } else { 0.115 * h };
        let point = |u: f32, v: f32| r.min + vec2(if mirror { w - u } else { u }, v);
        let mut path = Vec::with_capacity(62);
        let mut curve = |first: Vec2, middle: Vec2, last: Vec2| {
            for i in 0..=10 {
                let t = i as f32 / 10.;
                let p = first * (1. - t).powi(2) + middle * 2. * t * (1. - t) + last * t * t;
                path.push(point(p.x, p.y));
            }
        };
        curve(vec2(w - corner * 1.28, 0.), vec2(w + corner * 0.25, 0.), vec2(w - corner * 0.41, corner * 1.32));
        curve(vec2(w - cut + corner * 0.48, h - corner * 1.02), vec2(w - cut, h), vec2(w - cut - corner * 1.05, h));
        for i in 0..=36 {
            let a = TAU * (0.25 + 0.5 * i as f32 / 36.);
            path.push(point(radius + radius * a.cos(), radius + radius * a.sin()));
        }
        if mirror {
            path.reverse();
        }
        self.p.add(Shape::convex_polygon(path, fill, Stroke::new(outline * self.k, BLACK)));
        if !print {
            return;
        }
        for j in 0..11 {
            for i in 0..14 {
                let u = 0.16 + h * 0.069 * (i as f32 + (j % 2) as f32 * 0.5);
                let v = h * (0.045 + j as f32 * 0.053);
                let t = (1.30 - u / h * 1.08 - v / h * 1.10).clamp(0., 1.);
                if t > 0.12 && u > v * 0.46 + h * 0.10 && (u > h * 0.20 || v > 0.15 * h) {
                    self.p.circle_filled(point(w - u, v), h * 0.048 * t, alpha(BLACK, t * 0.15));
                }
            }
        }
        for i in 0..2 {
            let u = w - cut - (0.30 + 0.182 * i as f32) * h;
            let mut path = vec![
                point(u, h),
                point(u + h * 0.174, h * 0.80),
                point(u + 0.287 * h, h * 0.80),
                point(u + 0.114 * h, h),
            ];
            if mirror {
                path.reverse();
            }
            self.p.add(Shape::convex_polygon(path, BLACK, Stroke::NONE));
        }
    }
    pub(crate) fn arrow_head(&self, x: f32, y: f32, size: f32, ink: Ink) {
        let r = size * 0.5;
        let a = self.xy(x - r * 0.40, y - r * 0.82);
        let b = self.xy(x + r * 0.42, y);
        let c = self.xy(x - r * 0.40, y + r * 0.82);
        let width = r * 0.48 * self.k;
        self.p.add(Shape::line(vec![a, b, c], Stroke::new(width, ink)));
        for p in [a, b, c] {
            self.p.circle_filled(p, width * 0.5, ink);
        }
    }
    pub(crate) fn window_control(&self, icon: Icon, x: f32, y: f32, over: bool) {
        let color = self.c.text;
        if icon == Icon::Close {
            self.dot(x, y + 0.8, 11.9, BLACK);
            self.dot(x, y, 11., if over { rgb(0xff9176) } else { CORAL });
            for s in [-1., 1.] {
                self.line((x - 4.45, y + s * 4.45), (x + 4.45, y - s * 4.45), 3.4, BLACK);
            }
        } else {
            if over {
                self.dot(x, y, 14., YELLOW);
            }
            self.icon(icon, x, y, if icon == Icon::Max { 18.1 } else { 16.9 }, if over { BLACK } else { color }, 0.);
        }
    }
    #[cfg(feature = "demo-only")]
    pub(crate) fn test_badge(&self, x: f32, y: f32, over: bool) {
        use crate::art::CC;
        self.tag(self.rect(x - 32., y - 11.4, 64., 22.8), if over { YELLOW } else { self.c.plate }, 0.7, 1.);
        self.word(x, y, "ТЕСТ", 13.45, 37., if over { BLACK } else { self.c.muted }, CC, Face::Heading);
    }
}

/// A consistent family of raised controls. Inactive buttons use the same
/// geometry, so loading a profile or entering a busy stage never shifts a row.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ButtonTone {
    Primary,
    Neutral,
    Destructive,
    Disabled,
}
impl Canvas {
    pub(crate) fn button_face(
        &self,
        r: Rect,
        icon: Option<Icon>,
        label: &str,
        tone: ButtonTone,
        over: bool,
        pressed: bool,
    ) {
        use ButtonTone::*;
        let c = self.c;
        let (bg, ink) = match tone {
            Primary => (if over { rgb(0xffe627) } else { YELLOW }, BLACK),
            Destructive => (if over { rgb(0xff8575) } else { CORAL }, BLACK),
            Neutral => (if over { c.raised } else { c.plate }, c.text),
            Disabled => (c.plate.lerp_to_gamma(c.bg, 0.42), alpha(c.muted, 0.65)),
        };
        let depth = if pressed { 0.6 } else { 2.1 };
        let r = r.shrink(1.25 * self.k).translate(vec2(0., if pressed { 1.4 * self.k } else { 0. }));
        let primary = tone == Primary || tone == Destructive;
        if primary && r.width() > r.height() * 2.2 {
            self.fin(r.translate(vec2(0., depth * self.k)), false, alpha(BLACK, 0.85), 1.7, false);
            self.fin(r, false, bg, 2.1, tone == Primary && r.width() > r.height() * 5.);
        } else {
            self.panel(r, if primary { 18. } else { 13. }, bg, 1.9, depth);
        }
        let room = r.width() / self.k;
        let mark = if icon.is_some() { 22. } else { 0. };
        let safe = if primary { (r.height() / self.k * 0.68).min(35.) } else { 14. };
        let available = (room - safe - mark).max(15.);
        let size = if r.height() / self.k >= 48. { 19.4 } else { 15.45 } * self.font;
        let face = if primary { Face::Heading } else { Face::Control };
        let width = self.lettering(label, face, size, available).mesh_bounds.width() / self.k;
        let mut origin = (r.center() - self.o) / self.k;
        if primary {
            origin.x -= 3.;
        }
        if let Some(icon) = icon {
            self.icon(icon, origin.x - width / 2. - 5.5, origin.y, if room < 156. { 13.9 } else { 16. }, ink, 0.);
        }
        self.word(origin.x + mark * 0.5, origin.y, label, size, available, ink, Align2::CENTER_CENTER, face);
    }
    pub(crate) fn inset(&self, r: Rect, hot: bool) {
        self.panel(r, 15., if self.c.light { PURE } else { rgb(0x141316) }, 2., 1.4);
        if hot {
            self.border(r, 15., 1.65, if self.c.light { rgb(0x906212) } else { YELLOW });
        }
    }
    pub(crate) fn coin(&self, x: f32, y: f32, r: f32, hot: bool) {
        self.dot(x, y + 0.9, r + 1., BLACK);
        self.dot(x, y, r, if hot { YELLOW } else { rgb(0x100f12) });
    }
}
