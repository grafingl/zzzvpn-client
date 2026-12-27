//! Общие для VLESS, VMess и Trojan настройки шифрования и способа передачи.

use serde_json::{Map, Value, json};

use super::uri::Uri;
use super::{LinkError, ech, fingerprint, list};

const DEFAULT_BROWSER: &str = "chrome";

/// Без этого заголовка часть CDN отклоняет подключение по WebSocket.
const BROWSER_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";

/// TLS и Reality. `sni_field` — имя поля SNI: в mihomo оно зависит от протокола.
pub fn security(uri: &Uri, sni_field: &str, options: &mut Map<String, Value>) -> Result<(), LinkError> {
    let mut set = |field: &str, value| options.insert(field.to_owned(), value);
    set("client-fingerprint", json!(uri.get("fp").unwrap_or(DEFAULT_BROWSER)));
    if let Some(sni) = uri.get("sni").or(uri.get("peer")) {
        set(sni_field, json!(sni));
    }
    if let Some(alpn) = uri.get("alpn") {
        set("alpn", json!(list(alpn)));
    }
    if uri.flag(&["allowInsecure", "insecure"]) {
        set("skip-cert-verify", json!(true));
    }
    if let Some(pin) = uri.get("pcs") {
        set("fingerprint", json!(fingerprint(pin)?));
    }
    if let Some(keys) = uri.get("ech") {
        set("ech-opts", ech(keys)?);
    }
    if uri.get("security").is_some_and(|kind| kind.eq_ignore_ascii_case("reality")) {
        let key = uri.get("pbk").ok_or(LinkError::NoCredentials)?;
        let mut reality = json!({"public-key": key, "short-id": uri.get("sid").unwrap_or_default()});
        if uri.flag(&["support-x25519mlkem768"]) {
            reality["support-x25519mlkem768"] = json!(true);
        }
        set("reality-opts", reality);
    }
    Ok(())
}

/// Способ передачи UDP внутри VLESS и VMess.
pub fn udp_encoding(uri: &Uri, options: &mut Map<String, Value>) {
    match uri.get("packetEncoding") {
        Some("none") => {}
        Some("packet") => {
            options.insert("packet-addr".into(), json!(true));
        }
        _ => {
            options.insert("xudp".into(), json!(true));
        }
    }
}

pub fn network(uri: &Uri, options: &mut Map<String, Value>) -> Result<(), LinkError> {
    let kind = uri.get("type").unwrap_or("tcp").to_ascii_lowercase();
    Transport {
        kind: &kind,
        http_header: uri.get("headerType").is_some_and(|header| header.eq_ignore_ascii_case("http")),
        method: uri.get("method"),
        path: uri.get("path"),
        host: uri.get("host"),
        service: uri.get("serviceName"),
        early_data: uri.get("ed"),
        early_data_header: uri.get("eh"),
        mode: uri.get("mode"),
        extra: uri.get("extra"),
    }
    .apply(options)
}

#[derive(Default)]
pub struct Transport<'a> {
    pub kind: &'a str,
    pub http_header: bool,
    pub method: Option<&'a str>,
    pub path: Option<&'a str>,
    pub host: Option<&'a str>,
    pub service: Option<&'a str>,
    pub early_data: Option<&'a str>,
    pub early_data_header: Option<&'a str>,
    pub mode: Option<&'a str>,
    pub extra: Option<&'a str>,
}

impl Transport<'_> {
    pub fn apply(&self, options: &mut Map<String, Value>) -> Result<(), LinkError> {
        let path = self.path.unwrap_or("/");
        let (network, field, settings) = match self.kind {
            "tcp" | "raw" if self.http_header => ("http", "http-opts", self.http(path)),
            "tcp" | "raw" => return Ok(()),
            "http" | "h2" => ("h2", "h2-opts", self.http2(path)),
            "ws" => ("ws", "ws-opts", self.websocket(path)),
            "httpupgrade" => ("ws", "ws-opts", self.http_upgrade(path)),
            "grpc" => ("grpc", "grpc-opts", json!({"grpc-service-name": self.service.unwrap_or_default()})),
            "xhttp" | "splithttp" => ("xhttp", "xhttp-opts", self.xhttp(path)?),
            _ => return Err(LinkError::UnsupportedTransport),
        };
        options.insert("network".into(), json!(network));
        options.insert(field.into(), settings);
        Ok(())
    }

    fn http(&self, path: &str) -> Value {
        let mut settings = json!({"path": list(path), "headers": {}});
        if let Some(method) = self.method {
            settings["method"] = json!(method);
        }
        if let Some(host) = self.host {
            settings["headers"]["Host"] = json!(list(host));
        }
        settings
    }

    fn http2(&self, path: &str) -> Value {
        let mut settings = json!({"path": path});
        if let Some(host) = self.host {
            settings["host"] = json!(list(host));
        }
        settings
    }

    fn websocket(&self, path: &str) -> Value {
        // Xray передаёт размер ранних данных внутри пути: «/ws?ed=2048».
        let (path, inner) = extract_early_data(path);
        let mut settings = json!({"path": path, "headers": self.headers()});
        if let Some(size) = self.early_data.and_then(|size| size.parse::<u32>().ok()).or(inner) {
            settings["max-early-data"] = json!(size);
            settings["early-data-header-name"] = json!(self.early_data_header.unwrap_or("Sec-WebSocket-Protocol"));
        }
        settings
    }

    fn http_upgrade(&self, path: &str) -> Value {
        let (path, inner) = extract_early_data(path);
        let mut settings = json!({"path": path, "headers": self.headers(), "v2ray-http-upgrade": true});
        if self.early_data.is_some() || inner.is_some() {
            settings["v2ray-http-upgrade-fast-open"] = json!(true);
        }
        settings
    }

    fn headers(&self) -> Value {
        let mut headers = json!({"User-Agent": BROWSER_USER_AGENT});
        if let Some(host) = self.host {
            headers["Host"] = json!(host);
        }
        headers
    }

    fn xhttp(&self, path: &str) -> Result<Value, LinkError> {
        let mut settings = json!({"path": path});
        if let Some(host) = self.host {
            settings["host"] = json!(host);
        }
        if let Some(mode) = self.mode {
            settings["mode"] = json!(mode);
        }
        if let Some(extra) = self.extra {
            let extra: Value = serde_json::from_str(extra).map_err(|_| LinkError::Malformed)?;
            xhttp_extra(&extra, &mut settings);
        }
        Ok(settings)
    }
}

fn extract_early_data(path: &str) -> (String, Option<u32>) {
    let Some((base, query)) = path.split_once('?') else {
        return (path.to_owned(), None);
    };
    let mut size = None;
    let rest: Vec<&str> = query
        .split('&')
        .filter(|pair| match pair.strip_prefix("ed=").and_then(|value| value.parse().ok()) {
            Some(value) => {
                size = Some(value);
                false
            }
            None => true,
        })
        .collect();
    match rest.is_empty() {
        true => (base.to_owned(), size),
        false => (format!("{base}?{}", rest.join("&")), size),
    }
}

/// Дополнительные настройки XHTTP: имена Xray и соответствующие им имена mihomo.
const XHTTP_EXTRA: [(&str, &str); 23] = [
    ("headers", "headers"),
    ("noGRPCHeader", "no-grpc-header"),
    ("xPaddingBytes", "x-padding-bytes"),
    ("xPaddingObfsMode", "x-padding-obfs-mode"),
    ("xPaddingKey", "x-padding-key"),
    ("xPaddingHeader", "x-padding-header"),
    ("xPaddingPlacement", "x-padding-placement"),
    ("xPaddingMethod", "x-padding-method"),
    ("uplinkHTTPMethod", "uplink-http-method"),
    ("sessionPlacement", "session-placement"),
    ("sessionIDPlacement", "session-placement"),
    ("sessionKey", "session-key"),
    ("sessionIDKey", "session-key"),
    ("sessionIDTable", "session-table"),
    ("sessionIDLength", "session-length"),
    ("seqPlacement", "seq-placement"),
    ("seqKey", "seq-key"),
    ("uplinkDataPlacement", "uplink-data-placement"),
    ("uplinkDataKey", "uplink-data-key"),
    ("uplinkChunkSize", "uplink-chunk-size"),
    ("scMaxEachPostBytes", "sc-max-each-post-bytes"),
    ("scMinPostsIntervalMs", "sc-min-posts-interval-ms"),
    ("maxReceiveBufferPerStream", "max-receive-buffer-per-stream"),
];

const XHTTP_REUSE: [(&str, &str); 6] = [
    ("maxConcurrency", "max-concurrency"),
    ("maxConnections", "max-connections"),
    ("cMaxReuseTimes", "c-max-reuse-times"),
    ("hMaxRequestTimes", "h-max-request-times"),
    ("hMaxReusableSecs", "h-max-reusable-secs"),
    ("hKeepAlivePeriod", "h-keep-alive-period"),
];

fn xhttp_extra(extra: &Value, settings: &mut Value) {
    rename(extra, &XHTTP_EXTRA, settings);
    reuse(extra, settings);
    if let Some(download) = extra.get("downloadSettings") {
        settings["download-settings"] = download_settings(download);
    }
}

/// Отдельный сервер для входящего трафика в режиме XHTTP.
fn download_settings(download: &Value) -> Value {
    let mut settings = json!({});
    rename(download, &[("address", "server"), ("port", "port")], &mut settings);
    let security = download.get("security").and_then(Value::as_str).unwrap_or_default();
    if matches!(security, "tls" | "reality") {
        settings["tls"] = json!(true);
        let tls = if security == "tls" { "tlsSettings" } else { "realitySettings" };
        if let Some(tls) = download.get(tls) {
            let names = [
                ("serverName", "servername"),
                ("fingerprint", "client-fingerprint"),
                ("alpn", "alpn"),
                ("allowInsecure", "skip-cert-verify"),
            ];
            rename(tls, &names, &mut settings);
            if security == "reality" {
                let mut reality = json!({});
                rename(tls, &[("publicKey", "public-key"), ("shortId", "short-id")], &mut reality);
                settings["reality-opts"] = reality;
            }
        }
    }
    if let Some(xhttp) = download.get("xhttpSettings") {
        rename(xhttp, &[("path", "path"), ("host", "host"), ("headers", "headers")], &mut settings);
        if let Some(extra) = xhttp.get("extra") {
            reuse(extra, &mut settings);
        }
    }
    settings
}

fn reuse(extra: &Value, settings: &mut Value) {
    if let Some(xmux) = extra.get("xmux") {
        let mut reuse = json!({});
        rename(xmux, &XHTTP_REUSE, &mut reuse);
        settings["reuse-settings"] = reuse;
    }
}

fn rename(source: &Value, names: &[(&str, &str)], target: &mut Value) {
    for (from, to) in names {
        match source.get(from) {
            None | Some(Value::Null) => {}
            Some(Value::String(text)) if text.is_empty() => {}
            Some(value) => target[to] = value.clone(),
        }
    }
}
