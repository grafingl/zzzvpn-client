//! Разбор ссылок на серверы в описание прокси mihomo.

mod hysteria2;
mod shadowsocks;
mod socks;
mod transport;
mod trojan;
mod tuic;
mod uri;
mod vless;
mod vmess;
pub(crate) mod xray;

use base64::Engine;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};

use crate::server::{Server, ServerError};
use uri::Uri;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    #[error("это не ссылка на сервер")]
    NotALink,
    #[error("ссылка повреждена")]
    Malformed,
    #[error("в ссылке нет пароля или идентификатора")]
    NoCredentials,
    #[error("в ссылке неверный отпечаток сертификата")]
    BadFingerprint,
    #[error("в ссылке неверные настройки ECH")]
    BadEch,
    #[error("такая маскировка трафика не поддерживается")]
    UnsupportedObfuscation,
    #[error("такой способ передачи не поддерживается")]
    UnsupportedTransport,
    #[error(transparent)]
    Server(#[from] ServerError),
}

const SCHEMES: [&str; 9] = ["hysteria2", "hy2", "vless", "vmess", "trojan", "ss", "tuic", "socks", "socks5"];

/// Находит ссылку в строке. Перед ней может стоять текст: «Германия: hy2://…».
pub fn find(line: &str) -> Option<&str> {
    line.match_indices("://").find_map(|(end, _)| {
        let start = line[..end]
            .rfind(|c: char| !c.is_ascii_alphanumeric())
            .map_or(0, |before| before + line[before..].chars().next().map_or(1, char::len_utf8));
        let scheme = line[start..end].to_ascii_lowercase();
        SCHEMES.contains(&scheme.as_str()).then(|| line[start..].trim())
    })
}

pub fn parse(link: &str) -> Result<Server, LinkError> {
    let (scheme, body) = link.trim().split_once("://").ok_or(LinkError::NotALink)?;
    match scheme.to_ascii_lowercase().as_str() {
        "hysteria2" | "hy2" => hysteria2::parse(&Uri::parse(body)?),
        "vless" => vless::parse(&Uri::parse(body)?),
        "vmess" => vmess::parse(body),
        "trojan" => trojan::parse(&Uri::parse(body)?),
        "ss" => shadowsocks::parse(body),
        "socks" | "socks5" => socks::parse(body),
        "tuic" => tuic::parse(&Uri::parse(body)?),
        _ => Err(LinkError::NotALink),
    }
}

/// Декодирует base64 в любом виде: обычном, для URL, с дополнением и без.
pub(crate) fn decode_base64(text: &str) -> Option<Vec<u8>> {
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );
    let standard: String = text
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            other => other,
        })
        .collect();
    LENIENT.decode(standard).ok()
}

fn decode_base64_text(text: &str) -> Option<String> {
    String::from_utf8(decode_base64(text)?).ok()
}

/// Приводит SHA-256 сертификата к виду, который понимает mihomo.
///
/// Неверный отпечаток — это ошибка, а не «без проверки»: иначе опечатка
/// в ссылке незаметно отключила бы защиту от подмены сервера.
fn fingerprint(value: &str) -> Result<String, LinkError> {
    let hex: String = value.chars().filter(|c| !matches!(c, ':' | '-' | ' ')).collect();
    if hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok(hex.to_ascii_lowercase());
    }
    match decode_base64(value) {
        Some(hash) if hash.len() == 32 => Ok(hash.iter().map(|byte| format!("{byte:02x}")).collect()),
        _ => Err(LinkError::BadFingerprint),
    }
}

/// Настройки ECH: список ключей в base64 либо имя, по которому ядро запросит их в DNS.
fn ech(value: &str) -> Result<serde_json::Value, LinkError> {
    use base64::engine::general_purpose::STANDARD;
    // «+» в неэкранированном base64 превращается в пробел при разборе параметров.
    let value = value.trim().replace(' ', "+");
    if let Some((name, resolver)) = value.split_once('+')
        && resolver.contains("://")
    {
        return Ok(serde_json::json!({"enable": true, "query-server-name": name}));
    }
    match decode_base64(&value) {
        Some(keys) if !keys.is_empty() => Ok(serde_json::json!({"enable": true, "config": STANDARD.encode(keys)})),
        _ => Err(LinkError::BadEch),
    }
}

fn list(value: &str) -> Vec<&str> {
    value.split(',').map(str::trim).filter(|item| !item.is_empty()).collect()
}

#[cfg(test)]
mod tests;
