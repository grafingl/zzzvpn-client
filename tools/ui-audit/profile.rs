//! Exercise import, provider refresh and DPAPI reopening with a disposable
//! profile. The controller has no approved transport, so download() cannot
//! reach a provider. Supply the test body at the completion boundary instead.
use super::*;

const FEED: &str = "#profile-title: ⚡️ Север\n#subscription-userinfo: upload=1; download=2; total=1000000000\ntrojan://fixture@de.invalid:443#🇩🇪 Frankfurt\ntrojan://fixture@se.invalid:443#🇸🇪 Стокгольм 🚀\ntrojan://fixture@dev.invalid:443#👩🏽‍💻 Тест · Длинное название для проверки прокрутки без обрыва эмодзи ⚡️ 👩🏽‍💻 🚀";

pub fn start(repaint: impl Fn() + Send + 'static) -> (Sender<Action>, SharedView) {
    let dir = std::env::current_dir().unwrap().join("profile").canonicalize().unwrap();
    let local = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).canonicalize().unwrap();
    assert_eq!(dir, local);
    let (mut owner, rx) = test_controller();
    let storage = Storage::open().unwrap();
    owner.profile = match storage.load() {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Profile::default(),
        Err(e) => panic!("isolated test storage: {e}"),
    };
    owner.storage = Some(storage);
    let shared = SharedView::default();
    let result = Arc::clone(&shared);
    let tx = owner.sender.clone();
    thread::spawn(move || {
        owner.publish(&shared, &repaint);
        while let Ok(mut action) = rx.recv() {
            assert!(subscription_port(&owner.status).is_err());
            match &mut action {
                Action::Add(..)
                | Action::AddConfigs(..)
                | Action::Select(..)
                | Action::Draft(..)
                | Action::Pair(..)
                | Action::Single
                | Action::Refresh(..)
                | Action::Reveal(..)
                | Action::Rename(..)
                | Action::RenameManual(..)
                | Action::Client(..)
                | Action::MoveGroup(..)
                | Action::RemoveServer(..)
                | Action::RemoveSubscription(..) => (),
                // Exercise real encrypted storage, never enable a route or change the service.
                Action::Routing(_, next) if next.effective().is_none() => (),
                Action::Downloaded(info) => {
                    assert!(info.result.is_err());
                    let body = match (info.url.as_str(), info.client) {
                        ("https://feed.invalid/north", _) => Some(FEED),
                        ("https://feed.invalid/happ", Client::Happ) => {
                            Some(include_str!("../../crates/core/tests/fixtures/happ-servers.json"))
                        }
                        ("https://feed.invalid/standard-only", Client::Happ) => {
                            Some(r#"{"outbounds":[{"protocol":"freedom"}]}"#)
                        }
                        ("https://feed.invalid/happ" | "https://feed.invalid/standard-only", Client::Standard) => {
                            Some(FEED)
                        }
                        _ => None,
                    };
                    if let Some(body) = body {
                        let mut headers = http::Headers::default();
                        if info.url.ends_with("/happ") && info.client == Client::Happ {
                            headers.title = Some("⚡️ Север · JSON".into());
                            headers.interval = Some("6".into());
                        }
                        info.result = parse_reply(body, &headers, info.client, info.existing.is_none());
                    }
                }
                _ => break,
            }
            owner.handle(action);
            owner.publish(&shared, &repaint);
        }
    });
    (tx, result)
}
