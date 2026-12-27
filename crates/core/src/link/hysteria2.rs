use serde_json::{Map, json};

use super::uri::Uri;
use super::{LinkError, ech, fingerprint, list};
use crate::server::{Server, ServerError};

const DEFAULT_PORT: &str = "443";

pub fn parse(uri: &Uri) -> Result<Server, LinkError> {
    let mut options = Map::new();
    let mut set = |field: &str, value| options.insert(field.to_owned(), value);

    set("type", json!("hysteria2"));
    set("server", json!(uri.host));
    set("password", json!(uri.secret()?));

    let ports = uri.port.as_deref().unwrap_or(DEFAULT_PORT);
    let hopping = Some(ports).filter(|ports| ports.contains(['-', ','])).or(uri.get("mport"));
    let first = ports.split(['-', ',']).next().unwrap_or_default();
    set("port", json!(first));
    if let Some(ports) = hopping {
        check_ports(ports)?;
        set("ports", json!(ports));
    }

    if let Some(kind) = uri.get("obfs").filter(|kind| *kind != "none") {
        if !matches!(kind, "salamander" | "gecko") {
            return Err(LinkError::UnsupportedObfuscation);
        }
        set("obfs", json!(kind));
        set("obfs-password", json!(uri.get("obfs-password").ok_or(LinkError::NoCredentials)?));
    }
    if let Some(sni) = uri.get("sni") {
        set("sni", json!(sni));
    }
    if let Some(alpn) = uri.get("alpn") {
        set("alpn", json!(list(alpn)));
    }
    if uri.flag(&["insecure"]) {
        set("skip-cert-verify", json!(true));
    }
    if let Some(pin) = uri.get("pinSHA256") {
        set("fingerprint", json!(fingerprint(pin)?));
    }
    if let Some(keys) = uri.get("ech") {
        set("ech-opts", ech(keys)?);
    }
    Ok(Server::new(&uri.name, options)?)
}

fn check_ports(ports: &str) -> Result<(), LinkError> {
    let valid = ports.split(',').all(|range| {
        let (from, to) = range.split_once('-').unwrap_or((range, range));
        matches!((from.parse::<u16>(), to.parse::<u16>()), (Ok(from), Ok(to)) if 0 < from && from <= to)
    });
    if valid { Ok(()) } else { Err(ServerError::BadPort.into()) }
}
