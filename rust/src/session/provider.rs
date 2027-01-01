//! Observe typed provider status records on the same VT stream as the terminal.
use crate::lifecycle::Signals;
use std::path::Path;

pub(super) const RESPONSE: &[u8] =
    b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\";
const LIMIT: usize = 4096;

pub(crate) enum Source {
    Local(usize),
    ContainerPi(String),
}
impl From<usize> for Source {
    fn from(kind: usize) -> Self {
        Self::Local(kind)
    }
}

pub(super) struct Provider {
    kind: usize,
    signals: Signals,
    app: Option<String>,
    base: Option<String>,
    program: bool,
    pending: Option<Report>,
    pub reply: bool,
}

enum Report {
    Query,
    Clear,
    Program(&'static str),
    Pi(&'static str, String, bool),
    Title(String),
}

impl Provider {
    pub fn new(source: Source, cwd: Option<&Path>, signals: &Signals) -> Option<Self> {
        let (kind, app) = match source {
            Source::Local(1) => (1, Some("codex".into())),
            Source::Local(2) => (2, Some("claude-code".into())),
            Source::Local(7) => (7, None),
            Source::Local(15) => (15, Some("antigravity".into())),
            Source::ContainerPi(name) => (8, Some(name)),
            _ => return None,
        };
        let base = cwd
            .filter(|_| kind == 7)
            .and_then(Path::file_name)
            .map(|name| format!("Qwen - {}", name.to_string_lossy()));
        Some(Self {
            kind,
            signals: signals.clone(),
            app,
            base,
            program: false,
            pending: None,
            reply: false,
        })
    }

    fn parse(&self, parts: &[&[u8]]) -> Option<Report> {
        match parts {
            [b"7501", body] if self.app.is_some() && body.len() <= LIMIT => {
                if *body == b"?" {
                    return Some(Report::Query);
                }
                let (mut app, mut state) = (None, None);
                let (mut session, mut empty) = (None, false);
                for part in std::str::from_utf8(body).ok()?.split(':') {
                    let (name, value) = part.split_once('=')?;
                    if name.is_empty()
                        || !name.bytes().all(|b| b.is_ascii_lowercase())
                        || !value
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_.,+/=-".contains(&b))
                    {
                        return None;
                    }
                    match name {
                        "id" => return None,
                        "app" => app = Some(value),
                        "state" => state = Some(value),
                        "session" => session = Some(value),
                        "empty" => empty = value == "1",
                        _ => {}
                    }
                }
                if app != self.app.as_deref() {
                    return None;
                }
                if self.kind == 8 && state != Some("clear") {
                    let phase = match state? {
                        "idle" => "idle",
                        "working" => "working",
                        _ => return None,
                    };
                    let [_, id] = crate::history::resume_args(8, session?)?;
                    return Some(Report::Pi(phase, id, empty));
                }
                match state? {
                    "clear" => Some(Report::Clear),
                    "working" => Some(Report::Program("working")),
                    "blocked" => Some(Report::Program("needs_approval")),
                    "done" | "error" | "idle" => Some(Report::Program("idle")),
                    _ => None,
                }
            }
            [b"0" | b"2", title @ ..]
                if matches!(self.kind, 2 | 7) && !self.program && !title.is_empty() =>
            {
                if title.iter().map(|s| s.len()).sum::<usize>() > LIMIT {
                    return None;
                }
                Some(Report::Title(String::from_utf8(title.join(&b';')).ok()?))
            }
            _ => None,
        }
    }

    pub fn osc(&mut self, parts: &[&[u8]], bell: bool) {
        self.pending = self.parse(parts);
        if bell {
            self.finish(true);
        }
    }

    // VTE calls osc_dispatch on ESC, before it knows whether the next byte terminates the OSC.
    pub fn finish(&mut self, valid: bool) {
        let Some(report) = self.pending.take().filter(|_| valid) else {
            return;
        };
        match report {
            Report::Query => self.reply = true,
            Report::Clear => self.program = false,
            Report::Program(phase) => {
                self.program = true;
                self.signals.terminal(self.kind, phase);
            }
            Report::Pi(phase, id, empty) => {
                self.program = true;
                self.signals.container_pi(phase, id, empty);
            }
            Report::Title(value) => {
                let title = value.trim_end();
                let phase = match title.chars().next() {
                    Some(c @ ('◐' | '◑' | '✳')) if c != '◑' || self.kind == 2 => {
                        let rest = &title[c.len_utf8()..];
                        let Some(base) = rest
                            .strip_prefix('\u{fe0e}')
                            .unwrap_or(rest)
                            .strip_prefix(' ')
                        else {
                            return;
                        };
                        self.base = Some(base.to_owned());
                        if c != '✳' {
                            "working"
                        } else if self.kind == 7 {
                            "needs_approval"
                        } else {
                            "idle"
                        }
                    }
                    _ if self.base.as_deref() == Some(title) => "idle",
                    _ => return,
                };
                self.signals.terminal(self.kind, phase);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::viewport::Viewport;
    #[test]
    fn pi_frames_bind_one_launch_and_change_the_exact_conversation_only_on_completion() {
        let signals = Signals::default();
        let app = "canvastty-pi-12345678-1234-4123-8123-123456789abc";
        let id = "12345678-5678-4567-8123-123456789abc";
        let mut view = Viewport::new(Source::ContainerPi(app.to_owned()), None, &signals);
        for body in [
            format!("app={app}:state=working:session=bad"),
            format!("app={app}-old:state=working:session={id}"),
            format!("app={app}:state=done:session={id}"),
            format!("app={app}:state=working:id=child:session={id}"),
        ] {
            let _ = view.output(format!("\x1b]7501;{body}\x07").as_bytes());
            assert!(signals.phase().is_none());
        }
        let _ =
            view.output(format!("\x1b]7501;app={app}:state=idle:session={id}:empty=").as_bytes());
        assert!(signals.phase().is_none());
        let _ = view.output(b"1\x1b\\");
        assert_eq!(signals.take(), (Some(id.to_owned()), false, true));
        let _=view.output(format!("\x1b]7501;app={app}:state=working:session={id}\x07\x1b]7501;app={app}:state=idle:session={id}:empty=0\x07").as_bytes());
        assert_eq!(signals.reports(), 1);
        assert_eq!(signals.phase(), Some("idle"));
        assert_eq!(signals.take(), (Some(id.to_owned()), false, false));
    }
    #[test]
    fn queries_coalesce_and_a_fast_turn_is_not_lost_at_the_end_of_one_read() {
        for kind in [0, 1, 2, 3, 7, 15] {
            let signals = Signals::default();
            let mut view = Viewport::new(kind, Some(Path::new("projects/Q1")), &signals);
            let _ = view.output(b"\x1b]7501;?\x1b");
            assert!(!view.take_query());
            let _ = view.output(b"\\\x1b]7501;?\x07");
            assert_eq!(view.take_query(), matches!(kind, 1 | 2 | 15));
            assert!(!view.take_query());
            let _ = view.output(b"\x1b]0;Qwen - Q1\x07");
            assert_eq!(signals.phase(), (kind == 7).then_some("idle"));
            let _ = view
                .output(b"\x1b]7501;app=codex:state=working\x07\x1b]7501;state=done:app=codex\x07");
            assert_eq!(signals.reports(), u64::from(kind == 1));
            assert_eq!(signals.phase(), matches!(kind, 1 | 7).then_some("idle"));
        }
    }
    #[test]
    fn bounded_reports_recover_from_an_incomplete_oversized_title() {
        let signals = Signals::default();
        let mut view = Viewport::new(2, None, &signals);
        let _ = view.output(format!("\x1b]2;◐ {}", "x".repeat(5000)).as_bytes());
        let _ = view.output("\x1b]2;✳ Claude · 你好\x07".as_bytes());
        assert_eq!(signals.phase(), Some("idle"));
        assert_eq!(signals.reports(), 0);
        let _ = view.output(b"\x1b]7501;app=claude-code:state=blocked\x1b");
        assert_eq!(signals.phase(), Some("idle"));
        let _ = view.output(b"\\");
        assert_eq!(signals.wait_phase(), Some("needs_approval"));
        assert_eq!(signals.wait_phase(), Some("working"));
    }

    #[cfg(unix)]
    #[test]
    fn real_pty_receives_the_status_negotiation_reply_without_manual_input() {
        use crate::session::{Session, tty};
        use alacritty_terminal::event::WindowSize;
        use std::{
            sync::atomic::Ordering,
            time::{Duration, Instant},
        };
        let dir = tempfile::tempdir().unwrap();
        let script = format!(
            "stty raw -echo; printf '\\033]7501;?\\007'; dd bs=1 count={} of=reply 2>/dev/null",
            RESPONSE.len()
        );
        let opts = tty::Options {
            shell: Some(tty::Shell::new("/bin/sh".into(), vec!["-c".into(), script])),
            working_directory: Some(dir.path().to_path_buf()),
            ..Default::default()
        };
        let session = Session::start_with_screen(
            &Default::default(),
            opts,
            WindowSize {
                num_cols: 80,
                num_lines: 24,
                cell_width: 8,
                cell_height: 16,
            },
            (200, Default::default()),
            None,
            1,
            None,
        )
        .unwrap();
        let start = Instant::now();
        while !session.closed() && start.elapsed() < Duration::from_secs(7) {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(session.closed());
        assert!(!session.wrote.load(Ordering::Relaxed));
        assert_eq!(std::fs::read(dir.path().join("reply")).unwrap(), RESPONSE);
    }
}
