//! The service owns the transaction. Only the matching user agent owns
//! the affected user-level settings. No application is launched or closed.
use crate::{
    international::{self, Inspect},
    session::UserSession,
    settings::Settings,
};
use std::io::Error;
use std::{collections::BTreeSet, io};
use zzzvpn_core::device::{
    Field,
    journal::{Change, Key, Ledger, Observation, Owner, Values, Write},
    report::{Evidence, Issue, Plan, ResultCode},
};

#[derive(Default)]
pub struct Session {
    owner: Option<Owner>,
    before: Values,
    last: Values,
    manual: BTreeSet<Key>,
}
pub struct Prepared<D = UserSession> {
    desktop: D,
    request: Inspect,
    observed: Observation,
    ledger: Ledger,
}
trait Desktop {
    fn snapshot(&self, request: &Inspect) -> io::Result<Observation>;
    fn write_values(&self, changes: &[Write]) -> io::Result<()>;
}
impl Desktop for UserSession {
    fn snapshot(&self, request: &Inspect) -> io::Result<Observation> {
        self.inspect(request.clone())
    }
    fn write_values(&self, changes: &[Write]) -> io::Result<()> {
        self.adjust(changes)
    }
}
struct Local;
impl Desktop for Local {
    fn snapshot(&self, request: &Inspect) -> io::Result<Observation> {
        Ok(international::inspect(request))
    }
    fn write_values(&self, changes: &[Write]) -> io::Result<()> {
        international::adjust(changes)
    }
}
impl Session {
    pub fn prepare(&mut self, settings: &Settings, owner: &Owner, plan: &Plan) -> Result<Prepared, String> {
        let desktop = UserSession::matching(owner, false).map_err(|_| "Исходный сеанс Windows недоступен.")?;
        let ledger = settings.journal.device.clone().unwrap_or_else(|| Ledger::new(owner.clone()));
        if ledger.owner != *owner || self.owner.as_ref().is_some_and(|s| s != owner) {
            return Err("Параметры принадлежат другому сеансу. Сначала завершите его восстановление.".into());
        }
        let request = Inspect { plan: plan.clone(), owned: ledger.items.keys().copied().collect() };
        let observed =
            desktop.snapshot(&request).map_err(|_| "Пользовательский агент не прочитал параметры Windows.")?;
        self.preserve_intervening_edits(&observed.values);
        for (k, v) in &observed.values {
            self.before
                .entry(*k)
                .or_insert_with(|| ledger.items.get(k).map_or_else(|| v.clone(), |r| r.original.clone()));
        }
        self.owner = Some(owner.clone());
        // Preflight also covers every field that might have to be released.
        ledger.plan(&observed.values, &observed.desired, &self.manual)?;
        Ok(Prepared { desktop, observed, request, ledger })
    }
    pub fn apply(
        &mut self,
        settings: &mut Settings,
        prepared: Prepared,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Observation, String> {
        self.apply_to(prepared, cancelled, |ledger| settings.device_record(ledger))
    }
    fn apply_to(
        &mut self,
        prepared: Prepared<impl Desktop>,
        mut cancelled: impl FnMut() -> bool,
        mut record: impl FnMut(Ledger) -> io::Result<()>,
    ) -> Result<Observation, String> {
        let Prepared { desktop, mut observed, mut request, ledger } = prepared;
        let mut change = ledger.plan(&observed.values, &observed.desired, &self.manual)?;
        if cancelled() {
            return Err("Проверка устарела.".into());
        }
        if change.changes.is_empty() {
            if ledger != change.success {
                record(change.success).map_err(|_| "Не записан журнал настроек.")?;
            }
            self.manual = change.external;
            self.last.extend(observed.values.clone());
            return Ok(observed);
        }
        record(change.prepared.clone()).map_err(|_| "Не удалось защитить исходные настройки. Применение отменено.")?;
        let mut failure = cancelled();
        if !failure {
            failure = desktop.write_values(&change.changes).is_err();
        }
        request.owned = change.prepared.items.keys().copied().collect();
        let mut now = desktop.snapshot(&request);
        // Initial setup may encounter a denied optional policy or an
        // unsupported NLS format after a successful read. Only on a first
        // application may independent groups be committed separately.
        // Never degrade a working variant in the middle of a switch.
        if self.last.is_empty()
            && ledger.items.is_empty()
            && !cancelled()
            && let Ok(actual) = &now
            && (failure || !change.verified(&actual.values))
            && (observed.keyboards.is_none() || observed.keyboards == actual.keyboards)
        {
            failure = !retain_available(&desktop, &request, &mut observed, &mut change, &actual.values, &mut cancelled);
            now = desktop.snapshot(&request);
        }
        if !failure
            && !cancelled()
            && let Ok(after) = &now
            && change.verified(&after.values)
            && (observed.keyboards.is_none() || after.keyboards == observed.keyboards)
            && record(change.success.clone()).is_ok()
        {
            self.manual = change.external;
            observed.values = after.values.clone();
            observed.display_language = after.display_language.clone();
            self.last.extend(observed.values.clone());
            return Ok(observed);
        }
        // If a write or verification fails, first undo this attempt, without
        // ever discarding the encrypted baseline of the connected session.
        if let Ok(actual) = now {
            let rollback = change.compensation(&actual.values);
            if (rollback.is_empty() || desktop.write_values(&rollback).is_ok())
                && desktop.snapshot(&request).is_ok_and(|v| change.restored_attempt(&v.values))
                && record(ledger).is_ok()
            {
                return Err("Изменения не подтверждены. Возвращены прежние пользовательские настройки.".into());
            }
        }
        Err(format!("Не завершён возврат. Журнал сохранён · {}", change.prepared.pending().join(", ")))
    }
    pub fn evidence(&self, observed: Observation) -> Evidence {
        Evidence { before: self.before.clone(), current: observed, external: self.manual.clone(), ..Default::default() }
    }
    pub fn inspect(&self, settings: &Settings, owner: &Owner, plan: &Plan) -> Result<Observation, String> {
        let desktop = UserSession::matching(owner, false).map_err(|_| "Сеанс недоступен.")?;
        let owned = settings
            .journal
            .device
            .as_ref()
            .filter(|l| l.owner == *owner)
            .map(|l| l.items.keys().copied().collect())
            .unwrap_or_default();
        desktop.snapshot(&Inspect { plan: plan.clone(), owned }).map_err(|_| "Агент не завершил чтение.".into())
    }
    fn preserve_intervening_edits(&mut self, now: &Values) {
        for (k, v) in now {
            if self.last.get(k).is_some_and(|previous| previous != v) {
                self.manual.insert(*k);
            }
        }
    }
    pub fn final_observation(&self, owner: &Owner) -> Option<Observation> {
        let desktop = UserSession::matching(owner, true).ok()?;
        desktop.snapshot(&Inspect { plan: Default::default(), owned: self.before.keys().copied().collect() }).ok()
    }
    pub fn acknowledge_manual(&mut self, settings: &Settings, now: &Observation) {
        self.preserve_intervening_edits(&now.values);
        if let Some(ledger) = &settings.journal.device {
            for (key, record) in &ledger.items {
                if now.values.get(key).is_some_and(|value| !record.ours(value)) {
                    self.manual.insert(*key);
                }
            }
        }
    }
}

impl Settings {
    fn device_record(&mut self, ledger: Ledger) -> io::Result<()> {
        let record = (!ledger.items.is_empty()).then_some(ledger);
        let previous = std::mem::replace(&mut self.journal.device, record);
        if let Err(e) = self.write() {
            self.journal.device = previous;
            return Err(e);
        }
        Ok(())
    }
    pub fn pending_fields(&self) -> Vec<String> {
        self.journal.device.as_ref().map(Ledger::pending).unwrap_or_default()
    }
    pub fn restore_device(&mut self) -> io::Result<()> {
        let Some(ledger) = self.journal.device.clone() else { return Ok(()) };
        let desktop = UserSession::matching(&ledger.owner, true)?;
        self.restore_ledger(&desktop, ledger)
    }
    pub fn recover_local_device(&mut self, sid: &str) -> io::Result<()> {
        if let Some(ledger) = self.journal.device.clone().filter(|l| l.owner.sid == sid) {
            self.restore_ledger(&Local, ledger)?
        }
        Ok(())
    }
    fn restore_ledger(&mut self, desktop: &impl Desktop, ledger: Ledger) -> io::Result<()> {
        let ledger = restore_snapshot(desktop, ledger)?;
        self.device_record(ledger)?;
        if self.journal.device.is_some() {
            Err(Error::other("Некоторые поля нужно восстановить повторно."))
        } else {
            Ok(())
        }
    }
}

const GROUPS: &[&[Key]] = &[
    &[Key::Languages, Key::Display],
    &[Key::Region],
    &[Key::ShortDate, Key::LongDate],
    &[Key::Time, Key::ShortTime],
    &[Key::Decimal, Key::Thousands, Key::Grouping],
    &[Key::ChromeGl],
    &[Key::ChromeRtc],
    &[Key::EdgeGl],
    &[Key::EdgeRtc, Key::EdgeRtcLegacy],
    &[Key::FirefoxPrefs],
];

fn retain_available(
    desktop: &impl Desktop,
    req: &Inspect,
    observed: &mut Observation,
    change: &mut Change,
    first: &Values,
    cancelled: &mut impl FnMut() -> bool,
) -> bool {
    for group in GROUPS {
        if cancelled() {
            return false;
        }
        let remaining = change
            .changes
            .iter()
            .filter(|w| group.contains(&w.key) && first.get(&w.key) == Some(&w.expected))
            .cloned()
            .collect::<Vec<_>>();
        if !remaining.is_empty() {
            // The caller has already persisted the exact full write set.
            let _ = desktop.write_values(&remaining);
        }
    }
    let Ok(after) = desktop.snapshot(req) else { return false };
    let mut skipped = BTreeSet::new();
    for &group in GROUPS {
        if change.changes.iter().any(|w| group.contains(&w.key) && after.values.get(&w.key) != Some(&w.new_value)) {
            skipped.extend(group.iter().copied());
        }
    }
    let partial =
        change.compensation(&after.values).into_iter().filter(|w| skipped.contains(&w.key)).collect::<Vec<_>>();
    if !partial.is_empty() && desktop.write_values(&partial).is_err() {
        return false;
    }
    let Ok(verified) = desktop.snapshot(req) else { return false };
    if !change
        .changes
        .iter()
        .filter(|w| skipped.contains(&w.key))
        .all(|w| verified.values.get(&w.key) == Some(&w.expected))
    {
        return false;
    }
    for &key in &skipped {
        if !observed.desired.contains_key(&key) {
            continue;
        }
        for f in Field::all().filter(|&f| key.covers(f)) {
            if f == key.field() && key != Key::FirefoxPrefs || observed.issues.contains_key(&f) {
                observed.issues.insert(
                    f,
                    Issue::new(
                        ResultCode::Denied,
                        "Запись не подтверждена. Исходное значение проверено. Проверьте права и поддержку Windows.",
                    ),
                );
            }
        }
    }
    if skipped.iter().any(|k| Key::BROWSER.contains(k)) {
        for e in &mut observed.engines {
            e.note.push_str(" Часть политик не записана. См. результат по полям.");
        }
    }
    change.success.items.retain(|k, _| !skipped.contains(k));
    change.changes.retain(|w| !skipped.contains(&w.key));
    !cancelled()
}

fn restore_snapshot(desktop: &impl Desktop, mut ledger: Ledger) -> io::Result<Ledger> {
    let req = Inspect { owned: ledger.items.keys().copied().collect(), ..Default::default() };
    let before = desktop.snapshot(&req)?;
    // A missing module must not block restoration of unrelated settings.
    let mut left = ledger.items.clone();
    let mut changes = Vec::new();
    for (&key, slot) in &ledger.items {
        if let Some(v) = before.values.get(&key) {
            if v == &slot.original || !slot.ours(v) {
                left.remove(&key);
            } else {
                changes.push(Write { key, expected: v.clone(), new_value: slot.original.clone() });
            }
        }
    }
    if !changes.is_empty() {
        // Apply independent groups separately so a broken browser policy
        // cannot prevent locale or language restoration.
        for keys in GROUPS {
            let subset = changes.iter().filter(|w| keys.contains(&w.key)).cloned().collect::<Vec<_>>();
            if !subset.is_empty() {
                let _ = desktop.write_values(&subset);
            }
        }
        let after = desktop.snapshot(&req)?;
        for w in changes {
            if after.values.get(&w.key) == Some(&w.new_value) {
                left.remove(&w.key);
            }
        }
    }
    ledger.items = left;
    Ok(ledger)
}
#[cfg(test)]
mod tests;
