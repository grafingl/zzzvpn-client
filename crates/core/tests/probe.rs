use sha2::{Digest, Sha256};
use std::io::Write;
use std::process::{Command, Stdio};
use zzzvpn_core::{
    config::{self, Endpoints, Mode},
    link,
    probe::*,
    server::Route,
};
fn nodes() -> Vec<Node> {
    ["first", "another", "exit", "second"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| Node {
            id: i as u64 + 1,
            server: link::parse(&format!("trojan://synthetic@{name}.invalid:443#Имя")).unwrap(),
        })
        .collect()
}
fn ports() -> Endpoints {
    Endpoints { proxy_port: 7890, control_port: 9090, secret: "temporary".into() }
}
#[test]
fn candidate_does_not_change_live_chain_and_guarded_exits_cannot_bypass_a() {
    let nodes = nodes();
    let catalog = Catalog::new(nodes.clone());
    let route = Route::double(nodes[0].server.clone(), nodes[2].server.clone()).unwrap();
    let mut cfg = config::build_route(&route, Mode::Tun, &ports(), false);
    let base = cfg.clone();
    catalog.attach(&mut cfg);
    for k in ["tun", "rules", "mixed-port", "dns", "secret", "external-controller"] {
        assert_eq!(cfg[k], base[k]);
    }
    assert_eq!(cfg["proxies"][0], base["proxies"][0]);
    assert_eq!(cfg["proxies"][1], base["proxies"][1]);
    let batch = Batch { role: Role::Entry(3), token: 77, ids: vec![2, 1, 3], nodes: nodes.clone() };
    let paths = catalog.paths(&batch, Some(&route), false);
    assert_eq!(paths[2].1.as_ref().unwrap_err(), &Outcome::SameNode);
    let a2 = paths[0].1.as_ref().unwrap();
    let a1 = paths[1].1.as_ref().unwrap();
    assert_ne!(a2.entry, a1.entry);
    assert_eq!(a2.exit, a1.exit);
    for slot in 0..SLOTS {
        let item = cfg["proxies"].as_array().unwrap().iter().find(|p| p["name"] == a2.test_name(slot)).unwrap();
        assert_eq!(item["dialer-proxy"], format!("test-in-{slot}"));
        assert_eq!(cfg["proxy-groups"][slot]["type"], "select");
        assert!(cfg["proxy-groups"][slot]["proxies"].as_array().unwrap().contains(&serde_json::json!(nodes[1].key())));
    }
    let restricted = catalog.paths(&batch, Some(&route), true);
    assert_eq!(restricted[0].1.as_ref().unwrap_err(), &Outcome::Protected);
    assert!(restricted[1].1.is_ok());
    let b = Batch { role: Role::Exit(1), ids: vec![3, 4], ..batch.clone() };
    let p = catalog.paths(&b, Some(&route), true);
    assert_eq!(p[1].1.as_ref().unwrap().entry.as_deref(), Some(nodes[0].key().as_str()));
    assert_ne!(p[0].1.as_ref().unwrap().exit, p[1].1.as_ref().unwrap().exit);
    let mut stale = b.clone();
    stale.nodes[2].server = nodes[1].server.clone();
    assert_eq!(catalog.paths(&stale, Some(&route), true)[0].1.as_ref().unwrap_err(), &Outcome::Changed);
    let single = Batch { role: Role::Single, ..batch };
    assert!(catalog.paths(&single, Some(&route), false).iter().all(|(_, p)| p.is_err()));
    assert!(catalog.paths(&single, None, true).iter().all(|(_, p)| p.is_err()));
    let disabled = catalog.offline_config(&ports()).unwrap();
    assert_eq!(disabled["mixed-port"], 0);
    assert_eq!(disabled["tun"]["enable"], false);
    assert_eq!(disabled["dns"]["enable"], false);
    assert_eq!(disabled["rules"], serde_json::json!(["MATCH,REJECT"]));
}
#[test]
fn incompatible_missing_and_unverified_nodes_are_never_measured() {
    let mut nodes = nodes();
    nodes[1].server = link::parse("hy2://sample@beta.invalid:443?insecure=1").unwrap();
    let catalog = Catalog::new(nodes.clone());
    let batch = Batch { role: Role::Exit(1), token: 21, ids: vec![1, 2], nodes };
    let paths = catalog.paths(&batch, None, false);
    assert_eq!(paths[0].1.as_ref().unwrap_err(), &Outcome::SameNode);
    assert_eq!(paths[1].1.as_ref().unwrap_err(), &Outcome::Tls);
    let missing = Batch { role: Role::Entry(0), ..batch };
    assert!(catalog.paths(&missing, None, false).iter().all(|(_, p)| matches!(p, Err(Outcome::Missing))));
}
#[test]
fn engine_accepts_disconnected_and_active_measurement_slots() {
    let Some(exe) = std::env::var_os("MIHOMO") else { return };
    assert_eq!(format!("{:x}", Sha256::digest(std::fs::read(&exe).unwrap())), zzzvpn_core::mihomo::EXE_SHA256);
    let nodes = nodes();
    let route = Route::double(nodes[0].server.clone(), nodes[2].server.clone()).unwrap();
    let catalog = Catalog::new(nodes);
    for i in 0..3 {
        let config = if i == 0 {
            catalog.offline_config(&ports()).unwrap()
        } else {
            let mut cfg = config::build_route(&route, if i == 1 { Mode::Proxy } else { Mode::Tun }, &ports(), true);
            catalog.attach(&mut cfg);
            cfg
        };
        let mut child = Command::new(&exe)
            .args(["-t", "-d", env!("CARGO_TARGET_TMPDIR"), "-f", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
        assert!(child.wait().unwrap().success(), "rejected probe config {i}");
    }
}
