//! Автономный стенд. Не создаёт Service или Storage и не отправляет сетевых запросов.
use crate::controller::{Action, Group, Notice, Row, SharedView, View};
use crate::settings::Settings;
use std::time::SystemTime;
use std::{
    sync::{
        Arc,
        mpsc::{self, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use zzzvpn_core::{
    geo::Exit,
    ipc::{Phase, Protection, Status, Traffic},
    timezone::CurrentZone,
};

pub const SERVERS: [(&str, u32); 10] = [
    ("DE Франкфурт", 24),
    ("NL Амстердам", 31),
    ("JP Токио", 112),
    ("FI Хельсинки", 39),
    ("FR Париж", 42),
    ("US Нью-Йорк", 95),
    ("SG Сингапур", 153),
    ("DE Франкфурт", 48),
    ("GB Лондон", 67),
    ("SE Стокгольм", 39),
];
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fault {
    Server,
    Offline,
    Lost,
}
impl Fault {
    pub fn text(self) -> &'static str {
        match self {
            Self::Server => "Сервер не отвечает. Он может быть перегружен или временно недоступен.",
            Self::Offline => "Нет доступа к интернету. Проверьте подключение к Wi-Fi или сетевой кабель.",
            Self::Lost => "Связь с сервером прервалась. Возможно, изменилась сеть или сервер перезапустился.",
        }
    }
}
fn groups() -> Vec<Group> {
    use zzzvpn_core::subscription::{Client, Metadata};
    let now = SystemTime::now();
    let seconds = now.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs();
    let group = |id, name: &str, client, upload, download, total, expire| Group {
        id,
        name: name.into(),
        alias: None,
        client,
        info: Metadata { title: Some(name.into()), upload, download, total, expire },
        updated: Some(now - Duration::from_secs(1420)),
        failed: false,
        loading: false,
    };
    vec![
        group(
            101,
            "Север",
            Client::Standard,
            Some(6_400_000_000),
            Some(32_000_000_000),
            Some(100_000_000_000),
            Some(seconds + 14 * 86400),
        ),
        group(102, "Орбита", Client::Happ, None, None, None, None),
        group(
            103,
            "Маяк",
            Client::Standard,
            Some(10_000_000_000),
            Some(42_000_000_000),
            Some(50_000_000_000),
            Some(seconds + 24 * 86400),
        ),
        group(104, "Архив", Client::Standard, None, Some(4_000_000_000), None, Some(seconds - 86400)),
    ]
}
pub fn start(
    repaint: impl Fn() + Send + 'static,
    settings: &Settings,
    autoconnect: bool,
) -> (Sender<Action>, SharedView) {
    let mode = settings.demo_mode;
    let selected = settings.demo_server;
    let lan = settings.demo_lan;
    let mut protected = settings.demo_protection;
    let (tx, rx) = mpsc::channel();
    let mut v = View {
        mode,
        double: settings.demo_double,
        entry: settings.demo_entry,
        groups: groups(),
        bypass_lan: lan,
        rows: Arc::new(
            SERVERS
                .iter()
                .enumerate()
                .map(|(i, (n, _))| Row {
                    name: n.to_string(),
                    version: i as u64 + 1,
                    id: i as u64 + 1,
                    details: zzzvpn_core::server::Details {
                        protocol: ["VLESS", "Trojan", "WireGuard", "Hysteria 2", "Shadowsocks", "VMess", "TUIC"][i % 7],
                        transport: Some(["WebSocket", "TCP", "UDP", "QUIC", "TCP", "gRPC", "QUIC"][i % 7]),
                        port: Some([443, 443, 51820, 443, 8388, 8443, 443][i % 7]),
                        protection: [Some("TLS"), Some("TLS"), None, Some("TLS"), None, Some("TLS"), Some("TLS")]
                            [i % 7],
                    },
                    subscription: match i {
                        0 | 3 => Some(101),
                        1 | 2 | 7 => Some(102),
                        5 => Some(103),
                        6 => Some(104),
                        _ => None,
                    },
                    is_selected: i as u64 + 1 == selected,
                })
                .collect(),
        ),
        ..View::default()
    };
    v.groups.sort_by_key(|g| settings.demo_order.iter().position(|&id| id == g.id).unwrap_or(usize::MAX));
    Arc::make_mut(&mut v.rows).sort_by_key(|r| r.subscription.unwrap_or(u64::MAX));
    let shared = SharedView::default();
    if autoconnect && (!v.double || v.entry_row().is_some()) {
        let _ = tx.send(Action::Toggle);
    }
    let result = Arc::clone(&shared);
    thread::spawn(move || {
        let mut since = Instant::now();
        let mut seed = 187_u32;
        let mut next = Duration::ZERO;
        let mut refreshes = std::collections::BTreeMap::<u64, Instant>::new();
        let mut fail_next_refresh = false;
        let mut simulated: Option<(zzzvpn_core::probe::Role, Vec<u64>, Instant)> = None;
        loop {
            let stamp = Instant::now();
            refreshes.retain(|id, due| {
                let Some(g) = v.groups.iter_mut().find(|g| g.id == *id) else { return false };
                if stamp < *due {
                    return true;
                }
                g.loading = false;
                g.failed = std::mem::take(&mut fail_next_refresh);
                if !g.failed {
                    g.updated = Some(SystemTime::now());
                }
                v.notice = Some(Notice {
                    text: if g.failed {
                        "Сбой обновления в демо. Повторите попытку."
                    } else {
                        "Данные демо обновлены локально"
                    }
                    .into(),
                    is_error: g.failed,
                });
                false
            });
            let first = if v.double { v.entry } else { v.selected().map(|r| r.id) };
            if let Some((role, ids, due)) = simulated.as_mut()
                && stamp >= *due
                && let Some(p) = v.status.measurement.as_mut()
            {
                use zzzvpn_core::probe::Outcome;
                if let Some(&id) = ids.get(p.done.len()) {
                    let (a, b) = role.pair(id);
                    let result = if role.fixed() == Some(0) {
                        Outcome::Missing
                    } else if a == Some(b) {
                        Outcome::SameNode
                    } else if protected && (v.status.phase != Phase::Connected || first != Some(a.unwrap_or(b))) {
                        Outcome::Protected
                    } else if id % 17 == 0 {
                        Outcome::Timeout
                    } else {
                        Outcome::Measured(
                            14 + ((id * 17 + role.fixed().unwrap_or(0) * 13) % 92) as u32
                                + if a.is_some() { 23 } else { 0 },
                        )
                    };
                    let unix = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs();
                    p.done.push((id, result, unix));
                }
                *due = stamp + Duration::from_millis(650);
                if p.done.len() >= ids.len() {
                    p.finished = true;
                    simulated = None;
                }
            }
            v.status.protection = if protected {
                if v.status.phase == Phase::Connected { Protection::Guarded } else { Protection::Blocked }
            } else {
                Protection::Off
            };
            if v.device.enabled {
                use zzzvpn_core::device::report::{Network, Report};
                if let Some(device) = v.device.active() {
                    if v.status.phase == Phase::Connected
                        && let Some(exit) = v.status.exit.as_ref()
                    {
                        if v.status.device.id != Some(device.id) || v.status.device.rows.is_empty() {
                            let plan = v.routing.selected().and_then(|r| {
                                zzzvpn_core::routing::Plan::compile(
                                    &r.bundle,
                                    zzzvpn_core::routing::Policy { allow_lan: v.bypass_lan, kill_switch: protected },
                                )
                                .ok()
                            });
                            let network = Network {
                                tun: v.mode == zzzvpn_core::config::Mode::Tun,
                                double: v.double,
                                lan: v.bypass_lan,
                                guarded: protected,
                                direct: plan.as_ref().is_some_and(|p| p.has_direct()),
                                blocked: plan.as_ref().is_some_and(|p| p.counts()[2] != 0),
                            };
                            let time =
                                SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs();
                            v.status.device = Report::simulated(&device, exit, network, time);
                        }
                    } else if v.status.phase == Phase::Connecting {
                        v.status.device = Report::waiting(&device)
                    }
                }
            } else {
                v.status.device = Default::default();
            }
            let changed = {
                let mut out = shared.lock().unwrap_or_else(|e| e.into_inner());
                if **out != v {
                    *out = Arc::new(v.clone());
                    true
                } else {
                    false
                }
            };
            if changed {
                repaint();
            }
            let wait = match v.status.phase {
                Phase::Connecting | Phase::Disconnecting => Duration::from_millis(50),
                Phase::Connected => Duration::from_millis(480),
                _ => Duration::from_secs(3600),
            };
            let wait = if simulated.is_some() { wait.min(Duration::from_millis(100)) } else { wait };
            let mut transition = None;
            let wait = refreshes
                .values()
                .map(|due| due.saturating_duration_since(Instant::now()))
                .min()
                .map_or(wait, |timeout| timeout.min(wait));
            match rx.recv_timeout(wait) {
                Ok(action) => {
                    v.revision = v.revision.wrapping_add(1);
                    if matches!(action, Action::Pair(..) | Action::Single | Action::Select(_)) {
                        v.route_epoch = v.route_epoch.wrapping_add(1);
                    }
                    v.notice = None;
                    match action {
                        Action::Measure(token, role, ids) => {
                            simulated = Some((role, ids, stamp + Duration::from_millis(500)));
                            v.status.measurement = Some(zzzvpn_core::probe::Progress { token, ..Default::default() });
                        }
                        Action::CancelMeasure(token) => {
                            if let Some(p) = v.status.measurement.as_mut()
                                && p.token == token
                            {
                                p.finished = true;
                                p.error = Some(zzzvpn_core::probe::Outcome::Cancelled);
                                simulated = None;
                            }
                        }
                        Action::Device(ticket, next) => {
                            let result = next.validate();
                            if result.is_ok() {
                                v.device = Arc::new(*next);
                                v.status.device = Default::default();
                            }
                            v.device_result = Some((ticket, result));
                        }
                        Action::VerifyDevice(ticket) => {
                            v.status.device = Default::default();
                            v.device_result = Some((
                                ticket,
                                if v.status.phase == Phase::Connected && v.device.enabled {
                                    Ok(())
                                } else {
                                    Err("Демо · подключитесь с профилем.".into())
                                },
                            ));
                        }
                        Action::Routing(ticket, next) => {
                            let selection = next.selected();
                            let result = selection
                                .as_ref()
                                .map(|s| {
                                    zzzvpn_core::routing::Plan::compile(
                                        &s.bundle,
                                        zzzvpn_core::routing::Policy {
                                            allow_lan: v.bypass_lan,
                                            kill_switch: protected,
                                        },
                                    )
                                })
                                .transpose()
                                .map(|_| ());
                            if result.is_ok() {
                                v.status.device = Default::default();
                                v.routing = Arc::new(*next);
                                if v.status.phase == Phase::Connected {
                                    v.status.active_routing = selection.map(|s| s.stamp());
                                }
                            }
                            v.route_result = Some((ticket, result));
                        }
                        Action::Toggle => {
                            if v.selected().is_none() || v.double && v.entry_row().is_none() {
                                v.notice = Some(Notice {
                                    text: "Замените отсутствующий узел".into(), is_error: true
                                });
                                continue;
                            }
                            transition =
                                Some(if v.status.phase.is_active() { Phase::Disconnecting } else { Phase::Connecting })
                        }
                        Action::Pair(a, b) => {
                            if a == b || ![a, b].iter().all(|id| v.rows.iter().any(|r| r.id == *id)) {
                                v.notice = Some(Notice {
                                    text: "Нужны два разных сервера".into(), is_error: true
                                });
                                continue;
                            }
                            v.double = true;
                            v.entry = Some(a);
                            for row in Arc::make_mut(&mut v.rows) {
                                row.is_selected = row.id == b;
                            }
                            if v.status.phase.is_active() {
                                transition = Some(Phase::Connecting);
                            }
                        }
                        Action::Single => {
                            v.double = false;
                            v.entry = None;
                            if v.status.phase.is_active() {
                                transition = Some(Phase::Connecting);
                            }
                        }
                        Action::Client(id, c) => {
                            if let Some(g) = v.groups.iter_mut().find(|g| g.id == id) {
                                g.client = c;
                            }
                        }
                        Action::Rename(id, alias) => {
                            if let Some(g) = v.groups.iter_mut().find(|g| g.id == id) {
                                g.alias = alias;
                                g.name = g.alias.clone().or_else(|| g.info.title.clone()).unwrap_or_default();
                            }
                        }
                        Action::MoveGroup(id, before) => {
                            zzzvpn_core::profile::move_before(&mut v.groups, |g| g.id, id, before);
                        }
                        Action::Add(_, _, op) => {
                            v.imported = Some(crate::controller::ImportOutcome {
                                id: op,
                                error: Some("В демо импорт отключён. Ссылка не отправлялась.".into()),
                            });
                        }
                        Action::Refresh(id, client) => {
                            if let Some(g) = v.groups.iter_mut().find(|g| g.id == id) {
                                if let Some(c) = client {
                                    g.client = c;
                                }
                                if !g.loading {
                                    g.loading = true;
                                    refreshes.insert(id, Instant::now() + Duration::from_millis(850));
                                }
                            }
                        }
                        Action::RemoveSubscription(id) => {
                            v.groups.retain(|g| g.id != id);
                            Arc::make_mut(&mut v.rows).retain(|r| r.subscription != Some(id));
                            if v.selected().is_none() || v.double && v.entry_row().is_none() {
                                transition = Some(Phase::Disconnected);
                            }
                        }
                        Action::RemoveServer(id) => {
                            Arc::make_mut(&mut v.rows).retain(|r| r.id != id);
                            if v.selected().is_none() || v.double && v.entry_row().is_none() {
                                transition = Some(Phase::Disconnected);
                            }
                        }
                        Action::Select(id) => {
                            for row in Arc::make_mut(&mut v.rows) {
                                row.is_selected = row.id == id;
                            }
                            if v.status.phase.is_active() {
                                transition = Some(Phase::Connecting);
                            }
                            if v.status.phase == Phase::Failed {
                                transition = Some(Phase::Disconnected);
                            }
                        }
                        Action::SetProtection(on) => {
                            if on
                                && v.routing
                                    .enabled
                                    .and_then(|id| v.routing.get(id))
                                    .is_some_and(|p| p.bundle.model.has_direct())
                            {
                                v.notice = Some(Notice {
                                    text:
                                        "Профиль разрешает прямой трафик. Отключите его перед включением Kill Switch."
                                            .into(),
                                    is_error: true,
                                });
                                continue;
                            }
                            protected = on;
                            if v.status.phase.is_active() {
                                transition = Some(Phase::Connecting);
                            }
                        }
                        Action::SetLan(lan) => {
                            if let Some(p) = v.routing.enabled.and_then(|id| v.routing.get(id))
                                && let Err(e) = zzzvpn_core::routing::Plan::compile(
                                    &p.bundle,
                                    zzzvpn_core::routing::Policy { allow_lan: lan, kill_switch: protected },
                                )
                            {
                                v.notice = Some(Notice { text: e, is_error: true });
                                continue;
                            }
                            v.bypass_lan = lan;
                            if v.status.phase.is_active() {
                                transition = Some(Phase::Connecting);
                            }
                        }
                        Action::SetMode(m) => {
                            v.mode_epoch = v.mode_epoch.wrapping_add(1);
                            v.mode = m;
                            if v.status.phase.is_active() {
                                transition = Some(Phase::Connecting);
                            }
                        }
                        Action::Simulate(f) => {
                            fail_next_refresh = f == Fault::Offline;
                            v.status =
                                Status { phase: Phase::Failed, message: Some(f.text().into()), ..Default::default() };
                        }
                        _ => {
                            v.notice = Some(Notice {
                                text: "Импорт доступен в основном режиме".into(),
                                is_error: false,
                            })
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let t = since.elapsed().as_secs_f32();
                    match v.status.phase {
                        Phase::Connecting if t >= 2.65 => {
                            let id = v.rows.iter().find(|r| r.is_selected).map_or(1, |r| r.id) as usize;
                            let (name, delay) = SERVERS[(id - 1) % SERVERS.len()];
                            let country = name[..2].to_owned();
                            v.status = Status {
                                phase: Phase::Connected,
                                active_mode: Some(v.mode),
                                active_routing: v.routing.selected().map(|s| s.stamp()),
                                active_double: v.double,
                                active_lan: Some(v.bypass_lan),
                                latency_ms: Some(if v.double { 68 } else { delay }),
                                exit: Some(Exit {
                                    location: None,
                                    provider: None,
                                    ip: match id {
                                        2 => "2001:db8::1a".parse().unwrap(),
                                        3 => "2001:db8:abc1:abcd:9876:a123:cde0:fe12".parse().unwrap(),
                                        4 => "::1".parse().unwrap(),
                                        _ => [192, 0, 2, id as u8].into(),
                                    },
                                    country: country.clone(),
                                    timezone: match country.as_str() {
                                        "JP" => "Tokyo Standard Time",
                                        "FI" => "FLE Standard Time",
                                        "US" => "Eastern Standard Time",
                                        "GB" => "GMT Standard Time",
                                        "SG" => "Singapore Standard Time",
                                        "FR" => "Romance Standard Time",
                                        _ => "W. Europe Standard Time",
                                    }
                                    .to_string(),
                                }),
                                timezone: CurrentZone::default(),
                                traffic: Some(Traffic::default()),
                                ..Default::default()
                            };
                            since = Instant::now();
                            next = Duration::ZERO;
                        }
                        Phase::Connecting => {
                            v.status.message = Some(
                                if t < 0.7 {
                                    "Запуск ядра"
                                } else if t < 1.6 {
                                    "Настройка маршрута"
                                } else {
                                    "Проверка связи с сервером"
                                }
                                .into(),
                            )
                        }
                        Phase::Disconnecting if t > 0.95 => transition = Some(Phase::Disconnected),
                        Phase::Connected if since.elapsed() >= next => {
                            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                            let n = v.status.traffic.get_or_insert_default();
                            n.sample_ms = since.elapsed().as_millis() as u64;
                            n.download_total += 5_000_000 + u64::from(seed % 5_000_000);
                            n.upload_total += 900_000 + u64::from(seed.rotate_left(9) % 2_000_000);
                            next = since.elapsed() + Duration::from_millis(430);
                        }
                        _ => {}
                    }
                }
            }
            if let Some(phase) = transition {
                simulated = None;
                since = Instant::now();
                let device = match phase {
                    Phase::Disconnecting if !v.status.device.rows.is_empty() => {
                        let mut report = std::mem::take(&mut v.status.device);
                        report.state = zzzvpn_core::device::report::State::Restoring;
                        report.note = "Демо · имитация возврата параметров.".into();
                        report
                    }
                    Phase::Disconnected if !v.status.device.rows.is_empty() => {
                        let mut report = std::mem::take(&mut v.status.device);
                        let time =
                            SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs();
                        report.finish_demo(time);
                        report
                    }
                    _ => Default::default(),
                };
                v.status = Status { phase, device, ..Default::default() };
            }
        }
    });
    (tx, result)
}

#[test]
fn policy_and_mode_are_separate_from_confirmation() {
    use zzzvpn_core::config::Mode;
    let (wake, events) = mpsc::channel();
    let (tx, view) = start(
        move || {
            let _ = wake.send(());
        },
        &Settings::default(),
        false,
    );
    let next = || {
        events.recv_timeout(Duration::from_secs(2)).unwrap();
        crate::controller::read(&view)
    };
    assert_eq!(next().status.protection, Protection::Off);
    tx.send(Action::SetProtection(true)).unwrap();
    assert_eq!(next().status.protection, Protection::Blocked);
    tx.send(Action::Toggle).unwrap();
    assert_eq!(next().status.phase, Phase::Connecting);
    for (i, mode) in [Mode::Proxy, Mode::Tun, Mode::Proxy].into_iter().enumerate() {
        tx.send(Action::SetMode(mode)).unwrap();
        let v = next();
        assert_eq!(v.mode, mode);
        assert_eq!(v.mode_epoch, i as u64 + 1);
        assert_eq!(v.status.active_mode, None);
        assert_eq!(v.status.protection, Protection::Blocked);
    }
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let v = next();
        if v.status.phase == Phase::Connected {
            assert_eq!(v.status.active_mode, Some(Mode::Proxy));
            assert_eq!(v.status.protection, Protection::Guarded);
            break;
        }
        assert!(Instant::now() < deadline);
    }
    tx.send(Action::SetLan(false)).unwrap();
    let v = next();
    assert!(!v.bypass_lan);
    assert_eq!(v.status.active_lan, None);
    tx.send(Action::Simulate(Fault::Lost)).unwrap();
    let v = next();
    assert_eq!(v.status.phase, Phase::Failed);
    assert_eq!(v.status.protection, Protection::Blocked);
    tx.send(Action::SetProtection(false)).unwrap();
    assert_eq!(next().status.protection, Protection::Off);
}

#[test]
fn connected_demo_switch_and_disable_preserve_both_hops_and_active_transport() {
    use zzzvpn_core::device::{Field, Mode as Setting, Rule, report::State};
    let (wake, events) = mpsc::channel();
    let (tx, view) = start(
        move || {
            let _ = wake.send(());
        },
        &Settings::default(),
        false,
    );
    let until = |check: &dyn Fn(&View) -> bool| {
        let limit = Instant::now() + Duration::from_secs(8);
        loop {
            let snapshot = crate::controller::read(&view);
            if check(&snapshot) {
                return snapshot;
            }
            assert!(Instant::now() < limit);
            let _ = events.recv_timeout(Duration::from_millis(100));
        }
    };
    let dispatch = |a| tx.send(a).unwrap();
    dispatch(Action::Pair(1, 3));
    let before = until(&|v| v.double);
    let mut list = (*before.device).clone();
    list.enabled = true;
    dispatch(Action::Device(31, Box::new(list.clone())));
    let idle = until(&|v| v.device_result == Some((31, Ok(()))));
    assert_eq!(idle.status.device.state, State::Off);
    dispatch(Action::Toggle);
    let live = until(&|v| v.status.phase == Phase::Connected && v.status.device.state == State::Partial);
    assert_eq!(live.status.device.rows.len(), 36);
    let observed = |v: &View| {
        (
            v.status.exit.clone(),
            v.status.active_mode,
            v.status.active_double,
            v.entry,
            v.selected().map(|r| r.id),
            v.status.active_routing.clone(),
        )
    };
    let a = observed(&live);
    assert!(a.2);
    let mut second = list.entries[&1].clone();
    second.name = "Second".into();
    second.rules.insert(Field::Zone, Rule::with(Setting::Manual, Field::Zone));
    list.selected = list.add(second).unwrap();
    dispatch(Action::Device(32, Box::new(list.clone())));
    let switched = until(&|v| v.device_result == Some((32, Ok(()))));
    assert_eq!(switched.status.device.id, Some(list.selected));
    assert_eq!(switched.status.device.rows.iter().find(|r| r.field == Field::Zone).unwrap().current, "UTC");
    assert_eq!(observed(&switched), a);
    let mut bad = list.clone();
    bad.selected = 999;
    dispatch(Action::Device(33, Box::new(bad)));
    let denied = until(&|v| matches!(v.device_result, Some((33, Err(_)))));
    assert_eq!(*denied.device, list);
    assert_eq!(observed(&denied), a);
    list.enabled = false;
    dispatch(Action::Device(34, Box::new(list)));
    let after = until(&|v| v.device_result == Some((34, Ok(()))));
    assert_eq!(after.status.device.state, State::Off);
    assert_eq!(after.status.phase, Phase::Connected);
    assert_eq!(observed(&after), a);
    assert_eq!(after.rows, live.rows);
    dispatch(Action::Shutdown);
}
