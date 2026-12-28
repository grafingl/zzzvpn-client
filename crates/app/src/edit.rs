//! Text entry is handled before deciding what to submit. No input is logged.
use crate::audio::{Audio, Cue};
use eframe::egui::*;

fn sound(events: &[Event], changed: bool) -> Option<Cue> {
    if !changed {
        return None;
    }
    events.iter().rev().find_map(|event| match event {
        Event::Text(_) | Event::Paste(_) | Event::Ime(ImeEvent::Commit(_)) => Some(Cue::Typing),
        Event::Cut | Event::Key { key: Key::Backspace | Key::Delete, pressed: true, .. } => Some(Cue::Erase),
        Event::Key { key: Key::Enter, pressed: true, .. } => Some(Cue::Typing),
        _ => None,
    })
}

pub fn feedback(audio: &mut Audio, response: &Response) {
    if let Some(cue) = response.ctx.input(|i| sound(&i.raw.events, response.changed())) {
        audio.play(cue);
    }
}

pub fn field_id() -> Id {
    Id::unique("protected-link")
}
pub fn clear_history(ctx: &Context) {
    let id = field_id();
    ctx.memory_mut(|m| m.surrender_focus(id));
    TextEdit::store_state(ctx, id, Default::default());
}
pub fn link_field(ui: &mut Ui, buf: &mut String, reveal: bool, k: f32) -> (Response, bool) {
    let id = field_id();
    let first = ui.ctx().read_response(id).is_none();
    if first {
        ui.memory_mut(|m| m.request_focus(id));
    }
    let submit = ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter));
    let res = ui.add(
        TextEdit::multiline(buf)
            .id(id)
            .password(!reveal)
            .frame(Frame::NONE)
            .desired_rows(3)
            .desired_width(ui.available_width())
            .font(FontId::proportional(16. * k))
            .hint_text(if reveal {
                "Ссылка на сервер или подписку"
            } else {
                "Ссылка скрыта при вводе"
            }),
    );
    // The click that opened the dialog was outside this rect. TextEdit can
    // revoke focus during that same pass, so grant it again after consumption.
    if first && res.enabled() {
        res.request_focus();
    }
    (res, submit)
}

#[cfg(test)]
pub fn simulate_input(url: &str, paste: bool, shortcut: bool, visible: bool) -> String {
    input_boundaries(url, paste, shortcut, visible).1
}
#[cfg(test)]
pub fn input_boundaries(url: &str, paste: bool, shortcut: bool, visible: bool) -> (String, String) {
    let mut at_start = None;
    let ctx = Context::default();
    let mut buffer = String::new();
    let mut observed = false;
    let mut enter = |events: Vec<Event>, visible: bool| {
        let input = RawInput { events, focused: true, ..Default::default() };
        let mut frame = ctx.run_ui(input, |ui| {
            if ui.input(|i| i.key_pressed(Key::Enter)) && at_start.is_none() {
                at_start = Some(buffer.clone());
            }
            let (_, commit) = link_field(ui, &mut buffer, visible, 1.);
            observed |= commit;
        });
        frame.textures_delta.clear();
    };
    enter(vec![], false);
    let mut last = if paste {
        vec![Event::Paste(url.to_owned())]
    } else {
        let mut chars = url.chars().peekable();
        while let Some(c) = chars.next() {
            if chars.peek().is_none() {
                break;
            }
            enter(vec![Event::Text(c.to_string())], visible);
        }
        vec![Event::Text(url.chars().next_back().unwrap().to_string())]
    };
    if shortcut {
        last.push(Event::Key {
            key: Key::Enter,
            physical_key: Some(Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::CTRL,
        });
    }
    enter(last, visible);
    enter(vec![], !visible);
    assert_eq!(observed, shortcut);
    assert!(buffer == url, "field value changed");
    (at_start.unwrap_or_default(), buffer)
}
#[test]
fn same_frame_and_mask_do_not_change_request() {
    let url = "https://example.invalid/xX+aB=%2b?Key=Ab+/t=&z=42";
    for paste in [true, false] {
        for ctrl in [true, false] {
            for show in [true, false] {
                let actual = simulate_input(url, paste, ctrl, show);
                assert!(zzzvpn_core::import::recognize(&actual).unwrap().subscriptions[0] == url);
            }
        }
    }
    let (typed, final_text) = input_boundaries(url, false, true, false);
    assert!(typed.len() + 1 == final_text.len());
    let (before_paste, _) = input_boundaries(url, true, true, false);
    assert!(before_paste.is_empty());
    let list = format!("{url}\n{url}");
    assert!(simulate_input(&list, true, true, false) == list);
}
#[test]
fn typing_requires_an_edit_and_never_uses_character_identity() {
    for s in ["й", "A", "文"] {
        assert_eq!(sound(&[Event::Text(s.into())], true), Some(Cue::Typing));
        assert_eq!(sound(&[Event::Text(s.into())], false), None);
    }
    assert_eq!(sound(&[Event::Paste("abc".into())], true), Some(Cue::Typing));
    assert_eq!(sound(&[Event::Ime(ImeEvent::Commit("abc".into()))], true), Some(Cue::Typing));
    assert_eq!(sound(&[Event::Cut], true), Some(Cue::Erase));
    assert_eq!(sound(&[], true), None);
    assert_eq!(sound(&[Event::PointerMoved(pos2(0., 0.))], true), None);
}
