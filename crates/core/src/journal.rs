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

/// Windows user and interactive session that requested a system change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner {
    pub sid: String,
    pub session: u32,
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
pub struct ClockPreferences {
    pub user_hidden: Option<u32>,
    pub machine_hidden: Option<u32>,
    pub seconds: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    #[serde(default)]
    pub zone_previous: Option<SavedTimezone>,
    #[serde(default)]
    pub zone_owner: Option<Owner>,
    #[serde(default)]
    pub proxy_previous: std::collections::BTreeMap<String, ProxySettings>,
    #[serde(default)]
    pub zone_planned: Option<String>,
    #[serde(default)]
    pub proxy_owners: std::collections::BTreeMap<String, ProxySettings>,
    /// Read-only record. ZZZvpn owns a temporary cover and never changes
    /// these Explorer preferences, even during recovery.
    #[serde(default)]
    pub clock: Option<ClockPreferences>,
    pub timezone: Option<SavedTimezone>,
    /// Тип запуска службы автоматического выбора пояса.
    pub auto_timezone: Option<u32>,
    pub proxies: Vec<SavedProxy>,
}

impl Journal {
    /// A prepared transaction can be interrupted on either side of the OS write.
    /// After read-back only the exact committed target is ours.
    pub fn owns_zone(&self, live: &SavedTimezone) -> bool {
        self.zone_planned.as_ref().is_none_or(|key| live.key == *key && !live.dynamic_daylight_disabled)
            || self
                .zone_previous
                .as_ref()
                .is_some_and(|p| p.key == live.key && p.dynamic_daylight_disabled == live.dynamic_daylight_disabled)
    }
    pub fn owns_proxy(&self, sid: &str, live: &ProxySettings) -> bool {
        self.proxy_owners.get(sid).is_none_or(|v| v == live) || self.proxy_previous.get(sid) == Some(live)
    }
    /// WinINet may commit just part of an option list. Keep a user-edited
    /// bypass list or PAC URL without leaving a dead loopback proxy behind.
    pub fn restored_proxy(&self, saved: &SavedProxy, live: &ProxySettings) -> ProxySettings {
        let original = &saved.settings;
        let Some(ours) = self.proxy_owners.get(&saved.user) else { return original.clone() };
        let previous = self.proxy_previous.get(&saved.user);
        if live.server != ours.server
            && live.server != original.server
            && previous.is_none_or(|v| live.server != v.server)
        {
            return live.clone();
        }
        let mut next = live.clone();
        macro_rules! field {
            ($name:ident) => {
                if live.$name == ours.$name || previous.is_some_and(|p| live.$name == p.$name) {
                    next.$name = original.$name.clone();
                }
            };
        }
        field!(server);
        field!(bypass);
        field!(auto_config_url);
        if (live.flags == ours.flags || previous.is_some_and(|p| live.flags == p.flags))
            && next.auto_config_url == original.auto_config_url
        {
            next.flags = original.flags;
        }
        next
    }
    pub fn forget_zone(&mut self) {
        self.timezone = None;
        self.zone_owner = None;
        self.zone_previous = None;
        self.zone_planned = None;
        self.clock = None;
    }
    pub fn forget_proxy(&mut self, sid: &str) {
        self.proxies.retain(|p| p.user != sid);
        self.proxy_previous.remove(sid);
        self.proxy_owners.remove(sid);
    }

    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// Дополняет журнал текущими настройками, не трогая уже записанные:
    /// невозвращённые с прошлого раза значения и есть исходные.
    pub fn remember(&mut self, current: Journal) {
        if self.timezone.is_none() {
            self.clock = current.clock;
        }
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
            clock: Some(ClockPreferences { user_hidden: Some(0), machine_hidden: None, seconds: Some(1) }),
            auto_timezone: Some(3),
            proxies: vec![SavedProxy {
                user: user.into(),
                settings: ProxySettings { server: server.into(), ..Default::default() },
            }],
            ..Default::default()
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
    fn prepared_zone_and_proxy_distinguish_partial_and_external_changes() {
        let mut j = journal("UTC", "S-1", "original");
        let initial = j.timezone.clone().unwrap();
        j.zone_previous = Some(initial.clone());
        j.zone_planned = Some("Tokyo Standard Time".into());
        assert!(j.owns_zone(&initial));
        let mut now = initial.clone();
        now.key = "Tokyo Standard Time".into();
        assert!(j.owns_zone(&now));
        j.zone_previous = None;
        assert!(!j.owns_zone(&initial));
        now.dynamic_daylight_disabled = true;
        assert!(!j.owns_zone(&now));
        j.forget_zone();
        j.auto_timezone = None;
        let current = ProxySettings {
            flags: 3,
            server: "127.0.0.1:29999".into(),
            bypass: "localhost".into(),
            auto_config_url: String::new(),
        };
        j.proxy_owners.insert("S-1".into(), current.clone());
        let mut edited = current.clone();
        edited.bypass = "user.invalid".into();
        let saved = &j.proxies[0];
        let back = j.restored_proxy(saved, &edited);
        assert_eq!(back.server, "original");
        assert_eq!(back.bypass, "user.invalid");
        edited.server = "external.invalid:1000".into();
        assert_eq!(j.restored_proxy(saved, &edited), edited);
        assert_eq!(j.restored_proxy(saved, &current), saved.settings);
        j.forget_proxy("S-1");
        assert!(j.is_empty());
    }
    #[test]
    fn survives_writing_to_disk() {
        let saved = journal("Russian Standard Time", "S-1", "old:8080");
        assert_eq!(serde_json::from_str::<Journal>(&serde_json::to_string(&saved).unwrap()).unwrap(), saved);
        assert!(!saved.is_empty() && Journal::default().is_empty());
    }
}
