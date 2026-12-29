//! Extract independent proxy endpoints from Happ/Xray subscription documents.
//! This is an allow-list conversion, not an Xray runtime. A subscription cannot
//! install DNS, routing, listeners, system settings or a provider-defined chain.

use super::{socks, trojan, uri::Uri, vless, vmess};
use crate::server::{Server, valid_host};
use serde_json::{Value, json};
use std::collections::HashSet;

fn string(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| string(value)?.parse().ok())
}

fn first<'a>(value: &'a Value, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|k| string(&value[*k]))
}

fn upstreams(item: &Value) -> impl Iterator<Item = &str> {
    [
        &item["proxySettings"]["tag"],
        &item["streamSettings"]["sockopt"]["dialerProxy"],
        &item["dialer-proxy"],
        &item["detour"],
    ]
    .into_iter()
    .filter_map(string)
}

pub(crate) fn extract(root: &Value, remaining: &mut usize) -> Option<Vec<Server>> {
    let mut servers = Vec::new();
    let items = root.as_array().map(Vec::as_slice).unwrap_or_else(|| std::slice::from_ref(root));
    let mut raw = false;
    for item in items {
        if let Some(link) = string(item) {
            if let Ok(server) = super::parse(link) {
                servers.push(server);
            }
        } else if let Some(nodes) = item["outbounds"].as_array() {
            collect(nodes, first(item, &["remarks", "ps", "name"]), &mut servers, remaining)?;
        } else if item["protocol"].is_string() {
            raw = true;
        }
    }
    if raw {
        collect(items, None, &mut servers, remaining)?;
    }
    Some(servers)
}

fn collect(nodes: &[Value], title: Option<&str>, out: &mut Vec<Server>, remaining: &mut usize) -> Option<()> {
    // When A depends on B, neither hop may silently become a standalone proxy.
    let chained: HashSet<_> = nodes.iter().flat_map(upstreams).collect();
    for node in nodes {
        let Some(protocol) = string(&node["protocol"]) else { continue };
        if upstreams(node).next().is_some() || string(&node["tag"]).is_some_and(|tag| chained.contains(tag)) {
            continue;
        }
        let protocol = protocol.to_ascii_lowercase();
        let endpoints = match protocol.as_str() {
            "vless" | "vmess" => "vnext",
            "trojan" | "shadowsocks" | "socks" | "socks5" => "servers",
            _ => continue,
        };
        let settings = &node["settings"];
        let stream = &node["streamSettings"];
        let stream_size = serde_json::to_vec(stream).ok()?.len();
        let name = first(node, &["remarks", "ps", "name"])
            .or(title)
            .or_else(|| string(&node["tag"]).filter(|tag| !matches!(*tag, "proxy" | "out" | "outbound")))
            .unwrap_or("Сервер");
        let peers = settings[endpoints].as_array().map(Vec::as_slice).unwrap_or_else(|| std::slice::from_ref(settings));
        for peer in peers {
            let Some(host) = string(&peer["address"]) else { continue };
            let host = host.trim_matches(['[', ']']);
            let Some(port) = number(&peer["port"]).and_then(|n| u16::try_from(n).ok()).filter(|n| *n > 0) else {
                continue;
            };
            if !valid_host(host) {
                continue;
            }
            let users = match peer.get("users") {
                None | Some(Value::Null) => std::slice::from_ref(peer),
                Some(Value::Array(users)) if users.is_empty() && matches!(protocol.as_str(), "socks" | "socks5") => {
                    std::slice::from_ref(peer)
                }
                Some(Value::Array(users)) => users.as_slice(),
                _ => continue,
            };
            let name = first(peer, &["remarks", "ps", "name"]).unwrap_or(name);
            let endpoint = Endpoint { protocol: &protocol, name, host, port, stream };
            // One shared stream and title can be expanded across thousands of
            // users in a very small file. Bound that work before cloning any data.
            let shared = name.len() + host.len() + stream_size;
            *remaining = remaining.checked_sub(shared.checked_mul(users.len())?)?;
            for user in users {
                if let Some(server) = endpoint.server(user) {
                    out.push(server);
                }
            }
        }
    }
    Some(())
}

struct Endpoint<'a> {
    protocol: &'a str,
    name: &'a str,
    host: &'a str,
    port: u16,
    stream: &'a Value,
}
impl Endpoint<'_> {
    fn server(&self, user: &Value) -> Option<Server> {
        let stream = self.stream;
        let security = string(&stream["security"]).unwrap_or("none").to_ascii_lowercase();
        let network = string(&stream["network"]).unwrap_or("tcp").to_ascii_lowercase();
        match self.protocol {
            "socks" | "socks5" | "shadowsocks" => {
                if security != "none" || !matches!(network.as_str(), "tcp" | "raw") {
                    return None;
                }
                if self.protocol == "shadowsocks" {
                    if string(&user["plugin"]).is_some() {
                        return None;
                    }
                    let options = json!({"type":"ss","server":self.host,"port":self.port,"cipher":string(&user["method"])?,
                        "password":string(&user["password"])?,"udp":true});
                    return Server::new(self.name, options.as_object()?.clone()).ok();
                }
                let auth = match (first(user, &["user", "username"]), first(user, &["pass", "password"])) {
                    (None, None) => None,
                    (Some(user), Some(pass)) => Some((user, pass)),
                    _ => return None,
                };
                return socks::build(self.name, self.host, self.port, auth).ok();
            }
            "trojan" if !matches!(security.as_str(), "tls" | "reality") => return None,
            _ => {}
        }
        let mut query = Parameters::default();
        query.security(stream, &security)?;
        query.network(stream, &network)?;
        query.set("packetEncoding", string(&user["packetEncoding"]));
        match self.protocol {
            "vless" => {
                query.set("flow", string(&user["flow"]));
                query.set("encryption", string(&user["encryption"]));
                vless::parse(&self.uri(string(&user["id"])?, query)).ok()
            }
            "vmess" => {
                query.set("encryption", string(&user["security"]));
                let aid = u32::try_from(number(&user["alterId"]).unwrap_or(0)).ok()?;
                vmess::parse_uri(&self.uri(string(&user["id"])?, query), aid).ok()
            }
            "trojan" => trojan::parse(&self.uri(string(&user["password"])?, query)).ok(),
            _ => None,
        }
    }
    fn uri(&self, secret: &str, query: Parameters) -> Uri {
        Uri::from_fields(self.host, self.port, secret, self.name, query.0)
    }
}

#[derive(Default)]
struct Parameters(Vec<(String, String)>);
impl Parameters {
    fn set(&mut self, key: &str, value: Option<&str>) {
        if let Some(s) = value {
            self.0.push((key.into(), s.into()));
        }
    }
    fn list(&mut self, key: &str, value: &Value) {
        if let Some(items) = value.as_array() {
            let text = items.iter().filter_map(string).collect::<Vec<_>>().join(",");
            self.set(key, Some(&text));
        } else {
            self.set(key, string(value));
        }
    }

    fn security(&mut self, stream: &Value, security: &str) -> Option<()> {
        self.set("security", Some(security));
        let settings = match security {
            "none" => return Some(()),
            "tls" => &stream["tlsSettings"],
            "reality" => &stream["realitySettings"],
            _ => return None,
        };
        self.set("sni", string(&settings["serverName"]));
        self.set("fp", string(&settings["fingerprint"]));
        self.list("alpn", &settings["alpn"]);
        if security == "reality" {
            self.set("pbk", Some(first(settings, &["publicKey", "password"])?));
            self.set("sid", string(&settings["shortId"]));
        } else {
            // The core only supports a leaf certificate pin here. Do not silently
            // discard an incompatible verification policy or disable verification.
            for field in [
                "pinnedPeerCertificateChainSha256",
                "pinnedPeerCertificatePublicKeySha256",
                "certificates",
                "verifyPeerCertByName",
                "verifyPeerCertInNames",
            ] {
                let value = &settings[field];
                if !value.is_null() && !value.as_array().is_some_and(Vec::is_empty) && value.as_str() != Some("") {
                    return None;
                }
            }
            let pin = match &settings["pinnedPeerCertificateSha256"] {
                Value::Null => None,
                Value::String(pin) => Some(pin.as_str()),
                Value::Array(values) if values.is_empty() => None,
                Value::Array(values) if values.len() == 1 => Some(string(&values[0])?),
                _ => return None,
            };
            self.set("pcs", pin);
            self.set("ech", string(&settings["echConfigList"]));
        }
        Some(())
    }

    fn network(&mut self, stream: &Value, network: &str) -> Option<()> {
        self.set("type", Some(network));
        let settings = match network {
            "tcp" | "raw" => {
                let header = if stream["rawSettings"].is_object() {
                    &stream["rawSettings"]["header"]
                } else {
                    &stream["tcpSettings"]["header"]
                };
                match string(&header["type"]) {
                    None | Some("none") => return Some(()),
                    Some("http") => {
                        self.set("headerType", Some("http"));
                        self.set("method", string(&header["request"]["method"]));
                        self.list("path", &header["request"]["path"]);
                        self.list("host", &header["request"]["headers"]["Host"]);
                        return Some(());
                    }
                    _ => return None,
                }
            }
            "ws" => &stream["wsSettings"],
            "httpupgrade" => &stream["httpupgradeSettings"],
            "h2" | "http" => &stream["httpSettings"],
            "grpc" => {
                self.set("serviceName", string(&stream["grpcSettings"]["serviceName"]));
                return Some(());
            }
            "xhttp" | "splithttp" => {
                let x = if stream["xhttpSettings"].is_object() {
                    &stream["xhttpSettings"]
                } else {
                    &stream["splithttpSettings"]
                };
                self.set("mode", string(&x["mode"]));
                let extra = if x["extra"].is_object() { &x["extra"] } else { x };
                if extra["downloadSettings"].is_object() || x["downloadSettings"].is_object() {
                    return None;
                }
                if extra.is_object() {
                    self.set("extra", Some(&extra.to_string()));
                }
                x
            }
            _ => return None,
        };
        self.set("path", string(&settings["path"]));
        if settings["host"].is_array() || string(&settings["host"]).is_some() {
            self.list("host", &settings["host"]);
        } else {
            self.set("host", first(&settings["headers"], &["Host", "host"]));
        }
        if let Some(size) = number(&settings["maxEarlyData"]) {
            self.set("ed", Some(&size.to_string()));
        }
        self.set("eh", string(&settings["earlyDataHeaderName"]));
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use crate::{http::Headers, import, routing, subscription};
    use base64::{
        Engine,
        engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    };
    use serde_json::{Value, json};
    const BODY: &str = include_str!("../../tests/fixtures/happ-servers.json");

    #[test]
    fn happ_arrays_and_both_base64_dialects_keep_metadata_and_transport() {
        let headers = Headers {
            title: Some("⚡️ Север".into()),
            interval: Some("5".into()),
            usage: Some("upload=23; download=44; total=1000".into()),
        };
        for data in [BODY.to_owned(), STANDARD.encode(BODY), URL_SAFE_NO_PAD.encode(BODY)] {
            let raw = format!("\u{feff}#profile-title: Fallback\r\n{data}");
            let result = subscription::parse_feed(&raw, &headers).unwrap();
            assert_eq!(result.info.title.as_deref(), Some("⚡️ Север"));
            assert_eq!(result.interval.as_secs(), 18000);
            assert_eq!(result.info.used(), Some(67));
            let nodes = result.servers;
            assert_eq!(nodes.len(), 6);
            assert_eq!(nodes[0].name(), "🇩🇪 Frankfurt");
            assert_eq!(nodes[1].name(), "🇸🇪 Стокгольм 🚀");
            let a = nodes[0].options();
            assert_eq!(a["server"], "de.invalid");
            assert_eq!(a["servername"], "www.invalid");
            assert_eq!(a["port"], 443);
            assert_eq!(a["client-fingerprint"], "chrome");
            assert_eq!(a["reality-opts"]["short-id"], "0123");
            assert_eq!(a["flow"], "xtls-rprx-vision");
            assert!(a.get("routing").is_none() && a.get("dns").is_none() && a.get("inbounds").is_none());
            let b = nodes[1].options();
            assert_eq!(b["ws-opts"]["headers"]["Host"], "edge.invalid");
            assert_eq!(b["ws-opts"]["max-early-data"], 2048);
            assert_eq!(b["password"], "test%21#@?/&");
            assert_eq!(b["sni"], "edge.invalid");
            assert_eq!(b["alpn"], json!(["http/1.1"]));
            assert_eq!(nodes[2].options()["grpc-opts"]["grpc-service-name"], "example");
            assert_eq!(nodes[2].options()["client-fingerprint"], "firefox");
            assert_eq!(nodes[3].options()["type"], "ss");
            assert_eq!(nodes[4].endpoint().0, "2001:db8::8");
            assert_eq!(nodes[4].options()["username"], "test");
            assert_eq!(nodes[5].options()["xhttp-opts"]["x-padding-bytes"], "50-500");
        }
    }

    #[test]
    fn shared_options_cannot_expand_unboundedly_or_partially_replace_a_feed() {
        let value = serde_json::from_str::<Value>(BODY).unwrap();
        let mut budget = 512;
        let item = &value[0];
        let mut profile = item.clone();
        let peers = &mut profile["outbounds"][0]["settings"]["vnext"][0];
        peers["users"] = Value::Array(vec![peers["users"][0].clone(); 100]);
        assert!(super::extract(&profile, &mut budget).is_none());
    }

    #[test]
    fn single_document_with_metadata_is_not_a_subscription_to_embedded_urls() {
        let mut item = serde_json::from_str::<Value>(BODY).unwrap()[0].clone();
        item["meta"] = json!({"service":"https://metadata.invalid/url","GlobalProxy":true,"description":"trojan://fake@hidden.invalid:443#hidden"});
        let data = serde_json::to_string_pretty(&item).unwrap();
        assert!(!routing::looks_like(&data));
        let result = import::recognize(&data).unwrap();
        assert!(result.subscriptions.is_empty());
        assert_eq!(result.servers.len(), 1);
        assert_eq!(result.servers[0].endpoint().0, "de.invalid");
        let bad = r#"{"dns":{"servers":["https://unrelated.invalid/dns"]},"outbounds":[{"protocol":"freedom"}]}"#;
        assert!(import::recognize(bad).is_err());
        assert!(import::recognize(&format!("{data} trailing")).is_err());
    }

    #[test]
    fn no_policy_downgrade_and_no_detached_chained_hops() {
        let fixture = serde_json::from_str::<Value>(BODY).unwrap();
        let base = &fixture[1]["outbounds"][0];
        let mut node = base.clone();
        node["streamSettings"]["tlsSettings"]["allowInsecure"] = json!(true);
        let parsed = subscription::parse(&node.to_string()).unwrap();
        assert!(parsed[0].options().get("skip-cert-verify").is_none());
        for key in ["pinnedPeerCertificatePublicKeySha256", "pinnedPeerCertificateChainSha256", "certificates"] {
            let mut custom = node.clone();
            custom["streamSettings"]["tlsSettings"][key] = json!(["unsupported"]);
            assert!(subscription::parse(&custom.to_string()).is_err());
        }
        let mut downstream = base.clone();
        downstream["tag"] = json!("via");
        node["proxySettings"] = json!({"tag":"via"});
        let mut stream_dependent = base.clone();
        stream_dependent["streamSettings"]["sockopt"] = json!({"dialerProxy":"via"});
        assert!(subscription::parse(&json!({"outbounds":[node,downstream,stream_dependent]}).to_string()).is_err());
        for (k, v) in [("security", "unknown"), ("network", "kcp"), ("security", "reality")] {
            let mut bad = base.clone();
            bad["streamSettings"][k] = json!(v);
            assert!(subscription::parse(&bad.to_string()).is_err());
        }
    }

    #[test]
    fn mixes_links_multi_user_and_flat_profiles_without_losing_valid_nodes() {
        let user = json!({"id":"00000000-0000-4000-8000-000000000001"});
        let data = json!({"outbounds":[
            {"protocol":"vless","tag":"🇳🇱 Два","settings":{"vnext":[
                {"address":"invalid","port":0,"users":[user]},
                {"address":"one.invalid","port":443,"users":[{},user,{"id":"00000000-0000-4000-8000-000000000002"}]},
                {"address":"user@malformed.invalid","port":55,"users":[user]}
            ]}},
            {"protocol":"vmess","settings":{"address":"three.invalid","port":8080,"id":"00000000-0000-4000-8000-000000000003","alterId":"5"}},
            {"protocol":"blackhole"}
        ]});
        let servers = subscription::parse(
            &json!([data, "socks://a:p@four.invalid:1080#Four", "https://unrelated.invalid"]).to_string(),
        )
        .unwrap();
        assert_eq!(servers.len(), 4);
        assert_eq!(servers[1].name(), "🇳🇱 Два");
        assert_ne!(servers[0].options()["uuid"], servers[1].options()["uuid"]);
        assert_eq!(servers[2].options()["alterId"], 5);
        assert_eq!(servers[3].name(), "Four");
        let proxy = r#"{"proxies":[{"type":"socks5","server":"example.invalid","port":1080,"name":"Clash"}]}"#;
        assert_eq!(subscription::parse(proxy).unwrap()[0].name(), "Clash");
    }
}
