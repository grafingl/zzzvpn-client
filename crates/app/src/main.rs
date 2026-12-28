//! Окно программы и значок в трее. Работает без прав администратора:
//! всё, что их требует, делает служба.

#![windows_subsystem = "windows"]

#[cfg(windows)]
mod accents;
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
mod controller;
#[cfg(windows)]
mod demo;
#[cfg(windows)]
mod device_ui;
#[cfg(windows)]
mod edit;
#[cfg(windows)]
mod elevation;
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
mod metrics;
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
mod settings;
#[cfg(windows)]
mod shell;

#[cfg(windows)]
mod instance;
#[cfg(windows)]
mod service;
#[cfg(all(windows, any(feature = "installer", feature = "uninstaller")))]
mod setup;
#[cfg(windows)]
mod storage;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod tray;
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
    if zzzvpn_core::installed::removing() {
        return ExitCode::SUCCESS;
    }
    // The distributed demo cannot accidentally become a VPN client when renamed.
    let demo = cfg!(feature = "demo-only")
        || std::env::args_os().any(|a| a == "--demo")
        || std::env::current_exe()
            .ok()
            .and_then(|p| p.file_stem().map(|n| n.to_string_lossy().to_lowercase().starts_with("zzzvpn-demo")))
            .unwrap_or(false);
    if !demo
        && let Some(op) = std::env::args_os().nth(1)
        && (op == "--protection-on" || op == "--protection-off")
    {
        let enabled = op == "--protection-on";
        let result = service::Service::default().request(&zzzvpn_core::ipc::Request::SetProtection { enabled });
        return if result
            .is_ok_and(|s| s.protection != zzzvpn_core::ipc::Protection::Unknown && s.protection.enabled() == enabled)
        {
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
