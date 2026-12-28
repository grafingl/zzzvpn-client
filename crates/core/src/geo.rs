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
    #[serde(default)]
    pub location: Option<crate::device::Point>,
    #[serde(default)]
    pub provider: Option<u8>,
    pub ip: IpAddr,
    pub country: String,
    /// Пояс Windows, соответствующий городу, где находится IP.
    pub timezone: String,
}

/// Опрашивает сервисы по очереди через `fetch`, пока один не даст полный ответ.
pub fn locate(mut fetch: impl FnMut(&str) -> Option<String>) -> Option<Exit> {
    locate_for(false, &mut fetch)
}
/// Ask the existing radius-capable source first only when the user requested
/// location. Every response is self-contained, never mix different exit IPs.
pub fn locate_for(location: bool, mut fetch: impl FnMut(&str) -> Option<String>) -> Option<Exit> {
    resolve(location, false, &mut fetch)
}
/// The production service rejects loopback, LAN, test and other non-routable
/// replies. Unit fixtures use reserved documentation addresses.
pub fn public_exit(location: bool, mut fetch: impl FnMut(&str) -> Option<String>) -> Option<Exit> {
    resolve(location, true, &mut fetch)
}
fn resolve(location: bool, public: bool, fetch: &mut impl FnMut(&str) -> Option<String>) -> Option<Exit> {
    let order = if location { [3, 0, 1, 2] } else { [0, 1, 2, 3] };
    order.into_iter().find_map(|index| {
        let body = fetch(SERVICES[index])?;
        let mut exit = parse(&body)?;
        if public && !crate::routing::public_ip(exit.ip) {
            return None;
        }
        exit.provider = Some(index as u8);
        if location {
            let reply: Value = serde_json::from_str(&body).ok()?;
            let number = |key: &str| reply.get(key)?.as_f64().or_else(|| reply.get(key)?.as_str()?.parse().ok());
            let meters = if index == 3 {
                reply
                    .get("accuracy")
                    .and_then(Value::as_u64)
                    .or_else(|| reply.get("accuracy")?.as_str()?.parse().ok())
                    .and_then(|v| u32::try_from(v).ok())
                    .and_then(|km| km.checked_mul(1000))
                    .filter(|n| (1..=20100000).contains(n))
            } else {
                None
            };
            exit.location = number("latitude")
                .zip(number("longitude"))
                .and_then(|(lat, lon)| crate::device::Point::new(lat, lon, meters));
        }
        Some(exit)
    })
}

/// Разбирает ответ любого из сервисов: поля отличаются только названиями.
fn parse(body: &str) -> Option<Exit> {
    let answer: Value = serde_json::from_str(body).ok()?;
    let text = |keys: &[&str]| keys.iter().find_map(|key| answer.pointer(key)?.as_str());
    let country = text(&["/country_code", "/country_iso"])?.to_ascii_uppercase();
    if !crate::device::known_country(&country) || answer.get("success").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    Some(Exit {
        location: None,
        provider: None,
        ip: text(&["/ip"])?.parse().ok()?,
        country,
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
    fn radius_belongs_to_the_same_exit_and_is_never_guessed() {
        let sample = r#"{"ip":"203.0.113.33","country_code":"DE","timezone":"Europe/Berlin","latitude":"51.1","longitude":"9.2","accuracy":40}"#;
        let e = locate_for(true, |_| Some(sample.into())).unwrap();
        assert_eq!(e.location.unwrap().radius_m, Some(40_000));
        assert_eq!(e.provider, Some(3));
        assert!(locate(|_| Some(sample.into())).unwrap().location.is_none());
        let next = locate_for(true, |url| if url == SERVICES[3] { None } else { Some(sample.into()) }).unwrap();
        assert_eq!(next.location.unwrap().radius_m, None);
        assert!(locate_for(true, |_| Some(sample.replace("51.1", "120"))).unwrap().location.is_none());
    }
    #[test]
    fn service_skips_private_and_reserved_replies() {
        let mut asked = 0;
        assert!(public_exit(false, |_| Some(IPWHO.into())).is_none());
        let reply = public_exit(false, |_| {
            asked += 1;
            Some(IPWHO.replace("203.0.113.10", if asked == 1 { "127.0.0.1" } else { "1.1.1.1" }))
        })
        .unwrap();
        assert_eq!(asked, 2);
        assert_eq!(reply.provider, Some(1));
        assert_eq!(reply.ip.to_string(), "1.1.1.1");
    }
    #[test]
    fn incomplete_answers_are_not_trusted() {
        assert_eq!(locate(|_| None), None);
        assert_eq!(parse(&IP_SB.replace("America/Los_Angeles", "Mars/Olympus")), None);
        assert_eq!(parse(&IP_SB.replace("203.0.113.11", "?")), None);
        assert_eq!(parse("<html>"), None);
    }
}
