//! Portrait layout. The logical width stays fixed. The content below the
//! navigation changes order and can scroll, independently of the title bar.
use crate::{
    art::{CC, Canvas, Icon, LC, RC},
    audio::Cue,
    checks::{self, home_role, list_role},
    controller::{Action, Group, Row, View},
    groups::{Hop, deadline, quota},
    home::place,
    physics::Kind,
    theme::*,
    window::{PAGES, Page, Popup, Window},
};
use eframe::egui::*;
use std::f32::consts::FRAC_PI_2;
use zzzvpn_core::{
    config::Mode,
    ipc::{Phase, Protection},
};

fn wrap(d: &Canvas, y: &mut f32, w: f32, text: impl Into<String>, size: f32, ink: Ink) {
    let g = d.p.layout(text.into(), FontId::proportional(size * d.k * d.font), ink, w * d.k);
    let offset = g.size().y / d.k;
    d.p.galley(d.xy(0., *y), g, ink);
    *y += offset + 12.;
}
impl Window {
    pub fn tall_header(&mut self, ui: &mut Ui, frame: &eframe::Frame, d: &Canvas, _v: &View, screen: Rect) {
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        let logo = self.hit(ui, d, "tall-wordmark", d.rect(9., 6., 127., 44.), Kind::Sticker, "ZZZvpn · На главную");
        d.wordmark(74. + logo.pose.delta.x, 29. + logo.pose.delta.y, 0.74 * logo.pose.scale(), logo.pose.angle);
        if logo.clicked() && self.popup.is_none() {
            self.navigate(Page::Home)
        }
        if self.demo {
            let tag = self.hit(ui, d, "tall-demo", d.rect(137., 16., 59., 24.), Kind::Nav, "Сценарии демо");
            d.fill(tag.rect, 11., YELLOW);
            d.title(166., 28., "ДЕМО", 11. / d.font, BLACK, CC);
            if tag.clicked() {
                self.open(Popup::Demo);
            }
        }
        let drag = ui.interact(
            d.rect(if self.demo { 198. } else { 138. }, 3., if self.demo { 39. } else { 99. }, 48.),
            Id::unique("portrait-drag"),
            Sense::click_and_drag(),
        );
        if drag.double_clicked() {
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
        } else if drag.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
            self.native.begin(frame);
            ui.ctx().request_repaint();
        }
        self.turn_button(ui, d, d.rect(239., 9., 36., 38.));
        for (i, (icon, title)) in [
            (if d.c.light { Icon::Moon } else { Icon::Sun }, "Сменить тему"),
            (Icon::Minus, "Свернуть"),
            (Icon::Max, if max { "Восстановить" } else { "Развернуть" }),
            (Icon::Close, "Скрыть в трей"),
        ]
        .into_iter()
        .enumerate()
        {
            let r = d.rect(280. + i as f32 * 40., 9., 36., 38.);
            if self.icon_button(ui, d, ("top", i), r, icon, title) {
                match i {
                    0 => self.theme(d, r.center()),
                    1 => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
                    2 => ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max)),
                    _ => self.hide(ui.ctx()),
                }
            }
        }
        if !max {
            self.resize(ui, screen, frame)
        }
        d.plate(d.rect(15., 60., 418., 48.), 22., d.c.plate, 3.);
        let position = self.marker.step(49. + self.target as usize as f32 * 70., self.world.dt, 1., 460., 31.);
        d.sticker(d.rect(position - 27., 65., 54., 38.), YELLOW, 1.);
        for (i, (page, icon)) in PAGES
            .into_iter()
            .zip([Icon::Home, Icon::Server, Icon::Star, Icon::Bars, Icon::Gear, Icon::Info])
            .enumerate()
        {
            let x = 49. + 70. * i as f32;
            let t = self.hit(ui, d, ("nav", i), d.rect(x - 31., 62., 62., 44.), Kind::Nav, page.name());
            d.icon(
                icon,
                x + t.pose.delta.x,
                84. + t.pose.delta.y,
                21. * t.pose.scale(),
                if (x - position).abs() < 22. {
                    BLACK
                } else if t.over() {
                    ORANGE
                } else {
                    d.c.text
                },
                t.pose.angle,
            );
            self.tooltip(&t, format!("{} · Ctrl+{}", page.name(), i + 1));
            if t.clicked() && self.popup.is_none() {
                self.navigate(page)
            }
        }
    }

    pub fn tall_page(&mut self, ui: &mut Ui, d: &Canvas, v: &View, screen: Rect) {
        if matches!(self.page, Page::Servers | Page::Stars) {
            self.list(ui, d, v, false);
            return;
        }
        let bounds = d.rect(0., 116., 448., screen.height() / d.k - 121.);
        let mut layer =
            ui.new_child(UiBuilder::new().id_salt(("portrait-page", self.page as usize, self.tab)).max_rect(bounds));
        layer.set_clip_rect(bounds);
        ScrollArea::vertical().id_salt("portrait-body").auto_shrink(false).show(&mut layer, |ui| {
            let p = Canvas { o: ui.max_rect().min, p: d.p.with_clip_rect(ui.clip_rect()), ..d.clone() };
            let height = match self.page {
                Page::Home => self.tall_home(ui, &p, v),
                Page::Stats => self.tall_stats(ui, &p, v),
                Page::Settings => self.tall_settings(ui, &p, v),
                Page::About => self.tall_about(ui, &p, v),
                _ => 0.,
            };
            ui.set_height((height + 7.) * p.k);
        });
    }
    fn tall_home(&mut self, ui: &Ui, d: &Canvas, v: &View) -> f32 {
        let c = d.c;
        self.mode_pill(ui, d, 22., v);
        d.title(416., 28., crate::clock::home_label(&v.status, self.demo), 15., c.text, RC);
        let phase = if (self.pending_mode.is_some() || self.pending_route.is_some()) && v.status.phase.is_active() {
            Phase::Connecting
        } else {
            v.status.phase
        };
        let protect = if self.demo {
            "Демо · VPN не меняет сеть"
        } else if v.applying {
            "Проверка защиты…"
        } else {
            v.status.protection.label()
        };
        d.label(
            224.,
            64.,
            protect,
            13.3,
            if v.status.protection == Protection::Blocked { c.warning } else { c.muted },
            CC,
        );
        let y = 184. - 25. * (1. - self.entrance(0.)).powi(3);
        let t = self.hit(ui, d, "power", d.rect(131., y - 92., 186., 184.), Kind::Power, crate::tray::label(phase));
        if t.clicked() && t.res.hover_pos().is_none_or(|p| p.distance(d.xy(224., y)) <= 95. * d.k) {
            self.toggle(v);
        }
        let ink = match phase {
            Phase::Connected => c.green,
            Phase::Failed => RED,
            Phase::Connecting | Phase::Disconnecting => ORANGE,
            _ => PURE,
        };
        let pose = crate::power_fx::face_pose(v, &t);
        let core = self.body("core", Kind::Core);
        let mut machine = d.clone();
        machine.o = d.xy(224. + pose.delta.x, y + pose.delta.y);
        machine.k *= 0.782 * (pose.scale() + self.impact.x * 0.05);
        machine.font = 1.;
        self.update_power(ui, &machine, &t, v, phase);
        self.mechanism(&machine, phase, ink, pose, core);
        let status = match phase {
            _ if v.auto_pending && !phase.is_active() => "Ожидание сети",
            Phase::Connected => "Подключено",
            Phase::Disconnected => "Отключено",
            Phase::Connecting => "Подключение",
            Phase::Disconnecting => "Отключение",
            Phase::Failed => "Ошибка связи",
        };
        let r = d.title(224., 307., status, 28., c.text, CC);
        let dot = (r.left() - d.o.x) / d.k - 15.;
        if c.light {
            d.dot(dot, 307., 8.5, BLACK);
        }
        d.dot(dot, 307., 6., ink);
        if phase == Phase::Failed {
            if self.button(ui, d, "detail", d.rect(119., 328., 210., 36.), "Диагностика", false) {
                self.open(Popup::Diagnostics);
            }
        } else if matches!(phase, Phase::Connecting | Phase::Disconnecting) {
            let text = v.status.message.as_deref().unwrap_or(if phase == Phase::Connecting {
                "Запуск ядра"
            } else {
                "Возврат настроек Windows"
            });
            let r = d.p.layout_no_wrap(text.into(), FontId::proportional(14. * d.k * d.font), c.muted);
            if r.size().x < 390. * d.k {
                d.label(224., 345., text, 14., c.muted, CC);
            } else {
                self.marquee(ui, d, "stage", (24., 345., 394.), text, 14., c.muted, true, false);
            }
        } else {
            d.title(224., 345., &self.timer, 22., c.muted, CC);
        }
        if v.double {
            let col = if phase == Phase::Connected {
                c.green
            } else if phase == Phase::Connecting {
                ORANGE
            } else {
                c.edge
            };
            d.line((14., 411.), (14., 504.), 2.3, col);
            for y in [411., 504.] {
                d.dot(14., y, 4., col);
            }
            if phase == Phase::Connecting && !self.settings.reduced {
                d.dot(14., 411. + 93. * (self.time * 1.3).fract(), 3.4, ORANGE);
            }
        }
        let mut y = 373.;
        if v.rows.is_empty() {
            if self.button(ui, d, "empty-add", d.rect(25., y, 392., 64.), "+  Добавить сервер", true) {
                self.open(Popup::Import);
            }
            y += 78.;
        } else {
            for i in if v.double { 0..2 } else { 1..2 } {
                let row = if i == 0 { v.entry_row() } else { v.selected() };
                let label = if i == 0 {
                    "1 · Вход"
                } else if v.double {
                    "2 · Выход"
                } else {
                    "Сервер"
                };
                let popup = if i == 0 {
                    Popup::Pick(Hop::Entry)
                } else if v.double {
                    Popup::Pick(Hop::Exit)
                } else {
                    Popup::Quick
                };
                let a = d.shift(22., y);
                let t = self.hit(ui, &a, ("tall-picked", i), a.rect(0., 0., 362., 43.), Kind::Card, label);
                let b = a.shift(t.pose.delta.x * 0.4, t.pose.delta.y * 0.4);
                self.accents.card(&b, b.rect(0., 0., 398., 81.), 17., if t.over() { c.raised } else { c.plate }, 3.);
                if let Some(row) = row {
                    self.assets.flag(&b, place(row, v).0, 31., 22., 33.);
                    self.marquee(ui, &b, ("home-name", i), (60., 14., 285.), &row.name, 15.2, c.text, true, t.over());
                    self.marquee(
                        ui,
                        &b,
                        ("home-provider", i),
                        (60., 33., 285.),
                        v.source(row),
                        11.9,
                        c.muted,
                        true,
                        t.res.has_focus(),
                    );
                    self.protocol_badge(ui, &b, row, 112., 58., 91.);
                    self.ping(ui, &b, v, row, home_role(v, row), b.rect(211., 39., 126., 39.));
                    let fav = self.hit(ui, &b, ("home-fav", i), b.rect(353., 3., 41., 40.), Kind::Toggle, "Избранное");
                    b.icon(
                        Icon::Star,
                        373.,
                        23.,
                        21.,
                        if self.settings.stars.contains(&row.id) {
                            c.accent
                        } else if fav.over() {
                            ORANGE
                        } else {
                            c.edge
                        },
                        fav.pose.angle,
                    );
                    if fav.clicked() {
                        self.star(row.id);
                    }
                } else {
                    b.label(19., 23., "Выберите сервер", 16., c.warning, LC);
                }
                b.title(18., 57., label, 13.3 / d.font, if c.light { BLACK } else { YELLOW }, LC);
                if self.icon_button(
                    ui,
                    &b,
                    ("tall-chevron", i),
                    b.rect(350., 42., 43., 36.),
                    Icon::Chevron,
                    "Выбор сервера",
                ) || t.clicked()
                {
                    self.open(popup);
                }
                y += 92.;
            }
            let delay = v.status.latency_ms.map_or("—".into(), |n| format!("{n} мс"));
            d.label(
                224.,
                y + 6.,
                format!("{}  /  {delay}", if v.double { "Весь маршрут" } else { "Действующий маршрут" }),
                13.1,
                c.muted,
                CC,
            );
            y += 28.;
            if self.button(
                ui,
                d,
                "double",
                d.rect(23., y, 157., 36.),
                if v.double { "Один сервер" } else { "Двойной VPN" },
                v.double,
            ) {
                if v.double {
                    self.route_action(v, Action::Single)
                } else if v.selected().is_some() {
                    self.open(Popup::Pick(Hop::Entry))
                } else {
                    self.open(Popup::Quick);
                }
            }
            if v.double
                && self.icon_button(ui, d, "swap", d.rect(183., y, 37., 37.), Icon::Swap, "Поменять вход и выход")
                && let (Some(a), Some(b)) = (v.entry_row(), v.selected())
            {
                self.route_action(v, Action::Pair(b.id, a.id));
            }
            let x = if v.double { 224. } else { 193. };
            self.route_shortcut(ui, d, v, d.rect(x, y, 420. - x, 36.));
            y += 54.;
        }
        self.device_shortcut(ui, d, v, d.rect(23., y, 397., 46.));
        y += 61.;
        let hit = self.hit(ui, d, "metrics", d.rect(22., y, 398., 78.), Kind::Text, "Статистика");
        for i in 0..2 {
            let x = 39. + 204. * i as f32;
            let (icon, ink) = if i == 0 { (Icon::Down, c.green) } else { (Icon::Up, ORANGE) };
            d.icon(icon, x, y + 12., 18., ink, hit.pose.angle);
            let speed = self.metrics.speed[i];
            let rate = if !self.metrics.measured {
                "— Мбит/с".into()
            } else if speed >= 1000. {
                format!("{:.2} Гбит/с", speed / 1000.)
            } else {
                format!("{speed:.1} Мбит/с")
            };
            d.title(x + 17., y + 12., rate, 16. / d.font.max(1.), c.text, LC);
            let total = if i == 0 { self.metrics.totals.download_total } else { self.metrics.totals.upload_total };
            d.label(x + 17., y + 32., crate::metrics::bytes(total), 11.8, c.muted, LC);
        }
        self.graph(d, 33., y + 47., 375., 23., false);
        if hit.clicked() {
            self.navigate(Page::Stats)
        }
        y += 76.;
        let small = d.shift(99. - 839., y + 15. - 617.);
        self.address(ui, &small, v, if v.mode == Mode::Tun { "TUN" } else { "ПРОКСИ" });
        y + 62.
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn tall_group(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        v: &View,
        group: Option<&Group>,
        scope: usize,
        open: bool,
        narrow: bool,
    ) {
        let c = d.c;
        let id = group.map_or(0, |g| g.id);
        let name = group.map_or("Мои серверы", |g| g.name.as_str());
        let full = scope == 0 && group.is_some();
        let height = if full { 123. } else { 46. };
        let face = d.rect(0., 3., 390., height);
        if full {
            self.accents.card(d, face, 15., c.raised, 3.)
        } else {
            d.plate(face, 15., c.raised, 3.)
        }
        if full {
            let grip = ui.interact(
                d.rect(0., 6., 28., height - 8.),
                ui.make_persistent_id(("drag-subscription", id)),
                if !narrow { Sense::drag() } else { Sense::hover() },
            );
            if !narrow && grip.drag_started() {
                self.directory.drag = Some(id);
                self.audio.play(Cue::Down);
            }
            for x in [11., 17.] {
                for y in [49., 56., 63.] {
                    d.dot(x, y, 1.8, if grip.hovered() { ORANGE } else { c.muted });
                }
            }
        }
        let x = if full { 29. } else { 5. };
        let end = if full { 195. } else { 235. };
        let t = self.hit(ui, d, ("tall-group", scope, id), d.rect(x, 5., end - x, 41.), Kind::Nav, name);
        d.icon(
            Icon::Chevron,
            x + 12.,
            26.,
            13.,
            if t.over() { ORANGE } else { c.text },
            if open || narrow { 0. } else { -FRAC_PI_2 },
        );
        let exit = v.selected().is_some_and(|r| r.subscription.unwrap_or(0) == id);
        let entry = v.double && v.entry_row().is_some_and(|r| r.subscription.unwrap_or(0) == id);
        let selected = entry || exit;
        if selected {
            let ink = if c.light {
                BLACK
            } else if v.status.phase == Phase::Connected {
                c.green
            } else {
                YELLOW
            };
            d.fill(d.rect(0., 15., 4., height - 24.), 4., ink);
            d.title(
                end - 6.,
                26.,
                if entry && exit {
                    "A+B"
                } else if entry {
                    "A"
                } else if v.double {
                    "B"
                } else {
                    "✓"
                },
                11.7 / d.font,
                ink,
                RC,
            );
        }
        self.marquee(
            ui,
            d,
            ("portrait-sub", id),
            (x + 26., 25., end - x - 30. - if selected { if entry && exit { 39. } else { 24. } } else { 0. }),
            name,
            14.4,
            c.text,
            selected,
            t.over(),
        );
        if t.clicked() && !narrow {
            let collapsed =
                if scope == 0 { &mut self.settings.collapsed } else { &mut self.settings.compact_collapsed[scope - 1] };
            if !collapsed.insert(id) {
                collapsed.remove(&id);
            }
            self.audio.play(Cue::Tab)
        }
        self.group_ping(ui, d, v, id, d.rect(end + 1., 7., 100., 37.), list_role(v, self.popup));
        if let Some(g) = group {
            if self.icon_button(
                ui,
                d,
                ("refresh-tall", id),
                d.rect(end + 105., 6., 39., 39.),
                Icon::Refresh,
                if g.loading { "Обновляется" } else { "Обновить подписку" },
            ) && !g.loading
            {
                self.send(Action::Refresh(id, None));
            }
            if full {
                if self.icon_button(
                    ui,
                    d,
                    ("edit-tall", id),
                    d.rect(345., 6., 39., 39.),
                    Icon::More,
                    "Управление подпиской",
                ) {
                    self.directory.alias = g.alias.clone().unwrap_or_default();
                    self.directory.client = g.client;
                    self.open(Popup::Manage(id));
                }
                let (amount, left, part) = quota(&g.info);
                let (date, remaining) = deadline(&g.info, checks::now());
                let note = if g.failed {
                    "Сбой обновления · "
                } else if g.loading {
                    "Обновление · "
                } else {
                    ""
                };
                self.marquee(
                    ui,
                    d,
                    ("quota", id),
                    (36., 60., 333.),
                    &format!("{note}{amount}  ·  {left}"),
                    12.6,
                    if g.failed || g.info.exhausted() { c.warning } else { c.text },
                    true,
                    t.res.has_focus(),
                );
                d.fill(d.rect(36., 78., 330., 5.), 3., c.edge);
                if let Some(f) = part {
                    d.fill(d.rect(36., 78., 330. * f.clamp(0., 1.), 5.), 3., if c.light { BLACK } else { YELLOW });
                }
                self.marquee(
                    ui,
                    d,
                    ("deadline", id),
                    (36., 103., 333.),
                    &format!("{date}  ·  {remaining}"),
                    12.2,
                    if g.info.expired(checks::now()) { c.warning } else { c.muted },
                    true,
                    false,
                );
            }
        }
    }
    pub(crate) fn tall_row(&mut self, ui: &Ui, d: &Canvas, v: &View, row: &Row, quick: bool) {
        let id = row.id;
        let active = row.is_selected || v.entry == Some(id);
        let c = d.c;
        let t = self.hit(ui, d, ("node", id), d.rect(0., -43., 335., 48.), Kind::Card, &row.name);
        let a = d.shift(t.pose.delta.x * 0.5, t.pose.delta.y * 0.4);
        let rect = a.rect(0., -43., 390., 85.);
        self.accents.card(&a, rect, 16., if t.over() { c.raised } else { c.plate }, 2.);
        if active {
            a.border(rect, 16., 2., if c.light { BLACK } else { YELLOW });
        }
        self.assets.flag(&a, place(row, v).0, 30., -18., 33.);
        self.marquee(ui, &a, ("node-title", id), (61., -26., 274.), &row.name, 15.2, c.text, active, t.over());
        self.marquee(
            ui,
            &a,
            ("node-provider", id),
            (61., -6., 272.),
            v.source(row),
            12.,
            c.muted,
            active,
            t.res.has_focus(),
        );
        let fav = self.hit(ui, d, ("star", id), d.rect(340., -41., 44., 44.), Kind::Toggle, "Избранное");
        d.icon(
            Icon::Star,
            361.,
            -19.,
            21.,
            if self.settings.stars.contains(&id) {
                c.accent
            } else if fav.over() {
                ORANGE
            } else {
                c.edge
            },
            fav.pose.angle,
        );
        if fav.clicked() {
            self.star(id);
        }
        self.protocol_badge(ui, d, row, 15., 21., 93.);
        self.ping(ui, d, v, row, list_role(v, self.popup), d.rect(119., 2., 127., 37.));
        if active {
            d.label(
                250.,
                21.,
                if v.entry == Some(id) {
                    "1 · Вход"
                } else if v.double {
                    "2 · Выход"
                } else {
                    "Выбран"
                },
                11.7,
                c.text,
                LC,
            );
        }
        if !quick
            && (self.icon_button(ui, d, ("delete", id), d.rect(343., 3., 37., 36.), Icon::Trash, "Удалить сервер")
                || t.res.secondary_clicked())
        {
            self.open(Popup::Delete(id, row.subscription));
            return;
        }
        if t.clicked() {
            self.select_row(v, row);
        }
    }

    fn tall_stats(&mut self, ui: &Ui, d: &Canvas, v: &View) -> f32 {
        let c = d.c;
        d.heavy(24., 30., "Статистика", 24., c.text, LC);
        d.title(419., 30., self.metrics.timer(), 18., c.text, RC);
        let mut y = 72.;
        for row in [v.entry_row().filter(|_| v.double), v.selected()].into_iter().flatten() {
            self.marquee(ui, d, ("stats", row.id), (24., y, 251.), &row.name, 15., c.text, true, false);
            self.ping(ui, d, v, row, home_role(v, row), d.rect(286., y - 20., 132., 40.));
            y += 45.;
        }
        let latency = v.status.latency_ms.map_or("—".into(), |n| format!("{n} мс"));
        d.label(24., y, format!("Действующий маршрут   /   {latency}"), 14., c.muted, LC);
        y += 26.;
        d.plate(d.rect(20., y, 403., 222.), 20., c.plate, 4.);
        d.title(37., y + 26., "Трафик", 18., c.text, LC);
        for i in 0..5 {
            let line = y + 51. + i as f32 * 32.;
            d.line((38., line), (400., line), 1., alpha(c.text, 0.11));
        }
        self.graph(d, 38., y + 51., 362., 128., true);
        if self.metrics.history.is_empty() {
            d.label(218., y + 116., "Пока нет данных", 15., c.muted, CC);
        }
        d.label(
            38.,
            y + 201.,
            if self.demo { "90 замеров · Демо" } else { "Последние 90 измерений" },
            13.,
            c.muted,
            LC,
        );
        y += 258.;
        for i in 0..2 {
            let (title, total, ink) = if i == 0 {
                ("Получено", self.metrics.totals.download_total, c.green)
            } else {
                ("Отправлено", self.metrics.totals.upload_total, ORANGE)
            };
            d.label(25., y, title, 16., c.text, LC);
            d.title(412., y, crate::metrics::bytes(total), 19., ink, RC);
            d.label(25., y + 27., format!("Пик  /  {:.1} Мбит/с", self.metrics.peak[i]), 14., c.muted, LC);
            y += 69.;
        }
        if self.button(ui, d, "diag-stats", d.rect(23., y, 393., 46.), "Диагностика", true) {
            self.open(Popup::Diagnostics);
        }
        y + 62.
    }
    fn tall_about(&mut self, ui: &Ui, d: &Canvas, v: &View) -> f32 {
        let c = d.c;
        let a = d.shift(26., 0.);
        a.p.image(
            self.assets.logo.id(),
            a.rect(80., 7., 230., 197.),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            WHITE,
        );
        a.heavy(194., 229., "ZZZvpn", 33., c.text, CC);
        a.title(
            194.,
            268.,
            format!("Версия {}   /   mihomo {}", zzzvpn_core::display_version(), zzzvpn_core::mihomo::VERSION),
            15.,
            c.muted,
            CC,
        );
        let mut y = 297.;
        wrap(
            &a,
            &mut y,
            388.,
            if self.demo {
                "Демо · Данные вымышлены, защита VPN выключена."
            } else {
                "Подписки и профили защищены Windows DPAPI."
            },
            15.,
            c.text,
        );
        wrap(
            &a,
            &mut y,
            388.,
            "Ctrl + Enter    Подключить или отключить\nCtrl + 1–6        Перейти в раздел\nCtrl + O            Повернуть окно\nEsc                    Закрыть диалог или отменить",
            14.,
            c.muted,
        );
        wrap(
            &a,
            &mut y,
            388.,
            "Звук  /  Kenney, CC0     ·     Флаги  /  flag-icons, MIT\nRusso One, Golos Text, Unbounded, OFL\nСетевое ядро  /  mihomo, GPL-3.0",
            12.5,
            c.muted,
        );
        if self.button(ui, &a, "diag-about", a.rect(0., y, 221., 44.), "Диагностика", true) {
            self.open(Popup::Diagnostics);
        }
        if self.button(ui, &a, "quit", a.rect(233., y, 152., 44.), "Выйти", false) {
            self.quit(ui.ctx());
        }
        if v.status.phase.is_active() {
            a.label(0., y + 69., "При выходе соединение завершится.", 14., c.muted, LC);
        }
        y + 92.
    }
    fn tall_settings(&mut self, ui: &Ui, d: &Canvas, v: &View) -> f32 {
        let c = d.c;
        d.heavy(25., 30., "Настройки", 23., c.text, LC);
        if self.button(ui, d, "routes-pref", d.rect(238., 9., 181., 40.), "Маршрутизация", false) {
            self.open(Popup::Routing);
        }
        for (i, label) in ["Внешний вид", "Движение", "Звук", "Соединение", "При входе"].into_iter().enumerate()
        {
            let (x, width) = if i < 3 { (22. + 135. * i as f32, 127.) } else { (22. + 204. * (i - 3) as f32, 195.) };
            if self.button(
                ui,
                d,
                ("tab", i),
                d.rect(x, if i < 3 { 68. } else { 116. }, width, 38.),
                label,
                self.tab == i,
            ) {
                self.tab = i;
                self.audio.play(Cue::Tab);
                self.preview_age = 0.;
            }
        }
        if self.button(
            ui,
            d,
            "privacy-pref",
            d.rect(23., 166., 395., 40.),
            "Приватность   /   Отпечаток устройства",
            false,
        ) {
            self.open(Popup::Device)
        }
        self.orientation_row(ui, d, 23., 224., 395.);
        let mut a = d.shift(39., 290.);
        a.font = a.font.min(1.09);
        a.plate(a.rect(-16., -11., 395., if self.tab == 4 { 344. } else { 411. }), 20., c.plate, 5.);
        let w = 360.;
        macro_rules! flip {
            ($y:expr,$name:expr,$key:ident) => {
                self.settings.$key = self.switch(ui, &a, (0., $y, w), $name, self.settings.$key)
            };
        }
        macro_rules! range {
            ($y:expr,$name:expr,$key:ident,$lo:expr,$hi:expr) => {
                self.settings.$key = self.slider(ui, &a, (0., $y, w), $name, self.settings.$key, ($lo, $hi))
            };
        }
        match self.tab {
            0 => {
                if self.switch(ui, &a, (0., 17., w), "Светлая тема", self.settings.light) != self.settings.light
                {
                    self.theme(d, a.xy(w - 20., 17.))
                }
                range!(87., "Масштаб интерфейса", scale, 0.85, 1.2);
                if self.switch(ui, &a, (0., 135., w), "Компактное меню", !self.settings.expanded)
                    == self.settings.expanded
                {
                    self.expand();
                }
                flip!(187., "Закрепить состояние меню", pinned);
                range!(260., "Декоративные эффекты", decor, 0., 1.);
                flip!(309., "Зерно и текстуры", grain);
                flip!(363., "Экономичный режим", eco);
            }
            1 => {
                flip!(20., "Физика элементов", physics);
                range!(89., "Упругость", bounce, 0., 2.);
                range!(149., "Раскачивание окна", swing, 0., 2.);
                range!(209., "Инерция", inertia, 0.4, 1.8);
                range!(269., "Скорость анимаций", speed, 0.5, 1.8);
                range!(329., "Эффекты ошибки", alarm, 0., 1.);
                flip!(370., "Уменьшить движение", reduced);
            }
            2 => {
                for (i, label) in
                    ["Общая громкость", "Кнопки", "Уведомления", "Соединение", "Ошибки"].iter().enumerate()
                {
                    self.settings.volume[i] =
                        self.slider(ui, &a, (0., 39. + 57. * i as f32, w), label, self.settings.volume[i], (0., 1.));
                }
                flip!(310., "Звук наведения", hover);
                flip!(363., "Отключить все звуки", mute);
            }
            4 => self.login_settings(ui, &a.shift(0., -278.), v),
            _ => {
                for (i, (mode, label)) in [(Mode::Proxy, "Прокси"), (Mode::Tun, "TUN")].into_iter().enumerate() {
                    if self.button(ui, &a, ("mode", i), a.rect(i as f32 * 185., 5., 174., 38.), label, v.mode == mode) {
                        self.select_mode(mode, v);
                    }
                }
                a.wrap(
                    0.,
                    55.,
                    w,
                    if v.mode == Mode::Tun {
                        "TUN · трафик компьютера. Смена режима переподключит VPN."
                    } else {
                        "Прокси · только программы с системным прокси Windows."
                    },
                    13.8,
                    c.muted,
                );
                if self.switch(ui, &a, (0., 127., w), "Обход LAN", v.bypass_lan) != v.bypass_lan {
                    self.send(Action::SetLan(!v.bypass_lan));
                }
                a.wrap(0., 151., w, "Прямой доступ к роутеру, принтерам и общим папкам.", 13.5, c.muted);
                let on = v.status.protection.enabled();
                if v.status.protection != Protection::Unknown && !v.applying {
                    if self.switch(ui, &a, (0., 222., w), "Блокировать сеть без VPN", on) != on {
                        if on {
                            self.send(Action::SetProtection(false));
                        } else {
                            self.open(Popup::Protection);
                        }
                    }
                } else if self.button(ui, &a, "protect-details", a.rect(0., 198., w, 38.), "Диагностика защиты", false)
                {
                    self.open(Popup::Diagnostics);
                }
                a.label(0., 254., v.status.protection.label(), 14., c.muted, LC);
                self.route_shortcut(ui, &a, v, a.rect(0., 282., w, 38.));
                flip!(357., "Скрывать IP на главной", masked);
            }
        }
        let y = if self.tab == 4 { 645. } else { 710. };
        if self.button(ui, d, "preview-cue", d.rect(23., y, 189., 41.), "Эффект", false) {
            self.preview_age = 0.;
            self.audio.play(if self.tab == 2 { Cue::Online } else { Cue::Power });
        }
        if self.button(
            ui,
            d,
            "preview-btn",
            d.rect(222., y, 197., 41.),
            if self.demo { "Сценарии демо" } else { "Диагностика" },
            false,
        ) {
            self.open(if self.demo { Popup::Demo } else { Popup::Diagnostics });
        }
        if self.button(ui, d, "reset", d.rect(23., y + 54., 397., 41.), "Сбросить настройки", false) {
            self.open(Popup::Reset);
        }
        y + 112.
    }

    pub fn tall_dialog(&mut self, ui: &mut Ui, d: &Canvas, v: &View, popup: Popup, screen: Rect) {
        if popup == Popup::Device {
            self.device_dialog(ui, d, v, screen);
            return;
        }
        if popup == Popup::Routing {
            self.routing_dialog(ui, d, v, screen);
            return;
        }
        let full = matches!(popup, Popup::Quick | Popup::Pick(_));
        let height = screen.height() / d.k;
        let h = if full {
            height - 68.
        } else {
            (height - 88.).min(match popup {
                Popup::Details(_) | Popup::Diagnostics | Popup::Manage(_) => 677.,
                Popup::Import | Popup::Protection => 555.,
                Popup::Demo | Popup::Fault => 427.,
                _ => 331.,
            })
        };
        let alarm = popup == Popup::Fault;
        let power = alarm && self.page == Page::Home;
        let y = if power {
            402_f32.min(height - 228.)
        } else if full {
            54.
        } else {
            ((height - h) * 0.5).max(56.)
        };
        let h = if power { (height - y - 14.).min(427.) } else { h };
        let mut a = d.clone();
        let p = self.body("popup", Kind::Dialog);
        if !self.settings.reduced && !power {
            a = a.shift(p.delta.x, p.delta.y - 31. * (1. - (self.pop_age * 4.4).min(1.)).powi(3));
        }
        if alarm {
            a.c = Palette::new(false);
        }
        let c = a.c;
        let title = match popup {
            Popup::Quick => "Выбор сервера",
            Popup::Pick(Hop::Entry) => "1 · Выберите вход",
            Popup::Pick(Hop::Exit) => "2 · Выберите выход",
            Popup::Details(_) => "Сведения о сервере",
            Popup::Diagnostics => "Диагностика",
            Popup::Manage(_) => "Подписка",
            Popup::Import => "Добавить сервер",
            Popup::Protection => "Блокировка сети",
            Popup::Demo => "Сценарии демо",
            Popup::Fault => "Ошибка подключения",
            Popup::Reset => "Сбросить настройки?",
            Popup::Delete(_, _) => "Удалить сервер?",
            Popup::DeleteGroup(_) => "Удалить подписку?",
            Popup::Device | Popup::Routing => return,
        };
        let cover =
            Rect::from_min_max(pos2(screen.left(), screen.top() + if power { y * d.k } else { 52. * d.k }), screen.max);
        a.fill(cover, 0., alpha(BLACK, 0.73));
        let card = a.rect(10., y, 425., h);
        a.plate(card, 24., if alarm { rgb(0x210f13) } else { c.plate }, 6.);
        if alarm {
            a.border(card, 24., 2., RED);
            let heat =
                if self.settings.reduced { 0. } else { (1. - self.pop_age / 0.85).clamp(0., 1.) * self.settings.alarm };
            if heat > 0. {
                let target = a.clip(card);
                for i in 0..42 {
                    let py = y + 10. + i as f32 * 10. + (self.pop_age * 24.) % 10.;
                    target.line((12., py), (432., py), 1.2, alpha(RED, heat * 0.18));
                }
                for (offset, ink) in [(-5., RED), (5., rgb(0x1bd8f6))] {
                    target.title(77. + offset * heat, y + 35., title, 18.3 / a.font.max(1.), alpha(ink, heat), LC);
                }
            }
        }
        a.stripes(
            29.,
            y + 28.,
            3,
            13.,
            if alarm {
                RED
            } else if c.light {
                BLACK
            } else {
                YELLOW
            },
        );
        a.title(77., y + 35., title, 18.3 / a.font.max(1.), c.text, LC);
        if self.icon_button(ui, &a, "dialog-close", a.rect(380., y + 16., 38., 38.), Icon::Close, "Закрыть") {
            self.dismiss();
            return;
        }
        let mut modal = ui.new_child(UiBuilder::new().id_salt("modal").max_rect(screen));
        if full {
            self.list(&mut modal, &a, v, true);
            return;
        }
        let inside = a.rect(30., y + 70., 391., h - 87.);
        let mut layer = modal.new_child(UiBuilder::new().id_salt(("portrait-dialog", title)).max_rect(inside));
        layer.set_clip_rect(inside);
        ScrollArea::vertical().id_salt(title).auto_shrink(false).show(&mut layer, |ui| {
            let p = Canvas {
                o: ui.max_rect().min,
                p: a.p.with_clip_rect(ui.clip_rect()),
                font: a.font.min(1.12),
                ..a.clone()
            };
            let extent = self.tall_contents(ui, &p, v, popup, 372.);
            ui.set_height((extent + 9.) * p.k);
        });
    }

    fn tall_contents(&mut self, ui: &mut Ui, d: &Canvas, v: &View, popup: Popup, w: f32) -> f32 {
        let c = d.c;
        let mut y = 5.;
        const RECOVERY: &str = r#"& "$env:ProgramFiles\ZZZvpn\ZZZvpn Service.exe" recover-network"#;
        match popup {
            Popup::Import => {
                wrap(
                    d,
                    &mut y,
                    w,
                    "Вставьте сервер, HTTPS-подписку или профиль Happ / INCY. Для нескольких серверов используйте отдельные строки.",
                    14.,
                    c.muted,
                );
                let r = d.rect(0., y, w, 99.);
                d.fill(r, 15., c.raised);
                let bounds = Rect::from_min_max(r.min + vec2(12., 9.) * d.k, r.max - vec2(50., 9.) * d.k);
                let mut field = ui.new_child(UiBuilder::new().id_salt("import-scroll").max_rect(bounds));
                field.set_clip_rect(bounds.intersect(ui.clip_rect()));
                let busy = self.pending_import.is_some();
                if busy {
                    field.disable();
                }
                let (edit, shortcut) = ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(&mut field, |ui| crate::edit::link_field(ui, &mut self.input, self.show_link, d.k))
                    .inner;
                if self.focus_link && self.pop_age > 0.1 {
                    edit.request_focus();
                    self.focus_link = false;
                }
                crate::edit::feedback(&mut self.audio, &edit);
                if edit.changed() {
                    self.import_error = None;
                }
                if self.icon_button(
                    ui,
                    d,
                    "link-eye",
                    d.rect(w - 46., y + 29., 39., 40.),
                    Icon::Eye,
                    if self.show_link { "Скрыть ссылку" } else { "Показать ссылку" },
                ) {
                    self.show_link = !self.show_link;
                    edit.request_focus();
                }
                if !self.show_link {
                    d.line((w - 35., y + 58.), (w - 18., y + 40.), 1.8, c.text);
                }
                y += 122.;
                self.client_picker(ui, d, 0., y, w);
                y += 79.;
                if let Some(message) = &self.import_error {
                    wrap(d, &mut y, w, message.clone(), 13.7, c.warning);
                }
                let paste = self.button(ui, d, "clipboard", d.rect(0., y, w, 40.), "Из буфера обмена", false);
                y += 52.;
                let submit = self.button(
                    ui,
                    d,
                    "submit",
                    d.rect(0., y, w, 44.),
                    if busy {
                        "Проверка…"
                    } else if zzzvpn_core::routing::looks_like(&self.input) {
                        "Маршрутизация"
                    } else if self.import_error.is_some() {
                        "Повторить"
                    } else {
                        "Добавить"
                    },
                    true,
                );
                y += 57.;
                if !busy && (paste || submit || shortcut) {
                    self.submit_import(paste);
                }
                if v.can_import {
                    wrap(d, &mut y, w, "Старый профиль останется на месте.", 14., c.muted);
                    if self.button(ui, d, "legacy", d.rect(0., y, w, 41.), "Скопировать профиль ZoneVPN", false)
                    {
                        self.send(Action::ImportPrevious);
                        self.dismiss();
                    }
                    y += 52.;
                }
            }
            Popup::Manage(id) => {
                let Some(g) = v.groups.iter().find(|g| g.id == id) else {
                    self.dismiss();
                    return y;
                };
                self.marquee(ui, d, "sub-full", (0., y + 14., w), &g.name, 16., c.text, true, false);
                y += 39.;
                d.fill(d.rect(0., y, w, 45.), 12., c.raised);
                let edit = ui.place(
                    d.rect(10., y + 8., w - 20., 32.),
                    TextEdit::singleline(&mut self.directory.alias)
                        .hint_text(g.info.title.as_deref().unwrap_or("Название"))
                        .frame(Frame::NONE)
                        .char_limit(2048)
                        .desired_width((w - 22.) * d.k)
                        .font(FontId::proportional(16. * d.k)),
                );
                crate::edit::feedback(&mut self.audio, &edit);
                y += 56.;
                if self.button(ui, d, "provider-title", d.rect(0., y, w, 38.), "Вернуть имя провайдера", false)
                {
                    self.directory.alias.clear();
                    self.send(Action::Rename(id, None));
                }
                y += 58.;
                self.client_picker(ui, d, 0., y, w);
                y += 79.;
                let updated = g.updated.map_or_else(
                    || "Нет обновлений".to_owned(),
                    |t| {
                        format!(
                            "Обновлено {}",
                            crate::groups::local(
                                t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs(),
                                true
                            )
                        )
                    },
                );
                wrap(d, &mut y, w, updated, 14., c.muted);
                let (q, l, _) = quota(&g.info);
                let (dt, left) = deadline(&g.info, checks::now());
                wrap(d, &mut y, w, format!("{q}  ·  {l}\n{dt}    {left}"), 13.4, c.text);
                for (i, text) in ["Сохранить", "Сохранить и обновить"].iter().enumerate() {
                    if self.button(ui, d, ("confirm-group", i), d.rect(0., y, w, 40.), text, i == 1) {
                        self.apply_group(g, i == 1);
                    }
                    y += 51.;
                }
                let index = v.groups.iter().position(|g| g.id == id).unwrap_or(0);
                for (i, text) in ["Выше", "Ниже"].iter().enumerate() {
                    if self.button(ui, d, ("move", i), d.rect(i as f32 * 191., y, 181., 39.), text, false)
                        && (if i == 0 { index > 0 } else { index + 1 < v.groups.len() })
                    {
                        let before =
                            if i == 0 { Some(v.groups[index - 1].id) } else { v.groups.get(index + 2).map(|g| g.id) };
                        self.send(Action::MoveGroup(id, before));
                        self.dismiss();
                    }
                }
                y += 54.;
                if self.danger_button(ui, d, "remove-feed", d.rect(0., y, w, 42.), "Удалить подписку…", false)
                {
                    self.open(Popup::DeleteGroup(id));
                }
                y += 55.;
            }
            Popup::Details(id) => {
                if let Some(row) = v.rows.iter().find(|r| r.id == id) {
                    self.marquee(ui, d, "details-title", (0., y + 14., w), &row.name, 18., c.text, true, false);
                    y += 44.;
                    self.marquee(ui, d, "details-group", (0., y + 12., w), v.source(row), 14., c.muted, true, false);
                    y += 49.;
                    let x = row.details;
                    for (label, val) in [
                        ("Протокол", x.protocol),
                        ("Транспорт", x.transport.unwrap_or("—")),
                        ("Защита", x.protection.unwrap_or("—")),
                    ] {
                        d.label(0., y, label, 15., c.muted, LC);
                        d.title(w, y, val, 15., c.text, RC);
                        y += 38.;
                    }
                    if let Some(port) = x.port {
                        d.label(0., y, "Порт", 15., c.muted, LC);
                        d.title(w, y, port, 15., c.text, RC);
                        y += 38.;
                    }
                    let role = self.details_role(v, row);
                    self.marquee(
                        ui,
                        d,
                        "info-role",
                        (0., y, w),
                        &checks::context_label(v, role),
                        14.,
                        c.text,
                        true,
                        false,
                    );
                    y += 23.;
                    self.ping(ui, d, v, row, role, d.rect(0., y, 144., 39.));
                    y += 51.;
                    if let Some(s) = self.checks.at(v, row, role) {
                        wrap(d, &mut y, w, s.info(), 14., c.muted);
                    }
                    if (row.is_selected || v.entry == Some(id))
                        && let Some(delay) = v.status.latency_ms
                    {
                        wrap(d, &mut y, w, format!("Действующий маршрут  /  {delay} мс"), 15., c.text);
                    }
                } else {
                    wrap(d, &mut y, w, "Сервер удалён при обновлении подписки.", 15., c.warning);
                }
            }
            Popup::Diagnostics => {
                let home = v.status.clock.home.as_ref();
                let home_name = if self.demo {
                    "W. Europe Standard Time"
                } else {
                    home.map_or(v.status.timezone.name.as_str(), |h| &h.key)
                };
                let exit = v.status.exit.as_ref().map_or("", |x| x.timezone.as_str());
                let system = if self.demo {
                    if exit.is_empty() { home_name } else { exit }
                } else {
                    v.status.timezone.name.as_str()
                };
                let system = if v.status.clock.zone == zzzvpn_core::ipc::ZoneResult::Unverified {
                    v.status.clock.interactive.as_ref().map_or(system, |a| &a.name)
                } else {
                    system
                };
                let tick = self.demo.then_some(v.status.traffic.map_or(0, |t| t.sample_ms));
                wrap(
                    d,
                    &mut y,
                    w,
                    if self.demo {
                        "Демо · оба времени имитируются"
                    } else {
                        "Состояние службы Windows"
                    },
                    15.,
                    c.text,
                );
                wrap(
                    d,
                    &mut y,
                    w,
                    format!(
                        "{}  ·  {}",
                        v.status.protection.label(),
                        match v.status.active_mode {
                            Some(Mode::Tun) => "TUN",
                            Some(Mode::Proxy) => "Прокси",
                            None => "—",
                        }
                    ),
                    14.,
                    c.muted,
                );
                for (label, name, saved) in [
                    ("Домашний пояс", home_name, home),
                    ("Пояс выхода", exit, None),
                    ("Пояс Windows", system, home.filter(|h| h.key == system)),
                ] {
                    let text = crate::clock::diagnostic_time(name, saved, tick);
                    d.label(0., y + 12., label, 13.7, c.muted, LC);
                    self.marquee(ui, d, ("diag-time", label), (0., y + 36., w), &text, 14., c.text, true, false);
                    y += 64.;
                }
                let info = v.status.clock.zone.reason().or(v.status.message.as_deref()).unwrap_or(if self.demo {
                    "Тестовая дата, системный пояс не меняется."
                } else {
                    "В отдельных приложениях пояс может обновиться после перезапуска."
                });
                wrap(d, &mut y, w, info, 14., c.muted);
                if let Some(ms) = v.status.latency_ms {
                    wrap(d, &mut y, w, format!("Действующий маршрут  /  {ms} мс"), 14., c.text);
                }
                self.route_shortcut(ui, d, v, d.rect(0., y, w, 39.));
                y += 53.;
                for r in [v.entry_row().filter(|_| v.double), v.selected()].into_iter().flatten() {
                    self.marquee(ui, d, ("diag-server", r.id), (0., y + 16., 228.), &r.name, 14., c.text, true, false);
                    self.ping(ui, d, v, r, home_role(v, r), d.rect(236., y - 3., 135., 40.));
                    y += 44.;
                    if let Some(s) = self.checks.at(v, r, home_role(v, r)) {
                        wrap(d, &mut y, w, s.info(), 13., c.muted);
                    }
                }
                wrap(
                    d,
                    &mut y,
                    w,
                    if self.audio.ready.load(std::sync::atomic::Ordering::Acquire) {
                        "Звук  /  XAudio2"
                    } else {
                        "Звук  /  нет устройства"
                    },
                    13.,
                    c.muted,
                );
                wrap(d, &mut y, w, "Восстановление сети · PowerShell администратора", 13., c.muted);
                wrap(d, &mut y, w, RECOVERY, 13., c.text);
            }
            Popup::Demo => {
                wrap(
                    d,
                    &mut y,
                    w,
                    "Имитация без VPN. Выберите событие для проверки звука, анимации и восстановления.",
                    16.,
                    c.muted,
                );
                for (i, (label, fault)) in [
                    ("Сервер не отвечает", crate::demo::Fault::Server),
                    ("Нет интернета", crate::demo::Fault::Offline),
                    ("Обрыв соединения", crate::demo::Fault::Lost),
                ]
                .into_iter()
                .enumerate()
                {
                    if self.button(ui, d, ("fault", i), d.rect(0., y, w, 43.), label, false) {
                        self.navigate(Page::Home);
                        self.attempted = true;
                        self.send(Action::Simulate(fault));
                    }
                    y += 54.;
                }
            }
            Popup::Fault => {
                wrap(d, &mut y, w, self.last_error.clone(), 16., WHITE);
                for (i, text) in
                    ["Повторить подключение", "Выбрать другой сервер", "Открыть диагностику"].iter().enumerate()
                {
                    if self.button(ui, d, ("fault-help", i), d.rect(0., y, w, 46.), text, i == 0) {
                        match i {
                            0 => self.toggle(v),
                            1 => self.navigate(Page::Servers),
                            _ => self.open(Popup::Diagnostics),
                        }
                    }
                    y += 58.;
                }
            }
            Popup::Protection | Popup::Reset | Popup::Delete(_, _) | Popup::DeleteGroup(_) => {
                let (desc, ok) = match popup {
                    Popup::Protection => {
                        wrap(
                            d,
                            &mut y,
                            w,
                            "Блокировка действует на весь компьютер даже после выхода и перезагрузки. Без подтверждённого VPN у программ не будет интернета и LAN. При включении соединение установится заново.",
                            15.,
                            c.text,
                        );
                        wrap(d, &mut y, w, "Восстановление в PowerShell администратора", 14., c.muted);
                        wrap(d, &mut y, w, RECOVERY, 14., c.text);
                        if self.demo {
                            ("Демо · сеть не меняется", "Проверить в демо")
                        } else {
                            ("Не включайте через удалённый рабочий стол.", "Включить блокировку")
                        }
                    }
                    Popup::Reset => {
                        ("Вернуть оформление, движение и звук по умолчанию? Серверы и маршрут сохранятся.", "Сбросить")
                    }
                    Popup::Delete(id, _) => {
                        if let Some(r) = v.rows.iter().find(|r| r.id == id) {
                            self.marquee(ui, d, "delete-name", (0., y + 12., w), &r.name, 16., c.text, true, false);
                            y += 40.;
                        }
                        ("Будет удалён выбранный сервер. Связанный с ним маршрут остановится.", "Удалить сервер")
                    }
                    Popup::DeleteGroup(id) => {
                        if let Some(g) = v.groups.iter().find(|g| g.id == id) {
                            self.marquee(ui, d, "delete-group", (0., y + 12., w), &g.name, 16., c.text, true, false);
                            y += 40.;
                        }
                        ("Будут удалены эта подписка и её серверы. Связанный маршрут остановится.", "Удалить подписку")
                    }
                    _ => unreachable!(),
                };
                wrap(d, &mut y, w, desc, 15., c.muted);
                if self.button(ui, d, "accept", d.rect(0., y + 8., w, 44.), ok, true) {
                    match popup {
                        Popup::Protection => self.send(Action::SetProtection(true)),
                        Popup::Reset => self.reset_ui(),
                        Popup::Delete(id, _) => {
                            self.send(Action::RemoveServer(id));
                            self.settings.stars.remove(&id);
                        }
                        Popup::DeleteGroup(id) => {
                            for row in v.rows.iter().filter(|r| r.subscription == Some(id)) {
                                self.settings.stars.remove(&row.id);
                            }
                            self.settings.collapsed.remove(&id);
                            self.send(Action::RemoveSubscription(id));
                        }
                        _ => (),
                    }
                    self.dismiss();
                }
                y += 66.;
                if self.button(ui, d, "no", d.rect(0., y, w, 41.), "Отмена", false) {
                    self.dismiss();
                }
                return y + 53.;
            }
            _ => (),
        }
        if !matches!(popup, Popup::Import | Popup::Manage(_) | Popup::Fault) {
            if self.button(ui, d, "close-small", d.rect(0., y + 4., w, 42.), "Готово", true) {
                self.dismiss();
            }
            y += 55.;
        }
        y
    }
}
