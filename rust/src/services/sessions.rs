//! Service-only EP-4 session events. Mutating calls run after the service pump has
//! released its borrow, as a launch may itself ask a service for options.
use super::*;
use crate::control;
use crate::workspace::{APPS, Card, Workspace};

const FOREIGN: &str = "No session this plugin started has that id.";
const MISSING: &str = "No such session.";
const OWNED_LIMIT: usize = 16;
#[derive(Default)]
pub(super) struct Subscription {
    owned_only: bool,
    known: BTreeMap<u64, Value>,
}
fn owner(pack: &Pack) -> Option<String> {
    // Do not transfer control to a different package with the same human-readable name.
    Some(format!(
        "{}:{}",
        pack.manifest["id"].as_str()?,
        pack.native.as_ref()?
    ))
}
fn find<'a>(w: &'a Workspace, args: &Value) -> Option<&'a Card> {
    let id = args["sessionId"].as_str()?;
    w.cards
        .iter()
        .find(|c| crate::border::terminal(c) && c.id.to_string() == id)
}
fn owns(pack: &Pack, c: &Card) -> bool {
    c.plugin_owner.is_some() && c.plugin_owner == owner(pack)
}
pub(in crate::plugins) fn summary(c: &Card) -> Value {
    let current = c.session.as_ref();
    let start = current
        .map(|s| {
            chrono::Utc::now()
                .timestamp_millis()
                .saturating_sub(s.started.elapsed().as_millis() as i64)
        })
        .unwrap_or_default();
    let code = current
        .and_then(|s| s.events.status.get())
        .and_then(|e| e.code());
    let mut value = json!({"id":c.id.to_string(),"provider":APPS[c.kind].to_ascii_lowercase(),"role":c.role(),
        "title":redact::masked_tail(&c.name,160),"status":crate::card_summary::state(c),"exitCode":code,
        "cwd":c.dir,"workingDirectory":c.dir,"startedAt":start});
    if let Some(environment) = &c.options.environment {
        value["environment"] = environment.clone();
    }
    if let Some(parent) = c.restart.parent {
        value["parentSessionId"] = json!(parent.to_string())
    }
    value
}
fn screen(c: &Card) -> String {
    c.session
        .as_ref()
        .map(|s| s.visible_text(4000))
        .unwrap_or_default()
}
impl Subscription {
    fn new(w: &Workspace, pack: &Pack, args: &Value) -> Self {
        let owned_only = args["ownedOnly"] == true;
        let known = w
            .cards
            .iter()
            .filter(|c| crate::border::terminal(c) && (!owned_only || owns(pack, c)))
            .map(|c| {
                let mut v = summary(c);
                v["owned"] = json!(owns(pack, c));
                (c.id, v)
            })
            .collect();
        Self { owned_only, known }
    }
    fn list(&self) -> Value {
        json!({"sessions":self.known.values().collect::<Vec<_>>()})
    }
    fn changes(&mut self, w: &Workspace, pack: &Pack) -> Vec<Value> {
        let mut events = vec![];
        let mut previous = std::mem::take(&mut self.known);
        let make = |kind: &str, mut session: Value, card: Option<&Card>| {
            let owned = session
                .as_object_mut()
                .unwrap()
                .remove("owned")
                .unwrap_or(Value::Bool(false));
            let mut msg = json!({"type":kind,"session":session,"owned":owned});
            if matches!(kind, "exited" | "status")
                && permission(pack, "sessions:read-screen")
                && let Some(c) = card
            {
                let tail = screen(c);
                if !tail.is_empty() {
                    msg["screen"] = json!(tail)
                }
            }
            msg
        };
        for c in w.cards.iter().filter(|c| crate::border::terminal(c)) {
            let owned = owns(pack, c);
            if self.owned_only && !owned {
                continue;
            }
            let old = previous.remove(&c.id);
            let status = crate::card_summary::state(c);
            let exit = c.session.as_ref().is_some_and(|s| s.closed());
            if let Some(v) = old.as_ref()
                && v["status"] == status
                && v["owned"] == owned
                && v["title"] == c.name
                && (!exit || !v["exitCode"].is_null())
            {
                self.known.insert(c.id, old.unwrap());
                continue;
            }
            let mut value = summary(c);
            value["owned"] = json!(owned);
            let change = match old {
                None => Some(if c.restart.running && c.session.is_none() {
                    "restored"
                } else {
                    "created"
                }),
                Some(v) if exit && v["exitCode"].is_null() && !value["exitCode"].is_null() => {
                    Some("exited")
                }
                Some(v) if v["status"] != status => Some("status"),
                _ => None,
            };
            if let Some(kind) = change {
                events.push(make(kind, value.clone(), Some(c)));
            }
            self.known.insert(c.id, value);
        }
        for old in previous.into_values() {
            events.push(make("closed", old, None))
        }
        events
    }
}
impl Service {
    pub(super) fn sessions(
        &mut self,
        pack: &Pack,
        w: &Workspace,
        method: &str,
        args: &Value,
    ) -> Answer {
        match method {
            "sessions.unsubscribe" => {
                self.subscription = None;
                Ok(Value::Null)
            }
            "sessions.subscribe" | "sessions.list" if permission(pack, "sessions:events") => {
                let state = Subscription::new(w, pack, args);
                let list = state.list();
                if method == "sessions.subscribe" {
                    self.subscription = Some(state)
                }
                Ok(list)
            }
            "sessions.screen" if permission(pack, "sessions:read-screen") => {
                let c = find(w, args).ok_or(MISSING)?;
                Ok(json!({"sessionId":c.id.to_string(),"screen":screen(c)}))
            }
            "sessions.send" | "sessions.dismiss" if permission(pack, "sessions:control") => {
                let c = find(w, args).ok_or(FOREIGN)?;
                let person = c.plugin_owner.is_none()
                    && c.role() != "subagent"
                    && matches!(c.kind, 1 | 2 | 4)
                    && permission(pack, "sessions:control-any");
                if !owns(pack, c) && !person {
                    return Err(FOREIGN.into());
                }
                let id = c.id.to_string();
                if method == "sessions.dismiss" {
                    let s = control::input_session(c, false)?;
                    let text = s.visible_text(4000);
                    let dismiss = matches!(c.kind, 1 | 2 | 4)
                        && !s.busy()
                        && s.queued.is_none()
                        && control::state(c) != "needs_approval"
                        && !control::empty_composer(&text)
                        && text.lines().rev().take(8).any(|row| {
                            let line = row.to_lowercase();
                            [
                                "esc to cancel",
                                "escape to cancel",
                                "esc to exit",
                                "escape to exit",
                                "esc to go back",
                                "escape to go back",
                                "press esc",
                            ]
                            .iter()
                            .any(|hint| line.contains(hint))
                        });
                    if dismiss {
                        s.write("\x1b".into());
                        return Ok(json!({"sessionId":id,"dismissed":true}));
                    }
                    return Ok(
                        json!({"sessionId":id,"dismissed":false,"reason":"No dismissible idle menu is visible."}),
                    );
                }
                let text = args["text"]
                    .as_str()
                    .filter(|v| (1..=16000).contains(&v.encode_utf16().count()))
                    .ok_or("Expected 1 to 16000 characters")?;
                let submit = args.get("submit").is_none_or(|v| v == true);
                let s = control::input_session(c, submit)?;
                if person
                    && (s.queued.is_some()
                        || s.busy()
                        || !control::empty_composer(&s.visible_text(4000)))
                {
                    return Err("The agent is busy or its input is not empty.".into());
                }
                control::send_text(c, text, submit)?;
                Ok(json!({"sessionId":id,"sent":true}))
            }
            _ => Err(REFUSED.into()),
        }
    }
    pub(super) fn notify_sessions(&mut self, w: &Workspace, pack: &Pack) {
        if let (Some(subscription), Some(child)) = (&mut self.subscription, &self.child) {
            for event in subscription.changes(w, pack) {
                let msg =
                    json!({"jsonrpc":"2.0","method":"canvastty.sessions.event","params":event});
                if let Err(error) = child.send(msg) {
                    self.subscription = None;
                    self.note(&error);
                    break;
                }
            }
        }
    }
}

fn mutate(w: &mut Workspace, idx: usize, ctx: &Context, method: &str, args: &Value) -> Answer {
    let pack = &w.plugins[idx];
    if !pack.enabled || !pack.session_api {
        return Err(REFUSED.into());
    }
    let key = owner(pack).ok_or(REFUSED)?;
    match method {
        "sessions.stop" if permission(pack, "sessions:control") => {
            let card = find(w, args).filter(|c| owns(pack, c)).ok_or(FOREIGN)?;
            let id = card.id;
            w.cards.retain(|c| c.id != id);
            Ok(json!({"sessionId":id.to_string(),"stopped":true}))
        }
        "sessions.create" if permission(pack, "sessions:launch") => {
            let count = w.cards.iter().filter(|c| owns(pack, c)).count();
            if count >= OWNED_LIMIT {
                return Err("A plugin can run at most 16 cards of its own.".into());
            }
            let name = args["provider"].as_str().ok_or("Missing provider")?;
            let kind = APPS
                .iter()
                .position(|v| v.to_ascii_lowercase() == name)
                .filter(|&i| i == 0 || crate::agents::KINDS.contains(&i))
                .ok_or("Unknown provider")?;
            let cwd = args["cwd"]
                .as_str()
                .filter(|s| Path::new(s).is_absolute() && Path::new(s).is_dir())
                .ok_or("Invalid working directory")?;
            let profile = args
                .get("profile")
                .map_or(Some("normal"), Value::as_str)
                .ok_or("Expected a profile")?;
            let mut options = crate::agents::Launch::for_kind(kind, &w.prefs);
            options.profile = profile.to_string();
            if !(kind == 0 && profile == "normal")
                && !crate::agents::profiles(kind).any(|p| p == profile)
                || options.needs_confirmation(kind)
            {
                return Err("Unsupported profile or interactive approval required".into());
            }
            if let Some(input) = args.get("launchOptions") {
                options.plugins =
                    serde_json::from_value(input.clone()).map_err(|_| "Invalid launch options")?;
                if options.plugins.len() > 16
                    || options.plugins.values().any(|v| v.to_string().len() > 4096)
                    || kind == 0 && !options.plugins.is_empty()
                {
                    return Err("Invalid launch options".into());
                }
            }
            if !args["environment"].is_null() {
                options.environment = Some(crate::plugins::environment::choice(
                    &w.plugins,
                    kind,
                    &args["environment"],
                )?);
            }
            let title = match args.get("title") {
                Some(v) => Some(
                    v.as_str()
                        .filter(|s| {
                            s.encode_utf16().count() <= 80 && !s.chars().any(char::is_control)
                        })
                        .ok_or("Invalid session title")?,
                ),
                None => None,
            };
            let dir = std::mem::replace(&mut w.directory, cwd.to_owned());
            let thread = w.next_thread.take();
            let result = w.add_target(kind, ctx, None, options);
            w.next_thread = thread;
            w.directory = dir;
            let id = result.ok_or("Cannot create a session")?;
            let card = w.cards.last_mut().ok_or(MISSING)?;
            if card.session.is_none() && card.preparing.is_none() {
                let error = redact::masked_tail(&card.error, 512);
                w.cards.pop();
                return Err(error);
            }
            card.xy = [80. + 40. * (count + 1) as f32; 2];
            card.plugin_owner = Some(key);
            if let Some(t) = title.filter(|s| !s.trim().is_empty()) {
                card.name = t.trim().into();
                card.title_customized = true
            }
            Ok(json!({"sessionId":id.to_string()}))
        }
        _ => Err(REFUSED.into()),
    }
}

pub(in crate::plugins) fn drain(w: &mut Workspace, idx: usize, ctx: &Context) -> bool {
    let mut changed = false;
    let calls = std::mem::take(&mut *w.plugins[idx].runtime.commands.borrow_mut());
    for (service, msg) in calls {
        if !w.plugins[idx].runtime.running(&service) {
            continue;
        }
        let result = mutate(
            w,
            idx,
            ctx,
            msg["method"].as_str().unwrap_or_default(),
            &msg["params"],
        );
        changed |= result.is_ok();
        if let Some(service) = w.plugins[idx]
            .runtime
            .services
            .borrow_mut()
            .get_mut(&service)
        {
            service.reply(&msg, result);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Pack {
        serde_json::from_value(json!({
            "name":"Plugin sessions", "root":std::env::temp_dir(), "enabled":true,
            "native":"revision", "session_api":true,
            "manifest":{"id":"org.test.sessions","permissions":["sessions:events","sessions:launch","sessions:control"]}
        })).unwrap()
    }
    #[test]
    fn events_are_scoped_and_never_include_ungranted_screen_data() {
        let ctx = Context::default();
        let mut w = Workspace::default();
        let pack = fixture();
        let mut sub = Subscription::new(&w, &pack, &json!({"ownedOnly":true}));
        let id = w.add(NOTE, &ctx).unwrap();
        w.cards[0].kind = 1;
        assert!(sub.changes(&w, &pack).is_empty());
        w.cards[0].plugin_owner = owner(&pack);
        let start = sub.changes(&w, &pack);
        assert_eq!(start[0]["type"], "created");
        assert_eq!(start[0]["owned"], true);
        assert!(start[0].get("screen").is_none());
        assert!(sub.changes(&w, &pack).is_empty());
        let mut service = Service::default();
        let args = json!({"sessionId":id.to_string()});
        assert!(
            service
                .sessions(&pack, &w, "sessions.screen", &args)
                .is_err()
        );
        let list = service
            .sessions(&pack, &w, "sessions.subscribe", &Value::Null)
            .unwrap();
        assert_eq!(list["sessions"][0]["owned"], true);
        assert_eq!(list["sessions"][0]["provider"], "codex");
        w.cards.clear();
        let end = sub.changes(&w, &pack);
        assert_eq!(end[0]["type"], "closed");
        assert_eq!(end[0]["session"]["id"], id.to_string());
        assert_eq!(end[0]["owned"], true);
    }
    #[test]
    fn service_cannot_claim_user_terminal_or_other_revision() {
        let ctx = Context::default();
        let mut w = Workspace::default();
        let id = w.add(NOTE, &ctx).unwrap();
        w.cards[0].kind = 0;
        w.plugins.push(fixture());
        let args = json!({"sessionId":id.to_string(),"text":"ignored"});
        assert_eq!(
            mutate(&mut w, 0, &ctx, "sessions.stop", &args),
            Err(FOREIGN.into())
        );
        let mut service = Service::default();
        assert_eq!(
            service.sessions(&w.plugins[0], &w, "sessions.send", &args),
            Err(FOREIGN.into())
        );
        w.cards[0].plugin_owner = owner(&w.plugins[0]);
        w.plugins[0].native = Some("next".into());
        assert_eq!(
            mutate(&mut w, 0, &ctx, "sessions.stop", &args),
            Err(FOREIGN.into())
        );
        w.plugins[0].native = Some("revision".into());
        w.plugins[0].session_api = false;
        assert!(mutate(&mut w, 0, &ctx, "sessions.stop", &args).is_err());
        w.plugins[0].session_api = true;
        assert_eq!(
            mutate(&mut w, 0, &ctx, "sessions.stop", &args).unwrap()["stopped"],
            true
        );
        assert!(w.cards.is_empty());
    }
    #[test]
    fn lifecycle_starts_isolated_shell_and_keeps_user_selection() {
        let ctx = Context::default();
        let mut w = Workspace::default();
        let dir = tempfile::tempdir().unwrap();
        let selected = w.directory.clone();
        w.next_thread = Some("pending-user-thread".into());
        w.plugins.push(fixture());
        let mut args =
            json!({"provider":"terminal","cwd":dir.path(),"title":"Fixture","profile":"yolo"});
        assert!(mutate(&mut w, 0, &ctx, "sessions.create", &args).is_err());
        args["profile"] = "normal".into();
        let result = mutate(&mut w, 0, &ctx, "sessions.create", &args).unwrap();
        assert_eq!(w.directory, selected);
        assert_eq!(w.next_thread.as_deref(), Some("pending-user-thread"));
        assert_eq!(w.cards[0].xy, [120., 120.]);
        assert_eq!(w.cards[0].name, "Fixture");
        assert!(w.cards[0].thread.is_none());
        let request =
            json!({"sessionId":result["sessionId"],"text":"echo CT-SERVICE-CHECK","submit":true});
        let mut service = Service::default();
        assert_eq!(
            service
                .sessions(&w.plugins[0], &w, "sessions.send", &request)
                .unwrap()["sent"],
            true
        );
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until && !screen(&w.cards[0]).contains("CT-SERVICE-CHECK") {
            std::thread::sleep(Duration::from_millis(30))
        }
        assert!(screen(&w.cards[0]).contains("CT-SERVICE-CHECK"));
        mutate(&mut w, 0, &ctx, "sessions.stop", &request).unwrap();
        assert!(w.cards.is_empty());
    }
}
