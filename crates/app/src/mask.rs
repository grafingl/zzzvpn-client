//! Fixed character slots. Only the current pointer can authorize a visible glyph.
//! The spring affects size, never the radius or lifetime of a revealed character.
use crate::{
    art::{CC, Canvas},
    physics::Spring,
    theme::alpha,
};
use eframe::egui::{Pos2, Vec2, pos2};
use std::net::IpAddr;

#[derive(Default)]
pub struct Mask {
    slots: Vec<Spring>,
    last: Option<(u64, IpAddr)>,
    pub moving: bool,
}
#[derive(Clone, Copy)]
struct Cell {
    symbol: char,
    center: Pos2,
    width: f32,
}

fn layout(address: IpAddr) -> Vec<Cell> {
    let s = address.to_string();
    let mut lines = vec![s.as_str()];
    if s.len() > 17 {
        let cut =
            s.match_indices(':').map(|(i, _)| i + 1).min_by_key(|i| i.abs_diff(s.len() / 2)).unwrap_or(s.len() / 2);
        lines = vec![&s[..cut], &s[cut..]];
    }
    let mut out = Vec::new();
    for (row, line) in lines.iter().enumerate() {
        let width = (163. / line.len() as f32).min(if lines.len() > 1 { 10.5 } else { 14. });
        for (i, symbol) in line.chars().enumerate() {
            out.push(Cell {
                symbol,
                width,
                center: pos2(
                    875. + width * (i as f32 + 0.5),
                    if lines.len() == 1 { 617. } else { 607. + row as f32 * 18. },
                ),
            });
        }
    }
    out
}
fn weights(cells: &[Cell], cursor: Option<Pos2>) -> Vec<f32> {
    let mut out = vec![0.; cells.len()];
    let Some(p) = cursor else { return out };
    let mut farthest = None;
    let mut count = 0;
    for (index, c) in cells.iter().enumerate() {
        if !c.symbol.is_ascii_hexdigit() {
            continue;
        }
        count += 1;
        let delta = p - c.center;
        let distance = (delta * Vec2::new(1., 1.35)).length() / c.width;
        if farthest.is_none_or(|(_, d)| distance > d) {
            farthest = Some((index, distance));
        }
        let u = ((2.85 - distance) / 1.85).clamp(0., 1.);
        out[index] = u * u * (3. - 2. * u);
    }
    // Even ::1 requires the eye to reveal all of its numeric content.
    if count > 0
        && let Some((idx, _)) = farthest
    {
        out[idx] = 0.;
    }
    out
}
impl Mask {
    pub fn clear(&mut self) {
        self.last = None;
        self.slots.clear();
        self.moving = false;
    }
    pub fn paint(&mut self, d: &Canvas, identity: (u64, IpAddr), cursor: Option<Pos2>, masked: bool, dt: f32) {
        let cells = layout(identity.1);
        if self.last != Some(identity) {
            self.clear();
            self.last = Some(identity);
        }
        self.slots.resize(cells.len(), Spring::default());
        let local = cursor.filter(|p| d.rect(873., 595., 166., 34.).contains(*p)).map(|p| ((p - d.o) / d.k).to_pos2());
        let reveal = weights(&cells, local);
        self.moving = false;
        for ((cell, a), spring) in cells.iter().zip(reveal).zip(self.slots.iter_mut()) {
            let x = cell.center.x;
            let y = cell.center.y;
            let mut glyphs = d.clone();
            glyphs.font = 1.;
            let size = (cell.width * 1.4).min(18.5 * d.font);
            if matches!(cell.symbol, '.' | ':') {
                glyphs.title(x, y, cell.symbol, size, d.c.muted, CC);
                continue;
            }
            let a = if masked { a } else { 1. };
            if !masked || a <= 0. || dt <= 0. {
                *spring = Spring::at(0.);
            }
            let response = if masked && dt > 0. { spring.step(a, dt, 0.6, 680., 28.) } else { 0. };
            self.moving |= spring.moving();
            let dot = cell.width * 0.25;
            if a < 1. {
                d.dot(x, y, dot * (1. - a * 0.63), alpha(d.c.text, 1. - a));
            }
            if a > 0. {
                let scale = if masked && dt > 0. { 0.78 + 0.22 * response + 0.045 * a } else { 1. };
                glyphs.title(x, y - 1.6 * response, cell.symbol, size * scale, alpha(d.c.text, a), CC);
            }
        }
        if self.moving {
            d.p.ctx().request_repaint();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_clips_immediately_and_never_reveals_all() {
        for value in
            ["192.0.2.17", "::1", "::", "2001:db8::ab", "2001:db8:abc1:abcd:9876:a123:cde0:fe12", "::ffff:192.0.2.1"]
        {
            let addr = value.parse().unwrap();
            let slots = layout(addr);
            let restored: String = slots.iter().map(|s| s.symbol).collect();
            assert_eq!(restored, addr.to_string());
            assert!(slots.iter().all(|c| c.center.x < 1039. && c.center.x >= 875.));
            assert!(weights(&slots, None).iter().all(|a| *a == 0.));
            for cell in &slots {
                let v = weights(&slots, Some(cell.center));
                let count = slots.iter().filter(|s| s.symbol.is_ascii_hexdigit()).count();
                assert!(count == 0 || v.iter().filter(|a| **a > 0.).count() < count);
                for (other, a) in slots.iter().zip(v) {
                    if (cell.center - other.center).length() >= 3. * other.width {
                        assert_eq!(a, 0.);
                    }
                }
            }
        }
    }
    #[test]
    fn short_sweep_has_a_soft_edge() {
        let cells = layout("192.0.2.21".parse().unwrap());
        let a = weights(&cells, Some(cells[1].center));
        assert_eq!(&a[..3], &[1., 1., 1.]);
        assert_eq!(a[6], 0.);
        let b = weights(&cells, Some(cells[2].center));
        assert!(b[0] > 0. && b[0] < 1.);
        let c = weights(&cells, Some(cells[9].center));
        assert_eq!(c[0], 0.);
    }
}
