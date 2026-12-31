use super::*;
use crate::{
    config::{self, Endpoints, Mode},
    import,
    profile::Profile,
    subscription,
};

const WG: &str = include_str!("../../tests/fixtures/wireguard.conf");
const AWG: &str = include_str!("../../tests/fixtures/amneziawg.conf");

#[test]
fn standard_in_tun_and_proxy_mode_preserves_allowed_prefixes() {
    let conf = WG.replace("0.0.0.0/0, ::/0", "10.0.0.0/8\nAllowedIPs = fd00:77::/64");
    let server = parse(&format!("\u{feff}{}", conf.replace('\n', "\r\n")), Some("Мой ВПН")).unwrap().remove(0);
    assert_eq!(server.name(), "Мой ВПН");
    assert_eq!(server.endpoint(), ("192.0.2.7".to_owned(), "51820".to_owned()));
    assert_eq!(server.details().protocol, "WireGuard");
    assert_eq!(server.details().transport, Some("UDP"));
    assert_eq!(server.details().protection, Some("Ключи + PSK"));
    let debug = format!("{server:?}");
    assert!(!debug.contains("ERERER") && !debug.contains("MDAwMDAw") && !debug.contains("192.0.2."));
    for mode in [Mode::Tun, Mode::Proxy] {
        let config = config::build(
            &server,
            mode,
            &Endpoints { proxy_port: 2544, control_port: 2545, secret: "temporary".into() },
        );
        let p = &config["proxies"][0];
        assert_eq!(p["ip"], "10.77.0.2/32");
        assert_eq!(p["ipv6"], "fd00:77::2/128");
        assert_eq!(p["dns"][0], "10.77.0.1");
        assert_eq!(p["remote-dns-resolve"], true);
        assert_eq!(p["persistent-keepalive"], 25);
        assert_eq!(p["mtu"], 1380);
        let peer = &p["peers"][0];
        assert_eq!(peer["allowed-ips"], json!(["10.0.0.0/8", "fd00:77::/64"]));
        assert_eq!(peer["server"], p["server"]);
        assert_eq!(peer["port"], p["port"]);
        assert!(peer["pre-shared-key"].is_string());
        assert!(!server.options().contains_key("amnezia-wg-option"));
    }
}

#[test]
fn amnezia_options_survive_import_storage_and_subscription() {
    let imported = import::recognize(AWG).unwrap();
    assert!(imported.subscriptions.is_empty());
    let server = &imported.servers[0];
    assert_eq!(server.details().protocol, "AmneziaWG");
    assert_eq!(server.details().transport, Some("UDP"));
    let opts = &server.options()["amnezia-wg-option"];
    assert_eq!(opts["jc"], 4);
    assert_eq!(opts["s4"], 10);
    assert_eq!(opts["i1"], "<b 0x01020304><r 12>");
    assert_eq!(opts["h2"], "201001-201099");
    let mut profile = Profile::default();
    profile.add_servers(parse(AWG, Some("Тест")).unwrap());
    profile.add_servers(imported.servers.clone());
    let copy: Profile = serde_json::from_slice(&serde_json::to_vec(&profile).unwrap()).unwrap();
    assert_eq!(copy.entries().len(), 1);
    assert_eq!(copy.selected().unwrap().server.name(), "Тест");
    assert_eq!(copy.selected().unwrap().server.options(), server.options());
    for feed in [AWG.to_string(), STANDARD.encode(AWG)] {
        assert_eq!(subscription::parse(&feed).unwrap(), imported.servers);
    }
}

#[test]
fn one_row_per_peer_and_no_partial_result_on_errors() {
    let conf = format!(
        "{WG}
[peer]
Endpoint=[2001:db8::1]:443
AllowedIPs=::/0
PublicKey=QEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEA=
PersistentKeepAlive=off
"
    );
    let servers = parse(&conf, Some("Мои узлы")).unwrap();
    assert_eq!(servers.len(), 2);
    assert_eq!(servers[1].name(), "Мои узлы · 2");
    assert_eq!(servers[1].endpoint(), ("2001:db8::1".into(), "443".into()));
    assert_eq!(servers[1].options()["persistent-keepalive"], 0);
    assert_eq!(servers[1].options()["peers"][0]["allowed-ips"], json!(["::/0"]));
    assert_ne!(servers[1].options()["peers"][0]["public-key"], servers[0].options()["peers"][0]["public-key"]);
    assert!(import::recognize(&conf.replace("]:443", "]:0")).is_err());
}

#[test]
fn windows_text_comments_and_hooks_are_never_actions() {
    let raw = WG.replace("[Interface]","; https://ignored.invalid/\n [iNtErFaCe]  # 1\nPostUp = https://never.invalid/private\nPreDown=stop\nTable=off")
        .replace("PrivateKey = ", "privatekey=").replace("10.77.0.2/32", "10.77.0.2").replace("[Peer]","[Peer]\nReserved = 0,1,255");
    let imported = import::recognize(&raw).unwrap();
    assert!(imported.subscriptions.is_empty());
    let serialized = serde_json::to_string(&imported.servers).unwrap();
    assert!(
        !serialized.contains("never.invalid")
            && !serialized.contains("ignored.invalid")
            && !serialized.contains("Table")
    );
    assert_eq!(imported.servers[0].options()["peers"][0]["reserved"], json!([0, 1, 255]));
    assert!(import::recognize(&raw.replace("privatekey=", "privatekey=BAD")).is_err());
}

#[test]
fn malformed_configs_do_not_leak_data_or_trigger_url_import() {
    for conf in [
        WG.replace("Address =", "Typo ="),
        WG.replace("10.77.0.2/32", "10.77.0.2/33"),
        WG.replace("51820", "65536"),
        WG.replace("192.0.2.7", "https://hidden.invalid"),
        WG.replace("PublicKey =", "PublicKey = SECRET"),
        WG.replace("0.0.0.0/0", "0.0.0.0/80"),
        WG.replace("PrivateKey =", "PrivateKey = SECRET"),
        WG.replace("[Peer]", "[Interface]"),
        WG.replace("[Peer]", "[Peer]\nPostUp = https://hidden.invalid/token"),
        AWG.replace("Jmin = 45", "Jmin = 300"),
        AWG.replace("201001-201099", "201099-201001"),
        AWG.replace("Jc =", "Jc = 6\nJc ="),
        AWG.replace("101001-101099", "99999999999"),
    ] {
        let err = import::recognize(&conf).unwrap_err();
        let text = format!("{err} {err:?}");
        assert!(!text.contains("SECRET") && !text.contains("ERERER") && !text.contains("hidden.invalid"));
        assert!(subscription::parse(&conf).is_err());
    }
}

#[test]
fn amnezia_legacy_and_v3_choose_the_correct_adapter_options() {
    let legacy =
        WG.replace("[Peer]", "S1=0\nS2=33\nJc=4\nJmin=45\nJmax=80\nH1=4000000000\nH2=234\nH3=567\nH4=890\n[Peer]");
    let servers = parse(&legacy, None).unwrap();
    assert_eq!(servers[0].options()["amnezia-wg-option"]["h1"], "4000000000");
    let v3 = AWG.replace("Jc = 4", "Version=3.1\nRandomTrailers=1\nJc=4");
    let servers = parse(&v3, None).unwrap();
    let opts = &servers[0].options()["amnezia-wg-option"];
    assert_eq!(opts["version"], 3);
    assert_eq!(opts["random-trailers"], true);
    assert!(parse(&v3.replace("Jc=4", "Jc=4\nItime = 2"), None).is_err());
}

#[test]
fn amnezia_switches_accept_exported_on_off_and_preserve_both_flags() {
    let profile =
        |a: &str, b: &str| AWG.replace("[Peer]", &format!("RandomTrailers = {a}\nDisableCookies = {b}\n\n[Peer]"));
    for (a, b, expected) in [
        ("on", "on", (true, true)),
        ("Off", "OFF", (false, false)),
        ("ON", "off", (true, false)),
        ("oFf", "On", (false, true)),
        ("yes", "no", (true, false)),
        ("false", "true", (false, true)),
        ("1", "0", (true, false)),
    ] {
        let text = profile(a, b);
        let servers = import::recognize(&text).unwrap().servers;
        assert_eq!(servers.len(), 1);
        assert_eq!(servers, subscription::parse(&text).unwrap());
        let options = &servers[0].options()["amnezia-wg-option"];
        assert_eq!(options["version"], 3);
        assert_eq!(options["random-trailers"], expected.0);
        assert_eq!(options["disable-cookies"], expected.1);
    }
    let bad = profile("on", "invalid-secret");
    let error = parse(&bad, None).unwrap_err();
    assert!(matches!(error, Error::Line(_, _)));
    assert!(!error.to_string().contains("invalid-secret"));
}

#[test]
fn optional_empty_fields_and_explicit_v3_parameters() {
    let conf = AWG.replace(
        "S4 = 10",
        "S4 = 22\nI2 =\nHeaderProtectionKey = MDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDA=\nRekeyAfterTime=115-127",
    );
    let server = parse(&conf, None).unwrap().remove(0);
    let params = &server.options()["amnezia-wg-option"];
    assert_eq!(params["version"], 3);
    assert_eq!(params["rekey-after-time"], "115-127");
    assert!(params.get("i2").is_none());
    assert!(parse(&conf.replace("S4 = 22", "S4 = 8"), None).is_err());
    assert!(parse(&conf.replace("115-127", "129-127"), None).is_err());
}

const RANGED: &str = include_str!("../../tests/fixtures/amneziawg-v3.conf");

#[test]
fn keepalive_range_survives_import_and_only_resolves_for_the_engine() {
    let rows = parse(RANGED, Some("Мой узел")).unwrap();
    let pasted = import::recognize(&RANGED.replace("25-35", "025 - 035")).unwrap();
    assert_eq!(pasted.servers, subscription::parse(&STANDARD.encode(RANGED)).unwrap());
    assert_eq!(pasted.servers[0].options(), rows[0].options());
    let mut profile = Profile::default();
    profile.add_servers(rows);
    profile.add_servers(pasted.servers);
    let restored: Profile = serde_json::from_slice(&serde_json::to_vec(&profile).unwrap()).unwrap();
    assert_eq!(restored.entries().len(), 1);
    let server = &restored.selected().unwrap().server;
    assert_eq!(server.name(), "Мой узел");
    let opts = server.options();
    assert_eq!(opts["persistent-keepalive"], "25-35");
    assert_eq!(opts["amnezia-wg-option"]["version"], 3);
    assert_eq!(opts["amnezia-wg-option"]["keepalive-timeout"], "10-12");
    let second = WG.replace("192.0.2.7", "192.0.2.8").replace("Keepalive = 25", "Keepalive = 1-2");
    let route = crate::server::Route::double(server.clone(), parse(&second, None).unwrap().remove(0)).unwrap();
    let endpoints = Endpoints { proxy_port: 2544, control_port: 2545, secret: "temporary".into() };
    for mode in [Mode::Tun, Mode::Proxy] {
        let single = config::build(server, mode, &endpoints);
        let double = config::build_route(&route, mode, &endpoints, false);
        for cfg in [single, double] {
            let first = &cfg["proxies"][0];
            assert!((25..=35).contains(&first["persistent-keepalive"].as_u64().unwrap()));
            assert_eq!(first["amnezia-wg-option"], opts["amnezia-wg-option"]);
            assert_eq!(first["peers"], opts["peers"]);
            if let Some(second) = cfg["proxies"].get(1) {
                assert!((1..=2).contains(&second["persistent-keepalive"].as_u64().unwrap()));
            }
        }
    }
    assert_eq!(server.options()["persistent-keepalive"], "25-35");
}

#[test]
fn keepalive_accepts_fixed_values_and_bounded_ranges() {
    for (value, expected) in [
        ("oFf", json!(0)),
        ("0", json!(0)),
        ("0-0", json!(0)),
        ("25", json!(25)),
        ("25-25", json!(25)),
        ("1-65535", json!("1-65535")),
        ("65535", json!(65535)),
        ("65534 - 65535 ; comment", json!("65534-65535")),
    ] {
        let rows = parse(&RANGED.replace("25-35", value), None).unwrap();
        assert_eq!(rows[0].options()["persistent-keepalive"], expected);
    }
    let absent = parse(RANGED.split("PersistentKeepalive").next().unwrap(), None).unwrap();
    assert!(!absent[0].options().contains_key("persistent-keepalive"));
}

#[test]
fn keepalive_errors_are_local_and_redacted() {
    for invalid in ["35-25", "0-25", "-1", "25-", "25--35", "1-2-3", "25.5", "65536", "1-65536", "1-SECRET"] {
        let bad = RANGED.replace("25-35", invalid);
        let err = parse(&bad, None).unwrap_err();
        assert!(matches!(err, Error::Line(28, _)));
        assert!(err.to_string().contains("PersistentKeepalive"));
        assert!(!err.to_string().contains("SECRET"));
        assert!(import::recognize(&bad).is_err());
        assert!(subscription::parse(&bad).is_err());
    }
    let duplicate = format!("{RANGED}PersistentKeepalive=off\n");
    assert!(matches!(parse(&duplicate, None), Err(Error::Line(29, _))));
}
