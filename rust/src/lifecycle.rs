//! Per-session CLI events and separately enabled, bounded tool reviews.
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
use crate::plugins::decision::{Checks, Question};
use crate::{
    control::{
        bridge::{endpoint, name, nonce, read, write},
        redact::masked_tail,
    },
    local_socket::bounded,
};
use eframe::egui::Context;
use interprocess::local_socket::{ListenerOptions, Stream, prelude::*};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufReader, Read},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const HOOK_MESSAGES: &str = "CANVASTTY_RUST_PLUGIN_EVENTS";
const EVENT_LIMIT: u64 = 1024 * 1024 + 16384;
const ADDRESS: &str = "CANVASTTY_EVENT_ENDPOINT";
const TOKEN: &str = "CANVASTTY_EVENT_SESSION";
const TIMEOUT: Duration = Duration::from_secs(2);
const ANSWER_LIMIT: usize = 8192;
pub const EVENTS: [&str; 6] = [
    "SessionStart",
    "UserPromptSubmit",
    "PermissionRequest",
    "PostToolUse",
    "Stop",
    "SessionEnd",
];

// Native event and the corresponding status signal. Plugin-only events leave status untouched.
pub(crate) fn shared_events(kind: usize) -> &'static [(&'static str, Option<&'static str>)] {
    match kind {
        4 => &[
            ("SessionStart", Some("SessionStart")),
            ("TurnStarted", Some("UserPromptSubmit")),
            ("PermissionRequest", Some("PermissionRequest")),
            ("PermissionResult", Some("PostToolUse")),
            ("Stop", Some("Stop")),
            ("StopFailure", Some("StopFailure")),
            ("Interrupt", Some("StopFailure")),
            ("SessionEnd", Some("SessionEnd")),
            ("UserPromptSubmit", None),
            ("PostToolUse", None),
        ],
        5 => &[
            ("on_session_start", Some("SessionStart")),
            ("pre_llm_call", Some("UserPromptSubmit")),
            ("pre_approval_request", Some("PermissionRequest")),
            ("post_approval_response", Some("PostToolUse")),
            ("on_session_end", Some("Stop")),
            ("post_tool_call", None),
            ("on_session_finalize", None),
        ],
        6 => &[
            ("SessionStart", Some("SessionStart")),
            ("UserPromptSubmit", Some("UserPromptSubmit")),
            ("PostToolUse", Some("PostToolUse")),
            ("Stop", Some("Stop")),
            ("StopFailure", Some("StopFailure")),
            ("StopCancelled", Some("StopFailure")),
            ("SessionEnd", Some("SessionEnd")),
            ("Notification", Some("Notification")),
        ],
        15 => &[
            ("PreInvocation", Some("UserPromptSubmit")),
            ("Stop", Some("Stop")),
            // Antigravity starts the session after the first prompt. OSC 7501 owns startup.
            ("SessionStart", None),
            ("PostToolUse", None),
        ],
        _ => &[],
    }
}

#[derive(Default)]
struct State {
    shell: Option<Box<crate::shell_codex::Tracker>>,
    phase: Option<&'static str>,
    thread: Option<String>,
    empty_pi: bool,
    answer: Option<Value>,
    attention: bool,
    approval_reported: bool,
    awaiting_turn: bool,
    hook_seen: bool,
    completed: bool,
    reports: u64,
}
impl State {
    fn apply(&mut self, kind: usize, capture: bool, v: &Value) {
        if self.phase == Some("unavailable") {
            return;
        }
        let Some(event) = v["event"].as_str() else {
            return;
        };
        let mappings = shared_events(kind);
        let event = if mappings.is_empty() {
            event
        } else if let Some((_, Some(signal))) = mappings.iter().find(|(native, _)| *native == event)
        {
            *signal
        } else {
            return;
        };
        let phase = match event {
            "SessionStart" | "Stop" | "StopFailure" | "SessionEnd" | "Idle" => "idle",
            "PermissionRequest" if v["automatic"] == true => "working",
            "PermissionRequest" => "needs_approval",
            "Notification" if v["notification"] == "permission_prompt" => "needs_approval",
            "Notification" if v["notification"] == "idle_prompt" => "idle",
            "UserPromptSubmit" | "PostToolUse" | "PostToolUseFailure" => "working",
            _ => return,
        };
        if matches!(event, "UserPromptSubmit" | "SessionStart" | "StopFailure") {
            self.answer = None
        }
        if let Some(id) = v["thread"]
            .as_str()
            .filter(|id| crate::history::resume_args(kind, id).is_some())
        {
            self.thread = Some(id.into());
        }
        if event == "Stop"
            && capture
            && let Some(text) = v["answer"].as_str()
        {
            self.answer = Some(
                json!({"text":masked_tail(text,ANSWER_LIMIT),"truncated":v["truncated"]==true || text.chars().count()>ANSWER_LIMIT}),
            );
        }
        if event != "SessionStart" {
            self.awaiting_turn = false;
        }
        self.hook_seen = true;
        if phase == "working" {
            self.completed = false;
        }
        if matches!(event, "Stop" | "SessionEnd" | "StopFailure") {
            self.completed = true;
        }
        self.observe(phase);
    }
    fn observe(&mut self, phase: &'static str) {
        if phase == "working" {
            self.reports = self.reports.saturating_add(1);
        }
        self.attention = phase == "needs_approval";
        if phase != "idle" {
            self.awaiting_turn = false;
        }
        self.approval_reported = false;
        self.phase = Some(phase);
    }
}

struct Target {
    ctx: Context,
    kind: usize,
    capture: bool,
    state: Arc<Mutex<State>>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    plugin: std::sync::OnceLock<std::sync::mpsc::SyncSender<Value>>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    reviews: std::sync::OnceLock<std::sync::mpsc::SyncSender<Question>>,
}
type Registry = Arc<Mutex<HashMap<String, Weak<Target>>>>;
struct Hub {
    address: String,
    registry: Registry,
    stop: Arc<AtomicBool>,
}
impl Drop for Hub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(addr) = name(&self.address) {
            let _ = Stream::connect(addr);
        }
    }
}
impl Hub {
    fn shared() -> io::Result<Arc<Self>> {
        static SHARED: Mutex<Weak<Hub>> = Mutex::new(Weak::new());
        let mut weak = SHARED.lock().unwrap();
        if let Some(hub) = weak.upgrade() {
            return Ok(hub);
        }
        let (address, dir) = endpoint(&nonce()?)?;
        let listener = ListenerOptions::new().name(name(&address)?).create_sync()?;
        let registry: Registry = Arc::default();
        let targets = registry.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        std::thread::Builder::new()
            .name("agent-events".into())
            .spawn(move || {
                let _dir = dir;
                while let Ok(socket) = listener.accept() {
                    if flag.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(mut peer) = bounded(socket, TIMEOUT, TIMEOUT) else {
                        continue;
                    };
                    let Ok(Some(v)) = crate::control::bridge::read_bounded(
                        &mut BufReader::new(&mut peer),
                        EVENT_LIMIT,
                    ) else {
                        continue;
                    };
                    let Some(key) = v["cap"].as_str() else {
                        continue;
                    };
                    let target = targets.lock().unwrap().get(key).and_then(Weak::upgrade);
                    if let Some(t) = target {
                        if t.kind == 0 {
                            let reply = t
                                .state
                                .lock()
                                .unwrap()
                                .shell
                                .as_mut()
                                .and_then(|s| s.message(&v));
                            if let Some(value) = reply {
                                t.ctx.request_repaint();
                                let _ = write(&mut peer, &value);
                            }
                            continue;
                        }
                        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                        if let Some(request) = v.get("review") {
                            let Some(tx) = t.reviews.get() else { continue };
                            let (reply, rx) = std::sync::mpsc::sync_channel(1);
                            if tx
                                .try_send(Question {
                                    request: request.clone(),
                                    reply,
                                })
                                .is_ok()
                            {
                                t.ctx.request_repaint();
                                // Keep the shared listener free for other live sessions.
                                let _ = std::thread::Builder::new()
                                    .name("tool-review".into())
                                    .spawn(move || {
                                        if let Ok(result) = rx.recv_timeout(Duration::from_secs(62))
                                        {
                                            let _ = write(&mut peer, &result);
                                        }
                                    });
                            }
                            continue;
                        }
                        t.state.lock().unwrap().apply(t.kind, t.capture, &v);
                        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                        if let Some(tx) = t.plugin.get() {
                            let _ = tx.try_send(json!({"event":v["event"],"payload":v["payload"],"notification":v["notification"]}));
                        }
                        t.ctx.request_repaint();
                        let _ = write(&mut peer, &json!({"ok":true}));
                    }
                }
            })?;
        let hub = Arc::new(Self {
            registry,
            address,
            stop,
        });
        *weak = Arc::downgrade(&hub);
        Ok(hub)
    }
}
pub struct Watch {
    target: Arc<Target>,
    pub(crate) profile: Option<Arc<crate::control::runtime_hooks::Lease>>,
    key: String,
    hub: Arc<Hub>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub checks: Option<Box<Checks>>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub plugin_events: Option<std::sync::mpsc::Receiver<Value>>,
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.hub.registry.lock().unwrap().remove(&self.key);
    }
}
impl Watch {
    pub(crate) fn shell(
        ctx: &Context,
        env: &mut HashMap<String, String>,
        tracker: crate::shell_codex::Tracker,
    ) -> io::Result<Self> {
        let watch = Self::new(ctx, env, 0, false)?;
        watch.target.state.lock().unwrap().shell = Some(Box::new(tracker));
        Ok(watch)
    }
    pub(crate) fn bind_shell(&self, events: Weak<crate::session::Events>) {
        if let Some(t) = self.target.state.lock().unwrap().shell.as_mut() {
            t.events = Some(events)
        }
    }
    pub(crate) fn take_shell(&self) -> Option<Option<crate::shell_codex::Nested>> {
        self.target.state.lock().unwrap().shell.as_mut()?.take()
    }
    pub fn new(
        ctx: &Context,
        env: &mut HashMap<String, String>,
        kind: usize,
        capture: bool,
    ) -> io::Result<Self> {
        let hub = Hub::shared()?;
        let key = nonce()?;
        let target = Arc::new(Target {
            ctx: ctx.clone(),
            kind,
            capture,
            state: Arc::default(),
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            plugin: Default::default(),
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            reviews: Default::default(),
        });
        hub.registry
            .lock()
            .unwrap()
            .insert(key.clone(), Arc::downgrade(&target));
        env.insert(ADDRESS.into(), hub.address.clone());
        env.insert(TOKEN.into(), key.clone());
        Ok(Self {
            target,
            profile: None,
            key,
            hub,
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            checks: None,
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            plugin_events: None,
        })
    }
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub fn enable_plugins(&mut self, env: &mut HashMap<String, String>) {
        let (tx, rx) = std::sync::mpsc::sync_channel(8);
        if self.target.plugin.set(tx).is_ok() {
            env.insert(HOOK_MESSAGES.into(), "1".into());
            self.plugin_events = Some(rx);
        }
    }
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub fn enable_reviews(&mut self, card: &crate::workspace::Card, profile: &str, budget: u64) {
        let (sender, checks) = Checks::new(card, profile, budget);
        self.target.reviews.get_or_init(|| sender);
        self.checks = Some(checks);
    }
    pub fn answer(&self) -> Option<Value> {
        self.target.state.lock().unwrap().answer.clone()
    }
    pub(crate) fn signals(&self) -> Signals {
        Signals(self.target.state.clone())
    }
}

/// OSC and hook updates share a single timeline even when one PTY read contains a whole turn.
#[derive(Default, Clone)]
pub(crate) struct Signals(Arc<Mutex<State>>);
impl Signals {
    pub(crate) fn revoke(&self) -> bool {
        let mut state = self.0.lock().unwrap();
        if state.phase == Some("unavailable") {
            return false;
        }
        *state = State {
            phase: Some("unavailable"),
            ..Default::default()
        };
        true
    }
    pub(crate) fn terminal(&self, kind: usize, phase: &'static str) {
        let mut s = self.0.lock().unwrap();
        if s.phase == Some("unavailable")
            || kind == 2 && s.hook_seen && (phase != "working" || s.completed)
        {
            return;
        }
        s.observe(phase);
    }
    pub(crate) fn reports(&self) -> u64 {
        self.0.lock().unwrap().reports
    }
    pub(crate) fn container_pi(&self, phase: &'static str, id: String, empty: bool) {
        let mut s = self.0.lock().unwrap();
        if s.phase == Some("unavailable") {
            return;
        }
        s.thread = Some(id);
        s.empty_pi = empty;
        s.observe(phase);
    }
    pub fn take(&self) -> (Option<String>, bool, bool) {
        let mut s = self.0.lock().unwrap();
        (
            s.thread.take(),
            std::mem::take(&mut s.attention),
            std::mem::take(&mut s.empty_pi),
        )
    }
    pub fn phase(&self) -> Option<&'static str> {
        self.0.lock().unwrap().phase
    }
    pub fn wait_phase(&self) -> Option<&'static str> {
        let mut s = self.0.lock().unwrap();
        if s.phase == Some("needs_approval") {
            if s.approval_reported {
                return Some("working");
            }
            s.approval_reported = true;
        }
        if s.awaiting_turn { None } else { s.phase }
    }
    pub fn submitted(&self) {
        let mut s = self.0.lock().unwrap();
        if s.phase == Some("unavailable") {
            return;
        }
        s.answer = None;
        s.phase = None;
        s.awaiting_turn = true;
        s.completed = false;
    }
}

pub(crate) fn request_review(request: Value, budget: u64) -> io::Result<Value> {
    let var = |key: &str| std::env::var(key).map_err(io::Error::other);
    review(&var(ADDRESS)?, &var(TOKEN)?, request, budget)
}
pub(crate) fn review(endpoint: &str, key: &str, request: Value, budget: u64) -> io::Result<Value> {
    let wait = Duration::from_millis((budget + 4000).max(12_000));
    let mut socket = bounded(Stream::connect(name(endpoint)?)?, wait, TIMEOUT)?;
    write(&mut socket, &json!({"cap":key,"review":request}))?;
    read(&mut BufReader::new(socket))?.ok_or_else(|| io::Error::other("Review unavailable"))
}
pub(crate) fn shell_message(scope: &HashMap<String, String>, value: Value) -> io::Result<Value> {
    let endpoint = scope
        .get(ADDRESS)
        .ok_or_else(|| io::Error::other("Missing endpoint"))?;
    let token = scope
        .get(TOKEN)
        .ok_or_else(|| io::Error::other("Missing capability"))?;
    send_shell(endpoint, token, value)
}
pub(crate) fn scope_shell(
    scope: &HashMap<String, String>,
    child: &mut std::process::Command,
) -> io::Result<()> {
    child.env_remove(HOOK_MESSAGES);
    for key in [ADDRESS, TOKEN] {
        child.env(
            key,
            scope
                .get(key)
                .ok_or_else(|| io::Error::other("Missing scope"))?,
        );
    }
    Ok(())
}
fn send_shell(endpoint: &str, token: &str, mut value: Value) -> io::Result<Value> {
    value["cap"] = json!(token);
    let mut socket = bounded(Stream::connect(name(endpoint)?)?, TIMEOUT, TIMEOUT)?;
    write(&mut socket, &value)?;
    read(&mut BufReader::new(socket))?.ok_or_else(|| io::Error::other("Inactive terminal"))
}
fn thread_id(v: &Value) -> Option<&str> {
    [
        "session_id",
        "sessionId",
        "thread_id",
        "threadId",
        "conversation_id",
        "conversationId",
    ]
    .into_iter()
    .filter_map(|k| v[k].as_str())
    .find(|s| !s.trim().is_empty() && s.len() <= 128)
}
fn shell_event(id: &str, event: &str, v: &Value) -> Value {
    let thread = thread_id(v);
    json!({"event":event,"invocationId":id,"threadId":thread,
        "cwd":v["cwd"].as_str().filter(|s|s.encode_utf16().count()<=4096)})
}
fn deliver(endpoint: &str, token: &str, v: &Value) -> io::Result<()> {
    let event = v["hook_event_name"].as_str().unwrap_or_default();
    if !EVENTS.contains(&event)
        && !matches!(
            event,
            "StopFailure" | "Idle" | "Notification" | "PostToolUseFailure"
        )
        && ![4, 5, 6, 15]
            .iter()
            .any(|kind| shared_events(*kind).iter().any(|(name, _)| *name == event))
    {
        return Ok(());
    }
    if let Ok(id) = std::env::var(crate::shell_codex::INVOCATION) {
        // A shell observer receives only identity metadata, even on Stop.
        send_shell(endpoint, token, shell_event(&id, event, v))?;
        return Ok(());
    }
    let mut value = json!({"cap":token,"event":event,"thread":thread_id(v)});
    if event == "Notification" {
        let Some(kind @ ("permission_prompt" | "idle_prompt")) = v["notification_type"]
            .as_str()
            .or_else(|| v["notificationType"].as_str())
        else {
            return Ok(());
        };
        value["notification"] = json!(kind);
    }
    if event == "PermissionRequest" {
        let mode = v["permission_mode"]
            .as_str()
            .or_else(|| v["permissionMode"].as_str())
            .unwrap_or("");
        value["automatic"] = json!(
            ["auto", "bypasspermissions", "dontask"]
                .iter()
                .any(|s| mode.trim().eq_ignore_ascii_case(s))
        );
    }
    if event == "Stop"
        && let Some(text) = v["last_assistant_message"].as_str()
    {
        value["truncated"] = json!(text.chars().count() > ANSWER_LIMIT);
        value["answer"] = json!(masked_tail(text, ANSWER_LIMIT));
    }
    let mut socket = bounded(Stream::connect(name(endpoint)?)?, TIMEOUT, TIMEOUT)?;
    if std::env::var_os(HOOK_MESSAGES).as_deref() == Some(std::ffi::OsStr::new("1"))
        && serde_json::to_vec(v)?.len() <= 1024 * 1024
    {
        value["payload"] = v.clone();
        if serde_json::to_vec(&value)?.len() as u64 >= EVENT_LIMIT {
            value.as_object_mut().unwrap().remove("payload");
        }
    }
    crate::control::bridge::write_bounded(&mut socket, &value, EVENT_LIMIT)?;
    if !read(&mut BufReader::new(socket))?.is_some_and(|v| v["ok"] == true) {
        return Err(io::Error::other("Unknown session"));
    }
    Ok(())
}
fn hook_input(
    event: Option<&str>,
    matcher: Option<&str>,
    fallback: Option<&str>,
    bytes: &[u8],
) -> io::Result<Value> {
    let mut msg: Value = if event.is_some() && bytes.iter().all(u8::is_ascii_whitespace) {
        json!({})
    } else {
        serde_json::from_slice(bytes)?
    };
    if !msg.is_object() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if let Some(name) = event {
        msg["hook_event_name"] = json!(name);
        if name == "Notification"
            && let Some(kind) = matcher
        {
            msg["notification_type"] = json!(kind);
        }
        if thread_id(&msg).is_none()
            && let Some(id) = fallback.filter(|s| s.len() <= 128)
        {
            msg["conversation_id"] = json!(id);
        }
    }
    Ok(msg)
}
pub fn serve() -> io::Result<()> {
    // A provider started outside CanvasTTY can see the temporary shared commands.
    if std::env::var_os(ADDRESS).is_none() || std::env::var_os(TOKEN).is_none() {
        return Ok(());
    }
    let mut args = std::env::args_os().skip(2);
    let event = args.next();
    let matcher = args.next();
    let fallback = (std::env::var("CANVASTTY_EVENT_PROVIDER").as_deref() == Ok("antigravity"))
        .then(|| std::env::var("ANTIGRAVITY_CONVERSATION_ID").ok())
        .flatten();
    let mut bytes = vec![];
    const MAX: u64 = 2 * 1024 * 1024;
    io::stdin().lock().take(MAX + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let msg = hook_input(
        event.as_deref().and_then(|s| s.to_str()),
        matcher.as_deref().and_then(|s| s.to_str()),
        fallback.as_deref(),
        &bytes,
    )?;
    provider_event(&msg)
}
pub(crate) fn provider_event(msg: &Value) -> io::Result<()> {
    let var = |key: &str| std::env::var(key).map_err(io::Error::other);
    deliver(&var(ADDRESS)?, &var(TOKEN)?, msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabling_status_detaches_live_signals_even_when_the_plugin_channel_is_kept() {
        let mut env = HashMap::new();
        let watch = Watch::new(&Context::default(), &mut env, 1, true).unwrap();
        let signals = watch.signals();
        let send = |name: &str| {
            deliver(
                &env[ADDRESS],
                &env[TOKEN],
                &json!({
                    "hook_event_name":name,"session_id":"01234567-89ab-4def-8012-3456789abcde",
                    "last_assistant_message":"test response"
                }),
            )
            .unwrap()
        };
        send("Stop");
        assert!(watch.answer().is_some());
        assert!(signals.revoke());
        assert!(!signals.revoke());
        send("PermissionRequest");
        signals.terminal(1, "working");
        signals.submitted();
        send("Stop");
        assert_eq!(signals.take(), (None, false, false));
        assert_eq!(signals.phase(), Some("unavailable"));
        assert!(watch.answer().is_none());
    }

    #[test]
    fn launch_mapping_supplies_missing_event_names_without_exposing_partial_input() {
        let v = hook_input(Some("PreInvocation"), None, Some("session-id"), b"").unwrap();
        assert_eq!(
            v,
            json!({"hook_event_name":"PreInvocation","conversation_id":"session-id"})
        );
        let v = hook_input(
            Some("Notification"),
            Some("idle_prompt"),
            None,
            br#"{"threadId":"other"}"#,
        )
        .unwrap();
        assert_eq!(v["notification_type"], "idle_prompt");
        let v = hook_input(
            Some("Stop"),
            None,
            Some("ignored"),
            br#"{"sessionId":"real"}"#,
        )
        .unwrap();
        assert!(v.get("conversation_id").is_none());
        assert!(hook_input(None, None, None, b"{").is_err());
        assert!(hook_input(Some("Stop"), None, None, b"[]").is_err());
    }
    #[test]
    fn shared_provider_events_reach_only_their_own_session() {
        for (kind, events) in [
            (
                4,
                &[
                    "SessionStart",
                    "TurnStarted",
                    "PermissionRequest",
                    "PermissionResult",
                    "Interrupt",
                ][..],
            ),
            (
                5,
                &[
                    "on_session_start",
                    "pre_llm_call",
                    "pre_approval_request",
                    "post_approval_response",
                    "on_session_end",
                ],
            ),
            (
                6,
                &[
                    "SessionStart",
                    "UserPromptSubmit",
                    "Notification",
                    "PostToolUse",
                    "StopCancelled",
                ],
            ),
            (15, &["PreInvocation", "Stop"]),
        ] {
            let mut env = HashMap::new();
            let watch = Watch::new(&Context::default(), &mut env, kind, false).unwrap();
            let phases = if kind == 15 {
                &["working", "idle"][..]
            } else {
                &["idle", "working", "needs_approval", "working", "idle"]
            };
            for (name, phase) in events.iter().zip(phases) {
                deliver(
                    &env[ADDRESS],
                    &env[TOKEN],
                    &json!({"hook_event_name":name,"notificationType":"permission_prompt"}),
                )
                .unwrap();
                assert_eq!(watch.signals().phase(), Some(*phase), "{kind} {name}");
            }
            deliver(
                &env[ADDRESS],
                &env[TOKEN],
                &json!({"hook_event_name":if kind==15 {"TurnStarted"} else {"PreInvocation"}}),
            )
            .unwrap();
            assert_eq!(watch.signals().phase(), Some("idle"));
        }
    }
    #[test]
    fn claude_title_cannot_cancel_a_prompt_or_restart_a_completed_hook_turn() {
        let mut scope = HashMap::new();
        let watch = Watch::new(&Context::default(), &mut scope, 2, false).unwrap();
        let signals = watch.signals();
        let send = |event: &str| {
            deliver(
                &scope[ADDRESS],
                &scope[TOKEN],
                &json!({"hook_event_name":event}),
            )
            .unwrap()
        };
        send("PermissionRequest");
        signals.terminal(2, "idle");
        assert_eq!(signals.phase(), Some("needs_approval"));
        send("Stop");
        signals.terminal(2, "working");
        assert_eq!(signals.phase(), Some("idle"));
        signals.submitted();
        signals.terminal(2, "working");
        assert_eq!(signals.phase(), Some("working"));
    }

    #[test]
    fn nested_codex_callbacks_forward_only_identity_fields() {
        let id = "00000001-aaaa-4444-8000-222222222222";
        for key in [
            "session_id",
            "sessionId",
            "thread_id",
            "threadId",
            "conversation_id",
            "conversationId",
        ] {
            let data = json!({key:id,"cwd":"/fixture","last_assistant_message":"omitted","prompt":"omitted","tool_input":"omitted"});
            assert_eq!(
                shell_event(id, "Stop", &data),
                json!({"event":"Stop","invocationId":id,"threadId":id,"cwd":"/fixture"})
            );
        }
    }
    #[test]
    fn provider_callbacks_recognize_all_thread_keys_and_validate_by_provider() {
        let mut scope = HashMap::new();
        let worker = Watch::new(&Context::default(), &mut scope, 1, false).unwrap();
        let id = "ced6ca68-0000-4ce0-8362-83caa22e36e6";
        for key in [
            "session_id",
            "sessionId",
            "thread_id",
            "threadId",
            "conversation_id",
            "conversationId",
        ] {
            deliver(
                &scope[ADDRESS],
                &scope[TOKEN],
                &json!({"hook_event_name":"SessionStart",key:id}),
            )
            .unwrap();
            assert_eq!(
                worker.signals().take(),
                (Some(id.into()), false, false),
                "{key}"
            );
        }
        deliver(
            &scope[ADDRESS],
            &scope[TOKEN],
            &json!({"hook_event_name":"Stop","threadId":"../wrong"}),
        )
        .unwrap();
        assert_eq!(worker.signals().take(), (None, false, false));
    }

    #[test]
    fn automatic_approvals_and_native_notifications_do_not_leave_stale_attention() {
        let mut scope = HashMap::new();
        let worker = Watch::new(&Context::default(), &mut scope, 2, false).unwrap();
        let send = |v: Value| deliver(&scope[ADDRESS], &scope[TOKEN], &v).unwrap();
        for mode in ["auto", " bypassPermissions ", "dontAsk"] {
            send(json!({"hook_event_name":"PermissionRequest","permissionMode":mode}));
            assert_eq!(worker.signals().phase(), Some("working"));
            assert!(!worker.signals().take().1);
        }
        send(json!({"hook_event_name":"Notification","notification_type":"permission_prompt"}));
        assert_eq!(worker.signals().phase(), Some("needs_approval"));
        assert!(worker.signals().take().1);
        send(json!({"hook_event_name":"PostToolUseFailure"}));
        assert_eq!(worker.signals().phase(), Some("working"));
        send(json!({"hook_event_name":"Notification","notification_type":"background"}));
        assert_eq!(worker.signals().phase(), Some("working"));
        send(json!({"hook_event_name":"Notification","notification_type":"idle_prompt"}));
        assert_eq!(worker.signals().phase(), Some("idle"));
    }

    #[test]
    fn signals_are_bound_to_one_live_session_and_reset_between_turns() {
        let mut env = HashMap::new();
        let ctx = Context::default();
        let root = Watch::new(&ctx, &mut HashMap::new(), 1, false).unwrap();
        let worker = Watch::new(&ctx, &mut env, 1, true).unwrap();
        let send = |v: Value| deliver(&env[ADDRESS], &env[TOKEN], &v);
        let id = "00000001-aaaa-4444-8000-222222222222";
        send(json!({"hook_event_name":"SessionStart","session_id":id})).unwrap();
        assert_eq!(worker.signals().take(), (Some(id.into()), false, false));
        send(json!({"hook_event_name":"UserPromptSubmit"})).unwrap();
        assert_eq!(worker.signals().phase(), Some("working"));
        send(json!({"hook_event_name":"PermissionRequest"})).unwrap();
        assert!(worker.signals().take().1);
        assert_eq!(worker.signals().wait_phase(), Some("needs_approval"));
        assert_eq!(worker.signals().wait_phase(), Some("working"));
        send(json!({"hook_event_name":"PermissionRequest"})).unwrap();
        assert_eq!(worker.signals().wait_phase(), Some("needs_approval"));
        let stop =
            json!({"hook_event_name":"Stop","last_assistant_message":"Ответ\nTOKEN=sample123"});
        send(stop.clone()).unwrap();
        assert_eq!(worker.answer().unwrap()["text"], "Ответ\nTOKEN=[REDACTED]");
        assert_eq!(worker.signals().phase(), Some("idle"));
        assert_eq!(root.signals().phase(), None);
        deliver(&env[ADDRESS], &root.key, &stop).unwrap();
        assert_eq!(root.answer(), None);
        worker.signals().submitted();
        assert_eq!(worker.answer(), None);
        send(json!({"hook_event_name":"SessionStart"})).unwrap();
        assert_eq!(worker.signals().wait_phase(), None);
        send(json!({"hook_event_name":"UserPromptSubmit"})).unwrap();
        assert_eq!(worker.signals().wait_phase(), Some("working"));
        drop(worker);
        assert!(send(stop).is_err());
    }
}
