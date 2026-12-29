//! The original angular artwork follows time alone. Every part of a joined
//! facet uses the same displacement. There is intentionally no pointer input.
use eframe::egui::{Vec2, vec2};

/// Keep the two layers independent of the page and popup lifetimes. Moving
/// between equally dim pages keeps the current level, even mid-transition.
#[derive(Default)]
pub(crate) struct Dimming {
    page: f32,
    menu: f32,
}
impl Dimming {
    const DURATION: f32 = 0.28;

    /// Advance the same timeline in either direction, without restarting it.
    /// The caller supplies motion-speed-adjusted seconds and handles repaint cadence.
    pub fn update(&mut self, page: bool, menu: bool, step: f32, reduced: bool) -> bool {
        let advance = |phase: &mut f32, on: bool| {
            let goal = f32::from(on);
            let delta = if reduced { 1. } else { step / Self::DURATION };
            *phase = if on { (*phase + delta).min(1.) } else { (*phase - delta).max(0.) };
            *phase != goal
        };
        let page_moving = advance(&mut self.page, page);
        let menu_moving = advance(&mut self.menu, menu);
        page_moving || menu_moving
    }

    fn ease(t: f32) -> f32 {
        t * t * (3. - 2. * t)
    }
    pub fn page_opacity(&self) -> f32 {
        0.27 * Self::ease(self.page)
    }
    pub fn menu_opacity(&self) -> f32 {
        0.18 * Self::ease(self.menu)
    }
}

pub const N: usize = 13;
type Point = (f32, f32);
pub struct Facet(pub usize, pub &'static [Point], pub f32);
// Printed faces of the cropped Zs in the artwork's native design grid.
// Adjacent parts have the same group id so the pieces stay joined in motion.
pub const SHAPES: &[Facet] = &[
    Facet(1, &[(549., 232.), (602., 143.), (991., 56.), (916., 155.)], 1.),
    Facet(1, &[(782., 164.), (991., 69.), (690., 520.), (555., 535.)], 1.),
    Facet(1, &[(552., 533.), (956., 423.), (932., 594.), (512., 717.)], 1.),
    Facet(2, &[(-40., 414.), (222., 321.), (195., 350.), (-40., 426.)], 0.63),
    Facet(2, &[(157., 346.), (222., 321.), (98., 486.), (-34., 543.)], 0.63),
    Facet(2, &[(-43., 516.), (258., 431.), (226., 509.), (-43., 595.)], 0.63),
    Facet(3, &[(-155., 682.), (412., 547.), (298., 742.), (-143., 872.)], 1.),
    Facet(3, &[(183., 741.), (306., 718.), (-72., 1307.), (-90., 1159.)], 1.),
    Facet(3, &[(-84., 1103.), (117., 1032.), (-40., 1366.), (-84., 1380.)], 1.),
    Facet(4, &[(671., 898.), (829., 701.), (911., 674.), (801., 781.)], 0.62),
    Facet(4, &[(671., 898.), (750., 797.), (918., 744.), (905., 811.)], 0.62),
    Facet(5, &[(522., 1351.), (659., 1100.), (965., 1007.), (915., 1242.)], 1.),
    Facet(5, &[(720., 1246.), (891., 1115.), (645., 1682.), (498., 1796.)], 1.),
    Facet(6, &[(-50., 1422.), (359., 1310.), (244., 1574.), (-40., 1666.)], 1.),
    Facet(7, &[(512., 178.), (616., -29.), (625., -29.), (542., 140.)], 0.94),
    Facet(7, &[(561., 121.), (635., -31.), (642., -31.), (574., 103.)], 0.85),
    Facet(8, &[(217., 287.), (302., 246.), (485., 201.), (430., 224.), (287., 263.)], 0.67),
    Facet(9, &[(756., 454.), (853., 397.), (914., 381.), (870., 398.)], 0.78),
    Facet(9, &[(785., 455.), (918., 383.), (918., 391.)], 0.78),
    Facet(10, &[(565., 819.), (650., 766.), (801., 703.), (710., 751.)], 0.83),
    Facet(10, &[(459., 1128.), (546., 1091.), (665., 1055.), (625., 1074.)], 0.78),
    Facet(11, &[(-31., 1388.), (127., 1341.), (38., 1377.), (-31., 1392.)], 0.78),
    Facet(12, &[(291., 1657.), (378., 1466.), (394., 1450.), (304., 1655.)], 0.89),
    Facet(12, &[(338., 1600.), (393., 1470.), (425., 1419.), (350., 1587.)], 0.89),
];

pub const WIDE: &[Facet] = &[
    Facet(1, &[(506., 200.), (581., 100.), (1192., -50.), (1111., 71.)], 0.92),
    Facet(1, &[(908., 96.), (1192., -50.), (805., 462.), (592., 510.)], 0.92),
    Facet(1, &[(604., 491.), (1166., 347.), (1031., 558.), (404., 728.)], 0.92),
    Facet(2, &[(-114., 350.), (363., 226.), (314., 289.), (-119., 401.)], 0.60),
    Facet(2, &[(219., 289.), (363., 226.), (114., 507.), (-67., 569.)], 0.60),
    Facet(2, &[(-62., 557.), (364., 437.), (217., 640.), (-116., 710.)], 0.60),
    Facet(3, &[(-145., 795.), (582., 606.), (409., 845.), (-84., 974.)], 1.),
    Facet(3, &[(355., 790.), (582., 606.), (287., 1074.), (112., 1110.)], 1.),
    Facet(5, &[(1080., 183.), (1151., 72.), (1640., -37.), (1509., 93.)], 0.73),
    Facet(5, &[(1484., 64.), (1634., 44.), (1455., 326.), (1285., 370.)], 0.73),
    Facet(5, &[(1285., 370.), (1648., 265.), (1637., 341.), (1165., 465.)], 0.73),
    Facet(6, &[(800., 814.), (902., 685.), (1586., 507.), (1462., 647.)], 0.96),
    Facet(6, &[(1303., 652.), (1585., 508.), (1251., 1018.), (1044., 1084.)], 0.96),
    Facet(7, &[(420., 181.), (544., -36.), (561., -36.), (456., 143.)], 0.86),
    Facet(8, &[(1031., 300.), (1240., 220.), (1182., 252.)], 0.86),
    Facet(9, &[(671., 843.), (778., 686.), (754., 742.)], 0.78),
    Facet(10, &[(785., 322.), (841., 258.), (836., 277.)], 0.78),
    Facet(11, &[(132., 730.), (366., 643.), (277., 686.)], 0.63),
    Facet(12, &[(550., 958.), (703., 727.), (626., 863.)], 0.89),
];

pub fn drift(i: usize, time: f32) -> Vec2 {
    let seed = i as f32;
    let rate = 0.11 + 0.013 * (seed * 3.7).rem_euclid(9.);
    let a = time * rate + 2.123 * seed;
    let b = time * (rate * 0.739 + 0.017) + 3.693 * seed;
    let scale = if (7..=12).contains(&i) { 1.19 } else { 0.96 };
    vec2(9.8 * a.sin() + 5.7 * b.cos(), -5.3 * a.sin() + 6.4 * (b + 0.51).sin()) * scale
}

pub fn positions(time: f32, intensity: f32) -> [Vec2; N] {
    std::array::from_fn(|i| (drift(i, time) - drift(i, 0.)) * intensity)
}

#[test]
fn shared_faces_move_continuously_and_freeze_at_zero_intensity() {
    let a = positions(1., 0.88);
    let b = positions(1. + 1. / 60., 0.88);
    assert_eq!(a, positions(1., 0.88));
    assert_ne!(a, positions(5., 0.88));
    assert!(a.iter().zip(b).all(|(p, q)| (*p - q).length() < 0.15));
    assert_eq!(positions(1., 0.), positions(50., 0.));
    assert!(SHAPES.iter().all(|face| face.0 < N));
}

#[cfg(test)]
mod dimming_tests {
    use super::Dimming;

    #[test]
    fn both_directions_are_smooth_and_reach_the_same_limits_at_different_frame_rates() {
        for fps in [24, 30, 60, 75, 120, 144, 240] {
            let mut dim = Dimming::default();
            let step = 1. / fps as f32;
            for dark in [true, false] {
                let mut last = dim.page_opacity();
                let mut count = 0;
                loop {
                    let moving = dim.update(dark, false, step, false);
                    count += 1;
                    let level = dim.page_opacity();
                    assert!((0.0..=0.27).contains(&level));
                    assert_eq!(level > last, dark);
                    assert!((level - last).abs() <= 0.27 * 1.5 * step / Dimming::DURATION + 1e-6);
                    if !moving {
                        break;
                    }
                    last = level;
                }
                assert!((count as f32 * step - Dimming::DURATION).abs() <= step + 1e-6);
                assert_eq!(dim.page_opacity(), if dark { 0.27 } else { 0. });
                assert!(!dim.update(dark, false, step, false));
            }
        }
    }

    #[test]
    fn interrupted_fade_retraces_the_current_phase_and_never_resets_on_tab_change() {
        let mut dim = Dimming::default();
        let quarter = Dimming::DURATION / 4.;
        assert!(dim.update(true, false, quarter, false));
        let first = dim.page_opacity();
        assert!(first > 0. && first < 0.27 / 4.);
        assert!(dim.update(true, false, quarter, false));
        assert_eq!(dim.page_opacity(), 0.135);
        assert!(dim.update(false, false, quarter, false));
        assert_eq!(dim.page_opacity(), first);
        assert!(!dim.update(false, false, quarter, false));
        assert_eq!(dim.page_opacity(), 0.);
    }

    #[test]
    fn menu_and_page_are_independent_and_reduced_motion_is_immediate() {
        let mut dim = Dimming::default();
        assert!(!dim.update(true, false, 0., true));
        assert!(dim.update(true, true, Dimming::DURATION * 0.5, false));
        assert_eq!(dim.page_opacity(), 0.27);
        assert_eq!(dim.menu_opacity(), 0.09);
        assert!(!dim.update(true, true, 0., true));
        assert_eq!(dim.menu_opacity(), 0.18);
        assert!(dim.update(false, false, 0.06, false));
        assert!(!dim.update(false, false, 0., true));
        assert_eq!((dim.page_opacity(), dim.menu_opacity()), (0., 0.));
    }
}
