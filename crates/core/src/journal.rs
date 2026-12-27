//! Журнал исходных настроек Windows.
//!
//! Записывается на диск до первого изменения и удаляется, когда всё возвращено.
//! Если программа или компьютер аварийно завершатся, служба вернёт настройки по нему.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTimezone {
    pub key: String,
    pub dynamic_daylight_disabled: bool,
    pub bias: i32,
    pub standard: Season,
    pub daylight: Season,
}

/// Правила зимнего или летнего времени в том виде, в каком их хранит Windows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Season {
    pub name: String,
    pub bias: i32,
    pub starts: [u16; 8],
}

/// Системный прокси пользователя Windows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxySettings {
    pub flags: u32,
    pub server: String,
    pub bypass: String,
    pub auto_config_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedProxy {
    /// SID пользователя, которому принадлежат настройки.
    pub user: String,
    pub settings: ProxySettings,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    pub timezone: Option<SavedTimezone>,
    /// Тип запуска службы автоматического выбора пояса.
    pub auto_timezone: Option<u32>,
    pub proxies: Vec<SavedProxy>,
}

impl Journal {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// Дополняет журнал текущими настройками, не трогая уже записанные:
    /// невозвращённые с прошлого раза значения и есть исходные.
    pub fn remember(&mut self, current: Journal) {
        self.timezone = self.timezone.take().or(current.timezone);
        self.auto_timezone = self.auto_timezone.or(current.auto_timezone);
        for proxy in current.proxies {
            if self.proxies.iter().all(|known| known.user != proxy.user) {
                self.proxies.push(proxy);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journal(zone: &str, user: &str, server: &str) -> Journal {
        let season = Season { name: String::new(), bias: 0, starts: [0; 8] };
        Journal {
            timezone: Some(SavedTimezone {
                key: zone.into(),
                dynamic_daylight_disabled: false,
                bias: -180,
                standard: season.clone(),
                daylight: season,
            }),
            auto_timezone: Some(3),
            proxies: vec![SavedProxy {
                user: user.into(),
                settings: ProxySettings { server: server.into(), ..Default::default() },
            }],
        }
    }

    #[test]
    fn first_recorded_values_win() {
        let mut saved = journal("Russian Standard Time", "S-1", "old:8080");
        saved.remember(journal("W. Europe Standard Time", "S-1", "127.0.0.1:7890"));
        assert_eq!(saved, journal("Russian Standard Time", "S-1", "old:8080"));
    }

    #[test]
    fn missing_values_are_added() {
        let mut saved = Journal { proxies: journal("", "S-1", "a").proxies, ..Default::default() };
        saved.remember(journal("Russian Standard Time", "S-2", "b"));
        assert_eq!(saved.timezone.unwrap().key, "Russian Standard Time");
        assert_eq!(saved.auto_timezone, Some(3));
        assert_eq!(saved.proxies.len(), 2);
    }

    #[test]
    fn survives_writing_to_disk() {
        let saved = journal("Russian Standard Time", "S-1", "old:8080");
        assert_eq!(serde_json::from_str::<Journal>(&serde_json::to_string(&saved).unwrap()).unwrap(), saved);
        assert!(!saved.is_empty() && Journal::default().is_empty());
    }
}
