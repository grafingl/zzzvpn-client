//! Определение страны и часового пояса по внешнему IP.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::timezone;

/// Независимые геосервисы. Первый точнее других определяет город,
/// остальные — запасные и опрашиваются по очереди.
pub const SERVICES: [&str; 4] =
    ["https://ipwho.is/", "https://api.ip.sb/geoip", "https://ifconfig.co/json", "https://get.geojs.io/v1/ip/geo.json"];

/// Часть геосервисов отклоняет запросы без обычного имени браузера.
pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)";

/// Точка выхода в интернет.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exit {
    pub ip: IpAddr,
    pub country: String,
    /// Пояс Windows, соответствующий городу, где находится IP.
    pub timezone: String,
}

/// Опрашивает сервисы по очереди через `fetch`, пока один не даст полный ответ.
pub fn locate(mut fetch: impl FnMut(&str) -> Option<String>) -> Option<Exit> {
    SERVICES.iter().find_map(|service| parse(&fetch(service)?))
}

/// Разбирает ответ любого из сервисов: поля отличаются только названиями.
fn parse(body: &str) -> Option<Exit> {
    let answer: Value = serde_json::from_str(body).ok()?;
    let text = |keys: &[&str]| keys.iter().find_map(|key| answer.pointer(key)?.as_str());
    Some(Exit {
        ip: text(&["/ip"])?.parse().ok()?,
        country: text(&["/country_code", "/country_iso"])?.to_owned(),
        timezone: timezone::windows_name(text(&["/timezone/id", "/timezone", "/time_zone"])?)?.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const IPWHO: &str = r#"{"ip":"203.0.113.10","success":true,"country":"Netherlands","country_code":"NL",
        "city":"Amsterdam","timezone":{"id":"Europe/Amsterdam","abbr":"CET","utc":"+01:00"}}"#;
    const IP_SB: &str = r#"{"ip":"203.0.113.11","country":"United States","country_code":"US",
        "city":"Los Angeles","timezone":"America/Los_Angeles","offset":-28800}"#;
    const IFCONFIG: &str = r#"{"ip":"2001:db8::1","country":"Russia","country_iso":"RU",
        "city":"Vladivostok","time_zone":"Asia/Vladivostok"}"#;

    #[test]
    fn every_answer_format() {
        for (body, country, zone) in [
            (IPWHO, "NL", "W. Europe Standard Time"),
            (IP_SB, "US", "Pacific Standard Time"),
            (IFCONFIG, "RU", "Vladivostok Standard Time"),
        ] {
            let exit = parse(body).unwrap();
            assert_eq!((exit.country.as_str(), exit.timezone.as_str()), (country, zone));
        }
    }

    #[test]
    fn next_service_answers_when_previous_fails() {
        let mut asked = Vec::new();
        let exit = locate(|url| {
            asked.push(url.to_owned());
            match asked.len() {
                1 => None,
                2 => Some(r#"{"success":false,"message":"limit"}"#.into()),
                _ => Some(IP_SB.into()),
            }
        });
        assert_eq!(exit.unwrap().timezone, "Pacific Standard Time");
        assert_eq!(asked, SERVICES[..3]);
    }

    #[test]
    fn incomplete_answers_are_not_trusted() {
        assert_eq!(locate(|_| None), None);
        assert_eq!(parse(&IP_SB.replace("America/Los_Angeles", "Mars/Olympus")), None);
        assert_eq!(parse(&IP_SB.replace("203.0.113.11", "?")), None);
        assert_eq!(parse("<html>"), None);
    }
}
