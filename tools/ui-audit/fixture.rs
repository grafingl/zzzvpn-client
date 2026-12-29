use crate::controller::{Action, read};
use crate::window::{Popup, Window};
use eframe::egui::*;
use std::io::Write;
use std::time::{Duration, Instant};
use zzzvpn_core::probe::Role as ProbeRole;
struct FadeTrace {
    log: std::io::BufWriter<std::fs::File>,
    start: Instant,
    frame: usize,
    record: bool,
    segment: String,
}
pub struct Fixture {
    list: std::collections::VecDeque<String>,
    next: Instant,
    point: Pos2,
    travel: Option<(Pos2, Pos2, Instant, Duration)>,
    pub frames: usize,
    pub targets: Vec<(String, Pos2)>,
    draws: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    prev: Instant,
    pub background_time: Option<f32>,
    fade: Option<FadeTrace>,
    sample: usize,
    costs: Vec<(u128, u128)>,
    blocked_writer: Option<std::fs::File>,
}
impl Fixture {
    pub fn schedule(&self, ctx: &Context) {
        ctx.request_repaint_after(self.next.saturating_duration_since(Instant::now()));
    }
    pub fn measure(&mut self, ctx: &Context, now: Instant, interval: f32, dim: &crate::backdrop::Dimming) {
        if let Some(trace) = &mut self.fade {
            let time = now.duration_since(trace.start).as_micros();
            writeln!(
                trace.log,
                "{},{time},{},{:.6},{:.6}",
                trace.frame,
                trace.segment,
                dim.page_opacity(),
                dim.menu_opacity()
            )
            .unwrap();
            if trace.record {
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
    }
    pub fn start() -> Self {
        let script = std::fs::read_to_string("sequence.txt").expect("Missing local test sequence");
        Self {
            list: script.lines().filter(|s| !s.trim().is_empty()).map(String::from).collect(),
            next: Instant::now() + Duration::from_secs(1),
            point: pos2(4., 4.),
            travel: None,
            frames: 0,
            draws: Default::default(),
            targets: Vec::new(),
            prev: Instant::now(),
            background_time: None,
            fade: None,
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
            self.qa.point = a + (b - a) * t;
            if t < 1. {
                ctx.request_repaint();
            } else {
                self.qa.travel = None;
            }
        }
        if self.qa.travel.is_some() {
            input.events.push(Event::PointerMoved(self.qa.point));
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
            let v = crate::controller::read(&self.shared);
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
            writeln!(log, "{cmd} {state}").unwrap();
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
            "click" | "hover" => {
                let label = args.collect::<Vec<_>>().join(" ");
                let (nth, label) =
                    label.split_once('|').map(|(n, s)| (n.parse::<usize>().unwrap(), s)).unwrap_or((1, label.as_str()));
                let Some((_, pt)) = self.qa.targets.iter().filter(|(s, _)| s.starts_with(label)).nth(nth - 1) else {
                    writeln!(log, "MISSING {cmd} {:?}", self.qa.targets).unwrap();
                    self.quit(ctx);
                    return;
                };
                self.qa.point = *pt;
                input.events.push(Event::PointerMoved(*pt));
                if op == "click" {
                    self.qa.list.push_front("up".into());
                    self.qa.list.push_front("down".into());
                }
                ms = 50;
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
                    "arrow" => Key::ArrowRight,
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
            "protect" => self.send(crate::controller::Action::SetProtection(true)),
            "release" => self.send(crate::controller::Action::SetProtection(false)),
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
    ctx.request_screenshot(move |pixels| {
        let buffer = std::io::BufWriter::new(std::fs::File::create(file).unwrap());
        let mut w = png::Encoder::new(buffer, pixels.width() as u32, pixels.height() as u32);
        w.set_color(png::ColorType::Rgba);
        w.set_depth(png::BitDepth::Eight);
        w.set_compression(png::Compression::Fastest);
        let mut out = w.write_header().unwrap();
        out.write_image_data(&pixels.pixels().iter().flat_map(|p| p.to_array()).collect::<Vec<_>>()).unwrap();
    });
}
