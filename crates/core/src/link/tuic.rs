use serde_json::{Map, json};

use super::uri::{Uri, decode};
use super::{LinkError, fingerprint, list};
use crate::server::Server;

pub fn parse(uri: &Uri) -> Result<Server, LinkError> {
    let mut options = Map::new();
    let mut set = |field: &str, value| options.insert(field.to_owned(), value);

    set("type", json!("tuic"));
    set("server", json!(uri.host));
    set("port", json!(uri.port));
    set("udp", json!(true));

    // TUIC v5 — пара «uuid:пароль», TUIC v4 — один токен.
    let credentials = uri.credentials.as_deref().ok_or(LinkError::NoCredentials)?;
    match credentials.split_once(':') {
        Some((uuid, password)) => {
            set("uuid", json!(decode(uuid)));
            set("password", json!(decode(password)));
        }
        None => {
            set("token", json!(decode(credentials)));
        }
    }
    if let Some(algorithm) = uri.get("congestion_control") {
        set("congestion-controller", json!(algorithm));
    }
    if let Some(mode) = uri.get("udp_relay_mode") {
        set("udp-relay-mode", json!(mode));
    }
    if let Some(sni) = uri.get("sni") {
        set("sni", json!(sni));
    }
    if let Some(alpn) = uri.get("alpn") {
        set("alpn", json!(list(alpn)));
    }
    if uri.flag(&["disable_sni"]) {
        set("disable-sni", json!(true));
    }
    if uri.flag(&["allow_insecure", "allowInsecure", "insecure"]) {
        set("skip-cert-verify", json!(true));
    }
    if let Some(pin) = uri.get("pinSHA256").or(uri.get("pcs")) {
        set("fingerprint", json!(fingerprint(pin)?));
    }
    Ok(Server::new(&uri.name, options)?)
}
