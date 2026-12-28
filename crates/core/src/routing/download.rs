//! Public HTTPS documents. No feed headers, cookies, ambient proxies,
//! client actions, filesystem paths or arbitrary GitHub URLs from tree entries.
use super::{
    Bundle, Databases, Format, Installation, MAX_DATABASE, MAX_DOCUMENT, Result, decode, public_ip, public_url,
    safe_text,
};
use std::io::Read;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::time::{Duration, Instant};
use ureq::unversioned::{
    resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
    transport::{DefaultConnector, NextTimeout},
};
use ureq::{Agent, config::Config, http::Uri, tls::TlsConfig};
use url::Url;

const UNAVAILABLE: &str = "Источник недоступен. Проверьте адрес и соединение.";
const TOO_BIG: &str = "Превышен допустимый размер данных маршрутизации.";
const TIME: Duration = Duration::from_secs(16);

#[derive(Debug)]
struct PublicResolver(Option<u16>);
impl Resolver for PublicResolver {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> std::result::Result<ResolvedSocketAddrs, ureq::Error> {
        let fail = || ureq::Error::HostNotFound;
        let host = uri.host().ok_or_else(fail)?.trim_matches(['[', ']']);
        let port = uri.port_u16().unwrap_or(443);
        if self.0 == Some(port) && host == "127.0.0.1" {
            let mut addresses = self.empty();
            addresses.push(SocketAddr::from(([127, 0, 0, 1], port)));
            return Ok(addresses);
        }
        let addrs = if let Some(proxy) = self.0 {
            let mut addresses = self.empty();
            if let Ok(ip) = host.parse::<IpAddr>() {
                addresses.push(SocketAddr::new(ip, port));
            } else {
                // Resolve on the active path. CONNECT receives only filtered IP
                // addresses, while SNI and certificate checks retain the hostname.
                let resolver = Agent::config_builder()
                    .proxy(Some(proxy_config(proxy, false)))
                    .timeout_global(Some(Duration::from_secs(5)))
                    .max_redirects(0)
                    .https_only(true)
                    .build()
                    .new_agent();
                for kind in ["A", "AAAA"] {
                    let mut answer = resolver
                        .get(format!("https://cloudflare-dns.com/dns-query?name={host}&type={kind}"))
                        .header("Accept", "application/dns-json")
                        .call()?;
                    let bytes = answer.body_mut().with_config().limit(32 * 1024).read_to_vec()?;
                    let response: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| fail())?;
                    if let Some(items) = response["Answer"].as_array() {
                        for record in items {
                            if let Some(ip) = record["data"].as_str().and_then(|s| s.parse::<IpAddr>().ok())
                                && addresses.len() < 12
                            {
                                addresses.push(SocketAddr::new(ip, port));
                            }
                        }
                    }
                    if !addresses.is_empty() {
                        break;
                    }
                }
            }
            addresses
        } else {
            DefaultResolver::default().resolve(uri, config, timeout)?
        };
        if addrs.is_empty() || addrs.iter().any(|a| !public_ip(a.ip())) {
            return Err(fail());
        }
        Ok(addrs)
    }
}
fn proxy_config(port: u16, local: bool) -> ureq::Proxy {
    ureq::Proxy::builder(ureq::ProxyProtocol::Http)
        .host("127.0.0.1")
        .port(port)
        .resolve_target(local)
        .build()
        .expect("fixed loopback proxy")
}
pub fn fetch(source: &str, proxy: Option<u16>, max: usize) -> Result<Vec<u8>> {
    let mut url = public_url(source)?;
    let start = Instant::now();
    for _ in 0..=3 {
        let remaining = TIME.checked_sub(start.elapsed()).filter(|d| !d.is_zero()).ok_or(UNAVAILABLE)?;
        let config = Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(remaining))
            .proxy(proxy.map(|p| proxy_config(p, true)))
            .user_agent("ZZZvpn-routing/1.0")
            .tls_config(TlsConfig::builder().root_certs(crate::http::TRUSTED.clone()).build())
            .build();
        let agent = Agent::with_parts(config, DefaultConnector::default(), PublicResolver(proxy));
        let mut response =
            agent.get(url.as_str()).header("Accept-Encoding", "identity").call().map_err(|_| UNAVAILABLE)?;
        if response.status().is_redirection() {
            let location = response.headers().get("location").and_then(|v| v.to_str().ok()).ok_or(UNAVAILABLE)?;
            let next = url.join(location).map_err(|_| UNAVAILABLE)?;
            url = public_url(next.as_str())?;
            continue;
        }
        if !response.status().is_success() {
            return Err(UNAVAILABLE.into());
        }
        if response.headers().get("content-encoding").is_some_and(|c| c != "identity") {
            return Err("Не поддерживается упакованная база. Выберите исходный файл.".into());
        }
        return read_limit(response.body_mut().as_reader(), max.min(MAX_DATABASE));
    }
    Err("Слишком много перенаправлений.".into())
}
fn read_limit(input: impl Read, max: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    input.take(max as u64 + 1).read_to_end(&mut data).map_err(|_| UNAVAILABLE)?;
    if data.len() > max {
        return Err(TOO_BIG.into());
    }
    Ok(data)
}
fn text(data: Vec<u8>) -> Result<String> {
    String::from_utf8(data).map_err(|_| "Нужен текст UTF-8.".into())
}

pub fn from_file(path: &Path) -> Result<String> {
    if !path.is_file() {
        return Err("Выберите локальный файл профиля.".into());
    }
    text(read_limit(std::fs::File::open(path).map_err(|_| "Не удалось открыть выбранный файл.")?, MAX_DOCUMENT)?)
}
fn segment(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 96
        && !matches!(v, "." | "..")
        && v.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}
pub fn repository(input: &str) -> Option<String> {
    let url = public_url(input).ok()?;
    if url.host_str() != Some("github.com") || url.query().is_some() {
        return None;
    }
    let path = url.path().trim_matches('/').trim_end_matches(".git");
    let (owner, repo) = path.split_once('/')?;
    (segment(owner) && segment(repo)).then(|| format!("{owner}/{repo}"))
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub format: Format,
    pub variant: String,
    pub link: String,
    pub paired: Option<String>,
    pub update: String,
}
pub fn catalog(repo: &str, tree: &str, commit: &str) -> Result<Vec<Card>> {
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(UNAVAILABLE.into());
    }
    let root = repository(repo).ok_or("Неверная ссылка на репозиторий.")?;
    let data: serde_json::Value = serde_json::from_str(tree).map_err(|_| UNAVAILABLE)?;
    if data["truncated"] == true {
        return Err("Получен неполный список профилей.".into());
    }
    let mut grouped = std::collections::BTreeMap::new();
    for item in data["tree"].as_array().ok_or(UNAVAILABLE)? {
        if item["type"] != "blob" {
            continue;
        }
        let Some((folder, file)) = item["path"].as_str().and_then(|v| v.split_once('/')) else { continue };
        if !matches!(folder, "HAPP" | "INCY") || !segment(file) {
            continue;
        }
        let Some((name, ext)) = file.rsplit_once('.') else { continue };
        if !segment(name) || !matches!(ext.to_ascii_uppercase().as_str(), "JSON" | "DEEPLINK") {
            continue;
        }
        let pair = grouped.entry((folder, name)).or_insert([None, None]);
        let index = usize::from(ext.eq_ignore_ascii_case("deeplink"));
        pair[index] = Some(format!("{folder}/{file}"));
        if grouped.len() > 128 {
            return Err("В каталоге больше 128 вариантов.".into());
        }
    }
    let raw = format!("https://raw.githubusercontent.com/{root}");
    let out = grouped
        .into_iter()
        .filter_map(|((folder, name), [json, deeplink])| {
            let first = json.as_ref().or(deeplink.as_ref())?;
            Some(Card {
                format: Format::from_path(folder),
                variant: name.to_owned(),
                link: format!("{raw}/{commit}/{first}"),
                paired: if json.is_some() { deeplink.as_ref().map(|p| format!("{raw}/{commit}/{p}")) } else { None },
                update: format!("{raw}/HEAD/{first}"),
            })
        })
        .collect::<Vec<_>>();
    if out.is_empty() {
        return Err("В HAPP и INCY не найдено профилей.".into());
    }
    Ok(out)
}

pub fn fetch_catalog(input: &str, port: Option<u16>) -> Result<Vec<Card>> {
    catalog_with(input, |url, max| fetch(url, port, max))
}
/// Trees have their own object ID. Use the commit, never the tree ID, as
/// the revision for raw links. Verify the tree belongs to that same commit.
pub fn catalog_with(input: &str, mut get: impl FnMut(&str, usize) -> Result<Vec<u8>>) -> Result<Vec<Card>> {
    let root = repository(input).ok_or("Укажите ссылку на репозиторий.")?;
    let api = format!("https://api.github.com/repos/{root}");
    let head: serde_json::Value =
        serde_json::from_slice(&get(&format!("{api}/commits?per_page=1"), MAX_DOCUMENT)?).map_err(|_| UNAVAILABLE)?;
    let commit = head[0]["sha"].as_str().ok_or(UNAVAILABLE)?;
    let tree_sha = head[0]["commit"]["tree"]["sha"]
        .as_str()
        .filter(|s| s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or(UNAVAILABLE)?;
    let tree = text(get(&format!("{api}/git/trees/{tree_sha}?recursive=1"), 1 << 20)?)?;
    let response: serde_json::Value = serde_json::from_str(&tree).map_err(|_| UNAVAILABLE)?;
    if response["sha"] != tree_sha {
        return Err("Версия каталога изменилась. Повторите получение списка.".into());
    }
    catalog(input, &tree, commit)
}
fn raw_link(input: &str) -> Result<Url> {
    let url = public_url(input)?;
    if url.host_str() != Some("github.com") {
        return Ok(url);
    }
    let parts: Vec<_> = url.path().trim_matches('/').split('/').collect();
    if parts.len() < 5 || parts[2] != "blob" || !parts.iter().all(|s| segment(s)) {
        return Err("Выберите файл GitHub или корень репозитория.".into());
    }
    public_url(&format!("https://raw.githubusercontent.com/{}/{}/{}", parts[0], parts[1], parts[3..].join("/")))
}

pub fn load(input: &str, card: Option<&Card>, port: Option<u16>) -> Result<Installation> {
    load_with(input, card, |url, max| fetch(url, port, max))
}
pub fn load_with(
    input: &str,
    card: Option<&Card>,
    mut get: impl FnMut(&str, usize) -> Result<Vec<u8>>,
) -> Result<Installation> {
    let input = input.trim();
    let (source, hint, variant, body) = if let Some(c) = card {
        public_url(&c.link)?;
        public_url(&c.update)?;
        (Some(c.update.clone()), c.format, c.variant.clone(), text(get(&c.link, MAX_DOCUMENT)?)?)
    } else if input.to_ascii_lowercase().starts_with("https://") {
        let url = raw_link(input)?;
        let filename = url.path().rsplit('/').next().unwrap_or_default();
        let name = filename
            .rsplit_once('.')
            .filter(|(s, ext)| {
                url.host_str() == Some("raw.githubusercontent.com")
                    && safe_text(s)
                    && s.len() <= 24
                    && ["json", "deeplink"].iter().any(|f| ext.eq_ignore_ascii_case(f))
            })
            .map_or("Профиль", |(s, _)| s);
        (
            Some(url.to_string()),
            Format::from_path(url.path()),
            name.to_string(),
            text(get(url.as_str(), MAX_DOCUMENT)?)?,
        )
    } else {
        (None, Format::Compatible, "Профиль".into(), input.to_owned())
    };
    let (format, model) = decode(&body, hint)?;
    if let Some(link) = card.and_then(|c| c.paired.as_ref()) {
        public_url(link)?;
        if decode(&text(get(link, MAX_DOCUMENT)?)?, format)?.1 != model {
            return Err("JSON и ссылка варианта содержат разные правила.".into());
        }
    }
    let mut get_db = |url: &str| if url.is_empty() { Ok(Vec::new()) } else { get(url, MAX_DATABASE) };
    let data = Databases::new(&get_db(&model.geosite)?, &get_db(&model.geoip)?)?;
    Ok(Installation { id: 0, source, bundle: Bundle { format, variant, data, model } })
}
pub fn refresh(item: &Installation, port: Option<u16>) -> Result<Installation> {
    let url = item.source.as_deref().ok_or("Выберите новый файл или вставьте данные.")?;
    let mut next = load(url, None, port)?;
    if next.bundle.format != item.bundle.format {
        return Err("Источник вернул профиль другого формата.".into());
    }
    next.id = item.id;
    Ok(next)
}
