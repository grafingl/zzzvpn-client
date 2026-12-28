//! Список серверов и подписок пользователя.

use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::Mode;
use crate::server::{Route, RouteError, Server};
use crate::subscription::{Client, Feed, Metadata};
use std::collections::{HashMap, HashSet};

pub type Id = u64;

pub fn move_before<T>(items: &mut [T], key: impl Fn(&T) -> Id, id: Id, before: Option<Id>) -> bool {
    let Some(from) = items.iter().position(|v| key(v) == id) else { return false };
    let slot = if let Some(anchor) = before {
        let Some(i) = items.iter().position(|v| key(v) == anchor) else { return false };
        i
    } else {
        items.len()
    };
    if from < slot && slot > from + 1 {
        items[from..slot].rotate_left(1);
    } else if slot < from {
        items[slot..=from].rotate_right(1);
    } else {
        return false;
    }
    true
}

/// Через сколько повторить обновление подписки, если оно не удалось.
const RETRY: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: Id,
    pub server: Server,
    pub subscription: Option<Id>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subscription {
    pub id: Id,
    pub url: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub client: Client,
    #[serde(default)]
    pub info: Metadata,
    #[serde(default)]
    pub updated: Option<SystemTime>,
    #[serde(default)]
    pub failed: bool,
    #[serde(default)]
    removed_nodes: Vec<(String, String, String)>,
    #[serde(default)]
    removed_copies: Vec<[u8; 32]>,
    interval: Duration,
    next_update: SystemTime,
}

fn fingerprint(server: &Server) -> [u8; 32] {
    Sha256::digest(serde_json::to_vec(server.options()).expect("validated JSON")).into()
}
impl Subscription {
    pub fn title(&self) -> String {
        self.alias.clone().or_else(|| self.info.title.clone()).unwrap_or_else(|| format!("Подписка №{}", self.id))
    }
}
impl Default for Profile {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            bypass_lan: true,
            selected: None,
            entry: None,
            double: false,
            entries: vec![],
            subscriptions: vec![],
            last_id: 0,
            routing: Default::default(),
            device: Default::default(),
        }
    }
}
#[test]
fn fresh_profile_has_no_route_or_subscriptions() {
    let p = Profile::default();
    assert!(p.bypass_lan && !p.double && p.entry.is_none());
    assert!(p.entries().is_empty() && p.subscriptions().is_empty() && p.route().is_err());
    assert_eq!(serde_json::from_slice::<Profile>(&serde_json::to_vec(&p).unwrap()).unwrap(), p);
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    #[serde(default)]
    pub device: crate::device::Library,
    #[serde(default)]
    pub routing: crate::routing::Library,
    pub mode: Mode,
    #[serde(default = "crate::config::default_lan")]
    pub bypass_lan: bool,
    selected: Option<Id>,
    #[serde(default)]
    pub entry: Option<Id>,
    #[serde(default)]
    pub double: bool,
    entries: Vec<Entry>,
    subscriptions: Vec<Subscription>,
    last_id: Id,
}

impl Profile {
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn subscriptions(&self) -> &[Subscription] {
        &self.subscriptions
    }

    pub fn selected(&self) -> Option<&Entry> {
        self.entries.iter().find(|entry| Some(entry.id) == self.selected)
    }

    pub fn get(&self, id: Id) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }
    pub fn route(&self) -> Result<Route, RouteError> {
        let exit = self.selected().ok_or(RouteError::MissingExit)?;
        if !self.double {
            return Ok(Route::single(exit.server.clone()));
        }
        let entry = self.entry.and_then(|id| self.get(id)).ok_or(RouteError::MissingEntry)?;
        Route::double(entry.server.clone(), exit.server.clone())
    }
    pub fn set_pair(&mut self, a: Id, b: Id) -> Result<(), RouteError> {
        let entry = self.get(a).ok_or(RouteError::MissingEntry)?;
        let exit = self.get(b).ok_or(RouteError::MissingExit)?;
        Route::double(entry.server.clone(), exit.server.clone())?;
        self.double = true;
        self.entry = Some(a);
        self.selected = Some(b);
        Ok(())
    }
    /// Move only the subscription record. Entry IDs, row order and hops are unchanged.
    pub fn move_subscription(&mut self, id: Id, before: Option<Id>) -> bool {
        move_before(&mut self.subscriptions, |s| s.id, id, before)
    }
    pub fn rename(&mut self, id: Id, title: Option<String>) {
        if let Some(sub) = self.subscriptions.iter_mut().find(|s| s.id == id) {
            sub.alias = title.as_deref().and_then(crate::subscription::safe_title);
        }
    }
    pub fn set_client(&mut self, id: Id, client: Client) {
        if let Some(sub) = self.subscriptions.iter_mut().find(|s| s.id == id) {
            sub.client = client;
        }
    }
    pub fn select(&mut self, id: Id) {
        if self.entries.iter().any(|entry| entry.id == id) {
            self.selected = Some(id);
        }
    }

    /// Добавляет серверы и выбирает первый из них. Уже добавленный сервер не дублируется.
    pub fn add_servers(&mut self, servers: Vec<Server>) {
        let mut first = None;
        for server in servers {
            let known = self
                .entries
                .iter()
                .find(|entry| entry.subscription.is_none() && entry.server == server)
                .map(|entry| entry.id);
            let id = known.unwrap_or_else(|| self.push(server, None));
            first = first.or(Some(id));
        }
        if !self.double {
            self.selected = first.or(self.selected);
        }
    }

    pub fn add_subscription(&mut self, url: String, servers: Vec<Server>, interval: Duration, now: SystemTime) {
        self.apply_feed(url, Feed { servers, interval, info: Metadata::default() }, Client::Standard, now);
    }
    pub fn apply_feed(&mut self, url: String, feed: Feed, client: Client, now: SystemTime) -> Id {
        let first_import = self.entries.is_empty() && self.subscriptions.is_empty() && !self.double;
        let id = match self.subscriptions.iter().find(|s| s.url == url) {
            Some(s) => s.id,
            None => {
                let id = self.next_id();
                self.subscriptions.push(Subscription {
                    id,
                    url,
                    interval: feed.interval,
                    next_update: now,
                    removed_nodes: vec![],
                    removed_copies: vec![],
                    alias: None,
                    info: Metadata::default(),
                    client,
                    updated: None,
                    failed: false,
                });
                id
            }
        };
        self.set_client(id, client);
        self.accept(id, feed, now);
        if first_import {
            self.selected = self.entries.first().map(|e| e.id);
        }
        id
    }
    pub fn accept(&mut self, id: Id, feed: Feed, now: SystemTime) {
        if let Some(s) = self.subscriptions.iter_mut().find(|s| s.id == id) {
            s.info = feed.info;
        }
        self.update_subscription(id, feed.servers, feed.interval, now);
    }

    /// Match by exact options first, then by a unique address/port and protocol.
    /// Ambiguous records deliberately receive fresh IDs. No name-based fallback.
    pub fn update_subscription(&mut self, id: Id, servers: Vec<Server>, interval: Duration, now: SystemTime) {
        let Some(sub) = self.subscriptions.iter_mut().find(|s| s.id == id) else { return };
        sub.interval = interval;
        sub.next_update = now + interval;
        sub.updated = Some(now);
        sub.failed = false;
        let removed: HashSet<_> = sub.removed_nodes.iter().cloned().collect();
        let endpoints = |s: &Server| {
            let (h, p) = s.endpoint();
            (h, p, s.details().protocol.to_string())
        };
        let mut copies = HashMap::<[u8; 32], usize>::new();
        for digest in &sub.removed_copies {
            *copies.entry(*digest).or_default() += 1;
        }
        let servers: Vec<_> = servers
            .into_iter()
            .filter(|s| {
                if !copies.is_empty()
                    && let Some(n) = copies.get_mut(&fingerprint(s))
                    && *n > 0
                {
                    *n -= 1;
                    return false;
                }
                true
            })
            .filter(|s| !removed.contains(&endpoints(s)))
            .collect();
        let position = self.entries.iter().position(|e| e.subscription == Some(id));
        let (old, mut kept): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.entries).into_iter().partition(|e| e.subscription == Some(id));
        let mut assigned = vec![None; servers.len()];
        let mut available = vec![true; old.len()];
        for exact in [true, false] {
            let key = |s: &Server| {
                if exact {
                    serde_json::to_string(s.options()).expect("JSON object")
                } else {
                    serde_json::to_string(&endpoints(s)).unwrap()
                }
            };
            let mut candidates = HashMap::<String, Option<usize>>::new();
            let mut unique = HashMap::<String, Option<usize>>::new();
            for (i, e) in old.iter().enumerate().filter(|(i, _)| available[*i]) {
                candidates.entry(key(&e.server)).and_modify(|v| *v = None).or_insert(Some(i));
            }
            for (i, s) in servers.iter().enumerate().filter(|(i, _)| assigned[*i].is_none()) {
                unique.entry(key(s)).and_modify(|v| *v = None).or_insert(Some(i));
            }
            for (key, index) in unique {
                if let Some(i) = index
                    && let Some(Some(j)) = candidates.get(&key)
                {
                    assigned[i] = Some(old[*j].id);
                    available[*j] = false;
                }
            }
        }
        let fresh = servers
            .into_iter()
            .zip(assigned)
            .map(|(server, known)| Entry {
                id: known.unwrap_or_else(|| self.next_id()),
                server,
                subscription: Some(id),
            })
            .collect::<Vec<_>>();
        let position = position.unwrap_or(kept.len()).min(kept.len());
        kept.splice(position..position, fresh);
        self.entries = kept;
        self.prune_selection();
    }

    fn prune_selection(&mut self) {
        if self.selected().is_none() {
            self.selected = None;
        }
        if self.entry.is_some_and(|id| self.get(id).is_none()) {
            self.entry = None;
        }
    }
    /// Обновление не удалось: прежний список остаётся, попытка повторится позже.
    pub fn postpone_update(&mut self, id: Id, now: SystemTime) {
        if let Some(subscription) = self.subscriptions.iter_mut().find(|subscription| subscription.id == id) {
            subscription.next_update = now + RETRY.min(subscription.interval);
            subscription.failed = true;
        }
    }

    /// Подписки, которые пора обновить. Если часы перевели назад, обновление не откладывается надолго.
    pub fn due_subscriptions(&self, now: SystemTime) -> Vec<(Id, String)> {
        self.subscriptions
            .iter()
            .filter(|subscription| {
                subscription
                    .next_update
                    .duration_since(now)
                    .map_or(true, |left| left.is_zero() || left > subscription.interval)
            })
            .map(|subscription| (subscription.id, subscription.url.clone()))
            .collect()
    }

    pub fn remove_server(&mut self, id: Id) {
        let Some(index) = self.entries.iter().position(|entry| entry.id == id) else {
            return;
        };
        let entry = self.entries.remove(index);
        self.prune_selection();
        if let Some(s) = self.subscriptions.iter_mut().find(|s| Some(s.id) == entry.subscription) {
            let (h, p) = entry.server.endpoint();
            if self.entries.iter().any(|e| {
                e.subscription == entry.subscription
                    && e.server.same_node(&entry.server)
                    && e.server.details().protocol == entry.server.details().protocol
            }) {
                s.removed_copies.push(fingerprint(&entry.server));
            } else {
                s.removed_nodes.push((h, p, entry.server.details().protocol.to_string()));
            }
        }
    }
    pub fn remove_subscription(&mut self, id: Id) {
        self.subscriptions.retain(|s| s.id != id);
        self.entries.retain(|e| e.subscription != Some(id));
        self.prune_selection();
    }

    fn push(&mut self, server: Server, subscription: Option<Id>) -> Id {
        let id = self.next_id();
        self.entries.push(Entry { id, server, subscription });
        id
    }

    fn next_id(&mut self) -> Id {
        self.last_id += 1;
        self.last_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link;

    const DAY: Duration = Duration::from_secs(24 * 3600);
    const NOW: SystemTime = SystemTime::UNIX_EPOCH;
    const URL: &str = "https://example.com/TOKEN";

    fn servers(names: &[&str]) -> Vec<Server> {
        names.iter().map(|name| link::parse(&format!("hy2://p@{name}.example#{name}")).unwrap()).collect()
    }

    fn names(profile: &Profile) -> Vec<&str> {
        profile.entries().iter().map(|entry| entry.server.name()).collect()
    }

    fn selected(profile: &Profile) -> &str {
        profile.selected().map_or("", |entry| entry.server.name())
    }

    fn id(profile: &Profile, name: &str) -> Id {
        profile.entries().iter().find(|entry| entry.server.name() == name).unwrap().id
    }

    fn subscribed(names: &[&str]) -> Profile {
        let mut profile = Profile::default();
        profile.add_subscription(URL.into(), servers(names), DAY, NOW);
        profile
    }

    #[test]
    fn reorder_by_subscription_id_preserves_hops_and_rows() {
        let mut p = subscribed(&["a", "b"]);
        for name in ["c", "d"] {
            p.add_subscription(format!("https://{name}.invalid"), servers(&[name]), DAY, NOW);
        }
        let order = |x: &Profile| x.subscriptions.iter().map(|s| s.id).collect::<Vec<_>>();
        let [a, b, c]: [Id; 3] = order(&p).try_into().unwrap();
        p.set_pair(id(&p, "b"), id(&p, "d")).unwrap();
        let route = p.route().unwrap();
        let rows = p.entries.clone();
        assert!(p.move_subscription(c, Some(a)));
        assert_eq!(order(&p), [c, a, b]);
        assert!(p.move_subscription(c, Some(b)));
        p.rename(c, Some("Тест".into()));
        p.update_subscription(c, servers(&["d"]), DAY, NOW);
        let mut p: Profile = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(order(&p), [a, c, b]);
        assert!(!p.move_subscription(c, Some(9000)));
        assert_eq!(rows, p.entries);
        assert!(p.route().unwrap() == route);
        assert!(p.move_subscription(c, None));
        assert_eq!(order(&p), [a, b, c]);
    }

    #[test]
    fn new_server_becomes_selected() {
        let mut profile = Profile::default();
        profile.add_servers(servers(&["a", "b"]));
        assert_eq!(selected(&profile), "a");
        profile.add_servers(servers(&["c"]));
        assert_eq!(selected(&profile), "c");
        profile.add_servers(servers(&["b"]));
        assert_eq!((names(&profile), selected(&profile)), (vec!["a", "b", "c"], "b"));
    }

    #[test]
    fn update_keeps_selection_and_position() {
        let mut profile = subscribed(&["a", "b", "c"]);
        profile.add_servers(servers(&["mine"]));
        profile.select(id(&profile, "b"));
        let subscription = profile.subscriptions()[0].id;
        profile.update_subscription(subscription, servers(&["x", "b"]), DAY, NOW);
        assert_eq!((names(&profile), selected(&profile)), (vec!["x", "b", "mine"], "b"));
        profile.update_subscription(subscription, servers(&["y"]), DAY, NOW);
        assert_eq!((names(&profile), selected(&profile)), (vec!["y", "mine"], ""));
    }

    #[test]
    fn removed_server_does_not_return_after_update() {
        let mut profile = subscribed(&["a", "b"]);
        profile.remove_server(id(&profile, "a"));
        assert_eq!(selected(&profile), "");
        let subscription = profile.subscriptions()[0].id;
        profile.update_subscription(subscription, servers(&["a", "b", "c"]), DAY, NOW);
        assert_eq!(names(&profile), ["b", "c"]);
        profile.add_subscription(URL.into(), servers(&["a", "b"]), DAY, NOW);
        assert_eq!(names(&profile), ["b"]);
    }

    #[test]
    fn deleting_last_server_preserves_subscription_until_explicit_removal() {
        let mut profile = subscribed(&["a"]);
        profile.remove_server(id(&profile, "a"));
        assert!(profile.subscriptions().len() == 1 && profile.selected().is_none());

        let mut profile = subscribed(&["a", "b"]);
        profile.add_servers(servers(&["mine"]));
        profile.select(id(&profile, "a"));
        profile.remove_subscription(profile.subscriptions()[0].id);
        assert_eq!((names(&profile), selected(&profile)), (vec!["mine"], ""));
    }

    #[test]
    fn update_schedule() {
        let mut profile = subscribed(&["a"]);
        let subscription = profile.subscriptions()[0].id;
        assert!(profile.due_subscriptions(NOW + DAY / 2).is_empty());
        assert_eq!(profile.due_subscriptions(NOW + DAY), [(subscription, URL.to_owned())]);

        profile.postpone_update(subscription, NOW + DAY);
        assert!(profile.due_subscriptions(NOW + DAY).is_empty());
        assert_eq!(profile.due_subscriptions(NOW + DAY + RETRY).len(), 1);
        assert_eq!(names(&profile), ["a"]);
    }

    #[test]
    fn clock_moved_back() {
        let mut profile = Profile::default();
        profile.add_subscription(URL.into(), servers(&["a"]), DAY, NOW + DAY * 365);
        assert_eq!(profile.due_subscriptions(NOW).len(), 1);
    }

    #[test]
    fn survives_saving() {
        let mut profile = subscribed(&["a", "b"]);
        profile.mode = Mode::Proxy;
        let saved = serde_json::to_string(&profile).unwrap();
        assert_eq!(serde_json::from_str::<Profile>(&saved).unwrap(), profile);
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    fn server(host: &str, title: &str) -> Server {
        Server::new(
            title,
            serde_json::json!({"type":"socks5","server":host,"port":443,"udp":true}).as_object().unwrap().clone(),
        )
        .unwrap()
    }
    #[test]
    fn stable_groups_no_implicit_replacement() {
        let mut p = Profile::default();
        let now = SystemTime::UNIX_EPOCH;
        let day = Duration::from_secs(86400);
        let x = server("a.invalid", "Столица");
        let y = server("b.invalid", "Столица");
        let z = server("c.invalid", "Столица");
        p.add_subscription("a".into(), vec![x.clone(), y.clone()], day, now);
        p.add_subscription("b".into(), vec![z.clone()], day, now);
        let (a, b) = (p.subscriptions[0].id, p.subscriptions[1].id);
        let (in_id, out_id) = (p.entries[1].id, p.entries[2].id);
        p.set_pair(in_id, out_id).unwrap();
        p.rename(a, Some("Север".into()));
        p.set_client(a, Client::Happ);
        p.update_subscription(a, vec![server("b.invalid", "Переименован"), x.clone()], day, now);
        assert_eq!(p.get(in_id).unwrap().server.name(), "Переименован");
        assert_eq!(p.route().unwrap().first().endpoint(), y.endpoint());
        let mut p: Profile = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(p.route().unwrap().exit(), &z);
        assert_eq!(p.subscriptions[0].title(), "Север");
        assert_eq!(p.subscriptions[1].client, Client::Standard);
        p.postpone_update(a, now);
        assert!(p.subscriptions[0].failed);
        assert!(p.route().is_ok());
        p.rename(a, None);
        assert_eq!(p.subscriptions[0].title(), format!("Подписка №{a}"));
        p.update_subscription(a, vec![x, y.clone(), y], day, now);
        assert_eq!(p.route().unwrap_err(), RouteError::MissingEntry);
        assert_eq!(p.selected().unwrap().id, out_id);
        p.remove_subscription(b);
        assert_eq!(p.route().unwrap_err(), RouteError::MissingExit);
        assert_eq!(p.entries.len(), 3);
        assert_eq!(p.subscriptions.len(), 1);
    }
    #[test]
    fn remove_one_of_several_credentials_at_same_endpoint() {
        let mut p = Profile::default();
        let proxy = |path: &str| {
            Server::new(
                "Город",
                serde_json::json!({"type":"socks5","server":"one.invalid","port":443,"username":path})
                    .as_object()
                    .unwrap()
                    .clone(),
            )
            .unwrap()
        };
        let one = proxy("one");
        let two = proxy("two");
        let entries = vec![one, two.clone()];
        let now = SystemTime::UNIX_EPOCH;
        p.add_subscription("a".into(), entries.clone(), Duration::from_secs(3600), now);
        let source = p.subscriptions[0].id;
        let kept = p.entries[1].id;
        p.select(kept);
        p.remove_server(p.entries[0].id);
        p.update_subscription(source, entries, Duration::from_secs(3600), now);
        assert_eq!(p.entries.len(), 1);
        assert_eq!(p.selected().unwrap().id, kept);
        assert_eq!(p.entries[0].server, two);
    }
    #[test]
    fn alias_cannot_be_both_hops() {
        let a = server("A.invalid", "A");
        let alias = server("a.invalid.", "Alias");
        assert_eq!(Route::double(a, alias).unwrap_err(), RouteError::Same);
        let a = server("127.0.0.1", "A");
        assert_eq!(Route::double(a, server("::ffff:127.0.0.1", "Alias")).unwrap_err(), RouteError::Same);
    }
}
