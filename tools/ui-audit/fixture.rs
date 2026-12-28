use crate::controller::{Action, read};
use crate::window::{Popup, Window};
use eframe::egui::*;
use std::io::Write;
use std::time::{Duration, Instant};
use zzzvpn_core::probe::Role as ProbeRole;
pub struct Fixture {
    list: std::collections::VecDeque<String>,
    next: Instant,
    point: Pos2,
    travel: Option<(Pos2,Pos2,Instant,Duration)>,
    pub frames: usize,
    prev: Instant,
}
impl Fixture {
    pub fn start() -> Self {
        let script = std::fs::read_to_string("sequence.txt").expect("Missing local test sequence");
        Self {
            list: script.lines().filter(|s| !s.trim().is_empty()).map(String::from).collect(),
            next: Instant::now() + Duration::from_secs(1),
            point: pos2(1030., 112.),
            travel:None,
            frames: 0,
            prev: Instant::now(),
        }
    }
}
impl Window {
    pub fn inject(&mut self, ctx: &Context, input: &mut RawInput) {
        input.events.retain(|e| {
            !matches!(e, Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone | Event::Key { .. })
        });
        input.focused = true;
        if let Some(v) = input.viewports.get_mut(&ViewportId::ROOT) {
            v.minimized = Some(false);
            v.focused = Some(true);
        }
        let now=Instant::now();
        if let Some((a,b,begin,length))=self.qa.travel{
            let t=((now-begin).as_secs_f32()/length.as_secs_f32()).min(1.);
            self.qa.point=a+(b-a)*t;
            if t<1.{ctx.request_repaint();}else{self.qa.travel=None;}
        }
        input.events.push(Event::PointerMoved(self.qa.point));
        if now < self.qa.next {
            ctx.request_repaint_after(self.qa.next - now);
            return;
        }
        let Some(cmd) = self.qa.list.pop_front() else {
            self.quit(ctx);
            return;
        };
        let mut args = cmd.split_whitespace();
        let mut ms = 92;
        let op = args.next().unwrap();
        let mut log = std::fs::OpenOptions::new().create(true).append(true).open("check.log").unwrap();
        if op == "shot" || op == "mark" {
            let v = crate::controller::read(&self.shared);
            writeln!(log,"{} page={} modal={:?} state={:?} A={:?} B={:?} double={} mode={:?} groups={} rows={} tab={} theme={} login={} auto={} FPS={:.1}",cmd,self.page.name(),self.popup,v.status.phase,v.entry,v.selected().map(|r|r.id),v.double,v.mode,v.groups.len(),v.rows.len(),self.tab,self.settings.light,self.settings.launch_at_login,self.settings.connect_at_login,self.qa.frames as f32/self.qa.prev.elapsed().as_secs_f32()).unwrap();
            writeln!(log,"    portrait={} scale={} results={} sort={:?} query_chars={} content_chars={} profiles={} route={} viewport={:?}",self.settings.vertical,self.settings.scale,self.checks.progress(),self.sort_open,self.query.chars().count(),self.input.chars().count(),v.routing.profiles.len(),v.status.active_routing.is_some(),ctx.viewport_rect().size()).unwrap();
            writeln!(log,"    order={:?} hidden_groups={:?} chosen={:?} pending={} sound_off={} focused={} force_reduced={} animation_s={:.3} t={}",v.groups.iter().map(|g|g.id).collect::<Vec<_>>(),self.settings.collapsed,self.settings.order.iter().map(|s|s.sort).collect::<Vec<_>>(),self.checks.has_run(),self.settings.mute,ctx.memory(|m|m.focused().is_some()),self.settings.reduced,self.time,self.timer).unwrap();
            writeln!(log,"    device_enabled={} library={} report={:?} report_rows={}",v.device.enabled,v.device.entries.len(),v.status.device.state,v.status.device.rows.len()).unwrap();
            self.qa.frames = 0;
            self.qa.prev = Instant::now();
        }
        match op {
            "fp-open" => self.open(Popup::Device),
            "fp-active" => {
                let mut lib = zzzvpn_core::device::Library::default();
                lib.enabled = true;
                let profile = lib.entries.get_mut(&1).unwrap();
                use zzzvpn_core::device::{Field, Mode, Rule};
                profile.rules.insert(Field::Location, Rule::with(Mode::Exit, Field::Location));
                profile.rules.insert(Field::Rtc, Rule::with(Mode::Tunnel, Field::Rtc));
                profile.regions.insert("US".into(), "en-US".into());
                profile.regions.insert("FI".into(), "fi-FI".into());
                self.send(Action::Device(910, Box::new(lib)));
            }
            "fp-key" => {
                input.events.push(Event::ModifiersChanged(Modifiers::CTRL));
                input.events.push(Event::Key {
                    key: Key::I,
                    physical_key: Some(Key::I),
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::CTRL,
                });
            }
            "ctrlrotate" => {
                input.events.push(Event::ModifiersChanged(Modifiers::CTRL));
                input.events.push(Event::Key {
                    key: Key::O,
                    physical_key: Some(Key::O),
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::CTRL,
                });
            }
            "ctrlrotateup" => {
                input.events.push(Event::ModifiersChanged(Modifiers::NONE));
                input.events.push(Event::Key {
                    key: Key::O,
                    physical_key: Some(Key::O),
                    pressed: false,
                    repeat: false,
                    modifiers: Modifiers::CTRL,
                });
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
            "tab" => {
                self.tab = args.next().unwrap().parse().unwrap();
            }
            "toggle" => self.send(Action::Toggle),
            "single" => self.send(Action::Single),
            "route" => {
                self.open(Popup::Routing);
                self.routing = Default::default();
                let mode = args.next().unwrap();
                if mode != "list" {
                    self.routing.fixture(&read(&self.shared), mode);
                }
            }
            "portrait" => {
                if !self.settings.vertical {
                    self.rotate(ctx);
                }
            }
            "landscape" => {
                if self.settings.vertical {
                    self.rotate(ctx);
                }
            }
            "rotate" => self.rotate(ctx),
            "menu" => self.expand(),
            "sort" => self.sort_open = Some(args.next().unwrap().parse().unwrap()),
            "nosort" => self.sort_open = None,
            "search" => self.query = args.collect::<Vec<_>>().join(" "),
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
                    "protect" => Popup::Protection,
                    "reset" => Popup::Reset,
                    "delete" => Popup::Delete(1, Some(101)),
                    "details" => Popup::Details(1),
                    "demo" => Popup::Demo,
                    "error" => {
                        self.last_error = "Сервер не отвечает. Проверьте соединение и повторите попытку.".into();
                        Popup::Fault
                    }
                    _ => Popup::Diagnostics,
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

            "focus-power"=>{
                let target=ctx.data_mut(|d|d.get_temp::<Id>(Id::unique("power-fixture-id"))).expect("missing power");
                ctx.memory_mut(|m|m.request_focus(target));
            }
            "physics-off"=>self.settings.physics=false,
            "physics-on"=>self.settings.physics=true,
            "swipe"=>{
                let x=args.next().unwrap().parse().unwrap();
                let y=args.next().unwrap().parse().unwrap();
                let duration:u64=args.next().unwrap().parse().unwrap();
                self.qa.travel=Some((self.qa.point,pos2(x,y),now,Duration::from_millis(duration)));
                ms=duration.max(1);
            }
            "tap"=>{
                for pressed in [true,false]{
                    input.events.push(Event::PointerButton{pos:self.qa.point,button:PointerButton::Primary,pressed,modifiers:Default::default()});
                }
            }
            "ctrlenterup"=>{
                input.events.push(Event::Key{key:Key::Enter,physical_key:Some(Key::Enter),pressed:false,repeat:false,modifiers:Modifiers::CTRL});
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
            "diag" => self.open(crate::window::Popup::Diagnostics),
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
            "group" => self.open(crate::window::Popup::Manage(args.next().unwrap().parse().unwrap())),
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
                self.settings = crate::settings::Settings { vertical: false, ..Default::default() };
                self.settings.mute = true;
                self.settings.stars.extend([1, 3]);
            }
            "size" => ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(
                args.next().unwrap().parse().unwrap(),
                args.next().unwrap().parse().unwrap(),
            ))),
            "max" => ctx.send_viewport_cmd(ViewportCommand::Maximized(args.next().unwrap() == "1")),
            "shot" => {
                let name = args.next().unwrap();
                assert!(name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
                let file = format!("{name}.png");
                ctx.request_screenshot(move |pixels| {
                    let buffer = std::io::BufWriter::new(std::fs::File::create(file).unwrap());
                    let mut w = png::Encoder::new(buffer, pixels.width() as u32, pixels.height() as u32);
                    w.set_color(png::ColorType::Rgba);
                    w.set_depth(png::BitDepth::Eight);
                    w.set_compression(png::Compression::Fastest);
                    let mut out = w.write_header().unwrap();
                    out.write_image_data(&pixels.pixels().iter().flat_map(|p| p.to_array()).collect::<Vec<_>>())
                        .unwrap();
                });
            }
            _ => panic!(),
        }
        self.qa.next = now + Duration::from_millis(ms);
        ctx.request_repaint();
    }
}
