//! The client uses a centred, 448-point coordinate system.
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
        let h0 = w * 0.67;
        let edge = if w >= 38. { 2.35 } else { 1.3 };
        d.rounded(
            d.rect(x - w * 0.645 - edge, y - h0 * 0.5 - edge, w * 1.29 + edge * 2., h0 + edge * 2.),
            &[(0.20, 0.), (1., 0.), (0.80, 1.), (0., 1.)],
            w * 0.092,
            BLACK,
            0.,
        );
        let h = w * 0.67;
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
                    pos: d.xy(x + (u - 0.5) * w + (0.5 - t) * h * 0.409, y + (t - 0.5) * h),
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
    Connection,
    Shield,
    Zone,
    Route,
    Entry,
    Exit,
    Single,
    Globe,
    Ping,
    Batch,
    Sort,
    Filter,
    Grip,
    Clipboard,
    Rename,
    Diagnostics,
    Login,
    Restore,
    Back,
    Favorite,
    Import,
    Stop,
    Reset,
    Save,
    Copy,
    Home,
    Server,
    Star,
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
    Repair,
    #[cfg(any(feature = "installer", feature = "uninstaller"))]
    Rotate,
    #[cfg(any(feature = "installer", feature = "uninstaller"))]
    AudioOn,
    #[cfg(any(feature = "installer", feature = "uninstaller"))]
    AudioOff,
    #[cfg(any(feature = "installer", feature = "uninstaller"))]
    Check,
    Trash,
    Eye,
    Arrow,
    Up,
    Down,
    Search,
    Warn,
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
        let k = crate::layout::column_scale(bounds.size());
        Self {
            p: ui.painter().clone(),
            k,
            o: pos2(bounds.center().x - 224. * k, bounds.top()),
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
        self.panel(r, rad, c, 2., depth.clamp(1., 3.));
    }
    pub fn plate(&self, r: Rect, rad: f32, c: Ink, depth: f32) {
        self.plate_surface(r, rad, c, depth);
    }
    pub fn line(&self, a: (f32, f32), b: (f32, f32), w: f32, c: Ink) {
        self.p.line_segment([self.xy(a.0, a.1), self.xy(b.0, b.1)], Stroke::new(w * self.k, c));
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
        let text = text.to_string();
        let kind = if sz >= 20. { crate::visual::Face::Status } else { crate::visual::Face::Heading };
        let room = if align == LC { (429. - x).max(170.) } else { 392. };
        self.word(x, y, &text, sz * self.font, room, c, align, kind)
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
        let hole = if c == BLACK {
            YELLOW
        } else if c == YELLOW || c == WHITE || c == self.c.green {
            BLACK
        } else {
            self.c.bg
        };
        use Icon::*;
        match what {
            Entry | Exit => {
                let sign = if what == Entry { 1. } else { -1. };
                line(0.06 * sign, -0.87, 0.87 * sign, -0.87, 0.16);
                line(0.87 * sign, -0.87, 0.87 * sign, 0.87, 0.16);
                line(0.06 * sign, 0.87, 0.87 * sign, 0.87, 0.16);
                line(-0.96, 0., 0.66 - sign * 0.27, 0., 0.17);
                for y in [-0.44, 0.44] {
                    line(0.66 - sign * 0.27, 0., 0.22 - sign * 0.27, y, 0.17);
                }
            }
            Back => {
                line(-0.8, 0., 0.9, 0., 0.17);
                for y in [-0.71, 0.71] {
                    line(-0.8, 0., -0.09, y, 0.17);
                }
            }
            Single => {
                ring(0.76, 0.24);
                dot(0., 0., 0.35, c);
            }
            Connection => {
                for s in [-1., 1.] {
                    self.p.circle_stroke(pt(s * 0.68, -s * 0.57), 0.24 * r, Stroke::new(0.19 * r, c));
                }
                line(-0.49, 0.41, 0.49, -0.41, 0.18);
                dot(0., 0., 0.22, c);
            }
            Shield => {
                let path = [
                    (0., -0.98),
                    (0.81, -0.66),
                    (0.74, 0.25),
                    (0.45, 0.66),
                    (0., 0.98),
                    (-0.45, 0.66),
                    (-0.74, 0.25),
                    (-0.81, -0.66),
                ];
                self.p.add(Shape::closed_line(
                    path.into_iter().map(|(x, y)| pt(x, y)).collect(),
                    Stroke::new(r * 0.185, c),
                ));
                self.p.circle_stroke(pt(0., -0.17), r * 0.20, Stroke::new(r * 0.11, c));
                self.p.rect_filled(Rect::from_center_size(pt(0., 0.14), vec2(0.64, 0.50) * r), r * 0.08, c);
                dot(0., 0.12, 0.065, if self.c.light { PURE } else { BLACK });
            }
            Globe | Zone => {
                ring(0.9, 0.15);
                line(-0.88, 0., 0.88, 0., 0.145);
                let arc = (0..36)
                    .map(|i| {
                        let v = Vec2::angled(i as f32 * TAU / 36.);
                        pt(0.39 * v.x, 0.86 * v.y)
                    })
                    .collect();
                self.p.add(Shape::closed_line(arc, Stroke::new(r * 0.135, c)));
                if what == Zone {
                    dot(0.54, 0.51, 0.6, self.c.bg);
                    self.p.circle_stroke(pt(0.54, 0.51), 0.50 * r, Stroke::new(0.14 * r, c));
                    line(0.54, 0.23, 0.54, 0.54, 0.135);
                    line(0.54, 0.54, 0.77, 0.65, 0.135);
                }
            }
            Route => {
                for (u, v) in [(-0.64, 0.66), (-0.64, -0.66), (0.68, -0.66)] {
                    self.p.circle_stroke(pt(u, v), r * 0.23, Stroke::new(0.17 * r, c));
                }
                line(-0.64, -0.44, -0.64, 0.44, 0.17);
                line(-0.64, 0.26, 0.23, 0.26, 0.17);
                line(0.23, 0.26, 0.68, -0.13, 0.17);
                line(0.68, -0.13, 0.68, -0.46, 0.17);
            }
            Ping | Batch => {
                let offset = if what == Batch { -0.41 } else { 0. };
                let h = if what == Batch { 0.6 } else { 1. };
                let points = [(-1., 0.), (-0.54, 0.), (-0.2, -0.91), (0.19, 0.87), (0.51, 0.), (1., 0.)];
                self.p.add(Shape::line(
                    points.into_iter().map(|(x, y)| pt(x, y * h + offset)).collect(),
                    Stroke::new(r * 0.17, c),
                ));
                if what == Batch {
                    for y in [0.45, 0.87] {
                        dot(-0.78, y, 0.094, c);
                        line(-0.44, y, 0.89, y, 0.16);
                    }
                }
            }
            Sort => {
                for (i, w) in [0.19, -0.05, -0.32].into_iter().enumerate() {
                    let y = i as f32 * 0.56 - 0.62;
                    line(-0.93, y, w, y, 0.18);
                }
                line(0.55, -0.77, 0.55, 0.76, 0.17);
                line(0.12, 0.35, 0.55, 0.8, 0.17);
                line(0.55, 0.8, 0.98, 0.35, 0.17);
            }
            Filter => {
                let p = [(-0.97, -0.7), (0.97, -0.7), (0.18, 0.11), (0.18, 0.75), (-0.18, 0.94), (-0.18, 0.11)];
                self.p
                    .add(Shape::closed_line(p.into_iter().map(|(x, y)| pt(x, y)).collect(), Stroke::new(r * 0.16, c)));
            }
            Grip => {
                for x in [-0.32, 0.32] {
                    for y in [-0.68, 0., 0.68] {
                        dot(x, y, 0.135, c);
                    }
                }
            }
            Clipboard => {
                self.p.rect_stroke(
                    Rect::from_two_pos(pt(-0.72, -0.72), pt(0.72, 0.92)),
                    r * 0.16,
                    Stroke::new(r * 0.185, c),
                    StrokeKind::Middle,
                );
                self.p.rect_filled(Rect::from_two_pos(pt(-0.38, -0.98), pt(0.38, -0.49)), r * 0.1, c);
                line(-0.38, 0., 0.38, 0., 0.12);
                line(-0.38, 0.38, 0.21, 0.38, 0.12);
            }
            Rename => {
                poly(&[(-0.91, 0.95), (-0.76, 0.38), (0.34, -0.72), (0.74, -0.32), (-0.34, 0.76)]);
                line(0.61, -0.82, 0.88, -0.55, 0.21);
                line(-0.08, 0.83, 0.96, 0.83, 0.15);
            }
            Diagnostics => {
                self.p.circle_stroke(pt(-0.16, -0.16), r * 0.7, Stroke::new(r * 0.16, c));
                line(0.32, 0.32, 0.93, 0.93, 0.2);
                for (i, top) in [0., -0.47, -0.28].into_iter().enumerate() {
                    let x = -0.45 + i as f32 * 0.29;
                    line(x, 0.15, x, top, 0.13);
                }
            }
            Login => {
                self.p.rect_stroke(
                    Rect::from_two_pos(pt(-0.92, -0.76), pt(0.92, 0.76)),
                    r * 0.16,
                    Stroke::new(r * 0.185, c),
                    StrokeKind::Middle,
                );
                poly(&[(-0.2, -0.38), (0.43, 0.), (-0.2, 0.38)]);
            }
            Copy => {
                self.p.rect_stroke(
                    Rect::from_two_pos(pt(-0.49, -0.39), pt(0.79, 0.93)),
                    r * 0.11,
                    Stroke::new(r * 0.14, c),
                    StrokeKind::Inside,
                );
                line(-0.85, 0.56, -0.85, -0.83, 0.14);
                line(-0.86, -0.83, 0.43, -0.83, 0.14);
                line(-0.18, 0.08, 0.49, 0.08, 0.12);
                line(-0.18, 0.43, 0.32, 0.43, 0.12);
            }
            Restore => {
                for (i, n) in [0.13, -0.13].into_iter().enumerate() {
                    let rect = Rect::from_center_size(pt(n, -n), Vec2::splat(1.29 * r));
                    if i == 1 {
                        self.p.rect_filled(rect, r * 0.09, self.c.bg);
                    }
                    self.p.rect_stroke(rect, r * 0.09, Stroke::new(r * 0.15, c), StrokeKind::Inside);
                }
            }
            Favorite => {
                self.p.add(Shape::closed_line(
                    (0..10)
                        .map(|i| {
                            let v =
                                Vec2::angled(i as f32 * TAU / 10. - TAU * 0.25) * if i % 2 == 0 { 0.99 } else { 0.50 };
                            pt(v.x, v.y)
                        })
                        .collect(),
                    Stroke::new(0.15 * r, c),
                ));
            }
            Import => {
                line(-0.95, 0.3, -0.95, 0.82, 0.17);
                line(-0.95, 0.82, 0.95, 0.82, 0.17);
                line(0.95, 0.82, 0.95, 0.3, 0.17);
                line(0., -0.98, 0., 0.29, 0.17);
                for sign in [-1., 1.] {
                    line(0., 0.32, 0.51 * sign, -0.19, 0.17);
                }
            }
            Stop => {
                ring(0.91, 0.14);
                self.p.rect_filled(Rect::from_center_size(center, Vec2::splat(0.76 * r)), 0.08 * r, c);
            }
            Reset => {
                self.arc(x, y, size * 0.41, -2.61, 4.87, size * 0.085, c);
                line(-0.75, -0.81, -0.75, -0.24, 0.17);
                line(-0.75, -0.24, -0.16, -0.24, 0.17);
            }
            Save => {
                line(-0.88, -0.04, -0.27, 0.6, 0.21);
                line(-0.27, 0.6, 0.91, -0.68, 0.21);
            }
            Home => {
                let roof = [(-1., -0.065), (-0.07, -0.94), (0.07, -0.94), (1., -0.065), (1., 0.07), (-1., 0.07)];
                poly(&roof);
                for sign in [-1., 1.] {
                    self.p.rect_filled(
                        Rect::from_min_max(pt(0.52 * sign - 0.30, -0.16), pt(0.52 * sign + 0.30, 0.91)),
                        r * 0.095,
                        c,
                    );
                }
                self.p.rect_filled(Rect::from_min_max(pt(-0.81, -0.16), pt(0.81, 0.36)), r * 0.06, c);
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
                    if i % 2 == 0 {
                        self.p.circle_filled(center + dir * (r * 0.928), r * 0.09, c);
                    }
                    let extent = if i % 2 == 0 { 1.035 } else { 0.575 };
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
                for sign in [-1., 1.] {
                    self.p.circle_stroke(pt(sign * 0.55, sign * -0.36), r * 0.35, Stroke::new(r * 0.19, c));
                }
                line(-0.26, 0.17, 0.26, -0.17, 0.17);
            }
            Gear => {
                // Short line primitives lose their square ends below a stroke width.
                // Each tooth is an actual oriented rectangle joined to the rim.
                for i in 0..8 {
                    let v = Vec2::angled(TAU * i as f32 / 8.);
                    let side = vec2(-v.y, v.x) * 0.166;
                    let tooth = [v * 0.71 - side, v - side, v + side, v * 0.71 + side];
                    self.p.add(Shape::convex_polygon(tooth.map(|p| pt(p.x, p.y)).to_vec(), c, Stroke::NONE));
                }
                ring(0.465, 0.36);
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
                // The white glyph sits on a dark coin even in light mode.
                let cutout = if c == BLACK {
                    YELLOW
                } else if c == PURE {
                    rgb(0x100f12)
                } else {
                    self.c.plate
                };
                dot(0.48, -0.41, 0.835, cutout);
            }
            Minus | Plus => {
                line(-0.85, 0., 0.85, 0., if what == Minus { 0.30 } else { 0.24 });
                if what == Plus {
                    line(0., -0.85, 0., 0.85, 0.22);
                }
            }
            Max => self.border(Rect::from_center_size(center, Vec2::splat(r * 1.6)), 0., size * 0.145, c),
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
            Repair => {
                // Open-end spanner, with a circular eye in the handle.
                line(-0.535, 0.498, 0.165, -0.19, 0.38);
                self.p.circle_stroke(pt(-0.63, 0.61), 0.105 * r, Stroke::new(r * 0.16, c));
                dot(-0.63, 0.61, 0.106, rgb(0x121214));
                let points = (0..=35)
                    .map(|i| {
                        let a = TAU * (0.012 + 0.74 * i as f32 / 35.);
                        pt(0.35 + 0.39 * a.cos(), -0.4 + 0.39 * a.sin())
                    })
                    .collect();
                self.p.add(Shape::line(points, Stroke::new(r * 0.26, c)));
            }
            #[cfg(any(feature = "installer", feature = "uninstaller"))]
            Rotate => {
                let rect = Rect::from_center_size(pt(-0.2, 0.12), vec2(1.02, 1.52) * r);
                self.p.rect_stroke(rect, 0.16 * r, Stroke::new(r * 0.18, c), StrokeKind::Inside);
                self.arc(x + 0.12 * size, y - size * 0.09, size * 0.32, -1.62, 1.77, size * 0.089, c);
                poly(&[(0.51, -0.23), (1.05, -0.2), (0.85, 0.22)]);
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
            #[cfg(any(feature = "installer", feature = "uninstaller"))]
            Check => {
                let path = [pt(-0.82, 0.04), pt(-0.225, 0.62), pt(0.85, -0.63)];
                self.p.add(Shape::line(path.to_vec(), Stroke::new(0.32 * r, c)));
                for p in path {
                    self.p.circle_filled(p, 0.16 * r, c);
                }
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
        }
    }
}
impl Canvas {
    pub fn background(&self, screen: Rect, s: &Settings, art: &Assets, time: f32, dim: f32) {
        use crate::backdrop::{Facet, SHAPES, WIDE, positions};
        let c = self.c;
        self.fill(screen, 0., c.bg);
        if s.decor < 0.001 {
            return;
        }
        let live = if s.reduced || s.eco { 0. } else { s.decor };
        let shifts = positions(time, live * 0.68);
        if live > 0. {
            self.p.ctx().request_repaint_after(std::time::Duration::from_millis(32));
        }
        let width = screen.width();
        let height = screen.height();
        let horizontal = width > height;
        // Interpolate the artwork against the base colour before 8-bit
        // quantization. An animated premultiplied overlay can flicker by a
        // colour step on this low-contrast surface. Motion stays independent.
        let contrast = 1. - dim;
        let tint = |v: f32| {
            c.bg.lerp_to_gamma(
                if c.light { rgb(0xdcdadb) } else { rgb(0x232224) },
                (s.decor * v / 0.88).clamp(0., 1.) * contrast,
            )
        };
        let (faces, grid) = if horizontal { (WIDE, vec2(1520., 960.)) } else { (SHAPES, vec2(872., 1802.)) };
        for &Facet(group, points, tone) in faces {
            let delta = shifts[group];
            let points =
                points.iter().map(|&(x, y)| screen.min + (vec2(x, y) + delta) * screen.size() / grid).collect();
            self.p.add(Shape::convex_polygon(points, tint(tone), Stroke::NONE));
        }
        let k = (width / 872.).min(height / 1260.);
        for flip in [false, true] {
            let d = shifts[0] * 0.26;
            let source = if flip { screen.right_bottom() - vec2(0., 92. * self.k) } else { screen.left_top() };
            let sign = if flip { -1. } else { 1. };
            for row in -6..19 {
                for col in -2..19 {
                    let (i, j) = (col as f32, row as f32);
                    let x = 13. + 27.3 * i - 3.65 * j + d.x;
                    let y = 20. + 8.6 * i + 25.65 * j + d.y;
                    let size =
                        (1. - x / if flip { 248. } else { 509. } - y / if flip { 443. } else { 399. }).clamp(0., 1.);
                    if size < 0.023 || x < -13. || y < -14. {
                        continue;
                    }
                    let r = (1.15 + 11.1 * size.powf(1.13)) * k;
                    let center = source + vec2(x, y) * (sign * k);
                    let ink = tint((0.78 + 0.56 * size) * if flip { 0.87 } else { 1.03 });
                    self.p.circle_filled(center, r, ink);
                    if r > 3.2 {
                        self.p.circle_filled(
                            center - vec2(0.13, 0.12) * r,
                            r * 0.78,
                            alpha(c.text, 0.014 * size * contrast),
                        );
                    }
                    if r > 2.8 {
                        self.p.circle_stroke(
                            center,
                            r - 0.42,
                            Stroke::new(0.7, alpha(c.text, 0.036 * s.decor * contrast)),
                        );
                    }
                }
            }
        }
        if s.grain {
            self.p.image(
                art.grain.id(),
                screen,
                Rect::from_min_max(Pos2::ZERO, (screen.size() / 128.).to_pos2()),
                alpha(Ink::WHITE, s.decor * 0.011 * contrast),
            );
        }
    }
    /// Horizontal version of the original stacked mark. The three overlapping
    /// Zs and the italic VPN letters are geometry and scale with the caption bar.
    pub fn wordmark(&self, x: f32, y: f32, zoom: f32, angle: f32) -> [Pos2; 9] {
        let size = self.k * zoom * 0.60;
        let rot = emath::Rot2::from_angle(angle);
        let point = |u: f32, v: f32| self.xy(x, y) + rot * vec2(u - 124., v - 29.) * size;
        let path = |pts: &[(f32, f32)], ink: Ink, stroke: f32, border: Ink| {
            self.p.add(Shape::convex_polygon(
                pts.iter().map(|(u, v)| point(*u, *v)).collect(),
                ink,
                Stroke::new(stroke * size, border),
            ));
        };
        let plate = [
            (2., 46.),
            (16., 13.),
            (23., 7.),
            (237., 6.),
            (245., 10.),
            (248., 17.),
            (230., 50.),
            (222., 54.),
            (8., 56.),
        ];
        path(&plate, YELLOW, 10., BLACK);
        for (u, v) in [(7., 48.), (23., 13.), (236., 16.), (220., 45.)] {
            self.p.circle_filled(point(u, v), size * 9., BLACK);
        }
        path(&plate, YELLOW, 2.1, rgb(0xe4c500));
        let z_bg = [
            (2., 49.),
            (16., 16.),
            (22., 9.),
            (54., 7.),
            (61., 1.),
            (95., 1.),
            (127., 9.),
            (114., 48.),
            (109., 55.),
            (8., 56.),
        ];
        path(&z_bg, BLACK, 4.2, YELLOW);
        // Interlocking letters on a single baseline with a raised centre Z.
        for (x, y, w, h) in [(11., 14., 30.5, 31.), (78., 14., 30.5, 31.), (45., 9., 28.8, 36.)] {
            let at = |u: f32, v: f32| (x + u * w, y + v * h);
            let shape = [
                at(0.49, 0.02),
                at(1.48, 0.),
                at(1.36, 0.27),
                at(0.64, 0.704),
                at(1.15, 0.658),
                at(1., 1.),
                at(0., 1.02),
                at(0.056, 0.766),
                at(0.9, 0.28),
                at(0.32, 0.306),
            ];
            self.p.add(Shape::closed_line(
                shape.iter().map(|(u, v)| point(*u, *v)).collect(),
                Stroke::new(6.6 * size, BLACK),
            ));
            for corners in [[0, 1, 2, 9], [8, 2, 3, 7], [7, 4, 5, 6]] {
                path(&corners.map(|i| shape[i]), PURE, 0.72, PURE);
            }
            path(&[at(0.01, 0.97), at(1.085, 0.80), at(1., 1.), at(0., 1.)], rgb(0xdcdce0), 0., PURE);
        }
        let letter = |v: &[(f32, f32)]| path(v, BLACK, 0., BLACK);
        letter(&[(133., 16.), (145., 16.), (144., 43.), (134., 43.)]);
        letter(&[(157., 16.), (169., 16.), (145., 43.), (134., 43.)]);
        letter(&[(170., 16.), (181., 16.), (169., 43.), (158., 43.)]);
        letter(&[(177., 16.), (195., 16.), (199., 20.), (195., 30.), (189., 34.), (171., 34.)]);
        path(&[(179., 22.), (188., 22.), (186., 27.), (177., 27.)], YELLOW, 0., BLACK);
        letter(&[(202., 16.), (213., 16.), (201., 43.), (190., 43.)]);
        letter(&[(206., 16.), (214., 16.), (221., 43.), (212., 43.)]);
        letter(&[(225., 16.), (235., 16.), (223., 43.), (212., 43.)]);
        plate.map(|(u, v)| point(u, v))
    }
}
pub const LC: Align2 = Align2::LEFT_CENTER;
pub const CC: Align2 = Align2::CENTER_CENTER;
pub const RC: Align2 = Align2::RIGHT_CENTER;
