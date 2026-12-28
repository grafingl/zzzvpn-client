use super::*;

fn manual_hint(f: Field) -> &'static str {
    match f {
        Field::Region => "Две буквы страны, например DE или CA",
        Field::Zone => "Europe/Berlin, UTC или имя зоны Windows",
        Field::Location => "Широта  долгота  радиус в метрах",
        Field::Preferred => "Языки по порядку, например de-DE,en-GB",
        Field::Client => "В этой версии доступен ru-RU",
        _ => "Язык и регион, например de-DE",
    }
}
pub(super) fn explanation(f: Field) -> &'static str {
    match f {
        Field::Network => "Сетевым выходом управляет VPN. Профиль не редактирует маршруты, подписки или DNS.",
        Field::Zone => {
            "Системный часовой пояс действует для всех пользователей Windows. UTC сохраняется. Вариант «Оставить как есть» сохраняет исходный пояс на время профиля."
        }
        Field::Region => {
            "Изменяется регион текущей учётной записи Windows. Страна на сайте может определяться по IP или по учётной записи."
        }
        Field::Date => "Короткий и длинный форматы даты берутся из установленного регионального стандарта Windows.",
        Field::Time => {
            "Короткий и полный форматы времени пользователя. Уже открытой программе может понадобиться перезапуск."
        }
        Field::Numbers => {
            "Разделители целой и дробной частей, группировка цифр. Валюта и данные документов сохраняются."
        }
        Field::Preferred => {
            "Приоритет уже добавленных языков можно изменить при сохранении раскладок и способа ввода. Приложения с собственным списком языков могут игнорировать выбор Windows."
        }
        Field::Display => {
            "Только установленный пакет Windows и независимый региональный формат. Потребуется повторный вход. При отключении VPN отложенный выбор отменяется. Клиент не выполняет выход из Windows."
        }
        Field::Client => "В ZZZvpn 1.0 доступен только русский интерфейс. Настройки языка Windows задаются отдельно.",
        Field::Location => {
            "У этой сборки нет разрешения Microsoft на передачу координат в Windows. Можно сохранить оценку по IP или ручное правило. Собственные разрешения и источники программ остаются в силе."
        }
        Field::Rtc => {
            "Только через VPN требует TUN, Kill Switch и отсутствия прямых исключений. Политики совместимых Edge и Chrome ограничивают WebRTC. Отключение доступно для Firefox с поддержкой политик. Сетевой маршрут и доступные приложению адреса проверяются отдельно."
        }
        Field::Microphone | Field::Camera => {
            "В совместимом Firefox ограничение общих метаданных возможно для микрофона и камеры вместе. Запросите сокращение для обоих. Шум не поддерживается. Доступ и выбор устройства сохраняются за пользователем."
        }
        Field::Output => {
            "Системное управление деталями аудиовыходов не поддерживается. Разрешения сайтов и выбранные устройства сохраняются."
        }
        Field::Rects => {
            "У проверяемых политик нет отдельной настройки точности ClientRects. Запрос можно сохранить. Координаты страницы и поведение курсора не меняются."
        }
        Field::Voices => {
            "Фильтрация и шум списка голосов недоступны. Средства озвучивания Windows работают со своим набором языков. Для проверки используйте локальную страницу."
        }
        Field::WebGl | Field::WebGl2 => {
            "В поддерживаемых приложениях обе версии WebGL можно отключить только вместе. Настройки браузера могут потребовать его перезапуска. Доступные версии и лимиты читает локальная страница."
        }
        Field::WebGpu => {
            "Отключение поддерживается политикой совместимых версий Firefox. Для ограничения отдельных полей адаптера нет общей политики. Наличие WebGPU и тестовую сцену проверьте в нужном приложении."
        }
        Field::Adapter | Field::Features | Field::GpuLimits => {
            "Эти сведения определяет WebGPU конкретного приложения. ZZZvpn показывает отдельно возможности собственного адаптера. Результат в браузере может отличаться."
        }
        _ => {
            "Поле доступно для чтения в приложении через WebGL. Можно сохранить предпочтение раскрытия и закрепить его. Подмена сведений или лимитов не поддерживается."
        }
    }
}

impl Panel {
    pub(super) fn editor(&mut self, b: &mut Body<'_>) {
        let small = b.small();
        b.input("fp-name", &mut self.draft.name, "Название профиля", false, 64);
        if self.source == Source::Rename {
            b.note("До 64 знаков. Используйте буквы, цифры и пробелы. Имя переносится вместе с файлом.");
            if b.button("rename", "Сравнить изменения", true) {
                self.compare();
            }
            return;
        }
        let groups = ["Регион и языки", "WebRTC и шум", "Графика"];
        if let Some(i) = b.buttons("tabs", &groups, 3, Some(self.group)) {
            self.group = i;
            b.app.audio.play(Cue::Tab);
            self.message = None;
        }
        if b.button("prepare", "Сравнить и сохранить", true) {
            self.compare();
            return;
        }
        let fields = match self.group {
            0 => {
                if b.button("languages", "Языки многоязычных регионов", false) {
                    self.country = b.v.status.exit.as_ref().map(|e| e.country.clone()).unwrap_or_else(|| "CA".into());
                    self.language = String::new();
                    self.go(Page::Regions);
                }
                b.note("Выберите поле, чтобы изменить режим, закрепить значение или сбросить его. Форматы используют языки, установленные в Windows.");
                &Field::REGIONAL[..]
            }
            1 => {
                b.section("WebRTC и шум оборудования");
                b.note("Запросы шума сохраняются как предпочтения. Текущие политики не создают шум. Разрешения сайтов и средства доступности остаются под вашим управлением.");
                if !b.v.device.browser_consent {
                    b.text("Политики браузеров выключены в библиотеке профилей.", 13.5, b.d.c.warning);
                }
                &Field::PRIVACY[..]
            }
            _ => {
                if b.button("adapter", "Адаптер и требования", false) {
                    self.go(Page::Adapter);
                }
                b.note("Метаданные WebGL, WebGL 2 и WebGPU читает само приложение. Изменяемые параметры управляют раскрытием данных в пределах возможностей движка.");
                &Field::GRAPHICS[..]
            }
        };
        for &field in fields {
            let rule = self.draft.rule(field);
            let line = format!(
                "{}{}  ·  {}",
                rule.describe(field),
                if rule.pinned { "  ·  Закреплено" } else { "" },
                if field.read_only() { "Данные только для чтения" } else { field.scope() }
            );
            if b.item(field, field.label(), &line, rule.mode != Mode::Keep) {
                self.go(Page::Field(field));
                return;
            }
        }
        if small || fields.len() > 5 {
            b.y += 4.;
            if b.button("prepare-end", "Сравнить и сохранить", true) {
                self.compare();
            }
        }
    }
    fn compare(&mut self) {
        self.draft.name = self.draft.name.trim().to_owned();
        if let Err(m) = self.draft.validate() { self.tell(m, true) } else { self.go(Page::Review) }
    }
    pub(super) fn field(&mut self, b: &mut Body<'_>, field: Field) {
        let c = b.d.c;
        let mut rule = self.draft.rule(field);
        b.section(field.label());
        b.note(format!(
            "{}{}",
            field.scope(),
            if field.read_only() { "  ·  Метаданные только для чтения" } else { "" }
        ));
        b.text(explanation(field), 14.2, c.text);
        let modes = field.modes();
        let names = modes.iter().map(|mode| mode.for_field(field)).collect::<Vec<_>>();
        let count = if b.small() && names.iter().any(|name| name.chars().count() > 13) { 1 } else { names.len() };
        if let Some(i) = b.buttons("mode", &names, count, modes.iter().position(|m| *m == rule.mode))
            && rule.mode != modes[i]
        {
            let mut next = Rule::with(modes[i], field);
            next.pinned = rule.pinned;
            rule = next;
            self.message = None;
            b.app.audio.play(Cue::Pick);
        }
        match rule.mode {
            Mode::Manual => {
                let sensitive = field == Field::Location;
                b.note(manual_hint(field));
                if sensitive {
                    if b.button(
                        "show-coordinates",
                        if self.show {
                            "Скрыть координаты"
                        } else {
                            "Показать координаты"
                        },
                        false,
                    ) {
                        self.show = !self.show;
                    }
                    b.note("Укажите три числа через пробел. Дробные части отделите точкой. Ручные координаты войдут в зашифрованный файл.");
                }
                b.input(
                    if sensitive { "fp-location" } else { "fp-value" },
                    &mut rule.value,
                    manual_hint(field),
                    sensitive && !self.show,
                    96,
                );
                if matches!(field, Field::Region) {
                    rule.value.make_ascii_uppercase();
                }
                if field == Field::Zone
                    && let Some(key) = device::zone_name(&rule.value)
                {
                    b.note(format!("Пояс Windows  ·  {key}"));
                }
                let presets = match field {
                    Field::Region => ["DE", "JP", "FR", "GB"],
                    Field::Zone => ["UTC", "Europe/Berlin", "Asia/Tokyo", "Europe/London"],
                    Field::Location | Field::Client => [""; 4],
                    _ => ["de-DE", "en-GB", "fr-FR", "ru-RU"],
                };
                if !presets[0].is_empty()
                    && let Some(i) = b.buttons("presets", &presets, if b.small() { 2 } else { 4 }, None)
                {
                    rule.value = presets[i].into()
                }
            }
            Mode::Limit | Mode::Noise | Mode::Round => {
                b.section("Желаемый уровень");
                if let Some(i) = b.buttons(
                    "strength",
                    &["Низкий", "Средний", "Высокий"],
                    3,
                    Some(rule.level.saturating_sub(1) as usize),
                ) {
                    rule.level = i as u8 + 1;
                }
                b.text("Уровни хранятся в профиле. Движки с общей политикой не различают их. Неподдерживаемые запросы останутся без эффекта.",13.4,c.warning);
            }
            Mode::Exit => {
                b.note(if field == Field::Zone {
                    "Идентификатор Windows и сезонное смещение определяются по зоне подтверждённого выхода."
                } else {
                    "При смене выхода значение вычисляется повторно. При отсутствии данных клиент сообщит об этом."
                });
            }
            Mode::Tunnel if !network(b.v).strict() => {
                b.text("Текущая конфигурация не даёт строгого охвата. Проверьте TUN, Kill Switch и прямые исключения. Звонок может пойти вне VPN.",13.6,c.warning);
            }
            _ => {}
        }
        if b.toggle("Закрепить при смене варианта", rule.pinned) {
            rule.pinned = !rule.pinned;
        }
        let button = b.buttons("field-actions", &["Сбросить", "Готово"], 2, Some(1));
        if button == Some(0) {
            rule = DeviceProfile::default().rule(field);
            self.show = false;
            self.message = None;
        }
        if rule == Rule::default() {
            self.draft.rules.remove(&field);
        } else {
            self.draft.rules.insert(field, rule);
        }
        if button == Some(1) {
            let mut single = DeviceProfile::default();
            single.rules.insert(field, self.draft.rule(field));
            if let Err(msg) = single.validate() {
                self.tell(msg, true);
            } else {
                clear_history(b.ui.ctx());
                self.go(Page::Edit);
            }
        }
    }

    pub(super) fn regions(&mut self, b: &mut Body<'_>) {
        b.note("Выберите язык для автоматических форматов и языковых правил. При отсутствии однозначного выбора ZZZvpn пропускает поле.");
        b.input("fp-cc", &mut self.country, "Страна · CA", false, 2);
        self.country.make_ascii_uppercase();
        let cc = self.country.clone();
        let known = zzzvpn_core::country::russian_name(&cc);
        if let Some(name) = known {
            b.section(name);
            let opts = device::locale_choices(&cc);
            if !opts.is_empty()
                && let Some(i) = b.buttons(
                    "regional",
                    opts,
                    if b.small() { 2 } else { 4 },
                    opts.iter().position(|&s| Some(s) == self.draft.locale(&cc)),
                )
            {
                self.draft.regions.insert(cc.clone(), opts[i].into());
                self.language.clear();
                self.message = None;
            }
            b.input("fp-tag", &mut self.language, "Свой вариант · fr-CA", false, 16);
            match b.buttons("regional-controls", &["Указать язык", "Сбросить"], 2, None) {
                Some(0) if device::locale_tag(&self.language) && self.language.ends_with(&format!("-{cc}")) => {
                    self.draft.regions.insert(cc.clone(), self.language.clone());
                    self.language.clear();
                    self.message = None;
                }
                Some(0) => self.tell("Нужен язык с кодом выбранной страны.", true),
                Some(1) => {
                    self.draft.regions.remove(&cc);
                    self.message = None;
                }
                _ => {}
            }
            b.note(format!("Сейчас   ·   {}", self.draft.locale(&cc).unwrap_or("не выбран")));
        }
        if b.button("lang-end", "Готово", true) {
            self.go(Page::Edit);
        }
        b.section("Регионы с несколькими языками");
        for &key in device::MULTILINGUAL {
            let label = zzzvpn_core::country::russian_name(key).unwrap_or(key);
            let value = self.draft.locale(key).unwrap_or("Выбрать язык");
            if b.item(("cc", key), label, value, cc == key) {
                self.country = key.into();
                self.language.clear();
                self.go(Page::Regions);
                return;
            }
        }
    }

    pub(super) fn adapter(&mut self, b: &mut Body<'_>) {
        b.note("Это возможности графического адаптера, на котором работает окно ZZZvpn. Реальные параметры WebGL и WebGPU конкретного приложения покажет локальная страница BrowserCheck.html.");
        if let Some(a) = b.app.adapter.as_ref() {
            let text = format!("{}   /   {}\nРазмер текстуры 2D до {} пикселей.", a.name, a.details, a.max_texture);
            b.text(text, 14., b.d.c.text);
        } else {
            b.note("В демо аппаратные сведения не запрашиваются. Поддержка браузера не проверена.");
        }
        b.section("Минимальный размер текстуры 2D");
        let presets = [0, 4096, 8192, 16384, 32768];
        if let Some(i) = b.buttons(
            "gpu-limits",
            &["Любой", "4096", "8192", "16384", "32768"],
            if b.small() { 3 } else { 5 },
            presets.iter().position(|&x| x == self.draft.requirements.texture_2d),
        ) {
            self.draft.requirements.texture_2d = presets[i];
        }
        b.note(format!("Требование профиля   ·   {}", self.draft.requirements.texture_2d));
        if exceeds(&self.draft, b.app.adapter.as_ref()) {
            b.text(
                "Лимит приложения ниже требования или неизвестен. В сравнении можно снять требование.",
                13.6,
                b.d.c.warning,
            );
        }
        for (engine, req, versions) in [
            ("Edge", &mut self.draft.requirements.edge, [0, 77, 135]),
            ("Chrome", &mut self.draft.requirements.chrome, [0, 91, 135]),
            ("Firefox", &mut self.draft.requirements.firefox, [0, 141, 150]),
        ] {
            b.section(&format!("Минимальная версия {engine}  ·  {}", *req));
            if let Some(i) = b.buttons(
                engine,
                &["Штатная", &versions[1].to_string(), &versions[2].to_string()],
                3,
                versions.iter().position(|n| n == req),
            ) {
                *req = versions[i];
            }
        }
        if b.button("adapter-end", "Готово", true) {
            self.go(Page::Edit);
        }
        if b.app.adapter.is_some() {
            if b.button(
                "limits",
                if self.expanded {
                    "Свернуть подробности"
                } else {
                    "Все функции и лимиты адаптера"
                },
                false,
            ) {
                self.expanded = !self.expanded;
            }
            if self.expanded
                && let Some(a) = b.app.adapter.as_ref()
            {
                let details = format!("{}\n\n{}", a.features, a.limits);
                b.note(details);
            }
        }
    }
}
pub(super) fn exceeds(p: &DeviceProfile, adapter: Option<&Adapter>) -> bool {
    p.requirements.texture_2d != 0 && adapter.is_none_or(|a| p.requirements.texture_2d > a.max_texture)
}
