//! Elevated, fixed-scope cleanup. No user-provided paths, recursive shell
//! commands, profile deserialization or process termination by image name.
use crate::{service, settings::Settings, win};
use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{FromRawHandle, OwnedHandle},
    },
    path::{Component, Path, PathBuf},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, INVALID_HANDLE_VALUE},
        NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, GetIpForwardTable2},
        Networking::WinSock::AF_UNSPEC,
        Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
        },
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
            },
            Registry::*,
            Threading::{
                CreateEventW, CreateMutexW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
        UI::Shell::{FOLDERID_CommonPrograms, FOLDERID_PublicDesktop},
    },
    w,
};
use zzzvpn_core::{APP_NAME, installed::*};

const BUSY: u8 = 18;
const SCOPE: u8 = 31;
const NETWORK: u8 = 32;
const FILES: u8 = 33;
const USER: u8 = 34;
const REGISTRY: u8 = 35;
const REBOOT: u8 = 36;
const ACTIVE: u8 = 37;

fn checkpoint(id: u64, stage: u32) -> Result<(), u8> {
    let rc = unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            w!("Software\\ZZZvpn\\Setup"),
            wide(id.to_string()).as_ptr(),
            REG_DWORD,
            (&raw const stage).cast(),
            4,
        )
    };
    if rc != 0 {
        return Err(REGISTRY);
    }
    Ok(())
}
fn exclusive(name: &str, signal: bool) -> Result<OwnedHandle, u8> {
    unsafe {
        let label = wide(name);
        let h =
            if signal { CreateEventW(null(), 1, 1, label.as_ptr()) } else { CreateMutexW(null(), 0, label.as_ptr()) };
        let rc = GetLastError();
        if h.is_null() {
            return Err(BUSY);
        }
        let owned = OwnedHandle::from_raw_handle(h);
        if rc == ERROR_ALREADY_EXISTS {
            return Err(BUSY);
        }
        Ok(owned)
    }
}
/// Refuse junctions at any level, including a replaced parent directory.
/// Holding these handles without FILE_SHARE_DELETE prevents a directory swap.
struct Pin {
    _held: Vec<File>,
}
impl Pin {
    fn open(path: &Path) -> io::Result<Option<Self>> {
        let mut guards = Vec::new();
        if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut here = PathBuf::new();
        for part in path.components() {
            here.push(part.as_os_str());
            if !matches!(part, Component::Normal(_)) {
                continue;
            }
            if !plain(&here)? {
                return Ok(None);
            }
            let h = OpenOptions::new()
                .access_mode(FILE_READ_ATTRIBUTES)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&here)?;
            let info = h.metadata()?;
            if !info.is_dir() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            guards.push(h);
        }
        Ok(Some(Self { _held: guards }))
    }
}
fn file(path: &Path, erase: bool) -> io::Result<()> {
    if !plain(path)? {
        return Ok(());
    }
    if !path.symlink_metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if erase {
        fs::remove_file(path)?;
        if plain(path)? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
    }
    Ok(())
}
fn remove_empty(dir: &Path) -> io::Result<()> {
    match fs::remove_dir(dir) {
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty) => Ok(()),
        result => result,
    }
}
/// Only for the application's own cache, never a profile or the installation root.
fn cache(dir: &Path, erase: bool, depth: u8) -> io::Result<()> {
    if depth > 16 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let Some(guard) = Pin::open(dir)? else { return Ok(()) };
    for item in fs::read_dir(dir)? {
        let path = item?.path();
        if plain(&path)? && path.is_dir() {
            cache(&path, erase, depth + 1)?;
        } else {
            file(&path, erase)?;
        }
    }
    drop(guard);
    if erase {
        remove_empty(dir)?;
    }
    Ok(())
}
fn marker(root: &Path) -> io::Result<bool> {
    let path = root.join(".zzzvpn.install");
    if !plain(&path)? {
        return Ok(false);
    }
    if path.metadata()?.len() > 80 || fs::read_to_string(path)?.trim() != BRAND {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(true)
}
fn owned_root(root: &Path, registered: bool) -> io::Result<bool> {
    let Some(_pin) = Pin::open(root)? else { return Ok(false) };
    if marker(root)? || registered {
        return Ok(true);
    }
    if ["ZZZvpn.exe", "ZZZvpn Service.exe", "Uninstall.exe"].iter().any(|name| product_file(&root.join(name))) {
        return Ok(true);
    }
    let client = plain(&root.join("ZZZvpn.exe"))?;
    let service = plain(&root.join("ZZZvpn Service.exe"))?;
    let engine = root.join("mihomo.exe");
    if client && service && plain(&engine)? && crate::core_process::verify(&engine).is_ok() {
        return Ok(true);
    }
    if fs::read_dir(root)?.next().is_none() {
        return Ok(false);
    }
    Err(io::ErrorKind::PermissionDenied.into())
}

fn program_tree(root: &Path, erase: bool, allow_data: bool) -> io::Result<()> {
    let Some(guard) = Pin::open(root)? else { return Ok(()) };
    let data = root.join("data");
    if let Some(data_guard) = Pin::open(&data)? {
        if !allow_data {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // Recovery, including its verified readback, must have consumed the journal.
        if erase && plain(&data.join("restore.json"))? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        file(&data.join("restore.json"), false)?;
        file(&data.join("restore.new"), erase)?;
        for name in ["core", "cache", "logs"] {
            cache(&data.join(name), erase, 0)?;
        }
        drop(data_guard);
        if erase {
            remove_empty(&data)?;
        }
    }
    let licenses = root.join("licenses");
    if let Some(lock) = Pin::open(&licenses)? {
        for name in LICENSE_FILES {
            file(&licenses.join(name), erase)?;
        }
        drop(lock);
        if erase {
            remove_empty(&licenses)?;
        }
    }
    for name in APP_FILES {
        file(&root.join(name), erase)?;
    }
    drop(guard);
    if erase {
        remove_empty(root)?;
    }
    Ok(())
}

pub fn retire_backup() -> u8 {
    let Ok(root) = directory() else { return SCOPE };
    let Ok(exe) = std::env::current_exe() else { return SCOPE };
    if exe != root.join("ZZZvpn Service.exe") || !marker(&root).unwrap_or(false) || service::verify_running().is_err() {
        return SCOPE;
    }
    let backup = root.with_file_name("ZZZvpn.previous");
    if owned_root(&backup, false)
        .and_then(|owned| {
            if owned {
                program_tree(&backup, false, false)?;
                program_tree(&backup, true, false)?;
            }
            Ok(())
        })
        .is_err()
    {
        FILES
    } else {
        0
    }
}

fn profile_data(dir: &Path, erase: bool) -> io::Result<()> {
    let Some(guard) = Pin::open(dir)? else { return Ok(()) };
    for name in PROFILE_FILES {
        file(&dir.join(name), erase)?;
    }
    drop(guard);
    if erase {
        remove_empty(dir)?;
    }
    Ok(())
}
fn user_key(sid: &str, home: &Path) -> io::Result<Option<Key>> {
    if let Some(key) = Key::user(sid)? {
        return Ok(Some(key));
    }
    let hive = home.join("NTUSER.DAT");
    if !plain(&hive)? {
        return Ok(None);
    }
    if !hive.symlink_metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut handle = null_mut();
    // Private application hive. No mount in HKU and no reads of unrelated settings.
    let rc = unsafe { RegLoadAppKeyW(wide(&hive).as_ptr(), &mut handle, KEY_READ | KEY_WRITE, REG_PROCESS_APPKEY, 0) };
    win::check_code(rc)?;
    Ok(Some(Key(handle)))
}
fn our_run(value: &OsStr, exe: &Path) -> bool {
    let raw = value.to_string_lossy();
    let raw = raw.trim();
    let plain = exe.to_string_lossy();
    raw.eq_ignore_ascii_case(&format!("\"{plain}\" --login"))
        || raw.eq_ignore_ascii_case(&format!("\"{plain}\""))
        || raw.eq_ignore_ascii_case(&format!("{plain} --login"))
}
fn profile_root(hive: &Key, home: &Path) -> io::Result<PathBuf> {
    let Some(folders) =
        hive.child(r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders", KEY_READ)?
    else {
        return Ok(home.join("AppData/Local"));
    };
    // Do not expand another account's %USERPROFILE% in the administrator's environment.
    let mut raw = [0u16; 2048];
    let mut len = std::mem::size_of_val(&raw) as u32;
    let rc = unsafe {
        RegGetValueW(
            folders.0,
            null(),
            w!("Local AppData"),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            null_mut(),
            raw.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if rc == 2 {
        return Ok(home.join("AppData/Local"));
    }
    win::check_code(rc)?;
    let value = win::from_wide(&raw);
    let path = if value.to_ascii_lowercase().starts_with(r"%userprofile%\") {
        home.join(&value[14..])
    } else {
        PathBuf::from(value)
    };
    if !path.starts_with(home) || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(path)
}
fn profile(sid: &str, home: &Path, exe: &Path, erase: bool) -> io::Result<()> {
    let Some(_home) = Pin::open(home)? else {
        // Non-existent profile directory. Do not mount or create a missing hive.
        if Key::user(sid)?.is_none() && home.ancestors().nth(1).is_some_and(Path::exists) {
            return Ok(());
        }
        return Err(io::ErrorKind::NotFound.into());
    };
    let default = home.join("AppData/Local/ZZZvpn");
    let Some(hive) = user_key(sid, home)? else { return profile_data(&default, erase) };
    let local = profile_root(&hive, home)?.join(APP_NAME);
    if let Some(run) = hive.child(RUN, KEY_QUERY_VALUE | KEY_SET_VALUE)?
        && let Some(value) = run.text(APP_NAME)?
        && our_run(&value, exe)
        && erase
    {
        win::check_code(unsafe { RegDeleteValueW(run.0, w!("ZZZvpn")) })?;
        if run.text(APP_NAME)?.is_some() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
    }
    profile_data(&local, erase)?;
    if local != default {
        profile_data(&default, erase)?;
    }
    Ok(())
}

fn inspect_link(path: &Path, target: &Path) -> io::Result<bool> {
    use windows::{
        Win32::{
            System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ},
            UI::Shell::{IShellLinkW, SLGP_RAWPATH, ShellLink},
        },
        core::{Interface, PCWSTR},
    };
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(io::Error::other)?;
        let persist: IPersistFile = link.cast().map_err(io::Error::other)?;
        persist.Load(PCWSTR(wide(path).as_ptr()), STGM_READ).map_err(io::Error::other)?;
        let mut dest = vec![0u16; 32768];
        link.GetPath(&mut dest, null_mut(), SLGP_RAWPATH.0 as u32).map_err(io::Error::other)?;
        Ok(win::from_wide(&dest).eq_ignore_ascii_case(&target.to_string_lossy()))
    }
}
fn shortcuts(target: &Path, erase: bool) -> io::Result<()> {
    for id in [&FOLDERID_PublicDesktop, &FOLDERID_CommonPrograms] {
        let dir = known_folder(id)?;
        let Some(_guard) = Pin::open(&dir)? else { continue };
        let path = dir.join("ZZZvpn.lnk");
        if plain(&path)? && inspect_link(&path, target)? {
            file(&path, erase)?;
        }
    }
    Ok(())
}
fn installed_running(root: &Path, include_core: bool) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let list = OwnedHandle::from_raw_handle(snapshot);
        let mut item = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(list.as_raw_handle(), &mut item);
        while ok != 0 {
            let name = win::from_wide(&item.szExeFile);
            if name.eq_ignore_ascii_case("ZZZvpn.exe")
                || include_core
                    && (name.eq_ignore_ascii_case("mihomo.exe") || name.eq_ignore_ascii_case("ZZZvpn Service.exe"))
            {
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, item.th32ProcessID);
                if !process.is_null() {
                    let proc = OwnedHandle::from_raw_handle(process);
                    let mut path = vec![0u16; 32768];
                    let mut len = path.len() as u32;
                    if QueryFullProcessImageNameW(proc.as_raw_handle(), 0, path.as_mut_ptr(), &mut len) != 0
                        && win::from_wide(&path).eq_ignore_ascii_case(&root.join(&name).to_string_lossy())
                    {
                        return Ok(true);
                    }
                }
            }
            ok = Process32NextW(list.as_raw_handle(), &mut item);
        }
        Ok(false)
    }
}
fn wait_stopped(root: &Path, include_core: bool) -> Result<(), u8> {
    let deadline = Instant::now() + Duration::from_secs(if include_core { 6 } else { 26 });
    while installed_running(root, include_core).map_err(|_| ACTIVE)? {
        if Instant::now() > deadline {
            return Err(if include_core { REBOOT } else { ACTIVE });
        }
        thread::sleep(Duration::from_millis(150));
    }
    Ok(())
}

// The adapter and routes belong to the lifetime of the core. Never
// delete an interface by its name. Verify the original LUID has no routes.
fn tunnel() -> io::Result<Option<u64>> {
    unsafe {
        let mut table = null_mut();
        win::check_code(GetIfTable2(&mut table))?;
        let entries = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let id = entries
            .iter()
            .find(|r| win::from_wide(&r.Alias).eq_ignore_ascii_case(APP_NAME))
            .map(|r| r.InterfaceLuid.Value);
        FreeMibTable(table.cast());
        Ok(id)
    }
}
fn tunnel_gone(original: Option<u64>) -> bool {
    if !matches!(tunnel(), Ok(None)) {
        return false;
    }
    let Some(id) = original else {
        return true;
    };
    unsafe {
        let mut table = null_mut();
        if GetIpForwardTable2(AF_UNSPEC, &mut table) != 0 {
            return false;
        }
        let routes = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let clear = !routes.iter().any(|r| r.InterfaceLuid.Value == id);
        FreeMibTable(table.cast());
        clear
    }
}
fn recover(root: &Path) -> Result<(), u8> {
    let data = root.join("data");
    let Some(_pin) = Pin::open(&data).map_err(|_| SCOPE)? else { return Ok(()) };
    let mut saved = Settings::from_folder(&data).map_err(|_| NETWORK)?;
    if saved.needs_restore() {
        saved.restore();
        saved.recover_current_user().map_err(|_| NETWORK)?;
        if saved.needs_restore() || plain(&data.join("restore.json")).map_err(|_| NETWORK)? {
            return Err(NETWORK);
        }
    }
    Ok(())
}
fn purge(id: u64) -> Result<(), u8> {
    let root = directory().map_err(|_| SCOPE)?;
    let base = root.parent().ok_or(SCOPE)?;
    let worker = base.join(format!(".ZZZvpn-remove-{id}")).join("RemoveWorker.exe");
    if std::env::current_exe().map_err(|_| SCOPE)? != worker {
        return Err(SCOPE);
    }
    let _lock = exclusive(LOCK, false)?;
    checkpoint(id, 1)?;
    let registered = registration().map_err(|_| SCOPE)?;
    let app = root.join("ZZZvpn.exe");
    let backup = root.with_file_name("ZZZvpn.previous");
    let directories = [&root, &backup];
    let mut owned = Vec::new();
    for dir in directories {
        if owned_root(dir, dir == &root && registered).map_err(|_| SCOPE)? {
            program_tree(dir, false, true).map_err(|_| SCOPE)?;
            owned.push(dir);
        }
    }
    let users = profiles().map_err(|_| USER)?;
    if users.is_empty() {
        return Err(USER);
    }
    for (sid, home) in &users {
        profile(sid, home, &app, false).map_err(|_| USER)?;
    }
    shortcuts(&app, false).map_err(|_| SCOPE)?;
    checkpoint(id, 2)?;
    let original = tunnel().map_err(|_| NETWORK)?;
    let _removing = exclusive(REMOVE_EVENT, true)?;
    wait_stopped(&root, false)?;
    service::stop_for_update().map_err(|_| NETWORK)?;
    wait_stopped(&root, true)?;
    checkpoint(id, 3)?;
    for dir in &owned {
        recover(dir)?;
    }
    if !tunnel_gone(original) {
        return Err(REBOOT);
    }
    service::uninstall(true).map_err(|_| NETWORK)?;
    if crate::leak_guard::read_policy().map_err(|_| NETWORK)? {
        return Err(NETWORK);
    }
    if has_service().map_err(|_| REBOOT)? {
        return Err(REBOOT);
    }
    checkpoint(id, 4)?;
    for (sid, home) in &users {
        profile(sid, home, &app, true).map_err(|_| USER)?;
    }
    checkpoint(id, 5)?;
    shortcuts(&app, true).map_err(|_| FILES)?;
    for dir in &owned {
        program_tree(dir, true, true).map_err(|_| FILES)?;
    }
    if registered {
        if !registration().map_err(|_| REGISTRY)? {
            return Err(REGISTRY);
        }
        win::check_code(unsafe { RegDeleteKeyExW(HKEY_LOCAL_MACHINE, wide(RECORD).as_ptr(), KEY_WOW64_64KEY, 0) })
            .map_err(|_| REGISTRY)?;
    }
    if registration().map_err(|_| REGISTRY)? || has_service().map_err(|_| REBOOT)? {
        return Err(REGISTRY);
    }
    for dir in &owned {
        if plain(dir).map_err(|_| FILES)? && APP_FILES.iter().any(|name| dir.join(name).exists()) {
            return Err(FILES);
        }
    }
    if !tunnel_gone(original) || crate::leak_guard::read_policy().map_err(|_| NETWORK)? {
        return Err(NETWORK);
    }
    checkpoint(id, 6)?;
    Ok(())
}
pub fn run(id: u64) -> u8 {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
        return SCOPE;
    }
    let result = purge(id);
    unsafe {
        CoUninitialize();
    }
    result.err().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sandbox() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "ZZZvpn-owned-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir(&d).unwrap();
        d
    }
    #[test]
    fn only_known_profile_files_and_matching_startup() {
        let d = sandbox();
        let other = d.join("ZoneVPN");
        fs::create_dir(&other).unwrap();
        let root = d.join("ZZZvpn");
        fs::create_dir(&root).unwrap();
        for name in PROFILE_FILES {
            fs::write(root.join(name), b"dummy").unwrap();
        }
        fs::write(root.join("export.txt"), b"keep").unwrap();
        fs::write(root.join("manual.zzzfp"), b"keep-encrypted-export").unwrap();
        fs::write(other.join("servers.dat"), b"keep").unwrap();
        profile_data(&root, false).unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), PROFILE_FILES.len() + 2);
        profile_data(&root, true).unwrap();
        profile_data(&root, true).unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        assert_eq!(fs::read(root.join("manual.zzzfp")).unwrap(), b"keep-encrypted-export");
        assert!(other.join("servers.dat").is_file() && root.join("export.txt").is_file());
        let client = Path::new(r"C:\Program Files\ZZZvpn\ZZZvpn.exe");
        assert!(our_run(OsStr::new(r#""C:\Program Files\ZZZvpn\ZZZvpn.exe" --login"#), client));
        assert!(!our_run(OsStr::new(r"C:\Program Files\ZoneVPN\ZoneVPN.exe"), client));
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn a_recovery_record_and_unknown_directory_stop_cleanup() {
        let d = sandbox();
        fs::write(d.join("notes.txt"), b"keep").unwrap();
        assert!(owned_root(&d, false).is_err());
        fs::write(d.join(".zzzvpn.install"), BRAND).unwrap();
        fs::create_dir(d.join("data")).unwrap();
        fs::write(d.join("data/restore.json"), b"unreadable").unwrap();
        assert!(Settings::from_folder(&d.join("data")).is_err());
        assert!(program_tree(&d, true, true).is_err());
        assert!(d.join("data/restore.json").exists());
        assert!(program_tree(&d, false, false).is_err());
        assert!(Pin::open(&d.join("../outside")).is_err());
        fs::remove_dir_all(d).unwrap();
    }
}
