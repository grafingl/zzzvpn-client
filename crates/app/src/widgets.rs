//! Элементы окна, которых нет в egui.

use std::f32::consts::{FRAC_PI_2, TAU};

use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Painter, Pos2, Rect, Response, Role, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use zonevpn_core::ipc::Phase;

use crate::theme::{Palette, STRONG};
use crate::tray;

const POWER_DIAMETER: f32 = 172.0;
const ROW_HEIGHT: f32 = 40.0;
const SPIN_SECONDS: f64 = 1.4;
const RADIUS: CornerRadius = CornerRadius::same(8);

/// Главная кнопка: цвет показывает состояние, подпись — что произойдёт при нажатии.
pub fn power_button(ui: &mut Ui, phase: Phase) -> Response {
    let palette = Palette::of(ui.visuals());
    let enabled = phase != Phase::Disconnecting;
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(POWER_DIAMETER), sense);
    let label = tray::label(phase);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));

    let color = palette.phase(phase);
    let center = rect.center();
    let radius = POWER_DIAMETER / 2.0;
    let hover = ui.ctx().animate_bool(response.id, response.hovered() && enabled);
    let pressed = if response.is_pointer_button_down_on() { 2.0 } else { 0.0 };

    let painter = ui.painter();
    painter.circle_filled(center, radius, color.gamma_multiply(0.10 + 0.08 * hover));
    let disc = radius - 15.0 - pressed;
    painter.circle_filled(center, disc, color);
    painter.circle_filled(center, disc, Color32::WHITE.gamma_multiply(0.07 * hover));

    let ring = radius - 4.0;
    match phase {
        Phase::Connecting | Phase::Disconnecting => {
            let turn = (ui.input(|input| input.time) / SPIN_SECONDS).fract() as f32 * TAU;
            arc(painter, center, ring, turn, TAU * 0.28, Stroke::new(4.0, color));
            ui.ctx().request_repaint();
        }
        Phase::Connected => _ = painter.circle_stroke(center, ring, Stroke::new(3.0, color)),
        Phase::Disconnected | Phase::Failed => {}
    }
    if response.has_focus() {
        painter.circle_stroke(center, radius, Stroke::new(1.5, palette.text));
    }

    power_glyph(painter, center - vec2(0.0, 16.0), palette.on_accent);
    let font = FontId::new(17.0, FontFamily::Name(STRONG.into()));
    painter.text(center + vec2(0.0, 32.0), Align2::CENTER_CENTER, label, font, palette.on_accent);
    if enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response }
}

fn power_glyph(painter: &Painter, center: Pos2, color: Color32) {
    const GAP: f32 = 0.75;
    let stroke = Stroke::new(5.0, color);
    arc(painter, center, 18.0, GAP - FRAC_PI_2, TAU - 2.0 * GAP, stroke);
    let stem = [center - vec2(0.0, 23.0), center - vec2(0.0, 3.0)];
    painter.line_segment(stem, stroke);
    for end in stem {
        painter.circle_filled(end, stroke.width / 2.0, color);
    }
}

fn arc(painter: &Painter, center: Pos2, radius: f32, start: f32, length: f32, stroke: Stroke) {
    const STEPS: u16 = 48;
    let point = |step: u16| {
        let angle = start + length * f32::from(step) / f32::from(STEPS);
        center + radius * vec2(angle.cos(), angle.sin())
    };
    let points: Vec<Pos2> = (0..=STEPS).map(point).collect();
    for end in [points[0], points[points.len() - 1]] {
        painter.circle_filled(end, stroke.width / 2.0, stroke.color);
    }
    painter.add(Shape::line(points, stroke));
}

/// Переключатель из двух положений. Возвращает новое значение, если его выбрали.
pub fn switch<T: Copy + PartialEq>(ui: &mut Ui, current: T, options: [(T, &str); 2]) -> Option<T> {
    let palette = Palette::of(ui.visuals());
    let size = vec2(220.0, 36.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(rect, RADIUS, palette.surface, Stroke::new(1.0, palette.border), StrokeKind::Inside);

    let mut chosen = None;
    for (index, (value, label)) in options.into_iter().enumerate() {
        let half = vec2(size.x / 2.0, size.y);
        let cell = Rect::from_min_size(rect.min + vec2(half.x * index as f32, 0.0), half).shrink(3.0);
        let response =
            ui.interact(cell, ui.scope_id().with(label), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let selected = value == current;
        response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, label));

        let (fill, text) = match (selected, response.hovered()) {
            (true, _) => (palette.accent, palette.on_accent),
            (false, true) => (palette.hovered, palette.text),
            (false, false) => (Color32::TRANSPARENT, palette.muted),
        };
        let border = if response.has_focus() { palette.text } else { Color32::TRANSPARENT };
        ui.painter().rect(cell, CornerRadius::same(6), fill, Stroke::new(1.5, border), StrokeKind::Inside);
        ui.painter().text(cell.center(), Align2::CENTER_CENTER, label, FontId::proportional(14.0), text);
        if response.clicked() && !selected {
            chosen = Some(value);
        }
    }
    chosen
}

/// Строка списка серверов.
pub fn server_row(ui: &mut Ui, name: &str, selected: bool, mark: Color32) -> Response {
    let palette = Palette::of(ui.visuals());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, selected, name));
    if ui.is_rect_visible(rect) {
        let fill = match (selected, response.hovered() || response.context_menu_opened()) {
            (true, _) => palette.surface,
            (false, true) => palette.hovered,
            (false, false) => Color32::TRANSPARENT,
        };
        let border = match (response.has_focus(), selected) {
            (true, _) => palette.text,
            (false, true) => palette.border,
            (false, false) => Color32::TRANSPARENT,
        };
        ui.painter().rect(rect, RADIUS, fill, Stroke::new(1.0, border), StrokeKind::Inside);

        let dot = pos2(rect.left() + 18.0, rect.center().y);
        if selected {
            ui.painter().circle_filled(dot, 5.0, mark);
        } else {
            ui.painter().circle_stroke(dot, 4.5, Stroke::new(1.5, palette.border));
        }
        let color = if selected { palette.text } else { palette.muted };
        let left = dot.x + 16.0;
        let mut text = LayoutJob::simple_singleline(name.into(), FontId::proportional(14.0), color);
        text.wrap = TextWrapping::truncate_at_width(rect.right() - 12.0 - left);
        let text = ui.painter().layout_job(text);
        ui.painter().galley(pos2(left, rect.center().y - text.size().y / 2.0), text, color);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Кнопка во всю ширину окна.
pub fn wide_button(ui: &mut Ui, label: &str) -> Response {
    let palette = Palette::of(ui.visuals());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let fill = if response.hovered() { palette.hovered } else { palette.surface };
    let border = if response.has_focus() { palette.text } else { palette.border };
    ui.painter().rect(rect, RADIUS, fill, Stroke::new(1.0, border), StrokeKind::Inside);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, FontId::proportional(14.5), palette.text);
    response.on_hover_cursor(CursorIcon::PointingHand)
}
