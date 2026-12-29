//! Windows executable routing belongs to the local user, never to the remote profile.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::process::{Command, Stdio};
use zzzvpn_core::{
    config::{self, Endpoints, Mode},
    ipc::{KillSwitch, Request},
    link,
    routing::{self, Executable, Library, Plan, Policy, RoutingSelection},
    server::Route,
};

const EXE: &str = r"C:\Program Files\Видео\Studio.exe";
const OTHER: &str = r"D:\Игры, версия [2]+\Studio.exe";
const ROUTED: Policy = KillSwitch::Routed.routing_policy(true);
fn app(name: &str) -> Executable {
    Executable::try_from(name.to_owned()).unwrap()
}
fn list() -> Library {
    let mut list = Library::default();
    assert_eq!(list.add_applications(vec![app(EXE), app(OTHER)], true).unwrap(), 2);
    list
}
fn install(list: &mut Library) -> u64 {
    let input = json!({
        "Name":"Private test","GlobalProxy":true,"RouteOrder":"block-proxy-direct",
        "ProxySites":["full:video.test"],"BlockSites":["full:blocked.test"],"BlockIp":["192.0.2.44/32"],
        "DirectSites":["full:direct.test"]
    });
    let profile = routing::load_with(&input.to_string(), None, |_, _| panic!("local routing only")).unwrap();
    let id = list.install(profile, None).unwrap();
    list.enabled = Some(id);
    id
}

#[test]
fn application_paths_are_literal_and_profiles_cannot_supply_them() {
    for s in [
        "",
        "*.exe",
        "chrome.exe",
        r"C:app.exe",
        r"C:\a\..\app.exe",
        r"C:\a\.\app.exe",
        r"\\domain\share\app.exe",
        r"\\?\C:\tool.exe",
        r"C:\*.exe",
        r"C:\a.exe:other.exe",
        r"C:\folder\app.dll",
        r"C:\folder\ZZZvpn.exe",
        r"D:\mihomo.exe",
        r"C:\app?.exe",
        "C:\\a\nMATCH,DIRECT.exe",
        "C:\\a\u{202e}exe.exe",
    ] {
        assert!(Executable::try_from(s.to_owned()).is_err(), "{s:?}");
        assert!(serde_json::from_value::<Executable>(json!(s)).is_err());
    }
    let input = json!({"Name":"profile","GlobalProxy":true,"RouteOrder":"block-proxy-direct","Applications":[EXE]});
    assert!(routing::decode(&input.to_string(), routing::Format::Happ).is_err());
    assert_eq!(app(OTHER).name(), "Studio.exe");
    let mut library = list();
    assert!(library.add_applications(vec![app(&EXE.to_lowercase())], true).is_err());
    assert_eq!(library.applications.len(), 2);
    let huge: Vec<_> = (0..128).map(|id| app(&format!("D:\\{id}.exe"))).collect();
    assert!(library.add_applications(huge.clone(), false).is_err());
    assert_eq!(library.applications.len(), 2);
    let request =
        RoutingSelection::Applications { profile: None, applications: vec![app(EXE), app(&EXE.to_lowercase())] };
    assert!(Plan::from_selection(&request, ROUTED).is_err());
    let request = RoutingSelection::Applications { profile: None, applications: vec![] };
    assert!(Plan::from_selection(&request, ROUTED).is_err());
}

#[test]
fn local_selection_survives_profile_switches_and_legacy_storage() {
    let old: Library = serde_json::from_value(json!({"profiles":[],"enabled":null,"last":0})).unwrap();
    assert_eq!(old, Library::default());
    let mut lib = list();
    lib.applications[1].enabled = false;
    let apps_only = lib.effective().unwrap();
    assert!(apps_only.profile().is_none() && apps_only.explicit_direct());
    assert_eq!(apps_only.applications(), [app(EXE)]);
    let id = install(&mut lib);
    lib.stage(&old, false);
    let combined = lib.effective().unwrap();
    assert_eq!(combined.profile().unwrap().id, id);
    assert!(!lib.confirm(Some(&lib.get(id).unwrap().stamp())));
    assert!(lib.confirm(Some(&combined.stamp())));
    let wire = Request::DirectAccess { mode: Mode::Tun, bypass_lan: false, routing: Some(Box::new(combined.clone())) };
    let serialized = serde_json::to_string(&wire).unwrap();
    assert_eq!(serde_json::from_str::<Request>(&serialized).unwrap(), wire);
    assert!(!serialized.contains("Игры"));
    let status = serde_json::to_string(&combined.stamp()).unwrap();
    assert!(!status.contains("Studio") && !status.contains("Files"));
    lib.applications[0].enabled = false;
    let plain = lib.effective().unwrap();
    assert_eq!(plain.stamp(), lib.get(id).unwrap().stamp());
    let wire = serde_json::to_value(&plain).unwrap();
    assert_eq!(wire["id"], id);
    assert!(wire.get("applications").is_none());
    assert_eq!(serde_json::from_value::<RoutingSelection>(wire).unwrap(), plain);
    assert_ne!(combined.stamp(), plain.stamp());
    lib.applications[0].enabled = true;
    lib.remove(id, true).unwrap();
    assert_eq!(lib.effective(), Some(apps_only));
    assert_eq!(serde_json::from_slice::<Library>(&serde_json::to_vec(&lib).unwrap()).unwrap(), lib);
}

#[test]
fn strict_refuses_apps_and_inactive_entries_omit_process_lookup() {
    let mut library = list();
    let strict = KillSwitch::Strict.routing_policy(true);
    assert!(Plan::from_selection(&library.effective().unwrap(), strict).is_err());
    for row in &mut library.applications {
        row.enabled = false;
    }
    assert!(!library.has_direct() && !library.explicit_direct());
    assert!(library.effective().is_none());
    let mut base = Library::default();
    install(&mut base);
    let mut changed = base.clone();
    changed.add_applications(vec![app(EXE)], true).unwrap();
    changed.stage(&base, false);
    assert!(!changed.rollback());
    assert_eq!(changed.enabled, base.enabled);
}

fn check(cfg: &Value, exe: &Option<std::ffi::OsString>) {
    let rules = cfg["rules"].as_array().unwrap();
    assert_eq!(cfg["find-process-mode"], "strict");
    let apps: Vec<_> = rules.iter().filter_map(|v| v.as_str()).filter(|r| r.starts_with("PROCESS")).collect();
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0], format!("PROCESS-PATH,{EXE},DIRECT"));
    assert!(apps[1].starts_with(r"PROCESS-PATH-REGEX,\A") && apps[1].ends_with(r"\z,DIRECT"));
    for r in apps {
        assert_eq!(r.split(',').count(), 3);
    }
    assert!(!cfg.to_string().contains("PROCESS-NAME"));
    if let Some(exe) = exe {
        let mut child = Command::new(exe)
            .args(["-t", "-d", env!("CARGO_TARGET_TMPDIR"), "-f", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(cfg.to_string().as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    }
}

#[test]
fn exact_paths_precede_the_vpn_and_never_clear_the_default_deny() {
    let exe = std::env::var_os("MIHOMO");
    if let Some(exe) = &exe {
        assert_eq!(format!("{:x}", Sha256::digest(std::fs::read(exe).unwrap())), zzzvpn_core::mihomo::EXE_SHA256);
    }
    let endpoints = Endpoints { proxy_port: 7791, control_port: 7792, secret: "temporary".into() };
    let route = Route::double(
        link::parse("trojan://fake@first.invalid:443#A").unwrap(),
        link::parse("trojan://fake@exit.invalid:443#B").unwrap(),
    )
    .unwrap();
    let mut library = list();
    for with_profile in [false, true] {
        if with_profile {
            install(&mut library);
        }
        for mode in [Mode::Tun, Mode::Proxy] {
            let plan = Plan::from_selection(&library.effective().unwrap(), ROUTED).unwrap();
            assert!(plan.explicit_direct() && plan.has_direct());
            let mut active = config::build_route(&route, mode, &endpoints, true);
            let mut ordinary = active.clone();
            let mut checking = active.clone();
            plan.apply(&mut ordinary, &route).unwrap();
            plan.apply_routed(&mut active, &route, false).unwrap();
            plan.apply_routed(&mut checking, &route, true).unwrap();
            let standby = plan.direct_only(mode, &endpoints).unwrap();
            assert_eq!(standby["proxies"], json!([]));
            for cfg in [&ordinary, &active, &checking, &standby] {
                check(cfg, &exe);
                let rules = cfg["rules"].as_array().unwrap();
                assert_eq!(rules.last().unwrap(), "MATCH,REJECT");
                let find = |s: &str| rules.iter().position(|v| v.as_str().unwrap().starts_with(s)).unwrap();
                let app = find("PROCESS-PATH,");
                assert!(app < find("DOMAIN,cp.cloudflare.com,"));
                assert!(app < find("DOMAIN,ifconfig.co,"));
                if with_profile {
                    assert!(find("DOMAIN,ifconfig.co,") < find("RULE-SET,zzz-direct-sites,"));
                }
                if with_profile {
                    assert!(find("RULE-SET,zzz-block-sites,") < app);
                    assert!(find("RULE-SET,zzz-block-ip,") < app);
                    assert!(app < find("RULE-SET,zzz-proxy-sites,"));
                }
            }
            assert_eq!(active["proxies"][1]["dialer-proxy"], "vpn-entry");
            assert_eq!(standby["dns"]["nameserver"], json!(["rcode://name_error"]));
            assert_eq!(active["tun"]["enable"], mode == Mode::Tun);
        }
    }
}
