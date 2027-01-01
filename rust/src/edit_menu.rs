//! The secondary-click menu is bound to the TextEdit under the pointer. Events
//! go to that editor on the next pass, keeping its normal IME and undo handling.
use eframe::egui::*;

#[derive(Default)]
pub(crate) struct Menu {
    target: Option<Id>,
    protected: bool,
    next: Option<(Id, Event)>,
    selection: Option<(Id, eframe::egui::text::CCursorRange)>,
}
pub(crate) fn sensitive(response: &Response) {
    if response.secondary_clicked() {
        response
            .ctx
            .data_mut(|d| d.insert_temp(response.id.with("masked"), true));
    }
}
impl Menu {
    pub(crate) fn active(&self) -> bool {
        self.target.is_some()
    }
    pub fn begin(&mut self, ctx: &Context) {
        // TextEdit normally collapses the selection on any pointer press.
        if ctx.input(|i| i.pointer.button_pressed(PointerButton::Secondary)) {
            self.selection = ctx.memory(|m| m.focused()).and_then(|id| {
                let range = TextEdit::load_state(ctx, id)?.cursor.char_range()?;
                (!range.is_empty()).then_some((id, range))
            });
        }
        if let Some((id, event)) = self.next.take()
            && ctx.memory(|m| m.has_focus(id))
            && ctx.read_response(id).is_some_and(|r| r.enabled())
        {
            ctx.input_mut(|i| i.events.insert(0, event))
        }
    }
    pub fn show(&mut self, ctx: &Context, l: usize) {
        if ctx.input(|i| i.pointer.secondary_clicked()) {
            let clicked = ctx.interaction_snapshot(|v| v.clicked);
            self.target = clicked.filter(|id| TextEdit::load_state(ctx, *id).is_some());
            self.protected = self.target.is_some_and(|id| {
                ctx.data_mut(|d| d.remove_temp::<bool>(id.with("masked")) == Some(true))
            });
            if let Some((id, range)) = self.selection.take()
                && self.target == Some(id)
                && let Some(mut state) = TextEdit::load_state(ctx, id)
            {
                state.cursor.set_char_range(Some(range));
                TextEdit::store_state(ctx, id, state);
            }
        }
        let Some(id) = self.target else { return };
        let Some(field) = ctx.read_response(id).filter(|r| r.enabled()) else {
            self.target = None;
            return;
        };
        let selected = TextEdit::load_state(ctx, id)
            .and_then(|s| s.cursor.char_range())
            .is_some_and(|r| !r.is_empty());
        let protected = self.protected;
        let menu = field.context_menu(|ui| {
            ui.set_min_width(164.);
            ui.spacing_mut().interact_size.y = 28.;
            let clicked = |ui: &mut Ui, enabled: bool, labels: [&str; 2]| {
                ui.add_enabled(enabled, Button::new(labels[l]).frame(false))
                    .clicked()
            };
            let mut event = None;
            if clicked(ui, selected && !protected, ["Вырезать", "Cut"]) {
                event = Some(Event::Cut)
            }
            if clicked(ui, selected && !protected, ["Скопировать", "Copy"]) {
                event = Some(Event::Copy)
            }
            if clicked(ui, true, ["Вставить", "Paste"]) {
                field.request_focus();
                ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
                ui.close();
            }
            ui.separator();
            if clicked(ui, true, ["Выбрать все", "Select All"]) {
                event = Some(Event::Key {
                    key: Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::COMMAND,
                });
            }
            if let Some(event) = event {
                field.request_focus();
                self.next = Some((id, event));
                ui.close();
                ctx.request_repaint();
            }
        });
        if menu.is_none() {
            self.target = None
        }
    }
}

#[test]
fn protected_input_keeps_selection_but_disables_cut_and_copy() {
    let ctx = Context::default();
    let mut menu = Menu::default();
    let mut text = "synthetic fixture".to_owned();
    let mut time = 0.;
    let mut draw = |events| {
        time += 0.15;
        let output = ctx.run(
            RawInput {
                events,
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(550., 275.))),
                ..Default::default()
            },
            |ctx| {
                menu.begin(ctx);
                CentralPanel::default().show(ctx, |ui| {
                    let field = ui.add(
                        TextEdit::singleline(&mut text)
                            .password(true)
                            .id_salt("fake-password"),
                    );
                    sensitive(&field);
                    if ctx.cumulative_frame_nr() == 0 {
                        field.request_focus();
                    }
                });
                menu.show(ctx, 1);
            },
        );
        assert!(
            !output
                .platform_output
                .commands
                .iter()
                .any(|c| matches!(c, OutputCommand::CopyText(_)))
        );
        crate::ui_tests::labels(&output)
    };
    draw(vec![]);
    draw(vec![Event::Key {
        key: Key::A,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    }]);
    let here = pos2(56., 17.);
    draw(vec![Event::PointerMoved(here)]);
    for pressed in [true, false] {
        draw(vec![Event::PointerButton {
            pos: here,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
    draw(vec![]);
    let labels = draw(vec![]);
    let cut = labels
        .iter()
        .find(|(word, _)| word == "Cut")
        .unwrap()
        .1
        .center();
    draw(vec![Event::PointerMoved(cut)]);
    for pressed in [true, false] {
        draw(vec![Event::PointerButton {
            pos: cut,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
    draw(vec![]);
    assert_eq!(text, "synthetic fixture");
    assert!(menu.protected);
}
