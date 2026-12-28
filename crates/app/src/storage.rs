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
