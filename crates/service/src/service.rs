//! Регистрация службы и её работа под управлением Windows.

use std::error::Error;
use std::ffi::OsString;
use std::sync::mpsc::channel;
use std::thread;
use std::time::{Duration, Instant};

use windows_service::service::{
    PowerEventParam, Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept,
    ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo,
    ServiceStartType, ServiceState, ServiceStatus, ServiceType, SessionChangeReason,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult, ServiceStatusHandle};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};
use zzzvpn_core::APP_NAME;

use crate::settings::Settings;
use crate::{manager, pipe};

type Outcome = Result<(), Box<dyn Error>>;

const DESCRIPTION: &str = "Включает VPN и возвращает настройки Windows после отключения или сбоя.";
const RESTART_PAUSE: Duration = Duration::from_secs(1);
const FAILURE_RESET: Duration = Duration::from_secs(24 * 3600);

/// Сколько Windows ждать остановки: за это время закрывается туннель и возвращаются настройки.
const STOP_TIMEOUT: Duration = Duration::from_secs(30);

/// Сколько установщик ждёт запуска или остановки службы.
const STATE_TIMEOUT: Duration = Duration::from_secs(60);
const STATE_POLL: Duration = Duration::from_millis(300);

const NO_SERVICE: i32 = 1060;
const UNEXPECTED_STOP: ServiceExitCode = ServiceExitCode::ServiceSpecific(1);

define_windows_service!(ffi_main, service_main);

pub fn run() -> Outcome {
    Ok(service_dispatcher::start(APP_NAME, ffi_main)?)
}

enum Event {
    StopRequested,
    WorkerFinished,
}

fn service_main(_arguments: Vec<OsString>) {
    // Ошибку некому показать: Windows увидит, что служба остановилась, и запустит её снова.
    _ = work();
}

fn work() -> Outcome {
    let (manager, worker) = manager::start(Settings::load()?);
    let (events, inbox) = channel();
    let (handler_events, session_manager) = (events.clone(), manager.clone());
    let status = service_control_handler::register(APP_NAME, move |control| {
        match control {
            ServiceControl::PowerEvent(PowerEventParam::Suspend) => session_manager.sleeping(true),
            ServiceControl::PowerEvent(
                PowerEventParam::ResumeAutomatic | PowerEventParam::ResumeSuspend | PowerEventParam::ResumeCritical,
            ) => session_manager.sleeping(false),
            ServiceControl::Stop | ServiceControl::Preshutdown => _ = handler_events.send(Event::StopRequested),
            ServiceControl::SessionChange(change)
                if matches!(
                    change.reason,
                    SessionChangeReason::SessionLogon
                        | SessionChangeReason::SessionLogoff
                        | SessionChangeReason::RemoteDisconnect
                        | SessionChangeReason::ConsoleDisconnect
                        | SessionChangeReason::SessionTerminate
                ) =>
            {
                session_manager.session_changed();
            }
            ServiceControl::SessionChange(_) | ServiceControl::Interrogate => {}
            _ => return ServiceControlHandlerResult::NotImplemented,
        }
        ServiceControlHandlerResult::NoError
    })?;
    thread::spawn(move || {
        _ = worker.join();
        _ = events.send(Event::WorkerFinished);
    });
    pipe::listen(manager.clone())?;
    report(&status, ServiceState::Running, ServiceExitCode::NO_ERROR)?;

    let mut stopping = false;
    while let Ok(Event::StopRequested) = inbox.recv() {
        if !std::mem::replace(&mut stopping, true) {
            report(&status, ServiceState::StopPending, ServiceExitCode::NO_ERROR)?;
            manager.stop();
        }
    }
    // Если рабочий поток завершился без команды, Windows перезапустит службу.
    let exit_code = if stopping { ServiceExitCode::NO_ERROR } else { UNEXPECTED_STOP };
    report(&status, ServiceState::Stopped, exit_code)
}

fn report(handle: &ServiceStatusHandle, state: ServiceState, exit_code: ServiceExitCode) -> Outcome {
    let accepted = match state {
        ServiceState::Running => {
            ServiceControlAccept::STOP
                | ServiceControlAccept::PRESHUTDOWN
                | ServiceControlAccept::SESSION_CHANGE
                | ServiceControlAccept::POWER_EVENT
        }
        _ => ServiceControlAccept::empty(),
    };
    Ok(handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: accepted,
        exit_code,
        checkpoint: 0,
        wait_hint: if state == ServiceState::StopPending { STOP_TIMEOUT } else { Duration::ZERO },
        process_id: None,
    })?)
}

/// Регистрирует службу или обновляет её настройки, если она уже есть, и запускает.
pub fn install() -> Outcome {
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )?;
    let info = ServiceInfo {
        name: APP_NAME.into(),
        display_name: APP_NAME.into(),
        service_type: ServiceType::OWN_PROCESS,
        // Запуск вместе с Windows нужен, чтобы вернуть настройки после внезапной перезагрузки.
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: std::env::current_exe()?,
        launch_arguments: Vec::new(),
        dependencies: Vec::new(),
        account_name: None,
        account_password: None,
    };
    let access =
        ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG;
    let service = match manager.open_service(APP_NAME, access) {
        Ok(service) => {
            ensure_owned(&service)?;
            service.change_config(&info)?;
            service
        }
        Err(windows_service::Error::Winapi(e)) if e.raw_os_error() == Some(NO_SERVICE) => {
            manager.create_service(&info, access)?
        }
        Err(e) => return Err(e.into()),
    };
    // Служба работает и без этих дополнений, поэтому их ошибки не мешают установке.
    _ = service.set_description(DESCRIPTION);
    _ = restart_after_failure(&service);
    _ = service.set_preshutdown_timeout(STOP_TIMEOUT);
    // На медленном компьютере первый запуск сообщает об ошибке, хотя служба ещё поднимается.
    reach(&service, ServiceState::Running, || service.start::<&str>(&[]))
}

/// После сбоя служба запустится снова и вернёт настройки Windows по журналу.
fn restart_after_failure(service: &Service) -> windows_service::Result<()> {
    let restart = ServiceAction { action_type: ServiceActionType::Restart, delay: RESTART_PAUSE };
    service.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(FAILURE_RESET),
        reboot_msg: None,
        command: None,
        actions: Some(vec![restart.clone(), restart.clone(), restart]),
    })?;
    service.set_failure_actions_on_non_crash_failures(true)
}

/// Останавливает службу, дождавшись возврата настроек, и удаляет её.
pub fn uninstall(full: bool) -> Outcome {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let access =
        ServiceAccess::STOP | ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG | ServiceAccess::DELETE;
    let service = match manager.open_service(APP_NAME, access) {
        Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(NO_SERVICE) => {
            if full {
                crate::leak_guard::set_policy(false)?;
            }
            return Ok(());
        }
        service => service?,
    };
    ensure_owned(&service)?;
    reach(&service, ServiceState::Stopped, || service.stop().map(drop))?;
    if full {
        crate::leak_guard::set_policy(false)?;
    }
    Ok(service.delete()?)
}

/// Добивается от службы нужного состояния, повторяя команду, пока она не подействует.
fn reach(service: &Service, target: ServiceState, command: impl Fn() -> windows_service::Result<()>) -> Outcome {
    let deadline = Instant::now() + STATE_TIMEOUT;
    loop {
        let state = service.query_status()?.current_state;
        if state == target {
            return Ok(());
        }
        let in_transition = matches!(state, ServiceState::StartPending | ServiceState::StopPending);
        let result = if in_transition { Ok(()) } else { command() };
        if Instant::now() > deadline {
            result?;
            return Err("служба не отвечает".into());
        }
        thread::sleep(STATE_POLL);
    }
}

/// Обновление не удаляет службу и не снимает постоянную блокировку.
pub fn stop_for_update() -> Outcome {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    match manager
        .open_service(APP_NAME, ServiceAccess::STOP | ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG)
    {
        Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(NO_SERVICE) => Ok(()),
        Ok(service) => {
            ensure_owned(&service)?;
            reach(&service, ServiceState::Stopped, || service.stop().map(drop))
        }
        Err(error) => Err(error.into()),
    }
}
fn ensure_owned(service: &Service) -> Outcome {
    let config = service.query_config()?;
    let actual = config.executable_path.to_string_lossy();
    let expected = zzzvpn_core::installed::directory()?.join("ZZZvpn Service.exe");
    if !actual.trim_matches('"').eq_ignore_ascii_case(&expected.to_string_lossy())
        || config.service_type != ServiceType::OWN_PROCESS
    {
        return Err("Служба не принадлежит ZZZvpn".into());
    }
    Ok(())
}
pub fn verify_running() -> Outcome {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let service = manager.open_service(APP_NAME, ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG)?;
    ensure_owned(&service)?;
    if service.query_status()?.current_state != ServiceState::Running {
        return Err("служба не запущена".into());
    }
    crate::core_process::verify(&crate::core_process::executable()?)?;
    crate::leak_guard::read_policy()?;
    Ok(())
}
/// Offline administrator recovery. Never depends on a working service, pipe, GUI or DNS.
pub fn recover_network() -> Outcome {
    let stopped = stop_for_update();
    crate::leak_guard::set_policy(false)?;
    if stopped.is_ok() {
        let mut settings = Settings::load()?;
        settings.recover_current_user()?;
        settings.restore();
        if settings.needs_restore() {
            return Err("в журнале остались настройки другого сеанса".into());
        }
    }
    stopped
}
