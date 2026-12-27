//! Окно программы и значок в трее. Работает без прав администратора:
//! всё, что их требует, делает служба.

#![windows_subsystem = "windows"]

#[cfg(windows)]
mod controller;
#[cfg(windows)]
mod instance;
#[cfg(windows)]
mod service;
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

    let Some(instance) = instance::Instance::acquire() else {
        return ExitCode::SUCCESS;
    };
    match window::run(instance) {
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
