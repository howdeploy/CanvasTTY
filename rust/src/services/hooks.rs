//! Per-entry hook opt-in. Service trust and WebView API grants do not enable hooks.
use super::*;
use std::{
    io::Write,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
const MAX_INPUT: usize = 1024 * 1024;
const MAX_CHILDREN: usize = 8;
static CHILDREN: AtomicUsize = AtomicUsize::new(0);
struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        CHILDREN.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Default)]
pub(crate) struct Editor {
    pending: Option<(Id, String)>,
    error: Option<Id>,
}

pub(crate) fn has_rows(pack: &Pack) -> bool {
    pack.manifest["hooks"]
        .as_array()
        .is_some_and(|rows| !rows.is_empty())
}

fn revision(pack: &Pack) -> Option<String> {
    if !pack.enabled || pack.checked_manifest().ok()? != pack.manifest {
        return None;
    }
    manifest::digest(&pack.root).ok()
}

fn event_label(event: &str, l: usize) -> &str {
    crate::settings::text(
        match event {
            "session-start" => "pluginHookEventSessionStart",
            "prompt-submit" => "pluginHookEventPromptSubmit",
            "permission-request" => "pluginHookEventPermissionRequest",
            "permission-result" => "pluginHookEventPermissionResult",
            "after-tool" => "pluginHookEventAfterTool",
            "stop" => "pluginHookEventStop",
            "session-end" => "pluginHookEventSessionEnd",
            _ => return event,
        },
        l,
    )
}

impl Editor {
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        pack: &mut Pack,
        l: usize,
        c: crate::controls::Palette,
    ) -> bool {
        let t = |key: &'static str| crate::settings::text(key, l);
        let mut changed = false;
        for row in pack.manifest["hooks"].as_array().into_iter().flatten() {
            let Some(id) = row["id"].as_str() else {
                continue;
            };
            let key = Id::new(("plugin-hook", &pack.root, pack.manifest["id"].as_str(), id));
            let on = pack.enabled && pack.approved_hooks.contains_key(id);
            if !pack.enabled && self.pending.as_ref().is_some_and(|(k, _)| *k == key) {
                self.pending = None;
            }
            let mut update = None;
            ui.push_id(key, |ui| {
                let title = row["title"].as_str().unwrap_or(id);
                let description = row["description"]
                    .as_str()
                    .map_or_else(|| pack.name.clone(), |v| format!("{}\n{v}", pack.name));
                if ui
                    .add_enabled_ui(pack.enabled, |ui| {
                        crate::controls::hook_switch(ui, on, title, &description, l, c)
                    })
                    .inner
                {
                    self.error = None;
                    self.pending = None;
                    if on {
                        update = Some(None);
                    } else if let Some(digest) = revision(pack) {
                        self.pending = Some((key, digest));
                    } else {
                        self.error = Some(key);
                    }
                }
                let providers = row["providers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter_map(|p| APPS.iter().position(|name| name.eq_ignore_ascii_case(p)))
                    .map(|kind| crate::launcher::label(kind, l))
                    .collect::<Vec<_>>()
                    .join(" · ");
                let events = row["events"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|e| event_label(e, l))
                    .collect::<Vec<_>>()
                    .join(" · ");
                for (label, value) in [
                    ("pluginHookEntry", row["entry"].as_str().unwrap_or_default()),
                    ("pluginHookProviders", &providers),
                    ("pluginHookEvents", &events),
                ] {
                    ui.label(
                        RichText::new(format!("{}  {value}", t(label)))
                            .size(11.)
                            .color(c.muted),
                    );
                }
                if !pack.enabled {
                    ui.weak(t("pluginHookDisabledPlugin"));
                }
                if self.pending.as_ref().is_some_and(|(k, _)| *k == key) {
                    ui.label(
                        RichText::new(t("pluginHookEnableConfirm"))
                            .size(12.)
                            .color(c.fg),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if let Some(repo) = pack
                            .repository
                            .as_deref()
                            .and_then(|r| crate::market::repository(r).ok())
                            && ui.button(t("pluginHookReviewRepository")).clicked()
                        {
                            ui.ctx()
                                .open_url(OpenUrl::new_tab(format!("https://github.com/{repo}")));
                        }
                        if ui.button(t("cancel")).clicked() {
                            self.pending = None;
                        }
                        if ui
                            .add(crate::controls::action(
                                t("pluginHookTrustAndEnable"),
                                c.accent,
                            ))
                            .clicked()
                            && let Some((_, expected)) = self.pending.take()
                        {
                            if revision(pack).as_ref() == Some(&expected) {
                                update = Some(Some(expected));
                            } else {
                                self.error = Some(key);
                            }
                        }
                    });
                }
                if self.error == Some(key) {
                    ui.colored_label(Color32::LIGHT_RED, t("pluginHookChangeFailed"));
                }
                ui.add_space(6.);
            });
            if let Some(grant) = update {
                if let Some(digest) = grant {
                    pack.approved_hooks.insert(id.into(), digest);
                } else {
                    pack.approved_hooks.remove(id);
                }
                changed = true;
            }
        }
        changed
    }
}
fn event(name: &str) -> Option<&'static str> {
    Some(match name {
        "SessionStart" | "on_session_start" => "session-start",
        "UserPromptSubmit" | "pre_llm_call" | "PreInvocation" => "prompt-submit",
        "PermissionRequest" | "pre_approval_request" => "permission-request",
        "PermissionResult" | "post_approval_response" => "permission-result",
        "PostToolUse" | "post_tool_call" => "after-tool",
        "Stop" | "StopFailure" | "StopCancelled" | "Interrupt" | "on_session_end" => "stop",
        "SessionEnd" | "on_session_finalize" => "session-end",
        _ => return None,
    })
}
fn provider_event(kind: usize, native: &str, matcher: Option<&str>) -> Option<&'static str> {
    if kind == 6 && native == "Notification" && matcher == Some("permission_prompt") {
        return Some("permission-request");
    }
    event(native)
}
fn hooks(packs: &[Pack], kind: usize) -> impl Iterator<Item = (&Pack, &Value, &str)> {
    let provider = APPS[kind].to_ascii_lowercase();
    packs
        .iter()
        .filter(|p| p.enabled && !p.approved_hooks.is_empty())
        .flat_map(move |p| {
            let provider = provider.clone();
            p.manifest["hooks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(move |row| {
                    let digest = p.approved_hooks.get(row["id"].as_str()?)?;
                    row["providers"]
                        .as_array()?
                        .iter()
                        .any(|v| v == &provider)
                        .then_some((p, row, digest.as_str()))
                })
        })
}
pub(crate) fn active(packs: &[Pack], kind: usize) -> bool {
    hooks(packs, kind).next().is_some()
}
pub(crate) fn subscribed(packs: &[Pack], kind: usize, native: &str, matcher: Option<&str>) -> bool {
    let Some(event) = provider_event(kind, native, matcher) else {
        return false;
    };
    hooks(packs, kind).any(|(_, row, _)| {
        row["events"]
            .as_array()
            .is_some_and(|v| v.iter().any(|s| s == event))
    })
}

pub(crate) fn dispatch(packs: &[Pack], kind: usize, session: u64, data: Value) {
    let Some(native) = data["event"].as_str() else {
        return;
    };
    let Some(event) = provider_event(kind, native, data["notification"].as_str()) else {
        return;
    };
    let provider = APPS[kind].to_ascii_lowercase();
    let payload = Arc::new(data["payload"].clone());
    for (pack, row, digest) in hooks(packs, kind) {
        if !row["events"]
            .as_array()
            .is_some_and(|v| v.iter().any(|e| e == event))
        {
            continue;
        }
        let active = CHILDREN.fetch_add(1, Ordering::AcqRel);
        let guard = Slot;
        if active >= MAX_CHILDREN {
            break;
        }
        let data = Job {
            plugin: pack.manifest["id"].as_str().unwrap_or_default().into(),
            id: row["id"].as_str().unwrap_or_default().into(),
            root: pack.root.clone(),
            entry: row["entry"].as_str().unwrap_or_default().into(),
            digest: digest.into(),
            allowed: manifest::modules::assets(&pack.manifest, &pack.selected_modules),
            session: session.to_string(),
            provider: provider.clone(),
            event,
            native: native.to_string(),
            payload: payload.clone(),
        };
        let _ = std::thread::Builder::new()
            .name("CanvasTTY plugin hook".into())
            .spawn(move || {
                let _guard = guard;
                let _ = data.run();
            });
    }
}
struct Job {
    plugin: String,
    id: String,
    root: PathBuf,
    entry: String,
    digest: String,
    allowed: Option<std::collections::HashSet<String>>,
    session: String,
    provider: String,
    event: &'static str,
    native: String,
    payload: Arc<Value>,
}
impl Job {
    fn input(&self) -> Value {
        json!({"apiVersion":1,"pluginId":self.plugin,"hookId":self.id,"terminalSessionId":self.session,
            "provider":self.provider,"event":self.event,"providerEvent":self.native,"payload":self.payload})
    }
    fn run(self) -> Result<(), String> {
        let (digest, files) = manifest::snapshot(&self.root)?;
        if digest != self.digest {
            return Err(REFUSED.into());
        }
        let node = crate::cli::launcher("node").ok_or(INACTIVE)?;
        let input = serde_json::to_vec(&self.input()).map_err(|_| INACTIVE)?;
        if input.len() > MAX_INPUT {
            return Err(INACTIVE.into());
        }
        let dir = process::stage(&self.entry, &files, self.allowed.as_ref())?;
        let path = dir.path().join(&self.entry);
        let mut cmd = process::command(&node, &self.root, &path);
        for (key, value) in [
            ("PLUGIN_ID", self.plugin.as_str()),
            ("ID", &self.id),
            ("TERMINAL_SESSION_ID", &self.session),
            ("PROVIDER", &self.provider),
            ("EVENT", self.event),
            ("PROVIDER_EVENT", &self.native),
        ] {
            cmd.env(format!("CANVASTTY_PLUGIN_HOOK_{key}"), value);
        }
        let mut child = cmd
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        // A child may never read stdin. Keep the deadline independent of pipe capacity.
        if let Some(mut stdin) = child.stdin.take() {
            std::thread::spawn(move || {
                let _ = stdin.write_all(&input);
            });
        }
        let end = Instant::now() + Duration::from_millis(2500);
        while Instant::now() < end {
            match child.try_wait() {
                Ok(Some(_)) => return Ok(()),
                Ok(None) => std::thread::sleep(Duration::from_millis(25)),
                Err(_) => break,
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        Err("Hook timed out".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_hook_until_separate_approval_and_no_execution_after_revocation() {
        let mut p:Pack=serde_json::from_value(json!({"name":"Events","root":std::env::temp_dir(),"enabled":true,"native":"service",
            "manifest":{"id":"events","hooks":[{"id":"one","entry":"start.js","providers":["codex"],"events":["stop"]}]}})).unwrap();
        assert!(!active(std::slice::from_ref(&p), 1));
        p.approved_hooks.insert("one".into(), "digest".into());
        assert!(active(std::slice::from_ref(&p), 1));
        assert!(!active(std::slice::from_ref(&p), 2));
        p.enabled = false;
        assert!(!active(&[p], 1));
        assert_eq!(event("PostToolUse"), Some("after-tool"));
        assert_eq!(event("PreToolUse"), None);
        assert_eq!(event("PreInvocation"), Some("prompt-submit"));
        assert_eq!(event("StopCancelled"), Some("stop"));
        assert_eq!(event("TurnStarted"), None);
        assert_eq!(
            provider_event(6, "Notification", Some("permission_prompt")),
            Some("permission-request")
        );
        assert_eq!(provider_event(6, "Notification", Some("idle_prompt")), None);
        assert_eq!(
            provider_event(2, "Notification", Some("permission_prompt")),
            None
        );
    }
}
