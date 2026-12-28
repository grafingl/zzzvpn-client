//! Виртуализация по группам. В кадре создаются только видимые строки и заголовки.
use crate::{
    art::{CC, Canvas, Icon, LC, RC},
    audio::Cue,
    controller::{Action, Group, Row, View},
    home::place,
    order::ListMode,
    physics::Kind,
    theme::*,
    window::{Page, Popup, Window},
};
use eframe::egui::*;
use std::{collections::HashMap, sync::Arc, time::SystemTime};
use zzzvpn_core::{
    ipc::Phase,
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
    pub queries: [String; 4],
    pub drag: Option<KeyId>,
    next_scroll: Option<f32>,
    layout_scroll: [Option<(bool, f32)>; 5],
    hover: Option<(KeyId, std::time::Instant)>,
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
struct Block {
    key: KeyId,
    owner: Option<usize>,
    rows: Vec<usize>,
}
impl Directory {
    pub fn invalidate(&mut self) {
        self.cache = None;
    }
    fn index(&mut self, v: &View, query: &str, mode: ListMode<'_>) -> Arc<Vec<Block>> {
        let stars = mode.scope == 1;
        let time = now();
        let query = query.trim().to_lowercase();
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
        let mut blocks: Vec<_> =
            v.groups.iter().enumerate().map(|(i, g)| Block { key: g.id, owner: Some(i), rows: vec![] }).collect();
        blocks.push(Block { key: 0, owner: None, rows: vec![] });
        let indexes: HashMap<_, _> = blocks.iter().enumerate().map(|(i, b)| (b.key, i)).collect();
        let match_group: Vec<_> = blocks
            .iter()
            .map(|b| {
                query.is_empty()
                    || b.owner.map_or("Мои серверы", |i| v.groups[i].name.as_str()).to_lowercase().contains(&query)
            })
            .collect();
        for (i, row) in v.rows.iter().enumerate() {
            if !mode.accept(row, v) {
                continue;
            }
            let Some(&j) = indexes.get(&row.subscription.unwrap_or(0)) else {
                continue;
            };
            if match_group[j]
                || row.name.to_lowercase().contains(&query)
                || place(row, v).1.to_lowercase().contains(&query)
                || row.details.protocol.to_lowercase().contains(&query)
            {
                blocks[j].rows.push(i);
            }
        }
        blocks.retain(|b| {
            !b.rows.is_empty()
                || (!stars
                    && mode.scope == 0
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
fn timestamp(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs()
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
fn ellipsis(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        text.into()
    } else {
        text.chars().take(limit.saturating_sub(1)).collect::<String>() + "…"
    }
}

fn insertion(slots: &[(KeyId, f32)], y: f32, scale: f32) -> (Option<KeyId>, f32) {
    slots
        .iter()
        .find(|(id, top)| *id == 0 || y < top + 46. * scale)
        .or_else(|| slots.last())
        .map_or((None, y), |&(id, top)| ((id != 0).then_some(id), top))
}
impl Window {
    pub fn list(&mut self, ui: &mut Ui, d: &Canvas, v: &View, quick: bool) {
        let stars = !quick && self.page == Page::Stars;
        let scope = if quick {
            match self.popup {
                Some(Popup::Pick(Hop::Entry)) => 3,
                Some(Popup::Pick(Hop::Exit)) => 4,
                _ => 2,
            }
        } else {
            usize::from(stars)
        };
        let compact = scope != 0;
        let tall = self.settings.vertical;
        let height = ui.ctx().viewport_rect().height() / d.k;
        let (x, y, w, h) = if tall {
            let y = if quick { 228. } else { 278. };
            (24., y, 400., (height - y - 29.).max(122.))
        } else if quick {
            (233., 224., 655., 356.)
        } else {
            (175., 253., 835., 377.)
        };
        let role = crate::checks::list_role(v, self.popup);
        let (search_y, sw) = if tall {
            (y - 92., 239.)
        } else if quick {
            (148., w - 192.)
        } else {
            (176., 422.)
        };
        self.sort_button(ui, d, scope, d.rect(x + sw + 12., search_y, if tall { 145. } else { 170. }, 41.));
        let available = if self.checks.has_run() { w - 195. } else { w - 18. };
        if let Some(fixed) = role.fixed() {
            let name = v.rows.iter().find(|r| r.id == fixed).map_or("Выберите второй сервер", |row| row.name.as_str());
            let (action, label) = if matches!(role, zzzvpn_core::probe::Role::Entry(_)) {
                ("Вход A", "Выход B")
            } else {
                ("Выход B", "Вход A")
            };
            let caption = format!("Весь маршрут   /   {action}");
            d.title(x + 7., search_y + if tall { 55. } else { 58. }, caption, 13.2 / d.font, d.c.text, LC);
            let start = if tall { 7. } else { 205. };
            let detail = format!("{label}   ·   {name}");
            self.marquee(
                ui,
                d,
                ("route-caption", scope),
                (x + start, search_y + if tall { 76. } else { 58. }, available - start),
                &detail,
                12.7,
                d.c.muted,
                true,
                false,
            );
        } else {
            d.label(x + 7., search_y + 58., "Пинг  /  HTTPS через один узел", 13.1 / d.font, d.c.muted, LC);
        }
        if self.checks.has_run() {
            let text = format!("{} · Отмена", self.checks.progress());
            if self.button(
                ui,
                d,
                ("stop-checks", scope),
                d.rect(x + w - 179., search_y + if tall { 52. } else { 45. }, 161., if tall { 31. } else { 26. }),
                &text,
                false,
            ) {
                self.cancel_check();
            }
        }
        if tall && !quick {
            d.title(24., 148., self.page.name(), 22., d.c.text, LC);
            if self.button(ui, d, "add", d.rect(274., 126., 146., 40.), "+  Добавить", true) {
                self.open(Popup::Import);
            }
        } else if !quick {
            self.heading(
                d,
                if stars {
                    "Избранные узлы из всех источников"
                } else if v.double {
                    "Двойной VPN   /   Выбор строки меняет выход"
                } else {
                    "Подписки и личные серверы"
                },
            );
            if self.button(ui, d, "add", d.rect(786., 92., 220., 43.), "+   Добавить", true) {
                self.open(Popup::Import);
            }
        }
        d.plate(d.rect(x, search_y, sw, 41.), 20., d.c.plate, 2.);
        d.icon(Icon::Search, x + 25., search_y + 20., 17., d.c.muted, 0.);
        let q = if compact { &mut self.directory.queries[scope - 1] } else { &mut self.query };
        let edit = TextEdit::singleline(q)
            .id(ui.make_persistent_id(("filter", scope)))
            .frame(Frame::NONE)
            .font(FontId::proportional(15. * d.k * d.font))
            .hint_text(if tall {
                "Поиск"
            } else {
                "Подписка, страна, сервер или протокол"
            })
            .desired_width((sw - 105.) * d.k);
        let edited = ui.place(d.rect(x + 47., search_y + 9., sw - 101., 29.), edit);
        crate::edit::feedback(&mut self.audio, &edited);
        let nonempty = !q.is_empty();
        if nonempty
            && self.icon_button(
                ui,
                d,
                "clear-search",
                d.rect(x + sw - 39., search_y + 3., 34., 34.),
                Icon::Close,
                "Очистить поиск",
            )
        {
            if compact {
                self.directory.queries[scope - 1].clear();
            } else {
                self.query.clear();
            }
        }
        if !quick && !tall {
            let target = if stars { Page::Servers } else { Page::Stars };
            if self.button(
                ui,
                d,
                "fav-tab",
                d.rect(799., search_y, 207., 41.),
                if stars { "Все серверы" } else { "Избранное" },
                false,
            ) {
                self.navigate(target);
            }
        }
        let query = if compact { self.directory.queries[scope - 1].clone() } else { self.query.clone() };
        let narrow = !query.trim().is_empty();
        let blocks = self.directory.index(
            v,
            &query,
            ListMode {
                favorites: &self.settings.stars,
                scope,
                role,
                order: &self.settings.order[scope],
                checks: &self.checks,
                pressed: ui.input(|i| i.pointer.any_down()),
            },
        );
        let count: usize = blocks.iter().map(|b| b.rows.len()).sum();
        if blocks.is_empty() || quick && count == 0 {
            let shift = d.shift(if tall { -342. } else { 0. }, if tall { -25. } else { 0. });
            let d = &shift;
            d.icon(if stars { Icon::Star } else { Icon::Server }, 566., 335., 47., d.c.accent, 0.);
            d.title(
                566.,
                390.,
                if narrow {
                    "Ничего не найдено"
                } else if stars {
                    "Здесь пока нет серверов"
                } else {
                    "Нет доступных серверов"
                },
                22.,
                d.c.text,
                CC,
            );
            if self.button(
                ui,
                d,
                "empty-action",
                d.rect(456., 437., 220., 42.),
                if narrow {
                    "Очистить поиск"
                } else if self.settings.order[scope] != Default::default() {
                    "Сбросить фильтры"
                } else {
                    "Все серверы"
                },
                true,
            ) {
                if narrow {
                    if compact {
                        self.directory.queries[scope - 1].clear();
                    } else {
                        self.query.clear();
                    }
                } else if self.settings.order[scope] != Default::default() {
                    self.settings.order[scope] = Default::default();
                    self.directory.invalidate();
                } else {
                    self.navigate(Page::Servers);
                }
            }
            return;
        }
        let rect = d.rect(x - 7., y, w + 10., h);
        let mut area = ui.new_child(UiBuilder::new().id_salt(("directory", scope, narrow)).max_rect(rect));
        area.spacing_mut().item_spacing.y = 0.;
        let stride = if tall {
            97.
        } else if quick {
            62.
        } else {
            64.
        };
        let mut scroll = ScrollArea::vertical().id_salt(("groups", scope, narrow)).auto_shrink(false);
        if !compact
            && !narrow
            && let Some(y) = self.directory.next_scroll.take()
        {
            scroll = scroll.vertical_scroll_offset(y);
        }
        if let Some((was, offset)) = self.directory.layout_scroll[scope]
            && was != tall
        {
            let ratio = if tall { 1.48 } else { 1. / 1.48 };
            scroll = scroll.vertical_scroll_offset(offset * d.k * ratio);
        }
        let mut slots = Vec::new();
        let response = scroll.show_viewport(&mut area, |ui, visible| {
            let clip = d.clip(rect.intersect(ui.clip_rect()));
            let offset = (ui.max_rect().top() - d.o.y) / d.k;
            let mut cursor = 0.;
            let low = visible.top() / d.k;
            let high = visible.bottom() / d.k;
            for block in blocks.iter() {
                let group = block.owner.map(|i| &v.groups[i]);
                if compact && block.rows.is_empty() {
                    continue;
                }
                let header = if tall {
                    if compact || group.is_none() { 57. } else { 138. }
                } else if compact {
                    42.
                } else if group.is_some() {
                    99.
                } else {
                    53.
                };
                let collapsed =
                    if compact { &self.settings.compact_collapsed[scope - 1] } else { &self.settings.collapsed };
                let open = !collapsed.contains(&block.key);
                let fraction = if narrow {
                    1.
                } else {
                    self.world.value(Id::unique(("expand", scope, block.key)), f32::from(open)).clamp(0., 1.)
                };
                let head = clip.shift(x, offset + cursor);
                if !compact && !narrow {
                    slots.push((block.key, head.xy(0., 0.).y));
                }
                if cursor + header > low && cursor < high {
                    if tall {
                        self.tall_group(ui, &head, v, group, scope, open, narrow);
                    } else if compact {
                        self.compact_header(ui, &head, v, block, scope);
                    } else {
                        self.group_header(ui, &head, v, group, block.rows.len(), fraction);
                    }
                }
                cursor += header;
                let extent = block.rows.len() as f32 * stride * fraction;
                let end = cursor + extent;
                if extent > 0.1 && end > low && cursor < high {
                    let rows = clip.clip(d.rect(x - 5., offset + cursor, w + 7., extent));
                    let mut group_ui =
                        ui.new_child(UiBuilder::new().id_salt(("block", block.key)).max_rect(rows.p.clip_rect()));
                    group_ui.set_clip_rect(rows.p.clip_rect());
                    let from = (((low - cursor) / stride).floor().max(0.) as usize).min(block.rows.len());
                    let to = (((high.min(end) - cursor) / stride).ceil() as usize).min(block.rows.len());
                    for idx in from..to {
                        let row = &v.rows[block.rows[idx]];
                        let local = rows.shift(x, offset + cursor + idx as f32 * stride + stride / 2.);
                        if tall {
                            self.tall_row(&group_ui, &local, v, row, quick);
                        } else {
                            self.server_line(&group_ui, &local, v, row, quick);
                        }
                    }
                }
                cursor = end + if compact { 4. } else { 9. };
            }
            if !compact && !narrow && slots.last().is_some_and(|(key, _)| *key != 0) {
                slots.push((0, d.xy(x, offset + cursor).y));
            }
            ui.set_height(cursor * d.k);
        });
        self.directory.layout_scroll[scope] = Some((tall, response.state.clamped_offset().y / d.k));
        if !compact && self.directory.drag.is_some() {
            if narrow || !ui.input(|i| i.focused) {
                self.directory.drag = None;
            } else {
                self.drag_groups(ui, d, rect, &slots, response);
            }
        }
        if !quick && !tall {
            d.label(x, 649., format!("Серверов   /   {count:02}"), 13., d.c.muted, LC);
            d.label(
                995.,
                649.,
                if v.double {
                    "Пинг · весь маршрут через вход A"
                } else {
                    "Отклик HTTPS через выбранный узел"
                },
                13.,
                d.c.muted,
                RC,
            );
        }
    }

    fn compact_header(&mut self, ui: &Ui, d: &Canvas, v: &View, block: &Block, scope: usize) {
        let group = block.owner.map(|i| &v.groups[i]);
        let name = group.map_or("Мои серверы", |g| g.name.as_str());
        let owner = group.map(|g| g.id);
        let width = if scope == 1 { 816. } else { 638. };
        let active_entry = v.double && v.entry_row().is_some_and(|s| s.subscription == owner);
        let active_exit = v.selected().is_some_and(|s| s.subscription == owner);
        let tag = match (active_entry, active_exit) {
            (true, true) => "Вход + Выход",
            (true, false) => "Вход",
            (false, true) if v.double || scope >= 3 => "Выход",
            (false, true) => "Выбран",
            _ => "",
        };
        let empty = self.directory.queries[scope - 1].trim().is_empty();
        let key = block.key;
        let open = !empty || !self.settings.compact_collapsed[scope - 1].contains(&key);
        let t = self.hit(ui, d, ("compact", scope, key), d.rect(0., 2., width - 153., 36.), Kind::Nav, name);
        let c = d.c;
        let emphasis = if c.light {
            BLACK
        } else if v.status.phase == Phase::Connected {
            c.green
        } else {
            YELLOW
        };
        let fill = if t.over() { c.edge } else { c.raised };
        d.fill(d.rect(0., 3., width, 33.), 11., fill);
        if !tag.is_empty() {
            d.fill(d.rect(0., 8., 4., 22.), 3., emphasis);
        }
        d.icon(
            Icon::Chevron,
            22.,
            19.,
            14.,
            if t.over() { ORANGE } else { c.text },
            if open { 0. } else { -std::f32::consts::FRAC_PI_2 },
        );
        self.marquee(
            ui,
            d,
            ("compact", scope, key),
            (41., 19., width - 347.),
            name,
            15.,
            c.text,
            active_exit || active_entry,
            t.over(),
        );
        d.title(width - 282., 19., format!("{:02}", block.rows.len()), 12., c.muted, CC);
        d.title(width - 166., 19., tag, 12. / d.font, emphasis, RC);
        self.group_ping(ui, d, v, key, d.rect(width - 148., 3., 100., 33.), crate::checks::list_role(v, self.popup));
        if let Some(g) = group
            && self.icon_button(
                ui,
                d,
                ("short-refresh", key),
                d.rect(width - 43., 2., 36., 35.),
                Icon::Refresh,
                if g.loading { "Обновляется" } else { "Обновить подписку" },
            )
            && !g.loading
        {
            self.send(Action::Refresh(key, None));
        }
        if t.clicked() && empty {
            let set = &mut self.settings.compact_collapsed[scope - 1];
            if !set.insert(key) {
                set.remove(&key);
            }
            self.audio.play(Cue::Tab);
        }
    }

    fn drag_groups(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        rect: Rect,
        slots: &[(KeyId, f32)],
        area: eframe::egui::scroll_area::ScrollAreaOutput<()>,
    ) {
        let Some(id) = self.directory.drag else { return };
        let Some(pos) = ui.input(|i| i.pointer.interact_pos()) else {
            self.directory.drag = None;
            return;
        };
        let (before, y) = insertion(slots, pos.y, d.k);
        let y = y.clamp(rect.top() + 2., rect.bottom() - 2.);
        let painter = d.p.with_clip_rect(rect);
        let left = rect.left() + 8. * d.k;
        let right = rect.right() - 22. * d.k;
        let color = if d.c.light { BLACK } else { YELLOW };
        painter.line_segment([pos2(left, y), pos2(right, y)], Stroke::new(4. * d.k, color));
        for x in [left, right] {
            painter.circle_filled(pos2(x, y), 6. * d.k, color);
        }
        let tag =
            d.shift((right - d.o.x) / d.k - 158., (y - d.o.y) / d.k + if y < rect.center().y { 6. } else { -34. });
        tag.fill(tag.rect(0., 0., 153., 27.), 9., YELLOW);
        tag.title(76., 13., "Вставить сюда", 12., BLACK, CC);
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        let held = ui.input(|i| i.pointer.primary_down());
        if !held {
            self.directory.drag = None;
            if ui.input(|i| i.pointer.primary_released()) && rect.expand(26. * d.k).contains(pos) && before != Some(id)
            {
                self.send(Action::MoveGroup(id, before));
                self.audio.play(Cue::Pick);
            }
            return;
        }
        let edge = 57. * d.k;
        let scroll =
            ((pos.y - rect.bottom() + edge) / edge).clamp(0., 1.) - ((rect.top() + edge - pos.y) / edge).clamp(0., 1.);
        if scroll != 0. {
            let dt = ui.input(|i| i.stable_dt.min(0.045));
            let max = (area.content_size.y - area.inner_rect.height()).max(0.);
            self.directory.next_scroll =
                Some((area.state.clamped_offset().y + scroll * 455. * dt * d.k).clamp(0., max));
        }
        ui.ctx().request_repaint();
    }

    fn group_tools(&mut self, ui: &Ui, d: &Canvas, g: &Group) {
        let key = g.id;
        let enabled = self.query.trim().is_empty();
        let moving = self.directory.drag == Some(key);
        let grip = ui.interact(
            d.rect(0., 4., 34., 87.),
            ui.make_persistent_id(("drag-subscription", key)),
            if enabled { Sense::drag() } else { Sense::hover() },
        );
        grip.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, "Переместить подписку"));
        if enabled && grip.drag_started() {
            self.directory.drag = Some(key);
            self.audio.play(Cue::Down);
        }
        if enabled && grip.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        for x in [16., 23.] {
            for y in [40., 47., 54.] {
                d.dot(x, y, 1.9, if moving || grip.hovered() { ORANGE } else { d.c.muted });
            }
        }
        if moving {
            d.border(d.rect(0., 3., 816., 91.), 18., 2., ORANGE);
        }
        let full = d.k >= 0.84;
        let r = if full { d.rect(627., 8., 122., 34.) } else { d.rect(699., 5., 49., 40.) };
        if g.loading {
            let wait = ui.interact(r, ui.make_persistent_id(("refresh-group", key)), Sense::hover());
            wait.widget_info(|| WidgetInfo::labeled(Role::Button, false, "Обновление подписки"));
            d.fill(r, 14., d.c.plate);
            let a = Canvas { o: r.center(), ..d.clone() };
            let angle = if self.settings.reduced {
                0.
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(if self.settings.eco {
                    40
                } else {
                    15
                }));
                self.time * 4.5
            };
            let ink = if d.c.light { rgb(0xa34b00) } else { ORANGE };
            a.icon(Icon::Refresh, if full { -43. } else { 0. }, 0., if full { 15. } else { 21. }, ink, angle);
            if full {
                a.label(10., 0., "Загрузка…", 12.5, ink, CC);
            }
            return;
        }
        let t = self.hit(ui, d, ("refresh-group", key), r, Kind::Toggle, "Обновить подписку");
        let text = if g.failed { "Повторить" } else { "Обновить" };
        self.tooltip(&t, "Обновить подписку");
        let color = if t.over() {
            BLACK
        } else if g.failed {
            d.c.warning
        } else {
            d.c.text
        };
        d.fill(t.rect, 14., if t.over() { YELLOW } else { d.c.plate });
        let a = Canvas { o: t.rect.center(), ..d.clone() };
        a.icon(Icon::Refresh, if full { -43. } else { 0. }, 0., if full { 15. } else { 21. }, color, 0.);
        if full {
            a.label(10., 0., text, 12.5, color, CC);
        }
        if t.clicked() {
            self.send(Action::Refresh(key, None));
        }
    }

    fn group_header(&mut self, ui: &Ui, d: &Canvas, v: &View, group: Option<&Group>, count: usize, fraction: f32) {
        let mut panel = d.clone();
        panel.font = d.font.min(1.05);
        let d = &panel;
        let key = group.map_or(0, |g| g.id);
        let name = group.map_or("Мои серверы", |g| g.name.as_str());
        let h = if group.is_some() { 91. } else { 46. };
        let c = d.c;
        let owner = group.map(|g| g.id);
        let enter = v.double && v.entry_row().is_some_and(|r| r.subscription == owner);
        let exit = v.selected().is_some_and(|r| r.subscription == owner);
        let active = v.status.phase == Phase::Connected && (enter || exit);
        let accent = if active {
            c.green
        } else if c.light {
            BLACK
        } else {
            YELLOW
        };
        let rect = d.rect(0., 3., 816., h);
        if group.is_some() {
            self.accents.card(d, rect, 18., c.raised, 3.);
        } else {
            d.plate(rect, 18., c.raised, 3.);
        }
        d.fill(d.rect(0., 17., 5., h - 26.), 4., accent);
        let t = self.hit(
            ui,
            d,
            ("expand-group", key),
            if group.is_some() { d.rect(35., 4., 468., h - 2.) } else { d.rect(6., 4., 497., h - 2.) },
            Kind::Nav,
            name,
        );
        d.icon(
            Icon::Chevron,
            if group.is_some() { 51. } else { 29. },
            25.,
            16.,
            if t.over() { ORANGE } else { c.text },
            (fraction - 1.) * std::f32::consts::FRAC_PI_2,
        );
        let title = name.to_string();
        let title_rect = d.p.layout_no_wrap(
            title.clone(),
            FontId::new(19. * d.k * d.font, FontFamily::Name("speed".into())),
            c.text,
        );
        let start = if group.is_some() { 73. } else { 54. };
        self.marquee(ui, d, ("group-name", key), (start, 25., 232.), name, 19., c.text, enter || exit, t.over());
        self.group_ping(ui, d, v, key, d.rect(510., 7., 108., 36.), crate::checks::list_role(v, self.popup));
        let count_text = format!("{count:02}");
        let at = (start + title_rect.size().x / d.k + 19.).min(315.);
        d.fill(d.rect(at, 14., 48., 22.), 10., c.plate);
        d.title(at + 24., 25., count_text, 13., c.text, CC);
        if enter || exit {
            let tag = if enter && exit {
                "ВХОД + ВЫХОД"
            } else if enter {
                "ВХОД"
            } else if v.double {
                "ВЫХОД"
            } else if active {
                "ПОДКЛЮЧЕНО"
            } else {
                "ВЫБРАНО"
            };
            d.title(499., 25., tag, 11.6, if active && !c.light { c.green } else { c.text }, RC);
        }
        if t.clicked() && self.query.trim().is_empty() {
            if !self.settings.collapsed.insert(key) {
                self.settings.collapsed.remove(&key);
            }
            self.audio.play(Cue::Tab);
        }
        let Some(g) = group else { return };
        self.group_tools(ui, d, g);
        if g.failed && !g.loading {
            let stale = g.updated.map_or_else(
                || "Сбой · нет обновлений".to_owned(),
                |when| match now().saturating_sub(timestamp(when)) / 60 {
                    0 => "Сбой · данные за последнюю минуту".to_owned(),
                    minutes if minutes < 60 => format!("Сбой · данные {minutes} мин назад"),
                    minutes if minutes < 1440 => format!("Сбой · данные {} ч назад", minutes / 60),
                    minutes => format!("Сбой · данные {} дн. назад", minutes / 1440),
                },
            );
            d.clip(d.rect(363., 68., 232., 24.)).label(369., 80., stale, 11.4, c.warning, LC);
        }
        let (text, left, progress) = quota(&g.info);
        let (date, remaining) = deadline(&g.info, now());
        let limit = if g.info.exhausted() { c.warning } else { c.muted };
        let expiry = if g.info.expired(now()) { c.warning } else { c.muted };
        d.label(54., 53., ellipsis(&text, 35), 14., c.text, LC);
        d.label(54., 74., left, 13., limit, LC);
        let bar = d.rect(370., 59., 148., 6.);
        d.fill(bar, 4., c.edge);
        if let Some(value) = progress {
            let full = if g.info.exhausted() {
                RED
            } else if c.light {
                BLACK
            } else {
                YELLOW
            };
            d.fill(d.rect(370., 59., 148. * value.min(1.), 6.), 4., full);
            let pct = if g.info.upload.is_none() || g.info.download.is_none() { "≥" } else { "" };
            let label = if value >= 100. { ">9999%".to_string() } else { format!("{pct}{:.0}%", value * 100.) };
            d.title(530., 61., label, 12., c.text, LC);
        } else {
            d.label(530., 61., "—", 13., c.muted, LC);
        }
        d.label(604., 53., date, 14., c.text, LC);
        d.label(604., 74., remaining, 13., expiry, LC);
        if t.over() {
            if t.pose.entered || self.directory.hover.is_none_or(|(id, _)| id != key) {
                self.directory.hover = Some((key, std::time::Instant::now()));
            }
            if self.directory.hover.is_some_and(|(_, at)| at.elapsed().as_millis() >= 350) {
                let field = |val: Option<u64>| val.map_or_else(|| "—".into(), amount);
                let exact = g.info.expire.map_or_else(|| "—".into(), |t| local(t, true));
                let updated = g.updated.map_or_else(|| "—".into(), |t| local(timestamp(t), true));
                self.tooltip(
                    &t,
                    format!(
                        "{name}\nЗагрузка  {}     Отдача  {}\nОкончание  {exact}\nОбновлено  {updated}",
                        field(g.info.download),
                        field(g.info.upload)
                    ),
                );
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(75));
            }
        } else if self.directory.hover.is_some_and(|(id, _)| id == key) {
            self.directory.hover = None;
        }
        if self.icon_button(ui, d, ("manage", key), d.rect(758., 6., 41., 39.), Icon::More, "Управление подпиской")
        {
            self.directory.client = g.client;
            self.directory.alias = g.alias.clone().unwrap_or_default();
            self.open(Popup::Manage(key));
        }
    }

    fn server_line(&mut self, ui: &Ui, d: &Canvas, v: &View, row: &Row, quick: bool) {
        let w = if quick { 638. } else { 816. };
        let end = w - if quick { 0. } else { 43. };
        let speed = end - 178.;
        let t = self.hit(ui, d, ("node", row.id), d.rect(0., -27., speed - 114., 54.), Kind::Card, &row.name);
        let hot = t.over();
        let b = d.shift(t.pose.delta.x * 0.42, t.pose.delta.y * 0.48);
        let plate = b.rect(0., -27., w, 54.);
        let is_entry = v.double && v.entry == Some(row.id);
        b.plate(plate, 16., if hot { d.c.raised } else { d.c.plate }, 2.);
        if is_entry || row.is_selected {
            b.border(plate, 16., 2., if d.c.light { BLACK } else { YELLOW });
            b.poly(&[(0., -13.), (10., -9.), (5., 14.), (0., 14.)], if d.c.light { BLACK } else { YELLOW });
        }
        let (code, country, _) = place(row, v);
        self.assets.flag(&b, code, 40., 0., 40.);
        let mut txt = b.clone();
        txt.font = txt.font.min(1.1);
        let first = if code.is_empty() { row.name.clone() } else { format!("{country}  ·  {}", row.name) };
        let space = speed - 210.;
        let selected = is_entry || row.is_selected;
        self.marquee(ui, &txt, ("name", row.id), (80., -9., space), &first, 16., d.c.text, selected, t.over());
        self.marquee(
            ui,
            &txt,
            ("source", row.id),
            (80., 11., space - 61.),
            v.source(row),
            12.5,
            d.c.muted,
            selected,
            t.res.has_focus(),
        );
        if is_entry || row.is_selected {
            let role = if is_entry {
                "1 · Вход"
            } else if v.double || self.popup == Some(Popup::Pick(Hop::Entry)) {
                "2 · Выход"
            } else {
                "Выбран"
            };
            txt.title(speed - 119., 11., role, 11.5, if d.c.light { BLACK } else { YELLOW }, RC);
        }
        self.protocol_badge(ui, &b, row, speed - 104., 0., 94.);
        self.ping(ui, d, v, row, crate::checks::list_role(v, self.popup), d.rect(speed, -19., 117., 38.));
        let fav = self.hit(ui, d, ("star", row.id), d.rect(end - 53., -20., 40., 40.), Kind::Toggle, "Избранное");
        let on = self.settings.stars.contains(&row.id);
        b.icon(
            Icon::Star,
            end - 33. + fav.pose.delta.x,
            fav.pose.delta.y,
            21. * fav.pose.scale(),
            if on {
                d.c.accent
            } else if fav.over() {
                ORANGE
            } else {
                d.c.edge
            },
            fav.pose.angle,
        );
        self.tooltip(&fav, if on { "Убрать из избранного" } else { "В избранное" });
        if fav.clicked() {
            self.star(row.id);
        }
        if !quick
            && (self.icon_button(
                ui,
                d,
                ("del", row.id),
                d.rect(w - 48., -17., 34., 34.),
                Icon::Trash,
                "Удалить только сервер",
            ) || t.res.secondary_clicked())
        {
            self.open(Popup::Delete(row.id, row.subscription));
        }
        if t.clicked() {
            self.select_row(v, row);
        }
    }
    pub(crate) fn select_row(&mut self, v: &View, row: &Row) {
        let is_entry = v.double && v.entry == Some(row.id);
        match self.popup {
            Some(Popup::Pick(Hop::Entry)) => {
                if let Some(exit) = v.selected() {
                    if exit.id == row.id {
                        self.notify("Вход и выход должны различаться", true);
                        return;
                    }
                    self.route_action(v, Action::Pair(row.id, exit.id));
                } else {
                    self.notify("Сначала выберите выход", true);
                    return;
                }
            }
            Some(Popup::Pick(Hop::Exit)) if v.entry_row().is_some() => {
                if v.entry == Some(row.id) {
                    self.notify("Этот сервер уже выбран как вход", true);
                    return;
                }
                self.route_action(v, Action::Pair(v.entry.unwrap(), row.id));
            }
            _ => {
                if is_entry {
                    self.notify("Выберите другой выход или поменяйте узлы местами", true);
                    return;
                }
                self.route_action(v, Action::Select(row.id));
            }
        }
        self.audio.play(Cue::Pick);
        self.mask.clear();
        self.navigate(Page::Home);
    }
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
    pub fn manage_group(&mut self, ui: &mut Ui, d: &Canvas, v: &View, id: KeyId) {
        let Some(g) = v.groups.iter().find(|g| g.id == id) else {
            self.dismiss();
            return;
        };
        let x = 279.;
        let y = 87.;
        let w = 562.;
        d.label(x, y + 83., "Название", 14., d.c.muted, LC);
        d.fill(d.rect(x, y + 103., w, 44.), 13., d.c.raised);
        let edited = ui.place(
            d.rect(x + 11., y + 113., w - 24., 29.),
            TextEdit::singleline(&mut self.directory.alias)
                .hint_text(g.info.title.clone().unwrap_or_else(|| format!("Подписка №{id}")))
                .char_limit(2048)
                .frame(Frame::NONE)
                .font(FontId::proportional(16. * d.k))
                .desired_width((w - 24.) * d.k),
        );
        crate::edit::feedback(&mut self.audio, &edited);
        if self.button(ui, d, "provider-title", d.rect(x, y + 163., w, 35.), "Вернуть имя провайдера", false)
        {
            self.directory.alias.clear();
            self.send(Action::Rename(id, None));
            self.audio.play(Cue::Switch(false));
        }
        self.client_picker(ui, d, x, y + 223., w);
        let updated = g
            .updated
            .map_or_else(|| "Обновлений ещё не было".into(), |t| format!("Обновлено {}", local(timestamp(t), true)));
        d.label(x, y + 309., updated, 13., d.c.muted, LC);
        if self.button(ui, d, "group-save", d.rect(x, y + 336., 220., 43.), "Сохранить", false) {
            self.apply_group(g, false);
        }
        if self.button(ui, d, "group-refresh", d.rect(x + 237., y + 336., w - 237., 43.), "Сохранить и обновить", true)
        {
            self.apply_group(g, true);
        }
        let index = v.groups.iter().position(|g| g.id == id).unwrap_or_default();
        for (i, label) in ["Переместить выше", "Переместить ниже"].into_iter().enumerate()
        {
            let can = if i == 0 { index > 0 } else { index + 1 < v.groups.len() };
            let r = d.rect(x + 287. * i as f32, y + 395., 275., 37.);
            if can {
                if self.button(ui, d, ("move", i), r, label, false) {
                    let before =
                        if i == 0 { Some(v.groups[index - 1].id) } else { v.groups.get(index + 2).map(|g| g.id) };
                    self.send(Action::MoveGroup(id, before));
                    self.audio.play(Cue::Pick);
                    self.dismiss();
                }
            } else {
                d.fill(r, 16., alpha(d.c.raised, 0.6));
                d.label(x + 137. + 287. * i as f32, y + 413., label, 14., d.c.muted, CC);
            }
        }
        if self.danger_button(ui, d, "group-delete", d.rect(x, y + 449., w, 40.), "Удалить подписку…", false)
        {
            self.open(Popup::DeleteGroup(id));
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
        let (x, width) = if self.settings.vertical { (0., 365.) } else { (202., 500.) };
        let mut scaled = d.clone();
        scaled.font = scaled.font.min(1.);
        let d = &scaled;
        let show = self.switch(ui, d, (x, 301., width), "Запускать ZZZvpn при входе", self.settings.launch_at_login);
        let connect =
            self.switch(ui, d, (x, 363., width), "Подключаться к последнему серверу", self.settings.connect_at_login);
        if (show, connect) != (self.settings.launch_at_login, self.settings.connect_at_login) {
            let mut candidate = self.settings.clone();
            candidate.launch_at_login = show;
            candidate.connect_at_login = connect;
            if !self.demo && crate::login::register(show || connect).is_err() {
                self.notify("Автозапуск доступен только в установленном ZZZvpn. Проверьте права пользователя.", true);
            } else if candidate.save(self.demo).is_err() {
                if !self.demo {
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
        d.line((x, 404.), (x + width, 404.), 1., d.c.edge);
        d.title(x, 439., "При следующем входе", 17., d.c.text, LC);
        d.wrap(x, 461., width, outcome, 15., d.c.muted);
        d.label(
            x,
            514.,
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
            548.,
            width,
            if self.demo {
                "Демо · Настройки Windows не меняются."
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
    s.vertical = true;
    let r: crate::settings::Settings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    assert!(r.vertical && r.order == s.order);
}
