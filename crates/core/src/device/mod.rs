//! Settings for a VPN session, separate from credentials and route selection.
mod file;
pub mod journal;
pub mod report;
pub use file::{MAX_FILE, decrypt_file, encrypt_file, export_file, import_file};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Network,
    AutoZone,
    IPv4,
    IPv6,
    Dns,
    Tcp,
    Udp,
    Hardware,
    Zone,
    Region,
    Date,
    Time,
    Numbers,
    Preferred,
    Display,
    Client,
    Location,
    Rtc,
    Microphone,
    Camera,
    Output,
    Rects,
    Voices,
    WebGl,
    WebGl2,
    Vendor,
    Renderer,
    DebugInfo,
    Version,
    Shader,
    Extensions,
    GlLimits,
    WebGpu,
    Adapter,
    Features,
    GpuLimits,
}
impl Field {
    pub const REGIONAL: [Self; 9] = [
        Self::Zone,
        Self::Region,
        Self::Date,
        Self::Time,
        Self::Numbers,
        Self::Preferred,
        Self::Display,
        Self::Client,
        Self::Location,
    ];
    pub const PRIVACY: [Self; 6] = [Self::Rtc, Self::Microphone, Self::Camera, Self::Output, Self::Rects, Self::Voices];
    pub const GRAPHICS: [Self; 13] = [
        Self::WebGl,
        Self::WebGl2,
        Self::Vendor,
        Self::Renderer,
        Self::DebugInfo,
        Self::Version,
        Self::Shader,
        Self::Extensions,
        Self::GlLimits,
        Self::WebGpu,
        Self::Adapter,
        Self::Features,
        Self::GpuLimits,
    ];
    pub const OBSERVED: [Self; 7] =
        [Self::AutoZone, Self::IPv4, Self::IPv6, Self::Dns, Self::Tcp, Self::Udp, Self::Hardware];
    pub fn transport(self) -> bool {
        matches!(self, Self::IPv4 | Self::IPv6 | Self::Dns | Self::Tcp | Self::Udp)
    }
    pub fn all() -> impl Iterator<Item = Self> {
        [Self::Network]
            .into_iter()
            .chain(Self::REGIONAL)
            .chain(Self::OBSERVED)
            .chain(Self::PRIVACY)
            .chain(Self::GRAPHICS)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Network => "Сетевой выход",
            Self::AutoZone => "Автоопределение пояса",
            Self::IPv4 => "IPv4",
            Self::IPv6 => "IPv6",
            Self::Dns => "DNS",
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
            Self::Hardware => "Аппаратные идентификаторы",
            Self::Zone => "Часовой пояс",
            Self::Region => "Страна или регион",
            Self::Date => "Формат даты",
            Self::Time => "Формат времени",
            Self::Numbers => "Числа",
            Self::Preferred => "Языки программ и сайтов",
            Self::Display => "Язык интерфейса Windows",
            Self::Client => "Язык ZZZvpn",
            Self::Location => "Геолокация",
            Self::Rtc => "WebRTC",
            Self::Microphone => "Микрофоны",
            Self::Camera => "Камеры",
            Self::Output => "Аудиовыходы",
            Self::Rects => "ClientRects",
            Self::Voices => "SpeechVoices",
            Self::WebGl => "WebGL",
            Self::WebGl2 => "WebGL 2",
            Self::Vendor => "Производитель",
            Self::Renderer => "Рендерер",
            Self::DebugInfo => "Расширенные сведения GPU",
            Self::Version => "Версия WebGL",
            Self::Shader => "Язык шейдеров",
            Self::Extensions => "Расширения",
            Self::GlLimits => "Лимиты WebGL",
            Self::WebGpu => "WebGPU",
            Self::Adapter => "Сведения об адаптере",
            Self::Features => "Функции WebGPU",
            Self::GpuLimits => "Лимиты WebGPU",
        }
    }
    pub fn scope(self) -> &'static str {
        match self {
            Self::Network => "Маршрут VPN",
            Self::AutoZone => "Вся Windows",
            Self::Hardware => "Компьютер",
            f if f.transport() => "Сеть приложения",
            Self::Zone => "Вся Windows",
            Self::Region | Self::Date | Self::Time | Self::Numbers | Self::Display | Self::Preferred => {
                "Пользователь Windows"
            }
            Self::Location => "Сеанс Windows",
            Self::Client => "Только ZZZvpn",
            Self::Rtc => "Приложение и сеть",
            Self::Microphone | Self::Camera | Self::Output => "Разрешения приложения",
            _ => "Движок приложения",
        }
    }
    pub fn modes(self) -> &'static [Mode] {
        use Mode::*;
        match self {
            Self::Network => &[Keep],
            f if Self::OBSERVED.contains(&f) => &[Keep],
            Self::Rtc => &[Keep, Tunnel, Block],
            Self::Rects => &[Keep, Round, Noise],
            Self::Microphone | Self::Camera | Self::Output | Self::Voices => &[Keep, Limit, Noise],
            Self::WebGl | Self::WebGl2 | Self::WebGpu => &[Keep, Limit, Block],
            _ if Self::GRAPHICS.contains(&self) => &[Keep, Limit],
            _ => &[Keep, Exit, Manual],
        }
    }
    pub fn manual_default(self) -> &'static str {
        match self {
            Self::Zone => "UTC",
            Self::Region => "DE",
            Self::Location => "",
            Self::Client => "ru-RU",
            _ => "de-DE",
        }
    }
    pub fn read_only(self) -> bool {
        Self::GRAPHICS.contains(&self) && !matches!(self, Self::WebGl | Self::WebGl2 | Self::WebGpu)
    }
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Keep,
    Exit,
    Manual,
    Limit,
    Noise,
    Block,
    Tunnel,
    Round,
}
impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Keep => "Оставить как есть",
            Self::Exit => "По IP выхода",
            Self::Manual => "Вручную",
            Self::Limit => "Сократить раскрытие",
            Self::Noise => "Шум метаданных",
            Self::Block => "Отключить",
            Self::Tunnel => "Только через VPN",
            Self::Round => "Снизить точность",
        }
    }
    pub fn for_field(self, field: Field) -> &'static str {
        match (self, field) {
            (Self::Keep, Field::Rtc) => "Как в приложении",
            (Self::Keep, f) if !Field::REGIONAL.contains(&f) => "Штатно",
            _ => self.label(),
        }
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub mode: Mode,
    pub value: String,
    pub pinned: bool,
    /// Portable, requested strength. Only interpreted by a supported adapter.
    pub level: u8,
}
impl Rule {
    pub fn with(mode: Mode, field: Field) -> Self {
        Self {
            mode,
            value: if mode == Mode::Manual { field.manual_default().into() } else { String::new() },
            pinned: false,
            level: if matches!(mode, Mode::Noise | Mode::Round | Mode::Limit) { 1 } else { 0 },
        }
    }
    pub fn describe(&self, f: Field) -> String {
        if self.mode == Mode::Manual && f == Field::Location {
            "Вручную · скрыто".into()
        } else if self.mode == Mode::Manual {
            self.value.clone()
        } else if self.level > 0 {
            format!("{} · {}", self.mode.for_field(f), self.level)
        } else {
            self.mode.for_field(f).into()
        }
    }
}
/// Fixed point storage avoids ambiguous float encodings and NaN coordinates.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub lat_e6: i32,
    pub lon_e6: i32,
    pub radius_m: Option<u32>,
}
impl std::fmt::Debug for Point {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Point(hidden)")
    }
}
impl Point {
    pub fn new(lat: f64, lon: f64, radius: Option<u32>) -> Option<Self> {
        if !(-90.0..=90.0).contains(&lat)
            || !(-180.0..=180.0).contains(&lon)
            || radius.is_some_and(|r| r == 0 || r > 20_100_000)
        {
            return None;
        }
        Some(Self { lat_e6: (lat * 1e6).round() as i32, lon_e6: (lon * 1e6).round() as i32, radius_m: radius })
    }
    pub fn parse(text: &str) -> Option<Self> {
        let fields = text.split_whitespace().collect::<Vec<_>>();
        let [lat, lon, radius] = fields.as_slice() else { return None };
        if !text.bytes().all(|b| b.is_ascii_digit() || b".- ".contains(&b)) {
            return None;
        }
        Self::new(lat.parse().ok()?, lon.parse().ok()?, Some(radius.parse().ok()?))
    }
    pub fn display(self) -> String {
        let radius = self.radius_m.map_or_else(|| "радиус неизвестен".to_owned(), |r| format!("± {r} м"));
        format!("{:.5}  {:.5} · {radius}", self.lat_e6 as f64 / 1e6, self.lon_e6 as f64 / 1e6)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirements {
    /// Optional minimum engine versions and an abstract graphics requirement.
    pub edge: u16,
    pub chrome: u16,
    #[serde(default)]
    pub firefox: u16,
    pub texture_2d: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceProfile {
    pub name: String,
    pub rules: BTreeMap<Field, Rule>,
    pub regions: BTreeMap<String, String>,
    pub requirements: Requirements,
}
impl Default for DeviceProfile {
    fn default() -> Self {
        let mut rules = BTreeMap::new();
        for field in [Field::Zone, Field::Region, Field::Date, Field::Time, Field::Numbers] {
            rules.insert(field, Rule::with(Mode::Exit, field));
        }
        Self {
            name: "По выходу VPN".into(), rules, regions: BTreeMap::new(), requirements: Requirements::default()
        }
    }
}
pub fn locale_tag(s: &str) -> bool {
    let mut parts = s.split('-');
    let language = parts.next().unwrap_or_default();
    let mut count = 0;
    (2..=3).contains(&language.len())
        && language.bytes().all(|c| c.is_ascii_alphabetic())
        && parts.all(|part| {
            count += 1;
            matches!(part.len(), 2..=4) && part.bytes().all(|c| c.is_ascii_alphanumeric())
        })
        && count <= 2
}
pub fn known_country(s: &str) -> bool {
    s.len() == 2 && s.bytes().all(|b| b.is_ascii_uppercase()) && crate::country::russian_name(s).is_some()
}
pub fn zone_name(s: &str) -> Option<&str> {
    crate::timezone::windows_name(s).or_else(|| crate::timezone::known_key(s).then_some(s))
}
pub fn locale_choices(country: &str) -> &'static [&'static str] {
    match country {
        "DE" => &["de-DE"],
        "AT" => &["de-AT"],
        "FR" => &["fr-FR"],
        "NL" => &["nl-NL"],
        "IT" => &["it-IT"],
        "PT" => &["pt-PT"],
        "PL" => &["pl-PL"],
        "SE" => &["sv-SE"],
        "RU" => &["ru-RU"],
        "JP" => &["ja-JP"],
        "KR" => &["ko-KR"],
        "GB" => &["en-GB"],
        "US" => &["en-US", "es-US"],
        "CA" => &["en-CA", "fr-CA"],
        "CH" => &["de-CH", "fr-CH", "it-CH", "rm-CH"],
        "BE" => &["nl-BE", "fr-BE", "de-BE"],
        "FI" => &["fi-FI", "sv-FI"],
        "ES" => &["es-ES", "ca-ES", "eu-ES", "gl-ES"],
        "DK" => &["da-DK"],
        "NO" => &["nb-NO", "nn-NO"],
        "IS" => &["is-IS"],
        "IN" => &["hi-IN", "en-IN", "bn-IN", "ta-IN"],
        "SG" => &["en-SG", "zh-SG", "ta-SG", "ms-SG"],
        "UA" => &["uk-UA"],
        "KZ" => &["kk-KZ", "ru-KZ"],
        "AU" => &["en-AU"],
        "BR" => &["pt-BR"],
        "TR" => &["tr-TR"],
        "CZ" => &["cs-CZ"],
        "LV" => &["lv-LV"],
        "LT" => &["lt-LT"],
        "EE" => &["et-EE"],
        "AM" => &["hy-AM"],
        "GE" => &["ka-GE"],
        "BG" => &["bg-BG"],
        "GR" => &["el-GR"],
        "RO" => &["ro-RO"],
        "HU" => &["hu-HU"],
        "IE" => &["en-IE", "ga-IE"],
        "AE" => &["ar-AE", "en-AE"],
        "MX" => &["es-MX"],
        "ZA" => &["en-ZA", "af-ZA", "zu-ZA"],
        "CN" => &["zh-CN"],
        "TW" => &["zh-TW"],
        "HK" => &["zh-HK", "en-HK"],
        "IL" => &["he-IL", "ar-IL"],
        "AR" => &["es-AR"],
        "NZ" => &["en-NZ", "mi-NZ"],
        "BY" => &["be-BY", "ru-BY"],
        _ => &[],
    }
}
pub const MULTILINGUAL: &[&str] =
    &["CA", "CH", "BE", "FI", "US", "ES", "NO", "IN", "SG", "KZ", "IE", "AE", "ZA", "HK", "IL", "NZ", "BY"];
pub fn valid_name(s: &str) -> bool {
    !s.trim().is_empty()
        && s.trim() == s
        && s.chars().count() <= 64
        && s.chars().all(|c| c.is_alphanumeric() || " ._-·()".contains(c))
        && !s.split_whitespace().any(|w| w.len() >= 32 && w.is_ascii())
}
impl DeviceProfile {
    pub fn rule(&self, f: Field) -> Rule {
        self.rules.get(&f).cloned().unwrap_or_default()
    }
    pub fn locale(&self, country: &str) -> Option<&str> {
        if let Some(chosen) = self.regions.get(country) {
            return Some(chosen);
        }
        match locale_choices(country) {
            [tag] => Some(*tag),
            _ => None,
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if !valid_name(&self.name) {
            return Err("Введите короткое имя без ссылок, паролей и служебных символов.".into());
        }
        if self.regions.len() > 64
            || self.regions.iter().any(|(cc, tag)| {
                !known_country(cc) || !locale_tag(tag) || !tag.rsplit('-').next().is_some_and(|ending| ending == cc)
            })
        {
            return Err("Язык должен соответствовать выбранному региону.".into());
        }
        if self.requirements.texture_2d > 65536
            || self.requirements.edge > 1000
            || self.requirements.chrome > 1000
            || self.requirements.firefox > 1000
        {
            return Err("Некорректные требования совместимости.".into());
        }
        for (&field, r) in &self.rules {
            let value = r.value.as_str();
            let valid = field != Field::Network
                && !Field::OBSERVED.contains(&field)
                && field.modes().contains(&r.mode)
                && value.len() <= 96
                && if r.mode == Mode::Manual {
                    r.level == 0
                        && match field {
                            Field::Zone => zone_name(value).is_some(),
                            Field::Region => known_country(value),
                            Field::Location => Point::parse(value).is_some(),
                            Field::Preferred => {
                                !value.is_empty()
                                    && value.split(',').count() <= 8
                                    && value.split(',').all(locale_tag)
                                    && {
                                        let all =
                                            value.split(',').map(str::to_ascii_lowercase).collect::<BTreeSet<_>>();
                                        all.len() == value.split(',').count()
                                    }
                            }
                            _ => locale_tag(value),
                        }
                } else {
                    value.is_empty()
                        && if matches!(r.mode, Mode::Noise | Mode::Round | Mode::Limit) {
                            (1..=3).contains(&r.level)
                        } else {
                            r.level == 0
                        }
                };
            if !valid {
                return Err(format!("Проверьте значение поля «{}».", field.label()));
            }
        }
        Ok(())
    }
    /// Generate only an editable alternative. Choosing it is a separate action.
    pub fn variant(&self, choice: usize) -> Option<Self> {
        let families = [
            ("DE", "de-DE", "Europe/Berlin"),
            ("JP", "ja-JP", "Asia/Tokyo"),
            ("FR", "fr-FR", "Europe/Paris"),
            ("SE", "sv-SE", "Europe/Stockholm"),
            ("GB", "en-GB", "Europe/London"),
            ("NL", "nl-NL", "Europe/Amsterdam"),
        ];
        for i in 0..families.len() {
            let (cc, tag, zone) = families[(choice % families.len() + i) % families.len()];
            let mut next = self.clone();
            for (&f, r) in &mut next.rules {
                if r.pinned || r.mode != Mode::Manual {
                    continue;
                }
                let value = match f {
                    Field::Zone => zone,
                    Field::Region => cc,
                    Field::Date | Field::Time | Field::Numbers => tag,
                    // Languages, exact coordinates, permissions and hardware are never invented.
                    _ => continue,
                };
                if f != Field::Zone || zone_name(&r.value) != zone_name(value) {
                    r.value = value.into();
                }
            }
            if next != *self && next.validate().is_ok() {
                return Some(next);
            }
        }
        None
    }
    pub fn differences(&self, other: &Self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.name != other.name {
            lines.push(format!("Название   {} → {}", self.name, other.name));
        }
        for field in Field::all() {
            let a = self.rule(field);
            let b = other.rule(field);
            if a != b {
                let pin = |v: &Rule| if v.pinned { " · закреплено" } else { "" };
                let detail = if field == Field::Location
                    && a.mode == Mode::Manual
                    && b.mode == Mode::Manual
                    && a.value != b.value
                {
                    " · координаты изменены"
                } else {
                    ""
                };
                lines.push(format!(
                    "{}   {}{} → {}{}{}",
                    field.label(),
                    a.describe(field),
                    pin(&a),
                    b.describe(field),
                    pin(&b),
                    detail
                ));
            }
        }
        let countries = self.regions.keys().chain(other.regions.keys()).collect::<BTreeSet<_>>();
        for cc in countries {
            if self.regions.get(cc) != other.regions.get(cc) {
                let label = |p: &Self| p.regions.get(cc).cloned().unwrap_or_else(|| "не выбран".into());
                lines.push(format!("{cc}   {} → {}", label(self), label(other)));
            }
        }
        if self.requirements != other.requirements {
            let a = &self.requirements;
            let b = &other.requirements;
            for (label, x, y) in [
                ("Минимум Edge", a.edge as u32, b.edge as u32),
                ("Минимум Chrome", a.chrome as u32, b.chrome as u32),
                ("Минимум Firefox", a.firefox as u32, b.firefox as u32),
                ("Порог текстуры 2D", a.texture_2d, b.texture_2d),
            ] {
                if x != y {
                    lines.push(format!("{label}   {x} → {y}"));
                }
            }
        }
        lines
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Activation {
    /// Local comparison, never the hardware identity or a portable capability.
    #[serde(default)]
    pub graphics_compatible: bool,
    pub id: u64,
    pub profile: DeviceProfile,
    /// Local consent. Never transferred in a .zzzfp file.
    pub browser_consent: bool,
}
impl Activation {
    pub fn validate(&self) -> Result<(), String> {
        if self.id == 0 {
            return Err("Не выбран профиль.".into());
        }
        self.profile.validate()
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    pub selected: u64,
    pub enabled: bool,
    pub browser_consent: bool,
    pub entries: BTreeMap<u64, DeviceProfile>,
    next: u64,
}
impl Default for Library {
    fn default() -> Self {
        Self {
            selected: 1,
            enabled: false,
            browser_consent: false,
            entries: BTreeMap::from([(1, DeviceProfile::default())]),
            next: 2,
        }
    }
}
impl Library {
    pub fn active(&self) -> Option<Activation> {
        self.for_adapter(None)
    }
    pub fn for_adapter(&self, maximum: Option<u32>) -> Option<Activation> {
        if !self.enabled {
            return None;
        }
        let required = self.entries.get(&self.selected)?.requirements.texture_2d;
        Some(Activation {
            graphics_compatible: required == 0 || maximum.is_some_and(|n| n >= required),
            id: self.selected,
            profile: self.entries.get(&self.selected)?.clone(),
            browser_consent: self.browser_consent,
        })
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.entries.len() > 64
            || self.enabled && !self.entries.contains_key(&self.selected)
            || self.entries.keys().any(|id| *id == 0 || *id >= self.next)
        {
            return Err("Проверьте список профилей. Можно хранить до 64 профилей.".into());
        }
        for item in self.entries.values() {
            item.validate()?;
        }
        Ok(())
    }
    pub fn add(&mut self, profile: DeviceProfile) -> Result<u64, String> {
        profile.validate()?;
        if self.entries.len() >= 64 {
            return Err("Достигнут предел в 64 профиля.".into());
        }
        let id = self.next;
        self.next = self.next.checked_add(1).ok_or("Недопустимый номер.")?;
        self.entries.insert(id, profile);
        if self.selected == 0 {
            self.selected = id
        }
        Ok(id)
    }
    pub fn remove(&mut self, id: u64) {
        self.entries.remove(&id);
        if self.selected == id {
            self.enabled = false;
            self.selected = self.entries.keys().next().copied().unwrap_or_default();
        }
    }
}

#[cfg(test)]
mod tests;
