//! Import client-side WireGuard/AmneziaWG profiles as mihomo UDP outbounds.
//! No commands, OS routing directives or arbitrary YAML are forwarded to the engine.
use crate::{
    server::{Server, valid_host},
    subscription::safe_title,
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use serde_json::{Map, Value, json};
use std::net::{IpAddr, SocketAddr};

#[cfg(test)]
mod tests;

pub const MAX_DOCUMENT: usize = 256 * 1024;
const MAX_PEERS: usize = 64;
type Fields = Map<String, Value>;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("Строка {0}. {1}")]
    Line(usize, &'static str),
}

fn clean(line: &str) -> &str {
    line.trim().trim_start_matches('\u{feff}').split(['#', ';']).next().unwrap_or("").trim()
}

/// Check before looking for HTTPS links: a config may contain URLs in comments
/// and in wg-quick hooks, neither of which are subscription requests.
pub fn looks_like(input: &str) -> bool {
    input.lines().map(clean).any(|line| {
        line.eq_ignore_ascii_case("[Interface]")
            || line.eq_ignore_ascii_case("[Peer]")
            || line.split_once('=').is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case("PrivateKey"))
    })
}

fn key(raw: &str, message: &'static str) -> Result<String> {
    let bytes = match raw.len() {
        44 => STANDARD.decode(raw),
        43 => STANDARD_NO_PAD.decode(raw),
        _ => return Err(message),
    }
    .map_err(|_| message)?;
    if bytes.len() != 32 {
        return Err(message);
    }
    Ok(STANDARD.encode(bytes))
}

fn endpoint(raw: &str) -> Result<(String, u16)> {
    const BAD: &str = "Проверьте Endpoint. Нужен адрес с портом, для IPv6 используйте [адрес]:порт.";
    if let Ok(addr) = raw.parse::<SocketAddr>() {
        if addr.port() == 0 || addr.ip().is_unspecified() || addr.ip().is_multicast() {
            return Err(BAD);
        }
        return Ok((addr.ip().to_string(), addr.port()));
    }
    let (host, port) = raw.rsplit_once(':').ok_or(BAD)?;
    let host = host.trim_end_matches('.');
    if !valid_host(host) || host.contains(':') || host.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
        return Err(BAD);
    }
    let host = url::Host::parse(host).map_err(|_| BAD)?;
    let port = port.parse::<u16>().ok().filter(|p| *p != 0).ok_or(BAD)?;
    Ok((host.to_string(), port))
}

fn prefix(raw: &str, error: &'static str) -> Result<(IpAddr, u8)> {
    let (ip, len) = raw.split_once('/').map_or((raw, None), |(ip, bits)| (ip, Some(bits)));
    let ip = ip.parse::<IpAddr>().map_err(|_| error)?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    let bits = len.map_or(Ok(max), str::parse::<u8>).map_err(|_| error)?;
    if bits > max {
        return Err(error);
    }
    Ok((ip, bits))
}

fn bounds<T: std::str::FromStr + Ord>(value: &str) -> Option<(T, T)> {
    let (a, b) = value.split_once('-').unwrap_or((value, value));
    let lo = a.trim().parse::<T>().ok()?;
    let hi = b.trim().parse::<T>().ok()?;
    (lo <= hi).then_some((lo, hi))
}

fn interval(value: &str) -> Result<Value> {
    let (lo, hi) = bounds::<u32>(value).ok_or("Проверьте диапазон AmneziaWG.")?;
    Ok(Value::String(if lo == hi { lo.to_string() } else { format!("{lo}-{hi}") }))
}

fn keepalive(value: &str) -> Result<(u16, u16)> {
    if value.eq_ignore_ascii_case("off") {
        return Ok((0, 0));
    }
    // Zero disables keepalives. A live interval must never randomly switch them off.
    bounds::<u16>(value)
        .filter(|&(lo, hi)| lo != 0 || hi == 0)
        .ok_or("Для PersistentKeepalive укажите 0, off, 1–65535 секунд или диапазон вроде 25-35.")
}

/// The pinned mihomo adapter takes a single integer. Resolve only the copy
/// for this connection so stored settings and duplicate detection stay stable.
pub(crate) fn resolve_keepalive(options: &mut Fields) {
    if options.get("type").and_then(Value::as_str) != Some("wireguard") {
        return;
    }
    let Some(value) = options.get_mut("persistent-keepalive") else { return };
    let Some((lo, hi)) = value.as_str().and_then(|s| keepalive(s).ok()) else { return };
    let width = u64::from(hi - lo) + 1;
    let offset = if lo == hi { 0 } else { getrandom::u64().unwrap_or_default() % width };
    *value = Value::from(u64::from(lo) + offset);
}

fn reserved(raw: &str) -> Result<Value> {
    const BAD: &str = "В Reserved укажите три байта.";
    let bytes = if raw.contains(',') {
        raw.trim_matches(['[', ']'])
            .split(',')
            .map(|s| s.trim().parse::<u8>().map_err(|_| BAD))
            .collect::<Result<Vec<_>>>()?
    } else {
        STANDARD.decode(raw).map_err(|_| BAD)?
    };
    if bytes.len() != 3 {
        return Err(BAD);
    }
    Ok(json!(bytes))
}

fn set(map: &mut Fields, name: &str, val: impl Into<Value>) -> Result<()> {
    if map.insert(name.into(), val.into()).is_some() {
        return Err("Параметр указан дважды.");
    }
    Ok(())
}

#[derive(Default)]
struct Interface {
    title: Option<String>,
    options: Fields,
    dns: Vec<String>,
    awg: Fields,
    version: Option<u8>,
}

impl Interface {
    fn field(&mut self, field: &str, value: &str) -> Result<()> {
        match field {
            "name" => self.title = label(value),
            "privatekey" => set(&mut self.options, "private-key", key(value, "Проверьте PrivateKey в [Interface].")?)?,
            "address" => {
                const BAD: &str = "Проверьте Address в [Interface].";
                for part in value.split(',').map(str::trim) {
                    let (ip, bits) = prefix(part, BAD)?;
                    if ip.is_unspecified() || ip.is_multicast() {
                        return Err(BAD);
                    }
                    let name = if ip.is_ipv4() { "ip" } else { "ipv6" };
                    if self.options.contains_key(name) {
                        return Err("Поддерживается один адрес IPv4 и один IPv6 на интерфейс.");
                    }
                    set(&mut self.options, name, format!("{ip}/{bits}"))?;
                }
            }
            "dns" => {
                for part in value.split(',').map(str::trim) {
                    if let Ok(ip) = part.parse::<IpAddr>() {
                        if ip.is_unspecified() || ip.is_multicast() {
                            return Err("Проверьте адрес DNS.");
                        }
                        self.dns.push(if ip.is_ipv4() { ip.to_string() } else { format!("[{ip}]:53") });
                    } else if !valid_host(part.trim_end_matches('.'))
                        || part.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                    {
                        return Err("Проверьте список DNS.");
                    }
                    // DNS search suffixes are local OS preferences.
                }
            }
            "mtu" => {
                let mtu = value.parse::<u16>().ok().filter(|n| *n == 0 || *n >= 576).ok_or("Проверьте MTU.")?;
                set(&mut self.options, "mtu", mtu)?;
            }
            "reserved" => set(&mut self.options, "reserved", reserved(value)?)?,
            "listenport" | "fwmark" | "table" | "saveconfig" | "preup" | "postup" | "predown" | "postdown" => (),
            _ => self.amnezia(field, value)?,
        }
        Ok(())
    }

    fn amnezia(&mut self, field: &str, value: &str) -> Result<()> {
        const BAD: &str = "Проверьте параметры AmneziaWG.";
        let (name, value) = match field {
            "version" | "awgversion" => {
                let version = match value {
                    "1" | "1.0" | "1.5" => 1,
                    "2" | "2.0" => 2,
                    "3" | "3.0" | "3.1" => 3,
                    _ => return Err("Неизвестная версия AmneziaWG."),
                };
                if self.version.replace(version).is_some() {
                    return Err(BAD);
                }
                return Ok(());
            }
            "jc" | "jmin" | "jmax" | "s1" | "s2" | "s3" | "s4" => {
                (field, Value::from(value.parse::<u16>().map_err(|_| BAD)?))
            }
            "h1" | "h2" | "h3" | "h4" => (field, interval(value)?),
            "i1" | "i2" | "i3" | "i4" | "i5" | "j1" | "j2" | "j3" => (field, Value::from(value)),
            "itime" => (field, Value::from(value.parse::<u32>().map_err(|_| BAD)?)),
            "headerprotectionkey" => ("header-protection-key", Value::from(key(value, BAD)?)),
            "contentpaddingaddition" => ("content-padding-addition", interval(value)?),
            "rekeyaftertime" => ("rekey-after-time", interval(value)?),
            "rekeytimeout" => ("rekey-timeout", interval(value)?),
            "rejectaftertime" => ("reject-after-time", interval(value)?),
            "keepalivetimeout" => ("keepalive-timeout", interval(value)?),
            "maxhandshakeattempts" => ("max-handshake-attempts", interval(value)?),
            "randomtrailers" | "disablecookies" => {
                let flag = match value.to_ascii_lowercase().as_str() {
                    "true" | "1" | "yes" | "on" => true,
                    "false" | "0" | "no" | "off" => false,
                    _ => return Err("Для переключателя AmneziaWG укажите on/off, true/false, yes/no или 1/0."),
                };
                (if field == "randomtrailers" { "random-trailers" } else { "disable-cookies" }, Value::from(flag))
            }
            _ => return Err("Неизвестный параметр в [Interface]."),
        };
        set(&mut self.awg, name, value)
    }

    fn finish(mut self) -> Result<Fields> {
        if !self.options.contains_key("private-key") {
            return Err("В [Interface] отсутствует PrivateKey.");
        }
        if !self.options.contains_key("ip") && !self.options.contains_key("ipv6") {
            return Err("В [Interface] отсутствует Address.");
        }
        if !self.dns.is_empty() {
            set(&mut self.options, "dns", json!(self.dns))?;
            set(&mut self.options, "remote-dns-resolve", true)?;
        }
        if !self.awg.is_empty() || self.version.is_some() {
            if let (Some(a), Some(b)) = (self.awg.get("jmin"), self.awg.get("jmax"))
                && a.as_u64() > b.as_u64()
            {
                return Err("Jmin не может быть больше Jmax.");
            }
            let v3 = self.awg.keys().any(|k| k.contains('-'));
            let version = self.version.unwrap_or(if v3 { 3 } else { 2 });
            if (v3 && version != 3)
                || (version == 3 && ["j1", "j2", "j3", "itime"].iter().any(|k| self.awg.contains_key(*k)))
            {
                return Err("Смешаны параметры разных версий AmneziaWG.");
            }
            if self.awg.contains_key("header-protection-key")
                && ["s1", "s2", "s3", "s4"]
                    .iter()
                    .any(|key| self.awg.get(*key).and_then(Value::as_u64).unwrap_or(0) < 12)
            {
                return Err("Для HeaderProtectionKey значения S1–S4 должны быть не меньше 12.");
            }
            set(&mut self.awg, "version", version)?;
            set(&mut self.options, "amnezia-wg-option", self.awg)?;
        }
        set(&mut self.options, "type", "wireguard")?;
        set(&mut self.options, "udp", true)?;
        Ok(self.options)
    }
}

#[derive(Default)]
struct Peer {
    title: Option<String>,
    fields: Fields,
    allowed: Vec<String>,
    keepalive: Option<(u16, u16)>,
}

impl Peer {
    fn field(&mut self, field: &str, value: &str) -> Result<()> {
        match field {
            "name" => self.title = label(value),
            "endpoint" => {
                let (host, port) = endpoint(value)?;
                set(&mut self.fields, "server", host)?;
                set(&mut self.fields, "port", port)?;
            }
            "publickey" => set(&mut self.fields, "public-key", key(value, "Проверьте PublicKey в [Peer].")?)?,
            "presharedkey" => set(&mut self.fields, "pre-shared-key", key(value, "Проверьте PresharedKey.")?)?,
            "persistentkeepalive" => {
                if self.keepalive.replace(keepalive(value)?).is_some() {
                    return Err("PersistentKeepalive указан дважды.");
                }
            }
            "allowedips" => {
                for cidr in value.split(',').map(str::trim) {
                    let (ip, bits) = prefix(cidr, "Проверьте список AllowedIPs.")?;
                    self.allowed.push(format!("{ip}/{bits}"));
                }
            }
            "reserved" => set(&mut self.fields, "reserved", reserved(value)?)?,
            _ => return Err("Неизвестный параметр в [Peer]."),
        }
        Ok(())
    }

    fn server(mut self, mut opts: Fields, name: &str) -> Result<Server> {
        if !self.fields.contains_key("public-key") {
            return Err("В [Peer] отсутствует PublicKey.");
        }
        if !self.fields.contains_key("server") {
            return Err("В [Peer] отсутствует Endpoint.");
        }
        if self.allowed.is_empty() {
            return Err("В [Peer] отсутствует AllowedIPs.");
        }
        if let Some((lo, hi)) = self.keepalive {
            let value = if lo == hi { Value::from(lo) } else { Value::String(format!("{lo}-{hi}")) };
            set(&mut opts, "persistent-keepalive", value)?;
        }
        if let Some(r) = opts.remove("reserved") {
            set(&mut self.fields, "reserved", r)?;
        }
        set(&mut opts, "server", self.fields["server"].clone())?;
        set(&mut opts, "port", self.fields["port"].clone())?;
        // The shorthand in mihomo infers /0 routes. Explicit peers preserve
        // the user's AllowedIPs, including when there is just one endpoint.
        set(&mut self.fields, "allowed-ips", json!(self.allowed))?;
        set(&mut opts, "peers", Value::Array(vec![Value::Object(self.fields)]))?;
        Server::new(self.title.as_deref().unwrap_or(name), opts).map_err(|_| "Проверьте конфигурацию сервера.")
    }
}

fn label(raw: &str) -> Option<String> {
    safe_title(raw).filter(|s| s.chars().count() <= 96)
}

/// Each ZZZvpn row, connection guard and probe addresses a single endpoint.
/// Parse all peers before returning any result, including on an invalid last section.
pub fn parse(input: &str, file_stem: Option<&str>) -> std::result::Result<Vec<Server>, Error> {
    if input.len() > MAX_DOCUMENT {
        return Err(Error::Invalid("Конфигурация больше 256 КБ."));
    }
    let mut interface = None;
    let mut peers = Vec::<Peer>::new();
    for (n, raw) in input.lines().enumerate() {
        let line = clean(raw);
        if line.is_empty() {
            continue;
        }
        let error = |message| Error::Line(n + 1, message);
        if line.eq_ignore_ascii_case("[Interface]") {
            if interface.is_some() {
                return Err(error("Ожидается один раздел [Interface]."));
            }
            interface = Some(Interface::default());
            continue;
        }
        let Some(iface) = &mut interface else {
            return Err(error("Конфигурация должна начинаться с [Interface]."));
        };
        if line.eq_ignore_ascii_case("[Peer]") {
            if peers.len() >= MAX_PEERS {
                return Err(error("В конфигурации больше 64 узлов."));
            }
            peers.push(Peer::default());
            continue;
        }
        let Some((field, value)) = line.split_once('=') else {
            return Err(error("Ожидается параметр в формате ключ = значение."));
        };
        let field = field.trim().to_ascii_lowercase().replace(['_', '-'], "");
        let value = value.trim();
        if value.is_empty()
            && peers.is_empty()
            && matches!(field.as_str(), "i1" | "i2" | "i3" | "i4" | "i5" | "j1" | "j2" | "j3" | "dns")
        {
            continue;
        }
        if value.is_empty() || value.chars().any(|c| c.is_control() && c != '\t') {
            return Err(error("Пустое или повреждённое значение параметра."));
        }
        if let Some(peer) = peers.last_mut() { peer.field(&field, value) } else { iface.field(&field, value) }
            .map_err(error)?;
    }
    let interface = interface.ok_or(Error::Invalid("Не найден раздел [Interface]."))?;
    if peers.is_empty() {
        return Err(Error::Invalid("Не найден раздел [Peer]."));
    }
    let title = interface.title.clone().or_else(|| file_stem.and_then(label));
    let opts = interface.finish().map_err(Error::Invalid)?;
    let protocol = if opts.contains_key("amnezia-wg-option") { "AmneziaWG" } else { "WireGuard" };
    let name = title.as_deref().filter(|s| !s.eq_ignore_ascii_case(protocol)).unwrap_or(protocol);
    let many = peers.len() > 1;
    peers
        .into_iter()
        .enumerate()
        .map(|(i, peer)| {
            let title = if many { format!("{name} · {}", i + 1) } else { name.to_owned() };
            peer.server(opts.clone(), &title).map_err(Error::Invalid)
        })
        .collect()
}
