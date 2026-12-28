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
    pub fn sort_button(&mut self, ui: &Ui, d: &Canvas, scope: usize, r: Rect) {
        let order = &self.settings.order[scope];
        let active = order != &Order::default();
        let text = if !active {
            "Сортировка"
        } else if order.sort == Sort::Original {
            "Фильтры •"
        } else {
            order.sort.caption()
        };
        if self.button(ui, d, ("sort", scope), r, text, active) {
            self.sort_open = Some(scope);
            self.audio.play(crate::audio::Cue::Open);
        }
    }
    pub fn sort_menu(&mut self, ui: &mut Ui, d: &Canvas, v: &View, scope: usize, screen: Rect) {
        self.tip = None;
        d.fill(screen, 0., alpha(BLACK, 0.68));
        let k = d.k.min((screen.width() - 18.) / 393.).min((screen.height() - 20.) / 546.);
        let a = Canvas { o: screen.center() - vec2(196., 273.) * k, k, font: d.font.min(1.09), ..d.clone() };
        let rect = a.rect(0., 0., 392., 546.);
        a.plate(rect, 24., d.c.plate, 7.);
        a.stripes(24., 23., 3, 14., if d.c.light { BLACK } else { YELLOW });
        a.title(69., 30., "Сортировка", 22., d.c.text, LC);
        if self.icon_button(ui, &a, "sort-close", a.rect(337., 12., 38., 38.), Icon::Close, "Закрыть сортировку")
        {
            self.sort_open = None;
            return;
        }
        let mut order = self.settings.order[scope].clone();
        for (i, s) in [Sort::Original, Sort::Fast, Sort::Slow, Sort::Country, Sort::Reverse].into_iter().enumerate() {
            let (x, y, w) = if i == 0 {
                (20., 61., 352.)
            } else {
                (20. + ((i - 1) % 2) as f32 * 180., 61. + i.div_ceil(2) as f32 * 45., 172.)
            };
            if self.button(ui, &a, ("sort-item", i), a.rect(x, y, w, 37.), s.caption(), order.sort == s) {
                if i == 0 { order = Order::default() } else { order.sort = s }
            }
        }
        order.favorites_first = self.switch(ui, &a, (23., 218., 344.), "Сначала избранные", order.favorites_first);
        if scope == 1 {
            a.label(23., 259., "Только избранные · этот раздел", 14., d.c.muted, LC);
        } else {
            order.only = self.switch(ui, &a, (23., 259., 344.), "Только избранные", order.only);
        }
        a.title(23., 302., "Страна", 16., d.c.text, LC);
        let mut countries: BTreeMap<&str, &str> = BTreeMap::new();
        for row in v.rows.iter() {
            let (code, name, _) = place(row, v);
            if code.is_empty() {
                countries.insert("Без страны", "");
            } else {
                countries.insert(name, code);
            }
        }
        let rect = a.rect(20., 323., 352., 141.);
        let mut inside = ui.new_child(UiBuilder::new().id_salt("sort-countries").max_rect(rect));
        ScrollArea::vertical().id_salt(("country", scope)).auto_shrink(false).show(&mut inside, |ui| {
            let b = Canvas { o: ui.max_rect().min, p: a.p.with_clip_rect(ui.clip_rect()), ..a.clone() };
            let mut y = 0.;
            for (i, (label, code)) in std::iter::once(("Все страны", None))
                .chain(countries.into_iter().map(|(name, code)| (name, Some(code))))
                .enumerate()
            {
                if self.button(
                    ui,
                    &b,
                    ("country", i),
                    b.rect(1., y, 332., 35.),
                    label,
                    order.country.as_deref() == code,
                ) {
                    order.country = code.map(str::to_owned);
                }
                y += 41.;
            }
            ui.set_height(y * b.k);
        });
        if self.button(ui, &a, "sort-done", a.rect(20., 485., 352., 41.), "Готово", true) {
            self.sort_open = None;
            self.audio.play(crate::audio::Cue::Close);
        }
        if self.settings.order[scope] != order {
            self.settings.order[scope] = order;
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
