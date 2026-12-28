//! Guarded presentation over an isolated native clock control. No Explorer
//! hooks, window mutations, registry writes or clicks. The cover belongs to
//! our thread, and Windows removes it even when this process crashes.
use super::{ClockProof, Zone, format};
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, SIZE},
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DwmFlush, DwmGetWindowAttribute},
            Gdi::*,
        },
        System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW},
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext},
            Shell::{ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage},
            WindowsAndMessaging::*,
        },
    },
    w,
};

fn setting(h: HKEY, path: *const u16, key: *const u16) -> Option<u32> {
    let mut value = 0u32;
    (unsafe { RegGetValueW(h, path, key, RRF_RT_REG_DWORD, null_mut(), (&raw mut value).cast(), &mut 4) } == 0)
        .then_some(value)
}
fn hidden_by_user() -> bool {
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().any(|root| {
        setting(root, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer"), w!("HideClock"))
            == Some(1)
    })
}
fn appearance() -> (bool, bool) {
    let light = setting(
        HKEY_CURRENT_USER,
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
        w!("SystemUsesLightTheme"),
    ) == Some(1);
    let secs = setting(
        HKEY_CURRENT_USER,
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
        w!("ShowSecondsInSystemClock"),
    ) == Some(1);
    (light, secs)
}
fn class(hwnd: HWND) -> String {
    let mut name = [0u16; 96];
    let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), 96) }.max(0);
    String::from_utf16_lossy(&name[..len as usize])
}
fn pid(window: HWND) -> u32 {
    let mut id = 0;
    unsafe {
        GetWindowThreadProcessId(window, &mut id);
    }
    id
}
unsafe extern "system" fn bars(hwnd: HWND, ctx: LPARAM) -> i32 {
    if matches!(class(hwnd).as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
        unsafe {
            (*(ctx as *mut Vec<HWND>)).push(hwnd);
        }
    }
    1
}
unsafe extern "system" fn clocks(hwnd: HWND, ctx: LPARAM) -> i32 {
    if matches!(class(hwnd).as_str(), "TrayClockWClass" | "ClockButton") && unsafe { IsWindowVisible(hwnd) } != 0 {
        unsafe {
            (*(ctx as *mut Vec<HWND>)).push(hwnd);
        }
    }
    1
}
fn rect(hwnd: HWND) -> Result<RECT, ()> {
    let mut r = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut r) } == 0 {
        return Err(());
    }
    Ok(r)
}
fn fits(a: RECT, b: RECT, dpi: u32) -> bool {
    let width = (a.right - a.left) as f32 * 96. / dpi as f32;
    let height = (a.bottom - a.top) as f32 * 96. / dpi as f32;
    a.left >= b.left
        && a.right <= b.right
        && a.top >= b.top
        && a.bottom <= b.bottom
        && (50.0..=210.).contains(&width)
        && (29.0..=95.).contains(&height)
}
// A topmost clock must never sit on top of a game or full-screen video.
fn covered_by_fullscreen(bar: HWND) -> bool {
    unsafe {
        let front = GetForegroundWindow();
        if front.is_null() || front == bar || pid(front) == pid(bar) {
            return false;
        }
        let monitor = MonitorFromWindow(bar, MONITOR_DEFAULTTONULL);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
            return true;
        }
        let Ok(at) = rect(front) else {
            return true;
        };
        let m = info.rcMonitor;
        at.left <= m.left && at.top <= m.top && at.right >= m.right && at.bottom >= m.bottom && IsZoomed(front) == 0
    }
}
fn above_bar(own: HWND, bar: HWND) -> bool {
    unsafe {
        // A layered click-through control is intentionally skipped by hit testing.
        // Confirm that the real taskbar has not been raised over it.
        let mut hwnd = GetTopWindow(null_mut());
        for _ in 0..1024 {
            if hwnd.is_null() || hwnd == bar {
                return false;
            }
            if hwnd == own {
                return true;
            }
            hwnd = GetWindow(hwnd, GW_HWNDNEXT);
        }
    }
    false
}
fn available(bar: HWND, clock: HWND, own: HWND) -> Result<(RECT, u32), ()> {
    unsafe {
        let explorer = pid(GetShellWindow());
        let mut cloaked = 0u32;
        if explorer == 0
            || pid(bar) != explorer
            || pid(clock) != explorer
            || IsChild(bar, clock) == 0
            || IsWindowVisible(bar) == 0
            || IsWindowVisible(clock) == 0
            || DwmGetWindowAttribute(bar, DWMWA_CLOAKED as _, (&raw mut cloaked).cast(), 4) < 0
            || cloaked != 0
        {
            return Err(());
        }
        if covered_by_fullscreen(bar) {
            return Err(());
        }
        let r = rect(clock)?;
        let dpi = GetDpiForWindow(clock);
        if dpi == 0 || !fits(r, rect(bar)?, dpi) {
            return Err(());
        }
        for x in [r.left + 2, (r.left + r.right) / 2, r.right - 3] {
            for y in [r.top + 2, r.bottom - 3] {
                let hit = WindowFromPoint(POINT { x, y });
                if hit.is_null() || (hit != clock && hit != own && IsChild(clock, hit) == 0) {
                    return Err(());
                }
            }
        }
        Ok((r, dpi))
    }
}
#[derive(Default)]
pub(super) struct Display {
    slots: Vec<Slot>,
    shell: u32,
    monitors: i32,
    hidden: bool,
}
struct Slot {
    bar: HWND,
    clock: HWND,
    own: HWND,
    last: Option<(String, String, bool, u32, [i32; 4])>,
}
impl Drop for Slot {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.own);
        }
    }
}
fn autohide() -> bool {
    let mut info = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, ..Default::default() };
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut info) & (ABS_AUTOHIDE as usize) != 0 }
}
impl Display {
    pub(super) fn prepare(zone: &Zone) -> Result<Self, ()> {
        unsafe {
            if SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null() {
                return Err(());
            }
            let shell = pid(GetShellWindow());
            let monitors = GetSystemMetrics(SM_CMONITORS);
            let mut display = Self { shell, monitors, hidden: hidden_by_user(), ..Default::default() };
            if shell == 0 || monitors < 1 || autohide() {
                return Err(());
            }
            let mut tasks: Vec<HWND> = vec![];
            if EnumWindows(Some(bars), (&raw mut tasks) as isize) == 0 || tasks.len() != monitors as usize {
                return Err(());
            }
            for bar in tasks {
                if pid(bar) != shell {
                    return Err(());
                }
                let mut handles: Vec<HWND> = vec![];
                EnumChildWindows(bar, Some(clocks), (&raw mut handles) as isize);
                if display.hidden && handles.is_empty() {
                    continue;
                }
                if display.hidden || handles.len() != 1 {
                    return Err(());
                }
                let clock = handles[0];
                if !matches!(class(clock).as_str(), "TrayClockWClass" | "ClockButton") {
                    return Err(());
                }
                available(bar, clock, null_mut())?;
                let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
                let own = CreateWindowExW(
                    style,
                    w!("STATIC"),
                    w!("Домашнее время ZZZvpn"),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null(),
                );
                if own.is_null() {
                    return Err(());
                }
                display.slots.push(Slot { bar, clock, own, last: None });
            }
            display.paint(zone)?;
            if DwmFlush() < 0 {
                return Err(());
            }
            Ok(display)
        }
    }
    pub(super) fn check(&mut self, zone: &Zone) -> ClockProof {
        let mut message = MSG::default();
        unsafe {
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            if self.shell != pid(GetShellWindow())
                || self.monitors != GetSystemMetrics(SM_CMONITORS)
                || autohide()
                || self.hidden != hidden_by_user()
            {
                return ClockProof::Unsupported;
            }
        }
        if self.hidden {
            return ClockProof::AlreadyHidden;
        }
        if self.paint(zone).is_err() { ClockProof::Unsupported } else { ClockProof::Covered }
    }
    fn paint(&mut self, zone: &Zone) -> Result<(), ()> {
        let (light, seconds) = appearance();
        let (time, date) = format(zone, seconds).ok_or(())?;
        for slot in &mut self.slots {
            let (r, dpi) = available(slot.bar, slot.clock, slot.own)?;
            let info = (time.clone(), date.clone(), light, dpi, [r.left, r.top, r.right, r.bottom]);
            if slot.last.as_ref() != Some(&info) {
                render(slot.own, &time, &date, light, dpi, r)?;
                slot.last = Some(info);
            }
            if unsafe { IsWindowVisible(slot.own) } == 0 || !above_bar(slot.own, slot.bar) {
                return Err(());
            }
            let own = rect(slot.own)?;
            if [r.left, r.top, r.right, r.bottom] != [own.left, own.top, own.right, own.bottom] {
                return Err(());
            }
        }
        Ok(())
    }
}
struct Bitmap {
    dc: HDC,
    surface: HBITMAP,
    old: HGDIOBJ,
}
impl Bitmap {
    fn new(w: i32, h: i32) -> Result<Self, ()> {
        unsafe {
            let desktop = GetDC(null_mut());
            if desktop.is_null() {
                return Err(());
            }
            let dc = CreateCompatibleDC(desktop);
            let surface = CreateCompatibleBitmap(desktop, w, h);
            ReleaseDC(null_mut(), desktop);
            if dc.is_null() || surface.is_null() {
                if !dc.is_null() {
                    DeleteDC(dc);
                }
                if !surface.is_null() {
                    DeleteObject(surface);
                }
                return Err(());
            }
            let old = SelectObject(dc, surface);
            let bitmap = Self { dc, surface, old };
            if old.is_null() {
                return Err(());
            }
            Ok(bitmap)
        }
    }
}
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.surface);
            DeleteDC(self.dc);
        }
    }
}
fn render(hwnd: HWND, time: &str, date: &str, light: bool, dpi: u32, r: RECT) -> Result<(), ()> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let pos = POINT { x: r.left, y: r.top };
    let size = SIZE { cx: w, cy: h };
    let bitmap = Bitmap::new(w, h)?;
    let dc = bitmap.dc;
    unsafe {
        let bounds = RECT { left: 0, top: 0, right: w, bottom: h };
        let brush = CreateSolidBrush(if light { 0x00f6f5f4 } else { 0x00242424 });
        if brush.is_null() {
            return Err(());
        }
        let filled = FillRect(dc, &bounds, brush);
        DeleteObject(brush);
        if filled == 0 {
            return Err(());
        }
        SetTextColor(dc, if light { 0x00151515 } else { 0x00ffffff });
        SetBkMode(dc, TRANSPARENT as i32);
        let mut fit = false;
        for em in (10..=13).rev() {
            let font =
                CreateFontW(-((em * dpi as i32 + 48) / 96), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w!("Segoe UI"));
            if font.is_null() {
                return Err(());
            }
            let old = SelectObject(dc, font);
            if old.is_null() {
                DeleteObject(font);
                return Err(());
            }
            let text = [time.encode_utf16().collect::<Vec<_>>(), date.encode_utf16().collect::<Vec<_>>()];
            let flags = DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX;
            fit = text.iter().all(|s| {
                let mut area = RECT::default();
                DrawTextW(dc, s.as_ptr(), s.len() as i32, &mut area, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX) > 0
                    && area.right - area.left <= w - 2
                    && area.bottom - area.top <= h / 2
            });
            if fit {
                for (i, s) in text.iter().enumerate() {
                    let top = i as i32 * h / 2;
                    let mut line = RECT { left: 0, right: w, top, bottom: top + h / 2 };
                    fit &= DrawTextW(dc, s.as_ptr(), s.len() as i32, &mut line, flags) != 0;
                }
            }
            SelectObject(dc, old);
            DeleteObject(font);
            if fit {
                break;
            }
        }
        if !fit || UpdateLayeredWindow(hwnd, null_mut(), &pos, &size, dc, &POINT::default(), 0, null(), ULW_OPAQUE) == 0
        {
            return Err(());
        }
        if SetWindowPos(hwnd, HWND_TOPMOST, pos.x, pos.y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW) == 0 {
            return Err(());
        }
    }
    Ok(())
}
#[test]
fn no_cover_outside_clock_bounds() {
    let task = RECT { left: 0, right: 1920, top: 1040, bottom: 1080 };
    let mut slot = RECT { left: 1810, right: 1890, top: 1040, bottom: 1080 };
    assert!(fits(slot, task, 96));
    slot.right = 1990;
    assert!(!fits(slot, task, 96));
    slot.right = 1820;
    assert!(!fits(slot, task, 96));
}
