//! Изменение системных настроек с гарантированным возвратом.
//!
//! Исходное значение попадает в журнал на диске раньше, чем настройка меняется.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::PathBuf;

use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use zonevpn_core::journal::{Journal, SavedProxy};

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
        let file = folder.join("restore.json");
        let journal = match fs::read(&file) {
            Ok(saved) => serde_json::from_slice(&saved).unwrap_or_default(),
            Err(_) => Journal::default(),
        };
        Ok(Self { journal, file })
    }

    pub fn needs_restore(&self) -> bool {
        !self.journal.is_empty()
    }

    pub fn set_timezone(&mut self, name: &str) -> io::Result<()> {
        self.remember(Journal {
            timezone: Some(timezone::save()?),
            auto_timezone: auto_timezone::enabled_start_type()?,
            ..Default::default()
        })?;
        if self.journal.auto_timezone.is_some() {
            auto_timezone::disable()?;
        }
        timezone::set(name)?;
        announce_timezone();
        Ok(())
    }

    /// Направляет программы текущего пользователя на локальный порт ядра.
    pub fn set_proxy(&mut self, port: u16) -> io::Result<()> {
        let session = UserSession::active()?;
        self.remember(Journal {
            proxies: vec![SavedProxy { user: session.user.clone(), settings: session.read_proxy()? }],
            ..Default::default()
        })?;
        session.write_proxy(&agent::local_proxy(port))
    }

    /// Возвращает всё, что записано в журнале. Что вернуть пока нельзя — например, прокси
    /// пользователя, который ещё не вошёл в Windows, — остаётся до следующей попытки.
    pub fn restore(&mut self) {
        self.restore_proxies();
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
            !sessions.iter().any(|session| session.user == saved.user && session.write_proxy(&saved.settings).is_ok())
        });
        _ = self.write();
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
