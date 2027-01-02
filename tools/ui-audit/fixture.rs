use crate::controller::{Action, read};
use crate::window::{Popup, Window};
use eframe::egui::*;
use std::io::Write;
use std::time::{Duration, Instant};
use zzzvpn_core::probe::Role as ProbeRole;
#[derive(Debug)]
struct LocalDrop(std::path::PathBuf);

impl DroppedFile for LocalDrop {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        panic!("Read the selected path with the normal size limit")
    }
}

struct FadeTrace {
    log: std::io::BufWriter<std::fs::File>,
    start: Instant,
    frame: usize,
    record: bool,
    segment: String,
    motion: std::io::BufWriter<std::fs::File>,
    rotor: std::io::BufWriter<std::fs::File>,
    selector: std::io::BufWriter<std::fs::File>,
    stream: Option<std::io::BufWriter<std::fs::File>>,
}
// Move only this isolated, input-transparent test window. The production
// motion sampler still reads its real HWND bounds and drives the springs.
struct Shake {
    origin: Pos2,
    start: Instant,
    length: Duration,
    amplitude: Vec2,
}
impl Shake {
    fn sample(&self, now: Instant) -> Option<Pos2> {
        let age = now.saturating_duration_since(self.start);
        if age >= self.length {
            return None;
        }
        let angle = age.as_secs_f32() * std::f32::consts::TAU;
        let envelope = crate::scene::smooth((self.length - age).as_secs_f32() / 0.14);
        Some(self.origin + vec2((angle * 2.35).sin(), (angle * 2.92).sin()) * self.amplitude * envelope)
    }
}

pub struct Fixture {
    list: std::collections::VecDeque<String>,
    next: Instant,
    point: Pos2,
    travel: Option<(Pos2, Pos2, Instant, Duration)>,
    shake: Option<Shake>,
    window_trace: Option<std::io::BufWriter<std::fs::File>>,
    pub frames: usize,
    pub targets: Vec<(String, Pos2)>,
    draws: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    prev: Instant,
    pub background_time: Option<f32>,
    fade: Option<FadeTrace>,
    film: Option<Movie>,
    pub edge: Vec2,
    pub clicks: u64,
    pub toggle_commands: u64,
    pub still_dial: bool,
    pub session_sample: Option<u64>,
    pub flow_live: bool,
    pub flow_clear: bool,
    power_phase: Option<zzzvpn_core::ipc::Phase>,
    auto_retry: bool,
    sample: usize,
    costs: Vec<(u128, u128)>,
    blocked_writer: Option<std::fs::File>,
}
impl Fixture {
    /// Only available to the isolated UI renderer. No provider or system
    /// configuration is touched when testing very long and very short waits.
    pub fn power_view(&self, v: std::sync::Arc<crate::controller::View>) -> std::sync::Arc<crate::controller::View> {
        use zzzvpn_core::ipc::Phase;
        let Some(phase) = self.power_phase else { return v };
        let mut copy = (*v).clone();
        copy.auto_pending = self.auto_retry;
        copy.status.phase = phase;
        copy.status.active_mode = (phase == Phase::Connected).then_some(v.mode);
        copy.status.message = (phase == Phase::Failed).then(|| "Связь с сервером прервалась.".to_string());
        std::sync::Arc::new(copy)
    }
    /// One row per drawn switch. Capture measurements in the same frame
    /// order as the WGPU recorder, without collecting motion on other pages.
    pub fn stream_sample(&mut self, time: f64, pose: [f32; 17], particles: impl Iterator<Item = [f32; 8]>) {
        let Some(trace) = self.fade.as_mut() else {
            return;
        };
        let out =
            trace.stream.get_or_insert_with(|| std::io::BufWriter::new(std::fs::File::create("stream.csv").unwrap()));
        write!(out, "{},{},{time:.8}", trace.frame, trace.segment).unwrap();
        for v in pose.into_iter().chain(particles.flatten()) {
            write!(out, ",{v:.6}").unwrap();
        }
        writeln!(out).unwrap();
    }
    pub fn schedule(&self, ctx: &Context) {
        ctx.request_repaint_after(self.next.saturating_duration_since(Instant::now()));
    }
    #[allow(clippy::too_many_arguments)]
    pub fn measure(
        &mut self,
        ctx: &Context,
        now: Instant,
        interval: f32,
        dim: &crate::backdrop::Dimming,
        scene: &crate::scene::Scene,
        v: &crate::controller::View,
        fx: &crate::power_fx::PowerFx,
    ) {
        if let Some(trace) = &mut self.fade {
            let time = now.duration_since(trace.start).as_micros();
            if let Some(output) = &mut self.window_trace
                && let Some(r) = ctx.input(|i| i.viewport().outer_rect)
            {
                writeln!(output, "{},{time},{},{:.2},{:.2}", trace.frame, trace.segment, r.left(), r.top()).unwrap();
            }
            writeln!(
                trace.log,
                "{},{time},{},{:.6},{:.6}",
                trace.frame,
                trace.segment,
                dim.page_opacity(),
                dim.menu_opacity()
            )
            .unwrap();
            write!(
                trace.rotor,
                "{},{time},{},{:?},{},",
                trace.frame, trace.segment, v.status.phase, self.toggle_commands
            )
            .unwrap();
            fx.trace_dial(&mut trace.rotor, scene);
            let (left, right, phase) = scene.route.plate();
            let button = |label| self.targets.iter().find(|(name, _)| name == label).map(|(_, p)| *p);
            if let (Some(a), Some(b)) = (button("Обычный"), button("Двойной VPN")) {
                let k = (b.x - a.x) / 207.75;
                writeln!(
                    trace.selector,
                    "{},{time},{},{},{},{:.6},{:.6},{:.6},{:.4},{:.4},{:.6},{:.4}",
                    trace.frame,
                    trace.segment,
                    v.double,
                    v.route_epoch,
                    scene.route.flow.x,
                    scene.route.flow.velocity(),
                    phase,
                    (a.x + b.x) * 0.5,
                    a.y + k * 0.1,
                    k,
                    ctx.pixels_per_point()
                )
                .unwrap();
            }
            writeln!(
                trace.motion,
                "{},{time},{},{:?},{},{:.5},{:.4},{:.4},{:.5},{:.3},{:.3},{},{:.3},{:.3},{}",
                trace.frame,
                trace.segment,
                v.status.phase,
                v.double,
                scene.route.layout(),
                left,
                right,
                scene.nav.index(),
                self.edge.x,
                self.edge.y,
                self.clicks,
                self.point.x,
                self.point.y,
                ctx.input(|i| i.pointer.primary_down())
            )
            .unwrap();
            if let Some(movie) = &self.film {
                movie.capture(ctx, self.point, trace.frame);
            } else if trace.record {
                screenshot(ctx, &format!("fade-{:04}", trace.frame));
            }
            trace.frame += 1;
        }
        if self.sample == 0 {
            return;
        }
        self.costs.push((now.elapsed().as_micros(), (interval * 1e6) as u128));
        self.sample -= 1;
        if self.sample == 0 {
            let mut rows = std::fs::File::create("frames.csv").unwrap();
            writeln!(rows, "render_us,interval_us").unwrap();
            for (cpu, dt) in &self.costs {
                writeln!(rows, "{cpu},{dt}").unwrap();
            }
        }
        ctx.request_repaint();
    }
    pub fn rendering(&mut self) {
        self.frames += 1;
        self.draws.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.targets.clear();
        self.edge = Vec2::ZERO;
    }
    pub fn start() -> Self {
        let script = std::fs::read_to_string("sequence.txt").expect("Missing local test sequence");
        Self {
            list: script.lines().filter(|s| !s.trim().is_empty()).map(String::from).collect(),
            next: Instant::now() + Duration::from_secs(1),
            point: pos2(4., 4.),
            travel: None,
            shake: None,
            window_trace: script
                .lines()
                .any(|line| line.starts_with("window-shake "))
                .then(|| std::io::BufWriter::new(std::fs::File::create("window.csv").unwrap())),
            frames: 0,
            draws: Default::default(),
            targets: Vec::new(),
            prev: Instant::now(),
            background_time: None,
            fade: None,
            film: std::env::var_os("ZZZVPN_AUDIT_RECORD_MOTION").map(|_| Movie::new()),
            edge: Vec2::ZERO,
            clicks: 0,
            toggle_commands: 0,
            still_dial: false,
            flow_live: false,
            flow_clear: false,
            session_sample: None,
            power_phase: script.lines().any(|s| s == "boot-online").then_some(zzzvpn_core::ipc::Phase::Connected),
            auto_retry: false,
            sample: 0,
            costs: Vec::new(),
            blocked_writer: None,
        }
    }
}
impl Window {
    pub fn inject(&mut self, ctx: &Context, input: &mut RawInput) {
        input.events.retain(|e| {
            !matches!(e, Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone | Event::Key { .. })
        });
        input.focused = true;
        let now = Instant::now();
        if let Some((a, b, begin, length)) = self.qa.travel {
            let t = ((now - begin).as_secs_f32() / length.as_secs_f32()).min(1.);
            let f = if self.qa.film.is_some() { crate::scene::smooth(t) } else { t };
            self.qa.point = a + (b - a) * f;
            input.events.push(Event::PointerMoved(self.qa.point));
            if t < 1. {
                ctx.request_repaint();
            } else {
                self.qa.travel = None;
            }
        }
        // Never capture the 160×28 Win32 iconic surface as an application
        // frame. Resume once Windows has restored the real client area.
        if input.viewports.get(&ViewportId::ROOT).is_some_and(|v| v.minimized == Some(true))
            || input.screen_rect.is_some_and(|r| r.width() < 200. || r.height() < 200.)
        {
            self.qa.next = now + Duration::from_millis(150);
            ctx.request_repaint_after(Duration::from_millis(250));
            return;
        }
        if let Some(shake) = &self.qa.shake {
            let at = shake.sample(now);
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(at.unwrap_or(shake.origin)));
            if at.is_none() {
                self.qa.shake = None;
            }
            ctx.request_repaint();
        }
        if self.qa.sample > 0 {
            input.events.push(Event::PointerMoved(pos2(146., 436.)));
            input.events.push(Event::MouseWheel {
                phase: TouchPhase::Move,
                source: MouseWheelSource::Wheel,
                unit: MouseWheelUnit::Point,
                delta: vec2(0., -95.),
                modifiers: Modifiers::NONE,
            });
            return;
        }
        if now < self.qa.next {
            ctx.request_repaint_after(self.qa.next - now);
            return;
        }
        let Some(cmd) = self.qa.list.pop_front() else {
            self.quit(ctx);
            return;
        };
        let mut args = cmd.split_whitespace();
        let mut ms = 120;
        let op = args.next().unwrap();
        let mut log = std::fs::OpenOptions::new().create(true).append(true).open("check.log").unwrap();
        if op == "shot" || op == "mark" {
            let v = self.qa.power_view(crate::controller::read(&self.shared));
            let state = format!(
                "page={} modal={:?} state={:?} A={:?} B={:?} double={} mode={:?} groups={} rows={} section={:?} light={} sort={:?} query_chars={} content_chars={} favorites={:?} order={:?} progress={} token={:?} checked={} staged={} result={:?} masked={} revealed={} client={:?} folds={:?} viewport={:?} ppp={:.2} frames={} elapsed_ms={}",
                self.page.name(),
                self.popup,
                v.status.phase,
                v.entry,
                v.selected().map(|r| r.id),
                v.double,
                v.mode,
                v.groups.len(),
                v.rows.len(),
                self.panels.expanded,
                self.settings.light,
                self.sort_open,
                self.directory.queries[self.list_scope()].chars().count(),
                self.input.chars().count(),
                self.settings.stars,
                v.groups.iter().map(|g| g.id).collect::<Vec<_>>(),
                self.checks.progress(),
                v.status.measurement.as_ref().map(|p| p.token),
                self.checks.has_run(),
                v.staging,
                v.notice.as_ref().map(|n| n.is_error),
                self.settings.masked,
                self.directory.revealed.is_some(),
                v.groups.first().map(|g| g.client),
                self.settings.collapsed,
                ctx.viewport_rect().size(),
                ctx.pixels_per_point(),
                self.qa.frames,
                self.qa.prev.elapsed().as_millis()
            );
            writeln!(
                log,
                "{cmd} {state} mode_menu={} mode_epoch={} active_mode={:?} kill_menu={} kill_confirm={} protection={:?} applying={} route_epoch={} toggles={} apps={} app_enabled={}",
                self.scene.mode_picker.is_open(crate::mode_picker::Menu::Mode),
                v.mode_epoch,
                v.status.active_mode,
                self.scene.mode_picker.is_open(crate::mode_picker::Menu::Protection),
                self.scene.mode_picker.confirming(),
                v.status.protection,
                v.applying,v.route_epoch,self.qa.toggle_commands,v.routing.applications.len(),v.routing.enabled_apps()
            )
            .unwrap();
            let key = cmd.split_whitespace().nth(1).unwrap();
            assert!(key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
            std::fs::write(
                format!("{key}.targets"),
                self.qa.targets.iter().map(|(s, p)| format!("{:.1} {:.1} {s}\n", p.x, p.y)).collect::<String>(),
            )
            .unwrap();
            self.qa.frames = 0;
            self.qa.prev = Instant::now();
        }
        match op {
            "click" | "hover" | "named-down" => {
                let label = args.collect::<Vec<_>>().join(" ");
                let (nth, label) =
                    label.split_once('|').map(|(n, s)| (n.parse::<usize>().unwrap(), s)).unwrap_or((1, label.as_str()));
                let Some((_, pt)) = self.qa.targets.iter().filter(|(s, _)| s.starts_with(label)).nth(nth - 1) else {
                    writeln!(log, "MISSING {cmd} {:?}", self.qa.targets).unwrap();
                    self.quit(ctx);
                    return;
                };
                // Resolve a named click again at mouse-down. A neighbouring
                // panel can have moved during the simulated approach. From
                // mouse-down through release the pointer stays at this point.
                // Raw taps, drags and coordinate checks do not use this path.
                if op == "named-down" && self.qa.point.distance(*pt) > 1. {
                    writeln!(log, "tracking {label} {:?} -> {pt:?}", self.qa.point).unwrap();
                }
                self.qa.point = *pt;
                input.events.push(Event::PointerMoved(*pt));
                if op == "named-down" {
                    input.events.push(Event::PointerButton {
                        pos: *pt,
                        button: PointerButton::Primary,
                        pressed: true,
                        modifiers: Default::default(),
                    });
                } else {
                    if op == "click" {
                        self.qa.list.push_front("up".into());
                        self.qa.list.push_front(format!("named-down {nth}|{label}"));
                    }
                    ms = 50;
                }
            }
            "block-prefs" => {
                use std::os::windows::fs::OpenOptionsExt;
                let local = std::env::current_dir().unwrap().join("profile").canonicalize().unwrap();
                assert_eq!(
                    local,
                    std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).canonicalize().unwrap()
                );
                let temp = local.join("ZZZvpn/demo.tmp");
                self.qa.blocked_writer = Some(
                    std::fs::OpenOptions::new()
                        .create(true)
                        .write(true)
                        .truncate(false)
                        .share_mode(0)
                        .open(temp)
                        .unwrap(),
                );
            }
            "unblock-prefs" => {
                self.qa.blocked_writer = None;
            }
            "check-prefs" => {
                let restored = crate::settings::Settings::load(true);
                let target = args.next() == Some("saved");
                assert_eq!(restored.collapsed.contains(&101), target);
                assert!(self.settings.collapsed.contains(&101));
            }
            "fade" => {
                let name = args.next().unwrap();
                if name == "end" {
                    self.qa.fade = None;
                } else {
                    let trace = self.qa.fade.get_or_insert_with(|| FadeTrace {
                        log: std::io::BufWriter::new(std::fs::File::create("dimming.csv").unwrap()),
                        start: now,
                        frame: 0,
                        record: std::env::var_os("ZZZVPN_AUDIT_RECORD_FADE").is_some(),
                        segment: String::new(),
                        motion: std::io::BufWriter::new(std::fs::File::create("motion.csv").unwrap()),
                        rotor: std::io::BufWriter::new(std::fs::File::create("rotor.csv").unwrap()),
                        selector: std::io::BufWriter::new(std::fs::File::create("selector.csv").unwrap()),
                        stream: None,
                    });
                    trace.segment = name.to_owned();
                }
            }
            "background" => {
                self.qa.background_time = args.next().map(|s| s.parse().unwrap());
            }
            "sample" => {
                self.qa.costs.clear();
                self.qa.sample = args.next().unwrap().parse().unwrap();
            }
            "boot-online" => {}
            "disc-still" => self.qa.still_dial = true,
            "session-ms" => self.qa.session_sample = args.next().map(|n| n.parse::<u64>().unwrap()),
            "flow-live" => self.qa.flow_live = true,
            "flow-dust" => self.qa.flow_clear = args.next() == Some("off"),
            "test-phase" => {
                use zzzvpn_core::ipc::Phase;
                let label = args.next().unwrap();
                self.qa.auto_retry = label == "retry";
                self.qa.power_phase = match label {
                    "off" => Some(Phase::Disconnected),
                    "starting" | "retry" => Some(Phase::Connecting),
                    "online" => Some(Phase::Connected),
                    "stopping" => Some(Phase::Disconnecting),
                    "failed" => Some(Phase::Failed),
                    "live" => None,
                    _ => panic!("invalid audit phase"),
                };
                if let Some(wait) = args.next() {
                    ms = wait.parse().unwrap();
                }
            }
            "tray" => {
                let duration = args.next().unwrap().parse::<u64>().unwrap();
                let show = self.audit_show_request();
                let wake = ctx.clone();
                let draws = self.qa.draws.clone();
                self.hide(ctx);
                std::thread::spawn(move || {
                    use std::sync::atomic::Ordering;
                    std::thread::sleep(Duration::from_millis(330));
                    let start = draws.load(Ordering::Relaxed);
                    let interval = duration.saturating_sub(330);
                    std::thread::sleep(Duration::from_millis(interval));
                    let end = draws.load(Ordering::Relaxed);
                    let mut log = std::fs::OpenOptions::new().append(true).open("check.log").unwrap();
                    writeln!(log, "tray ms={interval} frames={}", end - start).unwrap();
                    show();
                    wake.send_viewport_cmd(ViewportCommand::Visible(true));
                    wake.request_repaint();
                });
                ms = duration + 260;
            }
            "minimize" => {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                let wake = ctx.clone();
                let duration = args.next().unwrap().parse::<u64>().unwrap();
                let draws = self.qa.draws.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(350));
                    let start = draws.load(std::sync::atomic::Ordering::Relaxed);
                    let interval = duration.saturating_sub(350);
                    std::thread::sleep(Duration::from_millis(interval));
                    let end = draws.load(std::sync::atomic::Ordering::Relaxed);
                    let mut log = std::fs::OpenOptions::new().append(true).open("check.log").unwrap();
                    writeln!(log, "minimized ms={interval} frames={}", end - start).unwrap();
                    wake.send_viewport_cmd(ViewportCommand::Minimized(false));
                    wake.request_repaint();
                });
                ms = duration + 250;
            }
            "shiftwheel" => {
                input.events.push(Event::ModifiersChanged(Modifiers::SHIFT));
                input.events.push(Event::MouseWheel {
                    phase: TouchPhase::Move,
                    source: MouseWheelSource::Wheel,
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0., args.next().unwrap().parse().unwrap()),
                    modifiers: Modifiers::SHIFT,
                })
            }
            "releasekeys" => input.events.push(Event::ModifiersChanged(Modifiers::NONE)),
            "unfocus" => {
                input.events.push(Event::PointerGone);
            }
            "ctrl" => {
                let key = match args.next().unwrap() {
                    "1" => Key::Num1,
                    "2" => Key::Num2,
                    "3" => Key::Num3,
                    "4" => Key::Num4,
                    "5" => Key::Num5,
                    "6" => Key::Num6,
                    "a" => Key::A,
                    "o" => Key::O,
                    "b" => Key::B,
                    "i" => Key::I,
                    _ => panic!(),
                };
                input.events.push(Event::ModifiersChanged(Modifiers::CTRL));
                for pressed in [true, false] {
                    input.events.push(Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::CTRL,
                    });
                }
                self.qa.list.push_front("releasekeys".to_string());
            }
            "key" | "keyup" => {
                let key = match args.next().unwrap() {
                    "enter" => Key::Enter,
                    "space" => Key::Space,
                    "tab" => Key::Tab,
                    "arrow" | "right" => Key::ArrowRight,
                    "left" => Key::ArrowLeft,
                    "up" => Key::ArrowUp,
                    "down" => Key::ArrowDown,
                    "esc" => Key::Escape,
                    "f8" => Key::F8,
                    "back" => Key::Backspace,
                    _ => Key::End,
                };
                input.events.push(Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: op == "key",
                    repeat: false,
                    modifiers: Modifiers::NONE,
                });
            }
            "mode" => self.send(Action::SetMode(if args.next().unwrap() == "proxy" {
                zzzvpn_core::config::Mode::Proxy
            } else {
                zzzvpn_core::config::Mode::Tun
            })),
            "nocandidate" => {
                self.send(Action::RemoveServer(1));
            }
            "empty" => {
                for id in [101, 102, 103, 104] {
                    self.send(Action::RemoveSubscription(id));
                }
                for id in [5, 9, 10] {
                    self.send(Action::RemoveServer(id));
                }
            }
            "wait" => ms = args.next().unwrap().parse().unwrap(),
            "mark" => {}
            "zoom" => ctx.set_zoom_factor(args.next().unwrap().parse().unwrap()),
            "date" => self.time = args.next().unwrap().parse().unwrap(),
            "page" => {
                self.navigate(crate::window::PAGES[args.next().unwrap().parse::<usize>().unwrap()]);
            }
            "toggle" => self.send(Action::Toggle),
            "single" => self.send(Action::Single),
            "route" => self.show_section(crate::pages::Section::Routing),
            "double" => {
                let v = read(&self.shared);
                self.send(v.double_action());
            }
            "sort" => self.sort_open = Some(args.next().unwrap().parse().unwrap()),
            "nosort" => self.sort_open = None,
            "search" => self.directory.queries[0] = args.collect::<Vec<_>>().join(" "),
            "role" => {
                let scope = args.next().unwrap().parse::<usize>().unwrap();
                self.settings.order[scope].sort = crate::order::Sort::Fast;
            }
            "close" => self.dismiss(),
            "testall" => {
                let v = read(&self.shared);
                let role = crate::checks::list_role(&v, self.popup);
                let ids = v.rows.iter().filter(|r| r.subscription == Some(101)).map(|r| r.id).collect();
                self.start_check(&v, ids, role, Some(101));
            }
            "testa" => {
                let v = read(&self.shared);
                self.start_check(&v, vec![1], ProbeRole::Entry(3), None)
            }
            "testb" => {
                let v = read(&self.shared);
                self.start_check(&v, vec![3], ProbeRole::Exit(1), None)
            }
            "cancel" => self.cancel_check(),
            "modal" => {
                let m = match args.next().unwrap() {
                    "import" => Popup::Import,
                    "manage" => Popup::Manage(101),
                    "confirm" => Popup::DeleteGroup(101),
                    "delete" => Popup::Delete(1, Some(101)),
                    "details" => Popup::Details(1),
                    "demo" => Popup::Demo,
                    "error" => {
                        self.last_error = "Сервер не отвечает. Проверьте соединение и повторите попытку.".into();
                        Popup::Fault
                    }
                    _ => panic!("unknown dialog"),
                };
                self.open(m)
            }
            "eye" => self.show_link = !self.show_link,
            "off" => self.settings.reduced = false,
            "focus" => input.events.push(Event::Key {
                key: Key::Tab,
                physical_key: Some(Key::Tab),
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }),
            "wheel" => input.events.push(Event::MouseWheel {
                phase: TouchPhase::Move,
                source: MouseWheelSource::Wheel,
                unit: MouseWheelUnit::Point,
                delta: vec2(args.next().unwrap().parse().unwrap(), 0.),
                modifiers: Default::default(),
            }),
            "query" => {
                let i = args.next().unwrap().parse::<usize>().unwrap();
                self.directory.queries[i] = args.collect::<Vec<_>>().join(" ");
            }

            "focus-power" => {
                let target = ctx.data_mut(|d| d.get_temp::<Id>(Id::unique("qa-power"))).expect("missing power");
                ctx.memory_mut(|m| m.request_focus(target));
            }
            "physics-off" => self.settings.physics = false,
            "physics-on" => self.settings.physics = true,
            "swipe" => {
                let x = args.next().unwrap().parse().unwrap();
                let y = args.next().unwrap().parse().unwrap();
                let duration: u64 = args.next().unwrap().parse().unwrap();
                self.qa.travel = Some((self.qa.point, pos2(x, y), now, Duration::from_millis(duration)));
                ms = duration.max(1);
            }
            "tap" => {
                if let Some(delay) = args.next() {
                    ms = delay.parse().unwrap();
                }
                for pressed in [true, false] {
                    input.events.push(Event::PointerButton {
                        pos: self.qa.point,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    });
                }
            }
            "ctrlenterup" => {
                input.events.push(Event::Key {
                    key: Key::Enter,
                    physical_key: Some(Key::Enter),
                    pressed: false,
                    repeat: false,
                    modifiers: Modifiers::CTRL,
                });
                input.events.push(Event::ModifiersChanged(Modifiers::NONE));
            }
            "move" => {
                self.qa.point = pos2(args.next().unwrap().parse().unwrap(), args.next().unwrap().parse().unwrap());
                if let Some(delay) = args.next() {
                    ms = delay.parse().unwrap();
                }
                input.events.push(Event::PointerMoved(self.qa.point));
            }
            "down" | "up" => input.events.push(Event::PointerButton {
                pos: self.qa.point,
                button: PointerButton::Primary,
                pressed: op == "down",
                modifiers: Default::default(),
            }),
            "type" => input.events.push(Event::Text(args.collect::<Vec<_>>().join(" "))),
            "scroll" => input.events.push(Event::MouseWheel {
                phase: TouchPhase::Move,
                source: MouseWheelSource::Wheel,
                unit: MouseWheelUnit::Point,
                delta: vec2(0., args.next().unwrap().parse().unwrap()),
                modifiers: Default::default(),
            }),
            "esc" => input.events.push(Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }),
            "blur" => {
                input.focused = false;
                input.events.push(Event::WindowFocused(false));
            }
            "diag" => self.show_section(crate::pages::Section::Diagnostics),
            "top" => self.open(crate::window::Popup::Pick(crate::groups::Hop::Entry)),
            "pick" => self.open(crate::window::Popup::Quick),
            "triad" => {
                for id in [103, 104] {
                    self.send(crate::controller::Action::RemoveSubscription(id));
                }
                for id in [4, 3, 9, 10] {
                    self.send(crate::controller::Action::RemoveServer(id));
                }
            }
            "select" => self.send(crate::controller::Action::Select(args.next().unwrap().parse().unwrap())),
            "refresh" => self.send(crate::controller::Action::Refresh(101, None)),
            "offline" => self.send(crate::controller::Action::Simulate(crate::demo::Fault::Offline)),
            "fault" => self.send(crate::controller::Action::Simulate(crate::demo::Fault::Server)),
            "exe-drop" => {
                let app = std::env::current_exe().unwrap();
                input.dropped_files.push(std::sync::Arc::new(LocalDrop(app)));
            }
            "exe-fixture" => {
                let paths = args.collect::<Vec<_>>().join(" ");
                self.routing.fixture_executables(&paths);
            }
            "protect" => self.send(crate::controller::Action::SetProtection(zzzvpn_core::ipc::KillSwitch::Strict)),
            "protect-routed" => {
                self.send(crate::controller::Action::SetProtection(zzzvpn_core::ipc::KillSwitch::Routed))
            }
            "release" => self.send(crate::controller::Action::SetProtection(zzzvpn_core::ipc::KillSwitch::Off)),
            "edge" => self.open(crate::window::Popup::Pick(crate::groups::Hop::Exit)),
            "pair" => self.send(crate::controller::Action::Pair(
                args.next().unwrap().parse().unwrap(),
                args.next().unwrap().parse().unwrap(),
            )),
            "reduced" => self.settings.reduced = true,
            "eco" => self.settings.eco = true,
            "no-decor" => self.settings.decor = 0.,
            "ensure-started" => {
                let v = read(&self.shared);
                if v.status.phase == zzzvpn_core::ipc::Phase::Disconnected {
                    self.send(Action::Toggle);
                }
            }
            "long" => self.send(crate::controller::Action::Rename(
                101,
                Some("Очень длинное название подписки с серверами из нескольких стран".to_owned()),
            )),
            "dark" => self.settings.light = false,
            "light" => self.settings.light = true,
            "group" => {
                let v = read(&self.shared);
                let id = args.next().unwrap().parse::<u64>().unwrap();
                self.manage(v.groups.iter().find(|g| g.id == id).unwrap());
            }
            "typepaste" => input.events.push(Event::Paste(args.collect::<Vec<_>>().join(" "))),
            "config-paste" | "config-drop" => {
                for fixture in args {
                    const V3: &str = include_str!("../../crates/core/tests/fixtures/amneziawg-v3.conf");
                    let text = match fixture {
                        "routing-export" if op == "config-paste" => {
                            include_str!("../../crates/core/tests/fixtures/routing-export.json")
                        }
                        "wireguard" => include_str!("../../crates/core/tests/fixtures/wireguard.conf"),
                        "amneziawg" => include_str!("../../crates/core/tests/fixtures/amneziawg.conf"),
                        "amneziawg-v3" => V3,
                        "invalid-keepalive" => &V3.replace("25-35", "35-25"),
                        "invalid" => "[Interface]\nPrivateKey = not-a-real-key\n[Peer]\nEndpoint = bad.invalid:1",
                        _ => panic!("Unknown local config fixture"),
                    };
                    if op == "config-paste" {
                        input.events.push(Event::Paste(text.to_owned()));
                    } else {
                        let path = std::env::current_dir().unwrap().join(format!("{fixture}.conf"));
                        std::fs::write(&path, text).unwrap();
                        input.dropped_files.push(std::sync::Arc::new(LocalDrop(path)));
                    }
                }
            }
            "ctrlenter" => input.events.push(Event::Key {
                key: Key::Enter,
                physical_key: Some(Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::CTRL,
            }),
            "scale" => self.settings.scale = args.next().unwrap().parse().unwrap(),
            "reset" => {
                self.settings = crate::settings::Settings::default();
                self.settings.mute = true;
                self.settings.stars.extend([1, 3]);
            }
            "window-shake" => {
                let origin = input.viewports[&ViewportId::ROOT].outer_rect.expect("window position").min;
                let length = Duration::from_millis(args.next().unwrap().parse::<u64>().unwrap());
                let amplitude = vec2(args.next().unwrap().parse().unwrap(), args.next().unwrap().parse().unwrap());
                assert!(self.qa.shake.is_none() && amplitude.abs().max_elem() <= 140.);
                self.qa.shake = Some(Shake { origin, start: now, length, amplitude });
                ms = 0;
            }
            "size" => ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(
                args.next().unwrap().parse().unwrap(),
                args.next().unwrap().parse().unwrap(),
            ))),
            "max" => ctx.send_viewport_cmd(ViewportCommand::Maximized(args.next().unwrap() == "1")),
            "shot" => {
                ms = 260;
                let name = args.next().unwrap();
                screenshot(ctx, name);
            }
            _ => panic!("unknown command {cmd}"),
        }
        self.qa.next = now + Duration::from_millis(ms);
        ctx.request_repaint();
    }
}

pub fn populate(v: &mut crate::controller::View) {
    use std::sync::Arc;
    if std::env::var_os("QA_LONG_DIRECTORY").is_some() {
        let sample = v.rows[0].clone();
        for n in 11..=500 {
            let mut item = sample.clone();
            item.id = n;
            item.version = n;
            item.subscription = Some(101);
            item.is_selected = false;
            item.name = format!(
                "{} · Узел {n:03} · Дополнительное отделение",
                ["🇩🇪 Frankfurt", "RU Москва", "KR Сеул", "Местоположение неизвестно", "NL Амстердам"][n as usize % 5]
            );
            item.country = zzzvpn_core::country::code(&item.name).unwrap_or("");
            Arc::make_mut(&mut v.rows).push(item);
        }
    }
}

pub fn screenshot(ctx: &Context, name: &str) {
    assert!(name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
    let file = format!("{name}.png");
    ctx.request_screenshot(move |pixels| save_frame(file, &pixels));
}

fn save_frame(file: String, pixels: &ColorImage) {
    let buffer = std::io::BufWriter::new(std::fs::File::create(file).unwrap());
    let mut w = png::Encoder::new(buffer, pixels.width() as u32, pixels.height() as u32);
    w.set_color(png::ColorType::Rgba);
    w.set_depth(png::BitDepth::Eight);
    w.set_compression(png::Compression::Fastest);
    let mut out = w.write_header().unwrap();
    out.write_image_data(&pixels.pixels().iter().flat_map(|p| p.to_array()).collect::<Vec<_>>()).unwrap();
}

/// Draw an indicator at the same egui input position as the scripted
/// gesture. WGPU readback does not contain the operating system cursor.
/// Encoding runs on a bounded worker, outside the UI thread.
type MovieFrame = (usize, std::sync::Arc<ColorImage>);
struct Movie {
    queue: Option<std::sync::mpsc::SyncSender<MovieFrame>>,
    writer: Option<std::thread::JoinHandle<()>>,
}
impl Movie {
    fn new() -> Self {
        let (queue, frames) = std::sync::mpsc::sync_channel::<MovieFrame>(12);
        let writer = std::thread::spawn(move || {
            for (index, image) in frames {
                save_frame(format!("film-{index:05}.png"), &image);
            }
        });
        Self { queue: Some(queue), writer: Some(writer) }
    }
    fn capture(&self, ctx: &Context, point: Pos2, index: usize) {
        use crate::theme::{BLACK, PURE, YELLOW, alpha};
        let paint = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("audit-pointer")));
        let down = ctx.input(|i| i.pointer.primary_down());
        if down {
            paint.circle_filled(point, 13.4, alpha(YELLOW, 0.25));
            paint.circle_stroke(point, 13.4, Stroke::new(3.1, alpha(BLACK, 0.57)));
            paint.circle_stroke(point, 13.4, Stroke::new(1.7, YELLOW));
        }
        let k = if down { 0.92 } else { 1. };
        let pt = |x, y| point + vec2(x, y) * k;
        let outer =
            vec![pt(0., 0.), pt(0.7, 19.), pt(5.1, 14.9), pt(9.4, 23.2), pt(13.5, 21.1), pt(9.2, 13.1), pt(15.6, 13.)];
        let ink = if down { YELLOW } else { PURE };
        let mut mesh = Mesh::default();
        for p in &outer {
            mesh.colored_vertex(*p, ink);
        }
        for [a, b, c] in [[0, 1, 2], [0, 2, 5], [0, 5, 6], [2, 3, 4], [2, 4, 5]] {
            mesh.add_triangle(a, b, c);
        }
        paint.add(mesh);
        for (&a, &b) in outer.iter().zip(outer.iter().cycle().skip(1)) {
            paint.line_segment([a, b], Stroke::new(1.7, BLACK));
            paint.circle_filled(a, 0.84, BLACK);
        }
        let sink = self.queue.as_ref().unwrap().clone();
        ctx.request_screenshot(move |pixels| sink.send((index, pixels)).expect("write WGPU frame"));
        ctx.request_repaint();
    }
}
impl Drop for Movie {
    fn drop(&mut self) {
        self.queue.take();
        if let Some(writer) = self.writer.take() {
            writer.join().unwrap();
        }
    }
}
