//! Загрузка страниц по HTTPS.

use std::io::Read;
use std::sync::LazyLock;
use std::time::Duration;

use ureq::Agent;
use ureq::tls::{Certificate, RootCerts, TlsConfig};

const MAX_BODY: u64 = 10 << 20;

/// Удостоверяющие центры: список Mozilla и те, которым доверяет эта Windows.
/// Вторые нужны, если защищённый трафик проверяет антивирус.
static TRUSTED: LazyLock<RootCerts> = LazyLock::new(|| {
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

pub struct Page {
    pub body: String,
    header: Option<String>,
}

impl Page {
    pub fn header(&self) -> Option<&str> {
        self.header.as_deref()
    }
}

/// Загружает страницу и один нужный заголовок. Причина неудачи не сообщается:
/// в тексте ошибки мог бы оказаться адрес подписки с секретным ключом.
pub fn get(agent: &Agent, url: &str, header: &str) -> Option<Page> {
    let mut response = agent.get(url).call().ok()?;
    let header = response.headers().get(header).and_then(|value| value.to_str().ok()).map(str::to_owned);
    let mut body = Vec::new();
    response.body_mut().as_reader().take(MAX_BODY).read_to_end(&mut body).ok()?;
    Some(Page { body: String::from_utf8_lossy(&body).into_owned(), header })
}
