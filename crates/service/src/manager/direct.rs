//! Direct rules are tied to the owning GUI pipe and its process. No destination
//! allowlist, server key or proxy configuration is persisted by this module.

use super::*;
use std::collections::HashMap;
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use windows_sys::Win32::Foundation::WAIT_TIMEOUT;
use windows_sys::Win32::System::Threading::WaitForSingleObject;

pub(super) type Clients = Mutex<HashMap<ClientId, Arc<OwnedHandle>>>;

fn alive(client: &OwnedHandle, wait_ms: u32) -> bool {
    // SAFETY: this is a live owned process handle with SYNCHRONIZE access.
    unsafe { WaitForSingleObject(client.as_raw_handle(), wait_ms) == WAIT_TIMEOUT }
}

impl Handle {
    pub(crate) fn watch_client(&self, id: ClientId, process: OwnedHandle) -> io::Result<()> {
        let handle = Arc::new(process);
        let watched = Arc::downgrade(&handle);
        let service = self.clone();
        lock(&self.shared.clients).insert(id, handle);
        // A pipe handler can still be waiting for a long core start or a
        // readback when the user kills the GUI. Do not wait for that response.
        thread::Builder::new().name("client lifetime".into()).spawn(move || {
            while let Some(process) = watched.upgrade() {
                if !alive(&process, 500) {
                    service.client_gone(id);
                    break;
                }
            }
        })?;
        Ok(())
    }

    pub(super) fn request_direct(
        &self,
        client: ClientId,
        actor: Owner,
        mode: Mode,
        bypass_lan: bool,
        routing: Option<Box<Selection>>,
    ) -> Result<(), String> {
        let (tx, rx) = channel();
        {
            let mut session = lock(&self.shared.actor);
            let mut owner = lock(&self.shared.owner);
            if owner.is_some_and(|id| id != client) || !self.shared.live_client(client) {
                return Err("Прямые правила доступны только текущему клиенту ZZZvpn.".into());
            }
            {
                let s = lock(&self.shared.status);
                if !matches!(s.phase, Phase::Disconnected | Phase::Failed)
                    || s.protection.mode() != Some(KillSwitch::Routed)
                {
                    return Err("Состояние VPN изменилось. Проверьте режим Kill Switch.".into());
                }
            }
            *session = Some(actor.clone());
            *owner = Some(client);
            let intent = self.shared.next_intent();
            self.send(Message::DirectAccess { actor, intent, mode, bypass_lan, routing, reply: tx });
        }
        rx.recv_timeout(Duration::from_secs(55)).unwrap_or_else(|_| Err("Служба не подтвердила прямые правила.".into()))
    }
}

impl Shared {
    fn live_client(&self, id: ClientId) -> bool {
        lock(&self.clients).get(&id).is_some_and(|p| alive(p, 0))
    }

    pub(super) fn revoke_direct(&self) {
        lock(&self.direct).take();
        self.update(|s| {
            s.direct_access = None;
            s.direct_mode = None;
            s.direct_lan = None;
            if s.protection == Protection::DirectOnly {
                s.protection = Protection::RoutedBlocked;
            }
        });
    }

    pub(super) fn allow_direct(&self, intent: u64, guard: &LeakGuard, temporary_tunnel: bool) -> Result<(), Failure> {
        if lock(&self.actor).as_ref().is_none_or(|a| crate::session::UserSession::matching(a, false).is_err()) {
            return Err(Failure::LeakProtection);
        }
        let owner = lock(&self.owner);
        let mut grant = lock(&self.direct);
        let valid = || {
            self.is_current(intent)
                && !self.suspended.load(Ordering::SeqCst)
                && owner.is_some_and(|id| self.live_client(id))
        };
        if !valid() || zzzvpn_core::installed::removing() {
            return Err(Failure::LeakProtection);
        }
        let exe = core_process::executable().map_err(|_| Failure::DamagedInstallation)?;
        let permit = guard.direct_grant(&exe, temporary_tunnel).map_err(|_| Failure::LeakProtection)?;
        if !valid() {
            return Err(Failure::LeakProtection);
        }
        *grant = Some(permit);
        Ok(())
    }
}

pub(super) struct Standby {
    core: Core,
    guard: LeakGuard,
    intent: u64,
    mode: Mode,
}

impl Manager {
    pub(super) fn check_direct_session(&mut self) {
        let owner = lock(&self.shared.actor);
        if lock(&self.shared.direct).is_some()
            && owner.as_ref().is_none_or(|a| crate::session::UserSession::matching(a, false).is_err())
        {
            let intent = self.shared.next_intent();
            *lock(&self.shared.owner) = None;
            self.shared.enter(Phase::Disconnecting, None);
            drop(owner);
            self.tear_down();
            if self.shared.is_current(intent) {
                self.shared.enter(Phase::Disconnected, None);
            }
        }
    }

    pub(super) fn check_standby(&mut self) {
        if let Some(state) = self.standby.as_mut()
            && (self.policy != Some(KillSwitch::Routed)
                || !self.shared.is_current(state.intent)
                || !state.core.is_running()
                || !state.guard.interface_current()
                || lock(&self.shared.direct).is_none())
        {
            self.stop_standby();
        }
    }

    pub(super) fn stop_standby(&mut self) {
        if let Some(state) = self.standby.take() {
            self.shared.revoke_direct();
            drop(state.guard);
            state.core.stop();
            if state.mode == Mode::Proxy {
                self.settings.restore_proxies();
            }
        }
    }

    pub(super) fn direct_access(
        &mut self,
        intent: u64,
        actor: &Owner,
        mode: Mode,
        lan: bool,
        selection: Option<&Selection>,
    ) -> Result<(), String> {
        if !self.shared.is_current(intent) || self.target.is_some() || self.core.is_some() {
            return Err("Состояние VPN изменилось.".into());
        }
        self.stop_standby();
        self.end_measure();
        let Some(selection) = selection else { return Ok(()) };
        let plan = Plan::compile(&selection.bundle, Policy { kill_switch: KillSwitch::Routed, allow_lan: lan })?;
        if !plan.explicit_direct() {
            return Ok(());
        }
        self.start_standby(intent, actor, mode, lan, &(selection.stamp(), plan))
            .map_err(|e| format!("Прямые правила не открыты. {e}"))
    }

    pub(super) fn start_standby(
        &mut self,
        intent: u64,
        actor: &Owner,
        mode: Mode,
        lan: bool,
        (stamp, plan): &(Stamp, Plan),
    ) -> Result<(), Failure> {
        if !self.awake
            || !self.shared.is_current(intent)
            || self.core.is_some()
            || self.standby.is_some()
            || !plan.explicit_direct()
            || zzzvpn_core::installed::removing()
            || leak_guard::read_mode().ok() != Some(KillSwitch::Routed)
        {
            return Err(Failure::LeakProtection);
        }
        crate::session::UserSession::matching(actor, false).map_err(|_| Failure::LeakProtection)?;
        let cancelled = || !self.shared.is_current(intent);
        let mut guard = LeakGuard::standby().map_err(|_| Failure::LeakProtection)?;
        let (mut core, gate) = Core::direct_only(mode, plan)?;
        core.wait_ready(&cancelled)?;
        if mode == Mode::Tun {
            open_tunnel(&mut guard, &mut core, &cancelled)?;
        }
        core.confirm_current()?;
        if cancelled() || !core.is_running() {
            return Err(Failure::CoreNotStarted);
        }
        let result = (|| {
            if mode == Mode::Proxy {
                self.settings.set_proxy(actor, core.proxy_port(), false).map_err(|_| Failure::SystemProxy)?;
            }
            self.shared.allow_direct(intent, &guard, true)?;
            Ok(())
        })();
        if let Err(e) = result {
            core.stop();
            if mode == Mode::Proxy {
                self.settings.restore_proxies();
            }
            return Err(e);
        }
        self.standby = Some(Standby { core, guard, intent, mode });
        drop(gate);
        self.shared.update(|s| {
            if self.shared.is_current(intent) {
                s.direct_access = Some(stamp.clone());
                s.direct_mode = Some(mode);
                s.direct_lan = Some(lan);
                s.protection = Protection::DirectOnly;
                // Do not publish a VPN port/exit, or turn a failed VPN green.
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::AsHandle;
    use std::os::windows::process::CommandExt;

    #[test]
    fn process_exit_cancels_the_owner_before_the_pipe_handler_returns() {
        let (sender, inbox) = channel();
        let handle = Handle { sender, shared: Arc::default() };
        let client = 61;
        *lock(&handle.shared.owner) = Some(client);
        let intent = handle.shared.next_intent();
        handle.shared.update(|s| {
            s.protection = Protection::DirectOnly;
            s.direct_mode = Some(Mode::Tun);
            s.direct_lan = Some(true);
            s.direct_access = Some(Stamp { id: 1, fingerprint: "test".into(), label: "local".into() });
        });
        // Use the test binary as a short-lived Windows process. No service is
        // installed or started. Retain the pipe owner even after it has exited.
        let mut process = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(std::process::Stdio::null())
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        handle.watch_client(client, process.as_handle().try_clone_to_owned().unwrap()).unwrap();
        process.wait().unwrap();
        let Message::Disconnect { intent: next } = inbox.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!()
        };
        assert!(handle.shared.is_current(next));
        assert!(!handle.shared.is_current(intent));
        assert!(!handle.shared.live_client(client));
        let status = lock(&handle.shared.status).clone();
        assert_eq!(status.protection, Protection::RoutedBlocked);
        assert!(status.direct_access.is_none() && status.direct_mode.is_none() && status.direct_lan.is_none());
        assert_eq!(status.phase, Phase::Disconnecting);
        handle.client_gone(client);
        assert!(inbox.try_recv().is_err());
    }

    #[test]
    fn an_unverified_or_stale_client_cannot_replace_the_standby_owner() {
        let (sender, inbox) = channel();
        let handle = Handle { sender, shared: Arc::default() };
        let command = || Request::DirectAccess { mode: Mode::Proxy, bypass_lan: false, routing: None };
        handle.shared.update(|s| s.protection = Protection::RoutedBlocked);
        assert!(handle.request(2, command()).routing_error.is_some());
        *lock(&handle.shared.owner) = Some(1);
        let ticket = handle.shared.next_intent();
        handle.shared.update(|s| s.protection = Protection::DirectOnly);
        assert!(handle.request(2, command()).routing_error.is_some());
        handle.client_gone(2);
        assert_eq!(*lock(&handle.shared.owner), Some(1));
        assert_eq!(lock(&handle.shared.status).protection, Protection::DirectOnly);
        assert!(handle.shared.is_current(ticket));
        assert!(inbox.try_recv().is_err());
        handle.sleeping(true);
        assert!(handle.shared.suspended.load(Ordering::SeqCst));
        assert_eq!(lock(&handle.shared.status).protection, Protection::RoutedBlocked);
        assert!(matches!(inbox.try_recv(), Ok(Message::Sleep(true))));
    }
}
