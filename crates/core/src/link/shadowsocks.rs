use serde_json::{Map, Value, json};

use super::uri::{Uri, decode};
use super::{LinkError, decode_base64_text};
use crate::server::Server;

pub fn parse(body: &str) -> Result<Server, LinkError> {
    let uri = match body.contains('@') {
        true => Uri::parse(body)?,
        false => Uri::parse(&unwrap_legacy(body)?)?,
    };
    let (cipher, password) = credentials(uri.credentials.as_deref().ok_or(LinkError::NoCredentials)?)?;

    let mut options = Map::new();
    options.insert("type".into(), json!("ss"));
    options.insert("server".into(), json!(uri.host));
    options.insert("port".into(), json!(uri.port));
    options.insert("cipher".into(), json!(cipher));
    options.insert("password".into(), json!(password));
    options.insert("udp".into(), json!(true));
    if uri.flag(&["uot", "udp-over-tcp"]) {
        options.insert("udp-over-tcp".into(), json!(true));
    }
    if let Some(definition) = uri.get("plugin") {
        plugin(definition, &mut options)?;
    }
    Ok(Server::new(&uri.name, options)?)
}

/// Старый формат: `ss://base64(метод:пароль@адрес:порт)#имя`.
fn unwrap_legacy(body: &str) -> Result<String, LinkError> {
    let end = body.find(['#', '?', '/']).unwrap_or(body.len());
    let (encoded, tail) = body.split_at(end);
    let address = decode_base64_text(encoded).ok_or(LinkError::Malformed)?;
    // Символы пароля, которые иначе приняли бы за разметку ссылки.
    let (secret, address) = address.rsplit_once('@').ok_or(LinkError::Malformed)?;
    let secret = percent_encoding::utf8_percent_encode(secret, percent_encoding::NON_ALPHANUMERIC);
    Ok(format!("{secret}@{address}{tail}"))
}

/// Метод и пароль записывают в base64 либо, для шифров 2022 года, открытым текстом.
fn credentials(text: &str) -> Result<(String, String), LinkError> {
    let plain = decode(text);
    let pair = match plain.contains(':') {
        true => plain,
        false => decode_base64_text(&plain).ok_or(LinkError::Malformed)?,
    };
    let (cipher, password) = pair.split_once(':').ok_or(LinkError::Malformed)?;
    Ok((cipher.to_ascii_lowercase(), password.to_owned()))
}

/// Параметр `plugin` в формате SIP003: `имя;ключ=значение;флаг`.
fn plugin(definition: &str, options: &mut Map<String, Value>) -> Result<(), LinkError> {
    let mut parts = definition.split(';');
    let name = parts.next().unwrap_or_default();
    let settings: Vec<(&str, &str)> = parts.map(|part| part.split_once('=').unwrap_or((part, ""))).collect();
    let get = |key: &str| settings.iter().find(|(name, _)| *name == key).map(|(_, value)| *value);

    let (kind, settings) = match name {
        "obfs-local" | "simple-obfs" | "obfs" => {
            ("obfs", json!({"mode": get("obfs").unwrap_or("http"), "host": get("obfs-host").unwrap_or("bing.com")}))
        }
        "v2ray-plugin" | "xray-plugin" => {
            let mut settings = json!({"mode": "websocket", "tls": get("tls").is_some()});
            for key in ["host", "path"] {
                if let Some(value) = get(key) {
                    settings[key] = json!(value);
                }
            }
            if get("mux") == Some("0") {
                settings["mux"] = json!(false);
            }
            ("v2ray-plugin", settings)
        }
        "shadow-tls" => (
            "shadow-tls",
            json!({
                "host": get("host"),
                "password": get("password"),
                "version": get("version").and_then(|version| version.parse::<u8>().ok()).unwrap_or(3),
            }),
        ),
        _ => return Err(LinkError::UnsupportedObfuscation),
    };
    options.insert("plugin".into(), json!(kind));
    options.insert("plugin-opts".into(), settings);
    Ok(())
}
