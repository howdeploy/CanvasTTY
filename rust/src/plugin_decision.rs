//! DecisionHooks.ts. Only the confirmed revision can let Claude proceed without asking.
use super::{Pack, decision_service, manifest, services};
use crate::{
    controls,
    settings::text,
    workspace::{APPS, Card},
};
use eframe::egui::{Context, Ui};
use serde_json::{Value, json};
use std::{
    sync::mpsc::{self, TryRecvError},
    time::{Duration, Instant},
};

pub(super) fn approval(
    ui: &mut Ui,
    p: &mut Pack,
    i: usize,
    l: usize,
    colors: controls::Palette,
    confirm: &mut Option<(usize, String)>,
) -> bool {
    let Some(stamp) = p.native.as_ref() else {
        return false;
    };
    if !p.manifest["services"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|v| v.get("decide").is_some()))
    {
        return false;
    }
    let mut granted = Some(stamp) == p.decision_approval.as_ref();
    if controls::check(
        ui,
        &mut granted,
        text("pluginDecisionsMayAllow", l),
        colors.accent,
    ) {
        if !granted {
            *confirm = None;
            p.decision_approval = None;
            return true;
        }
        *confirm = Some((i, stamp.clone()));
    }
    if confirm
        .as_ref()
        .is_some_and(|(index, id)| *index == i && id == stamp)
    {
        ui.colored_label(colors.fg, text("pluginDecisionsMayAllowConfirm", l));
        if ui
            .add(controls::action(
                text("pluginDecisionsMayAllowEnable", l),
                colors.accent,
            ))
            .clicked()
        {
            *confirm = None;
            if manifest::digest(&p.root).as_ref() == Ok(stamp)
                && p.checked_manifest().is_ok_and(|m| m == p.manifest)
            {
                p.decision_approval = Some(stamp.clone());
                return true;
            }
        }
        if ui.button(text("cancel", l)).clicked() {
            *confirm = None
        }
    } else if !granted {
        ui.colored_label(colors.muted, text("pluginDecisionsMayAllowDescription", l));
    }
    false
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Debug)]
enum Verdict {
    None,
    Allow,
    Ask,
    Deny,
}
fn parse(v: &Value) -> (Verdict, String) {
    let status = match v.get("verdict").and_then(Value::as_str) {
        Some("deny") => Verdict::Deny,
        Some("ask") => Verdict::Ask,
        Some("allow") => Verdict::Allow,
        Some("none") => Verdict::None,
        None if v.is_null() || v.is_object() && v.get("verdict").is_none() => Verdict::None,
        _ => return (Verdict::Ask, "Unreadable response".into()),
    };
    let reason = v["reason"]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(500)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    (status, reason)
}
struct Vote {
    plugin: String,
    stamp: String,
    may_allow: bool,
    pending: Option<services::Ticket>,
    deadline: Instant,
    status: Verdict,
    reason: String,
}
impl Vote {
    fn poll(&mut self, ctx: &Context) {
        let Some(ticket) = &self.pending else { return };
        let now = Instant::now();
        if now < self.deadline {
            match ticket.try_recv() {
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(
                        (self.deadline - now).min(std::time::Duration::from_millis(32)),
                    );
                    return;
                }
                Ok(Ok(value)) => (self.status, self.reason) = parse(&value),
                _ => (),
            }
        }
        self.pending = None;
    }
}
fn merge(votes: &[Vote], packs: &[Pack], provider: &str, truncated: bool) -> Value {
    let mut result = Verdict::None;
    let mut reason = String::new();
    for v in votes {
        let current = packs.iter().find(|p| {
            p.enabled && p.manifest["id"] == v.plugin && p.native.as_ref() == Some(&v.stamp)
        });
        let mut status = v.status;
        let mut message = v.reason.as_str();
        if status != Verdict::Deny && current.is_none() {
            status = Verdict::Ask;
            message = "Service changed during review";
        } else if status == Verdict::Allow {
            if !v.may_allow || current.and_then(|p| p.decision_approval.as_ref()) != Some(&v.stamp)
            {
                continue;
            }
            if truncated {
                status = Verdict::Ask;
                message = "The tool input was too large to check in full."
            }
        }
        if status > result {
            result = status;
            let label = current.map_or(v.plugin.as_str(), |p| p.name.as_str());
            reason = format!("CanvasTTY · {label}");
            if !message.trim().is_empty() {
                reason.push_str(" · ");
                reason.push_str(message.trim());
            }
        }
    }
    let action = match result {
        Verdict::Deny => "deny",
        Verdict::Ask if provider == "claude" => "ask",
        Verdict::Ask => {
            reason.push_str(" This agent cannot ask from here. Ask the person how to proceed.");
            "deny"
        }
        Verdict::Allow if matches!(provider, "claude" | "opencode") => "allow",
        _ => "none",
    };
    json!({"action":action,"reason":reason})
}

pub(crate) struct Question {
    pub request: Value,
    pub reply: mpsc::SyncSender<Value>,
}
struct Pending {
    reply: mpsc::SyncSender<Value>,
    votes: Vec<Vote>,
    truncated: bool,
}
pub(crate) struct Checks {
    incoming: mpsc::Receiver<Question>,
    pending: Vec<Pending>,
    session: Value,
    budget: u64,
}
impl Checks {
    pub fn new(card: &Card, profile: &str, budget: u64) -> (mpsc::SyncSender<Question>, Box<Self>) {
        let (sender, incoming) = mpsc::sync_channel(8);
        let session = json!({"event":"pre-tool","sessionId":card.id.to_string(),"provider":APPS[card.kind].to_ascii_lowercase(),
            "role":card.role(),"cwd":card.dir,"profile":if profile.is_empty(){"normal"}else{profile},"canAsk":card.kind==2});
        (
            sender,
            Box::new(Self {
                incoming,
                pending: Vec::new(),
                session,
                budget,
            }),
        )
    }
    pub fn poll(&mut self, ctx: &Context, packs: &[Pack]) {
        let provider = self.session["provider"].as_str().unwrap();
        for Question { request, reply } in self.incoming.try_iter().take(8) {
            if self.pending.len() >= 8
                || !request["tool"]["name"].is_string()
                || !request["truncated"].is_boolean()
            {
                continue;
            }
            let mut params = self.session.clone();
            for key in ["agentCwd", "tool", "input", "truncated"] {
                params[key] = request[key].clone();
            }
            let mut votes = Vec::new();
            for p in packs {
                let Some(row) = decision_service(p, provider) else {
                    continue;
                };
                let ms = row["decide"]["timeoutMs"]
                    .as_u64()
                    .unwrap_or(3000)
                    .min(self.budget);
                params["budgetMs"] = json!(ms);
                let timeout = Duration::from_millis(ms);
                let deadline = Instant::now() + timeout;
                let pending = p
                    .runtime
                    .request(
                        row["id"].as_str().unwrap_or(""),
                        "canvastty.decide",
                        &params,
                        timeout,
                    )
                    .ok();
                votes.push(Vote {
                    plugin: p.manifest["id"].as_str().unwrap_or("").into(),
                    stamp: p.native.clone().unwrap(),
                    may_allow: p.decision_approval == p.native,
                    pending,
                    deadline,
                    status: Verdict::Ask,
                    reason: "Service unavailable or timed out".into(),
                });
                if votes.len() == 8 {
                    break;
                }
            }
            self.pending.push(Pending {
                reply,
                votes,
                truncated: params["truncated"] == true,
            });
        }
        self.pending.retain_mut(|q| {
            for v in &mut q.votes {
                v.poll(ctx)
            }
            if q.votes.iter().any(|v| v.pending.is_some()) {
                return true;
            }
            let _ = q
                .reply
                .try_send(merge(&q.votes, packs, provider, q.truncated));
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Workspace, lifecycle, manifest,
        plugins::{decision_budget, example},
        workspace::NOTE,
    };
    fn rule() -> Value {
        json!({"apiVersion":2,"id":"example.guard","name":"Verifier","version":"1.0.0","description":"sample",
        "permissions":["decision:provide"],"services":[{"id":"verify","title":"Review","entry":"review.mjs","decide":{"events":["pre-tool"],"appliesTo":["claude","codex"]}}],"contributions":[]})
    }
    fn pack() -> Pack {
        serde_json::from_value(
            json!({"name":"Verifier","manifest":rule(),"root":".","native":"v1","enabled":true}),
        )
        .unwrap()
    }
    fn vote(status: Verdict) -> Vote {
        Vote {
            plugin: "example.guard".into(),
            stamp: "v1".into(),
            status,
            deadline: Instant::now(),
            reason: "reason".into(),
            pending: None,
            may_allow: true,
        }
    }
    #[test]
    fn scope_limits_and_required_permissions_are_checked_before_dispatch() {
        let valid = rule();
        manifest::parse(valid.to_string().as_bytes()).unwrap();
        for (key, value) in [
            ("timeoutMs", json!(999)),
            ("timeoutMs", json!(60001)),
            ("events", json!(["other"])),
            ("appliesTo", json!(["unknown"])),
        ] {
            let mut broken = valid.clone();
            broken["services"][0]["decide"][key] = value;
            assert!(manifest::parse(broken.to_string().as_bytes()).is_err())
        }
        let mut no = valid.clone();
        no["permissions"] = json!([]);
        assert!(manifest::parse(no.to_string().as_bytes()).is_err());
        let mut duplicate = valid.clone();
        duplicate["services"]
            .as_array_mut()
            .unwrap()
            .push(valid["services"][0].clone());
        duplicate["services"][1]["id"] = json!("also");
        assert!(manifest::parse(duplicate.to_string().as_bytes()).is_err());
        let mut p = pack();
        let budget = |p: &Pack, k| decision_budget(std::slice::from_ref(p), k);
        assert_eq!(budget(&p, 2), Some(3000));
        assert_eq!(budget(&p, 7), None);
        p.manifest["services"][0]["decide"]["timeoutMs"] = json!(60_000);
        assert_eq!(budget(&p, 1), Some(60_000));
        p.native = None;
        assert_eq!(budget(&p, 1), None)
    }
    #[test]
    fn no_grant_by_default_and_only_claude_can_ask() {
        use Verdict::{Allow, Ask, Deny};
        let mut p = pack();
        let decide = |v: &[Vote], p: &Pack, ask, partial| {
            merge(
                v,
                std::slice::from_ref(p),
                if ask { "claude" } else { "codex" },
                partial,
            )["action"]
                .clone()
        };
        assert_eq!(decide(&[vote(Allow)], &p, true, false), "none");
        p.decision_approval = p.native.clone();
        for (status, expected) in [(Allow, "allow"), (Ask, "deny")] {
            assert_eq!(
                merge(&[vote(status)], std::slice::from_ref(&p), "opencode", false)["action"],
                expected
            );
        }
        assert_eq!(decide(&[vote(Allow)], &p, true, false), "allow");
        assert_eq!(decide(&[vote(Allow)], &p, false, false), "none");
        assert_eq!(decide(&[vote(Allow)], &p, true, true), "ask");
        assert_eq!(decide(&[vote(Allow)], &p, false, true), "deny");
        for can_ask in [true, false] {
            assert_eq!(
                decide(&[vote(Allow), vote(Ask)], &p, can_ask, false),
                if can_ask { "ask" } else { "deny" }
            );
            assert_eq!(
                decide(&[vote(Ask), vote(Deny), vote(Allow)], &p, can_ask, false),
                "deny"
            );
        }
        p.native = Some("v2".into());
        assert_eq!(decide(&[vote(Allow)], &p, true, false), "ask");
        let mut late = vote(Ask);
        let (tx, rx) = mpsc::sync_channel(1);
        late.pending = Some(rx);
        tx.send(Ok(json!({"verdict":"allow"}))).unwrap();
        late.poll(&Context::default());
        assert!(late.pending.is_none());
        assert_eq!(late.status, Ask);
        for value in [
            json!(true),
            json!([]),
            json!({"verdict":null}),
            json!({"verdict":"ok"}),
        ] {
            assert_eq!(parse(&value).0, Ask);
        }
        for value in [Value::Null, json!({}), json!({"verdict":"none"})] {
            assert_eq!(parse(&value).0, Verdict::None)
        }
        assert_eq!(
            parse(&json!({"verdict":"deny","reason":"test\nhere"})),
            (Deny, "test here".into())
        )
    }
    #[test]
    #[ignore = "requires the original deny-rm and Node.js"]
    fn original_deny_rm_reviews_only_the_requesting_session() {
        let ctx = Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let mut w = Workspace {
            directory: tmp.path().to_string_lossy().to_string(),
            ..Default::default()
        };
        w.add(NOTE, &ctx).unwrap();
        w.cards[0].kind = 1;
        let path = tmp.path().join("profile.json");
        let p = example(
            "deny-rm",
            "8a0883921df5dc9db776a333617dee2c27f9e6759b0e82753568c13620c12640",
        );
        w.plugins.push(p);
        let p = &w.plugins[0];
        let mut env = std::collections::HashMap::new();
        let mut watch = lifecycle::Watch::new(&ctx, &mut env, 1, false).unwrap();
        let address = env["CANVASTTY_EVENT_ENDPOINT"].clone();
        let key = env["CANVASTTY_EVENT_SESSION"].clone();
        let req = |cmd: &str| json!({"tool":{"name":"Bash","kind":"shell","command":cmd,"paths":[]},"input":{"command":cmd},"agentCwd":null,"truncated":false});
        assert!(lifecycle::review(&address, &key, req("pwd"), 3000).is_err());
        watch.enable_reviews(&w.cards[0], "normal", 5000);
        assert!(lifecycle::review(&address, "unknown", req("pwd"), 3000).is_err());
        p.runtime
            .tick(&ctx, p, &path, &w, &Default::default())
            .unwrap();
        for (cmd, expected) in [
            ("rm -rf src", "deny"),
            ("pwd", "none"),
            ("rm -rf src/demo", "none"),
        ] {
            let (a, k, r) = (address.clone(), key.clone(), req(cmd));
            let root = tmp.path().to_path_buf();
            let task = std::thread::spawn(move || {
                let Some(bin) = std::env::var_os("CANVASTTY_TEST_APP") else {
                    return lifecycle::review(&a, &k, r, 5000);
                };
                use std::{
                    io::Write,
                    process::{Command, Stdio},
                };
                let mut child = Command::new(bin)
                    .args(["--canvastty-review", "5000"])
                    .arg(root)
                    .env("CANVASTTY_EVENT_ENDPOINT", a)
                    .env("CANVASTTY_EVENT_SESSION", k)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()?;
                child.stdin.take().unwrap().write_all(
                    json!({"tool_name":"Bash","tool_input":r["input"]})
                        .to_string()
                        .as_bytes(),
                )?;
                let out = child.wait_with_output()?;
                assert!(out.status.success());
                if out.stdout.is_empty() {
                    return Ok(json!({"action":"none"}));
                }
                let v: Value = serde_json::from_slice(&out.stdout)?;
                let answer = &v["hookSpecificOutput"];
                assert_eq!(answer["hookEventName"], "PreToolUse");
                Ok(
                    json!({"action":answer["permissionDecision"],"reason":answer["permissionDecisionReason"]}),
                )
            });
            let now = Instant::now();
            while !task.is_finished() {
                p.runtime
                    .tick(&ctx, p, &path, &w, &Default::default())
                    .unwrap();
                watch.checks.as_mut().unwrap().poll(&ctx, &w.plugins);
                assert!(now.elapsed() < Duration::from_secs(14));
                std::thread::sleep(Duration::from_millis(4));
            }
            let result = task.join().unwrap().unwrap();
            assert_eq!(result["action"], expected, "{result}");
            if expected == "deny" {
                assert!(
                    result["reason"]
                        .as_str()
                        .unwrap()
                        .contains("top of the working folder")
                )
            }
        }
        drop(watch);
        assert!(lifecycle::review(&address, &key, req("pwd"), 3000).is_err());
    }
}
