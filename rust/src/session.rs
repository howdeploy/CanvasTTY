#[cfg(not(windows))]
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender};
#[cfg(not(windows))]
pub(crate) use alacritty_terminal::tty;
#[cfg(windows)]
#[path = "conpty.rs"]
pub(crate) mod tty;
use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    event_loop::Msg,
    grid::{Dimensions, Scroll},
    index::Line,
    sync::FairMutex,
    term::{Config, test::TermSize},
};
use eframe::egui::Context;
use std::{
    io,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};
#[cfg(windows)]
use tty::EventLoopSender;

mod ghostty;
pub(crate) mod keyboard;
pub(crate) mod links;
pub(crate) mod mouse;
pub(crate) mod output;
mod provider;
pub(crate) use provider::Source;
mod viewport;

pub struct Events {
    ghostty: ghostty::Display,
    #[cfg(feature = "visual-tests")]
    pub(crate) ghostty_painted: AtomicBool,
    capture: OnceLock<Mutex<std::sync::Weak<Mutex<output::History>>>>,
    viewport: Mutex<viewport::Viewport>,
    ctx: Context,
    sender: OnceLock<EventLoopSender>,
    size: Mutex<WindowSize>,
    pub title: Mutex<String>,
    pub palette: Mutex<crate::screen::Palette>,
    pub closed: AtomicBool,
    pub status: OnceLock<std::process::ExitStatus>,
    pub attention: AtomicBool,
    last: Mutex<std::time::Instant>,
}

#[derive(Clone)]
pub struct Listener(Arc<Events>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let events = &self.0;
        if matches!(&event, Event::Bell)
            || matches!(&event,Event::ChildExit(code) if !code.success())
        {
            events.attention.store(true, Ordering::Release)
        }
        let reply = match event {
            Event::PtyWrite(s)
                if s == "\x1b[?6c" || s.starts_with("\x1b[>0;") && s.ends_with(";1c") =>
            {
                let xterm = events.palette.lock().unwrap().xterm;
                events
                    .viewport
                    .lock()
                    .unwrap()
                    .attributes(s.starts_with("\x1b[>"), xterm)
                    .map(String::from)
            }
            Event::PtyWrite(s) => Some(s),
            Event::TextAreaSizeRequest(format) => Some(format(*events.size.lock().unwrap())),
            Event::ColorRequest(index, format) => {
                let mut reply = format(events.palette.lock().unwrap().rgb(index));
                if reply.ends_with('\x07') {
                    reply.pop();
                    reply.push_str("\x1b\\");
                }
                Some(reply)
            }
            // ChildExit precedes the final PTY drain. Term::exit follows it.
            Event::ChildExit(code) => {
                let _ = events.status.set(code);
                None
            }
            Event::Exit => {
                events.closed.store(true, Ordering::Release);
                None
            }
            #[cfg(windows)]
            Event::Title(s) if crate::shell_codex::alias_title(&s) => None,
            Event::Title(s) => {
                *events.title.lock().unwrap() = s.chars().take(128).collect();
                None
            }
            Event::ResetTitle => {
                events.title.lock().unwrap().clear();
                None
            }
            Event::Wakeup | Event::Bell => {
                *events.last.lock().unwrap() = std::time::Instant::now();
                None
            }
            _ => return,
        };
        if let Some(s) = reply {
            if let Some(sender) = events.sender.get() {
                let _ = sender.send(Msg::Input(s.into_bytes().into()));
            }
        } else {
            events.ctx.request_repaint();
        }
    }
}

pub struct Session {
    pub started: std::time::Instant,
    pub isolation: Option<tempfile::TempDir>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub(crate) plugin_files: Option<Box<crate::plugins::launch::Prepared>>,
    pub hooks: Option<tempfile::TempDir>,
    pub watch: Option<crate::lifecycle::Watch>,
    pub(crate) signals: crate::lifecycle::Signals,
    pub(crate) shell_codex: Option<crate::shell_codex::Observer>,
    pub queued: Option<String>,
    pub wrote: AtomicBool,
    pub channel: Option<crate::control::channel::Channel>,
    pub bridge: Option<crate::control::bridge::Bridge>,
    pub(crate) control_grant: Option<crate::control::gateway::Grant>,
    pub term: Arc<FairMutex<Term<Listener>>>,
    pub events: Arc<Events>,
    tx: EventLoopSender,
}

impl Session {
    #[cfg(any(test, feature = "visual-tests"))]
    pub fn start(
        ctx: &Context,
        options: tty::Options,
        size: WindowSize,
        history: usize,
    ) -> io::Result<Self> {
        Self::start_with_screen(
            ctx,
            options,
            size,
            (history, Default::default()),
            None,
            0,
            None,
        )
    }
    pub fn start_with_screen(
        ctx: &Context,
        options: tty::Options,
        size: WindowSize,
        (history, palette): (usize, crate::screen::Palette),
        previous: Option<&Session>,
        provider: impl Into<Source>,
        watch: Option<crate::lifecycle::Watch>,
    ) -> io::Result<Self> {
        #[cfg(unix)]
        let options = {
            let mut options = options;
            // A GUI launch can have no locale. Readline then treats UTF-8 as key chords.
            if ["LC_ALL", "LC_CTYPE", "LANG"].iter().all(|&k| {
                options.env.get(k).map_or_else(
                    || std::env::var_os(k).is_none_or(|v| v.is_empty()),
                    |v| v.is_empty(),
                )
            }) {
                let locale = if cfg!(target_os = "macos") {
                    "UTF-8"
                } else {
                    "C.UTF-8"
                };
                options.env.insert("LC_CTYPE".into(), locale.into());
            }
            options
        };
        #[cfg(not(windows))]
        let pty = tty::new(&options, size, 0)?;
        let signals = watch.as_ref().map(|w| w.signals()).unwrap_or_default();
        let events = Arc::new(Events {
            ghostty: ghostty::Display::new(size, history),
            #[cfg(feature = "visual-tests")]
            ghostty_painted: AtomicBool::new(false),
            capture: OnceLock::new(),
            viewport: Mutex::new(viewport::Viewport::new(
                provider,
                options.working_directory.as_deref(),
                &signals,
            )),
            ctx: ctx.clone(),
            sender: OnceLock::new(),
            size: Mutex::new(size),
            title: Mutex::default(),
            palette: Mutex::new(palette),
            closed: AtomicBool::new(false),
            status: OnceLock::new(),
            attention: AtomicBool::new(false),
            last: Mutex::new(std::time::Instant::now()),
        });
        let listener = Listener(events.clone());
        let config = Config {
            scrolling_history: history,
            kitty_keyboard: true,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(
            config,
            &dimensions(size),
            listener.clone(),
        )));
        // Move only the completed shell's grid. Never replay its escape sequences or reconnect its PTY.
        let previous = previous.filter(|s| {
            s.closed()
                && !s
                    .term
                    .lock()
                    .mode()
                    .contains(alacritty_terminal::term::TermMode::ALT_SCREEN)
        });
        if let Some(prior) = previous {
            let mut old = prior.term.lock();
            resize_grid(&mut old, size);
            events.ghostty.transfer(&prior.events.ghostty, size);
            std::mem::swap(term.lock().grid_mut(), old.grid_mut());
            let mut new = term.lock();
            let grid = new.grid_mut();
            grid.scroll_display(Scroll::Bottom);
            grid.update_history(history);
            let point = grid.cursor.point;
            grid.cursor = Default::default();
            grid.cursor.point = point;
            grid.saved_cursor = grid.cursor.clone();
        }
        let retain_on_error = |e: io::Error| {
            if let Some(prior) = previous {
                prior.events.ghostty.transfer(&events.ghostty, size);
                std::mem::swap(term.lock().grid_mut(), prior.term.lock().grid_mut());
            }
            e
        };
        #[cfg(not(windows))]
        let tx = {
            let pty = output::Tap(pty, events.clone(), Default::default());
            let runner = EventLoop::new(term.clone(), listener, pty, true, false)
                .map_err(retain_on_error)?;
            let tx = runner.channel();
            events.sender.set(tx.clone()).ok();
            runner.spawn();
            tx
        };
        #[cfg(windows)]
        let tx = tty::start(options, size, term.clone(), listener, previous.is_some())
            .map_err(retain_on_error)?;
        Ok(Self {
            term,
            events,
            tx,
            started: std::time::Instant::now(),
            isolation: None,
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            plugin_files: None,
            hooks: None,
            watch,
            signals,
            shell_codex: None,
            queued: None,
            wrote: AtomicBool::new(false),
            channel: None,
            bridge: None,
            control_grant: None,
        })
    }
    pub fn visible_text(&self, n: usize) -> String {
        let t = self.term.lock();
        let text = self.visible_grid_text(&t);
        drop(t);
        crate::control::redact::masked_tail(text.trim_end(), n)
    }
    pub fn last_output(&self) -> std::time::Instant {
        *self.events.last.lock().unwrap()
    }
    pub fn quiet_for(&self) -> std::time::Duration {
        self.events.last.lock().unwrap().elapsed()
    }
    pub(crate) fn disable_status(&self) {
        if self.signals.revoke() {
            self.events.viewport.lock().unwrap().detach_provider();
        }
    }
    pub fn busy(&self) -> bool {
        if let Some(phase) = self.signals.phase() {
            return phase == "working";
        }
        self.quiet_for().as_secs() < 3
    }
    pub fn closed(&self) -> bool {
        self.events.closed.load(Ordering::Acquire)
    }
    pub fn resize(&self, size: WindowSize) {
        {
            let mut old = self.events.size.lock().unwrap();
            if old.num_cols == size.num_cols
                && old.num_lines == size.num_lines
                && old.cell_width == size.cell_width
                && old.cell_height == size.cell_height
            {
                return;
            }
            *old = size;
        }
        let mut term = self.term.lock();
        resize_grid(&mut term, size);
        self.events.ghostty.resize(size);
        drop(term);
        let _ = self.tx.send(Msg::Resize(size));
    }
    pub fn write(&self, s: String) {
        if s.is_empty() {
            return;
        }
        self.wrote.store(true, Ordering::Relaxed);
        if s.contains('\r') {
            *self.events.last.lock().unwrap() = std::time::Instant::now();
            self.signals.submitted();
        }
        self.term.lock().selection = None;
        self.cancel_replay();
        let _ = self.tx.send(Msg::Input(s.into_bytes().into()));
    }

    pub(crate) fn report_focus(&self, focused: bool) {
        let data: &[u8] = if focused { b"\x1b[I" } else { b"\x1b[O" };
        let _ = self.tx.send(Msg::Input(data.into()));
    }

    pub(crate) fn report_mouse(&self, data: Vec<u8>) {
        if !data.is_empty() {
            let _ = self.tx.send(Msg::Input(data.into()));
        }
    }
}

pub(crate) fn screen_text<T: EventListener>(t: &Term<T>) -> String {
    screen_with(t, |_, _| {})
}
pub(crate) fn screen_with<T: EventListener>(
    t: &Term<T>,
    mut visit: impl FnMut(usize, &alacritty_terminal::term::cell::Cell),
) -> String {
    use alacritty_terminal::term::cell::Flags;
    let mut text = String::new();
    let mut wrapped = false;
    for cell in t.renderable_content().display_iter {
        if cell.point.column.0 == 0 && !text.is_empty() && !wrapped {
            text.truncate(text.trim_end_matches(' ').len());
            text.push('\n');
        }
        wrapped = cell.flags.contains(Flags::WRAPLINE);
        visit(text.len(), cell.cell);
        append_visible(&mut text, cell.cell);
    }
    text
}

pub(super) fn append_visible(text: &mut String, cell: &alacritty_terminal::term::cell::Cell) {
    use alacritty_terminal::term::cell::Flags;
    if cell
        .flags
        .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
    {
        return;
    }
    if cell.flags.contains(Flags::HIDDEN) {
        text.push(' ');
    } else {
        text.push(cell.c);
        if let Some(marks) = cell.zerowidth() {
            text.extend(marks);
        }
    }
}
fn dimensions(s: WindowSize) -> TermSize {
    TermSize::new(s.num_cols as usize, s.num_lines as usize)
}

fn resize_grid<T: EventListener>(t: &mut Term<T>, size: WindowSize) {
    let anchor = viewport::Reflow::capture(t, size.num_cols as usize);
    let rows = size.num_lines as usize;
    let pulled = rows.saturating_sub(t.screen_lines()).min(t.history_size());
    // Ghostty and xterm only pull history into newly available rows at a bottom-row prompt.
    if pulled > 0 && t.grid().cursor.point.line < t.bottommost_line() {
        let offset = t.grid().display_offset();
        let selection = t.selection.take();
        let vi = t.vi_mode_cursor;
        let cursor = t.grid().cursor.clone();
        let saved = t.grid().saved_cursor.clone();
        t.resize(TermSize::new(t.columns(), rows));
        let grid = t.grid_mut();
        grid.cursor.template = Default::default();
        grid.scroll_up(&(Line(0)..Line(rows as i32)), pulled);
        grid.cursor = cursor;
        grid.saved_cursor = saved;
        grid.scroll_display(Scroll::Delta(offset as i32 - grid.display_offset() as i32));
        t.vi_mode_cursor = vi;
        t.selection = selection;
    }
    t.resize(dimensions(size));
    if let Some(anchor) = anchor {
        anchor.restore(t);
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{
        thread,
        time::{Duration, Instant},
    };

    #[cfg(unix)]
    #[test]
    fn terminal_queries_reach_the_real_pty_in_stream_order() {
        let ghostty = concat!(
            "\x1b[?62;22c\x1b[1;2R\x1b[>1;10;0c",
            "\x1bP>|ghostty 1.0.2\x1b\\",
            "\x1b[1;4R\x1b[0n\x1b]10;rgb:f7f7/f4f4/ecec\x1b\\",
            "\x1b]11;rgb:2020/2424/3030\x1b\\\x1b[>1;10;0c",
        );
        let xterm = concat!(
            "\x1b[?1;2c\x1b[1;2R\x1b[>0;276;0c",
            "\x1b[1;4R\x1b[0n\x1b]10;rgb:f7f7/f4f4/ecec\x1b\\",
            "\x1b]11;rgb:1717/1a1a/2424\x1b\\\x1b[>0;276;0c",
        );
        for (engine, theme, expected) in [("ghostty", "sage", ghostty), ("xterm", "night", xterm)] {
            let prefs = serde_json::json!({"terminalEngine":engine,"palette":theme});
            let dir = tempfile::tempdir().unwrap();
            let script = format!(
                "stty raw -echo min 0 time 5; printf 'A\\033[c\\033[6n\\033[>0c\\033[>0qBC\\033[6n\\033[5n\\033]10;?\\007\\033]11;?\\033\\\\\\033[>c'; dd bs=1 count={} of=reply 2>/dev/null",
                expected.len() + 1
            );
            let session = Session::start_with_screen(
                &Context::default(),
                tty::Options {
                    shell: Some(tty::Shell::new("/bin/sh".into(), vec!["-c".into(), script])),
                    working_directory: Some(dir.path().to_path_buf()),
                    ..Default::default()
                },
                WindowSize {
                    num_cols: 80,
                    num_lines: 24,
                    cell_width: 8,
                    cell_height: 16,
                },
                (200, crate::screen::Palette::from_prefs(&prefs)),
                None,
                0,
                None,
            )
            .unwrap();
            let started = Instant::now();
            while !session.closed() && started.elapsed() < Duration::from_secs(8) {
                thread::sleep(Duration::from_millis(20));
            }
            assert!(session.closed());
            assert!(!session.wrote.load(Ordering::Relaxed));
            assert_eq!(
                std::fs::read_to_string(dir.path().join("reply")).unwrap(),
                expected
            );
        }
    }

    pub(crate) fn assert_resume(card: &crate::Card, args: &str) {
        let session = card.session.as_ref().expect(&card.error);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !session.closed() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let output = session.visible_text(512);
        assert!(
            session.closed() && output.contains(&format!("CLI [{args}]")),
            "{output:?}"
        );
    }

    pub(crate) fn agent_card(kind: usize) -> crate::Card {
        let ctx = Context::default();
        let mut w = crate::Workspace::default();
        w.add(crate::NOTE, &ctx).unwrap();
        let mut card = w.cards.pop().unwrap();
        card.kind = kind;
        // A prompt from a newly created shell could arrive in the middle of a
        // deliberately byte-fragmented OSC report. Synchronize both writers.
        let shell = if cfg!(windows) {
            tty::Shell::new(
                "cmd.exe".into(),
                ["/D", "/Q", "/C", "set", "/P", "ct=CT_AGENT_READY"]
                    .map(str::to_owned)
                    .to_vec(),
            )
        } else {
            tty::Shell::new(
                "/bin/sh".into(),
                vec!["-c".into(), "printf CT_AGENT_READY; read -r ct".into()],
            )
        };
        card.session = Some(
            Session::start_with_screen(
                &ctx,
                tty::Options {
                    shell: Some(shell),
                    ..Default::default()
                },
                WindowSize {
                    num_cols: 100,
                    num_lines: 20,
                    cell_width: 8,
                    cell_height: 16,
                },
                (100, Default::default()),
                None,
                kind,
                None,
            )
            .unwrap(),
        );
        let s = card.session.as_ref().unwrap();
        let start = Instant::now();
        while !s.visible_text(200).contains("CT_AGENT_READY") {
            assert!(
                !s.closed() && start.elapsed() < Duration::from_secs(12),
                "test shell did not become ready"
            );
            thread::sleep(Duration::from_millis(10));
        }
        card
    }
    #[test]
    fn attention_queue_follows_live_status_and_ignores_terminal_bells() {
        let ctx = Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let mut app = crate::Canvas::from_workspace(
            &ctx,
            crate::Workspace::default(),
            tmp.path().join("workspace.json"),
            false,
            String::new(),
            false,
        );
        app.w.prefs["attentionQueueVisible"] = false.into();
        app.w.prefs["attentionNotifications"] = false.into();
        app.w.cards.push(agent_card(1));
        let id = app.w.cards[0].id;
        for (phase, alert) in [
            ("working", false),
            ("blocked", true),
            ("blocked", true),
            ("working", false),
            ("blocked", true),
            ("idle", false),
        ] {
            let session = app.w.cards[0].session.as_ref().unwrap();
            let _ = session
                .events
                .output(format!("\x1b]7501;app=codex:state={phase}\x07").as_bytes());
            app.attention(&ctx);
            assert_eq!(app.alerts.contains(&id), alert, "{phase}");
            assert!(app.alerts.len() <= 1);
        }
        app.w.cards[0] = agent_card(0);
        let _ = app.w.cards[0]
            .session
            .as_ref()
            .unwrap()
            .events
            .output(b"\x07");
        app.attention(&ctx);
        assert!(app.alerts.is_empty());
    }

    #[test]
    fn home_separates_pty_traffic_from_structured_agent_state() {
        use crate::card_summary::{state, status};
        let shell = agent_card(0);
        let s = shell.session.as_ref().unwrap();
        for bytes in ["s", "leep 10", "\r\n", "took 10s\r\n$ "] {
            let _ = s.events.output(bytes.as_bytes());
            assert_eq!(status(state(&shell), 0).0, "statusOpen");
        }
        let codex = agent_card(1);
        let s = codex.session.as_ref().unwrap();
        assert_eq!(
            state(&codex),
            "unavailable",
            "ordinary output is not an agent lifecycle signal"
        );
        *s.events.last.lock().unwrap() = Instant::now() - Duration::from_secs(10);
        assert_eq!(
            state(&codex),
            "unavailable",
            "silence alone does not establish idle"
        );
        for (phase, expected) in [
            ("working", "working"),
            ("blocked", "needs_approval"),
            ("working", "working"),
            ("done", "idle"),
            ("working", "working"),
            ("error", "idle"),
            ("idle", "idle"),
        ] {
            let _ = s
                .events
                .output(format!("\x1b]7501;app=codex:state={phase}\x07").as_bytes());
            *s.events.last.lock().unwrap() = Instant::now() - Duration::from_secs(10);
            assert_eq!(state(&codex), expected);
            let _ = s.events.output(b"output unrelated to status");
            assert_eq!(state(&codex), expected);
        }
    }

    #[test]
    fn save_before_next_frame_preserves_the_last_pi_switch_and_empty_marker() {
        let ctx = Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("workspace.json");
        let mut w = crate::Workspace::default();
        let mut card = agent_card(8);
        card.target = Some(
            serde_json::from_value(
                serde_json::json!({"engine":"podman","kind":8,"name":"qa-pi","workdir":"/project"}),
            )
            .unwrap(),
        );
        card.thread = Some("11111111-1111-4111-8111-111111111111".into());
        w.prefs["sessionRestoreMode"] = "continue".into();
        w.cards.push(card);
        let mut app =
            crate::Canvas::from_workspace(&ctx, w, path.clone(), true, String::new(), false);
        app.quitting = true;
        let next = "22222222-2222-4222-8222-222222222222";
        for empty in [true, false] {
            app.w.cards[0]
                .session
                .as_ref()
                .unwrap()
                .signals
                .container_pi("idle", next.into(), empty);
            assert!(app.save_now());
            let saved = crate::Workspace::load(&path).unwrap();
            assert_eq!(saved.cards[0].thread.as_deref(), Some(next));
            assert_eq!(
                saved.cards[0].restart.empty_pi.as_deref(),
                empty.then_some(next)
            );
        }
    }
    #[test]
    fn root_status_reports_change_card_state_without_closing_the_process() {
        for (kind, app) in [(1, "codex"), (2, "claude-code"), (15, "antigravity")] {
            let card = agent_card(kind);
            let s = card.session.as_ref().unwrap();
            let report = |body: &str| {
                for byte in format!("\x1b]7501;{body}\x1b\\").bytes() {
                    let _ = s.events.output(&[byte]);
                }
            };
            report(&format!("app={app}:state=idle"));
            assert_eq!(crate::control::state(&card), "idle");
            for invalid in [
                "app=other:state=working".into(),
                format!("app={app}:state=working:id=child"),
                format!("app={app}:state=blocked:msg=not valid"),
            ] {
                report(&invalid);
                assert_eq!(crate::control::state(&card), "idle");
            }
            report(&format!("state=working:app={app}"));
            assert!(s.busy());
            report(&format!("app={app}:kind=permission:state=blocked"));
            assert_eq!(crate::control::state(&card), "needs_approval");
            assert!(crate::control::input_session(&card, true).is_err());
            for state in ["done", "error"] {
                report(&format!("app={app}:state={state}"));
                assert_eq!(crate::control::state(&card), "idle");
                assert!(!s.closed());
            }
        }
    }
    #[test]
    fn title_grammar_distinguishes_qwen_and_claude_and_defers_to_program_status() {
        for (kind, star) in [(7, "needs_approval"), (2, "idle")] {
            let card = agent_card(kind);
            let s = card.session.as_ref().unwrap();
            let push = |line: &str| {
                let _ = s.events.output(line.as_bytes());
                crate::control::state(&card)
            };
            assert_eq!(push("\x1b]2;◐︎ Qwen - project\x07"), "working");
            assert_eq!(push("\x1b]0;✳ Qwen - project    \x07"), star);
            assert_eq!(push("\x1b]2;other\x07"), star);
            assert_eq!(push("\x1b]2;Qwen - project\x1b\\"), "idle");
            if kind == 2 {
                assert_eq!(push("\x1b]2;◑ alternating\x07"), "working");
                assert_eq!(
                    push("\x1b]7501;app=claude-code:state=blocked\x07\x1b]2;✳ alternating\x07"),
                    "needs_approval"
                );
                assert_eq!(
                    push("\x1b]7501;app=claude-code:state=clear\x07\x1b]2;✳ alternating\x07"),
                    "idle"
                );
            }
        }
    }

    #[test]
    fn screen_preserves_combining_marks_and_skips_hidden_and_wide_spacers() {
        use alacritty_terminal::{event::VoidListener, vte::ansi::Processor};
        let mut t = Term::new(Config::default(), &TermSize::new(5, 4), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(
            &mut t,
            "abcд\u{301}界.\r\n\x1b[8ma\u{301}\x1b[28m!".as_bytes(),
        );
        assert_eq!(screen_text(&t).trim_end(), "abcд\u{301}界.\n !");
    }

    #[test]
    fn grow_and_restore_does_not_resurrect_old_lines_above_a_live_prompt() {
        use alacritty_terminal::{event::VoidListener, vte::ansi::Processor};
        let dimensions = |rows, cols| WindowSize {
            num_lines: rows,
            num_cols: cols,
            cell_width: 8,
            cell_height: 17,
        };
        for cursor in 1..=6 {
            let mut t = Term::new(Config::default(), &TermSize::new(20, 6), VoidListener);
            let mut parser: Processor = Processor::new();
            parser.advance(
                &mut t,
                format!("0\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9\x1b[{cursor};1H")
                    .as_bytes(),
            );
            assert_eq!(t.history_size(), 4);
            resize_grid(&mut t, dimensions(9, 22));
            if cursor < 6 {
                assert_eq!(t.history_size(), 4);
                assert_eq!(t.grid().cursor.point.line, Line(cursor - 1));
                assert_eq!(screen_text(&t).trim_end(), "4\n5\n6\n7\n8\n9");
            } else {
                assert_eq!(t.history_size(), 1);
                assert_eq!(t.grid().cursor.point.line, Line(8));
                assert_eq!(screen_text(&t).trim_end(), "1\n2\n3\n4\n5\n6\n7\n8\n9");
            }
            resize_grid(&mut t, dimensions(6, 20));
            assert_eq!(screen_text(&t).trim_end(), "4\n5\n6\n7\n8\n9");
        }
    }

    #[cfg(unix)]
    #[test]
    fn synchronized_history_replay_keeps_the_reader_on_the_same_row() {
        use eframe::egui::*;
        let ctx = Context::default();
        let script = r#"
            lines() { i=0; while [ "$i" -lt 80 ]; do printf '%s%02d\n' "$1" "$i"; i=$((i+1)); done; }
            stty -echo
            lines A; printf READY
            read -r signal
            printf '\033[3J\033[H\033[2J\033[?2026h'
            lines B; printf 'REPLAYED\033[?2026l'
        "#;
        let options = tty::Options {
            shell: Some(tty::Shell::new(
                "/bin/sh".into(),
                vec!["-c".into(), script.into()],
            )),
            ..Default::default()
        };
        let area = Rect::from_min_size(Pos2::ZERO, vec2(560., 210.));
        let s = Session::start(&ctx, options, crate::screen::size(area, 14.), 1000).unwrap();
        let prefs = serde_json::json!({"terminalEngine":"ghostty","terminalBackground":"none"});
        let paint = || {
            let _ = ctx.run(RawInput::default(), |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let response = ui.interact(area, Id::new("tty"), Sense::click_and_drag());
                    crate::screen::draw(
                        ui,
                        &s,
                        (14., 1.),
                        false,
                        &response,
                        (&prefs, &prefs, false, None),
                        None,
                    );
                });
            });
        };
        let until = Instant::now() + Duration::from_secs(10);
        while !s.visible_text(2000).contains("READY") {
            assert!(!s.closed() && Instant::now() < until);
            thread::sleep(Duration::from_millis(10));
        }
        paint();
        {
            let mut t = s.term.lock();
            t.scroll_display(Scroll::Top);
            t.scroll_display(Scroll::Delta(-5));
        }
        paint();
        assert_eq!(s.visible_text(2000).lines().next(), Some("A05"));
        // A reply to new input can itself start a fresh redraw.
        s.write("\r".into());
        while !s.closed() {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(10));
        }
        paint();
        assert_eq!(s.visible_text(2000).lines().next(), Some("B05"));
        s.term.lock().scroll_display(Scroll::Top);
        assert_eq!(s.visible_text(2000).lines().next(), Some("B00"));
    }

    #[test]
    fn shell_roundtrip() {
        let mut size = WindowSize {
            num_lines: 12,
            num_cols: 72,
            cell_width: 8,
            cell_height: 16,
        };
        #[cfg(unix)]
        let shell = tty::Shell::new("/bin/sh".into(), vec![]);
        #[cfg(windows)]
        let shell = tty::Shell::new("cmd.exe".into(), vec!["/D".into()]);
        let s = Session::start(
            &Context::default(),
            tty::Options {
                shell: Some(shell),
                ..Default::default()
            },
            size,
            10,
        )
        .unwrap();
        size.num_cols = 93;
        s.resize(size);
        assert_eq!(s.term.lock().grid().columns(), 93);
        #[cfg(unix)]
        s.write("i=0; while [ $i -lt 100 ]; do echo $i; i=$((i+1)); done; printf 'Привет-%s\\n' Rust; stty size; exit\r".into());
        #[cfg(windows)]
        s.write("echo result-%OS%\rexit\r".into());
        let deadline = Instant::now() + Duration::from_secs(8);
        while !s.closed() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20))
        }
        assert!(s.closed());
        let t = s.term.lock();
        let text: String = t.renderable_content().display_iter.map(|c| c.c).collect();
        #[cfg(unix)]
        assert!(
            text.contains("Привет-Rust") && text.contains("12 93"),
            "{text}"
        );
        #[cfg(windows)]
        assert!(text.contains("result-Windows_NT"), "{text}");
        assert!(t.grid().history_size() <= 10)
    }

    #[cfg(windows)]
    #[test]
    fn conpty_keeps_the_tail_after_a_burst_and_exit() {
        let s = Session::start(
            &Context::default(),
            tty::Options {
                shell: Some(tty::Shell::new(
                    "cmd.exe".into(),
                    vec!["/D".into(), "/Q".into()],
                )),
                ..Default::default()
            },
            WindowSize {
                num_cols: 100,
                num_lines: 14,
                cell_width: 8,
                cell_height: 16,
            },
            60,
        )
        .unwrap();
        s.write("for /l %i in (1,1,4000) do @echo ROW-%i-abcdefghijklmnopqrstuvwxyz0123456789\recho END-%OS%\rexit 0\r".into());
        let until = Instant::now() + Duration::from_secs(60);
        while !s.closed() && Instant::now() < until {
            thread::sleep(Duration::from_millis(20))
        }
        assert!(s.closed());
        let screen = s.visible_text(3000);
        assert!(
            screen.contains("ROW-4000-") && screen.contains("END-Windows_NT"),
            "{screen}"
        );
        assert!(
            s.events
                .status
                .get()
                .is_some_and(std::process::ExitStatus::success)
        );
        assert!(s.term.lock().grid().history_size() <= 60);
    }
}

#[test]
fn user_qa_shell_restart_preserves_display_but_not_process_or_input() {
    let ctx = Context::default();
    let size = WindowSize {
        num_lines: 25,
        num_cols: 97,
        cell_width: 8,
        cell_height: 16,
    };
    let launch = |token: &str, old: Option<&Session>| {
        #[cfg(windows)]
        let shell = tty::Shell::new(
            "cmd.exe".into(),
            vec!["/D".into(), "/C".into(), format!("echo {token}")],
        );
        #[cfg(unix)]
        let shell = tty::Shell::new("/bin/sh".into(), vec!["-c".into(), format!("echo {token}")]);
        let s = Session::start_with_screen(
            &ctx,
            tty::Options {
                shell: Some(shell),
                ..Default::default()
            },
            size,
            (128, Default::default()),
            old,
            0,
            None,
        )
        .unwrap();
        let start = std::time::Instant::now();
        while !s.closed() && start.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert!(s.closed());
        assert!(s.visible_text(4000).contains(token));
        s
    };
    let first = launch("FIRST_13601", None);
    let second = launch("SECOND_98031", Some(&first));
    let output = second.visible_text(4000);
    assert!(output.contains("FIRST_13601"), "{output}");
    assert!(!second.wrote.load(Ordering::Relaxed));
    let independent = launch("CLEAN_02145", None);
    assert!(!independent.visible_text(4000).contains("FIRST_13601"));
}
