//! Clock display belongs to the interactive user. Never call Set*Time here.
use std::{
    ptr::null,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::SYSTEMTIME,
    Globalization::{DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS},
    System::{
        SystemInformation::GetSystemTime,
        Time::{
            DYNAMIC_TIME_ZONE_INFORMATION as Zone, EnumDynamicTimeZoneInformation, SystemTimeToTzSpecificLocalTimeEx,
        },
    },
};
use zzzvpn_core::{
    ipc::{ClockProof, ClockReport, ClockState, Request},
    journal::SavedTimezone,
};

#[path = "clock_overlay.rs"]
mod overlay;
fn key(zone: &Zone) -> String {
    String::from_utf16_lossy(&zone.TimeZoneKeyName[..zone.TimeZoneKeyName.iter().position(|v| *v == 0).unwrap_or(128)])
}
fn find(name: &str) -> Option<Zone> {
    static ZONES: std::sync::LazyLock<std::collections::HashMap<String, Zone>> = std::sync::LazyLock::new(|| {
        let mut zones = std::collections::HashMap::new();
        let mut zone = Zone::default();
        for index in 0..1024 {
            if unsafe { EnumDynamicTimeZoneInformation(index, &mut zone) } != 0 {
                break;
            }
            zones.insert(key(&zone), zone);
        }
        zones
    });
    ZONES.get(name).copied()
}
fn home_zone(saved: &SavedTimezone) -> Option<Zone> {
    let mut zone = find(&saved.key)?;
    zone.DynamicDaylightTimeDisabled = saved.dynamic_daylight_disabled;
    zone.Bias = saved.bias;
    zone.StandardBias = saved.standard.bias;
    zone.DaylightBias = saved.daylight.bias;
    let date = |[y, m, w, d, h, n, s, ms]: [u16; 8]| SYSTEMTIME {
        wYear: y,
        wMonth: m,
        wDayOfWeek: w,
        wDay: d,
        wHour: h,
        wMinute: n,
        wSecond: s,
        wMilliseconds: ms,
    };
    zone.StandardDate = date(saved.standard.starts);
    zone.DaylightDate = date(saved.daylight.starts);
    Some(zone)
}
fn local(zone: &Zone, utc: &SYSTEMTIME) -> Option<SYSTEMTIME> {
    let mut time = SYSTEMTIME::default();
    // A named dynamic zone can still apply the historic DST rule when the
    // user opted out. In this case explicitly supply the standard bias only.
    if zone.DynamicDaylightTimeDisabled {
        use windows_sys::Win32::System::Time::{SystemTimeToTzSpecificLocalTime, TIME_ZONE_INFORMATION};
        let fixed = TIME_ZONE_INFORMATION { Bias: zone.Bias.checked_add(zone.StandardBias)?, ..Default::default() };
        return (unsafe { SystemTimeToTzSpecificLocalTime(&fixed, utc, &mut time) } != 0).then_some(time);
    }
    (unsafe { SystemTimeToTzSpecificLocalTimeEx(zone, utc, &mut time) } != 0).then_some(time)
}
fn now() -> SYSTEMTIME {
    let mut t = SYSTEMTIME::default();
    unsafe { GetSystemTime(&mut t) };
    t
}
fn format(zone: &Zone, seconds: bool) -> Option<(String, String)> {
    let time = local(zone, &now())?;
    let mut clock = [0u16; 128];
    let mut date = [0u16; 128];
    let flags = if seconds { 0 } else { TIME_NOSECONDS };
    let nt = unsafe { GetTimeFormatEx(null(), flags, &time, null(), clock.as_mut_ptr(), 128) };
    let nd = unsafe { GetDateFormatEx(null(), DATE_SHORTDATE, &time, null(), date.as_mut_ptr(), 128, null()) };
    if nt < 2 || nd < 2 {
        return None;
    }
    Some((String::from_utf16_lossy(&clock[..nt as usize - 1]), String::from_utf16_lossy(&date[..nd as usize - 1])))
}
pub fn diagnostic_time(name: &str, home: Option<&SavedTimezone>, demo_ms: Option<u64>) -> String {
    let zone = if let Some(h) = home.filter(|h| h.key == name) { home_zone(h) } else { find(name) };
    let Some(zone) = zone else { return "—".into() };
    let when = if let Some(ms) = demo_ms {
        use windows_sys::Win32::{Foundation::FILETIME, System::Time::FileTimeToSystemTime};
        // An artificial UTC epoch for the December example. The guest OS is never changed.
        let ticks = (11644473600u64 + 1798385400 + ms / 1000).saturating_mul(10_000_000);
        let stamp = FILETIME { dwHighDateTime: (ticks >> 32) as u32, dwLowDateTime: ticks as u32 };
        let mut t = SYSTEMTIME::default();
        if unsafe { FileTimeToSystemTime(&stamp, &mut t) } == 0 {
            return "—".into();
        }
        t
    } else {
        now()
    };
    local(&zone, &when).map_or_else(
        || "—".into(),
        |t| format!("{:02}:{:02} · {:02}.{:02}   {}", t.wHour, t.wMinute, t.wDay, t.wMonth, name),
    )
}

pub fn sample_time(demo: bool) -> Option<u64> {
    static ORIGIN: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    demo.then(|| ORIGIN.elapsed().as_millis() as u64)
}

pub fn home_label(status: &zzzvpn_core::ipc::Status, demo: bool) -> String {
    let home = status.clock.home.as_ref();
    let name = if demo { "W. Europe Standard Time" } else { home.map_or(status.timezone.name.as_str(), |h| &h.key) };
    let time = diagnostic_time(name, home, sample_time(demo));
    format!("Дома  {}", time.split_whitespace().next().unwrap_or("—"))
}

struct Worker {
    home: Option<SavedTimezone>,
    generation: u64,
    cancel: Sender<()>,
    reports: Receiver<(Instant, ClockProof)>,
    thread: Option<thread::JoinHandle<()>>,
    last: Option<(Instant, ClockProof)>,
    started: Instant,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.cancel.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
#[derive(Default)]
pub struct HomeClock(Option<Worker>);
impl HomeClock {
    /// A broken pipe is not a successful restoration. A live, correctly
    /// positioned cover may be dropped once Windows itself reports home again.
    pub fn awaiting_restore(&self) -> bool {
        use windows_sys::Win32::System::Time::{GetDynamicTimeZoneInformation, TIME_ZONE_ID_INVALID};
        let Some(w) = &self.0 else { return false };
        let Some(home) = &w.home else { return false };
        if w.thread.as_ref().is_none_or(|t| t.is_finished()) {
            return false;
        }
        let mut current = Zone::default();
        let state = unsafe { GetDynamicTimeZoneInformation(&mut current) };
        state == TIME_ZONE_ID_INVALID
            || key(&current) != home.key
            || current.DynamicDaylightTimeDisabled != home.dynamic_daylight_disabled
    }
    /// Keep a replacement across a disconnect request until the service
    /// acknowledges that the original zone and its automatic setting are back.
    pub fn poll(&mut self, report: &ClockReport) -> Request {
        if !report.state.needs_display() {
            if report.state == ClockState::Idle && self.awaiting_restore() {
                return Request::Status;
            }
            self.0 = None;
            return Request::Status;
        }
        if report.state == ClockState::Restoring {
            return Request::Status;
        }
        if self.0.as_ref().is_none_or(|w| w.generation != report.generation) {
            self.0 = None;
            let (cancel, rx) = mpsc::channel();
            let (tx, reports) = mpsc::sync_channel(2);
            let home = report.home.clone();
            let thread = thread::Builder::new()
                .name("home-clock".into())
                .spawn(move || {
                    let Some(zone) = home.as_ref().and_then(home_zone) else { return };
                    let Ok(mut display) = overlay::Display::prepare(&zone) else { return };
                    loop {
                        let proof = display.check(&zone);
                        if matches!(tx.try_send((Instant::now(), proof)), Err(mpsc::TrySendError::Disconnected(_))) {
                            break;
                        }
                        if proof == ClockProof::Unsupported {
                            break;
                        }
                        if !matches!(rx.recv_timeout(Duration::from_millis(210)), Err(mpsc::RecvTimeoutError::Timeout))
                        {
                            break;
                        }
                    }
                })
                .ok();
            self.0 = Some(Worker {
                home: report.home.clone(),
                generation: report.generation,
                cancel,
                reports,
                thread,
                last: None,
                started: Instant::now(),
            });
        }
        let worker = self.0.as_mut().unwrap();
        for received in worker.reports.try_iter() {
            worker.last = Some(received);
        }
        let proof = if worker.thread.as_ref().is_none_or(|t| t.is_finished()) {
            ClockProof::Unsupported
        } else if let Some((at, p)) = worker.last
            && at.elapsed() < Duration::from_secs(2)
        {
            p
        } else if worker.started.elapsed() < Duration::from_secs(2) {
            return Request::Status;
        } else {
            ClockProof::Unsupported
        };
        Request::Clock { generation: worker.generation, proof }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn utc(month: u16, minute: u16) -> SYSTEMTIME {
        SYSTEMTIME { wYear: 2026, wMonth: month, wDay: 27, wHour: 15, wMinute: minute, ..Default::default() }
    }
    #[test]
    fn clock_uses_utc_and_dynamic_rules() {
        let home = find("W. Europe Standard Time").unwrap();
        let tokyo = find("Tokyo Standard Time").unwrap();
        for m in [30, 31] {
            let at = utc(12, m);
            let h = local(&home, &at).unwrap();
            let t = local(&tokyo, &at).unwrap();
            assert_eq!((h.wDay, h.wHour, h.wMinute), (27, 16, m));
            assert_eq!((t.wDay, t.wHour, t.wMinute), (28, 0, m));
        }
        assert_eq!(local(&home, &utc(7, 30)).unwrap().wHour, 17);
        let mut standard = home;
        standard.DynamicDaylightTimeDisabled = true;
        assert_eq!(local(&standard, &utc(7, 30)).unwrap().wHour, 16);
        assert!(format(&tokyo, true).is_some());
        assert!(find("Unknown Test Zone").is_none());
    }
    #[test]
    fn regional_fractional_offsets_follow_utc() {
        let india = local(&find("India Standard Time").unwrap(), &utc(12, 30)).unwrap();
        let nepal = local(&find("Nepal Standard Time").unwrap(), &utc(12, 30)).unwrap();
        assert_eq!((india.wHour, india.wMinute), (21, 0));
        assert_eq!((nepal.wHour, nepal.wMinute), (21, 15));
        let west = find("Newfoundland Standard Time").unwrap();
        let winter = local(&west, &utc(12, 30)).unwrap();
        let summer = local(&west, &utc(7, 30)).unwrap();
        assert_eq!((winter.wHour, winter.wMinute), (12, 0));
        assert_eq!((summer.wHour, summer.wMinute), (13, 0));
    }
}
