//! Windows split tunnelling is a local overlay on the selected routing profile.
use super::*;
use crate::{physics::Kind, visual::Face};
use zzzvpn_core::routing::Executable;

#[derive(Default)]
pub(super) struct AppList {
    browse: bool,
    expanded: Option<Executable>,
    #[cfg(feature = "ui-audit")]
    selection: Option<Result<Vec<Executable>>>,
}

impl AppList {
    fn choose(&mut self, frame: &eframe::Frame) -> Result<Vec<Executable>> {
        #[cfg(feature = "ui-audit")]
        if let Some(selection) = self.selection.take() {
            return selection;
        }
        crate::config_import::select_executables(crate::physics::handle(frame).unwrap_or_default())
    }
}

impl Panel {
    #[cfg(feature = "ui-audit")]
    pub(crate) fn fixture_executables(&mut self, paths: &str) {
        self.apps.selection =
            Some(paths.split('|').filter(|s| !s.is_empty()).map(|s| Executable::try_from(s.to_owned())).collect());
    }

    pub(super) fn application_entry(&self, w: &mut Window, ui: &Ui, d: &Canvas, v: &View, width: f32, y: f32) -> bool {
        let r = d.rect(0., y, width, 56.);
        let hit = w.hit(ui, d, "route-apps", r, Kind::Card, "Приложения");
        let body = hit.content(d);
        hit.panel(d, r, 15., if hit.over() { d.c.raised } else { d.c.plate }, 1.8, 1.8);
        let count = v.routing.enabled_apps();
        let ink = if !d.c.light && (count > 0 || hit.over()) { d.c.accent } else { d.c.text };
        hit.icon(d).icon(Icon::Applications, 25., y + 28., 23., ink, 0.);
        body.word(50., y + 18.5, "Приложения", 16. * d.font, width - 91., d.c.text, LC, Face::Heading);
        let note = if v.routing.applications.is_empty() {
            "Выбрать EXE для обхода VPN".into()
        } else {
            format!("В обход VPN · {} из {}", count, v.routing.applications.len())
        };
        body.word(
            50.,
            y + 38.5,
            &note,
            13.2 * d.font,
            width - 91.,
            if count > 0 { ink } else { d.c.muted },
            LC,
            Face::Caption,
        );
        hit.icon(d).icon(Icon::Arrow, width - 24., y + 28., 17., d.c.muted, 0.);
        hit.clicked()
    }

    fn picked(&mut self, w: &mut Window, v: &View, picked: Result<Vec<Executable>>) {
        let paths = match picked {
            Ok(paths) if paths.is_empty() => return,
            Ok(paths) => paths,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let mut next = (*v.routing).clone();
        let enable = matches!(v.status.protection.mode(), Some(KillSwitch::Off | KillSwitch::Routed));
        match next.add_applications(paths, enable) {
            Ok(_) => self.send(w, next),
            Err(e) => self.error = Some(e),
        }
    }

    pub(super) fn applications(&mut self, w: &mut Window, ui: &mut Ui, d: &Canvas, v: &View, width: f32) -> f32 {
        let mut y = 5.;
        let c = d.c;
        let mode = v.status.protection.mode();
        let selectable = matches!(mode, Some(KillSwitch::Off | KillSwitch::Routed));
        let list = &v.routing.applications;
        let active = v.routing.enabled_apps();
        let text = match mode {
            Some(KillSwitch::Strict) => "Строгий Kill Switch запрещает обход. Новые EXE сохранятся выключенными.",
            None => "Служба не ответила. Новые EXE сохранятся выключенными.",
            Some(KillSwitch::Routed) => "Выбранные EXE идут напрямую даже при обрыве VPN, пока запущен ZZZvpn.",
            Some(KillSwitch::Off) => "Выбранные приложения выходят в интернет напрямую, с вашим обычным IP.",
        };
        paragraph(d, &mut y, width, text, 14., if selectable { c.text } else { c.warning });
        y += 4.;
        if w.action_button(ui, d, "add-apps", d.rect(0., y, width, 43.), Icon::Plus, "Добавить EXE", true) {
            self.apps.browse = true;
        }
        y += 56.;
        if !list.is_empty() {
            let label = if self.pending.is_some() {
                "Проверка…".into()
            } else {
                format!("В обход VPN · {active} из {}", list.len())
            };
            d.word(
                1.,
                y + 16.,
                &label,
                14. * d.font,
                width - 153.,
                if active == 0 {
                    c.muted
                } else if c.light {
                    c.text
                } else {
                    c.accent
                },
                LC,
                Face::Caption,
            );
            if active > 1 && w.button(ui, d, "disable-apps", d.rect(width - 146., y, 146., 32.), "Отключить все", false)
            {
                let mut next = (*v.routing).clone();
                for app in &mut next.applications {
                    app.enabled = false;
                }
                self.send(w, next);
            }
            y += 42.;
        }
        for (i, app) in list.iter().enumerate() {
            let path = app.exe.path();
            let name = app.exe.name();
            let folder =
                path.rsplit_once('\\').map_or(path, |(base, _)| if base.len() == 2 { &path[..3] } else { base });
            let expanded = self.apps.expanded.as_ref() == Some(&app.exe);
            let line =
                d.p.layout(path.to_owned(), FontId::proportional(13.3 * d.k * d.font), c.muted, (width - 57.) * d.k);
            let h = if expanded { (line.size().y / d.k + 13.).max(32.) + 38. } else { 30. };
            let card = d.rect(0., y, width, 49. + h);
            d.plate(card, 15., c.raised, 2.);
            let mut item = ui.new_child(UiBuilder::new().id_salt(("app", path)).max_rect(card));
            item.set_clip_rect(ui.clip_rect().intersect(card));
            if w.icon_button(
                &item,
                d,
                "remove-app",
                d.rect(width - 46., y + 4., 39., 37.),
                Icon::Trash,
                &format!("Убрать {name}"),
            ) {
                let mut next = (*v.routing).clone();
                next.applications.remove(i);
                if expanded {
                    self.apps.expanded = None;
                }
                self.send(w, next);
            }
            let row = d.rect(9., y + 43., width - 18., if expanded { h - 38. } else { h });
            let hit = w.hit(&item, d, "show-path", row, Kind::Nav, &format!("Путь к {name}"));
            let body = hit.content(d);
            if expanded {
                body.p.galley(body.xy(14., y + 47.), line, c.text);
                if w.button(
                    &item,
                    d,
                    "copy-path",
                    d.rect(12., y + 41. + h - 35., width - 24., 32.),
                    "Скопировать путь",
                    false,
                ) {
                    ui.ctx().copy_text(path.to_owned());
                    w.notify("Путь к EXE скопирован.", false);
                }
            } else {
                w.marquee_line(
                    &item,
                    &body,
                    "app-path",
                    (14., y + 56., width - 57.),
                    folder,
                    13.3,
                    c.muted,
                    hit.over(),
                    hit.res.has_focus(),
                    false,
                );
            }
            hit.icon(d).icon(
                Icon::Chevron,
                width - 25.,
                y + 57.,
                12.,
                if hit.over() && !c.light { c.accent } else { c.muted },
                if expanded { std::f32::consts::PI } else { 0. },
            );
            if hit.clicked() {
                self.apps.expanded = (!expanded).then(|| app.exe.clone());
                w.audio.play(if expanded { Cue::Collapse } else { Cue::Expand });
                ui.ctx().request_repaint();
            }
            if !selectable && !app.enabled {
                item.disable();
            }
            if w.switch(&item, d, (14., y + 23., width - 67.), name, app.enabled) != app.enabled {
                let mut next = (*v.routing).clone();
                next.applications[i].enabled = !app.enabled;
                self.send(w, next);
            }
            y += 58. + h;
        }
        y += 5.;
        paragraph(
            d,
            &mut y,
            width,
            if list.is_empty() {
                "Выберите файлы .exe или перетащите их сюда. Если программа использует отдельный процесс, добавьте и его EXE."
            } else {
                "Нажмите на папку, чтобы увидеть полный путь. Дочерние EXE добавляются отдельно."
            },
            13.5,
            c.muted,
        );
        if v.mode == zzzvpn_core::config::Mode::Proxy {
            paragraph(
                d,
                &mut y,
                width,
                "В режиме прокси правила действуют для подключений через системный прокси. Для остальных приложений используйте TUN.",
                13.5,
                c.muted,
            );
        }
        y + 4.
    }
}

impl Window {
    /// Handle the Win32 dialog once after drawing, using the real parent HWND.
    pub(crate) fn application_files(&mut self, ctx: &Context, frame: &eframe::Frame, v: &View) {
        let browse = std::mem::take(&mut self.routing.apps.browse);
        if self.target != crate::window::Page::Settings
            || self.popup.is_some()
            || self.panels.expanded != Some(crate::pages::Section::Routing)
            || self.routing.page != Page::Applications
            || self.routing.pending.is_some()
        {
            return;
        }
        let dropped = ctx.input_mut(|i| {
            let files = &mut i.raw.dropped_files;
            if files.iter().any(|file| file.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("exe"))) {
                std::mem::take(files)
            } else {
                Vec::new()
            }
        });
        if !browse && dropped.is_empty() {
            return;
        }
        let mut panel = std::mem::take(&mut self.routing);
        let selected = if browse {
            panel.apps.choose(frame)
        } else {
            dropped.iter().map(|file| crate::config_import::executable(file.path())).collect()
        };
        panel.picked(self, v, selected);
        self.routing = panel;
        ctx.request_repaint();
    }
}
