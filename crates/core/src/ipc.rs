//! Команды и ответы между окном и службой: по одной строке JSON.

use serde::{Deserialize, Serialize};

use crate::APP_NAME;
use crate::config::Mode;
use crate::geo::Exit;
use crate::server::Server;
use crate::timezone::CurrentZone;

/// Ограничение на размер одного сообщения.
pub const MAX_MESSAGE: usize = 16 << 20;
/// Права, с которыми нужно открывать каналы службы: чтение и запись без права создавать
/// свои копии канала. С обычным набором прав Windows откажет в доступе.
pub const PIPE_ACCESS: u32 = 0x0012_019B;

#[cfg(windows)]
pub fn uptime_ms() -> u64 {
    // SAFETY: this read-only Windows call takes no arguments or handles.
    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() }
}

pub fn pipe_path() -> String {
    format!(r"\\.\pipe\{APP_NAME}")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Request {
    Status,
    Clock {
        generation: u64,
        proof: ClockProof,
    },
    Connect {
        mode: Mode,
        server: Server,
        #[serde(default = "crate::config::default_lan")]
        bypass_lan: bool,
    },
    /// Separate verb: an old service cannot silently ignore the chain.
    ConnectRoute {
        mode: Mode,
        route: crate::server::Route,
        bypass_lan: bool,
    },
    // Older services must not silently ignore the preference to keep the home zone.
    #[serde(rename = "connect_windows", alias = "connect_configured")]
    ConnectConfigured {
        #[serde(default = "crate::profile::default_auto_zone")]
        auto_zone: bool,
        mode: Mode,
        route: crate::server::Route,
        bypass_lan: bool,
        routing: Option<Box<crate::routing::RoutingSelection>>,
        catalog: Vec<crate::probe::Node>,
    },
    SetAutoZone {
        enabled: bool,
    },
    ApplyRouting {
        routing: Option<Box<crate::routing::RoutingSelection>>,
    },
    Measure {
        batch: crate::probe::Batch,
    },
    CancelMeasure {
        token: u64,
    },
    SetProtection {
        enabled: bool,
    },
    // Separate verb: a previous service must not interpret a new mode as off.
    SetKillSwitch {
        mode: KillSwitch,
    },
    // One profile, tied to the lifetime of the requesting pipe. Never persisted
    // by the service; the encrypted profile remains with the interactive user.
    DirectAccess {
        mode: Mode,
        bypass_lan: bool,
        routing: Option<Box<crate::routing::RoutingSelection>>,
    },
    Disconnect,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Disconnecting,
    Failed,
}

/// Requested machine policy. Old SetProtection(true) always means Strict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KillSwitch {
    #[default]
    Off,
    Strict,
    Routed,
}
impl KillSwitch {
    /// Both enabled modes require the system guard. Only strict mode
    /// rejects explicit direct matches at profile validation time.
    pub const fn routing_policy(self, allow_lan: bool) -> crate::routing::Policy {
        crate::routing::Policy { allow_lan, kill_switch: matches!(self, Self::Strict) }
    }

    pub fn enabled(self) -> bool {
        self != Self::Off
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Выкл.",
            Self::Strict => "Строгий",
            Self::Routed => "С маршрутизацией",
        }
    }
    pub fn confirmed(self, connected: bool, direct: bool) -> Protection {
        match (self, connected, direct) {
            (Self::Off, _, _) => Protection::Off,
            (Self::Strict, true, _) => Protection::Guarded,
            (Self::Strict, false, _) => Protection::Blocked,
            (Self::Routed, true, _) => Protection::RoutedGuarded,
            (Self::Routed, false, true) => Protection::DirectOnly,
            (Self::Routed, false, false) => Protection::RoutedBlocked,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protection {
    #[default]
    Unknown,
    Off,
    Blocked,
    Guarded,
    RoutedBlocked,
    RoutedGuarded,
    DirectOnly,
}
impl Protection {
    pub fn mode(self) -> Option<KillSwitch> {
        match self {
            Self::Unknown => None,
            Self::Off => Some(KillSwitch::Off),
            Self::Guarded | Self::Blocked => Some(KillSwitch::Strict),
            Self::RoutedGuarded | Self::RoutedBlocked | Self::DirectOnly => Some(KillSwitch::Routed),
        }
    }
    pub fn enabled(self) -> bool {
        self.mode().is_some_and(KillSwitch::enabled)
    }
    pub fn blocked(self) -> bool {
        matches!(self, Self::Blocked | Self::RoutedBlocked)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Постоянная блокировка выключена",
            Self::Blocked => "Строгий · сеть заблокирована",
            Self::Guarded => "Строгий · защита активна",
            Self::RoutedBlocked => "С маршрутизацией · сеть заблокирована",
            Self::RoutedGuarded => "С маршрутизацией · защита активна",
            Self::DirectOnly => "Без VPN действуют только прямые исключения",
            Self::Unknown => "Состояние защиты неизвестно",
        }
    }
}
impl Phase {
    /// Туннель включён или включается: выбор другого сервера сразу переключает на него.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Connecting | Self::Connected)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClockProof {
    Covered,
    AlreadyHidden,
    Unsupported,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClockState {
    #[default]
    Idle,
    Waiting,
    Same,
    Covered,
    AlreadyHidden,
    InApp,
    Restoring,
}
impl ClockState {
    pub fn needs_display(self) -> bool {
        matches!(self, Self::Waiting | Self::Covered | Self::AlreadyHidden | Self::Restoring)
    }
}
/// Independent of the taskbar presentation. Applied requires an interactive readback.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZoneResult {
    #[default]
    Unknown,
    Applied,
    Rejected,
    Unverified,
    NoSnapshot,
    Changed,
}
impl ZoneResult {
    pub fn reason(self) -> Option<&'static str> {
        match self {
            Self::Unknown | Self::Applied => None,
            Self::Rejected => Some("Windows не приняла параметры пояса выхода. Проверьте диагностику."),
            Self::Unverified => Some("Не удалось подтвердить пояс в сеансе пользователя."),
            Self::NoSnapshot => Some("Не удалось сохранить исходный пояс. Смена отменена."),
            Self::Changed => Some("Windows сменила пояс после подключения. Проверьте диагностику."),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockReport {
    #[serde(default)]
    pub expected: Option<String>,
    #[serde(default)]
    pub interactive: Option<CurrentZone>,
    #[serde(default)]
    pub zone: ZoneResult,
    pub generation: u64,
    pub state: ClockState,
    pub home: Option<crate::journal::SavedTimezone>,
}

/// Only existing local row IDs. No server links or proxy credentials in status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveredRoute {
    pub sequence: u64,
    pub entry: Option<u64>,
    pub exit: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// Monotonic time on this boot. The service stamps a verified connection
    /// once, so status polls, clock corrections and reconnects cannot add time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connected_since_ms: Option<u64>,
    #[serde(default)]
    pub active_auto_zone: Option<bool>,
    #[serde(default)]
    pub recovered_route: Option<RecoveredRoute>,
    #[serde(default)]
    pub active_direct: bool,
    /// The confirmed, temporary direct-only layer, never a VPN confirmation.
    #[serde(default)]
    pub direct_access: Option<crate::routing::Stamp>,
    #[serde(default)]
    pub direct_mode: Option<Mode>,
    #[serde(default)]
    pub direct_lan: Option<bool>,
    #[serde(default)]
    pub routing_rejected: bool,
    #[serde(default)]
    pub active_routing: Option<crate::routing::Stamp>,
    #[serde(default)]
    pub routing_error: Option<String>,
    #[serde(default)]
    pub measurement: Option<crate::probe::Progress>,
    #[serde(default)]
    pub clock: ClockReport,
    pub phase: Phase,
    #[serde(default)]
    pub protection: Protection,
    /// Только то, что подтвердила служба после проверки подключения.
    #[serde(default)]
    pub active_mode: Option<Mode>,
    #[serde(default)]
    pub active_double: bool,
    #[serde(default)]
    pub active_lan: Option<bool>,
    /// Пояснение для пользователя: причина ошибки или что происходит сейчас.
    pub message: Option<String>,
    pub exit: Option<Exit>,
    pub timezone: CurrentZone,
    /// Локальный порт, через который окно обновляет подписки по VPN.
    pub proxy_port: Option<u16>,
    /// Время первого успешного HTTP-запроса через сервер, включая установку соединения.
    #[serde(default)]
    pub latency_ms: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_request_is_validated() {
        let line =
            r#"{"command":"connect","mode":"tun","server":{"name":"A","options":{"type":"ss","server":"a","port":1}}}"#;
        assert!(matches!(serde_json::from_str(line), Ok(Request::Connect { mode: Mode::Tun, .. })));
        assert!(serde_json::from_str::<Request>(&line.replace("\"ss\"", "\"direct\"")).is_err());
        assert!(serde_json::from_str::<Request>(r#"{"command":"run","path":"C:\\evil.exe"}"#).is_err());
    }

    #[test]
    fn messages_fit_in_one_line() {
        let status = Status { message: Some("первая\nвторая".into()), ..Default::default() };
        assert!(!serde_json::to_string(&status).unwrap().contains('\n'));
    }
}

#[test]
fn direct_only_is_never_an_active_vpn_and_legacy_requests_stay_strict() {
    for mode in [KillSwitch::Off, KillSwitch::Strict, KillSwitch::Routed] {
        let command = Request::SetKillSwitch { mode };
        let raw = serde_json::to_string(&command).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&raw).unwrap(), command);
        assert!(!raw.contains("set_protection"));
        for live in [true, false] {
            for direct in [true, false] {
                let state = mode.confirmed(live, direct);
                assert_eq!(state.mode(), Some(mode));
                assert_eq!(state.enabled(), mode.enabled());
                assert_eq!(state == Protection::DirectOnly, !live && direct && mode == KillSwitch::Routed);
            }
        }
    }
    let old = Request::SetProtection { enabled: true };
    assert_eq!(serde_json::from_str::<Request>(r#"{"command":"set_protection","enabled":true}"#).unwrap(), old);
    assert_eq!(Protection::Blocked.mode(), Some(KillSwitch::Strict));
    assert_eq!(Protection::Guarded.mode(), Some(KillSwitch::Strict));
    assert_eq!(Protection::Unknown.mode(), None);
}

#[test]
fn connected_session_stamp_survives_ipc_without_a_wall_clock() {
    let old = Status { phase: Phase::Connected, ..Default::default() };
    let mut reply = serde_json::to_value(&old).unwrap();
    // An older service has no stamp. A new one sends boot-relative milliseconds.
    reply.as_object_mut().unwrap().remove("connected_since_ms");
    assert_eq!(serde_json::from_value::<Status>(reply.clone()).unwrap(), old);
    reply["connected_since_ms"] = serde_json::json!(12_345_678_u64);
    let status: Status = serde_json::from_value(reply).unwrap();
    assert_eq!(serde_json::to_value(&status).unwrap()["connected_since_ms"], 12_345_678_u64);
}
