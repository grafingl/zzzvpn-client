//! Evidence, not a second connection state machine. Live observations always
//! come from the service. Missing evidence is reported explicitly.
use super::{
    Activation, Field, Mode, Point,
    journal::{Key, Observation, Values},
};
use crate::geo::Exit;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum State {
    #[default]
    Off,
    Waiting,
    Applying,
    Applied,
    Partial,
    Failed,
    Restoring,
    Restored,
}
impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Выключен",
            Self::Waiting => "Выход не подтверждён",
            Self::Applying => "Применяется",
            Self::Applied => "Применён",
            Self::Partial => "Частично",
            Self::Failed => "Ошибка профиля",
            Self::Restoring => "Возврат настроек",
            Self::Restored => "Восстановлен",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResultCode {
    Applied,
    Partial,
    Restart,
    Denied,
    Unsupported,
    Unverified,
    Unchanged,
    External,
    Restored,
    Error,
}
impl ResultCode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Applied => "Применено",
            Self::Partial => "Частично",
            Self::Restart => "Требуется перезапуск",
            Self::Denied => "Нет доступа",
            Self::Unsupported => "Не поддерживается",
            Self::Unverified => "Не проверено",
            Self::Unchanged => "Без изменений",
            Self::External => "Изменено вручную",
            Self::Restored => "Восстановлено",
            Self::Error => "Ошибка",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub code: ResultCode,
    pub hint: String,
}
impl Issue {
    pub fn new(code: ResultCode, hint: impl Into<String>) -> Self {
        Self { code, hint: hint.into() }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Engine {
    pub app: String,
    pub version: String,
    pub note: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub field: Field,
    pub before: String,
    pub requested: String,
    pub current: String,
    pub method: String,
    pub source: String,
    pub timestamp: u64,
    pub status: ResultCode,
    pub hint: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub id: Option<u64>,
    pub name: String,
    pub state: State,
    pub note: String,
    pub rows: Vec<Row>,
    pub engines: Vec<Engine>,
    pub generation: u64,
    pub multiple_users: bool,
    pub observed_at: u64,
    pub route: Network,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Network {
    pub tun: bool,
    pub double: bool,
    pub lan: bool,
    pub direct: bool,
    pub blocked: bool,
    pub guarded: bool,
}
impl Network {
    pub fn strict(self) -> bool {
        self.tun && !self.lan && !self.direct && self.guarded
    }
    pub fn coverage(self) -> &'static str {
        if self.lan || self.direct {
            "Раздельная маршрутизация"
        } else if self.tun {
            "TUN · весь компьютер"
        } else {
            "Прокси · только совместимые программы"
        }
    }
    pub fn description(self) -> String {
        let mut terms = vec![self.coverage().to_owned()];
        if !self.tun {
            terms.push("Обход системного прокси возможен".into())
        }
        if self.lan {
            terms.push("LAN напрямую".into())
        }
        if self.direct {
            terms.push("Прямые правила профиля".into())
        }
        if self.blocked {
            terms.push("Есть блокировки".into())
        }
        if self.double {
            terms.push("Измерен выход B".into())
        }
        if self.guarded {
            terms.push("Kill Switch".into())
        }
        terms.join(" · ")
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub values: BTreeMap<Field, String>,
    pub issues: BTreeMap<Field, Issue>,
    pub block_gl: bool,
    pub block_gpu: bool,
    pub limit_media: bool,
    pub rtc: Mode,
    pub browser_consent: bool,
    pub network: Network,
    pub requirements: super::Requirements,
    pub want_location: bool,
}
impl Plan {
    pub fn resolve(user: &Activation, exit: &Exit, network: Network) -> Result<Self, String> {
        user.validate()?;
        let p = &user.profile;
        let mut out = Self {
            browser_consent: user.browser_consent,
            network,
            requirements: p.requirements.clone(),
            ..Default::default()
        };
        for f in Field::REGIONAL {
            let r = p.rule(f);
            if r.mode == Mode::Keep {
                continue;
            }
            if f == Field::Location {
                out.want_location = true;
                let note = if r.mode == Mode::Exit && exit.location.is_none() {
                    "Источник не сообщил координаты. Геолокация Windows не изменена."
                } else {
                    "Регион определён по IP. Системная геолокация не изменена"
                };
                out.issues.insert(f, Issue::new(ResultCode::Denied, note));
                continue;
            }
            let value = if r.mode == Mode::Manual {
                Some(r.value.as_str())
            } else {
                match f {
                    Field::Zone => Some(exit.timezone.as_str()),
                    Field::Region => Some(exit.country.as_str()),
                    _ => p.locale(&exit.country),
                }
            };
            match value {
                Some(v) if f == Field::Client => {
                    if !matches!(v, "ru" | "ru-RU") {
                        out.issues.insert(
                            f,
                            Issue::new(
                                ResultCode::Unsupported,
                                "В ZZZvpn установлен русский интерфейс. Настройки Windows не меняют язык клиента.",
                            ),
                        );
                    } else {
                        out.values.insert(f, "ru-RU".into());
                    }
                }
                Some(v) if f == Field::Zone => {
                    let zone = super::zone_name(v).ok_or("Зона выхода не поддерживается.")?;
                    out.values.insert(f, zone.into());
                }
                Some(v) => {
                    out.values.insert(f, v.into());
                }
                None => {
                    out.issues.insert(
                        f,
                        Issue::new(
                            ResultCode::Unverified,
                            format!("Выберите язык для {} в редакторе. По одному IP язык не определён.", exit.country),
                        ),
                    );
                }
            }
        }
        let gl = p.rule(Field::WebGl).mode;
        let gl2 = p.rule(Field::WebGl2).mode;
        out.block_gl = gl == Mode::Block && gl2 == Mode::Block;
        out.block_gpu = p.rule(Field::WebGpu).mode == Mode::Block;
        out.rtc = p.rule(Field::Rtc).mode;
        out.limit_media = [Field::Microphone, Field::Camera].iter().all(|&f| p.rule(f).mode == Mode::Limit);
        for f in Field::PRIVACY.into_iter().chain(Field::GRAPHICS) {
            let rule = p.rule(f);
            if rule.mode == Mode::Keep {
                continue;
            }
            let issue = match f {
                Field::Rtc if rule.mode == Mode::Tunnel && !network.strict() => Issue::new(
                    ResultCode::Unverified,
                    "Для строгого охвата выберите TUN, включите Kill Switch и уберите прямые исключения. Звонок не проверен.",
                ),
                Field::WebGl | Field::WebGl2 if rule.mode == Mode::Block && !out.block_gl => Issue::new(
                    ResultCode::Unsupported,
                    "Поддерживаемое отключение WebGL действует сразу на обе версии. Выберите обе вручную.",
                ),
                Field::WebGl | Field::WebGl2 | Field::WebGpu | Field::Rtc
                    if matches!(rule.mode, Mode::Tunnel | Mode::Block) =>
                {
                    if !user.browser_consent {
                        Issue::new(
                            ResultCode::Denied,
                            "Разрешите временные настройки поддерживаемых приложений. Доступ сайтов не изменён.",
                        )
                    } else {
                        Issue::new(
                            ResultCode::Unsupported,
                            "Подходящий движок не найден. Можно оставить штатный режим.",
                        )
                    }
                }
                Field::Rects => Issue::new(
                    ResultCode::Unsupported,
                    "У Windows нет общей настройки точности DOM. Шум не добавлен, геометрия страниц сохранена.",
                ),
                Field::Voices => Issue::new(
                    ResultCode::Unsupported,
                    "Нет штатной фильтрации списка голосов Windows. Доступность и озвучивание сохранены.",
                ),
                Field::Microphone | Field::Camera | Field::Output => Issue::new(
                    ResultCode::Unsupported,
                    "Ограничение метаданных не поддержано. Разрешения устройств остаются у пользователя и приложений.",
                ),
                _ => Issue::new(
                    ResultCode::Unsupported,
                    "Сведения определяет движок. Реальный GPU, идентификаторы и пределы не подменены.",
                ),
            };
            out.issues.insert(f, issue);
        }
        if p.requirements.texture_2d > 0 && !user.graphics_compatible {
            out.block_gl = false;
            out.block_gpu = false;
            for f in Field::GRAPHICS {
                if p.rule(f).mode != Mode::Keep || matches!(f, Field::GlLimits | Field::GpuLimits) {
                    out.issues.insert(f,Issue::new(ResultCode::Unsupported,"Минимум текстуры 2D не подтверждён локальным адаптером. Графические правила не активированы. В редакторе сравните доступную замену."));
                }
            }
        }
        Ok(out)
    }
}
/// Only the offline demo uses these fixed, illustrative patterns. They are
/// not Windows measurements and cannot be passed to the settings agent.
fn sample_format(key: Key, locale: &str) -> Option<&'static str> {
    let (date, time, decimal, thousands) = match locale {
        "de-DE" => ("dd.MM.yyyy", "HH:mm:ss", ",", "."),
        "nl-NL" => ("dd-MM-yyyy", "HH:mm:ss", ",", "."),
        "ja-JP" => ("yyyy/MM/dd", "H:mm:ss", ".", ","),
        "fi-FI" => ("d.M.yyyy", "H.mm.ss", ",", "\u{a0}"),
        "fr-FR" => ("dd/MM/yyyy", "HH:mm:ss", ",", "\u{202f}"),
        "en-US" => ("M/d/yyyy", "h:mm:ss tt", ".", ","),
        "en-SG" => ("d/M/yyyy", "h:mm:ss tt", ".", ","),
        "en-GB" => ("dd/MM/yyyy", "HH:mm:ss", ".", ","),
        "sv-SE" | "fr-CA" => ("yyyy-MM-dd", "HH:mm:ss", ",", "\u{a0}"),
        "en-CA" => ("yyyy-MM-dd", "h:mm:ss tt", ".", ","),
        "ru-RU" => ("dd.MM.yyyy", "H:mm:ss", ",", "\u{a0}"),
        _ => return None,
    };
    match key {
        Key::ShortDate => Some(date),
        Key::Time => Some(time),
        Key::Decimal => Some(decimal),
        Key::Thousands => Some(thousands),
        _ => None,
    }
}
fn names(what: Field, src: &Values) -> String {
    let values = src
        .iter()
        .filter(|(k, _)| k.covers(what))
        .map(|(k, v)| {
            if Key::BROWSER.contains(k) {
                let mode = if v.is_empty() {
                    "штатно"
                } else if v == "external" {
                    "внешняя политика"
                } else if *k == Key::FirefoxPrefs
                    && Key::firefox_flag(what).is_some_and(|mask| v.parse::<u8>().is_ok_and(|flags| flags & mask == 0))
                {
                    "штатно"
                } else if *k == Key::FirefoxPrefs && matches!(what, Field::Microphone | Field::Camera) {
                    "метки ограничены"
                } else if v == "protected" {
                    "ограничение UDP"
                } else {
                    "отключение"
                };
                return format!("{} · {}", k.label(), mode);
            }
            if v.is_empty() {
                return "Штатно".into();
            }
            if matches!(k, Key::Decimal | Key::Thousands) {
                let name = match v.as_str() {
                    " " => "пробел",
                    "\u{a0}" => "неразрывный пробел",
                    "\u{202f}" => "узкий пробел",
                    other => other,
                };
                return format!("{} «{}»", k.label(), name);
            }
            v.clone()
        })
        .collect::<Vec<_>>();
    if values.is_empty() { "—".into() } else { values.join(" / ") }
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoZone {
    #[default]
    Unknown,
    Missing,
    Disabled,
    Enabled(u32),
}
impl AutoZone {
    pub fn label(self) -> String {
        match self {
            Self::Unknown => "—".into(),
            Self::Missing => "Службы нет".into(),
            Self::Disabled => "Отключено".into(),
            Self::Enabled(t) => format!("Включено · тип {t}"),
        }
    }
}
#[derive(Default)]
pub struct Evidence {
    pub before_auto: AutoZone,
    pub current_auto: AutoZone,
    pub before: Values,
    pub current: Observation,
    pub external: BTreeSet<Key>,
    pub before_zone: String,
    pub actual_zone: String,
    pub zone_issue: Option<Issue>,
    pub multiple_users: bool,
    pub timestamp: u64,
    pub exit_time: u64,
    pub generation: u64,
    pub simulated: bool,
}
impl Report {
    pub fn mark_manual_zone(&mut self, actual: String) {
        if let Some(row) = self.rows.iter_mut().find(|r| r.field == Field::Zone) {
            row.status = ResultCode::External;
            row.current = actual;
            row.hint = "Выбор Windows или пользователя сохранён до конца сеанса.".into();
            self.state = State::Partial;
        }
    }
    pub fn restore_view(
        &mut self,
        after: Option<&Observation>,
        zone: &str,
        automatic: AutoZone,
        pending: &[String],
        manual: bool,
        now: u64,
    ) {
        if pending.is_empty() && self.rows.is_empty() && self.id.is_some() {
            self.state = State::Off;
            self.note = "Сеанс завершён до подтверждения профиля. Нового замера нет.".into();
            return;
        }
        if self.id.is_none() && pending.is_empty() {
            *self = Self::default();
            return;
        }
        self.state = if pending.is_empty() { State::Restored } else { State::Restoring };
        self.observed_at = now;
        self.note = if pending.is_empty() {
            "Сеанс завершён. Пользовательские изменения сохранены.".into()
        } else {
            format!("Нужно повторить восстановление · {}", pending.join(", "))
        };
        self.engines.clear();
        for row in &mut self.rows {
            row.timestamp = now;
            row.method = "После отключения".into();
            row.source = "Возврат настроек".into();
            row.hint.clear();
            let known = match row.field {
                Field::Zone => Some(zone.to_owned()),
                Field::AutoZone => (automatic != AutoZone::Unknown).then(|| automatic.label()),
                Field::Hardware => {
                    row.status = ResultCode::Unchanged;
                    row.hint = "Значения не собираются и не меняются.".into();
                    continue;
                }
                Field::Client => Some("ru-RU".into()),
                Field::Network | Field::Location => None,
                f => after.map(|a| names(f, &a.values)).filter(|n| n != "—"),
            };
            row.current = known.clone().unwrap_or_else(|| "—".into());
            row.status = if known.is_none() || row.before == "—" {
                ResultCode::Unverified
            } else if row.status == ResultCode::External || (manual && row.field == Field::Zone) {
                ResultCode::External
            } else if row.current == row.before {
                ResultCode::Restored
            } else if pending.is_empty() {
                ResultCode::External
            } else {
                ResultCode::Error
            };
            if row.status == ResultCode::Unverified {
                row.hint = "Нет отдельного замера после отключения. Проверка домашнего IP не выполняется.".into();
            }
        }
    }
    pub fn waiting(user: &Activation) -> Self {
        Self {
            id: Some(user.id),
            name: user.profile.name.clone(),
            state: State::Waiting,
            note: "Ожидается подтверждение адреса выхода VPN.".into(),
            ..Default::default()
        }
    }
    pub fn read(user: &Activation, exit: &Exit, plan: &Plan, ev: &Evidence) -> Self {
        use ResultCode::*;
        let mut out = Self {
            state: State::Applied,
            generation: ev.generation,
            observed_at: ev.timestamp,
            route: plan.network,
            engines: ev.current.engines.clone(),
            multiple_users: ev.multiple_users,
            ..Self::waiting(user)
        };
        if user.profile.requirements.texture_2d > 0 && !user.graphics_compatible {
            out.state = State::Partial;
        }
        let origin = if ev.simulated {
            "Демо"
        } else {
            match exit.provider {
                Some(0) => "IPWho",
                Some(1) => "IP.SB",
                Some(2) => "ifconfig",
                Some(3) => "GeoJS",
                _ => "Служба",
            }
        };
        for field in Field::all() {
            let rule = user.profile.rule(field);
            let mut row = Row {
                field,
                before: names(field, &ev.before),
                requested: rule.describe(field),
                current: names(field, &ev.current.values),
                method: "Повторное чтение в сеансе".into(),
                source: if rule.mode == Mode::Exit { origin.into() } else { "Профиль".into() },
                timestamp: ev.timestamp,
                status: Unchanged,
                hint: String::new(),
            };
            if ev.exit_time > 0 && (rule.mode == Mode::Exit || field == Field::Network || field.transport()) {
                row.timestamp = ev.exit_time;
            }
            if let Some(target) = plan.values.get(&field)
                && rule.mode == Mode::Exit
            {
                row.requested = format!("По IP · {target}");
            }
            if field == Field::Network {
                row.requested = if plan.network.tun { "TUN".into() } else { "Прокси".into() };
                row.current = format!("{} · IP скрыт", exit.country);
                row.method = "HTTPS через подтверждённый выход".into();
                row.source = origin.into();
                row.status =
                    if !plan.network.tun || plan.network.direct || plan.network.lan { Partial } else { Applied };
                row.hint = format!(
                    "{}. Наблюдается один служебный запрос. Другие протоколы проверяйте отдельно.",
                    plan.network.description()
                );
            } else if field.transport() {
                let observed_family = matches!(field, Field::IPv4) && exit.ip.is_ipv4()
                    || matches!(field, Field::IPv6) && exit.ip.is_ipv6();
                row.requested = plan.network.coverage().into();
                row.source = if observed_family || field == Field::Tcp {
                    origin.into()
                } else {
                    "Параметры маршрута".into()
                };
                row.current = if observed_family {
                    "Семейство ответа"
                } else if field == Field::Tcp {
                    "HTTPS через ядро"
                } else {
                    "Нет замера"
                }
                .into();
                row.method = if observed_family || field == Field::Tcp {
                    "Служебный HTTPS"
                } else {
                    "Нужен стенд"
                }
                .into();
                row.status = if observed_family || field == Field::Tcp { Partial } else { Unverified };
                row.hint = match field {
                    Field::Dns => "Сверьте независимый запрос и журнал резолвера. Ответ HTTPS не определяет путь DNS.",
                    Field::Udp => "Проверьте тестовую датаграмму по журналу принимающего узла.",
                    Field::Tcp => {
                        "Проверьте сокет программы без системного прокси. Транспорт самого VPN зависит от сервера."
                    }
                    _ => "Сравните адрес и семейство в журнале контрольного узла для отдельного клиента.",
                }
                .into();
            } else if field == Field::AutoZone {
                row.before = ev.before_auto.label();
                row.current = ev.current_auto.label();
                row.method = "Тип запуска tzautoupdate".into();
                row.source = "Службы Windows".into();
                let managed = plan.values.contains_key(&Field::Zone);
                row.requested =
                    if managed { "Отключить на время VPN" } else { "Исходный выбор" }.into();
                row.status = match ev.current_auto {
                    AutoZone::Missing => Unsupported,
                    AutoZone::Unknown => Unverified,
                    AutoZone::Disabled if managed && ev.zone_issue.is_none() => Applied,
                    _ if ev.before_auto == ev.current_auto && !managed => Unchanged,
                    _ if ev.zone_issue.as_ref().is_some_and(|e| e.code == External) => External,
                    _ => Partial,
                };
                row.hint="Служба восстанавливает сохранённый тип запуска после возврата пояса. При недоступной службе проверьте параметры Windows.".into();
            } else if field == Field::Hardware {
                row.requested = "Оставить как есть".into();
                row.current = "Не собираются".into();
                row.method = "Границы функции".into();
                row.source = "ZZZvpn".into();
                row.hint =
                    "Физические характеристики, серийные номера и аппаратные идентификаторы не подменяются.".into();
            } else if field == Field::Zone {
                row.before = ev.before_zone.clone();
                row.current = ev.actual_zone.clone();
                row.method = "Часы службы и пользовательского агента".into();
                if let Some(e) = &ev.zone_issue {
                    row.status = e.code;
                    row.hint = e.hint.clone()
                } else if let Some(z) = plan.values.get(&field) {
                    row.status = if !ev.actual_zone.is_empty() && z == &ev.actual_zone { Applied } else { Unverified };
                    row.hint = "Уже запущенная программа может хранить старый пояс. Обновите её вручную.".into();
                }
            } else if field == Field::Client {
                row.before = "ru-RU".into();
                row.current = "ru-RU".into();
                row.method = "Ресурсы ZZZvpn".into();
                if plan.values.contains_key(&field) {
                    row.status = Applied
                }
            } else if field == Field::Location {
                row.method = if rule.mode == Mode::Exit {
                    "Оценка IP и проверка прав"
                } else if rule.mode == Mode::Manual {
                    "Проверка прав"
                } else {
                    "Не запрашивалась"
                }
                .into();
                row.current = exit.location.map_or_else(
                    || "Нет координат".into(),
                    |fix| {
                        fix.radius_m
                            .map_or_else(|| "Скрыто · радиус неизвестен".into(), |r| format!("Скрыто · ± {r} м"))
                    },
                );
                if rule.mode == Mode::Manual {
                    row.current = "Windows без изменений".into();
                }
                if rule.mode == Mode::Keep {
                    row.current = "—".into();
                }
            } else if Field::PRIVACY.contains(&field) || Field::GRAPHICS.contains(&field) {
                row.method = if row.current != "—" {
                    "Чтение политики Windows"
                } else {
                    "Возможности движка"
                }
                .into();
                if row.current == "—" && rule.mode == Mode::Keep {
                    row.status = Unverified;
                    row.hint="Штатный режим. Проверьте данные в конкретном приложении на локальной странице BrowserCheck.html.".into();
                }
            } else if plan.values.contains_key(&field) {
                let matches = ev.current.desired.iter().filter(|(k, _)| k.field() == field).collect::<Vec<_>>();
                row.status = if matches.is_empty() {
                    Unverified
                } else if matches.iter().all(|(k, val)| ev.current.values.get(k) == Some(*val)) {
                    Applied
                } else {
                    Partial
                };
                if row.status == Applied {
                    row.hint =
                        "Значение подтверждено у пользователя. Отдельные программы читают его при запуске.".into();
                }
            }
            if let Some(issue) = ev.current.issues.get(&field).or_else(|| plan.issues.get(&field)) {
                row.status = issue.code;
                row.hint = issue.hint.clone();
                if field == Field::Location
                    && let Some(s) = &ev.current.system_location
                {
                    row.hint = format!("{}. {s}", row.hint.trim_end_matches('.'));
                }
            }
            if ev.external.iter().any(|k| k.covers(field)) {
                row.status = External;
                row.hint = "Обнаружено ручное изменение. Оно не будет перезаписано в этом сеансе.".into();
            }
            if field == Field::Display
                && let Some(lang) = &ev.current.display_language
            {
                row.current = format!("{} · интерфейс {lang}", row.current);
            }
            if ev.simulated {
                row.method = "Симуляция · Windows не менялась".into();
            }
            if !matches!(row.status, Applied | Unchanged)
                && (field == Field::Network
                    || rule.mode != Mode::Keep
                    || (field == Field::AutoZone && plan.values.contains_key(&Field::Zone))
                    || matches!(row.status, External | Error))
            {
                out.state = State::Partial;
            }
            out.rows.push(row);
        }
        out.note = if ev.simulated {
            "Демо · данные вымышлены. Настройки Windows не менялись.".into()
        } else if plan.rtc == Mode::Tunnel && !plan.network.strict() {
            let mut warning = String::from("Нет строгой защиты WebRTC. Проверьте TUN, Kill Switch и прямые правила.");
            if plan.want_location {
                warning.push_str(" Регион определён по IP. Системная геолокация не изменена");
            }
            warning
        } else if plan.want_location {
            "Регион определён по IP. Системная геолокация не изменена".into()
        } else if out.state == State::Partial {
            "Часть полей требует проверки или недоступна.".into()
        } else {
            "Запрошенные системные значения перечитаны. Приложения могут сохранять свой кэш.".into()
        };
        out
    }
    pub fn simulated(user: &Activation, exit: &Exit, network: Network, timestamp: u64) -> Self {
        let Ok(plan) = Plan::resolve(user, exit, network) else { return Self::waiting(user) };
        let mut ev = Evidence {
            before_auto: AutoZone::Enabled(3),
            current_auto: if plan.values.contains_key(&Field::Zone) {
                AutoZone::Disabled
            } else {
                AutoZone::Enabled(3)
            },
            before_zone: "W. Europe Standard Time".into(),
            actual_zone: plan.values.get(&Field::Zone).cloned().unwrap_or_else(|| "W. Europe Standard Time".into()),
            simulated: true,
            timestamp,
            ..Default::default()
        };
        for (k, v) in [
            (Key::Region, "SE"),
            (Key::ShortDate, "yyyy-MM-dd"),
            (Key::Time, "HH:mm:ss"),
            (Key::Decimal, ","),
            (Key::Thousands, "\u{a0}"),
            (Key::Languages, "sv-SE,en-GB"),
            (Key::Display, "sv-SE"),
        ] {
            ev.before.insert(k, v.into());
            ev.current.values.insert(k, v.into());
            if let Some(value) = plan.values.get(&k.field()) {
                let sample = if matches!(k, Key::ShortDate | Key::Time | Key::Decimal | Key::Thousands) {
                    let Some(pattern) = sample_format(k, value) else {
                        ev.current
                            .issues
                            .insert(k.field(), Issue::new(ResultCode::Unverified, "В демо нет образца этого формата."));
                        continue;
                    };
                    pattern.to_owned()
                } else {
                    value.clone()
                };
                ev.current.desired.insert(k, sample.clone());
                ev.current.values.insert(k, sample);
            }
        }
        ev.current.engines = vec![Engine {
            app: "Демо".into(),
            version: "—".into(),
            note: "Приложения и оборудование не опрашиваются.".into(),
        }];
        Self::read(user, exit, &plan, &ev)
    }
    pub fn finish_demo(&mut self, now: u64) {
        self.state = State::Restored;
        self.note = "Демо · показан возврат к вымышленным исходным значениям.".into();
        self.observed_at = now;
        for row in &mut self.rows {
            row.source = "Демо".into();
            row.method = "Симуляция возврата".into();
            row.hint.clear();
            row.timestamp = now;
            row.current = row.before.clone();
            row.status = if row.before == "—" { ResultCode::Unverified } else { ResultCode::Restored };
        }
    }
    pub fn inactive(profile: Option<&Activation>, pending: &[String]) -> Self {
        if !pending.is_empty() {
            return Self {
                state: State::Restoring,
                note: format!("Требуется восстановление · {}", pending.join(", ")),
                ..Default::default()
            };
        }
        if let Some(p) = profile {
            return Self {
                state: State::Restored,
                name: p.profile.name.clone(),
                id: Some(p.id),
                note: "Сеанс завершён. Ожидается следующее подключение.".into(),
                ..Default::default()
            };
        }
        Self::default()
    }
    pub fn coordinates_for_reveal(user: &Activation, exit: &Exit) -> Option<Point> {
        let r = user.profile.rule(Field::Location);
        match r.mode {
            Mode::Manual => Point::parse(&r.value),
            Mode::Exit => exit.location,
            _ => None,
        }
    }
}
