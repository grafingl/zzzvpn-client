//! Сеанс пользователя: кто сейчас работает за компьютером и запуск помощника от его имени.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::mem::zeroed;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HANDLE, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows_sys::Win32::System::Pipes::{PIPE_NOWAIT, PIPE_WAIT, SetNamedPipeHandleState};
use windows_sys::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTS_SESSION_INFOW, WTSActive, WTSEnumerateSessionsW, WTSFreeMemory, WTSQueryUserToken,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, PROCESS_INFORMATION, STARTUPINFOW,
    TerminateProcess, WaitForSingleObject,
};
use zonevpn_core::APP_NAME;
use zonevpn_core::journal::ProxySettings;

use crate::agent::{self, Task};
use crate::pipe;
use crate::win::{check, from_wide, wide};

const AGENT_TIMEOUT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(20);

/// Наибольший размер SID вместе с заголовком структуры.
const MAX_TOKEN_USER: usize = 256;

pub struct UserSession {
    /// SID пользователя.
    pub user: String,
    pub is_active: bool,
    token: OwnedHandle,
}

impl UserSession {
    pub fn all() -> io::Result<Vec<Self>> {
        let mut sessions: *mut WTS_SESSION_INFOW = null_mut();
        let mut count = 0;
        // SAFETY: массив выделяет Windows; он читается до освобождения и в пределах `count`.
        unsafe {
            check(WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut sessions, &mut count))?;
            let found = std::slice::from_raw_parts(sessions, count as usize)
                .iter()
                .filter_map(|session| Self::open(session.SessionId, session.State == WTSActive).ok())
                .collect();
            WTSFreeMemory(sessions.cast());
            Ok(found)
        }
    }

    /// Пользователь, который сейчас работает за компьютером.
    pub fn active() -> io::Result<Self> {
        Self::all()?.into_iter().find(|session| session.is_active).ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn open(id: u32, is_active: bool) -> io::Result<Self> {
        let mut token: HANDLE = null_mut();
        // SAFETY: при успехе функция возвращает новый описатель, которым владеет OwnedHandle.
        let token = unsafe {
            check(WTSQueryUserToken(id, &mut token))?;
            OwnedHandle::from_raw_handle(token)
        };
        Ok(Self { user: token_user(&token)?, is_active, token })
    }

    pub fn read_proxy(&self) -> io::Result<ProxySettings> {
        self.run_agent(&Task::ReadProxy)?.ok_or_else(|| io::ErrorKind::InvalidData.into())
    }

    pub fn write_proxy(&self, settings: &ProxySettings) -> io::Result<()> {
        self.run_agent(&Task::WriteProxy(settings.clone())).map(drop)
    }

    pub fn announce_timezone(&self) -> io::Result<()> {
        self.run_agent(&Task::AnnounceTimezone).map(drop)
    }

    /// Запускает помощника и передаёт ему задание по отдельному каналу: описатели
    /// процесс в другом сеансе Windows не наследует.
    fn run_agent(&self, task: &Task) -> io::Result<Option<ProxySettings>> {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(io::Error::other)?;
        let path = format!(r"\\.\pipe\{APP_NAME}.Agent.{:032x}", u128::from_ne_bytes(random));
        let pipe = pipe::create(&path, &self.user, PIPE_NOWAIT, true)?;
        let process = Agent { process: self.spawn(&path)? };

        let deadline = Instant::now() + AGENT_TIMEOUT;
        while !pipe::is_connected(&pipe) {
            if process.wait(POLL)? || Instant::now() > deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
        // SAFETY: описатель действителен, остальные параметры необязательны.
        check(unsafe { SetNamedPipeHandleState(pipe.as_raw_handle(), &PIPE_WAIT, null(), null()) })?;
        let mut pipe = File::from(pipe);
        let mut message = serde_json::to_vec(task)?;
        message.push(b'\n');
        pipe.write_all(&message)?;

        if !process.wait(AGENT_TIMEOUT)? {
            return Err(io::ErrorKind::TimedOut.into());
        }
        // Помощник пишет ответ, только если справился с заданием.
        let mut answer = String::new();
        BufReader::new(pipe).read_line(&mut answer)?;
        Ok(serde_json::from_str(&answer)?)
    }

    fn spawn(&self, pipe: &str) -> io::Result<OwnedHandle> {
        let exe = std::env::current_exe()?;
        let application = wide(&exe);
        let mut command = wide(format!("\"{}\" {} {pipe}", exe.display(), agent::ARGUMENT));
        let mut desktop = wide(r"winsta0\default");
        // SAFETY: строки, структуры и описатели живут до конца вызовов; возвращённые
        // описатели переходят во владение OwnedHandle.
        unsafe {
            let mut environment = null_mut();
            check(CreateEnvironmentBlock(&mut environment, self.token.as_raw_handle(), 0))?;
            let mut startup: STARTUPINFOW = zeroed();
            startup.cb = size_of::<STARTUPINFOW>() as u32;
            startup.lpDesktop = desktop.as_mut_ptr();
            let mut process: PROCESS_INFORMATION = zeroed();
            let started = check(CreateProcessAsUserW(
                self.token.as_raw_handle(),
                application.as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                environment,
                null(),
                &startup,
                &mut process,
            ));
            DestroyEnvironmentBlock(environment);
            started?;
            drop(OwnedHandle::from_raw_handle(process.hThread));
            Ok(OwnedHandle::from_raw_handle(process.hProcess))
        }
    }
}

/// Запущенный помощник. Не остаётся в памяти, даже если завис.
struct Agent {
    process: OwnedHandle,
}

impl Agent {
    /// `true`, если помощник завершился.
    fn wait(&self, time: Duration) -> io::Result<bool> {
        // SAFETY: описатель процесса действителен.
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), time.as_millis() as u32) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        // SAFETY: описатель действителен; для завершившегося процесса вызов ничего не делает.
        unsafe { TerminateProcess(self.process.as_raw_handle(), 1) };
    }
}

/// SID пользователя, которому принадлежит токен.
pub fn token_user(token: &impl AsRawHandle) -> io::Result<String> {
    let mut buffer = [0u64; MAX_TOKEN_USER / size_of::<u64>()];
    let mut size = 0;
    // SAFETY: буфер выровнен, его размер передан верно; строку SID освобождает LocalFree.
    unsafe {
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut size,
        ))?;
        let mut text = null_mut();
        check(ConvertSidToStringSidW((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text))?;
        let length = (0..).take_while(|&index| *text.add(index) != 0).count();
        let sid = from_wide(std::slice::from_raw_parts(text, length));
        LocalFree(text.cast());
        Ok(sid)
    }
}
