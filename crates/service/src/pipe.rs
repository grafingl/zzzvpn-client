//! Именованный канал, через который окно управляет службой.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{RevertToSelf, SECURITY_ATTRIBUTES, TOKEN_QUERY};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, ImpersonateNamedPipeClient, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};
use zzzvpn_core::ipc::{self, MAX_MESSAGE, Request};

use crate::manager::Handle;
use crate::session::{UserSession, token_user};
use crate::win::{check, wide};
use zzzvpn_core::journal::Owner;

/// Группа Windows: все, кто вошёл в систему за этим компьютером.
const INTERACTIVE_USERS: &str = "IU";

const BUFFER: u32 = 64 * 1024;
const MAX_CLIENTS: usize = 8;
const ERROR_PAUSE: Duration = Duration::from_secs(1);

/// Принимает подключения, пока работает служба.
pub fn listen(manager: Handle) -> io::Result<()> {
    let mut next = create(&ipc::pipe_path(), INTERACTIVE_USERS, PIPE_WAIT, true)?;
    thread::spawn(move || {
        let clients = Arc::new(AtomicUsize::new(0));
        let ids = AtomicU64::new(0);
        loop {
            let connected = accept(&next);
            let Ok(replacement) = create(&ipc::pipe_path(), INTERACTIVE_USERS, PIPE_WAIT, false) else {
                thread::sleep(ERROR_PAUSE);
                continue;
            };
            let client = std::mem::replace(&mut next, replacement);
            if connected.is_err() || clients.load(Ordering::SeqCst) >= MAX_CLIENTS {
                continue;
            }
            clients.fetch_add(1, Ordering::SeqCst);
            let (manager, clients) = (manager.clone(), Arc::clone(&clients));
            let id = ids.fetch_add(1, Ordering::SeqCst);
            thread::spawn(move || {
                _ = serve(client, id, &manager);
                manager.client_gone(id);
                clients.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Ok(())
}

fn serve(pipe: OwnedHandle, id: u64, manager: &Handle) -> io::Result<()> {
    let mut writer = File::from(pipe.try_clone()?);
    let mut reader = BufReader::new(File::from(pipe));

    let mut verified = false;
    loop {
        let mut line = String::new();
        if reader.by_ref().take(MAX_MESSAGE as u64).read_line(&mut line)? == 0 {
            return Ok(());
        }
        // Windows сообщает, кто подключился, только после чтения первого сообщения.
        if !line.ends_with('\n') {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let request: Request = serde_json::from_str(&line)?;
        let admin = matches!(request, Request::SetProtection { .. } | Request::SetKillSwitch { .. });
        let owner = current_user(&writer, admin)?;
        if !verified && needs_client(&request) {
            // A plain interactive pipe is not authority to open egress. Bind
            // this pipe to the installed, live client before it can request it.
            match installed_client(&writer) {
                Ok(process) => {
                    manager.watch_client(id, process)?;
                    verified = true;
                }
                Err(_)
                    if matches!(request, Request::DirectAccess { .. })
                        || crate::leak_guard::read_mode().ok() == Some(ipc::KillSwitch::Routed) =>
                {
                    let mut status = manager.request_for(id, owner, Request::Status);
                    status.routing_error = Some("Для прямых правил запустите установленный клиент ZZZvpn.".into());
                    serde_json::to_writer(&mut writer, &status)?;
                    writer.write_all(b"\n")?;
                    continue;
                }
                Err(_) => {} // Legacy unprotected sessions never receive a grant.
            }
        }
        let mut answer = serde_json::to_vec(&manager.request_for(id, owner, request))?;
        answer.push(b'\n');
        writer.write_all(&answer)?;
    }
}

fn needs_client(request: &Request) -> bool {
    match request {
        Request::DirectAccess { .. } => true,
        Request::ConnectConfigured { routing: Some(s), .. } | Request::ApplyRouting { routing: Some(s) } => {
            s.bundle.model.explicit_direct()
        }
        _ => false,
    }
}

fn installed_client(pipe: &File) -> io::Result<OwnedHandle> {
    client_at(pipe, &crate::win::install_dir()?.join("ZZZvpn.exe"))
}

fn client_at(pipe: &File, expected: &std::path::Path) -> io::Result<OwnedHandle> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
    };
    let mut pid = 0;
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    // SAFETY: the pipe remains open, the image buffer holds len UTF-16 units,
    // and only the successful OpenProcess result is wrapped in an owning handle.
    let process = unsafe {
        check(GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid))?;
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let process = OwnedHandle::from_raw_handle(handle);
        check(QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len))?;
        process
    };
    let image = std::path::PathBuf::from(std::ffi::OsString::from_wide(&path[..len as usize]));
    // Compare the kernel-reported name with the service's protected sibling.
    // Never open or follow a reparse point at a caller-controlled path.
    fn ordinary(path: &std::path::Path) -> io::Result<&str> {
        let path = path.to_str().ok_or(io::ErrorKind::InvalidData)?;
        Ok(path.strip_prefix(r"\\?\").unwrap_or(path))
    }
    if !ordinary(&image)?.eq_ignore_ascii_case(ordinary(expected)?) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(process)
}

/// Команды принимаются только от того, кто сейчас работает за компьютером.
fn current_user(pipe: &File, elevated: bool) -> io::Result<Owner> {
    // SAFETY: олицетворение снимается сразу после получения токена, до любых других действий.
    let token = unsafe {
        check(ImpersonateNamedPipeClient(pipe.as_raw_handle()))?;
        let mut token = null_mut();
        let opened = check(OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token));
        let reverted = RevertToSelf();
        opened?;
        let token = OwnedHandle::from_raw_handle(token);
        check(reverted)?;
        token
    };
    if elevated {
        use windows_sys::Win32::Security::{
            CheckTokenMembership, CreateWellKnownSid, GetTokenInformation, TOKEN_ELEVATION, TokenElevation,
            WinBuiltinAdministratorsSid,
        };
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0;
        let mut sid = [0u32; 20];
        let mut bytes = size_of_val(&sid) as u32;
        let mut member = 0;
        unsafe {
            check(GetTokenInformation(
                token.as_raw_handle(),
                TokenElevation,
                (&raw mut elevation).cast(),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            ))?;
            check(CreateWellKnownSid(WinBuiltinAdministratorsSid, null_mut(), sid.as_mut_ptr().cast(), &mut bytes))?;
            check(CheckTokenMembership(token.as_raw_handle(), sid.as_mut_ptr().cast(), &mut member))?;
        }
        if elevation.TokenIsElevated == 0 || member == 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    use windows_sys::Win32::Security::{GetTokenInformation, TokenSessionId};
    let (mut session, mut length) = (0u32, 0u32);
    unsafe {
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenSessionId,
            (&raw mut session).cast(),
            size_of::<u32>() as u32,
            &mut length,
        ))?;
    }
    let actor = Owner { sid: token_user(&token)?, session };
    // SID and session are both derived from the pipe token, never supplied by a request.
    UserSession::matching(&actor, false).map(|s| s.owner())
}

/// Создаёт канал. Полный доступ — у самой Windows, чтение и запись — у `client`, по сети
/// доступа нет. 0x12019B — это чтение и запись без права FILE_CREATE_PIPE_INSTANCE:
/// подставить свою копию канала посторонняя программа не сможет.
pub fn create(path: &str, client: &str, wait_mode: u32, first: bool) -> io::Result<OwnedHandle> {
    let access = format!("D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;0x12019b;;;{client})");
    let mode = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
    // SAFETY: строки завершаются нулём, описание доступа живёт до создания канала,
    // описателем канала владеет OwnedHandle.
    unsafe {
        let mut descriptor = null_mut();
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(access).as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ))?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let pipe = CreateNamedPipeW(
            wide(path).as_ptr(),
            mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | wait_mode | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            BUFFER,
            BUFFER,
            0,
            &attributes,
        );
        let error = io::Error::last_os_error();
        LocalFree(descriptor);
        if pipe == INVALID_HANDLE_VALUE { Err(error) } else { Ok(OwnedHandle::from_raw_handle(pipe)) }
    }
}

/// Подключился ли кто-нибудь к каналу, созданному с PIPE_NOWAIT. Не ждёт.
pub fn is_connected(pipe: &OwnedHandle) -> bool {
    // SAFETY: описатель канала действителен.
    let result = check(unsafe { ConnectNamedPipe(pipe.as_raw_handle(), null_mut()) });
    result.is_err_and(|error| error.raw_os_error() == Some(ERROR_PIPE_CONNECTED.cast_signed()))
}

fn accept(pipe: &OwnedHandle) -> io::Result<()> {
    // SAFETY: описатель канала действителен.
    match check(unsafe { ConnectNamedPipe(pipe.as_raw_handle(), null_mut()) }) {
        // Окно успело подключиться раньше, чем служба начала ждать.
        Err(error) if error.raw_os_error() == Some(ERROR_PIPE_CONNECTED.cast_signed()) => Ok(()),
        result => result,
    }
}

#[test]
fn process_handle_is_bound_to_the_actual_local_pipe_client() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::WAIT_TIMEOUT;
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    let path = format!(r"\\.\pipe\ZZZvpn-test-image-{}", std::process::id());
    let channel = create(&path, INTERACTIVE_USERS, PIPE_WAIT, true).unwrap();
    let mut caller = std::fs::OpenOptions::new().access_mode(ipc::PIPE_ACCESS).open(&path).unwrap();
    accept(&channel).unwrap();
    caller.write_all(b"x").unwrap();
    let writer = File::from(channel.try_clone().unwrap());
    File::from(channel).read_exact(&mut [0]).unwrap();
    let exe = std::env::current_exe().unwrap();
    let actual = client_at(&writer, &exe).unwrap();
    // SAFETY: this is a process handle with SYNCHRONIZE access.
    assert_eq!(unsafe { WaitForSingleObject(actual.as_raw_handle(), 0) }, WAIT_TIMEOUT);
    assert_eq!(
        client_at(&writer, &exe.with_file_name("other.exe")).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(installed_client(&writer).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
}
