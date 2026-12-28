//! Служба Windows: запускает ядро, меняет системные настройки и возвращает их.

#![windows_subsystem = "windows"]

#[cfg(windows)]
mod agent;
#[cfg(windows)]
mod auto_timezone;
#[cfg(windows)]
mod bootstrap;
#[cfg(windows)]
mod browser_policy;
#[cfg(windows)]
mod core_process;
#[cfg(windows)]
mod device;
#[cfg(windows)]
mod international;
#[cfg(windows)]
mod languages;
#[cfg(windows)]
mod leak_guard;
#[cfg(windows)]
mod location_access;
#[cfg(windows)]
mod manager;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
mod removal;
#[cfg(windows)]
mod routes;
#[cfg(windows)]
mod sealed;
#[cfg(windows)]
mod service;
#[cfg(windows)]
mod session;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod timezone;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;

    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    if matches!(
        arguments.as_slice(),
        ["recover-network"] | ["install"] | ["stop-update"] | ["purge", _] | ["retire-backup"] | ["rollback-install"]
    ) && unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() } == 0
    {
        return ExitCode::from(5);
    }
    let result = match arguments[..] {
        [] => service::run(),
        ["install"] => service::install(),
        ["stop-update"] => service::stop_for_update(),
        ["recover-network"] => service::recover_network(),
        ["verify-running"] => service::verify_running(),
        ["verify-files"] => core_process::executable().and_then(|path| core_process::verify(&path)).map_err(Into::into),
        ["purge", id] => return ExitCode::from(id.parse().ok().map_or(5, removal::run)),
        ["retire-backup"] => return ExitCode::from(removal::retire_backup()),
        ["rollback-install"] => service::uninstall(false),
        [agent::ARGUMENT, pipe] => agent::run(pipe),
        _ => return ExitCode::FAILURE,
    };
    if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Служба работает только в Windows");
}
