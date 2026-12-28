//! The manager is the only owner of both VPN and profile time-zone changes.
//! The calling pipe was authenticated and the exit came from this core's proxy.
use super::*;
use zzzvpn_core::device::{Mode as Choice, journal::Observation};
use zzzvpn_core::timezone::CurrentZone;
impl Target {
    pub(super) fn want_location(&self) -> bool {
        self.device.as_ref().is_some_and(|p| p.profile.rule(Field::Location).mode == Choice::Exit)
    }
    fn coverage(&self, protection: Protection) -> Network {
        Network {
            tun: self.mode == Mode::Tun,
            double: self.route.is_double(),
            lan: self.bypass_lan,
            direct: self.routing.as_ref().is_some_and(|p| p.1.has_direct()),
            blocked: self.routing.as_ref().is_some_and(|p| p.1.counts()[2] != 0),
            guarded: protection == Protection::Guarded,
        }
    }
}

fn choose_zone<'a>(plan: Option<&'a DevicePlan>, exit: &'a Exit) -> Option<&'a str> {
    match plan {
        Some(p) => p.values.get(&Field::Zone).map(String::as_str),
        None => Some(&exit.timezone),
    }
}
fn reason(zone: ZoneResult) -> Option<Issue> {
    zone.reason().map(|message| {
        Issue::new(
            match zone {
                ZoneResult::Changed => ResultCode::External,
                ZoneResult::Rejected | ZoneResult::NoSnapshot => ResultCode::Denied,
                _ => ResultCode::Unverified,
            },
            message,
        )
    })
}

impl Manager {
    fn valid(&mut self, intent: u64) -> bool {
        self.awake
            && self.shared.current_observation(intent, self.location_epoch)
            && self.target.as_ref().is_some_and(|t| t.intent == intent)
            && self.core.as_mut().is_some_and(|(core, _)| core.is_running())
            && lock(&self.shared.status).phase == Phase::Connected
    }

    pub(super) fn located(&mut self, intent: u64, exit: Option<Exit>) {
        if !self.valid(intent) {
            return;
        }
        let Some(exit) = exit else {
            self.shared.update(|s| {
                if s.phase == Phase::Connected && self.shared.is_current(intent) {
                    s.message = Some(LOCATION_UNKNOWN.into());
                    s.exit = None;
                    if s.device.id.is_some() {
                        s.device.state = State::Waiting;
                        s.device.rows.clear();
                        s.device.note = "Выход пока не подтверждён. Сохраняются предыдущие параметры.".into();
                    }
                }
            });
            return;
        };
        let device = self.target.as_ref().and_then(|t| t.device.clone());
        self.exit_time = unix_now();
        // A recheck of the same, live endpoint may update the observation
        // timestamp, but must never force a new write or reset a manual edit.
        let same = {
            let s = lock(&self.shared.status);
            s.exit.as_ref() == Some(&exit) && matches!(s.device.state, State::Applied | State::Partial)
        };
        if same {
            self.shared.update(|s| {
                if s.phase != Phase::Connected || !self.shared.is_current(intent) {
                    return;
                }
                s.message = s.clock.zone.reason().map(str::to_owned);
                for row in &mut s.device.rows {
                    if row.field == Field::Network
                        || row.field.transport()
                        || device.as_ref().is_some_and(|p| p.profile.rule(row.field).mode == Choice::Exit)
                    {
                        row.timestamp = self.exit_time;
                    }
                }
            });
            return;
        }
        self.shared.update(|s| {
            if s.phase == Phase::Connected && self.shared.is_current(intent) {
                s.exit = Some(exit.clone());
                s.message = None;
                if let Some(p) = device.as_deref() {
                    s.device = Report::waiting(p);
                    s.device.state = State::Applying;
                }
            }
        });
        if let Err(message) = self.reconcile(intent, device.as_deref(), &exit, false, None)
            && self.valid(intent)
        {
            self.failed_device(device.as_deref(), &exit, message);
        }
    }

    fn failed_device(&self, device: Option<&Activation>, exit: &Exit, message: String) {
        let Some(user) = device else {
            self.shared.update(|s| s.message = Some(message));
            return;
        };
        let mut report = self.last_device.clone().unwrap_or_else(|| Report::waiting(user));
        report.state = State::Failed;
        report.note = format!("{message} Выход · {}. Сверьте профиль и фактические параметры.", exit.country);
        for row in &mut report.rows {
            row.requested = user.profile.rule(row.field).describe(row.field);
            row.status = ResultCode::Unverified;
            row.hint = "Данные последнего успешного чтения. Повторите проверку.".into();
            if row.field == Field::Network {
                row.current = format!("{} · IP скрыт", exit.country);
            }
        }
        self.shared.update(|s| s.device = report);
    }

    pub(super) fn device_command(
        &mut self,
        intent: u64,
        action: DeviceAction,
        deadline: Instant,
    ) -> Result<(), String> {
        if Instant::now() >= deadline || !self.valid(intent) {
            return Err("Проверка устарела. Дождитесь VPN.".into());
        }
        let snapshot = lock(&self.shared.status).clone();
        let target = self.target.as_ref().ok_or("VPN не запущен.")?;
        let verify = matches!(action, DeviceAction::Verify);
        let device = match action {
            DeviceAction::Verify => target.device.clone(),
            DeviceAction::Replace(next) => next,
        };
        if let Some(profile) = device.as_deref() {
            profile.validate()?;
        }
        if verify && device.is_none() {
            return Err("Применение профиля выключено.".into());
        }
        let before = target.want_location();
        if let Some(exit) = snapshot.exit.as_ref() {
            self.reconcile(intent, device.as_deref(), exit, verify, Some(deadline))?;
        } else if device.is_none() && !verify {
            self.settings.restore_device().map_err(|_| format!("Ожидают возврата · {}", self.pending().join(", ")))?;
            self.settings.restore_timezone();
            if self.settings.zone_pending() {
                return Err("Ожидается возврат пояса.".into());
            }
            self.last_device = None;
            self.shared.update(|s| {
                s.device = Report::default();
                s.clock = ClockReport::default();
            });
        } else {
            return Err("Подождите подтверждения выхода. Сохранён прежний профиль.".into());
        }
        if verify && let Some(port) = snapshot.proxy_port {
            self.locate(intent, port, before);
        }
        if !verify {
            let target = self.target.as_mut().ok_or("VPN отключён.")?;
            target.device = device;
            if !before
                && target.want_location()
                && snapshot.exit.as_ref().is_none_or(|v| v.location.is_none())
                && let Some(port) = snapshot.proxy_port
            {
                self.locate(intent, port, true);
            }
        }
        Ok(())
    }

    pub(super) fn refresh_device_route(&mut self, intent: u64) {
        let exit = lock(&self.shared.status).exit.clone();
        let device = self.target.as_ref().and_then(|t| t.device.clone());
        if let (Some(exit), Some(p)) = (exit, device)
            && let Err(error) = self.reconcile(intent, Some(&p), &exit, false, None)
            && self.valid(intent)
        {
            self.failed_device(Some(&p), &exit, error);
        }
    }

    fn reconcile(
        &mut self,
        intent: u64,
        device: Option<&Activation>,
        exit: &Exit,
        verify: bool,
        deadline: Option<Instant>,
    ) -> Result<(), String> {
        if !self.valid(intent) {
            return Err("Подключение устарело.".into());
        }
        let t = self.target.as_ref().ok_or("Нет маршрута.")?;
        let actor = t.actor.clone();
        let network = t.coverage(lock(&self.shared.status).protection);
        let plan = device.map(|d| DevicePlan::resolve(d, exit, network)).transpose()?;
        if device.is_some() {
            let (core, _) = self.core.as_ref().ok_or("Ядро не запущено.")?;
            if network.tun && !core.tunnel_ready() {
                return Err("TUN не подтверждён. Профиль сохранён без изменений.".into());
            }
            if verify || deadline.is_some() {
                core.confirm_current().map_err(|_| "Порядок правил ядра не подтверждён. Проверьте маршрут.")?;
            }
        }
        let desired = choose_zone(plan.as_ref(), exit);
        // Preflight every target as well as fields the new profile releases.
        let prepared = if !verify && (plan.is_some() || self.settings.journal.device.is_some()) {
            Some(self.device_session.prepare(
                &self.settings,
                &actor,
                plan.as_ref().unwrap_or(&DevicePlan::default()),
            )?)
        } else {
            None
        };
        let before = timezone::save().ok();
        let owned = self.settings.zone_pending();
        let home = self.home.clone();
        let auto = crate::auto_timezone::observe();
        let auto_edited = !owned
            && !matches!(self.home_auto, zzzvpn_core::device::report::AutoZone::Unknown)
            && !matches!(auto, zzzvpn_core::device::report::AutoZone::Unknown)
            && self.home_auto != auto;
        if auto_edited || home.as_ref().is_some_and(|h| self.settings.zone_modified(h).unwrap_or(false)) {
            self.manual_zone = true;
        }
        let expected = desired.map(str::to_owned).or_else(|| home.as_ref().map(|h| h.key.clone())).unwrap_or_default();
        let shared = self.shared.clone();
        let epoch = self.location_epoch;
        let cancelled =
            || !shared.current_observation(intent, epoch) || deadline.is_some_and(|limit| Instant::now() >= limit);
        if cancelled() || !self.valid(intent) {
            return Err("Проверка прервана до изменения настроек.".into());
        }
        let mut interactive: Option<CurrentZone> = None;
        let zone = if self.manual_zone {
            ZoneResult::Changed
        } else if verify {
            interactive = UserSession::matching(&actor, false).and_then(|s| s.read_zone()).ok();
            verify_session(&expected, interactive.as_ref(), &timezone::current())
        } else if let Some(home) = &home {
            if let Some(name) = desired {
                match self.settings.set_timezone(&actor, name, home) {
                    Ok(checked) => {
                        interactive = checked;
                        verify_session(name, interactive.as_ref(), &timezone::current())
                    }
                    Err(_) => ZoneResult::Rejected,
                }
            } else {
                self.settings.restore_timezone();
                interactive = UserSession::matching(&actor, false).and_then(|s| s.read_zone()).ok();
                if self.settings.zone_pending() {
                    ZoneResult::Rejected
                } else {
                    verify_session(&expected, interactive.as_ref(), &timezone::current())
                }
            }
        } else {
            ZoneResult::NoSnapshot
        };
        if !verify && matches!(zone, ZoneResult::Rejected | ZoneResult::NoSnapshot) {
            let reverted = self.revert_zone(&actor, before.as_ref(), owned);
            if device.is_some() && (owned || self.last_device.is_some() || !reverted) {
                return Err(if reverted {
                    "Новая зона не подтверждена. Сохранены предыдущие настройки.".into()
                } else {
                    "Не подтверждён возврат часового пояса. Журнал сохранён.".into()
                });
            }
        }
        let result = if verify {
            let observed =
                self.device_session.inspect(&self.settings, &actor, plan.as_ref().ok_or("Выберите профиль.")?)?;
            self.device_session.acknowledge_manual(&self.settings, &observed);
            Ok(observed)
        } else if let Some(prepared) = prepared {
            let core = &mut self.core;
            self.device_session.apply(&mut self.settings, prepared, || {
                cancelled() || core.as_mut().is_none_or(|(c, _)| !c.is_running())
            })
        } else {
            Ok(Observation::default())
        };
        let observed = match result {
            Ok(observed) => observed,
            Err(error) => {
                if !verify && !self.manual_zone && !self.revert_zone(&actor, before.as_ref(), owned) {
                    return Err(format!("{error} Не завершён возврат часового пояса."));
                }
                return Err(error);
            }
        };
        if !self.valid(intent) {
            return Err("Сеанс завершён. Ожидается восстановление.".into());
        }
        let mut report = Report::default();
        if let (Some(user), Some(plan)) = (device, &plan) {
            let mut evidence = self.device_session.evidence(observed);
            evidence.timestamp = unix_now();
            evidence.exit_time = self.exit_time;
            evidence.generation = self.location_epoch;
            evidence.before_zone = home.as_ref().map(|v| v.key.clone()).unwrap_or_default();
            evidence.actual_zone = timezone::current().name;
            evidence.before_auto = self.home_auto;
            evidence.current_auto = crate::auto_timezone::observe();
            evidence.zone_issue = reason(zone);
            evidence.multiple_users = UserSession::all().is_ok_and(|v| v.len() > 1);
            report = Report::read(user, exit, plan, &evidence);
        }
        if !verify {
            self.last_device = device.map(|_| report.clone());
            self.clock_deadline = Some(Instant::now() + Duration::from_secs(5));
            *lock(&self.shared.proof) = None;
        }
        self.shared.update(|s| {
            if s.phase != Phase::Connected || !shared.is_current(intent) {
                return;
            }
            if !verify {
                let state = display_request(home.as_ref().map(|h| h.key.as_str()), &expected, zone);
                s.clock = ClockReport {
                    generation: self.location_epoch,
                    state,
                    home,
                    zone,
                    expected: Some(expected),
                    interactive,
                };
                s.message = zone.reason().map(str::to_owned);
            }
            s.device = report;
        });
        Ok(())
    }
    fn revert_zone(
        &mut self,
        actor: &Owner,
        before: Option<&zzzvpn_core::journal::SavedTimezone>,
        owned: bool,
    ) -> bool {
        if !owned {
            self.settings.restore_timezone();
            return !self.settings.zone_pending();
        }
        let (Some(before), Some(home)) = (before, &self.home) else { return false };
        if self.settings.zone_modified(home).unwrap_or(true) {
            return false;
        }
        self.settings.set_timezone(actor, &before.key, home).is_ok() && timezone::current().name == before.key
    }

    pub(super) fn pending(&self) -> Vec<String> {
        let mut fields = self.settings.pending_fields();
        if self.settings.journal.timezone.is_some() {
            fields.push("Часовой пояс".into());
        }
        if self.settings.journal.auto_timezone.is_some() {
            fields.push("Автоопределение пояса".into());
        }
        if !self.settings.journal.proxies.is_empty() {
            fields.push("Прокси".into());
        }
        fields
    }

    pub(super) fn restored(&mut self, actor: Option<&Owner>) {
        let pending = self.pending();
        let mut report = self.last_device.take().unwrap_or_else(|| lock(&self.shared.status).device.clone());
        let after = actor.and_then(|owner| {
            if report.rows.is_empty() {
                return None;
            }
            self.device_session.final_observation(owner)
        });
        report.restore_view(
            after.as_ref(),
            &timezone::current().name,
            crate::auto_timezone::observe(),
            &pending,
            self.manual_zone,
            unix_now(),
        );
        self.device_session = Default::default();
        self.manual_zone = false;
        self.shared.update(|s| s.device = report);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zzzvpn_core::device::{DeviceProfile, Rule};
    fn example() -> Exit {
        Exit {
            ip: "203.0.113.1".parse().unwrap(),
            country: "DE".into(),
            timezone: "W. Europe Standard Time".into(),
            location: None,
            provider: None,
        }
    }
    #[test]
    fn one_clock_authority_for_default_keep_and_custom() {
        let exit = example();
        let mut user =
            Activation { graphics_compatible: false, id: 1, profile: DeviceProfile::default(), browser_consent: false };
        assert_eq!(choose_zone(None, &exit), Some(exit.timezone.as_str()));
        for (mode, expected) in
            [(Choice::Keep, None), (Choice::Exit, Some(exit.timezone.as_str())), (Choice::Manual, Some("UTC"))]
        {
            user.profile.rules.insert(Field::Zone, Rule::with(mode, Field::Zone));
            let plan = DevicePlan::resolve(&user, &exit, Network::default()).unwrap();
            assert_eq!(choose_zone(Some(&plan), &exit), expected)
        }
    }
}
