//! The same row, action set, provider header and hit targets in every picker.
use crate::{
    art::{CC, Canvas, Icon, LC, RC},
    audio::Cue,
    controller::{Action, Row, View},
    groups::{Block, Hop, insertion},
    home::place,
    order::ListMode,
    physics::{Glint, Kind},
    scene::Fold,
    theme::*,
    visual::Face,
    window::{Page, Popup, Window},
};
use eframe::egui::*;
use std::collections::BTreeMap;
use std::f32::consts::FRAC_PI_2;
use unicode_segmentation::UnicodeSegmentation;
use zzzvpn_core::{country, probe::Role as ProbeRole, profile::Id as KeyId};

const GROUP_H: f32 = 66.;
const ROW_H: f32 = 68.;
const COUNTRY_H: f32 = 61.;
const WIDTH: f32 = 398.;

#[derive(Clone, Copy)]
pub(crate) enum Command {
    Add,
    Order,
    Filter,
    Clear,
    Star(bool),
    Info,
    Refresh,
    Manage,
    Reorder,
    Ping,
    Batch,
    Stop,
}
impl Command {
    pub(crate) fn presentation(self) -> (Icon, &'static str) {
        match self {
            Self::Add => (Icon::Plus, "Добавить подписку или сервер"),
            Self::Order => (Icon::Sort, "Сортировка"),
            Self::Filter => (Icon::Filter, "Фильтр по стране"),
            Self::Clear => (Icon::Close, "Очистить поиск"),
            Self::Star(true) => (Icon::Star, "Убрать из избранного"),
            Self::Star(false) => (Icon::Favorite, "Добавить в избранное"),
            Self::Info => (Icon::Info, "Сведения о сервере"),
            Self::Refresh => (Icon::Refresh, "Обновить подписку"),
            Self::Manage => (Icon::More, "Управление подпиской"),
            Self::Ping => (Icon::Ping, "Проверить пинг"),
            Self::Batch => (Icon::Batch, "Проверить все серверы"),
            Self::Stop => (Icon::Stop, "Отменить проверку"),
            Self::Reorder => (Icon::Grip, "Изменить порядок подписок"),
        }
    }
}

#[derive(Clone, Copy)]
struct List<'a> {
    scope: usize,
    role: ProbeRole,
    fixed: Option<&'a Row>,
    filtered: bool,
    country: Option<&'static str>,
}
impl<'a> List<'a> {
    fn new(v: &'a View, scope: usize, popup: Option<Popup>) -> Self {
        let role = crate::checks::list_role(v, popup);
        let fixed = role.fixed().and_then(|id| v.rows.iter().find(|r| r.id == id));
        Self { scope, role, fixed, filtered: false, country: None }
    }
    fn issue(self, r: &Row) -> Option<zzzvpn_core::server::RouteError> {
        let fixed = self.fixed?;
        match self.role {
            ProbeRole::Entry(_) => r.hop.check(fixed.hop).err(),
            ProbeRole::Exit(_) => fixed.hop.check(r.hop).err(),
            _ => None,
        }
    }
    fn decision(self, r: &Row) -> Result<Action, String> {
        if let Some(reason) = self.issue(r) {
            return Err(reason.to_string());
        }
        Ok(match self.role {
            ProbeRole::Single => Action::Select(r.id),
            ProbeRole::Entry(_) => {
                if let Some(b) = self.fixed {
                    Action::Pair(r.id, b.id)
                } else {
                    Action::Draft(Some(r.id), None)
                }
            }
            ProbeRole::Exit(_) => {
                if let Some(a) = self.fixed {
                    Action::Pair(a.id, r.id)
                } else {
                    Action::Draft(None, Some(r.id))
                }
            }
        })
    }
}
#[derive(Default)]
struct Country {
    code: &'static str,
    available: usize,
    total: usize,
    candidate: usize,
    selected: bool,
}
fn countries(v: &View, blocks: &[Block], list: List<'_>) -> Vec<Country> {
    let mut groups = BTreeMap::<&'static str, Country>::new();
    for &index in blocks.iter().flat_map(|b| &b.rows) {
        let r = &v.rows[index];
        let item = groups.entry(r.country).or_default();
        item.code = r.country;
        item.total += 1;
        item.selected |= match list.role {
            ProbeRole::Entry(_) => v.entry == Some(r.id),
            _ => r.is_selected,
        };
        if list.issue(r).is_none() {
            item.candidate = index;
            item.available += 1;
        }
    }
    let mut output: Vec<_> = groups.into_values().collect();
    output.sort_by_key(|g| (g.code.is_empty(), country::russian_name(g.code)));
    output
}
fn count(n: usize) -> String {
    let unit = match (n % 100, n % 10) {
        (11..=14, _) => "узлов",
        (_, 1) => "узел",
        (_, 2..=4) => "узла",
        _ => "узлов",
    };
    format!("{n} {unit}")
}

impl Window {
    pub fn list_scope(&self) -> usize {
        match self.popup {
            Some(Popup::Pick(Hop::Entry)) => 3,
            Some(Popup::Pick(Hop::Exit)) => 4,
            Some(Popup::Quick) => 2,
            _ => usize::from(self.page == Page::Stars),
        }
    }
    fn choose_row(&mut self, v: &View, row: &Row, list: List<'_>) {
        match list.decision(row) {
            Ok(action) => {
                self.route_action(v, action);
                self.audio.play(Cue::Pick);
                self.directory.opened[list.scope] = None;
                self.navigate(Page::Home);
            }
            Err(e) => self.notify(e, true),
        }
    }
    fn tool(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        id: impl std::hash::Hash + std::fmt::Debug,
        rect: Rect,
        cmd: Command,
    ) -> bool {
        let (icon, label) = cmd.presentation();
        let t = self.hit(ui, d, id, rect, Kind::Nav, label);
        let pt = (rect.center() - d.o) / d.k;
        let fill = matches!(cmd, Command::Add);
        let hot = matches!(cmd, Command::Star(true));
        let tag = matches!(cmd, Command::Filter | Command::Order);
        let detail = matches!(cmd, Command::Info | Command::Manage);
        let ink = if fill || t.over() {
            BLACK
        } else if hot {
            if d.c.light { rgb(0xd38c00) } else { YELLOW }
        } else if detail {
            PURE
        } else if tag {
            d.c.text
        } else {
            d.c.muted
        };
        if fill || tag {
            t.panel(d, rect, 14., if fill || t.over() { YELLOW } else { d.c.plate }, 1.95, 1.8);
        } else if t.over() || detail {
            let face = Rect::from_center_size(rect.center(), Vec2::splat(28. * d.k));
            d.elastic(face, t.pose, || d.coin(pt.x, pt.y, 14., t.over()));
        }
        let size = if fill {
            20.5
        } else if detail {
            16.
        } else {
            18.
        };
        t.icon(d).icon(icon, pt.x, pt.y, size * t.pose.scale(), ink, 0.);
        self.tooltip(&t, label);
        t.clicked()
    }

    pub fn list(&mut self, ui: &mut Ui, d: &Canvas, v: &View, quick: bool) {
        let scope = self.list_scope();
        let mut list = List::new(v, scope, self.popup);
        let c = d.c;
        let choosing_country = self.directory.countries(scope)
            && self.directory.opened[scope].is_none()
            && self.directory.queries[scope].trim().is_empty();
        let caption = match self.popup {
            Some(Popup::Pick(Hop::Entry)) if choosing_country => "Выберите страну входа",
            Some(Popup::Pick(Hop::Exit)) if choosing_country => "Выберите страну выхода",
            Some(Popup::Quick) if choosing_country => "Выберите страну",
            Some(Popup::Pick(Hop::Entry)) => "Выберите сервер входа",
            Some(Popup::Pick(Hop::Exit)) => "Выберите сервер выхода",
            Some(Popup::Quick) => "Выберите сервер",
            _ => self.page.name(),
        };
        if quick && self.icon_button(ui, d, "picker-back", d.rect(12., 9., 40., 40.), Icon::Back, "Назад") {
            if self.directory.opened[scope].take().is_none() {
                self.dismiss();
            }
            return;
        }
        let x = if quick { 60. } else { 23. };
        d.title(x, 29., caption, if quick { 19.8 / d.font.max(1.) } else { 24. }, c.text, LC);
        if self.tool(ui, d, "add", d.rect(385., 9., 40., 40.), Command::Add) {
            self.open(Popup::Import);
        }
        d.inset(d.rect(22., 63., 305., 43.), false);
        d.icon(Icon::Search, 43., 84., 16., c.muted, 0.);
        let edit = crate::marquee::edit(
            ui,
            d,
            &mut self.directory.queries[scope],
            d.rect(60., 68., 232., 33.),
            ("search", scope),
            "Поиск",
        );
        crate::edit::feedback(&mut self.audio, &edit);
        if edit.changed() {
            self.directory.opened[scope] = None;
            self.directory.scroll_top[scope] = true;
        }
        if !self.directory.queries[scope].is_empty()
            && self.tool(ui, d, "clear-search", d.rect(290., 67., 34., 35.), Command::Clear)
        {
            self.directory.clear_search(scope);
        }
        for (i, cmd) in [Command::Order, Command::Filter].into_iter().enumerate() {
            let x = 335. + i as f32 * 47.;
            if self.tool(ui, d, ("filters", i), d.rect(x, 63., 43., 43.), cmd) {
                self.start_menu();
                self.sort_open = Some(scope);
                self.directory.filter_first = i == 1;
                self.audio.play(Cue::Open);
            }
            let order = &self.settings.order[scope];
            if (i == 0 && (order.sort != Default::default() || order.favorites_first))
                || (i == 1 && order.country.is_some())
            {
                d.dot(x + 34., 73., 3.2, if c.light { ORANGE } else { YELLOW });
            }
        }
        let query = self.directory.queries[scope].clone();
        let searching = !query.trim().is_empty();
        let only = scope == 1 || self.settings.order[scope].only;
        let by_country = self.directory.countries(scope) && !searching;
        for (i, (x, w, label)) in [(22., 63., "Все"), (91., 126., "Избранные")].into_iter().enumerate() {
            let on = only == (i == 1);
            let hit = self.hit(ui, d, ("favorites", scope, i), d.rect(x, 118., w, 33.), Kind::Toggle, label);
            hit.res.widget_info(|| WidgetInfo::selected(Role::RadioButton, hit.res.enabled(), on, label));
            let selected = on || hit.over();
            let r = hit.res.rect.shrink(1.45 * d.k);
            d.elastic(r, hit.pose, || {
                d.fin(
                    r,
                    false,
                    if on {
                        YELLOW
                    } else if hit.over() {
                        c.raised
                    } else {
                        c.plate
                    },
                    1.85,
                    false,
                )
            });
            hit.content(d).word(
                x + w / 2. - 2.,
                134.5,
                label,
                14.4 * d.font,
                w - 21.,
                if on {
                    BLACK
                } else if selected {
                    c.text
                } else {
                    c.muted
                },
                CC,
                Face::Heading,
            );
            if hit.clicked() && !on {
                if scope == 1 {
                    self.directory.queries[0] = query.clone();
                    self.settings.order[0].only = false;
                    self.navigate(Page::Servers);
                    return;
                }
                self.settings.order[scope].only = i == 1;
                self.directory.opened[scope] = None;
                self.directory.scroll_top[scope] = true;
                self.directory.invalidate();
                self.audio.play(Cue::Tab);
            }
        }
        if !searching {
            let (icon, label) = if by_country {
                (Icon::Globe, "По странам")
            } else {
                (Icon::Server, "По подпискам")
            };
            let t = self.hit(ui, d, ("grouping", scope), d.rect(252., 117., 174., 34.), Kind::Nav, label);
            let color = if t.over() { BLACK } else { c.text };
            let r = t.res.rect.shrink(d.k);
            d.elastic(r, t.pose, || d.tag(r, if t.over() { YELLOW } else { c.plate }, 1.6, 1.));
            t.icon(d).icon(icon, 276., 134., 14., color, 0.);
            t.content(d).word(291., 134., label, 13.8 * d.font, 117., color, LC, Face::Control);
            if t.clicked() {
                self.directory.change_list(scope);
                self.audio.play(Cue::Tab);
            }
        }
        let order = &self.settings.order[scope];
        list.filtered = only || searching || order.country.is_some();
        let blocks = self.directory.index(
            v,
            &query,
            ListMode {
                scope,
                role: list.role,
                favorites: &self.settings.stars,
                checks: &self.checks,
                order,
                pressed: ui.input(|i| i.pointer.any_down()),
            },
        );
        let mut top = 166.;
        if by_country {
            list.country = self.directory.opened[scope];
        }
        if let Some(code) = list.country {
            let name = country::russian_name(code).unwrap_or("Страна не определена");
            if self.action_button(ui, d, "all-countries", d.rect(22., top, 399., 36.), Icon::Back, name, false) {
                self.directory.opened[scope] = None;
            }
            top += 47.;
        }
        if let Some(code) = self.settings.order[scope].country.as_deref() {
            let label = country::russian_name(code).unwrap_or("Страна не определена");
            if self.action_button(ui, d, "remove-country", d.rect(22., top, 399., 36.), Icon::Close, label, false) {
                self.settings.order[scope].country = None;
                self.directory.scroll_top[scope] = true;
            }
            top += 45.;
        }
        if self.checks.has_run() {
            if self.action_button(
                ui,
                d,
                "cancel-all",
                d.rect(22., top, 399., 36.),
                Icon::Stop,
                &format!("Проверка · {}     Отменить", self.checks.progress()),
                false,
            ) {
                self.cancel_check();
            }
            top += 44.;
        } else if let Some(fixed) = list.fixed {
            let part = if matches!(list.role, ProbeRole::Entry(_)) { "Выход" } else { "Вход" };
            let note = format!("Пинг пары · {part} — {}", fixed.name);
            self.marquee(ui, d, "fixed-hop", (24., top + 7., 393.), &note, 12.6, c.muted, false, false);
            top += 30.;
        }
        let rect = d.rect(19., top, 412., (ui.max_rect().height() / d.k - top - 4.).max(40.)).intersect(ui.clip_rect());
        let mut front =
            ui.new_child(UiBuilder::new().id_salt(("directory", scope, list.country, by_country)).max_rect(rect));
        front.set_clip_rect(rect);
        let mut slots = Vec::new();
        let mut scroll =
            ScrollArea::vertical().id_salt(("results", scope, by_country, list.country)).auto_shrink(false);
        if let Some(y) = self.directory.next_scroll.take() {
            scroll = scroll.vertical_scroll_offset(y);
        }
        if std::mem::take(&mut self.directory.scroll_top[scope]) {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let area = scroll.show(&mut front, |ui| {
            let p = Canvas {
                o: ui.max_rect().min + vec2(4., 0.) * d.k,
                p: d.p.with_clip_rect(ui.clip_rect()),
                ..d.clone()
            };
            let mut y = 0.;
            if by_country && list.country.is_none() {
                let countries = countries(v, &blocks, list);
                for group in countries {
                    if p.rect(0., y, WIDTH, COUNTRY_H).intersects(rect) {
                        self.country_item(ui, &p.shift(0., y), v, list, &group);
                    }
                    y += COUNTRY_H;
                }
            } else {
                for block in blocks.iter() {
                    let hit_count = if let Some(code) = list.country {
                        block.rows.iter().filter(|&&i| v.rows[i].country == code).count()
                    } else {
                        block.rows.len()
                    };
                    if hit_count == 0 && (list.country.is_some() || list.filtered || by_country) {
                        continue;
                    }
                    slots.push((block.key, p.xy(0., y).y));
                    let collapsed = self.settings.collapsed.contains(&block.key);
                    if p.rect(0., y, WIDTH, GROUP_H).intersects(rect) {
                        self.group_item(ui, &p.shift(0., y), v, list, block, hit_count);
                    }
                    y += GROUP_H;
                    let fold = self.scene.folds.get(&block.key).copied().unwrap_or_else(|| Fold::at(!collapsed));
                    let height = fold.height(hit_count as f32 * ROW_H, rect.height() / p.k);
                    let clip = rect.intersect(p.rect(-4., y, WIDTH + 15., height));
                    if clip.is_positive() && hit_count != 0 {
                        let top = p.xy(0., y).y;
                        let first = (((clip.top() - top) / (p.k * ROW_H)).floor() as usize).min(hit_count);
                        let last = (((clip.bottom() - top) / (p.k * ROW_H)).ceil() as usize).min(hit_count);
                        let mut rows =
                            ui.new_child(UiBuilder::new().id_salt(("rows", block.key)).max_rect(ui.max_rect()));
                        rows.set_clip_rect(clip);
                        if collapsed {
                            rows.disable();
                        }
                        let body = p.clip(clip);
                        let mut paint = |index: usize, i: usize| {
                            let clear = (height / ROW_H - index as f32).clamp(0., 1.);
                            let reveal = fold.row(index - first) * crate::scene::smooth((clear - 0.18) / 0.82);
                            if reveal > 0.001 {
                                let row = body.shift(0., y + ROW_H * index as f32 - 5. * (1. - reveal)).fade(reveal);
                                self.node_item(&rows, &row, v, list, &v.rows[i]);
                            }
                        };
                        if let Some(code) = list.country {
                            for (index, &i) in block
                                .rows
                                .iter()
                                .filter(|&&i| v.rows[i].country == code)
                                .enumerate()
                                .take(last)
                                .skip(first)
                            {
                                paint(index, i);
                            }
                        } else {
                            for (index, &i) in block.rows.iter().enumerate().take(last).skip(first) {
                                paint(index, i);
                            }
                        }
                    }
                    y += height;
                    y += 10.;
                }
            }
            if y == 0. {
                y = self.empty_list(ui, &p, v, list, searching);
            }
            slots.push((0, p.xy(0., y).y));
            ui.set_height((y + 9.) * p.k);
        });
        self.drag_groups(ui, d, rect, &slots, area);
    }

    fn empty_list(&mut self, ui: &Ui, d: &Canvas, v: &View, list: List<'_>, searching: bool) -> f32 {
        let empty = v.rows.is_empty();
        let favorite = list.scope == 1 || self.settings.order[list.scope].only;
        let (title, action) = if empty {
            ("Пока нет серверов", "Добавить подписку или сервер")
        } else if searching {
            ("Ничего не найдено", "Очистить поиск")
        } else if list.country.is_some() {
            ("Нет доступных узлов", "Все страны")
        } else if self.settings.order[list.scope].country.is_some() {
            ("Нет совпадений", "Сбросить фильтры")
        } else if favorite {
            ("Избранное пока пусто", "Все серверы")
        } else {
            ("Нет доступных серверов", "Добавить подписку или сервер")
        };
        let y = if ui.clip_rect().height() < 220. * d.k { 12. } else { 60. };
        d.icon(if favorite { Icon::Favorite } else { Icon::Server }, 199., y + 18., 34., d.c.muted, 0.);
        d.title(199., y + 65., title, 19., d.c.text, CC);
        if self.button(ui, d, "empty-action", d.rect(24., y + 103., 350., 44.), action, true) {
            if empty {
                self.open(Popup::Import);
            } else if searching {
                self.directory.clear_search(list.scope);
            } else if list.country.is_some() {
                self.directory.opened[list.scope] = None;
            } else if list.scope == 1 && self.settings.order[1].country.is_none() {
                self.settings.order[0].only = false;
                self.navigate(Page::Servers);
            } else {
                self.settings.order[list.scope] = Default::default();
            }
        }
        y + 168.
    }

    fn country_item(&mut self, ui: &Ui, d: &Canvas, v: &View, list: List<'_>, group: &Country) {
        let name = country::russian_name(group.code).unwrap_or("Страна не определена");
        let caption = if group.available == group.total {
            count(group.total)
        } else if group.available == 0 {
            "Недоступно".to_string()
        } else {
            format!("{} из {}", group.available, group.total)
        };
        let t = self.hit(
            ui,
            d,
            ("country-row", group.code),
            d.rect(0., 1., WIDTH, COUNTRY_H - 2.),
            Kind::Card,
            &format!("{name} · {caption}"),
        );
        let c = d.c;
        t.panel(
            d,
            t.res.rect.shrink(d.k * 1.35),
            15.,
            if group.selected || t.over() { c.raised } else { c.plate },
            1.9,
            1.35,
        );
        let emblem = t.icon(d);
        let d = &t.content(d);
        if group.code.is_empty() {
            d.icon(Icon::Globe, 29., 30., 22., c.muted, 0.);
        } else {
            self.assets.flag(&emblem, group.code, 29., 30., 30.);
        }
        let ink = if group.available == 0 { c.muted } else { c.text };
        let size = if group.code.is_empty() { 14.2 / d.font.max(1.) } else { 16. };
        self.marquee(ui, d, ("country-title", group.code), (58., 30., 202.), name, size, ink, false, t.res.has_focus());
        d.label(357., 30., caption, 13.2 / d.font.max(1.), c.muted, RC);
        let d = &emblem;
        d.coin(378., 30., 12.5, group.selected || t.over());
        if group.selected {
            d.icon(Icon::Save, 378., 30., 13.5, BLACK, 0.);
        } else {
            d.arrow_head(378., 30., 11.2, if t.over() { BLACK } else { PURE });
        }
        if t.clicked() {
            if group.available == 1 {
                self.choose_row(v, &v.rows[group.candidate], list);
            } else {
                self.directory.opened[list.scope] = Some(group.code);
                self.audio.play(Cue::Open);
            }
        }
    }

    fn group_item(&mut self, ui: &Ui, d: &Canvas, v: &View, list: List<'_>, block: &Block, n: usize) {
        let key = block.key;
        let group = block.owner.map(|i| &v.groups[i]);
        let name = group.map_or(v.manual_title(), |g| g.name.as_str());
        let filtered = list.filtered || list.country.is_some();
        let folded = self.settings.collapsed.contains(&key);
        let c = d.c;
        let x = if group.is_some() { 30. } else { 9. };
        let right = if group.is_some() { 273. } else { 313. };
        let action = if folded { "Развернуть" } else { "Свернуть" };
        let t =
            self.hit(ui, d, ("collapse", key), d.rect(x, 4., right - x, 57.), Kind::Nav, &format!("{action} · {name}"));
        ui.ctx().accesskit_node_builder(t.res.id, |node| node.set_expanded(!folded));
        let frame = d.rect(0., 2., WIDTH, 60.);
        let echo = self.world.recoil(frame);
        t.panel(d, frame.translate(echo * d.k), 16., c.raised, 2.1, 1.7);
        if group.is_some() {
            let (icon, label) = Command::Reorder.presentation();
            let r = d.rect(1., 9., 27., 46.);
            let grip = ui
                .interact(r, ui.make_persistent_id(("grip", key)), Sense::click_and_drag())
                .on_hover_and_drag_cursor(CursorIcon::Grab);
            grip.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
            if grip.hovered() || grip.has_focus() {
                self.tip = Some((r, label.into()));
                d.border(r, 7., 1.4, ORANGE);
                if let Some(pos) = grip.hover_pos() {
                    d.rim(r.shrink(0.7 * d.k), 6.3, Glint { pos, strength: 1. });
                }
            }
            if grip.drag_started() {
                self.directory.drag = Some(key);
            }
            if grip.clicked()
                && let Some(g) = group
            {
                self.manage(g);
            }
            d.icon(icon, 15., 32., 15., c.muted, 0.);
        }
        let arrow = t.icon(d);
        let label_surface = t.content(d);
        let angle = self.scene.folds.get(&key).copied().unwrap_or_else(|| Fold::at(!folded)).rotation();
        arrow.coin(x + 9., 31.5, 11.3, !folded || t.over());
        arrow.icon(
            Icon::Chevron,
            x + 9.,
            31.5,
            11.,
            if folded && !t.over() { PURE } else { BLACK },
            (angle - 1.) * FRAC_PI_2,
        );
        self.marquee(
            ui,
            &label_surface,
            ("provider", key),
            (x + 26., 21., right - x - 29.),
            name,
            15.4,
            c.text,
            false,
            t.res.has_focus(),
        );
        let label = if filtered || n != block.total { format!("{n} из {}", block.total) } else { count(n) };
        let info = if let Some((done, all)) = self.checks.group(key) {
            format!("{label} · Пинг {done}/{all}")
        } else if let Some(g) = group {
            match (g.loading, g.failed, g.info.expire) {
                (true, _, _) => format!("{label} · Обновляем…"),
                (_, true, _) => format!("{label} · Сбой обновления"),
                _ if g.info.exhausted() => format!("{label} · Лимит исчерпан"),
                (_, _, Some(_)) => format!("{label} · {}", crate::groups::deadline(&g.info, crate::checks::now()).1),
                _ => label,
            }
        } else {
            label
        };
        let bad = group.is_some_and(|g| g.failed || g.info.expired(crate::checks::now()) || g.info.exhausted());
        self.marquee(
            ui,
            &label_surface,
            ("count", key),
            (x + 26., 44., right - x - 29.),
            &info,
            12.6,
            if bad { c.warning } else { c.muted },
            false,
            false,
        );
        self.tooltip(&t, format!("{action} · {name}"));
        if t.clicked() {
            self.scene.folds.entry(key).or_insert(Fold::at(!folded));
            ui.ctx().request_repaint();
            let set = &mut self.settings.collapsed;
            if folded {
                set.remove(&key);
                self.audio.play(Cue::Expand);
            } else {
                set.insert(key);
                self.audio.play(Cue::Collapse);
            }
        }
        self.group_ping(ui, d, v, key, d.rect(315., 12., 38., 40.), list.role);
        if let Some(group) = group {
            if self.tool(ui, d, ("update", key), d.rect(274., 12., 39., 40.), Command::Refresh) && !group.loading {
                self.send(Action::Refresh(key, None));
            }
            if self.tool(ui, d, ("manage", key), d.rect(355., 12., 40., 40.), Command::Manage) {
                self.manage(group);
            }
        } else if self.icon_button(
            ui,
            d,
            "rename-personal-group",
            d.rect(355., 12., 40., 40.),
            Icon::Rename,
            "Переименовать группу",
        ) {
            self.rename_manual(None, name);
        }
    }

    fn node_item(&mut self, ui: &Ui, d: &Canvas, v: &View, list: List<'_>, row: &Row) {
        let c = d.c;
        let id = row.id;
        let (code, country, _) = place(row, v);
        let issue = list.issue(row);
        let role = if v.double && v.entry == Some(id) {
            "Вход"
        } else if row.is_selected {
            if v.double { "Выход" } else { "Выбран" }
        } else {
            ""
        };
        let selected = !role.is_empty();
        let mut access = format!("{} · {country} · {}", row.name, v.source(row));
        if !role.is_empty() {
            access.push_str(&format!(" · {role}"));
        }
        if let Some(reason) = issue {
            access.push_str(&format!(" · {reason}"));
        }
        let t = self.hit(ui, d, ("node", id), d.rect(0., 3., 260., 62.), Kind::Card, &access);
        let card = d.rect(0., 1.5, WIDTH, ROW_H - 4.);
        d.elastic(card, t.pose, || {
            d.panel(card, 15.5, if selected || t.over() { c.raised } else { c.plate }, 1.8, 1.35);
            if selected {
                d.border(card, 15.5, 1.9, if c.light { rgb(0xcd9800) } else { YELLOW });
            }
        });
        let mark = t.icon(d);
        let content = t.content(d);
        let first_is_flag = row.name.graphemes(true).next().and_then(country::flag_code) == Some(code);
        let has_flag = row.name.graphemes(true).any(|s| country::flag_code(s) == Some(code));
        let name = if first_is_flag { crate::home::without_flag(&row.name, code) } else { &row.name };
        if code.is_empty() || (has_flag && !first_is_flag) {
            mark.icon(Icon::Globe, 24., 32., 19., c.muted, 0.);
        } else {
            self.assets.flag(&mark, code, 24., 32., 26.);
        }
        let name = if name.is_empty() { country } else { name };
        self.marquee(
            ui,
            &content,
            ("node-name", id),
            (48., 21.5, 209.),
            name,
            15.6,
            if issue.is_some() { c.muted } else { c.text },
            t.res.hovered(),
            t.res.has_focus(),
        );
        let mut detail = if role.is_empty() { String::new() } else { format!("{role} · ") };
        if let Some(e) = issue {
            detail.push_str(match e {
                zzzvpn_core::server::RouteError::Same => "Занят",
                zzzvpn_core::server::RouteError::Udp => "Требуется UDP",
                _ => "Несовместим",
            });
            detail.push_str(" · ");
        }
        detail.push_str(country);
        if self.directory.needs_source(id) {
            detail.push_str(" · ");
            detail.push_str(v.source(row));
        }
        self.marquee(
            ui,
            &content,
            ("node-country", id),
            (48., 45., 208.),
            &detail,
            12.6,
            if issue.is_some() {
                c.warning
            } else if selected && !c.light {
                YELLOW
            } else {
                c.muted
            },
            false,
            t.res.has_focus(),
        );
        if let Some(reason) = issue {
            self.tooltip(&t, format!("{}\n{reason}", row.name));
        } else if t.over() {
            self.tooltip(&t, format!("{}\n{country} · {}", row.name, v.source(row)));
        }
        self.ping(ui, d, v, row, list.role, d.rect(261., 12., 54., 42.));
        let fave = self.settings.stars.contains(&id);
        if self.tool(ui, d, ("star", id), d.rect(316., 12., 40., 42.), Command::Star(fave)) {
            self.star(id);
        }
        if self.tool(ui, d, ("info", id), d.rect(357., 12., 40., 42.), Command::Info) || t.res.secondary_clicked() {
            self.open(Popup::Details(id));
        } else if t.clicked() {
            self.choose_row(v, row, list);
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use zzzvpn_core::server::{Hop as Transport, RouteError, Server};
    fn node(id: u64, group: u64, kind: &str, country: &'static str) -> Row {
        let options = serde_json::json!({"type":kind,"server":format!("n{group}.invalid"),"port":443});
        let server = Server::new("safe", options.as_object().unwrap().clone()).unwrap();
        Row {
            version: id,
            id,
            subscription: Some(id),
            country,
            name: format!("{country} Lab"),
            is_selected: false,
            hop: Transport::from_server(&server, group),
            details: server.details(),
        }
    }
    #[test]
    fn either_role_can_be_chosen_first_without_changing_the_other() {
        let mut v = View {
            double: true,
            rows: Arc::new(vec![node(1, 1, "trojan", "DE"), node(2, 2, "trojan", "DE")]),
            ..Default::default()
        };
        let entry = |v: &View| List::new(v, 3, Some(Popup::Pick(Hop::Entry))).decision(&v.rows[0]);
        let exit = |v: &View| List::new(v, 4, Some(Popup::Pick(Hop::Exit))).decision(&v.rows[1]);
        assert!(matches!(entry(&v), Ok(Action::Draft(Some(1), None))));
        assert!(matches!(exit(&v), Ok(Action::Draft(None, Some(2)))));
        v.entry = Some(1);
        assert!(matches!(exit(&v), Ok(Action::Pair(1, 2))));
        v.entry = None;
        Arc::make_mut(&mut v.rows)[1].is_selected = true;
        assert!(matches!(entry(&v), Ok(Action::Pair(1, 2))));
    }
    #[test]
    fn one_eligible_node_in_the_country_is_not_the_same_as_one_row() {
        let mut v = View {
            double: true,
            rows: Arc::new(vec![
                node(1, 1, "http", "DE"),
                node(2, 2, "wireguard", "DE"),
                node(3, 2, "wireguard", "DE"),
                node(4, 4, "trojan", "DE"),
                node(5, 5, "trojan", ""),
            ]),
            ..Default::default()
        };
        Arc::make_mut(&mut v.rows)[1].is_selected = true;
        let list = List::new(&v, 3, Some(Popup::Pick(Hop::Entry)));
        assert_eq!(list.issue(&v.rows[0]), Some(RouteError::Udp));
        assert_eq!(list.issue(&v.rows[2]), Some(RouteError::Same));
        let groups = countries(&v, &[Block { key: 1, owner: None, rows: vec![0, 1, 2, 3, 4], total: 5 }], list);
        assert_eq!(groups.len(), 2);
        assert_eq!((groups[0].code, groups[0].available, groups[0].total, groups[0].candidate), ("DE", 1, 4, 3));
        assert_eq!(groups[1].code, "");
        assert!(matches!(list.decision(&v.rows[3]), Ok(Action::Pair(4, 2))));
    }
}
