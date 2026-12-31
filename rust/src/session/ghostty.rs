//! One independent Ghostty screen per PTY, with a shared validated module.
//! Alacritty remains the PTY driver and owns replies, scroll gestures, selection
//! and search. Never send a second set of query replies from the display engine.
#[cfg(test)]
mod tests;
mod vt;

use super::{Listener, Session, Term};
use alacritty_terminal::{event::WindowSize, grid::Dimensions, index::Point, term::cell::Cell};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
pub(crate) use vt::Frame;

struct State {
    vt: vt::Vt,
    hold: Option<Instant>,
}
pub(super) struct Display(Mutex<Option<Box<State>>>);

impl Display {
    pub(super) fn new(size: WindowSize, history: usize) -> Self {
        let vt = vt::Vt::new(size, history)
            .map_err(|e| eprintln!("Ghostty initialization: {e}"))
            .ok();
        Self(Mutex::new(vt.map(|vt| Box::new(State { vt, hold: None }))))
    }

    fn with<T>(&self, run: impl FnOnce(&mut State) -> Result<T, wasmi::Error>) -> Option<T> {
        let mut guard = self.0.lock().ok()?;
        match run(guard.as_deref_mut()?) {
            Ok(v) => Some(v),
            Err(error) => {
                // A trap invalidates this parser's state. The PTY and the
                // independently maintained compatibility grid stay live.
                eprintln!("Ghostty switched to compatibility grid: {error}");
                *guard = None;
                None
            }
        }
    }
    pub(super) fn write(&self, bytes: &[u8]) {
        self.with(|s| s.vt.write(bytes));
    }
    pub(super) fn resize(&self, size: WindowSize) {
        self.with(|s| s.vt.resize(size));
    }
    pub(super) fn transfer(&self, old: &Self, size: WindowSize) {
        if let (Ok(mut next), Ok(mut previous)) = (self.0.lock(), old.0.lock()) {
            std::mem::swap(&mut *next, &mut *previous);
        }
        self.resize(size);
        // Cancel partial controls left by the previous program, reset rendition
        // and keyboard modes without replaying any output into the new PTY.
        self.write(b"\x18\x1b[?2026l\x1b[!p\x1b[0m\x1b[?25h");
    }
}

impl Frame {
    pub(crate) fn at(&self, p: Point, offset: usize) -> Option<&Cell> {
        let line = usize::try_from(p.line.0 + offset as i32).ok()?;
        self.rows.get(line)?.get(p.column.0)
    }
    fn text(&self) -> String {
        use alacritty_terminal::term::cell::Flags;
        let mut text = String::new();
        for (n, row) in self.rows.iter().enumerate() {
            for cell in row.iter() {
                super::append_visible(&mut text, cell);
            }
            if !row
                .last()
                .is_some_and(|c| c.flags.contains(Flags::WRAPLINE))
            {
                text.truncate(text.trim_end_matches(' ').len());
                if n + 1 < self.rows.len() {
                    text.push('\n');
                }
            }
        }
        text
    }
}
impl Session {
    pub(crate) fn ghostty_frame(&self, t: &Term<Listener>) -> Option<Arc<Frame>> {
        let offset = t.grid().display_offset();
        self.events.ghostty.with(|s| {
            if s.vt.pending() {
                // Do not expose a half-drawn TUI when a synchronized update
                // spans reads. A client that never sends the end marker must
                // still make progress.
                if s.vt.synchronized()? {
                    let now = Instant::now();
                    let start = *s.hold.get_or_insert(now);
                    if let Some(time) =
                        Duration::from_millis(150).checked_sub(now.duration_since(start))
                    {
                        self.events.ctx.request_repaint_after(time);
                        return Ok(s.vt.previous(offset));
                    }
                } else {
                    s.hold = None;
                }
            }
            // Different reflow of wide glyphs can put an old scroll offset
            // outside the history. Keep that portion on the compatibility grid.
            if !s.vt.has_offset(offset)? {
                return Ok(None);
            }
            let frame = s.vt.frame(offset)?;
            Ok((frame.rows.len() == t.screen_lines()
                && frame.rows.first().is_some_and(|r| r.len() == t.columns()))
            .then_some(frame))
        })?
    }
    pub(super) fn visible_grid_text(&self, t: &Term<Listener>) -> String {
        let xterm = self.events.palette.lock().unwrap().xterm;
        if !xterm && let Some(ghost) = self.ghostty_frame(t) {
            return ghost.text();
        }
        super::screen_text(t)
    }
}
