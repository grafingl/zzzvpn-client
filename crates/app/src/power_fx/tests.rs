//! Only deterministic model and egui tests. No shell, window or VPN required.
use super::model::HZ;
use super::*;
use crate::{
    accents::ButtonMotion,
    physics::Pose,
    theme::{LIME, ORANGE, PURE, Palette, RED},
};
use eframe::egui::{Context, RawInput, Sense, pos2, vec2};

fn positions(s: &Simulation) -> Vec<Vec2> {
    s.motes
        .iter()
        .map(|p| p.body.at(s.mix))
        .chain(s.ribbons.iter().flat_map(|r| r.knots.iter().map(|k| k.at(s.mix))))
        .collect()
}
fn motion(cursor: Option<Vec2>) -> Motion {
    Motion { pointer: cursor, ..Default::default() }
}
fn step(s: &mut Simulation, count: usize, input: Motion, phase: Phase, tune: &Settings) {
    for _ in 0..count {
        s.advance(1. / HZ as f32, input, phase, tune)
    }
}
fn run(hz: usize) -> Vec<Vec<Vec2>> {
    let mut sim = Simulation::default();
    let mut poses = Vec::new();
    let stride = hz / 30;
    let settings = Settings::default();
    let at = |n: usize| {
        let t = n as f32 / hz as f32;
        let x = if t < 1. {
            -82.
        } else if t < 2. {
            -82. + (t - 1.) * 154.
        } else if t < 2.5 {
            72. - (t - 2.) * 308.
        } else {
            -82.
        };
        Motion { pointer: Some(vec2(x, 18.)), ..Default::default() }
    };
    for n in 1..=hz * 8 {
        let phase = match ((n - 1) / hz) % 8 {
            0 | 1 | 6 => Phase::Disconnected,
            2 | 3 => Phase::Connecting,
            4 => Phase::Connected,
            5 => Phase::Disconnecting,
            _ => Phase::Failed,
        };
        if n == 2 * hz + 1 {
            sim.pulse(Kind::Press, vec2(72., 18.), &settings)
        }
        if n == 4 * hz + 1 {
            sim.pulse(Kind::Seal, Vec2::ZERO, &settings)
        }
        if n == 7 * hz + 1 {
            sim.pulse(Kind::Break, vec2(73., -18.), &settings)
        }
        let mut sample = at(n);
        // Sample an equivalent, linearly interpolable acceleration at all three rates.
        let u = n as f32 / hz as f32;
        sample.force.x = -8. * (1. - (u - 5.).abs() * 2.).max(0.);
        sim.advance(1. / hz as f32, sample, phase, &settings);
        if n % stride == 0 {
            poses.push(positions(&sim));
        }
    }
    assert_eq!(sim.ticks, 960);
    poses
}
#[test]
fn same_motion_at_30_60_and_120_hz() {
    let reference = run(120);
    for freq in [30, 60] {
        let actual = run(freq);
        let mut peak = 0f32;
        let mut total = 0.;
        let mut n = 0;
        for (frame, other) in reference.iter().zip(actual) {
            for (p, q) in frame.iter().zip(other) {
                let error = (*p - q).length();
                peak = peak.max(error);
                total += error * error;
                n += 1;
            }
        }
        let rms = (total / n as f32).sqrt();
        println!("hz={freq} samples={n} max_error={peak:.6} rms={rms:.6}");
        assert!(peak < 0.25 && rms < 0.03);
    }
}

#[test]
fn idle_never_stalls_repeats_or_locks_the_lanes() {
    let mut sim = Simulation::default();
    let tune = Settings::default();
    let mut start = positions(&sim);
    let initial = start.clone();
    let mut shortest = f32::MAX;
    let mut closest = f32::MAX;
    let mut near_count = 0;
    let mut differences = 0;
    for _ in 0..60 {
        step(&mut sim, 30, Motion::default(), Phase::Disconnected, &tune);
        let pts = positions(&sim);
        let travel = pts.iter().zip(&start).map(|(a, b)| (*a - *b).length()).sum::<f32>() / pts.len() as f32;
        shortest = shortest.min(travel);
        let delta = pts.iter().zip(&initial).map(|(a, b)| (*a - *b).length()).sum::<f32>() / pts.len() as f32;
        closest = closest.min(delta);
        let speeds = sim.ribbons.each_ref().map(|r| r.knots[0].v.length());
        if (speeds[1] - speeds[4]).abs() > 2. {
            differences += 1;
        }
        if sim.ribbons.iter().any(|r| r.knots.iter().any(|k| k.p.length() < 38.)) {
            near_count += 1
        }
        start = pts;
    }
    println!(
        "idle_s=15 min_mean_step_250ms={shortest:.3} min_distance_from_first={closest:.3} cross={near_count} distinct_speeds={differences}"
    );
    assert!(shortest > 1.0 && closest > 1. && near_count > 0 && differences > 35);
    assert_eq!(sim.offsets(), [0.; 3], "No spring drift in the original idle wave");
}
#[test]
fn bounded_vertices_and_stroke_clearance_in_all_phases() {
    let origin = pos2(578., 220.);
    let mut sim = Simulation::default();
    let mut longest = 0f32;
    let mut frames = 0;
    let mut vertices = 0;
    let mut spring_peak = 0f32;
    for (mass, rate) in [(0.4, 1.8), (1., 1.), (1.8, 0.5)] {
        let mut tune = Settings { speed: rate, inertia: mass, bounce: 2., swing: 2., ..Default::default() };
        for i in 0..600 {
            tune.eco = (i / 100) % 2 != 0;
            let phase = [Phase::Disconnected, Phase::Connecting, Phase::Connected, Phase::Disconnecting, Phase::Failed]
                [i / 120];
            let angle = i as f32 * 0.19;
            let pos = Vec2::angled(angle) * (if i % 3 == 0 { 124. } else { 68. });
            if i % 23 == 0 {
                sim.pulse(Kind::Press, pos, &tune);
            }
            if i % 81 == 0 {
                sim.nudge(if i % 2 == 0 { 1. } else { -1. }, &tune)
            }
            if i == 240 {
                sim.pulse(Kind::Seal, Vec2::ZERO, &tune)
            }
            if i == 480 {
                sim.pulse(Kind::Break, vec2(73., -18.), &tune)
            }
            let data = Motion {
                pointer: Some(pos),
                held: if i % 80 < 35 { Some(pos) } else { None },
                force: Vec2::angled(angle * 2.) * 24.,
                focus: i % 60 < 30,
            };
            sim.advance([1. / 30., 1. / 60., 1. / 120.][i % 3], data, phase, &tune);
            let scale = [0.6, 0.782, 1., 1.5][i % 4];
            let mesh = sim.mesh(origin, scale, phase);
            assert!(mesh.is_valid() && !mesh.indices.is_empty());
            for v in &mesh.vertices {
                let p = (v.pos - origin) / scale;
                assert!(p.is_finite() && p.length() <= MASK, "mask escape {p:?}");
                if phase == Phase::Disconnected {
                    let ink = v.color;
                    assert!(ink.r() <= ink.g() && ink.g() <= ink.b(), "offline must be neutral or cool");
                }
            }
            frames += 1;
            vertices += mesh.vertices.len();
            for r in &sim.ribbons {
                for knots in r.knots.windows(2) {
                    longest = longest.max((knots[0].p - knots[1].p).length() / r.spacing);
                    assert!(knots[1].p.is_finite() && knots[1].v.is_finite() && knots[1].p.length() <= 76.01);
                }
            }
            for shift in sim.offsets() {
                assert!(shift.abs() <= 2.201);
                spring_peak = spring_peak.max(shift.abs());
            }
            assert!(sim.water.waves.len() <= 3);
        }
    }
    println!("mask_frames={frames} vertices={vertices} max_link_ratio={longest:.3} spring_peak={spring_peak:.3}");
    assert!(spring_peak > 0.3);
    assert!(longest < 1.6, "unresolved stretch");
}

#[test]
fn damping_shortens_trails_and_oscillations() {
    let tune = Settings::default();
    let mut sim = Simulation::default();
    sim.pulse(Kind::Press, vec2(0., 63.), &tune);
    sim.nudge(1., &tune);
    step(&mut sim, 12, motion(Some(vec2(-70., 0.))), Phase::Disconnected, &tune);
    let at_peak = sim.offsets();
    for x in 0..12 {
        step(&mut sim, 1, motion(Some(vec2(-70. + 12. * x as f32, 0.))), Phase::Disconnected, &tune);
    }
    let longest = |s: &Simulation| s.motes.iter().map(|m| m.trail.length()).fold(0., f32::max);
    let peak = longest(&sim);
    let ghosts = sim.water.wakes.iter().filter(|w| w.intensity > 0.2).count();
    assert!(at_peak.iter().any(|v| v.abs() > 0.05) && ghosts > 0);
    step(&mut sim, 300, Motion::default(), Phase::Disconnected, &tune);
    assert!(sim.water.waves.is_empty() && sim.water.wakes.iter().all(|w| w.intensity == 0.));
    assert!(sim.offsets().iter().all(|v| v.abs() < 0.01));
    assert!(sim.water.dimple(1.).abs() < 0.001);
    println!("wake_points={ghosts} fast_max_length={peak:.3} settled_max_length={:.3}", longest(&sim));
    assert!(peak > longest(&sim));
}

#[test]
fn pause_reduced_disabled_and_eco_are_independent() {
    let mut fx = Simulation::default();
    let mut s = Settings { decor: 0., ..Default::default() };
    step(&mut fx, 14, Motion::default(), Phase::Disconnected, &s);
    let at = positions(&fx);
    fx.advance(25., motion(Some(vec2(-69., -15.))), Phase::Disconnected, &s);
    assert_eq!(positions(&fx), at);
    assert_eq!(fx.ticks, 14);
    fx.pulse(Kind::Press, vec2(-62., 7.), &s);
    step(&mut fx, 6, motion(Some(vec2(-62., 7.))), Phase::Disconnected, &s);
    let at = positions(&fx);
    let count = fx.ticks;
    let original = fx.mesh(Pos2::ZERO, 1., Phase::Disconnected);
    s.reduced = true;
    for _ in 0..600 {
        fx.pulse(Kind::Press, vec2(-45., 1.), &s);
        fx.nudge(1., &s);
        fx.advance(0.1, motion(Some(vec2(72., 7.))), Phase::Disconnected, &s);
    }
    let idle = fx.mesh(Pos2::ZERO, 1., Phase::Disconnected);
    assert_eq!(fx.ticks, count);
    assert_eq!(positions(&fx), at);
    assert_eq!(original.indices, idle.indices);
    assert_eq!(original.vertices, idle.vertices);
    s.reduced = false;
    fx.advance(1. / 60., Motion::default(), Phase::Disconnected, &s);
    assert_eq!(fx.ticks, count + 2);
    assert!(fx.water.waves.is_empty());
    let full = fx.visible_motes().count();
    let triangles = fx.mesh(Pos2::ZERO, 1., Phase::Disconnected).indices.len() / 3;
    s.eco = true;
    step(&mut fx, 6, Motion::default(), Phase::Disconnected, &s);
    let light = fx.visible_motes().count();
    let eco_tri = fx.mesh(Pos2::ZERO, 1., Phase::Disconnected).indices.len() / 3;
    assert!(light < full * 2 / 3 && eco_tri < triangles * 2 / 3);
    println!("full_particles={full} eco_particles={light} full_triangles={triangles} eco_triangles={eco_tri}");
    s.physics = false;
    fx.pulse(Kind::Press, Vec2::ZERO, &s);
    fx.nudge(1., &s);
    let at = positions(&fx);
    step(&mut fx, 100, motion(Some(vec2(-70., 0.))), Phase::Disconnected, &s);
    assert_ne!(positions(&fx), at);
    assert_eq!(fx.offsets(), [0.; 3]);
    assert!(fx.water.waves.is_empty());
}

fn view(mode: Mode, exit: u64, via: Option<u64>) -> Selection {
    Selection { mode, exit: Some((exit, 1)), entry: via.map(|v| (v, 1)), double: via.is_some() }
}
#[test]
fn one_local_press_one_acknowledgement_and_only_real_seals() {
    let mut fx = PowerFx::default();
    let s = Settings::default();
    let keep = Some(view(Mode::Tun, 1, None));
    fx.signals.observe(Phase::Disconnected, keep, false, true);
    fx.frame.dt = 1. / 60.;
    let mut pointer = Pointer {
        pos: Some(vec2(-109., 0.)),
        press: Some(vec2(-109., 0.)),
        button: true,
        enabled: true,
        ..Default::default()
    };
    fx.react(pointer, Phase::Disconnected, Vec2::ZERO, &s);
    let w = fx.sim.water.waves[0];
    assert!(w.origin.x < -80. && w.origin.length() <= 81.);
    assert!(fx.held.is_some());
    pointer.press = None;
    pointer.pos = Some(vec2(12., 37.));
    fx.react(pointer, Phase::Disconnected, Vec2::ZERO, &s);
    assert_eq!(fx.sim.water.dent_point, w.origin);
    pointer.button = false;
    pointer.mouse_click = true;
    fx.command();
    fx.react(pointer, Phase::Disconnected, Vec2::ZERO, &s);
    assert!(fx.held.is_none());
    fx.signals.observe(Phase::Connecting, keep, false, true);
    fx.react(Pointer::default(), Phase::Connecting, Vec2::ZERO, &s);
    assert_eq!(fx.sim.water.waves.len(), 1);
    // A speculative phase is not an authoritative transition.
    fx.react(Pointer::default(), Phase::Connected, Vec2::ZERO, &s);
    assert_eq!(fx.sim.water.waves.len(), 1);
    for _ in 0..3 {
        fx.signals.observe(Phase::Connected, keep, false, true);
        fx.react(Pointer::default(), Phase::Connected, Vec2::ZERO, &s);
    }
    assert_eq!(fx.sim.water.waves.len(), 2);
    assert_eq!(fx.sim.water.waves[1].kind, Kind::Seal);
    assert_eq!(fx.sim.water.waves[1].origin, Vec2::ZERO);
    let mut input = Pointer { enabled: true, ..Default::default() };
    fx.command();
    fx.react(input, Phase::Connected, Vec2::ZERO, &s);
    fx.signals.observe(Phase::Disconnecting, keep, false, true);
    fx.react(Pointer::default(), Phase::Disconnecting, Vec2::ZERO, &s);
    assert_eq!(fx.sim.water.waves.len(), 3);
    assert_eq!(fx.sim.water.waves[2].origin, Vec2::ZERO);
    fx.hide();
    input.press = Some(Vec2::X);
    input.enabled = false;
    fx.command();
    fx.react(input, Phase::Disconnecting, Vec2::ZERO, &s);
    assert!(fx.sim.water.waves.is_empty() && fx.held.is_none());
}

#[test]
fn external_commands_pair_swaps_mode_changes_and_no_replay() {
    let mut status = Signals::default();
    let a = Some(view(Mode::Tun, 2, Some(1)));
    status.observe(Phase::Disconnected, a, false, true);
    status.observe(Phase::Connecting, a, false, true);
    let external = status.consume(0.016);
    assert_eq!(external.wave, Some(Kind::Press));
    status.observe(Phase::Connecting, a, false, true);
    assert!(status.consume(0.016).wave.is_none());
    status.observe(Phase::Connected, a, false, true);
    assert_eq!(status.consume(0.016).wave, Some(Kind::Seal));
    let swap = Some(view(Mode::Tun, 1, Some(2)));
    status.observe(Phase::Connecting, swap, false, true);
    let pair = status.consume(0.016);
    assert!(pair.wave.is_none() && pair.side != 0.);
    status.observe(Phase::Connected, swap, false, true);
    assert_eq!(status.consume(0.016).wave, Some(Kind::Seal));
    let mode = Some(view(Mode::Proxy, 1, Some(2)));
    status.observe(Phase::Connected, mode, false, true);
    let nudge = status.consume(0.016);
    assert!(nudge.side < 0. && nudge.wave.is_none());
    status.observe(Phase::Connecting, mode, false, true);
    assert!(status.consume(0.016).wave.is_none());
    status.observe(Phase::Disconnecting, mode, false, true);
    status.observe(Phase::Disconnected, mode, false, true);
    assert!(status.consume(0.016).wave.is_none());
    status.observe(Phase::Failed, mode, true, true);
    assert_eq!(status.consume(0.016).wave, Some(Kind::Break));
    status.observe(Phase::Failed, mode, false, true);
    assert!(status.consume(0.016).wave.is_none());
    status.observe(Phase::Connected, a, false, false);
    status.observe(Phase::Connected, a, false, true);
    let back = status.consume(0.016);
    assert!(back.wave.is_none() && back.side == 0. && !status.recent);
}

#[test]
fn fixed_one_step_per_frame_and_no_pointer_jump_after_rotation() {
    let mut fx = PowerFx::default();
    let s = Settings::default();
    let bounds = Rect::from_min_size(Pos2::ZERO, vec2(1120., 700.));
    let o = pos2(578., 220.);
    let point = vec2(55., -17.);
    for zoom in [0.65, 0.782, 1., 1.32, 2.1] {
        assert!((local(o + point * zoom, o, zoom) - point).length() < 0.001);
    }
    for _ in 0..3 {
        fx.begin(41, 1. / 60., Forces::default(), true);
        if let Some(force) = fx.prepare(false, 1., 1., bounds, o) {
            let pointer = Pointer {
                pos: Some(point),
                press: Some(point),
                enabled: true,
                mouse_click: true,
                ..Default::default()
            };
            fx.command();
            fx.react(pointer, Phase::Disconnected, force, &s);
        }
    }
    assert_eq!(fx.sim.ticks, 2);
    assert_eq!(fx.sim.water.waves.len(), 1);
    let before = positions(&fx.sim);
    fx.begin(42, 0., Forces { near: vec2(99., 0.), far: Vec2::ZERO }, true);
    let f = fx.prepare(true, 2., 0.782, bounds, pos2(224., 300.)).unwrap();
    assert_eq!(f, Vec2::ZERO);
    assert_eq!(before, positions(&fx.sim));
    assert!(fx.held.is_none());
    fx.begin(43, 1. / 60., Forces::default(), false);
    fx.begin(44, 0.3, Forces::default(), true);
    let force = fx.prepare(true, 2., 0.782, bounds, pos2(224., 300.)).unwrap();
    fx.react(Pointer::default(), Phase::Disconnected, force, &s);
    assert_eq!(fx.sim.ticks, 2);
    assert!(fx.sim.water.waves.is_empty());
}

fn button_input(ctx: &Context, events: Vec<Event>, active: bool) -> Pointer {
    let mut pointer = Pointer::default();
    let raw = RawInput {
        events,
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(440., 440.))),
        focused: true,
        ..Default::default()
    };
    let mut frame = ctx.run_ui(raw, |ui| {
        let o = pos2(230., 210.);
        let d = Canvas { p: ui.painter().clone(), o, k: 1., font: 1., c: Palette::new(false) };
        let rect = Rect::from_center_size(o, vec2(222., 222.));
        if !active {
            ui.disable();
        }
        let res = ui.interact(rect, ui.make_persistent_id("power"), Sense::click());
        let pose = Pose { pushed: res.is_pointer_button_down_on(), ..Default::default() };
        pointer = sample(ui, &d, &Touch { pose, rect, res }, true);
    });
    frame.textures_delta.clear();
    pointer
}

#[test]
fn egui_same_frame_tap_and_popup_blocking() {
    let ctx = Context::default();
    let p = pos2(131., 210.);
    let corner = pos2(128., 110.);
    let tap = |pos: Pos2| {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        vec![Event::PointerMoved(pos), button(true), button(false)]
    };
    button_input(&ctx, vec![Event::PointerMoved(p)], true);
    let primary = button_input(&ctx, tap(p), true);
    assert_eq!(primary.press, Some(vec2(-99., 0.)));
    assert!(primary.mouse_click && !primary.button);
    let outside = button_input(&ctx, tap(corner), true);
    assert!(outside.press.is_none() && outside.pos.is_none());
    let blocked = button_input(&ctx, tap(p), false);
    assert!(!blocked.enabled && blocked.press.is_none() && blocked.pos.is_none());
}
#[test]
fn all_three_opaque_foreground_marks_survive_forces_and_transitions() {
    let mut marks = ButtonMotion::default();
    let mut fx = Simulation::default();
    let ctx = Context::default();
    let center = pos2(310., 190.);
    let mut prefs = Settings::default();
    for frame in 0..600 {
        let phase = [Phase::Disconnected, Phase::Connecting, Phase::Connected, Phase::Disconnecting, Phase::Failed]
            [frame / 120];
        let ink = match phase {
            Phase::Disconnected => PURE,
            Phase::Connected => LIME,
            Phase::Failed => RED,
            _ => ORANGE,
        };
        if frame % 40 == 0 {
            fx.pulse(Kind::Press, vec2(-9., 64.), &prefs);
        }
        prefs.reduced = (400..450).contains(&frame);
        prefs.eco = (150..230).contains(&frame);
        prefs.physics = frame < 520;
        let k = [0.6, 0.782, 1., 1.4][frame % 4];
        marks.advance(1. / 60., &prefs);
        fx.advance(1. / 60., Motion { force: vec2(8., -6.), ..motion(Some(vec2(9., 63.))) }, phase, &prefs);
        marks.set_power_offsets(fx.offsets());
        let mut output = ctx.run_ui(RawInput::default(), |ui| {
            let d = Canvas { p: ui.painter().clone(), o: center, k, c: Palette::new(false), font: 1. };
            fx.paint(&d, phase);
            marks.power(&d, ink);
        });
        output.textures_delta.clear();
        let mut count = 0;
        for shape in output.shapes.iter().rev().take(3) {
            let eframe::egui::Shape::Path(p) = &shape.shape else { panic!("foreground order") };
            assert!(p.closed && p.points.len() == 4 && p.fill == ink && ink.a() == 255);
            let xy = (Rect::from_points(&p.points).center() - center) / k;
            assert!((xy.x - 9. + count as f32 * 9.).abs() < 0.001);
            assert!((xy.y - 64.).abs() < 5.06);
            count += 1;
        }
        assert_eq!(count, 3);
    }
}
