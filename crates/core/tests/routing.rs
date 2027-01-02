//! Network-free snapshot tests. The optional second stage uses the pinned
//! executable's -t parser only. It never opens a tunnel, proxy or controller.
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use zzzvpn_core::{
    config::{self, Endpoints, Mode},
    link,
    routing::*,
    server::Route,
};

const SITE: &str = "https://github.com/hydraponique/roscomvpn-routing";
const SHA: &str = "77dacea2cec4c19075c375c06e6bc5627fda2db6";
const POLICY: Policy = Policy { allow_lan: true, kill_switch: false };
fn fixture(path: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/routing").join(path)).unwrap()
}
fn document(path: &str) -> String {
    String::from_utf8(fixture(path)).unwrap()
}
fn cards() -> Vec<Card> {
    let mut files = Vec::new();
    for dir in ["HAPP", "INCY"] {
        for name in ["DEFAULT", "WHITELIST", "JSONSUB"] {
            for kind in ["JSON", "DEEPLINK"] {
                files.push(json!({"type":"blob","path":format!("{dir}/{name}.{kind}")}));
            }
        }
    }
    files.push(json!({"type":"blob","path":"HAPP/../outside.JSON"}));
    files.push(json!({"type":"blob","path":"MIHOMO/default.yaml"}));
    const TREE: &str = "d801272142e4776d010c5cb215173aa495c1c2ed";
    let c = catalog_with(SITE, |url, _| {
        Ok(if url.ends_with("/commits?per_page=1") {
            json!([{"sha":SHA,"commit":{"tree":{"sha":TREE}}}]).to_string().into_bytes()
        } else {
            assert!(url.contains(TREE));
            json!({"tree":files,"sha":TREE}).to_string().into_bytes()
        })
    })
    .unwrap();
    assert!(c.iter().all(|card| card.link.contains(SHA) && !card.link.contains(TREE)));
    c
}
fn item(c: &Card) -> Installation {
    let dir = if c.format == Format::Happ { "HAPP" } else { "INCY" };
    let mut calls = 0;
    let it = load_with("", Some(c), |url, limit| {
        calls += 1;
        let key = if let Some((_, path)) = url.split_once(&format!("{SHA}/")) {
            path.to_owned()
        } else {
            assert_eq!(url.contains('@'), dir == "HAPP");
            format!("{dir}/{}", url.rsplit('/').next().unwrap())
        };
        let data = fixture(&key);
        assert!(data.len() <= limit);
        Ok(data)
    })
    .unwrap();
    assert_eq!(calls, 4);
    it
}
fn route(chain: bool) -> Route {
    let b = link::parse("trojan://fake@exit.invalid:443#B").unwrap();
    if chain {
        Route::double(link::parse("trojan://fake@first.invalid:443#A").unwrap(), b).unwrap()
    } else {
        Route::single(b)
    }
}
fn build(p: &Plan, chain: bool, mode: Mode) -> serde_json::Value {
    let r = route(chain);
    let endpoints = Endpoints { proxy_port: 7890, control_port: 9090, secret: "synthetic".into() };
    let mut cfg = config::build_route(&r, mode, &endpoints, true);
    let baseline = cfg.clone();
    p.apply(&mut cfg, &r).unwrap();
    for key in ["proxies", "tun", "external-controller", "mixed-port", "secret"] {
        assert_eq!(cfg[key], baseline[key]);
    }
    assert_eq!(cfg["dns"]["enhanced-mode"], "redir-host");
    assert_eq!(cfg["dns"]["nameserver"][0], "https://8.8.8.8/dns-query#vpn");
    assert_eq!(cfg["dns"]["direct-nameserver"][0], "https://77.88.8.8/dns-query#vpn");
    assert_eq!(cfg["rules"][0], "DOMAIN,ipwho.is,vpn");
    assert_eq!(cfg["rules"][1], "DOMAIN,ipwho.is,REJECT");
    let list = cfg["rules"].as_array().unwrap();
    assert_eq!(list[list.len() - 2..], [json!("MATCH,vpn"), json!("MATCH,REJECT")]);
    if chain {
        assert_eq!(cfg["proxies"][1]["dialer-proxy"], "vpn-entry");
    }
    if p.counts() == [0, 0, 0] {
        assert!(list.ends_with(baseline["rules"].as_array().unwrap()));
    }
    cfg
}
#[test]
fn twelve_files_six_cards_normalize_and_make_policy_decisions() {
    use Decision::*;
    for row in document("SHA256SUMS").lines() {
        let (sum, key) = row.split_once("  ").unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(fixture(key))), sum);
    }
    let cards = cards();
    assert_eq!(cards.len(), 6);
    assert_eq!(repository(SITE).unwrap(), "hydraponique/roscomvpn-routing");
    for c in cards {
        let it = item(&c);
        let b = &it.bundle;
        let p = Plan::compile(b, POLICY).unwrap();
        assert_eq!(p.decision("ipwho.is", None), Vpn);
        assert_eq!(p.decision("unlisted.zzzfixture", None), Vpn);
        match c.variant.as_str() {
            "DEFAULT" => {
                assert_eq!(p.decision("1drv.com", None), Direct);
                assert_eq!(p.decision("www.youtube.com", None), Vpn);
                assert_eq!(p.decision("ad.mail.ru", None), Reject);
                assert_eq!(p.decision("github.com", None), Vpn);
            }
            "WHITELIST" => {
                assert_eq!(p.decision("1c.ru", None), Direct);
                assert_eq!(p.decision("ad.mail.ru", None), Reject);
                assert_eq!(p.decision("1drv.com", None), Vpn);
            }
            "JSONSUB" => {
                assert_eq!(p.counts(), [0, 0, 0]);
                assert_eq!(p.decision("ad.mail.ru", None), Vpn);
                assert_eq!(p.decision("1drv.com", None), Vpn);
            }
            _ => panic!(),
        }
        let mut next = b.clone();
        next.model.use_chunk_files = !b.model.use_chunk_files;
        next.model.name = "Мой набор".into();
        let other = Plan::compile(&next, POLICY).unwrap();
        assert_eq!(build(&p, true, Mode::Tun), build(&other, true, Mode::Tun));
        println!("{:?} {}  direct/vpn/block {:?}", c.format, c.variant, p.counts());
    }
}

#[test]
fn core_accepts_all_24_routing_configs() {
    let Some(exe) = std::env::var_os("MIHOMO") else {
        eprintln!("Skipped engine test. Set MIHOMO.");
        return;
    };
    assert_eq!(format!("{:x}", Sha256::digest(std::fs::read(&exe).unwrap())), zzzvpn_core::mihomo::EXE_SHA256);
    let mut checked = 0;
    for card in cards() {
        let p = Plan::compile(&item(&card).bundle, POLICY).unwrap();
        for mode in [Mode::Proxy, Mode::Tun] {
            for chain in [false, true] {
                let cfg = build(&p, chain, mode);
                let mut child = Command::new(&exe)
                    .args(["-t", "-d", env!("CARGO_TARGET_TMPDIR"), "-f", "-"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap();
                child.stdin.take().unwrap().write_all(cfg.to_string().as_bytes()).unwrap();
                let out = child.wait_with_output().unwrap();
                let log = String::from_utf8_lossy(&out.stdout);
                assert!(
                    out.status.success() && !log.contains("parse classical rule") && !log.contains("parse ipcidr rule"),
                    "Rejected synthetic {:?} {} {mode:?} double={chain}",
                    card.format,
                    card.variant
                );
                checked += 1;
                println!("mihomo -t {:?} {} {mode:?} double={chain} OK", card.format, card.variant);
            }
        }
    }
    assert_eq!(checked, 24);
}

#[test]
fn sources_are_independent_and_failed_updates_are_atomic() {
    let cards = cards();
    let mut lib = Library::default();
    let first = lib.install(item(&cards[0]), None).unwrap();
    assert_eq!(lib.install(item(&cards[0]), None).unwrap(), first);
    let second = lib.install(item(&cards[3]), None).unwrap();
    assert_ne!(first, second);
    let mut alias = item(&cards[0]);
    alias.source = Some("https://mirror.example/source".into());
    let third = lib.install(alias, None).unwrap();
    assert_ne!(first, third);
    lib.enabled = Some(first);
    let before = lib.clone();
    let mut next = lib.selected().unwrap().bundle;
    next.model.direct_sites.push("geosite:missing".into());
    assert!(Plan::compile(&next, POLICY).unwrap_err().contains("missing"));
    assert!(load_with("", Some(&cards[0]), |_, _| Err("offline".into())).is_err());
    assert!(lib.remove(first, false).is_err());
    assert_eq!(before, lib);
    let mut restored: Library = serde_json::from_slice(&serde_json::to_vec(&lib).unwrap()).unwrap();
    assert_eq!(restored.selected(), lib.selected());
    restored.remove(first, true).unwrap();
    assert!(restored.selected().is_none());
    assert_eq!(restored.get(second), lib.get(second));
}

#[test]
fn strict_parsing_and_conflicts() {
    let mut b = item(&cards()[0]).bundle;
    assert!(Plan::compile(&b, Policy { allow_lan: false, ..POLICY }).is_err());
    assert!(Plan::compile(&b, Policy { kill_switch: true, ..POLICY }).is_err());
    b.data.ips.pop();
    assert!(Plan::compile(&b, POLICY).is_err());
    for bad in ["{", "happ://routing/onadd/!!!", "incy://routing/onadd/e30=", "http://local"] {
        assert!(decode(bad, Format::Compatible).is_err());
    }
    let raw = document("HAPP/JSONSUB.JSON");
    let (_, a) = decode(&raw, Format::Compatible).unwrap();
    let (kind, b) = decode(&raw.replace("\"true\"", "true").replace("\"false\"", "false"), Format::Compatible).unwrap();
    assert_eq!(a, b);
    assert_eq!(kind, Format::Compatible);
    for text in [
        raw.replace("\"true\"", "1"),
        raw.replace("block-proxy-direct", "block-block-direct"),
        raw.replacen('{', "{\"dialer-proxy\":\"DIRECT\",", 1),
        raw.replace("8.8.8.8", "127.0.0.1"),
    ] {
        assert!(decode(&text, Format::Compatible).is_err());
    }
    for url in [
        "file:///a",
        "http://host.example",
        "https://[::1]",
        "https://127.1",
        "https://192.168.10.1",
        "https://a.local",
        "https://[::ffff:127.0.0.1]",
        "https://user:pw@example.com",
        "https://0x7f000001/",
        "https://example.com:2222",
    ] {
        assert!(public_url(url).is_err());
    }
}
#[test]
fn explicit_domain_cidr_precedence_and_no_udp_fallthrough() {
    let mut b = item(&cards()[1]).bundle;
    let m = &mut b.model;
    m.block_sites = vec!["full:overlap.test".into()];
    m.direct_sites = vec!["domain:overlap.test".into()];
    m.proxy_sites = vec!["full:overlap.test".into()];
    m.proxy_ip = vec!["2001:db8::/32".into(), "203.0.113.1".into()];
    m.global_proxy = false;
    for (order, action) in [
        ("block-proxy-direct", Decision::Reject),
        ("proxy-direct-block", Decision::Vpn),
        ("direct-block-proxy", Decision::Direct),
    ] {
        b.model.route_order = order.into();
        let p = Plan::compile(&b, POLICY).unwrap();
        assert_eq!(p.decision("overlap.test", None), action);
        assert_eq!(p.decision("sub.overlap.test", None), Decision::Direct);
        assert_eq!(p.decision("other.test", None), Decision::Direct);
        for ip in ["2001:db8::10", "203.0.113.1"] {
            assert_eq!(p.decision("", Some(ip.parse().unwrap())), Decision::Vpn);
        }
        let r = route(true);
        let mut cfg = config::build_route(
            &r,
            Mode::Proxy,
            &Endpoints { control_port: 9090, proxy_port: 8888, secret: "test".into() },
            true,
        );
        p.apply(&mut cfg, &r).unwrap();
        let rules = cfg["rules"].as_array().unwrap();
        assert!(
            rules
                .windows(2)
                .any(|s| s == [json!("RULE-SET,zzz-proxy-sites,vpn"), json!("RULE-SET,zzz-proxy-sites,REJECT")])
        );
        assert_eq!(rules.last().unwrap(), "MATCH,DIRECT");
    }
}

#[test]
fn github_blob_and_private_origin_stay_distinct_from_feed_compatibility() {
    assert!(!looks_like("https://feed.example/happ/opaque"));
    assert!(looks_like("https://github.com/example/profiles/blob/main/INCY/DEFAULT.JSON"));
    let body = br#"{"Name":"Other","RouteOrder":"block-proxy-direct","GlobalProxy":"true"}"#;
    let item = load_with("https://github.com/example/project/blob/main/HAPP/custom.JSON", None, |u, _| {
        assert_eq!(u, "https://raw.githubusercontent.com/example/project/main/HAPP/custom.JSON");
        Ok(body.to_vec())
    })
    .unwrap();
    assert_eq!(item.bundle.format, Format::Happ);
    let source = "https://mirror.example/opaque-secret.json?synthetic=private";
    let item = load_with(source, None, |_, _| Ok(body.to_vec())).unwrap();
    assert_eq!(item.bundle.format, Format::Compatible);
    assert_eq!(item.bundle.variant, "Профиль");
    assert_eq!(item.origin(), "mirror.example");
    assert_eq!(item.source.as_deref(), Some(source));
    assert!(catalog_with(SITE, |_, _| Ok(b"[{}]".to_vec())).is_err());
}

#[test]
fn disconnected_update_keeps_previous_model_across_restart_until_service_acknowledges() {
    let mut previous = Library::default();
    let first = previous.install(item(&cards()[0]), None).unwrap();
    let other = previous.install(item(&cards()[3]), None).unwrap();
    previous.enabled = Some(first);
    let mut next = previous.clone();
    let mut changed = next.get(first).unwrap().clone();
    changed.bundle.model.name = "Обновлённое имя".into();
    next.install(changed, Some(first)).unwrap();
    next.stage(&previous, false);
    let mut restarted: Library = serde_json::from_slice(&serde_json::to_vec(&next).unwrap()).unwrap();
    assert!(!restarted.confirm(Some(&previous.get(first).unwrap().stamp())));
    assert!(restarted.rollback());
    assert_eq!(restarted, previous);
    let stamp = next.get(first).unwrap().stamp();
    assert!(next.confirm(Some(&stamp)));
    assert!(!next.rollback());
    assert_eq!(next.get(first).unwrap().bundle.model.name, "Обновлённое имя");
    assert_eq!(next.get(other), previous.get(other));
    let mut switching = previous.clone();
    switching.enabled = Some(other);
    switching.stage(&previous, false);
    switching.remove(first, false).unwrap();
    assert!(switching.rollback());
    assert!(switching.get(first).is_none());
    assert_eq!(switching.enabled, None);
}

#[test]
fn routed_kill_switch_keeps_only_explicit_direct_and_fails_closed() {
    use zzzvpn_core::ipc::KillSwitch;
    let endpoints = Endpoints { proxy_port: 7788, control_port: 7799, secret: "local".into() };
    let protected = KillSwitch::Routed.routing_policy(true);
    let exe = std::env::var_os("MIHOMO");
    if let Some(exe) = &exe {
        assert_eq!(format!("{:x}", Sha256::digest(std::fs::read(exe).unwrap())), zzzvpn_core::mihomo::EXE_SHA256);
    }
    for card in cards() {
        let install = item(&card);
        let b = &install.bundle;
        let p = Plan::compile(b, protected).unwrap();
        let strict = Plan::compile(b, KillSwitch::Strict.routing_policy(true));
        assert_eq!(strict.is_err(), b.model.has_direct());
        assert_eq!(p.explicit_direct(), p.counts()[0] > 0);
        for mode in [Mode::Tun, Mode::Proxy] {
            let r = route(true);
            let mut online = config::build_route(&r, mode, &endpoints, true);
            let mut checking = online.clone();
            p.apply_routed(&mut online, &r, false).unwrap();
            p.apply_routed(&mut checking, &r, true).unwrap();
            for cfg in [&online, &checking] {
                assert!(!cfg["rules"].as_array().unwrap().iter().any(|row| row == "MATCH,DIRECT"));
                assert_eq!(cfg["proxies"][1]["dialer-proxy"], "vpn-entry");
            }
            let mut variants = vec![online, checking];
            if p.explicit_direct() {
                let only = p.direct_only(mode, &endpoints).unwrap();
                assert_eq!(only["proxies"], json!([]));
                assert_eq!(only["dns"]["nameserver"], json!(["rcode://name_error"]));
                assert!(!only.to_string().contains("exit.invalid"));
                assert!(!only.to_string().contains("#vpn"));
                assert!(only["dns"]["direct-nameserver"][0].as_str().unwrap().ends_with("#DIRECT"));
                assert!(only["rules"].as_array().unwrap().iter().all(|l| !l.as_str().unwrap().contains(",vpn")));
                variants.push(only);
            } else {
                assert!(p.direct_only(mode, &endpoints).is_err());
            }
            for (i, cfg) in variants.iter().enumerate() {
                if i > 0 {
                    let rules = cfg["rules"].as_array().unwrap();
                    assert_eq!(rules.last().unwrap(), "MATCH,REJECT");
                    for r in rules.iter().filter_map(|s| s.as_str()) {
                        if r.contains(",DIRECT") {
                            assert!(r.starts_with("RULE-SET,zzz-direct-"), "{r}");
                        }
                        if r.starts_with("RULE-SET,zzz-proxy-") {
                            assert!(r.contains(",REJECT"));
                        }
                    }
                }
                if let Some(exe) = &exe {
                    let mut child = Command::new(exe)
                        .args(["-t", "-d", env!("CARGO_TARGET_TMPDIR"), "-f", "-"])
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn()
                        .unwrap();
                    child.stdin.take().unwrap().write_all(cfg.to_string().as_bytes()).unwrap();
                    let out = child.wait_with_output().unwrap();
                    assert!(
                        out.status.success(),
                        "{} {mode:?} #{i}: {} {}",
                        card.variant,
                        String::from_utf8_lossy(&out.stdout),
                        String::from_utf8_lossy(&out.stderr)
                    );
                }
            }
        }
    }
}

const EXPORTED: &str = include_str!("fixtures/routing-export.json");

#[test]
fn exported_profile_preserves_rules_and_doh_without_importing_app_state() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/routing-export.json");
    let body = from_file(&path).unwrap();
    assert!(looks_like(&body));
    let it = load_with(&body, None, |_, _| panic!("metadata must never cause a fetch")).unwrap();
    assert!(it.source.is_none());
    let m = &it.bundle.model;
    assert_eq!(m.name, "Локальный профиль");
    assert!(m.last_updated.is_empty());
    assert_eq!(
        m.resolver(false).unwrap().unwrap(),
        ("https://cloudflare-dns.com/dns-query".into(), "1.1.1.1".parse().unwrap())
    );
    assert_eq!(
        m.resolver(true).unwrap().unwrap(),
        ("https://common.dot.dns.yandex.net/dns-query".into(), "77.88.8.8".parse().unwrap())
    );
    for prefix in ["happ", "incy"] {
        let link = format!("{prefix}://routing/onadd/{}", STANDARD.encode(EXPORTED));
        assert_eq!(decode(&link, Format::Compatible).unwrap().1, *m);
    }
    let plan = Plan::compile(&it.bundle, POLICY).unwrap();
    assert_eq!(plan.counts(), [2, 2, 1]);
    assert_eq!(plan.decision("direct.example", None), Decision::Direct);
    assert_eq!(plan.decision("blocked.example", None), Decision::Reject);
    assert_eq!(plan.decision("tunnel.example", None), Decision::Vpn);
    assert_eq!(plan.decision("unlisted.example", None), Decision::Vpn);
    assert_eq!(plan.decision("cloudflare-dns.com", None), Decision::Vpn);
    assert!(Plan::compile(&it.bundle, Policy { kill_switch: true, ..POLICY }).is_err());
    let mut lib = Library::default();
    let id = lib.install(it.clone(), None).unwrap();
    let text = serde_json::to_string(&lib).unwrap();
    for token in [
        "synthetic-private-reference",
        "metadata.invalid",
        "sample-local-profile",
        "remoteDnsAddresses",
        "bypassPrivateIPs",
    ] {
        assert!(!text.contains(token));
    }
    let mut copy: Library = serde_json::from_str(&text).unwrap();
    assert_eq!(copy.install(it.clone(), None).unwrap(), id);
    assert_eq!(copy.get(id).unwrap().bundle, it.bundle);
    // Only the import path accepts external metadata, never the service's persisted model.
    assert!(serde_json::from_str::<Model>(EXPORTED).is_err());
}

#[test]
fn exported_dns_accepts_selected_doh_only_and_checks_the_address() {
    let mut v: serde_json::Value = serde_json::from_str(EXPORTED).unwrap();
    v["RemoteDNSDomain"] = json!("");
    v["RemoteDns"] = json!("");
    v["remoteDnsAddresses"]["DoH"] = json!("https://resolver.example/dns-query");
    v["DnsHosts"] = json!({"resolver.example":"9.9.9.9"});
    let (_, m) = decode(&v.to_string(), Format::Compatible).unwrap();
    assert_eq!(
        m.resolver(false).unwrap().unwrap(),
        ("https://resolver.example/dns-query".into(), "9.9.9.9".parse().unwrap())
    );
    v["DnsHosts"] = json!({});
    assert!(decode(&v.to_string(), Format::Compatible).is_err());
    v["remoteDnsAddresses"]["DoH"] = json!("https://9.9.9.9/dns-query");
    let (_, m) = decode(&v.to_string(), Format::Compatible).unwrap();
    assert_eq!(m.resolver(false).unwrap().unwrap().1.to_string(), "9.9.9.9");
}

#[test]
fn exported_profile_cannot_override_service_dns_or_smuggle_unknown_fields() {
    let check = |raw: &str| {
        load_with(raw, None, |_, _| panic!("unexpected dependency")).and_then(|it| Plan::compile(&it.bundle, POLICY))
    };
    for raw in [
        EXPORTED.replacen('{', "{\n  \"dialer-proxy\":\"unused-secret\",", 1),
        EXPORTED.replacen('{', "{\n  \"GlobalProxy\":false,", 1),
        EXPORTED.replacen("\"DoT\":", "\"unsafe\":\"unused-secret\", \"DoT\":", 1),
        EXPORTED.replacen("\"DoH\":", "\"DoH\":\"https://unused-secret.example/\", \"DoH\":", 1),
        EXPORTED.replace("\"RemoteDNSType\": \"DoH\"", "\"RemoteDNSType\": \"DoT\""),
        EXPORTED.replacen("https://cloudflare-dns.com/dns-query", "https://unused-secret.example/dns-query", 1),
        EXPORTED.replace("1.1.1.1", "9.9.9.9"),
        EXPORTED.replace("1.1.1.1", "127.0.0.1"),
        EXPORTED.replace("\"dns.google\":", "\"ipwho.is\":"),
        EXPORTED.replace("\"dns.google\":", "\"Cloudflare-DNS.com\":"),
        EXPORTED.replace("\"LastUpdated\": null", "\"LastUpdated\": false"),
    ] {
        let error = check(&raw).unwrap_err();
        assert!(!error.contains("unused-secret"));
    }
}

#[test]
fn export_cannot_rebind_protected_hosts_or_add_permissions() {
    let parse =
        |v: &serde_json::Value| load_with(&v.to_string(), None, |_, _| panic!("local metadata attempted a fetch"));
    let mut v: serde_json::Value = serde_json::from_str(EXPORTED).unwrap();
    let mut item = parse(&v).unwrap();
    let mut changed = item.bundle.clone();
    changed.model.remote_domain = "https://9.9.9.9/dns-query".into();
    changed.model.remote_dns = changed.model.remote_domain.clone();
    changed.model.remote_ip = "9.9.9.9".into();
    assert!(Plan::compile(&changed, POLICY).is_err(), "an unused service host must stay protected");
    item.bundle.model.remote_ip = "9.9.9.9".into();
    item.bundle.model.dns_hosts.insert("cloudflare-dns.com".into(), "9.9.9.9".into());
    assert!(Plan::compile(&item.bundle, POLICY).is_err());
    for name in ["RemoteDNSType", "RemoteDNSDomain", "RemoteDNSIP", "RemoteDns"] {
        v.as_object_mut().unwrap().remove(name);
    }
    assert!(parse(&v).is_err(), "do not silently discard a DoH address with no selected protocol");
}

#[test]
fn exported_profile_preserves_routed_kill_switch_dns_in_both_modes() {
    let it = load_with(EXPORTED, None, |_, _| panic!("unexpected dependency")).unwrap();
    let plan = Plan::compile(&it.bundle, POLICY).unwrap();
    let endpoints = Endpoints { proxy_port: 2544, control_port: 2545, secret: "temporary".into() };
    for mode in [Mode::Tun, Mode::Proxy] {
        let r = route(true);
        let mut cfg = config::build_route(&r, mode, &endpoints, true);
        plan.apply_routed(&mut cfg, &r, false).unwrap();
        assert_eq!(cfg["dns"]["nameserver"][0], "https://cloudflare-dns.com/dns-query#vpn");
        assert_eq!(cfg["dns"]["direct-nameserver"][0], "https://common.dot.dns.yandex.net/dns-query#vpn");
        assert_eq!(cfg["hosts"]["common.dot.dns.yandex.net"], "77.88.8.8");
        assert_eq!(cfg["hosts"]["cloudflare-dns.com"], "1.1.1.1");
        assert_eq!(cfg["rules"].as_array().unwrap().last().unwrap(), "MATCH,REJECT");
        let guard = plan.direct_only(mode, &endpoints).unwrap();
        assert_eq!(guard["dns"]["nameserver"][0], "rcode://name_error");
        assert_eq!(guard["dns"]["direct-nameserver"][0], "https://common.dot.dns.yandex.net/dns-query#DIRECT");
        assert_eq!(guard["rules"].as_array().unwrap().last().unwrap(), "MATCH,REJECT");
    }
}
