//! Sending is deliberately split into paste, observed echo and a separate Enter.
use super::*;
use alacritty_terminal::{
    grid::Dimensions,
    index::{Column, Line},
    term::cell::Flags,
};

pub(in crate::material) fn blocked(c: &Card) -> Option<&'static str> {
    if !crate::agents::KINDS.contains(&c.kind) {
        return Some("handoffBlockNotAgent");
    }
    if c.target.is_some()
        || c.options.environment.is_some()
        || c.session.as_ref().is_some_and(|s| s.isolation.is_some())
    {
        return Some("handoffBlockRemote");
    }
    if c.preparing.is_some() || c.session.as_ref().is_some_and(|s| s.queued.is_some()) {
        return Some("handoffBlockStarting");
    }
    match control::state(c) {
        "idle" => None,
        "working" => Some("handoffBlockBusy"),
        "needs_approval" => Some("handoffBlockApproval"),
        _ => Some("handoffBlockExited"),
    }
}

fn recipient(cards: &[Card], request: &Request) -> Outcome<usize> {
    cards
        .iter()
        .position(|c| {
            c.id == request.target.0
                && c.kind == request.provider
                && c.session
                    .as_ref()
                    .is_some_and(|s| s.started == request.target.1 && !s.closed())
        })
        .ok_or_else(|| "handoffBlockExited".into())
}

// Read the live screen, never a scrollback row the user happened to be reading.
fn screen(s: &session::Session) -> (String, bool) {
    let t = s.term.lock();
    let mut text = String::new();
    let mut dim = false;
    let mut wrapped = false;
    for y in 0..t.screen_lines() {
        let mut row = String::new();
        let mut after_prompt = false;
        let mut all_dim = true;
        let mut placeholder = false;
        for x in 0..t.columns() {
            let cell = &t.grid()[Line(y as i32)][Column(x)];
            session::append_visible(&mut row, cell);
            if !cell.c.is_whitespace() {
                if after_prompt {
                    placeholder = true;
                    all_dim &= cell.flags.contains(Flags::DIM);
                } else if matches!(cell.c, '›' | '»') && row.trim().chars().count() == 1 {
                    after_prompt = true;
                }
            }
        }
        if after_prompt && !wrapped {
            dim = placeholder && all_dim
        }
        if !wrapped && y > 0 {
            text.push('\n')
        }
        wrapped = t.grid()[Line(y as i32)][t.last_column()]
            .flags
            .contains(Flags::WRAPLINE);
        text.push_str(if wrapped { &row } else { row.trim_end() });
    }
    (text, dim)
}

fn composer(text: &str, dim: bool, kind: usize) -> bool {
    let marker = |line: &str| {
        match kind {
            1 => line.trim_start().strip_prefix(['›', '»']),
            2 => line.trim_start().strip_prefix('❯'),
            _ => None,
        }
        .map(str::trim)
        .map(str::to_owned)
    };
    let mut lines = text.lines().rev();
    let Some(prompt) = lines.by_ref().find_map(marker) else {
        return false;
    };
    if text
        .lines()
        .rev()
        .take_while(|l| marker(l).is_none())
        .any(|line| {
            let line = line.trim();
            let footer = line.split_once(" · ").is_some_and(|(model, project)| {
                !project.trim().is_empty()
                    && matches!(
                        model.split_whitespace().last(),
                        Some(
                            "low"
                                | "medium"
                                | "high"
                                | "xhigh"
                                | "max"
                                | "ultra"
                                | "default"
                                | "none"
                        )
                    )
            });
            !line.is_empty()
                && !line.starts_with("? for shortcuts")
                && !footer
                && !line
                    .chars()
                    .all(|c| matches!(c, '─' | '━' | ' ' | '╰' | '╯'))
        })
    {
        return false;
    }
    for line in lines.take_while(|s| marker(s).is_none()) {
        let lower = line
            .trim_start_matches([' ', '│', '|', '•', '●', '*'])
            .to_lowercase();
        if [
            "starting mcp",
            "booting mcp",
            "model: loading",
            "do you trust the contents",
            "press enter to confirm",
            "update model permissions",
        ]
        .iter()
        .any(|p| lower.starts_with(p))
        {
            return false;
        }
    }
    if prompt.is_empty() {
        return true;
    }
    if kind != 1 || !dim {
        return false;
    }
    let prompt = prompt.replace(|c| ('\u{2800}'..='\u{28ff}').contains(&c), " ");
    [
        "Ask Codex to do anything",
        "Ask a follow-up question",
        "Find and fix a bug in @filename",
        "Implement {feature}",
        "Summarize recent commits",
        "Explain this codebase",
        "Write tests for @filename",
        "Improve documentation in @filename",
        "Use /skills to list available skills",
        "Run /review on my current changes",
        "Check recently modified functions for compatibility",
        "How many files have been modified?",
        "Will this algorithm scale well?",
    ]
    .iter()
    .any(|hint| hint.starts_with(prompt.trim()))
}

pub(in crate::material) fn preflight(
    card: &Card,
    key: (u64, Instant),
    submit: bool,
) -> Outcome<()> {
    if card.id != key.0
        || card
            .session
            .as_ref()
            .is_none_or(|s| s.started != key.1 || s.closed())
    {
        return Err("handoffBlockExited".into());
    }
    if let Some(reason) = blocked(card) {
        return Err(reason.into());
    }
    let s = control::input_session(card, true)?;
    if submit && matches!(card.kind, 1 | 2) {
        let (text, dim) = screen(s);
        if !composer(&text, dim, card.kind) {
            return Err("handoffBlockComposer".into());
        }
    }
    Ok(())
}

fn images(screen: &str) -> usize {
    screen
        .split("[Image #")
        .skip(1)
        .filter_map(|s| s.split_once(']').map(|(id, _)| id))
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .collect::<BTreeSet<_>>()
        .len()
}

fn compact(t: &str) -> String {
    t.chars()
        .filter(|c| !c.is_whitespace() && !('\u{2800}'..='\u{28ff}').contains(c))
        .collect()
}

#[test]
fn readiness_does_not_mistake_typed_text_for_a_footer_or_placeholder() {
    for prompt in [
        "› custom draft",
        "›\nsecond line · not a footer",
        "›\nPress enter to confirm",
        "Starting MCP servers (2/8)\n›",
        "› Implement {feature}",
        "›\n\n› nonempty",
    ] {
        assert!(!composer(prompt, false, 1), "{prompt}");
    }
    assert!(composer("› Implement {feature}\n? for shortcuts", true, 1));
    assert!(composer("›\nCodex high · project", false, 1));
    assert!(composer("❯", false, 2));
    assert!(!composer("❯ [Image #1]", false, 2));
}

#[test]
fn earlier_paste_or_image_markers_do_not_acknowledge_a_new_submission() {
    let screen = "CanvasTTY · handoff #3\n[Pasted text #14]\n[Image #1]";
    let text = "CanvasTTY · handoff #3\nHere is the task";
    assert!(!acknowledged(
        screen,
        &format!("{screen}\nCanvasTTY · handoff #3\nold message"),
        text
    ));
    assert!(!acknowledged(screen, screen, text));
    assert!(!acknowledged(
        screen,
        &format!("{screen}\n[Image #1]"),
        text
    ));
    assert!(acknowledged(screen, &format!("{screen}\n[Image #2]"), text));
    assert!(acknowledged(
        screen,
        &format!("{screen}\n[Pasted Content 15]"),
        text
    ));
    assert!(acknowledged(screen, &format!("{screen}\n{text}"), text));
}

fn acknowledged(before: &str, after: &str, message: &str) -> bool {
    let pastes =
        |v: &str| v.matches("[Pasted text #").count() + v.matches("[Pasted Content").count();
    if pastes(after) > pastes(before) || images(after) > images(before) {
        return true;
    }
    let body = compact(message);
    let tail = body
        .char_indices()
        .rev()
        .nth(47)
        .map_or(body.as_str(), |(i, _)| &body[i..]);
    !tail.is_empty() && compact(after).matches(tail).count() > compact(before).matches(tail).count()
}

pub(super) struct Dispatch {
    pub plan: package::Plan,
    pub attached: usize,
    submit: bool,
    next: usize,
    before: String,
    waiting: Option<(bool, Instant)>,
}
#[derive(Clone, Debug)]
pub(super) struct ResultState {
    pub state: Delivery,
    pub note: Option<String>,
    pub attached: usize,
}

impl Dispatch {
    pub fn start(plan: package::Plan, submit: bool) -> Self {
        Self {
            plan,
            submit,
            attached: 0,
            next: 0,
            before: String::new(),
            waiting: None,
        }
    }
    fn done(&self, state: Delivery, note: Option<&str>) -> Option<ResultState> {
        Some(ResultState {
            state,
            note: note.map(str::to_owned),
            attached: self.attached,
        })
    }

    pub fn step(&mut self, cards: &[Card], now: Instant) -> Outcome<Option<ResultState>> {
        let request = &self.plan.request;
        let card = &cards[recipient(cards, request)?];
        let s = card.session.as_ref().ok_or("handoffBlockExited")?;
        let observed = matches!(card.kind, 1 | 2);
        if self.waiting.is_none() && self.next == 0 {
            preflight(card, request.target, self.submit)?;
        }
        if let Some((waiting_image, deadline)) = self.waiting {
            let (current, _) = screen(s);
            if waiting_image {
                if images(&current) > images(&self.before) {
                    self.attached += 1
                } else if now < deadline {
                    return Ok(None);
                } else {
                    return Ok(self.done(Delivery::Failed, Some("handoffImagesNotSeen")));
                }
                self.waiting = None;
            } else {
                // Claude reports all images from one paste, sometimes on different frames.
                if card.kind == 2 {
                    self.attached = images(&current)
                        .saturating_sub(images(&self.before))
                        .min(self.plan.images.len());
                    if self.attached < self.plan.images.len() {
                        return Ok(if now < deadline {
                            None
                        } else {
                            self.done(Delivery::Pasted, Some("handoffImagesNotSeen"))
                        });
                    }
                }
                if !acknowledged(&self.before, &current, &self.plan.message) {
                    return Ok(if now >= deadline {
                        self.done(Delivery::Pasted, Some("handoffPastedNotSeen"))
                    } else {
                        None
                    });
                }
                if control::input_session(card, true).is_err()
                    || blocked(card).is_some_and(|reason| reason != "handoffBlockBusy")
                    || s.signals.phase() == Some("working")
                {
                    return Ok(self.done(Delivery::Pasted, Some("handoffPastedEnterFailed")));
                }
                s.write("\r".into());
                return Ok(self.done(Delivery::Submitted, None));
            }
        }
        if let Some(reason) = blocked(card).filter(|reason| *reason != "handoffBlockBusy") {
            return Err(reason.into());
        }
        if s.signals.phase() == Some("working") {
            return Err("handoffBlockBusy".into());
        }
        control::input_session(card, true)?;
        self.before = screen(s).0;
        if self.submit
            && card.kind == 1
            && let Some(image) = self.plan.images.get(self.next)
        {
            let path =
                drop_text(&[request.directory.join(image)], cfg!(windows)).ok_or(UNAVAILABLE)?;
            control::send_text(card, path.trim_end(), false)?;
            self.next += 1;
            self.waiting = Some((true, now + Duration::from_secs(8)));
            return Ok(None);
        }
        if self.next == 0 {
            remarks::deliver(card, request.target, &self.plan.message, self.submit)?;
        } else {
            control::send_text(card, &self.plan.message, false)?;
        }
        if !self.submit || !observed {
            return Ok(self.done(
                Delivery::Pasted,
                self.submit.then_some("handoffPastedNotObserved"),
            ));
        }
        let timeout = if card.kind == 2 && !self.plan.images.is_empty() {
            8
        } else {
            6
        };
        self.waiting = Some((false, now + Duration::from_secs(timeout)));
        Ok(None)
    }
}

pub(super) struct Turn {
    pub target: (u64, Instant),
    pub number: u64,
    pub folder: String,
    pub status: Delivery,
    pub at: Instant,
}

impl Canvas {
    pub(super) fn poll_handoff_turns(&mut self, ctx: &Context) {
        let mut changed = false;
        self.handoffs.turns.retain_mut(|turn| {
            let Some(c) = self.w.cards.iter().find(|c| {
                c.id == turn.target.0
                    && c.session
                        .as_ref()
                        .is_some_and(|s| s.started == turn.target.1)
            }) else {
                return false;
            };
            // Echoing the paste also counts as terminal activity. Only a provider event
            // can confirm that the agent actually began or completed a turn.
            let session = c.session.as_ref().unwrap();
            let state = if session.closed() {
                "exited"
            } else {
                session.signals.phase().unwrap_or("unavailable")
            };
            let next = match (turn.status, state) {
                (Delivery::Submitted, "working")
                    if turn.at.elapsed() < Duration::from_secs(600) =>
                {
                    Delivery::Started
                }
                (Delivery::Started, "idle" | "exited" | "failed" | "done") => Delivery::Ended,
                _ => return !matches!(state, "exited" | "failed"),
            };
            turn.status = next;
            for mark in self
                .w
                .cards
                .iter_mut()
                .filter_map(|c| c.material.as_mut())
                .flat_map(|m| &mut m.remarks)
            {
                if let Some(receipt) = mark
                    .extra
                    .as_mut()
                    .and_then(|d| d.handoff.as_mut())
                    .filter(|h| h.number == turn.number)
                {
                    receipt.state = next;
                    changed = true;
                }
            }
            !matches!(next, Delivery::Ended)
        });
        if changed {
            self.changed(ctx)
        }
    }
}
