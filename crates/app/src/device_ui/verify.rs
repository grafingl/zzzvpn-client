use super::*;
use zzzvpn_core::device::report::{Report, Row};

const HEAD: [&str; 7] =
    ["Параметр", "Где действует", "До подключения", "Запрошено", "Сейчас", "Как проверено", "Статус"];

fn ink(code: ResultCode, c: Palette) -> Ink {
    match code {
        ResultCode::Error | ResultCode::Denied => c.warning,
        ResultCode::Partial | ResultCode::Restart | ResultCode::External => {
            if c.light {
                rgb(0x9c4800)
            } else {
                ORANGE
            }
        }
        ResultCode::Applied | ResultCode::Restored => {
            if c.light {
                rgb(0x376d00)
            } else {
                LIME
            }
        }
        _ => c.muted,
    }
}
fn preview(v: &View) -> Vec<Row> {
    let Some(p) = pick(&v.device) else { return Vec::new() };
    Field::all()
        .map(|field| {
            let r = p.rule(field);
            let requested = if field == Field::Network || field.transport() {
                network(v).coverage().into()
            } else if field == Field::AutoZone {
                "По режиму пояса".into()
            } else if field == Field::Hardware {
                "Оставить как есть".into()
            } else {
                r.describe(field)
            };
            Row {
                field,
                before: "—".into(),
                requested,
                current: "—".into(),
                method: "Нет замера".into(),
                source: "Профиль".into(),
                timestamp: 0,
                status: ResultCode::Unverified,
                hint: if r.mode == Mode::Keep { String::new() } else { editor::explanation(field).into() },
            }
        })
        .collect()
}
fn values<'a>(row: &'a Row, ip: Option<&'a str>, point: Option<&'a str>) -> [&'a str; 7] {
    let f = row.field;
    let requested = if f == Field::Location && row.requested.starts_with("Вручную") {
        point.unwrap_or(&row.requested)
    } else {
        &row.requested
    };
    let now = if f == Field::Network {
        ip
    } else if f == Field::Location && !row.requested.starts_with("Вручную") {
        point
    } else {
        None
    };
    [f.label(), f.scope(), &row.before, requested, now.unwrap_or(&row.current), &row.method, row.status.label()]
}
fn column_widths(group: Option<usize>) -> [f32; 7] {
    match group {
        Some(0) => [0.34, 0.31, 0.35, 0., 0., 0., 0.],
        Some(1) => [0.34, 0., 0., 0.33, 0.33, 0., 0.],
        Some(_) => [0.34, 0., 0., 0., 0., 0.34, 0.32],
        None => [0.144, 0.131, 0.133, 0.145, 0.137, 0.162, 0.148],
    }
}
fn draw_cells(d: &Canvas, y: f32, width: f32, cells: [&str; 7], code: Option<ResultCode>, group: Option<usize>) -> f32 {
    let header = code.is_none();
    let proportions = column_widths(group);
    let mut left = 0.;
    let mut height = if header { 39f32 } else { 42. };
    let mut layout = Vec::new();
    for (i, (text, part)) in cells.into_iter().zip(proportions).enumerate() {
        if part == 0. {
            continue;
        }
        let w = part * width;
        let color = if header {
            BLACK
        } else if i == 6 {
            ink(code.unwrap(), d.c)
        } else if i == 1 || i == 5 {
            d.c.muted
        } else {
            d.c.text
        };
        let font = FontId::proportional((if header { 12.8 } else { 12.6 }) * d.k * d.font);
        let galley = d.p.layout(text.to_owned(), font, color, (w - 14.) * d.k);
        height = height.max(galley.size().y / d.k + 14.);
        layout.push((left + 7., galley, color));
        left += w;
    }
    d.fill(d.rect(0., y, width, height), if header { 10. } else { 7. }, if header { YELLOW } else { d.c.raised });
    for (x, g, c) in layout {
        d.p.galley(d.xy(x, y + (height - g.size().y / d.k) * 0.5), g, c);
    }
    height
}
fn detail(row: &Row) -> String {
    let source = if row.timestamp == 0 {
        row.source.clone()
    } else {
        format!("{}  ·  {}", row.source, crate::groups::local(row.timestamp, true))
    };
    if row.hint.is_empty() { source } else { format!("{source}   /   {}", row.hint) }
}
impl Panel {
    fn ask(&mut self, b: &Body<'_>) {
        let token = TICKET.fetch_add(1, Ordering::Relaxed);
        self.pending = Some(token);
        self.saving = None;
        b.app.send(Action::VerifyDevice(token));
    }
    pub(super) fn open_verify(&mut self, b: &Body<'_>) {
        self.go(Page::Verify);
        self.cards = false;
        self.columns = 2;
        if b.v.status.phase == Phase::Connected && b.v.device.enabled && b.v.status.exit.is_some() {
            self.ask(b)
        }
    }
    pub(super) fn verify(&mut self, b: &mut Body<'_>) {
        let v = b.v;
        let report = &v.status.device;
        let live = v.status.phase == Phase::Connected;
        let visible = live || report.id == Some(v.device.selected) && v.device.entries.contains_key(&v.device.selected);
        let checked = visible && !report.rows.is_empty();
        let c = b.d.c;
        let line = if b.app.demo && !live && !v.status.phase.is_active() {
            "Демо · VPN выключен"
        } else if b.app.demo {
            "Демо · имитация подключения"
        } else if live {
            "VPN подключён"
        } else if v.status.phase == Phase::Connecting {
            "VPN подключается"
        } else {
            "VPN выключен"
        };
        b.text(format!("{line}   /   {}", caption(v)), 15.6, c.text);
        if !live && checked {
            b.note(format!("Последний завершённый сеанс   /   {}", report.name));
        }
        if (visible || report.state == State::Restoring) && !report.note.is_empty() {
            b.note(&report.note);
        }
        if !checked {
            b.note("Пока нет наблюдений. Ниже показаны запрошенные настройки. Дождитесь подтверждённого выхода с включённым профилем.");
        }
        if report.multiple_users {
            b.text("Часовой пояс общий для всех сеансов Windows.", 13.5, c.warning);
        }
        if checked && live {
            b.note(report.route.description());
        }
        let show_label = if self.show {
            "Скрыть IP и координаты"
        } else {
            "Показать IP и координаты"
        };
        let layout = if self.cards { "Таблица" } else { "Список" };
        if live && checked {
            match b.buttons("verify", &["Перечитать", show_label, layout], if b.small() { 1 } else { 3 }, None)
            {
                Some(0) => self.ask(b),
                Some(1) => self.show = !self.show,
                Some(2) => self.cards = !self.cards,
                _ => {}
            }
        } else if b.button("v-layout", layout, false) {
            self.cards = !self.cards;
        }
        let address = v.status.exit.as_ref().filter(|_| live && checked && self.show).map(|e| e.ip.to_string());
        let point = v
            .status
            .exit
            .as_ref()
            .filter(|_| live && checked && self.show)
            .and_then(|e| Report::coordinates_for_reveal(&v.device.active()?, e))
            .map(|fix| fix.display());
        let empty;
        let rows = if checked {
            &report.rows
        } else {
            empty = preview(v);
            &empty
        };
        if checked && !report.engines.is_empty() {
            if b.button(
                "engines",
                if self.expanded {
                    "Свернуть совместимость"
                } else {
                    "Приложения и версии"
                },
                false,
            ) {
                self.expanded = !self.expanded;
            }
            if self.expanded {
                if b.button("verify-lab", "Сохранить BrowserCheck.html", false) {
                    self.save_lab();
                }
                for e in &report.engines {
                    b.text(format!("{}   /   {}", e.app, e.version), 14., c.text);
                    b.note(&e.note);
                }
            }
        }
        if self.cards {
            for row in rows {
                let fields = values(row, address.as_deref(), point.as_deref());
                b.section(fields[0]);
                b.text(format!("{}   ·   {}", fields[6], fields[1]), 13.5, ink(row.status, c));
                for (title, value) in HEAD[2..6].iter().zip(&fields[2..6]) {
                    b.text(format!("{title}   /   {value}"), 13.4, c.text);
                }
                b.note(detail(row));
            }
            return;
        }
        let narrow = b.width < 865.;
        if narrow && let Some(i) = b.buttons("columns", &["До VPN", "Сейчас", "Проверка"], 3, Some(self.columns))
        {
            self.columns = i;
            b.app.audio.play(Cue::Tab);
        }
        let group = narrow.then_some(self.columns);
        let width = b.width;
        let d = b.d.shift(0., b.y);
        let header = if narrow { 54. } else { 46. };
        let mut y = header + 6.;
        for row in rows {
            let cells = values(row, address.as_deref(), point.as_deref());
            y += draw_cells(&d, y, width, cells, Some(row.status), group) + 5.;
            let g = d.p.layout(detail(row), FontId::proportional(11.9 * d.k * d.font), c.muted, (width - 17.) * d.k);
            let h = g.size().y / d.k;
            d.p.galley(d.xy(7., y), g, c.muted);
            y += h + 12.;
        }
        let top = ((b.ui.clip_rect().top() - d.o.y) / d.k).max(0.).min((y - header).max(0.));
        draw_cells(&d, top, width, HEAD, None, group);
        b.y += y + 13.;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_seven_columns_are_reachable_in_portrait_with_the_field_always_visible() {
        let mut covered = [false; 7];
        for i in 0..3 {
            let widths = column_widths(Some(i));
            assert!(widths[0] > 0.);
            assert!((widths.iter().sum::<f32>() - 1.).abs() < 0.001);
            for (cell, size) in covered.iter_mut().zip(widths) {
                *cell |= size > 0.;
            }
        }
        assert!(covered.into_iter().all(|v| v));
    }
    #[test]
    fn hidden_location_has_no_literal_and_table_has_seven_columns() {
        let mut v = View::default();
        let list = std::sync::Arc::make_mut(&mut v.device);
        let mut r = Rule::with(Mode::Manual, Field::Location);
        r.value = "47.81234 3.12456 4500".into();
        list.entries.get_mut(&1).unwrap().rules.insert(Field::Location, r);
        let rows = preview(&v);
        let row = rows.iter().find(|r| r.field == Field::Location).unwrap();
        let fields = values(row, None, None);
        assert_eq!(fields.len(), 7);
        assert!(!fields.join(" ").contains("47.81234"));
        assert!(!detail(row).contains("3.12456"));
    }
}
