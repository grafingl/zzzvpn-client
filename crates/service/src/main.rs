//! Служба Windows: запускает ядро, меняет системные настройки и возвращает их.

#![windows_subsystem = "windows"]

#[cfg(windows)]
mod agent;
#[cfg(windows)]
mod auto_timezone;
#[cfg(windows)]
mod core_process;
#[cfg(windows)]
mod leak_guard;
#[cfg(windows)]
mod manager;
#[cfg(windows)]
mod pipe;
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
    let result = match arguments[..] {
        [] => service::run(),
        ["install"] => service::install(),
        ["uninstall"] => service::uninstall(),
        [agent::ARGUMENT, pipe] => agent::run(pipe),
        _ => return ExitCode::FAILURE,
    };
    if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Служба работает только в Windows");
}
