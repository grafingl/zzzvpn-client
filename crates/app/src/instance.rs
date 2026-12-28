//! Единственная копия программы. Повторный запуск показывает уже открытое окно.

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::thread;

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, MB_ICONERROR, MessageBoxW};
use zzzvpn_core::APP_NAME;

pub struct Instance {
    /// Событие «покажи окно», общее для всех копий в сеансе пользователя.
    show: OwnedHandle,
}

impl Instance {
    /// `None`, если программа уже запущена: её окно получит просьбу показаться.
    pub fn acquire(plan: crate::login::Launch) -> Option<Self> {
        // Each isolated demo profile owns its event. Starting a preview
        // must never signal the real client or another user's demonstration.
        let scope = if plan.demo {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut profile = DefaultHasher::new();
            std::env::var_os("LOCALAPPDATA").unwrap_or_default().hash(&mut profile);
            format!(".Demo.{:016x}", profile.finish())
        } else {
            String::new()
        };
        let name = wide(&format!(r"Local\{APP_NAME}{scope}.Show"));
        // SAFETY: имя завершается нулём, описателем события владеет OwnedHandle.
        unsafe {
            let event = CreateEventW(null(), 0, 0, name.as_ptr());
            let already_running = GetLastError() == ERROR_ALREADY_EXISTS;
            if event.is_null() {
                return None;
            }
            let show = OwnedHandle::from_raw_handle(event);
            if already_running {
                if plan.origin == crate::login::Origin::Login {
                    return None;
                }
                AllowSetForegroundWindow(ASFW_ANY);
                SetEvent(show.as_raw_handle());
                return None;
            }
            Some(Self { show })
        }
    }

    pub fn on_show_request(self, show_window: impl Fn() + Send + 'static, quit: impl Fn() + Send + 'static) {
        thread::spawn(move || {
            // SAFETY: описатель события живёт, пока работает поток.
            loop {
                let signal = unsafe { WaitForSingleObject(self.show.as_raw_handle(), 650) };
                if zzzvpn_core::installed::removing() {
                    quit();
                    return;
                }
                if signal == WAIT_OBJECT_0 {
                    show_window();
                } else if signal != windows_sys::Win32::Foundation::WAIT_TIMEOUT {
                    return;
                }
            }
        });
    }
}

/// Сообщение на случай, когда собственное окно открыть не удалось.
pub fn show_error(text: &str) {
    // SAFETY: строки завершаются нулём и живут, пока сообщение открыто.
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide(APP_NAME).as_ptr(), MB_ICONERROR) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
