//! Изменение системных настроек с гарантированным возвратом.
//!
//! Исходное значение попадает в журнал на диске раньше, чем настройка меняется.

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use zzzvpn_core::device::journal::Owner;
use zzzvpn_core::journal::{Journal, SavedProxy, SavedTimezone};

use crate::agent;
use crate::session::UserSession;
use crate::{auto_timezone, timezone, win};

/// Раздел реестра с поясом. Вместе с ним на диск попадает и тип запуска служб.
const TIMEZONE_KEY: &str = r"SYSTEM\CurrentControlSet\Control\TimeZoneInformation";

pub struct Settings {
    pub(crate) journal: Journal,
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
            Ok(saved) => crate::sealed::decode(&saved)?,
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

    pub fn zone_modified(&self, home: &SavedTimezone) -> io::Result<bool> {
        let now = timezone::save()?;
        if self.journal.timezone.is_none() {
            Ok(now.key != home.key || now.dynamic_daylight_disabled != home.dynamic_daylight_disabled)
        } else {
            Ok(!self.journal.owns_zone(&now) || auto_timezone::enabled_start_type()?.is_some())
        }
    }

    pub fn set_timezone(
        &mut self,
        actor: &Owner,
        name: &str,
        home: &SavedTimezone,
    ) -> io::Result<Option<zzzvpn_core::timezone::CurrentZone>> {
        timezone::find(name)?;
        if self.zone_modified(home)? {
            return Err(io::Error::other("Исходный пояс изменился"));
        }
        let session = UserSession::matching(actor, false)?;
        let current = timezone::save()?;
        let auto = auto_timezone::enabled_start_type()?;
        if self.journal.zone_planned.as_deref() == Some(name)
            && self.journal.zone_previous.is_none()
            && current.key == name
            && !current.dynamic_daylight_disabled
            && auto.is_none()
        {
            return Ok(session.read_zone().ok());
        }
        let mut next = self.journal.clone();
        let clock = if next.timezone.is_none() { session.clock_preferences().ok() } else { None };
        next.remember(Journal { clock, timezone: Some(home.clone()), auto_timezone: auto, ..Default::default() });
        next.zone_owner = Some(actor.clone());
        next.zone_previous = Some(current.clone());
        next.zone_planned = Some(name.into());
        self.commit(next)?;
        if timezone::save()? != current || auto_timezone::enabled_start_type()? != auto {
            return Err(io::Error::other("Часовой пояс изменён вручную"));
        }
        if auto.is_some() {
            auto_timezone::disable()?;
        }
        timezone::set(name)?;
        flush_timezone()?;
        let checked = timezone::save()?;
        if checked.key != name || checked.dynamic_daylight_disabled || auto_timezone::enabled_start_type()?.is_some() {
            return Err(io::Error::other("Часовой пояс не подтверждён"));
        }
        let mut next = self.journal.clone();
        next.zone_previous = None;
        self.commit(next)?;
        Ok(announce_timezone(Some(actor)))
    }

    /// Keep a second write-ahead target when a switch uses a different proxy port.
    pub fn set_proxy(&mut self, actor: &Owner, port: u16, lan: bool) -> io::Result<()> {
        let session = UserSession::matching(actor, false)?;
        let sid = &actor.sid;
        let old = session.read_proxy()?;
        if !self.journal.owns_proxy(sid, &old) {
            return Err(io::Error::other("Настройки прокси изменены вручную."));
        }
        let new = agent::local_proxy(port, lan);
        let mut next = self.journal.clone();
        next.remember(Journal {
            proxies: vec![SavedProxy { user: sid.clone(), settings: old.clone() }],
            ..Default::default()
        });
        next.proxy_previous.insert(sid.clone(), old.clone());
        next.proxy_owners.insert(sid.clone(), new.clone());
        self.commit(next)?;
        if session.read_proxy()? != old {
            return Err(io::Error::other("Настройки прокси изменены вручную."));
        }
        session.write_proxy(&new)?;
        if session.read_proxy()? != new {
            return Err(io::Error::other("Прокси не подтверждён."));
        }
        let mut next = self.journal.clone();
        next.proxy_previous.remove(sid);
        self.commit(next)
    }

    /// Возвращает всё, что записано в журнале. Что вернуть пока нельзя — например, прокси
    /// пользователя, который ещё не вошёл в Windows, — остаётся до следующей попытки.
    pub fn restore(&mut self) {
        let _ = self.restore_device();
        self.restore_timezone();
        self.restore_proxies();
    }

    pub fn restore_timezone(&mut self) {
        if self.journal.timezone.is_none() && self.journal.auto_timezone.is_none() {
            return;
        }
        let mut changed = false;
        if let Some(saved) = &self.journal.timezone
            && let Ok(now) = timezone::save()
        {
            let external = !self.journal.owns_zone(&now);
            let restored = now.key == saved.key && now.dynamic_daylight_disabled == saved.dynamic_daylight_disabled;
            if external || restored {
                self.journal.forget_zone();
            } else if timezone::restore(saved).and_then(|()| flush_timezone()).is_ok() {
                self.journal.forget_zone();
                changed = true;
            }
        }
        if let Some(start) = self.journal.auto_timezone
            && self.journal.timezone.is_none()
            && let Ok(current) = auto_timezone::enabled_start_type()
            && (current.is_some()
                || (auto_timezone::set_start_type(start).and_then(|()| flush_timezone()).is_ok()
                    && auto_timezone::enabled_start_type().ok() == Some(Some(start))))
        {
            self.journal.auto_timezone = None;
        }
        if changed {
            announce_timezone(None);
        }
        let _ = self.write();
    }

    pub fn restore_proxies(&mut self) {
        if self.journal.proxies.is_empty() {
            return;
        }
        let sessions = UserSession::all().unwrap_or_default();
        for saved in self.journal.proxies.clone() {
            if let Some(session) = sessions.iter().find(|s| s.user == saved.user)
                && let Ok(current) = session.read_proxy()
            {
                let next = self.journal.restored_proxy(&saved, &current);
                if current != next
                    && !(session.read_proxy().is_ok_and(|v| v == current)
                        && session.write_proxy(&next).is_ok()
                        && session.read_proxy().is_ok_and(|v| v == next))
                {
                    continue;
                }
                self.journal.forget_proxy(&saved.user);
            }
        }
        let _ = self.write();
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
        if self.journal.proxies.is_empty() && self.journal.device.is_none() {
            return Ok(());
        }
        let mut token = null_mut();
        let token = unsafe {
            win::check(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token))?;
            OwnedHandle::from_raw_handle(token)
        };
        let sid = crate::session::token_user(&token)?;
        self.recover_local_device(&sid)?;
        if let Some(index) = self.journal.proxies.iter().position(|saved| saved.user == sid) {
            let current = agent::read_proxy()?;
            let next = self.journal.restored_proxy(&self.journal.proxies[index], &current);
            if current != next {
                if agent::read_proxy()? != current {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                agent::write_proxy(&next)?;
                if agent::read_proxy()? != next {
                    return Err(io::Error::other("Windows не подтвердила параметры прокси"));
                }
            }
            self.journal.forget_proxy(&sid);
            self.write()?;
        }
        Ok(())
    }

    fn commit(&mut self, journal: Journal) -> io::Result<()> {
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
    pub(crate) fn write(&self) -> io::Result<()> {
        if self.journal.is_empty() {
            return match fs::remove_file(&self.file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        let draft = self.file.with_extension("new");
        let sealed = crate::sealed::encode(&self.journal)?;
        let mut file = crate::sealed::private_file(&draft)?;
        file.write_all(&sealed)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&draft, &self.file)
    }
}

fn flush_timezone() -> io::Result<()> {
    win::flush_registry(HKEY_LOCAL_MACHINE, TIMEZONE_KEY)
}

fn announce_timezone(actor: Option<&Owner>) -> Option<zzzvpn_core::timezone::CurrentZone> {
    let mut verified = None;
    for session in UserSession::all().unwrap_or_default() {
        let read = session.announce_timezone();
        if session.is_active && actor.is_none_or(|a| *a == session.owner()) {
            verified = read.ok();
        }
    }
    verified
}
