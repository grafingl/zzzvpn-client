//! Значок в трее.

use std::sync::Arc;

use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use zzzvpn_core::APP_NAME;
use zzzvpn_core::ipc::Phase;

/// Номера значков, вложенных в программу при сборке.
const DISCONNECTED_ICON: u16 = 2;
const CONNECTED_ICON: u16 = 3;

const TOGGLE: &str = "toggle";
const QUIT: &str = "quit";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Show,
    Toggle,
    Quit,
}

pub struct Tray {
    icon: TrayIcon,
    toggle: MenuItem,
    shown: Option<Phase>,
    demo: bool,
}

impl Tray {
    /// `on_command` вызывается из обработчика сообщений Windows, даже когда окно скрыто.
    pub fn new(
        demo: bool,
        on_command: impl Fn(Command) + Clone + Send + Sync + 'static,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let toggle = MenuItem::with_id(MenuId::new(TOGGLE), label(Phase::Disconnected), true, None);
        let quit = MenuItem::with_id(MenuId::new(QUIT), "Выход", true, None);
        let menu = Menu::with_items(&[&toggle, &quit])?;
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_icon(Icon::from_resource(DISCONNECTED_ICON, None)?)
            .with_tooltip(APP_NAME)
            .build()?;

        let on_menu = on_command.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| match event.id.as_ref() {
            TOGGLE => on_menu(Command::Toggle),
            QUIT => on_menu(Command::Quit),
            _ => {}
        })));
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                on_command(Command::Show);
            }
        }));
        Ok(Self { icon, toggle, shown: None, demo })
    }

    pub fn show_phase(&mut self, phase: Phase) {
        if self.shown.replace(phase) == Some(phase) {
            return;
        }
        let (icon, state) = match phase {
            Phase::Connected if self.demo => (CONNECTED_ICON, "Имитация без VPN"),
            Phase::Connected => (CONNECTED_ICON, "VPN включён"),
            Phase::Connecting => (DISCONNECTED_ICON, "подключение…"),
            _ => (DISCONNECTED_ICON, "VPN выключен"),
        };
        let action = label(phase);
        let text = if self.demo { format!("Демо · {action}") } else { action.to_string() };
        self.toggle.set_text(&text);
        self.toggle.set_enabled(phase != Phase::Disconnecting);
        // Если Проводник сейчас перезапускается, значок обновится при следующей смене состояния.
        _ = self.icon.set_icon(Icon::from_resource(icon, None).ok());
        _ = self.icon.set_tooltip(Some(format!("{APP_NAME}{} · {state}", if self.demo { " · ДЕМО" } else { "" })));
    }
}

/// Подпись кнопки и пункта меню: что произойдёт при нажатии.
pub fn label(phase: Phase) -> &'static str {
    match phase {
        Phase::Connected | Phase::Connecting => "Отключить",
        Phase::Disconnecting => "Отключение…",
        Phase::Disconnected | Phase::Failed => "Подключить",
    }
}
