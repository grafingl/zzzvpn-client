//! One protected routing workflow for the home page, connection menu,
//! settings, diagnostics, tray, and general-purpose import.
use crate::{
    art::{Canvas, Icon, LC},
    audio::Cue,
    controller::{self, Action, View},
    pages::Section,
    theme::*,
    window::Window,
};
use eframe::egui::*;
use std::sync::{
    Arc,
    mpsc::{self, Receiver},
};
use zzzvpn_core::{
    ipc::{KillSwitch, Phase, Protection},
    routing::{self, Card, Format, Installation, Library, Plan, Policy},
};
mod applications;
type Result<T> = std::result::Result<T, String>;
const ROOT: &str = "https://github.com/hydraponique/roscomvpn-routing";

#[derive(Copy, Clone, Default, PartialEq, Debug, Hash)]
enum Page {
    #[default]
    Library,
    Applications,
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
    apps: applications::AppList,
    input: String,
    format: Format,
    cards: Vec<Card>,
    preview: Option<Arc<Installation>>,
    replace: Option<u64>,
    existing: bool,
    expanded: bool,
    counts: [usize; 3],
    conflict: Option<String>,
    policy: Option<Policy>,
    changes: Vec<String>,
    receiver: Option<Receiver<ResponseData>>,
    pending: Option<u64>,
    error: Option<String>,
    epoch: u64,
}

pub fn route_label(v: &View) -> String {
    if v.status.protection == Protection::DirectOnly
        && let Some(s) = &v.status.direct_access
    {
        return format!("Только прямые правила · {}", s.label);
    }
    if v.split() {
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
    if v.routing.enabled_apps() > 0 {
        return format!("При подключении · Приложения ({})", v.routing.enabled_apps());
    }
    "Маршрутизация".into()
}

fn clipboard() -> Result<String> {
    arboard::Clipboard::new().and_then(|mut c| c.get_text()).map_err(|_| "В буфере обмена нет текста.".into())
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
fn source_name(it: &Installation) -> String {
    if crate::OFFLINE && it.bundle.variant != "Профиль" {
        "Демо · срез 77dacea2".into()
    } else if it.source.as_ref().is_some_and(|s| s.starts_with("https://raw.githubusercontent.com/")) {
        "GitHub".into()
    } else {
        it.origin()
    }
}
fn profile_heading(it: &Installation, preview: bool) -> (String, &str) {
    let b = &it.bundle;
    if it.source.is_none() && b.format == Format::Compatible {
        (b.model.name.clone(), "Happ / INCY")
    } else if preview {
        (format!("{}   /   {}", b.format.label(), b.variant), &b.model.name)
    } else {
        (b.label(), &b.variant)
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
        use zeroize::Zeroize;
        self.input.zeroize();
        let epoch = self.epoch.wrapping_add(1);
        *self = Self { epoch, ..Default::default() };
    }
    pub fn close_editor(&mut self) {
        // Dropping a preview cancels its receiver. A change already sent to
        // the controller still needs its acknowledgement on the next visit.
        let pending = self.pending.take();
        self.clear();
        self.pending = pending;
    }
    pub fn editing(&self) -> bool {
        self.page == Page::Add
    }
    pub fn back(&mut self) -> bool {
        if self.page == Page::Library || self.pending.is_some() {
            return false;
        }
        if self.page == Page::Preview && !self.cards.is_empty() && !self.existing {
            self.go(Page::Catalog);
            self.preview = None;
        } else {
            self.clear();
        }
        true
    }
    fn dispatch(&mut self, v: &View, card: Option<Card>, ctx: Context) {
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
        let transport = controller::subscription_port(&v.status).map_err(|reason| {
            if v.status.phase == Phase::Disconnected && v.status.protection.enabled() {
                "Для загрузки профиля или баз при включённом Kill Switch подключите VPN и повторите проверку."
            } else {
                reason
            }
        });
        std::thread::spawn(move || {
            let fetch = || -> ResponseData {
                if card.is_none() && routing::repository(&input).is_some() {
                    if crate::OFFLINE && routing::repository(&input) != routing::repository(ROOT) {
                        return Err("В демо доступен только контрольный каталог.".into());
                    }
                    return Ok(Loaded::Cards(if crate::OFFLINE {
                        demo_cards()
                    } else {
                        routing::fetch_catalog(&input, transport?)?
                    }));
                }
                let item = if crate::OFFLINE {
                    demo_load(&input, card.as_ref())?
                } else {
                    routing::load_with(&input, card.as_ref(), |url, max| routing::fetch(url, transport?, max))?
                };
                Plan::compile(&item.bundle, KillSwitch::Off.routing_policy(true))?;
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
        let open = KillSwitch::Off.routing_policy(true);
        self.counts = Plan::compile(&it.bundle, open).map_or([0; 3], |p| p.counts());
        self.preview = Some(Arc::new(it));
        self.policy = None;
        self.check_policy(v);
    }
    fn check_policy(&mut self, v: &View) {
        let policy = v.status.protection.mode().unwrap_or(KillSwitch::Strict).routing_policy(v.bypass_lan);
        if self.policy != Some(policy)
            && let Some(item) = self.preview.as_ref()
        {
            if self.error == self.conflict {
                self.error = None;
            }
            self.conflict = policy.check(&item.bundle.model).err();
            self.policy = Some(policy);
        }
    }
    fn poll(&mut self, v: &View) {
        if self.page == Page::Preview {
            self.check_policy(v);
        }
        if let Some((id, result)) = &v.route_result
            && self.pending == Some(*id)
        {
            self.pending = None;
            match result {
                Ok(()) if self.page == Page::Applications => {
                    self.error = None;
                }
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
    fn load_entry(&mut self, v: &View, ui: &Ui, entry: &Installation) {
        self.replace = Some(entry.id);
        self.go(Page::Add);
        self.input = entry.source.clone().unwrap_or_default();
        if entry.source.is_some() {
            self.dispatch(v, None, ui.ctx().clone());
        }
    }
    fn library(&mut self, w: &mut Window, ui: &Ui, d: &Canvas, v: &View, width: f32) -> f32 {
        let mut y = 4.;
        if self.application_entry(w, ui, d, v, width, y) {
            self.go(Page::Applications);
        }
        y += 67.;
        if w.action_button(ui, d, "add-profile", d.rect(0., y, width, 44.), Icon::Plus, "Установить профиль", true)
        {
            self.replace = None;
            self.input.clear();
            self.go(Page::Add);
        }
        y += 61.;
        let label = if let Some(live) = &v.status.active_routing {
            format!("Действует · {}", live.label)
        } else if v.status.phase == Phase::Connected {
            "Действуют штатные правила ZZZvpn".into()
        } else if v.routing.enabled.is_some() || v.routing.enabled_apps() > 0 {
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
                self.dispatch(v, None, ui.ctx().clone());
            }
            y += 75.;
        }
        for item in &v.routing.profiles {
            let current = v.routing.enabled == Some(item.id);
            let active = v.status.active_routing.as_ref().is_some_and(|s| s.id == item.id);
            let h = 159.;
            d.plate(d.rect(0., y, width, h), 16., d.c.raised, 3.);
            let mut a = d.shift(12., y);
            a.font = a.font.min(1.05);
            let width = width - 24.;
            let (name, variant) = profile_heading(item, false);
            w.marquee(ui, &a, ("routing-item", item.id), (1., 21., width), &name, 16.3, d.c.text, true, false);
            let note = if active {
                "Действует"
            } else if v.status.direct_access.as_ref().is_some_and(|s| s.id == item.id) {
                "Только прямые"
            } else if current {
                "При подключении"
            } else {
                "Установлен"
            };
            let summary = format!("{}  ·  {variant}  ·  {note}", source_name(item));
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
            let n = 2;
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
                        2 => self.load_entry(v, ui, item),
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
        d.inset(field, false);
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
        if w.action_button(ui, d, "paste-routing", d.rect(0., y, half, 39.), Icon::Clipboard, "Из буфера", false)
        {
            match clipboard() {
                Ok(data) => {
                    self.input = data;
                    self.error = None;
                    w.audio.play(Cue::Typing);
                }
                Err(e) => self.error = Some(e),
            }
        }
        if w.action_button(ui, d, "file-routing", d.rect(half + 12., y, half, 39.), Icon::Import, "Из файла", false)
        {
            match crate::config_import::select_route() {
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
            self.dispatch(v, None, ui.ctx().clone());
        }
        y += 57.;
        if w.button(ui, d, "route-parse", d.rect(0., y, width, 44.), "Проверить и посмотреть", true)
            || ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter))
        {
            self.dispatch(v, None, ui.ctx().clone());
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
            if crate::OFFLINE {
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
            t.panel(d, t.res.rect, 17., if t.over() { YELLOW } else { d.c.raised }, 2., 2.);
            let arrow = t.icon(d);
            let d = &t.content(d);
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
                if crate::OFFLINE || card.paired.is_some() {
                    "JSON и ссылка · один профиль"
                } else {
                    "Файл маршрутизации"
                },
                13.,
                if t.over() { BLACK } else { d.c.muted },
                LC,
            );
            arrow.icon(Icon::Arrow, width - 28., y + 33., 18., ink, 0.);
            if t.clicked() {
                pick = Some(card.clone());
            }
            y += 82.;
        }
        if let Some(item) = pick {
            self.dispatch(v, Some(item), ui.ctx().clone());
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
        let (header, detail) = profile_heading(&it, true);
        w.marquee(ui, d, "profile-title", (0., y + 11., width), &header, 19., c.text, true, false);
        y += 32.;
        let date = m.last_updated.parse().ok().map_or_else(|| "без даты".into(), |t| crate::groups::local(t, true));
        paragraph(d, &mut y, width, format!("{detail}  ·  {}  ·  {date}", source_name(&it)), 14., c.muted);
        let size = width + 10.;
        let height = 39.;
        for (i, (caption, n)) in ["Напрямую", "Через VPN", "Блокировать"].into_iter().zip(self.counts).enumerate()
        {
            let x = 0.;
            let top = y + i as f32 * (height + 7.);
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
            d.panel(d.rect(x, top, size - 10., height), 13., c.raised, 1.8, 1.2);
            d.label(x + 13., top + 19., caption, 13.4, c.text, LC);
            d.title(width - 14., top + 19., n, 17., color, crate::art::RC);
        }
        y += (height + 7.) * 3. + 3.;
        let routed = v.status.protection.mode() == Some(KillSwitch::Routed);
        if routed && m.explicit_direct() {
            paragraph(d, &mut y, width, "Без VPN доступны только правила «Напрямую».", 14.2, c.accent);
        } else if !routed && m.has_direct() && self.conflict.is_none() {
            paragraph(d, &mut y, width, "Этот трафик пойдёт вне VPN", 14.6, c.warning);
        }
        let rest = if routed && !m.global_proxy {
            "Kill Switch отправит остальной трафик через VPN и заблокирует его при обрыве"
        } else if m.empty_rules() && m.global_proxy {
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
        } else if routed && m.explicit_direct() {
            paragraph(
                d,
                &mut y,
                width,
                "Прямой доступ откроется после проверки правил и закроется при выходе из ZZZvpn.",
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
            if w.button(
                ui,
                d,
                "install-only",
                d.rect(0., y, width, 43.),
                if self.replace.is_some() { "Обновить" } else { "Установить" },
                false,
            ) {
                self.commit(w, v, false)
            }
            y += 52.;
            if w.button(
                ui,
                d,
                "install-active",
                d.rect(0., y, width, 43.),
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
    /// Render inside Settings' scroll area. Only the multi-line edit box
    /// keeps its own scroll position. Other controls share the page scroll.
    fn draw(&mut self, w: &mut Window, ui: &mut Ui, d: &Canvas, v: &View, width: f32) -> f32 {
        let epoch = self.epoch;
        self.poll(v);
        let mut y = 5.;
        let busy = self.pending.is_some() || self.receiver.is_some();
        let title = match self.page {
            Page::Library => None,
            Page::Applications => Some("Приложения"),
            Page::Add => Some("Установить профиль"),
            Page::Catalog => Some("RoscomVPN"),
            Page::Preview => Some("Проверка профиля"),
            Page::Confirm(_) => Some("Удаление профиля"),
        };
        if let Some(title) = title {
            if w.icon_button(ui, d, "route-back", d.rect(0., y, 36., 36.), Icon::Back, "Назад к профилям")
                && self.back()
            {
                w.audio.play(Cue::Close);
                w.clear_routing_history();
            }
            d.label(46., y + 18., title, 16., d.c.text, LC);
            y += 48.;
        }
        if busy {
            let text = if self.pending.is_some() {
                "Ожидание подтверждения…"
            } else {
                "Проверка источника и баз…"
            };
            if self.page != Page::Applications {
                paragraph(d, &mut y, width, text, 14., d.c.muted);
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
        } else if let Some(error) = &self.error {
            paragraph(d, &mut y, width, error, 14., d.c.warning);
        }
        let p = d.shift(0., y);
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt(("route-editor", self.page, self.epoch))
                .max_rect(Rect::from_min_size(p.o, vec2(width * d.k, 0.))),
        );
        child.set_clip_rect(ui.clip_rect());
        if busy {
            child.disable();
        }
        y += match self.page {
            Page::Library => self.library(w, &child, &p, v, width),
            Page::Applications => self.applications(w, &mut child, &p, v, width),
            Page::Add => self.add(w, &mut child, &p, v, width),
            Page::Catalog => self.catalog(w, &child, &p, v, width),
            Page::Preview => self.details(w, &child, &p, v, width),
            Page::Confirm(id) => self.confirm(w, &child, &p, v, width, id),
        };
        if self.epoch != epoch {
            // Keep the active heading reachable when a long rules list is replaced.
            w.panels.reveal_routing(self.page != Page::Library, ui.clip_rect().height() / d.k);
            ui.ctx().request_repaint();
        }
        y
    }
}

impl Window {
    pub fn routing_panel(&mut self, ui: &mut Ui, d: &Canvas, v: &View, width: f32) -> f32 {
        let mut panel = std::mem::take(&mut self.routing);
        let height = panel.draw(self, ui, d, v, width);
        self.routing = panel;
        height
    }
    pub fn offer_routing(&mut self) {
        let data = std::mem::take(&mut self.input);
        self.show_section(Section::Routing);
        self.routing.clear();
        self.routing.input = data;
        self.routing.go(Page::Add);
    }
    pub fn submit_import(&mut self, from_clipboard: bool) {
        self.file_import = false;
        if from_clipboard {
            match clipboard() {
                Ok(data) => {
                    zeroize::Zeroize::zeroize(&mut self.input);
                    self.input = data;
                    self.show_link = false;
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
        let ticket = self.begin_import();
        self.send(Action::Add(self.input.clone(), self.directory.client, ticket));
    }
}
