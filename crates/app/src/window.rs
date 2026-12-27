//! Единственное окно программы.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use eframe::egui::{
    self, Align, CentralPanel, Context, Event, Frame, Key, Label, Layout, Margin, Panel, RawInput, RichText,
    ScrollArea, TextEdit, Ui, ViewportBuilder, ViewportCommand, ViewportEvent, ViewportId, vec2,
};
use eframe::{CreationContext, NativeOptions};
use zonevpn_core::config::Mode;
use zonevpn_core::country;
use zonevpn_core::ipc::{Phase, Status};
use zonevpn_core::profile::Id;
use zonevpn_core::{APP_NAME, import};

use crate::controller::{self, Action, Notice, SharedView, View};
use crate::instance::Instance;
use crate::theme::{self, Palette};
use crate::tray::{Command, Tray};
use crate::widgets::{power_button, server_row, switch, wide_button};

const SIZE: [f32; 2] = [420.0, 660.0];
const MIN_SIZE: [f32; 2] = [380.0, 520.0];
const MARGIN: i8 = 18;
const NOTICE_HEIGHT: f32 = 38.0;

const EMPTY_LIST: &str = "Скопируйте ссылку на сервер или подписку и нажмите «Добавить сервер»";
const INPUT_HINT: &str = "Вставьте сюда ссылку";

/// Просьбы, которые приходят из других потоков и выполняются в потоке окна.
#[derive(Default)]
struct Requests {
    show: AtomicBool,
    quit: AtomicBool,
}

struct Window {
    view: SharedView,
    actions: Sender<Action>,
    tray: Tray,
    requests: Arc<Requests>,
    close_clicked: bool,
    /// Сервер, к которому список уже прокручен.
    scrolled_to: Option<Id>,
    input: String,
}

pub fn run(instance: Instance) -> eframe::Result {
    let options = NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_inner_size(SIZE)
            .with_min_inner_size(MIN_SIZE)
            .with_maximize_button(false),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(APP_NAME, options, Box::new(|creation| Ok(Box::new(Window::new(creation, instance)?))))
}

impl Window {
    fn new(creation: &CreationContext, instance: Instance) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let context = creation.egui_ctx.clone();
        theme::apply(&context);

        let repaint = context.clone();
        let (actions, view) = controller::start(move || repaint.request_repaint());

        let requests = Arc::<Requests>::default();
        let (show_requests, show_context) = (Arc::clone(&requests), context.clone());
        instance.on_show_request(move || {
            show_requests.show.store(true, Ordering::SeqCst);
            show_context.request_repaint();
        });

        let (tray_requests, tray_actions) = (Arc::clone(&requests), actions.clone());
        let tray = Tray::new(move |command| {
            match command {
                Command::Show => tray_requests.show.store(true, Ordering::SeqCst),
                Command::Quit => tray_requests.quit.store(true, Ordering::SeqCst),
                Command::Toggle => _ = tray_actions.send(Action::Toggle),
            }
            context.request_repaint();
        })
        .map_err(|error| error.to_string())?;
        Ok(Self { view, actions, tray, requests, close_clicked: false, scrolled_to: None, input: String::new() })
    }

    fn send(&self, action: Action) {
        // Поток управления работает, пока открыта программа.
        _ = self.actions.send(action);
    }

    fn connection(&self, ui: &mut Ui, view: &View) {
        let palette = Palette::of(ui.visuals());
        ui.with_layout(Layout::top_down(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(6.0);
            if power_button(ui, view.status.phase).clicked() {
                self.send(Action::Toggle);
            }
            ui.add_space(12.0);
            ui.label(RichText::new(state(view.status.phase)).heading().color(palette.phase(view.status.phase)));
            ui.add_space(4.0);
            ui.add(Label::new(RichText::new(details(&view.status)).small().color(palette.muted)).wrap());
            ui.add_space(6.0);
            // Место под сообщение занято всегда, чтобы список не прыгал, когда оно появляется.
            ui.allocate_ui(vec2(ui.available_width(), NOTICE_HEIGHT), |ui| {
                ui.set_min_height(NOTICE_HEIGHT);
                if let Some(notice) = notice(view) {
                    let color = if notice.is_error { palette.danger } else { palette.muted };
                    ui.add(Label::new(RichText::new(notice.text).color(color)).wrap());
                }
            });
            ui.add_space(8.0);
            if let Some(mode) = switch(ui, view.mode, [(Mode::Proxy, "Прокси"), (Mode::Tun, "TUN")]) {
                self.send(Action::SetMode(mode));
            }
            ui.add_space(12.0);
        });
    }

    fn servers(&mut self, ui: &mut Ui, view: &View) {
        let palette = Palette::of(ui.visuals());
        if view.rows.is_empty() {
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                ui.add_space(20.0);
                ui.set_max_width(270.0);
                ui.add(Label::new(RichText::new(EMPTY_LIST).color(palette.muted)).wrap());
            });
            return;
        }
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for row in &view.rows {
                let mark = palette.phase(view.status.phase);
                let response = server_row(ui, &row.name, row.is_selected, mark);
                if row.is_selected && self.scrolled_to.replace(row.id) != Some(row.id) {
                    response.scroll_to_me(None);
                }
                if response.clicked() && !row.is_selected {
                    self.send(Action::Select(row.id));
                }
                response.context_menu(|ui| {
                    if ui.button("Удалить сервер").clicked() {
                        self.send(Action::RemoveServer(row.id));
                        ui.close();
                    }
                    if let Some(subscription) = row.subscription
                        && ui.button("Удалить всю подписку").clicked()
                    {
                        self.send(Action::RemoveSubscription(subscription));
                        ui.close();
                    }
                });
            }
        });
    }

    fn adding(&mut self, ui: &mut Ui, view: &View) {
        if view.input_visible {
            self.link_input(ui);
            ui.add_space(8.0);
        } else {
            self.input.clear();
        }
        if wide_button(ui, "Добавить сервер").clicked() {
            self.send(Action::AddFromClipboard);
        }
    }

    /// Поле появляется, только если в буфере обмена не нашлось ссылки.
    /// Вставленная ссылка добавляется сразу, без нажатия кнопок.
    fn link_input(&mut self, ui: &mut Ui) {
        let id = egui::Id::unique("link");
        let first_frame = ui.ctx().read_response(id).is_none();
        let (pasted, confirmed, cancelled) = ui.input(|input| {
            let pasted = input.events.iter().any(|event| matches!(event, Event::Paste(_)));
            (pasted, input.key_pressed(Key::Enter), input.key_pressed(Key::Escape))
        });
        let field = TextEdit::multiline(&mut self.input)
            .id(id)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .margin(vec2(10.0, 8.0))
            .hint_text(INPUT_HINT);
        let response = ScrollArea::vertical().max_height(60.0).show(ui, |ui| ui.add(field)).inner;
        if first_frame {
            response.request_focus();
        }
        if cancelled {
            self.send(Action::CloseInput);
        } else if confirmed || (pasted && import::recognize(&self.input).is_ok()) {
            let text = std::mem::take(&mut self.input);
            self.send(Action::Add(text));
        }
    }
}

impl eframe::App for Window {
    /// Вызывается и тогда, когда окно скрыто в трей.
    fn logic(&mut self, context: &Context, _frame: &mut eframe::Frame) {
        self.tray.show_phase(controller::read(&self.view).status.phase);
        if self.requests.quit.load(Ordering::SeqCst) {
            // Служба заметит, что окно закрылось, выключит VPN и вернёт настройки Windows.
            context.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if self.requests.show.swap(false, Ordering::SeqCst) {
            context.send_viewport_cmd(ViewportCommand::Visible(true));
            context.send_viewport_cmd(ViewportCommand::Minimized(false));
            context.send_viewport_cmd(ViewportCommand::Focus);
        }
        if std::mem::take(&mut self.close_clicked) {
            context.send_viewport_cmd(ViewportCommand::Visible(false));
        }
    }

    /// Нажатие на крестик прячет окно в трей, а не закрывает программу.
    fn raw_input_hook(&mut self, _context: &Context, input: &mut RawInput) {
        if self.requests.quit.load(Ordering::SeqCst) {
            return;
        }
        if let Some(viewport) = input.viewports.get_mut(&ViewportId::ROOT) {
            let events = viewport.events.len();
            viewport.events.retain(|event| *event != ViewportEvent::Close);
            self.close_clicked |= viewport.events.len() != events;
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let view = controller::read(&self.view);
        let palette = Palette::of(ui.visuals());
        let frame = |top, bottom| {
            Frame::new().fill(palette.background).inner_margin(Margin { left: MARGIN, right: MARGIN, top, bottom })
        };
        Panel::bottom("adding")
            .show_separator_line(false)
            .frame(frame(10, MARGIN))
            .show(ui, |ui| self.adding(ui, &view));
        CentralPanel::default().frame(frame(MARGIN, 0)).show(ui, |ui| {
            self.connection(ui, &view);
            self.servers(ui, &view);
        });
    }
}

fn state(phase: Phase) -> &'static str {
    match phase {
        Phase::Disconnected => "Отключено",
        Phase::Connecting => "Подключение…",
        Phase::Connected => "Подключено",
        Phase::Disconnecting => "Отключение…",
        Phase::Failed => "Ошибка",
    }
}

/// Строка статуса: страна, внешний IP и часовой пояс Windows.
fn details(status: &Status) -> String {
    let mut parts = Vec::new();
    if let Some(exit) = &status.exit {
        parts.push(country::russian_name(&exit.country).unwrap_or(&exit.country).to_owned());
        parts.push(exit.ip.to_string());
    }
    if !status.timezone.name.is_empty() {
        parts.push(status.timezone.to_string());
    }
    parts.join("  ·  ")
}

fn notice(view: &View) -> Option<Notice> {
    view.notice.clone().or_else(|| {
        let text = view.status.message.clone()?;
        Some(Notice { text, is_error: view.status.phase == Phase::Failed })
    })
}
