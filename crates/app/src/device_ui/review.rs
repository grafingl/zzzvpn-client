use super::editor::exceeds;
use super::*;

fn limited(p: &DeviceProfile, f: Field) -> bool {
    let rule = p.rule(f);
    let joint = |a, b, m| [a, b].iter().all(|&k| p.rule(k).mode == m);
    if rule.mode == Mode::Keep {
        return false;
    }
    match f {
        Field::Location | Field::Rects | Field::Voices | Field::Output => true,
        Field::WebGl | Field::WebGl2 => !joint(Field::WebGl, Field::WebGl2, Mode::Block),
        Field::WebGpu => rule.mode != Mode::Block,
        Field::Microphone | Field::Camera => !joint(Field::Microphone, Field::Camera, Mode::Limit),
        Field::Client => rule.mode == Mode::Exit || !matches!(rule.value.as_str(), "ru" | "ru-RU"),
        _ => f.read_only(),
    }
}
fn fallback(p: &DeviceProfile, adapter: Option<&Adapter>, net: Network) -> Option<DeviceProfile> {
    let mut next = p.clone();
    if exceeds(p, adapter) {
        next.requirements.texture_2d = 0;
    }
    for field in Field::all() {
        if p.rule(field).pinned {
            continue;
        }
        if limited(p, field) || field == Field::Rtc && !net.strict() && p.rule(field).mode == Mode::Tunnel {
            next.rules.remove(&field);
        }
    }
    (next != *p).then_some(next)
}

fn describe(b: &mut Body<'_>, p: &DeviceProfile) {
    let requested = Field::all().filter(|&f| p.rule(f).mode != Mode::Keep).collect::<Vec<_>>();
    if requested.is_empty() {
        b.note("Оставить исходные настройки Windows. Сетевой режим задаётся в VPN.");
    }
    for (mode, title) in [(Mode::Exit, "По IP выхода"), (Mode::Manual, "Вручную")] {
        let text = requested
            .iter()
            .filter(|&&f| p.rule(f).mode == mode)
            .map(|&f| {
                if mode == Mode::Manual {
                    format!("{} · {}", f.label(), p.rule(f).describe(f))
                } else {
                    f.label().to_owned()
                }
            })
            .collect::<Vec<_>>();
        if !text.is_empty() {
            b.text(format!("{}    /    {}", title, text.join(", ")), 13.6, b.d.c.text);
        }
    }
    let browser = requested
        .iter()
        .filter(|&&f| !Field::REGIONAL.contains(&f))
        .map(|&f| format!("{} · {}", f.label(), p.rule(f).describe(f)))
        .collect::<Vec<_>>();
    if !browser.is_empty() {
        b.note(browser.join("   /   "));
    }
    let unavailable = requested.iter().filter(|&&f| limited(p, f)).map(|&f| f.label()).collect::<Vec<_>>();
    if !unavailable.is_empty() {
        b.text(format!("Только сохранить, без активации   /   {}", unavailable.join(", ")), 13.5, b.d.c.warning);
    }
    if requested.contains(&Field::Display) {
        b.note("Язык интерфейса требует установленного пакета и повторного входа. Программа не завершает сеанс.");
    }
    if p.rule(Field::Rtc).mode == Mode::Tunnel && !network(b.v).strict() {
        b.text("Звонки не защищены от прямого маршрута. Для строгого режима выберите TUN, включите Kill Switch, выключите обход LAN и проверьте прямые правила.",14.,b.d.c.warning);
    } else if requested.contains(&Field::Rtc) {
        b.text(
            "Охват WebRTC частичный. До проверки в приложении не полагайтесь на защиту звонка и скрытие адресов.",
            13.5,
            b.d.c.warning,
        );
    }
    if requested.contains(&Field::Location) {
        b.note("Системная геолокация Windows не изменяется. Ручные координаты скрыты.");
    }
    if p.requirements != Default::default() {
        let r = &p.requirements;
        b.note(format!(
            "Минимумы · Edge {}   /   Chrome {}   /   Firefox {}   /   текстура 2D {}. Ноль означает без дополнительного требования.",
            r.edge, r.chrome,r.firefox, r.texture_2d
        ));
    }
    if exceeds(p, b.app.adapter.as_ref()) {
        b.text(
            "Лимит адаптера ниже требования или неизвестен. Возможности графики и оборудования не подменяются.",
            13.5,
            b.d.c.warning,
        );
    }
}

impl Panel {
    pub(super) fn review(&mut self, b: &mut Body<'_>) {
        let list = &*b.v.device;
        let current = self.edit_id.and_then(|id| list.entries.get(&id));
        let next = &self.draft;
        let small = b.small();
        let c = b.d.c;
        let title = match self.source {
            Source::Import => "Файл .zzzfp   /   версия 1",
            Source::Variant => "Новый вариант",
            Source::Copy => "Дубликат",
            _ => "Сравните изменения",
        };
        b.section(title);
        b.text(&next.name, 17., c.text);
        if matches!(self.source, Source::Import) {
            b.note("Windows x64 с NLS начиная с Windows 10 версии 1709. Переносится правило выхода, а исходные значения для возврата будут считаны на принимающем ПК. Разрешение на политики браузеров не переносится.");
            b.note("Одинаковые настройки на разных устройствах не гарантируют одинаковые данные GPU, голоса или поведение программ.");
        }
        if let Some(p) = current {
            let lines = p.differences(next);
            if lines.is_empty() {
                b.note("Поля совпадают с выбранным профилем.");
            }
            for line in lines {
                b.text(line, 13.8, c.text);
            }
        }
        if let Some(original) = &self.original {
            b.section("Предложенная замена");
            for line in original.differences(next) {
                b.text(line, 13.5, c.text);
            }
        }
        b.section("Совместимость");
        describe(b, next);
        b.note("Языковые пакеты и политики проверяются в вашем сеансе при подключении. Несовместимые настройки можно оставить в профиле. Доступ приложений и разрешения Windows сохранятся.");
        if self.original.is_some() {
            if b.button("as-imported", "Вернуть исходные правила", false) {
                if let Some(p) = self.original.take() {
                    self.draft = p;
                }
                self.go(Page::Review);
                return;
            }
        } else if let Some(replacement) = fallback(next, b.app.adapter.as_ref(), network(b.v))
            && b.button("replacement", "Сравнить с доступной заменой", false)
        {
            self.original = Some(std::mem::replace(&mut self.draft, replacement));
            self.go(Page::Review);
            return;
        }
        let add_only = current.is_none() || matches!(self.source, Source::New | Source::Copy);
        let options = if add_only {
            vec!["Добавить копию", "Отмена"]
        } else {
            vec!["Добавить копию", "Заменить", "Отмена"]
        };
        let primary = if add_only || matches!(self.source, Source::Import | Source::Variant) { 0 } else { 1 };
        if let Some(i) = b.buttons("review", &options, if small { 1 } else { 3 }, Some(primary)) {
            let mut list = list.clone();
            if i == options.len() - 1 {
                self.go(Page::Library);
                return;
            }
            let mut profile = self.draft.clone();
            if i == 0 {
                if self.source == Source::Variant {
                    profile.name = copy_name(&profile.name, "вариант");
                }
                if list.entries.values().any(|entry| entry.name == profile.name) {
                    profile.name = copy_name(&profile.name, "копия");
                }
                match list.add(profile) {
                    Ok(id) => {
                        // Importing an inactive copy cannot replace the running profile.
                        if self.source != Source::Import {
                            list.selected = id;
                        }
                    }
                    Err(error) => {
                        self.tell(error, true);
                        return;
                    }
                }
            } else if let Some(id) = self.edit_id {
                list.entries.insert(id, profile);
            }
            let detail = if i == 0 && self.source == Source::Import {
                "Копия сохранится в библиотеке. Для применения выберите её отдельно."
            } else {
                ""
            };
            self.propose(b, if i == 0 { "Добавить копию" } else { "Заменить профиль" }, list, detail);
        }
    }
    pub(super) fn confirm(&mut self, b: &mut Body<'_>) {
        let Some(proposal) = &self.proposal else {
            self.go(Page::Library);
            return;
        };
        let title = proposal.title.clone();
        let before = &proposal.before;
        let next = &proposal.next;
        let old = before.active();
        let new = next.active();
        let applies = old != new;
        let live = b.v.status.phase == Phase::Connected && applies;
        let consent = next.browser_consent != before.browser_consent;
        let c = b.d.c;
        b.section(&title);
        if !proposal.detail.is_empty() {
            b.text(&proposal.detail, 14., c.text);
        }
        if let (Some(a), Some(z)) = (pick(before), pick(next))
            && a != z
        {
            for line in a.differences(z) {
                b.note(line);
            }
        }
        if let Some(profile) = pick(next) {
            b.text(format!("Выбрано   /   {}", profile.name), 15.6, c.text);
            if applies && next.enabled {
                describe(b, profile);
                b.note("Профиль действует при каждом подключении, в том числе из трея и при входе в Windows. Пояс общий для всех пользователей. Остальные настройки относятся к вашей учётной записи.");
                b.note("На время подключения Windows может отключить автоопределение пояса. После отключения ZZZvpn вернёт исходные настройки. Серийные номера, идентификаторы и физическое оборудование сохраняются.");
            }
        }
        if consent || applies && next.enabled {
            if next.browser_consent {
                b.text("Разрешены временные политики в вашей учётной записи для поддерживаемых Edge, Chrome и Firefox. Все профили этих приложений могут увидеть пометку «Управляется организацией». Может потребоваться ручной перезапуск после включения и отключения.",13.5,c.warning);
            } else {
                b.note("Временные политики приложений выключены. Настройки браузеров, которые принадлежат ZZZvpn, будут сняты.");
            }
        }
        if !next.enabled && before.enabled {
            b.text("Настройки профиля будут возвращены. Действующий VPN сохранит собственный маршрут и управление поясом по IP.",14.,c.text);
        }
        if live {
            b.text(
                "После подтверждения изменения применятся сейчас. Соединение VPN останется включённым.",
                14.,
                c.text,
            );
        } else if !b.v.status.phase.is_active() {
            b.note("Сейчас изменится только локальная библиотека. До подключения Windows останется без изменений.");
        }
        let next = next.clone();
        let before = before.clone();
        if applies && next.enabled {
            self.rules(b);
        }
        let action = if live {
            "Применить сейчас"
        } else if applies && next.enabled {
            "Включить"
        } else {
            "Подтвердить"
        };
        match b.buttons("confirm", &[action, "Отмена"], 2, Some(0)) {
            Some(0) if before != *b.v.device => self.tell("Список уже изменился. Откройте его заново.", true),
            Some(0) => self.commit(b, next),
            Some(1) => {
                self.back(b.ui.ctx());
            }
            _ => {}
        }
    }
    pub(super) fn rules(&mut self, b: &mut Body<'_>) {
        let v = b.v;
        let net = network(v);
        b.section(net.coverage());
        b.note(if net.tun{"TUN управляет маршрутами Windows, включая программы без системного прокси. Отдельно проверяйте IPv4, IPv6, DNS, TCP и UDP."}
            else{"Системный прокси охватывает программы, которые его используют. Другие программы, DNS и UDP могут выходить напрямую."});
        if net.lan {
            b.text("Напрямую   /   локальная сеть, принтеры, роутер и локальные имена.", 13.8, b.d.c.warning);
        }
        if let Some(entry) = v.routing.enabled.and_then(|id| v.routing.get(id)) {
            let model = &entry.bundle.model;
            b.note(format!(
                "{}  ·  {}",
                entry.bundle.label(),
                if model.global_proxy {
                    "Остальной трафик через VPN"
                } else {
                    "Остальной трафик напрямую"
                }
            ));
            let groups = model.lists();
            let relevant = |i: usize| !(2..4).contains(&i) || !model.global_proxy;
            let total: usize =
                groups.iter().enumerate().filter(|(i, _)| relevant(*i)).map(|(_, (_, items))| items.len()).sum();
            if total > 0 {
                const PAGE: usize = 12;
                if b.button("show-direct", if self.show { "Скрыть IP правил" } else { "Показать IP правил" }, false)
                {
                    self.show = !self.show;
                }
                self.rule_page = self.rule_page.min((total - 1) / PAGE);
                if total > PAGE {
                    b.note(format!(
                        "Правил и исключений · {total}     /     Страница {} из {}",
                        self.rule_page + 1,
                        total.div_ceil(PAGE)
                    ));
                    match b.buttons("rule-page", &["Предыдущие", "Следующие"], 2, None) {
                        Some(0) => self.rule_page = self.rule_page.checked_sub(1).unwrap_or((total - 1) / PAGE),
                        Some(1) => self.rule_page = (self.rule_page + 1) % total.div_ceil(PAGE),
                        _ => {}
                    }
                }
                let mut skip = self.rule_page * PAGE;
                let mut remaining = PAGE;
                for (i, (title, items)) in groups.into_iter().enumerate() {
                    if !relevant(i) || items.is_empty() || remaining == 0 {
                        continue;
                    }
                    if skip >= items.len() {
                        skip -= items.len();
                        continue;
                    }
                    b.text(format!("{title}   /   {}", items.len()), 13.5, b.d.c.text);
                    for value in items[skip..].iter().take(remaining) {
                        let text = if !self.show && i % 2 == 1 && !value.starts_with("geoip:") {
                            "Адрес скрыт"
                        } else if value.contains("://") || value.contains('@') || value.contains("token=") {
                            "Закрытая запись"
                        } else {
                            value.as_str()
                        };
                        b.note(format!("  •  {text}"));
                        remaining -= 1;
                    }
                    skip = 0;
                }
            }
        }
        b.note("Профиль не отменяет исключения и блокировки. Для полного охвата проверьте маршрутизацию, обход LAN и Kill Switch.");
    }

    pub(super) fn help(&mut self, b: &mut Body<'_>) {
        b.section("Что увидят программы");
        b.text("Профиль изменяет доступные системные параметры и настройки совместимых приложений. Физические характеристики, аппаратные идентификаторы и серийные номера сохраняются.",14.,b.d.c.text);
        b.note("Время UTC не меняется. Личный пояс доступен на главной и в трее. Программы с собственным языком, кэшем или источником местоположения могут потребовать обновления или перезапуска.");
        self.rules(b);
        b.section("Как проверить результат");
        if b.button("help-lab", "Сохранить BrowserCheck.html", false) {
            self.save_lab();
        }
        b.note("Нажмите «Проверить отпечаток». Отдельно сравните показания программы, открытой до VPN, и программы, запущенной после подключения. Убедитесь в возврате значений после отключения.");
        b.note("Политики браузеров действуют только при отдельном согласии и поддержке конкретного движка. Откройте локальный BrowserCheck.html из комплекта в нужной программе для проверки API. Ограничения WebRTC могут нарушить звонки.");
        b.note("Временное изменение языка Windows может ожидать повторного входа. После отключения VPN ожидающие изменения снимаются. Права на геолокацию Windows в этой сборке отсутствуют.");
        b.section("Перенос");
        b.note("Сохраните .zzzfp с уникальным паролем. На другом ПК загрузите файл, сравните поля и добавьте копию. Выберите профиль и включите его применение. Локальные разрешения выдаются заново.");
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compatible_copy_keeps_pins_and_removes_unmet_requirements() {
        let mut p = DeviceProfile::default();
        p.requirements.texture_2d = 8192;
        for f in [Field::Rects, Field::Voices, Field::Rtc] {
            let mut r = Rule::with(if f == Field::Rtc { Mode::Tunnel } else { Mode::Noise }, f);
            r.pinned = f == Field::Voices;
            p.rules.insert(f, r);
        }
        let new = fallback(&p, None, Network::default()).unwrap();
        assert_eq!(new.rule(Field::Voices), p.rule(Field::Voices));
        assert_eq!(new.rule(Field::Rects).mode, Mode::Keep);
        assert_eq!(new.rule(Field::Rtc).mode, Mode::Keep);
        assert_eq!(new.requirements.texture_2d, 0);
        assert_eq!(p.requirements.texture_2d, 8192);
    }
}
