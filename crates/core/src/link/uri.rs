//! Разбор ссылок вида `логин@адрес:порт/путь?параметры#имя`.
//!
//! Стандартные библиотеки не подходят: диапазон портов в `hysteria2://`
//! и незакодированные символы в паролях они считают ошибкой.

use percent_encoding::percent_decode_str;

use super::LinkError;

pub struct Uri {
    pub credentials: Option<String>,
    pub host: String,
    pub port: Option<String>,
    pub name: String,
    query: Vec<(String, String)>,
}

impl Uri {
    /// Keep structured fields separate. A password in JSON is a literal, even if it
    /// contains URI syntax or an existing percent escape.
    pub(super) fn from_fields(host: &str, port: u16, secret: &str, name: &str, query: Vec<(String, String)>) -> Self {
        Self {
            credentials: Some(secret.replace('%', "%25")),
            host: host.into(),
            port: Some(port.to_string()),
            name: name.into(),
            query,
        }
    }

    /// Разбирает часть ссылки после `://`.
    pub fn parse(body: &str) -> Result<Self, LinkError> {
        let (body, name) = body.split_once('#').unwrap_or((body, ""));
        let (body, query) = body.split_once('?').unwrap_or((body, ""));
        let authority = body.split('/').next().unwrap_or_default();
        let (credentials, address) = match authority.rsplit_once('@') {
            Some((credentials, address)) => (Some(credentials.to_owned()), address),
            None => (None, authority),
        };
        let (host, port) = split_address(address)?;
        Ok(Self {
            credentials: credentials.filter(|text| !text.is_empty()),
            host,
            port,
            name: decode(name),
            query: query
                .split('&')
                .filter(|pair| !pair.is_empty())
                .map(|pair| {
                    let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                    (decode_query(key), decode_query(value))
                })
                .collect(),
        })
    }

    /// Значение параметра. Пустые параметры считаются отсутствующими.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(name, value)| name.eq_ignore_ascii_case(key) && !value.is_empty())
            .map(|(_, value)| value.as_str())
    }

    pub fn flag(&self, keys: &[&str]) -> bool {
        keys.iter()
            .filter_map(|key| self.get(key))
            .any(|value| matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "t" | "yes"))
    }

    pub fn secret(&self) -> Result<String, LinkError> {
        self.credentials.as_deref().map(decode).ok_or(LinkError::NoCredentials)
    }
}

pub fn decode(text: &str) -> String {
    percent_decode_str(text).decode_utf8_lossy().into_owned()
}

fn decode_query(text: &str) -> String {
    decode(&text.replace('+', " "))
}

fn split_address(address: &str) -> Result<(String, Option<String>), LinkError> {
    let (host, port) = match address.strip_prefix('[') {
        Some(rest) => {
            let (host, tail) = rest.split_once(']').ok_or(LinkError::Malformed)?;
            (host, tail.strip_prefix(':'))
        }
        None => match address.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (address, None),
        },
    };
    let port = port.filter(|port| !port.is_empty()).map(str::to_owned);
    Ok((decode(host), port))
}
