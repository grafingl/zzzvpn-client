//! Optional, per-user enterprise settings. No browser profile files, cookies,
//! site permissions, extensions, hardware identifiers or third-party code.
use crate::{
    international::Inspect,
    win::{check_code, from_wide, wide},
};
use std::{
    io,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::*,
};
use zzzvpn_core::device::{
    Field, Mode,
    journal::{Key, Observation, Write},
    report::{Engine, Issue, ResultCode},
};
const EDGE: &str = r"SOFTWARE\Policies\Microsoft\Edge";
const CHROME: &str = r"SOFTWARE\Policies\Google\Chrome";
const FOX: &str = r"SOFTWARE\Policies\Mozilla\Firefox";
const FOREIGN: &str = "external";
const RTC_JSON: &str = r#"[{"handling":"disable_non_proxied_udp","url":"*"}]"#;
const RTC: &str = "disable_non_proxied_udp";
const FX_RTC: u8 = 1;
const FX_GL: u8 = 2;
const FX_GPU: u8 = 4;
const FX_MEDIA: u8 = 8;
fn location(k: Key) -> (&'static str, &'static str) {
    match k {
        Key::ChromeRtc => (CHROME, "WebRtcIPHandling"),
        Key::EdgeRtc => (EDGE, "WebRtcIPHandlingUrl"),
        Key::EdgeRtcLegacy => (EDGE, "WebRtcLocalhostIpHandling"),
        Key::EdgeGl => (EDGE, "Disable3DAPIs"),
        Key::ChromeGl => (CHROME, "Disable3DAPIs"),
        Key::FirefoxPrefs => (FOX, "Preferences"),
        _ => unreachable!(),
    }
}
fn firefox(flags: u8) -> String {
    let mut prefs = serde_json::Map::new();
    for (flag, key, value) in [
        (FX_RTC, "media.peerconnection.enabled", false),
        (FX_GL, "webgl.disabled", true),
        (FX_GPU, "dom.webgpu.enabled", false),
        (FX_MEDIA, "media.devices.enumerate.legacy.enabled", false),
    ] {
        if flags & flag != 0 {
            prefs.insert(key.into(), serde_json::json!({"Value":value,"Status":"locked"}));
        }
    }
    serde_json::Value::Object(prefs).to_string()
}
fn bytes(s: &str, multi: bool) -> Vec<u8> {
    let mut units = wide(s);
    if multi {
        units.push(0)
    }
    units.into_iter().flat_map(u16::to_le_bytes).collect()
}
fn allowed(key: Key, value: &str) -> Option<(u32, Vec<u8>)> {
    match (key, value) {
        (Key::EdgeGl | Key::ChromeGl, "off") => Some((REG_DWORD, 1u32.to_le_bytes().to_vec())),
        (Key::EdgeRtc, "protected") => Some((REG_SZ, bytes(RTC_JSON, false))),
        (Key::ChromeRtc | Key::EdgeRtcLegacy, "protected") => Some((REG_SZ, bytes(RTC, false))),
        (Key::FirefoxPrefs, flags) => {
            let flags = flags.parse::<u8>().ok().filter(|n| (1..=15).contains(n))?;
            Some((REG_MULTI_SZ, bytes(&firefox(flags), true)))
        }
        _ => None,
    }
}
fn read(root: HKEY, path: &str, name: &str) -> io::Result<Option<(u32, Vec<u8>)>> {
    let (mut kind, mut size) = (0u32, 8192u32);
    let mut bytes = vec![0u8; size as usize];
    let rc = unsafe {
        RegGetValueW(
            root,
            wide(path).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_ANY | RRF_NOEXPAND,
            &mut kind,
            bytes.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if matches!(rc, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        return Ok(None);
    }
    check_code(rc)?;
    bytes.truncate(size as usize);
    Ok(Some((kind, bytes)))
}
fn installed(path: &str, name: &str) -> Option<String> {
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        if let Ok(Some((REG_SZ, data))) = read(root, path, name) {
            let text = from_wide(&data.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect::<Vec<_>>());
            let version = text.chars().take_while(|c| c.is_ascii_digit() || *c == '.').take(32).collect::<String>();
            if version.split('.').next().is_some_and(|s| s.parse::<u16>().is_ok()) {
                return Some(version);
            }
        }
    }
    None
}
fn current(key: Key) -> io::Result<String> {
    let (path, name) = location(key);
    let Some(value) = read(HKEY_CURRENT_USER, path, name)? else { return Ok(String::new()) };
    let names = ["off", "protected", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15"];
    Ok(names.into_iter().find(|&v| allowed(key, v).as_ref() == Some(&value)).unwrap_or(FOREIGN).to_owned())
}
fn other_policy(k: Key) -> bool {
    let (path, name) = location(k);
    if !matches!(read(HKEY_LOCAL_MACHINE, path, name), Ok(None)) {
        return true;
    }
    let alt = match k {
        Key::ChromeRtc | Key::EdgeRtcLegacy => "WebRtcIPHandlingUrl",
        Key::EdgeRtc => "WebRtcLocalhostIpHandling",
        _ => return false,
    };
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].into_iter().any(|root| !matches!(read(root, path, alt), Ok(None)))
}
fn access(path: &str) -> bool {
    let mut part = path;
    let mut required = KEY_SET_VALUE;
    loop {
        let mut h = null_mut();
        let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide(part).as_ptr(), 0, required, &mut h) };
        if rc == ERROR_SUCCESS {
            unsafe { RegCloseKey(h) };
            return true;
        }
        if !matches!(rc, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            return false;
        }
        let Some((parent, _)) = part.rsplit_once('\\') else { return false };
        part = parent;
        required = KEY_CREATE_SUB_KEY;
    }
}
fn propose(obs: &mut Observation, input: &Inspect, k: Key, value: &str) -> bool {
    let Some(active) = obs.values.get(&k) else { return false };
    if active == FOREIGN
        || (!active.is_empty() && !input.owned.contains(&k))
        || other_policy(k)
        || !access(location(k).0)
    {
        return false;
    }
    obs.desired.insert(k, value.into());
    true
}
fn engine(obs: &mut Observation, app: &str, version: &Option<String>, note: String) {
    obs.engines.push(Engine {
        app: app.into(),
        version: version.clone().unwrap_or_else(|| "версия не определена".into()),
        note,
    });
}
fn major(version: &Option<String>) -> u16 {
    version.as_ref().and_then(|v| v.split('.').next()?.parse().ok()).unwrap_or_default()
}
pub fn inspect(input: &Inspect, obs: &mut Observation) {
    for k in Key::BROWSER {
        if let Ok(v) = current(k) {
            obs.values.insert(k, v);
        }
    }
    let plan = &input.plan;
    if !plan.browser_consent {
        return;
    }
    let edge = installed(r"SOFTWARE\Microsoft\Edge\BLBeacon", "version");
    let chrome = installed(r"SOFTWARE\Google\Chrome\BLBeacon", "version");
    let fox = installed(r"SOFTWARE\Mozilla\Mozilla Firefox", "CurrentVersion");
    let mut affected = std::collections::BTreeSet::new();
    for (app, version, rtc, gl, minimum) in [
        (
            "Microsoft Edge",
            &edge,
            if major(&edge) >= 135 { Key::EdgeRtc } else { Key::EdgeRtcLegacy },
            Key::EdgeGl,
            plan.requirements.edge,
        ),
        ("Google Chrome", &chrome, Key::ChromeRtc, Key::ChromeGl, plan.requirements.chrome),
    ] {
        let n = major(version);
        let mut notes = Vec::new();
        if n < minimum || n == 0 {
            engine(obs, app, version, "Нет подтверждённой совместимой версии. Политики не менялись.".into());
            continue;
        }
        if plan.rtc == Mode::Tunnel && plan.network.strict() && n >= if rtc == Key::ChromeRtc { 91 } else { 77 } {
            if propose(obs, input, rtc, "protected") {
                notes.push("Ограничение UDP вне прокси. Маршрут звонка не проверен");
                affected.insert(Field::Rtc);
            } else {
                notes.push("WebRTC задаётся извне или недоступен");
            }
        } else if plan.rtc == Mode::Block {
            notes.push("Полное отключение WebRTC этой политикой невозможно");
        }
        if plan.block_gl && n >= 77 {
            if propose(obs, input, gl, "off") {
                notes.push("Запрошено отключение WebGL 1 и 2");
                affected.extend([Field::WebGl, Field::WebGl2]);
            } else {
                notes.push("Политика WebGL недоступна");
            }
        }
        if plan.block_gpu {
            notes.push("Раздельное отключение WebGPU не подтверждено");
        }
        if rtc == Key::EdgeRtcLegacy && obs.desired.contains_key(&rtc) {
            notes.push("Перезапустите Edge вручную");
        }
        if notes.is_empty() {
            notes.push("Изменения не запрошены или несовместимы");
        }
        engine(obs, app, version, notes.join(". "));
    }
    let fx = major(&fox);
    let mut flags = 0;
    if fx >= 141.max(plan.requirements.firefox) {
        if plan.rtc == Mode::Block {
            flags |= FX_RTC;
        }
        if plan.block_gl {
            flags |= FX_GL;
        }
        if plan.block_gpu {
            flags |= FX_GPU;
        }
        if plan.limit_media {
            flags |= FX_MEDIA;
        }
    }
    let firefox_note = if flags == 0 {
        "Нет поддержанной комбинации. Прежние предпочтения сохранены."
    } else if propose(obs, input, Key::FirefoxPrefs, &flags.to_string()) {
        if flags & FX_RTC != 0 {
            affected.insert(Field::Rtc);
        }
        if flags & FX_GL != 0 {
            affected.extend([Field::WebGl, Field::WebGl2]);
        }
        if flags & FX_GPU != 0 {
            affected.insert(Field::WebGpu);
        }
        if flags & FX_MEDIA != 0 {
            affected.extend([Field::Microphone, Field::Camera]);
        }
        "Политика Preferences читается при запуске. Перезапустите Firefox вручную после применения и возврата."
    } else {
        "Существующие правила Firefox оставлены как есть или нет доступа."
    };
    engine(obs, "Firefox", &fox, firefox_note.into());
    for name in ["Приложения со звонками", "Встроенные веб-компоненты"] {
        engine(
            obs,
            name,
            &None,
            "Наследование политик браузеров не предполагается. Проверьте в конкретном приложении.".into(),
        )
    }
    for f in affected {
        let note = match f {
            Field::Rtc if plan.rtc == Mode::Block => {
                "Отключение запрошено только для Firefox. Остальные программы могут проводить звонки."
            }
            Field::Rtc => {
                "Маршрут ограничен TUN и Kill Switch. Политика в поддержанном браузере не доказывает путь звонка. Проверьте ICE."
            }
            Field::Microphone | Field::Camera => {
                "Firefox · ограничение преждевременной выдачи меток. Разрешения и выбор устройства не менялись."
            }
            Field::WebGpu => "Отключение запрошено только для Firefox. Проверьте адаптер после перезапуска.",
            _ => "Проверьте WebGL в приложении. Наличие политики не доказывает, что движок уже применил её.",
        };
        obs.issues.insert(f, Issue::new(ResultCode::Partial, note));
    }
}
pub fn compare(w: &Write) -> io::Result<()> {
    if !Key::BROWSER.contains(&w.key)
        || w.expected == FOREIGN
        || current(w.key)? != w.expected
        || !w.new_value.is_empty() && (allowed(w.key, &w.new_value).is_none() || other_policy(w.key))
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}
pub fn apply(w: &Write) -> io::Result<()> {
    compare(w)?;
    let (path, name) = location(w.key);
    let mut key = null_mut();
    let value = if w.new_value.is_empty() {
        None
    } else {
        Some(allowed(w.key, &w.new_value).ok_or(io::ErrorKind::InvalidInput)?)
    };
    // Only the fixed, current-user policy value is modified. Never touch
    // site permissions, pref files or an administrator's machine policy.
    unsafe {
        if value.is_some() {
            check_code(RegCreateKeyExW(
                HKEY_CURRENT_USER,
                wide(path).as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                null(),
                &mut key,
                null_mut(),
            ))?;
        } else {
            check_code(RegOpenKeyExW(HKEY_CURRENT_USER, wide(path).as_ptr(), 0, KEY_SET_VALUE, &mut key))?;
        }
        let status = if let Some((kind, bytes)) = value {
            RegSetValueExW(key, wide(name).as_ptr(), 0, kind, bytes.as_ptr(), bytes.len() as u32)
        } else {
            RegDeleteValueW(key, wide(name).as_ptr())
        };
        if status == ERROR_SUCCESS {
            RegFlushKey(key);
        }
        RegCloseKey(key);
        check_code(status)
    }
}
#[test]
fn no_raw_preferences_or_sites_from_a_profile() {
    assert!(allowed(Key::FirefoxPrefs, "arbitrary").is_none());
    assert!(allowed(Key::ChromeGl, "on").is_none());
    for n in 1..=15 {
        let body = firefox(n);
        assert!(body.len() < 1024 && !body.contains("permission") && !body.contains("cookie"));
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v.get("media.peerconnection.enabled").is_some(), n & FX_RTC != 0);
        assert_eq!(v.get("webgl.disabled").is_some(), n & FX_GL != 0);
    }
}
