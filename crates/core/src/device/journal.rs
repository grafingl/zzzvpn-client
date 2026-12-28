//! Compare-and-set journal for one interactive user. Values always originate
//! from allowlisted adapters, never from registry paths supplied in an import.
use super::Field;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner {
    pub sid: String,
    pub session: u32,
}

#[derive(Clone, Copy, Debug, Ord, PartialOrd, PartialEq, Eq, Serialize, Deserialize)]
pub enum Key {
    Region,
    ShortDate,
    LongDate,
    Time,
    ShortTime,
    Decimal,
    Thousands,
    Grouping,
    Languages,
    Display,
    EdgeRtc,
    EdgeRtcLegacy,
    ChromeRtc,
    EdgeGl,
    ChromeGl,
    FirefoxPrefs,
}
impl Key {
    pub const INTERNAT: [Key; 8] = [
        Self::Region,
        Self::ShortDate,
        Self::LongDate,
        Self::Time,
        Self::ShortTime,
        Self::Decimal,
        Self::Thousands,
        Self::Grouping,
    ];
    pub const BROWSER: [Key; 6] =
        [Self::EdgeRtc, Self::EdgeRtcLegacy, Self::ChromeRtc, Self::EdgeGl, Self::ChromeGl, Self::FirefoxPrefs];
    pub fn covers(self, field: Field) -> bool {
        match self {
            Self::FirefoxPrefs => Self::firefox_flag(field).is_some(),
            Self::EdgeGl | Self::ChromeGl => matches!(field, Field::WebGl | Field::WebGl2),
            _ => self.field() == field,
        }
    }
    pub fn firefox_flag(field: Field) -> Option<u8> {
        match field {
            Field::Rtc => Some(1),
            Field::WebGl | Field::WebGl2 => Some(2),
            Field::WebGpu => Some(4),
            Field::Microphone | Field::Camera => Some(8),
            _ => None,
        }
    }
    pub fn field(self) -> Field {
        match self {
            Self::Region => Field::Region,
            Self::ShortDate | Self::LongDate => Field::Date,
            Self::Time | Self::ShortTime => Field::Time,
            Self::Decimal | Self::Thousands | Self::Grouping => Field::Numbers,
            Self::Languages => Field::Preferred,
            Self::Display => Field::Display,
            Self::EdgeRtc | Self::EdgeRtcLegacy | Self::ChromeRtc => Field::Rtc,
            Self::EdgeGl | Self::ChromeGl | Self::FirefoxPrefs => Field::WebGl,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::EdgeRtc | Self::EdgeRtcLegacy => "WebRTC · Edge",
            Self::ChromeRtc => "WebRTC · Chrome",
            Self::EdgeGl => "WebGL · Edge",
            Self::ChromeGl => "WebGL · Chrome",
            Self::FirefoxPrefs => "Настройки Firefox",
            Self::ShortDate => "Короткая дата",
            Self::LongDate => "Полная дата",
            Self::Time => "Время",
            Self::ShortTime => "Краткое время",
            Self::Decimal => "Десятичный знак",
            Self::Thousands => "Разделитель разрядов",
            Self::Grouping => "Группировка цифр",
            _ => self.field().label(),
        }
    }
}

pub type Values = BTreeMap<Key, String>;
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observation {
    pub values: Values,
    pub desired: Values,
    pub issues: BTreeMap<Field, super::report::Issue>,
    pub engines: Vec<super::report::Engine>,
    pub display_language: Option<String>,
    pub keyboards: Option<Vec<String>>,
    pub system_location: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Write {
    pub key: Key,
    pub expected: String,
    pub new_value: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub original: String,
    pub previous: String,
    pub planned: String,
    pub applied: bool,
}
impl Record {
    pub fn ours(&self, current: &str) -> bool {
        current == self.planned || (!self.applied && current == self.previous)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    pub owner: Owner,
    pub items: BTreeMap<Key, Record>,
}
impl Ledger {
    pub fn new(owner: Owner) -> Self {
        Self { owner, items: BTreeMap::new() }
    }
    pub fn pending(&self) -> Vec<String> {
        self.items.keys().map(|k| k.label().to_string()).collect()
    }
    pub fn plan(&self, observed: &Values, requested: &Values, respect: &BTreeSet<Key>) -> Result<Change, String> {
        let mut prepared = self.clone();
        let mut success = self.clone();
        let mut changes = Vec::new();
        let mut external = respect.clone();
        let keys = self.items.keys().chain(requested.keys()).copied().collect::<BTreeSet<_>>();
        for key in keys {
            let Some(current) = observed.get(&key) else {
                return Err(format!("Не читается «{}». Сохранено для повтора.", key.label()));
            };
            let prior = self.items.get(&key);
            if prior.is_some_and(|r| !r.ours(current)) {
                external.insert(key);
            }
            if external.contains(&key) {
                prepared.items.remove(&key);
                success.items.remove(&key);
                continue;
            }
            let original = prior.map_or(current, |x| &x.original);
            let target = requested.get(&key).unwrap_or(original);
            if current != target {
                let patch = Write { key, expected: current.clone(), new_value: target.clone() };
                prepared.items.insert(
                    key,
                    Record {
                        original: original.clone(),
                        previous: current.clone(),
                        planned: target.clone(),
                        applied: false,
                    },
                );
                changes.push(patch);
            }
            if original == target {
                success.items.remove(&key);
            } else {
                success.items.insert(
                    key,
                    Record {
                        original: original.clone(),
                        previous: target.clone(),
                        planned: target.clone(),
                        applied: true,
                    },
                );
            }
        }
        Ok(Change { prepared, success, changes, external })
    }
}
#[derive(Debug)]
pub struct Change {
    pub prepared: Ledger,
    pub success: Ledger,
    pub changes: Vec<Write>,
    pub external: BTreeSet<Key>,
}
impl Change {
    pub fn verified(&self, after: &Values) -> bool {
        self.changes.iter().all(|w| after.get(&w.key) == Some(&w.new_value))
            && self.success.items.iter().all(|(k, r)| after.get(k) == Some(&r.planned))
    }
    /// Undo only this attempt. If another program changed a value after
    /// the preflight, leave that value alone.
    pub fn compensation(&self, after: &Values) -> Vec<Write> {
        self.changes
            .iter()
            .rev()
            .filter(|w| after.get(&w.key) == Some(&w.new_value))
            .map(|w| Write { key: w.key, expected: w.new_value.clone(), new_value: w.expected.clone() })
            .collect()
    }
    pub fn restored_attempt(&self, observed: &Values) -> bool {
        self.changes.iter().all(|w| observed.get(&w.key).is_some_and(|x| *x != w.new_value))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn ledger() -> Ledger {
        Ledger::new(Owner { sid: "lab".into(), session: 7 })
    }
    fn update(values: &mut Values, writes: &[Write]) {
        for w in writes {
            if values.get(&w.key) == Some(&w.expected) {
                values.insert(w.key, w.new_value.clone());
            }
        }
    }
    #[test]
    fn switch_abort_and_twice_recovery_preserve_manual_edits() {
        let mut state = Values::from([(Key::Region, "SE".into()), (Key::ShortDate, "yyyy-MM-dd".into())]);
        let wanted = Values::from([(Key::Region, "JP".into()), (Key::ShortDate, "yyyy/MM/dd".into())]);
        let first = ledger().plan(&state, &wanted, &Default::default()).unwrap();
        let crash: Ledger = serde_json::from_slice(&serde_json::to_vec(&first.prepared).unwrap()).unwrap();
        let mut partial = state.clone();
        update(&mut partial, &first.changes[..1]);
        let undo = crash.plan(&partial, &Values::new(), &Default::default()).unwrap();
        update(&mut partial, &undo.changes);
        assert_eq!(partial, state);
        update(&mut state, &first.changes);
        assert!(first.verified(&state));
        assert!(first.success.plan(&state, &wanted, &Default::default()).unwrap().changes.is_empty());
        state.insert(Key::ShortDate, "dd.MM.yyyy".into());
        let next =
            first.success.plan(&state, &Values::from([(Key::Region, "DE".into())]), &Default::default()).unwrap();
        assert!(next.external.contains(&Key::ShortDate));
        update(&mut state, &next.changes);
        assert_eq!(next.success.items[&Key::Region].original, "SE");
        let done = next.success.plan(&state, &Values::new(), &next.external).unwrap();
        update(&mut state, &done.changes);
        assert_eq!(state[&Key::Region], "SE");
        assert_eq!(state[&Key::ShortDate], "dd.MM.yyyy");
        assert!(done.success.plan(&state, &Values::new(), &Default::default()).unwrap().changes.is_empty());
    }
    #[test]
    fn failed_switch_returns_previous_profile_and_retries_unreadable_values() {
        let mut s = Values::from([(Key::Region, "SE".into()), (Key::Time, "HH:mm:ss".into())]);
        let first = ledger().plan(&s, &Values::from([(Key::Region, "JP".into())]), &Default::default()).unwrap();
        update(&mut s, &first.changes);
        let old = s.clone();
        let next = first
            .success
            .plan(
                &s,
                &Values::from([(Key::Region, "US".into()), (Key::Time, "h:mm:ss tt".into())]),
                &Default::default(),
            )
            .unwrap();
        update(&mut s, &next.changes[..1]);
        assert!(!next.verified(&s));
        let rollback = next.compensation(&s);
        update(&mut s, &rollback);
        assert_eq!(s, old);
        assert!(first.success.plan(&Values::new(), &Values::new(), &Default::default()).is_err());
    }
}
