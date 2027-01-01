//! An opt-in local controller. The UI thread owns all mutations and revokes ownership on PTY restart.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
mod appearance;
mod cli;
mod interaction;
pub(super) mod wire;
pub(crate) use cli::{command, run};
use wire::Call;
pub(crate) use wire::{Grant, grant};

#[derive(Debug, Clone, serde::Serialize)]
struct Failure {
    code: String,
    message: String,
}
impl Failure {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}
impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        Self::new("IO_ERROR", e.to_string())
    }
}
type Answer = Result<Value, Failure>;
fn invalid(message: impl Into<String>) -> Failure {
    Failure::new("INVALID_PARAMS", message)
}
fn refused(message: impl Into<String>) -> Failure {
    Failure::new("REFUSED", message)
}
fn hash(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}
fn fields(p: &Value, keys: &[&str]) -> Result<(), Failure> {
    if p.as_object()
        .is_none_or(|m| m.keys().any(|k| !keys.contains(&k.as_str())))
    {
        return Err(invalid("Unexpected parameters"));
    }
    Ok(())
}
fn string<'a>(params: &'a Value, key: &str, limit: usize) -> Result<&'a str, Failure> {
    params[key]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= limit && !s.contains('\0'))
        .ok_or_else(|| invalid(format!("Invalid {key}")))
}

#[derive(Default)]
pub(super) struct Gateway {
    service: Option<Service>,
    retry: Option<Instant>,
}
impl Gateway {
    pub(super) fn prompting(&self) -> bool {
        self.service.as_ref().is_some_and(|s| s.decision.is_some())
    }
}
struct Service {
    endpoint: wire::Endpoint,
    owned: HashMap<u64, interaction::Owned>,
    receipts: VecDeque<(String, String, String, Answer)>,
    decision: Option<Call>,
    inventory_request: Option<Call>,
}
fn forced() -> bool {
    static FORCED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::args_os().skip(1).any(|s| s == "--agent-control")
            || std::env::var_os("CANVASTTY_AGENT_CONTROL").is_some_and(|s| s == "1")
    });
    *FORCED
}
impl Canvas {
    pub(super) fn poll_gateway(&mut self, ctx: &Context) {
        let enabled = self.read_limits
            && !cfg!(test)
            && (forced() || self.w.prefs["agentControlEnabled"] == true);
        if !enabled {
            if self.control.gateway.service.take().is_some() {
                for session in self
                    .w
                    .cards
                    .iter_mut()
                    .filter_map(|card| card.session.as_mut())
                {
                    session.control_grant = None;
                }
            }
            self.control.gateway.retry = None;
            return;
        }
        let mut service = if let Some(s) = self.control.gateway.service.take() {
            s
        } else {
            if let Some(t) = self.control.gateway.retry
                && t > Instant::now()
            {
                return;
            }
            match wire::root().and_then(|dir| Service::start(ctx, &dir)) {
                Ok(s) => s,
                Err(error) => {
                    self.control.gateway.retry = Some(Instant::now() + Duration::from_secs(30));
                    self.error = format!("Agent control · {error}");
                    ctx.request_repaint_after(Duration::from_secs(30));
                    return;
                }
            }
        };
        service.poll(self, ctx);
        self.control.gateway.service = Some(service);
    }
}

impl Service {
    fn start(ctx: &Context, dir: &Path) -> std::io::Result<Self> {
        let endpoint = wire::Endpoint::start(ctx, dir)?;
        println!(
            "CANVASTTY_AGENT_CONTROL_READY {}",
            dir.join("connection.json").display()
        );
        Ok(Self {
            endpoint,
            owned: HashMap::new(),
            receipts: VecDeque::new(),
            decision: None,
            inventory_request: None,
        })
    }
    fn poll(&mut self, app: &mut Canvas, ctx: &Context) {
        self.owned.retain(|id, owned| {
            let Some(c) = app.w.cards.iter().find(|c| c.id == *id) else {
                return false;
            };
            owned.observe(c);
            true
        });
        if let Some(call) = &self.decision {
            if call.deadline <= Instant::now() || !Self::valid(app, call) {
                let call = self.decision.take().unwrap();
                let _ = call.reply.send(Err(Failure::new(
                    "STALE_SESSION",
                    "The request expired or its session was closed.",
                )));
                return;
            }
            let mut allow = None;
            let response = Modal::new("control-cli-request".into()).show(ctx, |ui| {
                let l = usize::from(app.w.prefs["locale"] == "en");
                ui.set_width(480.);
                ui.heading(["Запрос оркестратора", "Orchestrator request"][l]);
                ui.strong(&call.method);
                ScrollArea::vertical().max_height(230.).show(ui, |ui| {
                    ui.monospace(call.params.to_string());
                });
                ui.horizontal(|ui| {
                    if ui.button(["Отклонить", "Deny"][l]).clicked() {
                        allow = Some(false);
                    }
                    if ui.button(["Разрешить один раз", "Allow once"][l]).clicked()
                    {
                        allow = Some(true);
                    }
                });
            });
            if response.should_close() {
                allow = Some(false);
            }
            if let Some(yes) = allow {
                let call = self.decision.take().unwrap();
                self.finish(app, ctx, call, yes);
            } else {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
            return;
        }
        for _ in 0..8 {
            let Some(call) = self
                .inventory_request
                .take()
                .or_else(|| self.endpoint.rx.try_recv().ok())
            else {
                return;
            };
            if call.deadline <= Instant::now() || !Self::valid(app, &call) {
                let _ = call.reply.send(Err(Failure::new(
                    "STALE_SESSION",
                    "This connection is no longer active.",
                )));
                continue;
            }
            if let Some((_, _, old, result)) = self
                .receipts
                .iter()
                .find(|(owner, id, _, _)| *owner == call.owner && *id == call.id)
            {
                let reply = if *old == Self::signature(&call) {
                    result.clone()
                } else {
                    Err(Failure::new(
                        "REQUEST_CONFLICT",
                        "Request ID was already used with different input.",
                    ))
                };
                let _ = call.reply.send(reply);
                continue;
            }
            if (call.method == "providers"
                || matches!(call.method.as_str(), "open" | "create")
                    && call.params.get("sandbox").is_some())
                && app.control.sandboxes.waiting(ctx)
            {
                self.inventory_request = Some(call);
                return;
            }
            if call.scope.is_some()
                && matches!(
                    call.method.as_str(),
                    "create" | "send" | "interrupt" | "dismiss" | "choose" | "result" | "screen"
                )
            {
                if app.control.request.is_some() || app.quitting {
                    let _ = call
                        .reply
                        .send(Err(Failure::new("BUSY", "Another request is pending.")));
                } else {
                    self.decision = Some(call);
                    ctx.request_repaint();
                    return;
                }
            } else {
                self.finish(app, ctx, call, true);
            }
        }
        ctx.request_repaint();
    }
    fn valid(app: &Canvas, call: &Call) -> bool {
        !app.quitting
            && call.scope.as_ref().is_none_or(|scope| {
                app.w
                    .cards
                    .iter()
                    .find(|c| c.id == scope.id)
                    .is_some_and(|card| {
                        card.target.is_none()
                            && card.options.environment.is_none()
                            && card.plugin_owner.is_none()
                            && (scope.open_only
                                || card.options.orchestrator
                                    && app.w.prefs["agentControlEnabled"] == true)
                            && card.session.as_ref().is_some_and(|s| {
                                !s.closed()
                                    && s.control_grant.as_ref().is_some_and(|g| g.matches(scope))
                            })
                    })
            })
    }
    fn signature(call: &Call) -> String {
        hash(&json!([call.method, call.params]).to_string())
    }
    fn finish(&mut self, app: &mut Canvas, ctx: &Context, call: Call, yes: bool) {
        let result = if yes {
            self.perform(app, ctx, &call)
        } else {
            Err(refused("Request declined in the application"))
        };
        let retryable = result.as_ref().is_err_and(|e| {
            matches!(
                e.code.as_str(),
                "BUSY" | "NOT_READY" | "LIMIT_REACHED" | "LIFECYCLE_DISABLED" | "CLOSED"
            )
        });
        if !retryable
            && matches!(
                call.method.as_str(),
                "open"
                    | "create"
                    | "send"
                    | "interrupt"
                    | "dismiss"
                    | "choose"
                    | "skin-select"
                    | "skin-install"
                    | "wallpaper-select"
                    | "wallpaper-install"
            )
        {
            if self.receipts.len() >= 4096 {
                self.receipts.pop_front();
            }
            self.receipts.push_back((
                call.owner.clone(),
                call.id.clone(),
                Self::signature(&call),
                result.clone(),
            ));
        }
        let _ = call.reply.send(result);
    }

    fn perform(&mut self, app: &mut Canvas, ctx: &Context, call: &Call) -> Answer {
        let params = &call.params;
        match call.method.as_str() {
            "providers" => {
                fields(params, &[])?;
                let parent = call
                    .scope
                    .as_ref()
                    .and_then(|s| app.w.cards.iter().find(|c| c.id == s.id));
                let mut directory =
                    providers::directory(&app.w, &app.limits, parent, &mut app.control.models, ctx);
                app.control.sandboxes.expose(&mut directory);
                Ok(directory)
            }
            "list" => {
                fields(params, &[])?;
                let sessions: Vec<_> = app
                    .w
                    .cards
                    .iter()
                    .filter_map(|card| {
                        let item = self
                            .owned
                            .get(&card.id)
                            .filter(|item| item.matches(&call.owner, card))?;
                        let mut row = item.metadata(card);
                        row["capabilities"] = interaction::capabilities(card);
                        Some(row)
                    })
                    .collect();
                Ok(json!({"sessions":sessions}))
            }
            "open" | "create" => self.create(app, ctx, call),
            command if command.starts_with("skin-") || command.starts_with("wallpaper-") => {
                if call.scope.is_some() {
                    return Err(Failure::new(
                        "NOT_ALLOWED",
                        "Only the person can change appearance.",
                    ));
                }
                appearance::execute(app, ctx, command, params)
            }
            _ => {
                let id = string(params, "sessionId", 128)?
                    .parse::<u64>()
                    .map_err(|_| invalid("Invalid session ID"))?;
                let missing = || Failure::new("SESSION_NOT_FOUND", "No owned session has that ID.");
                let card = app
                    .w
                    .cards
                    .iter()
                    .find(|c| c.id == id)
                    .ok_or_else(missing)?;
                let item = self
                    .owned
                    .get_mut(&id)
                    .filter(|item| item.owner == call.owner)
                    .ok_or_else(missing)?;
                if !item.matches(&call.owner, card) {
                    return Err(Failure::new(
                        "STALE_SESSION",
                        "The controlled process restarted.",
                    ));
                }
                item.perform(
                    card,
                    call,
                    app.w.prefs["agentLifecycleHooksEnabled"] == true,
                )
            }
        }
    }

    fn create(&mut self, app: &mut Canvas, ctx: &Context, call: &Call) -> Answer {
        let params = &call.params;
        let create = call.method == "create";
        if create {
            fields(
                params,
                &[
                    "provider",
                    "cwd",
                    "title",
                    "profile",
                    "model",
                    "effort",
                    "target",
                    "sandbox",
                    "placementSessionId",
                ],
            )?;
            if app.w.prefs["agentLifecycleHooksEnabled"] != true {
                return Err(Failure::new(
                    "LIFECYCLE_DISABLED",
                    "Enable lifecycle hooks first.",
                ));
            }
            if self.owned.len() >= 32 {
                return Err(Failure::new(
                    "LIMIT_REACHED",
                    "Too many controlled sessions.",
                ));
            }
        } else {
            fields(params, &["provider", "cwd", "title", "thread", "sandbox"])?;
        }
        let title = params
            .get("title")
            .map(|_| string(params, "title", 80))
            .transpose()?;
        if title.is_some_and(|s| s.chars().any(char::is_control)) {
            return Err(invalid("Invalid title"));
        }
        let parent = call
            .scope
            .as_ref()
            .and_then(|s| app.w.cards.iter().find(|c| c.id == s.id));
        let target = if params.get("sandbox").is_some() {
            Some(
                app.control
                    .sandboxes
                    .resolve(params, parent.map(|c| c.dir.as_path()), &app.w.targets)
                    .map_err(refused)?,
            )
        } else if params.get("target").is_some() {
            let id = string(params, "target", 32)?;
            let target = app
                .w
                .targets
                .iter()
                .find(|t| t.allow_agents && t.valid() && t.id == id)
                .ok_or_else(|| refused("Use an approved container target."))?;
            if params
                .get("provider")
                .is_some_and(|id| id != &APPS[target.kind].to_ascii_lowercase())
                || params
                    .get("cwd")
                    .is_some_and(|p| !p.as_str().is_some_and(|s| target.host_path(Path::new(s))))
                || params.get("profile").is_some_and(|mode| mode != "normal")
                || params.get("thread").is_some()
            {
                return Err(refused("Container target does not match."));
            }
            Some(target.clone())
        } else {
            None
        };
        let kind = if let Some(target) = &target {
            target.kind
        } else {
            let provider = string(params, "provider", 32)?;
            agents::KINDS
                .into_iter()
                .chain((!create).then_some(0))
                .find(|&k| APPS[k].eq_ignore_ascii_case(provider))
                .ok_or_else(|| invalid("Unknown provider"))?
        };
        let cwd = if let Some(target) = &target {
            PathBuf::from(&target.cwd)
        } else {
            PathBuf::from(string(params, "cwd", 4096)?)
        };
        if !cwd.is_absolute() || !cwd.is_dir() {
            return Err(invalid("An existing absolute project folder is required."));
        }
        let thread = params
            .get("thread")
            .map(|_| string(params, "thread", 36))
            .transpose()?;
        if let Some(thread) = thread {
            if kind != 1 || crate::history::resume_args(kind, thread).is_none() {
                return Err(invalid("Expected an exact Codex conversation ID"));
            }
            if let Some(c) = app.w.cards.iter().find(|c| {
                c.kind == kind
                    && c.target.is_none()
                    && c.options.environment.is_none()
                    && c.plugin_owner.is_none()
                    && c.thread
                        .as_deref()
                        .is_some_and(|v| v.eq_ignore_ascii_case(thread))
                    && c.session.as_ref().is_some_and(|s| !s.closed())
            }) {
                app.jump = Some(c.id);
                return Ok(
                    json!({"session":{"id":c.id.to_string(),"provider":"codex","status":state(c)},"reused":true}),
                );
            }
        }
        if let Some(parent) = parent {
            child_project(&parent.dir, &json!({"cwd":cwd})).map_err(refused)?;
        }
        let id = if let Some(parent) = parent.filter(|_| create) {
            if params.get("placementSessionId").is_some() {
                return Err(invalid("A session cannot override placement"));
            }
            let owner = bridge(parent)
                .ok_or_else(|| refused("Orchestrator is not active"))?
                .owner
                .clone();
            let mut request = params.clone();
            if let Some(target) = target {
                if params.get("sandbox").is_some() {
                    request["sandbox"] = json!(target.name);
                } else {
                    request["target"] = json!(target.id);
                }
                request["profile"] = json!("normal");
            }
            let action = bridge::Request::local_spawn(request, call.deadline);
            let result = app.approved_action(ctx, &owner, &action).map_err(refused)?;
            result["sessionId"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| refused("Missing session"))?
        } else {
            let profile = if create && target.is_none() {
                string(params, "profile", 32)?
            } else {
                "normal"
            };
            if kind != 0 && !agents::profiles(kind).any(|p| p == profile) {
                return Err(invalid("Unsupported launch profile"));
            }
            let model = params
                .get("model")
                .map(|_| string(params, "model", 200))
                .transpose()?
                .unwrap_or_default();
            let effort = params
                .get("effort")
                .map(|_| string(params, "effort", 16))
                .transpose()?
                .unwrap_or_default();
            let mut options = agents::Launch::acp_options(profile, model, effort);
            if options.needs_confirmation(kind) {
                if profile != "yolo"
                    || !crate::launch_dialog::acknowledged(
                        &app.w.prefs,
                        &APPS[kind].to_ascii_lowercase(),
                    )
                {
                    return Err(refused(
                        "This profile requires an explicit confirmation in the launcher.",
                    ));
                }
                options.confirmed = true;
            }
            if kind != 0 {
                options.args(kind).map_err(invalid)?;
            }
            if kind == 3 && !model.is_empty() && target.is_none() {
                app.control
                    .models
                    .check(&app.w.prefs, model, ctx)
                    .map_err(invalid)?;
            }
            options.controlled = create;
            let previous = std::mem::replace(&mut app.w.directory, cwd.display().to_string());
            let pending =
                std::mem::replace(&mut app.w.next_thread, thread.map(str::to_ascii_lowercase));
            let result = app.w.add_target(kind, ctx, target, options);
            app.w.directory = previous;
            app.w.next_thread = pending;
            let id = result.ok_or_else(|| Failure::new("LIMIT_REACHED", "No space for a card."))?;
            let card = app
                .w
                .cards
                .last_mut()
                .ok_or_else(|| refused("Missing card"))?;
            if card.preparing.is_none() && card.session.is_none() {
                let reason = redact::masked_tail(&card.error, 500);
                app.w.cards.pop();
                return Err(refused(reason));
            }
            if let Some(title) = title {
                card.name = title.into();
                card.title_customized = true;
            }
            id
        };
        app.changed(ctx);
        let card = app
            .w
            .cards
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| refused("Missing card"))?;
        if !create {
            return Ok(
                json!({"session":{"id":id.to_string(),"provider":APPS[kind].to_ascii_lowercase(),"status":state(card)}}),
            );
        }
        let item = interaction::Owned::new(call.owner.clone(), card);
        let answer =
            json!({"session":item.metadata(card),"capabilities":interaction::capabilities(card)});
        self.owned.insert(id, item);
        Ok(answer)
    }
}
