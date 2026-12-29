//! SOCKS5 URLs used by Happ. Credentials may be plain or Base64, and
//! providers may also wrap the entire authority in Base64.
use super::{LinkError, decode_base64_text, uri::Uri};
use crate::server::{Server, valid_host};
use serde_json::json;

pub(super) fn parse(body: &str) -> Result<Server, LinkError> {
    let (authority, name) = body.split_once('#').unwrap_or((body, ""));
    let authority = authority.split('?').next().unwrap_or_default();
    let decoded;
    let raw = if authority.contains([':', '@']) {
        authority
    } else {
        decoded = decode_base64_text(authority).ok_or(LinkError::Malformed)?;
        &decoded
    };
    let (auth, address) = if let Some((auth, address)) = raw.rsplit_once('@') {
        let plain = super::uri::decode(auth);
        let pair = if plain.contains(':') { plain } else { decode_base64_text(&plain).ok_or(LinkError::Malformed)? };
        let (user, password) = pair.split_once(':').ok_or(LinkError::NoCredentials)?;
        (Some((user.to_owned(), password.to_owned())), address)
    } else {
        (None, raw)
    };
    let parsed = Uri::parse(address)?;
    let port = parsed.port.as_deref().and_then(|s| s.parse().ok()).ok_or(LinkError::Malformed)?;
    build(&super::uri::decode(name), &parsed.host, port, auth.as_ref().map(|(u, p)| (u.as_str(), p.as_str())))
}

pub(super) fn build(name: &str, host: &str, port: u16, auth: Option<(&str, &str)>) -> Result<Server, LinkError> {
    if !valid_host(host) {
        return Err(LinkError::Malformed);
    }
    let mut fields = json!({"type":"socks5","server":host,"port":port});
    if let Some((username, password)) = auth {
        if username.is_empty() || password.is_empty() {
            return Err(LinkError::NoCredentials);
        }
        fields["username"] = json!(username);
        fields["password"] = json!(password);
    }
    Ok(Server::new(name, fields.as_object().unwrap().clone())?)
}

#[cfg(test)]
mod tests {
    use crate::link;
    use base64::{Engine, engine::general_purpose::STANDARD};
    #[test]
    fn plain_partial_and_full_base64() {
        for raw in [
            "socks://user:pa%3Ass@a.invalid:1080#Север".to_owned(),
            format!("socks5://{}@a.invalid:1080#Север", STANDARD.encode("user:pa:ss")),
            format!("socks://{}#Север", STANDARD.encode("user:pa:ss@a.invalid:1080")),
        ] {
            let node = link::parse(&raw).unwrap();
            assert_eq!(node.options()["type"], "socks5");
            assert_eq!(node.options()["password"], "pa:ss");
            assert_eq!(node.options()["username"], "user");
            assert_eq!(node.name(), "Север");
            assert_eq!(node.endpoint(), ("a.invalid".into(), "1080".into()));
        }
        let v6 = link::parse("socks://[2001:db8::5]:1080").unwrap();
        assert_eq!(v6.endpoint().0, "2001:db8::5");
        assert!(v6.options().get("username").is_none());
        for malformed in ["socks://not-valid", "socks://bad@a.invalid:1080", "socks5://a.invalid:0"] {
            assert!(link::parse(malformed).is_err());
        }
    }
}
