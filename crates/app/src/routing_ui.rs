//! One protected routing workflow for the home page, connection menu,
//! settings, diagnostics, tray, and general-purpose import.
use crate::{
    art::{CC, Canvas, Icon, LC},
    audio::Cue,
    controller::{self, Action, View},
    theme::*,
    window::{Popup, Window},
};
use eframe::egui::*;
use std::sync::{
    Arc,
    mpsc::{self, Receiver},
};
use zzzvpn_core::{
    ipc::Phase,
    routing::{self, Card, Format, Installation, Library, Plan, Policy},
};
type Result<T> = std::result::Result<T, String>;
const ROOT: &str = "https://github.com/hydraponique/roscomvpn-routing";

#[derive(Copy, Clone, Default, PartialEq, Debug, Hash)]
enum Page {
    #[default]
    Library,
    Add,
    Catalog,
    Preview,
    Confirm(u64),
}

type ResponseData = Result<Loaded>;
enum Loaded {
    Cards(Vec<Card>),
    Item(Box<Installation>),
}
#[derive(Default)]
pub struct Panel {
    page: Page,
    input: String,
    format: Format,
    cards: Vec<Card>,
    preview: Option<Arc<Installation>>,
    replace: Option<u64>,
    existing: bool,
    expanded: bool,
    counts: [usize; 3],
    conflict: Option<String>,
    changes: Vec<String>,
    receiver: Option<Receiver<ResponseData>>,
    pending: Option<u64>,
    error: Option<String>,
    epoch: u64,
}

pub fn route_label(v: &View) -> String {
    if crate::device_ui::split(v) {
        let coverage = "Раздельная маршрутизация";
        return v
            .status
            .active_routing
            .as_ref()
            .map_or_else(|| coverage.to_owned(), |s| format!("{coverage} · {}", s.label));
    }
    if let Some(s) = v.status.active_routing.as_ref().filter(|_| v.status.phase == Phase::Connected) {
        return s.label.clone();
    }
    if v.status.phase == Phase::Connected {
        return "Штатные правила".into();
    }
    if let Some(item) = v.routing.enabled.and_then(|id| v.routing.get(id)) {
        return format!("При подключении · {}", item.bundle.label());
    }
    "Маршрутизация".into()
}

fn clipboard() -> Result<String> {
    arboard::Clipboard::new().and_then(|mut c| c.get_text()).map_err(|_| "В буфере обмена нет текста.".into())
}
fn select_file() -> Result<Option<String>> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_DONTADDTORECENT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    let mut buffer = vec![0u16; 32768];
    let filters: Vec<u16> =
        "Профили маршрутизации\0*.json;*.deeplink;*.txt\0Все файлы\0*.*\0\0".encode_utf16().collect();
    let mut dlg = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        lpstrFilter: filters.as_ptr(),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT | OFN_EXPLORER,
        ..Default::default()
    };
    // SAFETY: the dialog owns no buffers, both UTF-16 arrays outlive the call.
    if unsafe { GetOpenFileNameW(&mut dlg) } == 0 {
        return Ok(None);
    }
    let end = buffer.iter().position(|u| *u == 0).unwrap_or(buffer.len());
    let file = String::from_utf16_lossy(&buffer[..end]);
    if file.starts_with("\\\\") || file.get(1..3) != Some(":\\") {
        return Err("Выберите локальный файл.".into());
    }
    routing::from_file(std::path::Path::new(&file)).map(Some)
}
fn demo_cards() -> Vec<Card> {
    ["DEFAULT", "WHITELIST", "JSONSUB"]
        .into_iter()
        .flat_map(|name| {
            [Format::Happ, Format::Incy].map(|format| Card {
                format,
                variant: name.into(),
                link: String::new(),
                paired: None,
                update: String::new(),
            })
        })
        .collect()
}
/// No network requests in demo. The snapshot is used only when the user
/// selects a catalog item; arbitrary profiles cannot request dependencies.
fn demo_load(input: &str, card: Option<&Card>) -> Result<Installation> {
    macro_rules! fixture {
        ($folder:literal,$which:expr) => {
            match $which {
                "DEFAULT" => include_str!(concat!("../../core/tests/fixtures/routing/", $folder, "/DEFAULT.JSON")),
                "WHITELIST" => include_str!(concat!("../../core/tests/fixtures/routing/", $folder, "/WHITELIST.JSON")),
                _ => include_str!(concat!("../../core/tests/fixtures/routing/", $folder, "/JSONSUB.JSON")),
            }
        };
    }
    let body = if let Some(c) = card {
        if c.format == Format::Happ {
            fixture!("HAPP", c.variant.as_str())
        } else {
            fixture!("INCY", c.variant.as_str())
        }
    } else {
        input
    };
    let (_, happ) = routing::decode(fixture!("HAPP", "DEFAULT"), Format::Happ)?;
    let (_, incy) = routing::decode(fixture!("INCY", "DEFAULT"), Format::Incy)?;
    let mut it = routing::load_with(body, None, |url, _| {
        Ok(if url == happ.geoip {
            include_bytes!("../../core/tests/fixtures/routing/HAPP/geoip.dat").to_vec()
        } else if url == incy.geoip {
            include_bytes!("../../core/tests/fixtures/routing/INCY/geoip.dat").to_vec()
        } else if url == happ.geosite || url == incy.geosite {
            include_bytes!("../../core/tests/fixtures/routing/HAPP/geosite.dat").to_vec()
        } else {
            return Err("В демо доступны локальные данные и встроенный срез.".into());
        })
    })?;
    if let Some(c) = card {
        it.bundle.format = c.format;
        it.bundle.variant = c.variant.clone();
    }
    Ok(it)
}
fn paragraph(d: &Canvas, y: &mut f32, w: f32, text: impl Into<String>, size: f32, ink: Ink) {
    let g = d.p.layout(text.into(), FontId::proportional(size * d.k * d.font), ink, w * d.k);
    let height = g.size().y / d.k;
    d.p.galley(d.xy(0., *y), g, ink);
    *y += height + 9.;
}
fn source_name(it: &Installation, demo: bool) -> String {
    if demo && it.bundle.variant != "Профиль" {
        "Демо · срез 77dacea2".into()
    } else if it.source.as_ref().is_some_and(|s| s.starts_with("https://raw.githubusercontent.com/")) {
        "GitHub".into()
    } else {
        it.origin()
    }
}
fn safe_rule(s: &str) -> String {
    if s.contains("://") || s.contains('@') || s.contains("token=") || s.contains("password=") {
        "Закрытая запись".into()
    } else {
        s.into()
    }
}
impl Panel {
    fn go(&mut self, page: Page) {
        self.page = page;
        self.epoch = self.epoch.wrapping_add(1);
        self.error = None;
        self.receiver = None;
        self.expanded = false;
    }
    fn clear(&mut self) {
        *self = Self::default();
    }
    fn dispatch(&mut self, v: &View, demo: bool, card: Option<Card>, ctx: Context) {
        if self.receiver.is_some() {
            return;
        }
        let input = self.input.trim().to_owned();
        if input.len() > routing::MAX_DOCUMENT {
            self.error = Some("Максимальный размер — 256 КБ.".into());
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        self.error = None;
        let transport = controller::subscription_port(&v.status);
        std::thread::spawn(move || {
            let fetch = || -> ResponseData {
                if card.is_none() && routing::repository(&input).is_some() {
                    if demo && routing::repository(&input) != routing::repository(ROOT) {
                        return Err("В демо доступен только контрольный каталог.".into());
                    }
                    return Ok(Loaded::Cards(if demo {
                        demo_cards()
                    } else {
                        routing::fetch_catalog(&input, transport?)?
                    }));
                }
                let item = if demo {
                    demo_load(&input, card.as_ref())?
                } else {
                    routing::load_with(&input, card.as_ref(), |url, max| routing::fetch(url, transport?, max))?
                };
                Plan::compile(&item.bundle, Policy { allow_lan: true, kill_switch: false })?;
                Ok(Loaded::Item(Box::new(item)))
            };
            let _ = tx.send(fetch());
            ctx.request_repaint();
        });
    }
    fn preview(&mut self, it: Installation, v: &View, existing: bool) {
        self.go(Page::Preview);
        self.changes.clear();
        self.existing = existing;
        if !existing && self.replace.is_none() {
            self.replace = v
                .routing
                .profiles
                .iter()
                .find(|old| {
                    old.bundle.format == it.bundle.format
                        && (old.source.is_some() && old.source == it.source
                            || old.source.is_none() && it.source.is_none() && old.bundle == it.bundle)
                })
                .map(|old| old.id);
        }
        if !existing && let Some(old) = self.replace.and_then(|id| v.routing.get(id)) {
            self.changes = old.bundle.model.difference(&it.bundle.model);
            if it.bundle.data != old.bundle.data {
                self.changes.push("Изменилось содержимое баз".into())
            }
            if self.changes.is_empty() {
                self.changes.push("Состав правил, баз и DNS не изменился".into())
            }
        }
        let open = Policy { allow_lan: true, kill_switch: false };
        self.counts = Plan::compile(&it.bundle, open).map_or([0; 3], |p| p.counts());
        self.conflict =
            Plan::compile(&it.bundle, Policy { allow_lan: v.bypass_lan, kill_switch: v.status.protection.enabled() })
                .err();
        self.preview = Some(Arc::new(it));
    }
    fn poll(&mut self, v: &View) {
        if let Some((id, result)) = &v.route_result
            && self.pending == Some(*id)
        {
            self.pending = None;
            match result {
                Ok(()) => self.clear(),
                Err(e) => self.error = Some(e.clone()),
            }
        }
        let Some(rx) = &self.receiver else { return };
        let result = match rx.try_recv() {
            Ok(resp) => resp,
            Err(mpsc::TryRecvError::Disconnected) => Err("Проверка прервана.".into()),
            _ => return,
        };
        self.receiver = None;
        match result {
            Ok(Loaded::Cards(cards)) => {
                self.format = cards.first().map_or(Format::Happ, |c| c.format);
                self.cards = cards;
                self.go(Page::Catalog);
            }
            Ok(Loaded::Item(it)) => self.preview(*it, v, false),
            Err(e) => self.error = Some(e),
        }
    }

    fn send(&mut self, w: &mut Window, next: Library) {
        if self.pending.is_some() {
            return;
        }
        w.import_id = w.import_id.wrapping_add(1).max(1);
        self.pending = Some(w.import_id);
        self.error = None;
        w.send(Action::Routing(w.import_id, Box::new(next)));
        w.audio.play(Cue::Pick);
    }
    fn commit(&mut self, w: &mut Window, v: &View, enable: bool) {
        let Some(item) = self.preview.as_deref() else { return };
        let mut next = (*v.routing).clone();
        let id = if self.existing {
            item.id
        } else {
            match next.install(item.clone(), self.replace) {
                Ok(id) => id,
                Err(e) => {
                    self.error = Some(e);
                    return;
                }
            }
        };
        if enable {
            next.enabled = Some(id)
        }
        if next.enabled == Some(id)
            && let Some(reason) = &self.conflict
        {
            self.error = Some(reason.clone());
            return;
        }
        self.send(w, next);
    }
    fn load_entry(&mut self, w: &mut Window, v: &View, ui: &Ui, entry: &Installation) {
        self.replace = Some(entry.id);
        self.go(Page::Add);
        self.input = entry.source.clone().unwrap_or_default();
        if entry.source.is_some() {
            self.dispatch(v, w.demo, None, ui.ctx().clone());
        }
    }
    fn library(&mut self, w: &mut Window, ui: &Ui, d: &Canvas, v: &View, width: f32) -> f32 {
        let mut y = 4.;
        if w.button(ui, d, "add-profile", d.rect(0., y, width, 44.), "+   Установить профиль", true) {
            self.replace = None;
            self.input.clear();
            self.go(Page::Add);
        }
        y += 61.;
        let label = if let Some(live) = &v.status.active_routing {
            format!("Действует · {}", live.label)
        } else if v.status.phase == Phase::Connected {
            "Действуют штатные правила ZZZvpn".into()
        } else if v.routing.enabled.is_some() {
            route_label(v)
        } else {
            "Штатные правила ZZZvpn".into()
        };
        paragraph(d, &mut y, width, label, 15., d.c.text);
        if v.routing.profiles.is_empty() {
            paragraph(
                d,
                &mut y,
                width,
                "Добавьте ссылку, файл или JSON. Перед установкой можно проверить, что пойдёт через VPN, напрямую и под блокировку.",
                15.,
                d.c.muted,
            );
            if w.button(ui, d, "catalog-direct", d.rect(0., y + 12., width, 43.), "RoscomVPN   /   Happ и INCY", false)
            {
                self.replace = None;
                self.input = ROOT.into();
                self.dispatch(v, w.demo, None, ui.ctx().clone());
            }
            y += 75.;
        }
        for item in &v.routing.profiles {
            let current = v.routing.enabled == Some(item.id);
            let active = v.status.active_routing.as_ref().is_some_and(|s| s.id == item.id);
            let two = width < 530.;
            let h = if two { 159. } else { 113. };
            d.plate(d.rect(0., y, width, h), 16., d.c.raised, 3.);
            let mut a = d.shift(12., y);
            a.font = a.font.min(1.05);
            let width = width - 24.;
            let name = format!("{} · {}", item.bundle.format.label(), item.bundle.model.name);
            w.marquee(ui, &a, ("routing-item", item.id), (1., 21., width), &name, 16.3, d.c.text, true, false);
            let note = if active {
                "Действует"
            } else if current {
                "При подключении"
            } else {
                "Установлен"
            };
            let summary = format!("{}  ·  {}  ·  {note}", source_name(item, w.demo), item.bundle.variant);
            w.marquee(
                ui,
                &a,
                ("routing-summary", item.id),
                (1., 44., width),
                &summary,
                12.6,
                if current { d.c.accent } else { d.c.muted },
                true,
                false,
            );
            let n = if two { 2 } else { 4 };
            let step = (width + 7.) / n as f32;
            for (i, title) in [
                "Правила",
                if current { "Отключить" } else { "Включить" },
                if item.source.is_some() { "Обновить" } else { "Заменить" },
                "Удалить",
            ]
            .into_iter()
            .enumerate()
            {
                if w.button(
                    ui,
                    &a,
                    ("profile", item.id, i),
                    a.rect((i % n) as f32 * step, 63. + (i / n) as f32 * 44., step - 7., 36.),
                    title,
                    i == 1 && !current,
                ) {
                    match i {
                        0 => {
                            self.replace = None;
                            self.preview(item.clone(), v, true);
                        }
                        1 if current => {
                            let mut next = (*v.routing).clone();
                            next.enabled = None;
                            self.send(w, next);
                        }
                        1 => {
                            self.replace = None;
                            self.preview(item.clone(), v, true);
                        }
                        2 => self.load_entry(w, v, ui, item),
                        _ => self.go(Page::Confirm(item.id)),
                    }
                }
            }
            y += h + 13.;
        }
        paragraph(
            d,
            &mut y,
            width,
            "В прокси правила действуют для программ с системным прокси. TUN перехватывает трафик компьютера с учётом правил LAN. После смены правил открытые соединения создаются заново.",
            13.5,
            d.c.muted,
        );
        y
    }
    fn add(&mut self, w: &mut Window, ui: &mut Ui, d: &Canvas, v: &View, width: f32) -> f32 {
        let mut y = 3.;
        paragraph(
            d,
            &mut y,
            width,
            "Вставьте ссылку на репозиторий или файл, HTTPS-адрес, JSON либо ссылку маршрутизации Happ или INCY.",
            15.,
            d.c.text,
        );
        let field = d.rect(0., y + 5., width, 108.);
        d.fill(field, 15., d.c.raised);
        let bounds = field.shrink(11. * d.k);
        let mut area = ui.new_child(UiBuilder::new().id_salt("routing-source").max_rect(bounds));
        area.set_clip_rect(bounds.intersect(ui.clip_rect()));
        let edit = ScrollArea::vertical()
            .id_salt("route-field")
            .auto_shrink(false)
            .show(&mut area, |ui| {
                ui.add(
                    TextEdit::multiline(&mut self.input)
                        .password(true)
                        .desired_width(ui.available_width())
                        .id(Id::unique("routing-secret"))
                        .font(FontId::proportional(15. * d.k))
                        .frame(Frame::NONE)
                        .hint_text("Ссылка или JSON скрыты при вводе"),
                )
            })
            .inner;
        crate::edit::feedback(&mut w.audio, &edit);
        if edit.changed() {
            self.error = None;
        }
        y += 124.;
        let half = (width - 12.) / 2.;
        if w.button(ui, d, "paste-routing", d.rect(0., y, half, 39.), "Из буфера", false) {
            match clipboard() {
                Ok(data) => {
                    self.input = data;
                    self.error = None;
                    w.audio.play(Cue::Typing);
                }
                Err(e) => self.error = Some(e),
            }
        }
        if w.button(ui, d, "file-routing", d.rect(half + 12., y, half, 39.), "Из файла", false) {
            match select_file() {
                Ok(Some(data)) => {
                    self.input = data;
                    self.error = None;
                }
                Ok(None) => (),
                Err(e) => self.error = Some(e),
            }
        }
        y += 53.;
        if w.button(ui, d, "roscom", d.rect(0., y, width, 40.), "Каталог RoscomVPN", false) {
            self.input = ROOT.into();
            self.dispatch(v, w.demo, None, ui.ctx().clone());
        }
        y += 57.;
        if w.button(ui, d, "route-parse", d.rect(0., y, width, 44.), "Проверить и посмотреть", true)
            || ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter))
        {
            self.dispatch(v, w.demo, None, ui.ctx().clone());
        }
        y += 63.;
        paragraph(
            d,
            &mut y,
            width,
            "Установка потребует подтверждения. Проверка загрузит указанные в профиле базы по HTTPS. Подписки и выбор серверов останутся прежними.",
            13.5,
            d.c.muted,
        );
        y
    }
    fn catalog(&mut self, w: &mut Window, ui: &Ui, d: &Canvas, v: &View, width: f32) -> f32 {
        let mut y = 5.;
        let half = (width - 12.) / 2.;
        for (i, f) in [Format::Happ, Format::Incy].into_iter().enumerate() {
            if w.button(
                ui,
                d,
                ("route-format", i),
                d.rect(i as f32 * (half + 12.), y, half, 42.),
                f.label(),
                self.format == f,
            ) {
                self.format = f;
                w.audio.play(Cue::Tab)
            }
        }
        y += 66.;
        paragraph(
            d,
            &mut y,
            width,
            if w.demo {
                "Демонстрационный каталог · 77dacea2"
            } else {
                "GitHub · выберите вариант"
            },
            15.,
            d.c.muted,
        );
        let mut pick = None;
        for (i, card) in self.cards.iter().enumerate().filter(|(_, c)| c.format == self.format) {
            let t = w.hit(ui, d, ("card", i), d.rect(0., y, width, 68.), crate::physics::Kind::Card, &card.variant);
            if width > 340. {
                w.accents.card(d, t.rect, 17., if t.over() { YELLOW } else { d.c.raised }, 3.)
            } else {
                d.plate_surface(t.rect, 17., if t.over() { YELLOW } else { d.c.raised }, 3.)
            }
            let ink = if t.over() { BLACK } else { d.c.text };
            w.marquee(
                ui,
                d,
                ("variant", i),
                (17., y + 22., width - 74.),
                &card.variant,
                17.,
                ink,
                t.over(),
                t.res.has_focus(),
            );
            d.label(
                17.,
                y + 47.,
                if w.demo || card.paired.is_some() {
                    "JSON и ссылка · один профиль"
                } else {
                    "Файл маршрутизации"
                },
                13.,
                if t.over() { BLACK } else { d.c.muted },
                LC,
            );
            d.icon(Icon::Arrow, width - 28., y + 33., 18., ink, 0.);
            if t.clicked() {
                pick = Some(card.clone());
            }
            y += 82.;
        }
        if let Some(item) = pick {
            self.dispatch(v, w.demo, Some(item), ui.ctx().clone());
        }
        if y < 140. {
            paragraph(d, &mut y, width, "В этой папке нет вариантов.", 15., d.c.muted);
        }
        y
    }
    fn details(&mut self, w: &mut Window, ui: &Ui, d: &Canvas, v: &View, width: f32) -> f32 {
        let Some(it) = self.preview.clone() else { return 0. };
        let m = &it.bundle.model;
        let mut y = 5.;
        let c = d.c;
        let header = format!("{}   /   {}", it.bundle.format.label(), it.bundle.variant);
        w.marquee(ui, d, "profile-title", (0., y + 11., width), &header, 19., c.text, true, false);
        y += 32.;
        let date = m.last_updated.parse().ok().map_or_else(|| "без даты".into(), |t| crate::groups::local(t, true));
        paragraph(d, &mut y, width, format!("{}  ·  {}  ·  {date}", m.name, source_name(&it, w.demo)), 14., c.muted);
        let cols = if width < 490. { 1 } else { 3 };
        let size = (width + 10.) / cols as f32;
        let height = if cols == 1 { 39. } else { 62. };
        for (i, (caption, n)) in ["Напрямую", "Через VPN", "Блокировать"].into_iter().zip(self.counts).enumerate()
        {
            let x = (i % cols) as f32 * size;
            let top = y + (i / cols) as f32 * (height + 7.);
            let color = match i {
                0 => {
                    if c.light {
                        BLACK
                    } else {
                        YELLOW
                    }
                }
                1 => c.green,
                _ => c.warning,
            };
            d.fill(d.rect(x, top, size - 10., height), 13., c.raised);
            d.label(x + 13., top + 19., caption, 13.4, c.text, LC);
            d.title(
                if cols == 1 { width - 14. } else { x + 13. },
                top + if cols == 1 { 19. } else { 43. },
                n,
                17.,
                color,
                if cols == 1 { crate::art::RC } else { LC },
            );
        }
        y += (height + 7.) * (3 / cols) as f32 + 3.;
        if m.has_direct() {
            paragraph(d, &mut y, width, "Этот трафик пойдёт вне VPN", 14.6, c.warning);
        }
        let rest = if m.empty_rules() && m.global_proxy {
            "Правила подключения сохраняются. Меняются только DNS и базы."
        } else if m.global_proxy {
            "Остальной трафик через VPN"
        } else {
            "Остальной трафик напрямую"
        };
        paragraph(d, &mut y, width, format!("{rest}  ·  {}", m.route_order), 13.5, c.text);
        let dns =
            |local| m.resolver(local).ok().flatten().map_or_else(|| "штатный".into(), |(_, ip)| format!("DoH {ip}"));
        paragraph(
            d,
            &mut y,
            width,
            format!("DNS через VPN  ·  {}   /   для прямых правил  ·  {}", dns(false), dns(true)),
            13.,
            c.muted,
        );
        let db = |addr: &str| {
            if addr.is_empty() {
                return "не требуется".into();
            }
            routing::public_url(addr).ok().map_or_else(
                || "недоступна".into(),
                |u| {
                    let host = u.host_str().unwrap_or_default();
                    if let Some(tag) = u
                        .path()
                        .split_once('@')
                        .and_then(|(_, part)| part.split('/').next())
                        .filter(|v| v.bytes().all(|c| c.is_ascii_digit()) && v.len() <= 16)
                    {
                        format!("{host} · {tag}")
                    } else {
                        format!("{host} · снимок")
                    }
                },
            )
        };
        paragraph(d, &mut y, width, format!("GeoIP  {}   /   GeoSite  {}", db(&m.geoip), db(&m.geosite)), 13., c.muted);
        for change in &self.changes {
            paragraph(d, &mut y, width, change.clone(), 13.5, c.text);
        }
        if let Some(conflict) = &self.conflict {
            paragraph(d, &mut y, width, conflict.clone(), 14., c.warning);
        }
        let description = if v.mode == zzzvpn_core::config::Mode::Tun {
            "TUN · трафик компьютера с учётом LAN"
        } else {
            "Прокси · приложения с системным прокси"
        };
        paragraph(d, &mut y, width, description, 13., c.muted);
        if w.button(
            ui,
            d,
            "rules-more",
            d.rect(0., y, width, 37.),
            if self.expanded { "Свернуть правила" } else { "Показать правила и DNS" },
            false,
        ) {
            self.expanded = !self.expanded;
        }
        y += 48.;
        if self.expanded {
            for (label, list) in m.lists() {
                let rules = if list.is_empty() {
                    "нет".into()
                } else {
                    list.iter().map(|s| safe_rule(s)).collect::<Vec<_>>().join("  ·  ")
                };
                paragraph(d, &mut y, width, label, 14.4, c.text);
                paragraph(d, &mut y, width, rules, 13., c.muted);
            }
            paragraph(
                d,
                &mut y,
                width,
                format!(
                    "{}  ·  FakeDNS {}  ·  Базы по частям {}",
                    m.domain_strategy,
                    if m.fake_dns { "вкл." } else { "выкл." },
                    if m.use_chunk_files { "да" } else { "нет" }
                ),
                13.5,
                c.text,
            );
            for (host, ip) in &m.dns_hosts {
                paragraph(d, &mut y, width, format!("{host} → {ip}"), 13., c.muted);
            }
        }
        if v.status.phase == Phase::Connected {
            paragraph(
                d,
                &mut y,
                width,
                "При смене правил приложения заново откроют соединения. Выбранные серверы сохранятся.",
                13.,
                c.muted,
            );
        } else {
            paragraph(d, &mut y, width, "Включённый профиль применится при следующем подключении.", 13., c.muted);
        }
        let updating_active = self.replace.is_some() && self.replace == v.routing.enabled;
        if self.existing {
            let on = v.routing.enabled == Some(it.id);
            if w.button(
                ui,
                d,
                "activate",
                d.rect(0., y, width, 43.),
                if on { "Отключить профиль" } else { "Включить профиль" },
                true,
            ) {
                if on {
                    let mut next = (*v.routing).clone();
                    next.enabled = None;
                    self.send(w, next)
                } else {
                    self.commit(w, v, true)
                }
            }
        } else if updating_active {
            if w.button(ui, d, "replace-active", d.rect(0., y, width, 43.), "Обновить и применить", true)
            {
                self.commit(w, v, true)
            }
        } else {
            let stack = width < 490.;
            let first = if stack { width } else { width * 0.39 };
            if w.button(
                ui,
                d,
                "install-only",
                d.rect(0., y, first, 43.),
                if self.replace.is_some() { "Обновить" } else { "Установить" },
                false,
            ) {
                self.commit(w, v, false)
            }
            if stack {
                y += 52.;
            }
            let x = if stack { 0. } else { first + 12. };
            if w.button(
                ui,
                d,
                "install-active",
                d.rect(x, y, width - x, 43.),
                if self.replace.is_some() {
                    "Обновить и включить"
                } else {
                    "Установить и включить"
                },
                true,
            ) {
                self.commit(w, v, true);
            }
        }
        y + 56.
    }
    fn confirm(&mut self, w: &mut Window, ui: &Ui, d: &Canvas, v: &View, width: f32, id: u64) -> f32 {
        let mut y = 8.;
        if let Some(item) = v.routing.get(id) {
            paragraph(d, &mut y, width, item.bundle.label(), 18., d.c.text);
            paragraph(
                d,
                &mut y,
                width,
                if v.routing.enabled == Some(id) {
                    "Активный профиль будет удалён. Вернутся штатные правила ZZZvpn, а приложения заново откроют соединения."
                } else {
                    "Будет удалена только копия профиля ZZZvpn. Исходный файл останется на месте."
                },
                15.,
                d.c.text,
            );
            if w.danger_button(ui, d, "delete-profile", d.rect(0., y + 10., width, 44.), "Удалить профиль", true)
            {
                let mut next = (*v.routing).clone();
                if next.remove(id, true).is_ok() {
                    self.send(w, next);
                }
            }
            y += 68.;
        }
        if w.button(ui, d, "no-remove", d.rect(0., y, width, 41.), "Отмена", false) {
            self.go(Page::Library)
        }
        y + 55.
    }
    fn draw(&mut self, w: &mut Window, ui: &mut Ui, d: &Canvas, v: &View, screen: Rect) {
        self.poll(v);
        let span = (screen.width() / d.k - 24.).min(742.);
        let h = (screen.height() / d.k - 42.).min(if span < 500. { 840. } else { 608. });
        let shift = if w.settings.reduced { 0. } else { (1. - (w.pop_age * 4.4).min(1.)).powi(3) * -40. };
        let a =
            Canvas { o: screen.center() - vec2(span / 2., h / 2. - shift) * d.k, font: d.font.min(1.13), ..d.clone() };
        let rect = a.rect(0., 0., span, h);
        let c = d.c;
        d.fill(screen, 0., alpha(BLACK, 0.68));
        a.plate(rect, 24., c.plate, 8.);
        let title = match self.page {
            Page::Library => "Маршрутизация",
            Page::Add => "Установить профиль",
            Page::Catalog => "RoscomVPN",
            Page::Preview => "Проверка профиля",
            Page::Confirm(_) => "Удаление профиля",
        };
        if self.page != Page::Library {
            if w.button(ui, &a, "route-back", a.rect(14., 13., 52., 39.), "‹", false) {
                self.go(if self.page == Page::Preview && !self.cards.is_empty() && !self.existing {
                    Page::Catalog
                } else {
                    Page::Library
                });
                return;
            }
        } else {
            a.stripes(21., 24., 3, 15., if c.light { BLACK } else { YELLOW });
        }
        a.title(77., 33., title, if span < 475. { 16.8 } else { 22. }, c.text, LC);
        if w.icon_button(ui, &a, "routing-close", a.rect(span - 53., 14., 37., 37.), Icon::Close, "Закрыть") {
            self.clear();
            w.dismiss();
            return;
        }
        let busy = self.pending.is_some() || self.receiver.is_some();
        let bottom = if busy || self.error.is_some() { 80. } else { 14. };
        let gutter = if span < 500. { 18. } else { 31. };
        let bounds = a.rect(gutter, 67., span - 2. * gutter, h - 67. - bottom);
        let mut front = ui.new_child(UiBuilder::new().id_salt(("routing", self.epoch)).max_rect(bounds));
        front.set_clip_rect(bounds);
        if busy {
            front.disable();
        }
        ScrollArea::vertical().id_salt(("profiles", self.page, self.epoch)).auto_shrink(false).show(&mut front, |ui| {
            let d = Canvas { o: ui.max_rect().min, p: a.p.with_clip_rect(ui.clip_rect()), ..a.clone() };
            let width = (bounds.width() / d.k - 14.).max(180.);
            let height = match self.page {
                Page::Add => self.add(w, ui, &d, v, width),
                Page::Library => self.library(w, ui, &d, v, width),
                Page::Catalog => self.catalog(w, ui, &d, v, width),
                Page::Preview => self.details(w, ui, &d, v, width),
                Page::Confirm(id) => self.confirm(w, ui, &d, v, width, id),
            };
            ui.set_height((height + 10.) * d.k);
        });
        if busy {
            a.label(
                span * 0.5,
                h - 41.,
                if self.pending.is_some() {
                    "Ожидание подтверждения…"
                } else {
                    "Проверка источника и баз…"
                },
                14.,
                c.text,
                CC,
            );
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
        } else if let Some(error) = &self.error {
            a.wrap(gutter, h - 71., span - 2. * gutter, error, 13.2, c.warning);
        }
    }
}

impl Window {
    pub fn routing_dialog(&mut self, ui: &mut Ui, d: &Canvas, v: &View, screen: Rect) {
        let mut panel = std::mem::take(&mut self.routing);
        panel.draw(self, ui, d, v, screen);
        if self.popup == Some(Popup::Routing) {
            self.routing = panel;
        }
    }
    pub fn route_shortcut(&mut self, ui: &Ui, d: &Canvas, v: &View, r: Rect) {
        let t = self.hit(ui, d, "route-shortcut", r, crate::physics::Kind::Nav, "Маршрутизация");
        let p = Canvas { o: t.rect.left_center(), ..d.clone() };
        let width = t.rect.width() / d.k;
        let color = if t.over() {
            BLACK
        } else if v.status.active_routing.is_some() {
            d.c.accent
        } else {
            d.c.text
        };
        p.fill(t.rect, 16., if t.over() { YELLOW } else { d.c.plate });
        p.icon(Icon::Chain, 18., 0., 16., color, t.pose.angle);
        let available = width - 47.;
        if crate::device_ui::split(v) {
            let ink = if t.over() || d.c.light { BLACK } else { d.c.text };
            if let Some(route) = &v.status.active_routing {
                self.marquee(
                    ui,
                    &p,
                    "active-profile",
                    (36., -7.5, available),
                    &route.label,
                    12.3 / d.font.max(1.),
                    ink,
                    true,
                    t.res.has_focus(),
                );
                let label = "Раздельная маршрутизация";
                let measured = p.p.layout_no_wrap(label.into(), FontId::proportional(11.7 * p.k), ink).size().x;
                let fit = (available * p.k / (measured + 3. * p.k)).min(1.) * 11.7;
                p.label(36., 7.6, label, fit / d.font, ink, LC);
            } else {
                let size = 12.4 / d.font.max(1.);
                p.label(36., -7.6, "Раздельная", size, ink, LC);
                p.label(36., 7.6, "маршрутизация", size, ink, LC);
            }
        } else {
            self.marquee(
                ui,
                &p,
                "active-profile",
                (36., 0., available),
                &route_label(v),
                12.8,
                color,
                true,
                t.res.has_focus(),
            );
        }
        self.tooltip(&t, format!("Маршрутизация\n{}", route_label(v)));
        if t.clicked() {
            self.open(Popup::Routing);
        }
    }
    pub fn offer_routing(&mut self) {
        let data = std::mem::take(&mut self.input);
        self.open(Popup::Routing);
        self.routing.clear();
        self.routing.input = data;
        self.routing.go(Page::Add);
    }
    pub fn submit_import(&mut self, from_clipboard: bool) {
        if from_clipboard {
            match clipboard() {
                Ok(data) => {
                    self.input = data;
                    self.audio.play(Cue::Typing);
                }
                Err(e) => {
                    self.import_error = Some(e);
                    return;
                }
            }
        }
        if routing::looks_like(&self.input) {
            self.offer_routing();
            return;
        }
        self.import_id = self.import_id.wrapping_add(1);
        let ticket = self.import_id;
        self.import_error = None;
        self.pending_import = Some(ticket);
        self.send(Action::Add(self.input.clone(), self.directory.client, ticket));
    }
}
