//! Windows input smoke-test compiled only with installer + ui-audit.
//! All positions are read from the previous egui layout. No system input,
//! worker, file picker, service operation or elevation is used.
use super::*;

pub(super) struct Exercise {
    step: usize,
    next: Instant,
    press: Option<Pos2>,
}
impl Exercise {
    pub fn from_preview(open: Opening) -> Option<Self> {
        (open.preview && std::env::var_os("ZZZVPN_PREVIEW_INPUT_TEST").is_some()).then(|| Self {
            step: 0,
            next: Instant::now() + Duration::from_millis(900),
            press: None,
        })
    }
}
impl Setup {
    pub(super) fn exercise_input(&mut self, ctx: &Context, input: &mut RawInput) {
        let Some(test) = self.exercise.as_mut() else { return };
        assert!(self.preview && self.task.is_none() && self.state == State::Ready);
        input.focused = true;
        input.events.clear();
        let now = Instant::now();
        if now < test.next {
            ctx.request_repaint_after(test.next - now);
            return;
        }
        // The removed rotation shortcut and an external portrait resize
        // must both leave the controls in a usable landscape arrangement.
        if test.press.is_none() && test.step == 2 {
            assert!((62..=71).contains(&self.music_level));
            crate::fixture::screenshot(ctx, "slider");
            for pressed in [true, false] {
                input.events.push(Event::Key {
                    key: Key::O,
                    physical_key: Some(Key::O),
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::CTRL,
                });
            }
            test.step = 3;
            test.next = now + Duration::from_millis(650);
            ctx.request_repaint();
            return;
        }
        if test.press.is_none() && test.step == 5 {
            assert!(!self.confirm && crate::layout::landscape(ctx.viewport_rect().size()));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(700., 790.)));
            test.step = 6;
            test.next = now + Duration::from_millis(700);
            ctx.request_repaint();
            return;
        }
        let mut event = |point, pressed| {
            input.events.push(Event::PointerMoved(point));
            input.events.push(Event::PointerButton {
                pos: point,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        };
        let pause = if let Some(at) = test.press.take() {
            event(at, false);
            test.step += 1;
            if test.step == 1 { 950 } else { 370 }
        } else {
            let wide = crate::layout::landscape(ctx.viewport_rect().size());
            let hit = |id| {
                let r = ctx.read_response(id).expect("preview control missing");
                assert!(ctx.viewport_rect().contains_rect(r.rect));
                r
            };
            let tools = |index: usize| hit(Id::unique(("tools", index))).rect.center();
            let button = |key: &str| hit(Id::unique(key)).rect.center();
            let at = match test.step {
                0 => {
                    assert!(!self.prefs.light && wide);
                    assert_eq!(self.music_level, 1);
                    assert!(ctx.read_response(Id::unique(("tools", 4usize))).is_none());
                    tools(1)
                }
                1 => {
                    assert!(self.prefs.light && self.prefs.mute);
                    let bar = hit(Id::unique("install-level")).rect;
                    bar.left_center() + vec2(bar.width() * 0.65, 0.)
                }
                3 => {
                    assert!(wide);
                    crate::fixture::screenshot(ctx, "horizontal");
                    let target = hit(Id::unique("setup-remove"));
                    if !self.present.removable() {
                        assert!(!target.sense.senses_click());
                        test.step = 5;
                        test.next = now;
                        ctx.request_repaint();
                        return;
                    } else {
                        assert!(target.sense.senses_click());
                        target.rect.center()
                    }
                }
                4 => {
                    assert!(self.confirm && wide);
                    crate::fixture::screenshot(ctx, "confirm");
                    let cancel = button("cancel-removal");
                    let remove = button("confirm-removal");
                    assert!(remove.y > cancel.y + 30.);
                    cancel
                }
                _ => {
                    assert!(!self.confirm && wide && self.prefs.light && (62..=71).contains(&self.music_level));
                    let size = ctx.viewport_rect().size();
                    assert!(size.x + 2. >= size.y * MIN_ASPECT, "{size:?}");
                    assert!(self.preview && self.task.is_none());
                    std::fs::write(
                        "review.txt",
                        format!(
                            "preview=true initial=1 volume={} landscape=true confirm=false task=false",
                            self.music_level
                        ),
                    )
                    .unwrap();
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    return;
                }
            };
            event(at, true);
            test.press = Some(at);
            105
        };
        test.next = now + Duration::from_millis(pause);
        ctx.request_repaint_after(Duration::from_millis(pause));
    }
}
