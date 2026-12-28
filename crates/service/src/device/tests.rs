//! Offline transaction tests. This desktop is a map, never a Windows session.
use super::*;
use std::cell::{Cell, RefCell};
use zzzvpn_core::journal::Journal;
struct Model {
    live: RefCell<Values>,
    writes: Cell<usize>,
    fail_at: Cell<Option<usize>>,
    denied: Cell<Option<Key>>,
    unavailable: Cell<Option<Key>>,
}
impl Model {
    fn new() -> Self {
        Self {
            live: RefCell::new(Values::from([
                (Key::Region, "NO".into()),
                (Key::Decimal, ",".into()),
                (Key::Time, "HH:mm:ss".into()),
                (Key::ChromeGl, String::new()),
                (Key::Languages, "nb-NO,en-US".into()),
            ])),
            writes: Cell::new(0),
            fail_at: Cell::new(None),
            denied: Cell::new(None),
            unavailable: Cell::new(None),
        }
    }
    fn request(&self, ledger: &Ledger, desired: Values) -> Prepared<&Self> {
        Prepared {
            desktop: self,
            request: Inspect::default(),
            ledger: ledger.clone(),
            observed: Observation { values: self.live.borrow().clone(), desired, ..Default::default() },
        }
    }
}
impl Desktop for &Model {
    fn snapshot(&self, _: &Inspect) -> io::Result<Observation> {
        let mut values = self.live.borrow().clone();
        if let Some(key) = self.unavailable.get() {
            values.remove(&key);
        }
        Ok(Observation { values, ..Default::default() })
    }
    fn write_values(&self, changes: &[Write]) -> io::Result<()> {
        for w in changes {
            self.writes.set(self.writes.get() + 1);
            if self.fail_at.get() == Some(self.writes.get()) || self.denied.get() == Some(w.key) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let mut now = self.live.borrow_mut();
            if now.get(&w.key) != Some(&w.expected) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            now.insert(w.key, w.new_value.clone());
        }
        Ok(())
    }
}
fn baseline() -> Ledger {
    Ledger::new(Owner { sid: "local-synthetic-only".into(), session: 17 })
}
fn targets() -> Values {
    Values::from([(Key::Region, "GB".into()), (Key::Decimal, ".".into()), (Key::ChromeGl, "off".into())])
}

#[test]
fn commit_records_intent_then_readback_and_recovery_only_undoes_owned_fields() {
    let desktop = Model::new();
    let mut session = Session::default();
    let mut records = Vec::new();
    let original = desktop.live.borrow().clone();
    session
        .apply_to(
            desktop.request(&baseline(), targets()),
            || false,
            |record| {
                if records.is_empty() {
                    assert_eq!(desktop.writes.get(), 0);
                    assert!(record.items.values().all(|slot| !slot.applied))
                } else {
                    assert!(record.items.values().all(|slot| slot.applied));
                }
                let journal = Journal { device: Some(record), ..Default::default() };
                records.push(crate::sealed::encode(&journal)?);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(records.len(), 2);
    let sealed = crate::sealed::decode(&records[1]).unwrap().device.unwrap();
    let before = desktop.writes.get();
    // An A-only switch with the same effective exit does not rewrite user settings.
    session.apply_to(desktop.request(&sealed, targets()), || false, |_| panic!("duplicate write")).unwrap();
    assert_eq!(desktop.writes.get(), before);
    desktop.live.borrow_mut().insert(Key::Region, "FI".into());
    desktop.unavailable.set(Some(Key::ChromeGl));
    let pending = restore_snapshot(&&desktop, sealed).unwrap();
    assert_eq!(pending.items.len(), 1);
    assert!(pending.items.contains_key(&Key::ChromeGl));
    assert_eq!(desktop.live.borrow()[&Key::Decimal], original[&Key::Decimal]);
    desktop.unavailable.set(None);
    let done = restore_snapshot(&&desktop, pending).unwrap();
    assert!(done.items.is_empty());
    let writes = desktop.writes.get();
    assert!(restore_snapshot(&&desktop, done).unwrap().items.is_empty());
    assert_eq!(desktop.writes.get(), writes);
    let mut expected = original;
    expected.insert(Key::Region, "FI".into());
    assert_eq!(*desktop.live.borrow(), expected);
}
#[test]
fn rejection_or_cancellation_restores_the_prior_running_variant() {
    for mode in 0..4 {
        let desktop = Model::new();
        let mut session = Session::default();
        let mut ledger = baseline();
        session
            .apply_to(
                desktop.request(&ledger, targets()),
                || false,
                |x| {
                    ledger = x;
                    Ok(())
                },
            )
            .unwrap();
        let prior = ledger.clone();
        let running = desktop.live.borrow().clone();
        let mut next = targets();
        next.insert(Key::Region, "FR".into());
        next.insert(Key::Decimal, ",".into());
        if mode == 0 {
            desktop.fail_at.set(Some(desktop.writes.get() + 2));
        }
        let mut polls = 0;
        let mut records = 0;
        let result = session.apply_to(
            desktop.request(&ledger, next),
            || {
                polls += 1;
                (mode == 1 && polls == 3) || (mode == 2 && polls == 2)
            },
            |update| {
                records += 1;
                if mode == 3 && records == 2 {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                ledger = update;
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(*desktop.live.borrow(), running);
        assert_eq!(ledger, prior);
    }
}
#[test]
fn failed_durable_prepare_does_not_touch_the_desktop() {
    let desktop = Model::new();
    let error = Session::default().apply_to(
        desktop.request(&baseline(), targets()),
        || false,
        |_| Err(io::ErrorKind::PermissionDenied.into()),
    );
    assert!(error.is_err());
    assert_eq!(desktop.writes.get(), 0);
}
#[test]
fn interrupted_journal_recovers_any_written_prefix_and_respects_concurrent_edits() {
    for n in 0..=3 {
        let desktop = Model::new();
        let before = desktop.live.borrow().clone();
        let change = baseline().plan(&before, &targets(), &BTreeSet::default()).unwrap();
        (&desktop).write_values(&change.changes[..n]).unwrap();
        desktop.live.borrow_mut().insert(Key::Time, "H.mm.ss".into());
        let left = restore_snapshot(&&desktop, change.prepared).unwrap();
        assert!(left.items.is_empty());
        let mut expected = before;
        expected.insert(Key::Time, "H.mm.ss".into());
        assert_eq!(*desktop.live.borrow(), expected);
    }
}
#[test]
fn manual_change_is_preserved_when_switching_then_disabling() {
    let desktop = Model::new();
    let mut session = Session::default();
    let mut ledger = baseline();
    session
        .apply_to(
            desktop.request(&ledger, targets()),
            || false,
            |x| {
                ledger = x;
                Ok(())
            },
        )
        .unwrap();
    desktop.live.borrow_mut().insert(Key::Region, "SE".into());
    for cc in ["DE", "FR"] {
        let mut next = targets();
        next.insert(Key::Region, cc.into());
        session
            .apply_to(
                desktop.request(&ledger, next),
                || false,
                |x| {
                    ledger = x;
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(desktop.live.borrow()[&Key::Region], "SE");
        assert!(!ledger.items.contains_key(&Key::Region));
    }
    session
        .apply_to(
            desktop.request(&ledger, Values::default()),
            || false,
            |x| {
                ledger = x;
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(desktop.live.borrow()[&Key::Region], "SE");
    assert!(ledger.items.is_empty());
}

#[test]
fn first_activation_keeps_supported_groups_and_rolls_back_partial_groups() {
    let desktop = Model::new();
    let mut session = Session::default();
    let mut ledger = baseline();
    desktop.live.borrow_mut().insert(Key::Thousands, " ".into());
    desktop.denied.set(Some(Key::Thousands));
    let mut desired = targets();
    desired.insert(Key::Thousands, ",".into());
    let result = session
        .apply_to(
            desktop.request(&ledger, desired),
            || false,
            |r| {
                ledger = r;
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(result.values[&Key::Decimal], ",");
    assert_eq!(result.values[&Key::Thousands], " ");
    assert_eq!(result.issues[&Field::Numbers].code, ResultCode::Denied);
    assert_eq!(result.values[&Key::Region], "GB");
    assert_eq!(result.values[&Key::ChromeGl], "off");
    assert!(!ledger.items.contains_key(&Key::Decimal));
    assert!(restore_snapshot(&&desktop, ledger).unwrap().items.is_empty());
}
#[test]
fn unowned_manual_changes_are_not_recaptured_as_a_new_baseline() {
    let desktop = Model::new();
    let mut session = Session::default();
    let mut ledger = baseline();
    let first = Values::from([(Key::Region, "NO".into())]);
    session
        .apply_to(
            desktop.request(&ledger, first),
            || false,
            |r| {
                ledger = r;
                Ok(())
            },
        )
        .unwrap();
    assert!(ledger.items.is_empty());
    desktop.live.borrow_mut().insert(Key::Region, "CA".into());
    session.preserve_intervening_edits(&desktop.live.borrow());
    session
        .apply_to(
            desktop.request(&ledger, targets()),
            || false,
            |r| {
                ledger = r;
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(desktop.live.borrow()[&Key::Region], "CA");
    assert!(!ledger.items.contains_key(&Key::Region));
}
