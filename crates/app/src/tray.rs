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
const DEVICE: &str = "device";
const ROUTING: &str = "routing";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Show,
    Routing,
    Device,
    Toggle,
    Quit,
}

pub struct Tray {
    icon: TrayIcon,
    toggle: MenuItem,
    routing: MenuItem,
    device: MenuItem,
    last_device: String,
    shown: Option<Phase>,
    tip: String,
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
        let routing = MenuItem::with_id(MenuId::new(ROUTING), "Маршрутизация", true, None);
        let device = MenuItem::with_id(MenuId::new(DEVICE), "Отпечаток устройства", true, None);
        let menu = Menu::with_items(&[&toggle, &device, &routing, &quit])?;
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
            DEVICE => on_menu(Command::Device),
            ROUTING => on_menu(Command::Routing),
            _ => {}
        })));
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                on_command(Command::Show);
            }
        }));
        Ok(Self { icon, toggle, routing, device, last_device: String::new(), shown: None, tip: String::new(), demo })
    }

    pub fn show_phase(&mut self, status: &zzzvpn_core::ipc::Status, device: &str) {
        if self.last_device != device {
            self.device.set_text(format!("Отпечаток · {}", device.replace('&', "&&")));
            self.last_device = device.to_owned();
        }
        let phase = status.phase;
        let (icon, state) = match phase {
            Phase::Connected if self.demo => (CONNECTED_ICON, "Имитация без VPN"),
            Phase::Connected => (CONNECTED_ICON, "VPN включён"),
            Phase::Connecting => (DISCONNECTED_ICON, "подключение…"),
            _ => (DISCONNECTED_ICON, "VPN выключен"),
        };
        let time = crate::clock::home_label(status, self.demo);
        let route = status
            .active_routing
            .as_ref()
            .map_or(if phase == Phase::Connected { "Штатные правила" } else { "Не применяется" }, |s| s.label.as_str());
        let split = if phase == Phase::Connected && (status.device.route.lan || status.device.route.direct) {
            " · Раздельная маршрутизация"
        } else {
            ""
        };
        let tip = format!(
            "{APP_NAME}{} · {state}\n{time} · {route}{split}\n{device}",
            if self.demo { " · ДЕМО" } else { "" }
        )
        .chars()
        .take(122)
        .collect::<String>();
        if self.tip != tip && self.icon.set_tooltip(Some(tip.as_str())).is_ok() {
            self.tip = tip;
            self.routing.set_text(format!("Маршрутизация · {}{split}", route.replace('&', "&&")));
        }
        if self.shown.replace(phase) == Some(phase) {
            return;
        }
        let action = label(phase);
        let text = if self.demo { format!("Демо · {action}") } else { action.to_string() };
        self.toggle.set_text(&text);
        self.toggle.set_enabled(phase != Phase::Disconnecting);
        // Если Проводник сейчас перезапускается, значок обновится при следующей смене состояния.
        _ = self.icon.set_icon(Icon::from_resource(icon, None).ok());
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
