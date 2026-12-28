use crate::art::{CC, LC, RC};
use crate::{
    art::{Canvas, Icon},
    audio::Cue,
    controller::{Row, View},
    metrics::bytes,
    physics::{Kind, Pose},
    theme::*,
    window::{Page, Popup, Window},
};
use eframe::egui::*;
use std::{
    f32::consts::{PI, TAU},
    time::Instant,
};
use zzzvpn_core::{config::Mode, country, ipc::Phase};

pub const CENTER_X: f32 = 578.;
pub fn place<'a>(row: &'a Row, _v: &'a View) -> (&'a str, &'a str, &'a str) {
    let name = row.name.trim();
    let (pref, rest) = name.split_once([' ', '-', '·', '|']).unwrap_or((name, ""));
    let code = if pref.len() == 2 && pref.chars().all(|l| l.is_ascii_uppercase()) { pref } else { "" };
    if let Some(country) = country::russian_name(code) {
        let city =
            if pref == code && !rest.trim().is_empty() { rest.trim_matches([' ', '-', '·', '|']) } else { name };
        (code, country, city)
    } else {
        ("", name, if row.subscription.is_some() { "Подписка" } else { "Личный сервер" })
    }
}
impl Window {
    pub(crate) fn entrance(&self, delay: f32) -> f32 {
        if self.settings.reduced { 1. } else { ((self.page_age - delay) * 3.95).clamp(0., 1.) }
    }
    pub fn home(&mut self, ui: &Ui, d: &Canvas, v: &View) {
        let phase = if (self.pending_mode.is_some() || self.pending_route.is_some()) && v.status.phase.is_active() {
            Phase::Connecting
        } else {
            v.status.phase
        };
        let x = CENTER_X;
        let t = self.entrance(0.);
        let y = 220. - 46. * (1. - t).powi(3);
        let radius = 111. * (1. + (d.font - 1.) * 0.42);
        let toggle = self.hit(
            ui,
            d,
            "power",
            d.rect(x - radius, y - radius, radius * 2., radius * 2.),
            Kind::Power,
            crate::tray::label(phase),
        );
        let within = toggle.res.hover_pos().is_none_or(|p| p.distance(d.xy(x, y)) <= radius * d.k * 1.05);
        if toggle.clicked() && within {
            self.toggle(v);
        }
        let ink = match phase {
            Phase::Connected => d.c.green,
            Phase::Failed => RED,
            Phase::Connecting | Phase::Disconnecting => ORANGE,
            Phase::Disconnected => PURE,
        };
        let core = self.body("core", Kind::Core);
        let mut machine = d.clone();
        let p = crate::power_fx::face_pose(v, &toggle);
        machine.o = d.xy(x + p.delta.x, y + p.delta.y);
        machine.k *= radius / 111. * (p.scale() + self.impact.x * 0.055) * (1. - 0.28 * (1. - t).powi(2));
        machine.font = 1.;
        self.update_power(ui, &machine, &toggle, v, phase);
        self.mechanism(&machine, phase, ink, p, core);
        let pose = self.body("signal", Kind::Text);
        let a = d.shift(pose.delta.x, pose.delta.y + 16. * (1. - self.entrance(0.055)).powi(2));
        let title = match phase {
            _ if v.auto_pending && !phase.is_active() => "Ожидание сети",
            Phase::Connected => "Подключено",
            Phase::Disconnected => "Отключено",
            Phase::Connecting => "Подключение",
            Phase::Disconnecting => "Отключение",
            Phase::Failed if self.last_error.contains("Служба") => "Нет службы",
            Phase::Failed => "Ошибка связи",
        };
        let r = a.title(x, 379., title, 38., d.c.text, CC);
        let point = (r.left() - a.o.x) / a.k - 20.;
        if d.c.light {
            a.dot(point, 379., 11., BLACK);
        }
        a.dot(point, 379., 8.5, ink);
        if phase == Phase::Connected {
            a.stripes((r.right() - a.o.x) / a.k + 15., 373., 2, 12., if d.c.light { BLACK } else { YELLOW });
        }
        if v.auto_pending && !phase.is_active() {
            a.label(x, 423., "Автоподключение  ·  Нажмите для отмены", 16., d.c.muted, CC);
        } else if phase == Phase::Connecting || phase == Phase::Disconnecting {
            let msg = if phase == Phase::Disconnecting {
                "Возврат настроек Windows"
            } else {
                v.status.message.as_deref().unwrap_or("Запуск ядра")
            };
            a.title(x, 423., msg, 17., d.c.muted, CC);
        } else if phase == Phase::Failed {
            if self.button(ui, &a, "detail", a.rect(x - 103., 403., 206., 38.), "Диагностика", false) {
                self.open(Popup::Diagnostics);
            }
        } else {
            // Неподвижные разряды без горизонтальных скачков. Прокручивается только сменившаяся цифра.
            let fraction = if self.settings.reduced || self.settings.eco || self.timer.len() != self.prev_timer.len() {
                1.
            } else {
                (self.roll_age / 0.18).min(1.)
            };
            let t = fraction * fraction * (3. - 2. * fraction);
            let height = 25. * a.font;
            let timer = a.clip(a.rect(x - 160., 423. - height / 2., 320., height));
            let advance = |c: char| if c == ':' { 11. * a.font } else { 18.3 * a.font };
            let mut cursor = x - self.timer.chars().map(advance).sum::<f32>() * 0.5;
            for (i, c) in self.timer.chars().enumerate() {
                let step = advance(c);
                let center = cursor + step * 0.5;
                let old = self.prev_timer.as_bytes().get(i).copied().map(char::from);
                if let Some(old) = old.filter(|old| *old != c && t < 1.) {
                    timer.title(center, 423. - t * height, old, 25., d.c.muted, CC);
                    timer.title(center, 423. + (1. - t) * height, c, 25., d.c.muted, CC);
                } else {
                    timer.title(center, 423., c, 25., d.c.muted, CC);
                }
                cursor += step;
            }
        }
        let card = d.shift(0., 36. * (1. - self.entrance(0.105)).powi(3));
        self.quick(ui, &card, v);
        self.device_shortcut(ui, d, v, d.rect(176., 363., 184., 46.));
        let route_card =
            if crate::device_ui::split(v) { d.rect(784., 363., 213., 46.) } else { d.rect(784., 370., 213., 36.) };
        self.route_shortcut(ui, d, v, route_card);
        self.footer(ui, d, v);
    }

    pub(crate) fn mechanism(&self, d: &Canvas, phase: Phase, ink: Ink, p: Pose, core: Pose) {
        let moving = !self.settings.reduced;
        let online = phase == Phase::Connected;
        let starting = phase == Phase::Connecting;
        let stop = phase == Phase::Disconnecting;
        let broken = phase == Phase::Failed;
        let angle = p.angle + if moving && (starting || stop) { self.spin * 0.085 } else { 0. };
        let age = if self.power_fx.show_transition() { self.phase_age } else { 10. };
        let burst = if online && moving { (-age * 8.).exp() * (age * 24.).sin() } else { 0. };
        let lit = if online { LIME } else { ink };
        let dark = rgb(0x0a0a0c);
        // The rotor is dark even on paper. Keep white strokes distinct from the face.
        d.dot(3., 7. - p.press * 5., 119., alpha(BLACK, if d.c.light { 0.25 } else { 0.64 }));
        d.dot(1., 4. - p.press * 3., 118., dark);
        d.dot(0., 0., 118., rgb(0x08080a));
        d.ring(0., 0., 116., 2., rgb(0x353538));
        d.dot(0., 0., 107., rgb(0x1b1b1f));
        let mut face = d.clone();
        face.c = Palette::new(false);
        dial(&face, lit, angle, p.hover, starting, online, if moving { self.time } else { 0. });
        self.power_fx.paint(&face, phase);
        d.ring(0., 0., 82., 1., rgb(0x38383c));
        d.arc(0., 0., 81., -2.95, 1.9, 1.3, alpha(PURE, 0.14));
        d.arc(0., 0., 81., 0.18, 1.95, 1.4, dark);
        let mut start = -PI * 0.5 + angle;
        let sizes = [0.89, 0.38, 1.04, 0.83, 0.64, 1.22, 0.47, TAU - 5.47];
        for (i, len) in sizes.into_iter().enumerate() {
            let index = i as f32;
            let tick = if moving { (self.time * 1.12 - index / 8.).rem_euclid(1.) } else { index / 8. };
            let f = if online { (1. - (-age * 11.).exp()).clamp(0., 1.) } else { 0. };
            let open = if online {
                if moving { 1. - f } else { 0. }
            } else if stop && moving {
                (age * 3.4 - (7. - index) * 0.065).clamp(0., 1.)
            } else {
                1.
            };
            let gap = 0.034 + open * if i == 0 || i == 4 { 0.19 } else { 0.084 };
            let radius = 110. + burst * 3. + if stop { open * 2.7 } else { 0. };
            let color = if starting {
                if tick < 0.44 { alpha(ORANGE, 1. - 0.65 * tick) } else { rgb(0x4c3a2c) }
            } else if stop {
                if 1. - tick < 0.55 { ORANGE } else { rgb(0x593721) }
            } else {
                lit
            };
            if !broken || (i != 2 && i != 3) {
                d.arc(
                    0.,
                    0.,
                    radius,
                    start + gap * 0.5,
                    len - gap,
                    if online || starting {
                        7.2
                    } else if i % 3 == 1 {
                        3.4
                    } else {
                        5.7
                    },
                    color,
                );
                if online {
                    d.arc(0., 0., 104.7, start + 0.026, len - 0.052, 1.6, LIME);
                }
                if i % 3 == 0 {
                    d.arc(0., 0., 115., start + 0.1, len * 0.42, 1.2, alpha(color, 0.66));
                }
            } else {
                let v = Vec2::angled(start + if i == 2 { 0.05 } else { len - 0.05 });
                d.line((v.x * 100., v.y * 100.), (v.x * 116., v.y * 116.), 3.8, RED);
            }
            start += len;
        }
        if online {
            if moving && !self.settings.eco && age < 0.75 {
                let t = age / 0.75;
                d.arc(0., 0., 110., -PI * 1.1 + t * TAU, 0.48, 7.2, alpha(PURE, (PI * t).sin()));
            }
            self.accents.connected_marks(d);
        }
        let x = (core.delta.x - p.delta.x) * 0.46;
        let y = (core.delta.y - p.delta.y) * 0.46 - 3. + core.lag * 0.46;
        if broken {
            d.icon(Icon::Warn, x, y, 86., RED, p.angle);
        } else {
            let a = core.angle + p.angle * 0.45;
            let power = |off: f32, c: Ink, w: f32| {
                let begin = -PI * 0.5 + 0.65 + a;
                d.arc(x, y + off, 38.5, begin, TAU - 1.3, w, c);
                for end in [begin, begin + TAU - 1.3] {
                    d.dot(x + 38.5 * end.cos(), y + off + 38.5 * end.sin(), w * 0.5, c);
                }
                let h = -49. - self.unlock.x * 4.;
                d.line((x - h * a.sin(), y + off + h * a.cos()), (x + 10. * a.sin(), y + off - 10. * a.cos()), w, c);
                d.dot(x - h * a.sin(), y + off + h * a.cos(), w * 0.5, c);
                d.dot(x + 10. * a.sin(), y + off - 10. * a.cos(), w * 0.5, c);
            };
            power(3.2, dark, 20.);
            if online {
                power(0., LIME, 19.7);
            }
            power(
                0.,
                if online || phase == Phase::Disconnected { PURE } else { lit },
                if online { 14.6 } else { 16.3 },
            );
        }
        self.accents.power(d, lit);
    }

    pub fn protocol_badge(&mut self, ui: &Ui, d: &Canvas, row: &Row, x: f32, y: f32, width: f32) -> bool {
        let text = row.details.protocol;
        let t = self.hit(
            ui,
            d,
            ("protocol", row.id, self.popup == Some(Popup::Quick)),
            d.rect(x, y - 14., width, 28.),
            Kind::Toggle,
            "Сведения о сервере",
        );
        let a = d.shift(t.pose.delta.x, t.pose.delta.y * 0.6);
        let fill = if t.over() { YELLOW } else { if d.c.light { BLACK } else { rgb(0x38383c) } };
        a.fill(a.rect(x, y - 12., width, 24.), 7., fill);
        let ink = if t.over() { BLACK } else { WHITE };
        let size = (width / (text.chars().count() as f32 * 0.62 + 1.6)).min(12.8);
        a.title(x + width / 2., y, text, size / d.font.max(1.), ink, CC);
        self.tooltip(&t, "Сведения о сервере");
        if t.clicked() {
            self.open(Popup::Details(row.id));
            return true;
        }
        false
    }
    fn quick(&mut self, ui: &Ui, d: &Canvas, v: &View) {
        use crate::groups::Hop;
        let mid = 570.;
        let y = 511.;
        let progress = self.chain.x.clamp(0., 1.1);
        let connected = v.status.phase == Phase::Connected
            && v.status.active_double
            && self.pending_route.is_none()
            && self.pending_mode.is_none();
        if !v.rows.is_empty() {
            let t = self.hit(ui, d, "double", d.rect(180., y - 26., 52., 52.), Kind::Toggle, "Двойной VPN");
            let active = v.double || t.over();
            d.plate(t.rect, 26., if active { YELLOW } else { d.c.plate }, 4.);
            d.icon(
                Icon::Chain,
                206. + t.pose.delta.x,
                y + t.pose.delta.y,
                25. * t.pose.scale(),
                if active { BLACK } else { d.c.text },
                t.pose.angle,
            );
            self.tooltip(
                &t,
                if v.double {
                    "Один сервер · оставить выход"
                } else {
                    "Двойной VPN · выбрать вход"
                },
            );
            if t.clicked() {
                if v.double {
                    self.route_action(v, crate::controller::Action::Single);
                } else if v.selected().is_some() {
                    self.open(Popup::Pick(Hop::Entry));
                } else {
                    self.notify("Сначала выберите выход", false);
                    self.open(Popup::Quick);
                }
                self.audio.play(Cue::Switch(!v.double));
            }
        }
        if v.double {
            let mark = if connected {
                d.c.green
            } else if v.status.phase == Phase::Connecting {
                ORANGE
            } else {
                d.c.edge
            };
            let separation = 31. * progress;
            let x = mid - 294.;
            d.line((x, y - separation), (x, y + separation), 3., mark);
            if v.status.phase == Phase::Connecting && !self.settings.reduced {
                d.dot(x, y - separation + 2. * separation * (self.time * 1.35).fract(), 3.4, ORANGE);
            }
            for (i, (role, label, row)) in
                [(Hop::Entry, "1 · Вход", v.entry_row()), (Hop::Exit, "2 · Выход", v.selected())]
                    .into_iter()
                    .enumerate()
            {
                let cy = y + if i == 0 { -separation } else { separation };
                let r = d.rect(mid - 280., cy - 27., 590., 54.);
                let selection = if row.is_some() { d.rect(mid - 280., cy - 27., 347., 54.) } else { r };
                let t = self.hit(ui, d, ("route", i), selection, Kind::Card, label);
                let a = d.shift(t.pose.delta.x * 0.55, t.pose.delta.y * 0.6);
                a.plate(r.translate(t.pose.delta * d.k * 0.55), 18., if t.over() { d.c.raised } else { d.c.plate }, 3.);
                d.dot(x, cy, 7., d.c.plate);
                d.ring(x, cy, 6., 2., mark);
                a.fill(a.rect(mid - 265., cy - 13., 95., 26.), 13., if d.c.light { BLACK } else { YELLOW });
                a.title(mid - 218., cy, label, 13. / d.font.max(1.), if d.c.light { WHITE } else { BLACK }, CC);
                if let Some(row) = row {
                    let (code, _, _) = place(row, v);
                    self.assets.flag(&a, code, mid - 138., cy, 37.);
                    let mut text = a.clone();
                    text.font = text.font.min(1.07);
                    self.marquee(
                        ui,
                        &text,
                        ("home-route", i),
                        (mid - 110., cy - 10., 174.),
                        &row.name,
                        15.4,
                        d.c.text,
                        true,
                        t.over(),
                    );
                    self.marquee(
                        ui,
                        &text,
                        ("home-source", i),
                        (mid - 110., cy + 11., 174.),
                        v.source(row),
                        12.8,
                        d.c.muted,
                        true,
                        t.res.has_focus(),
                    );
                    self.protocol_badge(ui, &a, row, mid + 70., cy, 80.);
                    self.ping(ui, d, v, row, crate::checks::home_role(v, row), d.rect(mid + 154., cy - 21., 108., 42.));
                } else {
                    a.label(mid - 125., cy, "Выберите сервер", 16., d.c.warning, LC);
                }
                a.icon(Icon::Chevron, mid + 277., cy, 16., d.c.muted, t.pose.angle);
                let arrow =
                    self.hit(ui, d, ("route-arrow", i), d.rect(mid + 263., cy - 23., 45., 46.), Kind::Nav, label);
                if (t.clicked() || arrow.clicked()) && !matches!(self.popup, Some(Popup::Details(_))) {
                    self.open(Popup::Pick(role));
                }
            }
            let swap =
                self.hit(ui, d, "swap", d.rect(mid + 330., y - 25., 50., 50.), Kind::Toggle, "Поменять вход и выход");
            d.plate(swap.rect, 26., if swap.over() { YELLOW } else { d.c.plate }, 3.);
            d.icon(
                Icon::Swap,
                mid + 355. + swap.pose.delta.x,
                y + swap.pose.delta.y,
                21. * swap.pose.scale(),
                if swap.over() { BLACK } else { d.c.text },
                swap.pose.angle,
            );
            self.tooltip(&swap, "Поменять вход и выход");
            if swap.clicked()
                && let (Some(a), Some(b)) = (v.entry_row(), v.selected())
            {
                self.route_action(v, crate::controller::Action::Pair(b.id, a.id));
                self.audio.play(Cue::Pick);
            }
            let delay = v.status.latency_ms.map_or("—".into(), |v| format!("{v} мс"));
            let suffix = if connected { "   ·   действующее соединение" } else { "" };
            d.label(mid, 588., format!("Весь маршрут   /   {delay}{suffix}"), 13., d.c.muted, CC);
            return;
        }
        let single = d.shift(0., progress * 18.);
        let d = &single;
        let Some(row) = v.rows.iter().find(|r| r.is_selected) else {
            if !v.rows.is_empty() {
                if self.button(ui, d, "missing-node", d.rect(mid - 210., y - 30., 420., 60.), "Выберите сервер", true)
                {
                    self.open(Popup::Quick);
                }
                return;
            }
            let t = self.hit(ui, d, "empty-add", d.rect(mid - 242., y - 34., 484., 68.), Kind::Card, "Добавить сервер");
            self.accents.card(d, t.rect, 23., if t.over() { YELLOW } else { d.c.plate }, 6.);
            let a = d.shift(t.pose.delta.x, t.pose.delta.y);
            a.icon(Icon::Plus, mid - 179., y, 24., if t.over() || d.c.light { BLACK } else { YELLOW }, t.pose.angle);
            a.title(mid - 142., y - 8., "Добавить сервер", 21., if t.over() { BLACK } else { d.c.text }, LC);
            a.label(
                mid - 142.,
                y + 13.,
                "Вставьте ссылку или подписку",
                14.,
                if t.over() { BLACK } else { d.c.muted },
                LC,
            );
            a.icon(Icon::Arrow, mid + 195., y, 21., if t.over() { BLACK } else { d.c.text }, 0.);
            if t.clicked() {
                self.open(Popup::Import);
            }
            return;
        };
        let r = d.rect(mid - 318., y - 36., 636., 72.);
        let t = self.hit(ui, d, "quick", d.rect(mid - 318., y - 36., 295., 72.), Kind::Card, "Быстрый выбор сервера");
        let p = t.pose;
        self.accents.card(
            d,
            r.translate(p.delta * d.k),
            23.,
            if t.over() { d.c.raised } else { d.c.plate },
            6. + p.hover * 3. - p.press * 5.,
        );
        let a = d.shift(p.delta.x, p.delta.y + p.lag * 0.44);
        let (code, country, _) = place(row, v);
        self.assets.flag(&a, code, mid - 267., y, 54.);
        self.marquee(ui, &a, "home-country", (mid - 219., y - 12., 190.), country, 23., d.c.text, true, t.over());
        let secondary =
            if code.is_empty() { v.source(row).to_owned() } else { format!("{} · {}", row.name, v.source(row)) };
        self.marquee(
            ui,
            &a,
            "home-city",
            (mid - 219., y + 14., 190.),
            &secondary,
            13.4,
            d.c.muted,
            true,
            t.res.has_focus(),
        );
        let info = self.protocol_badge(ui, &a, row, mid - 20., y, 99.);
        self.ping(ui, d, v, row, crate::checks::home_role(v, row), d.rect(mid + 86., y - 23., 120., 46.));
        if let Some(ms) = v.status.latency_ms {
            d.label(mid, 571., format!("Действующий маршрут   /   {ms} мс"), 13.4, d.c.muted, CC);
        }
        let arrow = self.hit(ui, d, "quick-arrow", d.rect(mid + 262., y - 26., 52., 52.), Kind::Nav, "Выбор сервера");
        let star =
            self.hit(ui, d, ("star-main", row.id), d.rect(mid + 207., y - 24., 52., 48.), Kind::Toggle, "Избранное");
        let on = self.settings.stars.contains(&row.id);
        a.icon(
            Icon::Star,
            mid + 233. + star.pose.delta.x,
            y + star.pose.delta.y,
            26. * star.pose.scale(),
            if on { d.c.accent } else { d.c.edge },
            star.pose.angle + star.pose.hover * 0.22,
        );
        a.icon(Icon::Chevron, mid + 285., y, 20., d.c.muted, p.angle);
        self.tooltip(&star, if on { "Убрать из избранного" } else { "В избранное" });
        if star.clicked() {
            self.star(row.id);
        } else if (t.clicked() || arrow.clicked()) && !info {
            self.open(Popup::Quick);
        }
    }
    fn footer(&mut self, ui: &Ui, d: &Canvas, v: &View) {
        let rise = 45. * (1. - self.entrance(0.16)).powi(3);
        let shift = self.side.x.clamp(0., 1.1);
        let mut foot = d.shift(45. * shift, rise + 55. * shift);
        foot.k *= 1. - 0.09 * shift;
        let a = &foot;
        let stats = self.hit(ui, a, "stats-bottom", a.rect(119., 588., 670., 77.), Kind::Text, "Статистика");
        let net = a.shift(stats.pose.delta.x, stats.pose.delta.y);
        let k = if self.settings.reduced { 1. } else { (self.rate_age / 0.32).min(1.) };
        let mode = if self.pending_mode.is_some() || v.status.phase == Phase::Connecting {
            "СМЕНА МАРШРУТА"
        } else if v.status.active_mode.unwrap_or(v.mode) == Mode::Tun {
            "TUN"
        } else {
            "ПРОКСИ"
        };
        for i in 0..2 {
            let x = 148. + i as f32 * 232.;
            let speed = self.old_rate[i] + (self.metrics.speed[i] - self.old_rate[i]) * (1. - (1. - k).powi(3));
            let (icon, col, total) = if i == 0 {
                (Icon::Down, d.c.green, self.metrics.totals.download_total)
            } else {
                (Icon::Up, ORANGE, self.metrics.totals.upload_total)
            };
            net.icon(icon, x, 619., 22., col, stats.pose.angle);
            let rate = if !self.metrics.measured {
                "—".to_string()
            } else if speed >= 1000. {
                format!("{:.2}", speed / 1000.)
            } else {
                format!("{speed:.1}")
            };
            let unit = if speed >= 1000. { "Гбит/с" } else { "Мбит/с" };
            let digits = net.digits(x + 21., 618., &rate, 21. / d.font.max(1.), d.c.text);
            net.title(digits + 7., 618., unit, 18. / d.font.max(1.), d.c.text, LC);
            net.label(x + 21., 643., bytes(total), 13., d.c.muted, LC);
        }
        self.graph(&net, 594., 606., 184., 43., false);
        if stats.clicked() {
            self.navigate(Page::Stats);
        }
        self.address(ui, a, v, mode);
    }
    pub(crate) fn address(&mut self, ui: &Ui, a: &Canvas, v: &View, mode: &str) {
        let d = a;
        let pose = self.body("address", Kind::Text);
        let b = a.shift(pose.delta.x, pose.delta.y);
        let t = self.hit(ui, &b, "mask", b.rect(1040., 599., 36., 38.), Kind::Toggle, "Показать или скрыть IP");
        b.title(839., 617., "IP", 18., d.c.text, LC);
        if let Some(exit) = v.status.exit.as_ref()
            && let Some(row) = v.rows.iter().find(|row| row.is_selected)
            && v.status.phase == Phase::Connected
            && self.pending_mode.is_none()
            && self.pending_route.is_none()
        {
            let pointer = if self.target == Page::Home && self.popup.is_none() && ui.is_enabled() && !self.wave.active()
            {
                ui.input(|i| {
                    if i.focused && !i.viewport().minimized.unwrap_or(false) { i.pointer.hover_pos() } else { None }
                })
            } else {
                None
            };
            self.mask.paint(&b, (row.id, exit.ip), pointer, self.settings.masked, self.world.dt);
        } else {
            self.mask.clear();
            b.title(874., 617., "—", 18., d.c.muted, LC);
        }
        let eye = if t.over() { if b.c.light { BLACK } else { YELLOW } } else { d.c.muted };
        b.icon(Icon::Eye, 1058. + t.pose.delta.x, 618. + t.pose.delta.y, 18. * t.pose.scale(), eye, t.pose.angle);
        if self.settings.masked {
            b.line(
                (1050. + t.pose.delta.x, 626. + t.pose.delta.y),
                (1066. + t.pose.delta.x, 610. + t.pose.delta.y),
                1.6,
                eye,
            );
        }
        b.label(839., 644., if self.demo { format!("{mode}   ·   Имитация") } else { mode.into() }, 13., d.c.muted, LC);
        if t.clicked() {
            self.settings.masked = !self.settings.masked;
            self.audio.play(Cue::Switch(self.settings.masked));
        }
        self.tooltip(&t, if self.settings.masked { "Показать IP" } else { "Скрыть IP" });
    }
    pub fn graph(&self, d: &Canvas, x: f32, y: f32, w: f32, h: f32, big: bool) {
        let n = if big { 90 } else { 34 };
        let t = if self.settings.reduced { 1. } else { self.metrics.progress(Instant::now()) };
        let max = self.metrics.peak[0].max(self.metrics.peak[1]).max(1.);
        let clip = d.clip(d.rect(x, y - 4., w, h + 8.));
        for (i, c) in [d.c.green, ORANGE].into_iter().enumerate() {
            let base = if big { 1. } else { 0.55 + i as f32 * 0.45 };
            let amp = if big { 0.94 } else { 0.48 };
            let scale = if big { max } else { self.metrics.peak[i].max(1.) };
            let mut pts = vec![];
            for j in 0..=n {
                let value = self.metrics.history.iter().rev().nth(j).map_or(0., |p| p[i]);
                let value = if !big && self.metrics.started.is_none() { 0. } else { value };
                pts.push(
                    d.xy(x + w * (1. - (j as f32 + t - 1.) / (n - 1) as f32), y + h * (base - value / scale * amp)),
                );
            }
            if !big && self.metrics.history.is_empty() {
                d.line((x, y + h * base), (x + w, y + h * base), 2., alpha(c, 0.56));
            } else {
                clip.p.add(Shape::line(pts.clone(), Stroke::new(5.5 * d.k, alpha(c, 0.115))));
                clip.p.add(Shape::line(pts, Stroke::new(2.4 * d.k, c)));
            }
        }
        if big {
            d.label(x + w, y - 19., format!("{max:.1} Мбит/с"), 13., d.c.muted, RC);
        }
    }
}

/// Общий циферблат клиента и мастера установки.
pub fn dial(d: &Canvas, ink: Ink, angle: f32, hover: f32, start: bool, online: bool, movement: f32) {
    let light = d.c.light;
    // Скошенная кромка и мягкий блик на матовой поверхности.
    let mut bevel = Mesh::default();
    for i in 0..=96 {
        let a = i as f32 * TAU / 96.;
        let shine = (0.5 + 0.5 * (a + 2.28).cos()).powf(3.);
        for (r, level) in [(0., 0.), (88., 0.061), (104., 0.089), (109., 0.31)] {
            bevel.colored_vertex(
                d.xy(0., 0.) + Vec2::angled(a) * r * d.k,
                if light {
                    alpha(BLACK, (1. - shine) * level * 0.36)
                } else {
                    alpha(WHITE, (level * 1.25 + hover * 0.04) * shine)
                },
            );
        }
        if i > 0 {
            let n = i * 4;
            for j in 0..3 {
                let k = n + j;
                bevel.add_triangle(k - 4, k - 3, k);
                bevel.add_triangle(k, k - 3, k + 1);
            }
        }
    }
    d.p.add(bevel);
    d.ring(0., 0., 108., 2.4, rgb(0x45454a));
    d.ring(0., 0., 100.5, 1.3, alpha(d.c.text, 0.12));

    for i in 0..60 {
        let a = i as f32 * TAU / 60. + angle * 0.32;
        let (s, c) = a.sin_cos();
        let major = i % 5 == 0;
        let inner = if major { 93. } else { 96. };
        let lit = if start { (i as f32 / 60. - movement * 0.64).rem_euclid(1.) > 0.74 } else { major && online };
        d.line(
            (inner * c, inner * s),
            (98. * c, 98. * s),
            if major { 2.3 } else { 1.1 },
            if online && major {
                PURE
            } else if lit {
                ink
            } else {
                alpha(d.c.text, if major { 0.72 } else { 0.32 })
            },
        );
    }
}
