//! One power surface and one route selection, including incomplete chains.
use crate::{
    art::{CC, Canvas, Icon},
    audio::Cue,
    controller::{Action, Row, View},
    groups::Hop,
    physics::{Kind, Pose},
    theme::*,
    visual::Face,
    window::{Popup, Window},
};
use eframe::egui::*;
use unicode_segmentation::UnicodeSegmentation;
use zzzvpn_core::{country, ipc::Phase};

pub fn place<'a>(row: &'a Row, _v: &View) -> (&'a str, &'a str, &'a str) {
    let code = row.country;
    let Some(name) = country::russian_name(code) else {
        return ("", "Страна не определена", &row.name);
    };
    let city = without_flag(&row.name, code).trim();
    let city = city
        .split_once([' ', '-', '·', '|'])
        .and_then(|(first, rest)| first.eq_ignore_ascii_case(code).then_some(rest.trim_matches([' ', '-', '·', '|'])))
        .unwrap_or(city);
    (code, name, city)
}
pub fn without_flag<'a>(text: &'a str, code: &str) -> &'a str {
    let t = text.trim();
    if let Some(first) = t.graphemes(true).next()
        && country::flag_code(first) == Some(code)
    {
        return t[first.len()..].trim_start_matches([' ', '-', '·', '|']);
    }
    t
}

#[derive(Clone, Copy)]
struct Geometry {
    top: f32,
    diameter: f32,
    status: f32,
    segment: f32,
    rows: f32,
    row_height: f32,
    gap: f32,
    end: f32,
}
impl Geometry {
    // Scale the fitted diameter before positioning the dial and its controls.
    // The paint, input, focus ring and effects share this same geometry.
    const POWER_SCALE: f32 = 0.80;

    fn wide_diameter(height: f32) -> f32 {
        (height - 115.).clamp(170., 314.) * Self::POWER_SCALE
    }

    fn new(height: f32, pair: bool, font: f32) -> Self {
        let amount = ((height - 454.) / 277.).clamp(0., 1.);
        let gap = if pair { 11. + 3. * amount } else { 0. };
        let row_height = (64. + 19.5 * amount) * font.clamp(1., 1.065);
        let rows_height = if pair { row_height * 2. + gap } else { row_height };
        let after = 12. + 18.3 * amount;
        let before = 32. + 13.15 * amount;
        let status_gap = 26. + 6.7 * amount;
        let fixed = status_gap + before + 53. + after + rows_height;
        let fitted = (height - fixed - 19. - if pair { 62. * amount } else { 109. * amount }).clamp(124., 268.1);
        let diameter = fitted * Self::POWER_SCALE;
        let top = ((height - diameter - fixed) * if pair { 0.43 } else { 0.377 }).max(10.);
        let status = top + diameter + status_gap;
        let segment = status + before;
        let rows = segment + 53. + after;
        Self { top, diameter, status, segment, rows, row_height, gap, end: rows + rows_height + 9. }
    }
}
impl Window {
    pub(crate) fn wide_power(&mut self, ui: &Ui, d: &Canvas, v: &View, height: f32) {
        let diameter = Geometry::wide_diameter(height);
        let top = ((height - diameter - 55.) * 0.46).max(8.);
        let geo = Geometry { diameter, top, status: top + diameter + 39., ..Geometry::new(height, v.double, d.font) };
        self.power_surface(ui, d, v, geo);
    }
    pub fn home(&mut self, ui: &mut Ui, d: &Canvas, v: &View, landscape: bool) {
        let available = ui.max_rect().height() / d.k;
        let mut geo = Geometry::new(available, v.double, d.font);
        if landscape {
            geo.row_height = 83. * d.font.clamp(1., 1.09);
            geo.gap = 16.;
            let stack = 53. + 31. + geo.row_height + if v.double { geo.row_height + geo.gap } else { 0. };
            geo.segment = ((available - stack) * 0.46).max(7.);
            geo.rows = geo.segment + 84.;
            geo.end = geo.segment + stack + 10.;
        }
        ScrollArea::vertical().id_salt(("home", v.double, landscape)).auto_shrink(false).show(ui, |ui| {
            let p = Canvas { o: ui.max_rect().min, p: d.p.with_clip_rect(ui.clip_rect()), ..d.clone() };
            if !landscape {
                self.power_surface(ui, &p, v, geo);
            }
            self.route_mode(ui, &p, v, geo.segment);
            let one = geo.row_height;
            let a = geo.rows;
            if v.double {
                let b = a + one + geo.gap;
                self.route_row(ui, &p, v, Some(Hop::Entry), a, one);
                self.route_row(ui, &p, v, Some(Hop::Exit), b, one);
                let cy = (a + one + b) * 0.5;
                let swap = self.hit(
                    ui,
                    &p,
                    "swap",
                    p.rect(340., cy - 21., 42., 42.),
                    Kind::Toggle,
                    "Поменять вход и выход местами",
                );
                let check = match (v.entry_row(), v.selected()) {
                    (Some(a), Some(b)) => v.compatible(b.id, a.id).map(|_| (b.id, a.id)).map_err(|e| e.to_string()),
                    _ => Err("Сначала выберите вход и выход".into()),
                };
                let color = if swap.over() || check.is_ok() { YELLOW } else { d.c.raised };
                p.dot(361., cy + 1.8, 24., BLACK);
                p.dot(361., cy, 20., color);
                p.icon(Icon::Swap, 361., cy, 17.5, if swap.over() || check.is_ok() { BLACK } else { d.c.muted }, 0.);
                self.tooltip(&swap, check.as_ref().map_or_else(|e| e.clone(), |_| "Поменять местами".to_owned()));
                if swap.clicked() {
                    match check {
                        Ok((a, b)) => {
                            self.route_action(v, Action::Pair(a, b));
                            self.audio.play(Cue::Pick);
                        }
                        Err(e) => self.notify(e, true),
                    }
                }
            } else {
                self.route_row(ui, &p, v, None, a, one);
            }
            ui.set_height(geo.end * d.k);
        });
    }
    fn power_surface(&mut self, ui: &Ui, d: &Canvas, v: &View, geo: Geometry) {
        let c = d.c;
        let phase = if (self.pending_mode.is_some() || self.pending_route.is_some()) && v.status.phase.is_active() {
            Phase::Connecting
        } else {
            v.status.phase
        };
        let ink = match phase {
            Phase::Connected => LIME,
            Phase::Failed => RED,
            Phase::Connecting | Phase::Disconnecting => ORANGE,
            _ => PURE,
        };
        let r = geo.diameter * 0.5;
        let y = geo.top + r;
        let t = self.hit(
            ui,
            d,
            "power",
            d.rect(222.8 - r, y - r, geo.diameter, geo.diameter),
            Kind::Power,
            crate::tray::label(phase),
        );
        if t.clicked() && t.res.hover_pos().is_none_or(|p| p.distance(d.xy(222.8, y)) <= r * d.k * 1.02) && !v.applying
        {
            self.toggle(v);
        }
        let pose = crate::power_fx::face_pose(v, &t);
        let core = self.body("core", Kind::Core);
        let mut machine = d.clone();
        machine.o = d.xy(222.8 + pose.delta.x, y + pose.delta.y);
        machine.k *= r / 119. * (pose.scale() + self.impact.x * 0.05);
        machine.font = 1.;
        self.update_power(ui, &machine, &t, v, phase);
        self.mechanism(&machine, phase, ink, pose, core);
        if t.res.has_focus() && !t.res.hovered() {
            machine.ring(0., 0., 124., 2.8, ORANGE);
        }
        let error = phase == Phase::Failed;
        let status = match phase {
            _ if v.auto_pending && !phase.is_active() => "Ожидание сети",
            Phase::Connected if v.staging => "Подключён один сервер",
            Phase::Connected => "Подключено",
            Phase::Disconnected => "Отключено",
            Phase::Connecting => "Подключение…",
            Phase::Disconnecting => "Отключение…",
            Phase::Failed if self.last_error.contains("Служба") => "Служба недоступна",
            Phase::Failed if self.last_error.contains("интернет") => "Нет интернета",
            Phase::Failed if self.last_error.contains("не отвечает") => "Сервер не отвечает",
            Phase::Failed if self.lost => "Связь прервалась",
            Phase::Failed => "Ошибка подключения",
        };
        let y = geo.status;
        let hit = self.hit(
            ui,
            d,
            "connection-info",
            d.rect(24., y - 20., 400., 42.),
            Kind::Text,
            if error { "Подробнее об ошибке" } else { "Сведения о подключении" },
        );
        let font = if v.staging || error { 24.5 } else { 29.6 };
        let r = d.word(
            218.1,
            y,
            status,
            font * d.font,
            if error { 283. } else { 342. },
            if error { c.warning } else { c.text },
            CC,
            Face::Status,
        );
        let x = (r.right() - d.o.x) / d.k + 19.;
        d.arrow_head(x, y + 1.6, 12.4, if hit.over() { if c.light { BLACK } else { YELLOW } } else { c.text });
        if error {
            self.tooltip(&hit, "Подробнее об ошибке");
        }
        if hit.clicked() {
            if error { self.open(Popup::Fault) } else { self.show_section(crate::pages::Section::Diagnostics) }
        }
    }

    fn route_mode(&mut self, ui: &Ui, d: &Canvas, v: &View, y: f32) {
        let track = d.rect(18., y, 415.5, 53.);
        d.panel(track, 26.5, d.c.plate, 2.7, 1.35);
        for (index, (name, icon)) in [("Обычный", Icon::Single), ("Двойной VPN", Icon::Chain)].into_iter().enumerate()
        {
            let pair = index == 1;
            let selected = v.double == pair;
            let x = if pair { 226. } else { 18. };
            let t = self.hit(ui, d, ("mode-route", index), d.rect(x, y + 0.9, 207.5, 51.), Kind::Toggle, name);
            t.res.widget_info(|| WidgetInfo::selected(Role::RadioButton, t.res.enabled(), selected, name));
            let ink = if selected {
                BLACK
            } else if t.over() {
                d.c.text
            } else {
                d.c.muted
            };
            let shrink = if t.res.is_pointer_button_down_on() { 1.1 } else { 0. };
            if selected {
                let r = d.rect(if pair { 220. } else { 20.7 }, y + 2.7, 210.3, 44.9).shrink(shrink * d.k);
                d.fin(r.translate(vec2(0., 2.05 * d.k)), pair, BLACK, 2.9, false);
                d.fin(r, pair, YELLOW, 2.6, true);
            }
            let center = y + 24.7;
            let mark = if pair { 264. } else { 59.8 };
            d.icon(icon, mark, center, if pair { 22.8 } else { 21.7 }, ink, 0.);
            let (cx, size, width) = if pair { (347.9, 17.5, 132.) } else { (131.4, 19.78, 109.) };
            d.word(
                cx,
                center + 0.25,
                name,
                size * d.font,
                width,
                ink,
                CC,
                if selected { Face::Heading } else { Face::Control },
            );
            if t.clicked() && !selected {
                self.audio.play(Cue::Switch(pair));
                self.route_action(v, if pair { v.double_action() } else { Action::Single });
            }
        }
    }
    fn route_row(&mut self, ui: &Ui, d: &Canvas, v: &View, hop: Option<Hop>, y: f32, h: f32) {
        let (role, row, popup) = match hop {
            Some(Hop::Entry) => ("Вход", v.entry_row(), Popup::Pick(Hop::Entry)),
            Some(Hop::Exit) => ("Выход", v.selected(), Popup::Pick(Hop::Exit)),
            None => ("Страна", v.selected(), Popup::Quick),
        };
        let center = y + h * 0.5;
        let label = row.map_or("Выбрать страну", |r| place(r, v).1);
        let access = format!("{role} · {label} {}", row.map_or("", |r| r.name.as_str()));
        let t = self.hit(ui, d, ("country", hop), d.rect(14.8, y, 419., h), Kind::Card, &access);
        let c = d.c;
        d.panel(t.rect, 20., if t.over() { c.raised } else { c.plate }, 2.45, 0.95);
        let mut detail = String::new();
        if let Some(row) = row {
            let (cc, _, city) = place(row, v);
            let show_flag = !cc.is_empty() && !city.graphemes(true).any(|s| country::flag_code(s) == Some(cc));
            if show_flag {
                self.assets.flag(d, cc, 63.5, center, 44.8);
            } else {
                d.icon(Icon::Globe, 63.5, center, 27., c.muted, 0.);
            }
            if !city.is_empty() && city != label {
                detail.push_str(city);
            }
            if row.subscription.is_some() {
                if !detail.is_empty() {
                    detail.push_str(" · ");
                }
                detail.push_str(v.source(row));
            }
        } else {
            d.icon(Icon::Globe, 63.5, center, 28., c.muted, 0.);
        }
        let y = if detail.is_empty() { center } else { center - h.min(84.) * 0.173 };
        let width = if hop.is_some() { 250. } else { 267. };
        let size = if row.is_none_or(|r| r.country.is_empty()) { 16.4 } else { 19.85 };
        let key = format!("{role} · {label}");
        self.marquee(ui, d, ("heading", hop), (106., y, width), &key, size, c.text, true, t.res.has_focus());
        if !detail.is_empty() {
            self.marquee_line(
                ui,
                d,
                ("city", hop),
                (106., center + h.min(84.) * 0.134, width),
                &detail,
                15.95,
                c.muted,
                true,
                t.res.has_focus(),
                false,
            );
        }
        let hot = t.over();
        d.dot(400.5, center, 15.2, if hot { YELLOW } else { rgb(0x0d0c0e) });
        let ink = if hot { BLACK } else { PURE };
        match hop {
            Some(Hop::Entry) => d.icon(Icon::Entry, 400.5, center, 16., ink, 0.),
            Some(Hop::Exit) => d.icon(Icon::Exit, 400.5, center, 16., ink, 0.),
            None => d.arrow_head(400.5, center, 14.2, ink),
        }
        if t.clicked() {
            self.open(popup);
        }
    }
    pub(crate) fn mechanism(&self, d: &Canvas, phase: Phase, ink: Ink, p: Pose, core: Pose) {
        let lit = ink;
        let t = if self.settings.reduced { 0. } else { self.time };
        crate::dial::draw(d, lit, phase, if self.settings.reduced { 0. } else { self.spin }, t, p.hover, p.press);
        // Keep a calm, recessed centre at rest. The moving surface is confined
        // to the transient and connected states.
        if phase != Phase::Disconnected || p.press > 0.02 || self.power_fx.show_transition() && self.phase_age < 0.48 {
            let face = d.fade(if phase == Phase::Disconnected { p.press * 0.32 } else { 0.40 });
            self.power_fx.paint(&face, phase);
        }
        let displacement = (core.delta - p.delta) * 0.28 + vec2(0., core.lag * 0.2);
        crate::dial::symbol(d, phase, lit, displacement, core.angle * 0.66, self.unlock.x);
    }
}

#[test]
fn power_size_matches_the_selected_preview_in_both_orientations() {
    let body = |size: Vec2| size.y / crate::layout::column_scale(size) - crate::shell::TOP - crate::shell::BOTTOM;
    for pair in [false, true] {
        let g = Geometry::new(body(vec2(448., 926.)), pair, 1.);
        assert!((g.diameter - 214.48).abs() < 0.01);
        assert!(g.top + g.diameter < g.status - 20.);
    }
    let size = vec2(754., 558.);
    let wide = Geometry::wide_diameter(body(size)) * crate::layout::column_scale(size);
    assert_eq!(wide.round(), 209.);
}

#[test]
fn minimum_and_standard_sizes_fit_both_routes() {
    for size in [vec2(364., 524.), vec2(448., 926.), vec2(640., 700.), vec2(1920., 1080.)] {
        let k = crate::layout::column_scale(size);
        let h = size.y / k - crate::shell::TOP - crate::shell::BOTTOM;
        for pair in [false, true] {
            for font in [0.85, 1., 1.2] {
                let g = Geometry::new(h, pair, font);
                assert!(g.top >= 10. && g.diameter >= 122.);
                assert!(g.end <= h, "{size:?} {pair} {font} end={} h={h}", g.end);
            }
        }
    }
}
