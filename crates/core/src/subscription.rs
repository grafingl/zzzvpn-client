//! Содержимое подписки: список ссылок, тот же список в base64 или YAML в формате Clash.

use std::time::Duration;

use serde_json::Value;

use crate::link;
use crate::server::Server;

const HOUR: Duration = Duration::from_secs(3600);
const DEFAULT_INTERVAL: Duration = Duration::from_secs(24 * 3600);
const MAX_INTERVAL: Duration = Duration::from_secs(7 * 24 * 3600);

/// Заголовок, в котором панели указывают период обновления в часах.
pub const INTERVAL_HEADER: &str = "profile-update-interval";

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("в подписке нет подходящих серверов")]
pub struct NoServers;

pub fn parse(body: &str) -> Result<Vec<Server>, NoServers> {
    let body = body.trim_start_matches('\u{feff}').trim();
    let decoded = link::decode_base64(body).and_then(|bytes| String::from_utf8(bytes).ok());
    let servers = match decoded.filter(|text| text.contains("://")) {
        Some(text) => parse_links(&text),
        None => match parse_links(body) {
            links if links.is_empty() => parse_clash(body),
            links => links,
        },
    };
    if servers.is_empty() { Err(NoServers) } else { Ok(servers) }
}

/// Период обновления из заголовка ответа.
pub fn interval(header: Option<&str>) -> Duration {
    header
        .and_then(|hours| hours.trim().parse::<f64>().ok())
        .filter(|hours| hours.is_finite() && *hours > 0.0)
        .map_or(DEFAULT_INTERVAL, |hours| HOUR.mul_f64(hours.min(24.0 * 365.0)))
        .clamp(HOUR, MAX_INTERVAL)
}

fn parse_links(text: &str) -> Vec<Server> {
    text.lines().filter_map(link::find).filter_map(|line| link::parse(line).ok()).collect()
}

fn parse_clash(text: &str) -> Vec<Server> {
    let Ok(mut document) = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(text) else {
        return Vec::new();
    };
    if document.apply_merge().is_err() {
        return Vec::new();
    }
    let Some(proxies) = document.get("proxies").and_then(|proxies| proxies.as_sequence()) else {
        return Vec::new();
    };
    proxies
        .iter()
        .filter_map(|proxy| {
            let Ok(Value::Object(options)) = serde_json::to_value(proxy) else {
                return None;
            };
            let name = match options.get("name") {
                Some(Value::String(name)) => name.clone(),
                Some(name) => name.to_string(),
                None => String::new(),
            };
            Server::new(&name, options).ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};

    const LINKS: &str =
        "hy2://p@a.example:443#Германия\r\nssr://не-поддерживается\r\n\r\ntrojan://p@b.example:443#США\r\n";

    fn names(servers: &[Server]) -> Vec<&str> {
        servers.iter().map(Server::name).collect()
    }

    #[test]
    fn plain_list() {
        assert_eq!(names(&parse(LINKS).unwrap()), ["Германия", "США"]);
    }

    #[test]
    fn base64_list_in_any_dialect() {
        let wrapped: Vec<String> = STANDARD
            .encode(LINKS)
            .as_bytes()
            .chunks(76)
            .map(|line| String::from_utf8_lossy(line).into_owned())
            .collect();
        for body in [STANDARD.encode(LINKS), URL_SAFE_NO_PAD.encode(LINKS), wrapped.join("\r\n")] {
            assert_eq!(names(&parse(&body).unwrap()), ["Германия", "США"]);
        }
    }

    #[test]
    fn clash_yaml_with_anchors() {
        let yaml = r#"
mixed-port: 7890
common: &common
  type: vless
  port: 443
  tls: true
proxies:
  - <<: *common
    name: "🇳🇱 Нидерланды"
    server: nl.example
    uuid: 00000000-0000-0000-0000-000000000001
    reality-opts: {public-key: KEY, short-id: 0123}
  - {name: 2024, type: hysteria2, server: de.example, port: 8443, password: p, ports: 5000-6000}
  - {name: прямой, type: direct}
proxy-groups:
  - {name: G, type: select, proxies: [2024]}
"#;
        let servers = parse(yaml).unwrap();
        assert_eq!(names(&servers), ["🇳🇱 Нидерланды", "2024"]);
        assert_eq!(servers[0].options()["port"], 443);
        assert_eq!(servers[0].options()["reality-opts"]["public-key"], "KEY");
        assert_eq!(servers[1].options()["ports"], "5000-6000");
    }

    #[test]
    fn rejects_everything_else() {
        for body in ["", "<html><body>404</body></html>", "{\"outbounds\": []}", "proxies: []", "просто текст"]
        {
            assert_eq!(parse(body), Err(NoServers), "{body}");
        }
    }

    #[test]
    fn interval_from_header() {
        assert_eq!(interval(Some("12")), HOUR * 12);
        assert_eq!(interval(Some(" 0.1 ")), HOUR);
        assert_eq!(interval(Some("100000")), MAX_INTERVAL);
        for unusable in [None, Some(""), Some("abc"), Some("-5"), Some("0"), Some("NaN"), Some("inf")] {
            assert_eq!(interval(unusable), DEFAULT_INTERVAL);
        }
    }
}
