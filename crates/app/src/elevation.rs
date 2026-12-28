//! Запускаем только этот же EXE с фиксированной операцией. Диалог UAC принадлежит Windows.
use std::{
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
};
use windows_sys::Win32::{
    Foundation::WAIT_OBJECT_0,
    System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
    UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
};
pub fn run(args: &str) -> io::Result<u32> {
    let file: Vec<_> = std::env::current_exe()?.as_os_str().encode_wide().chain([0]).collect();
    let params: Vec<_> = args.encode_utf16().chain([0]).collect();
    let mut op = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: windows_sys::w!("runas"),
        lpFile: file.as_ptr(),
        lpParameters: params.as_ptr(),
        nShow: 1,
        ..Default::default()
    };
    // SAFETY: strings live through the synchronous shell call. Only this process handle is owned.
    unsafe {
        if ShellExecuteExW(&mut op) == 0 || op.hProcess.is_null() {
            return Err(io::Error::last_os_error());
        }
        let handle = OwnedHandle::from_raw_handle(op.hProcess);
        let mut code = 0;
        if WaitForSingleObject(handle.as_raw_handle(), INFINITE) != WAIT_OBJECT_0
            || GetExitCodeProcess(handle.as_raw_handle(), &mut code) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(code)
    }
}
