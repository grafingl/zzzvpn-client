//! Single GUI for installation, updating and confirmed full removal.
//! Only a fixed embedded worker can run after elevation.
use crate::{
    art::{Assets, CC, Canvas, Icon, LC, RC},
    audio::{Audio, Cue},
    physics::{Kind, Native, Spring, World},
    settings::Settings,
    theme::*,
};
use eframe::egui::*;
use std::{
    ffi::OsString,
    fs, io,
    os::windows::{
        ffi::OsStringExt,
        io::{FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::PathBuf,
    process::{Command, ExitCode},
    ptr::null_mut,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError},
    System::{
        Registry::{
            HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY, RRF_RT_REG_DWORD, RegDeleteKeyExW, RegDeleteKeyValueW, RegGetValueW,
        },
        Threading::{CREATE_NO_WINDOW, CreateEventW, OpenEventW},
    },
    UI::Shell::IsUserAnAdmin,
};
use zzzvpn_core::installed::{self, InstallState, program_files, wide};

#[cfg(feature = "installer")]
const EMBEDDED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/engine.bin"));
#[cfg(not(feature = "installer"))]
const EMBEDDED: &[u8] = &[];
const HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/helper.bin"));
const ONLY_REMOVE: bool = cfg!(feature = "uninstaller") && !cfg!(feature = "installer");
const STAGES: [&str; 6] = [
    "Разрешение Windows",
    "Проверка системы",
    "Подготовка файлов",
    "Настройка службы",
    "Создание ярлыков",
    "Проверка установки",
];
const CLEANUP: [&str; 6] = [
    "Разрешение Windows",
    "Проверка профилей",
    "Отключение VPN",
    "Восстановление сети",
    "Очистка профилей",
    "Проверка удаления",
];
const STAGE_KEY: *const u16 = windows_sys::w!("Software\\ZZZvpn\\Setup");
pub fn is_bundle() -> bool {
    true
}
fn client() -> io::Result<PathBuf> {
    Ok(installed::directory()?.join("ZZZvpn.exe"))
}
fn read_stage(id: u64) -> Option<u32> {
    let mut value = 0u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            STAGE_KEY,
            wide(id.to_string()).as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut value).cast(),
            &mut 4,
        )
    };
    (rc == 0 && (1..=6).contains(&value)).then_some(value)
}
fn consent(id: u64, new: bool) -> io::Result<OwnedHandle> {
    let name = wide(format!(r"Local\ZZZvpn.ConfirmRemoval.{id}"));
    unsafe {
        let h =
            if new { CreateEventW(null_mut(), 1, 1, name.as_ptr()) } else { OpenEventW(0x00100000, 0, name.as_ptr()) };
        let rc = GetLastError();
        if h.is_null() {
            return Err(io::Error::from_raw_os_error(rc as i32));
        }
        let owned = OwnedHandle::from_raw_handle(h);
        if new && rc == ERROR_ALREADY_EXISTS {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        Ok(owned)
    }
}
fn apply(id: u64, remove: bool) -> io::Result<u32> {
    let bytes = if remove { HELPER } else { EMBEDDED };
    if id == 0 || unsafe { IsUserAnAdmin() } == 0 || !bytes.starts_with(b"MZ") {
        return Ok(12);
    }
    let _confirmed = if remove { Some(consent(id, false)?) } else { None };
    let root = program_files()?;
    if !installed::plain(&root)? {
        return Ok(31);
    }
    for dir in ["ZZZvpn", "ZZZvpn.previous"] {
        let path = root.join(dir);
        if installed::plain(&path)? {
            if !remove
                && dir == "ZZZvpn"
                && fs::read_dir(&path)?.next().is_some()
                && !installed::registration()?
                && !["ZZZvpn.exe", "ZZZvpn Service.exe", "Uninstall.exe"]
                    .iter()
                    .any(|name| installed::product_file(&path.join(name)))
                && !installed::plain(&path.join(".zzzvpn.install"))?
            {
                return Ok(31);
            }
            for name in ["data", "licenses", ".zzzvpn.install", "ZZZvpn.exe", "ZZZvpn Service.exe", "Uninstall.exe"] {
                installed::plain(&path.join(name))?;
            }
        }
    }
    let kind = if remove { "remove" } else { "install" };
    let folder = root.join(format!(".ZZZvpn-{kind}-{id}"));
    fs::create_dir(&folder)?;
    let result = (|| {
        let engine = folder.join(if remove { "RemoveWorker.exe" } else { "Install.exe" });
        fs::write(&engine, bytes)?;
        let mut cmd = Command::new(engine);
        cmd.current_dir(&folder).creation_flags(CREATE_NO_WINDOW);
        if remove {
            cmd.arg("purge").arg(id.to_string());
        } else {
            cmd.arg("/S").arg(format!("/session={id}"));
        }
        let code = cmd.status()?.code().unwrap_or(1) as u32;
        let done = read_stage(id) == Some(6) && (remove || installed::inspect().complete());
        if code == 0 && !done { Ok(if remove { 33 } else { 16 }) } else { Ok(code) }
    })();
    unsafe {
        RegDeleteKeyValueW(HKEY_LOCAL_MACHINE, STAGE_KEY, wide(id.to_string()).as_ptr());
        if remove && matches!(result, Ok(0)) {
            RegDeleteKeyExW(HKEY_LOCAL_MACHINE, STAGE_KEY, KEY_WOW64_64KEY, 0);
        }
    }
    // Never let an interrupted rollback discard the only copy of recovery data.
    if !folder.join("client/data").exists() && fs::remove_dir_all(&folder).is_err() && matches!(result, Ok(0)) {
        return Ok(if remove { 36 } else { 16 });
    }
    result
}
fn elevate(id: u64, remove: bool) -> u32 {
    let _event = if remove {
        match consent(id, true) {
            Ok(h) => Some(h),
            Err(_) => return 17,
        }
    } else {
        None
    };
    if unsafe { IsUserAnAdmin() } != 0 {
        return apply(id, remove).unwrap_or(12);
    }
    let arg = if remove { "--apply-removal" } else { "--apply" };
    match crate::elevation::run(&format!("{arg} {id}")) {
        Ok(code) => code,
        Err(e) if e.raw_os_error() == Some(1223) => 1223,
        Err(_) => 17,
    }
}
fn session_id() -> u64 {
    getrandom::u64().unwrap_or(0)
}
fn running_client() -> bool {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::OpenEventW};
    let event = unsafe { OpenEventW(0x00100000, 0, windows_sys::w!("Local\\ZZZvpn.Show")) };
    if event.is_null() {
        return false;
    }
    unsafe {
        CloseHandle(event);
    }
    true
}
fn launch() -> io::Result<()> {
    let path = client()?;
    if !path.is_file() {
        return Err(io::ErrorKind::NotFound.into());
    }
    if unsafe { IsUserAnAdmin() } != 0 {
        // Start through the interactive shell if setup itself was explicitly run as administrator.
        let mut root = [0u16; 512];
        let n = unsafe {
            windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW(root.as_mut_ptr(), root.len() as u32)
        } as usize;
        if n == 0 || n >= root.len() {
            return Err(io::Error::last_os_error());
        }
        Command::new(PathBuf::from(OsString::from_wide(&root[..n])).join("explorer.exe")).arg(path).spawn()?;
    } else {
        Command::new(&path).arg("--after-install").current_dir(path.parent().unwrap()).spawn()?;
    }
    Ok(())
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Opening {
    present: InstallState,
    preview: bool,
    light: Option<bool>,
    vertical: bool,
    confirm: bool,
}
impl Opening {
    fn choose(args: &[String], present: InstallState) -> Self {
        let preview = args.iter().any(|a| a == "--preview") || HELPER.is_empty();
        let flag = |name: &str| preview && args.iter().any(|a| a == name);
        let present = if flag("--new") {
            InstallState::default()
        } else if flag("--data") {
            InstallState { data: true, ..Default::default() }
        } else if flag("--update") {
            InstallState { app: true, registered: true, service: true, ..Default::default() }
        } else if flag("--repair") {
            InstallState { app: true, incomplete: true, ..Default::default() }
        } else {
            present
        };
        Self {
            present,
            preview,
            confirm: (ONLY_REMOVE || flag("--confirm")) && present.removable(),
            vertical: flag("--vertical") || (!flag("--horizontal") && Settings::default().vertical),
            light: if flag("--light") {
                Some(true)
            } else if flag("--dark") {
                Some(false)
            } else {
                None
            },
        }
    }
    fn caption(self) -> &'static str {
        if ONLY_REMOVE {
            "Удаление ZZZvpn"
        } else if self.present.update() {
            "Обновление ZZZvpn"
        } else {
            "Установка ZZZvpn"
        }
    }
}
pub fn run() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if !args.iter().any(|a| a == "--preview") && !HELPER.is_empty() {
        if let [op, value] = args.as_slice()
            && (op == "--apply-removal" || op == "--apply")
        {
            return ExitCode::from(
                value.parse().ok().and_then(|id| apply(id, op == "--apply-removal").ok()).unwrap_or(12).min(255) as u8,
            );
        }
        if args.iter().any(|a| a.eq_ignore_ascii_case("/S")) {
            if ONLY_REMOVE {
                return ExitCode::from(5);
            }
            let code = elevate(session_id(), false);
            return ExitCode::from(if code == 1223 { 17 } else { code.min(255) as u8 });
        }
    }
    let mut open = Opening::choose(&args, installed::inspect());
    if !open.preview {
        open.vertical = Settings::load(false).vertical;
    }
    let icon = crate::art::png(include_bytes!("../assets/ZZZvpn-alpha.png"));
    let icon = IconData {
        width: icon.width() as u32,
        height: icon.height() as u32,
        rgba: icon.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect(),
    };
    let viewport = ViewportBuilder::default()
        .with_title(open.caption())
        .with_inner_size(if open.vertical { [422., 694.] } else { [654., 554.] })
        .with_min_inner_size([325., 430.])
        .with_icon(icon)
        .with_resizable(true)
        .with_transparent(true)
        .with_decorations(false);
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    let result =
        eframe::run_native(open.caption(), options, Box::new(move |cc| Ok(Box::new(Setup::new(&cc.egui_ctx, open)))));
    if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Ready,
    Running,
    Done,
    Cancelled,
    Failed(u32),
}
fn finished(code: u32) -> State {
    match code {
        0 => State::Done,
        1223 => State::Cancelled,
        _ => State::Failed(code),
    }
}
fn reason(code: u32) -> &'static str {
    match code {
        10 => "Нужна 64-разрядная Windows.",
        11 => "Закройте ZZZvpn через «Выход» в трее и повторите.",
        12 => "Не удалось подготовить или проверить файлы.",
        13 => "Служба не остановилась. Проверьте её состояние.",
        14 => "Установка отменена. Проверьте доступ и место на диске.",
        15 => "Сбой обновления. Прежняя версия восстановлена.",
        16 => "Нужно восстановление. Проверьте папку ZZZvpn.previous.",
        17 => "Windows не предоставила доступ к операции.",
        18 => "Другая установка уже запущена.",
        20 => "Не удалось открыть приложение. Запустите его через меню «Пуск».",
        31 => "Не подтверждена принадлежность файлов или обнаружена ссылка. Проверьте папку ZZZvpn.",
        32 => "Сеть не восстановлена. Журнал сохранён. Выполните локальное восстановление и повторите.",
        33 => "Часть файлов осталась. Закройте ZZZvpn и повторите удаление.",
        34 => "Не удалось обработать все профили Windows. Проверьте доступ к учётным записям и повторите.",
        35 => "Остались записи ZZZvpn в Windows. Повторите с правами администратора.",
        36 => "Для завершения нужна перезагрузка. Затем повторите удаление.",
        37 => "Закройте ZZZvpn через «Выход» в трее во всех сеансах и повторите.",
        _ => "Установка не подтверждена. Проверьте доступ и повторите.",
    }
}
struct Setup {
    prefs: Settings,
    world: World,
    native: Native,
    assets: Assets,
    audio: Audio,
    update: bool,
    present: InstallState,
    confirm: bool,
    removing: bool,
    #[cfg(feature = "installer")]
    music: crate::audio::music::Music,
    #[cfg(feature = "installer")]
    music_level: u8,
    preview: bool,
    state: State,
    task: Option<(u64, Receiver<u32>)>,
    last: Instant,
    age: f32,
    accents: crate::accents::ButtonMotion,
    spin: f32,
    stage: u32,
    impact: Spring,
    opening: [Spring; 3],
    wave: Wave,
}
impl Setup {
    fn new(ctx: &Context, open: Opening) -> Self {
        crate::theme::install(ctx);
        let stored = Settings::load(false);
        let prefs = Settings {
            vertical: open.vertical,
            light: open.light.unwrap_or(stored.light),
            mute: open.preview || ONLY_REMOVE,
            reduced: stored.reduced,
            eco: stored.eco,
            physics: stored.physics,
            decor: stored.decor,
            ..Default::default()
        };
        ctx.set_theme(if prefs.light { Theme::Light } else { Theme::Dark });
        let update = open.present.update();
        let audio = Audio::new(&prefs);
        Self {
            preview: open.preview,
            update,
            present: open.present,
            confirm: open.confirm,
            removing: ONLY_REMOVE,
            world: Default::default(),
            native: Default::default(),
            assets: Assets::new(ctx),
            #[cfg(feature = "installer")]
            music: crate::audio::music::Music::new(update, prefs.mute),
            #[cfg(feature = "installer")]
            music_level: crate::audio::music::INITIAL,
            prefs,
            audio,
            state: State::Ready,
            task: None,
            last: Instant::now(),
            age: 0.,
            accents: Default::default(),
            spin: 0.,
            stage: 0,
            impact: Default::default(),
            opening: [Spring::at(1.); 3],
            wave: Default::default(),
        }
    }
    fn begin(&mut self, ctx: &Context, remove: bool) {
        if self.preview || self.state == State::Running {
            return;
        }
        if self.state == State::Done {
            if launch().is_ok() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            } else {
                self.state = State::Failed(20);
            }
            return;
        }
        if remove && !self.present.removable() || !remove && ONLY_REMOVE {
            return;
        }
        self.removing = remove;
        if !remove && self.update && running_client() {
            self.state = State::Failed(11);
            self.stage = 1;
            self.audio.play(Cue::Error);
            return;
        }
        let id = session_id();
        let (tx, rx) = mpsc::channel();
        self.task = Some((id, rx));
        self.stage = 0;
        self.spin = 0.;
        self.state = State::Running;
        self.audio.play(Cue::Power);
        let ctx = ctx.clone();
        thread::spawn(move || {
            let code = elevate(id, remove);
            let _ = tx.send(code);
            ctx.request_repaint();
        });
    }
    fn poll(&mut self) {
        if let Some((id, rx)) = &self.task {
            if let Some(n) = read_stage(*id)
                && n > self.stage
            {
                self.stage = n;
                self.impact.kick(5.);
                self.audio.play(Cue::Slide);
            }
            match rx.try_recv() {
                Ok(code) => self.state = finished(code),
                Err(mpsc::TryRecvError::Disconnected) => self.state = State::Failed(17),
                Err(_) => return,
            }
            self.task = None;
            if self.state == State::Cancelled && self.removing && !ONLY_REMOVE {
                self.removing = false;
                self.state = State::Ready;
                self.audio.play(Cue::Cancel);
                return;
            }
            if self.state == State::Done {
                self.stage = 6;
                self.impact.kick(11.);
                self.audio.play(Cue::Online);
            } else {
                self.audio.play(if self.state == State::Cancelled { Cue::Cancel } else { Cue::Error });
            }
        }
    }
    fn paint(&mut self, parent: &mut Ui, frame: &eframe::Frame) {
        let mut layer = parent.new_child(UiBuilder::new().id_salt("setup").max_rect(parent.max_rect()));
        if self.confirm {
            layer.disable();
        }
        let ui = &mut layer;
        self.poll();
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.06);
        self.last = now;
        self.age += dt;
        self.accents.advance(dt, &self.prefs);
        self.native.min_size = Some(vec2(325., 430.));
        let force = self.native.sample(ui.ctx(), frame, dt);
        self.world.begin(dt, force, &self.prefs);
        self.wave.update(ui.ctx(), dt, &mut self.prefs.light);
        let theme = if self.prefs.light { Theme::Light } else { Theme::Dark };
        if ui.ctx().theme() != theme {
            ui.ctx().set_theme(theme);
        }
        self.audio.sync(&self.prefs);
        let running = self.state == State::Running;
        let failed = matches!(self.state, State::Failed(_));
        let done = self.state == State::Done;
        if running && !self.prefs.reduced {
            self.spin += dt * 4.3;
        }
        let rect = ui.max_rect();
        let tall = rect.width() / rect.height() < 0.94;
        let (width, height) = if tall { (422., 694.) } else { (654., 554.) };
        let k = (rect.width() / width).min(rect.height() / height);
        let c = Palette::new(self.prefs.light);
        let d =
            Canvas { p: ui.painter().clone(), k, o: rect.center() - vec2(width / 2., height / 2.) * k, c, font: 1. };
        if ui.input(|i| {
            i.pointer.primary_pressed()
                && i.pointer.hover_pos().is_some_and(|p| p.x > rect.right() - 12. && p.y > rect.bottom() - 12.)
        }) {
            self.native.grab(frame, Some(ResizeDirection::SouthEast));
        }
        d.background(
            rect,
            &self.prefs,
            &self.assets,
            crate::art::Background { time: self.age, offset: force.at(Vec2::splat(0.5)), ..Default::default() },
        );
        let ink = if failed {
            RED
        } else if done {
            c.green
        } else {
            YELLOW
        };
        for (i, spring) in self.opening.iter_mut().enumerate() {
            spring.step(0., self.world.dt, 0.84 + i as f32 * 0.36, 220., 24.);
        }
        let logo = self.world.pose(
            Id::unique("setup-logo"),
            Kind::Sticker,
            vec2(0.17, 0.08),
            (false, false, Vec2::ZERO),
            &self.prefs,
        );
        d.wordmark(
            if tall { 79. } else { 98. } + logo.delta.x,
            36. + logo.delta.y - 85. * self.opening[0].x,
            if tall { 0.78 } else { 1. },
            logo.angle,
        );
        d.label(
            if tall { 20. } else { 30. },
            if tall { 86. } else { 74. },
            format!("Версия  {}", zzzvpn_core::display_version()),
            13.,
            c.muted,
            LC,
        );
        let drag = ui.interact(d.rect(0., 0., if tall { 156. } else { 181. }, 66.), Id::unique("drag"), Sense::drag());
        if drag.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
            self.native.begin(frame);
            ui.ctx().request_repaint();
        }
        let rot_x = if tall { 193. } else { 204. };
        let rot = ui
            .interact(d.rect(rot_x - 19., 14., 38., 38.), Id::unique("setup-turn"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        rot.widget_info(|| WidgetInfo::labeled(Role::Button, true, if tall { "Горизонтально" } else { "Вертикально" }));
        let ink_rot = if rot.hovered() || rot.has_focus() {
            d.fill(rot.rect, 16., YELLOW);
            BLACK
        } else {
            d.c.text
        };
        let (rx, ry) = if tall { (10., 6.5) } else { (6.5, 10.) };
        d.border(d.rect(rot_x - rx, 33. - ry, 2. * rx, 2. * ry), 3., 1.9, ink_rot);
        if rot.clicked() || ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O)) {
            ui.ctx().send_viewport_cmd(ViewportCommand::InnerSize(if tall {
                vec2(654., 554.)
            } else {
                vec2(422., 694.)
            }));
            self.audio.play(Cue::Switch(!tall));
        }
        for (i, (icon, text)) in [
            (if self.prefs.mute { Icon::AudioOff } else { Icon::AudioOn }, "Звук"),
            (if c.light { Icon::Moon } else { Icon::Sun }, "Тема"),
            (Icon::Minus, "Свернуть"),
            (Icon::Close, "Закрыть"),
        ]
        .into_iter()
        .enumerate()
        {
            let x = if tall { 250. } else { 491. } + i as f32 * 42.;
            let id = Id::unique(("tools", i));
            let hit = ui
                .interact(d.rect(x - 18., 14., 36., 38.), id, Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            hit.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
            let pose = self.world.pose(
                id,
                Kind::Nav,
                vec2(x / 654., 0.07),
                (hit.hovered(), hit.is_pointer_button_down_on(), Vec2::ZERO),
                &self.prefs,
            );
            let active = hit.hovered() || hit.has_focus();
            if active {
                d.dot(x, 33., 18., if i == 3 { RED } else { YELLOW });
            }
            d.icon(
                icon,
                x + pose.delta.x,
                33. + pose.delta.y,
                18. * pose.scale(),
                if active { BLACK } else { c.text },
                pose.angle,
            );
            if hit.clicked() {
                match i {
                    1 => self.wave.start(ui.ctx(), hit.rect.center(), self.prefs.reduced, &mut self.prefs.light),
                    0 => self.prefs.mute = !self.prefs.mute,
                    2 => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
                    _ => ui.ctx().send_viewport_cmd(if running {
                        ViewportCommand::Minimized(true)
                    } else {
                        ViewportCommand::Close
                    }),
                }
                self.audio.sync(&self.prefs);
                self.audio.play(Cue::Switch(true));
            }
        }
        #[cfg(feature = "installer")]
        self.sound_bar(ui, &if tall { d.shift(-78., 53.) } else { d.clone() });
        let motion = self.world.pose(
            Id::unique("setup-dial"),
            Kind::Power,
            Vec2::splat(0.5),
            (false, false, Vec2::ZERO),
            &self.prefs,
        );
        self.impact.step(0., self.world.dt, 1., 375., 21.);
        let mut ring = d.shift(
            width / 2. + motion.delta.x,
            if tall { 257. } else { 214. } + motion.delta.y - 110. * self.opening[1].x,
        );
        ring.k *= 0.96 + self.impact.x * 0.05;
        for i in 0..7 {
            ring.dot(0., 6. + i as f32, 116. + i as f32 * 1.8, alpha(BLACK, if c.light { 0.036 } else { 0.092 }));
        }
        ring.dot(0., 0., 115., rgb(0x19191c));
        let accent = if self.removing && !done { RED } else { ink };
        ring.c = Palette::new(false);
        crate::home::dial(&ring, accent, motion.angle, 0., running, done, self.age);
        for i in 0..5 {
            let part = self.world.pose(
                Id::unique(("segment", i)),
                Kind::Core,
                vec2(0.3 + i as f32 * 0.1, 0.42),
                (false, false, Vec2::ZERO),
                &self.prefs,
            );
            let angle = std::f32::consts::TAU * i as f32 / 5. - 1.535 + motion.angle;
            let col = if failed && i + 1 == self.stage.max(1) {
                RED
            } else if done || i + 1 < self.stage {
                accent
            } else if running || failed {
                c.edge
            } else {
                alpha(accent, 0.62)
            };
            ring.arc(part.delta.x * 0.23, part.delta.y * 0.27, 115., angle, 1.18, 6., col);
        }
        if running && !self.prefs.reduced {
            ring.arc(0., 0., 120., self.spin, 0.9, 4., accent);
        }
        if failed || done {
            ring.icon(if failed { Icon::Warn } else { Icon::Check }, 0., 0., 82., accent, 0.);
        } else {
            if self.removing {
                ring.icon(Icon::Trash, 0., -7., 51., accent, 0.);
            } else if self.update {
                ring.icon(Icon::Refresh, 0., -7., 57., accent, if running { self.spin * 0.36 } else { 0. });
            } else {
                ring.icon(Icon::Down, 2., -7., 63., accent, 0.);
            }
            ring.fill(ring.rect(-37., 37., 74., 7.), 3.5, accent);
        }
        let stages = if self.removing { &CLEANUP } else { &STAGES };
        let label = match self.state {
            State::Running => stages[self.stage.min(5) as usize],
            State::Done if self.removing => "ZZZvpn полностью удалён",
            State::Done => "ZZZvpn готов к работе",
            State::Cancelled => "Операция отменена",
            State::Failed(_) if self.removing => "Удаление не завершено",
            State::Failed(_) => "Не удалось завершить",
            State::Ready if ONLY_REMOVE => "Удаление ZZZvpn",
            State::Ready if self.update => "Обновление ZZZvpn",
            State::Ready => "Установка ZZZvpn",
        };
        let details = match self.state {
            State::Running => "Дождитесь завершения операции",
            State::Done if self.removing => "Проверка завершена. Подписки у провайдеров не изменены.",
            State::Done => "Проверка службы завершена",
            State::Cancelled => "Изменения не применены. Вы можете повторить попытку.",
            State::Failed(code) => reason(code),
            State::Ready if ONLY_REMOVE => "Управление установленной программой",
            State::Ready if self.update && !self.present.complete() => "Восстановление файлов с сохранением профилей",
            State::Ready if self.update => "Профили и настройки сохранятся",
            State::Ready if self.present.data => "Обнаружены данные ZZZvpn. Профили сохранятся.",
            State::Ready => "Windows   /   x64",
        };
        d.title(
            width / 2.,
            if tall { 409. } else { 370. },
            label,
            if tall {
                if label.chars().count() > 23 { 18. } else { 22. }
            } else if label.chars().count() > 25 {
                23.
            } else {
                27.
            },
            if failed { c.warning } else { c.text },
            CC,
        );
        let message = d.p.layout(details.to_owned(), FontId::proportional(14. * k), c.muted, (width - 64.) * k);
        let msg = CC.anchor_size(d.xy(width / 2., if tall { 465. } else { 408. }), message.size());
        d.p.galley(msg.min, message, c.muted);
        let can_remove = !running && !done && self.present.removable();
        let separate = !ONLY_REMOVE && !done && !self.removing;
        if separate {
            let action = "Удалить";
            if self.action(
                ui,
                &d,
                "setup-remove",
                if tall { d.rect(29., 592., 364., 50.) } else { d.rect(32., 449., 181., 60.) },
                action,
                can_remove,
                true,
            ) {
                self.confirm = true;
                self.audio.play(Cue::Open);
            }
            if !self.present.removable() {
                d.label(121., if tall { 667. } else { 529. }, "ZZZvpn не найден", 12., c.muted, CC);
            }
        }
        let title = match self.state {
            State::Done if self.removing => "Закрыть",
            State::Done => "Запустить ZZZvpn",
            State::Running if self.removing => "Удаление…",
            State::Running if self.update => "Обновление…",
            State::Running => "Установка…",
            _ if self.removing => {
                if self.present.removable() {
                    "Повторить удаление"
                } else {
                    "Закрыть"
                }
            }
            State::Failed(_) | State::Cancelled => "Повторить",
            State::Ready if self.update => "Обновить",
            State::Ready => "Установить",
        };
        let main = if tall {
            d.rect(29., 515., 364., 61.)
        } else if separate {
            d.rect(231., 449., 390., 60.)
        } else {
            d.rect(127., 449., 400., 60.)
        };
        let remove_next = self.removing && !done && self.present.removable();
        if self.action(ui, &d, "install-button", main, title, !running, remove_next)
            || (!self.confirm
                && !remove_next
                && !running
                && ui.input(|i| i.key_pressed(Key::Enter))
                && ui.memory(|m| m.focused().is_none()))
        {
            if self.removing && (done || !self.present.removable()) {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            } else if remove_next {
                self.confirm = true;
            } else if !self.confirm {
                self.begin(ui.ctx(), false);
            }
        }
        if self.preview {
            d.label(width - 31., height - 24., "ПРЕДПРОСМОТР", 11.5, c.muted, RC);
        }
        d.line((width - 15., height - 5.), (width - 5., height - 15.), 1.8, c.muted);
        d.line((width - 8., height - 5.), (width - 5., height - 8.), 1.8, c.muted);
        self.wave.draw(&d.p, rect);
        if self.confirm {
            let front = Canvas { p: parent.painter().clone(), ..d.clone() };
            self.confirmation(parent, &front, rect);
        }
        if self.world.active || self.age < 1.6 || self.impact.moving() || running || self.native.dragging() {
            if self.prefs.eco {
                parent.ctx().request_repaint_after(Duration::from_millis(32));
            } else {
                parent.ctx().request_repaint();
            }
        } else if !self.prefs.reduced && !self.prefs.eco && self.prefs.decor > 0.001 {
            parent.ctx().request_repaint_after(Duration::from_millis(34));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn action(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        id: &'static str,
        r: Rect,
        label: &str,
        enabled: bool,
        danger: bool,
    ) -> bool {
        let id = Id::unique(id);
        let active = enabled && ui.is_enabled();
        let hit = ui.interact(r, id, if active { Sense::click() } else { Sense::hover() });
        hit.widget_info(|| WidgetInfo::labeled(Role::Button, active, label));
        let over = active && (hit.hovered() || hit.has_focus());
        if over {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let pose = self.world.pose(
            id,
            Kind::Card,
            vec2(0.5, 0.87),
            (over, active && hit.is_pointer_button_down_on(), Vec2::ZERO),
            &self.prefs,
        );
        let btn = Canvas {
            o: r.center()
                + vec2(pose.delta.x, pose.delta.y + if self.confirm { 0. } else { 70. * self.opening[2].x }) * d.k,
            ..d.clone()
        };
        let face = Rect::from_center_size(btn.o, r.size() * pose.scale());
        let c = d.c;
        let fill = if !enabled {
            c.raised
        } else if danger {
            if over { RED } else { c.plate }
        } else if over {
            PURE
        } else {
            YELLOW
        };
        let ink = if !enabled {
            c.muted
        } else if danger && !over {
            c.warning
        } else {
            BLACK
        };
        btn.sticker(face, fill, 4. + pose.hover * 2. - pose.press * 4.);
        let width = r.width() / d.k;
        if danger && width < 210. {
            btn.icon(Icon::Trash, -53., -1., 17., ink, pose.angle);
        }
        let accents = width >= 280.;
        let available = width - if accents { 136. } else { 40. };
        let size = (available / (label.chars().count() as f32 * 0.67 + 1.)).min(if width >= 360. { 22. } else { 16. });
        btn.title(if danger && width < 210. { 10. } else { -3. }, pose.lag * 0.4, label, size, ink, CC);
        if accents {
            self.accents.action(&btn, face, if width >= 360. { 13. } else { 9. }, ink);
        }
        if active && hit.has_focus() {
            btn.border(face.expand(4. * d.k), 18., 2., ORANGE);
        }
        if pose.entered && self.prefs.hover {
            self.audio.play(Cue::Hover);
        }
        if pose.pushed {
            self.audio.play(Cue::Down);
        }
        active && hit.clicked()
    }

    fn confirmation(&mut self, ui: &mut Ui, d: &Canvas, rect: Rect) {
        d.fill(rect, 0., alpha(BLACK, 0.78));
        let tall = rect.width() / rect.height() < 0.94;
        let (x, y, w, h) = if tall { (17., 78., 388., 523.) } else { (33., 85., 588., 386.) };
        d.plate(d.rect(x, y, w, h), 28., d.c.plate, 7.);
        d.stripes(x + 26., y + 31., 3, 17., RED);
        d.title(x + 86., y + 40., "Полностью удалить ZZZvpn?", if tall { 15.8 } else { 23. }, d.c.text, LC);
        d.wrap(x+29.,y+86.,w-58.,"Программа, сохранённые на этом ПК подписки, профили маршрутизации, серверы, избранное и настройки ZZZvpn будут удалены без возможности отмены. Подписки у провайдеров останутся действующими.",if tall{15.5}else{16.},d.c.text);
        let note = y + if tall { 238. } else { 210. };
        d.fill(d.rect(x + 25., note, w - 50., if tall { 99. } else { 62. }), 15., d.c.raised);
        d.icon(Icon::Warn, x + 48., note + 29., 22., d.c.warning, 0.);
        d.wrap(
            x + 68.,
            note + 10.,
            w - 107.,
            "Затрагиваются все учётные записи Windows на этом ПК. Для удаления потребуются права администратора.",
            14.,
            d.c.muted,
        );
        let left = if tall { d.rect(x + 24., y + 356., w - 48., 56.) } else { d.rect(62., 382., 210., 56.) };
        let right = if tall { d.rect(x + 24., y + 432., w - 48., 56.) } else { d.rect(287., 382., 305., 56.) };
        let cancel = self.action(ui, d, "cancel-removal", left, "Отмена", true, false);
        let purge = self.action(ui, d, "confirm-removal", right, "Удалить полностью", true, true);
        if cancel || ui.input(|i| i.key_pressed(Key::Escape)) {
            self.confirm = false;
            self.audio.play(Cue::Cancel);
            if ONLY_REMOVE {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
        } else if purge {
            self.confirm = false;
            if !self.preview {
                self.begin(ui.ctx(), true);
            }
        }
    }

    #[cfg(feature = "installer")]
    fn sound_bar(&mut self, ui: &Ui, d: &Canvas) {
        let base = 245.;
        let top = 33.;
        let r = d.rect(base - 12., top - 18., 236., 37.);
        d.fill(r, 17., d.c.plate);
        d.label(base, top, "Музыка", 13., d.c.text, LC);
        let x = base + 66.;
        let span = 97.;
        let hit = ui
            .interact(d.rect(x - 6., top - 15., span + 12., 30.), Id::unique("install-level"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        let mut next = self.music_level;
        if let Some(p) = hit.interact_pointer_pos()
            && (hit.is_pointer_button_down_on() || hit.clicked())
        {
            next = (((p.x - d.xy(x, top).x) / (span * d.k)).clamp(0., 1.) * 100.).round() as u8;
            hit.request_focus();
        }
        if hit.has_focus() {
            if ui.input(|i| i.key_pressed(Key::ArrowLeft)) {
                next = next.saturating_sub(1);
            }
            if ui.input(|i| i.key_pressed(Key::ArrowRight)) {
                next = next.saturating_add(1).min(100);
            }
            d.border(hit.rect, 11., 1.4, ORANGE);
        }
        next = crate::widgets::percent_slider(ui, &hit, "Музыка", f32::from(next), 0., 100.) as u8;
        self.music_level = next;
        let foreground = if self.prefs.mute {
            d.c.muted
        } else if d.c.light {
            BLACK
        } else {
            YELLOW
        };
        let pos = x + span * f32::from(next) / 100.;
        d.fill(d.rect(x, top - 2.5, span, 5.), 2.5, d.c.edge);
        d.fill(d.rect(x, top - 2.5, pos - x, 5.), 2.5, foreground);
        d.dot(pos, top, 7.5, BLACK);
        d.dot(pos, top, 5.8, if self.prefs.mute { d.c.muted } else { YELLOW });
        d.label(457., top, format!("{next}%"), 12.5, d.c.text, RC);
        self.music.sync(self.prefs.mute, self.music_level);
        if self.music.failed() {
            d.label(350., 65., "Музыка недоступна", 12., d.c.warning, CC);
        }
    }
}
impl eframe::App for Setup {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        if ui.input(|i| i.viewport().close_requested()) && self.state == State::Running {
            ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
        }
        if ui.input(|i| i.viewport().minimized == Some(true)) {
            self.poll();
            self.last = Instant::now();
            self.native.suspend();
            return;
        }
        CentralPanel::default().frame(Frame::NONE).show(ui, |ui| self.paint(ui, frame));
    }
}
#[test]
fn no_false_success() {
    assert_eq!(finished(1223), State::Cancelled);
    for code in [1, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19] {
        assert_eq!(finished(code), State::Failed(code));
    }
    assert_eq!(finished(0), State::Done);
}

#[test]
fn installer_opening_is_consistent_and_preview_is_read_only() {
    let empty = InstallState::default();
    let ui = |flag: &str| Opening::choose(&["--preview".into(), flag.into(), "--confirm".into()], empty);
    assert!(ui("--new").vertical);
    assert!(ui("--vertical").vertical);
    assert!(!ui("--horizontal").vertical);
    assert!(!ui("--new").confirm);
    assert!(!ui("--new").present.removable());
    assert!(ui("--data").confirm && !ui("--data").present.update());
    assert!(ui("--update").present.complete());
    assert!(ui("--repair").present.update() && !ui("--repair").present.complete());
    for name in ["--new", "--update", "--repair", "--data"] {
        assert!(ui(name).preview);
    }
    for code in 31..=37 {
        assert_eq!(finished(code), State::Failed(code));
    }
}
