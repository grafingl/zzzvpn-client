use super::*;
use std::{path::PathBuf, sync::mpsc};
use windows_sys::Win32::UI::Controls::Dialogs::*;
use zeroize::Zeroizing;

#[derive(Default)]
pub(super) struct Form {
    password: Zeroizing<String>,
    repeat: Zeroizing<String>,
}
fn select(save: bool, html: bool) -> Result<Option<PathBuf>, String> {
    let mut buffer = vec![0u16; 32768];
    let filters: Vec<u16> = if html {
        "Локальная проверка браузера\0*.html\0\0"
    } else {
        "Профиль отпечатка ZZZvpn\0*.zzzfp\0\0"
    }
    .encode_utf16()
    .collect();
    let extension: Vec<u16> = if html { "html\0" } else { "zzzfp\0" }.encode_utf16().collect();
    let title: Vec<u16> = if html {
        "Сохранить локальную страницу проверки\0"
    } else if save {
        "Сохранить зашифрованный профиль\0"
    } else {
        "Выбрать файл профиля\0"
    }
    .encode_utf16()
    .collect();
    if save {
        for (c, v) in buffer.iter_mut().zip(if html { "BrowserCheck.html" } else { "ZZZvpn.zzzfp" }.encode_utf16()) {
            *c = v;
        }
    }
    let mut dlg = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrTitle: title.as_ptr(),
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        lpstrFilter: filters.as_ptr(),
        lpstrDefExt: extension.as_ptr(),
        nFilterIndex: 1,
        Flags: OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_EXPLORER
            | OFN_NODEREFERENCELINKS
            | if save { OFN_OVERWRITEPROMPT } else { OFN_FILEMUSTEXIST },
        ..Default::default()
    };
    // SAFETY: all buffers and the dialog structure outlive the native call.
    let ok = unsafe { if save { GetSaveFileNameW(&mut dlg) } else { GetOpenFileNameW(&mut dlg) } };
    if ok == 0 {
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(None)
        } else {
            Err("Не удалось открыть окно выбора файла.".into())
        };
    }
    let n = buffer.iter().position(|v| *v == 0).unwrap_or(buffer.len());
    let file = String::from_utf16(&buffer[..n]).map_err(|_| "Выберите файл с корректным именем.")?;
    if file.get(1..3) != Some(":\\") || !file.as_bytes()[0].is_ascii_alphabetic() {
        return Err("Выберите локальный файл .zzzfp.".into());
    }
    let file = PathBuf::from(file);
    if !file.extension().is_some_and(|s| s.eq_ignore_ascii_case(if html { "html" } else { "zzzfp" }))
        || file.file_name().is_none_or(|s| s.to_string_lossy().contains(':'))
    {
        return Err("Проверьте расширение файла.".into());
    }
    Ok(Some(file))
}

impl Panel {
    pub(super) fn save_lab(&mut self) {
        use std::{fs::File, io::Write};
        let path = match select(true, true) {
            Ok(None) => return,
            Err(message) => {
                self.tell(message, true);
                return;
            }
            Ok(Some(path)) => path,
        };
        let Ok(mut f) = File::create_new(&path) else {
            self.tell("Выберите новое имя и доступную папку. Существующий файл оставлен без изменений.", true);
            return;
        };
        if f.write_all(include_bytes!("../../assets/BrowserCheck.html")).and_then(|_| f.sync_all()).is_err() {
            drop(f);
            let _ = std::fs::remove_file(&path);
            self.tell("Не удалось записать страницу.", true);
        } else {
            self.tell("Страница сохранена. Откройте её в проверяемом приложении.", false);
        }
    }
    pub(super) fn poll_file(&mut self, v: &View) {
        let Some(rx) = &self.worker else { return };
        let result = match rx.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Disconnected) => Err("Обработка прервана. Профиль сохранён без изменений.".into()),
            Err(mpsc::TryRecvError::Empty) => return,
        };
        self.worker = None;
        match result {
            Ok(None) => {
                self.go(Page::Library);
                self.tell("Зашифрованный файл .zzzfp сохранён.", false);
            }
            Ok(Some(p)) => {
                self.draft = p;
                self.edit_id = pick(&v.device).map(|_| v.device.selected);
                self.source = Source::Import;
                self.original = None;
                self.go(Page::Review);
            }
            Err(error) => self.tell(error, true),
        }
    }
    fn start_transfer(&mut self, b: &Body<'_>, save: bool) {
        if self.file.password.is_empty() || self.file.password.len() > 1024 {
            self.tell("Введите пароль длиной до 1024 байт.", true);
            return;
        }
        if save && self.file.password != self.file.repeat {
            self.tell("Пароли не совпадают. Файл не создан.", true);
            return;
        }
        let profile = if save {
            let Some(p) = pick(&b.v.device) else {
                self.tell("Выберите профиль.", true);
                return;
            };
            Some(p.clone())
        } else {
            None
        };
        let path = match select(save, false) {
            Ok(Some(path)) => path,
            Ok(None) => {
                self.file = Form::default();
                clear_history(b.ui.ctx());
                self.tell("Выбор отменён. Изменений нет.", false);
                return;
            }
            Err(m) => {
                self.tell(m, true);
                return;
            }
        };
        let password = std::mem::take(&mut self.file).password;
        clear_history(b.ui.ctx());
        let ctx = b.ui.ctx().clone();
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        self.message = None;
        std::thread::spawn(move || {
            let result = match profile {
                Some(p) => device::export_file(&path, &p, &password).map(|()| None),
                None => device::import_file(&path, &password).map(Some),
            };
            drop(password);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    pub(super) fn file_panel(&mut self, b: &mut Body<'_>, save: bool) {
        b.section(if save {
            "Защищённый файл .zzzfp"
        } else {
            "Перенос с другого компьютера"
        });
        if save {
            let Some(p) = pick(&b.v.device) else {
                b.note("Выберите профиль для экспорта.");
                return;
            };
            b.text(&p.name, 15.6, b.d.c.text);
            b.note("В файл войдут название, требования, выбранные режимы, ручные значения, закрепления и уровни. Правила по IP будут рассчитаны заново на другом ПК.");
            if p.rule(Field::Location).mode == Mode::Manual {
                b.text("Внимание. Ручные координаты попадут в зашифрованный файл. При необходимости уберите их в редакторе.",14.2,b.d.c.warning);
            }
            b.note("Пароль нужен на принимающем устройстве. Восстановить его из файла нельзя. Выберите длинную уникальную фразу и передайте её отдельно.");
        } else {
            b.note("Введите пароль от файла, затем выберите .zzzfp. Перед добавлением или заменой откроется сравнение. Для переноса достаточно самого файла и пароля.");
        }
        b.input("fp-password", &mut self.file.password, "Пароль", true, 1024);
        if save {
            b.input("fp-repeat", &mut self.file.repeat, "Повторите пароль", true, 1024);
        }
        if b.button(
            "choose-file",
            if save {
                "Выбрать место и сохранить"
            } else {
                "Выбрать файл и проверить"
            },
            true,
        ) {
            self.start_transfer(b, save);
        }
        if b.button("cancel-file", "Отмена", false) {
            self.back(b.ui.ctx());
        }
        b.note("Файл не содержит серверов, подписок, разрешений, браузерных данных и журнала восстановления. Максимум 64 КиБ. ZZZvpn не отправляет файл в сеть.");
        if b.app.demo {
            b.text(
                "Демо использует настоящие файлы .zzzfp по вашему выбору. Процесс импорта не меняет Windows.",
                13.5,
                b.d.c.warning,
            );
        }
    }
}
