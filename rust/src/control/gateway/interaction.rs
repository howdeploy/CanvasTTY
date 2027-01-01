use super::*;
use crate::session::output::History;

pub(super) fn capabilities(card: &Card) -> Value {
    json!({"result":card.kind==1&&card.target.is_none()&&card.options.environment.is_none(),"menus":card.kind==1})
}
fn screen_ready(kind: usize, screen: &str) -> bool {
    if !matches!(kind, 1 | 2 | 4) || codex_review(screen) || approval(screen) {
        return false;
    }
    empty_composer(screen) || kind == 4 && screen.trim_end().ends_with("Kimi >")
}
fn approval(screen: &str) -> bool {
    let lower = screen.to_ascii_lowercase();
    [
        "would you like to run the following command",
        "would you like to make the following edits",
        "would you like to grant these permissions",
        "needs your approval",
        "do you want to approve",
        "update model permissions",
        "yes, proceed",
        "no, and tell codex",
        "yes, and don't ask",
        "yes, and don’t ask",
    ]
    .iter()
    .any(|s| lower.contains(s))
}
struct Menu<'a> {
    first: usize,
    selected: usize,
    labels: Vec<&'a str>,
}
impl<'a> Menu<'a> {
    fn parse(screen: &'a str) -> Option<Self> {
        let mut selected = None;
        let mut first = None;
        let mut labels = Vec::new();
        for (i, line) in screen.lines().enumerate() {
            let line = line.trim();
            let value = line.strip_prefix('›').unwrap_or(line).trim_start();
            let Some((before, after)) = value.split_once('.') else {
                continue;
            };
            if !after.starts_with(char::is_whitespace)
                || after.trim().is_empty()
                || !before.bytes().all(|b| b.is_ascii_digit())
            {
                continue;
            }
            let index = before.parse::<usize>().ok()?;
            if index != labels.len() + 1
                || index > 12
                || first.is_some_and(|start| start + labels.len() != i)
            {
                return None;
            }
            if line.starts_with('›') && selected.replace(index).is_some() {
                return None;
            }
            first.get_or_insert(i);
            labels.push(after.trim());
        }
        if labels.len() < 2 {
            return None;
        }
        Some(Self {
            first: first?,
            selected: selected?,
            labels,
        })
    }
    fn value(&self, screen: &str) -> Value {
        let options: Vec<_> = self
            .labels
            .iter()
            .enumerate()
            .map(|(i, label)| json!({"number":i+1,"label":label}))
            .collect();
        json!({"selected":self.selected,"revision":hash(screen),"options":options})
    }
    fn delegated(&self, screen: &str, choice: Option<usize>) -> bool {
        if approval(screen) {
            return false;
        }
        let mut above = screen
            .lines()
            .skip(self.first.saturating_sub(3))
            .take(self.first.min(3))
            .map(str::trim);
        match self.labels.as_slice() {
            [
                "Review hooks",
                "Trust all and continue",
                "Continue without hooks",
            ] => choice.is_none_or(|n| n == 3) && above.any(|s| s.starts_with("Hooks need review")),
            [
                "Switch model",
                "Keep current model",
                "Keep current model (never show again)",
            ] => above.any(|s| s.starts_with("Approaching rate limits")),
            ["Update now", "Skip", "Skip until next version"] => {
                above.any(|s| s.starts_with("Update available"))
            }
            _ => false,
        }
    }
}
fn menu_keys(
    screen: &str,
    params: &Value,
    dismiss: bool,
    delegated: bool,
) -> Result<String, Failure> {
    let stale = || Failure::new("STALE_MENU", "Inspect the current screen before choosing.");
    if params["revision"] != hash(screen) {
        return Err(stale());
    }
    let menu = Menu::parse(screen);
    let choice = if dismiss {
        None
    } else {
        let len = menu.as_ref().ok_or_else(stale)?.labels.len();
        Some(
            params["choice"]
                .as_u64()
                .filter(|n| *n > 0 && *n <= len as u64)
                .ok_or_else(|| invalid("Choose an observed option."))? as usize,
        )
    };
    if delegated && !menu.as_ref().is_some_and(|m| m.delegated(screen, choice)) {
        return Err(Failure::new(
            "NEEDS_PERSON",
            "Only the person may answer this prompt.",
        ));
    }
    if let Some(choice) = choice {
        let selected = menu.ok_or_else(stale)?.selected;
        let arrow = if choice < selected {
            "\x1b[A"
        } else {
            "\x1b[B"
        };
        Ok(arrow.repeat(choice.abs_diff(selected)) + "\r")
    } else {
        if !screen
            .to_ascii_lowercase()
            .lines()
            .any(|line| line.contains("press") && line.contains("esc"))
        {
            return Err(Failure::new("NOT_MENU", "No dismissible menu is visible."));
        }
        Ok("\x1b".into())
    }
}
fn prompt_input(params: &Value) -> Result<String, Failure> {
    let text = string(params, "text", 16000)?.replace("\r\n", "\n");
    if text.trim_start().starts_with('/')
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n'))
    {
        return Err(invalid("send accepts prompt text only."));
    }
    Ok(text)
}

pub(super) struct Owned {
    pub owner: String,
    started: Option<Instant>,
    created_at: i64,
    log: Option<Arc<Mutex<History>>>,
    turn: Option<Value>,
    initial_reports: u64,
    result: Option<Value>,
    receipt: Option<Value>,
    revision: u64,
}
impl Owned {
    pub fn new(owner: String, card: &Card) -> Self {
        Self {
            owner,
            started: card.session.as_ref().map(|s| s.started),
            created_at: chrono::Utc::now().timestamp_millis(),
            log: card.session.as_ref().map(|s| s.share_output()),
            turn: None,
            initial_reports: 0,
            result: None,
            receipt: None,
            revision: 0,
        }
    }
    pub fn matches(&self, owner: &str, card: &Card) -> bool {
        self.owner == owner && self.started == card.session.as_ref().map(|s| s.started)
    }
    pub fn observe(&mut self, card: &Card) {
        let Some(session) = card.session.as_ref() else {
            return;
        };
        if self.started.is_none() {
            self.started = Some(session.started);
            self.log = Some(session.share_output());
        }
        if self.started != Some(session.started) {
            return;
        }
        let Some(turn) = &mut self.turn else {
            return;
        };
        if matches!(
            turn["state"].as_str(),
            Some("completed" | "interrupted" | "no_result")
        ) {
            return;
        }
        let phase = session.signals.phase();
        let answer = session.watch.as_ref().and_then(|w| w.answer());
        if session.signals.reports() > self.initial_reports
            || phase == Some("working")
            || answer.is_some()
            || session.watch.is_none() && phase.is_none() && session.busy()
        {
            turn["sawWorking"] = json!(true);
            turn["state"] = json!("working");
        }
        if session.closed()
            || turn["sawWorking"] == true
                && (phase == Some("idle")
                    || session.watch.is_none() && phase.is_none() && !session.busy())
        {
            turn["state"] = json!(if turn["interruptRequested"] == true {
                "interrupted"
            } else if answer.is_some() {
                "completed"
            } else {
                "no_result"
            });
            turn["result"] = answer.unwrap_or(Value::Null);
            self.revision += 1;
            self.result = Some(turn.clone());
        }
    }
    pub fn metadata(&self, card: &Card) -> Value {
        let mut row = info(card);
        let map = row.as_object_mut().unwrap();
        map.remove("sessionId");
        map.remove("state");
        row["id"] = json!(card.id.to_string());
        row["title"] = json!(redact::masked_tail(&card.name, 80));
        row["profile"] = json!(card.options.profile);
        row["startedAt"] = json!(self.created_at);
        row["cwd"] = json!(card.dir);
        row["position"] = json!({"x":card.xy[0],"y":card.xy[1]});
        row["size"] = json!({"width":card.wh[0],"height":card.wh[1]});
        if !card.error.is_empty() {
            row["failureDetails"] = json!(redact::masked_tail(&card.error, 1024));
        }
        row
    }
    pub fn perform(&mut self, c: &Card, call: &Call, lifecycle: bool) -> Answer {
        let p = &call.params;
        let method = call.method.as_str();
        fields(
            p,
            match method {
                "result" => &["sessionId", "after"],
                "choose" => &["sessionId", "choice", "revision"],
                "dismiss" => &["sessionId", "revision"],
                "send" => &["sessionId", "text"],
                _ => &["sessionId"],
            },
        )?;
        let id = c.id.to_string();
        if method == "status" {
            let turn = self
                .turn
                .as_ref()
                .map(|t| json!({"id":t["id"],"state":t["state"]}));
            return Ok(
                json!({"session":self.metadata(c),"resultRevision":self.revision,"delivery":self.receipt,"turn":turn}),
            );
        }
        if method == "result" {
            let after = p
                .get("after")
                .map_or(Some(0), Value::as_u64)
                .filter(|v| *v < (1 << 53))
                .ok_or_else(|| invalid("Invalid result revision"))?;
            let fresh = self.revision > after;
            return Ok(
                json!({"session":self.metadata(c),"resultRevision":self.revision,"fresh":fresh,"turn":if fresh{self.result.as_ref()}else{None}}),
            );
        }
        let s = c
            .session
            .as_ref()
            .ok_or_else(|| Failure::new("NOT_READY", "The session is still starting."))?;
        let screen = s.visible_text(24000);
        let ready = screen_ready(c.kind, &screen);
        if method == "screen" {
            let interaction = if c.kind == 1 {
                Menu::parse(&screen).map(|m| m.value(&screen))
            } else {
                None
            };
            let offset = self
                .log
                .as_ref()
                .and_then(|log| s.output_page(log, None)["offset"].as_u64())
                .unwrap_or_default();
            return Ok(
                json!({"sessionId":id,"text":screen,"revision":hash(&screen),"outputOffset":offset,"interaction":interaction,"composerReady":ready}),
            );
        }
        if s.closed() {
            return Err(Failure::new("SESSION_EXITED", "The session exited."));
        }
        if call.scope.is_some()
            && (state(c) == "needs_approval" || c.kind == 1 && approval(&screen))
            && method != "interrupt"
        {
            return Err(Failure::new(
                "NEEDS_PERSON",
                "Only the person may answer this prompt.",
            ));
        }
        match method {
            "choose" | "dismiss" => {
                if c.kind != 1 {
                    return Err(Failure::new(
                        "NOT_SUPPORTED",
                        "Menu controls require Codex.",
                    ));
                }
                if method == "dismiss" && (ready || state(c) == "working") {
                    return Err(Failure::new("NOT_MENU", "No idle menu."));
                }
                let keys = menu_keys(&screen, p, method == "dismiss", call.scope.is_some())?;
                if hash(&s.visible_text(24000)) != hash(&screen) {
                    return Err(Failure::new("STALE_MENU", "Screen changed."));
                }
                s.write(keys);
                let mut answer = json!({"sessionId":id,"delivery":"written-to-pty"});
                if method == "choose" {
                    answer["choice"] = p["choice"].clone();
                }
                Ok(answer)
            }
            "interrupt" => {
                let turn = self
                    .turn
                    .as_mut()
                    .filter(|t| t["state"] == "queued" || t["state"] == "working")
                    .ok_or_else(|| Failure::new("NO_ACTIVE_TURN", "No active submitted turn."))?;
                s.write("\x03".into());
                turn["interruptRequested"] = json!(true);
                Ok(
                    json!({"sessionId":id,"turnId":turn["id"],"interruptRequested":true,"stopped":false}),
                )
            }
            "send" => {
                if !lifecycle {
                    return Err(Failure::new(
                        "LIFECYCLE_DISABLED",
                        "Enable agent lifecycle hooks.",
                    ));
                }
                if self
                    .turn
                    .as_ref()
                    .is_some_and(|t| t["state"] == "queued" || t["state"] == "working")
                {
                    return Err(Failure::new("BUSY", "A submitted turn has not finished."));
                }
                let text = prompt_input(p)?;
                if state(c) != "idle"
                    || matches!(c.kind, 1 | 2 | 4) && s.channel.is_none() && !ready
                {
                    return Err(Failure::new(
                        "NOT_READY",
                        "Inspect the session and wait for the empty composer.",
                    ));
                }
                self.initial_reports = s.signals.reports();
                send_text(c, &text, true).map_err(|e| Failure::new("NOT_READY", e))?;
                self.turn = Some(
                    json!({"id":call.id,"state":"queued","sawWorking":false,"nativeTurnId":null,"interruptRequested":false,"result":null}),
                );
                self.receipt = Some(json!({"stage":"submitted","acceptance":"unconfirmed"}));
                Ok(
                    json!({"sessionId":id,"turnId":call.id,"resultRevisionBefore":self.revision,"delivery":"written-to-pty","receipt":self.receipt}),
                )
            }
            _ => Err(invalid("Unsupported command")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn menu_revisions_and_agent_approval_boundaries() {
        let screen = "Hooks need review\n› 1. Review hooks\n  2. Trust all and continue\n  3. Continue without hooks";
        let mut p = json!({"revision":hash(screen),"choice":2});
        assert_eq!(
            menu_keys(screen, &p, false, true).unwrap_err().code,
            "NEEDS_PERSON"
        );
        p["choice"] = json!(3);
        assert_eq!(
            menu_keys(screen, &p, false, true).unwrap(),
            "\x1b[B\x1b[B\r"
        );
        assert_eq!(
            menu_keys("changed", &p, false, false).unwrap_err().code,
            "STALE_MENU"
        );
        let blocked = "Would you like to run the following command?\n› 1. Yes, proceed\n2. No";
        assert!(approval(blocked));
        assert_eq!(
            menu_keys(
                blocked,
                &json!({"revision":hash(blocked),"choice":1}),
                false,
                true
            )
            .unwrap_err()
            .code,
            "NEEDS_PERSON"
        );
        for broken in ["1. one\n2. two", "› 1. one\n› 2. two", "› 1. one\n3. two"] {
            assert!(Menu::parse(broken).is_none());
        }
        for text in ["/go", "   /other", "\x1b[2J", "a\rb"] {
            assert!(prompt_input(&json!({"text":text})).is_err());
        }
    }
}
