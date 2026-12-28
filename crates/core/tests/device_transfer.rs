//! Two *processes* with different empty data directories on one host.
//! This checks file independence without claiming a second Windows machine.
use std::{env, fs, path::Path, process::Command};
use zzzvpn_core::device::{
    Activation, DeviceProfile, Field, Library, Mode, Rule, export_file, import_file,
    report::{Network, Plan},
};
use zzzvpn_core::geo::Exit;
const PASS: &str = "Только тест ✓ synthetic 0000";
fn test_profile() -> DeviceProfile {
    let mut profile = DeviceProfile { name: "Тестовый профиль Два".into(), ..Default::default() };
    profile
        .rules
        .insert(Field::Zone, Rule { pinned: true, mode: Mode::Manual, value: "Europe/Stockholm".into(), level: 0 });
    profile
        .rules
        .insert(Field::Location, Rule { pinned: false, mode: Mode::Manual, value: "48.2 2.45 37000".into(), level: 0 });
    profile.rules.insert(Field::Voices, Rule::with(Mode::Noise, Field::Voices));
    profile.regions.insert("CA".into(), "fr-CA".into());
    profile.requirements.texture_2d = 16384;
    profile
}
fn exit(country: &str) -> Exit {
    Exit {
        country: country.into(),
        timezone: "UTC".into(),
        ip: "203.0.113.48".parse().unwrap(),
        location: None,
        provider: None,
    }
}
fn stage(path: &Path, role: &str) {
    let before = Library::default();
    let mut library = before.clone();
    if role == "source" {
        library.browser_consent = true;
        library.enabled = true;
        export_file(path, &test_profile(), PASS).unwrap();
    } else {
        assert_eq!(role, "receiver");
        assert!(import_file(path, "wrong").is_err());
        let profile = import_file(path, PASS).unwrap();
        assert_eq!(profile, test_profile());
        let mut preview = library.clone();
        let id = preview.add(profile.clone()).unwrap();
        // Cancel a preview and ensure neither local selection nor permission moved.
        drop(preview);
        assert_eq!(library, before);
        let id2 = library.add(profile.clone()).unwrap();
        assert_eq!(id, id2);
        assert_eq!(library.selected, before.selected);
        assert!(!library.browser_consent && !library.enabled);
        let activation = Activation { graphics_compatible: false, id, profile, browser_consent: false };
        let resolve = |country| Plan::resolve(&activation, &exit(country), Network::default()).unwrap();
        let first = resolve("DE");
        let second = resolve("CA");
        assert_eq!(first.values[&Field::Zone], second.values[&Field::Zone]);
        assert_eq!(first.values[&Field::Region], "DE");
        assert_eq!(second.values[&Field::Region], "CA");
        assert_eq!(second.values[&Field::Date], "fr-CA");
        assert_eq!(first.values[&Field::Date], "de-DE");
        assert_eq!(second.requirements.texture_2d, 16384);
        assert!(second.issues.contains_key(&Field::Voices));
    }
}
#[test]
fn separate_processes_share_only_the_portable_file() {
    let leaf = "synthetic.zzzfp";
    if let Ok(role) = env::var("ZZZVPN_FILE_TEST_STAGE") {
        let path = env::current_dir().unwrap().join(leaf);
        assert!(env::current_dir().unwrap().file_name().unwrap().to_string_lossy().starts_with("zzzfp-test-"));
        stage(&path, &role);
        return;
    }
    let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let base = env::temp_dir().join(format!("zzzfp-test-{}-{id}", std::process::id()));
    fs::create_dir(&base).unwrap();
    for role in ["source", "receiver"] {
        let dir = base.join(role);
        fs::create_dir(&dir).unwrap();
        let result = Command::new(env::current_exe().unwrap())
            .args(["--exact", "separate_processes_share_only_the_portable_file", "--nocapture"])
            .env("ZZZVPN_FILE_TEST_STAGE", role)
            .env("LOCALAPPDATA", &dir)
            .env("APPDATA", &dir)
            .current_dir(&base)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{} {}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
        assert!(base.join(leaf).is_file());
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
        fs::remove_dir(&dir).unwrap();
    }
    fs::remove_file(base.join(leaf)).unwrap();
    fs::remove_dir(base).unwrap();
}
