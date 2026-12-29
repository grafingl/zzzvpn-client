//! Placement is stored in physical desktop coordinates, including negative
//! monitor origins. Sizes are reprojected at the current scaling factor.
use crate::{physics, settings::Settings};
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
pub const COLUMN: f32 = 448.;
pub fn landscape(size: Vec2) -> bool {
    size.x >= size.y * 1.10 && size.x >= 628.
}
pub fn column_scale(screen: Vec2) -> f32 {
    let width = if landscape(screen) { COLUMN * 2. + 12. } else { COLUMN };
    (screen.x / width).min(screen.y / 650.).clamp(0.1, 2.4)
}
/// Switch by resizing the real window. The same code also handles dragging
/// across the breakpoint, snapping and maximising, without a second UI tree.
pub(crate) fn rotate(ctx: &Context, frame: &eframe::Frame, target: Vec2, minimum: Vec2) {
    let Some(hwnd) = physics::handle(frame) else {
        return;
    };
    let mut window = RECT::default();
    let mut monitor = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: this window is owned by the UI thread, and both buffers are writable.
    if unsafe {
        GetWindowRect(hwnd, &mut window) == 0
            || GetMonitorInfoW(MonitorFromRect(&window, MONITOR_DEFAULTTONEAREST), &mut monitor) == 0
    } {
        return;
    }
    let scale = ctx.pixels_per_point();
    let work = monitor.rcWork;
    let limit = vec2((work.right - work.left) as f32, (work.bottom - work.top) as f32) / scale;
    let min = minimum.min(limit);
    let next = target.min(limit).max(min);
    let middle =
        pos2(window.left as f32 + window.right as f32, window.top as f32 + window.bottom as f32) / (2. * scale);
    let origin = pos2(work.left as f32, work.top as f32) / scale;
    let position = (middle - next * 0.5).clamp(origin, origin + (limit - next).max(Vec2::ZERO));
    ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
    ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(min));
    ctx.send_viewport_cmd(ViewportCommand::OuterPosition(position));
    ctx.send_viewport_cmd(ViewportCommand::InnerSize(next));
    ctx.request_repaint();
}

pub fn minimum() -> Vec2 {
    vec2(364., 524.)
}
pub fn preferred() -> Vec2 {
    vec2(448., 926.)
}
pub fn load_bounds<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Bounds>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Current(Bounds),
        Legacy([Option<Bounds>; 2]),
        Other(serde::de::IgnoredAny),
    }
    Ok(match Stored::deserialize(deserializer)? {
        Stored::Current(b) => Some(b),
        Stored::Legacy([_, b]) => b,
        Stored::Other(_) => None,
    })
}
impl Bounds {
    fn logical_size(self) -> Vec2 {
        vec2(self.w as f32, self.h as f32) * (96. / self.dpi.clamp(48, 768) as f32)
    }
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
impl Settings {
    fn remember_window(&mut self, current: Bounds) {
        if let Some(last) = self.bounds
            && landscape(last.logical_size()) != landscape(current.logical_size())
        {
            self.alternate_bounds = Some(last);
        }
        self.bounds = Some(current);
    }

    fn size_for(&self, wide: bool) -> Vec2 {
        [self.bounds, self.alternate_bounds]
            .into_iter()
            .flatten()
            .filter(|b| b.w > 100 && b.h > 100)
            .map(Bounds::logical_size)
            .find(|&size| landscape(size) == wide)
            .unwrap_or_else(|| if wide { vec2(944., 636.) } else { preferred() })
    }
}

#[derive(Default)]
pub struct Layout {
    placed: bool,
    turn: bool,
    settle: u8,
}
impl Layout {
    pub fn turn(&mut self, ctx: &Context) {
        self.turn = true;
        ctx.request_repaint();
    }
    pub fn update(&mut self, ctx: &Context, frame: &eframe::Frame, s: &mut Settings, native: &mut physics::Native) {
        let Some(hwnd) = physics::handle(frame) else { return };
        let k = ctx.pixels_per_point();
        native.min_size = Some(minimum());
        let mut r = RECT::default();
        // SAFETY: hwnd belongs to this frame; geometry is read on the UI thread.
        if unsafe { IsIconic(hwnd) != 0 || GetWindowRect(hwnd, &mut r) == 0 } || r.left < -30000 {
            return;
        }
        let current =
            Bounds { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top, dpi: (k * 96.).round() as u32 };
        let maximized = unsafe { IsZoomed(hwnd) != 0 };
        let normal = !maximized
            && !native.dragging()
            && !ctx.input(|i| i.pointer.any_down())
            && current.w > 100
            && current.h > 100;
        if std::mem::take(&mut self.turn) {
            // Save the outgoing dimensions before requesting a native resize.
            // A maximized window is temporary and must never overwrite either size.
            if normal && self.placed {
                s.remember_window(current);
            }
            let next = s.size_for(!landscape(ctx.viewport_rect().size()));
            self.settle = 5;
            native.suspend();
            rotate(ctx, frame, next, minimum());
            return;
        }
        if !self.placed {
            self.placed = true;
            self.settle = 4;
            native.suspend();
            let stored = s.bounds.unwrap_or(current);
            let screen = unsafe { MonitorFromRect(&stored.rect(), MONITOR_DEFAULTTONEAREST) };
            let mut monitor = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if unsafe { GetMonitorInfoW(screen, &mut monitor) } == 0 {
                return;
            }
            let b = stored.within(monitor.rcWork, k, minimum());
            if maximized {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
            }
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(minimum().min(vec2(b.w as f32, b.h as f32) / k)));
            if current != b {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(b.w as f32, b.h as f32) / k));
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(b.x as f32 / k, b.y as f32 / k)));
            }
            ctx.request_repaint();
        } else if self.settle > 0 {
            self.settle -= 1;
            ctx.request_repaint();
        } else if normal {
            s.remember_window(current);
        }
    }
}
#[test]
fn placement_caps_size_and_origin_after_monitor_changes() {
    let old = Bounds { x: 4100, y: -800, w: 1800, h: 1400, dpi: 96 };
    let monitor = RECT { left: -1600, top: 0, right: 0, bottom: 886 };
    for scale in [1., 1.25, 1.5, 2.] {
        let b = old.within(monitor, scale, minimum());
        assert!(b.x >= -1600 && b.y >= 0 && b.x + b.w <= 0 && b.y + b.h <= 886);
    }
}

#[test]
fn one_or_two_columns_fit_between_fixed_bars() {
    for size in [minimum(), preferred(), vec2(944., 636.), vec2(1366., 768.), vec2(1920., 1080.), vec2(630., 565.)] {
        let scale = column_scale(size);
        let columns = if landscape(size) { 2. } else { 1. };
        assert!(scale * COLUMN * columns <= size.x + 0.01);
        assert!(size.y / scale - crate::shell::TOP - crate::shell::BOTTOM >= 454.9);
    }
}

#[test]
fn rotating_remembers_the_last_normal_size_in_both_orientations() {
    let mut prefs = Settings::default();
    let bounds = |w, h, dpi| Bounds { x: 45, y: 52, w, h, dpi };
    assert_eq!(prefs.size_for(false), preferred());
    assert_eq!(prefs.size_for(true), vec2(944., 636.));
    prefs.remember_window(bounds(410, 786, 96));
    prefs.remember_window(bounds(413, 783, 96));
    prefs.remember_window(bounds(944, 636, 96));
    prefs.remember_window(bounds(754, 558, 96));
    let mut restored: Settings = serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
    assert_eq!(restored.size_for(false), vec2(413., 783.));
    assert_eq!(restored.size_for(true), vec2(754., 558.));
    restored.remember_window(bounds(826, 1566, 192));
    assert_eq!(restored.size_for(false), vec2(413., 783.));
    assert_eq!(restored.size_for(true), vec2(754., 558.));
    restored.remember_window(bounds(1200, 810, 144));
    assert_eq!(restored.size_for(true), vec2(800., 540.));
    assert_eq!(restored.size_for(false), vec2(413., 783.));
}

#[test]
fn profiles_with_just_one_size_keep_it_on_first_rotation() {
    let mut prefs: Settings =
        serde_json::from_str(r#"{"bounds":{"x":-218,"y":0,"w":500,"h":888,"dpi":96},"stars":[5]}"#).unwrap();
    assert_eq!(prefs.size_for(true), vec2(944., 636.));
    prefs.remember_window(Bounds { x: 0, y: 0, w: 944, h: 636, dpi: 96 });
    assert_eq!(prefs.size_for(false), vec2(500., 888.));
    assert!(prefs.stars.contains(&5));
}
