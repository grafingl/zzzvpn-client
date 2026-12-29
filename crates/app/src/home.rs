//! One power surface and one route selection, including incomplete chains.
use crate::{
    art::{CC, Canvas, Icon},
    audio::Cue,
    controller::{Action, Row, View},
    groups::Hop,
    physics::{Kind, Pose},
    scene::{Signal, smooth},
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

/// Keep provider details in the existing fault sheet. A recommendation
/// later in a message ("check the internet") is not itself the cause.
fn fault_label(text: &str, lost: bool) -> &'static str {
    let cause = text.split(['.', '\n']).next().unwrap_or_default().to_lowercase();
    if cause.contains("друг") && cause.contains("сеанс") {
        "VPN в другом сеансе"
    } else if cause.contains("не подтвердила режим") {
        "Режим не подтверждён"
    } else if cause.contains("служб") {
        "Служба недоступна"
    } else if cause.contains("не отвечает") {
        "Сервер не отвечает"
    } else if cause.contains("адрес") && cause.contains("не найден") {
        "Адрес не найден"
    } else if cause.contains("сертификат") {
        "Ошибка сертификата"
    } else if cause.contains("отклонил вход") {
        "Вход отклонён"
    } else if cause.contains("не подходят") {
        "Ошибка настроек"
    } else if cause.contains("интернет") {
        "Нет интернета"
    } else if cause.contains("прокси") {
        "Ошибка прокси"
    } else if cause.contains("маршрутизац") {
        "Ошибка маршрута"
    } else if cause.contains("утечек") || cause.contains("правила защиты") {
        "Ошибка защиты"
    } else if cause.contains("повреждены") {
        "Повреждены файлы"
    } else if cause.contains("запустить") {
        "Ошибка запуска"
    } else if lost || cause.contains("прервалась") {
        "Связь прервалась"
    } else {
        "Ошибка подключения"
    }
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
    fn frame(height: f32, landscape: bool, font: f32, t: f32) -> Self {
        let fit = |pair| {
            let mut geo = Self::new(height, pair, font);
            if landscape {
                geo.row_height = 83. * font.clamp(1., 1.09);
                geo.gap = 16.;
                let stack = 53. + 31. + geo.row_height + if pair { geo.row_height + geo.gap } else { 0. };
                geo.segment = ((height - stack) * 0.46).max(7.);
                geo.rows = geo.segment + 84.;
                geo.end = geo.segment + stack + 10.;
            }
            geo
        };
        let (a, b) = (fit(false), fit(true));
        let at = |x: f32, y: f32| x + (y - x) * t;
        Self {
            top: at(a.top, b.top),
            diameter: at(a.diameter, b.diameter),
            status: at(a.status, b.status),
            segment: at(a.segment, b.segment),
            rows: at(a.rows, b.rows),
            row_height: b.row_height,
            gap: b.gap,
            end: at(a.end, b.end),
        }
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
        let motion = self.scene.route;
        let progress = motion.layout();
        let geo = Geometry::frame(available, landscape, d.font, progress);
        ScrollArea::vertical().id_salt(("home", landscape)).auto_shrink(false).show(ui, |ui| {
            let p = Canvas { o: ui.max_rect().min, p: d.p.with_clip_rect(ui.clip_rect()), ..d.clone() };
            if !landscape {
                self.power_surface(ui, &p, v, geo);
            }
            self.route_mode(ui, &p, v, geo.segment);
            let one = geo.row_height;
            let a = geo.rows;
            let b = a + (one + geo.gap) * progress;
            let (remaining, arc) = motion.swap();
            let shift = 32. * arc;
            let mut stack = |this: &mut Self, entry: bool| {
                let mut layer = p.clone();
                let hop = if entry { Some(Hop::Entry) } else { v.double.then_some(Hop::Exit) };
                let top = if entry { a + (b - a) * remaining } else { b - (b - a) * remaining };
                // Keep the rear plate behind the selected country until there
                // is space. It may still be visible while folding, never active.
                let mut sub = ui.new_child(UiBuilder::new().id_salt(("hop", entry)).max_rect(ui.max_rect()));
                if entry && arc.abs() < 0.001 {
                    sub.set_clip_rect(ui.clip_rect().intersect(p.rect(0., a, 448., (b - a).max(0.))));
                    if !v.double || progress < 0.52 {
                        sub.disable();
                    }
                    layer = layer.fade(smooth(progress * 2.35));
                }
                let dx = if entry { shift } else { -shift };
                if dx < 0. {
                    layer = layer.fade(1. - 0.45 * arc.abs());
                }
                let visible = if dx < 0. {
                    smooth((((1. - 2. * remaining).abs() * (b - a) / one) - 0.58) / 0.38)
                } else if entry && dx == 0. {
                    smooth(((b - a) / one - 0.60) / 0.31)
                } else {
                    1.
                };
                if (entry && !v.double) || (dx < 0. && visible < 0.20) {
                    sub.disable();
                }
                this.route_row(&sub, &layer, v, hop, top, one, dx, visible);
            };
            if progress > 0.0001 && arc <= 0. {
                stack(self, true);
            }
            stack(self, false);
            if progress > 0.0001 && arc > 0. {
                stack(self, true);
            }
            let clearance = ((b - a - one) / geo.gap.max(1.)).clamp(0., 1.);
            let show = smooth(clearance);
            if show > 0.001 {
                let cy = (a + one + b) * 0.5;
                let mut slot = ui.new_child(UiBuilder::new().id_salt("exchange").max_rect(ui.max_rect()));
                if !v.double || show < 0.44 {
                    slot.disable();
                }
                let r = p.rect(340., cy - 21., 42., 42.);
                let swap = self.hit(&slot, &p, "swap", r, Kind::Toggle, "Поменять вход и выход местами");
                let check = match (v.entry_row(), v.selected()) {
                    (Some(a), Some(b)) => v.compatible(b.id, a.id).map(|_| (b.id, a.id)).map_err(|e| e.to_string()),
                    _ => Err("Сначала выберите вход и выход".into()),
                };
                let color = if swap.over() || check.is_ok() { YELLOW } else { d.c.raised };
                let p = p.fade(show);
                let scale = 0.46 + 0.54 * show;
                p.elastic(r, swap.pose, || {
                    p.dot(361., cy + 1.8, 24. * scale, BLACK);
                    p.dot(361., cy, 20. * scale, color);
                });
                let angle = (show - 1.) * std::f32::consts::FRAC_PI_2 + motion.swap_angle();
                swap.icon(&p).icon(
                    Icon::Swap,
                    361.,
                    cy,
                    17.5 * scale,
                    if swap.over() || check.is_ok() { BLACK } else { d.c.muted },
                    angle,
                );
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
            }
            ui.set_height(geo.end * d.k);
        });
    }
    fn power_phase(&self, v: &View) -> Phase {
        if (self.pending_mode.is_some() || self.pending_route.is_some()) && v.status.phase == Phase::Connected {
            Phase::Connecting
        } else {
            v.status.phase
        }
    }
    fn signal(&self, phase: Phase) -> Signal {
        Signal {
            phase,
            age: self.scene.phase_time,
            moving: self.settings.motion(),
            from_online: self.scene.was_online,
            idle: (self.settings.motion() && !self.settings.eco).then_some(self.scene.idle),
        }
    }
    fn power_surface(&mut self, ui: &Ui, d: &Canvas, v: &View, geo: Geometry) {
        let c = d.c;
        let phase = self.power_phase(v);
        let ink = match phase {
            Phase::Connected => LIME,
            Phase::Failed => RED,
            Phase::Connecting | Phase::Disconnecting => ORANGE,
            _ => PURE,
        };
        let r = geo.diameter * 0.5;
        let y = geo.top + r;
        let available = self.power_available(ui, v);
        let t = self.power_hit(
            ui,
            d,
            d.rect(222.8 - r, y - r, geo.diameter, geo.diameter),
            crate::tray::label(phase),
            available,
        );
        let inside = !t.res.clicked_by(PointerButton::Primary)
            || t.res.interact_pointer_pos().is_some_and(|p| crate::physics::power_contains(t.res.rect, p));
        if t.clicked() && inside && !v.applying {
            self.toggle(v);
        }
        let mut pose = t.pose;
        let mut machine = d.clone();
        machine.o = d.xy(222.8, y);
        machine.k *= r / 119.;
        machine.font = 1.;
        self.power_fx.units = 119. / r;
        self.update_power(ui, &machine, &t, v, phase, available);
        let freq = crate::scene::stiffness(&self.settings);
        let pressing = self.settings.motion() && pose.held;
        if self.settings.motion() && (pose.tap || self.power_fx.keyboard_impulse()) {
            self.scene.center.kick(57. * self.settings.bounce);
        }
        let center =
            self.scene.center.follow(f32::from(pressing) * self.settings.bounce, self.world.dt, 48. * freq, 0.69);
        let rim = self.scene.rim.follow(center, self.world.dt, 25. * freq, 0.71);
        self.world.active |= self.scene.rim.moving() || self.scene.center.moving();
        let signal = self.signal(phase);
        pose.edge *= 119. / r;
        pose.press = rim;
        let core = self.body("core", Kind::Core);
        self.mechanism(&machine, phase, ink, pose, core);
        if t.res.has_focus() && !t.res.hovered() {
            machine.ring(0., 0., 124., 2.8, ORANGE);
        }
        let error = phase == Phase::Failed;
        let status = match phase {
            Phase::Disconnected if v.auto_pending => "Ожидание сети",
            Phase::Connected if v.staging => "Подключён один сервер",
            Phase::Connected => "Подключено",
            Phase::Disconnected => "Отключено",
            Phase::Connecting => "Подключение…",
            Phase::Disconnecting => "Отключение…",
            Phase::Failed => fault_label(v.status.message.as_deref().unwrap_or(&self.last_error), self.lost),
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
        let react = signal.status();
        let offset = hit.pose.content();
        let label_canvas = d.shift(offset.x, offset.y - 2.85 * react);
        let d = &label_canvas;
        let font = if v.staging || error { 24.5 } else { 29.6 };
        let r = d.word(
            218.1,
            y,
            status,
            font * d.font,
            if error { 283. } else { 342. },
            if error {
                c.warning
            } else {
                c.text.lerp_to_gamma(if c.light { rgb(0x508505) } else { LIME }, react * 0.68)
            },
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
        let echo = self.world.recoil(track);
        let names = ["Обычный", "Двойной VPN"];
        let hits = [0, 1].map(|i| {
            let x = if i == 1 { 226. } else { 18. };
            let t = self.hit(ui, d, ("mode-route", i), d.rect(x, y + 0.9, 207.5, 51.), Kind::Toggle, names[i]);
            t.res.widget_info(|| {
                WidgetInfo::selected(Role::RadioButton, t.res.enabled(), v.double == (i == 1), names[i])
            });
            t
        });
        let inactive = &hits[usize::from(!v.double)];
        d.elastic(track, inactive.pose, || d.panel(track.translate(echo * d.k), 26.5, d.c.plate, 2.7, 1.35));
        let (left, right, turn) = self.scene.route.plate();
        let r = d.rect(left, y + 2.7, right - left, 44.9);
        let active = &hits[usize::from(v.double)];
        let plate = d.clip(track.expand(10. * d.k));
        plate.elastic(r, active.pose, || {
            plate.sliding_fin(r.translate(vec2(0., 2.05 * d.k)), turn, BLACK, 2.9, false);
            plate.sliding_fin(r, turn, YELLOW, 2.6, true);
            if self.settings.motion() && !self.settings.eco && (turn == 0. || turn == 1.) {
                plate.cut_light(r, turn > 0.5, self.scene.idle, 13.7);
            }
        });
        let center = y + 24.7;
        for (index, t) in hits.iter().enumerate() {
            let pair = index == 1;
            let selected = pair == v.double;
            let mark = if pair { 264. } else { 59.8 };
            let idle = if t.over() { d.c.text } else { d.c.muted };
            let (cx, size, width) = if pair { (347.9, 17.5, 132.) } else { (131.4, 19.78, 109.) };
            let inside = |x: f32| (left + 10. ..=right - 10.).contains(&x);
            let ink = if inside(mark) { BLACK } else { idle };
            let icon = t.icon(d);
            // The receiving slot takes the moving symbol. Its two lobes
            // separate only once it has reached the leading yellow surface.
            let glyph = if pair {
                if inside(mark) { smooth((self.scene.route.layout() - 0.20) / 0.76) } else { 1. }
            } else if inside(mark) {
                smooth(self.scene.route.layout() / 0.68)
            } else {
                0.
            };
            icon.route_symbol(mark, center, glyph, ink);
            let face = if inside(cx) { Face::Heading } else { Face::Control };
            let label = t.content(d);
            let l = left + turn * 10.;
            let r = right - (1. - turn) * 10.;
            // Split the ink at the moving cut rather than turning a whole
            // word black while half of it is still on the dark track.
            for (x1, x2, color) in [(0., l, idle), (l, r, BLACK), (r, 448., idle)] {
                if x1 < cx + width * 0.55 && x2 > cx - width * 0.55 {
                    label.clip(d.rect(x1, y, x2 - x1, 53.)).word(
                        cx,
                        center + 0.25,
                        names[index],
                        size * d.font,
                        width,
                        color,
                        CC,
                        face,
                    );
                }
            }
            if t.clicked() && !selected {
                self.audio.play(Cue::Switch(pair));
                self.route_action(v, if pair { v.double_action() } else { Action::Single });
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn route_row(&mut self, ui: &Ui, d: &Canvas, v: &View, hop: Option<Hop>, y: f32, h: f32, shift: f32, visible: f32) {
        let (role, row, popup) = match hop {
            Some(Hop::Entry) => {
                ("Вход", v.rows.iter().find(|r| Some(r.id) == self.scene.route.entry), Popup::Pick(Hop::Entry))
            }
            Some(Hop::Exit) => ("Выход", v.selected(), Popup::Pick(Hop::Exit)),
            None => ("Страна", v.selected(), Popup::Quick),
        };
        let center = y + h * 0.5;
        let label = row.map_or("Выбрать страну", |r| place(r, v).1);
        let access = format!("{role} · {label} {}", row.map_or("", |r| r.name.as_str()));
        let dx = shift.max(0.);
        let width = 419. - shift.abs();
        let r = d.rect(14.8 + dx, y, width, h);
        let t = self.hit(ui, d, ("country", hop == Some(Hop::Entry)), r, Kind::Card, &access);
        let c = d.c;
        let phase = self.power_phase(v);
        let signal = self.signal(phase);
        let wave = signal.card(hop == Some(Hop::Exit));
        let color = if phase == Phase::Connected { if c.light { rgb(0x629814) } else { LIME } } else { ORANGE };
        let recoil = self.world.recoil(r);
        let offset = vec2(0., -2.75 * wave) + recoil;
        let layer = d.shift(offset.x, offset.y);
        let d = &layer;
        let r = r.translate(offset * d.k);
        let fill = if t.over() { c.raised } else { c.plate };
        t.panel(d, r, 20., fill.lerp_to_gamma(color, wave * 0.10), 2.45, 0.95);
        if wave > 0.001 {
            d.elastic(r, Pose { hover: 0., ..t.pose }, || {
                d.border(r.shrink(d.k * 1.25), 19., 2., alpha(color, wave * 0.84));
            });
        }
        let content = d.fade(visible);
        let d = &content;
        let emblem = t.icon(d).shift(dx, 0.);
        let d = &t.content(d).shift(dx, 0.);
        let mut detail = String::new();
        if let Some(row) = row {
            let (cc, _, city) = place(row, v);
            let show_flag = !cc.is_empty() && !city.graphemes(true).any(|s| country::flag_code(s) == Some(cc));
            if show_flag {
                self.assets.flag(&emblem, cc, 63.5, center, 44.8);
            } else {
                emblem.icon(Icon::Globe, 63.5, center, 27., c.muted, 0.);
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
            emblem.icon(Icon::Globe, 63.5, center, 28., c.muted, 0.);
        }
        let y = if detail.is_empty() { center } else { center - h.min(84.) * 0.173 };
        let width = if hop.is_some() { 250. } else { 267. } - shift.abs();
        let size = if row.is_none_or(|r| r.country.is_empty()) { 16.4 } else { 19.85 };
        let (remaining, _) = self.scene.route.swap();
        let painted = if hop == Some(Hop::Entry) {
            if remaining > 0.5 { "Выход" } else { "Вход" }
        } else if self.scene.route.layout() < 0.45 {
            "Страна"
        } else if remaining > 0.5 {
            "Вход"
        } else {
            "Выход"
        };
        let key = format!("{painted} · {label}");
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
        let d = &emblem.shift(-shift.abs(), 0.);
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
        let layers = crate::power_fx::Layers {
            skin: p,
            core,
            depth: self.scene.center.x,
            unlock: self.unlock.x,
            impact: self.impact.x,
            units: self.power_fx.units,
        };
        if self.power_fx.draw_disc(d, phase, ink, layers) {
            return;
        }
        let signal = self.signal(phase);
        // Keep the glyph rigid and the interaction circle fixed. The face
        // responds faster than the massive machined rim.
        let skin = Pose { delta: Vec2::ZERO, ..p };
        d.elastic(d.rect(-119., -119., 238., 238.), skin, || {
            crate::dial::client(d, ink, signal, p.hover, p.press);
        });
        if signal.moving
            && (matches!(phase, Phase::Connecting | Phase::Disconnecting)
                || self.power_fx.show_transition() && signal.age < 0.32 && phase == Phase::Failed)
        {
            self.power_fx.paint(&d.fade(0.45), phase);
        }
        let mut cap = d.clone();
        let press = self.scene.center.x;
        cap.k *= 1. - 0.082 * press;
        let displacement = (core.delta - p.delta) * 0.28 + p.icon * 0.53 + vec2(0., core.lag * 0.2 + press * 2.85);
        crate::dial::symbol(&cap, phase, ink, displacement, core.angle * 0.66, self.unlock.x);
    }
}

impl Canvas {
    fn route_symbol(&self, x: f32, y: f32, t: f32, color: Ink) {
        if t < 0.001 {
            self.icon(Icon::Single, x, y, 21.7, color, 0.);
            return;
        }
        if t > 0.999 {
            self.icon(Icon::Chain, x, y, 22.8, color, 0.);
            return;
        }
        let s = 1. - smooth(t * 2.4);
        self.ring(x, y, 8.25, 2.60, alpha(color, s));
        let v = vec2(6.27, -4.10) * t;
        let link = smooth((t - 0.36) / 0.64);
        let c = v * (link * 0.47);
        self.line((x - c.x, y - c.y), (x + c.x, y + c.y), 1.94, alpha(color, link));
        for n in [-1., 1.] {
            let p = vec2(x, y) + v * n;
            self.dot(p.x, p.y, 3.8 * (1. - link), color);
            self.ring(p.x, p.y, 3.99, 2.16, alpha(color, t));
        }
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

#[test]
fn the_dial_names_the_failure_not_the_remedy() {
    assert_eq!(
        fault_label("Сервер не отвечает. Проверьте интернет или выберите другой сервер", false),
        "Сервер не отвечает"
    );
    assert_eq!(fault_label("Нет доступа к интернету. Проверьте подключение", false), "Нет интернета");
    assert_eq!(fault_label("Сертификат сервера не прошёл проверку", false), "Ошибка сертификата");
    assert_eq!(fault_label("VPN используется другим сеансом.", false), "VPN в другом сеансе");
    assert_eq!(fault_label("Не удалось применить правила защиты. Откройте диагностику.", false), "Ошибка защиты");
    assert_eq!(fault_label("Связь с сервером прервалась.", true), "Связь прервалась");
}
