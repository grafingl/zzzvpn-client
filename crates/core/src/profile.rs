//! Список серверов и подписок пользователя.

use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::config::Mode;
use crate::server::Server;

pub type Id = u64;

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
    interval: Duration,
    next_update: SystemTime,
    /// Серверы, которые пользователь удалил: обновление их не вернёт.
    removed: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub mode: Mode,
    selected: Option<Id>,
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

    pub fn select(&mut self, id: Id) {
        if self.entries.iter().any(|entry| entry.id == id) {
            self.selected = Some(id);
        }
    }

    /// Добавляет серверы и выбирает первый из них. Уже добавленный сервер не дублируется.
    pub fn add_servers(&mut self, servers: Vec<Server>) {
        let mut first = None;
        for server in servers {
            let known = self.entries.iter().find(|entry| entry.server == server).map(|entry| entry.id);
            let id = known.unwrap_or_else(|| self.push(server, None));
            first = first.or(Some(id));
        }
        self.selected = first.or(self.selected);
    }

    /// Добавляет подписку и выбирает её первый сервер. Повторное добавление обновляет
    /// существующую и возвращает удалённые из неё серверы.
    pub fn add_subscription(&mut self, url: String, servers: Vec<Server>, interval: Duration, now: SystemTime) {
        let id = match self.subscriptions.iter_mut().find(|known| known.url == url) {
            Some(known) => {
                known.removed.clear();
                known.id
            }
            None => {
                let id = self.next_id();
                self.subscriptions.push(Subscription { id, url, interval, next_update: now, removed: Vec::new() });
                id
            }
        };
        self.update_subscription(id, servers, interval, now);
        let first = self.entries.iter().find(|entry| entry.subscription == Some(id)).map(|entry| entry.id);
        self.selected = first.or(self.selected);
    }

    /// Заменяет серверы подписки. Серверы с прежними именами сохраняют выбор.
    pub fn update_subscription(&mut self, id: Id, servers: Vec<Server>, interval: Duration, now: SystemTime) {
        let Some(subscription) = self.subscriptions.iter_mut().find(|subscription| subscription.id == id) else {
            return;
        };
        subscription.interval = interval;
        subscription.next_update = now + interval;
        let removed = subscription.removed.clone();

        let position = self.entries.iter().position(|entry| entry.subscription == Some(id));
        let (mut old, mut kept): (Vec<Entry>, Vec<Entry>) =
            std::mem::take(&mut self.entries).into_iter().partition(|entry| entry.subscription == Some(id));
        let was_selected = old.iter().any(|entry| Some(entry.id) == self.selected);

        let mut fresh = Vec::new();
        for server in servers.into_iter().filter(|server| !removed.iter().any(|name| name == server.name())) {
            let same = old.iter().position(|entry| entry.server.name() == server.name());
            let entry_id = same.map(|index| old.remove(index).id).unwrap_or_else(|| self.next_id());
            fresh.push(Entry { id: entry_id, server, subscription: Some(id) });
        }
        if was_selected && fresh.iter().all(|entry| Some(entry.id) != self.selected) {
            self.selected = fresh.first().or(kept.first()).map(|entry| entry.id);
        }
        let position = position.unwrap_or(kept.len()).min(kept.len());
        kept.splice(position..position, fresh);
        self.entries = kept;
    }

    /// Обновление не удалось: прежний список остаётся, попытка повторится позже.
    pub fn postpone_update(&mut self, id: Id, now: SystemTime) {
        if let Some(subscription) = self.subscriptions.iter_mut().find(|subscription| subscription.id == id) {
            subscription.next_update = now + RETRY.min(subscription.interval);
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
        if self.selected == Some(id) {
            let next = self.entries.get(index).or(self.entries.last());
            self.selected = next.map(|entry| entry.id);
        }
        let Some(owner) = entry.subscription else {
            return;
        };
        if self.entries.iter().all(|entry| entry.subscription != Some(owner)) {
            self.subscriptions.retain(|subscription| subscription.id != owner);
        } else if let Some(subscription) = self.subscriptions.iter_mut().find(|subscription| subscription.id == owner) {
            subscription.removed.push(entry.server.name().to_owned());
        }
    }

    pub fn remove_subscription(&mut self, id: Id) {
        self.subscriptions.retain(|subscription| subscription.id != id);
        self.entries.retain(|entry| entry.subscription != Some(id));
        if self.selected().is_none() {
            self.selected = self.entries.first().map(|entry| entry.id);
        }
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
        assert_eq!((names(&profile), selected(&profile)), (vec!["y", "mine"], "y"));
    }

    #[test]
    fn removed_server_does_not_return_after_update() {
        let mut profile = subscribed(&["a", "b"]);
        profile.remove_server(id(&profile, "a"));
        assert_eq!(selected(&profile), "b");
        let subscription = profile.subscriptions()[0].id;
        profile.update_subscription(subscription, servers(&["a", "b", "c"]), DAY, NOW);
        assert_eq!(names(&profile), ["b", "c"]);
        profile.add_subscription(URL.into(), servers(&["a", "b"]), DAY, NOW);
        assert_eq!(names(&profile), ["a", "b"]);
    }

    #[test]
    fn subscription_disappears_with_its_servers() {
        let mut profile = subscribed(&["a"]);
        profile.remove_server(id(&profile, "a"));
        assert!(profile.subscriptions().is_empty() && profile.selected().is_none());

        let mut profile = subscribed(&["a", "b"]);
        profile.add_servers(servers(&["mine"]));
        profile.select(id(&profile, "a"));
        profile.remove_subscription(profile.subscriptions()[0].id);
        assert_eq!((names(&profile), selected(&profile)), (vec!["mine"], "mine"));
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
