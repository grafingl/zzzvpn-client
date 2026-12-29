//! Параметры оформления. В этом файле нет ссылок, адресов и имён серверов.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, io, path::PathBuf};
use zzzvpn_core::APP_NAME;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub light: bool,
    #[serde(deserialize_with = "crate::layout::load_bounds")]
    pub bounds: Option<crate::layout::Bounds>,
    /// Last normal window in the other orientation. Leave the existing bounds
    /// field readable by earlier releases and old profiles.
    #[serde(default, deserialize_with = "crate::layout::load_bounds", skip_serializing_if = "Option::is_none")]
    pub alternate_bounds: Option<crate::layout::Bounds>,
    #[serde(deserialize_with = "load_slots")]
    pub order: [crate::order::Order; 5],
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
    #[serde(skip)]
    pub masked: bool,
    pub stars: BTreeSet<u64>,
    pub launch_at_login: bool,
    pub connect_at_login: bool,
    /// Shared by the directory, favourites, every picker and filtered results.
    /// Key 0 is the personal group. Other keys are stable subscription IDs.
    pub collapsed: BTreeSet<u64>,
    #[serde(rename = "compact_collapsed", deserialize_with = "load_slots", skip_serializing)]
    pub(crate) legacy_collapsed: [BTreeSet<u64>; 4],
    #[cfg_attr(not(feature = "demo-only"), serde(skip))]
    pub demo_order: Vec<u64>,
    #[cfg_attr(not(feature = "demo-only"), serde(skip))]
    pub demo_double: bool,
    #[cfg_attr(not(feature = "demo-only"), serde(skip))]
    pub demo_pair: Option<(u64, u64)>,
    #[cfg_attr(not(feature = "demo-only"), serde(skip))]
    pub demo_zone: bool,
    #[cfg_attr(not(feature = "demo-only"), serde(skip))]
    pub demo_entry: Option<u64>,
    #[cfg_attr(not(feature = "demo-only"), serde(skip))]
    pub demo_mode: zzzvpn_core::config::Mode,
    #[cfg_attr(not(feature = "demo-only"), serde(skip))]
    pub demo_server: u64,
    #[cfg_attr(not(feature = "demo-only"), serde(skip))]
    pub demo_lan: bool,
    #[cfg_attr(not(feature = "demo-only"), serde(skip))]
    pub demo_protection: bool,
    #[cfg_attr(not(feature = "demo-only"), serde(skip))]
    pub demo_routed: bool,
}
// Keep the slots of older lists without losing unrelated preferences when
// the number of views changes. A single obsolete sort option is recoverable.
fn load_slots<'de, D, T, const N: usize>(d: D) -> Result<[T; N], D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let mut items = Vec::<serde_json::Value>::deserialize(d)?.into_iter();
    Ok(std::array::from_fn(|_| items.next().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()))
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            light: false,
            bounds: Default::default(),
            alternate_bounds: None,
            order: Default::default(),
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
            legacy_collapsed: Default::default(),
            demo_order: vec![],
            demo_double: false,
            demo_pair: None,
            demo_zone: true,
            demo_entry: None,
            demo_mode: Default::default(),
            demo_server: 1,
            demo_lan: true,
            demo_protection: false,
            demo_routed: false,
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
    fn merge_collapsed(&mut self) {
        for slot in &mut self.legacy_collapsed {
            self.collapsed.append(slot);
        }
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
        s.merge_collapsed();
        s.masked = true;
        s.scale = s.scale.clamp(0.85, 1.2);
        s.speed = s.speed.clamp(0.5, 1.8);
        s.inertia = s.inertia.clamp(0.4, 1.8);
        for n in [&mut s.bounce, &mut s.swing] {
            *n = n.clamp(0., 2.);
        }
        for n in s.volume.iter_mut().chain([&mut s.decor, &mut s.alarm]) {
            *n = n.clamp(0., 1.);
        }
        #[cfg(feature = "demo-only")]
        if !(1..=crate::demo::SERVERS.len() as u64).contains(&s.demo_server) {
            s.demo_server = 1;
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
fn old_window_configs_keep_stars_settings_and_only_the_portrait_slot() {
    for old in [true, false] {
        let saved = serde_json::json!({"light":true, "stars":[19,35],"vertical":old, "pinned":false,
          "bounds":[{"x":0,"y":0,"w":1120,"h":700,"dpi":96},{"x":4,"y":9,"w":448,"h":926,"dpi":96}]});
        let prefs: Settings = serde_json::from_value(saved).unwrap();
        assert!(prefs.light && prefs.stars.contains(&19));
        let out = serde_json::to_value(&prefs).unwrap();
        assert_eq!(out["bounds"]["w"], 448);
        assert!(out.get("pinned").is_none() && out.get("vertical").is_none());
        assert!(serde_json::from_value::<Settings>(out).unwrap() == prefs);
    }
    let old: Settings = serde_json::from_str(
        r#"{"vertical":false,"bounds":[{"x":1,"y":2,"w":1320,"h":500,"dpi":96},null],"scale":1.15}"#,
    )
    .unwrap();
    assert!(old.bounds.is_none() && old.scale == 1.15);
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

#[test]
fn legacy_short_lists_do_not_clear_favorites_or_login_choices() {
    let saved = serde_json::json!({"order":[{"sort":"Country"},{"sort":"old-mode"}],"collapsed":[9,12],"compact_collapsed":[[12,17],[0]],"stars":[5,19],"connect_at_login":true});
    let mut s: Settings = serde_json::from_value(saved).unwrap();
    s.merge_collapsed();
    assert!(s.stars.contains(&19) && s.connect_at_login);
    assert_eq!(s.order[0].sort, crate::order::Sort::Country);
    assert_eq!(s.order[1].sort, crate::order::Sort::Original);
    assert_eq!(s.collapsed, BTreeSet::from([0, 9, 12, 17]));
    s.collapsed.remove(&12);
    let next = serde_json::to_value(&s).unwrap();
    assert!(next.get("compact_collapsed").is_none());
    let mut restored: Settings = serde_json::from_value(next).unwrap();
    restored.merge_collapsed();
    assert_eq!(restored.collapsed, BTreeSet::from([0, 9, 17]));
}
