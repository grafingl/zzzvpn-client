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
const FOREIGN_FIELDS: [&str; 6] =
    ["name", "dialer-proxy", "interface-name", "routing-mark", "dialerproxy", "dialer_proxy"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ServerError {
    #[error("такой протокол не поддерживается")]
    UnknownProtocol,
    #[error("не указан адрес сервера")]
    NoAddress,
    #[error("неверно указан порт сервера")]
    BadPort,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawServer")]
pub struct Server {
    name: String,
    options: Map<String, Value>,
}

// Do not include imported keys, addresses or provider-controlled text in diagnostics.
impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server").field("details", &self.details()).finish_non_exhaustive()
    }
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
        options.retain(|field, _| !FOREIGN_FIELDS.iter().any(|blocked| blocked.eq_ignore_ascii_case(field.trim())));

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

/// Only an IP literal or host name can be revealed. Never display a URL,
/// user info, a path or a raw configuration field as an address.
pub fn valid_host(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok()
        || (!host.is_empty()
            && host.len() <= 253
            && host.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && label.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
            }))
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

/// Закрытый набор подписей. Секреты и произвольные строки из конфигурации сюда не попадают.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Details {
    pub protocol: &'static str,
    pub transport: Option<&'static str>,
    pub protection: Option<&'static str>,
    pub port: Option<u16>,
}
pub fn protocol_name(kind: &str) -> &'static str {
    match kind {
        "anytls" => "AnyTLS",
        "http" => "HTTP",
        "hysteria" => "Hysteria",
        "hysteria2" => "Hysteria 2",
        "masque" => "MASQUE",
        "mieru" => "Mieru",
        "naive" => "Naïve",
        "shadowquic" => "ShadowQUIC",
        "snell" => "Snell",
        "socks5" => "SOCKS5",
        "ss" => "Shadowsocks",
        "ssr" => "ShadowsocksR",
        "sudoku" => "Sudoku",
        "trojan" => "Trojan",
        "trusttunnel" => "TrustTunnel",
        "tuic" => "TUIC",
        "vless" => "VLESS",
        "vmess" => "VMess",
        "wireguard" => "WireGuard",
        _ => "—",
    }
}
impl Server {
    pub fn details(&self) -> Details {
        let o = self.options();
        let kind = text(o, "type").unwrap_or_default();
        let transport = match text(o, "network").or_else(|| text(o, "transport")) {
            Some("tcp") => Some("TCP"),
            Some("udp") => Some("UDP"),
            Some("ws") => Some("WebSocket"),
            Some("grpc") => Some("gRPC"),
            Some("http") => Some("HTTP"),
            Some("h2") => Some("HTTP/2"),
            Some("xhttp") => Some("XHTTP"),
            Some("httpupgrade") => Some("HTTP Upgrade"),
            Some("quic") => Some("QUIC"),
            _ => match kind {
                "tuic" | "hysteria2" | "hysteria" | "shadowquic" => Some("QUIC"),
                "wireguard" => Some("UDP"),
                _ => None,
            },
        };
        let protection = if kind == "wireguard" && o.contains_key("private-key") {
            let psk = o.contains_key("pre-shared-key")
                || o.get("peers")
                    .and_then(Value::as_array)
                    .is_some_and(|peers| peers.iter().any(|peer| peer.get("pre-shared-key").is_some()));
            Some(if psk { "Ключи + PSK" } else { "Пара ключей" })
        } else if o.get("reality-opts").is_some_and(Value::is_object) {
            Some("REALITY")
        } else if o.get("tls").and_then(Value::as_bool) == Some(true)
            || matches!(kind, "tuic" | "hysteria" | "hysteria2" | "anytls" | "trojan")
        {
            if o.get("skip-cert-verify").and_then(Value::as_bool) == Some(true) {
                Some("TLS без проверки сертификата")
            } else {
                Some("TLS")
            }
        } else {
            None
        };
        let protocol = if kind == "wireguard" && o.get("amnezia-wg-option").is_some_and(Value::is_object) {
            "AmneziaWG"
        } else {
            protocol_name(kind)
        };
        Details { protocol, transport, protection, port: o.get("port").and_then(port) }
    }
}
#[test]
fn all_protocol_names_and_details_are_safe() {
    for kind in PROTOCOLS {
        let options = serde_json::json!({"type":kind,"server":"example.invalid","port":443,"tls":true,"network":"ws","password":"do-not-show"});
        let server = Server::new("other type", options.as_object().unwrap().clone()).unwrap();
        let meta = server.details();
        assert_ne!(meta.protocol, "—");
        assert_eq!(meta.transport, Some("WebSocket"));
        assert_eq!(meta.port, Some(443));
        assert_eq!(meta.protection, Some("TLS"));
        assert!(!format!("{meta:?}").contains("do-not-show"));
    }
}

/// Сравнение по реальному адресу, без опоры на заголовок или номер подписки.
impl Server {
    pub fn endpoint(&self) -> (String, String) {
        let address = self.options["server"].as_str().unwrap_or("").trim_matches(['[', ']']).trim_end_matches('.');
        let host = address
            .parse::<std::net::IpAddr>()
            .map_or_else(|_| address.to_ascii_lowercase(), |ip| ip.to_canonical().to_string());
        let port = self.details().port.map_or_else(
            || text(&self.options, "ports").or_else(|| text(&self.options, "port-range")).unwrap_or("").into(),
            |n| n.to_string(),
        );
        (host, port)
    }
    pub fn same_node(&self, other: &Self) -> bool {
        self.endpoint() == other.endpoint()
    }
    fn requires_udp(&self) -> bool {
        matches!(
            text(&self.options, "type"),
            Some("hysteria" | "hysteria2" | "tuic" | "wireguard" | "shadowquic" | "masque")
        ) || matches!(text(&self.options, "network"), Some("quic" | "udp"))
    }
    fn carries_udp(&self) -> bool {
        !matches!(text(&self.options, "type"), Some("http" | "naive"))
            && self.options.get("udp").and_then(Value::as_bool).unwrap_or_else(|| {
                self.requires_udp() || matches!(text(&self.options, "type"), Some("trojan" | "ss" | "ssr"))
            })
    }
}

/// The UI only needs transport features and an opaque, local endpoint group.
/// Two credentials for one host and port belong to the same group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hop {
    endpoint: u64,
    needs_udp: bool,
    udp: bool,
    valid_exit: bool,
}
impl Hop {
    pub fn from_server(node: &Server, endpoint: u64) -> Self {
        let host = node.endpoint().0;
        let valid_exit = host.parse::<std::net::IpAddr>().is_ok()
            || (host.len() <= 253
                && host.split('.').all(|l| {
                    !l.is_empty() && l.len() <= 63 && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }));
        Self { endpoint, needs_udp: node.requires_udp(), udp: node.carries_udp(), valid_exit }
    }
    pub fn check(self, exit: Self) -> Result<(), RouteError> {
        if self.endpoint == exit.endpoint {
            return Err(RouteError::Same);
        }
        if !exit.valid_exit {
            return Err(RouteError::InvalidExit);
        }
        if exit.needs_udp && !self.udp {
            return Err(RouteError::Udp);
        }
        Ok(())
    }
}

/// Доверенная запись маршрута. Роли не зависят от порядка строк в списке.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(try_from = "RouteFields")]
pub struct Route {
    via: Option<Server>,
    exit: Server,
}
#[derive(Deserialize)]
struct RouteFields {
    via: Option<Server>,
    exit: Server,
}
impl TryFrom<RouteFields> for Route {
    type Error = RouteError;
    fn try_from(raw: RouteFields) -> Result<Self, Self::Error> {
        match raw.via {
            Some(a) => Self::double(a, raw.exit),
            None => Ok(Self::single(raw.exit)),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RouteError {
    #[error("Выберите сервер выхода")]
    MissingExit,
    #[error("Выберите сервер входа")]
    MissingEntry,
    #[error("Для двойного VPN нужен корректный адрес выхода")]
    InvalidExit,
    #[error("Вход и выход должны быть разными узлами")]
    Same,
    #[error("Для выхода нужен UDP. Выберите вход с поддержкой UDP.")]
    Udp,
}
impl Route {
    pub fn single(exit: Server) -> Self {
        Self { via: None, exit }
    }
    pub fn double(entry: Server, exit: Server) -> Result<Self, RouteError> {
        Self::check(&entry, &exit)?;
        Ok(Self { via: Some(entry), exit })
    }
    pub fn check(entry: &Server, exit: &Server) -> Result<(), RouteError> {
        Hop::from_server(entry, 0).check(Hop::from_server(exit, u64::from(!entry.same_node(exit))))
    }
    pub fn first(&self) -> &Server {
        self.via.as_ref().unwrap_or(&self.exit)
    }
    pub fn via(&self) -> Option<&Server> {
        self.via.as_ref()
    }
    pub fn exit(&self) -> &Server {
        &self.exit
    }
    pub fn is_double(&self) -> bool {
        self.via.is_some()
    }
}

#[test]
fn no_udp_route_means_no_second_hop() {
    let node = |kind: &str, address: &str| {
        Server::new("test",serde_json::json!({"type":kind,"server":address,"port":443,"dialer-proxy":"DIRECT","interface-name":"untouched","routing-mark":123,"DIALER-PROXY":"DIRECT"}).as_object().unwrap().clone()).unwrap()
    };
    let a = node("http", "a.example");
    assert_eq!(a.options().len(), 3);
    assert_eq!(Route::double(a.clone(), node("tuic", "b.example")).unwrap_err(), RouteError::Udp);
    assert_eq!(Route::double(a, node("vless", "*.example")).unwrap_err(), RouteError::InvalidExit);
}
