//! Команды и ответы между окном и службой: по одной строке JSON.

use serde::{Deserialize, Serialize};

use crate::APP_NAME;
use crate::config::Mode;
use crate::geo::Exit;
use crate::server::Server;
use crate::timezone::CurrentZone;

/// Ограничение на размер одного сообщения.
pub const MAX_MESSAGE: usize = 1 << 20;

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
    Connect { mode: Mode, server: Server },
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

impl Phase {
    /// Туннель включён или включается: выбор другого сервера сразу переключает на него.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Connecting | Self::Connected)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub phase: Phase,
    /// Пояснение для пользователя: причина ошибки или что происходит сейчас.
    pub message: Option<String>,
    pub exit: Option<Exit>,
    pub timezone: CurrentZone,
    /// Локальный порт, через который окно обновляет подписки по VPN.
    pub proxy_port: Option<u16>,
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
