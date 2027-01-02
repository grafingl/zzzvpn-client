//! Profile data is separate from the subscription client's HTTP identity.
//! The service only accepts this typed model and bounded binary databases.
//! No external JSON is merged into a core configuration.
mod applications;
mod database;
mod import;
pub use applications::{Application, Executable, RoutingSelection, Selection};
mod download;
mod plan;
pub use download::{
    Card, catalog, catalog_with, fetch, fetch_catalog, from_file, load, load_with, refresh, repository,
};
pub use plan::{Decision, Plan, Policy};

use base64::{Engine as _, engine::general_purpose as b64};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::str::FromStr;
use url::Url;

pub type Result<T> = std::result::Result<T, String>;
pub const MAX_DOCUMENT: usize = 256 * 1024;
pub const MAX_DATABASE: usize = 4 * 1024 * 1024;
const MAX_RECORDS: usize = 125_000;
const CLOUDFLARE_DOH: &str = "https://cloudflare-dns.com/dns-query";
const CLOUDFLARE_IP: &str = "1.1.1.1";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    Happ,
    Incy,
    #[default]
    Compatible,
}
impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Self::Happ => "Happ",
            Self::Incy => "INCY",
            Self::Compatible => "Совместимый профиль Happ / INCY",
        }
    }
    fn from_path(path: &str) -> Self {
        if path.split('/').any(|s| s.eq_ignore_ascii_case("happ")) {
            Self::Happ
        } else if path.split('/').any(|s| s.eq_ignore_ascii_case("incy")) {
            Self::Incy
        } else {
            Self::Compatible
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "PascalCase")]
pub struct Model {
    pub name: String,
    #[serde(deserialize_with = "flag")]
    pub global_proxy: bool,
    #[serde(default, deserialize_with = "flag")]
    pub use_chunk_files: bool,
    #[serde(default)]
    pub remote_dns: String,
    #[serde(default)]
    pub domestic_dns: String,
    #[serde(default, rename = "RemoteDNSType")]
    pub remote_type: String,
    #[serde(default, rename = "DomesticDNSType")]
    pub domestic_type: String,
    #[serde(default, rename = "RemoteDNSDomain")]
    pub remote_domain: String,
    #[serde(default, rename = "DomesticDNSDomain")]
    pub domestic_domain: String,
    #[serde(default, rename = "RemoteDNSIP")]
    pub remote_ip: String,
    #[serde(default, rename = "DomesticDNSIP")]
    pub domestic_ip: String,
    #[serde(default, rename = "Geoipurl")]
    pub geoip: String,
    #[serde(default, rename = "Geositeurl")]
    pub geosite: String,
    #[serde(default, deserialize_with = "timestamp")]
    pub last_updated: String,
    #[serde(default)]
    pub dns_hosts: BTreeMap<String, String>,
    pub route_order: String,
    #[serde(default)]
    pub direct_sites: Vec<String>,
    #[serde(default)]
    pub direct_ip: Vec<String>,
    #[serde(default)]
    pub proxy_sites: Vec<String>,
    #[serde(default)]
    pub proxy_ip: Vec<String>,
    #[serde(default)]
    pub block_sites: Vec<String>,
    #[serde(default)]
    pub block_ip: Vec<String>,
    #[serde(default = "strategy")]
    pub domain_strategy: String,
    #[serde(default, rename = "FakeDNS", deserialize_with = "flag")]
    pub fake_dns: bool,
}

fn strategy() -> String {
    "IPIfNonMatch".into()
}
fn timestamp<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) if s.is_empty() || s.parse::<u64>().is_ok() => Ok(s),
        serde_json::Value::Number(n) if n.is_u64() => Ok(n.to_string()),
        serde_json::Value::Null => Ok(String::new()),
        _ => Err(serde::de::Error::custom("LastUpdated")),
    }
}
fn flag<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<bool, D::Error> {
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Bool(b) => Ok(b),
        serde_json::Value::String(s) if s == "true" || s == "false" => Ok(s == "true"),
        _ => Err(serde::de::Error::custom("true / false")),
    }
}

pub fn looks_like(input: &str) -> bool {
    let s = input.trim().trim_start_matches('\u{feff}');
    let lower = s.get(..s.len().min(1024)).unwrap_or(s).to_ascii_lowercase();
    lower.starts_with("happ://routing/")
        || lower.starts_with("incy://routing/")
        || (s.starts_with('{')
            && !s.contains("\"outbounds\"")
            && (s.contains("\"RouteOrder\"") || s.contains("\"GlobalProxy\"")))
        || repository(s).is_some()
        || (lower.starts_with("https://")
            && lower.split(['?', '#']).next().is_some_and(|path| {
                path.ends_with(".deeplink")
                    || path.ends_with(".json") && (path.contains("/happ/") || path.contains("/incy/"))
            }))
}

pub fn decode(input: &str, hint: Format) -> Result<(Format, Model)> {
    if input.len() > MAX_DOCUMENT {
        return Err("Файл маршрутизации больше 256 КБ.".into());
    }
    let s = input.trim().trim_start_matches('\u{feff}').trim();
    let (format, bytes) = if s.starts_with('{') {
        (hint, s.as_bytes().to_vec())
    } else {
        let (prefix, data) = s.split_at_checked(21).ok_or("Вставьте JSON или ссылку маршрутизации.")?;
        let source = if prefix.eq_ignore_ascii_case("happ://routing/onadd/") {
            Format::Happ
        } else if prefix.eq_ignore_ascii_case("incy://routing/onadd/") {
            Format::Incy
        } else {
            return Err("Ожидается профиль Happ или INCY.".into());
        };
        if hint != Format::Compatible && hint != source {
            return Err("Формат файла и ссылки различается.".into());
        }
        let data = percent_encoding::percent_decode_str(data).decode_utf8().map_err(|_| "Повреждённая ссылка.")?;
        let bytes = [b64::STANDARD, b64::STANDARD_NO_PAD, b64::URL_SAFE, b64::URL_SAFE_NO_PAD]
            .iter()
            .find_map(|e| e.decode(data.as_bytes()).ok())
            .ok_or("Повреждённые данные Base64.")?;
        (source, bytes)
    };
    Ok((format, import::profile(&bytes)?))
}

pub fn safe_text(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && !s.contains(['@', '?', '#', '\\', '/', '%', '='])
        && !s.contains("://")
        && !s.chars().any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

impl Model {
    pub fn validate(&self) -> Result<()> {
        if !safe_text(self.name.trim()) {
            return Err("Задайте название без ссылок и служебных символов.".into());
        }
        let mut order = self.route_order.split('-').collect::<Vec<_>>();
        order.sort_unstable();
        if order != ["block", "direct", "proxy"] {
            return Err("RouteOrder должен включать block, proxy и direct по одному разу.".into());
        }
        if !matches!(self.domain_strategy.as_str(), "IPIfNonMatch" | "AsIs" | "IPOnDemand") {
            return Err("Не поддерживается указанная DomainStrategy.".into());
        }
        if self.dns_hosts.len() > 512 || self.lists().iter().map(|(_, v)| v.len()).sum::<usize>() > 8192 {
            return Err("Слишком много правил в профиле.".into());
        }
        for u in [&self.geoip, &self.geosite].into_iter().filter(|s| !s.is_empty()) {
            public_url(u)?;
        }
        for (domain, ip) in &self.dns_hosts {
            if !valid_domain(domain) || !ip.parse::<IpAddr>().is_ok_and(public_ip) {
                return Err("DnsHosts содержит недопустимое имя или локальный адрес.".into());
            }
        }
        self.resolver(false)?;
        self.resolver(true)?;
        Ok(())
    }
    pub fn lists(&self) -> [(&'static str, &[String]); 6] {
        [
            ("Напрямую · домены", &self.direct_sites),
            ("Напрямую · IP", &self.direct_ip),
            ("Через VPN · домены", &self.proxy_sites),
            ("Через VPN · IP", &self.proxy_ip),
            ("Блокировать · домены", &self.block_sites),
            ("Блокировать · IP", &self.block_ip),
        ]
    }
    pub fn has_direct(&self) -> bool {
        !self.global_proxy || self.explicit_direct()
    }
    pub fn explicit_direct(&self) -> bool {
        !self.direct_sites.is_empty() || !self.direct_ip.is_empty()
    }
    pub fn empty_rules(&self) -> bool {
        self.lists().iter().all(|(_, v)| v.is_empty())
    }
    pub fn resolver(&self, local: bool) -> Result<Option<(String, IpAddr)>> {
        let (legacy, kind, domain, ip) = if local {
            (&self.domestic_dns, &self.domestic_type, &self.domestic_domain, &self.domestic_ip)
        } else {
            (&self.remote_dns, &self.remote_type, &self.remote_domain, &self.remote_ip)
        };
        if [legacy, kind, domain, ip].iter().all(|s| s.is_empty()) {
            return Ok(None);
        }
        if !kind.eq_ignore_ascii_case("doh") {
            return Err("Поддерживается DNS через HTTPS (DoH). Защита DNS сохранена.".into());
        }
        let target = public_url(domain)?;
        let addr = IpAddr::from_str(if ip.is_empty() { legacy } else { ip })
            .map_err(|_| "Для защищённого DNS нужен IP-адрес.")?;
        if !public_ip(addr)
            || (!legacy.is_empty() && legacy != ip && !ip.is_empty() && legacy != domain)
            || target
                .host_str()
                .and_then(|h| h.trim_matches(['[', ']']).parse::<IpAddr>().ok())
                .is_some_and(|h| h != addr)
            || target.query().is_some()
            || domain.contains([',', '#', '|', '&'])
        {
            return Err("Поля адреса и домена DNS не согласованы.".into());
        }
        Ok(Some((target.to_string(), addr)))
    }
    pub fn difference(&self, next: &Model) -> Vec<String> {
        let mut changes = Vec::new();
        for ((key, old), (_, new)) in self.lists().into_iter().zip(next.lists()) {
            if old != new {
                let before: std::collections::BTreeSet<_> = old.iter().collect();
                let after: std::collections::BTreeSet<_> = new.iter().collect();
                changes.push(format!(
                    "{key} · добавлено {}, удалено {}",
                    after.difference(&before).count(),
                    before.difference(&after).count()
                ));
            }
        }
        if self.route_order != next.route_order
            || self.global_proxy != next.global_proxy
            || self.domain_strategy != next.domain_strategy
        {
            changes.push("Изменены приоритеты или правило по умолчанию".into())
        }
        if self.resolver(true) != next.resolver(true)
            || self.resolver(false) != next.resolver(false)
            || self.dns_hosts != next.dns_hosts
            || self.fake_dns != next.fake_dns
        {
            changes.push("Изменены параметры DNS".into())
        }
        if self.geoip != next.geoip || self.geosite != next.geosite || self.use_chunk_files != next.use_chunk_files {
            changes.push("Изменены источники баз".into())
        }
        changes
    }
}

pub(crate) fn valid_domain(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 253
        && s.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

pub fn public_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (18..=19).contains(&b))
                || (a == 192 && ((b == 0 && c == 0) || b == 88 && c == 99)))
        }
        IpAddr::V6(v) => {
            let [a, b, ..] = v.segments();
            (0x2000..0x4000).contains(&a) && a != 0x2002 && !(a == 0x2001 && (b < 0x200 || b == 0xdb8)) && a != 0x3fff
        }
    }
}
pub fn public_url(s: &str) -> Result<Url> {
    let err = "Нужен общедоступный HTTPS-адрес без логина, пароля и нестандартного порта.";
    if s.len() > 4096 || s.contains(['\\', '\n', '\r', '\t']) {
        return Err(err.into());
    }
    let url = Url::parse(s).map_err(|_| err)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.fragment().is_some()
    {
        return Err(err.into());
    }
    match url.host().ok_or(err)? {
        url::Host::Ipv4(v) if public_ip(v.into()) => (),
        url::Host::Ipv6(v) if public_ip(v.into()) => (),
        url::Host::Domain(host)
            if valid_domain(host)
                && host.contains('.')
                && ![".local", ".home.arpa", ".lan", ".localhost", ".internal", ".arpa", ".onion"]
                    .iter()
                    .any(|s| host.ends_with(s)) => {}
        _ => return Err(err.into()),
    }
    Ok(url)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Databases {
    /// Base64 keeps IPC bounded for binary inputs. Always encrypted at rest.
    pub sites: String,
    pub ips: String,
}
impl Databases {
    pub fn new(sites: &[u8], ips: &[u8]) -> Result<Self> {
        if sites.len() > MAX_DATABASE || ips.len() > MAX_DATABASE {
            return Err("База больше 4 МБ.".into());
        }
        Ok(Self { sites: b64::STANDARD.encode(sites), ips: b64::STANDARD.encode(ips) })
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    pub model: Model,
    pub data: Databases,
    pub format: Format,
    pub variant: String,
}
impl Bundle {
    pub fn fingerprint(&self) -> String {
        let bytes = serde_json::to_vec(self).expect("serializable routing model");
        format!("{:x}", Sha256::digest(bytes))
    }
    pub fn label(&self) -> String {
        format!("{} · {}", self.format.label(), self.model.name)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installation {
    pub id: u64,
    pub bundle: Bundle,
    pub source: Option<String>,
}
impl Installation {
    pub fn origin(&self) -> String {
        self.source
            .as_deref()
            .and_then(|s| public_url(s).ok())
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_else(|| "Локальный импорт".into())
    }
    pub fn stamp(&self) -> Stamp {
        Stamp { id: self.id, fingerprint: self.bundle.fingerprint(), label: self.bundle.label() }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub id: u64,
    pub fingerprint: String,
    pub label: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<Pending>,
    pub profiles: Vec<Installation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applications: Vec<Application>,
    pub enabled: Option<u64>,
    last: u64,
}
/// The previous active bundle is kept in the same encrypted profile until
/// the service acknowledges the new stamp. It is never a direct fallback.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Pending {
    expected: Stamp,
    previous: Option<Installation>,
}

impl Library {
    pub fn stage(&mut self, old: &Self, confirmed: bool) {
        if confirmed || self.enabled.is_none() {
            self.pending = None;
            return;
        }
        let Some(now) = self.enabled.and_then(|id| self.get(id)) else { return };
        // Changing only the application list must not invent a profile
        // rollback or discard the original pending profile.
        if old.enabled == Some(now.id) && old.get(now.id) == Some(now) && old.pending.is_none() {
            self.pending = None;
            return;
        }
        let Some(expected) = self.effective().map(|s| s.stamp()) else { return };
        let previous = match &old.pending {
            Some(saved) => saved.previous.clone(),
            None => old.enabled.and_then(|id| old.get(id)).cloned(),
        };
        self.pending = Some(Pending { expected, previous });
    }

    pub fn confirm(&mut self, actual: Option<&Stamp>) -> bool {
        if self.pending.as_ref().is_some_and(|s| Some(&s.expected) == actual) {
            self.pending = None;
            true
        } else {
            false
        }
    }

    pub fn rollback(&mut self) -> bool {
        let Some(saved) = self.pending.take() else { return false };
        // Explicit deletion of an older profile wins. Do not resurrect it.
        self.enabled = None;
        if let Some(old) = saved.previous
            && let Some(slot) = self.profiles.iter_mut().find(|p| p.id == old.id)
        {
            self.enabled = Some(old.id);
            if old.id == saved.expected.id {
                *slot = old;
            }
        }
        true
    }

    pub fn get(&self, id: u64) -> Option<&Installation> {
        self.profiles.iter().find(|p| p.id == id)
    }
    pub fn install(&mut self, mut item: Installation, replace: Option<u64>) -> Result<u64> {
        let duplicate = self
            .profiles
            .iter()
            .find(|v| {
                v.bundle.format == item.bundle.format
                    && ((item.source.is_some() && v.source == item.source)
                        || (item.source.is_none() && v.source.is_none() && v.bundle == item.bundle))
            })
            .map(|p| p.id);
        if let Some(id) = replace.or(duplicate) {
            let existing = self.profiles.iter_mut().find(|v| v.id == id).ok_or("Профиль удалён.")?;
            item.id = id;
            *existing = item;
            return Ok(id);
        }
        if self.profiles.len() >= 32 {
            return Err("Сохранено уже 32 профиля. Удалите ненужные.".into());
        }
        self.last = self.last.checked_add(1).ok_or("Нет свободного номера.")?;
        item.id = self.last;
        self.profiles.push(item);
        Ok(self.last)
    }
    pub fn remove(&mut self, id: u64, confirmed: bool) -> Result<()> {
        if self.enabled == Some(id) {
            if !confirmed {
                return Err("Подтвердите возврат к штатным правилам.".into());
            }
            self.enabled = None;
            self.pending = None;
        }
        if let Some(pending) = self.pending.as_mut()
            && pending.previous.as_ref().is_some_and(|p| p.id == id)
        {
            pending.previous = None;
        }
        self.profiles.retain(|p| p.id != id);
        Ok(())
    }
}
