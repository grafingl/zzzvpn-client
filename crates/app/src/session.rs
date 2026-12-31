//! Connected time is independent of animation speed, frame count and local time.
use crate::{
    art::{CC, Canvas},
    scene::smooth,
    theme::{BLACK, LIME, PURE, alpha, rgb},
    visual::Face,
    window::Window,
};
use eframe::egui::*;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::time::Duration;
use zzzvpn_core::ipc::{Phase, uptime_ms};

#[derive(Default)]
pub(crate) struct SessionClock {
    since: Option<u64>,
}

impl SessionClock {
    pub fn observe(&mut self, phase: Phase, stamp: Option<u64>, now: u64) {
        // Older services have no start stamp. Keep the first confirmed sample
        // until we leave Connected, even while the renderer is suspended.
        self.since =
            if phase == Phase::Connected { stamp.filter(|&t| t <= now).or(self.since).or(Some(now)) } else { None };
    }

    fn elapsed(&self, now: u64) -> Option<u64> {
        self.since.map(|s| now.saturating_sub(s))
    }
}

fn hms(seconds: u64) -> String {
    format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

impl Window {
    /// Reserve just the room the badge needs, keeping the dial's hit area fixed.
    pub(crate) fn session_reveal(&self, phase: Phase) -> f32 {
        if !self.settings.motion() || self.settings.eco {
            return f32::from(phase == Phase::Connected);
        }
        let age = self.scene.phase_time;
        if phase == Phase::Connected {
            smooth(age / 0.32)
        } else if self.scene.was_online {
            1. - smooth(age / 0.24)
        } else {
            0.
        }
    }

    pub(crate) fn session_badge(&mut self, ui: &Ui, canvas: &Canvas, y: f32, scale: f32, sway: Vec2) {
        let Some(elapsed) = self.session.elapsed(uptime_ms()) else { return };
        #[cfg(feature = "ui-audit")]
        let elapsed = self.qa.session_sample.unwrap_or(elapsed);
        let seconds = elapsed / 1000;
        let part = elapsed % 1000;
        let text = hms(seconds);
        let motion = self.settings.motion() && !self.settings.eco;
        let opening = if motion { smooth((self.scene.phase_time - 0.085) / 0.31) } else { 1. };
        let rate = (self.settings.speed as f64).clamp(0.65, 1.65);
        let tick = if motion && seconds > 0 { (part as f64 * rate / 235.).min(1.) as f32 } else { 1. };
        let center = canvas.xy(222.8, y);
        let rect = Rect::from_center_size(center, vec2(180., 33.) * canvas.k * scale);
        if !ui.is_rect_visible(rect) || !canvas.p.clip_rect().intersects(rect) {
            return;
        }
        let label = format!("Время подключения · {text}");
        let response = ui.interact(rect, ui.make_persistent_id("session-time"), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Label, ui.is_enabled(), &label));
        #[cfg(feature = "ui-audit")]
        if ui.is_enabled() {
            self.qa.targets.push((label, center));
        }
        // Wake on the next second. Only the short entry and roll need frames.
        if tick < 1. || opening < 1. {
            self.world.active = true;
        }
        ui.ctx().request_repaint_after(Duration::from_millis(1000 - part));
        if opening <= 0. {
            return;
        }
        let pop = (PI * opening).sin();
        let mut d = canvas.fade(smooth(opening * 2.7));
        let entry = vec2(-13. * (1. - opening), -6. * (1. - opening) + 1.4 * pop);
        d.o = center + (entry + sway) * canvas.k;
        d.k *= scale * (0.89 + 0.11 * opening + 0.06 * pop);
        let d = d.clip(d.rect(-106., -22., 213. * smooth(opening * 1.35), 44.));
        let pulse = (PI * tick).sin().max(0.);
        plate(&d, self.power_fx.timer_ticks(), opening);
        stopwatch(&d, seconds, tick, pulse);
        digits(&d, &text, seconds, tick);
    }
}

fn plate(d: &Canvas, marks: [f32; 4], opening: f32) {
    // Chamfered graphite, a bright stopwatch insert and a twin speed cut.
    let polygon = |pts: &[(f32, f32)], ink| {
        d.p.add(Shape::convex_polygon(pts.iter().map(|&(x, y)| d.xy(x, y)).collect(), ink, Stroke::NONE));
    };
    let light = d.c.light;
    let track = if light { rgb(0xe1dfe5) } else { rgb(0x28272b) };
    let face = if light { PURE } else { rgb(0x111114) };
    let mark = if light { rgb(0x337600) } else { LIME };
    polygon(&[(-88., 13.), (-78., -15.5), (87., -15.5), (89., -12.), (79., 16.8), (-86., 16.8)], BLACK);
    polygon(&[(-85., 12.), (-76., -13.6), (85., -13.6), (86., -12.), (77., 13.6), (-84., 13.6)], track);
    polygon(&[(-50., -12.), (84., -12.), (75., 12.), (-59., 12.)], face);
    polygon(&[(-84., 11.5), (-75.5, -12.), (-44., -12.), (-53., 12.), (-83., 12.)], LIME);
    for j in 0..3 {
        for k in 0..4 {
            let fade = 0.23 - 0.042 * j as f32;
            d.dot(-75. + 3.6 * j as f32 + f32::from(k % 2 == 1) * 1.8, k as f32 * 4. - 5., 1.08, alpha(BLACK, fade));
        }
    }
    for i in 0..2 {
        let x = 61. + 8.1 * i as f32 + 3.45 * marks[i];
        polygon(&[(x, -9.), (x + 5., -9.), (x - 1.6, 9.), (x - 6.6, 9.)], alpha(mark, 0.76 + 0.24 * marks[2 + i]));
    }
    d.line((-42., -12.), (81., -12.), 0.8, alpha(PURE, 0.23));
    if opening < 1. {
        let x = -73. + opening * 153.;
        polygon(&[(x, -12.), (x + 9., -12.), (x - 2., 12.), (x - 11., 12.)], alpha(PURE, (PI * opening).sin() * 0.32));
    }
}

fn stopwatch(d: &Canvas, seconds: u64, tick: f32, pulse: f32) {
    let c = &d.shift(-64., 1.4);
    c.ring(0., 0., 6.75 + 0.43 * pulse, 1.9, BLACK);
    c.line((-2.5, -9.6), (2.5, -9.6), 1.9, BLACK);
    c.line((0., -9.6), (0., -7.), 1.8, BLACK);
    c.line((5.1, -5.), (6.7, -6.8), 1.6, BLACK);
    let angle = ((seconds % 60) as f32 - 1. + smooth(tick)) * TAU / 60. - FRAC_PI_2;
    let v = Vec2::angled(angle) * 4.85;
    c.line((0., 0.), (v.x, v.y), 1.55, BLACK);
    c.dot(0., 0., 1.3, BLACK);
}

fn digits(d: &Canvas, text: &str, seconds: u64, tick: f32) {
    let previous = if tick < 1. { hms(seconds.saturating_sub(1)) } else { String::new() };
    let gap = text.len().saturating_sub(previous.len());
    let base = if d.c.light { BLACK } else { PURE };
    let accent = if d.c.light { rgb(0x2f6d00) } else { LIME };
    let digit = (92. - 2. * 7.) / (text.len() - 2) as f32;
    let mut x = -45.5;
    let lift = 1. - (1. - tick).powi(3);
    let overshoot = 1.1 * (tick * 2. * PI).sin() * smooth((tick - 0.18) / 0.28);
    // One digit pitch is shorter than the window so the two faces roll
    // through the slot together. Only fade the small lip outside the slot.
    let advance = 16.5 * lift;
    for (i, c) in text.bytes().enumerate() {
        if c == b':' {
            for y in [-3.35, 3.35] {
                d.dot(x + 3.5 - y * 0.2, y, 1.65, alpha(base, 0.72 + 0.28 * (tick * PI).sin()));
            }
            x += 7.;
            continue;
        }
        let current = if i >= text.len() - 2 { accent } else { base };
        let old = i.checked_sub(gap).and_then(|at| previous.as_bytes().get(at)).copied();
        let cx = x + digit * 0.5;
        let draw = |surface: &Canvas, n: u8, y: f32, ink| {
            let n = [n];
            let glyph = std::str::from_utf8(&n).expect("ASCII time digit");
            surface.word(cx, y, glyph, 20.8, digit + 1.3, ink, CC, Face::Heading);
        };
        if tick < 1. && old != Some(c) {
            let clip = d.clip(d.rect(x - 1.7, -10.8, digit + 3.4, 21.6));
            if let Some(old) = old {
                draw(&clip, old, -advance, alpha(current, smooth((1. - lift) / 0.22)));
            }
            draw(&clip, c, 16.5 - advance + overshoot, alpha(current, smooth(lift / 0.18)));
        } else {
            draw(d, c, 0., current);
        }
        x += digit;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn monotonic_session_survives_polling_and_resets_when_the_tunnel_changes() {
        let mut clock = SessionClock::default();
        for phase in [Phase::Disconnected, Phase::Connecting, Phase::Failed, Phase::Disconnecting] {
            clock.observe(phase, Some(300), 1000);
            assert_eq!(clock.elapsed(2000), None);
        }
        clock.observe(Phase::Connected, Some(1200), 1275);
        assert_eq!(clock.elapsed(1275), Some(75));
        clock.observe(Phase::Connected, Some(1200), 5025);
        assert_eq!(clock.elapsed(60_000 + 1200), Some(60_000));
        // A fast reconnect can happen entirely while minimized.
        clock.observe(Phase::Connected, Some(70_000), 70_700);
        assert_eq!(clock.elapsed(70_700), Some(700));
        clock.observe(Phase::Connecting, None, 70_888);
        assert_eq!(clock.elapsed(71_000), None);
        // Fallback when running next to an older service.
        clock.observe(Phase::Connected, None, 80_000);
        clock.observe(Phase::Connected, None, 87_521);
        assert_eq!(clock.elapsed(87_521), Some(7521));
        clock.observe(Phase::Failed, None, 88_000);
        clock.observe(Phase::Connected, Some(101_000), 90_000);
        assert_eq!(clock.elapsed(90_028), Some(28));
    }
    #[test]
    fn session_digits_do_not_wrap_at_midnight_or_after_99_hours() {
        for (elapsed, label) in [
            (0, "00:00:00"),
            (9, "00:00:09"),
            (59, "00:00:59"),
            (60, "00:01:00"),
            (3_599, "00:59:59"),
            (3_600, "01:00:00"),
            (86_400, "24:00:00"),
            (359_999, "99:59:59"),
            (360_000, "100:00:00"),
        ] {
            assert_eq!(hms(elapsed), label);
        }
    }
}
