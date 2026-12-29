//! Локальные шрифты, две палитры и радиальная смена темы.
use eframe::egui::{epaint::text::VariationCoords, *};
use std::sync::{Arc, mpsc};
pub type Ink = Color32;
pub const fn rgb(v: u32) -> Ink {
    Ink::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
pub const BLACK: Ink = rgb(0x050506);
pub const PURE: Ink = rgb(0xffffff);
pub const LIME: Ink = rgb(0xb2ff00);
pub const WHITE: Ink = rgb(0xf9f8f9);
pub const YELLOW: Ink = rgb(0xfff405);
pub const CORAL: Ink = rgb(0xf86c59);
pub const ORANGE: Ink = rgb(0xff8a16);
pub const RED: Ink = rgb(0xff4851);
pub fn alpha(c: Ink, t: f32) -> Ink {
    c.gamma_multiply(t.clamp(0., 1.))
}
#[derive(Clone, Copy)]
pub struct Palette {
    pub light: bool,
    pub bg: Ink,
    pub plate: Ink,
    pub raised: Ink,
    pub edge: Ink,
    pub text: Ink,
    pub muted: Ink,
    pub green: Ink,
    pub accent: Ink,
    pub warning: Ink,
}
impl Palette {
    pub fn new(light: bool) -> Self {
        if light {
            Self {
                light,
                bg: rgb(0xf6f5f2),
                plate: rgb(0xfffefd),
                raised: rgb(0xeae8e6),
                edge: rgb(0xb5b3b0),
                text: rgb(0x100f12),
                muted: rgb(0x525056),
                green: rgb(0x85cb00),
                accent: rgb(0xd8b900),
                warning: rgb(0xc1192b),
            }
        } else {
            Self {
                light,
                bg: rgb(0x0d0c0e),
                plate: rgb(0x1d1c1e),
                raised: rgb(0x2a292c),
                edge: rgb(0x4a474e),
                text: WHITE,
                muted: rgb(0xb9b6bb),
                green: rgb(0xafff00),
                accent: YELLOW,
                warning: rgb(0xff7060),
            }
        }
    }
}
pub fn install(ctx: &Context) {
    let mut f = FontDefinitions::default();
    let fallback = f.families[&FontFamily::Proportional].clone();
    for (name, data, weight) in [
        ("speed", include_bytes!("../assets/fonts/russoone.ttf").as_slice(), 400.),
        ("impact", include_bytes!("../assets/fonts/unbounded.ttf").as_slice(), 890.),
        ("golos", include_bytes!("../assets/fonts/golostext.ttf").as_slice(), 535.),
        ("bold", include_bytes!("../assets/fonts/golostext.ttf").as_slice(), 657.),
        ("black", include_bytes!("../assets/fonts/golostext.ttf").as_slice(), 765.),
    ] {
        let mut face = FontData::from_static(data);
        face.tweak.coords = VariationCoords::new([(b"wght", weight)]);
        f.font_data.insert(name.into(), Arc::new(face));
        let family = if name == "golos" { FontFamily::Proportional } else { FontFamily::Name(name.into()) };
        f.families.insert(family, std::iter::once(name.into()).chain(fallback.clone()).collect());
    }
    ctx.set_fonts(f);
    crate::glyphs::install(ctx);
    for theme in [Theme::Light, Theme::Dark] {
        let c = Palette::new(theme == Theme::Light);
        ctx.style_mut_of(theme, |s| {
            s.interaction.selectable_labels = false;
            s.visuals.window_fill = c.plate;
            s.visuals.window_stroke = Stroke::new(2., BLACK);
            s.visuals.widgets.inactive.bg_fill = c.plate;
            s.visuals.widgets.inactive.fg_stroke = Stroke::new(1.4, c.muted);
            s.visuals.widgets.hovered.bg_fill = c.raised;
            s.visuals.widgets.hovered.fg_stroke = Stroke::new(1.6, c.text);
            // Floating scrollbars use this foreground while dragging. Keep
            // the thumb at its hover contrast, independent of custom buttons.
            s.spacing.scroll.foreground_color = true;
            s.visuals.widgets.active.bg_fill = c.raised;
            s.visuals.widgets.active.fg_stroke = Stroke::new(1.8, c.text);
            s.visuals.selection.bg_fill = rgb(0x776b00);
            s.visuals.override_text_color = Some(c.text);
            s.visuals.text_edit_bg_color = Some(c.raised);
            s.text_styles.insert(TextStyle::Body, FontId::proportional(15.));
        });
    }
}
/// Снимок прежнего кадра существует только в памяти на время перехода.
#[derive(Default)]
pub struct Wave {
    capture: Option<mpsc::Receiver<Arc<ColorImage>>>,
    old: Option<TextureHandle>,
    center: Pos2,
    age: f32,
}
impl Wave {
    pub fn active(&self) -> bool {
        self.capture.is_some() || self.old.is_some()
    }
    pub fn start(&mut self, ctx: &Context, origin: Pos2, reduced: bool, light: &mut bool) {
        if reduced {
            *light = !*light;
            return;
        }
        self.old = None;
        self.center = origin;
        self.age = 0.;
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        ctx.request_screenshot(move |pixels| {
            let _ = tx.send(pixels);
            wake.request_repaint();
        });
        self.capture = Some(rx);
    }
    pub fn update(&mut self, ctx: &Context, dt: f32, light: &mut bool) {
        self.age += dt;
        if let Some(rx) = &self.capture {
            if let Ok(data) = rx.try_recv() {
                self.old = Some(ctx.load_texture("wave", data, TextureOptions::LINEAR));
            } else if self.age < 0.24 {
                ctx.request_repaint();
                return;
            }
            self.capture = None;
            self.age = 0.;
            *light = !*light;
        }
    }
    pub fn draw(&mut self, p: &Painter, bounds: Rect) {
        let Some(old) = &self.old else { return };
        let t = (self.age / 0.61).min(1.);
        if t >= 1. {
            self.old = None;
            return;
        }
        let radius = bounds.size().length() * (1. - (1. - t).powf(2.2));
        let mut mesh = Mesh::with_texture(old.id());
        for i in 0..=124 {
            let v = Vec2::angled(std::f32::consts::TAU * i as f32 / 124.);
            for r in [radius, bounds.size().length() * 1.1] {
                let pos = self.center + v * r;
                let uv = ((pos - bounds.min) / bounds.size()).to_pos2();
                mesh.vertices.push(epaint::Vertex { pos, uv, color: Ink::WHITE });
            }
            if i > 0 {
                let n = i * 2;
                mesh.add_triangle(n - 2, n - 1, n);
                mesh.add_triangle(n, n - 1, n + 1);
            }
        }
        p.add(mesh);
        p.circle_stroke(self.center, radius, Stroke::new(5. * (1. - t), alpha(YELLOW, 1. - t)));
        p.ctx().request_repaint();
    }
}
