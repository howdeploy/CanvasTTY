//! Preserve a scrolled reader's position through a TUI history rebuild (CSI 3 J).
use super::*;
use alacritty_terminal::{
    index::{Column, Point},
    term::{TermMode, cell::Flags},
    vte::{Params, Parser, Perform},
};
use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_millis(60);
const TIMEOUT: Duration = Duration::from_millis(1200);

/// The live cursor survives reflow even when the oldest history rows are trimmed.
pub(super) struct Reflow {
    lines_to_cursor: usize,
    cells: usize,
}

impl Reflow {
    pub(super) fn capture<T: EventListener>(t: &Term<T>, cols: usize) -> Option<Self> {
        let offset = t.grid().display_offset();
        if offset == 0 || t.columns() == cols || t.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let top = Line(-(offset as i32));
        let start = t.line_search_left(Point::new(top, Column(0))).line;
        let lines_to_cursor = (top.0..t.grid().cursor.point.line.0)
            .filter(|&row| {
                !t.grid()[Line(row)][t.last_column()]
                    .flags
                    .contains(Flags::WRAPLINE)
            })
            .count();
        Some(Self {
            lines_to_cursor,
            cells: (top - start).0 as usize * t.columns(),
        })
    }

    pub(super) fn restore<T: EventListener>(mut self, t: &mut Term<T>) {
        let mut start = t.grid().cursor.point.line;
        while start > t.topmost_line() {
            let previous = start - 1i32;
            if !t.grid()[previous][t.last_column()]
                .flags
                .contains(Flags::WRAPLINE)
            {
                if self.lines_to_cursor == 0 {
                    break;
                }
                self.lines_to_cursor -= 1;
            }
            start = previous;
        }
        let target = if self.lines_to_cursor > 0 {
            t.topmost_line()
        } else {
            let end = t.line_search_right(Point::new(start, Column(0))).line;
            (start + self.cells / t.columns()).min(end)
        };
        let delta = -target.0.min(0) - t.grid().display_offset() as i32;
        t.scroll_display(Scroll::Delta(delta));
    }
}

#[derive(Default)]
pub(super) struct Viewport {
    parser: Parser,
    frame: Frame,
}

struct Reader {
    top: usize,
    total: usize,
    columns: usize,
    xterm: bool,
    clear: Option<Instant>,
    complete: bool,
}

#[derive(Default)]
struct Frame {
    provider: Option<provider::Provider>,
    secondary: std::collections::VecDeque<bool>,
    version: bool,
    reader: Option<Reader>,
    last_write: Option<Instant>,
    sync: bool,
    erased_history: bool,
    erase_again: bool,
}

impl Perform for Frame {
    fn osc_dispatch(&mut self, params: &[&[u8]], bell: bool) {
        if let Some(provider) = &mut self.provider {
            provider.osc(params, bell);
        }
    }
    fn csi_dispatch(&mut self, params: &Params, prefix: &[u8], ignore: bool, action: char) {
        if ignore {
            self.erased_history = false;
            return;
        }
        let has = |n| params.iter().any(|p| p == [n]);
        match (prefix, action) {
            (b">", 'c' | 'q') if params.iter().next() == Some(&[0]) => {
                self.erased_history = false;
                self.version = action == 'q';
                self.secondary.push_back(self.version);
            }
            (b"", 'J') if params.iter().next() == Some(&[3]) => {
                self.erased_history = true;
                if let Some(reader) = &mut self.reader {
                    reader.clear = reader.clear.or(self.last_write);
                    reader.complete = false;
                }
            }
            (b"", 'J') if params.iter().next() == Some(&[2]) => {
                self.erase_again = std::mem::take(&mut self.erased_history);
            }
            (b"?", 'h' | 'l') if has(47) || has(1047) || has(1049) => {
                self.reader = None;
                self.erased_history = false;
            }
            (b"?", 'h') if has(2026) => self.sync = true,
            (b"?", 'l') if has(2026) => {
                self.sync = false;
                if let Some(reader) = &mut self.reader {
                    reader.complete = reader.clear.is_some();
                }
            }
            (b"", 'H' | 'f' | 'm') => {}
            _ => self.erased_history = false,
        }
    }

    fn print(&mut self, _: char) {
        self.erased_history = false;
    }

    fn execute(&mut self, byte: u8) {
        self.erased_history = false;
        if byte == b'\n'
            && !self.sync
            && self
                .reader
                .as_ref()
                .is_some_and(|r| r.xterm && r.clear.is_some() && !r.complete)
        {
            self.reader = None;
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8) {
        if let Some(provider) = &mut self.provider {
            provider.finish(!ignore && intermediates.is_empty() && byte == b'\\');
        }
        self.erased_history = false;
        if !ignore && intermediates.is_empty() && byte == b'c' {
            self.reader = None;
            self.sync = false;
        }
    }

    fn terminated(&self) -> bool {
        self.erase_again || self.version
    }
}

impl Viewport {
    pub(super) fn new(
        source: impl Into<provider::Source>,
        cwd: Option<&std::path::Path>,
        signals: &crate::lifecycle::Signals,
    ) -> Self {
        let mut view = Self::default();
        view.frame.provider = provider::Provider::new(source.into(), cwd, signals);
        view
    }
    pub(super) fn detach_provider(&mut self) {
        self.frame.provider = None;
    }
    pub(super) fn take_query(&mut self) -> bool {
        self.frame
            .provider
            .as_mut()
            .is_some_and(|p| std::mem::take(&mut p.reply))
    }
    pub(super) fn attributes(&mut self, secondary: bool, xterm: bool) -> Option<&'static str> {
        if !secondary {
            return Some(if xterm { "\x1b[?1;2c" } else { "\x1b[?62;22c" });
        }
        if self.frame.secondary.pop_front() == Some(true) {
            return (!xterm).then_some("\x1bP>|ghostty 1.0.2\x1b\\");
        }
        Some(if xterm {
            "\x1b[>0;276;0c"
        } else {
            "\x1b[>1;10;0c"
        })
    }
    pub(super) fn output<'a>(&mut self, bytes: &'a [u8]) -> std::borrow::Cow<'a, [u8]> {
        use std::borrow::Cow;
        self.frame.last_write = Some(Instant::now());
        let mut data = Vec::new();
        let mut rest = bytes;
        while !rest.is_empty() {
            let count = self.parser.advance_until_terminated(&mut self.frame, rest);
            // Route XTVERSION through DA2 so Alacritty queues it between any surrounding cursor replies.
            if std::mem::take(&mut self.frame.version) {
                data.extend_from_slice(&rest[..count - 1]);
                data.push(b'c');
                rest = &rest[count..];
                continue;
            }
            if !std::mem::take(&mut self.frame.erase_again) {
                break;
            }
            // Alacritty moves a 2J-erased screen into scrollback. After 3J that would
            // prepend stale rows to the TUI's freshly replayed history.
            data.extend_from_slice(&rest[..count]);
            data.extend_from_slice(b"\x1b[3J");
            rest = &rest[count..];
        }
        if data.is_empty() {
            Cow::Borrowed(bytes)
        } else {
            data.extend_from_slice(rest);
            Cow::Owned(data)
        }
    }

    fn remember<T>(&mut self, t: &Term<T>, xterm: bool) {
        let offset = t.grid().display_offset();
        self.frame.reader =
            (offset > 0 && !t.mode().contains(TermMode::ALT_SCREEN)).then(|| Reader {
                top: t.history_size().saturating_sub(offset),
                total: t.history_size(),
                columns: t.columns(),
                xterm,
                clear: None,
                complete: false,
            });
    }

    fn refresh<T: EventListener>(
        &mut self,
        t: &mut Term<T>,
        xterm: bool,
        now: Instant,
    ) -> Option<Duration> {
        if let Some(reader) = &self.frame.reader
            && let (Some(start), Some(last)) = (reader.clear, self.frame.last_write)
            && !t.mode().contains(TermMode::ALT_SCREEN)
            && reader.xterm == xterm
        {
            let deadline = start + TIMEOUT;
            let settle = if xterm || self.frame.sync {
                deadline
            } else {
                (last + SETTLE).min(deadline)
            };
            if !reader.complete && now < settle {
                return Some(settle - now);
            }
            if last <= deadline && (reader.complete || !xterm && !self.frame.sync) {
                let total = t.history_size();
                let top = if !xterm && reader.columns == t.columns() {
                    reader.top.min(total)
                } else {
                    (reader.top as f64 * total as f64 / reader.total.max(1) as f64).round() as usize
                };
                let delta = total.saturating_sub(top) as i32 - t.grid().display_offset() as i32;
                t.scroll_display(Scroll::Delta(delta));
            }
        }
        self.remember(t, xterm);
        None
    }
}

impl Session {
    pub(crate) fn cancel_replay(&self) {
        let mut view = self.events.viewport.lock().unwrap();
        if view
            .frame
            .reader
            .as_ref()
            .is_some_and(|r| r.clear.is_some())
        {
            view.frame.reader = None;
        }
    }

    pub(crate) fn refresh_viewport(&self, t: &mut Term<Listener>, xterm: bool) {
        let wait = self
            .events
            .viewport
            .lock()
            .unwrap()
            .refresh(t, xterm, Instant::now());
        if let Some(delay) = wait {
            self.events.ctx.request_repaint_after(delay);
        }
    }

    pub(crate) fn moved_viewport(&self, t: &Term<Listener>, xterm: bool) {
        self.events.viewport.lock().unwrap().remember(t, xterm);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::{event::VoidListener, vte::ansi::Processor};

    fn scrollback(rows: usize, from_top: usize) -> Term<VoidListener> {
        let mut t = Term::new(Config::default(), &TermSize::new(30, 6), VoidListener);
        let mut p: Processor = Processor::new();
        p.advance(&mut t, "a\r\n".repeat(rows + 5).as_bytes());
        assert_eq!(t.history_size(), rows);
        t.scroll_display(Scroll::Delta((rows - from_top) as i32));
        t
    }

    #[test]
    fn device_and_version_queries_remain_distinct_at_every_split() {
        let stream = b"\x1b[>c\x1b[>q\x1b[>0q\x1b[>0c\x1b[>1q\x1b[2 q\x1b[6n";
        let expected = b"\x1b[>c\x1b[>c\x1b[>0c\x1b[>0c\x1b[>1q\x1b[2 q\x1b[6n";
        for cut in 0..=stream.len() {
            let mut view = Viewport::default();
            let mut normalized = view.output(&stream[..cut]).into_owned();
            normalized.extend_from_slice(&view.output(&stream[cut..]));
            assert_eq!(normalized, expected, "split at {cut}");
            assert_eq!(view.attributes(true, false), Some("\x1b[>1;10;0c"));
            assert_eq!(
                view.attributes(true, false),
                Some("\x1bP>|ghostty 1.0.2\x1b\\")
            );
            assert_eq!(view.attributes(true, true), None);
            assert_eq!(view.attributes(true, true), Some("\x1b[>0;276;0c"));
            assert!(view.frame.secondary.is_empty());
        }
    }
    #[test]
    fn paired_erase_removes_only_stale_rows_even_when_sequences_split() {
        let paired = b"\x1b[3J\x1b[H\x1b[2J";
        for cut in 0..=paired.len() {
            let mut view = Viewport::default();
            let mut t = scrollback(20, 20);
            let mut parser: Processor = Processor::new();
            for bytes in [&paired[..cut], &paired[cut..]] {
                parser.advance(&mut t, &view.output(bytes));
            }
            assert_eq!(t.history_size(), 0, "split at {cut}");
        }
        for normal in [
            b"\x1b[2J".as_slice(),
            b"\x1b[3Jnew output\x1b[2J",
            b"\x1b[3J\r\n\x1b[2J",
            b"\x1b[3J\x1b[?1049h\x1b[2J",
        ] {
            assert_eq!(&*Viewport::default().output(normal), normal);
        }
    }

    #[test]
    fn resizing_retains_the_logical_line_and_wrapped_fragment() {
        let mut t = Term::new(Config::default(), &TermSize::new(40, 10), VoidListener);
        let mut parser: Processor = Processor::new();
        for i in 0..60 {
            parser.advance(
                &mut t,
                format!("{i:02}-{}{}\r\n", "a".repeat(37), "B".repeat(35)).as_bytes(),
            );
        }
        t.scroll_display(Scroll::Top);
        t.scroll_display(Scroll::Delta(-21));
        assert!(screen_text(&t).starts_with("BBBB"));
        for (cols, lines, prefix) in [
            (20, 12, "BBBB"),
            (40, 8, "BBBB"),
            (100, 18, "10-aa"),
            (20, 9, "10-aa"),
            (30, 15, "10-aa"),
        ] {
            resize_grid(
                &mut t,
                WindowSize {
                    num_cols: cols,
                    num_lines: lines,
                    cell_width: 8,
                    cell_height: 17,
                },
            );
            let text = screen_text(&t);
            assert!(
                text.starts_with(prefix),
                "{cols}x{lines}: {:?}",
                &text[..10]
            );
        }
    }

    #[test]
    fn split_synchronized_replays_use_an_exact_or_relative_top_line() {
        for (xterm, cols, target) in [(false, 30, 6), (true, 30, 15), (false, 50, 15)] {
            let mut reader = Viewport::default();
            reader.remember(&scrollback(20, 6), xterm);
            for byte in b"\x1b[3J\x1b[H\x1b[2J\x1b[?2026h\n" {
                let _ = reader.output(&[*byte]);
            }
            let mut after = scrollback(50, 50);
            after.resize(TermSize::new(cols, 6));
            assert!(reader.refresh(&mut after, xterm, Instant::now()).is_some());
            assert_eq!(after.grid().display_offset(), 0);
            let _ = reader.output(b"\x1b[?2026l");
            reader.refresh(&mut after, xterm, Instant::now());
            assert_eq!(after.grid().display_offset(), 50 - target);
        }
    }

    #[test]
    fn ordinary_xterm_output_reset_and_alternate_screen_cancel_a_replay() {
        for reset in [b"\r\n".as_slice(), b"\x1bc", b"\x1b[?1049h\x1b[?1049l"] {
            let mut reader = Viewport::default();
            reader.remember(&scrollback(20, 6), true);
            let _ = reader.output(b"\x1b[3J");
            let _ = reader.output(reset);
            let _ = reader.output(b"\x1b[?2026h\r\nlater\x1b[?2026l");
            let mut after = scrollback(20, 20);
            reader.refresh(&mut after, true, Instant::now());
            assert_eq!(after.grid().display_offset(), 0);
        }
    }

    #[test]
    fn plain_redraw_waits_for_output_but_respects_subsequent_scrolling() {
        let mut reader = Viewport::default();
        reader.remember(&scrollback(20, 6), false);
        let _ = reader.output(b"\x1b[3J\r\n");
        let mut after = scrollback(40, 40);
        assert!(reader.refresh(&mut after, false, Instant::now()).is_some());
        reader.refresh(&mut after, false, Instant::now() + SETTLE);
        assert_eq!(after.grid().display_offset(), 34);
        let _ = reader.output(b"\x1b[3J\x1b[?2026h");
        after.scroll_display(Scroll::Bottom);
        reader.remember(&after, false);
        let _ = reader.output(b"\x1b[?2026l");
        reader.refresh(&mut after, false, Instant::now());
        assert_eq!(after.grid().display_offset(), 0);
    }
}
