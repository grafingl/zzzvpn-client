//! Windows file selection and local server imports. Only explicitly chosen
//! files reach the controller. No config body or path is sent to a provider.
use crate::{
    audio::Cue,
    controller::Action,
    window::{Page, Popup, Window},
};
use eframe::egui::Context;
use std::{
    ffi::OsString,
    fs::File,
    io::Read,
    os::windows::ffi::OsStringExt,
    path::{Component, Path, PathBuf, Prefix},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::Controls::Dialogs::{
        CommDlgExtendedError, GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_DONTADDTORECENT, OFN_EXPLORER,
        OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    },
};
use zeroize::Zeroizing;
use zzzvpn_core::{import::Import, routing, wireguard};

const LOCAL: &str = "Выберите локальный файл.";
const FILE_ERROR: &str = "Не удалось прочитать файл конфигурации.";
const INVALID_TEXT: &str = "Нужен текстовый файл UTF-8 или UTF-16 с отметкой кодировки.";
const CONFIG_FILTER: &str = "WireGuard / AmneziaWG\0*.conf;*.wg;*.awg;*.txt\0Все файлы\0*.*\0\0";
const ROUTE_FILTER: &str = "Профили маршрутизации\0*.json;*.deeplink;*.txt\0Все файлы\0*.*\0\0";

fn local(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        && path.components().skip(1).all(|c| match c {
            Component::Normal(s) => !s.to_string_lossy().contains(':'),
            Component::RootDir => true,
            _ => false,
        })
}

// OPENFILENAME returns either one absolute path, or a directory and file names.
fn selection(buf: &[u16]) -> Result<Vec<PathBuf>, String> {
    let mut parts = buf.split(|&v| v == 0).take_while(|s| !s.is_empty()).map(OsString::from_wide);
    let base = PathBuf::from(parts.next().ok_or(LOCAL)?);
    if !local(&base) {
        return Err(LOCAL.into());
    }
    let mut paths = Vec::new();
    for file in parts {
        if Path::new(&file).file_name() != Some(file.as_os_str()) {
            return Err(LOCAL.into());
        }
        let path = base.join(file);
        if !local(&path) {
            return Err(LOCAL.into());
        }
        paths.push(path);
    }
    if paths.is_empty() {
        paths.push(base);
    }
    Ok(paths)
}

fn choose(owner: HWND, filter: &str, multiple: bool) -> Result<Vec<PathBuf>, String> {
    let mut buf = vec![0u16; 32768];
    let filters: Vec<u16> = filter.encode_utf16().collect();
    let mut dlg = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFile: buf.as_mut_ptr(),
        nMaxFile: buf.len() as u32,
        lpstrFilter: filters.as_ptr(),
        Flags: OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_EXPLORER
            | if multiple { OFN_ALLOWMULTISELECT } else { 0 },
        ..Default::default()
    };
    // SAFETY: both UTF-16 buffers live for the complete synchronous dialog.
    if unsafe { GetOpenFileNameW(&mut dlg) } == 0 {
        // SAFETY: queried on the same thread immediately after the dialog closed.
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(Vec::new())
        } else {
            Err("Не удалось выбрать файлы. Попробуйте выбрать один файл.".into())
        };
    }
    selection(&buf)
}

pub(crate) fn executable(path: &Path) -> Result<routing::Executable, String> {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows_sys::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE};
    fn validate(raw: &str) -> Result<routing::Executable, String> {
        let exe = routing::Executable::try_from(raw.to_owned())?;
        let root = [raw.as_bytes()[0] as u16, b':' as u16, b'\\' as u16, 0];
        // SAFETY: root holds a validated DOS drive root with a trailing NUL.
        if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK) {
            return Err(LOCAL.into());
        }
        Ok(exe)
    }
    validate(path.to_str().ok_or(LOCAL)?)?;
    // Resolve shortcuts/junctions in the interactive account. The service
    // receives a path matcher, never opens or executes a user-supplied file.
    let target = path.canonicalize().map_err(|_| "Файл EXE недоступен. Выберите его заново.")?;
    let raw = target.to_str().ok_or(LOCAL)?;
    let exe = validate(raw.strip_prefix(r"\\?\").unwrap_or(raw))?;
    if !target.is_file() {
        return Err("Выберите исполняемый файл программы.".into());
    }
    Ok(exe)
}

pub(crate) fn select_executables(owner: HWND) -> Result<Vec<routing::Executable>, String> {
    choose(owner, "Программы Windows (*.exe)\0*.exe\0\0", true)?.iter().map(|p| executable(p)).collect()
}

pub(crate) fn select_route() -> Result<Option<String>, String> {
    choose(std::ptr::null_mut(), ROUTE_FILTER, false)?.first().map(|p| routing::from_file(p)).transpose()
}

fn decode(bytes: &[u8]) -> Result<Zeroizing<String>, &'static str> {
    let le = bytes.starts_with(&[0xff, 0xfe]);
    if le || bytes.starts_with(&[0xfe, 0xff]) {
        let (words, tail) = bytes[2..].as_chunks::<2>();
        if !tail.is_empty() {
            return Err(INVALID_TEXT);
        }
        let words = words.iter().map(|pair| if le { u16::from_le_bytes(*pair) } else { u16::from_be_bytes(*pair) });
        let mut decoded = Zeroizing::new(String::new());
        for ch in char::decode_utf16(words) {
            decoded.push(ch.map_err(|_| INVALID_TEXT)?);
        }
        Ok(decoded)
    } else {
        Ok(Zeroizing::new(std::str::from_utf8(bytes).map_err(|_| INVALID_TEXT)?.to_owned()))
    }
}

fn read_profile(path: &Path) -> Result<Vec<zzzvpn_core::server::Server>, String> {
    if !local(path) {
        return Err(LOCAL.into());
    }
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or_default();
    if !["conf", "wg", "awg", "txt"].iter().any(|e| ext.eq_ignore_ascii_case(e)) {
        return Err("Выберите .conf, .wg, .awg или .txt с настройками WireGuard или AmneziaWG.".into());
    }
    if !path.is_file() {
        return Err(FILE_ERROR.into());
    }
    let mut bytes = Zeroizing::new(Vec::new());
    File::open(path)
        .map_err(|_| FILE_ERROR)?
        .take(wireguard::MAX_DOCUMENT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FILE_ERROR)?;
    if bytes.len() > wireguard::MAX_DOCUMENT {
        return Err("Конфигурация больше 256 КБ.".into());
    }
    let body = decode(&bytes)?;
    wireguard::parse(&body, path.file_stem().and_then(|s| s.to_str())).map_err(|e| e.to_string())
}

pub(crate) fn read_files(paths: &[PathBuf]) -> Result<Import, String> {
    if !(1..=32).contains(&paths.len()) {
        return Err("Выберите от 1 до 32 конфигураций за один раз.".into());
    }
    let mut import = Import::default();
    for (n, path) in paths.iter().enumerate() {
        let rows = read_profile(path)
            .map_err(|message| if paths.len() == 1 { message } else { format!("Файл №{}. {message}", n + 1) })?;
        import.servers.extend(rows);
    }
    Ok(import)
}

impl Window {
    pub(crate) fn begin_import(&mut self) -> u64 {
        self.import_id = self.import_id.wrapping_add(1);
        self.import_error = None;
        self.pending_import = Some(self.import_id);
        self.show_link = false;
        self.import_id
    }

    /// Collect drops once, including when egui repeats a layout pass.
    pub(crate) fn config_files(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let browse = std::mem::take(&mut self.browse_configs);
        let dropped = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
        if (!browse && dropped.is_empty()) || self.pending_import.is_some() {
            return;
        }
        if !matches!(self.popup, None | Some(Popup::Import | Popup::Quick | Popup::Pick(_))) {
            self.notify("Закройте диалог перед добавлением конфигурации.", true);
            return;
        }
        let chosen = if browse {
            choose(crate::physics::handle(frame).unwrap_or_default(), CONFIG_FILTER, true)
        } else {
            Ok(dropped.into_iter().map(|item| item.path().to_owned()).collect())
        };
        if matches!(&chosen, Ok(files) if files.is_empty()) {
            return;
        }
        if self.popup.is_none() {
            self.navigate(Page::Servers);
        }
        if self.popup != Some(Popup::Import) {
            self.open(Popup::Import);
        }
        self.file_import = true;
        self.show_link = false;
        match chosen {
            Ok(files) => {
                let ticket = self.begin_import();
                self.send(Action::AddConfigs(files, ticket));
            }
            Err(message) => {
                self.import_error = Some(message);
                self.audio.play(Cue::Error);
            }
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    const CONF: &str = include_str!("../../core/tests/fixtures/wireguard.conf");
    const AMNEZIA: &str = include_str!("../../core/tests/fixtures/amneziawg.conf");

    #[test]
    fn application_selection_accepts_a_real_local_file_without_launching_it() {
        let own = std::env::current_exe().unwrap();
        let exe = executable(&own).unwrap();
        assert_eq!(exe.name(), own.file_name().unwrap().to_str().unwrap());
        for path in [r"relative.exe", r"C:\a\..\b.exe", r"\\example.invalid\test\a.exe", r"C:\a.conf"] {
            assert!(executable(Path::new(path)).is_err());
        }
        let paths = selection(&"C:\\Игры\0Game.exe\0Launcher.exe\0\0".encode_utf16().collect::<Vec<_>>()).unwrap();
        assert_eq!(paths, [PathBuf::from(r"C:\Игры\Game.exe"), PathBuf::from(r"C:\Игры\Launcher.exe")]);
    }
    #[test]
    fn splits_native_selection_and_rejects_non_local_or_ambiguous_names() {
        let selection_buf = |s: &str| selection(&s.encode_utf16().collect::<Vec<_>>());
        let single = selection_buf("C:\\Тест\\узел.conf\0\0").unwrap();
        assert_eq!(single, [PathBuf::from(r"C:\Тест\узел.conf")]);
        let several = selection_buf("D:\\VPN\0Sweden.conf\0Берлин.awg\0\0").unwrap();
        assert_eq!(several, [PathBuf::from(r"D:\VPN\Sweden.conf"), PathBuf::from(r"D:\VPN\Берлин.awg")]);
        for bad in [
            "\\\\nas\\remote\\x.conf\0",
            "folder\\x.conf\0",
            "D:\\vpn\0..\\x.conf\0",
            "D:\\vpn\0D:\\other.conf\0",
            "D:\\vpn\\x:extra.conf\0",
        ] {
            assert!(selection_buf(bad).is_err());
        }
    }

    #[test]
    fn text_decoding_and_file_batch_are_all_or_nothing() {
        let dir = std::env::temp_dir().join(format!(
            "zzzvpn-import-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let wg = dir.join("Гётеборг.CONF");
        let awg = dir.join("Берлин.awg");
        let bad = dir.join("invalid.wg");
        fs::write(&wg, format!("\u{feff}{}", CONF.replace('\n', "\r\n"))).unwrap();
        let utf16: Vec<_> = std::iter::once(0xfeff).chain(AMNEZIA.encode_utf16()).flat_map(u16::to_le_bytes).collect();
        fs::write(&awg, utf16).unwrap();
        fs::write(&bad, "[Interface]\nPrivateKey = not-a-real-key\n[Peer]\nEndpoint = example.invalid:1").unwrap();
        let batch = read_files(&[wg.clone(), awg.clone()]).unwrap();
        assert!(batch.subscriptions.is_empty());
        assert_eq!(batch.servers.len(), 2);
        assert_eq!(batch.servers[0].name(), "Гётеборг");
        assert_eq!(batch.servers[1].name(), "Берлин");
        assert_eq!(batch.servers[1].details().protocol, "AmneziaWG");
        let err = read_files(&[wg.clone(), bad.clone()]).unwrap_err();
        assert!(err.contains("№2") && !err.contains("not-a-real-key") && !err.contains("invalid.wg"));
        fs::write(&bad, vec![b' '; wireguard::MAX_DOCUMENT + 1]).unwrap();
        assert!(read_files(std::slice::from_ref(&bad)).unwrap_err().contains("256"));
        assert!(decode(&[0xfe, 0xff, 1]).is_err());
        assert!(decode(&[0xff, 0xff, 0xff]).is_err());
        assert_eq!(&**decode(&[0xfe, 0xff, 0, 65]).unwrap(), "A");
        for file in [wg, awg, bad] {
            fs::remove_file(file).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }
}
