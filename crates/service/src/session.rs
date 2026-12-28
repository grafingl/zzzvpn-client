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
use zzzvpn_core::APP_NAME;
use zzzvpn_core::journal::ProxySettings;

use crate::agent::{self, Task};
use crate::pipe;
use crate::win::{check, from_wide, wide};

const AGENT_TIMEOUT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(20);

/// Наибольший размер SID вместе с заголовком структуры.
const MAX_TOKEN_USER: usize = 256;

pub struct UserSession {
    pub id: u32,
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
    fn open(id: u32, is_active: bool) -> io::Result<Self> {
        let mut token: HANDLE = null_mut();
        // SAFETY: при успехе функция возвращает новый описатель, которым владеет OwnedHandle.
        let token = unsafe {
            check(WTSQueryUserToken(id, &mut token))?;
            OwnedHandle::from_raw_handle(token)
        };
        Ok(Self { id, user: token_user(&token)?, is_active, token })
    }

    pub fn owner(&self) -> zzzvpn_core::device::journal::Owner {
        zzzvpn_core::device::journal::Owner { sid: self.user.clone(), session: self.id }
    }
    pub fn matching(owner: &zzzvpn_core::device::journal::Owner, restore: bool) -> io::Result<Self> {
        let mut sessions = Self::all()?;
        if let Some(i) =
            sessions.iter().position(|s| s.user == owner.sid && s.id == owner.session && (s.is_active || restore))
        {
            return Ok(sessions.remove(i));
        }
        // A reboot can give the same account a different WTS session.
        if restore && let Some(s) = sessions.into_iter().find(|s| s.is_active && s.user == owner.sid) {
            return Ok(s);
        }
        Err(io::Error::other("Ожидается исходная учётная запись Windows."))
    }
    pub fn inspect(
        &self,
        task: crate::international::Inspect,
    ) -> io::Result<zzzvpn_core::device::journal::Observation> {
        match self.run_agent(&Task::Inspect(Box::new(task)))? {
            agent::Reply::Observed(snapshot) => Ok(*snapshot),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }
    pub fn adjust(&self, writes: &[zzzvpn_core::device::journal::Write]) -> io::Result<()> {
        match self.run_agent(&Task::Adjust(writes.to_vec()))? {
            agent::Reply::Done => Ok(()),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }

    pub fn read_proxy(&self) -> io::Result<ProxySettings> {
        match self.run_agent(&Task::ReadProxy)? {
            agent::Reply::Proxy(data) => Ok(data),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }

    pub fn write_proxy(&self, settings: &ProxySettings) -> io::Result<()> {
        self.run_agent(&Task::WriteProxy(settings.clone())).map(drop)
    }

    pub fn clock_preferences(&self) -> io::Result<zzzvpn_core::journal::ClockPreferences> {
        match self.run_agent(&Task::ClockPreferences)? {
            agent::Reply::Preferences(p) => Ok(p),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }

    pub fn read_zone(&self) -> io::Result<zzzvpn_core::timezone::CurrentZone> {
        match self.run_agent(&Task::ReadZone)? {
            agent::Reply::Timezone(data) => Ok(data),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }

    pub fn announce_timezone(&self) -> io::Result<zzzvpn_core::timezone::CurrentZone> {
        match self.run_agent(&Task::AnnounceTimezone)? {
            agent::Reply::Timezone(data) => Ok(data),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }

    /// Запускает помощника и передаёт ему задание по отдельному каналу: описатели
    /// процесс в другом сеансе Windows не наследует.
    fn run_agent(&self, task: &Task) -> io::Result<agent::Reply> {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(io::Error::other)?;
        let path = format!(r"\\.\pipe\{APP_NAME}.Agent.{:032x}", u128::from_ne_bytes(random));
        let pipe = pipe::create(&path, &self.user, PIPE_NOWAIT, true)?;
        let job = crate::core_process::kill_on_close_job()?;
        let process = Agent { process: self.spawn(&path)? };
        // Enrol before delivering a task. A timeout or service exit closes
        // this job, including a possible International cmdlet subprocess.
        unsafe {
            use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
            check(AssignProcessToJobObject(job.as_raw_handle(), process.process.as_raw_handle()))?;
        }

        let deadline = Instant::now() + AGENT_TIMEOUT;
        while !pipe::is_connected(&pipe) {
            if process.wait(POLL)? || Instant::now() > deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
        let mut pid = 0u32;
        // Only the fresh child is allowed to receive a task and confirm a write.
        unsafe {
            use windows_sys::Win32::System::{Pipes::GetNamedPipeClientProcessId, Threading::GetProcessId};
            check(GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid))?;
            if pid == 0 || pid != GetProcessId(process.process.as_raw_handle()) {
                return Err(io::ErrorKind::PermissionDenied.into());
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
        use std::io::Read;
        BufReader::new(pipe).take(64 * 1024).read_line(&mut answer)?;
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
