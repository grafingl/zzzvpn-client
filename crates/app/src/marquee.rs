//! Width is measured on the very galley we paint. No text is shortened
//! before measuring, and only the painter moves inside the fixed hit area.
use crate::art::{Canvas, LC};
use crate::window::Window;
use eframe::egui::*;
use std::hash::Hash;
use std::sync::Arc;
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;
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
            self.offset = 0.;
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
        self.marquee_line(ui, d, key, at, text, size, ink, selected, focus, size >= 15.2);
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn marquee_line(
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
        heading: bool,
    ) {
        let (x, y, w) = at;
        let font = FontId::new(
            size * d.k * d.font,
            if heading {
                FontFamily::Name("black".into())
            } else if size >= 14.8 {
                FontFamily::Name("bold".into())
            } else {
                FontFamily::Proportional
            },
        );
        let mut job = text::LayoutJob::simple_singleline(text.to_owned(), font.clone(), ink);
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
            // A selected server can stay visible for hours. Start scrolling
            // only when the user actually addresses the label or its row.
            let over_row = selected
                && ui.is_enabled()
                && ui.input(|input| {
                    input
                        .pointer
                        .hover_pos()
                        .is_some_and(|p| clip.expand2(vec2(12., 17.) * d.k).intersect(ui.clip_rect()).contains(p))
                });
            let auto = (over_row || hover || focus) && !self.settings.reduced;
            offset = ui.data_mut(|m| m.get_temp_mut_or_default::<Scroll>(id).sample(now, delta, auto, overflow));
            if auto {
                ui.ctx().request_repaint_after(Duration::from_millis(if self.settings.eco { 40 } else { 15 }));
            }
        }
        let galley = if overflow > 0. {
            // Derive boundaries from the shaped line, never from UTF-8 bytes
            // or an estimate based on character count.
            let id = ui.make_persistent_id((
                "clusters",
                text,
                font.size.to_bits(),
                heading,
                ui.ctx().pixels_per_point().to_bits(),
            ));
            let boundaries = ui.data_mut(|m| {
                m.get_temp_mut_or_insert_with::<Arc<Vec<(usize, f32)>>>(id, || Arc::new(stops(text, &galley))).clone()
            });
            let reserve = d.p.layout_no_wrap("…".to_owned(), font.clone(), ink).size().x;
            let show_tail = offset < overflow - 0.1;
            let width = w * d.k - if show_tail { reserve + 2. * d.k } else { 0. };
            let visible = window(text, &boundaries, offset * d.k, width);
            let mut slice = visible.trim_end_matches([' ', '·', '|']).to_owned();
            if show_tail && !text.ends_with(visible) {
                slice.push('…');
            }
            let mut job = text::LayoutJob::simple_singleline(slice, font, ink);
            job.sections[0].format.italics = heading;
            d.p.layout_job(job)
        } else {
            galley
        };
        let pos = LC.anchor_size(d.xy(x, y), galley.size()).min;
        let painter = d.p.with_clip_rect(clip);
        if heading && !d.c.light && ink == d.c.text {
            painter.galley_with_override_text_color(pos + vec2(0.35, 1.) * d.k, galley.clone(), crate::theme::BLACK);
        }
        painter.galley(pos, galley, ink);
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

fn stops(text: &str, g: &Galley) -> Vec<(usize, f32)> {
    let mut chars = 0;
    let mut points = vec![(0, 0.)];
    for (i, s) in text.grapheme_indices(true) {
        chars += s.chars().count();
        let x = g.pos_from_cursor(text::CCursor::new(chars)).min.x;
        points.push((i + s.len(), x));
    }
    points
}
fn window<'a>(text: &'a str, stops: &[(usize, f32)], offset: f32, width: f32) -> &'a str {
    let at = stops.partition_point(|(_, x)| *x < offset - 0.1).min(stops.len() - 1);
    let (begin, left) = stops[at];
    let end = stops.partition_point(|(_, x)| *x <= left + width + 0.1).saturating_sub(1).max(at);
    &text[begin..stops[end].0]
}
pub fn edit(
    ui: &mut Ui,
    d: &Canvas,
    buf: &mut String,
    r: Rect,
    key: impl Hash + std::fmt::Debug,
    hint: &str,
) -> Response {
    edit_with_id(ui, d, buf, r, ui.make_persistent_id(key), hint)
}
pub fn edit_with_id(ui: &mut Ui, d: &Canvas, buf: &mut String, r: Rect, id: Id, hint: &str) -> Response {
    let edit = TextEdit::singleline(buf)
        .id(id)
        .hint_text(hint)
        .frame(Frame::NONE)
        .font(FontId::proportional(15. * d.k * d.font))
        .desired_width(r.width());
    let y = (r.height() - 17. * d.k * d.font).max(0.) * 0.5;
    let input = Rect::from_min_max(r.min + vec2(0., y), r.max);
    let res = ui.place(input, edit);
    if res.has_focus() {
        d.border(r.expand(4. * d.k), 8., 1.4, crate::theme::ORANGE);
    }
    res
}
pub fn tooltip(d: &Canvas, screen: Rect, r: Rect, text: &str) {
    use crate::theme::*;
    let max_width = (screen.width() - 48. * d.k).min(402. * d.k);
    let mut job = text::LayoutJob::simple(text.into(), FontId::proportional(13.5 * d.k), WHITE, max_width);
    job.wrap.max_rows = 9;
    let g = d.p.layout_job(job);
    let size = (g.size() + vec2(23., 15.) * d.k).min(screen.size() - vec2(14., 14.));
    let pos = if r.top() - size.y - 12. < screen.top() {
        r.center_bottom() + vec2(-size.x * 0.5, 6. * d.k)
    } else {
        r.center_top() - vec2(size.x / 2., size.y + 8. * d.k)
    };
    let pos = pos.clamp(screen.min + Vec2::splat(6.), screen.max - size - Vec2::splat(6.));
    let bounds = Rect::from_min_size(pos, size);
    d.panel(bounds, 12., rgb(0x161518), 1.8, 2.);
    d.border(bounds, 12., 1.2, alpha(YELLOW, 0.62));
    d.p.with_clip_rect(bounds.shrink(4. * d.k)).galley(bounds.min + vec2(11., 7.) * d.k, g, WHITE);
}

#[test]
fn complete_clusters_across_every_scroll_stop() {
    let text = "🇸🇪⚡️👩🏽‍💻🚀";
    let mut stops = vec![(0, 0.)];
    for (i, (byte, cluster)) in text.grapheme_indices(true).enumerate() {
        stops.push((byte + cluster.len(), 10. * (i as f32 + 1.)));
    }
    for i in 0..=30 {
        let visible = window(text, &stops, i as f32, 10.);
        assert!(["🇸🇪", "⚡️", "👩🏽‍💻", "🚀"].contains(&visible));
    }
}
