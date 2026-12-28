//! Помощник, который служба запускает от имени пользователя.
//!
//! Системный прокси хранится в настройках каждого пользователя, а о смене пояса
//! программы узнают только из его сеанса. Из самой службы это недоступно.

use std::error::Error;
use std::fs::OpenOptions;
use std::io::{self, BufRead, BufReader, Write};
use std::mem::zeroed;
use std::os::windows::fs::OpenOptionsExt;
use std::ptr::{null, null_mut};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{GlobalFree, LPARAM};
use windows_sys::Win32::Networking::WinInet::{
    INTERNET_OPTION_PER_CONNECTION_OPTION, INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED,
    INTERNET_PER_CONN_AUTOCONFIG_URL, INTERNET_PER_CONN_FLAGS, INTERNET_PER_CONN_FLAGS_UI,
    INTERNET_PER_CONN_OPTION_LISTW, INTERNET_PER_CONN_OPTIONW, INTERNET_PER_CONN_OPTIONW_0,
    INTERNET_PER_CONN_PROXY_BYPASS, INTERNET_PER_CONN_PROXY_SERVER, InternetQueryOptionW, InternetSetOptionW,
    PROXY_TYPE_DIRECT, PROXY_TYPE_PROXY,
};
use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE, WM_TIMECHANGE,
};
use zzzvpn_core::ipc::PIPE_ACCESS;
use zzzvpn_core::journal::ProxySettings;

use crate::win::{check, flush_registry, from_wide, wide};

pub const ARGUMENT: &str = "user-agent";

/// Местная сеть остаётся доступной напрямую.
const BYPASS: &str = "localhost;127.*;10.*;172.16.*;172.17.*;172.18.*;172.19.*;172.20.*;172.21.*;172.22.*;172.23.*;\
                      172.24.*;172.25.*;172.26.*;172.27.*;172.28.*;172.29.*;172.30.*;172.31.*;192.168.*;169.254.*;<local>";

/// Раздел реестра, в котором WinINet хранит прокси.
const INTERNET_SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";

/// Сколько ждать каждое окно при рассылке уведомлений.
const NOTIFY_TIMEOUT_MS: u32 = 500;

#[derive(Debug, Serialize, Deserialize)]
pub enum Task {
    Inspect(Box<crate::international::Inspect>),
    Adjust(Vec<zzzvpn_core::device::journal::Write>),
    ReadProxy,
    WriteProxy(ProxySettings),
    AnnounceTimezone,
    ReadZone,
    ClockPreferences,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Observed(Box<zzzvpn_core::device::journal::Observation>),
    Proxy(ProxySettings),
    Done,
    Timezone(zzzvpn_core::timezone::CurrentZone),
    Preferences(zzzvpn_core::journal::ClockPreferences),
}

pub fn local_proxy(port: u16, lan: bool) -> ProxySettings {
    ProxySettings {
        flags: PROXY_TYPE_DIRECT | PROXY_TYPE_PROXY,
        server: format!("127.0.0.1:{port}"),
        bypass: if lan {
            format!("{BYPASS};[::1];[fc*];[fd*];[fe8*];[fe9*];[fea*];[feb*];*.lan;*.local;*.home.arpa")
        } else {
            "localhost;127.*;[::1]".into()
        },
        auto_config_url: String::new(),
    }
}

fn agent_pipe(path: &str) -> bool {
    path.strip_prefix(&format!(r"\\.\pipe\{}.Agent.", zzzvpn_core::APP_NAME))
        .is_some_and(|suffix| suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Получает задание через канал, который создала служба, и отвечает туда же.
pub fn run(pipe: &str) -> Result<(), Box<dyn Error>> {
    use std::os::windows::io::AsRawHandle;
    use windows_service::{
        service::ServiceAccess,
        service_manager::{ServiceManager, ServiceManagerAccess},
    };
    use windows_sys::Win32::{
        Storage::FileSystem::SECURITY_IDENTIFICATION, System::Pipes::GetNamedPipeServerProcessId,
    };
    if !agent_pipe(pipe) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
    }
    let mut pipe =
        OpenOptions::new().access_mode(PIPE_ACCESS).security_qos_flags(SECURITY_IDENTIFICATION).open(pipe)?;
    let mut source = 0u32;
    unsafe {
        check(GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut source))?;
    }
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let service = manager.open_service(zzzvpn_core::APP_NAME, ServiceAccess::QUERY_STATUS)?;
    if source == 0 || service.query_status()?.process_id != Some(source) {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
    }
    let mut task = String::new();
    use std::io::Read;
    BufReader::new(&mut pipe).take(64 * 1024).read_line(&mut task)?;
    if !task.ends_with('\n') {
        return Err(io::Error::from(io::ErrorKind::InvalidData).into());
    }
    let answer = match serde_json::from_str(&task)? {
        Task::Inspect(input) => Reply::Observed(Box::new(crate::international::inspect(&input))),
        Task::Adjust(values) => {
            crate::international::adjust(&values)?;
            Reply::Done
        }
        Task::ReadProxy => Reply::Proxy(read_proxy()?),
        Task::WriteProxy(settings) => {
            write_proxy(&settings)?;
            Reply::Done
        }
        Task::ClockPreferences => Reply::Preferences(clock_preferences()),
        Task::ReadZone => Reply::Timezone(crate::timezone::current()),
        Task::AnnounceTimezone => {
            announce_timezone();
            Reply::Timezone(crate::timezone::current())
        }
    };
    let mut message = serde_json::to_vec(&answer)?;
    if message.len() >= 60 * 1024 {
        return Err(io::Error::from(io::ErrorKind::InvalidData).into());
    }
    message.push(b'\n');
    pipe.write_all(&message)?;
    Ok(())
}

pub(crate) fn read_proxy() -> io::Result<ProxySettings> {
    // FLAGS_UI возвращает то, что выбрал пользователь, а не текущий результат автоопределения.
    let mut options = [
        INTERNET_PER_CONN_FLAGS_UI,
        INTERNET_PER_CONN_PROXY_SERVER,
        INTERNET_PER_CONN_PROXY_BYPASS,
        INTERNET_PER_CONN_AUTOCONFIG_URL,
    ]
    .map(|option| option_with(option, INTERNET_PER_CONN_OPTIONW_0 { pszValue: null_mut() }));
    if query(&mut options).is_err() {
        options[0].dwOption = INTERNET_PER_CONN_FLAGS;
        query(&mut options)?;
    }
    // SAFETY: после успешного запроса первое значение — число, остальные — строки или null.
    unsafe {
        Ok(ProxySettings {
            flags: options[0].Value.dwValue,
            server: take_text(options[1].Value.pszValue),
            bypass: take_text(options[2].Value.pszValue),
            auto_config_url: take_text(options[3].Value.pszValue),
        })
    }
}

fn query(options: &mut [INTERNET_PER_CONN_OPTIONW]) -> io::Result<()> {
    let mut list = list_of(options);
    let mut size = list.dwSize;
    // SAFETY: список и массив параметров живут до конца вызова.
    check(unsafe {
        InternetQueryOptionW(null(), INTERNET_OPTION_PER_CONNECTION_OPTION, (&raw mut list).cast(), &mut size)
    })
}

pub(crate) fn write_proxy(settings: &ProxySettings) -> io::Result<()> {
    let [mut server, mut bypass, mut auto_config] =
        [&settings.server, &settings.bypass, &settings.auto_config_url].map(wide);
    let text = |value: &mut Vec<u16>| INTERNET_PER_CONN_OPTIONW_0 { pszValue: value.as_mut_ptr() };
    let mut options = [
        option_with(INTERNET_PER_CONN_FLAGS, INTERNET_PER_CONN_OPTIONW_0 { dwValue: settings.flags }),
        option_with(INTERNET_PER_CONN_PROXY_SERVER, text(&mut server)),
        option_with(INTERNET_PER_CONN_PROXY_BYPASS, text(&mut bypass)),
        option_with(INTERNET_PER_CONN_AUTOCONFIG_URL, text(&mut auto_config)),
    ];
    let mut list = list_of(&mut options);
    // SAFETY: строки, массив параметров и список живут до конца вызовов.
    unsafe {
        check(InternetSetOptionW(null(), INTERNET_OPTION_PER_CONNECTION_OPTION, (&raw mut list).cast(), list.dwSize))?;
        // Настройки уже сохранены; эти вызовы лишь просят открытые программы перечитать их.
        InternetSetOptionW(null(), INTERNET_OPTION_SETTINGS_CHANGED, null(), 0);
        InternetSetOptionW(null(), INTERNET_OPTION_REFRESH, null(), 0);
    }
    flush_registry(HKEY_CURRENT_USER, INTERNET_SETTINGS)
}

fn option_with(option: u32, value: INTERNET_PER_CONN_OPTIONW_0) -> INTERNET_PER_CONN_OPTIONW {
    INTERNET_PER_CONN_OPTIONW { dwOption: option, Value: value }
}

fn list_of(options: &mut [INTERNET_PER_CONN_OPTIONW]) -> INTERNET_PER_CONN_OPTION_LISTW {
    INTERNET_PER_CONN_OPTION_LISTW {
        dwSize: size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
        pszConnection: null_mut(),
        dwOptionCount: options.len() as u32,
        dwOptionError: 0,
        pOptions: options.as_mut_ptr(),
    }
}

/// Копирует строку, выделенную WinINet, и освобождает её.
unsafe fn take_text(text: *mut u16) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: WinINet возвращает строку с нулём в конце, выделенную через GlobalAlloc.
    unsafe {
        let length = (0..).take_while(|&index| *text.add(index) != 0).count();
        let copy = from_wide(std::slice::from_raw_parts(text, length));
        GlobalFree(text.cast());
        copy
    }
}

/// Сообщает открытым программам, что пояс изменился: часы на панели задач обновятся сразу.
pub(crate) fn announce_timezone() {
    let section = wide("intl");
    for (message, detail) in [(WM_SETTINGCHANGE, section.as_ptr() as LPARAM), (WM_TIMECHANGE, 0)] {
        // SAFETY: строка живёт до конца вызова, который ждёт ответа окон.
        unsafe {
            SendMessageTimeoutW(HWND_BROADCAST, message, 0, detail, SMTO_ABORTIFHUNG, NOTIFY_TIMEOUT_MS, &mut zeroed());
        }
    }
}

#[test]
fn bypass_retains_loopback_only_when_disabled() {
    let local = local_proxy(9000, true);
    let closed = local_proxy(9000, false);
    assert_eq!(local.server, closed.server);
    assert!(local.bypass.contains("192.168.*") && local.bypass.contains("<local>") && local.bypass.contains("[fd*]"));
    assert_eq!(closed.bypass, "localhost;127.*;[::1]");
}

fn clock_preferences() -> zzzvpn_core::journal::ClockPreferences {
    use windows_sys::Win32::System::Registry::{HKEY, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
    let read = |root: HKEY, path: &str, key: &str| {
        let mut v = 0u32;
        // SAFETY: the target DWORD and its size remain valid for the call.
        (unsafe {
            RegGetValueW(
                root,
                wide(path).as_ptr(),
                wide(key).as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&raw mut v).cast(),
                &mut 4,
            )
        } == 0)
            .then_some(v)
    };
    let policy = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    zzzvpn_core::journal::ClockPreferences {
        user_hidden: read(HKEY_CURRENT_USER, policy, "HideClock"),
        machine_hidden: read(HKEY_LOCAL_MACHINE, policy, "HideClock"),
        seconds: read(
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
            "ShowSecondsInSystemClock",
        ),
    }
}

#[test]
fn agent_accepts_only_a_fresh_local_pipe_name() {
    let valid = format!(r"\\.\pipe\{}.Agent.{:032x}", zzzvpn_core::APP_NAME, 5);
    assert!(agent_pipe(&valid));
    for other in
        [valid.replace(r"\\.", r"\\remote"), format!("{valid}.txt"), valid.replace(".Agent.", ".Other."), String::new()]
    {
        assert!(!agent_pipe(&other));
    }
}
