//! Preferences are never imported from a subscription. Only a deliberate change
//! in the installed client writes the current user's single Run value.
use std::{
    io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    NetworkManagement::{
        IpHelper::{FreeMibTable, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK},
        Ndis::IfOperStatusUp,
    },
    System::{
        Com::CoTaskMemFree,
        Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW},
    },
    UI::Shell::{FOLDERID_ProgramFilesX64, SHGetKnownFolderPath},
};
use zzzvpn_core::ipc::Phase;
const RUN: *const u16 = windows_sys::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE: *const u16 = windows_sys::w!("ZZZvpn");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Manual,
    Installed,
    Login,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Launch {
    pub demo: bool,
    pub origin: Origin,
    pub hidden: bool,
    pub connect: bool,
}
impl Launch {
    pub fn plan(origin: Origin, demo: bool, show: bool, connect: bool) -> Option<Self> {
        let at_login = origin == Origin::Login;
        if at_login && !show && !connect {
            return None;
        }
        Some(Self { demo, origin, hidden: at_login && !show, connect: at_login && connect })
    }
}
fn command(path: &Path) -> io::Result<String> {
    let path = path.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    let cmd = format!("\"{path}\" --login");
    if path.contains(['"', '\r', '\n', '\0']) || cmd.encode_utf16().count() > 260 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(cmd)
}
pub fn register(enabled: bool) -> io::Result<()> {
    if zzzvpn_core::installed::removing() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let mut folder = null_mut();
    let installed = unsafe {
        let result = SHGetKnownFolderPath(&FOLDERID_ProgramFilesX64, 0, null_mut(), &mut folder);
        if result < 0 || folder.is_null() {
            return Err(io::Error::from_raw_os_error(result));
        }
        let mut len = 0;
        while *folder.add(len) != 0 {
            len += 1;
        }
        let path = PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(folder, len)));
        CoTaskMemFree(folder.cast());
        path.join("ZZZvpn").join("ZZZvpn.exe")
    };
    if installed.canonicalize()? != std::env::current_exe()?.canonicalize()? {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let code = if enabled {
        let value: Vec<u16> = command(&installed)?.encode_utf16().chain([0]).collect();
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                VALUE,
                REG_SZ,
                value.as_ptr().cast(),
                std::mem::size_of_val(value.as_slice()) as u32,
            )
        }
    } else {
        let rc = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, VALUE) };
        if rc == 2 { 0 } else { rc }
    };
    if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code as i32)) }
}
/// Do not probe a web site: access may be deliberately blocked by the kill switch.
pub fn adapter_ready() -> bool {
    let mut table = null_mut();
    unsafe {
        if GetIfTable2(&mut table) != 0 {
            return false;
        }
        let connected = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize)
            .iter()
            .any(|r| r.OperStatus == IfOperStatusUp && r.Type != IF_TYPE_SOFTWARE_LOOPBACK);
        FreeMibTable(table.cast());
        connected
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Wait,
    Connect,
    Done,
    Missing,
    Exhausted,
}
pub struct Retry {
    due: Instant,
    attempt: usize,
    cancelled: bool,
}
impl Retry {
    const BACKOFF: [u64; 8] = [1, 2, 4, 8, 12, 16, 24, 30];
    pub fn new(now: Instant) -> Self {
        Self { due: now, attempt: 0, cancelled: false }
    }
    pub fn cancel(&mut self) {
        self.cancelled = true;
    }
    pub fn next(&mut self, now: Instant, valid: bool, ready: bool, phase: Phase) -> Step {
        if self.cancelled || phase == Phase::Connected {
            return Step::Done;
        }
        if !valid {
            return Step::Missing;
        }
        if phase.is_active() || phase == Phase::Disconnecting || now < self.due {
            return Step::Wait;
        }
        let Some(&delay) = Self::BACKOFF.get(self.attempt) else { return Step::Exhausted };
        self.attempt += 1;
        self.due = now + Duration::from_secs(delay);
        if ready { Step::Connect } else { Step::Wait }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn four_combinations_and_no_reconnect_on_open() {
        for show in [false, true] {
            for connect in [false, true] {
                let login = Launch::plan(Origin::Login, false, show, connect);
                assert_eq!(login.is_some(), show || connect);
                if let Some(l) = login {
                    assert_eq!(l.hidden, !show);
                    assert_eq!(l.connect, connect);
                }
                for o in [Origin::Manual, Origin::Installed] {
                    let m = Launch::plan(o, false, show, connect).unwrap();
                    assert!(!m.hidden && !m.connect);
                }
            }
        }
        assert_eq!(
            command(Path::new(r"C:\Program Files\ZZZvpn\ZZZvpn.exe")).unwrap(),
            r#""C:\Program Files\ZZZvpn\ZZZvpn.exe" --login"#
        );
        assert!(command(Path::new("bad\"dir")).is_err());
    }
    #[test]
    fn late_service_bounded_wait_and_manual_cancel() {
        let now = Instant::now();
        let mut r = Retry::new(now);
        assert_eq!(r.next(now, true, false, Phase::Disconnected), Step::Wait);
        assert_eq!(r.next(now, true, true, Phase::Disconnected), Step::Wait);
        let later = now + Duration::from_secs(2);
        assert_eq!(r.next(later, true, true, Phase::Disconnected), Step::Connect);
        assert_eq!(r.next(later, true, true, Phase::Connecting), Step::Wait);
        r.cancel();
        assert_eq!(r.next(later, true, true, Phase::Failed), Step::Done);
        let mut r = Retry::new(now);
        for i in 0..8 {
            assert_eq!(r.next(now + Duration::from_secs(60 * i), true, false, Phase::Failed), Step::Wait);
        }
        assert_eq!(r.next(now + Duration::from_secs(999), true, false, Phase::Failed), Step::Exhausted);
        assert_eq!(Retry::new(now).next(now, false, true, Phase::Disconnected), Step::Missing);
    }
}
