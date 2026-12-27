//! Описание сервера в формате mihomo.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Протоколы, которые принимает программа. Остальные типы mihomo — служебные
/// (`direct`, `dns`) или требуют доступа к системе (`ssh`, `openvpn`).
const PROTOCOLS: [&str; 19] = [
    "anytls",
    "http",
    "hysteria",
    "hysteria2",
    "masque",
    "mieru",
    "naive",
    "shadowquic",
    "snell",
    "socks5",
    "ss",
    "ssr",
    "sudoku",
    "trojan",
    "trusttunnel",
    "tuic",
    "vless",
    "vmess",
    "wireguard",
];

/// Поля, которые ссылаются на чужие настройки и могли бы направить трафик мимо сервера.
const FOREIGN_FIELDS: [&str; 4] = ["name", "dialer-proxy", "interface-name", "routing-mark"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ServerError {
    #[error("такой протокол не поддерживается")]
    UnknownProtocol,
    #[error("не указан адрес сервера")]
    NoAddress,
    #[error("неверно указан порт сервера")]
    BadPort,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawServer")]
pub struct Server {
    name: String,
    options: Map<String, Value>,
}

#[derive(Deserialize)]
struct RawServer {
    name: String,
    options: Map<String, Value>,
}

impl TryFrom<RawServer> for Server {
    type Error = ServerError;

    fn try_from(raw: RawServer) -> Result<Self, ServerError> {
        Self::new(&raw.name, raw.options)
    }
}

impl Server {
    pub fn new(name: &str, mut options: Map<String, Value>) -> Result<Self, ServerError> {
        if !text(&options, "type").is_some_and(|protocol| PROTOCOLS.contains(&protocol)) {
            return Err(ServerError::UnknownProtocol);
        }
        let address = text(&options, "server")
            .map(str::trim)
            .filter(|address| !address.is_empty())
            .ok_or(ServerError::NoAddress)?
            .to_owned();
        let ranged =
            ["ports", "port-range"].iter().any(|field| text(&options, field).is_some_and(|ports| !ports.is_empty()));
        match options.get("port").map(port) {
            Some(Some(port)) => {
                options.insert("port".into(), port.into());
            }
            None if ranged => {}
            _ => return Err(ServerError::BadPort),
        }
        options.retain(|field, _| !FOREIGN_FIELDS.contains(&field.as_str()));

        let name = name.trim();
        let name = if name.is_empty() { address.as_str() } else { name }.to_owned();
        options.insert("server".into(), address.into());
        Ok(Self { name, options })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn options(&self) -> &Map<String, Value> {
        &self.options
    }
}

fn text<'a>(options: &'a Map<String, Value>, field: &str) -> Option<&'a str> {
    options.get(field).and_then(Value::as_str)
}

fn port(value: &Value) -> Option<u16> {
    let port = match value {
        Value::Number(number) => u16::try_from(number.as_u64()?).ok()?,
        Value::String(text) => text.trim().parse().ok()?,
        _ => return None,
    };
    (port != 0).then_some(port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn server(options: Value) -> Result<Server, ServerError> {
        Server::new("Тест", options.as_object().unwrap().clone())
    }

    #[test]
    fn normalizes_port_and_drops_foreign_fields() {
        let server = server(json!({
            "type": "trojan", "server": " a.example ", "port": "443", "password": "p",
            "dialer-proxy": "other", "interface-name": "eth0", "name": "x",
        }))
        .unwrap();
        assert_eq!(
            Value::Object(server.options().clone()),
            json!({"type": "trojan", "server": "a.example", "port": 443, "password": "p"})
        );
    }

    #[test]
    fn rejects_service_types_and_broken_addresses() {
        let check = |options| server(options).unwrap_err();
        assert_eq!(check(json!({"type": "direct"})), ServerError::UnknownProtocol);
        assert_eq!(check(json!({"type": "ss", "port": 1})), ServerError::NoAddress);
        assert_eq!(check(json!({"type": "ss", "server": "a"})), ServerError::BadPort);
        assert_eq!(check(json!({"type": "ss", "server": "a", "port": 0})), ServerError::BadPort);
        assert_eq!(check(json!({"type": "ss", "server": "a", "port": 70000})), ServerError::BadPort);
    }

    #[test]
    fn validates_when_received_from_another_process() {
        assert!(serde_json::from_value::<Server>(json!({"name": "a", "options": {"type": "ssh"}})).is_err());
    }

    #[test]
    fn unnamed_server_is_shown_by_address() {
        let options = json!({"type": "ss", "server": "a.example", "port": 1});
        let server = Server::new(" ", options.as_object().unwrap().clone()).unwrap();
        assert_eq!(server.name(), "a.example");
    }
}
