//! Resolve only the VPN endpoint. No global access for Dnscache, browsers or subscriptions.
use crate::leak_guard::LeakGuard;
use std::{net::IpAddr, time::Duration};
use zzzvpn_core::{failure::Failure, http, server::Server};

pub struct Endpoint {
    pub ips: Vec<IpAddr>,
    pub ports: Vec<(u16, u16)>,
    pub host: Option<String>,
}
fn port_ranges(raw: &str) -> Result<Vec<(u16, u16)>, Failure> {
    let port = |s: &str| s.trim().parse::<u16>().ok().filter(|n| *n > 0).ok_or(Failure::BadServer);
    let mut list = vec![];
    for pair in raw.split(',') {
        let (a, b) = pair.split_once(['-', ':']).unwrap_or((pair, pair));
        let (lo, hi) = (port(a)?, port(b)?);
        if hi < lo || list.len() >= 32 || (lo == 1 && hi == 65535) {
            return Err(Failure::BadServer);
        }
        list.push((lo, hi));
    }
    Ok(list)
}
fn valid_host(name: &str) -> bool {
    name.len() <= 253
        && name.contains('.')
        && ![".local", ".lan", ".localdomain", ".home.arpa", ".localhost", ".internal"]
            .iter()
            .any(|s| name.ends_with(s))
        && name.split('.').all(|label| {
            !label.is_empty() && label.len() <= 63 && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}
impl Endpoint {
    pub fn resolve(server: &Server) -> Result<Self, Failure> {
        let opts = server.options();
        let host = opts["server"].as_str().ok_or(Failure::BadServer)?.trim_end_matches('.').to_ascii_lowercase();
        let mut ports =
            if let Some(spec) = opts.get("ports").or_else(|| opts.get("port-range")).and_then(|v| v.as_str()) {
                port_ranges(spec)?
            } else {
                Vec::new()
            };
        if let Some(port) = server.details().port
            && !ports.iter().any(|&(a, b)| a <= port && b >= port)
        {
            ports.push((port, port));
        }
        if ports.is_empty() {
            return Err(Failure::BadServer);
        }
        if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
            return Ok(Self { host: None, ips: vec![ip], ports });
        }
        if !valid_host(&host) {
            return Err(Failure::AddressNotFound);
        }
        let _exception = LeakGuard::bootstrap().map_err(|_| Failure::LeakProtection)?;
        let client = http::agent(None, Duration::from_secs(4), "ZZZvpn");
        let mut ips = Vec::new();
        for kind in ["A", "AAAA"] {
            let url = format!("https://1.1.1.1/dns-query?name={host}&type={kind}");
            if let Ok(mut response) = client.get(url).header("Accept", "application/dns-json").call()
                && let Ok(payload) = response.body_mut().with_config().limit(65536).read_json::<serde_json::Value>()
                && let Some(entries) = payload["Answer"].as_array()
            {
                for answer in entries.iter().take(16) {
                    if let Some(ip) = answer["data"].as_str().and_then(|s| s.parse::<IpAddr>().ok())
                        && !ip.is_unspecified()
                        && !ip.is_loopback()
                        && !ip.is_multicast()
                        && !ips.contains(&ip)
                    {
                        ips.push(ip);
                    }
                }
            }
        }
        if ips.is_empty() {
            return Err(Failure::AddressNotFound);
        }
        Ok(Self { host: Some(host), ips, ports })
    }
}
#[test]
fn bootstrap_is_scoped() {
    assert!(valid_host("vpn.example.net"));
    for input in ["router", "my.lan", "printer.local", "lan.home.arpa", "a.b&extra=1", "https://vpn.test", "bad..org"] {
        assert!(!valid_host(input));
    }
    assert_eq!(port_ranges("443,9000-9010").unwrap(), [(443, 443), (9000, 9010)]);
    for input in ["1-65535", "500-20", "0", "443,", "any"] {
        assert!(port_ranges(input).is_err());
    }
}
