use serde_json::{Map, json};

use super::uri::Uri;
use super::{LinkError, decode_base64_text, transport};
use crate::server::Server;

pub fn parse(uri: &Uri) -> Result<Server, LinkError> {
    // Некоторые панели кодируют «uuid@адрес:порт» целиком в base64.
    if uri.credentials.is_none()
        && let Some(address) = decode_base64_text(&uri.host).filter(|text| text.contains('@'))
    {
        let decoded = Uri::parse(&address)?;
        return build(uri, &decoded);
    }
    build(uri, uri)
}

fn build(uri: &Uri, address: &Uri) -> Result<Server, LinkError> {
    let mut options = Map::new();
    options.insert("type".into(), json!("vless"));
    options.insert("server".into(), json!(address.host));
    options.insert("port".into(), json!(address.port));
    options.insert("uuid".into(), json!(address.secret()?));
    options.insert("udp".into(), json!(true));
    transport::udp_encoding(uri, &mut options);
    if let Some(flow) = uri.get("flow") {
        options.insert("flow".into(), json!(flow.to_ascii_lowercase()));
    }
    if let Some(encryption) = uri.get("encryption") {
        options.insert("encryption".into(), json!(encryption));
    }
    if let Some("tls" | "xtls" | "reality") = uri.get("security").map(str::to_ascii_lowercase).as_deref() {
        options.insert("tls".into(), json!(true));
        transport::security(uri, "servername", &mut options)?;
    }
    transport::network(uri, &mut options)?;
    Ok(Server::new(&uri.name, options)?)
}
