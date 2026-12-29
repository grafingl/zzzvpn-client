//! Содержимое подписки: ссылки, Xray JSON, Clash YAML/JSON и оболочка Base64.

use std::time::Duration;

use serde::{Deserialize, Serialize};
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

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Client {
    #[default]
    Standard,
    Happ,
}
impl Client {
    pub fn agent(self) -> String {
        match self {
            Self::Standard => crate::mihomo::user_agent(),
            Self::Happ => "Happ/4.0.1 (Windows NT 10.0; Win64; x64)".to_owned(),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Стандартный",
            Self::Happ => "Happ для Windows",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Metadata {
    pub title: Option<String>,
    pub upload: Option<u64>,
    pub download: Option<u64>,
    pub total: Option<u64>,
    pub expire: Option<u64>,
}
impl Metadata {
    pub fn used(&self) -> Option<u64> {
        self.upload?.checked_add(self.download?)
    }
    pub fn left(&self) -> Option<u64> {
        Some(self.total?.saturating_sub(self.used()?))
    }
    pub fn expired(&self, now: u64) -> bool {
        self.expire.is_some_and(|t| t != 0 && t <= now)
    }
    pub fn exhausted(&self) -> bool {
        self.total.is_some_and(|limit| {
            limit > 0
                && match (self.upload, self.download) {
                    (Some(a), Some(b)) => a.checked_add(b).is_none_or(|n| n >= limit),
                    _ => self.upload.or(self.download).is_some_and(|n| n >= limit),
                }
        })
    }
    fn merge_usage(&mut self, raw: &str) {
        for field in raw.split(';') {
            let Some((name, value)) = field.split_once('=') else { continue };
            let Ok(n) = value.trim().parse::<u64>() else { continue };
            match name.trim().to_ascii_lowercase().as_str() {
                "upload" => self.upload = Some(n),
                "download" => self.download = Some(n),
                "total" => self.total = (n > 0).then_some(n),
                "expire" if n <= 253402300799 => self.expire = (n > 0).then_some(n),
                _ => {}
            }
        }
    }
}

pub struct Feed {
    pub servers: Vec<Server>,
    pub info: Metadata,
    pub interval: Duration,
}
pub fn safe_title(text: &str) -> Option<String> {
    let s = text.trim();
    let lower = s.to_ascii_lowercase();
    if s.is_empty()
        || s.chars().any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        || s.contains("://")
        || s.contains('@')
        || ["token=", "password=", "secret=", "authorization:", "key="].iter().any(|n| lower.contains(n))
        || s.split_whitespace().any(|t| {
            let word = t.trim_matches(|c: char| !c.is_ascii() || matches!(c, '[' | ']' | '(' | ')' | ',' | ';'));
            let domain = |part: &str| {
                let host = part.split(':').next().unwrap_or_default().trim_matches('.');
                host.contains('.')
                    && host
                        .rsplit('.')
                        .next()
                        .is_some_and(|last| last.len() >= 2 && last.bytes().all(|ch| ch.is_ascii_alphabetic()))
                    && host
                        .split('.')
                        .all(|label| !label.is_empty() && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            };
            t.parse::<std::net::SocketAddr>().is_ok()
                || word.parse::<std::net::IpAddr>().is_ok()
                || word.split(['=', '/', '#', '|', '@', ';', ',']).any(|s| {
                    let s = s.trim_matches(['[', ']', '(', ')']);
                    s.parse::<std::net::IpAddr>().is_ok() || s.parse::<std::net::SocketAddr>().is_ok() || domain(s)
                })
                || word.len() >= 32
                    && word.is_ascii()
                    && word.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_+/=".contains(&b))
        })
    {
        return None;
    }
    Some(s.to_owned())
}
fn title(raw: &str) -> Option<String> {
    let s = raw.trim();
    if let Some((prefix, encoded)) = s.split_once(':')
        && prefix.eq_ignore_ascii_case("base64")
    {
        return safe_title(&String::from_utf8(link::decode_base64(encoded.trim())?).ok()?);
    }
    safe_title(s)
}
fn comments(text: &str, info: &mut Metadata, hours: &mut Option<String>) {
    for line in text.lines() {
        let Some((key, value)) = line.trim_start().strip_prefix('#').and_then(|s| s.split_once(':')) else { continue };
        match key.trim().to_ascii_lowercase().as_str() {
            "profile-title" => {
                if let Some(t) = title(value) {
                    info.title = Some(t)
                }
            }
            "subscription-userinfo" => info.merge_usage(value),
            INTERVAL_HEADER => *hours = Some(value.trim().to_string()),
            _ => {}
        }
    }
}
pub fn parse_feed(body: &str, headers: &crate::http::Headers) -> Result<Feed, NoServers> {
    let body = body.trim_start_matches('\u{feff}').trim();
    let mut info = Metadata::default();
    let mut hours = None;
    comments(body, &mut info, &mut hours);
    let payload = body.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n");
    let decoded = link::decode_base64(&payload).and_then(|v| String::from_utf8(v).ok());
    let text = decoded.as_deref().unwrap_or(body).trim_start_matches('\u{feff}');
    if decoded.is_some() {
        comments(text, &mut info, &mut hours);
    }
    if let Some(t) = headers.title.as_deref().and_then(title) {
        info.title = Some(t);
    }
    if let Some(h) = headers.usage.as_deref() {
        info.merge_usage(h);
    }
    if let Some(h) = &headers.interval
        && h.trim().parse::<f64>().is_ok_and(|v| v > 0. && v.is_finite())
    {
        hours = Some(h.clone());
    }
    let servers = if crate::wireguard::looks_like(text) {
        crate::wireguard::parse(text, None).map_err(|_| NoServers)?
    } else if looks_structured(text) {
        let cleaned = text.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n");
        let documents =
            serde_json::Deserializer::from_str(cleaned.trim_start_matches('\u{feff}').trim()).into_iter::<Value>();
        let mut result = Vec::new();
        let mut remaining = crate::http::MAX_BODY as usize;
        for document in documents {
            let Ok(doc) = document else {
                // YAML flow mappings (e.g. "{proxies: [...]}" ) are not necessarily JSON.
                result = parse_clash(&cleaned);
                break;
            };
            if doc.get("proxies").is_some() {
                result.extend(parse_clash(&doc.to_string()));
            } else {
                result.extend(link::xray::extract(&doc, &mut remaining).ok_or(NoServers)?);
            }
        }
        result
    } else {
        let links = parse_links(text);
        if links.is_empty() { parse_clash(text) } else { links }
    };
    if servers.is_empty() {
        return Err(NoServers);
    }
    Ok(Feed { servers, info, interval: interval(hours.as_deref()) })
}
pub fn parse(body: &str) -> Result<Vec<Server>, NoServers> {
    Ok(parse_feed(body, &Default::default())?.servers)
}

/// Период обновления из заголовка ответа.
pub fn interval(header: Option<&str>) -> Duration {
    header
        .and_then(|hours| hours.trim().parse::<f64>().ok())
        .filter(|hours| hours.is_finite() && *hours > 0.0)
        .map_or(DEFAULT_INTERVAL, |hours| HOUR.mul_f64(hours.min(24.0 * 365.0)))
        .clamp(HOUR, MAX_INTERVAL)
}

pub(crate) fn looks_structured(text: &str) -> bool {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .is_some_and(|s| {
            s.starts_with('{') || s.starts_with('[') && (s.len() == 1 || s[1..].trim_start().starts_with(['{', '"']))
        })
}

fn parse_links(text: &str) -> Vec<Server> {
    text.lines()
        .filter(|s| !s.trim_start().starts_with('#'))
        .filter_map(link::find)
        .filter_map(|line| link::parse(line).ok())
        .collect()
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

#[cfg(test)]
mod metadata_tests {
    use super::*;
    use crate::http::{self, Headers};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{Arc, Barrier},
        thread,
    };
    const BODY: &str = "#profile-title: Север\n#subscription-userinfo: EXPIRE=1800000000; total = 100 ; download=51; upload=49\n#profile-update-interval: 3\n#profile-title: https://test.invalid\ntrojan://sample@a.invalid:443#Москва";
    #[test]
    fn headers_override_individual_valid_fields() {
        let headers = Headers {
            title: Some(format!("Base64:{}", STANDARD.encode("Восток"))),
            usage: Some(" TOTAL=120;upload=bad;download=91; expire=notatime".into()),
            interval: Some("invalid".into()),
        };
        let feed = parse_feed(&STANDARD.encode(BODY), &headers).unwrap();
        assert_eq!(feed.servers.len(), 1);
        assert_eq!(feed.interval, HOUR * 3);
        let m = feed.info;
        assert_eq!(m.title.as_deref(), Some("Восток"));
        assert_eq!(m.used(), Some(140));
        assert_eq!(m.left(), Some(0));
        assert!(m.exhausted());
        assert!(!m.expired(1799999999));
        assert!(m.expired(1800000000));
    }
    #[test]
    fn zero_partial_overflow_and_comments() {
        let mut m = Metadata::default();
        m.merge_usage(" upload=0; expire=0; total=0");
        assert_eq!((m.total, m.expire, m.upload, m.download), (None, None, Some(0), None));
        assert_eq!(m.used(), None);
        assert!(!m.exhausted());
        m.merge_usage("upload=18446744073709551615; download=1; total=1000");
        assert!(m.used().is_none() && m.exhausted());
        let body = "#profile-title: YAML\n#subscription-userinfo: download=8\nproxies:\n  - {name: X, type: http, server: example.invalid, port: 8080}\n";
        let feed = parse_feed(&STANDARD.encode(body), &Headers::default()).unwrap();
        assert_eq!(feed.info.title.as_deref(), Some("YAML"));
        assert_eq!(feed.info.download, Some(8));
        assert!(parse("#profile-title: trojan://sample@a.invalid:443").is_err());
    }
    #[test]
    #[ignore = "Network tests require an isolated Windows lab"]
    fn parallel_agents_seen_at_loopback_receiver() {
        let barrier = Arc::new(Barrier::new(2));
        let jobs=[Client::Standard,Client::Happ].map(|kind|{
            let barrier=barrier.clone();
            thread::spawn(move||{
                let socket=TcpListener::bind("127.0.0.1:0").unwrap();let address=socket.local_addr().unwrap();
                let receiver=thread::spawn(move||{
                    let (mut client,_)=socket.accept().unwrap();
                    client.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
                    let mut request=Vec::new();
                    while !request.ends_with(b"\r\n\r\n")&&request.len()<8192{
                        let mut buf=[0;512];let read=client.read(&mut buf).unwrap();if read==0{break;}
                        request.extend_from_slice(&buf[..read]);
                    }
                    let data=String::from_utf8(request).unwrap();
                    let ua=data.lines().filter_map(|s|s.split_once(':')).find(|(k,_)|k.eq_ignore_ascii_case("user-agent")).unwrap().1.trim().to_owned();
                    let body=if kind==Client::Happ{STANDARD.encode(BODY)}else{BODY.to_owned()};
                    let reply=format!("HTTP/1.1 200 OK\r\nPrOfIle-TitLE: base64:{}\r\nSuBscriptIon-Userinfo: upload=1; total=200\r\nProfile-Update-Interval: 5\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",STANDARD.encode("Подписка"),body.len());
                    client.write_all(reply.as_bytes()).unwrap();ua
                });
                let agent=http::loopback(&kind.agent());
                barrier.wait();
                let page=http::fetch(&agent,&format!("http://{address}/"),INTERVAL_HEADER).unwrap();
                let seen=receiver.join().unwrap();
                assert_eq!(seen,if kind==Client::Happ{"Happ/4.0.1 (Windows NT 10.0; Win64; x64)"}else{"clash.meta/v1.19.36"});
                let feed=parse_feed(&page.body,&page.fields).unwrap();
                assert_eq!(feed.info.title.as_deref(),Some("Подписка"));assert_eq!(feed.info.used(),Some(52));
                assert_eq!(feed.interval,HOUR*5);assert_eq!(feed.servers.len(),1);
            })
        });
        for job in jobs {
            job.join().unwrap();
        }
    }
}

#[test]
fn attached_emoji_cannot_disguise_a_private_caption() {
    for s in [
        "🇩🇪192.0.2.1",
        "🚀node.invalid:443",
        "🔥00000000-0000-4000-8000-000000000001",
        "server=203.0.113.1",
        "🇩🇪token=example",
    ] {
        assert_eq!(safe_title(s), None, "{s}");
    }
    for s in ["⚡️ Север", "👩🏽‍💻 Тест", "🇸🇪 Стокгольм 🚀", "🇩🇪 Frankfurt"]
    {
        assert_eq!(safe_title(s).as_deref(), Some(s));
    }
}
