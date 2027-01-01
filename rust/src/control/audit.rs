//! Keep the MCP activity feed scoped to its bridge. Only the fixed, redacted
//! subset below can reach the profile's append-only browser log.
use super::*;
use sha2::{Digest, Sha256};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};

mod store;

pub(super) fn request_id(id: &Value, tool: &str, args: &Value) -> String {
    let mut key = json!({"mcpId":id,"tool":tool,"args":args});
    key.sort_all_objects();
    format!("mcp:{}", hex::encode(Sha256::digest(key.to_string())))
}

// The controller processes one browser request at a time. Even a second helper
// reconnecting to the same bridge must not repeat a click or form submission.
#[derive(Default)]
pub(super) struct Replay {
    done: HashMap<String, (Instant, Result<Value, String>)>,
    rate: std::collections::VecDeque<Instant>,
}
impl Replay {
    pub(super) fn check(
        &mut self,
        request: &Request,
        now: Instant,
    ) -> Option<Result<Value, String>> {
        self.done
            .retain(|_, (at, _)| now.duration_since(*at) < Duration::from_secs(600));
        if let Some((_, result)) = request.browser_id.as_ref().and_then(|id| self.done.get(id)) {
            return Some(result.clone());
        }
        while self
            .rate
            .front()
            .is_some_and(|at| now.duration_since(*at) > Duration::from_secs(10))
        {
            self.rate.pop_front();
        }
        if self.rate.len() >= 100 || (mutation(&request.action) && self.done.len() >= 10_000) {
            return Some(Err("RATE_LIMITED: слишком много команд браузера".into()));
        }
        self.rate.push_back(now);
        None
    }
    fn remember(&mut self, request: &Request, result: &Result<Value, String>) {
        if mutation(&request.action)
            && let Some(id) = &request.browser_id
        {
            self.done
                .insert(id.clone(), (Instant::now(), result.clone()));
        }
    }
}

const UNAVAILABLE: &str = "AUDIT_UNAVAILABLE: не удалось записать журнал браузера";

type Write = (Value, Option<mpsc::Sender<bool>>);

#[derive(Default)]
pub(super) struct Journal {
    sender: Option<SyncSender<Write>>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Drop for Journal {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}
impl Journal {
    fn queue(
        &mut self,
        profile: &Path,
        ctx: &Context,
        row: Value,
        ack: Option<mpsc::Sender<bool>>,
    ) -> bool {
        if self.sender.is_none() {
            let (tx, rx) = mpsc::sync_channel::<Write>(32);
            let dir = profile.to_owned();
            let ctx = ctx.clone();
            let Ok(handle) = std::thread::Builder::new()
                .name("browser-audit".into())
                .spawn(move || {
                    let mut store = store::Store::open(&dir);
                    while let Ok((record, ack)) = rx.recv() {
                        let saved = match &mut store {
                            Ok(open) => open.append(record).is_ok(),
                            Err(_) => false,
                        };
                        if !saved {
                            eprintln!("{UNAVAILABLE}");
                        }
                        if let Some(ack) = ack {
                            let _ = ack.send(saved);
                            ctx.request_repaint();
                        }
                    }
                })
            else {
                return false;
            };
            self.sender = Some(tx);
            self.worker = Some(handle);
        }
        self.sender
            .as_ref()
            .is_some_and(|tx| tx.try_send((row, ack)).is_ok())
    }
}

fn mutation(action: &str) -> bool {
    !matches!(
        action,
        "browser_list_tabs"
            | "browser_observe"
            | "browser_read_page"
            | "browser_screenshot"
            | "browser_wait_for"
            | "browser_download_wait"
            | "browser_get_activity"
    )
}

fn target_hash(args: &Value) -> Option<String> {
    let mut targets = Vec::new();
    for key in ["url", "ref", "targetRef", "value"] {
        let v = &args[key];
        if let Some(s) = v
            .as_str()
            .or_else(|| v["ref"].as_str())
            .filter(|s| !s.is_empty())
        {
            targets.push(s);
        }
    }
    (!targets.is_empty()).then(|| hex::encode(Sha256::digest(targets.join("|"))))
}

#[derive(PartialEq)]
pub(super) struct Document {
    card: u64,
    tab: u64,
    revision: u64,
    origin: String,
}

pub(super) fn document(w: &Workspace, r: &Request) -> Option<Document> {
    if matches!(
        r.action.as_str(),
        "browser_new_tab" | "browser_get_activity" | "browser_list_tabs" | "browser_download_wait"
    ) {
        return None;
    }
    let card = w.cards.iter().rev().find(|c| c.kind == BROWSER)?;
    let (tab, revision, origin) = card.browser.audit_target(&r.args)?;
    Some(Document {
        card: card.id,
        tab,
        revision,
        origin,
    })
}

pub(super) struct Call {
    pub owner: String,
    pub request: Request,
    start: Instant,
    target: Option<Document>,
    event: Value,
}
impl Call {
    fn new(w: &Workspace, owner: String, r: Request, session: u64, kind: usize) -> Self {
        let target = document(w, &r);
        let tab = target.as_ref().map(|d| d.tab.to_string());
        let rev = target.as_ref().map(|d| d.revision);
        let origin = target
            .as_ref()
            .map(|d| d.origin.as_str())
            .filter(|s| !s.is_empty());
        let now = chrono::Utc::now();
        let event = json!({
            "timestamp":now.timestamp_millis(),
            "requestId":r.browser_id.clone().unwrap_or_else(||format!("browser-{session}-{}",now.timestamp_micros())),
            "actorKind":"agent","actorId":format!("agent-{session}"),
            "provider":APPS[kind].to_ascii_lowercase(),"terminalSessionId":session.to_string(),
            "operation":r.action,"tabId":tab,"origin":origin,"targetHash":target_hash(&r.args),
            "revisionBefore":rev,"revisionAfter":null,"durationMs":null,"ok":null,"errorCode":null,
        });
        Self {
            owner,
            request: r,
            start: Instant::now(),
            target,
            event,
        }
    }
    fn attempt(&self) -> Value {
        let mut row = self.event.clone();
        row["phase"] = json!("attempt");
        row["result"] = json!("attempt");
        row["details"] = json!({"revision":row["revisionBefore"],"targetHash":row["targetHash"]});
        row
    }
}

pub(super) struct Approval {
    call: Call,
    ready: Receiver<bool>,
}

#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
impl Control {
    pub(crate) fn human_dialog(
        &mut self,
        ctx: &Context,
        root: &Path,
        (id, rev, origin, ok): (u64, u64, String, bool),
    ) {
        let now = chrono::Utc::now();
        // Only the outcome of the native dialog enters the log, never its text or the answer.
        let mut row = json!({"timestamp":now.timestamp_millis(),"requestId":format!("dialog-{}",now.timestamp_micros()),
            "actorKind":"human","actorId":"window","provider":null,"terminalSessionId":null,
            "operation":"browser_handle_dialog","tabId":id.to_string(),"origin":crate::browser::public_url(&origin),
            "phase":"attempt","result":"attempt","revisionBefore":rev,"revisionAfter":null,
            "targetHash":null,"durationMs":null,"ok":null,"errorCode":null,"details":null});
        if !self.browser_log.queue(root, ctx, row.clone(), None) {
            eprintln!("{UNAVAILABLE}");
            return;
        }
        row["phase"] = json!("result");
        row["result"] = json!(if ok { "ok" } else { "error" });
        row["revisionAfter"] = json!(rev);
        row["durationMs"] = json!(0);
        row["ok"] = json!(ok);
        if !ok {
            row["errorCode"] = json!("COMMAND_FAILED");
        }
        if !self.browser_log.queue(root, ctx, row, None) {
            eprintln!("{UNAVAILABLE}");
        }
    }
}

impl Canvas {
    fn log_event(&mut self, ctx: &Context, event: Value, ack: Option<mpsc::Sender<bool>>) -> bool {
        self.path
            .parent()
            .is_some_and(|root| self.control.browser_log.queue(root, ctx, event, ack))
    }
    pub(super) fn browser_request(
        &mut self,
        ctx: &Context,
        owner: String,
        r: Request,
        approved: bool,
    ) {
        let Some(parent) = self
            .w
            .cards
            .iter()
            .find(|c| bridge(c).is_some_and(|b| b.owner == owner))
        else {
            r.answer(Err("Доступ отозван".into()));
            return;
        };
        let call = Call::new(&self.w, owner, r, parent.id, parent.kind);
        let shown = self.control.requested_document.take();
        if !approved || Instant::now() >= call.request.deadline {
            self.browser_finish(ctx, call, Err("Действие отклонено".into()));
        } else if shown != call.target {
            self.browser_finish(ctx, call, Err("STALE_REF: вкладка изменилась".into()));
        } else if mutation(&call.request.action) {
            let (tx, ready) = mpsc::channel();
            if self.log_event(ctx, call.attempt(), Some(tx)) {
                self.control.authorizing = Some(Approval { call, ready });
                ctx.request_repaint();
            } else {
                self.browser_finish(ctx, call, Err(UNAVAILABLE.into()));
            }
        } else {
            self.run_browser(ctx, call);
        }
    }

    pub(super) fn poll_audit(&mut self, ctx: &Context) -> bool {
        let Some(waiting) = self.control.authorizing.take() else {
            return false;
        };
        let r = &waiting.call.request;
        let result = if self.w.prefs["browserAgentAccess"] != true || Instant::now() >= r.deadline {
            Err("Доступ отозван")
        } else {
            match waiting.ready.try_recv() {
                Ok(true) if document(&self.w, r) == waiting.call.target => Ok(()),
                Ok(true) => Err("STALE_REF: вкладка изменилась"),
                Ok(false) | Err(TryRecvError::Disconnected) => Err(UNAVAILABLE),
                Err(TryRecvError::Empty) => {
                    self.control.authorizing = Some(waiting);
                    ctx.request_repaint_after(Duration::from_millis(100));
                    return true;
                }
            }
        };
        match result {
            Ok(()) => self.run_browser(ctx, waiting.call),
            Err(e) => self.browser_finish(ctx, waiting.call, Err(e.into())),
        }
        ctx.request_repaint();
        true
    }

    fn run_browser(&mut self, ctx: &Context, call: Call) {
        let r = &call.request;
        if self.w.prefs["browserAgentAccess"] != true {
            self.browser_finish(ctx, call, Err("Доступ отозван".into()));
            return;
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if crate::page::ACTIONS.contains(&r.action.as_str()) {
            let Some(card) = self.w.cards.iter().rev().find(|c| c.kind == BROWSER) else {
                self.browser_finish(ctx, call, Err("Откройте карточку браузера".into()));
                return;
            };
            let Some(parent) =
                self.w.cards.iter().find(|c| {
                    bridge(c).is_some_and(|b| b.owner == call.owner && b.allows(&r.action))
                })
            else {
                self.browser_finish(ctx, call, Err("Доступ отозван".into()));
                return;
            };
            match crate::page::Task::approved(&card.browser, &r.action, &r.args, &parent.dir) {
                Ok(task) => {
                    if !task.background() {
                        self.jump = Some(card.id);
                        self.full = None;
                    }
                    self.control.browser_event = Some(Instant::now());
                    crate::browser::record(ctx, ["MCP", "MCP"], &r.action, false);
                    self.control.page = Some((call, card.id, task));
                    ctx.request_repaint();
                }
                Err(e) => self.browser_finish(ctx, call, Err(e)),
            }
            return;
        }
        let result = self.approved_action(ctx, &call.owner, r);
        self.browser_finish(ctx, call, result)
    }

    pub(super) fn browser_finish(
        &mut self,
        ctx: &Context,
        call: Call,
        result: Result<Value, String>,
    ) {
        let mut row = call.event;
        let after = document(&self.w, &call.request);
        let tab = after.as_ref().filter(|d| {
            call.target
                .as_ref()
                .is_some_and(|t| t.tab == d.tab && t.card == d.card)
        });
        row["revisionAfter"] = json!(tab.map(|d| d.revision));
        if call.request.action == "browser_new_tab"
            && let Ok(added) = &result
        {
            row["tabId"] = json!(
                added["tabId"]
                    .as_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .map(|id| id.to_string())
            );
            row["revisionAfter"] = json!(added["revision"].as_u64());
        }
        row["durationMs"] = json!(call.start.elapsed().as_millis());
        row["ok"] = json!(result.is_ok());
        row["errorCode"] = json!(result.as_ref().err().map(|e| match e.as_str() {
            UNAVAILABLE => "AUDIT_UNAVAILABLE",
            "Доступ отозван" | "Действие отклонено" =>
                "PERMISSION_DENIED",
            "Вкладка закрыта" => "TAB_NOT_FOUND",
            _ if e.starts_with("STALE_REF") => "STALE_REF",
            _ => "COMMAND_FAILED",
        }));
        let seq = self
            .control
            .browser_activity
            .record(&call.owner, row.clone());
        row["phase"] = json!("result");
        row["result"] = json!(if result.is_ok() { "ok" } else { "error" });
        row["details"] = json!({"commandSequence":seq,"revisionBefore":row["revisionBefore"],
            "revisionAfter":row["revisionAfter"],"targetHash":row["targetHash"]});
        if !self.log_event(ctx, row, None)
            || result.as_ref().err().map(String::as_str) == Some(UNAVAILABLE)
        {
            self.error = UNAVAILABLE.to_string();
        }
        if let Some(b) = self
            .w
            .cards
            .iter()
            .filter_map(bridge)
            .find(|b| b.owner == call.owner && b.allows(&call.request.action))
        {
            b.replay.borrow_mut().remember(&call.request, &result);
        }
        call.request.answer(result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    #[test]
    fn a_document_change_invalidates_the_approval_and_dialog_activity_stays_local() {
        let ctx = Context::default();
        let mut w = Workspace::default();
        w.add(BROWSER, &ctx).unwrap();
        let reply = w
            .cards
            .last_mut()
            .unwrap()
            .browser
            .command(
                "browser_new_tab",
                &json!({"url":"https://example.org/private?q=sensitive#section"}),
            )
            .unwrap();
        let mut r = Request::local_spawn(json!({"tabId":reply["tabId"]}), Instant::now());
        r.action = "browser_click".into();
        let first = document(&w, &r).unwrap();
        assert_eq!(first.origin, "https://example.org");
        w.cards
            .last_mut()
            .unwrap()
            .browser
            .command(
                "browser_navigate",
                &json!({"url":"https://example.org/next"}),
            )
            .unwrap();
        assert!(document(&w, &r).as_ref() != Some(&first));
        let root = tempfile::tempdir().unwrap();
        let mut control = Control::default();
        control.human_dialog(
            &ctx,
            root.path(),
            (
                first.tab,
                first.revision,
                reply["url"].as_str().unwrap().to_owned(),
                true,
            ),
        );
        assert_eq!(
            control.browser_activity.page("caller", &json!({})).unwrap()["events"],
            json!([])
        );
        drop(control);
        let data =
            std::fs::read_to_string(root.path().join("browser/audit/browser-audit.jsonl")).unwrap();
        assert!(!data.contains("sensitive"));
        assert_eq!(data.lines().count(), 2);
        assert_eq!(
            serde_json::from_str::<Value>(data.lines().last().unwrap()).unwrap()["actorKind"],
            "human"
        );
        store::Store::open(root.path()).unwrap();
    }
    #[test]
    fn repeated_mutations_are_scoped_to_their_content_and_bridge_with_a_bounded_lifetime() {
        let mut replay = Replay::default();
        let mut r = Request::local_spawn(
            json!({"url":"https://example.invalid/?query=private","tabId":"12"}),
            Instant::now(),
        );
        r.action = "browser_navigate".into();
        let key = request_id(&json!(2), &r.action, &r.args);
        assert!(!key.contains("private"));
        assert_eq!(
            key,
            request_id(
                &json!(2),
                &r.action,
                &json!({"tabId":"12","url":r.args["url"]})
            )
        );
        assert_ne!(key, request_id(&json!("2"), &r.action, &r.args));
        assert_ne!(
            key,
            request_id(&json!(2), &r.action, &json!({"tabId":"13"}))
        );
        r.browser_id = Some(key);
        assert!(replay.check(&r, Instant::now()).is_none());
        let first = Ok(json!({"revision":7}));
        replay.remember(&r, &first);
        let now = Instant::now();
        assert_eq!(replay.check(&r, now), Some(first));
        assert!(Replay::default().check(&r, now).is_none());
        assert!(replay.check(&r, now + Duration::from_secs(601)).is_none());
        r.action = "browser_list_tabs".into();
        replay.remember(&r, &Ok(json!({})));
        assert!(replay.done.is_empty());
    }

    #[test]
    fn browser_window_is_one_hundred_commands_per_ten_seconds() {
        let mut replay = Replay::default();
        let mut r = Request::local_spawn(json!({}), Instant::now());
        r.action = "browser_get_activity".into();
        let now = Instant::now();
        for _ in 0..100 {
            assert!(replay.check(&r, now).is_none());
        }
        assert!(replay.check(&r, now).unwrap().is_err());
        assert!(replay.check(&r, now + Duration::from_secs(11)).is_none());
    }

    #[test]
    fn only_the_allowlist_of_non_mutating_commands_can_skip_the_pre_action_log() {
        for tool in crate::browser::TOOLS {
            let read = matches!(
                tool,
                "browser_list_tabs"
                    | "browser_get_activity"
                    | "browser_screenshot"
                    | "browser_read_page"
                    | "browser_observe"
                    | "browser_wait_for"
                    | "browser_download_wait"
            );
            assert_eq!(mutation(tool), !read, "{tool}");
        }
        let mut r = Request::local_spawn(
            json!({"value":"synthetic-secret","ref":{"ref":"private-ref"},"text":"secret","promptText":"test","screenshot":"xyz","base64":"bytes","extra":{"authorization":"bearer"}}),
            Instant::now(),
        );
        r.action = "browser_type".into();
        let row = Call::new(&Workspace::default(), "private-bridge".into(), r, 1, 1).attempt();
        assert_eq!(row["targetHash"].as_str().unwrap().len(), 64);
        for secret in [
            "private-ref",
            "secret",
            "private-bridge",
            "promptText",
            "base64",
            "authorization",
            "bytes",
        ] {
            assert!(!row.to_string().contains(secret));
        }
    }
}
