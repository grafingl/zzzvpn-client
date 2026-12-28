//! Перевод часового пояса IANA в пояс Windows по таблице CLDR windowsZones.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

static WINDOWS_BY_IANA: LazyLock<HashMap<&str, &str>> =
    LazyLock::new(|| parse_table(include_str!("../data/timezones.tsv")).collect());

pub fn known_key(key: &str) -> bool {
    key == "UTC" || WINDOWS_BY_IANA.values().any(|&v| v == key)
}

pub fn windows_name(iana: &str) -> Option<&'static str> {
    WINDOWS_BY_IANA.get(iana.trim()).copied()
}

pub(crate) fn parse_table(table: &'static str) -> impl Iterator<Item = (&'static str, &'static str)> {
    table.lines().filter(|line| !line.starts_with('#')).filter_map(|line| line.split_once('\t'))
}

/// Текущий пояс Windows для показа в окне.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrentZone {
    pub name: String,
    pub utc_offset_minutes: i32,
}

impl std::fmt::Display for CurrentZone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sign = if self.utc_offset_minutes < 0 { '−' } else { '+' };
        let (hours, minutes) = (self.utc_offset_minutes.abs() / 60, self.utc_offset_minutes.abs() % 60);
        write!(f, "{} (UTC{sign}{hours}", self.name)?;
        if minutes != 0 {
            write!(f, ":{minutes:02}")?;
        }
        f.write_str(")")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_zones() {
        for (iana, windows) in [
            ("Europe/Amsterdam", "W. Europe Standard Time"),
            ("America/Los_Angeles", "Pacific Standard Time"),
            ("America/New_York", "Eastern Standard Time"),
            ("America/Phoenix", "US Mountain Standard Time"),
            ("Europe/Moscow", "Russian Standard Time"),
            ("Asia/Yekaterinburg", "Ekaterinburg Standard Time"),
            ("Asia/Vladivostok", "Vladivostok Standard Time"),
            ("Europe/London", "GMT Standard Time"),
        ] {
            assert_eq!(windows_name(iana), Some(windows), "{iana}");
        }
    }

    #[test]
    fn renamed_zones_work_under_both_names() {
        assert_eq!(windows_name("Europe/Kyiv"), windows_name("Europe/Kiev"));
        assert_eq!(windows_name("Asia/Kolkata"), windows_name("Asia/Calcutta"));
        assert_eq!(windows_name("Asia/Ho_Chi_Minh"), windows_name("Asia/Saigon"));
        assert!(windows_name("Europe/Kyiv").is_some());
    }

    #[test]
    fn unknown_zone() {
        assert_eq!(windows_name("Mars/Olympus"), None);
        assert_eq!(windows_name(""), None);
    }

    #[test]
    fn shows_offset() {
        let zone = |minutes| CurrentZone { name: "Z".into(), utc_offset_minutes: minutes }.to_string();
        assert_eq!(zone(60), "Z (UTC+1)");
        assert_eq!(zone(-480), "Z (UTC−8)");
        assert_eq!(zone(330), "Z (UTC+5:30)");
        assert_eq!(zone(0), "Z (UTC+0)");
    }
}
