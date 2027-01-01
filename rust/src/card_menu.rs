use crate::*;

pub enum CardMenu {
    Rename {
        card: u64,
        initial: String,
        draft: String,
        first: bool,
    },
    Options {
        card: u64,
        first: bool,
    },
}
fn menu_origin(at: Pos2, screen: Rect, size: Vec2) -> Pos2 {
    let min = screen.min + vec2(5., 4.);
    at.clamp(min, (screen.max - size - Vec2::splat(6.)).max(min))
}

#[test]
fn tiny_windows_keep_menu_clamps_ordered() {
    let screen = Rect::from_min_size(pos2(30., 25.), vec2(140., 30.));
    assert_eq!(
        menu_origin(pos2(200., 120.), screen, vec2(257., 196.)),
        pos2(35., 29.)
    );
}

fn commit(c: &mut Card, initial: &str, draft: &str) -> bool {
    let value = draft.trim();
    if value.is_empty() || value == initial.trim() {
        return false;
    }
    c.name = value.chars().take(80).collect();
    c.title_customized = true;
    true
}
impl CardMenu {
    pub fn toggle(menu: &mut Option<Self>, id: u64) {
        *menu = if matches!(menu,Some(Self::Options{card,..}) if *card==id) {
            None
        } else {
            Some(Self::Options {
                card: id,
                first: true,
            })
        };
    }
    pub fn rename(c: &Card) -> Self {
        let initial = card_summary::title(c).into_owned();
        Self::Rename {
            card: c.id,
            draft: initial.clone(),
            initial,
            first: true,
        }
    }
}
impl Canvas {
    pub fn card_options(&mut self, ctx: &Context) {
        let Some(mut menu) = self.card_menu.take() else {
            return;
        };
        let id = match &menu {
            CardMenu::Rename { card, .. } | CardMenu::Options { card, .. } => *card,
        };
        let Some(c) = self
            .w
            .cards
            .iter_mut()
            .find(|c| c.id == id && border::terminal(c))
        else {
            return;
        };
        let l = usize::from(self.w.prefs["locale"] == "en");
        let colors = controls::palette(&self.w.prefs);
        let mut changed = false;
        let mut close = false;
        let screen = ctx.screen_rect().with_min_y(crate::titlebar::height(ctx));
        let full = self.full == Some(id);
        let z = if full { 1. } else { self.w.zoom };
        let bounds = if full {
            screen
        } else {
            Rect::from_min_size(self.origin + Vec2::from(c.xy) * z, Vec2::from(c.wh) * z)
        };
        let escape = ctx.input(|i| i.key_pressed(Key::Escape));
        match &mut menu {
            CardMenu::Rename {
                initial,
                draft,
                first,
                ..
            } => {
                let widget = Id::new(("terminal-name", id));
                let size = vec2((bounds.width() - 112. * z).clamp(142., 360.), 32.);
                let left = bounds.left() + 58. * z;
                let y = if full {
                    screen.top() + 8.
                } else {
                    bounds.top() + 27. * z - size.y * 0.5
                };
                let start = menu_origin(pos2(left, y), screen, size);
                if *first {
                    let mut state = text_edit::TextEditState::default();
                    state.cursor.set_char_range(Some(text::CCursorRange::two(
                        text::CCursor::new(0),
                        text::CCursor::new(draft.chars().count()),
                    )));
                    state.store(ctx, widget);
                    ctx.memory_mut(|m| m.request_focus(widget));
                }
                let field = Area::new(Id::new("card-title-editor"))
                    .fixed_pos(start)
                    .order(Order::Foreground)
                    .fade_in(false)
                    .movable(false)
                    .show(ctx, |ui| {
                        let shape = Rect::from_min_size(ui.cursor().min, size);
                        ui.painter().rect_filled(shape, 7., colors.base);
                        ui.painter().rect_stroke(
                            shape,
                            7.,
                            (1., colors.accent),
                            StrokeKind::Inside,
                        );
                        ui.put(
                            shape.shrink2(vec2(9., 5.)),
                            TextEdit::singleline(draft)
                                .id(widget)
                                .font(fonts::code(12.))
                                .frame(false)
                                .char_limit(80)
                                .text_color(Color32::WHITE)
                                .hint_text(settings::text("renameWindow", l)),
                        )
                    })
                    .inner;
                if *first {
                    field.request_focus();
                }
                if escape {
                    close = true;
                } else if ctx.input(|i| i.key_pressed(Key::Enter))
                    || !*first && (field.lost_focus() || field.clicked_elsewhere())
                {
                    changed = commit(c, initial, draft);
                    close = true;
                }
                if close {
                    ctx.memory_mut(|m| m.surrender_focus(widget));
                }
                *first &= !field.enabled();
            }
            CardMenu::Options { first, .. } => {
                let width = (screen.width() - 11.).clamp(48., 257.);
                let origin = menu_origin(
                    pos2(
                        bounds.right() - width - 12.,
                        bounds.top() + if full { 6. } else { 60. * z },
                    ),
                    screen,
                    vec2(width, 190.),
                );
                let response = Area::new(Id::new(("terminal-options", id)))
                    .order(Order::Foreground)
                    .fixed_pos(origin)
                    .constrain_to(screen.shrink(4.))
                    .movable(false)
                    .show(ctx, |ui| {
                        Frame::popup(ui.style())
                            .fill(colors.base)
                            .stroke((1., colors.fg.gamma_multiply(0.16)))
                            .corner_radius(10.)
                            .inner_margin(11)
                            .show(ui, |ui| {
                                ui.set_width(width - 24.);
                                ui.visuals_mut().override_text_color = Some(colors.fg);
                                ui.spacing_mut().item_spacing = vec2(7., 7.);
                                ScrollArea::vertical()
                                    .max_height((screen.height() - 36.).max(100.))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(
                                                settings::text("terminalPadding", l).to_uppercase(),
                                            )
                                            .font(fonts::strong(11.))
                                            .color(colors.muted),
                                        );
                                        changed |= controls::terminal_padding(
                                            ui,
                                            &mut self.w.prefs,
                                            l,
                                            colors,
                                            true,
                                        );
                                        if matches!(
                                            self.w.prefs["sessionRestoreMode"].as_str(),
                                            Some("reopen" | "continue")
                                        ) && controls::check(
                                            ui,
                                            &mut c.restart.skip,
                                            settings::text("cardSkipRestore", l),
                                            colors.accent,
                                        ) {
                                            changed = true;
                                            close = true;
                                        }
                                        ui.separator();
                                        ui.collapsing(
                                            ["Шрифт и история", "Font and history"][l],
                                            |ui| {
                                                ui.label(["Размер шрифта", "Font size"][l]);
                                                let mut font = f64::from(self.w.font);
                                                let label = format!("{font:.0} px");
                                                if controls::slider(
                                                    ui,
                                                    &mut font,
                                                    10.0..=26.,
                                                    1.,
                                                    &label,
                                                    colors,
                                                )
                                                .changed()
                                                {
                                                    self.w.font = font as f32;
                                                    changed = true
                                                }
                                                ui.label(
                                                    ["История новых сессий", "New session history"]
                                                        [l],
                                                );
                                                let mut history = self.w.history as f64;
                                                let label = self.w.history.to_string();
                                                if controls::slider(
                                                    ui,
                                                    &mut history,
                                                    0.0..=5000.,
                                                    1.,
                                                    &label,
                                                    colors,
                                                )
                                                .changed()
                                                {
                                                    self.w.history = history as usize;
                                                    changed = true
                                                }
                                            },
                                        );
                                    });
                            });
                    });
                close |= escape || !*first && response.response.clicked_elsewhere();
                *first = false;
            }
        }
        if !close {
            self.card_menu = Some(menu);
        }
        if changed {
            self.changed(ctx)
        }
    }
}
