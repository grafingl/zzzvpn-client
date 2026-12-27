//! Хранение серверов и подписок, зашифрованных ключом пользователя Windows (DPAPI).

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use zonevpn_core::APP_NAME;
use zonevpn_core::profile::Profile;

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

    pub fn load(&self) -> io::Result<Profile> {
        Ok(serde_json::from_slice(&decrypt(&fs::read(&self.file)?)?)?)
    }

    /// Запись через временный файл: внезапное выключение не испортит список.
    pub fn save(&self, profile: &Profile) -> io::Result<()> {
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
