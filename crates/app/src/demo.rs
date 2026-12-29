//! Автономный стенд. У проверочной сборки нет рабочего сетевого транспорта.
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
    ipc::{KillSwitch, Phase, Status},
    timezone::CurrentZone,
};

pub const SERVERS: [(&str, u32); 10] = [
    ("🇩🇪 Frankfurt", 24),
    ("NL Амстердам", 31),
    ("JP Токио", 112),
    ("FI Хельсинки", 39),
    ("FR Париж", 42),
    ("US Нью-Йорк", 95),
    ("SG Сингапур", 153),
    ("🇩🇪 Frankfurt", 48),
    ("👩🏽‍💻 Тест · Резервный сервер с очень длинным названием для проверки прокрутки", 67),
    ("🇸🇪 Стокгольм 🚀", 39),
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
fn test_hop(i: usize) -> zzzvpn_core::server::Hop {
    let kind = match i {
        2 => "wireguard",
        3 => "hysteria2",
        6 => "tuic",
        8 => "http",
        _ => "trojan",
    };
    let options = serde_json::json!({"type":kind,"server":format!("n{i}.invalid"),"port":443});
    let node = zzzvpn_core::server::Server::new("synthetic", options.as_object().unwrap().clone()).unwrap();
    zzzvpn_core::server::Hop::from_server(&node, i as u64 + 1)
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
            "⚡️ Север",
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
    #[cfg(feature = "ui-audit")]
    if std::env::var_os("QA_LOCAL_PROFILE").is_some() {
        return crate::controller::fixture_profile::start(repaint);
    }
    let mode = settings.demo_mode;
    let selected = settings.demo_server;
    let lan = settings.demo_lan;
    let mut protected = if !settings.demo_protection {
        KillSwitch::Off
    } else if settings.demo_routed {
        KillSwitch::Routed
    } else {
        KillSwitch::Strict
    };
    let (tx, rx) = mpsc::channel();
    let mut v = View {
        mode,
        auto_zone: settings.demo_zone,
        saved_pair: settings.demo_pair,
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
                    country: zzzvpn_core::country::code(n).unwrap_or(""),
                    hop: test_hop(i),
                    version: i as u64 + 1,
                    id: i as u64 + 1,
                    details: zzzvpn_core::server::Details {
                        protocol: if i == 8 {
                            "HTTP"
                        } else if i == 9 {
                            "Trojan"
                        } else {
                            ["VLESS", "Trojan", "WireGuard", "Hysteria 2", "Shadowsocks", "VMess", "TUIC"][i % 7]
                        },
                        transport: Some(["WebSocket", "TCP", "UDP", "QUIC", "TCP", "gRPC", "QUIC"][i % 7]),
                        port: Some([443, 443, 51820, 443, 8388, 8443, 443][i % 7]),
                        protection: [Some("TLS"), Some("TLS"), None, Some("TLS"), None, Some("TLS"), Some("TLS")]
                            [i % 7],
                    },
                    subscription: match i {
                        0 | 3 => Some(101),
                        1 | 2 | 7 | 9 => Some(102),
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
    #[cfg(feature = "ui-audit")]
    crate::fixture::populate(&mut v);
    let shared = SharedView::default();
    if autoconnect && (!v.double || v.entry_row().is_some()) {
        let _ = tx.send(Action::Toggle);
    }
    let result = Arc::clone(&shared);
    thread::spawn(move || {
        let mut since = Instant::now();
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
                    } else if protected.enabled()
                        && (v.status.phase != Phase::Connected || first != Some(a.unwrap_or(b)))
                    {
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
            let selected = v.routing.enabled.and_then(|id| v.routing.get(id));
            let connected = v.status.phase == Phase::Connected;
            let offline_direct = protected == KillSwitch::Routed
                && matches!(v.status.phase, Phase::Disconnected | Phase::Failed)
                && selected.is_some_and(|p| p.bundle.model.explicit_direct());
            if offline_direct {
                if v.status.direct_access.is_none() {
                    v.status.direct_access = selected.map(|p| p.stamp());
                }
            } else {
                v.status.direct_access = None;
            }
            v.status.direct_mode = offline_direct.then_some(v.mode);
            v.status.direct_lan = offline_direct.then_some(v.bypass_lan);
            v.status.active_direct = connected
                && selected.is_some_and(|s| {
                    if protected == KillSwitch::Routed {
                        s.bundle.model.explicit_direct()
                    } else {
                        s.bundle.model.has_direct()
                    }
                });
            v.status.protection = protected.confirmed(connected, offline_direct);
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
                    if matches!(action, Action::Draft(..) | Action::Pair(..) | Action::Single | Action::Select(_)) {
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
                        Action::AutoZone(enabled) => {
                            v.auto_zone = enabled;
                            if v.status.phase == Phase::Connected {
                                v.status.active_auto_zone = Some(enabled);
                            }
                        }
                        Action::Reveal(what, reply) => {
                            let value = match what {
                                crate::controller::Reveal::Subscription(id) => {
                                    format!("https://example.invalid/subscription/{id}")
                                }
                                crate::controller::Reveal::Server(id) => format!("n{id}.invalid"),
                            };
                            let _ = reply.send(zeroize::Zeroizing::new(value));
                        }
                        Action::Draft(a, b) => {
                            v.double = true;
                            v.staging = v.status.phase.is_active() && !v.status.active_double;
                            v.entry = a;
                            for row in Arc::make_mut(&mut v.rows) {
                                row.is_selected = Some(row.id) == b;
                            }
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
                                v.routing = Arc::new(*next);
                                v.status.direct_access = None;
                                if v.status.phase == Phase::Connected {
                                    v.status.active_routing = selection.map(|s| s.stamp());
                                }
                            }
                            v.route_result = Some((ticket, result));
                        }
                        Action::Toggle => {
                            if !v.status.phase.is_active()
                                && (v.selected().is_none() || v.double && v.entry_row().is_none())
                            {
                                v.notice = Some(Notice {
                                    text: "Замените отсутствующий узел".into(), is_error: true
                                });
                                continue;
                            }
                            transition =
                                Some(if v.status.phase.is_active() { Phase::Disconnecting } else { Phase::Connecting })
                        }
                        Action::Pair(a, b) => {
                            if let Err(e) = v.compatible(a, b) {
                                v.notice = Some(Notice { text: e.to_string(), is_error: true });
                                continue;
                            }
                            if v.double && v.entry == Some(a) && v.selected().is_some_and(|r| r.id == b) {
                                continue;
                            }
                            v.saved_pair = Some((a, b));
                            v.staging = false;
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
                            v.staging = false;
                            if v.status.phase.is_active() && v.status.active_double {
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
                        Action::RenameManual(None, alias) => v.manual_name = alias,
                        Action::RenameManual(Some(id), alias) => {
                            if let Some(row) =
                                Arc::make_mut(&mut v.rows).iter_mut().find(|r| r.id == id && r.subscription.is_none())
                            {
                                let original = SERVERS[(id as usize - 1) % SERVERS.len()].0;
                                row.name = alias.unwrap_or_else(|| original.to_owned());
                                row.country = zzzvpn_core::country::code(&row.name)
                                    .or_else(|| zzzvpn_core::country::code(original))
                                    .unwrap_or("");
                            }
                        }
                        Action::MoveGroup(id, before) => {
                            zzzvpn_core::profile::move_before(&mut v.groups, |g| g.id, id, before);
                        }
                        Action::Add(_, _, op) | Action::AddConfigs(_, op) => {
                            v.imported = Some(crate::controller::ImportOutcome {
                                id: op,
                                error: Some("В автономном режиме загрузка ссылок отключена.".into()),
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
                            if let Some(a) = v.entry
                                && v.double
                            {
                                if let Err(e) = v.compatible(a, id) {
                                    v.notice = Some(Notice { text: e.to_string(), is_error: true });
                                    continue;
                                }
                                v.saved_pair = Some((a, id));
                            }
                            if v.selected().is_some_and(|r| r.id == id) {
                                continue;
                            }
                            for row in Arc::make_mut(&mut v.rows) {
                                row.is_selected = row.id == id;
                            }
                            if v.status.phase.is_active() && !v.staging {
                                transition = Some(Phase::Connecting);
                            }
                            if v.status.phase == Phase::Failed {
                                transition = Some(Phase::Disconnected);
                            }
                        }
                        Action::SetProtection(on) => {
                            if on == KillSwitch::Strict
                                && v.routing
                                    .enabled
                                    .and_then(|id| v.routing.get(id))
                                    .is_some_and(|p| p.bundle.model.has_direct())
                            {
                                v.notice = Some(Notice {
                                    text:
                                        "Сначала отключите профиль с прямыми правилами или выберите «С маршрутизацией»."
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
                            let delay = SERVERS[(id - 1) % SERVERS.len()].1;
                            let country =
                                v.selected().filter(|r| !r.country.is_empty()).map_or("GB", |r| r.country).to_string();
                            v.status = Status {
                                phase: Phase::Connected,
                                active_mode: Some(v.mode),
                                active_routing: v.routing.selected().map(|s| s.stamp()),
                                active_double: v.double,
                                active_lan: Some(v.bypass_lan),
                                latency_ms: Some(if v.double { 68 } else { delay }),
                                exit: Some(Exit {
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
                                active_auto_zone: Some(v.auto_zone),
                                ..Default::default()
                            };
                            since = Instant::now();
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
                        _ => {}
                    }
                }
            }
            if let Some(phase) = transition {
                simulated = None;
                since = Instant::now();
                if phase == Phase::Disconnected {
                    v.staging = false;
                }
                v.status = Status { phase, ..Default::default() };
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
    assert_eq!(next().status.protection, zzzvpn_core::ipc::Protection::Off);
    tx.send(Action::SetProtection(KillSwitch::Strict)).unwrap();
    assert_eq!(next().status.protection, zzzvpn_core::ipc::Protection::Blocked);
    tx.send(Action::Toggle).unwrap();
    assert_eq!(next().status.phase, Phase::Connecting);
    for (i, mode) in [Mode::Proxy, Mode::Tun, Mode::Proxy].into_iter().enumerate() {
        tx.send(Action::SetMode(mode)).unwrap();
        let v = next();
        assert_eq!(v.mode, mode);
        assert_eq!(v.mode_epoch, i as u64 + 1);
        assert_eq!(v.status.active_mode, None);
        assert_eq!(v.status.protection, zzzvpn_core::ipc::Protection::Blocked);
    }
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let v = next();
        if v.status.phase == Phase::Connected {
            assert_eq!(v.status.active_mode, Some(Mode::Proxy));
            assert_eq!(v.status.protection, zzzvpn_core::ipc::Protection::Guarded);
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
    assert_eq!(v.status.protection, zzzvpn_core::ipc::Protection::Blocked);
    tx.send(Action::SetProtection(KillSwitch::Off)).unwrap();
    assert_eq!(next().status.protection, zzzvpn_core::ipc::Protection::Off);
}

#[test]
fn editing_a_double_route_preserves_the_previous_single_until_confirmed() {
    let (wake, events) = mpsc::channel();
    let (tx, shared) = start(
        move || {
            let _ = wake.send(());
        },
        &Settings::default(),
        false,
    );
    let next = || {
        events.recv_timeout(Duration::from_secs(3)).unwrap();
        crate::controller::read(&shared)
    };
    let v = next();
    assert_eq!(v.selected().unwrap().country, "DE");
    tx.send(v.double_action()).unwrap();
    let v = next();
    assert!(v.double && v.entry.is_none());
    tx.send(Action::Toggle).unwrap();
    assert_eq!(next().status.phase, Phase::Disconnected);
    tx.send(Action::Pair(10, 1)).unwrap();
    let v = next();
    assert_eq!(v.entry_row().unwrap().country, "SE");
    assert_ne!(v.selected().unwrap().subscription, v.entry_row().unwrap().subscription);
    tx.send(Action::Single).unwrap();
    let v = next();
    assert_eq!(v.selected().unwrap().id, 1);
    tx.send(v.double_action()).unwrap();
    assert_eq!(next().entry, Some(10));
    tx.send(Action::Pair(1, 10)).unwrap();
    let v = next();
    tx.send(Action::Pair(1, 1)).unwrap();
    let bad = next();
    assert_eq!((v.entry, v.selected()), (bad.entry, bad.selected()));
    assert!(bad.compatible(9, 3).is_err());
    assert!(bad.compatible(3, 9).is_ok());
}

#[test]
fn offline_faults_have_distinct_reasons() {
    let messages = std::collections::BTreeSet::from([Fault::Lost.text(), Fault::Server.text(), Fault::Offline.text()]);
    assert_eq!(messages.len(), 3);
}
