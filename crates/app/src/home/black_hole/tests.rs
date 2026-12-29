use super::*;
use crate::{scene::Route, settings::Settings};

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.00002, "{a} != {b}");
}

#[test]
fn the_two_beziers_join_the_base_and_stay_clear_of_the_core() {
    for i in 0..=120 {
        for v in [-7., -4., -1., 0., 1., 4., 7.] {
            let s = Flow::at(i as f32 / 120., v);
            let [l, r] = s.arms;
            let left = s.ribbon(l, 0.);
            let right = s.ribbon(r, 0.);
            near(left.top, right.top);
            near(left.bottom, right.bottom);
            assert!(left.top > 0.13 && left.bottom < CORE);
            assert!(left.height() > 0.10);
            // Equal world tangents at the join, even in a reversal.
            let (mut top, mut bottom) = (0., 0.);
            for a in s.arms {
                let pin = s.ribbon(a, 1.);
                let edge = s.wing(a, 1.);
                near(pin.x, edge.x);
                near(pin.bottom, edge.bottom);
                assert!(edge.top <= pin.top);
                assert!(a.end + 0.00001 >= a.join + 0.5 * a.open && a.end <= HALF);
                if a.open == 0. {
                    near(pin.height(), 0.);
                    // Thumbnail and type bounds at the maximum font scale.
                    assert!(JOIN + a.end * HEIGHT < 282.7 - 11.4 - 5.);
                    assert!(JOIN - a.end * HEIGHT > 127.5 + 85.5 / 2. + 5.);
                }
                let toe = s.ribbon(a, 0.001);
                top += (toe.top - left.top) / a.join;
                bottom += (toe.bottom - left.bottom) / a.join;
                for j in 0..=100 {
                    let t = j as f32 / 100.;
                    let b = s.ribbon(a, t);
                    assert!(b.top <= b.bottom && b.bottom <= 0.501);
                    assert!(s.wing(a, t).height() >= 0.);
                    if b.x.abs() <= 0.5 {
                        assert!(b.height() > 0.042 && b.top >= 0.034, "{i} {v} {b:?}");
                    }
                }
            }
            near(top, 0.);
            near(bottom, 0.);
        }
    }
}

#[test]
fn reflection_is_continuous_in_both_travel_directions() {
    for n in 0..=200 {
        let p = n as f32 / 200.;
        for v in [0., 1.5, 3., 5.] {
            let a = Flow::at(p, v);
            let b = Flow::at(1. - p, -v);
            near(a.pull, b.pull);
            near(a.drift, -b.drift);
            for (l, r) in a.arms.into_iter().zip(b.arms.into_iter().rev()) {
                near(l.end, r.end);
                near(l.join, r.join);
                for i in 0..=20 {
                    let u = i as f32 / 20.;
                    for (left, right) in [(a.ribbon(l, u), b.ribbon(r, u)), (a.wing(l, u), b.wing(r, u))] {
                        near(left.x, -right.x);
                        near(left.top, right.top);
                        near(left.bottom, right.bottom);
                    }
                }
            }
        }
    }
}

fn trajectory(hz: usize, to_pair: bool) -> Vec<f32> {
    let s = Settings::default();
    let mut route = Route::default();
    let dt = 1. / hz as f32;
    route.step(!to_pair, None, Some(1), dt, &s);
    let mut samples = Vec::new();
    let mut landing = None;
    let mut passages = 0;
    for n in 1..=hz * 2 {
        route.step(to_pair, None, Some(1), dt, &s);
        let f = Flow::sample(route.flow);
        let phase = if to_pair { f.p } else { 1. - f.p };
        if n % (hz / 6) == 0 {
            samples.push(phase);
        }
        if (0.40..0.60).contains(&phase) {
            passages += 1;
            assert!(f.arms.iter().all(|a| a.open > 0.66));
            assert!(f.pull > 0.8);
        }
        if phase == 1. {
            landing.get_or_insert(n);
        }
        if landing.is_some() {
            near(phase, 1.);
        }
    }
    let time = landing.unwrap() as f32 / hz as f32;
    assert!((0.410..0.485).contains(&time), "{hz} Hz, {time} s");
    assert!(passages > 0);
    samples
}

#[test]
fn both_directions_settle_at_30_60_and_144_hz() {
    let reference = trajectory(60, true);
    for hz in [30, 60, 144] {
        for direction in [true, false] {
            for (&a, b) in reference.iter().zip(trajectory(hz, direction)) {
                near(a, b);
            }
        }
    }
}

#[test]
fn reversal_keeps_material_moving_and_reduced_motion_lands_immediately() {
    let mut s = Settings::default();
    let mut r = Route::default();
    r.step(false, None, Some(1), 0., &s);
    for _ in 0..22 {
        r.step(true, None, Some(1), 1. / 120., &s);
    }
    let before = r.plate();
    let v = r.flow.velocity();
    assert!(v > 2. && (0.4..0.6).contains(&before.2));
    r.step(false, None, Some(1), 0., &s);
    assert_eq!(r.plate(), before);
    assert_eq!(v, r.flow.velocity());
    r.step(false, None, Some(1), 0.002, &s);
    assert!(r.plate().2 > before.2 && r.plate().2 - before.2 < 0.010);
    for _ in 0..20 {
        r.step(false, None, Some(1), 1. / 120., &s);
    }
    assert!(r.flow.velocity() < 0.);
    s.reduced = true;
    for double in [true, false, true, true] {
        assert!(!r.step(double, None, Some(1), 1. / 60., &s));
        let f = Flow::sample(r.flow);
        assert_eq!(f.p, f32::from(double));
        assert_eq!(f.pull, 0.);
        assert_eq!(f.drift, 0.);
        near(f.arms[usize::from(double)].end, HALF);
        near(f.arms[usize::from(!double)].end, TIP);
    }
}
