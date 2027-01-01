use crate::session::{
    Session,
    keyboard::{Keys, key},
    links, mouse,
};
use alacritty_terminal::{
    Term,
    event::{EventListener, WindowSize},
    grid::Scroll,
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{TermMode, cell::Flags, color::Colors},
    vte::ansi::{Color, CursorShape, NamedColor, Rgb},
};
use eframe::egui::*;

#[derive(Default, Clone, Copy)]
pub(crate) struct Palette {
    pub(crate) xterm: bool,
    lilac: bool,
    night: bool,
    custom: Colors,
}

impl Palette {
    pub(crate) fn from_prefs(prefs: &serde_json::Value) -> Self {
        Self {
            xterm: prefs["terminalEngine"] == "xterm",
            lilac: prefs["palette"] == "lilac",
            night: prefs["palette"] == "night",
            custom: Colors::default(),
        }
    }
    pub(crate) fn rgb(&self, i: usize) -> Rgb {
        if let Some(value) = self.custom[i] {
            return value;
        }
        let palette = if self.xterm {
            [
                0x2e3436, 0xcc0000, 0x4e9a06, 0xc4a000, 0x3465a4, 0x75507b, 0x06989a, 0xd3d7cf,
                0x555753, 0xef2929, 0x8ae234, 0xfce94f, 0x729fcf, 0xad7fa8, 0x34e2e2, 0xeeeeec,
            ]
        } else {
            [
                0x1d1f21, 0xcc6666, 0xb5bd68, 0xf0c674, 0x81a2be, 0xb294bb, 0x8abeb7, 0xc5c8c6,
                0x666666, 0xd54e53, 0xb9ca4a, 0xe7c547, 0x7aa6da, 0xc397d8, 0x70c0b1, 0xeaeaea,
            ]
        };
        let n = match i {
            0..=15 => palette[i],
            16..=231 => {
                let x = i - 16;
                let v = |k: usize| [0, 95, 135, 175, 215, 255][k % 6];
                v(x / 36) << 16 | v(x / 6) << 8 | v(x)
            }
            232..=255 => (8 + 10 * (i - 232)) * 0x010101,
            257 if self.night => 0x171a24,
            257 => 0x202430,
            258 if self.lilac => 0xbfc9ee,
            258 => 0xb8cf99,
            259..=266 => palette[i - 259],
            _ => 0xf7f4ec,
        };
        Rgb {
            r: (n >> 16) as u8,
            g: (n >> 8) as u8,
            b: n as u8,
        }
    }
    pub(crate) fn color(&self, c: Color) -> Color32 {
        let r = match c {
            Color::Spec(c) => c,
            Color::Named(c) => self.rgb(c as usize),
            Color::Indexed(i) => self.rgb(i as usize),
        };
        Color32::from_rgb(r.r, r.g, r.b)
    }
}

pub fn size(rect: Rect, font: f32) -> WindowSize {
    // Before the first frame, use the default monospaced face at scale 1.
    grid_size(rect.size(), vec2(font * 0.602, font * 1.2).round(), 1.)
}

fn grid_size(area: Vec2, pixels: Vec2, dpr: f32) -> WindowSize {
    // Only absorb floating point drift from zoom and DPI conversion.
    let counts = area * dpr / pixels + Vec2::splat(0.0001);
    WindowSize {
        num_cols: counts.x.clamp(20., 400.) as u16,
        num_lines: counts.y.clamp(5., 200.) as u16,
        cell_width: pixels.x as u16,
        cell_height: pixels.y as u16,
    }
}

fn metrics(
    area: Vec2,
    measured: Vec2,
    font: f32,
    dpr: f32,
    xterm_padding: Option<Vec2>,
) -> (WindowSize, Vec2) {
    let dpr = dpr.clamp(1., 4.);
    // Round in device pixels before applying canvas zoom, as in Ghostty's glyph atlas.
    let (available, pixels) = if let Some(padding) = xterm_padding {
        // FitAddon measures the whole parent box and reserves a 14px scrollbar.
        (
            area + padding * 2. - vec2(14., 0.),
            vec2(
                (measured.x * dpr).floor(),
                ((measured.y.round() * dpr).ceil() * 1.2).floor(),
            ),
        )
    } else {
        (area, (vec2(measured.x, font * 1.2) * dpr).round())
    };
    let pixels = pixels.max(vec2(4., 8.));
    (grid_size(available, pixels, dpr), pixels / dpr)
}

// Preserve the paste gesture even when the native clipboard contains only an image.
pub(crate) fn clipboard_paste() -> Event {
    Event::Paste(
        arboard::Clipboard::new()
            .and_then(|mut c| c.get_text())
            .unwrap_or_default(),
    )
}

fn paste(s: &str, mode: TermMode) -> String {
    let clean = s.replace(['\x1b', '\0'], "").replace("\r\n", "\n");
    if mode.contains(TermMode::BRACKETED_PASTE) {
        format!("\x1b[200~{clean}\x1b[201~")
    } else {
        clean.replace('\n', "\r")
    }
}

// egui-winit turns Ctrl+Insert and Shift+Delete into Copy and Cut on Windows.
// Their key-up may already be in this frame, in which case GetKeyState is clear.
fn windows_clipboard_key(events: &[Event], key: Key) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_DELETE, VK_INSERT};
        let vk = if key == Key::Insert {
            VK_INSERT
        } else {
            VK_DELETE
        };
        if unsafe { GetKeyState(vk.into()) } < 0 {
            return true;
        }
    }
    events
        .iter()
        .any(|e| matches!(e, Event::Key { key: k, pressed: false, .. } if *k == key))
}

fn copy_fallback(mods: Modifiers, codex: bool, insert: bool) -> &'static str {
    if insert {
        ""
    } else if mods.ctrl && !mods.shift && !mods.alt {
        "\x03"
    } else if codex {
        "\x1b[99;9u"
    } else {
        ""
    }
}

pub(crate) fn keyboard_events(
    events: &[Event],
    mode: TermMode,
    composing: &mut String,
    input: &mut String,
) -> bool {
    keyboard_batch(events, mode, composing, input, &mut Keys::default())
}

fn keyboard_batch(
    events: &[Event],
    mode: TermMode,
    composing: &mut String,
    input: &mut String,
    held: &mut Keys,
) -> bool {
    let mut copy = false;
    let mut committed = None;
    let mut iter = events.iter().peekable();
    while let Some(e) = iter.next() {
        let e = match e {
            Event::Cut if cfg!(windows) && windows_clipboard_key(events, Key::Delete) => {
                &Event::Key {
                    key: Key::Delete,
                    physical_key: Some(Key::Delete),
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::SHIFT,
                }
            }
            _ => e,
        };
        if matches!(
            e,
            Event::Key { .. } | Event::Paste(_) | Event::Ime(ImeEvent::Preedit(_))
        ) {
            committed = None;
        }
        match e {
            Event::Ime(ImeEvent::Preedit(text)) => composing.clone_from(text),
            Event::Ime(ImeEvent::Commit(text)) => {
                composing.clear();
                input.push_str(text);
                committed = Some(text);
            }
            Event::Ime(ImeEvent::Disabled | ImeEvent::Enabled) => composing.clear(),
            Event::Text(text) if composing.is_empty() && committed.take() != Some(text) => {
                input.push_str(text)
            }
            Event::Paste(text) if !text.is_empty() => input.push_str(&paste(text, mode)),
            Event::Copy => copy = true,
            Event::Cut if !cfg!(target_os = "macos") => input.push('\x18'),
            Event::Key { .. }
                if composing.is_empty() && held.event(e, iter.peek().copied(), mode, input) =>
            {
                iter.next();
            }
            _ => (),
        }
    }
    copy
}

// Keep glyph UVs in font-atlas pixels until egui finalizes the frame's atlas size.
#[derive(Default)]
struct GlyphRun(Option<(Color32, Pos2, Galley)>);
impl GlyphRun {
    fn flush(&mut self, p: &Painter) {
        if let Some((fg, at, layout)) = self.0.take() {
            p.galley_with_override_text_color(at, std::sync::Arc::new(layout), fg)
        }
    }
    fn push(&mut self, p: &Painter, at: Pos2, glyph: std::sync::Arc<Galley>, fg: Color32) {
        use eframe::egui::emath::GuiRounding;
        let at = at.round_to_pixels(p.pixels_per_point());
        if let Some((color, origin, layout)) = &mut self.0
            && *color == fg
        {
            let delta = at - *origin;
            layout
                .rows
                .extend(glyph.rows.iter().cloned().map(|mut row| {
                    row.pos += delta;
                    row
                }));
            layout.num_vertices += glyph.num_vertices;
            layout.num_indices += glyph.num_indices;
            layout.rect = layout.rect.union(glyph.rect.translate(delta));
            layout.mesh_bounds = layout.mesh_bounds.union(glyph.mesh_bounds.translate(delta));
        } else {
            self.flush(p);
            self.0 = Some((fg, at, (*glyph).clone()));
        }
    }
}

/// Keep the live prompt visible while reading history without resizing the PTY.
pub(crate) fn pinned_rows<T: EventListener>(t: &Term<T>) -> (Line, usize) {
    let offset = t.grid().display_offset();
    if offset == 0 || t.mode().contains(TermMode::ALT_SCREEN) {
        return (Line(0), 0);
    }
    let cursor = t.grid().cursor.point;
    let start = t.line_search_left(cursor).line;
    if start <= t.bottommost_line() - offset {
        return (Line(0), 0);
    }
    let end = t.line_search_right(cursor).line;
    let capacity = (t.screen_lines() / 2).max(1);
    let rows = ((end - start).0 as usize + 1).min(capacity);
    ((cursor.line - rows / 2).clamp(start, end + 1 - rows), rows)
}

fn scrollbar_thumb(track: Rect, visible: usize, history: usize, offset: usize) -> Rect {
    let height = (track.height() * visible as f32 / (visible + history) as f32)
        .max(24.)
        .min(track.height());
    let position = 1. - offset as f32 / history.max(1) as f32;
    Rect::from_min_size(
        track.min + vec2(0., (track.height() - height) * position),
        vec2(track.width(), height),
    )
}

fn scrollbar_track(rect: Rect, padding: f32, columns_width: f32) -> Rect {
    let outer = rect.right() + padding;
    let free = outer - rect.left() - columns_width;
    // Leave the resize grip clear when the grid has room for both controls.
    let right = outer - (free - 5.).clamp(0., 4.).min(padding);
    let free = right - rect.left() - columns_width;
    rect.with_max_x(right)
        .with_min_x(right - free.clamp(5., 12.))
}

fn scrollbar<T: EventListener>(
    ui: &mut Ui,
    response: &Response,
    track: Rect,
    t: &mut Term<T>,
) -> Option<(Rect, bool)> {
    let history = t.history_size();
    if history == 0 || t.mode().contains(TermMode::ALT_SCREEN) {
        return None;
    }
    let id = response.id.with("scrollbar");
    let bar = ui
        .interact(track, id, Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let offset = t.grid().display_offset();
    let thumb = scrollbar_thumb(track, t.screen_lines(), history, offset);
    let available = track.height() - thumb.height();
    if available > 0.
        && let Some(pos) = bar.interact_pointer_pos()
    {
        let target = if bar.dragged() {
            let anchor = ui.data_mut(|d| {
                if bar.drag_started() {
                    d.insert_temp(id, offset);
                }
                d.get_temp::<usize>(id).unwrap_or(offset)
            });
            let start = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
            Some(anchor as f32 - (pos.y - start.y) / available * history as f32)
        } else if bar.clicked() {
            Some((track.bottom() - pos.y - thumb.height() / 2.) / available * history as f32)
        } else {
            None
        };
        if let Some(target) = target {
            let change = target.round().clamp(0., history as f32) as i32 - offset as i32;
            t.scroll_display(Scroll::Delta(change));
        }
    }
    let hot = bar.hovered() || bar.dragged();
    if !(response.hovered() || hot) {
        return None;
    }
    Some((
        scrollbar_thumb(track, t.screen_lines(), history, t.grid().display_offset())
            .shrink2(vec2(track.width() * 0.2, 0.)),
        hot,
    ))
}

fn selection_scroll(rect: Rect, pos: Pos2) -> i32 {
    let distance = (rect.top() - pos.y - 4.).max(0.) - (pos.y - rect.bottom() - 4.).max(0.);
    (distance.signum() * (distance.abs() / 24.).ceil().min(6.)) as i32
}

// Some monospace fonts omit Braille. A square replacement glyph destroys
// the dot pattern in TUI graphics, including the Codex startup screen.
fn braille(p: &Painter, pos: Pos2, cell: Vec2, mask: u8, color: Color32) {
    let step = cell / vec2(2., 4.);
    let radius = step.min_elem() * 0.4;
    // Unicode numbers dots 1..3 down the left, 4..6 down the right, 7..8 across the bottom.
    const DOTS: [(u8, u8); 8] = [
        (0, 0),
        (0, 1),
        (0, 2),
        (1, 0),
        (1, 1),
        (1, 2),
        (0, 3),
        (1, 3),
    ];
    p.extend(DOTS.into_iter().enumerate().filter_map(|(i, (x, y))| {
        if mask & (1 << i) == 0 {
            return None;
        }
        let center = pos + vec2(x as f32 + 0.5, y as f32 + 0.5) * step;
        Some(Shape::circle_filled(center, radius, color))
    }));
}

fn decoration(p: &Painter, pos: Pos2, cell: Vec2, style: Flags, color: Color32) {
    let y = pos.y + cell.y - 1.;
    let x = pos.x..=pos.x + cell.x;
    let line = [pos2(pos.x, y), pos2(pos.x + cell.x, y)];
    let stroke = Stroke::new(1_f32, color);
    if style.contains(Flags::UNDERCURL) {
        p.add(Shape::line(
            (0..=4)
                .map(|i| {
                    pos2(
                        pos.x + cell.x * i as f32 / 4.,
                        y - 1. + [0., 1., 0., -1., 0.][i],
                    )
                })
                .collect(),
            stroke,
        ));
    } else if style.contains(Flags::DOTTED_UNDERLINE) {
        p.extend(Shape::dotted_line(&line, color, 3., 0.7));
    } else if style.contains(Flags::DASHED_UNDERLINE) {
        p.extend(Shape::dashed_line(
            &line,
            stroke,
            cell.x * 0.6,
            cell.x * 0.4,
        ));
    } else {
        if style.contains(Flags::DOUBLE_UNDERLINE) {
            p.hline(x.clone(), y - 2., stroke);
        }
        p.hline(x, y, stroke);
    }
}

pub fn draw(
    ui: &mut Ui,
    s: &Session,
    (font, zoom): (f32, f32),
    active: bool,
    response: &Response,
    (prefs, background, codex, paper): (
        &serde_json::Value,
        &serde_json::Value,
        bool,
        Option<Color32>,
    ),
    search: Option<&mut crate::find::Search>,
) -> Option<links::Target> {
    let rect = response.rect;
    let measured = ui.fonts(|fonts| {
        let id = FontId::monospace(font);
        vec2(fonts.glyph_width(&id, 'M'), fonts.row_height(&id))
    });
    let mut palette = Palette::from_prefs(prefs);
    let xterm = palette.xterm;
    let (grid, cell) = metrics(
        rect.size() / zoom,
        measured,
        font,
        ui.ctx().native_pixels_per_point().unwrap_or(1.),
        xterm.then(|| crate::workspace::padding(prefs)),
    );
    s.resize(grid);
    let font = font * zoom;
    let cell = cell * zoom;
    let mut clip = rect;
    let mut lead = 0.;
    if xterm {
        // FitAddon may use some of the right and bottom padding for its final cells.
        clip.max += crate::workspace::padding(prefs) * zoom;
        lead = ((cell.y / zoom - measured.y.round()) * 0.5).round().max(0.) * zoom;
    }
    let painter = ui.painter().with_clip_rect(clip.intersect(ui.clip_rect()));
    // The CSS surface surrounds the opaque terminal canvas at its fitted grid size.
    if let Some(fill) =
        paper.filter(|c| c.is_opaque() && background["terminalBackground"] == "none")
    {
        let size = if xterm {
            rect.size()
        } else {
            cell * vec2(grid.num_cols as f32, grid.num_lines as f32)
        };
        painter.rect_filled(Rect::from_min_size(rect.min, size), 0., fill);
    }
    let mut t = s.term.lock();
    s.refresh_viewport(&mut t, xterm);
    let prior_offset = t.grid().display_offset();
    let mode = *t.mode();
    let focused = active && ui.input(|i| i.focused);
    if t.is_focused != focused {
        t.is_focused = focused;
        if mode.contains(TermMode::FOCUS_IN_OUT)
            && !(prefs["hoverFocus"] == true
                && ui.input(|i| i.pointer.is_moving() && !i.pointer.any_pressed()))
        {
            s.report_focus(focused);
        }
    }
    let mut input = String::new();
    let point_at = |pos: Pos2, t: &Term<_>| {
        let local = (pos - rect.min) / cell;
        Point::new(
            Line(
                (local.y.floor() as i32).clamp(0, t.screen_lines() as i32 - 1)
                    - t.grid().display_offset() as i32,
            ),
            Column((local.x as usize).min(t.columns() - 1)),
        )
    };
    let track = scrollbar_track(
        rect,
        crate::workspace::padding(prefs).x * zoom,
        cell.x * grid.num_cols as f32,
    );
    let thumb = scrollbar(ui, response, track, &mut t);
    // Response::hover_pos locks the context, so read it before the wheel input closure.
    let hover_pos = response.hover_pos();
    let hovered = hover_pos.filter(|_| !response.dragged()).and_then(|pos| {
        let at = point_at(pos, &t);
        let (_, pinned) = pinned_rows(&t);
        if (pos.y - rect.top()) / cell.y >= (t.screen_lines() - pinned) as f32 {
            return None;
        }
        links::hit(&t, at).map(|hit| (at.line, hit))
    });
    if hovered.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let mods = ui.input(|i| i.modifiers);
    let report = active
        && mode.intersects(TermMode::MOUSE_MODE)
        && !mods.shift
        && !(cfg!(target_os = "macos") && mods.alt && prefs["copyOnSelect"] == true);
    let link_id = response.id.with("pressed-link");
    if ui.input(|i| i.pointer.primary_pressed()) {
        ui.data_mut(|d| {
            d.remove::<links::Target>(link_id);
            if let Some((_, hit)) = &hovered
                && (!report || mods.command || matches!(hit.target, links::Target::Url(_)))
            {
                d.insert_temp(link_id, hit.target.clone());
            }
        });
    }
    let press = ui.data(|d| d.get_temp::<links::Target>(link_id));
    let link_press = press.is_some();
    if !ui.input(|i| i.pointer.primary_down()) && link_press {
        ui.data_mut(|d| d.remove::<links::Target>(link_id));
    }
    let mut mouse_data = Vec::new();
    let mouse_at = |pos: Pos2| {
        let local = (pos - rect.min) / cell;
        (
            (local.x as usize).min(t.columns() - 1) + 1,
            (local.y as usize).min(t.screen_lines() - 1) + 1,
        )
    };
    if report && (response.contains_pointer() || response.dragged() || response.drag_stopped()) {
        ui.input(|i| {
            let held = [
                PointerButton::Primary,
                PointerButton::Middle,
                PointerButton::Secondary,
            ]
            .into_iter()
            .find(|&b| i.pointer.button_down(b))
            .and_then(mouse::button);
            for event in &i.events {
                match *event {
                    Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers,
                    } if !(button == PointerButton::Primary && link_press)
                        && (rect.contains(pos) || !pressed) =>
                    {
                        if let Some(code) = mouse::button(button) {
                            mouse_data.extend(mouse::report(
                                mode,
                                code,
                                !pressed,
                                mouse_at(pos),
                                modifiers,
                            ));
                        }
                    }
                    Event::PointerMoved(pos)
                        if mode.contains(TermMode::MOUSE_MOTION)
                            || mode.contains(TermMode::MOUSE_DRAG) && held.is_some() =>
                    {
                        mouse_data.extend(mouse::report(
                            mode,
                            32 + held.unwrap_or(3),
                            false,
                            mouse_at(pos),
                            mods,
                        ));
                    }
                    _ => {}
                }
            }
        });
    }
    if response.hovered() && !mods.ctrl && !mods.mac_cmd && ui.input(|i| i.raw_scroll_delta.y != 0.)
    {
        let wheel_id = response.id.with("wheel");
        let mut wheel = ui
            .data(|d| d.get_temp::<mouse::Wheel>(wheel_id))
            .unwrap_or_default();
        let mut local = 0;
        ui.input(|i| {
            for e in &i.events {
                let Event::MouseWheel { unit, delta, .. } = *e else {
                    continue;
                };
                let dy = if prefs["invertTerminalWheel"] == true {
                    -delta.y
                } else {
                    delta.y
                };
                let (lines, ticks) = wheel.consume(unit, dy, i.time, cell.y, t.screen_lines());
                if lines == 0 {
                    continue;
                }
                if report && let Some(at) = hover_pos {
                    let code = if lines > 0 { 64 } else { 65 };
                    mouse_data
                        .extend(mouse::report(mode, code, false, mouse_at(at), mods).repeat(ticks));
                } else if active
                    && !mods.shift
                    && mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL)
                {
                    let arrow = if lines > 0 {
                        Key::ArrowUp
                    } else {
                        Key::ArrowDown
                    };
                    input.push_str(
                        &key(arrow, Modifiers::NONE, mode).repeat(lines.unsigned_abs() as usize),
                    );
                } else {
                    local += lines;
                }
            }
        });
        ui.data_mut(|d| d.insert_temp(wheel_id, wheel));
        if local != 0 {
            t.scroll_display(Scroll::Delta(local))
        }
    }
    let selection_pos = if response.drag_stopped_by(PointerButton::Primary) {
        ui.input(|i| crate::resize::release_pos(i, PointerButton::Primary))
    } else {
        response.interact_pointer_pos()
    };
    if !report && let Some(pos) = selection_pos {
        if response.drag_started_by(PointerButton::Primary) || response.clicked() {
            let origin = ui
                .input(|i| i.pointer.press_origin())
                .filter(|_| response.drag_started())
                .unwrap_or(pos);
            let kind = if response.triple_clicked() {
                SelectionType::Lines
            } else if response.double_clicked() {
                SelectionType::Semantic
            } else if mods.alt {
                SelectionType::Block
            } else {
                SelectionType::Simple
            };
            t.selection = Some(Selection::new(kind, point_at(origin, &t), Side::Left));
        }
        // A pointer move and release can arrive in the same frame.
        let dragging = response.dragged_by(PointerButton::Primary);
        if dragging || response.drag_stopped_by(PointerButton::Primary) {
            let step = selection_scroll(rect, pos);
            if dragging && step != 0 {
                let id = response.id.with("selection-scroll");
                let now = ui.input(|i| i.time);
                if ui
                    .data(|d| d.get_temp::<f64>(id))
                    .is_none_or(|last| now - last >= 0.05)
                {
                    t.scroll_display(Scroll::Delta(step));
                    ui.data_mut(|d| d.insert_temp(id, now));
                }
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(50));
            }
            let p = point_at(pos, &t);
            if let Some(sel) = &mut t.selection {
                sel.update(p, Side::Right);
                sel.include_all();
            }
        }
    }
    if prior_offset != t.grid().display_offset() {
        s.moved_viewport(&t, xterm);
    }
    if !report
        && (response.drag_stopped_by(PointerButton::Primary)
            || response.double_clicked()
            || response.triple_clicked())
        && prefs["copyOnSelect"] == true
        && let Some(text) = t.selection_to_string().filter(|text| !text.is_empty())
    {
        ui.ctx().copy_text(text)
    }
    let ime_id = response.id.with("composition");
    let key_id = response.id.with(("held-keys", s.started));
    let mut preedit = String::new();
    if active {
        // A different application may own the clipboard. Let the PTY keep draining.
        drop(t);
        preedit = ui
            .data(|d| d.get_temp::<String>(ime_id))
            .unwrap_or_default();
        let mut held = ui
            .data_mut(|d| d.remove_temp::<Keys>(key_id))
            .unwrap_or_default();
        let copy = ui.input(|i| {
            let v = held.chord(Key::V, &i.events, i.modifiers);
            let literal = v.ctrl
                && !v.shift
                && !v.alt
                && !v.mac_cmd
                && !prefs["shortcuts"]["terminalPaste"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("Ctrl+V"));
            let events = held.local_paste(&i.events, v, literal, || {
                i.focused
                    && arboard::Clipboard::new()
                        .and_then(|mut c| c.get_image())
                        .is_ok()
            });
            keyboard_batch(&events, mode, &mut preedit, &mut input, &mut held).then(|| {
                copy_fallback(
                    held.chord(Key::C, &i.events, i.modifiers),
                    codex,
                    cfg!(windows) && windows_clipboard_key(&i.events, Key::Insert),
                )
            })
        });
        held.modifiers = mods;
        if focused {
            ui.data_mut(|d| d.insert_temp(key_id, held));
        }
        t = s.term.lock();
        if let Some(fallback) = copy {
            if let Some(text) = t.selection_to_string().filter(|s| !s.is_empty()) {
                ui.ctx().copy_text(text)
            } else {
                input.push_str(fallback)
            }
        }
    } else {
        ui.data_mut(|d| d.remove::<Keys>(key_id));
    }
    if preedit.is_empty() {
        ui.data_mut(|d| d.remove::<String>(ime_id));
    } else {
        ui.data_mut(|d| d.insert_temp(ime_id, preedit.clone()));
    }
    let (pinned, rows) = pinned_rows(&t);
    let unpinned = t.screen_lines() - rows;
    let mut hits = search
        .map(|s| s.highlights(&t, prefs["terminalEngine"] == "ghostty"))
        .unwrap_or_default()
        .into_iter()
        .peekable();
    let ghostty = (!xterm).then(|| s.ghostty_frame(&t)).flatten();
    #[cfg(feature = "visual-tests")]
    s.events
        .ghostty_painted
        .store(ghostty.is_some(), std::sync::atomic::Ordering::Relaxed);
    let blink = ghostty
        .as_ref()
        .map_or_else(|| t.cursor_style().blinking || xterm, |f| f.blink);
    let mut content = t.renderable_content();
    if let Some(frame) = &ghostty {
        content.cursor = frame.cursor;
    }
    let screen_row = |line: Line| {
        if rows > 0 && line >= pinned {
            unpinned as i32 + (line - pinned).0
        } else {
            line.0 + content.display_offset as i32
        }
    };
    let cursor_origin = rect.min
        + cell
            * vec2(
                content.cursor.point.column.0 as f32,
                screen_row(content.cursor.point.line) as f32,
            );
    if active && rect.contains(cursor_origin) {
        ui.output_mut(|o| {
            o.ime = Some(output::IMEOutput {
                rect,
                cursor_rect: Rect::from_min_size(cursor_origin, vec2(1., cell.y)),
            })
        });
    }
    let mut run = GlyphRun::default();
    let batched = !xterm;
    let shape = if focused || content.cursor.shape == CursorShape::Hidden {
        content.cursor.shape
    } else {
        CursorShape::HollowBlock
    };
    let mut show_cursor = !s.closed() && shape != CursorShape::Hidden;
    if show_cursor && blink && focused {
        let phase = ui.input(|i| i.time).rem_euclid(1.1);
        show_cursor = phase < 0.55;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(
                (if show_cursor { 0.55 } else { 1.1 }) - phase,
            ));
    }
    let id = FontId::monospace(font);
    let bold = crate::fonts::code(font);
    palette.custom = *content.colors;
    *s.events.palette.lock().unwrap() = palette;
    let cursor_color = palette.color(Color::Named(NamedColor::Cursor));
    let default_bg = palette.color(Color::Named(NamedColor::Background));
    if palette.custom[NamedColor::Background].is_some() {
        painter.rect_filled(rect, 0., default_bg);
    }
    let mut glyphs = std::collections::HashMap::new();
    let mut missing_braille = [None; 2];
    let mut wide = false;
    let clip = painter.clip_rect().expand2(cell);
    let dim = background["terminalBackground"] != "none"
        && background["terminalBackgroundReadability"] == true;
    let strength = (background["terminalBackgroundReadabilityStrength"]
        .as_f64()
        .unwrap_or(86.)
        .clamp(0., 100.)
        * 2.55) as u8;
    let prompt = t
        .grid()
        .iter_from(Point::new(pinned - 1i32, t.last_column()))
        .take(rows * t.columns());
    if rows > 0 {
        let area = rect.with_min_y(rect.top() + cell.y * unpinned as f32);
        painter.rect_filled(area, 0., default_bg);
        painter.hline(
            area.x_range(),
            area.top(),
            (1., Color32::from_white_alpha(55)),
        );
    }
    for mut c in content
        .display_iter
        .take(unpinned * t.columns())
        .chain(prompt)
    {
        if let Some(cell) = ghostty
            .as_ref()
            .and_then(|f| f.at(c.point, content.display_offset))
        {
            c.cell = cell;
        }
        let flags = c.flags;
        let selected = content.selection.is_some_and(|sel| sel.contains(c.point));
        let cursor = show_cursor && c.point == content.cursor.point;
        if c.c == ' '
            && flags.is_empty()
            && !cursor
            && !selected
            && c.bg == Color::Named(NamedColor::Background)
            && hits.peek().is_none()
            && hovered.is_none()
        {
            continue;
        }
        let pos = rect.min + cell * vec2(c.point.column.0 as f32, screen_row(c.point.line) as f32);
        if !clip.contains(pos) {
            continue;
        }
        let (mut fg, mut bg) = (palette.color(c.fg), palette.color(c.bg));
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg)
        }
        while hits.peek().is_some_and(|m| *m.end() < c.point) {
            hits.next();
        }
        if hits.peek().is_some_and(|m| m.contains(&c.point)) {
            if xterm {
                bg = if selected {
                    Color32::from_rgb(154, 150, 194)
                } else {
                    Color32::from_rgb(123, 120, 153)
                };
            } else {
                let tint = if selected {
                    Color32::from_rgba_unmultiplied(242, 176, 87, 133)
                } else {
                    Color32::from_rgba_unmultiplied(194, 143, 92, 71)
                };
                bg = bg.blend(tint);
                fg = fg.blend(tint);
            }
        } else if selected {
            bg = bg.blend(Color32::from_rgba_unmultiplied(123, 120, 153, 102))
        }
        if cursor && shape == CursorShape::Block {
            bg = cursor_color;
            fg = default_bg
        }
        if flags.contains(Flags::DIM) {
            fg = fg.gamma_multiply(0.65)
        }
        let visible = c.c != ' ' && !flags.intersects(Flags::HIDDEN | Flags::WIDE_CHAR_SPACER);
        let span = if flags.contains(Flags::WIDE_CHAR) {
            vec2(cell.x * 2., cell.y)
        } else {
            cell
        };
        if bg != default_bg {
            painter.rect_filled(Rect::from_min_size(pos, span), 0., bg);
        } else if dim && visible {
            painter.rect_filled(
                Rect::from_min_size(pos, span),
                0.,
                Color32::from_black_alpha(strength),
            );
        }
        if cursor {
            match shape {
                CursorShape::Underline => {
                    painter.hline(
                        pos.x..=pos.x + span.x,
                        pos.y + cell.y - 1.,
                        (2., cursor_color),
                    );
                }
                CursorShape::Beam => {
                    painter.vline(pos.x, pos.y..=pos.y + cell.y, (1.5, cursor_color));
                }
                CursorShape::HollowBlock => {
                    painter.rect_stroke(
                        Rect::from_min_size(pos, span),
                        0.,
                        (1., cursor_color),
                        StrokeKind::Inside,
                    );
                }
                _ => (),
            }
        }
        if flags.contains(Flags::STRIKEOUT) {
            painter.hline(pos.x..=pos.x + span.x, pos.y + cell.y * 0.52, (1., fg));
        }
        let hover = hovered.as_ref().is_some_and(|(line, hit)| {
            *line == c.point.line && hit.columns.contains(&c.point.column.0)
        });
        if (flags.intersects(Flags::ALL_UNDERLINES) || hover)
            && !flags.contains(Flags::WIDE_CHAR_SPACER)
        {
            let underline = c
                .underline_color()
                .map(|color| palette.color(color))
                .unwrap_or(fg);
            decoration(
                &painter,
                pos,
                span,
                if hover { Flags::UNDERLINE } else { flags },
                underline,
            );
        }
        if visible {
            wide |= flags.contains(Flags::WIDE_CHAR);
            let is_bold = flags.contains(Flags::BOLD);
            let font_id = if is_bold { &bold } else { &id };
            if ('\u{2800}'..='\u{28ff}').contains(&c.c)
                && c.zerowidth().is_none()
                && *missing_braille[usize::from(is_bold)]
                    .get_or_insert_with(|| !ui.fonts(|fonts| fonts.has_glyph(font_id, '⣿')))
            {
                braille(&painter, pos, cell, c.c as u8, fg);
                continue;
            }
            let italic = flags.contains(Flags::ITALIC);
            let layout = |text: String| {
                let mut job =
                    text::LayoutJob::simple_singleline(text, font_id.clone(), Color32::WHITE);
                job.sections[0].format.italics = italic;
                painter.layout_job(job)
            };
            let glyph = if let Some(combining) = c.zerowidth() {
                let mut combined = c.c.to_string();
                combined.extend(combining);
                layout(combined)
            } else {
                glyphs
                    .entry((c.c, is_bold, italic))
                    .or_insert_with(|| layout(c.c.to_string()))
                    .clone()
            };
            let pos = pos + vec2(0., lead);
            if batched {
                run.push(&painter, pos, glyph, fg)
            } else {
                painter.galley_with_override_text_color(pos, glyph, fg);
            }
        }
    }
    drop(t);
    if wide {
        crate::fonts::ensure(ui.ctx(), glyphs.keys().map(|(ch, _, _)| *ch));
    }
    run.flush(&painter);
    if !preedit.is_empty() && rect.contains(cursor_origin) {
        let g = painter.layout_no_wrap(preedit, FontId::monospace(font), Color32::WHITE);
        let area = Rect::from_min_size(cursor_origin, g.size());
        painter.rect_filled(area, 0., Color32::from_rgb(45, 68, 100));
        painter.galley(cursor_origin, g, Color32::WHITE);
        painter.hline(area.x_range(), area.bottom() - 1., (1., Color32::WHITE));
    }
    if let Some((bar, hot)) = thumb {
        ui.painter().rect_filled(
            bar,
            4.,
            Color32::from_white_alpha(if hot { 128 } else { 82 }),
        );
    }
    s.report_mouse(mouse_data);
    if !input.is_empty() {
        s.write(input)
    }
    if response.clicked() {
        // A TUI can replace a link in the same cell between pointer press and release.
        return hovered
            .map(|(_, hit)| hit.target)
            .filter(|target| press.as_ref() == Some(target));
    }
    None
}
use alacritty_terminal::grid::Dimensions;

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::{
        event::VoidListener,
        term::{Config, test::TermSize},
        vte::ansi::Processor,
    };

    #[test]
    fn scrollbar_uses_right_padding_without_resizing_the_terminal() {
        let rect = Rect::from_min_size(pos2(31., 50.), vec2(680., 420.));
        for width in [680., 686.] {
            let track = scrollbar_track(rect, 12., width);
            assert!(track.left() >= rect.left() + width);
            assert!(track.right() <= rect.right() + 12.);
        }
        assert_eq!(scrollbar_track(rect, 0., 680.).right(), rect.right());
    }
    #[test]
    fn terminal_decoration_variants_are_distinct() {
        let ctx = Context::default();
        let draw = |style| {
            ctx.run(RawInput::default(), |ctx| {
                decoration(
                    &ctx.layer_painter(LayerId::background()),
                    pos2(0., 0.),
                    vec2(10., 16.),
                    style,
                    Color32::WHITE,
                );
            })
            .shapes
        };
        let plain = draw(Flags::UNDERLINE);
        assert_eq!(plain.len(), 1);
        assert_eq!(draw(Flags::DOUBLE_UNDERLINE).len(), 2);
        assert!(draw(Flags::DOTTED_UNDERLINE).len() > 2);
        assert_ne!(draw(Flags::DASHED_UNDERLINE), plain);
        assert_ne!(draw(Flags::UNDERCURL), plain);
    }
    #[test]
    fn terminal_grid_matches_reference_before_and_after_fullscreen() {
        let fraction = grid_size(vec2(799.8, 169.8), vec2(8., 17.), 1.);
        assert_eq!((fraction.num_cols, fraction.num_lines), (99, 9));
        let tiny = grid_size(Vec2::ZERO, vec2(8., 17.), 1.);
        let huge = grid_size(Vec2::splat(10_000.), vec2(8., 17.), 1.);
        assert_eq!((tiny.num_cols, tiny.num_lines), (20, 5));
        assert_eq!((huge.num_cols, huge.num_lines), (400, 200));
        for (xterm, normal, full) in [(false, (84, 21), (177, 49)), (true, (85, 17), (178, 38))] {
            for zoom in [0.5, 0.92, 1., 1.35] {
                for (area, expected) in [(vec2(674., 358.), normal), (vec2(1416., 840.), full)] {
                    let (grid, _) = metrics(
                        area * zoom / zoom,
                        vec2(8.4, 19.),
                        14.,
                        1.,
                        xterm.then_some(vec2(12., 8.)),
                    );
                    assert_eq!((grid.num_cols, grid.num_lines), expected);
                }
            }
        }
        let (grid, cell) = metrics(vec2(676., 360.), vec2(8.4, 19.), 14., 2., None);
        assert_eq!((grid.cell_width, grid.cell_height), (17, 34));
        assert_eq!(cell, vec2(8.5, 17.));
    }

    #[test]
    fn palette_tracks_the_selected_engine_and_osc_overrides() {
        let mut palette = Palette::default();
        assert_eq!(
            palette.color(Color::Indexed(1)),
            Color32::from_rgb(204, 102, 102)
        );
        assert_eq!(
            palette.color(Color::Named(NamedColor::Foreground)),
            Color32::from_rgb(247, 244, 236)
        );
        assert_eq!(
            palette.color(Color::Named(NamedColor::Cursor)),
            Color32::from_rgb(184, 207, 153)
        );
        palette.xterm = true;
        palette.lilac = true;
        assert_eq!(
            palette.color(Color::Named(NamedColor::Red)),
            Color32::from_rgb(204, 0, 0)
        );
        assert_eq!(
            palette.color(Color::Named(NamedColor::Cursor)),
            Color32::from_rgb(191, 201, 238)
        );
        palette.custom[1] = Some(Rgb { r: 1, g: 2, b: 3 });
        assert_eq!(palette.color(Color::Indexed(1)), Color32::from_rgb(1, 2, 3));
    }
    #[test]
    fn pins_only_offscreen_prompts_and_never_changes_grid_size() {
        let mut t = Term::new(Config::default(), &TermSize::new(8, 6), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(
            &mut t,
            b"0\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9\r\n> hello world!",
        );
        assert_eq!(pinned_rows(&t).1, 0);
        t.scroll_display(Scroll::Delta(1));
        assert_eq!(pinned_rows(&t).1, 0);
        t.scroll_display(Scroll::Delta(1));
        assert_eq!(pinned_rows(&t), (Line(4), 2));
        parser.advance(&mut t, b"more input must fit");
        assert_eq!(pinned_rows(&t), (Line(3), 3));
        assert_eq!((t.columns(), t.screen_lines()), (8, 6));
        parser.advance(&mut t, b"\x1b[?1049h");
        assert_eq!(pinned_rows(&t).1, 0);
        parser.advance(&mut t, b"\x1b[?1049l");
        t.scroll_display(Scroll::Bottom);
        assert_eq!(pinned_rows(&t).1, 0);
    }

    #[test]
    fn scroll_geometry_keeps_endpoints_and_caps_selection_speed() {
        let track = Rect::from_min_size(pos2(16., 35.), vec2(12., 280.));
        assert_eq!(scrollbar_thumb(track, 20, 1100, 1100).top(), track.top());
        assert_eq!(scrollbar_thumb(track, 20, 1100, 0).bottom(), track.bottom());
        assert_eq!(scrollbar_thumb(track, 20, 1100, 0).height(), 24.);
        assert_eq!(selection_scroll(track, track.min), 0);
        assert_eq!(selection_scroll(track, track.min - vec2(0., 5.)), 1);
        assert_eq!(selection_scroll(track, track.max + vec2(0., 200.)), -6);
    }

    #[test]
    fn key_events_send_one_glyph_and_suppress_unmatched_releases() {
        let mut state = Keys::default();
        let mut typed = String::new();
        let mut composition = String::new();
        let event = |pressed| Event::Key {
            key: Key::B,
            physical_key: Some(Key::B),
            modifiers: Modifiers::SHIFT,
            pressed,
            repeat: false,
        };
        let mode = TermMode::KITTY_KEYBOARD_PROTOCOL;
        keyboard_batch(
            &[event(false), event(true), Event::Text("Б".into())],
            mode,
            &mut composition,
            &mut typed,
            &mut state,
        );
        assert_eq!(typed, "\x1b[1073:1041:98;2;1041u");
        typed.clear();
        keyboard_batch(
            &[event(false), event(false)],
            mode,
            &mut composition,
            &mut typed,
            &mut state,
        );
        assert_eq!(typed, "\x1b[1073::98;2:3u");
        typed.clear();
        keyboard_events(
            &[event(true), Event::Text("Б".into())],
            TermMode::NONE,
            &mut composition,
            &mut typed,
        );
        assert_eq!(typed, "Б");
    }

    #[test]
    fn copy_without_selection_only_interrupts_for_ctrl_c() {
        let ctrl = Modifiers::CTRL;
        assert_eq!(copy_fallback(ctrl, false, false), "\x03");
        assert_eq!(copy_fallback(ctrl | Modifiers::SHIFT, false, false), "");
        let release = |key, modifiers| Event::Key {
            key,
            physical_key: Some(key),
            pressed: false,
            repeat: false,
            modifiers,
        };
        let events = [Event::Copy, release(Key::Insert, ctrl)];
        let mut typed = String::new();
        let mut ime = String::new();
        assert!(keyboard_events(
            &events,
            TermMode::NONE,
            &mut ime,
            &mut typed
        ));
        assert!(typed.is_empty());
        let insert = windows_clipboard_key(&events, Key::Insert);
        assert_eq!(copy_fallback(ctrl, false, insert), "");
        assert_eq!(copy_fallback(ctrl, true, insert), "");
        #[cfg(windows)]
        {
            let shift_del = [Event::Cut, release(Key::Delete, Modifiers::SHIFT)];
            keyboard_events(&shift_del, TermMode::NONE, &mut ime, &mut typed);
            assert_eq!(typed, "\x1b[3;2~");
        }
    }

    #[test]
    fn literal_ctrl_v_never_injects_clipboard_text() {
        let mut typed = String::new();
        let events = [Event::Paste("text".into())];
        let local = Keys::default().local_paste(&events, Modifiers::CTRL, true, || panic!());
        keyboard_events(
            &local,
            TermMode::BRACKETED_PASTE,
            &mut String::new(),
            &mut typed,
        );
        assert_eq!(typed, "\x16");
        typed.clear();
        keyboard_events(
            &events,
            TermMode::BRACKETED_PASTE,
            &mut String::new(),
            &mut typed,
        );
        assert_eq!(typed, "\x1b[200~text\x1b[201~");
    }

    #[test]
    fn keyboard() {
        assert_eq!(key(Key::C, Modifiers::CTRL, TermMode::NONE), "\x03");
        assert_eq!(
            key(Key::ArrowLeft, Modifiers::NONE, TermMode::APP_CURSOR),
            "\x1bOD"
        );
        assert_eq!(
            paste("a\x1b[201~\r\nb", TermMode::BRACKETED_PASTE),
            "\x1b[200~a[201~\nb\x1b[201~"
        );
    }
}

#[cfg(test)]
#[test]
fn batched_text_matches_cell_geometry() {
    fn render(ctx: &Context, group: bool) -> (usize, Vec<epaint::Vertex>) {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400., 900.))),
            ..Default::default()
        };
        let output = ctx.run(raw, |ctx| {
            let pen = ctx.layer_painter(LayerId::background());
            let mut run = GlyphRun::default();
            for line in 0..8 {
                for (index, ch) in [
                    "H", "e", "l", "l", "o", " ", "П", "р", "и", "в", "е", "т", "a\u{301}", "Я",
                    "Ж", "0",
                ]
                .iter()
                .enumerate()
                {
                    let at = pos2(11.2 + index as f32 * 9.61, 24.3 + line as f32 * 20.3);
                    let fg = if index < 9 {
                        Color32::GOLD
                    } else {
                        Color32::LIGHT_BLUE
                    };
                    let g =
                        pen.layout_no_wrap(ch.to_string(), FontId::monospace(15.), Color32::WHITE);
                    if group {
                        run.push(&pen, at, g, fg)
                    } else {
                        pen.galley_with_override_text_color(at, g, fg);
                    }
                }
            }
            run.flush(&pen);
        });
        let n = output.shapes.len();
        let mut vertices = vec![];
        for primitive in ctx.tessellate(output.shapes, output.pixels_per_point) {
            if let epaint::Primitive::Mesh(mesh) = primitive.primitive {
                vertices.extend(mesh.vertices);
            }
        }
        (n, vertices)
    }
    let ctx = Context::default();
    crate::fonts::apply(&ctx, &crate::settings::defaults());
    for scale in [1., 1.25, 2.] {
        ctx.set_pixels_per_point(scale);
        let _ = render(&ctx, false);
        let (plain, a) = render(&ctx, false);
        let (groups, b) = render(&ctx, true);
        assert!(!a.is_empty());
        assert_eq!(a.len(), b.len());
        for (v, w) in a.iter().zip(b.iter()) {
            assert!((v.pos - w.pos).length() < 0.002, "{:?} {:?}", v.pos, w.pos);
            assert_eq!(v.uv, w.uv);
            assert_eq!(v.color, w.color);
        }
        assert!(groups * 6 <= plain, "{groups} / {plain}");
        eprintln!("glyph shapes {plain} -> {groups}, vertices {}", a.len());
    }
}

#[test]
fn composition_is_previewed_not_submitted_until_commit() {
    let mut composing = String::new();
    let mut typed = String::new();
    let enter = Event::Key {
        key: Key::Enter,
        physical_key: None,
        modifiers: Modifiers::NONE,
        pressed: true,
        repeat: false,
    };
    keyboard_events(
        &[Event::Ime(ImeEvent::Preedit("ка".into())), enter.clone()],
        TermMode::NONE,
        &mut composing,
        &mut typed,
    );
    assert_eq!(composing, "ка");
    assert!(typed.is_empty());
    keyboard_events(
        &[
            Event::Ime(ImeEvent::Commit("канва".into())),
            Event::Text("канва".into()),
            enter.clone(),
            Event::Ime(ImeEvent::Commit("а".into())),
            enter,
            Event::Text("а".into()),
        ],
        TermMode::NONE,
        &mut composing,
        &mut typed,
    );
    assert!(composing.is_empty());
    assert_eq!(typed, "канва\rа\rа");
    for (k, byte) in [
        (Key::OpenBracket, 27),
        (Key::Backslash, 28),
        (Key::CloseBracket, 29),
        (Key::Num6, 30),
        (Key::Minus, 31),
        (Key::Space, 0),
    ] {
        assert_eq!(key(k, Modifiers::CTRL, TermMode::NONE).as_bytes(), [byte]);
    }
}

#[test]
fn braille_fallback_keeps_dot_order_and_terminal_color() {
    let ctx = Context::default();
    let fg = Color32::from_rgb(99, 168, 248);
    let output = ctx.run(RawInput::default(), |ctx| {
        let p = ctx.layer_painter(LayerId::background());
        for i in 0..8 {
            braille(&p, pos2(0., 0.), vec2(8., 16.), 1 << i, fg);
        }
        braille(&p, pos2(0., 0.), vec2(8., 16.), 0, fg);
    });
    let dots = output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Circle(dot) => {
                assert_eq!(dot.fill, fg);
                Some(dot.center)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        dots,
        [
            pos2(2., 2.),
            pos2(2., 6.),
            pos2(2., 10.),
            pos2(6., 2.),
            pos2(6., 6.),
            pos2(6., 10.),
            pos2(2., 14.),
            pos2(6., 14.)
        ]
    );
}
