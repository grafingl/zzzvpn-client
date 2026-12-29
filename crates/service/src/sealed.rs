//! Service recovery must work during boot and from an elevated maintenance
//! process. Machine DPAPI therefore goes together with a private file ACL.
use crate::win::{check, wide};
use std::{
    fs::File,
    io,
    os::windows::io::FromRawHandle,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree},
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_LOCAL_MACHINE, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
            CryptUnprotectData,
        },
        SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL},
};
use zzzvpn_core::journal::Journal;
const MAGIC: &[u8] = b"ZZZJ\x01";
fn protect(data: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
    if data.is_empty() || data.len() > 4 << 20 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: input is live, output is exclusively allocated by DPAPI.
    unsafe {
        check(if encrypt {
            CryptProtectData(
                &input,
                null(),
                null(),
                null_mut(),
                null(),
                CRYPTPROTECT_LOCAL_MACHINE | CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null_mut(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        })?;
        let data = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = data.to_vec();
        if !encrypt {
            data.fill(0);
        }
        LocalFree(output.pbData.cast());
        Ok(copy)
    }
}
pub fn encode(v: &Journal) -> io::Result<Vec<u8>> {
    let mut buf = serde_json::to_vec(v)?;
    let result = protect(&buf, true);
    buf.fill(0);
    let mut sealed = MAGIC.to_vec();
    sealed.extend(result?);
    Ok(sealed)
}
/// Never silently discard a pending transaction from a previous installation.
/// The installer waits for the old service to finish restoring it before upgrade.
fn parse_journal(bytes: &[u8]) -> io::Result<Journal> {
    #[derive(serde::Deserialize)]
    struct Legacy {
        device: Option<serde::de::IgnoredAny>,
    }
    if serde_json::from_slice::<Legacy>(bytes)?.device.is_some() {
        return Err(io::Error::other("Сначала завершите восстановление в предыдущей версии ZZZvpn."));
    }
    Ok(serde_json::from_slice(bytes)?)
}
pub fn decode(bytes: &[u8]) -> io::Result<Journal> {
    if let Some(data) = bytes.strip_prefix(MAGIC) {
        let mut opened = protect(data, false)?;
        let result = parse_journal(&opened);
        opened.fill(0);
        return result;
    }
    // A prior interrupted 1.0 connection can leave the original journal.
    let old = parse_journal(bytes)?;
    if old.zone_owner.is_some()
        || !old.proxy_previous.is_empty()
        || old.zone_previous.is_some()
        || old.zone_planned.is_some()
        || !old.proxy_owners.is_empty()
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(old)
}
pub fn private_file(path: &Path) -> io::Result<File> {
    if zzzvpn_core::installed::plain(path)? {
        std::fs::remove_file(path)?;
    }
    let mut descriptor = null_mut();
    let acl = wide("D:P(A;;FA;;;SY)(A;;FA;;;BA)");
    // SAFETY: immutable UTF-16 buffers and descriptor outlive CreateFileW.
    unsafe {
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            acl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ))?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let h = CreateFileW(wide(path).as_ptr(), GENERIC_WRITE, 0, &sa, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, null_mut());
        let err = io::Error::last_os_error();
        LocalFree(descriptor);
        if h == INVALID_HANDLE_VALUE {
            return Err(err);
        }
        Ok(File::from_raw_handle(h))
    }
}
#[test]
fn encrypted_recovery_bytes_reject_tampering_and_plaintext_profiles() {
    use zzzvpn_core::journal::Owner;
    let j = Journal {
        zone_owner: Some(Owner { sid: "dummy-local-recovery-test".into(), session: 3 }),
        ..Default::default()
    };
    let mut packet = encode(&j).unwrap();
    assert!(!packet.windows(5).any(|s| s == b"dummy"));
    assert_eq!(decode(&packet).unwrap(), j);
    assert!(decode(&serde_json::to_vec(&j).unwrap()).is_err());
    let last = packet.len() - 1;
    packet[last] ^= 1;
    assert!(decode(&packet).is_err());
}

#[test]
fn pending_legacy_recovery_is_never_discarded() {
    let mut json = serde_json::to_value(Journal::default()).unwrap();
    json["device"] = serde_json::Value::Null;
    assert_eq!(parse_journal(&serde_json::to_vec(&json).unwrap()).unwrap(), Journal::default());
    json["device"] = serde_json::json!({"pending":true});
    assert!(parse_journal(&serde_json::to_vec(&json).unwrap()).is_err());
}
