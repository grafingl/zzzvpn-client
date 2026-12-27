//! Цвета и шрифты. Светлое или тёмное оформление выбирает Windows.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Theme, Visuals,
};
use zonevpn_core::ipc::Phase;

pub const STRONG: &str = "strong";

#[derive(Clone, Copy)]
pub struct Palette {
    pub background: Color32,
    pub surface: Color32,
    pub hovered: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub success: Color32,
    pub waiting: Color32,
    pub danger: Color32,
}

const LIGHT: Palette = Palette {
    background: Color32::from_rgb(0xF4, 0xF6, 0xF9),
    surface: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    hovered: Color32::from_rgb(0xE9, 0xEE, 0xF5),
    border: Color32::from_rgb(0xD5, 0xDC, 0xE6),
    text: Color32::from_rgb(0x16, 0x21, 0x33),
    muted: Color32::from_rgb(0x55, 0x62, 0x77),
    accent: Color32::from_rgb(0x1F, 0x4E, 0x8C),
    on_accent: Color32::WHITE,
    success: Color32::from_rgb(0x12, 0x84, 0x5A),
    waiting: Color32::from_rgb(0xA8, 0x62, 0x00),
    danger: Color32::from_rgb(0xBF, 0x2F, 0x2F),
};

const DARK: Palette = Palette {
    background: Color32::from_rgb(0x12, 0x18, 0x22),
    surface: Color32::from_rgb(0x1B, 0x23, 0x30),
    hovered: Color32::from_rgb(0x26, 0x30, 0x40),
    border: Color32::from_rgb(0x33, 0x3F, 0x52),
    text: Color32::from_rgb(0xEC, 0xF0, 0xF6),
    muted: Color32::from_rgb(0x9D, 0xAA, 0xBD),
    accent: Color32::from_rgb(0x4C, 0x8B, 0xDB),
    on_accent: Color32::from_rgb(0x0B, 0x12, 0x20),
    success: Color32::from_rgb(0x2F, 0xB9, 0x82),
    waiting: Color32::from_rgb(0xE3, 0xA0, 0x3C),
    danger: Color32::from_rgb(0xF0, 0x75, 0x75),
};

impl Palette {
    pub fn of(visuals: &Visuals) -> Self {
        if visuals.dark_mode { DARK } else { LIGHT }
    }

    pub fn phase(&self, phase: Phase) -> Color32 {
        match phase {
            Phase::Disconnected => self.accent,
            Phase::Connecting | Phase::Disconnecting => self.waiting,
            Phase::Connected => self.success,
            Phase::Failed => self.danger,
        }
    }
}

pub fn apply(context: &Context) {
    context.set_fonts(fonts());
    for (theme, palette) in [(Theme::Light, LIGHT), (Theme::Dark, DARK)] {
        context.style_mut_of(theme, |style| {
            style.text_styles = [
                (TextStyle::Heading, FontId::new(20.0, FontFamily::Name(STRONG.into()))),
                (TextStyle::Body, FontId::proportional(14.0)),
                (TextStyle::Button, FontId::proportional(14.0)),
                (TextStyle::Small, FontId::proportional(12.5)),
                (TextStyle::Monospace, FontId::monospace(13.0)),
            ]
            .into();
            style.interaction.selectable_labels = false;
            let visuals = &mut style.visuals;
            visuals.panel_fill = palette.background;
            visuals.window_fill = palette.surface;
            visuals.window_stroke = Stroke::new(1.0, palette.border);
            visuals.text_edit_bg_color = Some(palette.surface);
            visuals.override_text_color = Some(palette.text);
            visuals.weak_text_color = Some(palette.muted);
            visuals.selection.bg_fill = palette.accent.gamma_multiply(0.35);
            visuals.selection.stroke = Stroke::new(1.5, palette.accent);
            for widget in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active] {
                widget.corner_radius = CornerRadius::same(6);
                widget.bg_stroke = Stroke::new(1.0, palette.border);
                widget.weak_bg_fill = palette.surface;
            }
            visuals.widgets.hovered.weak_bg_fill = palette.hovered;
        });
    }
}

/// Системный шрифт Windows; если файла нет, остаётся встроенный с кириллицей.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let regular = install(&mut fonts, "segoeui.ttf");
    let strong = install(&mut fonts, "seguisb.ttf");
    let symbols = install(&mut fonts, "seguisym.ttf");

    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let family = |first: Option<String>| {
        first.into_iter().chain(symbols.clone()).chain(fallback.iter().cloned()).collect::<Vec<_>>()
    };
    let strong = family(strong.or_else(|| regular.clone()));
    fonts.families.insert(FontFamily::Proportional, family(regular));
    fonts.families.insert(FontFamily::Name(STRONG.into()), strong);
    fonts
}

fn install(fonts: &mut FontDefinitions, file: &str) -> Option<String> {
    let windows = PathBuf::from(std::env::var_os("WINDIR")?);
    let data = std::fs::read(windows.join("Fonts").join(file)).ok()?;
    fonts.font_data.insert(file.into(), Arc::new(FontData::from_owned(data)));
    Some(file.into())
}
