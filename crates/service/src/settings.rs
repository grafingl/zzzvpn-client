//! Изменение системных настроек с гарантированным возвратом.
//!
//! Исходное значение попадает в журнал на диске раньше, чем настройка меняется.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::PathBuf;

use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use zzzvpn_core::journal::{Journal, SavedProxy};

use crate::agent;
use crate::session::UserSession;
use crate::{auto_timezone, timezone, win};

/// Раздел реестра с поясом. Вместе с ним на диск попадает и тип запуска служб.
const TIMEZONE_KEY: &str = r"SYSTEM\CurrentControlSet\Control\TimeZoneInformation";

pub struct Settings {
    journal: Journal,
    file: PathBuf,
}

impl Settings {
    pub fn load() -> io::Result<Self> {
        let folder = win::install_dir()?.join("data");
        fs::create_dir_all(&folder)?;
        Self::from_folder(&folder)
    }
    pub fn from_folder(folder: &std::path::Path) -> io::Result<Self> {
        let file = folder.join("restore.json");
        zzzvpn_core::installed::plain(&file)?;
        zzzvpn_core::installed::plain(&file.with_extension("new"))?;
        let journal = match fs::read(&file) {
            Ok(saved) => serde_json::from_slice(&saved)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Journal::default(),
            Err(e) => return Err(e),
        };
        Ok(Self { journal, file })
    }

    pub fn needs_restore(&self) -> bool {
        !self.journal.is_empty()
    }

    pub fn home_zone(&self) -> io::Result<zzzvpn_core::journal::SavedTimezone> {
        self.journal.timezone.clone().map_or_else(timezone::save, Ok)
    }
    pub fn zone_pending(&self) -> bool {
        self.journal.timezone.is_some() || self.journal.auto_timezone.is_some()
    }

    pub fn set_timezone(&mut self, name: &str, home: &zzzvpn_core::journal::SavedTimezone) -> io::Result<()> {
        if self.journal.timezone.is_none() && timezone::save()?.key != home.key {
            return Err(io::Error::other("Исходный пояс изменился"));
        }
        self.remember(Journal {
            timezone: Some(home.clone()),
            auto_timezone: auto_timezone::enabled_start_type()?,
            ..Default::default()
        })?;
        if self.journal.auto_timezone.is_some() {
            auto_timezone::disable()?;
        }
        timezone::set(name)?;
        flush_timezone()?;
        if timezone::current().name != name || auto_timezone::enabled_start_type()?.is_some() {
            return Err(io::Error::other("Часовой пояс не подтверждён"));
        }
        announce_timezone();
        Ok(())
    }

    /// Направляет программы текущего пользователя на локальный порт ядра.
    pub fn set_proxy(&mut self, port: u16, lan: bool) -> io::Result<()> {
        let session = UserSession::active()?;
        self.remember(Journal {
            proxies: vec![SavedProxy { user: session.user.clone(), settings: session.read_proxy()? }],
            ..Default::default()
        })?;
        session.write_proxy(&agent::local_proxy(port, lan))
    }

    /// Возвращает всё, что записано в журнале. Что вернуть пока нельзя — например, прокси
    /// пользователя, который ещё не вошёл в Windows, — остаётся до следующей попытки.
    pub fn restore(&mut self) {
        self.restore_timezone();
        self.restore_proxies();
    }

    pub fn restore_timezone(&mut self) {
        if self.journal.timezone.is_none() && self.journal.auto_timezone.is_none() {
            return;
        }
        if let Some(saved) = &self.journal.timezone
            && timezone::restore(saved).and_then(|()| flush_timezone()).is_ok()
        {
            self.journal.timezone = None;
            announce_timezone();
        }
        // Только после самого пояса: иначе Windows могла бы сменить его ещё раз.
        if let Some(start_type) = self.journal.auto_timezone
            && self.journal.timezone.is_none()
            && auto_timezone::set_start_type(start_type).and_then(|()| flush_timezone()).is_ok()
            && auto_timezone::enabled_start_type().ok() == Some(Some(start_type))
        {
            self.journal.auto_timezone = None;
        }
        // Если записать не удалось, прежний журнал приведёт к повторному возврату тех же значений.
        _ = self.write();
    }

    pub fn restore_proxies(&mut self) {
        if self.journal.proxies.is_empty() {
            return;
        }
        let sessions = UserSession::all().unwrap_or_default();
        self.journal.proxies.retain(|saved| {
            !sessions.iter().any(|session| {
                session.user == saved.user
                    && session.write_proxy(&saved.settings).is_ok()
                    && session.read_proxy().is_ok_and(|reported| reported == saved.settings)
            })
        });
        _ = self.write();
    }

    /// An elevated recovery process is not LocalSystem. WTSQueryUserToken
    /// can fail there. Restore HKCU only when its SID matches the journal.
    pub fn recover_current_user(&mut self) -> io::Result<()> {
        use std::{
            os::windows::io::{FromRawHandle, OwnedHandle},
            ptr::null_mut,
        };
        use windows_sys::Win32::{
            Security::TOKEN_QUERY,
            System::Threading::{GetCurrentProcess, OpenProcessToken},
        };
        if self.journal.proxies.is_empty() {
            return Ok(());
        }
        let mut token = null_mut();
        let token = unsafe {
            win::check(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token))?;
            OwnedHandle::from_raw_handle(token)
        };
        let sid = crate::session::token_user(&token)?;
        if let Some(index) = self.journal.proxies.iter().position(|saved| saved.user == sid) {
            agent::write_proxy(&self.journal.proxies[index].settings)?;
            if agent::read_proxy()? != self.journal.proxies[index].settings {
                return Err(io::Error::other("Windows не подтвердила параметры прокси"));
            }
            self.journal.proxies.remove(index);
            self.write()?;
        }
        Ok(())
    }

    fn remember(&mut self, current: Journal) -> io::Result<()> {
        let mut journal = self.journal.clone();
        journal.remember(current);
        if journal != self.journal {
            let previous = std::mem::replace(&mut self.journal, journal);
            if let Err(error) = self.write() {
                self.journal = previous;
                return Err(error);
            }
        }
        Ok(())
    }

    /// Запись через временный файл: внезапное выключение не оставит журнал повреждённым.
    fn write(&self) -> io::Result<()> {
        if self.journal.is_empty() {
            return match fs::remove_file(&self.file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        let draft = self.file.with_extension("new");
        let mut file = File::create(&draft)?;
        file.write_all(&serde_json::to_vec(&self.journal)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&draft, &self.file)
    }
}

fn flush_timezone() -> io::Result<()> {
    win::flush_registry(HKEY_LOCAL_MACHINE, TIMEZONE_KEY)
}

fn announce_timezone() {
    for session in UserSession::all().unwrap_or_default() {
        _ = session.announce_timezone();
    }
}
