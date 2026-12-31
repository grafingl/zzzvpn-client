//! Проверка на настоящем ядре: принимает ли оно конфигурацию для каждого вида ссылок.
//!
//! Запуск: MIHOMO=/путь/к/mihomo cargo test --test core_accepts_config
//! Без переменной MIHOMO проверка пропускается.

use std::io::Write;
use std::process::{Command, Stdio};

use zzzvpn_core::config::{self, Endpoints, Mode};
use zzzvpn_core::{link, subscription};

const UUID: &str = "00000000-0000-4000-8000-000000000001";
const PIN: &str = "2f36ba5c4168001334f949a3017a6baed7a31dafe106a0d5ac3f492eb1cebcad";
const REALITY_KEY: &str = "fimLkpgIbXi3Rfigp5m7t2jKodGGqqx6lneWEgbi11U";
const ECH: &str =
    "AEr%2BDQBGAAAgACB2noDNAFVYrW6zURtzrQQlAAvfxn/HKPz3TNuogg6maQAMAAEAAQABAAIAAQADAA93d3cuZXhhbXBsZS5jb20AAA%3D%3D";

#[test]
fn every_link_kind_is_accepted() {
    let Some(mihomo) = std::env::var_os("MIHOMO") else {
        eprintln!("пропущено: не задана переменная MIHOMO");
        return;
    };
    let links = [
        format!(
            "hy2://u:p%40@a.example:443,5000-6000/?obfs=salamander&obfs-password=x&sni=b.example&pinSHA256={PIN}&ech={ECH}#1"
        ),
        "hy2://p@[2001:db8::1]?insecure=1&obfs=gecko&obfs-password=x".into(),
        format!(
            "vless://{UUID}@a.example:443?security=reality&pbk={REALITY_KEY}&sid=0123&flow=xtls-rprx-vision&sni=b.example"
        ),
        format!("vless://{UUID}@a.example:443?security=tls&type=ws&path=%2F%3Fed%3D2048&host=h.example&pcs={PIN}"),
        format!("vless://{UUID}@a.example:443?security=tls&type=httpupgrade&path=/u&host=h.example"),
        format!("vless://{UUID}@a.example:443?security=tls&type=grpc&serviceName=s"),
        format!("vless://{UUID}@a.example:443?security=tls&type=http&host=h.example&path=/p"),
        format!("vless://{UUID}@a.example:80?headerType=http&host=h.example"),
        format!(
            "vless://{UUID}@a.example:443?security=tls&type=xhttp&path=/x&mode=packet-up&extra=%7B%22xPaddingBytes%22%3A%22100-1000%22%2C%22xmux%22%3A%7B%22maxConcurrency%22%3A%2216-32%22%7D%2C%22scMaxEachPostBytes%22%3A1000000%7D"
        ),
        format!("vmess://{UUID}@a.example:443?security=tls&type=ws&path=/w"),
        "trojan://p@a.example:443?type=grpc&serviceName=s&sni=b.example".into(),
        format!("tuic://{UUID}:p@a.example:443?congestion_control=bbr&alpn=h3&udp_relay_mode=native"),
        "ss://YWVzLTI1Ni1nY206cGFzcw@a.example:8388/?plugin=v2ray-plugin%3Btls%3Bhost%3Dh.example".into(),
        "ss://YWVzLTI1Ni1nY206cGFzcw@a.example:8388/?plugin=obfs-local%3Bobfs%3Dhttp".into(),
        "ss://YWVzLTI1Ni1nY206cGFzcw@a.example:8388/?plugin=shadow-tls%3Bhost%3Dh.example%3Bpassword%3Dp%3Bversion%3D3"
            .into(),
    ];
    let clash = "proxies:\n  - {name: W, type: wireguard, server: a.example, port: 51820, ip: 10.0.0.2, private-key: eCtXsJZ27+4PbhDkHnB923tkUn2Gj59wZw5wFA75MnU=, public-key: Cr8hWlKvtDt7nrvf+f0brNQQzabAqrjfBvas9pmowjo=, udp: true}\n";
    let happ = subscription::parse(include_str!("fixtures/happ-servers.json")).unwrap();
    assert_eq!(happ.len(), 6);
    let wg = include_str!("fixtures/wireguard.conf");
    let awg = include_str!("fixtures/amneziawg.conf");
    let profiles = [
        wg.to_string(),
        awg.to_string(),
        include_str!("fixtures/amneziawg-v3.conf").to_owned(),
        awg.replace("[Peer]", "RandomTrailers = on\nDisableCookies = on\n[Peer]"),
        wg.replace("192.0.2.7:51820", "[2001:db8::1]:51820").replace("0.0.0.0/0, ::/0", "10.0.0.0/8, fd00::/8"),
        wg.replace("[Peer]", "Jc=4\nJmin=35\nJmax=80\nS1=37\nS2=61\nH1=12345\nH2=23456\nH3=34567\nH4=45678\n[Peer]"),
    ];
    let servers = links
        .iter()
        .map(|link| link::parse(link).unwrap_or_else(|error| panic!("{link}: {error}")))
        .chain(subscription::parse(clash).unwrap())
        .chain(happ)
        .chain(profiles.iter().flat_map(|text| zzzvpn_core::wireguard::parse(text, None).unwrap()));

    let endpoints = Endpoints { proxy_port: 7890, control_port: 9090, secret: "secret".into() };
    let via = zzzvpn_core::server::Server::new(
        "A",
        serde_json::json!({"type":"socks5","server":"entry.invalid","port":4242,"udp":true})
            .as_object()
            .unwrap()
            .clone(),
    )
    .unwrap();
    let mut verified = 0;
    for server in servers {
        for mode in [Mode::Proxy, Mode::Tun] {
            for lan in [true, false] {
                for guarded in [true, false] {
                    for chain in [true, false] {
                        let mut child = Command::new(&mihomo)
                            .args(["-t", "-d", env!("CARGO_TARGET_TMPDIR"), "-f", "-"])
                            .stdin(Stdio::piped())
                            .stdout(Stdio::piped())
                            .spawn()
                            .unwrap();
                        let route = if chain {
                            zzzvpn_core::server::Route::double(via.clone(), server.clone()).unwrap()
                        } else {
                            zzzvpn_core::server::Route::single(server.clone())
                        };
                        let mut config = config::build_route(&route, mode, &endpoints, lan);
                        if guarded {
                            config::pin(
                                &mut config,
                                &route.first().endpoint().0,
                                &["192.0.2.1".parse().unwrap(), "2001:db8::1".parse().unwrap()],
                            );
                        }
                        verified += 1;
                        let config = config.to_string();
                        child.stdin.take().unwrap().write_all(config.as_bytes()).unwrap();
                        let output = child.wait_with_output().unwrap();
                        assert!(output.status.success(), "mihomo rejected a synthetic profile {mode:?}, bypass={lan}");
                    }
                }
            }
        }
    }
    assert_eq!(verified, 352 + 16 * profiles.len());
}
