//! Only the two radio buttons interact. The black hole is drawn in the
//! switch's local coordinates, in units of one strip height about the join.
use crate::{
    art::{Canvas, Icon},
    audio::Cue,
    controller::{Action, View},
    physics::{Kind, Spring},
    scene::{pulse, smooth},
    theme::{Ink, PURE, rgb},
    visual::Face,
    window::Window,
};
use eframe::egui::*;
use std::f32::consts::{PI, TAU};

mod idle;
mod surface;
#[cfg(test)]
mod tests;

const X: f32 = 18.;
const WIDTH: f32 = 415.5;
const JOIN: f32 = X + WIDTH * 0.5;
const HEIGHT: f32 = 38.;
const HALF: f32 = (WIDTH * 0.5 - 1.6) / HEIGHT;
const CORE: f32 = 0.455;
const TIP: f32 = 0.94;
const ROOT: f32 = 1.335;
const CAP: f32 = 0.565;
const YELLOW: Ink = rgb(0xffe505);
const INK: Ink = Color32::BLACK;
const NAMES: [&str; 2] = ["Обычный", "Двойной VPN"];

/// A horizontal cross-section of one continuous strip, top to bottom.
#[derive(Clone, Copy, Debug)]
struct Band {
    x: f32,
    top: f32,
    bottom: f32,
}
impl Band {
    fn new(x: f32, top: f32, bottom: f32) -> Self {
        Self { x, top, bottom }
    }
    fn height(self) -> f32 {
        self.bottom - self.top
    }
}

#[derive(Clone, Copy, Debug)]
struct Arm {
    sign: f32,
    open: f32,
    join: f32,
    end: f32,
    draw: f32,
}

#[derive(Clone, Copy, Debug)]
struct Flow {
    arms: [Arm; 2],
    p: f32,
    pull: f32,
    drift: f32,
    pose: idle::Pose,
}

impl Flow {
    fn sample(s: Spring) -> Self {
        Self::at(s.x, s.velocity())
    }

    fn at(position: f32, velocity: f32) -> Self {
        // Position controls coverage. Velocity bends the stream, but
        // does not move the whole strip when the target is reversed.
        // Ignore the last sub-pixel of spring travel at either stop.
        let p = ((position - 0.003) / 0.994).clamp(0., 1.);
        let kinetic = (velocity.abs() / 3.5).min(1.2);
        let pull = 4. * p * (1. - p) * (0.48 + 0.52 * kinetic);
        let drift = (velocity / 3.5).clamp(-1., 1.) * pull;
        let arm = |sign: f32, fraction: f32| {
            let open = smooth((fraction - 0.230) / 0.245);
            let join = (TIP + 0.085 * pull) * (1. - open) + ROOT * open;
            let lead = (sign * drift).max(0.);
            let spread = smooth((fraction - 0.295 + 0.032 * lead) / 0.554);
            let recoil = 0.068 * pulse(fraction, 0.841, 0.155) * (sign * velocity).clamp(0., 1.);
            let end = (join + CAP * open + (HALF - ROOT - CAP) * spread - recoil).min(HALF);
            let draw = pulse(1. - fraction, 0., 0.97) * (0.60 + 0.40 * kinetic);
            Arm { sign, open, join, end, draw }
        };
        Self { arms: [arm(-1., 1. - p), arm(1., p)], p, pull, drift, pose: idle::Pose::default() }
    }

    /// The two cubics share a point and world-space slope at x=0 on
    /// either half. Their outer endpoints are used by the wing as well.
    fn ribbon(self, a: Arm, u: f32) -> Band {
        let tilt = 1. - 2. * self.p;
        let edge = a.sign * a.join;
        let x = self.pose.disk.x + (edge - self.pose.disk.x) * u;
        let top = 0.140 + 0.044 * self.pull + self.pose.disk.y;
        let bottom = 0.244 + 0.097 * self.pull + self.pose.disk.y + 0.017 * self.pose.boost;
        let dx = (edge - self.pose.disk.x) / 3.;
        let bend = a.sign * (self.pose.load[usize::from(a.sign > 0.)] * 0.072 + 0.023 * self.pose.boost);
        let end_top = -0.132 * a.open;
        let end_bottom = 0.5 * a.open;
        let y = bezier(top, top + dx * (-0.040 * tilt - 0.084 * self.drift), 0.097 - 0.066 * a.open + bend, end_top, u);
        let z = bezier(
            bottom,
            bottom + dx * (-0.226 * tilt - 0.116 * self.drift),
            0.152 + 0.348 * a.open + bend,
            end_bottom,
            u,
        );
        Band::new(x, y, z)
    }

    /// The upper lip slides under the core. The far end waits until a
    /// length of ribbon has emerged, then opens out into a round cap.
    fn wing(self, a: Arm, u: f32) -> Band {
        let front = self.ribbon(a, u);
        let h = a.open * 0.5;
        let inlet = 0.03 + 0.59 * a.draw;
        let fall = smooth((u - inlet * 0.8) / (0.87 - 0.80 * inlet));
        let y = -h * (1. - a.draw * 0.92 * (1. - fall));
        let z = (h * smooth((u - 0.04) / 0.96)).min(front.bottom);
        // When the tip just begins to unfurl, keep the far side tucked
        // inside the moving ribbon. Starting it on the horizontal axis
        // would briefly draw a second, disconnected-looking needle.
        let tuck = (1. - smooth((a.open - 0.02) / 0.52)) * (1. - smooth((u - 0.74) / 0.26));
        let axis = 0.5 * (front.top + front.bottom);
        Band::new(front.x, axis * tuck + y * (1. - tuck), axis * tuck + z * (1. - tuck))
    }
}

fn bezier(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
    let s = 1. - t;
    a * s * s * s + 3. * b * s * s * t + 3. * c * s * t * t + d * t * t * t
}

#[cfg(any(test, feature = "ui-audit"))]
impl crate::scene::Route {
    pub(crate) fn plate(self) -> (f32, f32, f32) {
        let s = Flow::sample(self.flow);
        (JOIN - s.arms[0].end * HEIGHT, JOIN + s.arms[1].end * HEIGHT, s.p)
    }
}

fn fill(d: &Canvas, samples: impl Iterator<Item = Band>, ink: Ink) {
    surface::shade::<1>(d, samples, |_, _| ink);
}

fn crescent(d: &Canvas, a: Arm, s: Flow) {
    // Dark cut behind the broad arc; the cusp disappears under the core
    // on the receiving side. No masked planet or separate orbital ring.
    let pressure = s.pose.load[usize::from(a.sign > 0.)];
    let width = 0.45 + 0.55 * a.open + 0.110 * pressure + 0.028 * s.pose.boost;
    let mut pts = Vec::with_capacity(38);
    pts.push(d.o);
    for i in 0..=36 {
        let t = i as f32 / 36.;
        let x = bezier(0.074, 0.734, 1.30, 0.64, t) * width;
        let y = bezier(-0.499, -0.433, -0.086, 0.139, t);
        pts.push(d.xy(a.sign * x + s.pose.disk.x, y + s.pose.disk.y + pressure * a.sign * (t * PI).sin() * 0.045));
    }
    d.p.add(Shape::convex_polygon(pts, INK, Stroke::NONE));
}

fn limb(s: Flow, unit: Vec2, coverage: f32) -> Vec2 {
    let side = usize::from(unit.x > 0.);
    let a = s.arms[side];
    let thickness = (0.151 * a.open + 0.041 * a.draw + 0.077 * s.pose.load[side] + 0.016 * s.pose.boost)
        * (1. - smooth((unit.y + 0.16) / 0.99));
    vec2(
        unit.x * (0.5 + thickness * unit.x.abs()),
        unit.y * (0.502 - 0.022 * unit.y + coverage * unit.y.max(0.).powi(3)),
    )
}

fn rear(d: &Canvas, s: Flow, idle: &idle::Frame) {
    for a in s.arms {
        crescent(d, a, s);
    }
    // Keep a bright sample of the lower limb at the minimum window
    // size without fattening the high-density silhouette or the core.
    let coverage = (1.72 / (d.k * d.p.ctx().pixels_per_point()) - (0.48 - CORE)).clamp(0., 0.04);
    let mut path = Vec::with_capacity(96);
    for i in 0..96 {
        let dir = Vec2::angled(i as f32 / 96. * TAU);
        let at = s.pose.disk + limb(s, dir, coverage);
        path.push(d.xy(at.x, at.y));
    }
    surface::glow(d, s, &path);
    // A lower sliver of the returning arc peeks out below the ribbon.
    for a in s.arms {
        if a.open > 0.02 {
            fill(
                d,
                (0..=24).map(|i| {
                    let t = i as f32 / 24.;
                    let x = s.pose.disk.x + a.sign * (0.14 + 0.493 * t) * a.open;
                    let top = s.pose.disk.y + bezier(0.505, 0.435, 0.36, 0.431, t) * a.open;
                    Band::new(x, top, top + 0.078 * (t * PI).sin().max(0.) * a.open)
                }),
                YELLOW,
            );
        }
    }
    d.p.add(Shape::convex_polygon(path, YELLOW, Stroke::NONE));
    // Feed the streak into the back of the disk. Its last samples
    // are occluded by the opaque core before the foreground glint.
    for (sign, phase) in [(-1., s.p), (1., 1. - s.p)] {
        let energy = pulse(phase, 0.038, 0.355) * smooth(-sign * s.drift * 2.5);
        if energy < 0.001 {
            continue;
        }
        fill(
            d,
            (0..=26).map(|i| {
                let t = i as f32 / 26.;
                let u = ((phase - 0.075) / 0.287 + (t - 0.5) * 0.34).clamp(0., 1.);
                let angle = 0.075 + 1.106 * u;
                let x = (0.569 - 0.23 * smooth((u - 0.36) / 0.64)) * angle.cos();
                let y = -0.468 * angle.sin();
                let h = 0.034 * (t * PI).sin().max(0.) * energy;
                Band::new(sign * x, y - h, y + h)
            }),
            rgb(0xfffec3),
        );
    }
    surface::dust(d, s, idle, surface::Layer::Upper);
    surface::impact(d, s, idle, 0);
    // Keep a subpixel orbit continuous even on a renderer that snaps
    // circle primitives to integral pixel centres.
    let center = s.pose.core;
    let edge = (0..84)
        .map(|i| {
            let p = center + Vec2::angled(i as f32 / 84. * TAU) * CORE;
            d.xy(p.x, p.y)
        })
        .collect();
    d.p.add(Shape::convex_polygon(edge, INK, Stroke::NONE));
    // The upper glint follows the left crest before disappearing
    // behind the opaque disk.
    let lift = idle.currents[0].incoming();
    let highlight = if s.pose.live { (PI * lift).sin().max(0.) } else { 0. };
    fill(
        d,
        (0..=40).map(|i| {
            let t = i as f32 / 40.;
            let x = -0.310 + 0.718 * t;
            let y = -(0.415 * 0.415 - x * x).max(0.).sqrt();
            let shoulder = highlight * (1. - smooth((t - lift).abs() / 0.37));
            let h = (0.048 + 0.021 * shoulder + 0.007 * s.pose.boost) * (t * PI).sin().max(0.);
            Band::new(center.x + x, center.y + y, center.y + y + h)
        }),
        rgb(0xfffbdc),
    );
}

fn stream(s: Flow, x: f32) -> Band {
    let a = s.arms[usize::from(x > s.pose.disk.x)];
    let t = (x - s.pose.disk.x) / (a.sign * a.join - s.pose.disk.x);
    s.ribbon(a, t.clamp(0., 1.))
}

fn front(d: &Canvas, s: Flow, idle: &idle::Frame) {
    // At 70% of H from the centre the nominal tip is only 0.032 H
    // thick. Offset the penultimate Bézier controls on low-DPI surfaces.
    // The endpoints and the tangent through the central join stay fixed.
    let pixel = 1. / (d.k * d.p.ctx().pixels_per_point());
    let weight = ((1.70 * pixel - 0.032) / 0.425).clamp(0., 0.065);
    let rail = |i: i32| {
        let a = s.arms[usize::from(i > 0)];
        let t = i.unsigned_abs() as f32 / 52.;
        let mut b = s.ribbon(a, t);
        let width = 3. * (1. - t) * t * t * weight * (1. - a.open);
        b.top -= 0.40 * width;
        b.bottom += 0.60 * width;
        b
    };
    // A tapered dark separation below and above the same two curves.
    fill(
        d,
        (-52..=52).map(|i| {
            let b = rail(i);
            // End the cut *inside* the yellow base so its antialiased
            // pixels cannot leave a hairline across the adjacent icon.
            let taper = 1. - 1.8 * smooth((b.x.abs() - 0.67) / 0.64);
            Band::new(b.x, b.top - 0.043 * taper, b.bottom + 0.049 * taper)
        }),
        INK,
    );
    for a in s.arms {
        let turn = (1. - a.open) * (1. - a.open);
        if turn > 0.001 {
            // Return the underside of the tip towards the far limb.
            fill(
                d,
                (0..=20).map(|i| {
                    let t = i as f32 / 20.;
                    let x = a.sign * (a.join - 0.260 * (1. - t));
                    let y = -0.068 * (1. - t);
                    Band::new(x, y, y + 0.072 * turn * (1. - (2. * t - 1.).powi(2)))
                }),
                YELLOW,
            );
        }
    }
    surface::ribbon(d, s, idle, (-52..=52).map(rail));
    let streak = |at: f32, extent: f32, depth: f32, ink: Ink| {
        if depth < 0.001 {
            return;
        }
        fill(
            d,
            (0..=32).map(|i| {
                let t = i as f32 / 32.;
                let b = stream(s, at + extent * (t - 0.5));
                let y = b.top + b.height() * 0.43;
                let h = (0.38 * b.height()).min(depth) * (t * PI).sin().max(0.);
                Band::new(b.x, y - h, y + h)
            }),
            ink,
        );
    };
    streak((s.p - 0.5) * 0.45, 0.74, 0.028, rgb(0xfffeae));
    let transit = pulse(s.p, 0.24, 0.52);
    streak((s.p - 0.5) * 2.1, 0.46, 0.038 * transit, PURE);
    if s.pose.live {
        let t = idle.currents[1].incoming();
        let energy = (PI * t).sin().max(0.) * (1. - s.pull).max(0.);
        let x = 0.94 - 0.77 * t;
        streak(x, 0.33, 0.038 * energy, rgb(0xffffea));
    }
}

// The end of the yellow span at a particular row, in strip heights.
// All content lies outside the curved throat, on these round ends.
impl Arm {
    fn limit(self, y: f32) -> f32 {
        let r = 0.5 * self.open;
        if y.abs() >= r { 0. } else { self.end - r + (r * r - y * y).max(0.).sqrt() }
    }
}
fn halftone(d: &Canvas, s: Flow) {
    for a in s.arms {
        let gray = if d.c.light { rgb(0x646269) } else { rgb(0x474549) };
        let mark = rgb(0xd5d3d7);
        let sign = a.sign;
        for j in -5i32..=5 {
            let y = j as f32 * 0.096;
            for i in 0..4 {
                let u = 0.07 + i as f32 * 0.190 + (1 - (j & 1)) as f32 * 0.095;
                let x = HALF - u;
                let fade = if sign < 0. { 0.72 } else { 0.66 };
                let r = (0.056 - 0.054 * smooth((u - 0.15) / (fade - 0.15))).min(0.487 - vec2(u - 0.5, y).length());
                if r < 0.008 {
                    continue;
                }
                d.dot(sign * x, y, r, if x < a.limit(y) { INK } else { gray });
            }
        }
        let x: f32 = if sign < 0. { -1.235 } else { 4.13 };
        for n in [-1., 1.] {
            let force = s.pose.load[usize::from(sign > 0.)];
            let cx = x + n * 0.106 - sign * force * (if sign < 0. { 0.067 } else { 0.156 });
            let skew = sign * force * 0.077;
            let col = if cx.abs() < a.limit(0.32) { INK } else { mark };
            d.p.add(Shape::convex_polygon(
                [(-0.15, 0.42), (0.019, 0.229), (0.15, 0.229), (-0.019, 0.42)]
                    .map(|(dx, y)| d.xy(cx + dx - skew * (y - 0.31) * 3.2, y))
                    .to_vec(),
                col,
                Stroke::NONE,
            ));
        }
    }
}

fn legend(d: &Canvas, side: usize, a: Arm, over: bool) {
    let (kind, mark, diameter, cx, size, width) = if side == 0 {
        (Icon::Single, 65.2, 21.7, 127.5, 17.4, 85.5)
    } else {
        (Icon::Chain, 282.7, 22.8, 353.3, 17.5, 104.)
    };
    let galley = d.lettering(NAMES[side], Face::Heading, size * d.font, width);
    let at = d.xy(cx, if side == 0 { -1.30 } else { -2.15 }) - galley.mesh_bounds.center().to_vec2();
    let inactive = if over {
        PURE
    } else if d.c.light {
        rgb(0xf2eff6)
    } else {
        rgb(0xdad8db)
    };
    // At rest each slot has one ink, with no row clipping or repeated
    // glyphs. The narrow tip never reaches the content area.
    if a.open == 0. || (a.open == 1. && a.end > HALF - 0.085) {
        let color = if a.open == 0. { inactive } else { INK };
        d.p.galley(at, galley, color);
        d.icon(kind, mark, -2., diameter, color, 0.);
        return;
    }
    let ppp = d.p.ctx().pixels_per_point();
    let bounds = d.rect(if side == 0 { X } else { JOIN }, -HEIGHT * 0.5, WIDTH * 0.5, HEIGHT);
    let split = |y: i32| {
        let v = ((y as f32 + 0.5) / ppp - d.o.y) / (HEIGHT * d.k);
        (d.xy(JOIN + a.sign * a.limit(v) * HEIGHT, 0.).x * ppp).round() as i32
    };
    // Merge adjacent rows whose coverage ends at the same physical pixel.
    // The font, glyph positions and icon paths never move during the cut.
    let mut start = (bounds.top() * ppp).floor() as i32;
    let last = (bounds.bottom() * ppp).ceil() as i32;
    let mut edge = split(start);
    let text = galley.mesh_bounds.translate(at.to_vec2());
    let icon = Rect::from_center_size(d.xy(mark, -2.), Vec2::splat((diameter + 2.) * d.k));
    for y in start + 1..=last {
        let next = split(y);
        if y < last && next == edge {
            continue;
        }
        let cut = edge as f32 / ppp;
        let (top, bot) = (start as f32 / ppp, y as f32 / ppp);
        for (lo, hi, black) in [(bounds.left(), cut, side == 1), (cut, bounds.right(), side == 0)] {
            if hi <= lo {
                continue;
            }
            let r = Rect::from_min_max(pos2(lo, top), pos2(hi, bot));
            if !text.intersects(r) && !icon.intersects(r) {
                continue;
            }
            let canvas = d.clip(r);
            let ink = if black { INK } else { inactive };
            if text.intersects(r) {
                canvas.p.galley(at, galley.clone(), ink);
            }
            if icon.intersects(r) {
                canvas.icon(kind, mark, -2., diameter, ink, 0.);
            }
        }
        start = y;
        edge = next;
    }
}

impl Window {
    pub(super) fn route_mode(&mut self, ui: &Ui, canvas: &Canvas, v: &View, y: f32) {
        let hits = [0, 1].map(|i| {
            // Retain the full hit height and the two original focus IDs.
            let r = canvas.rect(X + i as f32 * WIDTH * 0.5, y + 0.9, WIDTH * 0.5, 51.);
            let hit = self.hit(ui, canvas, ("mode-route", i), r, Kind::Toggle, NAMES[i]);
            hit.res.widget_info(|| {
                WidgetInfo::selected(Role::RadioButton, hit.res.enabled(), v.double == (i == 1), NAMES[i])
            });
            hit
        });
        let s = Flow::sample(self.scene.route.flow);
        let layout = canvas.shift(0., y + 26.5);
        let track = layout.rect(X, -HEIGHT * 0.5 - 1.6, WIDTH, HEIGHT + 3.2);
        let visible = canvas.p.clip_rect().intersects(track)
            && ui.is_rect_visible(track)
            && self.page == crate::window::Page::Home
            && self.target == self.page
            && self.popup.is_none()
            && self.sort_open.is_none();
        let moving = self.settings.motion() && !self.settings.eco;
        #[cfg(feature = "ui-audit")]
        let visible = visible && (self.qa.background_time.is_none() || self.qa.flow_live);
        let idle = idle::Frame::read(ui.ctx(), visible, moving, self.settings.speed, s.pull);
        #[cfg(feature = "ui-audit")]
        let idle = idle.with_dust(!self.qa.flow_clear);
        let s = idle.compose(s);
        #[cfg(feature = "ui-audit")]
        idle.observe(&mut self.qa, s, visible);
        layout.fill(track, HEIGHT * 0.5 + 1.6, crate::theme::BLACK);
        let mut d = layout.shift(JOIN, 0.);
        d.k *= HEIGHT;
        for (i, a) in s.arms.into_iter().enumerate() {
            surface::plate(&d, s, a, idle.currents[i]);
        }
        // Both targets share one continuous lip. Leave the inlet, core and
        // particles above it and independent of the pointer.
        let [left, right] = hits.each_ref().map(|t| t.pose.glint);
        let light = if right.strength > left.strength { right } else { left };
        layout.rim(track.shrink(0.8 * layout.k), HEIGHT * 0.5 + 0.8, light);
        surface::inlet(&d, s, &idle, 0);
        surface::inlet(&d, s, &idle, 1);
        surface::dust(&d, s, &idle, surface::Layer::Back);
        rear(&d, s, &idle);
        front(&d, s, &idle);
        surface::dust(&d, s, &idle, surface::Layer::Front);
        surface::impact(&d, s, &idle, 1);
        halftone(&d, s);
        for (i, t) in hits.iter().enumerate() {
            legend(&layout, i, s.arms[i], t.over());
            let pair = i == 1;
            if t.clicked() && pair != v.double {
                self.audio.play(Cue::Switch(pair));
                self.route_action(v, if pair { v.double_action() } else { Action::Single });
            }
        }
    }
}
