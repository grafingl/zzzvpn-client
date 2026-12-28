use super::report::{Evidence, Network, Plan, Report, ResultCode, State};
use super::*;
use crate::geo::Exit;
fn last(country: &str, zone: &str) -> Exit {
    Exit {
        country: country.into(),
        timezone: zone.into(),
        ip: "2001:db8::17".parse().unwrap(),
        provider: Some(3),
        location: None,
    }
}
fn library() -> Library {
    Library { enabled: true, ..Default::default() }
}
#[test]
fn first_run_is_opt_in_and_portable_choices_await_confirmation() {
    let mut list = Library::default();
    assert!(list.active().is_none() && !list.browser_consent);
    let id = list.add(DeviceProfile::default()).unwrap();
    assert_ne!(list.selected, id);
    list.enabled = true;
    let original = list.active().unwrap();
    let mut preview = list.clone();
    preview.selected = id;
    preview.browser_consent = true;
    drop(preview);
    assert_eq!(list.active().unwrap(), original);
    list.remove(list.selected);
    assert!(!list.enabled);
    list.remove(id);
    assert_eq!(list.selected, 0);
    list.validate().unwrap();
}
#[test]
fn variant_is_a_real_change_and_leaves_automatic_and_pinned_rules_intact() {
    let mut p = DeviceProfile::default();
    assert!(p.variant(7).is_none());
    let mut z = Rule::with(Mode::Manual, Field::Zone);
    z.pinned = true;
    p.rules.insert(Field::Zone, z);
    assert!(p.variant(8).is_none());
    p.rules.insert(Field::Date, Rule::with(Mode::Manual, Field::Date));
    let mut coords = Rule::with(Mode::Manual, Field::Location);
    coords.value = "0.123456 42 1000".into();
    p.rules.insert(Field::Location, coords);
    let change = p.variant(8).unwrap();
    assert_ne!(p.rule(Field::Date), change.rule(Field::Date));
    for f in [Field::Zone, Field::Time, Field::Region, Field::Location, Field::Numbers] {
        assert_eq!(p.rule(f), change.rule(f));
    }
    assert_eq!(p.differences(&change).len(), 1);
    let mut next = p.clone();
    next.rules.get_mut(&Field::Location).unwrap().value = "1 2 3000".into();
    assert!(!p.differences(&next).join(" ").contains("0.123456"));
}
#[test]
fn changing_entry_does_not_change_effective_rules_but_new_exit_is_resolved() {
    let mut list = library();
    let p = list.entries.get_mut(&1).unwrap();
    p.rules.insert(Field::Time, Rule::with(Mode::Manual, Field::Time));
    let act = list.active().unwrap();
    let single = Network { tun: true, ..Default::default() };
    let double = Network { double: true, ..single };
    let de = last("DE", "W. Europe Standard Time");
    let one = Plan::resolve(&act, &de, single).unwrap();
    let pair = Plan::resolve(&act, &de, double).unwrap();
    let changed = Plan::resolve(&act, &last("JP", "Tokyo Standard Time"), double).unwrap();
    assert_eq!(one.values, pair.values);
    assert_ne!(pair.values[&Field::Zone], changed.values[&Field::Zone]);
    assert_eq!(changed.values[&Field::Date], "ja-JP");
    assert_eq!(changed.values[&Field::Time], "de-DE");
    let ca = last("CA", "Eastern Standard Time");
    let missing = Plan::resolve(&act, &ca, single).unwrap();
    assert_eq!(missing.issues[&Field::Date].code, ResultCode::Unverified);
    for cc in MULTILINGUAL {
        assert!(act.profile.locale(cc).is_none());
    }
    list.entries.get_mut(&1).unwrap().regions.insert("CA".into(), "fr-CA".into());
    let chosen = Plan::resolve(&list.active().unwrap(), &ca, single).unwrap();
    assert_eq!(chosen.values[&Field::Numbers], "fr-CA");
    assert_eq!(chosen.values[&Field::Time], "de-DE");
}
#[test]
fn strict_rtc_cannot_be_inferred_from_an_exit_or_a_blocking_rule() {
    let mut user = library().active().unwrap();
    user.browser_consent = true;
    user.profile.rules.insert(Field::Rtc, Rule::with(Mode::Tunnel, Field::Rtc));
    let exit = last("DE", "W. Europe Standard Time");
    for mask in 0..32 {
        let n = Network {
            tun: mask & 1 != 0,
            lan: mask & 2 != 0,
            direct: mask & 4 != 0,
            guarded: mask & 8 != 0,
            blocked: mask & 16 != 0,
            double: true,
        };
        let plan = Plan::resolve(&user, &exit, n).unwrap();
        assert_eq!(n.strict(), mask & 15 == 9);
        if !n.strict() {
            assert_eq!(plan.issues[&Field::Rtc].code, ResultCode::Unverified);
        }
        assert_ne!(plan.issues[&Field::Rtc].code, ResultCode::Applied);
        assert_eq!(n.coverage() == "Раздельная маршрутизация", n.lan || n.direct);
    }
}
#[test]
fn unknown_or_insufficient_graphics_and_missing_permissions_do_not_hide_other_fields() {
    let mut list = library();
    list.browser_consent = true;
    let gpu = list.entries.get_mut(&1).unwrap();
    gpu.requirements.texture_2d = 16384;
    for f in [Field::WebGl, Field::WebGl2, Field::WebGpu] {
        gpu.rules.insert(f, Rule::with(Mode::Block, f));
    }
    let mut point = Rule::with(Mode::Manual, Field::Location);
    point.value = "41.20502 8.5123 200".into();
    gpu.rules.insert(Field::Location, point);
    let exit = last("DE", "W. Europe Standard Time");
    for limit in [None, Some(8192), Some(16384)] {
        let user = list.for_adapter(limit).unwrap();
        let plan = Plan::resolve(&user, &exit, Network::default()).unwrap();
        assert_eq!(plan.block_gl, limit == Some(16384));
        assert_eq!(plan.block_gpu, plan.block_gl);
        assert_eq!(plan.values[&Field::Region], "DE");
        assert!(!plan.values.contains_key(&Field::Location));
        assert_eq!(plan.issues[&Field::Location].code, ResultCode::Denied);
        let mut r =
            Report::read(&user, &exit, &plan, &Evidence { timestamp: 2000, exit_time: 1900, ..Default::default() });
        let report = serde_json::to_string(&r).unwrap();
        for secret in ["41.20502", "8.5123", "2001:db8"] {
            assert!(!report.contains(secret));
        }
        assert_eq!(r.rows.len(), Field::all().count());
        assert_eq!(r.rows[0].timestamp, 1900);
        assert_eq!(r.state, State::Partial);
        r.restore_view(None, "UTC", report::AutoZone::Unknown, &["Пояс".into()], false, 2100);
        assert_eq!(r.state, State::Restoring);
        r.restore_view(None, "UTC", report::AutoZone::Unknown, &[], false, 2200);
        assert_eq!(r.state, State::Restored);
        assert_ne!(r.rows[0].status, ResultCode::Restored);
    }
}
#[test]
fn portable_schema_rejects_non_settings_and_unknown_hardware_values() {
    for name in ["C:\\private", "https://example.invalid", "=RUN()", "one\ntwo", "login@domain", "  "] {
        assert!(DeviceProfile { name: name.into(), ..Default::default() }.validate().is_err());
    }
    for (field, bad) in [
        (Field::Vendor, "GPU"),
        (Field::Zone, "Mars/Utopia"),
        (Field::Region, "XX"),
        (Field::Date, "../secret"),
        (Field::Preferred, "en-US,en-us"),
        (Field::Location, "91 181 0"),
    ] {
        let mut p = DeviceProfile::default();
        p.rules.insert(field, Rule { mode: Mode::Manual, value: bad.into(), ..Default::default() });
        assert!(p.validate().is_err(), "{field:?}");
    }
}

#[test]
fn report_distinguishes_https_family_and_automatic_clock_from_unmeasured_protocols() {
    use report::{AutoZone, ResultCode::*};
    let act = library().active().unwrap();
    let exit = last("DE", "W. Europe Standard Time");
    let net = Network { tun: true, guarded: true, ..Default::default() };
    let plan = Plan::resolve(&act, &exit, net).unwrap();
    let evidence = Evidence {
        before_auto: AutoZone::Enabled(3),
        current_auto: AutoZone::Disabled,
        before_zone: "UTC".into(),
        actual_zone: exit.timezone.clone(),
        ..Default::default()
    };
    let mut report = Report::read(&act, &exit, &plan, &evidence);
    let status = |f: Field| report.rows.iter().find(|r| r.field == f).unwrap().status;
    assert_eq!(report.rows.len(), 36);
    assert_eq!(status(Field::IPv6), Partial);
    assert_eq!(status(Field::Tcp), Partial);
    for f in [Field::IPv4, Field::Dns, Field::Udp] {
        assert_eq!(status(f), Unverified);
    }
    assert_eq!(status(Field::Hardware), Unchanged);
    assert_eq!(status(Field::AutoZone), Applied);
    report.restore_view(None, "UTC", AutoZone::Enabled(3), &[], false, 400);
    assert_eq!(report.rows.iter().find(|r| r.field == Field::AutoZone).unwrap().status, Restored);
    for f in Field::OBSERVED {
        let mut bad = DeviceProfile::default();
        bad.rules.insert(f, Rule::default());
        assert!(bad.validate().is_err());
    }
}

#[test]
fn pending_clears_after_recovery_and_a_cancelled_session_does_not_claim_success() {
    use report::AutoZone;
    let active = library().active().unwrap();
    let mut r = Report::waiting(&active);
    r.restore_view(None, "UTC", AutoZone::Unknown, &[], false, 1);
    assert_eq!(r.state, State::Off);
    let mut pending = Report::inactive(None, &["Формат".into()]);
    pending.restore_view(None, "UTC", AutoZone::Disabled, &[], false, 2);
    assert_eq!(pending, Report::default());
}

#[test]
fn simulated_format_values_are_distinct_from_the_requested_locale_tag() {
    let p = library().active().unwrap();
    let mut r = Report::simulated(&p, &last("JP", "Tokyo Standard Time"), Network::default(), 47);
    let get = |f: Field| r.rows.iter().find(|row| row.field == f).unwrap();
    assert_eq!(get(Field::Date).current, "yyyy/MM/dd");
    assert_eq!(get(Field::Time).current, "H:mm:ss");
    assert!(!get(Field::Numbers).current.contains("ja-JP"));
    assert!(get(Field::Numbers).requested.contains("ja-JP"));
    r.finish_demo(48);
    assert!(r.rows.iter().all(|row| row.current == row.before));
}
