//! Shared, context-keyed measurements. A live connection's latency is
//! intentionally absent here: it belongs to Status and only the active path.
use crate::{
    art::{CC, Canvas, Icon, LC},
    controller::{Action, Row, View},
    groups::Hop,
    physics::Kind,
    theme::{BLACK, ORANGE, YELLOW},
    window::{Popup, Window},
};
use eframe::egui::{Rect, Ui};
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use zzzvpn_core::{
    config::Mode,
    probe::{Outcome, Role},
    profile::Id,
};

const AGE: u64 = 15 * 60;
/// Limit each pipe message and each temporary engine snapshot, without
/// imposing the same limit on an entire subscription.
const CHUNK: usize = 512;
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
struct Context {
    id: Id,
    version: u64,
    role: Role,
    fixed_version: u64,
    tun: bool,
}
impl Context {
    fn new(v: &View, row: &Row, role: Role) -> Self {
        Self {
            id: row.id,
            version: row.version,
            role,
            tun: v.mode == Mode::Tun,
            fixed_version: role.fixed().and_then(|id| v.rows.iter().find(|r| r.id == id)).map_or(0, |r| r.version),
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub outcome: Outcome,
    pub time: u64,
}
impl Sample {
    pub fn ms(self, at: u64) -> Option<u32> {
        if at.checked_sub(self.time)? > AGE {
            return None;
        }
        match self.outcome {
            Outcome::Measured(n) if n > 0 => Some(n),
            _ => None,
        }
    }
    pub fn label(self) -> String {
        if matches!(self.outcome, Outcome::Measured(_)) && self.ms(now()).is_none() {
            "Устарел".into()
        } else {
            self.outcome.label()
        }
    }
    pub fn info(self) -> String {
        format!("{} · {}\n{}", self.label(), crate::groups::local(self.time, true), self.outcome.reason())
    }
}
struct Run {
    token: u64,
    role: Role,
    group: Option<Id>,
    pending: BTreeMap<Id, Context>,
    chunks: std::collections::VecDeque<Vec<Id>>,
    total: usize,
    seen: usize,
    revision: u64,
    started: Instant,
    selection: (Option<Id>, Option<Id>, bool, Mode),
    sources: BTreeMap<Id, Option<SystemTime>>,
}
#[derive(Default)]
pub struct Checks {
    serial: u64,
    next: Option<(u64, Role, Vec<Id>)>,
    running: Option<Run>,
    samples: HashMap<Context, Sample>,
    pub generation: u64,
    reorder: bool,
    last_source: HashMap<Id, Option<SystemTime>>,
}
fn selection(v: &View) -> (Option<Id>, Option<Id>, bool, Mode) {
    (v.entry, v.selected().map(|r| r.id), v.double, v.mode)
}
impl Checks {
    pub fn at(&self, v: &View, row: &Row, role: Role) -> Option<Sample> {
        self.samples.get(&Context::new(v, row, role)).copied()
    }
    pub fn pending(&self, id: Id, role: Role) -> bool {
        self.running.as_ref().is_some_and(|r| r.role == role && r.pending.contains_key(&id))
    }
    pub fn group(&self, id: Id) -> Option<(usize, usize)> {
        self.running.as_ref().filter(|r| r.group == Some(id)).map(|r| (r.total - r.pending.len(), r.total))
    }
    pub fn has_run(&self) -> bool {
        self.running.is_some()
    }
    pub fn progress(&self) -> String {
        self.running.as_ref().map_or_else(String::new, |r| format!("{} из {}", r.total - r.pending.len(), r.total))
    }
    pub fn take_request(&mut self) -> Option<Action> {
        self.next.take().map(|(ticket, role, ids)| Action::Measure(ticket, role, ids))
    }
    fn finish(&mut self, reason: Outcome) -> Option<u64> {
        self.next = None;
        let r = self.running.take()?;
        for key in r.pending.into_values() {
            self.samples.insert(key, Sample { outcome: reason, time: now() });
        }
        self.reorder = true;
        Some(r.token)
    }
    fn begin(&mut self, v: &View, ids: &[Id], role: Role, group: Option<Id>) -> Option<u64> {
        if self.running.is_some() || ids.is_empty() {
            return None;
        }
        let mut pending = BTreeMap::new();
        let wanted: std::collections::BTreeSet<_> = ids.iter().copied().collect();
        let mut sources = BTreeMap::new();
        for row in v.rows.iter() {
            if wanted.contains(&row.id) {
                let key = Context::new(v, row, role);
                self.samples.remove(&key);
                pending.insert(row.id, key);
            }
            if (wanted.contains(&row.id) || role.fixed() == Some(row.id))
                && let Some(s) = row.subscription
            {
                sources.insert(s, v.groups.iter().find(|g| g.id == s).and_then(|g| g.updated));
            }
        }
        if pending.is_empty() {
            return None;
        }
        self.serial = self.serial.wrapping_add(1).max(1);
        let mut chunks = ids.chunks(CHUNK).map(|ids| ids.to_vec()).collect::<std::collections::VecDeque<_>>();
        let first = chunks.pop_front()?;
        self.next = Some((self.serial, role, first));
        self.running = Some(Run {
            chunks,
            token: self.serial,
            role,
            group,
            total: pending.len(),
            pending,
            seen: 0,
            revision: v.revision,
            started: Instant::now(),
            selection: selection(v),
            sources,
        });
        Some(self.serial)
    }
    pub fn tick(&mut self, v: &View, pressed: bool) -> Option<u64> {
        let mut cancelled = None;
        for g in &v.groups {
            if let Some(old) = self.last_source.insert(g.id, g.updated)
                && old != g.updated
            {
                let ids: std::collections::BTreeSet<_> =
                    v.rows.iter().filter(|row| row.subscription == Some(g.id)).map(|r| r.id).collect();
                self.samples
                    .retain(|key, _| !ids.contains(&key.id) && key.role.fixed().is_none_or(|id| !ids.contains(&id)));
                self.reorder = true;
            }
        }
        if let Some(r) = &mut self.running {
            let report = v.status.measurement.as_ref().filter(|p| p.token == r.token);
            let stale = r.selection != selection(v)
                || r.sources
                    .iter()
                    .any(|(id, when)| v.groups.iter().find(|g| g.id == *id).is_none_or(|g| g.updated != *when))
                || (r.revision != v.revision && {
                    let versions: HashMap<_, _> = v.rows.iter().map(|row| (row.id, row.version)).collect();
                    let fixed = r.role.fixed().and_then(|id| versions.get(&id).copied()).unwrap_or_default();
                    r.pending.values().any(|k| versions.get(&k.id) != Some(&k.version) || fixed != k.fixed_version)
                });
            r.revision = v.revision;
            if stale {
                self.next = None;
                cancelled = self.running.take().map(|r| r.token);
                self.reorder = true;
            } else if let Some(p) = report {
                for &(id, result, at) in p.done.iter().skip(r.seen) {
                    if let Some(key) = r.pending.remove(&id) {
                        self.samples.insert(key, Sample { outcome: result, time: at });
                    }
                }
                r.seen = p.done.len();
                if p.finished {
                    if p.error.is_none()
                        && let Some(more) = r.chunks.pop_front()
                    {
                        self.serial = self.serial.wrapping_add(1).max(1);
                        r.token = self.serial;
                        r.seen = 0;
                        r.started = Instant::now();
                        self.next = Some((r.token, r.role, more));
                    } else {
                        self.finish(p.error.unwrap_or(Outcome::Unavailable));
                    }
                }
            } else if r.started.elapsed() > Duration::from_secs(8) {
                cancelled = self.finish(Outcome::Unavailable);
            }
        }
        if self.reorder && !pressed && self.running.is_none() {
            self.generation = self.generation.wrapping_add(1);
            self.reorder = false;
        }
        cancelled
    }
}
pub fn list_role(v: &View, popup: Option<Popup>) -> Role {
    match popup {
        Some(Popup::Pick(Hop::Entry)) => Role::Entry(v.selected().map_or(0, |r| r.id)),
        Some(Popup::Pick(Hop::Exit)) => Role::Exit(v.entry.unwrap_or(0)),
        _ if v.double => Role::Exit(v.entry.unwrap_or(0)),
        _ => Role::Single,
    }
}
pub fn home_role(v: &View, row: &Row) -> Role {
    if v.double && Some(row.id) == v.entry { Role::Entry(v.selected().map_or(0, |r| r.id)) } else { list_role(v, None) }
}
pub fn context_label(v: &View, role: Role) -> String {
    let Some(fixed) = role.fixed() else { return "Пинг · один сервер · HTTPS".into() };
    let name =
        v.rows.iter().find(|r| r.id == fixed).map_or("выберите второй узел", |r| r.name.as_str());
    match role {
        Role::Entry(_) => format!("Весь маршрут   /   Проверка входа A   ·   Выход B   {name}"),
        _ => format!("Весь маршрут   /   Проверка выхода B   ·   Вход A   {name}"),
    }
}
impl Window {
    pub fn cancel_check(&mut self) {
        if let Some(token) = self.checks.finish(Outcome::Cancelled) {
            self.send(Action::CancelMeasure(token));
            self.audio.play(crate::audio::Cue::Cancel);
        }
    }
    pub fn start_check(&mut self, v: &View, ids: Vec<Id>, role: Role, group: Option<Id>) {
        if role.fixed() == Some(0) {
            self.notify(
                if matches!(role, Role::Entry(_)) {
                    "Сначала выберите выход B."
                } else {
                    "Сначала выберите вход A."
                },
                true,
            );
            return;
        }
        if self.checks.has_run() {
            self.notify("Проверка уже идёт. Дождитесь окончания или отмените её.", false);
            return;
        }
        if self.checks.begin(v, &ids, role, group).is_some()
            && let Some(request) = self.checks.take_request()
        {
            self.send(request);
            self.audio.play(crate::audio::Cue::Tab);
        }
    }
    pub fn ping(&mut self, ui: &Ui, d: &Canvas, v: &View, row: &Row, role: Role, rect: Rect) -> bool {
        let running = self.checks.pending(row.id, role);
        let sample = self.checks.at(v, row, role);
        let val = if running {
            "Проверяется".into()
        } else {
            sample.map_or_else(|| "Не проверен".into(), Sample::label)
        };
        let title = if running { "Отменить проверку" } else { "Проверить пинг" };
        let t = self.hit(ui, d, ("ping", role, row.id), rect, Kind::Toggle, title);
        let p = Canvas { o: t.rect.center(), ..d.clone() };
        let w = rect.width() / d.k;
        let ink = if t.over() {
            BLACK
        } else if running {
            ORANGE
        } else if sample.is_some() {
            d.c.text
        } else {
            d.c.muted
        };
        if t.over() {
            p.fill(t.rect, 13., YELLOW);
        }
        if running {
            p.icon(Icon::Close, -w / 2. + 13., 0., 12., ink, 0.);
        } else if let Some(ms) = sample.and_then(|s| s.ms(now())) {
            p.bars(-w / 2. + 4., 0., 14., Some(ms));
        } else {
            p.icon(Icon::Bars, -w / 2. + 14., 0., 15., ink, 0.);
        }
        let sz = if val.ends_with(" мс") { 14. } else { 11.3 };
        let font = ((w - 29.) / (val.chars().count() as f32 * 0.59)).min(sz);
        p.label(-w / 2. + 27., 0., val, font / d.font, ink, LC);
        self.tooltip(
            &t,
            format!(
                "{title}\n{}\n{}",
                context_label(v, role),
                if running {
                    self.checks.progress()
                } else {
                    sample.map_or_else(|| "HTTPS через проверяемый маршрут до cp.cloudflare.com".into(), Sample::info)
                }
            ),
        );
        if t.clicked() {
            if running {
                self.cancel_check()
            } else {
                self.start_check(v, vec![row.id], role, None)
            }
            return true;
        }
        false
    }
    pub fn group_ping(&mut self, ui: &Ui, d: &Canvas, v: &View, group: Id, rect: Rect, role: Role) {
        let n = v.rows.iter().filter(|r| r.subscription.unwrap_or(0) == group).count();
        let running = self.checks.group(group);
        let label = running.map_or_else(|| format!("Все {n}"), |(done, n)| format!("{done} из {n}"));
        let title = if running.is_some() {
            "Отменить проверку"
        } else {
            "Проверить все серверы"
        };
        let t = self.hit(ui, d, ("ping-group", group), rect, Kind::Toggle, title);
        let a = Canvas { o: t.rect.center(), ..d.clone() };
        let w = rect.width() / d.k;
        let fill = if t.over() { YELLOW } else { d.c.plate };
        let ink = if t.over() {
            BLACK
        } else if running.is_some() {
            ORANGE
        } else {
            d.c.text
        };
        a.fill(t.rect, 12., fill);
        a.icon(if running.is_some() { Icon::Close } else { Icon::Bars }, -w / 2. + 15., 0., 15., ink, t.pose.angle);
        a.label(9., 0., &label, ((w - 32.) / (label.chars().count() as f32 * 0.58)).min(12.5) / d.font, ink, CC);
        self.tooltip(&t, format!("{title} · {n}, включая скрытые\n{}", context_label(v, role)));
        if t.clicked() {
            if running.is_some() {
                self.cancel_check()
            } else {
                let ids = v.rows.iter().filter(|r| r.subscription.unwrap_or(0) == group).map(|r| r.id).collect();
                self.start_check(v, ids, role, Some(group))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use zzzvpn_core::probe::Progress;
    fn view() -> View {
        let rows = (1..=421)
            .map(|id| Row {
                id,
                version: id,
                name: if id % 5 == 1 {
                    "DE Один и тот же узел".into()
                } else {
                    "Без страны".into()
                },
                subscription: None,
                is_selected: id == 3,
                details: zzzvpn_core::server::Details {
                    protocol: "VLESS",
                    port: Some(443),
                    transport: None,
                    protection: None,
                },
            })
            .collect();
        View { entry: Some(1), double: true, rows: Arc::new(rows), ..Default::default() }
    }
    #[test]
    fn one_group_all_ids_cancel_no_jump_no_cross_context() {
        let mut v = view();
        let mut state = Checks::default();
        let ids = (1..=420).collect::<Vec<_>>();
        let token = state.begin(&v, &ids, Role::Exit(1), Some(0)).unwrap();
        assert_eq!(state.group(0), Some((0, 420)));
        assert!(state.begin(&v, &[421], Role::Exit(1), None).is_none());
        let at = now();
        v.status.measurement = Some(Progress {
            token,
            done: vec![(3, Outcome::Measured(45), at), (4, Outcome::Timeout, at), (421, Outcome::Measured(12), at)],
            ..Default::default()
        });
        assert_eq!(state.tick(&v, true), None);
        assert_eq!(state.group(0), Some((2, 420)));
        assert_eq!(state.generation, 0);
        let sample = state.at(&v, &v.rows[2], Role::Exit(1)).unwrap();
        assert_eq!(sample.ms(at), Some(45));
        assert_eq!(sample.ms(at + AGE + 1), None);
        assert_eq!(state.at(&v, &v.rows[3], Role::Exit(1)).unwrap().ms(at), None);
        assert!(state.at(&v, &v.rows[2], Role::Exit(2)).is_none());
        assert!(state.at(&v, &v.rows[2], Role::Entry(1)).is_none());
        assert!(state.at(&v, &v.rows[2], Role::Single).is_none());
        assert!(state.at(&v, &v.rows[420], Role::Exit(1)).is_none());
        assert_eq!(state.finish(Outcome::Cancelled), Some(token));
        v.status.measurement.as_mut().unwrap().done.push((5, Outcome::Measured(13), at));
        state.tick(&v, true);
        assert_eq!(state.generation, 0);
        assert_eq!(state.at(&v, &v.rows[4], Role::Exit(1)).unwrap().outcome, Outcome::Cancelled);
        state.tick(&v, false);
        assert_eq!(state.generation, 1);
        assert_eq!(v.selected().unwrap().id, 3);
        assert_eq!(v.entry, Some(1));
    }
    #[test]
    fn generation_key_excludes_replaced_or_deleted_nodes_and_new_route() {
        for mutation in 0..5 {
            let mut v = view();
            let mut checks = Checks::default();
            let token = checks.begin(&v, &[3], Role::Exit(1), None).unwrap();
            v.revision += 1;
            match mutation {
                0 => v.entry = Some(2),
                1 => Arc::make_mut(&mut v.rows)[0].version += 30,
                2 => Arc::make_mut(&mut v.rows)[2].version += 30,
                3 => {
                    Arc::make_mut(&mut v.rows).remove(2);
                }
                _ => v.mode = Mode::Proxy,
            }
            v.status.measurement =
                Some(Progress { token, done: vec![(3, Outcome::Measured(44), now())], finished: true, error: None });
            assert_eq!(checks.tick(&v, false), Some(token));
            assert!(checks.samples.is_empty());
        }
    }
    #[test]
    fn large_subscription_is_split_without_losing_hidden_rows_or_accepting_old_replies() {
        let mut v = view();
        let mut expanded = Vec::new();
        for n in 1..=2411u64 {
            let mut row = v.rows[0].clone();
            row.id = n;
            row.version = n;
            expanded.push(row);
        }
        v.rows = Arc::new(expanded);
        let mut state = Checks::default();
        let ids = (1..=2411).collect::<Vec<_>>();
        state.begin(&v, &ids, Role::Single, Some(0)).unwrap();
        let mut sent = Vec::new();
        let mut prior = 0;
        while let Some(Action::Measure(token, role, group)) = state.take_request() {
            assert_eq!(role, Role::Single);
            assert!(token > prior && group.len() <= CHUNK);
            state.tick(&v, false);
            assert!(state.running.is_some());
            v.status.measurement = Some(Progress {
                token,
                finished: true,
                error: None,
                done: group.iter().map(|&id| (id, Outcome::Measured(11), now())).collect(),
            });
            sent.extend(group);
            prior = token;
            state.tick(&v, false);
        }
        assert_eq!(sent, ids);
        assert_eq!(prior, 5);
        assert_eq!(state.samples.len(), 2411);
        assert_eq!(state.generation, 1);
        assert!(!state.has_run());
    }
}
