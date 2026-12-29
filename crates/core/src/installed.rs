//! Fixed application-owned names and read-only setup discovery.
//! Never construct a removal target from a command-line argument.
use std::{
    ffi::{OsStr, OsString},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ACCESS_DENIED, ERROR_NO_MORE_ITEMS, GetLastError},
        Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
        System::{Com::CoTaskMemFree, Registry::*, Services::*, Threading::OpenEventW},
        UI::Shell::{FOLDERID_ProgramFilesX64, SHGetKnownFolderPath},
    },
    core::GUID,
    w,
};

pub const LOCK: &str = r"Global\ZZZvpn.Install.27C48D34";
pub const REMOVE_EVENT: &str = r"Global\ZZZvpn.Removing.27C48D34";
pub const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const RECORD: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\ZZZvpn";
pub const PROFILE_FILES: &[&str] = &["servers.dat", "servers.new", "ui.json", "demo.json", "ui.tmp", "demo.tmp"];
pub const APP_FILES: &[&str] = &[
    "ZZZvpn.exe",
    "ZZZvpn Service.exe",
    "Uninstall.exe",
    "mihomo.exe",
    "README.md",
    "DEVICE.md", // Optional legacy manual, removed only from a verified older installation.
    "ASSETS.md",
    "mihomo-LICENSE.txt",
    "mihomo-SOURCE.txt",
    ".zzzvpn.install",
];
pub const LICENSE_FILES: &[&str] = &[
    "flags-MIT.txt",
    "golostext-OFL.txt",
    "russoone-OFL.txt",
    "unbounded-OFL.txt",
    "Interface-Sounds-CC0.txt",
    "UI-Audio-CC0.txt",
];
pub const BRAND: &str = "ZZZvpn/27C48D34";
pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}
pub fn removing() -> bool {
    unsafe {
        let h = OpenEventW(0x00100000, 0, wide(REMOVE_EVENT).as_ptr());
        if h.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        CloseHandle(h);
        true
    }
}
pub fn known_folder(id: &GUID) -> io::Result<PathBuf> {
    let mut path = null_mut();
    unsafe {
        let hr = SHGetKnownFolderPath(id, 0x4000, null_mut(), &mut path);
        if hr < 0 || path.is_null() {
            return Err(io::Error::from_raw_os_error(hr));
        }
        let mut len = 0;
        while *path.add(len) != 0 {
            len += 1
        }
        let result = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(path, len)));
        CoTaskMemFree(path.cast());
        Ok(result)
    }
}
pub fn program_files() -> io::Result<PathBuf> {
    known_folder(&FOLDERID_ProgramFilesX64)
}
pub fn directory() -> io::Result<PathBuf> {
    Ok(program_files()?.join(crate::APP_NAME))
}
pub fn plain(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(info) if info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => {
            Err(io::ErrorKind::PermissionDenied.into())
        }
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
pub struct Key(pub HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
impl Key {
    pub fn user(sid: &str) -> io::Result<Option<Self>> {
        Self::open(HKEY_USERS, sid, KEY_READ)
    }
    pub fn child(&self, path: &str, access: u32) -> io::Result<Option<Self>> {
        Self::open(self.0, path, access)
    }
    fn open(root: HKEY, path: &str, access: u32) -> io::Result<Option<Self>> {
        let mut handle = null_mut();
        let code = unsafe { RegOpenKeyExW(root, wide(path).as_ptr(), 0, access | KEY_WOW64_64KEY, &mut handle) };
        match code {
            0 => Ok(Some(Key(handle))),
            2 | 3 => Ok(None),
            n => Err(io::Error::from_raw_os_error(n as i32)),
        }
    }
    pub fn text(&self, key: &str) -> io::Result<Option<OsString>> {
        let mut buf = vec![0u16; 32768];
        let mut bytes = (buf.len() * 2) as u32;
        let code = unsafe {
            RegGetValueW(
                self.0,
                null(),
                wide(key).as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        match code {
            2 | 3 => Ok(None),
            0 => Ok(Some(OsString::from_wide(&buf[..buf.iter().position(|v| *v == 0).unwrap_or(buf.len())]))),
            n => Err(io::Error::from_raw_os_error(n as i32)),
        }
    }
}
pub fn profiles() -> io::Result<Vec<(String, PathBuf)>> {
    let list = Key::open(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList", KEY_READ)?
        .ok_or(io::ErrorKind::NotFound)?;
    let mut users = Vec::new();
    for i in 0.. {
        let mut sid = [0u16; 256];
        let mut n = 256;
        let code =
            unsafe { RegEnumKeyExW(list.0, i, sid.as_mut_ptr(), &mut n, null(), null_mut(), null_mut(), null_mut()) };
        if code == ERROR_NO_MORE_ITEMS {
            break;
        }
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        let sid = String::from_utf16_lossy(&sid[..n as usize]);
        if !(sid.starts_with("S-1-5-21-") || sid.starts_with("S-1-12-1-"))
            || !sid[2..].chars().all(|c| c == '-' || c.is_ascii_digit())
        {
            continue;
        }
        let entry = Key::open(list.0, &sid, KEY_READ)?.ok_or(io::ErrorKind::NotFound)?;
        let path = PathBuf::from(entry.text("ProfileImagePath")?.ok_or(io::ErrorKind::InvalidData)?);
        if !path.is_absolute() || path.parent().is_none() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        users.push((sid, path));
    }
    Ok(users)
}
/// Recognise a partial installation without executing, loading as a DLL,
/// or trusting a path supplied in an uninstall string.
pub fn product_file(file: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    if !matches!(plain(file), Ok(true)) {
        return false;
    }
    let path = wide(file);
    unsafe {
        let n = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        if n == 0 || n > 4 * 1024 * 1024 {
            return false;
        }
        let mut data = vec![0u32; (n as usize).div_ceil(4)];
        if GetFileVersionInfoW(path.as_ptr(), 0, n, data.as_mut_ptr().cast()) == 0 {
            return false;
        }
        for block in [
            w!("\\StringFileInfo\\041904b0\\ProductName"),
            w!("\\StringFileInfo\\040904b0\\ProductName"),
            w!("\\StringFileInfo\\000004b0\\ProductName"),
        ] {
            let mut field = null_mut();
            let mut len = 0;
            if VerQueryValueW(data.as_ptr().cast(), block, &mut field, &mut len) != 0
                && !field.is_null()
                && (1..=64).contains(&len)
            {
                let name = std::slice::from_raw_parts(field.cast::<u16>(), len as usize);
                if String::from_utf16_lossy(name).trim_end_matches('\0') == crate::APP_NAME {
                    return true;
                }
            }
        }
        false
    }
}
pub fn registration() -> io::Result<bool> {
    let Some(k) = Key::open(HKEY_LOCAL_MACHINE, RECORD, KEY_READ)? else { return Ok(false) };
    let name = k.text("DisplayName")?.ok_or(io::ErrorKind::InvalidData)?;
    let icon = k.text("DisplayIcon")?;
    let path = directory()?.join("ZZZvpn.exe");
    if name != crate::APP_NAME || icon.is_some_and(|p| !p.eq_ignore_ascii_case(path.as_os_str())) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(true)
}
pub fn has_service() -> io::Result<bool> {
    unsafe {
        let manager = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
        if manager.is_null() {
            return Err(io::Error::last_os_error());
        }
        let handle = OpenServiceW(manager, w!("ZZZvpn"), SERVICE_QUERY_STATUS);
        let err = GetLastError();
        CloseServiceHandle(manager);
        if !handle.is_null() {
            CloseServiceHandle(handle);
            return Ok(true);
        }
        match err {
            1060 => Ok(false),
            ERROR_ACCESS_DENIED => Ok(true),
            _ => Err(io::Error::from_raw_os_error(err as i32)),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InstallState {
    pub app: bool,
    pub service: bool,
    pub registered: bool,
    pub data: bool,
    pub incomplete: bool,
}
impl InstallState {
    pub fn update(self) -> bool {
        self.app || self.service || self.registered || self.incomplete
    }
    pub fn removable(self) -> bool {
        self.update() || self.data
    }
    pub fn complete(self) -> bool {
        self.app && self.service && self.registered && !self.incomplete
    }
}
pub fn inspect() -> InstallState {
    let Ok(dir) = directory() else { return InstallState::default() };
    let file = |name: &str| dir.join(name).is_file();
    let app = file("ZZZvpn.exe");
    let registered = registration().unwrap_or(false);
    let svc = file("ZZZvpn Service.exe");
    let service = has_service().unwrap_or(false);
    let previous = dir.with_file_name("ZZZvpn.previous");
    let incomplete = svc
        || app
        || file("Uninstall.exe")
        || file(".zzzvpn.install")
        || file("data/restore.json")
        || previous.join("ZZZvpn Service.exe").is_file()
        || previous.join(".zzzvpn.install").is_file();
    let check = |p: PathBuf| PROFILE_FILES.iter().any(|name| p.join(crate::APP_NAME).join(name).is_file());
    let data = std::env::var_os("LOCALAPPDATA").is_some_and(|p| check(p.into()))
        || profiles().unwrap_or_default().into_iter().any(|(_, p)| check(p.join("AppData/Local")))
        || Key::open(HKEY_CURRENT_USER, RUN, KEY_READ)
            .ok()
            .flatten()
            .is_some_and(|k| k.text(crate::APP_NAME).ok().flatten().is_some());
    InstallState {
        app,
        service,
        registered,
        data,
        incomplete: incomplete && !(app && svc && file("Uninstall.exe") && file("mihomo.exe") && registered && service),
    }
}
#[test]
fn detect_partial_data_and_fresh_without_side_effects() {
    let empty = InstallState::default();
    assert!(!empty.removable() && !empty.update());
    let data = InstallState { data: true, ..empty };
    assert!(data.removable() && !data.update());
    for present in [
        InstallState { app: true, ..empty },
        InstallState { service: true, ..empty },
        InstallState { incomplete: true, ..empty },
    ] {
        assert!(present.update() && !present.complete());
    }
    let full = InstallState { app: true, registered: true, service: true, ..empty };
    assert!(full.complete() && full.removable());
}
