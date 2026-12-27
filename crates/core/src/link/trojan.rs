use serde_json::{Map, json};

use super::uri::Uri;
use super::{LinkError, transport};
use crate::server::Server;

pub fn parse(uri: &Uri) -> Result<Server, LinkError> {
    let mut options = Map::new();
    options.insert("type".into(), json!("trojan"));
    options.insert("server".into(), json!(uri.host));
    options.insert("port".into(), json!(uri.port));
    options.insert("password".into(), json!(uri.secret()?));
    options.insert("udp".into(), json!(true));
    transport::security(uri, "sni", &mut options)?;
    match uri.get("type").map(str::to_ascii_lowercase).as_deref() {
        None | Some("tcp" | "raw" | "ws" | "httpupgrade" | "grpc") => {}
        Some(_) => return Err(LinkError::UnsupportedTransport),
    }
    transport::network(uri, &mut options)?;
    Ok(Server::new(&uri.name, options)?)
}
