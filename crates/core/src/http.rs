//! Загрузка страниц по HTTPS.

use std::io::Read;
use std::sync::LazyLock;
use std::time::Duration;

use ureq::Agent;
use ureq::tls::{Certificate, RootCerts, TlsConfig};

pub(crate) const MAX_BODY: u64 = 10 << 20;

/// Удостоверяющие центры: список Mozilla и те, которым доверяет эта Windows.
/// Вторые нужны, если защищённый трафик проверяет антивирус.
pub(crate) static TRUSTED: LazyLock<RootCerts> = LazyLock::new(|| {
    let system = rustls_native_certs::load_native_certs().certs;
    let known = webpki_root_certs::TLS_SERVER_ROOT_CERTS;
    let certificates: Vec<_> =
        known.iter().chain(&system).map(|certificate| Certificate::from_der(certificate).to_owned()).collect();
    RootCerts::new_with_certs(&certificates)
});

/// Для страниц в интернете: только HTTPS.
/// `proxy_port` — порт ядра: запрос пойдёт через VPN, включая поиск адреса сайта.
pub fn agent(proxy_port: Option<u16>, timeout: Duration, user_agent: &str) -> Agent {
    build(proxy_port, timeout, user_agent, true)
}

/// Для управления ядром на этом же компьютере и проверки связи, где важен только сам ответ.
pub fn plain_agent(proxy_port: Option<u16>, timeout: Duration) -> Agent {
    build(proxy_port, timeout, "", false)
}

fn build(proxy_port: Option<u16>, timeout: Duration, user_agent: &str, https_only: bool) -> Agent {
    let proxy = proxy_port.map(|port| {
        ureq::Proxy::builder(ureq::ProxyProtocol::Http)
            .host("127.0.0.1")
            .port(port)
            .resolve_target(false)
            .build()
            .expect("адрес локального прокси всегда верный")
    });
    Agent::config_builder()
        .https_only(https_only)
        .proxy(proxy)
        .timeout_global(Some(timeout))
        .user_agent(user_agent)
        .tls_config(TlsConfig::builder().root_certs(TRUSTED.clone()).build())
        .build()
        .new_agent()
}

#[derive(Default, Clone)]
pub struct Headers {
    pub title: Option<String>,
    pub usage: Option<String>,
    pub interval: Option<String>,
}
pub struct Page {
    pub body: String,
    pub fields: Headers,
    header: Option<String>,
}

impl Page {
    pub fn header(&self) -> Option<&str> {
        self.header.as_deref()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchError {
    Auth,
    Unavailable,
    TooLarge,
}
/// Only the reserved HTTPS destinations are allowed. Following a redirect
/// could move the service request into an application-specific DIRECT rule.
pub fn exit_answer(agent: &Agent, url: &str) -> Option<String> {
    if !crate::geo::SERVICES.contains(&url) {
        return None;
    }
    let mut response = agent.get(url).config().max_redirects(0).build().call().ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut body = String::new();
    response.body_mut().as_reader().take(65537).read_to_string(&mut body).ok()?;
    (body.len() <= 65536).then_some(body)
}
pub fn get(agent: &Agent, url: &str, header: &str) -> Option<Page> {
    fetch(agent, url, header).ok()
}
pub fn fetch(agent: &Agent, url: &str, header: &str) -> Result<Page, FetchError> {
    let mut response = agent.get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(401 | 403 | 407) => FetchError::Auth,
        _ => FetchError::Unavailable,
    })?;
    let read =
        |key: &str| response.headers().get(key).and_then(|v| std::str::from_utf8(v.as_bytes()).ok()).map(str::to_owned);
    let fields = Headers {
        title: read("profile-title"),
        usage: read("subscription-userinfo"),
        interval: read(crate::subscription::INTERVAL_HEADER),
    };
    let header = read(header);
    let mut body = Vec::new();
    response.body_mut().as_reader().take(MAX_BODY + 1).read_to_end(&mut body).map_err(|_| FetchError::Unavailable)?;
    if body.len() as u64 > MAX_BODY {
        return Err(FetchError::TooLarge);
    }
    Ok(Page { body: String::from_utf8_lossy(&body).into_owned(), fields, header })
}
#[cfg(test)]
pub(crate) fn loopback(user_agent: &str) -> Agent {
    build(None, Duration::from_secs(3), user_agent, false)
}
