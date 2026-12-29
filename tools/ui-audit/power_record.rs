//! Compiled only in a temporary copy of the isolated offline recorder.
use crate::{art::Canvas, controller::Action, theme::Ink, window::Window};
use eframe::egui::*;
use std::{
    fs::File,
    io::{BufWriter, Write},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicI32, Ordering::Relaxed},
        mpsc::SyncSender,
    },
    time::Instant,
};
use windows_sys::Win32::Foundation::POINT;

const DURATION: f64 = 18.6;
const VERIFY: f64 = 39.8;
const FPS: f64 = 60.;
static LEFT: AtomicI32 = AtomicI32::new(0);
static TOP: AtomicI32 = AtomicI32::new(0);
static WINDOW_X: AtomicI32 = AtomicI32::new(0);
static WINDOW_Y: AtomicI32 = AtomicI32::new(0);
static SCENE: OnceLock<Mutex<Scene>> = OnceLock::new();
fn scene() -> std::sync::MutexGuard<'static, Scene> {
    SCENE.get_or_init(|| Mutex::new(Scene::new())).lock().unwrap()
}
pub fn physical_position(x: i32, y: i32) {
    WINDOW_X.store(x, Relaxed);
    WINDOW_Y.store(y, Relaxed);
}
// Native::begin and Native::sample use this gesture only in the recorder.
// SetWindowPos, GetWindowRect and the native force detector are unmodified.
pub fn cursor(p: &mut POINT) -> i32 {
    p.x = 740 + LEFT.load(Relaxed);
    p.y = 360 + TOP.load(Relaxed);
    1
}
struct Writer {
    tx: SyncSender<(usize, Vec<u8>)>,
    thread: std::thread::JoinHandle<()>,
}
impl Writer {
    fn new(w: usize, h: usize) -> Self {
        use std::{
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        let ffmpeg = std::env::var_os("QA_FFMPEG").unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel::<(usize, Vec<u8>)>(18);
        let thread = std::thread::spawn(move || {
            let mut child = Command::new(ffmpeg)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-nostdin",
                    "-y",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgba",
                    "-video_size",
                    &format!("{w}x{h}"),
                    "-framerate",
                    "60",
                    "-i",
                    "pipe:0",
                    "-an",
                    "-c:v",
                    "libx264rgb",
                    "-threads",
                    "4",
                    "-preset",
                    "ultrafast",
                    "-qp",
                    "0",
                    "-pix_fmt",
                    "bgr0",
                    "base.mkv",
                ])
                .creation_flags(0x08000000)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            let mut pipe = child.stdin.take().unwrap();
            for (count, data) in rx {
                for _ in 0..count {
                    pipe.write_all(&data).unwrap();
                }
            }
            drop(pipe);
            assert!(child.wait().unwrap().success());
        });
        Self { tx, thread }
    }
    fn finish(self) {
        drop(self.tx);
        self.thread.join().unwrap();
    }
}
struct Scene {
    clock: Instant,
    t: f64,
    pressed: bool,
    cursor: Pos2,
    movie: bool,
    previous: f64,
    capture: Option<u64>,
    stream: Option<Writer>,
    sent: usize,
    out: BufWriter<File>,
    closed: bool,
    samples: std::collections::BTreeMap<u64, Snapshot>,
}
impl Scene {
    fn new() -> Self {
        let mut out = BufWriter::new(File::create("frames.csv").unwrap());
        writeln!(out,"request,frame,render_s,clip_frame,repeat,x,y,width,height,mouse_x,mouse_y,down,dial_x,dial_y,k,r,g,b,mark0,mark1,mark2,face_hash,body_hash,icon_hash,label_hash,bright,shielded").unwrap();
        Self {
            clock: Instant::now(),
            t: -1.,
            pressed: false,
            cursor: pos2(12., 304.),
            previous: -5.,
            samples: Default::default(),
            movie: std::env::var_os("QA_MOVIE").is_some(),
            capture: None,
            stream: None,
            sent: 0,
            out,
            closed: false,
        }
    }
}
fn mix(t: f64, a: f64, b: f64) -> f32 {
    let f = ((t - a) / (b - a)).clamp(0., 1.);
    (f * f * (3. - 2. * f)) as f32
}
fn interpolate(t: f64, path: &[(f64, f32, f32)]) -> Pos2 {
    for pair in path.windows(2) {
        let [(a, x, y), (b, q, r)] = [pair[0], pair[1]];
        if t <= b {
            return pos2(x, y) + vec2(q - x, r - y) * mix(t, a, b);
        }
    }
    let (_, x, y) = path[path.len() - 1];
    pos2(x, y)
}
fn gesture(t: f64) -> (Pos2, bool, Vec2) {
    let p = interpolate(
        t,
        &[
            (0.,15.00,304.20),
            (1.50,39.20,311.90),
            (2.40,165.70,247.00),
            (2.96,276.80,286.60),
            (3.20,350.50,277.80),
            (3.50,98.60,314.10),
            (3.82,336.20,245.90),
            (4.11,253.70,315.20),
            (4.53,121.70,259.10),
            (5.04,121.70,259.10),
            (5.55,27.10,292.10),
            (6.76,45.80,239.30),
            (7.96,38.10,205.20),
            (9.13,66.70,243.70),
            (10.03,244.,28.),
            (12.81,244.,28.),
            (13.47,381.30,252.50),
            (14.63,326.30,302.00),
            (15.09,326.30,302.00),
            (15.63,409.90,320.70),
            (16.74,407.70,293.20),
            (18.5,433.00,249.20),
        ],
    );
    let down = (4.73..4.93).contains(&t) || (10.19..12.71).contains(&t) || (14.78..14.97).contains(&t);
    let delta = interpolate(
        t,
        &[
            (10.34, 0., 0.),
            (10.59, 141., -22.),
            (10.96, 141., -22.),
            (11.34, -143., 18.),
            (11.64, -143., 18.),
            (11.96, 72., -13.),
            (12.16, 72., -13.),
            (12.46, 0., 0.),
        ],
    )
    .to_vec2();
    (p, down, delta)
}
impl Window {
    pub fn bench_input(&mut self, ctx: &Context, input: &mut RawInput) {
        let mut scene = scene();
        let t = scene.clock.elapsed().as_secs_f64() - 1.6;
        let old = scene.previous;
        scene.t = t;
        scene.previous = t;
        if t > if scene.movie { DURATION } else { VERIFY } {
            if t > if scene.movie { DURATION + 0.42 } else { VERIFY + 0.42 } && !scene.closed {
                scene.closed = true;
                if let Some(writer) = scene.stream.take() {
                    writer.finish();
                }
                scene.out.flush().unwrap();
                self.quit(ctx);
            }
            ctx.request_repaint();
            return;
        }
        let (mut point, mut down, delta) = if scene.movie {
            gesture(t)
        } else if t < 15.32 {
            (pos2(12., 140.), false, Vec2::ZERO)
        } else {
            gesture(t - 15.32)
        };
        if !scene.movie {
            if old < 34.3 && t >= 34.3 {
                self.send(Action::Simulate(crate::demo::Fault::Server));
            }
            if old < 35.3 && t >= 35.3 {
                self.dismiss();
            }
            if old < 36.25 && t >= 36.25 {
                self.send(Action::Toggle);
            }
            if t > 33.95 {
                point = pos2(432., 321.);
                down = false;
            }
        }
        LEFT.store(delta.x.round() as i32, Relaxed);
        TOP.store(delta.y.round() as i32, Relaxed);
        input.focused = true;
        input.events.clear();
        if let Some(v) = input.viewports.get_mut(&ViewportId::ROOT) {
            v.focused = Some(true);
            v.minimized = Some(false);
        }
        let pos = point;
        scene.cursor = pos;
        input.events.push(Event::PointerMoved(pos));
        if scene.pressed != down {
            input.events.push(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: down,
                modifiers: Default::default(),
            });
            scene.pressed = down;
        }
    }
    pub fn bench_pointer(&self, ctx: &Context) {
        let sc = scene();
        let layer = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("qa-window-pointer")));
        if !sc.movie {
            // A frame code in the corner of the analysis-only surface. The video
            // never contains this stamp. Do not infer the rendered status from
            // the colour at the three mark locations.
            let n = ctx.cumulative_frame_nr();
            let stamp = Color32::from_rgb((n >> 8) as u8, n as u8, 0x93);
            layer.rect_filled(Rect::from_min_size(pos2(7., 7.), vec2(8., 8.)), 0., stamp);
            return;
        }
        let k = if sc.pressed { 1.28 } else { 1.49 };
        let tip = sc.cursor;
        let shape = |offset: Vec2| {
            [(0., 0.), (0., 20.), (5.2, 15.), (9.3, 23.5), (13., 21.7), (8.9, 13.4), (16., 13.4)]
                .map(|(x, y)| tip + offset + vec2(x, y) * k)
        };
        let shadow = shape(vec2(1.6, 2.4));
        layer.add(Shape::closed_line(shadow.to_vec(), Stroke::new(4.3, Color32::from_black_alpha(65))));
        let points = shape(Vec2::ZERO);
        let mut body = Mesh::default();
        for point in points {
            body.colored_vertex(point, Color32::WHITE);
        }
        for tri in [[0, 1, 2], [0, 2, 5], [0, 5, 6], [2, 3, 4], [2, 4, 5]] {
            body.add_triangle(tri[0], tri[1], tri[2]);
        }
        layer.add(body);
        layer.add(Shape::closed_line(points.to_vec(), Stroke::new(1.8, Color32::BLACK)));
    }
}
// Read back the actual composited disk, including the area below the sign.
#[derive(Clone, Copy)]
struct Snapshot {
    tick: u64,
    t: f64,
    corner: (i32, i32),
    mouse: Pos2,
    down: bool,
    o: Pos2,
    k: f32,
    ink: Ink,
    shielded: bool,
}
fn hash(prev: &mut u64, pixel: Color32) {
    let value = u32::from_le_bytes(pixel.to_array()) as u64;
    *prev = prev.wrapping_mul(65599).wrapping_add(value);
}
impl Scene {
    fn save(&mut self, request: u64, im: &ColorImage) {
        if self.closed {
            return;
        }
        let (w, h) = (im.width(), im.height());
        let shown = if self.movie {
            request + 1
        } else {
            let tag = im.pixels()[11 * w + 11];
            assert_eq!(tag.b(), 0x93, "frame code missing");
            ((tag.r() as u64) << 8) + tag.g() as u64
        };
        let Some(&capture) = self.samples.get(&shown) else { return };
        if capture.t < 0. || capture.t >= if self.movie { DURATION } else { VERIFY } {
            return;
        }
        let Snapshot { tick, t, corner: (wx, wy), mouse, down, o, k, ink, shielded } = capture;
        let mut repeat = 0;
        let saved = self.sent;
        let [red, green, blue, _] = ink.to_array();
        let data = im.pixels();
        let mut marks = [0; 3];
        for i in 0..3 {
            // Reject compact foreground marks, not the thin continuous
            // annular highlight that now crosses the old dot locations.
            let center = o + vec2(-9. + 9. * i as f32, 64.) * k;
            let bright_at = |x: usize, y: usize| {
                let pixel = data[y * w + x];
                red.abs_diff(pixel.r()) <= 11 && green.abs_diff(pixel.g()) <= 11 && blue.abs_diff(pixel.b()) <= 11
            };
            let span = (k * 4.7).ceil() as usize;
            for y in ((center.y - k * 7.).max(0.) as usize)..((center.y + k * 7.).ceil() as usize).min(h) {
                for x in ((center.x - k * 3.9).max(0.) as usize)..((center.x + k * 3.9).ceil() as usize).min(w) {
                    if bright_at(x,y)
                        && (y + 1 < h && bright_at(x,y+1) || y > 0 && bright_at(x,y-1))
                        && !bright_at(x.saturating_sub(span), y)
                        && !bright_at((x+span).min(w-1), y) {
                        marks[i] += 1;
                    }
                }
            }
        }
        let (mut band, mut casing, mut icon, mut label, mut bright) = (0u64, 0u64, 0u64, 0u64, 0u32);
        if !self.movie && t <= 15.2 {
            for y in ((o.y - k * 120.).max(0.) as usize)..((o.y + k * 179.) as usize).min(h) {
                let dy = (y as f32 + 0.5 - o.y) / k;
                for x in ((o.x - k * 168.).max(0.) as usize)..((o.x + k * 168.) as usize).min(w) {
                    let dx = (x as f32 + 0.5 - o.x) / k;
                    let pixel = data[y * w + x];
                    let r = dx * dx + dy * dy;
                    let sy = dy - 4.2;
                    let sign = dx * dx + sy * sy;
                    if (53. * 53. ..79. * 79.).contains(&r)
                        && !(dx.abs() < 21. && dy > 51.)
                        && !(dx.abs() < 15. && dy < -35.)
                    {
                        hash(&mut band, pixel);
                        if pixel.g() >= 70 {
                            bright += 1;
                        }
                    } else if (84. * 84. ..116. * 116.).contains(&r) {
                        hash(&mut casing, pixel);
                    } else if (sy > -25. && (36. * 36. ..41. * 41.).contains(&sign))
                        || (dx.abs() < 4. && (-48. ..-14.).contains(&dy))
                    {
                        hash(&mut icon, pixel);
                    } else if dy > 141. && dy < 178. {
                        hash(&mut label, pixel);
                    }
                }
            }
        }
        if self.movie {
            let target = (t * FPS).floor() as usize + 1;
            if target > self.sent {
                repeat = target - self.sent;
                self.stream.get_or_insert_with(|| Writer::new(w, h)).tx.send((repeat, im.as_raw().to_vec())).unwrap();
                self.sent = target;
            }
        }
        let [m0, m1, m2] = marks;
        writeln!(self.out,"{request},{tick},{t:.6},{saved},{repeat},{wx},{wy},{w},{h},{:.3},{:.3},{down},{:.4},{:.4},{k:.5},{red},{green},{blue},{m0},{m1},{m2},{band:x},{casing:x},{icon:x},{label:x},{bright},{shielded}",mouse.x,mouse.y,o.x,o.y).unwrap();
    }
}

static MODAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn modal(show: bool) {
    MODAL.store(show, Relaxed);
}
pub fn measure(d: &Canvas, ink: Ink) {
    let mut scene = scene();
    let t = scene.t;
    let ctx = d.p.ctx();
    let id = ctx.cumulative_frame_nr();
    if t < -0.07
        || t >= (if scene.movie { DURATION } else { VERIFY }) + 0.07
        || scene.capture == Some(id)
        || scene.closed
    {
        return;
    }
    scene.capture = Some(id);
    let scale = ctx.pixels_per_point();
    let sample = Snapshot {
        tick: id,
        t,
        corner: (WINDOW_X.load(Relaxed), WINDOW_Y.load(Relaxed)),
        mouse: scene.cursor * scale,
        down: scene.pressed,
        o: d.o * scale,
        k: d.k * scale,
        ink,
        shielded: MODAL.load(Relaxed),
    };
    scene.samples.insert(id, sample);
    while scene.samples.len() > 48 {
        scene.samples.pop_first();
    }
    drop(scene);
    ctx.request_screenshot(move |pixels| crate::power_record::scene().save(id, &pixels));
}
