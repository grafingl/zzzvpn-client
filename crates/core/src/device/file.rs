//! Single authenticated envelope. Only DeviceProfile can cross this boundary.
//! No session, local ID, previous snapshot, credentials or application policy consent.
use super::DeviceProfile;
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::Path;
use zeroize::Zeroizing;

pub const MAX_FILE: usize = 64 * 1024;
const MAGIC: &[u8; 6] = b"ZZZFP\0";
const VERSION: u16 = 1;
const HEADER: usize = 8 + 16 + 24;
const INVALID: &str = "Неверный пароль или файл изменён. Настройки сохранены.";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Portable {
    format: u16,
    windows: Platform,
    profile: DeviceProfile,
}
#[derive(Serialize, Deserialize)]
enum Platform {
    #[serde(rename = "windows_x64_nls_10_1709_or_later", alias = "WindowsNls")]
    WindowsNls,
}
fn cipher(password: &str, salt: &[u8]) -> Result<XChaCha20Poly1305, String> {
    if password.is_empty() || password.len() > 1024 {
        return Err("Введите пароль длиной до 1024 байт.".into());
    }
    let mut key = Zeroizing::new([0u8; 32]);
    let params = Params::new(65536, 3, 4, Some(32)).map_err(|_| "Не удалось подготовить защиту.")?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut key[..])
        .map_err(|_| "Не удалось подготовить ключ.")?;
    Ok(XChaCha20Poly1305::new((&*key).into()))
}
pub fn encrypt_file(profile: &DeviceProfile, password: &str) -> Result<Vec<u8>, String> {
    profile.validate()?;
    let payload = Portable { format: VERSION, windows: Platform::WindowsNls, profile: profile.clone() };
    let body = Zeroizing::new(serde_json::to_vec(&payload).map_err(|_| "Не удалось записать профиль.")?);
    if body.len() > MAX_FILE - HEADER - 16 {
        return Err("Слишком большой профиль.".into());
    }
    let mut bytes = vec![0; HEADER];
    bytes[..6].copy_from_slice(MAGIC);
    bytes[6..8].copy_from_slice(&VERSION.to_le_bytes());
    getrandom::fill(&mut bytes[8..]).map_err(|_| "Недоступен системный генератор случайных чисел.")?;
    let aead = cipher(password, &bytes[8..24])?;
    let result = aead
        .encrypt(XNonce::from_slice(&bytes[24..HEADER]), Payload { msg: &body, aad: &bytes })
        .map_err(|_| "Не удалось зашифровать профиль.")?;
    bytes.extend(result);
    Ok(bytes)
}
pub fn decrypt_file(bytes: &[u8], password: &str) -> Result<DeviceProfile, String> {
    if !(HEADER + 17..=MAX_FILE).contains(&bytes.len()) || &bytes[..6] != MAGIC {
        return Err("Формат или размер файла .zzzfp неверен.".into());
    }
    if bytes[6..8] != VERSION.to_le_bytes() {
        return Err("Версия файла не поддерживается.".into());
    }
    let aead = cipher(password, &bytes[8..24])?;
    let plain = Zeroizing::new(
        aead.decrypt(XNonce::from_slice(&bytes[24..HEADER]), Payload { msg: &bytes[HEADER..], aad: &bytes[..HEADER] })
            .map_err(|_| INVALID)?,
    );
    let portable: Portable = serde_json::from_slice(&plain).map_err(|_| "Содержимое профиля не поддерживается.")?;
    if portable.format != VERSION {
        return Err("Версия содержимого не поддерживается.".into());
    }
    portable.profile.validate()?;
    Ok(portable.profile)
}
fn local_file(path: &Path) -> Result<(), String> {
    if !path.extension().is_some_and(|s| s.eq_ignore_ascii_case("zzzfp"))
        || path.to_string_lossy().starts_with("\\\\")
        || path.file_name().is_none_or(|s| s.to_string_lossy().contains(':'))
    {
        return Err("Выберите локальный файл с расширением .zzzfp.".into());
    }
    if path.symlink_metadata().is_ok_and(|m| !m.file_type().is_file()) {
        return Err("Выберите обычный файл.".into());
    }
    Ok(())
}
pub fn import_file(path: &Path, password: &str) -> Result<DeviceProfile, String> {
    local_file(path)?;
    let handle = std::fs::File::open(path).map_err(|_| "Не удалось открыть выбранный файл.")?;
    let mut bytes = Vec::new();
    handle.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes).map_err(|_| "Не удалось прочитать файл.")?;
    decrypt_file(&bytes, password)
}
pub fn export_file(path: &Path, profile: &DeviceProfile, password: &str) -> Result<(), String> {
    local_file(path)?;
    let bytes = encrypt_file(profile, password)?;
    // The UI's save dialog obtains explicit confirmation before replacement.
    let mut token = [0; 12];
    getrandom::fill(&mut token).map_err(|_| "Не удалось подготовить временный файл.")?;
    let draft = path.with_extension(format!(
        "zzzfp-{:x}.new",
        u128::from_le_bytes({
            let mut v = [0; 16];
            v[..12].copy_from_slice(&token);
            v
        })
    ));
    let mut out = std::fs::File::create_new(&draft).map_err(|_| "Нет доступа к папке.")?;
    let result = out.write_all(&bytes).and_then(|_| out.sync_all());
    drop(out);
    if result.and_then(|_| std::fs::rename(&draft, path)).is_err() {
        let _ = std::fs::remove_file(draft);
        return Err("Не удалось сохранить файл. Проверьте права на папку.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{Field, Mode, Rule};
    #[test]
    fn portable_authenticated_and_independent_of_local_storage() {
        let mut p = DeviceProfile::default();
        p.regions.insert("CA".into(), "fr-CA".into());
        p.rules.insert(
            Field::Zone,
            Rule { pinned: true, mode: Mode::Manual, value: "Asia/Tokyo".into(), ..Default::default() },
        );
        let password = "Тестовый пароль 123";
        let a = encrypt_file(&p, password).unwrap();
        let b = encrypt_file(&p, password).unwrap();
        assert_ne!(a, b);
        for secret in [p.name.as_str(), password, "Asia/Tokyo", "fr-CA"] {
            assert!(!a.windows(secret.len()).any(|x| x == secret.as_bytes()));
        }
        assert_eq!(decrypt_file(&a, password).unwrap(), p);
        assert!(decrypt_file(&a, "other password").is_err());
        let mut broken = a.clone();
        broken[HEADER + 4] ^= 8;
        assert!(decrypt_file(&broken, password).is_err());
        let mut future = a;
        future[6] = 11;
        assert!(decrypt_file(&future, password).unwrap_err().contains("Версия"));
        assert!(decrypt_file(&future[..2], password).is_err());
        assert!(decrypt_file(&vec![0; MAX_FILE + 1], password).is_err());
    }
    #[test]
    fn file_payload_has_a_closed_schema() {
        let p = DeviceProfile::default();
        let mut v = serde_json::to_value(Portable { format: 1, windows: Platform::WindowsNls, profile: p }).unwrap();
        for prohibited in [
            "cookies",
            "token",
            "browser_password",
            "url",
            "permissions",
            "restore",
            "owner",
            "device_id",
            "path",
            "command",
            "browser_consent",
        ] {
            v["profile"][prohibited] = true.into();
            assert!(serde_json::from_value::<Portable>(v.clone()).is_err());
            v["profile"].as_object_mut().unwrap().remove(prohibited);
        }
    }
}
