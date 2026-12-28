//! Run a pinned, unprivileged mihomo on ephemeral loopback ports only.
//! The lab explicitly rejects direct access to B and only forwards to its own test servers.
use std::{
    io::Write,
    process::{Command, Stdio},
};
use zzzvpn_core::{
    config::{self, Endpoints, Mode},
    server::{Route, Server},
};
fn proxy(name: &str, host: &str, port: u16, udp: bool) -> Server {
    Server::new(name,serde_json::json!({"type":"socks5","server":host,"port":port,"udp":udp,"dialer-proxy":"DIRECT","interface-name":"untrusted"}).as_object().unwrap().clone()).unwrap()
}
fn config(chain: bool, mode: Mode, lan: bool) -> serde_json::Value {
    let b = proxy("vpn-entry", "exit.invalid", 32102, true);
    let route =
        if chain { Route::double(proxy("vpn", "127.0.0.2", 32101, true), b).unwrap() } else { Route::single(b) };
    let ep = Endpoints { proxy_port: 32100, control_port: 32104, secret: "fixture".into() };
    config::build_route(&route, mode, &ep, lan)
}
#[test]
fn route_is_ordered_private_and_fail_closed() {
    for mode in [Mode::Proxy, Mode::Tun] {
        for lan in [true, false] {
            let cfg = config(true, mode, lan);
            let nodes = cfg["proxies"].as_array().unwrap();
            assert_eq!(nodes.len(), 2);
            assert!(nodes[0].get("dialer-proxy").is_none());
            assert_eq!(nodes[1]["dialer-proxy"], nodes[0]["name"]);
            assert_eq!(nodes[1]["server"], "exit.invalid");
            let rules = cfg["rules"].as_array().unwrap();
            assert_eq!(rules[rules.len() - 2], "MATCH,vpn");
            assert_eq!(rules[rules.len() - 1], "MATCH,REJECT");
            assert_eq!(cfg["allow-lan"], false);
            assert!(
                cfg["dns"]["proxy-server-nameserver-policy"]["exit.invalid"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|v| v.as_str().unwrap().ends_with("#vpn-entry"))
            );
            let normal = config(false, mode, lan);
            assert_eq!(normal["proxies"].as_array().unwrap().len(), 1);
            assert!(normal["proxies"][0].get("dialer-proxy").is_none());
        }
    }
}
#[test]
#[ignore = "Requires MIHOMO and PYTHON, no service, firewall changes or system proxy"]
fn real_double_proxy() {
    let py = std::env::var_os("PYTHON").expect("set PYTHON");
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/route_lab.py");
    let mut child = Command::new(py).arg(script).stdin(Stdio::piped()).spawn().unwrap();
    let data = serde_json::json!({"hash":zzzvpn_core::mihomo::EXE_SHA256,"single":config(false,Mode::Proxy,false),"double":config(true,Mode::Proxy,false)});
    child.stdin.take().unwrap().write_all(data.to_string().as_bytes()).unwrap();
    assert!(child.wait().unwrap().success(), "local route lab failed");
}
