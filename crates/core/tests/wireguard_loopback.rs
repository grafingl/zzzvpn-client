//! Optional transport smoke test. Both the proxy and its synthetic endpoint
//! bind only to loopback. No VPN service, system proxy or TUN adapter is used.
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use zzzvpn_core::{
    config::{self, Endpoints, Mode},
    mihomo, wireguard,
};

struct Core(Child);
impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn probe(exe: &Path, text: &str, kind: &str, expected: std::ops::RangeInclusive<u32>) {
    let local = Ipv4Addr::LOCALHOST;
    let receiver = UdpSocket::bind((local, 0)).unwrap();
    let endpoint = receiver.local_addr().unwrap();
    let addr = TcpListener::bind((local, 0)).unwrap().local_addr().unwrap();
    let mut body = String::new();
    for line in text.lines() {
        if line.starts_with("Endpoint") {
            body.push_str(&format!("Endpoint = {endpoint}\n"));
        } else {
            body.push_str(line);
            body.push('\n');
        }
    }
    let servers = wireguard::parse(&body, None).unwrap();
    let server = &servers[0];
    assert_eq!(server.details().protocol, kind);
    let mut cfg = config::build(
        server,
        Mode::Proxy,
        &Endpoints { proxy_port: addr.port(), control_port: 0, secret: "temporary".into() },
    );
    // Exercise the real generated outbound. No public resolver, external
    // control port, provider, or DIRECT fallback in this test.
    let cfg = serde_json::json!({
        "mixed-port":addr.port(), "allow-lan":false, "bind-address":"127.0.0.1",
        "dns":{"enable":false}, "geo-auto-update":false, "log-level":"silent",
        "proxies":cfg["proxies"].take(), "rules":["MATCH,vpn"]
    });
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(kind);
    std::fs::create_dir_all(&home).unwrap();
    let mut command = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut core = Core(
        command
            .arg("-d")
            .arg(home)
            .args(["-f", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    core.0.stdin.take().unwrap().write_all(cfg.to_string().as_bytes()).unwrap();
    let until = Instant::now() + Duration::from_secs(8);
    let mut socket = loop {
        if let Ok(s) = TcpStream::connect_timeout(&addr, Duration::from_millis(110)) {
            break s;
        }
        assert!(Instant::now() < until && core.0.try_wait().unwrap().is_none(), "Local proxy failed to start");
        std::thread::sleep(Duration::from_millis(20));
    };
    socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    socket.write_all(&[5, 1, 0]).unwrap();
    let mut reply = [0; 2];
    socket.read_exact(&mut reply).unwrap();
    assert_eq!(reply, [5, 0]);
    // TEST-NET-1 is a documentation prefix inside the synthetic tunnel.
    socket.write_all(&[5, 1, 0, 1, 192, 0, 2, 70, 0, 80]).unwrap();
    socket.write_all(b"GET / HTTP/1.0\r\n\r\n").unwrap();
    receiver.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
    let mut bytes = [0u8; 2048];
    let begin = Instant::now();
    for _ in 0..16 {
        let (size, from) = receiver.recv_from(&mut bytes).expect("No handshake arrived on loopback");
        assert!(from.ip().is_loopback());
        // S1 is the configured prefix on the synthetic initiation packet.
        let padding = server.options().get("amnezia-wg-option").and_then(|o| o["s1"].as_u64()).unwrap_or(0) as usize;
        if size == 148 + padding
            && expected.contains(&u32::from_le_bytes(bytes[padding..padding + 4].try_into().unwrap()))
        {
            return;
        }
        if begin.elapsed() > Duration::from_secs(4) {
            break;
        }
    }
    panic!("Expected an initiation packet for {kind}");
}

#[test]
#[ignore = "Requires the pinned Windows mihomo binary, uses loopback only"]
fn imported_outbounds_initiate_on_loopback() {
    let exe = std::env::var_os("MIHOMO").expect("set MIHOMO");
    let exe = Path::new(&exe);
    let actual = Sha256::digest(std::fs::read(exe).unwrap());
    assert_eq!(format!("{actual:x}"), mihomo::EXE_SHA256);
    let wg = include_str!("fixtures/wireguard.conf");
    let awg = include_str!("fixtures/amneziawg.conf");
    probe(exe, wg, "WireGuard", 1..=1);
    probe(exe, awg, "AmneziaWG", 101001..=101099);
    let ranged =
        awg.replace("[Peer]", "Version=3\n[Peer]").replace("PersistentKeepalive = 15", "PersistentKeepalive = 25-35");
    probe(exe, &ranged, "AmneziaWG", 101001..=101099);
    let v1 =
        wg.replace("[Peer]", "Jc=3\nJmin=35\nJmax=80\nS1=37\nS2=61\nH1=12345\nH2=23456\nH3=34567\nH4=45678\n[Peer]");
    probe(exe, &v1, "AmneziaWG", 12345..=12345);
}
