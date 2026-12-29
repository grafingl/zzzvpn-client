use super::*;

#[test]
fn the_clock_does_not_catch_up_after_occlusion() {
    let mut fx = Simulation::default();
    fx.sample(0, 0., true, 1., 0.);
    fx.sample(1, 0.015, true, 1., 0.);
    let time = fx.clock;
    let before = fx.grains.map(|g| (g.generation, g.progress));
    assert!(time > 0.);
    for (nr, at, live) in
        [(1, 0.03, true), (2, 0.04, false), (3, 1., false), (4, 1.05, true), (500, 7., true), (501, 14., true)]
    {
        fx.sample(nr, at, live, 1., 1.);
        assert_eq!(time, fx.clock);
        assert_eq!(before, fx.grains.map(|g| (g.generation, g.progress)));
    }
    fx.sample(502, 14.01, true, 1., 0.);
    assert!((fx.clock - time - 0.01).abs() < 0.00001);
    let still = fx.snapshot(false);
    assert!(!still.pose.live && !still.dust);
    assert_eq!(still.pose.core, Vec2::ZERO);
    assert_eq!(still.pose.load, [0., 0.]);
    assert_eq!(still.pose.boost, 0.);
}

#[test]
fn the_orbit_is_bounded_and_the_disk_lags() {
    let mut fx = Simulation::default();
    let first = fx.snapshot(true).pose;
    assert!((6.0..=9.0).contains(&LAP));
    for n in 0..=360 {
        fx.clock = LAP * n as f64 / 360.;
        let pose = fx.snapshot(true).pose;
        assert!(pose.core.x.abs() <= 0.025 && pose.core.y.abs() <= 0.015);
        let point = pose.core / vec2(0.0245, 0.0146);
        assert!((point.length() - 1.).abs() < 1e-5);
        assert!(pose.core.x * pose.disk.y - pose.core.y * pose.disk.x < 0.);
        assert!((pose.core - pose.disk).length() < 0.006);
    }
    assert!((first.core - fx.snapshot(true).pose.core).length() < 1e-6);
}

#[test]
fn wave_fronts_advance_inward_and_do_not_reset_the_whole_surface() {
    for side in 0..2 {
        let mut previous = Current::at(0., side);
        let mut hits = 0;
        for i in 1..120 * 60 {
            let now = Current::at(i as f64 / 120., side);
            assert!((now.pressure - previous.pressure).abs() < 0.04);
            if now.pressure > 0.85 && previous.pressure <= 0.85 {
                hits += 1;
            }
            let mut remains = false;
            for old in previous.waves {
                if old.weight < 0.20 || old.at < 0.01 {
                    continue;
                }
                let crest = now.waves.iter().find(|c| c.at < old.at && old.at - c.at < 0.04).unwrap();
                assert!(crest.width <= old.width);
                remains = true;
            }
            assert!(remains);
            previous = now;
        }
        assert!((25..=28).contains(&hits));
    }
}

fn sequence(hz: usize) -> Simulation {
    let mut fx = Simulation::default();
    let mut births = 0;
    for _ in 0..hz * 46 {
        let before = fx.grains;
        fx.advance(1. / hz as f32, 0.);
        let frame = fx.snapshot(true);
        let s = frame.compose(Flow::at(0., 0.));
        for (old, g) in before.into_iter().zip(fx.grains) {
            let next = g.point(s, g.progress);
            assert!(next.is_finite() && next.y.abs() < 0.51);
            if old.generation != g.generation {
                births += 1;
                assert_eq!(old.generation + 1, g.generation);
                assert!(old.progress > 0.96 && g.progress <= 0.);
                assert_eq!(g.alpha(next), 0.);
            } else {
                assert!(g.progress > old.progress);
                assert!(g.radius(g.progress) <= old.radius(old.progress));
            }
        }
        assert!(fx.grains.iter().filter(|g| g.progress > 0.03).count() >= 8);
    }
    assert!(births > 110);
    fx
}

#[test]
fn particle_pool_survives_30_60_and_144_hz() {
    let reference = sequence(60);
    for hz in [30, 144] {
        let state = sequence(hz);
        for (a, b) in reference.grains.into_iter().zip(state.grains) {
            assert_eq!(a.generation, b.generation);
            assert!((a.progress - b.progress).abs() < 0.0005);
        }
    }
}

#[test]
fn seam_and_particles_survive_many_reversals() {
    let mut fx = Simulation::default();
    let mut s = Spring::default();
    let mut maximum = 0.0f32;
    for i in 0..1800 {
        let dt = 1. / 120.;
        let phase = f32::from((i / 23) % 2 == 0);
        let old = fx.grains.map(|g| (g.progress, g.generation));
        s.follow(phase, dt, 7.7, 0.72);
        let shape = Flow::sample(s);
        fx.advance(0., shape.pull);
        assert_eq!(old, fx.grains.map(|g| (g.progress, g.generation)));
        let t = fx.transport;
        fx.advance(dt, shape.pull);
        assert!(fx.transport > t);
        let current = fx.snapshot(true);
        maximum = maximum.max(current.pose.boost);
        let flow = current.compose(shape);
        for a in flow.arms {
            assert!(a.end <= HALF && a.join <= a.end);
            for u in 0..=25 {
                let b = flow.ribbon(a, u as f32 / 25.);
                assert!(b.height() >= -0.0001 && b.x.is_finite());
                if (b.x - current.pose.core.x).abs() < 0.20 {
                    assert!(b.top > current.pose.core.y + 0.07);
                }
            }
        }
    }
    assert!(maximum > 0.55);
    for _ in 0..120 {
        fx.advance(1. / 120., 0.);
    }
    assert!(fx.snapshot(true).pose.boost < 0.001);
}
