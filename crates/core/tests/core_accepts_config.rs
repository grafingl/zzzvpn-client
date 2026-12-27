//! Проверка на настоящем ядре: принимает ли оно конфигурацию для каждого вида ссылок.
//!
//! Запуск: MIHOMO=/путь/к/mihomo cargo test --test core_accepts_config
//! Без переменной MIHOMO проверка пропускается.

use std::io::Write;
use std::process::{Command, Stdio};

use zonevpn_core::config::{self, Endpoints, Mode};
use zonevpn_core::{link, subscription};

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
    let servers = links
        .iter()
        .map(|link| link::parse(link).unwrap_or_else(|error| panic!("{link}: {error}")))
        .chain(subscription::parse(clash).unwrap());

    let endpoints = Endpoints { proxy_port: 7890, control_port: 9090, secret: "secret".into() };
    for server in servers {
        for mode in [Mode::Proxy, Mode::Tun] {
            let mut child = Command::new(&mihomo)
                .args(["-t", "-d", env!("CARGO_TARGET_TMPDIR"), "-f", "-"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let config = config::build(&server, mode, &endpoints).to_string();
            child.stdin.take().unwrap().write_all(config.as_bytes()).unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success(), "{config}\n{}", String::from_utf8_lossy(&output.stdout));
        }
    }
}
