//! Single GUI for installation, updating and confirmed full removal.
//! Only a fixed embedded worker can run after elevation.
use crate::{
    art::{Assets, CC, Canvas, Icon, LC},
    audio::{Audio, Cue},
    physics::{Kind, Native, Spring, World},
    settings::Settings,
    theme::*,
    visual::{ButtonTone, Face},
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
    confirm: bool,
    wide: bool,
    capture: bool,
    zoom: u16,
    small: bool,
    sample: Option<(State, u32, bool)>,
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
            wide: args.iter().any(|a| a == "--horizontal") && !args.iter().any(|a| a == "--vertical"),
            capture: flag("--capture"),
            small: flag("--small"),
            zoom: if flag("--dpi-200") {
                200
            } else if flag("--dpi-150") {
                150
            } else if flag("--dpi-125") {
                125
            } else {
                100
            },
            sample: if preview {
                let removing = ONLY_REMOVE || flag("--removing");
                let stage =
                    args.iter().find_map(|s| s.strip_prefix("--stage=")?.parse::<u32>().ok()).unwrap_or(3).min(5);
                if flag("--busy") {
                    Some((State::Running, stage, removing))
                } else if flag("--success") {
                    Some((State::Done, 6, removing))
                } else if flag("--failed") {
                    Some((State::Failed(if removing { 32 } else { 15 }), stage, removing))
                } else if flag("--cancelled") {
                    Some((State::Cancelled, stage, removing))
                } else {
                    None
                }
            } else {
                None
            },
            light: if flag("--light") {
                Some(true)
            } else if flag("--dark") {
                Some(false)
            } else {
                None
            },
        }
    }
    fn size(self) -> Vec2 {
        match (self.wide, self.small) {
            (true, true) => vec2(694., 430.),
            (true, false) => vec2(928., 574.),
            (false, true) => vec2(325., 430.),
            (false, false) => vec2(448., 790.),
        }
    }
    fn caption(self) -> &'static str {
        if ONLY_REMOVE {
            "Удаление ZZZvpn"
        } else if self.present.update() && !self.present.complete() {
            "Восстановление ZZZvpn"
        } else if self.present.update() {
            "Обновление ZZZvpn"
        } else {
            "Установка ZZZvpn"
        }
    }
}
pub fn run() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if cfg!(feature = "ui-audit") && !args.iter().any(|a| a == "--preview") {
        return ExitCode::FAILURE;
    }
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
    let open = Opening::choose(&args, installed::inspect());
    let icon = crate::art::png(include_bytes!("../assets/ZZZvpn-alpha.png"));
    let icon = IconData {
        width: icon.width() as u32,
        height: icon.height() as u32,
        rgba: icon.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect(),
    };
    let viewport = ViewportBuilder::default()
        .with_title(open.caption())
        .with_inner_size(open.size())
        .with_min_inner_size([325., 430.])
        .with_icon(icon)
        .with_resizable(true)
        .with_transparent(true)
        .with_decorations(false);
    let viewport = if open.capture || cfg!(feature = "ui-audit") {
        viewport.with_active(false).with_mouse_passthrough(true).with_window_level(WindowLevel::AlwaysOnBottom)
    } else {
        viewport
    };
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    let result =
        eframe::run_native(open.caption(), options, Box::new(move |cc| Ok(Box::new(Setup::new(&cc.egui_ctx, open)))));
    if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
        38 => {
            "Дождитесь восстановления настроек прежней службой в исходной учётной записи Windows и повторите обновление."
        }
        37 => "Закройте ZZZvpn через «Выход» в трее во всех сеансах и повторите.",
        _ => "Установка не подтверждена. Проверьте доступ и повторите.",
    }
}
#[cfg(all(feature = "ui-audit", feature = "installer"))]
#[path = "../../../tools/ui-audit/setup_interactions.rs"]
mod setup_interactions;

struct Setup {
    #[cfg(all(feature = "ui-audit", feature = "installer"))]
    exercise: Option<setup_interactions::Exercise>,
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
    spin: f32,
    stage: u32,
    impact: Spring,
    resize_preview: Option<Vec2>,
    capture: Option<crate::snapshot::Snapshot>,
    tip: Option<(Rect, &'static str)>,
    wave: Wave,
}
impl Setup {
    fn new(ctx: &Context, open: Opening) -> Self {
        crate::theme::install(ctx);
        if open.preview && open.zoom != 100 {
            ctx.set_zoom_factor(open.zoom as f32 / 100.);
        }
        let stored = Settings::load(false);
        let prefs = Settings {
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
        let (state, stage, removing) = open.sample.unwrap_or((State::Ready, 0, ONLY_REMOVE));
        Self {
            #[cfg(all(feature = "ui-audit", feature = "installer"))]
            exercise: setup_interactions::Exercise::from_preview(open),
            preview: open.preview,
            update,
            present: open.present,
            confirm: open.confirm && open.sample.is_none(),
            removing,
            world: Default::default(),
            native: Default::default(),
            assets: Assets::new(ctx),
            #[cfg(feature = "installer")]
            music: crate::audio::music::Music::new(update, prefs.mute),
            #[cfg(feature = "installer")]
            music_level: crate::audio::music::INITIAL,
            prefs,
            audio,
            state,
            task: None,
            last: Instant::now(),
            age: 0.,
            spin: 0.,
            stage,
            impact: Default::default(),
            resize_preview: (open.preview && open.zoom != 100).then_some(open.size()),
            capture: open.capture.then(crate::snapshot::Snapshot::default),
            tip: None,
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
        if self.age > 0.25
            && let Some(size) = self.resize_preview.take()
        {
            // Apply after the DPI change has reached the native viewport.
            ui.ctx().send_viewport_cmd(ViewportCommand::InnerSize(size));
            ui.ctx().request_repaint();
        }
        let rect = ui.max_rect();
        let wide = crate::layout::landscape(rect.size());
        let k = if wide {
            (rect.width() / 906.).min(rect.height() / 540.)
        } else {
            (rect.width() / 448.).min(rect.height() / 641.)
        }
        .max(0.1);
        let width = rect.width() / k;
        let height = rect.height() / k;
        let c = Palette::new(self.prefs.light);
        let frame_canvas = Canvas { p: ui.painter().clone(), k, o: rect.min, c, font: 1. };
        let d = &frame_canvas;
        let time = if self.capture.is_some() { 0. } else { self.age };
        d.background(rect, &self.prefs, &self.assets, time, 0.);
        self.tip = None;
        if ui.input(|i| i.pointer.hover_pos().is_some_and(|p| p.x > rect.right() - 12. && p.y > rect.bottom() - 12.)) {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
            if ui.input(|i| i.pointer.primary_pressed()) {
                self.native.grab(frame, Some(ResizeDirection::SouthEast));
            }
        }
        self.header(ui, frame, d, width, wide);
        let shift = if wide { (width * 0.25).clamp(225., 290.) } else { 0. };
        let mut column = d.shift(width * 0.5 + shift - 224., 0.);
        column.font = 1.;
        let left = d.shift(width * 0.5 - shift - 224., 0.);
        let mid = if wide { (height + 60.) * 0.5 } else { height - 190. };
        let action_y = if wide { mid + 6. } else { mid };
        let heading_y = action_y - 123.;
        let rotor_bottom = if wide { height - 49. } else { heading_y - 33. };
        let radius = ((rotor_bottom - 115.) * 0.5).clamp(83., if wide { 159. } else { 135. });
        let dial_y = (rotor_bottom + 115.) * 0.5;
        let motion = self.world.pose(
            Id::unique("setup-dial"),
            Kind::Power,
            Vec2::splat(0.5),
            (false, false, Vec2::ZERO),
            &self.prefs,
        );
        self.impact.step(0., self.world.dt, 1., 375., 21.);
        let mut ring = left.shift(224. + motion.delta.x, dial_y + motion.delta.y);
        ring.k *= radius / 119. * (1. + self.impact.x * 0.05);
        let phase = match self.state {
            State::Running => zzzvpn_core::ipc::Phase::Connecting,
            State::Done => zzzvpn_core::ipc::Phase::Connected,
            State::Failed(_) => zzzvpn_core::ipc::Phase::Failed,
            _ => zzzvpn_core::ipc::Phase::Disconnected,
        };
        let accent = if failed || self.removing && !done {
            CORAL
        } else if done {
            LIME
        } else if running {
            ORANGE
        } else {
            PURE
        };
        let spin = if self.capture.is_some() || self.prefs.reduced { 0. } else { self.spin };
        crate::dial::draw(&ring, accent, phase, spin, time, 0., 0.);
        self.operation_icon(&ring, accent, spin);
        let d = &column;
        let repair = self.update && !self.present.complete();
        let stages = if self.removing { &CLEANUP } else { &STAGES };
        let step = self.stage.min(5) as usize;
        let label = match self.state {
            State::Running => stages[step],
            State::Done if self.removing => "ZZZvpn полностью удалён",
            State::Done => "ZZZvpn готов к работе",
            State::Cancelled => "Операция отменена",
            State::Failed(_) if self.removing => "Удаление не завершено",
            State::Failed(_) => "Не удалось завершить",
            State::Ready if ONLY_REMOVE => "Удаление ZZZvpn",
            State::Ready if repair => "Восстановление ZZZvpn",
            State::Ready if self.update => "Обновление ZZZvpn",
            State::Ready => "Установка ZZZvpn",
        };
        let details = match self.state {
            State::Running => "Дождитесь завершения операции.",
            State::Done if self.removing => "Проверка завершена. Подписки у провайдеров не изменены.",
            State::Done => "Проверка службы завершена.",
            State::Cancelled => "Изменения не применены. Вы можете повторить попытку.",
            State::Failed(code) => reason(code),
            State::Ready if ONLY_REMOVE => "Управление установленной программой",
            State::Ready if repair => "Файлы будут восстановлены. Профили сохранятся.",
            State::Ready if self.update => "Профили и настройки сохранятся.",
            State::Ready if self.present.data => "Обнаружены данные ZZZvpn. Профили сохранятся.",
            State::Ready => "Windows  ·  x64",
        };
        d.word(224., heading_y, label, 25.8, 395., if failed { c.warning } else { c.text }, CC, Face::Status);
        let mut job = text::LayoutJob::simple(details.into(), FontId::proportional(14.8 * k), c.muted, 382. * k);
        job.halign = Align::Center;
        let message = d.p.layout_job(job);
        let origin = d.xy(224., heading_y + 29.);
        let msg_h = message.size().y / k;
        d.p.galley(origin, message, c.muted);
        if running {
            let y = heading_y + 79.;
            d.word(
                224.,
                y - 6.,
                &format!("Этап {} из {}", step + 1, stages.len()),
                14.8,
                300.,
                c.text,
                CC,
                Face::Caption,
            );
            for i in 0..stages.len() {
                let fill = if i <= step { if self.removing { CORAL } else { YELLOW } } else { c.raised };
                d.tag(d.rect(29. + i as f32 * 65., y + 11., 61., 11.), fill, 1.3, 1.);
            }
        }
        let can_remove = !running && !done && self.present.removable();
        let separate = !ONLY_REMOVE && !done && !self.removing;
        let title = match self.state {
            State::Done if self.removing => "Закрыть",
            State::Done => "Запустить ZZZvpn",
            State::Running if self.removing => "Удаление…",
            State::Running if repair => "Восстановление…",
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
            State::Ready if repair => "Восстановить",
            State::Ready if self.update => "Обновить",
            State::Ready => "Установить",
        };
        let ay = if running { action_y } else { (action_y - 25.).max(heading_y + msg_h + 49.) };
        let remove_next = self.removing && !done && self.present.removable();
        let main = d.rect(25., ay, 398., 60.);
        if self.action(ui, d, "install-button", main, title, !running, remove_next)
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
        if separate {
            if self.action(ui, d, "setup-remove", d.rect(25., ay + 72., 398., 51.), "Удалить", can_remove, true)
            {
                self.confirm = true;
                self.audio.play(Cue::Open);
            }
            if !self.present.removable() {
                d.word(224., ay + 144., "ZZZvpn не найден", 13.5, 340., c.muted, CC, Face::Caption);
            }
        }
        self.footer(&frame_canvas, width, height);
        self.wave.draw(&frame_canvas.p, rect);
        if self.confirm {
            let front = Canvas { p: parent.painter().clone(), ..frame_canvas.clone() };
            self.confirmation(parent, &front, rect);
        } else if let Some((r, text)) = self.tip
            && ui.input(|i| i.pointer.is_still() && i.pointer.time_since_last_movement() > 0.45)
        {
            crate::marquee::tooltip(&frame_canvas, rect, r, text);
        }
        if self.world.active || self.age < 1.6 || self.impact.moving() || running || self.native.dragging() {
            if self.prefs.eco || self.prefs.reduced {
                parent.ctx().request_repaint_after(Duration::from_millis(32));
            } else {
                parent.ctx().request_repaint();
            }
        }
    }

    fn header(&mut self, ui: &mut Ui, frame: &eframe::Frame, d: &Canvas, width: f32, wide: bool) {
        let c = d.c;
        let running = self.state == State::Running;
        let logo = self.world.pose(
            Id::unique("setup-logo"),
            Kind::Sticker,
            vec2(0.17, 0.07),
            (false, false, Vec2::ZERO),
            &self.prefs,
        );
        d.wordmark(85. + logo.delta.x, 28.5 + logo.delta.y, 0.85, logo.angle);
        let drag = ui.interact(d.rect(6., 4., width - 224., 46.), Id::unique("setup-drag"), Sense::drag());
        if drag.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
            self.native.begin(frame);
            ui.ctx().request_repaint();
        }
        let mut turn = ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O));
        for (i, (icon, text)) in [
            (if self.prefs.mute { Icon::AudioOff } else { Icon::AudioOn }, "Звук"),
            (if c.light { Icon::Moon } else { Icon::Sun }, "Тема"),
            (Icon::Rotate, "Повернуть окно · Ctrl+O"),
            (Icon::Minus, "Свернуть"),
            (Icon::Close, if running { "Свернуть до завершения" } else { "Закрыть" }),
        ]
        .into_iter()
        .enumerate()
        {
            let x = width - 26.5 - (4 - i) as f32 * 41.;
            let id = Id::unique(("tools", i));
            let hit = ui
                .interact(d.rect(x - 19.8, 5., 39.6, 41.), id, Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            hit.widget_info(|| WidgetInfo::labeled(Role::Button, hit.enabled(), text));
            let hot = hit.hovered() || hit.has_focus();
            if hot {
                self.tip = Some((hit.rect, text));
                ui.ctx().request_repaint_after(Duration::from_millis(460));
            }
            if i >= 3 {
                d.window_control(icon, x, 25.5, hot);
            } else {
                d.coin(x, 25.5, 14.4, hot);
                d.icon(icon, x, 25.5, 17.1, if hot { BLACK } else { PURE }, 0.);
            }
            if hit.has_focus() && !hit.hovered() {
                d.ring(x, 25.5, 16.3, 1.5, ORANGE);
            }
            if hit.clicked() {
                match i {
                    0 => self.prefs.mute = !self.prefs.mute,
                    1 => self.wave.start(ui.ctx(), hit.rect.center(), self.prefs.reduced, &mut self.prefs.light),
                    2 => turn = true,
                    3 => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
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
        if turn {
            self.native.suspend();
            crate::layout::rotate(
                ui.ctx(),
                frame,
                if wide { vec2(448., 790.) } else { vec2(928., 574.) },
                vec2(325., 430.),
            );
        }
        d.tag(d.rect(18., 63., 124., 32.), c.plate, 1.6, 1.85);
        d.word(80., 79., &format!("Версия {}", zzzvpn_core::display_version()), 14., 96., c.text, CC, Face::Control);
        #[cfg(feature = "installer")]
        self.sound_bar(ui, &d.shift(width - 480., 46.));
    }
    fn footer(&self, d: &Canvas, width: f32, height: f32) {
        if self.preview {
            d.tag(d.rect(width - 158., height - 38., 137., 25.), d.c.plate, 1.2, 1.);
            d.word(width - 90., height - 25.5, "ПРЕДПРОСМОТР", 11.3, 116., d.c.muted, CC, Face::Control);
        }
        d.line((width - 15., height - 5.), (width - 5., height - 15.), 1.8, d.c.muted);
        d.line((width - 8., height - 5.), (width - 5., height - 8.), 1.8, d.c.muted);
        d.border(d.p.clip_rect(), 0., 1., if d.c.light { alpha(BLACK, 0.6) } else { BLACK });
    }
    fn operation_icon(&self, ring: &Canvas, accent: Ink, spin: f32) {
        let symbol = match self.state {
            State::Failed(_) => Icon::Warn,
            State::Done => Icon::Check,
            _ if self.removing => Icon::Trash,
            _ if self.update && !self.present.complete() => Icon::Repair,
            _ if self.update => Icon::Refresh,
            _ => Icon::Down,
        };
        if symbol == Icon::Down {
            for (dy, ink) in [(2.1, BLACK), (0., accent)] {
                ring.fill(ring.rect(-8., dy - 44., 16., 64.), 6., ink);
                let path = [(-28., -4.), (0., 24.), (28., -4.)].map(|(x, y)| ring.xy(x, dy + y));
                ring.p.add(Shape::line(path.to_vec(), Stroke::new(15.5 * ring.k, ink)));
                for pt in path {
                    ring.p.circle_filled(pt, 7.75 * ring.k, ink);
                }
                ring.fill(ring.rect(-36., dy + 38., 72., 9.), 4.5, ink);
            }
        } else {
            let rotation = if symbol == Icon::Refresh { spin * 0.36 } else { 0. };
            ring.icon(symbol, 0., 2.3, 80., BLACK, rotation);
            ring.icon(symbol, 0., 0., 80., accent, rotation);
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
        let tone = if !enabled {
            ButtonTone::Disabled
        } else if danger {
            ButtonTone::Destructive
        } else {
            ButtonTone::Primary
        };
        let icon = if danger { Some(Icon::Trash) } else { None };
        d.button_face(r, icon, label, tone, over, active && hit.is_pointer_button_down_on());
        if active && hit.has_focus() && !hit.hovered() {
            d.border(r.expand(2. * d.k), 18., 2., ORANGE);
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
        d.fill(rect, 0., alpha(BLACK, 0.82));
        let wide = crate::layout::landscape(rect.size());
        let w = if wide { 528. } else { 413. };
        let h = if wide { 468. } else { 510. };
        let d = &Canvas { o: rect.center() - vec2(w, h) * d.k * 0.5, ..d.clone() };
        d.plate(d.rect(0., 0., w, h), 24., d.c.plate, 3.);
        d.tag(d.rect(19., 19., 61., 44.), CORAL, 1.8, 1.5);
        d.icon(Icon::Trash, 49.5, 41., 21., BLACK, 0.);
        d.word(88., 41., "Полностью удалить ZZZvpn?", 20.5, w - 108., d.c.text, LC, Face::Heading);
        d.wrap(25.,85.,w-50.,"Программа, сохранённые на этом ПК подписки, профили маршрутизации, серверы, избранное и настройки ZZZvpn будут удалены без возможности отмены. Подписки у провайдеров останутся действующими.",15.4,d.c.text);
        let note = h - 281.;
        d.panel(d.rect(22., note, w - 44., 103.), 15., d.c.raised, 1.8, 1.);
        d.icon(Icon::Warn, 49., note + 29., 22., d.c.warning, 0.);
        d.wrap(
            73.,
            note + 13.,
            w - 111.,
            "Затрагиваются все учётные записи Windows на этом ПК. Для удаления потребуются права администратора.",
            14.6,
            d.c.text,
        );
        let left = d.rect(23., h - 153., w - 46., 58.);
        let right = d.rect(23., h - 82., w - 46., 58.);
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
        d.panel(r, 17., d.c.plate, 1.85, 1.8);
        d.word(base, top, "Музыка", 13.8, 60., d.c.text, LC, Face::Control);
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
        d.panel(d.rect(x - 1., top - 3.85, span + 2., 7.7), 3.7, d.c.raised, 1.4, 0.);
        d.fill(d.rect(x, top - 2.5, pos - x, 5.), 2.5, foreground);
        d.dot(pos, top, 7.5, BLACK);
        d.dot(pos, top, 5.8, if self.prefs.mute { d.c.muted } else { YELLOW });
        d.word(457., top, &format!("{next}%"), 13., 39., d.c.text, Align2::RIGHT_CENTER, Face::Strong);
        self.music.sync(self.prefs.mute, self.music_level);
        if self.music.failed() {
            d.label(350., 65., "Музыка недоступна", 12., d.c.warning, CC);
        }
    }
}
impl eframe::App for Setup {
    #[cfg(all(feature = "ui-audit", feature = "installer"))]
    fn raw_input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        self.exercise_input(ctx, input);
    }
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        if !self.preview && ui.input(|i| i.viewport().close_requested()) && self.state == State::Running {
            ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
        }
        if ui.input(|i| i.viewport().minimized == Some(true)) {
            self.poll();
            self.last = Instant::now();
            self.native.suspend();
            return;
        }
        CentralPanel::default().frame(Frame::NONE).show(ui, |ui| self.paint(ui, frame));
        if let Some(snapshot) = &mut self.capture {
            snapshot.update(ui.ctx(), self.age);
        }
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
    assert!(!ui("--new").confirm);
    assert!(!ui("--new").present.removable());
    assert!(ui("--data").confirm && !ui("--data").present.update());
    assert!(ui("--update").present.complete());
    assert!(ui("--repair").present.update() && !ui("--repair").present.complete());
    for name in ["--new", "--update", "--repair", "--data"] {
        assert!(ui(name).preview);
    }
    for code in 31..=38 {
        assert_eq!(finished(code), State::Failed(code));
    }
}
