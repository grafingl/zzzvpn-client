//! Автоматический выбор часового пояса в Windows.
//!
//! За него отвечает системная служба: параметр «Устанавливать часовой пояс
//! автоматически» — это её тип запуска.

use std::io;
use std::mem::zeroed;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::ERROR_SERVICE_DOES_NOT_EXIST;
use windows_sys::Win32::System::Services::{
    ChangeServiceConfigW, CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QUERY_SERVICE_CONFIGW,
    QueryServiceConfigW, SC_HANDLE, SC_MANAGER_CONNECT, SERVICE_CHANGE_CONFIG, SERVICE_CONTROL_STOP, SERVICE_DISABLED,
    SERVICE_NO_CHANGE, SERVICE_QUERY_CONFIG, SERVICE_STOP,
};

use crate::win::{check, wide};

const SERVICE: &str = "tzautoupdate";

/// Наибольший размер ответа по документации QueryServiceConfig.
const MAX_CONFIG: usize = 8 * 1024;

struct Handle(SC_HANDLE);

impl Handle {
    fn new(handle: SC_HANDLE) -> io::Result<Self> {
        if handle.is_null() { Err(io::Error::last_os_error()) } else { Ok(Self(handle)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: описатель открыт этой структурой и закрывается один раз.
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn open(access: u32) -> io::Result<Handle> {
    // SAFETY: строки завершаются нулём и живут до конца вызовов.
    unsafe {
        let manager = Handle::new(OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT))?;
        Handle::new(OpenServiceW(manager.0, wide(SERVICE).as_ptr(), access))
    }
}

/// Текущий тип запуска, если автоматический выбор есть в этой Windows и включён.
pub fn enabled_start_type() -> io::Result<Option<u32>> {
    Ok(read_start_type()?.filter(|&t| t != SERVICE_DISABLED))
}
pub fn observe() -> zzzvpn_core::device::report::AutoZone {
    use zzzvpn_core::device::report::AutoZone;
    match read_start_type() {
        Err(_) => AutoZone::Unknown,
        Ok(None) => AutoZone::Missing,
        Ok(Some(SERVICE_DISABLED)) => AutoZone::Disabled,
        Ok(Some(t)) => AutoZone::Enabled(t),
    }
}
fn read_start_type() -> io::Result<Option<u32>> {
    let service = match open(SERVICE_QUERY_CONFIG) {
        Err(error) if error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST.cast_signed()) => return Ok(None),
        service => service?,
    };
    // Буфер из u64, потому что структура в его начале требует выравнивания.
    let mut buffer = vec![0u64; MAX_CONFIG / size_of::<u64>()];
    let config = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    let mut needed = 0;
    // SAFETY: размер буфера передан верно, структура читается после успешного заполнения.
    let start_type = unsafe {
        check(QueryServiceConfigW(service.0, config, MAX_CONFIG as u32, &mut needed))?;
        (*config).dwStartType
    };
    Ok(Some(start_type))
}

pub fn disable() -> io::Result<()> {
    set_start_type(SERVICE_DISABLED)?;
    // Служба работает считаные секунды после событий сети, поэтому чаще всего останавливать нечего.
    if let Ok(service) = open(SERVICE_STOP) {
        // SAFETY: описатель действителен, структура состояния заполняется функцией.
        unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut zeroed()) };
    }
    Ok(())
}

pub fn set_start_type(start_type: u32) -> io::Result<()> {
    let service = open(SERVICE_CHANGE_CONFIG)?;
    // SAFETY: все параметры, кроме типа запуска, помечены как неизменяемые.
    check(unsafe {
        ChangeServiceConfigW(
            service.0,
            SERVICE_NO_CHANGE,
            start_type,
            SERVICE_NO_CHANGE,
            null(),
            null(),
            null_mut(),
            null(),
            null(),
            null(),
            null(),
        )
    })
}
