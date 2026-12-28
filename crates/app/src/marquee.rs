//! Width is measured on the very galley we paint. No text is shortened
//! before measuring, and only the painter moves inside the fixed hit area.
use crate::art::{Canvas, LC};
use crate::window::Window;
use eframe::egui::*;
use std::hash::Hash;
use std::time::Duration;
#[derive(Clone, Copy, Default)]
struct Scroll {
    since: f64,
    last: f64,
    offset: f32,
    manual_until: f64,
}
fn ease(t: f32) -> f32 {
    let v = t.clamp(0., 1.);
    v * v * (3. - 2. * v)
}
fn automatic(elapsed: f32, distance: f32) -> f32 {
    let duration = (distance / 47.).max(1.25);
    let half = duration + 1.12;
    let phase = elapsed.rem_euclid(half * 2.);
    let t = ease((phase.rem_euclid(half) - 1.12) / duration);
    distance * if phase < half { t } else { 1. - t }
}
impl Scroll {
    fn sample(&mut self, time: f64, delta: f32, auto: bool, range: f32) -> f32 {
        if self.last == 0. || time - self.last > 1.5 && time > self.manual_until {
            self.since = time;
        }
        self.last = time;
        if delta != 0. {
            self.offset = (self.offset - delta).clamp(0., range);
            self.manual_until = time + 3.6;
            self.since = self.manual_until + 0.65;
        }
        if auto && time >= self.manual_until {
            if time < self.since {
                return self.offset.min(range) * (1. - ease(((time - self.manual_until) / 0.65) as f32));
            }
            self.offset = automatic((time - self.since) as f32, range);
        } else if !auto && time > self.manual_until {
            self.since = time;
        }
        self.offset.min(range)
    }
}
impl Window {
    #[allow(clippy::too_many_arguments)]
    pub fn marquee(
        &mut self,
        ui: &Ui,
        d: &Canvas,
        key: impl Hash + std::fmt::Debug,
        at: (f32, f32, f32),
        text: &str,
        size: f32,
        ink: Color32,
        selected: bool,
        focus: bool,
    ) {
        let (x, y, w) = at;
        let heading = size >= 18.;
        let font = FontId::new(
            size * d.k * d.font,
            if heading { FontFamily::Name("speed".into()) } else { FontFamily::Proportional },
        );
        let mut job = text::LayoutJob::simple_singleline(text.to_owned(), font, ink);
        job.sections[0].format.italics = heading;
        let galley = d.p.layout_job(job);
        let clip = Rect::from_center_size(d.xy(x + w / 2., y), vec2(w * d.k, galley.size().y + 4. * d.k))
            .intersect(d.p.clip_rect());
        if !clip.is_positive() {
            return;
        }
        let hover = ui.is_enabled() && ui.input(|i| i.pointer.hover_pos().is_some_and(|p| clip.contains(p)));
        let overflow = ((galley.size().x + if heading { size * d.k * 0.17 } else { 0. }) / d.k - w).max(0.);
        let mut offset = 0.;
        if hover || focus {
            self.tip = Some((clip, text.into()));
        }
        if overflow > 0. {
            let id = ui.make_persistent_id(("marquee", key, text));
            let (now, delta) = ui.input_mut(|input| {
                let mut scroll = 0.;
                if hover {
                    scroll = input.smooth_scroll_delta.x;
                    input.smooth_scroll_delta.x = 0.;
                    if input.modifiers.shift {
                        scroll += input.smooth_scroll_delta.y;
                        input.smooth_scroll_delta.y = 0.;
                    }
                }
                if focus {
                    if input.key_pressed(Key::ArrowRight) {
                        scroll -= 36. * d.k;
                    }
                    if input.key_pressed(Key::ArrowLeft) {
                        scroll += 36. * d.k;
                    }
                }
                (input.time, scroll / d.k)
            });
            let auto = (selected || hover || focus) && !self.settings.reduced;
            offset = ui.data_mut(|m| m.get_temp_mut_or_default::<Scroll>(id).sample(now, delta, auto, overflow));
            if auto {
                ui.ctx().request_repaint_after(Duration::from_millis(if self.settings.eco { 40 } else { 15 }));
            }
        }
        let pos = LC.anchor_size(d.xy(x - offset, y), galley.size()).min;
        d.p.with_clip_rect(clip).galley(pos, galley, ink);
    }
}
#[test]
fn ends_pause_and_manual_input_does_not_restart_the_name() {
    assert_eq!(automatic(0.9, 94.), 0.);
    assert_eq!(automatic(3.4, 94.), 94.);
    assert!(automatic(2.1, 94.) > 40.);
    assert!(automatic(6.23, 94.) < 0.1);
    let mut a = Scroll::default();
    assert_eq!(a.sample(1., -50., false, 90.), 50.);
    assert_eq!(a.sample(4., 0., true, 90.), 50.);
    assert_eq!(a.sample(4.1, -500., false, 90.), 90.);
    assert_eq!(a.sample(4.2, 400., false, 90.), 0.);
}
