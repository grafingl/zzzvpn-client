//! Связь со службой через именованный канал.

use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::ptr::null;

use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO,
    SERVICE_QUERY_STATUS, SERVICE_STATUS_PROCESS,
};
use zzzvpn_core::APP_NAME;
use zzzvpn_core::ipc::{self, MAX_MESSAGE, PIPE_ACCESS, Request, Status};

/// Соединение держится открытым, пока работает окно: когда оно закроется, служба выключит VPN.
#[derive(Default)]
pub struct Service {
    pipe: Option<BufReader<File>>,
}

impl Service {
    pub fn request(&mut self, request: &Request) -> io::Result<Status> {
        // Reject oversized requests before opening or dropping the live
        // owner's channel. A local validation error cannot disconnect it.
        let mut message = serde_json::to_vec(request)?;
        message.push(b'\n');
        if message.len() > MAX_MESSAGE {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let mut pipe = match self.pipe.take() {
            Some(pipe) => pipe,
            None => connect()?,
        };
        let status = exchange(&mut pipe, &message)?;
        self.pipe = Some(pipe);
        Ok(status)
    }
}

fn exchange(pipe: &mut BufReader<File>, message: &[u8]) -> io::Result<Status> {
    pipe.get_mut().write_all(message)?;
    let mut answer = String::new();
    pipe.by_ref().take(MAX_MESSAGE as u64).read_line(&mut answer)?;
    Ok(serde_json::from_str(&answer)?)
}

fn connect() -> io::Result<BufReader<File>> {
    let pipe = OpenOptions::new()
        .access_mode(PIPE_ACCESS)
        // Служба узнаёт, кто подключился, но действовать от его имени не может.
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(ipc::pipe_path())?;
    // Пароли нельзя отправлять программе, которая притворяется службой.
    if server_process(&pipe)? == service_process()? {
        Ok(BufReader::new(pipe))
    } else {
        Err(io::ErrorKind::PermissionDenied.into())
    }
}

fn server_process(pipe: &File) -> io::Result<u32> {
    let mut process = 0;
    // SAFETY: описатель канала действителен.
    check(unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut process) })?;
    Ok(process)
}

/// Номер процесса службы, каким его знает Windows.
fn service_process() -> io::Result<u32> {
    let name: Vec<u16> = APP_NAME.encode_utf16().chain([0]).collect();
    let mut status = SERVICE_STATUS_PROCESS::default();
    // SAFETY: строка завершается нулём, структура передана вместе с её размером,
    // каждый открытый описатель закрывается один раз.
    unsafe {
        let manager = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
        check(i32::from(!manager.is_null()))?;
        let service = OpenServiceW(manager, name.as_ptr(), SERVICE_QUERY_STATUS);
        let mut result = check(i32::from(!service.is_null()));
        if result.is_ok() {
            let size = size_of_val(&status) as u32;
            let buffer = (&raw mut status).cast();
            result = check(QueryServiceStatusEx(service, SC_STATUS_PROCESS_INFO, buffer, size, &mut 0));
            CloseServiceHandle(service);
        }
        CloseServiceHandle(manager);
        result?;
    }
    Ok(status.dwProcessId)
}

fn check(success: i32) -> io::Result<()> {
    if success == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Пассивная подсказка Windows, без дополнительной проверки сайта.
/// В некоторых сборках Windows этого экспорта нет, тогда оставляем причину ядра.
pub fn no_network() -> bool {
    use windows_sys::Win32::{
        Foundation::FreeLibrary,
        Networking::WinSock::{NL_NETWORK_CONNECTIVITY_HINT, NetworkConnectivityLevelHintNone},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    };
    type Hint = unsafe extern "system" fn(*mut NL_NETWORK_CONNECTIVITY_HINT) -> u32;
    // SAFETY: загрузка только из System32, символ вызывается до выгрузки библиотеки.
    unsafe {
        let module =
            LoadLibraryExW(windows_sys::w!("iphlpapi.dll"), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if module.is_null() {
            return false;
        }
        let result = GetProcAddress(module, c"GetNetworkConnectivityHint".as_ptr().cast()).is_some_and(|p| {
            let query: Hint = std::mem::transmute(p);
            let mut hint = NL_NETWORK_CONNECTIVITY_HINT::default();
            query(&mut hint) == 0 && hint.ConnectivityLevel == NetworkConnectivityLevelHintNone
        });
        FreeLibrary(module);
        result
    }
}
