//! Распознавание того, что пользователь скопировал: ссылки на серверы и подписки.

use crate::link::{self, LinkError};
use crate::server::Server;
use crate::{subscription, wireguard};

#[derive(Debug, Default, PartialEq)]
pub struct Import {
    pub servers: Vec<Server>,
    pub subscriptions: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    #[error("Ссылка не найдена")]
    Nothing,
    #[error(transparent)]
    WireGuard(#[from] wireguard::Error),
    #[error("Подписка должна начинаться с https://")]
    InsecureSubscription,
    #[error("Проверьте адрес HTTPS-подписки")]
    InvalidAddress,
    #[error("Не получилось добавить: {0}")]
    Link(#[from] LinkError),
}

/// Одна испорченная строка не мешает добавить остальные; ошибка — только если не подошла ни одна.
pub fn recognize(text: &str) -> Result<Import, ImportError> {
    let mut import = Import::default();
    if wireguard::looks_like(text) {
        import.servers = wireguard::parse(text, None)?;
        return Ok(import);
    }
    // Embedded URLs in Xray metadata, DNS and policy fields are not subscriptions.
    if subscription::looks_structured(text) {
        import.servers = subscription::parse(text).map_err(|_| ImportError::Nothing)?;
        return Ok(import);
    }
    let mut problem = None;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')) {
        if let Some(link) = link::find(line) {
            match link::parse(link) {
                Ok(server) => import.servers.push(server),
                Err(error) => problem = problem.or(Some(error.into())),
            }
        } else if let Some(url) = find_url(line, "https://") {
            if url.parse::<ureq::http::Uri>().ok().is_some_and(|uri| {
                uri.host().is_some_and(|h| !h.is_empty())
                    && uri.scheme_str().is_some_and(|s| s.eq_ignore_ascii_case("https"))
            }) {
                import.subscriptions.push(url.to_owned());
            } else {
                problem = problem.or(Some(ImportError::InvalidAddress));
            }
        } else if line.to_ascii_lowercase().starts_with("https:") {
            problem = problem.or(Some(ImportError::InvalidAddress));
        } else if find_url(line, "http://").is_some() {
            problem = problem.or(Some(ImportError::InsecureSubscription));
        }
    }
    if import == Import::default() {
        if let Some(problem) = problem {
            return Err(problem);
        }
        import.servers = subscription::parse(text).map_err(|_| ImportError::Nothing)?;
    }
    Ok(import)
}

fn find_url<'a>(line: &'a str, scheme: &str) -> Option<&'a str> {
    let start = line.to_ascii_lowercase().find(scheme)?;
    let url = line[start..].split(|c: char| c.is_whitespace() || matches!(c, '"' | '<' | '>')).next()?;
    (url.len() > scheme.len()).then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HY2: &str = "hysteria2://pass@203.0.113.10:443/?sni=www.youtube.com#Germany";

    #[test]
    fn single_link() {
        let import = recognize(&format!("  {HY2}\r\n")).unwrap();
        assert_eq!(import.servers.len(), 1);
        assert_eq!(import.servers[0].name(), "Germany");
    }

    #[test]
    fn several_lines_of_different_kinds() {
        let text = format!("{HY2}\n\nтекст\nhttps://example.com/TOKEN\ntrojan://p@a.example:443#T\nvless://broken");
        let import = recognize(&text).unwrap();
        assert_eq!(import.servers.len(), 2);
        assert_eq!(import.subscriptions, ["https://example.com/TOKEN"]);
    }

    #[test]
    fn text_around_link() {
        let import = recognize("Ваш ключ:HY2://p@a.example#Мой сервер 1").unwrap();
        assert_eq!(import.servers[0].name(), "Мой сервер 1");
        let import = recognize("Подписка: <https://example.com/sub?a=1> скопируйте").unwrap();
        assert_eq!(import.subscriptions, ["https://example.com/sub?a=1"]);
    }

    #[test]
    fn pasted_subscription_body() {
        let import = recognize("aHkyOi8vcEBhLmV4YW1wbGUjQQ==").unwrap();
        assert_eq!(import.servers[0].name(), "A");
    }

    #[test]
    fn explains_why_nothing_was_added() {
        assert_eq!(recognize(""), Err(ImportError::Nothing));
        assert_eq!(recognize("привет, мир"), Err(ImportError::Nothing));
        assert_eq!(recognize("http://example.com/sub"), Err(ImportError::InsecureSubscription));
        assert_eq!(recognize("hy2://p@a.example/?pinSHA256=12"), Err(ImportError::Link(LinkError::BadFingerprint)));
    }

    #[test]
    fn invalid_addresses_and_preserved_case() {
        for value in ["https://", "https:/broken", "https://[bad", "https://?q=1"] {
            assert_eq!(recognize(value), Err(ImportError::InvalidAddress));
        }
        let mixed = "https://example.invalid/AbC+q=W?first=Z%2f+&second=P";
        assert!(recognize(mixed).is_ok_and(|r| r.subscriptions == [mixed]));
    }
    #[test]
    fn errors_do_not_reveal_secrets() {
        let error = recognize("hy2://SECRET@a.example/?pinSHA256=12").unwrap_err();
        assert!(!format!("{error} {error:?}").contains("SECRET"));
    }
}
