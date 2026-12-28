//! Параметры оформления. В этом файле нет ссылок, адресов и имён серверов.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, io, path::PathBuf};
use zzzvpn_core::APP_NAME;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub light: bool,
    pub vertical: bool,
    pub bounds: [Option<crate::layout::Bounds>; 2],
    pub order: [crate::order::Order; 5],
    pub expanded: bool,
    pub pinned: bool,
    pub scale: f32,
    pub decor: f32,
    pub grain: bool,
    pub physics: bool,
    pub bounce: f32,
    pub swing: f32,
    pub inertia: f32,
    pub speed: f32,
    pub reduced: bool,
    pub alarm: f32,
    pub eco: bool,
    pub mute: bool,
    pub hover: bool,
    pub volume: [f32; 5],
    pub masked: bool,
    pub stars: BTreeSet<u64>,
    pub launch_at_login: bool,
    pub connect_at_login: bool,
    pub collapsed: BTreeSet<u64>,
    pub compact_collapsed: [BTreeSet<u64>; 4],
    pub demo_order: Vec<u64>,
    pub demo_double: bool,
    pub demo_entry: Option<u64>,
    pub demo_mode: zzzvpn_core::config::Mode,
    pub demo_server: u64,
    pub demo_lan: bool,
    pub demo_protection: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            light: false,
            vertical: true,
            bounds: Default::default(),
            order: Default::default(),
            expanded: false,
            pinned: true,
            scale: 1.,
            decor: 0.88,
            grain: true,
            physics: true,
            bounce: 1.,
            swing: 1.,
            inertia: 1.,
            speed: 1.,
            reduced: false,
            alarm: 0.72,
            eco: false,
            mute: false,
            hover: true,
            volume: [0.05, 0.57, 0.74, 0.8, 0.54],
            masked: true,
            stars: BTreeSet::new(),
            launch_at_login: false,
            connect_at_login: false,
            collapsed: BTreeSet::new(),
            compact_collapsed: Default::default(),
            demo_order: vec![],
            demo_double: false,
            demo_entry: None,
            demo_mode: Default::default(),
            demo_server: 1,
            demo_lan: true,
            demo_protection: false,
        }
    }
}
impl Settings {
    pub fn motion(&self) -> bool {
        self.physics && !self.reduced
    }
    fn path(demo: bool) -> io::Result<PathBuf> {
        let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?).join(APP_NAME);

        Ok(dir.join(if demo { "demo.json" } else { "ui.json" }))
    }
    pub fn load(demo: bool) -> Self {
        let mut s: Self = Self::path(demo)
            .ok()
            .and_then(|p| fs::read(p).ok())
            .and_then(|v| serde_json::from_slice(&v).ok())
            .unwrap_or_else(|| {
                let mut s = Self::default();
                if demo {
                    s.stars.extend([1, 3]);
                }
                s
            });
        s.scale = s.scale.clamp(0.85, 1.2);
        s.speed = s.speed.clamp(0.5, 1.8);
        s.inertia = s.inertia.clamp(0.4, 1.8);
        for n in [&mut s.bounce, &mut s.swing] {
            *n = n.clamp(0., 2.);
        }
        for n in s.volume.iter_mut().chain([&mut s.decor, &mut s.alarm]) {
            *n = n.clamp(0., 1.);
        }
        if !(1..=crate::demo::SERVERS.len() as u64).contains(&s.demo_server) {
            s.demo_server = 1;
        }
        if !s.pinned {
            s.expanded = false;
        }
        s
    }
    pub fn save(&self, demo: bool) -> io::Result<()> {
        if zzzvpn_core::installed::removing() {
            return Ok(());
        }
        let file = Self::path(demo)?;
        fs::create_dir_all(file.parent().ok_or(io::ErrorKind::NotFound)?)?;
        let tmp = file.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, file)
    }
}

#[test]
fn portrait_is_default_and_saved_orientation_wins() {
    assert!(Settings::default().vertical);
    let old: Settings = serde_json::from_str(r#"{"light":true}"#).unwrap();
    assert!(old.vertical && old.light);
    for vertical in [false, true] {
        let saved = Settings { vertical, ..Default::default() };
        let reloaded: Settings = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(reloaded.vertical, vertical);
    }
}

#[test]
fn fresh_settings_and_saved_choices() {
    let mut prefs = Settings::default();
    assert_eq!(prefs.volume, [0.05, 0.57, 0.74, 0.8, 0.54]);
    assert!(!prefs.launch_at_login && !prefs.connect_at_login && !prefs.demo_double && prefs.collapsed.is_empty());
    assert!(prefs.demo_lan && prefs.masked && !prefs.demo_protection);
    prefs.volume[0] = 0.32;
    prefs.stars.insert(42);
    prefs.collapsed.insert(18);
    let text = serde_json::to_string(&prefs).unwrap();
    let loaded: Settings = serde_json::from_str(&text).unwrap();
    assert!(prefs == loaded);
}
