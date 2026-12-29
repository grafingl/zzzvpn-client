//! Exercises the shipped parser, readback and proxy on loopback only. No
//! installed service, WFP transaction, real DNS, system proxy or TUN adapter.
use super::*;
use std::io::Read;
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use zzzvpn_core::ipc::KillSwitch;
use zzzvpn_core::routing::{self, Bundle, Databases, Format, Policy};

const POLICY: Policy = KillSwitch::Routed.routing_policy(true);

fn engine() -> PathBuf {
    let path = PathBuf::from(std::env::var_os("MIHOMO").expect("MIHOMO")).canonicalize().unwrap();
    verify(&path).unwrap();
    path
}
fn synthetic(ip: &str) -> Plan {
    let raw = json!({
        "Name":"offline", "GlobalProxy":false,"RouteOrder":"block-proxy-direct",
        "DirectIp":[format!("{ip}/32"),"127.0.0.3/32","127.0.0.4/32"],
        "ProxyIp":["127.0.0.3/32"],"BlockIp":["127.0.0.4/32"],
        "DirectSites":["full:allow.test","full:blocked.test","full:vpn.test"],
        "BlockSites":["full:blocked.test"], "ProxySites":["full:vpn.test"]
    });
    let (format, model) = routing::decode(&raw.to_string(), Format::Incy).unwrap();
    Plan::compile(&Bundle { format, model, variant: "local".into(), data: Databases::new(&[], &[]).unwrap() }, POLICY)
        .unwrap()
}

fn run_origin(listener: TcpListener, done: Arc<AtomicBool>) -> thread::JoinHandle<usize> {
    thread::spawn(move || {
        let mut count = 0;
        listener.set_nonblocking(true).unwrap();
        while !done.load(Ordering::Acquire) {
            if let Ok((mut client, _)) = listener.accept() {
                count += 1;
                client.set_nonblocking(false).unwrap();
                client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut buf = [0; 4096];
                if client.read(&mut buf).is_ok() {
                    let _ = client.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\nOK");
                }
            } else {
                thread::sleep(Duration::from_millis(5));
            }
        }
        count
    })
}

fn local_dns(socket: UdpSocket, done: Arc<AtomicBool>) -> thread::JoinHandle<Vec<String>> {
    thread::spawn(move || {
        socket.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        let mut buf = [0; 4096];
        let mut names = vec![];
        while !done.load(Ordering::Acquire) {
            let Ok((n, peer)) = socket.recv_from(&mut buf) else { continue };
            let mut end = 12;
            let mut labels = vec![];
            while end < n && buf[end] != 0 {
                let size = buf[end] as usize;
                if size > 63 || end + 1 + size > n {
                    break;
                }
                labels.push(String::from_utf8_lossy(&buf[end + 1..end + 1 + size]).into_owned());
                end += 1 + size;
            }
            if end + 5 > n || buf[end] != 0 {
                continue;
            }
            names.push(labels.join("."));
            let v4 = buf[end + 1..end + 3] == [0, 1];
            let mut reply = buf[..end + 5].to_vec();
            reply[2..12].copy_from_slice(&[0x81, 0x80, 0, 1, 0, u8::from(v4), 0, 0, 0, 0]);
            if v4 {
                reply.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 30, 0, 4, 127, 0, 0, 1]);
            }
            socket.send_to(&reply, peer).unwrap();
        }
        names
    })
}

#[test]
#[ignore = "set MIHOMO to the pinned Windows binary and run serially"]
fn disconnected_permits_only_explicit_ips_and_names() {
    let exe = engine();
    let plan = synthetic("127.0.0.1");
    let endpoints = free_endpoints().unwrap();
    let mut cfg = plan.direct_only(Mode::Proxy, &endpoints).unwrap();
    let dns = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    cfg["dns"]["direct-nameserver"] = json!([format!("udp://{}#DIRECT", dns.local_addr().unwrap())]);
    let mut core = Core::spawn(&exe, &cfg.to_string(), endpoints).unwrap();
    core.running = cfg;
    core.wait_ready(&|| false).unwrap();
    core.confirm_current().unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let names = local_dns(dns, done.clone());
    let mut servers = vec![];
    let mut probes = vec![];
    for addr in ["127.0.0.1", "127.0.0.2", "127.0.0.3", "127.0.0.4"] {
        let listener = TcpListener::bind((addr, 0)).unwrap();
        probes.push((addr, listener.local_addr().unwrap().port()));
        servers.push(run_origin(listener, done.clone()));
    }
    let port = probes[0].1;
    for name in ["allow.test", "blocked.test", "vpn.test", "other.test"] {
        probes.push((name, port));
    }
    let run = |port| {
        let mut ok = vec![];
        for &(host, dest) in &probes {
            let agent = http::plain_agent(Some(port), Duration::from_secs(4));
            if http::get(&agent, &format!("http://{host}:{dest}/"), "").is_some_and(|r| r.body == "OK") {
                ok.push(host);
            }
        }
        ok
    };
    let ok = run(core.proxy_port());
    // Replacing a profile with one of identical size must close old paths
    // and switch to the new destinations, even when provider names match.
    let mut next = synthetic("127.0.0.2").direct_only(Mode::Proxy, &core.endpoints).unwrap();
    next["dns"]["direct-nameserver"] = core.running["dns"]["direct-nameserver"].clone();
    let result = core.replace(next);
    let after = run(core.proxy_port());
    done.store(true, Ordering::Release);
    core.stop();
    let hits = servers.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>();
    let names = names.join().unwrap();
    assert_eq!(ok, ["127.0.0.1", "allow.test"], "dns={names:?}, hits={hits:?}");
    result.unwrap();
    assert_eq!(after, ["127.0.0.2", "allow.test"]);
    assert_eq!(hits, [3, 1, 0, 0]);
    assert!(!names.is_empty() && names.iter().all(|n| n == "allow.test"), "dns={names:?}");
}

#[test]
#[ignore = "set MIHOMO to the pinned Windows binary and run serially"]
fn real_profiles_confirm_offline_checking_and_connected() {
    let exe = engine();
    let server = zzzvpn_core::link::parse("ss://YWVzLTI1Ni1nY206cGFzcw@127.0.0.1:1/#local").unwrap();
    let route = Route::single(server);
    let endpoints = free_endpoints().unwrap();
    let base = config::build_route(&route, Mode::Proxy, &endpoints, true);
    let mut core = Core::spawn(&exe, &base.to_string(), endpoints).unwrap();
    core.wait_ready(&|| false).unwrap();
    core.base = base.clone();
    core.running = base.clone();
    for dir in ["INCY", "HAPP"] {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/fixtures/routing").join(dir);
        for name in ["DEFAULT", "WHITELIST", "JSONSUB"] {
            let input = fs::read_to_string(root.join(format!("{name}.JSON"))).unwrap();
            let it = routing::load_with(&input, None, |url, _| {
                let leaf = url.rsplit('/').next().unwrap();
                if !matches!(leaf, "geosite.dat" | "geoip.dat") {
                    return Err("unexpected file".into());
                }
                Ok(fs::read(root.join(leaf)).unwrap())
            })
            .unwrap();
            let plan = Plan::compile(&it.bundle, POLICY).unwrap();
            println!("{dir} {name} {:?}", plan.counts());
            if plan.explicit_direct() {
                let cfg = plan.direct_only(Mode::Proxy, &core.endpoints).unwrap();
                core.replace(cfg).unwrap();
                core.confirm_current().unwrap();
                let mut checking = base.clone();
                plan.apply_routed(&mut checking, &route, true).unwrap();
                core.replace(checking).unwrap();
                core.confirm_current().unwrap();
            }
            core.set_plan(&route, Some(&plan), true).unwrap();
            core.confirm_current().unwrap();
            core.set_plan(&route, None, true).unwrap();
            core.confirm_current().unwrap();
        }
    }
    core.stop();
}

// Exercise UDP process lookup separately from HTTP on the same local proxy.
fn local_udp(port: u16) -> bool {
    use std::net::TcpStream;
    let mut control = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    control.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    control.write_all(&[5, 1, 0]).unwrap();
    let mut auth = [0; 2];
    control.read_exact(&mut auth).unwrap();
    assert_eq!(auth, [5, 0]);
    control.write_all(&[5, 3, 0, 1, 127, 0, 0, 1, 0, 0]).unwrap();
    let mut relay = [0; 10];
    control.read_exact(&mut relay).unwrap();
    assert_eq!(&relay[..4], &[5, 0, 0, 1]);
    assert!(matches!(relay[4..8], [127, 0, 0, 1] | [0, 0, 0, 0]));
    let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    receiver.set_read_timeout(Some(Duration::from_millis(1250))).unwrap();
    let mut frame = vec![0, 0, 0, 1, 127, 0, 0, 1];
    frame.extend(receiver.local_addr().unwrap().port().to_be_bytes());
    frame.extend(b"local-probe");
    sender.send_to(&frame, (Ipv4Addr::LOCALHOST, u16::from_be_bytes([relay[8], relay[9]]))).unwrap();
    let mut buf = [0; 64];
    receiver.recv_from(&mut buf).is_ok_and(|(len, peer)| peer.ip().is_loopback() && &buf[..len] == b"local-probe")
}

// Two copies of this very test executable use the same local proxy and local
// origin. Changing the allowlist must invert which copy can reach the origin.
// Never execute a file supplied by the user or discovered on their machine.
#[test]
#[ignore = "set MIHOMO to the pinned Windows binary and run serially"]
fn application_path_is_exact() {
    use zzzvpn_core::routing::{Executable, Library};
    const CHILD: &str = "ZZZVPN_TEST_LOCAL_APP_PORTS";
    let request = |port: u16, origin: u16| {
        let agent = http::plain_agent(Some(port), Duration::from_secs(3));
        http::get(&agent, &format!("http://127.0.0.1:{origin}/"), "").is_some_and(|r| r.body == "OK")
    };
    if let Ok(ports) = std::env::var(CHILD) {
        let mut fields = ports.split('/');
        let port = fields.next().unwrap().parse().unwrap();
        let origin = fields.next().unwrap().parse().unwrap();
        let expected = fields.next().unwrap() == "yes";
        assert_eq!(request(port, origin), expected);
        return;
    }
    let exe = engine();
    let own = std::env::current_exe().unwrap();
    let folder = own.parent().unwrap().join(format!("Приложение, проверка [v1]+ {}", std::process::id()));
    fs::create_dir(&folder).unwrap();
    let copy = folder.join(own.file_name().unwrap());
    struct Clean(PathBuf);
    impl Drop for Clean {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
            let _ = fs::remove_dir(self.0.parent().unwrap());
        }
    }
    let _clean = Clean(copy.clone());
    fs::copy(&own, &copy).unwrap();
    let plan_for = |app: &PathBuf| {
        let mut library = Library::default();
        let raw = app.to_str().unwrap();
        library
            .add_applications(
                vec![Executable::try_from(raw.strip_prefix(r"\\?\").unwrap_or(raw).to_owned()).unwrap()],
                true,
            )
            .unwrap();
        Plan::from_selection(&library.effective().unwrap(), POLICY).unwrap()
    };
    let local = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let origin = local.local_addr().unwrap().port();
    let endpoints = free_endpoints().unwrap();
    let mut cfg = plan_for(&own).direct_only(Mode::Proxy, &endpoints).unwrap();
    cfg["dns"]["direct-nameserver"] = json!(["rcode://name_error"]);
    let mut core = Core::spawn(&exe, &cfg.to_string(), endpoints).unwrap();
    core.running = cfg;
    core.wait_ready(&|| false).unwrap();
    core.confirm_current().unwrap();
    let port = core.proxy_port();
    let other = |expected: &str| {
        let output = Command::new(&copy)
            .args(["--exact", "core_process::routed_tests::application_path_is_exact", "--ignored", "--nocapture"])
            .env(CHILD, format!("{port}/{origin}/{expected}"))
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .unwrap();
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed")
    };
    let done = Arc::new(AtomicBool::new(false));
    let server = run_origin(local, done.clone());
    let first = (request(port, origin), other("no"), local_udp(port));
    let mut next = plan_for(&copy).direct_only(Mode::Proxy, &core.endpoints).unwrap();
    next["dns"]["direct-nameserver"] = json!(["rcode://name_error"]);
    let replaced = core.replace(next);
    let second = (request(port, origin), other("yes"), local_udp(port));
    done.store(true, Ordering::Release);
    core.stop();
    let hits = server.join().unwrap();
    replaced.unwrap();
    assert_eq!((first, second, hits), ((true, true, true), (false, true, false), 2));
}

// Local SOCKS endpoint replies itself. It cannot forward to any external host.
fn simulated_vpn(listener: TcpListener, stop: Arc<AtomicBool>) -> thread::JoinHandle<usize> {
    thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let mut count = 0;
        while !stop.load(Ordering::Acquire) {
            let Ok((mut client, _)) = listener.accept() else {
                thread::sleep(Duration::from_millis(5));
                continue;
            };
            client.set_nonblocking(false).unwrap();
            client.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut hello = [0; 2];
            client.read_exact(&mut hello).unwrap();
            assert_eq!(hello[0], 5);
            client.read_exact(&mut vec![0; hello[1] as usize]).unwrap();
            client.write_all(&[5, 0]).unwrap();
            let mut header = [0; 5];
            client.read_exact(&mut header).unwrap();
            assert_eq!(header[..4], [5, 1, 0, 3]);
            let mut name = vec![0; header[4] as usize];
            client.read_exact(&mut name).unwrap();
            assert_eq!(name, b"program.test");
            client.read_exact(&mut [0; 2]).unwrap();
            client.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).unwrap();
            let mut request = [0; 2048];
            assert!(client.read(&mut request).unwrap() > 0);
            count += 1;
            client.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 3\r\n\r\nVPN").unwrap();
        }
        count
    })
}

#[test]
#[ignore = "set MIHOMO to the pinned Windows binary and run serially"]
fn live_exclusion_switches_only_the_selected_executable_and_restores_vpn() {
    use zzzvpn_core::routing::{Executable, Library};
    let exe = engine();
    let app = std::env::current_exe().unwrap();
    let app = app.to_str().unwrap();
    let mut list = Library::default();
    list.add_applications(
        vec![Executable::try_from(app.strip_prefix(r"\\?\").unwrap_or(app).to_string()).unwrap()],
        true,
    )
    .unwrap();
    let plan = Plan::from_selection(&list.effective().unwrap(), POLICY).unwrap();
    let vpn = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = vpn.local_addr().unwrap();
    let server = zzzvpn_core::server::Server::new(
        "loopback",
        json!({"type":"socks5","server":"127.0.0.1","port":addr.port(),"udp":false}).as_object().unwrap().clone(),
    )
    .unwrap();
    let route = Route::single(server);
    let endpoints = free_endpoints().unwrap();
    let dns = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let local = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let origin = local.local_addr().unwrap().port();
    let mut base = config::build_route(&route, Mode::Proxy, &endpoints, false);
    base["dns"]["nameserver"] = json!(["rcode://name_error"]);
    base["dns"]["proxy-server-nameserver"] = json!(["rcode://name_error"]);
    base["dns"]["direct-nameserver"] = json!([format!("udp://{}#DIRECT", dns.local_addr().unwrap())]);
    let mut core = Core::spawn(&exe, &base.to_string(), endpoints).unwrap();
    core.base = base.clone();
    core.running = base;
    core.wait_ready(&|| false).unwrap();
    core.confirm_current().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let via = simulated_vpn(vpn, stop.clone());
    let direct = run_origin(local, stop.clone());
    let names = local_dns(dns, stop.clone());
    let mut observed = vec![];
    for (enabled, routed) in [(false, false), (true, false), (false, false), (true, true), (false, true)] {
        let selection = enabled.then_some(&plan);
        let result = core.set_plan(&route, selection, routed);
        if result.is_err() {
            observed.push(None);
            break;
        }
        let agent = http::plain_agent(Some(core.proxy_port()), Duration::from_secs(3));
        observed.push(http::get(&agent, &format!("http://program.test:{origin}/"), "").map(|r| r.body));
    }
    stop.store(true, Ordering::Release);
    core.stop();
    let vpn_hits = via.join().unwrap();
    let direct_hits = direct.join().unwrap();
    let queries = names.join().unwrap();
    assert_eq!(observed, ["VPN", "OK", "VPN", "OK", "VPN"].map(|s| Some(s.to_string())));
    assert_eq!((vpn_hits, direct_hits), (3, 2));
    assert!(!queries.is_empty() && queries.iter().all(|n| n == "program.test"));
}
