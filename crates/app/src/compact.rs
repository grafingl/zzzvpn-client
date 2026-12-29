//! Dialog content shares the same reserved viewport as every page.
use crate::{
    art::{Canvas, Icon, LC, RC},
    audio::Cue,
    checks::{self, home_role},
    controller::{Action, Reveal, View},
    directory::Command,
    groups::{deadline, quota},
    home::place,
    theme::*,
    window::{Page, Popup, Window},
};
use eframe::egui::*;
use zzzvpn_core::{config::Mode, ipc::Phase};

pub(crate) const RECOVERY: &str = r#"& "$env:ProgramFiles\ZZZvpn\ZZZvpn Service.exe" recover-network"#;

pub(crate) fn wrap(d: &Canvas, y: &mut f32, w: f32, text: impl Into<String>, size: f32, ink: Ink) {
    let g = d.p.layout(text.into(), FontId::proportional(size * d.k * d.font), ink, w * d.k);
    let offset = g.size().y / d.k;
    d.p.galley(d.xy(0., *y), g, ink);
    *y += offset + 12.;
}

impl Window {
    pub fn dialog(&mut self, ui: &mut Ui, d: &Canvas, v: &View, popup: Popup, screen: Rect) {
        let title = match popup {
            Popup::Details(_) => "Сведения о сервере",
            Popup::RenameManual(Some(_)) => "Название сервера",
            Popup::RenameManual(None) => "Название группы",
            Popup::Manage(_) => "Управление подпиской",
            Popup::Import => "Добавить",
            #[cfg(feature = "demo-only")]
            Popup::Demo => "Сценарии проверки",
            Popup::Fault => "Ошибка подключения",
            Popup::Delete(..) => "Удалить сервер?",
            Popup::DeleteGroup(_) => "Удалить подписку?",
            _ => return,
        };
        let hit = self.icon_button(ui, d, "dialog-back", d.rect(14., 9., 40., 40.), Icon::Back, "Назад");
        if hit {
            self.dismiss();
            return;
        }
        let color = if popup == Popup::Fault { d.c.warning } else { d.c.text };
        d.word(64., 29., title, 21. * d.font, 350., color, LC, crate::visual::Face::Status);
        let bounds = d.rect(27., 64., 402., (screen.height() / d.k - 69.).max(40.));
        let mut inner = ui.new_child(UiBuilder::new().id_salt(("dialog", popup)).max_rect(bounds));
        inner.set_clip_rect(bounds.expand2(vec2(12. * d.k, 0.)).intersect(ui.clip_rect()));
        ScrollArea::vertical().id_salt(("dialog-scroll", popup)).auto_shrink(false).show(&mut inner, |ui| {
            let p = Canvas { o: ui.max_rect().min, p: d.p.with_clip_rect(ui.clip_rect()), ..d.clone() };
            let base = p.p.add(Shape::Noop);
            let extent = self.contents(ui, &p, v, popup, 391.);
            let rect = p.rect(-11., 1., 413., extent + 10.);
            let rect = rect.translate(self.world.recoil(rect) * p.k);
            p.p.set(
                base,
                Shape::Vec(vec![
                    Shape::rect_filled(rect, 19. * p.k, p.c.plate),
                    Shape::rect_stroke(rect, 19. * p.k, Stroke::new(2. * p.k, BLACK), StrokeKind::Inside),
                ]),
            );
            ui.set_height((extent + 15.) * p.k);
        });
    }

    pub(crate) fn clock_rows(&mut self, ui: &Ui, d: &Canvas, v: &View, y: &mut f32, w: f32) {
        let home = v.status.clock.home.as_ref();
        let home_name = if crate::OFFLINE {
            "W. Europe Standard Time"
        } else {
            home.map_or(v.status.timezone.name.as_str(), |h| &h.key)
        };
        let exit = v.status.exit.as_ref().map_or("", |x| x.timezone.as_str());
        let system = if crate::OFFLINE {
            if exit.is_empty() || !v.auto_zone { home_name } else { exit }
        } else if v.status.clock.zone == zzzvpn_core::ipc::ZoneResult::Unverified {
            v.status.clock.interactive.as_ref().map_or(v.status.timezone.name.as_str(), |a| &a.name)
        } else {
            v.status.timezone.name.as_str()
        };
        let tick = crate::clock::sample_time(crate::OFFLINE);
        for (label, name, saved) in [
            ("Домашнее время", home_name, home),
            ("Выход VPN", exit, None),
            ("Сейчас в Windows", system, home.filter(|h| h.key == system)),
        ] {
            let time = crate::clock::diagnostic_time(name, saved, tick);
            d.label(0., *y + 12., label, 13.7, d.c.muted, LC);
            self.marquee(ui, d, ("clock", label), (0., *y + 36., w), &time, 14., d.c.text, false, false);
            *y += 61.;
        }
    }

    pub(crate) fn diagnostics(&mut self, ui: &Ui, d: &Canvas, v: &View, w: f32) -> f32 {
        let mut y = 5.;
        let c = d.c;

        let service = if crate::OFFLINE {
            "Автономная проверка · сеть не меняется"
        } else if v.status.message.as_deref().is_some_and(|s| s.contains("Служба")) {
            "Служба Windows не отвечает"
        } else if v.status.protection == zzzvpn_core::ipc::Protection::Unknown {
            "Ожидаем ответ службы Windows"
        } else {
            "Служба Windows отвечает"
        };
        wrap(d, &mut y, w, service, 15., c.text);
        let active = match v.status.active_mode {
            Some(Mode::Tun) => "TUN",
            Some(Mode::Proxy) => "Прокси",
            None => "Нет подключения",
        };
        wrap(d, &mut y, w, format!("{active} · {}", v.status.protection.label()), 14., c.muted);
        if v.staging {
            wrap(d, &mut y, w, "До выбора входа действует предыдущее подключение.", 14., c.muted);
        }
        self.ip_details(ui, d, v, &mut y, w);
        self.clock_rows(ui, d, v, &mut y, w);
        let info = v.status.clock.zone.reason().or(v.status.message.as_deref()).unwrap_or(if crate::OFFLINE {
            "Тестовая дата, системный пояс не меняется."
        } else {
            "В отдельных приложениях пояс может обновиться после перезапуска."
        });
        wrap(d, &mut y, w, info, 14., c.muted);
        if let Some(ms) = v.status.latency_ms {
            wrap(d, &mut y, w, format!("Действующий маршрут  /  {ms} мс"), 14., c.text);
        }
        if v.status.phase == Phase::Connected && (v.status.active_routing.is_some() || v.split()) {
            wrap(d, &mut y, w, crate::routing_ui::route_label(v), 14., c.muted);
        }
        for r in [v.entry_row().filter(|_| v.double), v.selected()].into_iter().flatten() {
            self.marquee(ui, d, ("diag-server", r.id), (0., y + 16., w - 142.), &r.name, 14., c.text, true, false);
            self.ping(ui, d, v, r, home_role(v, r), d.rect(w - 133., y - 3., 133., 40.));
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
        if self.action_button(ui, d, "copy-recovery", d.rect(0., y, w, 41.), Icon::Copy, "Скопировать команду", false)
        {
            ui.ctx().copy_text(RECOVERY.to_owned());
            self.notify("Команда скопирована", false);
        }
        y += 52.;
        y
    }

    pub fn manage(&mut self, g: &crate::controller::Group) {
        self.directory.client = g.client;
        self.directory.alias = g.alias.clone().unwrap_or_default();
        self.open(Popup::Manage(g.id));
    }
    pub(crate) fn rename_manual(&mut self, id: Option<u64>, current: &str) {
        self.open(Popup::RenameManual(id));
        self.directory.alias = current.to_owned();
    }

    fn reveal_control(&mut self, ui: &Ui, d: &Canvas, what: Reveal, y: &mut f32, w: f32) {
        let shown = self.directory.revealed.is_some() || self.directory.pending_reveal.is_some();
        let label = match (what, shown) {
            (Reveal::Server(_), true) => "Скрыть адрес",
            (Reveal::Server(_), false) => "Показать адрес",
            (Reveal::Subscription(_), true) => "Скрыть ссылку",
            (Reveal::Subscription(_), false) => "Показать ссылку",
        };
        let toggle = self.action_button(ui, d, "reveal-address", d.rect(0., *y, w, 41.), Icon::Eye, label, false);
        if toggle {
            if shown {
                self.directory.hide_sensitive();
            } else {
                let (tx, rx) = std::sync::mpsc::channel();
                self.directory.pending_reveal = Some(rx);
                self.send(Action::Reveal(what, tx));
            }
        }
        *y += 51.;
        if let Some(rx) = &self.directory.pending_reveal {
            match rx.try_recv() {
                Ok(url) => {
                    self.directory.revealed = Some(url);
                    self.directory.pending_reveal = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.directory.hide_sensitive(),
                Err(_) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(75)),
            }
        }
        if let Some(value) = &self.directory.revealed {
            if matches!(what, Reveal::Server(_)) {
                let kind = if value.parse::<std::net::IpAddr>().is_ok() {
                    "IP сервера"
                } else {
                    "Домен сервера"
                };
                d.label(0., *y + 10., kind, 13.5, d.c.muted, LC);
                *y += 26.;
                wrap(d, y, w, value.as_str(), 16., d.c.text);
            } else {
                wrap(d, y, w, value.as_str(), 13., d.c.text);
            }
        }
    }

    fn ip_details(&mut self, ui: &Ui, d: &Canvas, v: &View, y: &mut f32, w: f32) {
        let Some(exit) = v.status.exit.as_ref().filter(|_| v.status.phase == Phase::Connected) else {
            return;
        };
        let verified = zzzvpn_core::country::russian_name(&exit.country).unwrap_or("Не определена");
        let country = if crate::OFFLINE { "Выход в тесте" } else { "Выход по IP" };
        d.label(0., *y + 13., country, 14., d.c.muted, LC);
        self.marquee(ui, d, "confirmed-country", (153., *y + 13., w - 153.), verified, 14.4, d.c.text, false, false);
        *y += 38.;
        d.label(0., *y + 20., "Внешний IP", 14., d.c.muted, LC);
        let eye = self.icon_button(
            ui,
            d,
            "mask-ip",
            d.rect(w - 42., *y, 40., 40.),
            Icon::Eye,
            if self.settings.masked { "Показать IP" } else { "Скрыть IP" },
        );
        if eye {
            self.settings.masked = !self.settings.masked;
            self.audio.play(Cue::Switch(self.settings.masked));
        }
        let layer = d.shift(153. - 875., *y + 20. - 617.);
        let pointer = if ui.is_enabled() && !self.wave.active() {
            ui.input(|i| if i.focused { i.pointer.hover_pos() } else { None })
        } else {
            None
        };
        self.mask.paint(&layer, (v.route_epoch, exit.ip), pointer, self.settings.masked, self.world.dt);
        *y += 60.;
    }

    fn contents(&mut self, ui: &mut Ui, d: &Canvas, v: &View, popup: Popup, w: f32) -> f32 {
        let c = d.c;
        let mut y = 13.;
        match popup {
            Popup::Import => {
                wrap(
                    d,
                    &mut y,
                    w,
                    "Вставьте ссылку или профиль Happ / INCY. Для WireGuard и AmneziaWG вставьте текст или перетащите файл .conf.",
                    14.,
                    c.muted,
                );
                let compact = ui.clip_rect().height() / d.k < 420.;
                let field_height = if compact { 67. } else { 99. };
                let eye_y = y + field_height * 0.5;
                let r = d.rect(0., y, w, field_height);
                d.inset(r, self.focus_link);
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
                    self.file_import = false;
                }
                let local = zzzvpn_core::wireguard::looks_like(&self.input);
                if self.icon_button(
                    ui,
                    d,
                    "link-eye",
                    d.rect(w - 46., eye_y - 20., 39., 40.),
                    Icon::Eye,
                    match (local, self.show_link) {
                        (true, true) => "Скрыть конфигурацию",
                        (true, false) => "Показать конфигурацию",
                        (false, true) => "Скрыть ссылку",
                        (false, false) => "Показать ссылку",
                    },
                ) {
                    self.show_link = !self.show_link;
                    edit.request_focus();
                }
                if !self.show_link {
                    d.line((w - 35., eye_y + 9.), (w - 18., eye_y - 9.), 1.8, c.text);
                }
                y += field_height + if compact { 17. } else { 23. };
                let retry_file = self.file_import && self.import_error.is_some() && self.input.trim().is_empty();
                if local {
                    d.icon(Icon::Shield, 10., y, 18., if c.light { BLACK } else { YELLOW }, 0.);
                    d.label(28., y, "Локальная конфигурация", 15., c.text, LC);
                    y += 17.;
                    wrap(d, &mut y, w, format!("Сохраним в группе «{}».", v.manual_title()), 13.9, c.muted);
                    y += 6.;
                } else if !retry_file {
                    self.client_picker(ui, d, 0., y, w);
                    y += if compact { 72. } else { 79. };
                }
                if let Some(message) = &self.import_error {
                    wrap(d, &mut y, w, message.clone(), 13.7, c.warning);
                    if message == crate::controller::HAPP_UNSUPPORTED
                        && self.directory.client == zzzvpn_core::subscription::Client::Happ
                        && self.input.trim().lines().count() == 1
                    {
                        let retry = self.button(
                            ui,
                            d,
                            "standard-retry",
                            d.rect(0., y, w, 41.),
                            "Попробовать стандартный профиль",
                            false,
                        );
                        y += 53.;
                        if retry && !busy {
                            self.directory.client = zzzvpn_core::subscription::Client::Standard;
                            self.submit_import(false);
                            return y;
                        }
                    }
                }
                let half = (w - 12.) * 0.5;
                let paste = self.action_button(
                    ui,
                    d,
                    "clipboard",
                    d.rect(0., y, half, 40.),
                    Icon::Clipboard,
                    "Из буфера",
                    false,
                );
                let browse = self.action_button(
                    ui,
                    d,
                    "config-file",
                    d.rect(half + 12., y, half, 40.),
                    Icon::Import,
                    "Из файла",
                    false,
                );
                y += 52.;
                let submit = self.action_button(
                    ui,
                    d,
                    "submit",
                    d.rect(0., y, w, 44.),
                    Icon::Import,
                    if busy {
                        "Проверка…"
                    } else if retry_file {
                        "Выбрать другой файл"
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
                if !busy && (browse || retry_file && (submit || shortcut)) {
                    self.browse_configs = true;
                } else if !busy && (paste || submit || shortcut) {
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

                y += 41.;
                self.reveal_control(ui, d, Reveal::Subscription(id), &mut y, w);
                d.icon(Icon::Rename, 10., y + 11., 16., c.muted, 0.);
                d.label(27., y + 11., "Название подписки", 14., c.muted, LC);
                y += 31.;
                let r = d.rect(0., y, w, 46.);
                d.inset(r, false);
                let edit = crate::marquee::edit(
                    ui,
                    d,
                    &mut self.directory.alias,
                    d.rect(11., y + 6., w - 22., 34.),
                    ("rename", id),
                    "Новое название",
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
                    let icon = if i == 0 { Icon::Save } else { Icon::Refresh };
                    if self.action_button(ui, d, ("confirm-group", i), d.rect(0., y, w, 40.), icon, text, i == 0) {
                        self.apply_group(g, i == 1);
                    }
                    y += 51.;
                }
                let index = v.groups.iter().position(|g| g.id == id).unwrap_or(0);
                for (i, text) in ["Выше", "Ниже"].iter().enumerate() {
                    let icon = if i == 0 { Icon::Up } else { Icon::Down };
                    if self.action_button(
                        ui,
                        d,
                        ("move", i),
                        d.rect(i as f32 * (w * 0.5 + 5.), y, w * 0.5 - 5., 39.),
                        icon,
                        text,
                        false,
                    ) && (if i == 0 { index > 0 } else { index + 1 < v.groups.len() })
                    {
                        let before =
                            if i == 0 { Some(v.groups[index - 1].id) } else { v.groups.get(index + 2).map(|g| g.id) };
                        self.send(Action::MoveGroup(id, before));
                    }
                }
                y += 54.;
                if self.danger_button(ui, d, "remove-feed", d.rect(0., y, w, 42.), "Удалить подписку…", false)
                {
                    self.open(Popup::DeleteGroup(id));
                }
                y += 55.;
            }
            Popup::RenameManual(id) => {
                let title = match id {
                    None => v.manual_title(),
                    Some(key) => {
                        let Some(row) = v.rows.iter().find(|r| r.id == key && r.subscription.is_none()) else {
                            self.dismiss();
                            return y;
                        };
                        &row.name
                    }
                };
                self.marquee(ui, d, "current-name", (0., y + 14., w), title, 16., c.text, true, false);
                y += 46.;
                d.icon(Icon::Rename, 10., y + 11., 16., c.muted, 0.);
                d.label(28., y + 11., "Новое название", 14., c.muted, LC);
                y += 31.;
                let field = Id::unique("manual-title");
                if ui.ctx().read_response(field).is_none() {
                    let mut state = text_edit::TextEditState::default();
                    state.cursor.set_char_range(Some(text::CCursorRange::select_all_str(&self.directory.alias)));
                    TextEdit::store_state(ui.ctx(), field, state);
                    ui.memory_mut(|m| m.request_focus(field));
                }
                d.inset(d.rect(0., y, w, 46.), false);
                let edit = crate::marquee::edit_with_id(
                    ui,
                    d,
                    &mut self.directory.alias,
                    d.rect(11., y + 6., w - 22., 34.),
                    field,
                    "Введите название",
                );
                crate::edit::feedback(&mut self.audio, &edit);
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                y += 62.;
                let save = self.button(ui, d, "save-title", d.rect(0., y, w, 44.), "Сохранить", true);
                y += 54.;
                let reset = self.button(ui, d, "reset-title", d.rect(0., y, w, 41.), "Вернуть исходное имя", false);
                y += 51.;
                let cancel = self.button(ui, d, "cancel-title", d.rect(0., y, w, 41.), "Отмена", false);
                y += 55.;
                if cancel {
                    self.dismiss();
                } else if reset {
                    self.send(Action::RenameManual(id, None));
                    self.dismiss();
                } else if save || enter {
                    if self.directory.alias.trim() == title {
                        self.dismiss();
                    } else if let Some(name) = zzzvpn_core::subscription::safe_title(&self.directory.alias) {
                        self.send(Action::RenameManual(id, Some(name)));
                        self.dismiss();
                    } else {
                        self.notify("Введите название без адресов, ссылок и ключей.", true);
                        edit.request_focus();
                    }
                }
            }
            Popup::Details(id) => {
                if let Some(row) = v.rows.iter().find(|r| r.id == id) {
                    let personal = row.subscription.is_none();
                    let width = if personal { w - 50. } else { w };
                    self.marquee(ui, d, "details-title", (0., y + 14., width), &row.name, 18., c.text, true, false);
                    if personal
                        && self.icon_button(
                            ui,
                            d,
                            "edit-manual",
                            d.rect(w - 42., y - 4., 42., 40.),
                            Icon::Rename,
                            "Переименовать сервер",
                        )
                    {
                        self.rename_manual(Some(id), &row.name);
                    }
                    y += 37.;
                    self.marquee(ui, d, "details-group", (0., y + 12., w), v.source(row), 14., c.muted, true, false);
                    y += 41.;
                    let x = row.details;

                    let (_, name, _) = place(row, v);
                    d.label(0., y, "В названии", 14., c.muted, LC);
                    self.marquee(ui, d, "label-country", (149., y, w - 149.), name, 14.5, c.text, true, false);
                    y += 33.;
                    let role = if v.double && v.entry == Some(id) {
                        "Вход"
                    } else if row.is_selected {
                        if v.double { "Выход" } else { "Выбран" }
                    } else {
                        "Не выбран"
                    };
                    d.label(0., y, "Роль", 14., c.muted, LC);
                    d.label(w, y, role, 14., c.text, RC);
                    y += 34.;
                    if personal {
                        self.reveal_control(ui, d, Reveal::Server(id), &mut y, w);
                        y += 14.;
                    }
                    for (label, val) in [
                        ("Протокол", x.protocol),
                        ("Транспорт", x.transport.unwrap_or("—")),
                        ("Защита", x.protection.unwrap_or("—")),
                    ] {
                        d.label(0., y, label, 15., c.muted, LC);
                        d.label(w, y, val, 15., c.text, RC);
                        y += 35.;
                    }
                    if let Some(port) = x.port {
                        d.label(0., y, "Порт", 15., c.muted, LC);
                        d.label(w, y, port, 15., c.text, RC);
                        y += 35.;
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
                    y += 46.;
                    if let Some(s) = self.checks.at(v, row, role) {
                        wrap(d, &mut y, w, s.info(), 14., c.muted);
                    }

                    if row.is_selected && !v.staging {
                        self.ip_details(ui, d, v, &mut y, w);
                    }
                    if !v.staging
                        && (row.is_selected || v.entry == Some(id))
                        && let Some(delay) = v.status.latency_ms
                    {
                        wrap(d, &mut y, w, format!("Действующий маршрут · {delay} мс"), 15., c.text);
                    }
                    let starred = self.settings.stars.contains(&id);
                    let (icon, title) = Command::Star(starred).presentation();
                    if self.action_button(ui, d, "detail-favorite", d.rect(0., y, w, 42.), icon, title, false) {
                        self.star(id);
                    }
                    y += 50.;
                    if let Some(g) = v.groups.iter().find(|g| Some(g.id) == row.subscription) {
                        let (icon, title) = Command::Manage.presentation();
                        if self.action_button(ui, d, "node-provider", d.rect(0., y, w, 42.), icon, title, false) {
                            self.manage(g);
                        }
                        y += 50.;
                    }
                    if self.danger_button(ui, d, "remove-node", d.rect(0., y, w, 42.), "Удалить сервер…", false)
                    {
                        self.open(Popup::Delete(id, row.subscription));
                    }
                    y += 50.;
                } else {
                    wrap(d, &mut y, w, "Сервер удалён при обновлении подписки.", 15., c.warning);
                }
            }
            #[cfg(feature = "demo-only")]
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
                wrap(d, &mut y, w, self.last_error.clone(), 16., c.text);
                for (i, text) in
                    ["Повторить подключение", "Выбрать другой сервер", "Открыть диагностику"].iter().enumerate()
                {
                    if self.button(ui, d, ("fault-help", i), d.rect(0., y, w, 46.), text, i == 0) {
                        match i {
                            0 => self.toggle(v),
                            1 => self.navigate(Page::Servers),
                            _ => self.show_section(crate::pages::Section::Diagnostics),
                        }
                    }
                    y += 58.;
                }
            }
            Popup::Delete(_, _) | Popup::DeleteGroup(_) => {
                let (desc, ok) = match popup {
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
                        Popup::Delete(id, _) => {
                            self.send(Action::RemoveServer(id));
                            self.settings.stars.remove(&id);
                            self.parents.retain(|p| *p != Popup::Details(id));
                        }
                        Popup::DeleteGroup(id) => {
                            for row in v.rows.iter().filter(|r| r.subscription == Some(id)) {
                                self.settings.stars.remove(&row.id);
                            }
                            self.settings.collapsed.remove(&id);
                            self.parents.retain(|p| *p != Popup::Manage(id) && !matches!(p, Popup::Details(_)));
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
        if !matches!(popup, Popup::Import | Popup::Manage(_) | Popup::RenameManual(_) | Popup::Fault) {
            if self.button(ui, d, "close-small", d.rect(0., y + 4., w, 42.), "Готово", true) {
                self.dismiss();
            }
            y += 55.;
        }
        y
    }
}
