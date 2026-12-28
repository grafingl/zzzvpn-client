//! Exercise the real download and DPAPI code in fresh, isolated processes.
//! The parent supplies a disposable CA to the children, never to the OS.
use super::*;
use Client::{Happ, Standard};
use std::path::PathBuf;
use std::process::Command;

#[test]
#[ignore = "Local TLS provider, requires PYTHON with cryptography"]
fn https_profile_roundtrip() {
    let Ok(stage) = std::env::var("ZZZVPN_TLS_STAGE") else {
        let lab = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/subscription_lab.py");
        let python = std::env::var_os("PYTHON").unwrap_or_else(|| "python".into());
        let status =
            Command::new(python).arg(lab).arg(std::env::current_exe().unwrap()).status().expect("local HTTPS receiver");
        assert!(status.success(), "HTTPS subscription lab failed");
        return;
    };
    let folder = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).canonicalize().unwrap();
    let scratch = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").canonicalize().unwrap();
    assert_eq!(folder.parent(), Some(scratch.as_path()));
    assert!(folder.file_name().unwrap().to_string_lossy().starts_with("zzzvpn-https-"));
    let port: u16 = std::env::var("ZZZVPN_TLS_PORT").unwrap().parse().unwrap();
    let a = format!("https://127.0.0.1:{port}/a");
    let b = format!("https://127.0.0.1:{port}/b");
    let (mut c, inbox) = test_controller();
    c.status.protection = Protection::Off;
    let receive = |c: &mut Controller, success: bool| {
        let Action::Downloaded(d) = inbox.recv_timeout(Duration::from_secs(22)).unwrap() else {
            panic!("unexpected event")
        };
        assert_eq!(d.result.is_ok(), success, "unexpected provider result");
        c.handle(Action::Downloaded(d));
    };
    if stage == "reject" {
        c.add_clipboard_text(&a, Happ, 1);
        receive(&mut c, false);
        assert!(c.profile.subscriptions().is_empty());
        return;
    }
    c.storage = Some(Storage::open().unwrap());
    if let Some(case) = stage.strip_prefix("input") {
        let n = case.parse::<usize>().unwrap();
        let method = n % 5;
        let agent = if n < 5 { Standard } else { Happ };
        let url =
            format!("https://127.0.0.1:{port}/Input/Aa+B=Z%2b/{}?user=Cc+&key=Q%2F9z=&check=7", "Ab09".repeat(36));
        assert!(c.storage.as_ref().unwrap().load().is_err());
        if method == 4 {
            c.add_clipboard_text(&url, agent, 10);
        } else {
            let text = crate::edit::simulate_input(&url, method >= 2, method % 2 == 1, n % 2 == 0);
            c.handle(Action::Add(text, agent, 10));
        }
        assert!(c.imported.is_none());
        receive(&mut c, true);
        assert!(c.imported.as_ref().is_some_and(|s| s.id == 10 && s.error.is_none()));
        let p = c.storage.as_ref().unwrap().load().unwrap();
        assert_eq!((p.subscriptions().len(), p.entries().len()), (1, 1));
        assert!(p.subscriptions()[0].url == url && p.subscriptions()[0].client == agent);
        assert!(inbox.try_recv().is_err());
        return;
    }
    if stage == "boundary" {
        let url =
            format!("https://127.0.0.1:{port}/Input/Aa+B=Z%2b/{}?user=Cc+&key=Q%2F9z=&check=7", "Ab09".repeat(36));
        let (old, new) = crate::edit::input_boundaries(&url, false, true, false);
        c.handle(Action::Add(old, Happ, 20));
        receive(&mut c, false);
        assert!(c.profile.subscriptions().is_empty());
        assert!(c.imported.as_ref().is_some_and(|s| s.id == 20 && s.error.is_some()));
        c.handle(Action::Add(new, Happ, 21));
        assert!(c.imported.is_none());
        receive(&mut c, true);
        assert_eq!(c.profile.subscriptions().len(), 1);
        assert!(c.imported.as_ref().is_some_and(|s| s.id == 21 && s.error.is_none()));
        return;
    }
    if stage == "retry" {
        let url = format!("https://127.0.0.1:{port}/retry");
        for (n, success) in [(50, false), (51, true)] {
            c.handle(Action::Add(format!("{url}\n{url}"), Happ, n));
            assert!(c.imported.is_none());
            receive(&mut c, success);
            assert!(c.imported.as_ref().is_some_and(|s| s.id == n && s.error.is_none() == success));
            assert_eq!(c.profile.subscriptions().len(), usize::from(success));
        }
        let id = c.profile.subscriptions()[0].id;
        c.handle(Action::Refresh(id, None));
        c.handle(Action::Refresh(id, None));
        c.refresh_due(SystemTime::now() + Duration::from_secs(999999));
        receive(&mut c, true);
        assert!(inbox.recv_timeout(Duration::from_millis(150)).is_err());
        return;
    }
    let id = |c: &Controller, url: &str| c.profile.subscriptions().iter().find(|s| s.url == url).unwrap().id;
    let node = |c: &Controller, sub: Id| c.profile.entries().iter().find(|s| s.subscription == Some(sub)).unwrap().id;
    match stage.as_str() {
        "import" => {
            c.add_clipboard_text(&a, Happ, 1);
            c.handle(Action::Add(b.clone(), Standard, 2));
            for _ in 0..2 {
                receive(&mut c, true);
            }
            assert_eq!(c.profile.entries().len(), 2);
            let (left, right) = (id(&c, &a), id(&c, &b));
            c.handle(Action::Pair(node(&c, left), node(&c, right)));
            c.handle(Action::SetMode(Mode::Tun));
            c.handle(Action::Refresh(left, None));
            receive(&mut c, true);
            c.handle(Action::Refresh(right, Some(Happ)));
            receive(&mut c, false);
            let failure = &c.notice.as_ref().unwrap().text;
            assert!(failure.contains("авторизац") && !failure.contains("https://"));
            assert!(c.profile.subscriptions().iter().any(|s| s.id == right && s.failed));
            assert!(c.profile.route().is_ok());
            c.handle(Action::Refresh(left, Some(Standard)));
            receive(&mut c, true);
            c.handle(Action::Refresh(right, None));
            receive(&mut c, true);
            assert!(c.storage.as_ref().unwrap().load().unwrap() == c.profile);
        }
        "restore" => {
            c.profile = c.storage.as_ref().unwrap().load().unwrap();
            let now = SystemTime::now();
            let later = now + Duration::from_secs(2 * 3600 + 1);
            let pair = (c.profile.entry, c.profile.selected().unwrap().id);
            c.refresh_due(now);
            assert!(c.transfers.current.is_empty());
            c.auto = Some(Retry::new(Instant::now()));
            c.refresh_due(later);
            assert!(c.transfers.current.is_empty());
            c.auto = None;
            c.status.protection = Protection::Blocked;
            c.refresh_due(later);
            assert!(c.transfers.current.is_empty());
            c.status.protection = Protection::Off;
            c.refresh_due(later);
            c.refresh_due(later);
            assert_eq!(c.transfers.current.len(), 2);
            for _ in 0..2 {
                receive(&mut c, true);
            }
            assert_eq!(pair, (c.profile.entry, c.profile.selected().unwrap().id));
        }
        _ => panic!("unexpected test stage"),
    }
    assert_eq!(c.profile.mode, Mode::Tun);
    let route = c.profile.route().unwrap();
    assert_eq!(route.first().endpoint().0, "a.invalid");
    assert_eq!(route.exit().endpoint().0, "b.invalid");
    for sub in c.profile.subscriptions() {
        assert_eq!(sub.client, if sub.url == a { Standard } else { Happ });
        assert!(!sub.failed);
        assert_eq!(sub.title(), if sub.url == a { "Север" } else { "Орбита" });
        assert_eq!(sub.info.used(), if sub.url == a { Some(12) } else { None });
    }
}
