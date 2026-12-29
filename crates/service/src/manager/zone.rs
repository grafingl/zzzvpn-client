//! Zone changes are derived only from a confirmed, current exit. The clock
//! overlay is a separate presentation concern and cannot confirm the write.
use super::*;

impl Manager {
    fn valid(&mut self, intent: u64) -> bool {
        self.awake
            && self.shared.current_observation(intent, self.location_epoch)
            && self.target.as_ref().is_some_and(|t| t.intent == intent)
            && self.core.as_mut().is_some_and(|(core, _)| core.is_running())
            && lock(&self.shared.status).phase == Phase::Connected
    }

    pub(super) fn set_auto_zone(&mut self, intent: u64, enabled: bool) -> bool {
        if !self.valid(intent) {
            return false;
        }
        let Some(target) = self.target.as_mut() else { return false };
        let Some((core, _)) = &self.core else { return false };
        let port = core.proxy_port();
        target.auto_zone = enabled;
        self.shared.update(|s| s.active_auto_zone = Some(enabled));
        if enabled {
            // Resolve again rather than trusting an exit from before a route change.
            self.invalidate_location();
            self.shared.update(|s| s.message = Some(LOCATING.into()));
            self.locate(intent, port);
        } else {
            self.restore_home_clock();
        }
        true
    }

    pub(super) fn restore_home_clock(&mut self) {
        self.settings.restore_timezone();
        let pending = self.settings.zone_pending();
        self.clock_deadline = None;
        *lock(&self.shared.proof) = None;
        if !pending {
            self.home = self.settings.home_zone().ok();
            self.home_auto = crate::auto_timezone::enabled_start_type().ok();
            self.manual_zone = false;
        }
        self.shared.update(|s| {
            if pending {
                s.clock.state = ClockState::Restoring;
                s.message = Some(RESTORING.into());
            } else {
                s.clock = ClockReport { home: self.home.clone(), ..Default::default() };
                s.message = None;
            }
        });
    }

    pub(super) fn located(&mut self, intent: u64, exit: Option<Exit>) {
        if !self.valid(intent) {
            return;
        }
        let Some(target) = self.target.as_ref() else { return };
        let actor = target.actor.clone();
        let enabled = target.auto_zone;
        let epoch = self.location_epoch;
        let Some(exit) = exit else {
            self.shared.update(|s| {
                if self.shared.current_observation(intent, epoch) && s.phase == Phase::Connected {
                    s.exit = None;
                    s.message = Some(LOCATION_UNKNOWN.into());
                }
            });
            return;
        };
        if !enabled {
            self.shared.update(|s| {
                if self.shared.current_observation(intent, epoch) && s.phase == Phase::Connected {
                    s.exit = Some(exit);
                    if s.clock.state != ClockState::Restoring {
                        s.message = None;
                    }
                }
            });
            return;
        }
        let home = self.home.clone();
        let owned = self.settings.zone_pending();
        let auto = crate::auto_timezone::enabled_start_type().ok();
        if (!owned && self.home_auto.is_some() && auto.is_some() && auto != self.home_auto)
            || home.as_ref().is_some_and(|h| self.settings.zone_modified(h).unwrap_or(false))
        {
            self.manual_zone = true;
        }
        let expected = exit.timezone.clone();
        if !self.valid(intent) {
            return;
        }
        let mut interactive = None;
        let zone = if self.manual_zone {
            ZoneResult::Changed
        } else if let Some(home) = &home {
            match self.settings.set_timezone(&actor, &expected, home) {
                Ok(readback) => {
                    interactive = readback;
                    verify_session(&expected, interactive.as_ref(), &timezone::current())
                }
                Err(_) => {
                    self.settings.restore_timezone();
                    ZoneResult::Rejected
                }
            }
        } else {
            ZoneResult::NoSnapshot
        };
        if !self.valid(intent) {
            return;
        }
        let state = if matches!(zone, ZoneResult::Changed | ZoneResult::Rejected | ZoneResult::NoSnapshot) {
            ClockState::Idle
        } else {
            display_request(home.as_ref().map(|h| h.key.as_str()), &expected, zone)
        };
        *lock(&self.shared.proof) = None;
        self.clock_deadline = (state == ClockState::Waiting).then(|| Instant::now() + Duration::from_secs(4));
        self.shared.update(|s| {
            if s.phase != Phase::Connected || !self.shared.current_observation(intent, epoch) {
                return;
            }
            s.exit = Some(exit);
            s.clock = ClockReport { generation: epoch, state, home, zone, expected: Some(expected), interactive };
            s.message = zone.reason().map(str::to_owned);
        });
    }
}
