//! Конфигурация mihomo для одного подключения.
//!
//! Результат — JSON: он же корректный YAML, который читает ядро.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::APP_NAME;
use crate::server::{Route, Server};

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

pub const fn default_lan() -> bool {
    true
}

pub fn build(server: &Server, mode: Mode, endpoints: &Endpoints) -> Value {
    build_with_lan(server, mode, endpoints, true)
}

pub fn build_with_lan(server: &Server, mode: Mode, endpoints: &Endpoints, lan: bool) -> Value {
    build_route(&Route::single(server.clone()), mode, endpoints, lan)
}

fn proxy(server: &Server, name: &str) -> serde_json::Map<String, Value> {
    let mut options = server.options().clone();
    crate::wireguard::resolve_keepalive(&mut options);
    options.insert("name".into(), name.into());
    options
}

pub fn build_route(route: &Route, mode: Mode, endpoints: &Endpoints, lan: bool) -> Value {
    const INBOUND: &str = "vpn-entry";
    let mut proxies = Vec::with_capacity(2);
    let mut dns = dns(lan);
    let mut outbound = proxy(route.exit(), OUTBOUND);
    if let Some(first) = route.via() {
        proxies.push(proxy(first, INBOUND));
        outbound.insert("dialer-proxy".into(), INBOUND.into());
        let host = route.exit().endpoint().0;
        if host.parse::<std::net::IpAddr>().is_err() && host != first.endpoint().0 {
            // The chain dialer normally forwards the hostname as-is. Transports which
            // pre-resolve must also reach their resolver via A.
            dns["proxy-server-nameserver-policy"] = json!({(host):[
                format!("https://1.1.1.1/dns-query#{INBOUND}"),
                format!("https://8.8.8.8/dns-query#{INBOUND}")
            ]});
        }
    }
    proxies.push(outbound);
    base(mode, endpoints, lan, dns, json!(proxies))
}

/// A disconnected guard has no VPN credentials, server selection or catalog.
pub(crate) fn isolated(mode: Mode, endpoints: &Endpoints) -> Value {
    base(mode, endpoints, false, dns(false), json!([]))
}

fn base(mode: Mode, endpoints: &Endpoints, lan: bool, dns: Value, proxies: Value) -> Value {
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
        "dns": dns,
        "tun": tun(mode,lan),
        "proxies": proxies,
        "rules": rules(lan),
    })
}

/// Keep the profile hostname for TLS/SNI, but forbid a second bootstrap query.
pub fn pin(config: &mut Value, hostname: &str, addresses: &[std::net::IpAddr]) {
    config["hosts"] = json!({(hostname):addresses});
    config["dns"]["proxy-server-nameserver"] = json!(["rcode://name_error"]);
}
fn dns(lan: bool) -> Value {
    let through_vpn = |address: &str| format!("https://{address}/dns-query#{OUTBOUND}");
    json!({
        "enable": true,
        // Программы получают подставные IPv4-адреса, а настоящий адрес узнаёт уже VPN-сервер.
        "ipv6": false,
        "enhanced-mode": "fake-ip",
        "nameserver-policy": local_names(lan),
        "fake-ip-range": "198.18.0.1/16",
        // Проверка интернета в Windows и поиск внешнего адреса требуют настоящих ответов.
        "fake-ip-filter": ["+.lan", "+.local", "+.msftconnecttest.com", "+.msftncsi.com", "+.stun.*.*", "+.stun.*.*.*"],
        "nameserver": [through_vpn("1.1.1.1"), through_vpn("8.8.8.8")],
        // Только адрес самого VPN-сервера приходится узнавать до подключения к нему.
        "proxy-server-nameserver": ["system", "https://1.1.1.1/dns-query", "https://8.8.8.8/dns-query"],
    })
}

const LOCAL_NAMES: [&str; 8] =
    ["lan", "local", "localhost", "home.arpa", "localdomain", "internal", "in-addr.arpa", "ip6.arpa"];
fn local_names(lan: bool) -> Value {
    let mut map = serde_json::Map::new();
    for suffix in LOCAL_NAMES {
        // Внешний DNS не должен видеть имена локальных узлов.
        map.insert(format!("+.{suffix}"), json!(if lan { "system" } else { "rcode://name_error" }));
    }
    map.insert("*".to_string(), json!(if lan { "system" } else { "rcode://name_error" }));
    Value::Object(map)
}
fn tun(mode: Mode, lan: bool) -> Value {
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
            "route-exclude-address": if lan{networks().filter(|(ip,_)|*ip!="127.0.0.0" && *ip!="::1").map(|(ip,n)|format!("{ip}/{n}")).collect::<Vec<_>>()}else{vec![]},
        }),
    }
}

fn networks() -> impl Iterator<Item = (&'static str, u8)> {
    LOCAL_V4.into_iter().chain(LOCAL_V6)
}
fn rules(lan: bool) -> Vec<String> {
    let local = if lan { "DIRECT" } else { "REJECT" };
    let names = LOCAL_NAMES.into_iter().map(|suffix| format!("DOMAIN-SUFFIX,{suffix},{local}"));
    names
        .chain([format!("DOMAIN-REGEX,^[^.]+$,{local}")])
        .chain(networks().map(|(address, prefix)| {
            let action = if matches!(address, "127.0.0.0" | "::1") { "DIRECT" } else { local };
            let kind = if address.contains(':') { "IP-CIDR6" } else { "IP-CIDR" };
            format!("{kind},{address}/{prefix},{action},no-resolve")
        }))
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
        let rules = rules(true);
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

#[test]
fn bypass_is_consistent() {
    for lan in [true, false] {
        let rules = rules(lan);
        for (addr, pfx) in networks() {
            let action = if lan || matches!(addr, "127.0.0.0" | "::1") { "DIRECT" } else { "REJECT" };
            assert!(rules.iter().any(|r| r.contains(&format!(",{addr}/{pfx},{action},no-resolve"))));
        }
        assert_eq!(dns(lan)["nameserver-policy"]["+.local"], if lan { "system" } else { "rcode://name_error" });
        assert_eq!(tun(Mode::Tun, lan)["route-exclude-address"].as_array().unwrap().is_empty(), !lan);
        assert!(rules.iter().any(|r| r.starts_with("DOMAIN-REGEX,")));
    }
}
