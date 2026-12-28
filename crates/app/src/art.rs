//! Рисование в проектных координатах 1120×700. Кнопки сохраняют неподвижные области нажатия.
use crate::settings::Settings;
use crate::theme::*;
use eframe::egui::{text::LayoutJob, *};
use std::f32::consts::TAU;
use std::{collections::HashMap, io::Cursor};

pub fn png(bytes: &[u8]) -> ColorImage {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = decoder.read_info().expect("embedded PNG");
    let mut data = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut data).unwrap();
    let size = [info.width as usize, info.height as usize];
    match info.color_type {
        png::ColorType::Rgb => ColorImage::from_rgb(size, &data[..info.buffer_size()]),
        _ => ColorImage::from_rgba_unmultiplied(size, &data[..info.buffer_size()]),
    }
}
pub struct Assets {
    pub logo: TextureHandle,
    pub grain: TextureHandle,
    flags: HashMap<&'static str, &'static [u8]>,
    loaded: HashMap<String, TextureHandle>,
}
impl Assets {
    pub fn new(ctx: &Context) -> Self {
        let mut bytes = include_bytes!("../assets/flags.bin").as_slice();
        let mut flags = HashMap::new();
        while bytes.len() >= 6 {
            let n = u32::from_le_bytes(bytes[2..6].try_into().unwrap()) as usize;
            flags.insert(std::str::from_utf8(&bytes[..2]).unwrap(), &bytes[6..6 + n]);
            bytes = &bytes[n + 6..];
        }
        let mut seed = 39_u32;
        let values = (0..128 * 128).map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        });
        let grain =
            ctx.load_texture("dither", ColorImage::from_gray_iter([128, 128], values), TextureOptions::NEAREST_REPEAT);
        let logo =
            ctx.load_texture("ZZZvpn", png(include_bytes!("../assets/ZZZvpn-alpha.png")), TextureOptions::LINEAR);
        Self { flags, loaded: HashMap::new(), logo, grain }
    }
    pub fn flag(&mut self, d: &Canvas, code: &str, x: f32, y: f32, w: f32) {
        let Some(bytes) = self.flags.get(code) else {
            d.icon(Icon::Server, x, y, w * 0.57, d.c.muted, 0.);
            return;
        };
        let tex = self
            .loaded
            .entry(code.to_owned())
            .or_insert_with(|| d.p.ctx().load_texture(code, png(bytes), TextureOptions::LINEAR));
        let mut m = Mesh::with_texture(tex.id());
        let h = w * 0.65;
        for (i, t) in [0., 0.035, 0.09, 0.17, 0.83, 0.91, 0.965, 1.].into_iter().enumerate() {
            for side in [0., 1.] {
                let u = side
                    + (1. - 2. * side)
                        * match i {
                            0 | 7 => 0.064,
                            1 | 6 => 0.022,
                            2 | 5 => 0.004,
                            _ => 0.,
                        };
                m.vertices.push(epaint::Vertex {
                    pos: d.xy(x + (u - 0.5) * w + (0.5 - t) * h * 0.27, y + (t - 0.5) * h),
                    uv: pos2(u, t),
                    color: Color32::WHITE,
                });
            }
            if i > 0 {
                let n = i as u32 * 2;
                m.add_triangle(n - 2, n - 1, n);
                m.add_triangle(n, n - 1, n + 1);
            }
        }
        d.p.add(m);
    }
}
#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Chain,
    Swap,
    More,
    Refresh,
    Menu,
    Home,
    Server,
    Star,
    Bars,
    Gear,
    Info,
    Sun,
    Moon,
    Minus,
    Max,
    Close,
    Chevron,
    Plus,
    #[cfg(any(feature = "installer", feature = "uninstaller"))]
    AudioOn,
    #[cfg(any(feature = "installer", feature = "uninstaller"))]
    AudioOff,
    Pin,
    #[cfg(any(feature = "installer", feature = "uninstaller"))]
    Check,
    Trash,
    Eye,
    Arrow,
    Up,
    Down,
    Search,
    Warn,
    Bolt,
}
#[derive(Clone)]
pub struct Canvas {
    pub p: Painter,
    pub o: Pos2,
    pub k: f32,
    pub c: Palette,
    pub font: f32,
}
impl Canvas {
    pub fn new(ui: &Ui, s: &Settings) -> Self {
        let bounds = ui.max_rect();
        if s.vertical {
            let k = (bounds.width() / 448.).min(1.55).min(bounds.height() / 505.);
            return Self {
                p: ui.painter().clone(),
                k,
                o: pos2(bounds.center().x - 224. * k, bounds.top()),
                c: Palette::new(s.light),
                font: s.scale,
            };
        }
        let k = (bounds.width() / 1120.).min(bounds.height() / 700.);
        Self {
            p: ui.painter().clone(),
            o: bounds.center() - vec2(560., 350.) * k,
            k,
            c: Palette::new(s.light),
            font: s.scale,
        }
    }
    pub fn shift(&self, x: f32, y: f32) -> Self {
        Self { o: self.o + vec2(x, y) * self.k, ..self.clone() }
    }
    pub fn fade(&self, a: f32) -> Self {
        let mut d = self.clone();
        d.p.multiply_opacity(a.clamp(0., 1.));
        d
    }
    pub fn xy(&self, x: f32, y: f32) -> Pos2 {
        self.o + vec2(x, y) * self.k
    }
    pub fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.xy(x, y), vec2(w, h) * self.k)
    }
    pub fn clip(&self, r: Rect) -> Self {
        Self { p: self.p.with_clip_rect(r), ..self.clone() }
    }
    pub fn fill(&self, r: Rect, radius: f32, c: Ink) {
        self.p.rect_filled(r, radius * self.k, c);
    }
    pub fn border(&self, r: Rect, rad: f32, width: f32, c: Ink) {
        self.p.rect_stroke(r, rad * self.k, Stroke::new(width * self.k, c), StrokeKind::Inside);
    }
    pub(crate) fn plate_surface(&self, r: Rect, rad: f32, c: Ink, depth: f32) {
        let k = self.k;
        let edge = if self.c.light { alpha(BLACK, 0.82) } else { rgb(0x080809) };
        let base = depth.max(0.) * k;
        self.p.rect_filled(r.translate(vec2(base * 0.52, base)).expand(1.05 * k), rad * k, edge);
        self.fill(r, rad, c);
        self.border(r, rad, 1.1, alpha(self.c.text, if self.c.light { 0.17 } else { 0.115 }));
    }
    pub fn plate(&self, r: Rect, rad: f32, c: Ink, depth: f32) {
        self.plate_surface(r, rad, c, depth);
        if r.width() > 340. * self.k && r.height() > 66. * self.k {
            let at = Self { o: r.max, ..self.clone() };
            at.stripes(-55., -9., 4, 5.6, alpha(if c == YELLOW { BLACK } else { self.c.text }, 0.22));
        }
    }
    /// Rounded leading edge and a clipped tail on short controls.
    pub fn sticker(&self, r: Rect, c: Ink, depth: f32) {
        let round = (r.height() * 0.44).min(20. * self.k);
        let cut = 0.36 * r.height();
        let outline = |p: Rect, fill: Ink, line: Stroke| {
            let mut pts = Vec::with_capacity(24);
            for (origin, from) in
                [(p.left_bottom() + vec2(round, -round), TAU * 0.25), (p.left_top() + vec2(round, round), TAU * 0.5)]
            {
                for i in 0..=7 {
                    pts.push(origin + Vec2::angled(from + i as f32 * TAU / 28.) * round);
                }
            }
            pts.extend([
                p.right_top() - vec2(4. * self.k, 0.),
                p.right_top() + vec2(0., 4. * self.k),
                p.right_bottom() - vec2(cut, 1.8 * self.k),
                p.right_bottom() - vec2(cut + 5. * self.k, 0.),
            ]);
            self.p.add(Shape::convex_polygon(pts, fill, line));
        };
        let depth = depth.max(0.) * self.k;
        outline(r.translate(vec2(depth * 0.61, depth)), BLACK, Stroke::new(1.6 * self.k, BLACK));
        outline(r, c, Stroke::new(1.1 * self.k, if self.c.light || c == YELLOW { BLACK } else { rgb(0x48484e) }));
    }
    pub fn digits(&self, x: f32, y: f32, text: &str, sz: f32, c: Ink) -> f32 {
        let mut at = x;
        for ch in text.chars() {
            let width = sz
                * self.font
                * match ch {
                    '.' | ',' | ':' => 0.40,
                    '—' => 1.12,
                    _ => 0.72,
                };
            self.title(at + width * 0.5, y, ch, sz, c, CC);
            at += width;
        }
        at
    }
    pub fn line(&self, a: (f32, f32), b: (f32, f32), w: f32, c: Ink) {
        self.p.line_segment([self.xy(a.0, a.1), self.xy(b.0, b.1)], Stroke::new(w * self.k, c));
    }
    pub fn poly(&self, points: &[(f32, f32)], c: Ink) {
        self.p.add(Shape::convex_polygon(points.iter().map(|&(x, y)| self.xy(x, y)).collect(), c, Stroke::NONE));
    }
    pub fn dot(&self, x: f32, y: f32, r: f32, c: Ink) {
        self.p.circle_filled(self.xy(x, y), r * self.k, c);
    }
    pub fn ring(&self, x: f32, y: f32, r: f32, w: f32, c: Ink) {
        self.p.circle_stroke(self.xy(x, y), r * self.k, Stroke::new(w * self.k, c));
    }
    #[allow(clippy::too_many_arguments)]
    pub fn arc(&self, x: f32, y: f32, r: f32, start: f32, len: f32, w: f32, c: Ink) {
        let count = (r * len.abs() * 0.32).ceil().clamp(3., 128.) as u32;
        let pts = (0..=count)
            .map(|i| self.xy(x, y) + Vec2::angled(start + len * i as f32 / count as f32) * (r * self.k))
            .collect();
        self.p.add(Shape::line(pts, Stroke::new(w * self.k, c)));
    }
    pub fn label(&self, x: f32, y: f32, text: impl ToString, sz: f32, c: Ink, align: Align2) -> Rect {
        self.p.text(self.xy(x, y), align, text, FontId::proportional(sz * self.k * self.font), c)
    }
    pub fn title(&self, x: f32, y: f32, text: impl ToString, sz: f32, c: Ink, align: Align2) -> Rect {
        self.type_at(self.xy(x, y), text.to_string(), sz, c, align, "speed")
    }
    pub fn heavy(&self, x: f32, y: f32, text: impl ToString, sz: f32, c: Ink, align: Align2) -> Rect {
        self.type_at(self.xy(x, y), text.to_string(), sz, c, align, "impact")
    }
    fn type_at(&self, pos: Pos2, text: String, sz: f32, c: Ink, align: Align2, family: &'static str) -> Rect {
        let font = FontId::new(sz * self.k * self.font, FontFamily::Name(family.into()));
        let mut job = LayoutJob::simple_singleline(text, font, c);
        job.sections[0].format.italics = true;
        if family == "speed" && sz >= 20. {
            job.sections[0].format.extra_letter_spacing =
                sz * self.k * if job.text.contains(':') { 0.098 } else { 0.018 };
        }
        let g = self.p.layout_job(job);
        let r = align.anchor_size(pos, g.size());
        self.p.galley(r.min, g, c);
        r
    }
    pub fn wrap(&self, x: f32, y: f32, w: f32, text: impl ToString, sz: f32, c: Ink) {
        let g = self.p.layout(text.to_string(), FontId::proportional(sz * self.k * self.font), c, w * self.k);
        self.p.galley(self.xy(x, y), g, c);
    }
    pub fn bars(&self, x: f32, y: f32, size: f32, delay: Option<u32>) {
        let n = match delay {
            None => 0,
            Some(0..=50) => 4,
            Some(51..=99) => 3,
            Some(100..=180) => 2,
            _ => 1,
        };
        for i in 0..4 {
            let h = size * (0.25 + i as f32 * 0.25);
            self.fill(
                self.rect(x + i as f32 * size * 0.33, y + size * 0.5 - h, size * 0.22, h),
                0.7,
                if i >= n {
                    self.c.edge
                } else if n >= 3 {
                    self.c.green
                } else {
                    ORANGE
                },
            );
        }
    }
    pub fn stripes(&self, x: f32, y: f32, n: usize, size: f32, c: Ink) {
        for i in 0..n {
            let a = x + i as f32 * size * 0.8;
            self.poly(&[(a, y + size), (a + size * 0.55, y), (a + size * 1.02, y), (a + size * 0.47, y + size)], c);
        }
    }
    pub fn icon(&self, what: Icon, x: f32, y: f32, size: f32, c: Ink, angle: f32) {
        let center = self.xy(x, y);
        let r = size * self.k * 0.5;
        let rot = emath::Rot2::from_angle(angle);
        let pt = |a: f32, b: f32| center + (rot * vec2(a, b)) * r;
        let line = |a: f32, b: f32, u: f32, v: f32, w: f32| {
            self.p.line_segment([pt(a, b), pt(u, v)], Stroke::new(r * w, c));
        };
        let dot = |a: f32, b: f32, s: f32, col: Ink| {
            self.p.circle_filled(pt(a, b), s * r, col);
        };
        let ring = |s: f32, w: f32| {
            self.p.circle_stroke(center, r * s, Stroke::new(r * w, c));
        };
        let poly = |v: &[(f32, f32)]| {
            self.p.add(Shape::convex_polygon(v.iter().map(|&(x, y)| pt(x, y)).collect(), c, Stroke::NONE));
        };
        let hole = if c == YELLOW || c == WHITE || c == self.c.green { BLACK } else { self.c.bg };
        use Icon::*;
        match what {
            Menu => {
                for h in [-0.56, 0., 0.56] {
                    line(-0.88, h, 0.88, h, 0.245);
                    dot(-0.88, h, 0.123, c);
                    dot(0.88, h, 0.123, c);
                }
            }
            Home => {
                poly(&[(-1.06, -0.06), (0., -1.), (1.06, -0.06), (0.85, 0.07), (-0.85, 0.07)]);
                for i in [-1., 1.] {
                    poly(&[
                        (0., -0.2),
                        (i * 0.85, -0.2),
                        (i * 0.85, 0.92),
                        (i * 0.23, 0.92),
                        (i * 0.23, 0.28),
                        (0., 0.28),
                    ]);
                }
                poly(&[(-0.8, -0.16), (0.8, -0.16), (0.8, 0.3), (-0.8, 0.3)]);
            }
            Server => {
                for h in [-0.48, 0.48] {
                    self.p.rect_filled(Rect::from_center_size(pt(0., h), vec2(2., 0.76) * r), 0.14 * r, c);
                    dot(0.29, h, 0.129, hole);
                    dot(0.69, h, 0.129, hole);
                }
            }
            Star => {
                let mut m = Mesh::default();
                m.colored_vertex(center, c);
                for i in 0..=10 {
                    let a = TAU * (i as f32 / 10. - 0.25);
                    let dir = rot * Vec2::angled(a);
                    let extent = if i % 2 == 0 { 1.08 } else { 0.54 };
                    m.colored_vertex(center + dir * (extent * r), c);
                    m.colored_vertex(center + dir * (extent * r + 1.), Ink::TRANSPARENT);
                    if i > 0 {
                        let j = i * 2;
                        m.add_triangle(0, j - 1, j + 1);
                        m.add_triangle(j - 1, j, j + 1);
                        m.add_triangle(j, j + 1, j + 2);
                    }
                }
                self.p.add(m);
            }
            Bars => {
                for i in 0..3 {
                    let a = -0.74 + i as f32 * 0.74;
                    line(a, 0.86, a, 0.1 - i as f32 * 0.52, 0.53);
                }
            }
            Refresh => {
                for direction in [-1., 1.] {
                    let path = (0..=17)
                        .map(|i| {
                            let a = -2.96 + i as f32 * 2.35 / 17.;
                            pt(direction * 0.84 * a.cos(), direction * 0.84 * a.sin())
                        })
                        .collect::<Vec<_>>();
                    self.p.add(Shape::line(path, Stroke::new(r * 0.22, c)));
                    let s = direction;
                    poly(&[(0.94 * s, -0.87 * s), (0.96 * s, -0.09 * s), (0.20 * s, -0.24 * s)]);
                }
            }
            More => {
                for x in [-0.66, 0., 0.66] {
                    dot(x, 0., 0.17, c);
                }
            }
            Swap => {
                line(-0.49, 0.84, -0.49, -0.8, 0.18);
                line(-0.52, -0.8, -0.99, -0.34, 0.18);
                line(-0.52, -0.8, -0.05, -0.34, 0.18);
                line(0.49, -0.84, 0.49, 0.8, 0.18);
                line(0.52, 0.8, 0.05, 0.34, 0.18);
                line(0.52, 0.8, 0.99, 0.34, 0.18);
            }
            Chain => {
                let tilt = emath::Rot2::from_angle(-std::f32::consts::FRAC_PI_4);
                for sign in [-1., 1.] {
                    let pts: Vec<_> = (0..=20)
                        .map(|i| {
                            let a = std::f32::consts::PI * (i as f32 / 20. - 0.5);
                            let u = tilt * vec2((0.69 + 0.38 * a.cos()) * sign, a.sin() * 0.38);
                            pt(u.x, u.y)
                        })
                        .collect();
                    self.p.add(Shape::line(pts, Stroke::new(r * 0.19, c)));
                    for y in [-0.38, 0.38] {
                        let a = tilt * vec2(0.69 * sign, y);
                        let b = tilt * vec2(0.04 * sign, y);
                        line(a.x, a.y, b.x, b.y, 0.19);
                    }
                }
                line(-0.37, 0.37, 0.37, -0.37, 0.2);
            }
            Gear => {
                for i in 0..8 {
                    let v = Vec2::angled(TAU * i as f32 / 8.);
                    line(v.x * 0.63, v.y * 0.63, v.x * 1.08, v.y * 1.08, 0.35);
                }
                ring(0.583, 0.376);
            }
            Info => {
                ring(0.88, 0.19);
                line(0., -0.1, 0., 0.51, 0.27);
                dot(0., -0.44, 0.144, c);
            }
            Sun => {
                ring(0.47, 0.16);
                for i in 0..8 {
                    let v = Vec2::angled(TAU * i as f32 / 8.);
                    line(v.x * 0.73, v.y * 0.73, v.x, v.y, 0.14);
                }
            }
            Moon => {
                dot(0., 0., 0.94, c);
                dot(0.42, -0.35, 0.87, self.c.bg);
            }
            Minus | Plus => {
                line(-0.85, 0., 0.85, 0., 0.22);
                if what == Plus {
                    line(0., -0.85, 0., 0.85, 0.22);
                }
            }
            Max => self.border(Rect::from_center_size(center, Vec2::splat(r * 1.6)), 0., size * 0.117, c),
            Close => {
                line(-0.73, -0.73, 0.73, 0.73, 0.24);
                line(-0.73, 0.73, 0.73, -0.73, 0.24);
            }
            Chevron => {
                line(-0.86, -0.4, 0., 0.5, 0.24);
                line(0., 0.5, 0.86, -0.4, 0.24);
                dot(0., 0.5, 0.12, c);
            }
            #[cfg(any(feature = "installer", feature = "uninstaller"))]
            AudioOn | AudioOff => {
                poly(&[(-0.88, -0.32), (-0.53, -0.32), (-0.1, -0.77), (-0.1, 0.77), (-0.53, 0.32), (-0.88, 0.32)]);
                if what == AudioOff {
                    line(0.18, -0.32, 0.79, 0.32, 0.15);
                    line(0.18, 0.32, 0.79, -0.32, 0.15);
                } else {
                    self.arc(x - size * 0.12, y, size * 0.34, -0.69, 1.38, size * 0.074, c);
                    self.arc(x - size * 0.12, y, size * 0.54, -0.76, 1.52, size * 0.07, c);
                }
            }
            Pin => {
                line(0., 0., 0., 0.95, 0.16);
                line(-0.55, -0.92, 0.55, -0.92, 0.2);
                poly(&[(-0.39, -0.9), (0.39, -0.9), (0.44, -0.13), (0.8, 0.24), (-0.8, 0.24), (-0.44, -0.13)]);
            }
            #[cfg(any(feature = "installer", feature = "uninstaller"))]
            Check => {
                line(-0.78, 0., -0.18, 0.6, 0.27);
                line(-0.24, 0.6, 0.91, -0.64, 0.27);
            }
            Trash => {
                line(-0.86, -0.56, 0.86, -0.56, 0.18);
                line(-0.32, -0.88, 0.32, -0.88, 0.2);
                poly(&[(-0.63, -0.32), (0.63, -0.32), (0.52, 0.88), (-0.52, 0.88)]);
            }
            Eye => {
                let v = (0..28)
                    .map(|i| {
                        let v = Vec2::angled(i as f32 * TAU / 28.);
                        pt(v.x, v.y * 0.63)
                    })
                    .collect();
                self.p.add(Shape::closed_line(v, Stroke::new(0.15 * r, c)));
                dot(0., 0., 0.31, c);
            }
            Arrow | Up | Down => {
                let a = match what {
                    Down => 0.,
                    Up => TAU * 0.5,
                    Arrow => -TAU * 0.25,
                    _ => TAU * 0.25,
                };
                let rot = emath::Rot2::from_angle(a);
                let v = |x, y| {
                    let q = rot * vec2(x, y);
                    (q.x, q.y)
                };
                poly(&[v(-0.3, -1.), v(0.35, -1.), v(0.25, 0.25), v(-0.4, 0.25)]);
                poly(&[v(-1., 0.05), v(0.9, 0.05), v(-0.08, 1.08)]);
            }
            Search => {
                self.p.circle_stroke(pt(-0.21, -0.21), r * 0.64, Stroke::new(r * 0.19, c));
                line(0.28, 0.28, 0.91, 0.91, 0.24);
            }
            Warn => {
                poly(&[(0., -1.), (-1., 0.86), (1., 0.86)]);
                dot(0., 0.51, 0.105, BLACK);
                self.p.line_segment([pt(0., -0.38), pt(0., 0.24)], Stroke::new(0.21 * r, BLACK));
            }
            Bolt => {
                poly(&[(0., -1.), (0.68, -1.), (0.03, 0.04), (-0.75, 0.18)]);
                poly(&[(-0.75, 0.18), (0.73, -0.24), (-0.43, 1.1), (0., 0.08)]);
            }
        }
    }
}
#[derive(Default, Clone, Copy)]
pub struct Background {
    pub time: f32,
    pub offset: Vec2,
    pub planes: Option<[Vec2; crate::backdrop::N]>,
    pub pulse: Option<f32>,
    pub connected: bool,
    pub target: Option<Pos2>,
}
impl Canvas {
    pub fn background(&self, screen: Rect, s: &Settings, art: &Assets, scene: Background) {
        let c = self.c;
        self.fill(screen, 0., c.bg);
        if s.decor < 0.001 {
            return;
        }
        let d = Self { k: screen.width() / 1120., o: screen.min, ..self.clone() };
        let scale = screen.height() / screen.width() * 1.6;
        let tint = |v: f32| alpha(c.text, v * s.decor * if c.light { 0.84 } else { 0.9 });
        // Ступенчатые молнии из отдельных выпуклых плоскостей.
        let live = if s.reduced || s.eco { 0. } else { s.decor };
        let tempo = scene.time;
        let tilt = scene.offset * live;
        for &crate::backdrop::Facet(group, points, opacity) in crate::backdrop::SHAPES {
            let delta = scene
                .planes
                .as_ref()
                .map_or_else(|| crate::backdrop::drift(group, tempo) * live + tilt * 0.26, |shifts| shifts[group]);
            let map = |(x, y): (f32, f32)| {
                let x = if x <= 0. {
                    -60.
                } else if x >= 1120. {
                    1180.
                } else {
                    x
                };
                let y = if y <= 0. {
                    -60.
                } else if y >= 700. {
                    760.
                } else {
                    y
                };
                (x + delta.x, (y + delta.y) * scale)
            };
            d.poly(&points.iter().copied().map(map).collect::<Vec<_>>(), tint(opacity));
        }
        for (right, count) in [(false, 24), (true, 13)] {
            for j in 0..15 {
                for i in 0..count {
                    let x = (i as f32 + (j % 2) as f32 * 0.5) * 20.;
                    let y = j as f32 * 17.5;
                    let v = 1. - x / (count as f32 * 20.) - y / 270.;
                    if v < 0.05 {
                        continue;
                    }
                    let (x, y) = if right { (1120. - x, 622. - y) } else { (x, y) };
                    let delta = tilt * (0.18 + v * 0.35);
                    d.dot(x + delta.x, y * scale + delta.y, 9.3 * v + 0.65, tint(0.056 + v * 0.042));
                }
            }
        }
        for (x, y) in [(445., 83.), (1062., 360.), (293., 663.)] {
            let x = x + tilt.x * 0.76;
            let y = y + tilt.y * 0.76;
            d.line((x - 11., y * scale), (x + 11., y * scale), 1.9, tint(0.145));
            d.line((x, y * scale - 11.), (x, y * scale + 11.), 1.9, tint(0.145));
        }
        if let Some(t) = scene.pulse
            && live > 0.
            && (0.0..=1.0).contains(&t)
        {
            let target = scene.target.unwrap_or(screen.center());
            let shade = if scene.connected { c.green } else { ORANGE };
            for (x, y) in [(-24., 550.), (1140., -50.), (1150., 542.), (78., -45.)] {
                let start = d.xy(x, y * scale);
                let path = target - start;
                let tip = start + path * t;
                d.p.line_segment(
                    [tip - path * 0.18, tip],
                    Stroke::new(1.7 * d.k, alpha(shade, (t * std::f32::consts::PI).sin() * live * 0.3)),
                );
            }
        }
        if s.grain {
            self.p.image(
                art.grain.id(),
                screen,
                Rect::from_min_max(Pos2::ZERO, (screen.size() / 128.).to_pos2()),
                alpha(Ink::WHITE, s.decor * 0.026),
            );
        }
    }
    /// Горизонтальная версия знака. Буквы вычерчены по диагональным граням исходного логотипа.
    pub fn wordmark(&self, x: f32, y: f32, zoom: f32, angle: f32) {
        let rot = emath::Rot2::from_angle(angle);
        let point = |u: f32, v: f32| self.xy(x, y) + (rot * vec2(u - 75., v - 19.)) * self.k * zoom;
        let shape = |pts: &[(f32, f32)], col| {
            self.p.add(Shape::convex_polygon(pts.iter().map(|&(u, v)| point(u, v)).collect(), col, Stroke::NONE));
        };
        for (dx, dy, col) in [(2., 2., ORANGE), (0., 0., YELLOW)] {
            shape(
                &[
                    (13. + dx, 4. + dy),
                    (145. + dx, 4. + dy),
                    (150. + dx, 9. + dy),
                    (138. + dx, 31. + dy),
                    (5. + dx, 33. + dy),
                ],
                col,
            );
            shape(
                &[
                    (4. + dx, 35. + dy),
                    (1. + dx, 31. + dy),
                    (14. + dx, 2. + dy),
                    (76. + dx, 1. + dy),
                    (80. + dx, 5. + dy),
                    (70. + dx, 35. + dy),
                ],
                col,
            );
        }
        shape(&[(6., 32.), (16., 5.), (77., 4.), (67., 32.)], BLACK);
        for (left, top, w, h) in [(11., 10., 21., 18.), (48., 9., 22., 19.), (29., 5., 25., 23.)] {
            let z = |u: f32, v: f32| (left + u * w + (0.5 - v) * h * 0.4, top + v * h);
            for (grow, col) in [(0.081, BLACK), (0., Ink::WHITE)] {
                shape(&[z(-grow, -grow), z(1. + grow, -grow), z(1. + grow, 0.26 + grow), z(-grow, 0.26 + grow)], col);
                shape(&[z(0.52 - grow, 0.18), z(1. + grow, 0.18), z(0.44 + grow, 0.82), z(-grow, 0.82)], col);
                shape(
                    &[z(-grow, 0.74 - grow), z(1. + grow, 0.74 - grow), z(1. + grow, 1. + grow), z(-grow, 1. + grow)],
                    col,
                );
            }
            shape(&[z(0., 0.97), z(0.98, 0.76), z(1., 1.), z(0., 1.)], rgb(0xd0d1d6));
        }
        let mut v = self.clone();
        v.font = 1.;
        v.k *= zoom;
        v.type_at(point(107., 17.), "VPN".into(), 21., BLACK, Align2::CENTER_CENTER, "impact");
    }
}
pub const LC: Align2 = Align2::LEFT_CENTER;
pub const CC: Align2 = Align2::CENTER_CENTER;
pub const RC: Align2 = Align2::RIGHT_CENTER;
