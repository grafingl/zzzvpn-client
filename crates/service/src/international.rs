//! This module runs in the authenticated user's agent, never in the
//! service's own HKCU. Only documented NLS settings may be written.
use crate::{
    browser_policy, languages,
    win::{check, from_wide, wide},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, io, ptr::null};
use windows_sys::Win32::{
    Foundation::LPARAM,
    Globalization::*,
    UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE},
};
use zzzvpn_core::device::{
    Field,
    journal::{Key, Observation, Write},
    report::{Issue, Plan, ResultCode},
};
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Inspect {
    pub plan: Plan,
    pub owned: BTreeSet<Key>,
}
fn code(key: Key) -> Option<u32> {
    Some(match key {
        Key::ShortDate => LOCALE_SSHORTDATE,
        Key::LongDate => LOCALE_SLONGDATE,
        Key::Time => LOCALE_STIMEFORMAT,
        Key::ShortTime => LOCALE_SSHORTTIME,
        Key::Decimal => LOCALE_SDECIMAL,
        Key::Thousands => LOCALE_STHOUSAND,
        Key::Grouping => LOCALE_SGROUPING,
        _ => return None,
    })
}
fn locale_value(key: Key, locale: Option<&str>) -> io::Result<String> {
    let mut buffer = [0u16; 256];
    // SAFETY: NLS writes at most the supplied number of UTF-16 units.
    let len = unsafe {
        if key == Key::Region {
            GetUserDefaultGeoName(buffer.as_mut_ptr(), buffer.len() as i32)
        } else {
            let tag = locale.map(wide);
            let name = tag.as_ref().map_or(null(), |t| t.as_ptr());
            let mut field = code(key).ok_or(io::ErrorKind::InvalidInput)?;
            if tag.is_some() {
                field |= LOCALE_NOUSEROVERRIDE;
            }
            GetLocaleInfoEx(name, field, buffer.as_mut_ptr(), buffer.len() as i32)
        }
    };
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(from_wide(&buffer))
}
fn supported_geo(v: &str) -> bool {
    if !zzzvpn_core::device::known_country(v) {
        return false;
    }
    let mut code = [0u16; 8];
    unsafe {
        GetGeoInfoEx(wide(v).as_ptr(), GEO_ISO2, code.as_mut_ptr(), 8) > 0 && from_wide(&code).eq_ignore_ascii_case(v)
    }
}
fn set_locale(key: Key, value: &str) -> io::Result<()> {
    if value.contains('\0') || value.encode_utf16().count() > 255 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut target = wide(value);
    // SAFETY: NLS receives a null-terminated value and only the fixed key enum.
    if key == Key::Region {
        if !(supported_geo(value) || (value.len() == 3 && value.bytes().all(|c| c.is_ascii_digit()))) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        check(unsafe { SetUserGeoName(target.as_mut_ptr()) })
    } else {
        let field = code(key).ok_or(io::ErrorKind::InvalidInput)?;
        check(unsafe { SetLocaleInfoW(LOCALE_USER_DEFAULT, field, target.as_ptr()) })
    }
}
fn notify() {
    let section = wide("intl");
    let mut result = 0;
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            section.as_ptr() as LPARAM,
            SMTO_ABORTIFHUNG,
            300,
            &mut result,
        );
    }
}
pub fn inspect(request: &Inspect) -> Observation {
    let mut obs = Observation::default();
    let plan = &request.plan;
    for key in Key::INTERNAT {
        let f = key.field();
        let Ok(current) = locale_value(key, None) else {
            obs.issues.insert(f, Issue::new(ResultCode::Denied, "Windows не вернула текущее значение."));
            continue;
        };
        obs.values.insert(key, current);
        if let Some(tag) = plan.values.get(&f) {
            let next = if key == Key::Region {
                supported_geo(tag).then(|| tag.to_owned())
            } else if zzzvpn_core::device::locale_tag(tag) && unsafe { IsValidLocaleName(wide(tag).as_ptr()) } != 0 {
                locale_value(key, Some(tag)).ok()
            } else {
                None
            };
            if let Some(value) = next {
                obs.desired.insert(key, value);
            } else {
                obs.issues.insert(
                    f,
                    Issue::new(
                        ResultCode::Unsupported,
                        "Этот региональный формат недоступен. Выберите установленный язык или оставьте как есть.",
                    ),
                );
            }
        }
    }
    // Never apply half a number/date format when one of the fields is missing.
    obs.desired.retain(|k, _| !obs.issues.contains_key(&k.field()));
    if plan.values.contains_key(&Field::Preferred)
        || plan.values.contains_key(&Field::Display)
        || request.owned.contains(&Key::Languages)
        || request.owned.contains(&Key::Display)
    {
        languages::inspect(plan, &mut obs)
    }
    if plan.browser_consent || request.owned.iter().any(|k| Key::BROWSER.contains(k)) {
        browser_policy::inspect(request, &mut obs);
    }
    if plan.want_location {
        obs.system_location = Some(crate::location_access::probe());
    }
    obs
}
pub fn adjust(writes: &[Write]) -> io::Result<()> {
    if writes.len() > 16 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut seen = BTreeSet::new();
    for w in writes {
        if !seen.insert(w.key) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if Key::INTERNAT.contains(&w.key) && locale_value(w.key, None)? != w.expected {
            return Err(io::Error::other("Значение изменено пользователем."));
        }
        if Key::BROWSER.contains(&w.key) {
            browser_policy::compare(w)?;
        }
    }
    // Language changes are skipped entirely unless the list and input
    // methods can be preserved by the Windows International module.
    languages::apply(writes)?;
    let mut touched = false;
    let result = (|| -> io::Result<()> {
        for w in writes {
            if Key::INTERNAT.contains(&w.key) {
                let current = locale_value(w.key, None)?;
                if current == w.new_value {
                    continue;
                }
                if current != w.expected {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                set_locale(w.key, &w.new_value)?;
                touched = true;
            } else if Key::BROWSER.contains(&w.key) {
                browser_policy::apply(w)?;
            }
        }
        Ok(())
    })();
    if touched || seen.contains(&Key::Languages) || seen.contains(&Key::Display) {
        notify();
    }
    result
}
#[test]
fn no_registry_or_user_supplied_locale_keys() {
    for k in Key::BROWSER {
        assert!(code(k).is_none())
    }
    assert!(code(Key::Display).is_none() && code(Key::Languages).is_none());
    assert_eq!(Key::INTERNAT.into_iter().filter(|&k| code(k).is_some()).count(), 7);
}
