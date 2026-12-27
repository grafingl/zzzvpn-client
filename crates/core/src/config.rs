//! Конфигурация mihomo для одного подключения.
//!
//! Результат — JSON: он же корректный YAML, который читает ядро.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::APP_NAME;
use crate::server::Server;

/// Имя сервера внутри конфигурации: пользовательское имя могло бы совпасть со служебным.
const OUTBOUND: &str = "vpn";

/// Местная сеть: принтеры, роутер, общие папки. Это не интернет, поэтому идёт напрямую.
pub const LOCAL_V4: [(&str, u8); 7] = [
    ("10.0.0.0", 8),
    ("127.0.0.0", 8),
    ("169.254.0.0", 16),
    ("172.16.0.0", 12),
    ("192.168.0.0", 16),
    ("224.0.0.0", 4),
    ("255.255.255.255", 32),
];
pub const LOCAL_V6: [(&str, u8); 4] = [("::1", 128), ("fc00::", 7), ("fe80::", 10), ("ff00::", 8)];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Proxy,
    #[default]
    Tun,
}

/// Локальные порты и секрет управления, новые на каждый запуск ядра.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub proxy_port: u16,
    pub control_port: u16,
    pub secret: String,
}

pub fn build(server: &Server, mode: Mode, endpoints: &Endpoints) -> Value {
    let mut outbound = server.options().clone();
    outbound.insert("name".into(), OUTBOUND.into());

    json!({
        "mixed-port": endpoints.proxy_port,
        "allow-lan": false,
        "bind-address": "127.0.0.1",
        "external-controller": format!("127.0.0.1:{}", endpoints.control_port),
        "external-controller-cors": {"allow-origins": [], "allow-private-network": false},
        "secret": endpoints.secret,
        "mode": "rule",
        "log-level": "warning",
        "ipv6": true,
        "find-process-mode": "off",
        "geo-auto-update": false,
        "profile": {"store-selected": false, "store-fake-ip": false},
        "dns": dns(),
        "tun": tun(mode),
        "proxies": [outbound],
        "rules": rules(),
    })
}

fn dns() -> Value {
    let through_vpn = |address: &str| format!("https://{address}/dns-query#{OUTBOUND}");
    json!({
        "enable": true,
        // Программы получают подставные IPv4-адреса, а настоящий адрес узнаёт уже VPN-сервер.
        "ipv6": false,
        "enhanced-mode": "fake-ip",
        "fake-ip-range": "198.18.0.1/16",
        // Проверка интернета в Windows и поиск внешнего адреса требуют настоящих ответов.
        "fake-ip-filter": ["+.lan", "+.local", "+.msftconnecttest.com", "+.msftncsi.com", "+.stun.*.*", "+.stun.*.*.*"],
        "nameserver": [through_vpn("1.1.1.1"), through_vpn("8.8.8.8")],
        // Только адрес самого VPN-сервера приходится узнавать до подключения к нему.
        "proxy-server-nameserver": ["system", "https://1.1.1.1/dns-query", "https://8.8.8.8/dns-query"],
    })
}

fn tun(mode: Mode) -> Value {
    match mode {
        Mode::Proxy => json!({"enable": false}),
        Mode::Tun => json!({
            "enable": true,
            "device": APP_NAME,
            "stack": "mips",
            "auto-route": true,
            "auto-detect-interface": true,
            "strict-route": true,
            "dns-hijack": ["any:53", "tcp://any:53"],
        }),
    }
}

fn rules() -> Vec<String> {
    let v4 = LOCAL_V4.iter().map(|(address, prefix)| format!("IP-CIDR,{address}/{prefix},DIRECT,no-resolve"));
    let v6 = LOCAL_V6.iter().map(|(address, prefix)| format!("IP-CIDR6,{address}/{prefix},DIRECT,no-resolve"));
    v4.chain(v6)
        .chain([
            format!("MATCH,{OUTBOUND}"),
            // Если сервер не передаёт UDP, ядро пропускает правило выше
            // и без этой строки отправило бы такой трафик мимо VPN.
            "MATCH,REJECT".into(),
        ])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(mode: Mode) -> Value {
        let options = json!({"type": "ss", "server": "a.example", "port": 1, "cipher": "none", "password": ""});
        let server = Server::new("DIRECT", options.as_object().unwrap().clone()).unwrap();
        build(&server, mode, &Endpoints { proxy_port: 1080, control_port: 9090, secret: "s".into() })
    }

    #[test]
    fn listens_only_locally() {
        let config = config(Mode::Proxy);
        assert_eq!(config["allow-lan"], false);
        assert_eq!(config["external-controller"], "127.0.0.1:9090");
        assert_eq!(config["secret"], "s");
    }

    #[test]
    fn user_names_cannot_shadow_builtin_ones() {
        assert_eq!(config(Mode::Tun)["proxies"][0]["name"], OUTBOUND);
    }

    #[test]
    fn unsupported_traffic_is_rejected_instead_of_leaking() {
        let rules = rules();
        assert_eq!(rules[rules.len() - 2..], ["MATCH,vpn", "MATCH,REJECT"]);
    }

    #[test]
    fn dns_goes_through_vpn() {
        for resolver in config(Mode::Tun)["dns"]["nameserver"].as_array().unwrap() {
            assert!(resolver.as_str().unwrap().ends_with("#vpn"));
        }
    }

    #[test]
    fn tunnel_is_enabled_only_in_its_mode() {
        assert_eq!(config(Mode::Proxy)["tun"]["enable"], false);
        let tun = &config(Mode::Tun)["tun"];
        assert_eq!(
            (&tun["enable"], &tun["strict-route"], &tun["device"]),
            (&json!(true), &json!(true), &json!(APP_NAME))
        );
    }
}
