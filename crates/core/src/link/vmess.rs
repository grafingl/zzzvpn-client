use serde_json::{Map, Value, json};

use super::uri::Uri;
use super::{LinkError, decode_base64_text, list, transport};
use crate::server::Server;

pub fn parse(body: &str) -> Result<Server, LinkError> {
    let encoded = body.split(['#', '?']).next().unwrap_or_default();
    match decode_base64_text(encoded).and_then(|text| serde_json::from_str(&text).ok()) {
        Some(Value::Object(fields)) => parse_v2rayn(&fields),
        _ => parse_uri(&Uri::parse(body)?, 0),
    }
}

/// Ссылка с JSON внутри: формат v2rayN, самый распространённый.
fn parse_v2rayn(fields: &Map<String, Value>) -> Result<Server, LinkError> {
    // Числа в этом формате встречаются и строками, поэтому всё приводится к тексту.
    let get = |field: &str| match fields.get(field) {
        Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
        Some(Value::Number(number)) => Some(number.to_string()),
        _ => None,
    };
    let mut options = Map::new();
    let mut set = |field: &str, value| options.insert(field.to_owned(), value);

    set("type", json!("vmess"));
    set("server", json!(get("add")));
    set("port", json!(get("port")));
    set("uuid", json!(get("id").ok_or(LinkError::NoCredentials)?));
    set("alterId", json!(get("aid").and_then(|id| id.parse::<u32>().ok()).unwrap_or(0)));
    set("cipher", json!(get("scy").unwrap_or_else(|| "auto".into())));
    set("udp", json!(true));
    set("xudp", json!(true));

    if get("tls").is_some_and(|tls| tls.eq_ignore_ascii_case("tls")) {
        set("tls", json!(true));
        if let Some(sni) = get("sni").or_else(|| get("host")) {
            set("servername", json!(list(&sni).first()));
        }
        if let Some(alpn) = get("alpn") {
            set("alpn", json!(list(&alpn)));
        }
        if let Some(browser) = get("fp") {
            set("client-fingerprint", json!(browser));
        }
        if get("allowInsecure").or_else(|| get("insecure")).is_some_and(|flag| flag == "1" || flag == "true") {
            set("skip-cert-verify", json!(true));
        }
    }

    let kind = get("net").unwrap_or_else(|| "tcp".into()).to_ascii_lowercase();
    transport::Transport {
        kind: &kind,
        http_header: get("type").as_deref() == Some("http"),
        path: get("path").as_deref(),
        host: get("host").as_deref(),
        service: get("path").as_deref(),
        ..Default::default()
    }
    .apply(&mut options)?;
    Ok(Server::new(&get("ps").unwrap_or_default(), options)?)
}

/// Ссылка в стиле `vless://`: формат Xray.
pub(super) fn parse_uri(uri: &Uri, alter_id: u32) -> Result<Server, LinkError> {
    let mut options = Map::new();
    options.insert("type".into(), json!("vmess"));
    options.insert("server".into(), json!(uri.host));
    options.insert("port".into(), json!(uri.port));
    options.insert("uuid".into(), json!(uri.secret()?));
    options.insert("alterId".into(), json!(alter_id));
    options.insert("cipher".into(), json!(uri.get("encryption").unwrap_or("auto")));
    options.insert("udp".into(), json!(true));
    transport::udp_encoding(uri, &mut options);
    if let Some("tls" | "reality") = uri.get("security").map(str::to_ascii_lowercase).as_deref() {
        options.insert("tls".into(), json!(true));
        transport::security(uri, "servername", &mut options)?;
    }
    transport::network(uri, &mut options)?;
    Ok(Server::new(&uri.name, options)?)
}
