//! Виртуализация по группам. В кадре создаются только видимые строки и заголовки.
#[cfg(test)]
use crate::controller::Row;
use crate::{
    art::{Canvas, LC},
    audio::Cue,
    controller::{Action, Group, View},
    home::place,
    order::ListMode,
    window::Window,
};
use eframe::egui::*;
use std::{collections::HashMap, sync::Arc, time::SystemTime};
use zzzvpn_core::{
    profile::Id as KeyId,
    subscription::{Client, Metadata},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hop {
    Entry,
    Exit,
}
#[derive(Default)]
pub struct Directory {
    pub client: Client,
    pub alias: String,
    pub queries: [String; 5],
    pub filter_first: bool,
    by_country: [bool; 5],
    pub opened: [Option<&'static str>; 5],
    pub revealed: Option<zeroize::Zeroizing<String>>,
    pub pending_reveal: Option<std::sync::mpsc::Receiver<zeroize::Zeroizing<String>>>,
    pub scroll_top: [bool; 5],
    pub drag: Option<KeyId>,
    pub next_scroll: Option<f32>,
    duplicate_names: std::collections::BTreeSet<KeyId>,
    cache: Option<Cache>,
}
struct Cache {
    query: String,
    scope: usize,
    order: crate::order::Order,
    role: zzzvpn_core::probe::Role,
    generation: u64,
    expire_check: u64,
    revision: u64,
    blocks: Arc<Vec<Block>>,
}
pub(crate) struct Block {
    pub key: KeyId,
    pub owner: Option<usize>,
    pub rows: Vec<usize>,
    pub total: usize,
}
impl Directory {
    pub fn hide_sensitive(&mut self) {
        self.revealed = None;
        self.pending_reveal = None;
    }
    pub fn countries(&self, scope: usize) -> bool {
        self.by_country[scope]
    }
    pub fn clear_search(&mut self, scope: usize) -> bool {
        let present = !self.queries[scope].is_empty();
        self.queries[scope].clear();
        self.scroll_top[scope] = true;
        present
    }
    pub fn change_list(&mut self, scope: usize) {
        self.by_country[scope] = !self.by_country[scope];
        self.opened[scope] = None;
        self.scroll_top[scope] = true;
    }
    pub fn needs_source(&self, id: KeyId) -> bool {
        self.duplicate_names.contains(&id)
    }
    pub fn invalidate(&mut self) {
        self.cache = None;
    }
    pub(crate) fn index(&mut self, v: &View, query: &str, mode: ListMode<'_>) -> Arc<Vec<Block>> {
        let stars = mode.scope == 1;
        let time = now();
        let query = zzzvpn_core::country::flags_to_codes(query).to_lowercase();
        if let Some(cache) = &self.cache
            && cache.query == query
            && cache.scope == mode.scope
            && cache.order == *mode.order
            && cache.role == mode.role
            && cache.generation == mode.checks.generation
            && (cache.expire_check > time || mode.pressed || mode.checks.has_run())
            && cache.revision == v.revision
        {
            return cache.blocks.clone();
        }
        // Detect duplicates once per indexed result, never scan the directory
        // for every visible node in every animation frame.
        self.duplicate_names.clear();
        let mut names = HashMap::with_capacity(v.rows.len());
        for r in v.rows.iter() {
            if let Some(previous) = names.insert(&r.name, r.id) {
                self.duplicate_names.insert(previous);
                self.duplicate_names.insert(r.id);
            }
        }
        let mut blocks: Vec<_> = v
            .groups
            .iter()
            .enumerate()
            .map(|(i, g)| Block { key: g.id, owner: Some(i), rows: vec![], total: 0 })
            .collect();
        blocks.push(Block { key: 0, owner: None, rows: vec![], total: 0 });
        let indexes: HashMap<_, _> = blocks.iter().enumerate().map(|(i, b)| (b.key, i)).collect();
        let match_group: Vec<_> = blocks
            .iter()
            .map(|b| {
                query.is_empty()
                    || zzzvpn_core::country::flags_to_codes(
                        b.owner.map_or(v.manual_title(), |i| v.groups[i].name.as_str()),
                    )
                    .to_lowercase()
                    .contains(&query)
            })
            .collect();
        for (i, row) in v.rows.iter().enumerate() {
            let Some(&j) = indexes.get(&row.subscription.unwrap_or(0)) else {
                continue;
            };
            blocks[j].total += 1;
            if !mode.accept(row, v) {
                continue;
            }
            if match_group[j]
                || row.name.to_lowercase().contains(&query)
                || row.country.eq_ignore_ascii_case(&query)
                || zzzvpn_core::country::flags_to_codes(&row.name).to_lowercase().contains(&query)
                || place(row, v).1.to_lowercase().contains(&query)
                || row.details.protocol.to_lowercase().contains(&query)
            {
                blocks[j].rows.push(i);
            }
        }
        blocks.retain(|b| {
            !b.rows.is_empty()
                || (!stars
                    && b.total == 0
                    && b.owner.is_some()
                    && match_group[indexes[&b.key]]
                    && !mode.order.only
                    && mode.order.country.is_none())
        });
        for b in &mut blocks {
            mode.sort(&mut b.rows, v);
        }
        let blocks = Arc::new(blocks);
        self.cache = Some(Cache {
            query,
            scope: mode.scope,
            role: mode.role,
            order: mode.order.clone(),
            generation: mode.checks.generation,
            expire_check: if matches!(mode.order.sort, crate::order::Sort::Fast | crate::order::Sort::Slow) {
                time + 1
            } else {
                u64::MAX
            },
            revision: v.revision,
            blocks: blocks.clone(),
        });
        blocks
    }
}
fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs()
}
pub fn local(ts: u64, clock: bool) -> String {
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx},
    };
    let Some(ticks) = ts.checked_add(11644473600).and_then(|v| v.checked_mul(10_000_000)) else { return "—".into() };
    let raw = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut utc = SYSTEMTIME::default();
    let mut t = SYSTEMTIME::default();
    if ts == 0
        || unsafe {
            FileTimeToSystemTime(&raw, &mut utc) == 0
                || SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut t) == 0
        }
    {
        return "—".into();
    }
    let months = [
        "января",
        "февраля",
        "марта",
        "апреля",
        "мая",
        "июня",
        "июля",
        "августа",
        "сентября",
        "октября",
        "ноября",
        "декабря",
    ];
    let mut date = format!("{} {} {}", t.wDay, months[t.wMonth as usize - 1], t.wYear);
    if clock {
        date.push_str(&format!(" в {:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond));
    }
    date
}
fn amount(n: u64) -> String {
    wide_amount(u128::from(n))
}
fn wide_amount(n: u128) -> String {
    let mut x = n as f64;
    for u in ["Б", "КБ", "МБ", "ГБ", "ТБ", "ПБ", "ЭБ"] {
        if x < 1000. || u == "ЭБ" {
            return if x.fract() < 0.05 { format!("{x:.0} {u}") } else { format!("{x:.1} {u}").replace('.', ",") };
        }
        x /= 1000.;
    }
    unreachable!()
}
fn days(n: u64) -> &'static str {
    match (n % 100, n % 10) {
        (11..=14, _) => "дней",
        (_, 1) => "день",
        (_, 2..=4) => "дня",
        _ => "дней",
    }
}
pub(crate) fn deadline(info: &Metadata, now: u64) -> (String, String) {
    let Some(end) = info.expire.filter(|&t| t > 0) else { return ("Срок не указан".into(), String::new()) };
    let remaining = end.saturating_sub(now);
    let status = if remaining == 0 {
        "Подписка истекла".into()
    } else if remaining < 3600 {
        format!("Осталось {} мин", remaining.div_ceil(60))
    } else if remaining < 86400 {
        format!("Осталось {} ч", remaining.div_ceil(3600))
    } else {
        let n = remaining.div_ceil(86400);
        format!("Осталось {n} {}", days(n))
    };
    (format!("До {}", local(end, false)), status)
}
pub(crate) fn quota(m: &Metadata) -> (String, String, Option<f32>) {
    let usage = match (m.used(), m.upload, m.download) {
        (Some(t), _, _) => amount(t),
        (_, Some(up), Some(down)) => wide_amount(u128::from(up) + u128::from(down)),
        (_, Some(t), _) => format!("Отдано {}", amount(t)),
        (_, _, Some(t)) => format!("Скачано {}", amount(t)),
        _ => "Нет данных о расходе".to_string(),
    };
    let Some(limit) = m.total.filter(|&n| n > 0) else { return (usage, "Лимит не указан".into(), None) };
    let total = amount(limit);
    let used = m.upload.unwrap_or_default() as u128 + m.download.unwrap_or_default() as u128;
    let percent = used as f64 * 100. / limit as f64;
    let progress = (m.upload.is_some() || m.download.is_some()).then_some((percent / 100.) as f32);
    let below = if m.exhausted() {
        "Лимит исчерпан · Осталось 0 Б".into()
    } else if let Some(left) = m.left() {
        format!("Осталось {}", amount(left))
    } else {
        "Неполные данные".into()
    };
    (format!("{usage} из {total}"), below, progress)
}
pub(crate) fn insertion(slots: &[(KeyId, f32)], y: f32, scale: f32) -> (Option<KeyId>, f32) {
    slots
        .iter()
        .find(|(id, top)| *id == 0 || y < top + 46. * scale)
        .or_else(|| slots.last())
        .map_or((None, y), |&(id, top)| ((id != 0).then_some(id), top))
}
impl Window {
    pub fn client_picker(&mut self, ui: &Ui, d: &Canvas, x: f32, y: f32, width: f32) {
        d.label(x, y + 5., "Представляться как", 14., d.c.muted, LC);
        let half = (width - 12.) / 2.;
        for (i, client) in [Client::Standard, Client::Happ].into_iter().enumerate() {
            if self.button(
                ui,
                d,
                ("provider-ua", i),
                d.rect(x + i as f32 * (half + 12.), y + 24., half, 35.),
                client.label(),
                self.directory.client == client,
            ) {
                self.directory.client = client;
                self.audio.play(Cue::Tab);
            }
        }
    }
    pub(crate) fn apply_group(&mut self, g: &Group, refresh: bool) {
        let value = self.directory.alias.trim();
        let name = if value.is_empty() {
            None
        } else if let Some(n) = zzzvpn_core::subscription::safe_title(value) {
            Some(n)
        } else {
            self.notify("Укажите название без ссылок и секретных данных.", true);
            return;
        };
        self.send(Action::Rename(g.id, name));
        if refresh {
            self.send(Action::Refresh(g.id, Some(self.directory.client)));
        } else if g.client != self.directory.client {
            self.send(Action::Client(g.id, self.directory.client));
        }
        self.dismiss();
    }
    pub fn login_settings(&mut self, ui: &Ui, d: &Canvas, v: &View) {
        let mut a = d.clone();
        a.font = a.font.min(1.05);
        let d = &a;
        let (x, width) = (0., 376.);
        let show = self.switch(ui, d, (x, 21., width), "Запускать ZZZvpn при входе", self.settings.launch_at_login);
        let connect = self.switch(ui, d, (x, 73., width), "Восстанавливать маршрут", self.settings.connect_at_login);
        if (show, connect) != (self.settings.launch_at_login, self.settings.connect_at_login) {
            let mut candidate = self.settings.clone();
            candidate.launch_at_login = show;
            candidate.connect_at_login = connect;
            if !crate::OFFLINE && crate::login::register(show || connect).is_err() {
                self.notify("Автозапуск доступен только в установленном ZZZvpn. Проверьте права пользователя.", true);
            } else if candidate.save(crate::OFFLINE).is_err() {
                if !crate::OFFLINE {
                    let _ = crate::login::register(self.settings.launch_at_login || self.settings.connect_at_login);
                }
                self.notify("Не удалось сохранить параметры входа", true);
            } else {
                self.settings = candidate;
            }
        }
        let outcome = match (self.settings.launch_at_login, self.settings.connect_at_login) {
            (false, false) => "Клиент не запустится автоматически.",
            (true, false) => "Откроется окно без подключения.",
            (false, true) => "Клиент запустится в трее и подключится.",
            (true, true) => "Откроется окно и начнётся подключение.",
        };
        d.line((x, 106.), (x + width, 106.), 1., d.c.edge);
        d.title(x, 138., "При следующем входе", 17., d.c.text, LC);
        d.wrap(x, 160., width, outcome, 15., d.c.muted);
        d.label(
            x,
            215.,
            if v.double {
                "Маршрут   /   Вход → Выход"
            } else {
                "Маршрут   /   Один сервер"
            },
            14.,
            d.c.muted,
            LC,
        );
        d.wrap(
            x,
            242.,
            width,
            if crate::OFFLINE {
                "Проверка без изменений в Windows."
            } else {
                "Параметры относятся только к текущей учётной записи Windows."
            },
            14.,
            d.c.text,
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn insertion_slots_never_target_manual_entries() {
        let list = [(10, 252.), (20, 360.), (30, 525.), (0, 638.)];
        assert_eq!(insertion(&list, 245., 1.).0, Some(10));
        assert_eq!(insertion(&list, 330., 1.).0, Some(20));
        assert_eq!(insertion(&list, 690., 1.).0, None);
        assert_eq!(insertion(&list, 728., 0.7).1, 638.);
    }
    #[test]
    fn missing_fields_are_not_invented() {
        let mut m = Metadata::default();
        assert_eq!(quota(&m).1, "Лимит не указан");
        assert_eq!(deadline(&m, 5).0, "Срок не указан");
        m.download = Some(12);
        m.total = Some(20);
        assert_eq!(quota(&m).1, "Неполные данные");
        m.upload = Some(13);
        assert!(quota(&m).1.contains("исчерпан"));
        assert_eq!(quota(&m).2, Some(1.25));
        m.download = Some(u64::MAX);
        m.upload = Some(u64::MAX);
        m.total = Some(u64::MAX);
        assert!(quota(&m).0.starts_with("36,9 ЭБ"));
        assert_eq!(quota(&m).2, Some(2.));
        m.expire = Some(4);
        assert_eq!(deadline(&m, 5).1, "Подписка истекла");
        m.expire = Some(5 + 14 * 86400);
        assert_eq!(deadline(&m, 5).1, "Осталось 14 дней");
    }
}

#[test]
fn large_directory_cache_is_scoped_by_search_and_source() {
    let mut v = View::default();
    let mut rows = Vec::new();
    for i in 1..=20000 {
        rows.push(Row {
            country: "DE",
            hop: Default::default(),
            version: i,
            id: i,
            name: format!("DE Узел {i}"),
            subscription: None,
            is_selected: false,
            details: zzzvpn_core::server::Details {
                protocol: "VLESS",
                port: Some(443),
                transport: None,
                protection: None,
            },
        });
    }
    v.rows = Arc::new(rows);
    let mut directory = Directory::default();
    let stars = std::collections::BTreeSet::from([8123]);
    let checks = crate::checks::Checks::default();
    let order = crate::order::Order::default();
    let list = |scope| ListMode {
        scope,
        role: Default::default(),
        favorites: &stars,
        checks: &checks,
        order: &order,
        pressed: false,
    };
    let first = directory.index(&v, "", list(0));
    assert_eq!(first[0].rows.len(), 20000);
    assert!(Arc::ptr_eq(&first, &directory.index(&v, "", list(0))));
    assert_eq!(directory.index(&v, "узел 20000", list(0))[0].rows.len(), 1);
    assert_eq!(directory.index(&v, "мои серверы", list(1))[0].rows, vec![8122]);
}

#[test]
fn filters_keep_provider_order_and_restore_source_sequence_independently() {
    use crate::{
        checks::Checks,
        order::{Order, Sort},
    };
    use std::{collections::BTreeSet, time::SystemTime};
    let mut v = View::default();
    let group = |id| Group {
        id,
        name: "Каталог".into(),
        client: Client::Standard,
        updated: Some(SystemTime::UNIX_EPOCH),
        info: Default::default(),
        alias: None,
        failed: false,
        loading: false,
    };
    v.groups = vec![group(202), group(101)];
    let row = |id, sub, name: &str| Row {
        id,
        version: id,
        name: name.into(),
        country: zzzvpn_core::country::code(name).unwrap_or(""),
        hop: Default::default(),
        subscription: sub,
        is_selected: id == 3,
        details: zzzvpn_core::server::Details { protocol: "VLESS", port: Some(443), transport: None, protection: None },
    };
    v.rows = Arc::new(vec![
        row(1, Some(101), "NL Дубль"),
        row(2, Some(202), "NL Дубль"),
        row(3, Some(202), "DE А"),
        row(4, Some(202), "DE Б"),
        row(5, Some(202), "Неизвестный"),
        row(6, Some(101), "DE В"),
        row(7, None, "DE Ручной"),
    ]);
    let stars = BTreeSet::from([1, 4, 7]);
    let checks = Checks::default();
    let mut directory = Directory::default();
    let mut result = |order: &Order, scope, query: &str| {
        let blocks = directory.index(
            &v,
            query,
            ListMode { scope, role: Default::default(), favorites: &stars, order, checks: &checks, pressed: false },
        );
        blocks.iter().map(|g| (g.key, g.rows.iter().map(|&i| v.rows[i].id).collect::<Vec<_>>())).collect::<Vec<_>>()
    };
    for scope in [0, 2, 3, 4] {
        let mut order = Order::default();
        assert_eq!(result(&order, scope, ""), vec![(202, vec![2, 3, 4, 5]), (101, vec![1, 6]), (0, vec![7])]);
        order.sort = Sort::Country;
        assert_eq!(result(&order, scope, "")[0], (202, vec![3, 4, 2, 5]));
        order.sort = Sort::Reverse;
        assert_eq!(result(&order, scope, "")[0], (202, vec![2, 3, 4, 5]));
        order.favorites_first = true;
        assert_eq!(result(&order, scope, "")[0], (202, vec![4, 2, 3, 5]));
        order.country = Some("DE".into());
        order.only = true;
        assert_eq!(result(&order, scope, "vless"), vec![(202, vec![4]), (0, vec![7])]);
        assert_eq!(result(&order, scope, "ручной"), vec![(0, vec![7])]);
        assert!(result(&order, scope, "NL").is_empty());
    }
    assert_eq!(result(&Order::default(), 1, ""), vec![(202, vec![4]), (101, vec![1]), (0, vec![7])]);
    assert_eq!(v.selected().unwrap().id, 3);
}

#[test]
fn saved_sort_modes_do_not_mix_entry_exit_or_general_lists() {
    use crate::order::Sort;
    let mut s = crate::settings::Settings::default();
    for (i, key) in [Sort::Fast, Sort::Original, Sort::Slow, Sort::Country, Sort::Reverse].into_iter().enumerate() {
        s.order[i].sort = key;
        s.order[i].favorites_first = i % 2 == 1;
        s.order[i].only = i % 2 == 0;
    }
    let r: crate::settings::Settings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    assert!(r.order == s.order);
}

#[test]
fn every_list_starts_with_subscription_groups() {
    let mut directory = Directory::default();
    for scope in 0..5 {
        assert!(!directory.countries(scope));
        directory.change_list(scope);
        assert!(directory.countries(scope));
        assert_eq!((0..5).filter(|&i| directory.countries(i)).count(), 1);
        directory.change_list(scope);
        assert!(!directory.countries(scope));
    }
}
