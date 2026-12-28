use crate::{
    art::{CC, Canvas, Icon, LC, RC},
    audio::Cue,
    controller::{Action, View},
    metrics::bytes,
    physics::Kind,
    theme::*,
    window::{Page, Popup, Window},
};
use eframe::egui::*;
use zzzvpn_core::{APP_NAME, config::Mode, ipc::Phase, mihomo};

impl Window {
    pub(crate) fn heading(&mut self, d: &Canvas, small: &str) {
        let p = self.body("page-title", Kind::Sticker);
        let a = d.shift(p.delta.x, p.delta.y);
        a.stripes(174., 105., 3, 18., if d.c.light { BLACK } else { YELLOW });
        a.heavy(233., 112., self.page.name(), 30., d.c.text, LC);
        a.label(176., 155., small, 15., d.c.muted, LC);
    }
    pub fn servers(&mut self, ui: &mut Ui, d: &Canvas, v: &View, quick: bool) {
        self.list(ui, d, v, quick);
    }
    pub fn stats(&mut self, ui: &Ui, d: &Canvas, v: &View) {
        self.heading(
            d,
            if self.demo {
                "Показатели имитируются. Интернет-соединение не меняется."
            } else {
                "Счётчики mihomo за текущий или последний сеанс."
            },
        );
        d.title(1008., 113., self.metrics.timer(), 25., d.c.text, RC);
        let p = self.body("meter-panel", Kind::Card);
        let a = d.shift(p.delta.x, p.delta.y);
        a.plate(a.rect(174., 189., 833., 310.), 28., d.c.plate, 6.);
        for i in 0..5 {
            let y = 263. + i as f32 * 46.;
            a.line((209., y), (968., y), 1., alpha(d.c.text, 0.095));
        }
        for i in 0..15 {
            let x = 209. + i as f32 * 54.2;
            a.line((x, 263.), (x, 447.), 1., alpha(d.c.text, 0.052));
        }
        a.stripes(208., 215., 3, 12., if d.c.light { BLACK } else { YELLOW });
        a.title(251., 222., "Трафик", 20., d.c.text, LC);
        if let Some(row) = v.selected() {
            let name = if let Some(entry) = v.entry_row().filter(|_| v.double) {
                format!("Вход   {}    /    Выход   {}", entry.name, row.name)
            } else {
                row.name.clone()
            };
            self.marquee(ui, &a, "stats-server", (373., 222., 428.), &name, 14.4, d.c.text, true, false);
            self.ping(ui, &a, v, row, crate::checks::home_role(v, row), a.rect(836., 202., 135., 41.));
        }
        self.graph(&a, 209., 263., 759., 184., true);
        if self.metrics.history.is_empty() {
            a.label(588., 353., "График появится после начала передачи данных", 16., d.c.muted, CC);
        }
        a.label(209., 473., "Последние 90 измерений", 13., d.c.muted, LC);
        a.label(969., 473., "Сейчас", 13., d.c.muted, RC);
        for i in 0..2 {
            let x = 182. + i as f32 * 294.;
            let (title, icon, col, total) = if i == 0 {
                ("Получено", Icon::Down, d.c.green, self.metrics.totals.download_total)
            } else {
                ("Отправлено", Icon::Up, ORANGE, self.metrics.totals.upload_total)
            };
            d.icon(icon, x + 10., 550., 22., col, 0.);
            d.label(x + 36., 550., title, 17., d.c.muted, LC);
            d.title(x + 33., 585., bytes(total), 25., d.c.text, LC);
            d.label(x + 36., 620., format!("Пик  /  {:.1} Мбит/с", self.metrics.peak[i]), 14., d.c.muted, LC);
        }
        if self.button(ui, d, "stats-diag", d.rect(783., 556., 221., 48.), "Диагностика", true) {
            self.open(Popup::Diagnostics);
        }
    }
    pub fn about(&mut self, ui: &Ui, d: &Canvas, v: &View) {
        self.heading(d, "Клиент для Windows");
        let p = self.body("about-sticker", Kind::Sticker);
        let a = d.shift(p.delta.x, p.delta.y);
        let r = a.rect(173., 202., 336., 336.);

        a.p.image(self.assets.logo.id(), r.shrink(12. * d.k), Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)), Ink::WHITE);
        d.heavy(555., 224., APP_NAME, 40., d.c.text, LC);
        d.title(
            557.,
            278.,
            format!("Версия {}   /   mihomo {}", zzzvpn_core::display_version(), mihomo::VERSION),
            16.,
            d.c.muted,
            LC,
        );
        let desc = if self.demo {
            "Демонстрационный режим. Серверы, адрес и трафик вымышлены. Защита VPN выключена."
        } else {
            "Ссылки на серверы и подписки хранятся на этом компьютере под защитой Windows DPAPI."
        };
        d.wrap(558., 316., 439., desc, 16., d.c.text);
        d.wrap(558.,409.,436.,"Ctrl + Enter   Подключить или отключить\nCtrl + 1–6       Перейти в раздел\nCtrl + B           Свернуть или раскрыть меню\nEsc                   Закрыть диалог или отменить запуск",14.,d.c.muted);
        d.label(176., 572., "Звук  /  Kenney, CC0     ·     Флаги  /  flag-icons, MIT", 13., d.c.muted, LC);
        d.label(176., 596., "Шрифты  /  Russo One, Golos Text, Unbounded, OFL", 13., d.c.muted, LC);
        d.label(176., 620., "Сетевое ядро  /  mihomo, GPL-3.0", 13., d.c.muted, LC);
        if self.button(ui, d, "diag-about", d.rect(558., 535., 211., 43.), "Диагностика", true) {
            self.open(Popup::Diagnostics);
        }
        if self.button(ui, d, "quit", d.rect(787., 535., 213., 43.), "Выйти", false) {
            self.quit(ui.ctx());
        }
        if v.status.phase.is_active() {
            d.label(558., 604., "При выходе соединение завершится.", 14., d.c.muted, LC);
        }
    }
    pub fn preferences(&mut self, ui: &Ui, d: &Canvas, v: &View) {
        self.heading(d, "Изменения применяются сразу и сохраняются автоматически.");
        if self.button(ui, d, "privacy-settings", d.rect(538., 94., 213., 41.), "Приватность", false) {
            self.open(Popup::Device)
        }
        if self.button(ui, d, "routing-settings", d.rect(771., 94., 232., 41.), "Маршрутизация", false) {
            self.open(Popup::Routing)
        }
        for (i, label) in ["Внешний вид", "Движение", "Звук", "Соединение", "При входе"].iter().enumerate()
        {
            let r = d.rect(175. + i as f32 * 168., 190., 159., 43.);
            if self.button(ui, d, ("tab", i), r, label, self.tab == i) {
                self.audio.play(Cue::Tab);
                self.tab = i;
                self.preview_age = 0.;
            }
        }
        self.orientation_row(ui, d, 202., 630., 500.);
        let c = d.c;
        let x = 203.;
        let w = 499.;
        d.plate(d.rect(174., 256., 557., 365.), 24., c.plate, 5.);
        macro_rules! flip {
            ($y:expr,$name:expr,$key:ident) => {
                self.settings.$key = self.switch(ui, d, (x, $y, w), $name, self.settings.$key)
            };
        }
        macro_rules! range {
            ($y:expr,$name:expr,$key:ident,$lo:expr,$hi:expr) => {
                self.settings.$key = self.slider(ui, d, (x, $y, w), $name, self.settings.$key, ($lo, $hi))
            };
        }
        match self.tab {
            0 => {
                if self.switch(ui, d, (x, 292., w), "Светлая тема", self.settings.light) != self.settings.light
                {
                    self.theme(d, ui.input(|i| i.pointer.hover_pos()).unwrap_or(d.xy(678., 292.)));
                }
                range!(340., "Масштаб интерфейса", scale, 0.85, 1.2);
                if self.switch(ui, d, (x, 388., w), "Компактное меню", !self.settings.expanded)
                    == self.settings.expanded
                {
                    self.expand();
                }
                flip!(436., "Закрепить состояние меню", pinned);
                range!(484., "Декоративные эффекты", decor, 0., 1.);
                flip!(532., "Зерно и текстуры", grain);
                flip!(580., "Экономичный режим", eco);
            }
            1 => {
                flip!(292., "Физика элементов", physics);
                range!(340., "Упругость", bounce, 0., 2.);
                range!(388., "Раскачивание окна", swing, 0., 2.);
                range!(436., "Инерция", inertia, 0.4, 1.8);
                range!(484., "Скорость анимаций", speed, 0.5, 1.8);
                range!(532., "Эффекты ошибки", alarm, 0., 1.);
                flip!(580., "Уменьшить движение", reduced);
            }
            2 => {
                for (i, label) in
                    ["Общая громкость", "Кнопки", "Уведомления", "Соединение", "Ошибки"].iter().enumerate()
                {
                    let v = self.settings.volume[i];
                    self.settings.volume[i] = self.slider(ui, d, (x, 292. + 48. * i as f32, w), label, v, (0., 1.));
                }
                flip!(532., "Звук наведения", hover);
                flip!(580., "Отключить все звуки", mute);
            }
            4 => {
                self.login_settings(ui, d, v);
            }
            _ => {
                let chosen = self.pending_mode.map_or(v.mode, |p| p.0);
                for (i, (mode, label)) in [(Mode::Proxy, "Прокси"), (Mode::Tun, "TUN")].into_iter().enumerate() {
                    if self.button(
                        ui,
                        d,
                        ("mode", i),
                        d.rect(x + i as f32 * 253., 274., 241., 39.),
                        label,
                        mode == chosen,
                    ) {
                        self.select_mode(mode, v);
                    }
                }
                let desc = if chosen == Mode::Tun {
                    "Весь трафик через TUN. Смена режима переподключает VPN."
                } else {
                    "Прокси действует только для программ, которые используют системный прокси Windows."
                };
                d.wrap(x, 323., w, desc, 13.3, c.muted);
                if self.switch(ui, d, (x, 385., w), "Обход LAN", v.bypass_lan) != v.bypass_lan {
                    self.send(Action::SetLan(!v.bypass_lan));
                    if v.status.phase.is_active() {
                        self.notify("Переподключение с новыми правилами LAN", false);
                    }
                }
                d.wrap(x, 407., w, "Роутер, принтеры и общие папки доступны напрямую, без VPN", 13., c.muted);
                let on = v.status.protection.enabled();
                let known = v.status.protection != zzzvpn_core::ipc::Protection::Unknown;
                if known && !v.applying {
                    if self.switch(ui, d, (x, 469., w), "Блокировать сеть без VPN", on) != on {
                        if on {
                            self.send(Action::SetProtection(false));
                        } else {
                            self.open(Popup::Protection);
                        }
                    }
                } else {
                    d.label(x, 469., "Блокировать сеть без VPN", 16., c.muted, LC);
                }
                let state = if v.applying {
                    "Ожидание подтверждения Windows…"
                } else {
                    v.status.protection.label()
                };
                d.wrap(
                    x,
                    492.,
                    w,
                    if self.demo { format!("Демо · {state}") } else { state.to_string() },
                    14.,
                    if !known { c.warning } else { c.muted },
                );
                if !known && self.button(ui, d, "policy-help", d.rect(x, 519., 248., 32.), "Открыть диагностику", false)
                {
                    self.open(Popup::Diagnostics);
                }
                self.route_shortcut(ui, d, v, d.rect(x + 256., 512., 244., 35.));
                flip!(580., "Скрывать IP на главной", masked);
            }
        }
        let pose = self.body("preview", Kind::Sticker);
        let a = d.shift(pose.delta.x, pose.delta.y);
        let cx = 884.;
        let y = 373.;
        a.plate(a.rect(756., 256., 253., 292.), 24., c.plate, 6.);
        a.stripes(776., 277., 3, 11., if c.light { BLACK } else { YELLOW });
        a.label(822., 283., "Предпросмотр", 14., c.muted, LC);
        let t = self.hit(ui, &a, "preview-hit", a.rect(cx - 59., y - 59., 118., 118.), Kind::Power, "Проверить эффект");
        if t.clicked() {
            self.preview_age = 0.;
            self.audio.play(if self.tab == 2 { Cue::Online } else { Cue::Power });
        }
        let f = if self.settings.reduced { 0. } else { (1. - self.preview_age).max(0.) };
        let zoom = 55. * t.pose.scale() * self.settings.scale.min(1.09);
        let x = cx + t.pose.delta.x;
        let y = y + t.pose.delta.y;
        a.dot(x, y, zoom, c.bg);
        a.ring(x, y, zoom, 2.4, if self.tab == 1 && f > 0.3 { alpha(RED, self.settings.alarm) } else { c.green });
        for j in 0..3 {
            a.arc(x, y, zoom - 7., j as f32 * 2.094 + f * f * 4., 1.6, 2., alpha(c.text, 0.5 * self.settings.decor));
        }
        a.icon(
            if self.tab == 2 { Icon::Bars } else { Icon::Bolt },
            x,
            y,
            45. * t.pose.scale(),
            if c.light { BLACK } else { YELLOW },
            t.pose.angle + f * 0.15,
        );
        a.label(cx, 465., if self.tab == 2 { "Проверка звука" } else { "Нажмите на значок" }, 15., c.text, CC);
        if self.button(
            ui,
            &a,
            "preview-btn",
            a.rect(778., 492., 209., 36.),
            if self.demo { "Сценарии демо" } else { "Диагностика" },
            false,
        ) {
            self.open(if self.demo { Popup::Demo } else { Popup::Diagnostics });
        }
        if self.button(ui, d, "reset", d.rect(758., 576., 250., 42.), "Сбросить настройки", false) {
            self.open(Popup::Reset);
        }
    }
}
impl Window {
    pub fn dialog(&mut self, ui: &mut Ui, d: &Canvas, v: &View, popup: Popup, screen: Rect) {
        if popup == Popup::Device {
            self.device_dialog(ui, d, v, screen);
            return;
        }
        if popup == Popup::Routing {
            self.routing_dialog(ui, d, v, screen);
            return;
        }
        let alarm = popup == Popup::Fault;
        let progress = if self.settings.reduced { 1. } else { (self.pop_age * 4.4).min(1.) };
        let heat = if alarm && !self.settings.reduced {
            (1. - self.pop_age / 0.85).clamp(0., 1.) * self.settings.alarm
        } else {
            0.
        };
        let show_power = alarm && self.page == Page::Home;
        let cover =
            if show_power { Rect::from_min_max(pos2(screen.left(), d.xy(0., 336.).y), screen.max) } else { screen };
        d.fill(cover, 0., alpha(BLACK, (0.68 + 0.27 * heat) * progress));
        let p = self.body("popup", Kind::Dialog);
        let y = if self.settings.motion() { (progress * 4.8).cos() * (1. - progress).powi(2) * 98. } else { 0. };
        let mut a = d.shift(
            p.delta.x + heat * 8. * (self.pop_age * 43.).sin(),
            if show_power { p.delta.y.max(-4.) } else { p.delta.y - y },
        );
        if alarm {
            a.c = Palette::new(false);
        }
        let d = &a;
        let c = d.c;
        let (w, h, title) = match popup {
            Popup::Device | Popup::Routing => return,
            Popup::Protection => (632., 457., "Блокировка сети"),
            Popup::Details(_) => (590., 417., "Сведения о сервере"),
            Popup::Quick => (716., 543., "Выбор сервера"),
            Popup::Pick(crate::groups::Hop::Entry) => (716., 543., "1 · Выберите вход"),
            Popup::Pick(crate::groups::Hop::Exit) => (716., 543., "2 · Выберите выход"),
            Popup::Manage(_) => (628., 526., "Управление подпиской"),
            Popup::DeleteGroup(_) => (568., 285., "Удалить подписку?"),
            Popup::Fault => (695., if show_power { 343. } else { 372. }, "ОШИБКА ПОДКЛЮЧЕНИЯ"),
            Popup::Import => (592., if v.can_import { 512. } else { 423. }, "Добавить сервер"),
            Popup::Diagnostics => (680., 602., "Диагностика"),
            Popup::Demo => (590., 352., "Сценарии демо"),
            Popup::Delete(..) => (565., 265., "Удалить сервер?"),
            Popup::Reset => (528., 250., "Сбросить настройки?"),
        };
        let x = 560. - w / 2.;
        let y = if show_power { 340. } else { 350. - h / 2. };
        let r = d.rect(x, y, w, h);
        let left = x + 33.;
        let right = x + w - 33.;
        let row = y + h - 76.;
        let mut front = ui.new_child(UiBuilder::new().id_salt("modal").max_rect(screen));
        let ui = &mut front;
        d.plate(r, 28., if alarm { rgb(0x190f13) } else { c.plate }, 11.);
        if alarm {
            d.border(r, 28., 2., RED);
            d.stripes(left, y + 19., 31, 12., RED);
            d.icon(Icon::Warn, left + 17., y + 81., 35., RED, 0.);
            let mut effect = d.clone();
            effect.font = 1.;
            if heat > 0. {
                for (offset, ink) in [(-6., RED), (6., rgb(0x1bd8f6))] {
                    effect.title(left + 53. + offset * heat, y + 81., title, 31., alpha(ink, heat), LC);
                }
            }
            effect.title(left + 53., y + 81., title, 31., WHITE, LC);
        } else {
            d.stripes(left, y + 35., 3, 15., if c.light { BLACK } else { YELLOW });
            d.title(left + 50., y + 42., title, 23., c.text, LC);
        }
        let close = d.rect(right - 27., y + 22., 39., 39.);
        if self.icon_button(ui, d, "dialog-close", close, Icon::Close, "Закрыть") {
            self.dismiss();
            return;
        }
        if self.pop_age > 0.2
            && ui.input(|i| {
                i.pointer.primary_clicked()
                    && i.pointer.hover_pos().is_some_and(|p| p.y > screen.top() + 62. * d.k && !r.contains(p))
            })
        {
            self.dismiss();
            return;
        }
        match popup {
            Popup::Device | Popup::Routing => {}
            Popup::Quick | Popup::Pick(_) => self.servers(ui, d, v, true),
            Popup::Manage(id) => self.manage_group(ui, d, v, id),
            Popup::DeleteGroup(id) => {
                let group = v.groups.iter().find(|g| g.id == id);
                if let Some(g) = group {
                    self.marquee(ui, d, "delete-group", (left, y + 91., w - 65.), &g.name, 20., c.text, true, false);
                }
                d.wrap(
                    left,
                    y + 126.,
                    w - 66.,
                    "Будут удалены только эта подписка и её серверы. Связанный с ними маршрут остановится.",
                    15.,
                    c.muted,
                );
                if self.button(ui, d, "cancel-sub", d.rect(left, row, 175., 45.), "Отмена", false) {
                    self.dismiss();
                }
                if self.button(ui, d, "delete-sub", d.rect(right - 238., row, 238., 45.), "Удалить подписку", true)
                {
                    for r in v.rows.iter() {
                        if r.subscription == Some(id) {
                            self.settings.stars.remove(&r.id);
                        }
                    }
                    self.settings.collapsed.remove(&id);
                    self.send(Action::RemoveSubscription(id));
                    self.dismiss();
                }
            }
            Popup::Protection => {
                let mut area = d.clone();
                area.font = area.font.min(1.05);
                area.wrap(left,y+82.,w-66.,"Блокировка действует на весь компьютер, даже после выхода из ZZZvpn и перезагрузки. Без подтверждённого VPN у приложений не будет доступа к интернету и LAN.",17.,c.text);
                area.wrap(left,y+184.,w-66.,"Если соединение активно, оно будет установлено заново. Для отключения без интернета откройте PowerShell от имени администратора и выполните команду",15.,c.muted);
                area.fill(area.rect(left, y + 263., w - 66., 52.), 11., c.raised);
                area.label(
                    left + 12.,
                    y + 289.,
                    r#"& "$env:ProgramFiles\ZZZvpn\ZZZvpn Service.exe" recover-network"#,
                    14.,
                    c.text,
                    LC,
                );
                area.label(
                    left,
                    y + 340.,
                    if self.demo {
                        "ДЕМО · Windows и сеть не изменятся"
                    } else {
                        "Не включайте эту функцию через удалённый рабочий стол."
                    },
                    14.,
                    c.warning,
                    LC,
                );
                if self.button(ui, d, "cancel-lock", d.rect(left, row, 193., 44.), "Отмена", false) {
                    self.dismiss();
                }
                if self.button(
                    ui,
                    d,
                    "accept-lock",
                    d.rect(right - 268., row, 268., 44.),
                    if self.demo { "Проверить в демо" } else { "Включить блокировку" },
                    true,
                ) {
                    self.send(Action::SetProtection(true));
                    self.dismiss();
                }
            }
            Popup::Details(id) => {
                if let Some(server) = v.rows.iter().find(|r| r.id == id) {
                    let meta = server.details;
                    let mut area = d.clone();
                    area.font = area.font.min(1.06);
                    self.marquee(
                        ui,
                        &area,
                        "info-name",
                        (left, y + 94., w - 66.),
                        &server.name,
                        20.,
                        c.text,
                        true,
                        false,
                    );
                    let source = v.source(server);
                    let mut fields = vec![("Протокол", meta.protocol.to_string())];
                    if let Some(t) = meta.transport {
                        fields.push(("Транспорт", t.to_string()));
                    }
                    if let Some(protection) = meta.protection {
                        fields.push(("Защита", protection.to_string()));
                    }
                    if let Some(port) = meta.port {
                        fields.push(("Порт", port.to_string()));
                    }
                    fields.push(("Источник", source.to_string()));
                    if server.is_selected && v.status.phase == Phase::Connected {
                        if let Some(delay) = v.status.latency_ms {
                            fields.push((
                                if v.double { "Весь маршрут" } else { "Первый HTTP-запрос" },
                                format!("{delay} мс"),
                            ));
                        }
                        if let Some(exit) = &v.status.exit
                            && let Some(country) = zzzvpn_core::country::russian_name(&exit.country)
                        {
                            fields.push((if self.demo { "Выход в демо" } else { "Страна выхода" }, country.into()));
                        }
                    }
                    for (i, (key, val)) in fields.iter().enumerate() {
                        let yy = y + 139. + 27. * i as f32;
                        area.label(left, yy, key, 14.5, c.muted, LC);
                        if *key == "Источник" {
                            self.marquee(
                                ui,
                                &area,
                                "details-sub",
                                (left + 188., yy, w - 254.),
                                val,
                                14.,
                                c.text,
                                true,
                                false,
                            );
                        } else {
                            area.label(right, yy, val, 15., c.text, RC);
                        }
                    }
                    let role = self.details_role(v, server);
                    self.ping(ui, d, v, server, role, d.rect(left, row, 124., 42.));
                    let note = self
                        .checks
                        .at(v, server, role)
                        .map_or_else(|| crate::checks::context_label(v, role), |s| s.info().replace('\n', " · "));
                    self.marquee(
                        ui,
                        d,
                        "sample-info",
                        (left + 130., row + 21., 205.),
                        &note,
                        12.,
                        c.muted,
                        true,
                        false,
                    );
                } else {
                    d.label(left, y + 134., "Сервер удалён при обновлении подписки", 15., c.muted, LC);
                }
                if self.button(ui, d, "details-close", d.rect(right - 168., row, 168., 44.), "Готово", true) {
                    self.dismiss();
                }
            }
            Popup::Import => {
                d.wrap(
                    left,
                    y + 79.,
                    w - 69.,
                    "Вставьте сервер, HTTPS-подписку или профиль маршрутизации. Для нескольких серверов используйте отдельные строки.",
                    15.,
                    c.muted,
                );
                let field = d.rect(left, y + 145., w - 66., 81.);
                d.fill(field, 15., c.raised);
                let bounds = Rect::from_min_max(field.min + vec2(11., 8.) * d.k, field.max - vec2(56., 8.) * d.k);
                let mut area = ui.new_child(UiBuilder::new().id_salt("import-scroll").max_rect(bounds));
                area.set_clip_rect(bounds);
                let busy = self.pending_import.is_some();
                if busy {
                    area.disable();
                }
                let result = ScrollArea::vertical()
                    .max_height(bounds.height())
                    .auto_shrink(false)
                    .show(&mut area, |ui| crate::edit::link_field(ui, &mut self.input, self.show_link, d.k));
                let (res, shortcut) = result.inner;
                if self.focus_link && self.pop_age >= 0.105 && ui.is_enabled() {
                    res.request_focus();
                    self.focus_link = false;
                }
                crate::edit::feedback(&mut self.audio, &res);
                if res.changed() {
                    self.import_error = None;
                }
                let eye = self.hit(
                    ui,
                    d,
                    "link-eye",
                    d.rect(right - 49., y + 164., 41., 42.),
                    Kind::Toggle,
                    if self.show_link { "Скрыть ссылку" } else { "Показать ссылку" },
                );
                let color = if eye.over() { if c.light { BLACK } else { YELLOW } } else { c.text };
                let center = right - 28.;
                d.icon(Icon::Eye, center, y + 185., 22., color, 0.);
                if !self.show_link {
                    d.line((center - 9., y + 194.), (center + 9., y + 176.), 2., color);
                }
                self.tooltip(&eye, if self.show_link { "Скрыть ссылку" } else { "Показать ссылку" });
                if eye.clicked() && ui.input(|i| i.focused) {
                    self.show_link = !self.show_link;
                    res.request_focus();
                }
                if let Some(message) = &self.import_error {
                    d.label(left, y + 319., message, 12.5, c.warning, LC);
                } else if busy {
                    d.label(left, y + 319., "Загрузка и проверка подписки…", 13., c.muted, LC);
                }
                self.client_picker(ui, d, left, y + 240., w - 66.);
                let row = y + 344.;
                if v.can_import {
                    d.label(left, y + 417., "Старый профиль останется на месте.", 14., c.muted, LC);
                    if self.button(
                        ui,
                        d,
                        "legacy",
                        d.rect(left, y + 446., w - 66., 42.),
                        "Скопировать профиль ZoneVPN",
                        false,
                    ) {
                        self.send(Action::ImportPrevious);
                        self.dismiss();
                    }
                }
                let clipboard =
                    self.button(ui, d, "clipboard", d.rect(left, row, 220., 45.), "Из буфера обмена", false);
                let clicked = self.button(
                    ui,
                    d,
                    "submit",
                    d.rect(right - 209., row, 209., 45.),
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
                if !busy && (clipboard || clicked || shortcut) {
                    self.submit_import(clipboard);
                }
            }
            Popup::Reset => {
                d.wrap(
                    left,
                    y + 88.,
                    w - 66.,
                    "Вернуть исходное оформление, движение и звук? Серверы, избранное и режим соединения сохранятся.",
                    16.,
                    c.muted,
                );
                if self.button(ui, d, "cancel-reset", d.rect(left, row, 172., 43.), "Отмена", false) {
                    self.dismiss();
                }
                if self.button(ui, d, "reset-ok", d.rect(right - 187., row, 187., 43.), "Сбросить", true) {
                    self.reset_ui();
                }
            }
            Popup::Delete(id, _) => {
                if let Some(r) = v.rows.iter().find(|r| r.id == id) {
                    self.marquee(ui, d, "delete-name", (left, y + 83., w - 66.), &r.name, 16., c.text, true, false);
                }
                d.wrap(
                    left,
                    y + 109.,
                    w - 66.,
                    "Будет удалён только выбранный сервер. Если он участвует в соединении, маршрут остановится.",
                    15.,
                    c.muted,
                );
                if self.button(ui, d, "cancel-delete", d.rect(left, row, 172., 45.), "Отмена", false) {
                    self.dismiss();
                }
                if self.button(ui, d, "delete-ok", d.rect(right - 216., row, 216., 45.), "Удалить сервер", true)
                {
                    self.send(Action::RemoveServer(id));
                    self.settings.stars.remove(&id);
                    self.dismiss();
                }
            }
            Popup::Demo => {
                d.wrap(
                    left,
                    y + 83.,
                    w - 66.,
                    "Имитация без VPN. Выберите событие, чтобы проверить анимацию, звук и действия после ошибки.",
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
                    if self.button(
                        ui,
                        d,
                        ("fault", i),
                        d.rect(left, y + 156. + 54. * i as f32, w - 66., 43.),
                        label,
                        false,
                    ) {
                        self.navigate(Page::Home);
                        self.attempted = true;
                        if v.status.phase == Phase::Failed && v.status.message.as_deref() == Some(fault.text()) {
                            self.open(Popup::Fault);
                            self.audio.play(Cue::Error);
                        } else {
                            self.send(Action::Simulate(fault));
                        }
                    }
                }
            }
            Popup::Diagnostics => {
                let ready = self.audio.ready.load(std::sync::atomic::Ordering::Acquire);
                let service = if self.demo {
                    "Демо · сеть не меняется"
                } else if v.status.message.as_deref().is_some_and(|m| m.contains("Служба")) {
                    "Не отвечает"
                } else {
                    "Клиент Windows"
                };
                let home = v.status.clock.home.as_ref();
                let home_name = if self.demo {
                    "W. Europe Standard Time"
                } else {
                    home.map_or(v.status.timezone.name.as_str(), |h| h.key.as_str())
                };
                let exit_name = v.status.exit.as_ref().map_or("", |x| x.timezone.as_str());
                let system_name = if self.demo {
                    if exit_name.is_empty() { home_name } else { exit_name }
                } else {
                    &v.status.timezone.name
                };
                let demo_time = self.demo.then_some(v.status.traffic.map_or(0, |t| t.sample_ms));
                let system_name = if v.status.clock.zone == zzzvpn_core::ipc::ZoneResult::Unverified {
                    v.status.clock.interactive.as_ref().map_or(system_name, |a| a.name.as_str())
                } else {
                    system_name
                };
                let local = crate::clock::diagnostic_time(home_name, home, demo_time);
                let out = crate::clock::diagnostic_time(exit_name, None, demo_time);
                let system = crate::clock::diagnostic_time(
                    system_name,
                    if home_name == system_name { home } else { None },
                    demo_time,
                );
                let latency = v.status.latency_ms.map_or("—".to_string(), |n| format!("{n} мс"));
                for (i, (key, value)) in [
                    ("Служба", service),
                    ("Защита", v.status.protection.label()),
                    (
                        "Активный режим",
                        match v.status.active_mode {
                            Some(Mode::Tun) => "TUN",
                            Some(Mode::Proxy) => "Прокси",
                            None => "—",
                        },
                    ),
                    (if v.double { "Весь маршрут" } else { "Первый запрос" }, latency.as_str()),
                    ("Домашний пояс", &local),
                    ("Пояс выхода", &out),
                    ("Пояс Windows", &system),
                    ("Звук", if ready { "XAudio2" } else { "Нет устройства" }),
                ]
                .into_iter()
                .enumerate()
                {
                    let yy = y + 81. + i as f32 * 24.;
                    d.label(left, yy, key, 14., c.muted, LC);
                    d.label(right, yy, value, 14. / d.font.max(1.), c.text, RC);
                }
                self.route_shortcut(ui, d, v, d.rect(left, y + 265., w - 66., 30.));
                let mut row_y = y + 317.;
                for r in [v.entry_row().filter(|_| v.double), v.selected()].into_iter().flatten() {
                    let role = crate::checks::home_role(v, r);
                    self.marquee(ui, d, ("diagnostic", r.id), (left, row_y, 256.), &r.name, 13.4, c.text, true, false);
                    self.ping(ui, d, v, r, role, d.rect(left + 268., row_y - 16., 121., 32.));
                    let value = self
                        .checks
                        .at(v, r, role)
                        .map_or_else(|| "Нет замера".to_owned(), |s| crate::groups::local(s.time, true));
                    d.label(right, row_y, value, 12. / d.font, c.muted, RC);
                    row_y += 34.;
                }
                let note = if self.demo {
                    "Демо · оба времени рассчитаны по тестовой дате."
                } else {
                    if let Some(reason) = v.status.clock.zone.reason() {
                        reason
                    } else {
                        match v.status.clock.state {
                            zzzvpn_core::ipc::ClockState::Covered => "На панели задач сохранено домашнее время.",
                            zzzvpn_core::ipc::ClockState::AlreadyHidden => "Часы панели скрыты настройками Windows.",
                            zzzvpn_core::ipc::ClockState::InApp => {
                                "Пояс выхода применён. Домашнее время доступно в клиенте и трее."
                            }
                            zzzvpn_core::ipc::ClockState::Same => "Пояс выхода совпадает с домашним.",
                            _ => v.status.message.as_deref().unwrap_or(if self.last_error.is_empty() {
                                "Сообщений об ошибках нет."
                            } else {
                                &self.last_error
                            }),
                        }
                    }
                };
                let mut copy = d.clone();
                copy.font = copy.font.min(1.05);
                copy.wrap(
                    left,
                    y + 375.,
                    w - 66.,
                    note,
                    14.,
                    if v.status.phase == Phase::Failed { c.warning } else { c.text },
                );
                copy.wrap(
                    left,
                    y + 414.,
                    w - 66.,
                    "Некоторые программы сохраняют собственный пояс до перезапуска.",
                    13.5,
                    c.muted,
                );
                copy.label(left, y + 455., "Восстановление сети · PowerShell администратора", 13., c.muted, LC);
                copy.label(
                    left,
                    y + 481.,
                    r#"& "$env:ProgramFiles\ZZZvpn\ZZZvpn Service.exe" recover-network"#,
                    13.,
                    c.text,
                    LC,
                );
                if self.button(ui, d, "diag-close", d.rect(right - 158., row, 158., 43.), "Готово", true) {
                    self.dismiss();
                }
            }
            Popup::Fault => {
                let code = if self.last_error.contains("интернету") {
                    "NET  /  02"
                } else if self.lost {
                    "LINK  /  03"
                } else if self.last_error.contains("Служба") {
                    "SERVICE  /  04"
                } else {
                    "VPN  /  01"
                };
                d.title(right - 51., y + 26., code, 13., RED, RC);
                d.wrap(left, y + 122., w - 66., &self.last_error, 17., WHITE);
                d.line((left, y + 200.), (right, y + 200.), 1., alpha(RED, 0.42));
                if self.button(ui, d, "again", d.rect(left, y + 210., w - 66., 45.), "Повторить подключение", true)
                {
                    self.toggle(v);
                }
                for (i, label) in ["Выбрать другой сервер", "Открыть диагностику"].iter().enumerate()
                {
                    if self.button(ui, d, ("help", i), d.rect(left + i as f32 * 323., row, 306., 45.), label, false) {
                        if i == 0 {
                            self.navigate(Page::Servers);
                        } else {
                            self.open(Popup::Diagnostics);
                        }
                    }
                }
                if heat > 0. {
                    let shade = d.clip(cover);
                    let d = &shade;
                    for i in 0..68 {
                        let h = i as f32 * 10. + (self.pop_age * 27.) % 10.;
                        d.line((0., h), (1120., h), 1.2, alpha(RED, heat * 0.19));
                    }
                    for i in 0..8 {
                        let a = i as f32 * 3.71 + self.pop_age * 9.;
                        d.fill(
                            d.rect(190. + 203. * a.cos(), 315. + 310. * a.sin(), 254. + a.sin() * 140., 2. + i as f32),
                            0.,
                            alpha(if i % 2 == 0 { RED } else { WHITE }, 0.22 * heat),
                        );
                    }
                    d.p.image(
                        self.assets.grain.id(),
                        screen,
                        Rect::from_min_max(pos2(0., self.pop_age), pos2(5., 4. + self.pop_age)),
                        alpha(WHITE, 0.16 * heat),
                    );
                }
            }
        }
    }
}

impl Window {
    pub(crate) fn reset_ui(&mut self) {
        let stars = std::mem::take(&mut self.settings.stars);
        self.settings = crate::settings::Settings {
            stars,
            vertical: self.settings.vertical,
            bounds: self.settings.bounds,
            order: std::mem::take(&mut self.settings.order),
            demo_mode: self.settings.demo_mode,
            demo_server: self.settings.demo_server,
            demo_lan: self.settings.demo_lan,
            demo_double: self.settings.demo_double,
            demo_protection: self.settings.demo_protection,
            demo_entry: self.settings.demo_entry,
            launch_at_login: self.settings.launch_at_login,
            connect_at_login: self.settings.connect_at_login,
            collapsed: std::mem::take(&mut self.settings.collapsed),
            compact_collapsed: std::mem::take(&mut self.settings.compact_collapsed),
            demo_order: std::mem::take(&mut self.settings.demo_order),
            ..Default::default()
        };
        self.dismiss();
        self.notify("Настройки восстановлены", false);
    }
}
