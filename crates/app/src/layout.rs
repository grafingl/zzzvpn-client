//! Placement is stored in physical desktop coordinates, including negative
//! monitor origins. Sizes are reprojected at the current scaling factor.
use crate::{art::Canvas, audio::Cue, physics, settings::Settings, theme::*, window::Window};
use eframe::egui::*;
use serde::{Deserialize, Serialize};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect},
    UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsZoomed},
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bounds {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    dpi: u32,
}
pub fn minimum(vertical: bool) -> Vec2 {
    if vertical { vec2(364., 524.) } else { vec2(784., 490.) }
}
pub fn preferred(vertical: bool) -> Vec2 {
    if vertical { vec2(448., 926.) } else { vec2(1120., 700.) }
}
impl Bounds {
    fn rect(self) -> RECT {
        RECT { left: self.x, top: self.y, right: self.x.saturating_add(self.w), bottom: self.y.saturating_add(self.h) }
    }
    fn within(self, work: RECT, k: f32, minimum: Vec2) -> Self {
        let ratio = k * 96. / self.dpi.clamp(48, 768) as f32;
        let width = (work.right - work.left).max(1);
        let height = (work.bottom - work.top).max(1);
        let w = ((self.w as f32 * ratio).round() as i32).max((minimum.x * k).ceil() as i32).min(width);
        let h = ((self.h as f32 * ratio).round() as i32).max((minimum.y * k).ceil() as i32).min(height);
        Self {
            x: self.x.clamp(work.left, work.right - w),
            y: self.y.clamp(work.top, work.bottom - h),
            w,
            h,
            dpi: (k * 96.).round() as u32,
        }
    }
}
#[derive(Default)]
pub struct Layout {
    current: Option<bool>,
    settle: u8,
}
impl Layout {
    pub fn update(&mut self, ctx: &Context, frame: &eframe::Frame, s: &mut Settings, native: &mut physics::Native) {
        let Some(hwnd) = physics::handle(frame) else { return };
        let k = ctx.pixels_per_point();
        let vertical = s.vertical;
        let idx = usize::from(vertical);
        native.min_size = Some(minimum(vertical));
        let mut r = RECT::default();
        // SAFETY: hwnd belongs to this frame; geometry is read on the UI thread.
        if unsafe { IsIconic(hwnd) != 0 || GetWindowRect(hwnd, &mut r) == 0 } || r.left < -30000 {
            return;
        }
        let current =
            Bounds { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top, dpi: (k * 96.).round() as u32 };
        let maximized = unsafe { IsZoomed(hwnd) != 0 };
        if self.current != Some(vertical) {
            let changed = self.current.is_some();
            self.current = Some(vertical);
            self.settle = 4;
            native.suspend();
            let wanted = preferred(vertical) * k;
            let stored = s.bounds[idx].unwrap_or_else(|| {
                if !changed {
                    current
                } else {
                    Bounds {
                        x: current.x + (current.w - wanted.x as i32) / 2,
                        y: current.y + (current.h - wanted.y as i32) / 2,
                        w: wanted.x as i32,
                        h: wanted.y as i32,
                        dpi: current.dpi,
                    }
                }
            });
            let screen = unsafe { MonitorFromRect(&stored.rect(), MONITOR_DEFAULTTONEAREST) };
            let mut monitor = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if unsafe { GetMonitorInfoW(screen, &mut monitor) } == 0 {
                return;
            }
            let b = stored.within(monitor.rcWork, k, minimum(vertical));
            if maximized {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
            }
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(
                minimum(vertical).min(vec2(b.w as f32, b.h as f32) / k),
            ));
            if current != b || changed {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(b.w as f32, b.h as f32) / k));
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(b.x as f32 / k, b.y as f32 / k)));
            }
            ctx.request_repaint();
        } else if self.settle > 0 {
            self.settle -= 1;
            ctx.request_repaint();
        } else if !maximized
            && !native.dragging()
            && !ctx.input(|i| i.pointer.any_down())
            && current.w > 100
            && current.h > 100
        {
            s.bounds[idx] = Some(current);
        }
    }
}
impl Window {
    pub fn rotate(&mut self, ctx: &Context) {
        self.rotate_pending = true;
        self.audio.play(Cue::Switch(!self.settings.vertical));
        self.mask.clear();
        ctx.request_repaint();
    }
    pub fn turn_button(&mut self, ui: &Ui, d: &Canvas, rect: Rect) {
        let title = if self.settings.vertical { "Горизонтально" } else { "Вертикально" };
        let t = self.hit(ui, d, "orientation", rect, physics::Kind::Nav, title);
        let a = Canvas { o: t.rect.center(), ..d.clone() };
        let ink = if t.over() { BLACK } else { d.c.text };
        if t.over() {
            d.fill(t.rect, 17., YELLOW);
        }
        let (x, y) = if self.settings.vertical { (10.5, 6.6) } else { (6.6, 10.5) };
        a.border(a.rect(-x, -y, x * 2., y * 2.), 3., 2., ink);
        a.line((-2., y - 3.8), (2., y - 3.8), 1.5, ink);
        self.tooltip(&t, format!("{title} · Ctrl+O"));
        if t.clicked() {
            self.rotate(ui.ctx());
        }
    }
    pub fn orientation_row(&mut self, ui: &Ui, d: &Canvas, x: f32, y: f32, width: f32) {
        let cell = (width - 9.) * 0.5;
        for (i, title) in ["Горизонтально", "Вертикально"].into_iter().enumerate() {
            let on = self.settings.vertical == (i == 1);
            if self.button(ui, d, ("orientation", i), d.rect(x + i as f32 * (cell + 9.), y, cell, 38.), title, on)
                && !on
            {
                self.rotate(ui.ctx());
            }
        }
    }
}
#[test]
fn placement_caps_size_and_origin_after_monitor_changes() {
    let old = Bounds { x: 4100, y: -800, w: 1800, h: 1400, dpi: 96 };
    let monitor = RECT { left: -1600, top: 0, right: 0, bottom: 886 };
    for (i, scale) in [1., 1.2, 1.5, 2.].into_iter().enumerate() {
        let b = old.within(monitor, scale, minimum(i % 2 == 1));
        assert!(b.x >= -1600 && b.y >= 0 && b.x + b.w <= 0 && b.y + b.h <= 886);
    }
}
