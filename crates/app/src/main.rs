//! Окно программы и значок в трее. Работает без прав администратора:
//! всё, что их требует, делает служба.

#![windows_subsystem = "windows"]

/// The test source is fixed at build time. An application launch flag or
/// a renamed executable cannot redirect the client to a different controller.
#[cfg(windows)]
pub(crate) const OFFLINE: bool = cfg!(feature = "demo-only");

#[cfg(windows)]
mod art;
#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod backdrop;
#[cfg(windows)]
mod checks;
#[cfg(windows)]
mod clock;
#[cfg(windows)]
mod compact;
#[cfg(windows)]
mod config_import;
#[cfg(windows)]
mod controller;
#[cfg(all(windows, any(test, feature = "demo-only")))]
mod demo;
#[cfg(windows)]
mod dial;
#[cfg(windows)]
mod directory;
#[cfg(windows)]
mod edit;
#[cfg(windows)]
mod elevation;
#[cfg(all(windows, feature = "ui-audit"))]
#[path = "../../../tools/ui-audit/fixture.rs"]
mod fixture;
#[cfg(windows)]
mod glyphs;
#[cfg(windows)]
mod groups;
#[cfg(windows)]
mod home;
#[cfg(windows)]
mod layout;
#[cfg(windows)]
mod login;
#[cfg(windows)]
mod marquee;
#[cfg(windows)]
mod mask;
#[cfg(windows)]
mod mode_picker;
#[cfg(windows)]
mod order;
#[cfg(windows)]
mod pages;
#[cfg(windows)]
mod physics;
#[cfg(windows)]
mod power_fx;
#[cfg(windows)]
mod routing_ui;
#[cfg(windows)]
mod scene;
#[cfg(windows)]
mod session;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod shell;

#[cfg(windows)]
mod instance;
#[cfg(windows)]
mod service;
#[cfg(all(windows, any(feature = "installer", feature = "uninstaller")))]
mod setup;
#[cfg(all(windows, any(feature = "demo-only", feature = "installer", feature = "uninstaller")))]
mod snapshot;
#[cfg(windows)]
mod storage;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod visual;
#[cfg(windows)]
mod widgets;
#[cfg(windows)]
mod window;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;

    #[cfg(any(feature = "installer", feature = "uninstaller"))]
    if setup::is_bundle() {
        return setup::run();
    }
    if std::env::args_os()
        .any(|a| a == "--internal-ui-audit" && !cfg!(feature = "ui-audit") || a == "--demo" && !OFFLINE)
    {
        return ExitCode::FAILURE;
    }
    if zzzvpn_core::installed::removing() {
        return ExitCode::SUCCESS;
    }
    // Only the dedicated internal audit build may use synthetic data.
    let demo = OFFLINE;
    if !demo
        && let Some(op) = std::env::args_os().nth(1)
        && (op == "--protection-on" || op == "--protection-off" || op == "--protection-routed")
    {
        use zzzvpn_core::ipc::{KillSwitch, Request};
        let (mode, command) = if op == "--protection-routed" {
            (KillSwitch::Routed, Request::SetKillSwitch { mode: KillSwitch::Routed })
        } else {
            let enabled = op == "--protection-on";
            (if enabled { KillSwitch::Strict } else { KillSwitch::Off }, Request::SetProtection { enabled })
        };
        let result = service::Service::default().request(&command);
        return if result.is_ok_and(|s| s.protection.mode() == Some(mode)) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let origin = match std::env::args_os()
        .skip(1)
        .find(|a| a == "--login" || a == "--after-install")
        .as_deref()
        .and_then(|a| a.to_str())
    {
        Some("--login") => login::Origin::Login,
        Some("--after-install") => login::Origin::Installed,
        _ => login::Origin::Manual,
    };
    let prefs = settings::Settings::load(demo);
    let Some(plan) = login::Launch::plan(origin, demo, prefs.launch_at_login, prefs.connect_at_login) else {
        return ExitCode::SUCCESS;
    };
    let Some(instance) = instance::Instance::acquire(plan) else {
        return ExitCode::SUCCESS;
    };
    match window::run(instance, plan, prefs) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => {
            instance::show_error("Не удалось открыть окно программы. Обновите драйвер видеокарты и попробуйте снова.");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Программа работает только в Windows");
}
