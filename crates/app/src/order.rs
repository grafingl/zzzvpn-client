use crate::{
    art::{Canvas, Icon, LC},
    checks::{Checks, now},
    controller::{Row, View},
    home::place,
    theme::*,
    window::Window,
};
use eframe::egui::*;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use zzzvpn_core::probe::Role as ProbeRole;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sort {
    #[default]
    Original,
    Fast,
    Slow,
    Country,
    Reverse,
}
impl Sort {
    fn caption(self) -> &'static str {
        match self {
            Sort::Original => "По умолчанию",
            Sort::Fast => "Сначала быстрые",
            Sort::Slow => "Сначала медленные",
            Sort::Country => "Страна от А до Я",
            Sort::Reverse => "Страна от Я до А",
        }
    }
}
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Order {
    pub sort: Sort,
    pub favorites_first: bool,
    pub only: bool,
    pub country: Option<String>,
}
pub struct ListMode<'a> {
    pub favorites: &'a BTreeSet<u64>,
    pub scope: usize,
    pub role: ProbeRole,
    pub order: &'a Order,
    pub checks: &'a Checks,
    pub pressed: bool,
}
fn ranked<T: Ord>(a: Option<T>, b: Option<T>, rev: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            if rev {
                b.cmp(&a)
            } else {
                a.cmp(&b)
            }
        }
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        _ => Ordering::Equal,
    }
}
impl ListMode<'_> {
    pub fn accept(&self, row: &Row, v: &View) -> bool {
        if (self.scope == 1 || self.order.only) && !self.favorites.contains(&row.id) {
            return false;
        }
        if let Some(country) = &self.order.country
            && place(row, v).0 != country
        {
            return false;
        }
        true
    }
    pub fn sort(&self, rows: &mut [usize], v: &View) {
        let s = self.order.sort;
        let time = now();
        if s == Sort::Original && !self.order.favorites_first {
            return;
        }
        let ms = |row: &Row| self.checks.at(v, row, self.role).and_then(|sample| sample.ms(time));
        let country = |row: &Row| zzzvpn_core::country::russian_name(place(row, v).0);
        rows.sort_by(|&a, &b| {
            let (a, b) = (&v.rows[a], &v.rows[b]);
            if self.order.favorites_first {
                let first = self.favorites.contains(&b.id).cmp(&self.favorites.contains(&a.id));
                if !first.is_eq() {
                    return first;
                }
            }
            match s {
                Sort::Original => Ordering::Equal,
                Sort::Country | Sort::Reverse => ranked(country(a), country(b), s == Sort::Reverse),
                Sort::Fast | Sort::Slow => ranked(ms(a), ms(b), s == Sort::Slow),
            }
        });
    }
}
impl Window {
    pub fn sort_menu(&mut self, ui: &mut Ui, d: &Canvas, v: &View, scope: usize, screen: Rect) {
        self.tip = None;
        let filter = self.directory.filter_first;
        let (title, icon) = if filter {
            ("Фильтр по стране", Icon::Filter)
        } else {
            ("Сортировка", Icon::Sort)
        };
        d.icon(icon, 36., 29., 20., d.c.text, 0.);
        d.title(64., 29., title, 21., d.c.text, LC);
        if self.icon_button(ui, d, "filter-close", d.rect(383., 8., 40., 40.), Icon::Close, "Закрыть") {
            self.sort_open = None;
            return;
        }
        let mut order = self.settings.order[scope].clone();
        let bottom = screen.height() / d.k - 58.;
        let bounds = d.rect(22., 66., 405., bottom - 72.);
        let mut child = ui.new_child(UiBuilder::new().id_salt(("order", scope, filter)).max_rect(bounds));
        child.set_clip_rect(bounds);
        ScrollArea::vertical().id_salt(("choices", scope, filter)).auto_shrink(false).show(&mut child, |ui| {
            let p = Canvas { o: ui.max_rect().min, p: d.p.with_clip_rect(ui.clip_rect()), ..d.clone() };
            let mut y = 0.;
            if filter {
                let mut countries = BTreeMap::new();
                for row in v.rows.iter() {
                    let (code, name, _) = place(row, v);
                    countries.insert(name, code);
                }
                for (title, code) in std::iter::once(("Все страны", None))
                    .chain(countries.into_iter().map(|(name, code)| (name, Some(code))))
                {
                    let t =
                        self.hit(ui, &p, ("filter", code), p.rect(0., y, 391., 47.), crate::physics::Kind::Nav, title);
                    let on = order.country.as_deref() == code;
                    t.panel(
                        &p,
                        t.res.rect.shrink(p.k),
                        13.,
                        if on || t.over() { p.c.raised } else { p.c.plate },
                        1.7,
                        1.3,
                    );
                    let icon = t.icon(&p);
                    let p = t.content(&p);
                    if on {
                        p.coin(367., y + 23., 13., true);
                    }
                    if let Some(cc) = code.filter(|cc| !cc.is_empty()) {
                        self.assets.flag(&icon, cc, 28., y + 23., 25.);
                    } else {
                        p.icon(Icon::Globe, 28., y + 23., 18., p.c.muted, 0.);
                    }
                    self.marquee(
                        ui,
                        &p,
                        ("filter-name", code),
                        (56., y + 23., 279.),
                        title,
                        15.,
                        p.c.text,
                        false,
                        t.res.has_focus(),
                    );
                    if on {
                        p.icon(Icon::Save, 367., y + 23., 14., BLACK, 0.);
                    }
                    if t.clicked() {
                        order.country = code.map(str::to_owned);
                    }
                    y += 51.;
                }
            } else {
                for (i, s) in
                    [Sort::Original, Sort::Fast, Sort::Slow, Sort::Country, Sort::Reverse].into_iter().enumerate()
                {
                    if self.button(ui, &p, ("sort", i), p.rect(2., y + 3., 389., 43.), s.caption(), order.sort == s) {
                        order.sort = s;
                        if s == Sort::Original {
                            order.favorites_first = false;
                        }
                    }
                    y += 53.;
                }
                y += 20.;
                order.favorites_first = self.switch(ui, &p, (8., y, 374.), "Сначала избранные", order.favorites_first);
                y += 41.;
                p.wrap(
                    9.,
                    y,
                    370.,
                    "Порядок подписок сохраняется. Сортировка действует внутри каждой группы.",
                    14.,
                    d.c.muted,
                );
                y += 83.;
            }
            ui.set_height((y + 8.) * p.k);
        });
        if self.button(ui, d, "reset-order", d.rect(22., bottom, 194., 44.), "Сбросить", false) {
            if filter {
                order.country = None;
            } else {
                order.sort = Sort::Original;
                order.favorites_first = false;
            }
        }
        if self.button(ui, d, "sort-done", d.rect(226., bottom, 198., 44.), "Готово", true) {
            self.sort_open = None;
            self.audio.play(crate::audio::Cue::Close);
        }
        if self.settings.order[scope] != order {
            self.settings.order[scope] = order;
            self.directory.opened[scope] = None;
            self.directory.scroll_top[scope] = true;
            self.directory.invalidate();
            self.audio.play(crate::audio::Cue::Tab);
        }
    }
}
#[test]
fn unavailable_is_last_even_in_reverse_and_ties_are_stable() {
    for rev in [true, false] {
        assert!(ranked(None, Some(12u32), rev).is_gt());
        assert!(ranked(Some(12), None, rev).is_lt());
        assert!(ranked(Some(12), Some(12), rev).is_eq());
    }
    assert!(ranked(Some(12), Some(32), false).is_lt());
    assert!(ranked(Some(12), Some(32), true).is_gt());
}
