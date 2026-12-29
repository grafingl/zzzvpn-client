//! Хранение серверов и подписок, зашифрованных ключом пользователя Windows (DPAPI).

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use zzzvpn_core::APP_NAME;
use zzzvpn_core::profile::Profile;

pub struct Storage {
    file: PathBuf,
}

impl Storage {
    #[cfg(test)]
    pub(crate) fn isolated(file: PathBuf) -> Self {
        Self { file }
    }
    pub fn open() -> io::Result<Self> {
        let base = std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?;
        let folder = PathBuf::from(base).join(APP_NAME);
        fs::create_dir_all(&folder)?;
        Ok(Self { file: folder.join("servers.dat") })
    }

    fn previous(&self) -> Option<Self> {
        let file = self.file.parent()?.parent()?.join("ZoneVPN").join("servers.dat");
        (!self.file.exists() && file.is_file()).then_some(Self { file })
    }

    pub fn can_import(&self) -> bool {
        self.previous().is_some()
    }

    /// Только по нажатию. Проверяем DPAPI и формат, копируем зашифрованные байты.
    /// CreateNew исключает замену уже созданного профиля.
    pub fn import_previous(&self) -> io::Result<Profile> {
        let previous = self.previous().ok_or(io::ErrorKind::NotFound)?;
        let bytes = fs::read(previous.file)?;
        let profile: Profile = serde_json::from_slice(&decrypt(&bytes)?)?;
        let mut file = File::create_new(&self.file)?;
        if let Err(e) = file.write_all(&bytes).and_then(|_| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(&self.file);
            return Err(e);
        }
        Ok(profile)
    }

    pub fn load(&self) -> io::Result<Profile> {
        Ok(serde_json::from_slice(&decrypt(&fs::read(&self.file)?)?)?)
    }

    /// An unreadable profile is not a first launch. Do not retain a writer
    /// that might replace data belonging to another Windows account.
    pub fn load_or_empty(&self) -> io::Result<Profile> {
        match self.load() {
            Err(e) if e.kind() == io::ErrorKind::NotFound && !self.file.try_exists()? => Ok(Profile::default()),
            result => result,
        }
    }

    /// Запись через временный файл: внезапное выключение не испортит список.
    pub fn save(&self, profile: &Profile) -> io::Result<()> {
        if zzzvpn_core::installed::removing() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let draft = self.file.with_extension("new");
        let mut file = File::create(&draft)?;
        file.write_all(&encrypt(&serde_json::to_vec(profile)?)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&draft, &self.file)
    }
}

fn encrypt(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: входные данные живут до конца вызова, результат освобождается в `take`.
    let done = unsafe {
        CryptProtectData(&blob(data), null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
    };
    take(done, output)
}

fn decrypt(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: входные данные живут до конца вызова, результат освобождается в `take`.
    let done = unsafe {
        CryptUnprotectData(&blob(data), null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
    };
    take(done, output)
}

fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() }
}

fn take(done: i32, output: CRYPT_INTEGER_BLOB) -> io::Result<Vec<u8>> {
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: при успехе Windows выделяет `cbData` байт, их освобождает LocalFree.
    unsafe {
        let data = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(data)
    }
}

#[test]
fn previous_profile_is_opt_in_and_never_overwritten() {
    let dir = std::env::temp_dir().join(format!(
        "ZZZvpn-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let old = Storage { file: dir.join("ZoneVPN/servers.dat") };
    let new = Storage { file: dir.join("ZZZvpn/servers.dat") };
    for store in [&old, &new] {
        fs::create_dir_all(store.file.parent().unwrap()).unwrap();
    }
    let mut profile = Profile::default();
    profile.add_servers(vec![zzzvpn_core::link::parse("trojan://synthetic@127.0.0.1:443#EXAMPLE").unwrap()]);
    old.save(&profile).unwrap();
    let data = fs::read(&old.file).unwrap();
    assert!(!data.windows(9).any(|s| s == b"synthetic"));
    assert!(new.can_import() && !new.file.exists());
    assert_eq!(new.import_previous().unwrap(), profile);
    assert_eq!(new.load().unwrap(), profile);
    assert!(!new.can_import() && new.import_previous().is_err());
    assert_eq!(fs::read(&old.file).unwrap(), data);
    for store in [&old, &new] {
        fs::remove_file(&store.file).unwrap();
        fs::remove_dir(store.file.parent().unwrap()).unwrap();
    }
    fs::remove_dir(dir).unwrap();
}

#[test]
fn dpapi_route_roundtrip() {
    let dir = std::env::temp_dir().join(format!(
        "ZZZvpn-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let store = Storage { file: dir.join("servers.dat") };
    let mut p = Profile::default();
    assert!(store.load().is_err());
    for name in ["a", "b"] {
        p.add_subscription(
            format!("https://{name}.invalid/demo"),
            vec![zzzvpn_core::link::parse(&format!("trojan://synthetic@{name}.invalid:443#Москва")).unwrap()],
            std::time::Duration::from_secs(3600),
            std::time::SystemTime::now(),
        );
    }
    p.set_pair(p.entries()[0].id, p.entries()[1].id).unwrap();
    store.save(&p).unwrap();
    assert!(store.load().unwrap() == p);
    let bytes = fs::read(&store.file).unwrap();
    assert!(!bytes.windows(9).any(|s| s == b"synthetic"));
    fs::remove_file(store.file).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn encrypted_routing_snapshot_is_independent_and_survives_reload() {
    use zzzvpn_core::routing::{Library, Plan, Policy, load_with};
    let dir = std::env::temp_dir().join(format!(
        "ZZZvpn-Audit-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let storage = Storage { file: dir.join("servers.dat") };
    let mut profile = Profile::default();
    let input = include_str!("../../core/tests/fixtures/routing/HAPP/DEFAULT.DEEPLINK");
    let mut entry = load_with(input, None, |url, _| {
        Ok(if url.ends_with("/geoip.dat") {
            include_bytes!("../../core/tests/fixtures/routing/HAPP/geoip.dat").to_vec()
        } else {
            include_bytes!("../../core/tests/fixtures/routing/HAPP/geosite.dat").to_vec()
        })
    })
    .unwrap();
    entry.source = Some("https://source.example/private?identity=synthetic-secret".into());
    let id = profile.routing.install(entry.clone(), None).unwrap();
    profile.routing.enabled = Some(id);
    let paths = [r"C:\Tools\hidden-application.exe", r"D:\Локальные приложения\paused-sample.exe"];
    profile
        .routing
        .add_applications(
            paths.map(|s| zzzvpn_core::routing::Executable::try_from(s.to_owned()).unwrap()).to_vec(),
            true,
        )
        .unwrap();
    profile.routing.applications[1].enabled = false;
    storage.save(&profile).unwrap();
    let raw = fs::read(&storage.file).unwrap();
    for secret in ["synthetic-secret", "RoscomVPN", "youtube", "geoip.dat", "hidden-application", "paused-sample"] {
        assert!(!raw.windows(secret.len()).any(|s| s == secret.as_bytes()));
    }
    let restored = storage.load().unwrap();
    assert_eq!(restored.routing.applications, profile.routing.applications);
    assert_eq!(restored.routing.effective().unwrap().stamp(), profile.routing.effective().unwrap().stamp());
    let mut bad = entry.clone();
    bad.bundle.data.ips.pop();
    assert!(Plan::compile(&bad.bundle, Policy { allow_lan: true, kill_switch: false }).is_err());
    assert_eq!(storage.load().unwrap().routing.enabled, Some(id));
    let mut final_profile = restored;
    final_profile.routing.remove(id, true).unwrap();
    storage.save(&final_profile).unwrap();
    assert_eq!(storage.load().unwrap().routing.profiles, Library::default().profiles);
    assert_eq!(storage.load().unwrap().routing.effective().unwrap().applications()[0].path(), paths[0]);
    fs::remove_file(storage.file).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn old_profile_keeps_route_subscriptions_and_independent_timezone() {
    let dir = std::env::temp_dir().join(format!(
        "ZZZvpn-legacy-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let storage = Storage { file: dir.join("servers.dat") };
    let mut original = Profile::default();
    original.add_servers(vec![zzzvpn_core::link::parse("trojan://synthetic@de.invalid:443#🇩🇪 Frankfurt").unwrap()]);
    original.add_subscription(
        "https://synthetic.invalid/secret".into(),
        vec![zzzvpn_core::link::parse("trojan://synthetic@se.invalid:443#🇸🇪 Стокгольм 🚀").unwrap()],
        std::time::Duration::from_secs(3600),
        std::time::SystemTime::now(),
    );
    original.rename(2, Some("⚡️ Север".into()));
    original.set_pair(3, 1).unwrap();
    let mut old = serde_json::to_value(&original).unwrap();
    old.as_object_mut().unwrap().remove("auto_zone");
    old["device"] = serde_json::json!({"enabled":true, "ignored":true});
    fs::write(&storage.file, encrypt(&serde_json::to_vec(&old).unwrap()).unwrap()).unwrap();
    let mut upgraded = storage.load().unwrap();
    assert_eq!(upgraded, original);
    upgraded.auto_zone = false;
    storage.save(&upgraded).unwrap();
    let encrypted = fs::read(&storage.file).unwrap();
    for text in ["Север", "Стокгольм", "synthetic"] {
        assert!(!encrypted.windows(text.len()).any(|x| x == text.as_bytes()));
    }
    let after = Storage { file: storage.file.clone() }.load().unwrap();
    assert_eq!(after, upgraded);
    assert!(after.route().unwrap().is_double());
    assert_eq!(after.subscriptions()[0].title(), "⚡️ Север");
    assert!(!serde_json::to_value(after).unwrap().as_object().unwrap().contains_key("device"));
    fs::remove_file(storage.file).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn unreadable_storage_is_not_a_blank_profile() {
    let dir = std::env::temp_dir().join(format!(
        "ZZZvpn-read-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let store = Storage { file: dir.join("servers.dat") };
    assert_eq!(store.load_or_empty().unwrap(), Profile::default());
    fs::write(&store.file, b"unreadable").unwrap();
    assert!(store.load_or_empty().is_err());
    assert_eq!(fs::read(&store.file).unwrap(), b"unreadable");
    fs::remove_file(store.file).unwrap();
    fs::remove_dir(dir).unwrap();
}
