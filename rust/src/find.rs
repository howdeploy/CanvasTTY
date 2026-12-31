use crate::*;
use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::{Boundary, Column, Direction, Point, Side},
    selection::{Selection, SelectionType},
    term::search::{Match, RegexIter, RegexSearch},
};

fn bar_layout(area: Rect, scale: f32) -> (Rect, Rect, bool) {
    let margin = (10. * scale).min(area.width().max(0.) * 0.05);
    let width = (area.width() - 2. * margin).clamp(0., 352. * scale);
    let bar = Rect::from_min_size(
        area.right_top() + vec2(-width - margin, 6. * scale),
        vec2(width, 38. * scale),
    );
    let inside = bar.shrink2(vec2(7., 6.) * scale);
    // In compact mode Enter, Shift+Enter and Escape still control the search.
    let compact = inside.width() < 180. * scale;
    let reserve = if !compact {
        148. * scale
    } else if inside.width() >= 64. * scale {
        32. * scale
    } else {
        0.
    };
    let entry = inside.with_max_x((inside.right() - reserve).max(inside.left()));
    (bar, entry, compact)
}
#[test]
fn narrow_terminal_keeps_the_find_field_visible() {
    let area = Rect::from_min_size(Pos2::ZERO, vec2(100., 180.));
    let (bar, entry, compact) = bar_layout(area, 1.);
    assert!(compact && area.contains_rect(bar) && bar.contains_rect(entry));
    assert!(entry.width() >= 32. && entry.right() < bar.right() - 26.);
}

#[derive(Default)]
pub struct Search {
    pattern: String,
    regex: Option<RegexSearch>,
    current: Option<Match>,
    position: usize,
    count: usize,
    refreshed: Option<Instant>,
    owner: Option<u64>,
    case: bool,
    expression: bool,
    error: bool,
    newest_first: bool,
}
impl Search {
    /// Global Escape, dropping a file and switching cards can all dismiss the overlay.
    pub fn sync_owner(&mut self, active: Option<u64>, cards: &[workspace::Card]) {
        if let Some(previous) = self.owner
            && active != Some(previous)
        {
            if let Some(session) = cards
                .iter()
                .find(|c| c.id == previous)
                .and_then(|c| c.session.as_ref())
            {
                session.term.lock().selection = None;
            }
            *self = Self::default();
        }
    }

    #[cfg(feature = "visual-tests")]
    pub fn test_query(&mut self, value: &str) {
        self.pattern = value.into();
        self.owner = None;
    }
    #[cfg(feature = "visual-tests")]
    pub fn test_result(&self) -> (usize, usize) {
        (self.position, self.count)
    }

    #[cfg(feature = "visual-tests")]
    pub fn matched(&self) -> bool {
        self.current.is_some()
    }
    fn compile(&mut self) {
        self.current = None;
        self.position = 0;
        self.count = 0;
        self.error = false;
        if self.pattern.is_empty() {
            self.regex = None;
            return;
        }
        let query = if self.expression {
            self.pattern.clone()
        } else {
            regex_syntax::escape(&self.pattern)
        };
        let flag = if self.case { "-i" } else { "i" };
        self.regex = RegexSearch::new(&format!("(?{flag}:{query})")).ok();
        self.error = self.regex.is_none();
    }
    fn advance<T: EventListener>(&mut self, t: &mut Term<T>, forward: bool) {
        let Some(regex) = self.regex.as_mut() else {
            t.selection = None;
            return;
        };
        let forward = forward != self.newest_first;
        let direction = if forward {
            Direction::Right
        } else {
            Direction::Left
        };
        let origin = if let Some(m) = &self.current {
            let point = if forward {
                m.end().add(t, Boundary::None, 1)
            } else {
                m.start().sub(t, Boundary::None, 1)
            };
            point.grid_clamp(t, Boundary::Grid)
        } else if forward {
            Point::new(t.topmost_line(), Column(0))
        } else {
            Point::new(t.bottommost_line(), t.last_column())
        };
        self.current = t.search_next(
            regex,
            origin,
            direction,
            if forward { Side::Left } else { Side::Right },
            None,
        );
        self.recount(t);
        if let Some(m) = &self.current {
            t.scroll_to_point(*m.start());
            // A match on the last physical row must not hide under the pinned prompt.
            let (_, pinned) = screen::pinned_rows(t);
            if pinned > 0 {
                let line = (m.start().line + pinned).min(t.bottommost_line());
                t.scroll_to_point(Point::new(line, m.start().column));
            }
            let mut selection = Selection::new(SelectionType::Simple, *m.start(), Side::Left);
            selection.update(*m.end(), Side::Right);
            t.selection = Some(selection);
        } else {
            t.selection = None
        }
    }
    fn recount<T: EventListener>(&mut self, t: &Term<T>) {
        self.count = 0;
        self.position = 0;
        let Some(regex) = &mut self.regex else {
            return;
        };
        let top = Point::new(t.topmost_line(), Column(0));
        let bottom = Point::new(t.bottommost_line(), t.last_column());
        for found in RegexIter::new(top, bottom, Direction::Right, t, regex) {
            self.count += 1;
            if self.current.as_ref() == Some(&found) {
                self.position = self.count;
            }
        }
        if self.newest_first && self.position > 0 {
            self.position = self.count + 1 - self.position;
        }
        self.refreshed = Some(Instant::now());
    }

    pub(crate) fn highlights<T: EventListener>(
        &mut self,
        t: &Term<T>,
        newest_first: bool,
    ) -> Vec<Match> {
        self.newest_first = newest_first;
        let Some(regex) = &mut self.regex else {
            return Vec::new();
        };
        let top = t.bottommost_line() - t.grid().display_offset();
        let bottom = Point::new(top, t.last_column());
        let first = Point::new(top + 1 - t.screen_lines(), Column(0));
        RegexIter::new(
            t.line_search_left(first),
            t.line_search_right(bottom),
            Direction::Right,
            t,
            regex,
        )
        .filter(|m| *m.end() >= first && *m.start() <= bottom)
        .collect()
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        id: u64,
        s: &session::Session,
        prefs: &serde_json::Value,
        area: Rect,
        z: f32,
    ) -> bool {
        let l = usize::from(prefs["locale"] == "en");
        let first = self.owner != Some(id);
        self.owner = Some(id);
        let scale = z.clamp(0.5, 1.35);
        let (r, entry, compact) = bar_layout(area, scale);
        let clip = area.intersect(ui.clip_rect());
        let mut close = false;
        ui.scope_builder(
            UiBuilder::new().id_salt(("terminal-find", id)).max_rect(r),
            |ui| {
                ui.set_clip_rect(clip);
                let p = ui.painter().clone();
                p.add(epaint::Shadow{
                    offset:[0,(10.*scale).round() as i8],
                    blur:(24.*scale).round() as u8,
                    spread:0,
                    color:Color32::from_rgba_unmultiplied(25,25,35,46),
                }.as_shape(r,9.*scale));
                p.rect(
                    r,
                    9. * scale,
                    Color32::from_rgba_unmultiplied(28, 30, 40, 245),
                    (1., Color32::from_white_alpha(36)),
                    StrokeKind::Inside,
                );
                let inside = r.shrink2(vec2(7.,6.) * scale);

                let edit_id = ui.id().with("query");
                let edge = if self.error {
                    Color32::LIGHT_RED
                } else if ui.memory(|m| m.has_focus(edit_id)) {
                    controls::palette(prefs).accent
                } else {
                    Color32::from_white_alpha(41)
                };
                p.rect(
                    entry,
                    6. * scale,
                    Color32::from_rgba_unmultiplied(15, 17, 24, 184),
                    (1., edge),
                    StrokeKind::Inside,
                );
                let shift_enter = ui.input(|i| i.events.iter().any(|e| {
                    matches!(e, Event::Key { key:Key::Enter, modifiers, pressed: true, .. } if modifiers.shift)
                }));
                let field = ui.put(
                    entry.shrink2(vec2(6., 4.) * scale),
                    TextEdit::singleline(&mut self.pattern)
                        .id(edit_id)
                        .frame(false)
                        .font(fonts::code(12. * scale))
                        .char_limit(512)
                        .hint_text(settings::text("terminalSearchPlaceholder", l)),
                );
                if first {
                    field.request_focus();
                }
                let mut options = false;
                field.context_menu(|ui| {
                    options |= ui
                        .checkbox(&mut self.case, ["Учитывать регистр", "Match case"][l])
                        .changed();
                    options |= ui
                        .checkbox(
                            &mut self.expression,
                            ["Регулярное выражение", "Regular expression"][l],
                        )
                        .changed();
                });
                let click = |n: usize, icon: &str, key: &str| {
                    let rect = Rect::from_min_size(
                        inside.right_top() - vec2((26. + 32. * n as f32) * scale, 0.),
                        Vec2::splat(26. * scale),
                    );
                    let res = ui
                        .interact(rect, ui.id().with(n), Sense::click())
                        .on_hover_text(settings::text(key, l))
                        .on_hover_cursor(CursorIcon::PointingHand);
                    p.rect_filled(
                        rect,
                        6. * scale,
                        Color32::from_white_alpha(if res.hovered() { 41 } else { 18 }),
                    );
                    glyph(&p, rect.center(), icon, 14. * scale, Color32::LIGHT_GRAY);
                    res.clicked()
                };
                let previous = !compact && click(2, "chevron-up", "terminalSearchPrevious");
                let next = !compact && click(1, "chevron-down", "terminalSearchNext");
                close = (inside.width()>=64.*scale && click(0, "close", "terminalSearchClose"))
                    || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
                let enter = (field.has_focus() || field.lost_focus())
                    && ui.input(|i| i.key_pressed(Key::Enter));
                let changed = first || field.changed() || options;
                if changed {
                    self.compile();
                }
                if changed || previous || next || enter {
                    let forward = !previous && !(enter && shift_enter);
                    let mut terminal = s.term.lock();
                    self.advance(&mut terminal, forward);
                    s.moved_viewport(&terminal, prefs["terminalEngine"] == "xterm");
                    if enter || next || previous {
                        field.request_focus();
                    }
                    ui.ctx().request_repaint();
                } else if self.regex.is_some() && self.refreshed.is_none_or(|t| t < s.last_output())
                {
                    if self
                        .refreshed
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(180))
                    {
                        let t = s.term.lock();
                        if let Some(range) = t.selection.as_ref().and_then(|sel| sel.to_range(&t)) {
                            self.current = Some(range.start..=range.end);
                        }
                        self.recount(&t);
                    } else {
                        ui.ctx().request_repaint_after(Duration::from_millis(180));
                    }
                }
                if !compact { let at = pos2(entry.right() + 29. * scale, r.center().y);
                p.text(
                    at,
                    Align2::CENTER_CENTER,
                    format!("{}/{}", self.position, self.count),
                    fonts::code(11. * scale),
                    if self.error {
                        Color32::LIGHT_RED
                    } else {
                        Color32::from_white_alpha(164)
                    },
                );
                }
                if close {
                    field.surrender_focus();
                }
            },
        );
        !close
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::{
        event::VoidListener,
        term::{Config, test::TermSize},
        vte::ansi::Processor,
    };
    #[test]
    fn ghostty_counts_newest_first_and_decorates_all_visible_hits() {
        let mut t = Term::new(Config::default(), &TermSize::new(25, 3), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut t, b"needle0\r\nline1\r\nline2\r\nneedle3\r\nneedle4");
        let mut find = Search {
            pattern: "needle".into(),
            ..Default::default()
        };
        find.compile();
        assert_eq!(find.highlights(&t, true).len(), 2);
        find.advance(&mut t, true);
        assert_eq!((find.position, find.count), (1, 3));
        assert_eq!(find.current.as_ref().unwrap().start().line.0, 2);
        find.advance(&mut t, true);
        assert_eq!((find.position, find.count), (2, 3));
        find.advance(&mut t, true);
        assert_eq!((find.position, find.count), (3, 3));
        assert_eq!(find.highlights(&t, true).len(), 1);
        find.advance(&mut t, true);
        assert_eq!((find.position, find.count), (1, 3));
        find.advance(&mut t, false);
        assert_eq!((find.position, find.count), (3, 3));
    }
    #[test]
    fn global_close_clears_query_for_reopen() {
        let mut search = Search {
            pattern: "temporary".into(),
            owner: Some(1),
            ..Default::default()
        };
        search.compile();
        search.sync_owner(Some(1), &[]);
        assert!(search.regex.is_some());
        search.sync_owner(None, &[]);
        assert!(search.regex.is_none() && search.owner.is_none() && search.pattern.is_empty());
    }

    #[test]
    fn match_above_prompt_remains_visible_when_scrolled_one_row() {
        use alacritty_terminal::grid::Scroll;
        let mut t = Term::new(Config::default(), &TermSize::new(25, 4), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut t, b"old\r\n1\r\n2\r\nneedle\r\n$ ");
        t.scroll_display(Scroll::Delta(1));
        assert_eq!(screen::pinned_rows(&t).1, 1);
        let mut find = Search {
            pattern: "needle".into(),
            ..Default::default()
        };
        find.compile();
        find.advance(&mut t, true);
        assert_eq!(t.grid().display_offset(), 0);
        assert_eq!(t.selection_to_string().unwrap(), "needle");
    }

    #[test]
    fn walks_scrollback_literal_regex_and_direction() {
        let mut t = Term::new(Config::default(), &TermSize::new(50, 3), VoidListener);
        let mut parser = Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new();
        parser.advance(
            &mut t,
            "один[1]\r\nвторая\r\nтри\r\nчетыре\r\nОДИН[1]".as_bytes(),
        );
        let mut find = Search {
            pattern: "один[1]".into(),
            ..Default::default()
        };
        find.compile();
        find.advance(&mut t, true);
        assert_eq!(t.selection_to_string().unwrap(), "один[1]");
        assert_eq!((find.position, find.count), (1, 2));
        assert!(t.grid().display_offset() > 0);
        find.advance(&mut t, true);
        assert_eq!(t.selection_to_string().unwrap(), "ОДИН[1]");
        assert_eq!((find.position, find.count), (2, 2));
        find.advance(&mut t, false);
        assert_eq!(t.selection_to_string().unwrap(), "один[1]");
        find.expression = true;
        find.pattern = "т.и".into();
        find.compile();
        find.advance(&mut t, true);
        assert_eq!(t.selection_to_string().unwrap(), "три");
        find.pattern = "[".into();
        find.compile();
        assert!(find.error);
    }
}
