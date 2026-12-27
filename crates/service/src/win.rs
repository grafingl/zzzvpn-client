//! Общие помощники для вызова Windows API.

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::null_mut;

use windows_sys::Win32::System::Registry::{HKEY, KEY_READ, RegCloseKey, RegFlushKey, RegOpenKeyExW};

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

pub fn from_wide(text: &[u16]) -> String {
    let end = text.iter().position(|unit| *unit == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

/// Результат функций, которые возвращают BOOL и сообщают причину через GetLastError.
pub fn check(success: i32) -> io::Result<()> {
    if success == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Результат функций, которые возвращают код ошибки напрямую.
pub fn check_code(code: u32) -> io::Result<()> {
    if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code.cast_signed())) }
}

/// Записывает изменённые настройки на диск. Сама Windows делает это с задержкой,
/// и при внезапном выключении они могли бы пропасть.
pub fn flush_registry(root: HKEY, path: &str) -> io::Result<()> {
    let mut key: HKEY = null_mut();
    // SAFETY: строка завершается нулём, открытый ключ закрывается один раз.
    unsafe {
        check_code(RegOpenKeyExW(root, wide(path).as_ptr(), 0, KEY_READ, &mut key))?;
        let flushed = check_code(RegFlushKey(key));
        RegCloseKey(key);
        flushed
    }
}

/// Папка программы. Обычные пользователи не могут в неё писать.
pub fn install_dir() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    exe.parent().map(PathBuf::from).ok_or_else(|| io::ErrorKind::NotFound.into())
}
