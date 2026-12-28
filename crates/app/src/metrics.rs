//! История сеанса не записывается на диск.
use std::{collections::VecDeque, time::Instant};
use zzzvpn_core::ipc::{Phase, Status, Traffic};
#[derive(Default)]
pub struct Metrics {
    pub started: Option<Instant>,
    last: Option<(Instant, Traffic)>,
    pub speed: [f32; 2],
    pub totals: Traffic,
    pub history: VecDeque<[f32; 2]>,
    pub peak: [f32; 2],
    pub duration: u64,
    pub measured: bool,
}
impl Metrics {
    pub fn sample(&mut self, s: &Status, now: Instant) {
        if s.phase != Phase::Connected {
            self.started = None;
            self.speed = [0.; 2];
            self.measured = false;
            return;
        }
        if self.started.is_none() {
            *self = Self { started: Some(now), ..Self::default() };
        }
        self.duration = now.duration_since(self.started.unwrap()).as_secs();
        let Some(n) = s.traffic else {
            self.measured = false;
            self.speed = [0.; 2];
            self.last = None;
            return;
        };
        self.totals = n;
        let (_, prev) = *self.last.get_or_insert((now, n));
        let dt = n.sample_ms.saturating_sub(prev.sample_ms) as f32 / 1000.;
        if dt < 0.1 {
            return;
        }
        self.last = Some((now, n));
        self.measured = true;
        self.speed =
            [n.download_total.saturating_sub(prev.download_total), n.upload_total.saturating_sub(prev.upload_total)]
                .map(|b| b as f32 * 8. / 1e6 / dt);
        for i in 0..2 {
            self.peak[i] = self.peak[i].max(self.speed[i]);
        }
        if self.history.len() == 90 {
            self.history.pop_front();
        }
        self.history.push_back(self.speed);
    }
    pub fn timer(&self) -> String {
        let t = self.duration;
        format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    }
    pub fn progress(&self, now: Instant) -> f32 {
        self.last.map_or(1., |(t, _)| (now.duration_since(t).as_secs_f32() * 2.2).min(1.))
    }
}
pub fn bytes(n: u64) -> String {
    let mut value = n as f64;
    for unit in ["Б", "КБ", "МБ", "ГБ", "ТБ"] {
        if value < 1000. || unit == "ТБ" {
            return if unit == "Б" { format!("{n} Б") } else { format!("{value:.1} {unit}") };
        }
        value /= 1000.;
    }
    unreachable!()
}
#[test]
fn counter_reset_is_not_a_spike() {
    let now = Instant::now();
    let mut m = Metrics::default();
    for (i, n) in [0, 1_000_000, 1024].into_iter().enumerate() {
        m.sample(
            &Status {
                phase: Phase::Connected,
                traffic: Some(Traffic { download_total: n, upload_total: 0, sample_ms: i as u64 * 1000 }),
                ..Default::default()
            },
            now + std::time::Duration::from_secs(i as u64),
        );
    }
    assert_eq!(m.peak[0], 8.);
    assert_eq!(m.speed[0], 0.);
}

#[test]
fn frame_timing_cannot_inflate_traffic() {
    let now = Instant::now();
    let mut m = Metrics::default();
    for (count, when) in [(0, 0), (1_000_000, 1000), (2_000_000, 2000), (2_000_000, 2000), (2_000_000, 3000)] {
        let n = Traffic { download_total: count, upload_total: 0, sample_ms: when };
        m.sample(&Status { phase: Phase::Connected, traffic: Some(n), ..Default::default() }, now);
    }
    assert_eq!(m.history.len(), 3);
    assert_eq!(m.peak[0], 8.);
    assert_eq!(m.speed[0], 0.);
}
