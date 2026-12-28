//! Команды и ответы между окном и службой: по одной строке JSON.

use serde::{Deserialize, Serialize};

use crate::APP_NAME;
use crate::config::Mode;
use crate::geo::Exit;
use crate::server::Server;
use crate::timezone::CurrentZone;

/// Ограничение на размер одного сообщения.
pub const MAX_MESSAGE: usize = 16 << 20;
/// Separate capability because the user-facing version stays 1.0.
pub const DEVICE_PROTOCOL: u8 = 1;

/// Права, с которыми нужно открывать каналы службы: чтение и запись без права создавать
/// свои копии канала. С обычным набором прав Windows откажет в доступе.
pub const PIPE_ACCESS: u32 = 0x0012_019B;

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
    ConnectConfigured {
        mode: Mode,
        route: crate::server::Route,
        bypass_lan: bool,
        routing: Option<Box<crate::routing::Selection>>,
        catalog: Vec<crate::probe::Node>,
    },
    /// A legacy service must reject this request instead of silently ignoring the profile.
    ConnectDevice {
        mode: Mode,
        route: crate::server::Route,
        bypass_lan: bool,
        routing: Option<Box<crate::routing::Selection>>,
        catalog: Vec<crate::probe::Node>,
        device: Box<crate::device::Activation>,
    },
    SetDevice {
        device: Option<Box<crate::device::Activation>>,
    },
    CheckDevice,
    ApplyRouting {
        routing: Option<Box<crate::routing::Selection>>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protection {
    #[default]
    Unknown,
    Off,
    Blocked,
    Guarded,
}
impl Protection {
    pub fn enabled(self) -> bool {
        matches!(self, Self::Blocked | Self::Guarded)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Постоянная блокировка выключена",
            Self::Blocked => "Сеть заблокирована",
            Self::Guarded => "Защита активна",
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
    #[serde(default)]
    pub device_protocol: u8,
    #[serde(default)]
    pub recovered_route: Option<RecoveredRoute>,
    #[serde(default)]
    pub device: crate::device::report::Report,
    #[serde(default)]
    pub device_error: Option<String>,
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
    #[serde(default)]
    pub traffic: Option<Traffic>,
}

/// Только суммарные счётчики mihomo. Адреса и приложения остаются в ядре.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Traffic {
    pub download_total: u64,
    pub upload_total: u64,
    /// Монотонная метка измерения, не зависит от задержки доставки кадра.
    #[serde(default)]
    pub sample_ms: u64,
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
