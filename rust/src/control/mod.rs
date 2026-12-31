mod audit;
pub mod bridge;
pub mod channel;
#[cfg(feature = "visual-tests")]
pub mod checks;
pub(crate) mod gateway;
mod profile_mcp;
pub(crate) use profile_mcp::runtime as runtime_hooks;
mod providers;
pub(crate) mod redact;
use crate::*;
use bridge::{Bridge, Request};
use serde_json::Value;
use std::{collections::HashMap, path::Path};

struct Wait {
    owner: String,
    id: u64,
    request: Request,
    started: Instant,
    deadline: Instant,
}

fn observation(card: &Card, max_chars: usize, include_answer: bool) -> Result<Value, String> {
    let mut result = info(card);
    let n = max_chars.min(8192);
    result["output"] = json!(
        card.session
            .as_ref()
            .ok_or("Нет терминала")?
            .visible_text(n)
    );
    result["source"] = json!("visible_terminal");
    if include_answer
        && let Some(answer) = card
            .session
            .as_ref()
            .and_then(|s| s.watch.as_ref())
            .and_then(|w| w.answer())
    {
        result["answer"] = answer;
    }
    if result["state"] != "running" {
        let text = result["output"].as_str().unwrap_or_default();
        let lines = text.lines().count();
        result["exitLines"] = json!(
            text.lines()
                .skip(lines.saturating_sub(20))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
    Ok(result)
}
fn wait_reason(
    phase: Option<&'static str>,
    quiet: Duration,
    timed_out: bool,
) -> Option<&'static str> {
    match phase {
        Some("needs_approval") => Some("needs_approval"),
        Some("idle") if quiet >= Duration::from_secs(1) => Some("idle"),
        None if quiet >= Duration::from_secs(10) => Some("quiet"),
        _ if timed_out => Some("timeout"),
        _ => None,
    }
}
impl Wait {
    fn result(&self, card: Option<&Card>, now: Instant) -> Option<Value> {
        let elapsed = now.saturating_duration_since(self.started);
        let Some(c) = card else {
            return Some(
                json!({"sessionId":self.id.to_string(),"reason":"closed","exitCode":null,"output":"","waitedMs":elapsed.as_millis()}),
            );
        };
        let reason = match c.session.as_ref() {
            None => "failed",
            Some(s) if s.closed() => {
                if s.events
                    .status
                    .get()
                    .is_some_and(std::process::ExitStatus::success)
                {
                    "done"
                } else {
                    "failed"
                }
            }
            Some(s) => wait_reason(
                s.signals.wait_phase(),
                s.quiet_for().min(elapsed),
                now >= self.deadline,
            )?,
        };
        let mut result = observation(c, 4096, !matches!(reason, "timeout" | "needs_approval"))
            .unwrap_or_else(|_| info(c));
        result["reason"] = json!(reason);
        result["waitedMs"] = json!(elapsed.as_millis());
        Some(result)
    }
}

#[derive(Default)]
pub struct Control {
    sandboxes: crate::container::AgentWorkspace,
    inventory_request: Option<(String, Request)>,
    gateway: gateway::Gateway,
    models: providers::Models,
    pub browser_event: Option<Instant>,
    browser_activity: crate::browser::AgentActivity,
    browser_log: audit::Journal,
    requested_document: Option<audit::Document>,
    authorizing: Option<audit::Approval>,
    request: Option<(String, Request)>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    page: Option<(audit::Call, u64, crate::page::Task)>,
    waiters: Vec<Wait>,
    children: HashMap<u64, String>,
}
impl Control {
    pub fn prompting(&self) -> bool {
        self.request.is_some() || self.authorizing.is_some() || self.gateway.prompting()
    }
    fn child(&self, owner: &str, id: u64) -> bool {
        self.children.get(&id).is_some_and(|v| v == owner)
    }
}
fn delegation(p: &Value, depth: u8, live: usize) -> Result<(u8, bool), String> {
    let max = p["orchestrationMaxDepth"].as_u64().unwrap_or(2).clamp(1, 4) as u8;
    let limit = p["orchestrationMaxSubagents"]
        .as_u64()
        .unwrap_or(8)
        .clamp(1, 32) as usize;
    if depth >= max {
        return Err("Достигнута максимальная глубина подчинённых агентов".into());
    }
    if live >= limit {
        return Err("Достигнут лимит активных агентов в этой группе".into());
    }
    Ok((depth + 1, depth + 1 < max))
}
fn bridge(c: &Card) -> Option<&Bridge> {
    let s = c.session.as_ref()?;
    if s.closed() { None } else { s.bridge.as_ref() }
}
fn caption(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(80).collect()
}
pub(crate) fn state(c: &Card) -> &'static str {
    if c.preparing.is_some() {
        return "starting";
    }
    match c.session.as_ref() {
        Some(s) if s.closed() => "exited",
        Some(s) if s.signals.phase() == Some("unavailable") => "unavailable",
        Some(s) if s.signals.phase() == Some("needs_approval") => "needs_approval",
        Some(s) if s.busy() => "working",
        Some(_) => "idle",
        None => "failed",
    }
}
fn info(c: &Card) -> Value {
    let status = c.session.as_ref().and_then(|s| s.events.status.get());
    let state_name = match c.session.as_ref() {
        None if c.preparing.is_some() => "starting",
        Some(s) if !s.closed() => "running",
        Some(_) if status.is_some_and(std::process::ExitStatus::success) => "done",
        _ => "failed",
    };
    json!({"sessionId":c.id.to_string(),"provider":APPS[c.kind].to_ascii_lowercase(),"title":caption(&c.name),"status":state(c),"state":state_name,"exitCode":status.and_then(std::process::ExitStatus::code)})
}
fn pid(args: &Value) -> Result<u64, String> {
    args["sessionId"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "Требуется идентификатор дочерней сессии".to_owned())
}
fn prompt(v: &Value) -> Result<String, String> {
    let s = v["prompt"].as_str().ok_or("Нужен текст поручения")?;
    if s.trim().is_empty()
        || s.len() > 16384
        || s.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err("Недопустимый текст поручения".into());
    }
    Ok(s.to_owned())
}
fn delegated_target(
    profiles: &[crate::container::Target],
    args: &Value,
    root: &Path,
) -> Result<Option<crate::container::Target>, String> {
    let Some(value) = args.get("target") else {
        return Ok(None);
    };
    let denied = "Профиль недоступен для этого проекта";
    let id = value.as_str().ok_or(denied)?;
    let t = profiles
        .iter()
        .find(|t| t.allow_agents && !t.id.is_empty() && t.id == id && t.valid())
        .ok_or(denied)?;
    if args
        .get("provider")
        .is_some_and(|v| v.as_str() != Some(APPS[t.kind].to_ascii_lowercase().as_str()))
        || args.get("cwd").is_some_and(|v| {
            v.as_str()
                .is_none_or(|d| !Path::new(d).is_absolute() || !t.host_path(Path::new(d)))
        })
        || !Path::new(&t.cwd).is_absolute()
        || child_project(root, &json!({"cwd":t.cwd})).is_err()
    {
        return Err(denied.into());
    }
    Ok(Some(t.clone()))
}
fn child_project(root: &Path, args: &Value) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let candidate = match args.get("cwd") {
        None => root.clone(),
        Some(v) => root.join(v.as_str().ok_or("Неверный путь")?),
    }
    .canonicalize()
    .map_err(|e| e.to_string())?;
    if !candidate.starts_with(&root) || !candidate.is_dir() {
        return Err("Запрошенная папка находится вне проекта".into());
    }
    Ok(candidate)
}
fn codex_review(text: &str) -> bool {
    let lower = text.to_lowercase();
    (lower.contains("hooks need review")
        && (lower.contains("continue without trusting")
            || lower.contains("enter review")
            || lower.contains("trust all")))
        || lower.contains("do you trust the contents of this directory")
        || lower.contains("do you trust the files in this folder")
}
pub(crate) fn input_session(c: &Card, submit: bool) -> Result<&crate::session::Session, String> {
    let s = c
        .session
        .as_ref()
        .filter(|s| !s.closed())
        .ok_or("Сессия завершена")?;
    if c.kind == 1 && s.bridge.as_ref().is_some_and(Bridge::starting) {
        return Err("Codex подключает инструменты MCP. Дождитесь готовности сессии.".into());
    }
    if c.kind == 1 && codex_review(&s.visible_text(6000)) {
        return Err("Сначала завершите проверку в карточке Codex.".into());
    }
    if submit && s.signals.phase() == Some("needs_approval") {
        return Err("Подтвердите запрос агента в его карточке".into());
    }
    Ok(s)
}
pub(crate) fn send_text(c: &Card, text: &str, submit: bool) -> Result<(), String> {
    if text
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
    {
        return Err("Управляющие символы во вводе".into());
    }
    let s = input_session(c, submit)?;
    if submit && let Some(channel) = &s.channel {
        return channel.send(text);
    }
    let bracket = s
        .term
        .lock()
        .mode()
        .contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE);
    if !bracket && text.contains(['\n', '\t']) {
        return Err("CLI не поддерживает многострочную вставку".into());
    }
    let mut out = if bracket {
        format!("\x1b[200~{text}\x1b[201~")
    } else {
        text.to_owned()
    };
    if submit {
        out.push('\r')
    }
    s.write(out);
    Ok(())
}
impl Canvas {
    pub fn control(&mut self, ctx: &Context) {
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        {
            let active = plugins::tools::present(&self.w.plugins);
            for session in self.w.cards.iter().filter_map(bridge) {
                session.plugin_catalog(active);
            }
        }
        if self.read_limits && !cfg!(test) && !*crate::profile::TESTING {
            static RECOVER: std::sync::Once = std::sync::Once::new();
            RECOVER.call_once(profile_mcp::recover_known);
        }
        for card in &mut self.w.cards {
            let Some(session) = &mut card.session else {
                continue;
            };
            let disabled = card.kind != 0 && self.w.prefs["agentLifecycleHooksEnabled"] == false;
            if disabled {
                session.disable_status();
            }
            let closed = session.closed();
            if let Some(watch) = &mut session.watch
                && watch.profile.is_some()
            {
                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                let keep = watch.plugin_events.is_some()
                    && plugins::hooks::active(&self.w.plugins, card.kind);
                #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
                let keep = false;
                if closed || disabled && !keep {
                    watch.profile = None;
                }
            }
            if closed {
                session.bridge = None;
                session.control_grant = None;
            }
        }
        self.poll_gateway(ctx);
        if self.control.gateway.prompting() {
            return;
        }
        let agents = self.w.prefs["agentControlEnabled"] == true;
        let browser = self.w.prefs["browserAgentAccess"] == true;
        if !agents || !browser {
            for card in &mut self.w.cards {
                if !agents && card.restart.parent.is_some() && card.preparing.is_some() {
                    card.preparing = None;
                    card.options.initial = None;
                    card.error = "Доступ отозван".into();
                }
                if let Some(session) = &mut card.session {
                    if !agents {
                        session.queued = None
                    }
                    if let Some(b) = session.bridge.as_mut()
                        && !b.restrict(agents, browser)
                    {
                        session.bridge = None;
                    }
                }
            }
            if !agents {
                self.control.waiters.clear();
                self.control.children.clear();
                if let Some((_, r)) = self.control.inventory_request.take() {
                    r.answer(Err("Доступ отозван".into()));
                }
            }
            if self.control.request.as_ref().is_some_and(|(_, r)| {
                if r.action.starts_with("browser_") {
                    !browser
                } else {
                    !agents
                }
            }) && let Some((_, r)) = self.control.request.take()
            {
                r.answer(Err("Доступ отозван".into()))
            }
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            if !browser && let Some((call, _, _)) = self.control.page.take() {
                self.browser_finish(ctx, call, Err("Доступ отозван".into()))
            }
            if !agents && !browser {
                self.poll_audit(ctx);
                return;
            }
        }
        for card in &mut self.w.cards {
            if card
                .session
                .as_ref()
                .is_some_and(|s| s.queued.is_some() && !s.closed())
            {
                let _ = deliver_queued(card, false);
                if card.session.as_ref().is_some_and(|s| {
                    s.queued.is_some()
                        && (s.busy()
                            || card.kind == 3 && s.started.elapsed() < Duration::from_secs(60))
                }) {
                    ctx.request_repaint_after(Duration::from_millis(250));
                }
            }
        }
        self.control
            .children
            .retain(|id, _| self.w.cards.iter().any(|c| c.id == *id));
        if self.poll_audit(ctx) {
            return;
        }
        let now = Instant::now();
        let live = |owner: &str| {
            self.w
                .cards
                .iter()
                .filter_map(bridge)
                .any(|b| b.owner == owner)
        };
        if self
            .control
            .request
            .as_ref()
            .is_some_and(|(owner, r)| !live(owner) || r.deadline <= now)
        {
            self.control.request = None
        }
        for i in (0..self.control.waiters.len()).rev() {
            let waiter = &self.control.waiters[i];
            if !live(&waiter.owner) {
                self.control
                    .waiters
                    .swap_remove(i)
                    .request
                    .answer(Err("Сессия оркестратора закрыта".into()));
                continue;
            }
            let child = self
                .w
                .cards
                .iter()
                .find(|c| c.id == waiter.id && self.control.child(&waiter.owner, c.id));
            if let Some(result) = waiter.result(child, now) {
                self.control
                    .waiters
                    .swap_remove(i)
                    .request
                    .answer(Ok(result));
            }
        }
        if !self.control.waiters.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(200))
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some((call, id, mut task)) = self.control.page.take() {
            let owner = &call.owner;
            let r = &call.request;
            let result = if !live(owner)
                || now >= r.deadline
                || self.w.prefs["browserAgentAccess"] != true
            {
                Some(Err("Доступ отозван".into()))
            } else if let Some(card) = self
                .w
                .cards
                .iter_mut()
                .find(|c| c.id == id && c.kind == BROWSER)
            {
                if task.recover_read(&mut card.browser, &r.action, &r.args) {
                    self.jump = Some(id);
                    self.full = None;
                    ctx.request_repaint();
                }
                task.poll(&card.browser, ctx, &r.action, &r.args)
            } else {
                Some(Err("Вкладка закрыта".into()))
            };
            if let Some(v) = result {
                self.browser_finish(ctx, call, v);
            } else {
                self.control.page = Some((call, id, task));
                return;
            }
        }
        if self.control.request.is_none() {
            let next = self.control.inventory_request.take().or_else(|| {
                self.w.cards.iter().filter_map(bridge).find_map(|b| {
                    let r = b.incoming.try_recv().ok()?;
                    if b.allows(&r.action) {
                        if crate::browser::TOOLS.contains(&r.action.as_str())
                            && let Some(result) = b.replay.borrow_mut().check(&r, now)
                        {
                            r.answer(result);
                            ctx.request_repaint();
                            return None;
                        }
                        Some((b.owner.clone(), r))
                    } else {
                        r.answer(Err("Нет доступа к операции".into()));
                        None
                    }
                })
            });
            if let Some((owner, r)) = next {
                ctx.request_repaint();
                if r.deadline <= now {
                    return;
                }
                if r.action == "list_providers"
                    || (r.action == "spawn_agent" && r.args.get("sandbox").is_some())
                {
                    if !self
                        .w
                        .cards
                        .iter()
                        .filter_map(bridge)
                        .any(|b| b.owner == owner && b.allows(&r.action))
                    {
                        r.answer(Err("Доступ отозван".into()));
                        return;
                    }
                    if self.control.sandboxes.waiting(ctx) {
                        self.control.inventory_request = Some((owner, r));
                        return;
                    }
                }
                match r.action.as_str(){
                    name if crate::browser::TOOLS.contains(&name)=>{
                        if self.w.prefs["browserAgentAccess"]==true{
                            #[cfg(any(not(target_os="linux"),feature="linux-webkit"))]
                            let r = {
                                let mut request = r;
                                if !matches!(request.action.as_str(),"browser_new_tab"|"browser_get_activity"|"browser_list_tabs") &&
                                   let Some(card)=self.w.cards.iter().rev().find(|c|c.kind==BROWSER) {
                                    card.browser.agent_args(&owner,&mut request.args);
                                }
                                request
                            };
                            self.control.requested_document=audit::document(&self.w,&r);
                            self.control.request=Some((owner,r));
                            ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational));
                        }else{r.answer(Err("Нет доступа к браузеру".into()))}
                    }
                    #[cfg(any(not(target_os="linux"),feature="linux-webkit"))]
                    "@agent-catalog"|"@plugin-call"=>{
                        if let Some(parent)=self.w.cards.iter().find(|c|bridge(c).is_some_and(|b|b.owner==owner)){
                            if r.action=="@agent-catalog"{
                                r.answer(Ok(plugins::tools::catalog(&self.w.plugins,parent)))
                            }else{
                                plugins::tools::dispatch(&self.w.plugins,parent,r)
                            }
                        }else{r.answer(Err("The calling agent is no longer running".into()))}
                    }
                    "list_providers"=>{
                        let parent=self.w.cards.iter().find(|c|bridge(c).is_some_and(|b|b.owner==owner));
                        let mut result=providers::directory(&self.w,&self.limits,parent,&mut self.control.models,ctx);
                        self.control.sandboxes.expose(&mut result);
                        r.answer(Ok(result))
                    }
                    "list_agents"=>r.answer(Ok(json!({"agents":self.w.cards.iter().filter(|c|self.control.child(&owner,c.id)).map(info).collect::<Vec<_>>()}))),
                    "wait_for_agent"|"spawn_agent"|"observe_agent"|"get_agent_result"|"send_to_agent"|"cancel_agent"=>{
                        if r.action!="spawn_agent"&&!pid(&r.args).is_ok_and(|id|self.control.child(&owner,id)){r.answer(Err("Чужая или закрытая сессия".into()))}
                        else{self.control.request=Some((owner,r));ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational))}
                    }
                    _=>r.answer(Err("Неизвестная операция".into()))
                }
            }
        }
        let mut answer = None;
        if let Some((owner, r)) = &self.control.request {
            let parent = self
                .w
                .cards
                .iter()
                .find(|c| bridge(c).is_some_and(|b| b.owner == *owner));
            let Some(parent) = parent else {
                self.control.request = None;
                return;
            };
            let l = usize::from(self.w.prefs["locale"] == "en");
            let response=Modal::new("control-request".into()).show(ctx,|ui|{
                ui.set_width((ctx.screen_rect().width()-54.).clamp(230.,500.));ui.heading(["Запрос оркестратора","Orchestrator request"][l]);
                ui.label(format!("{} · {}",parent.name,parent.dir.display()));ui.strong(&r.action);
                if r.action.starts_with("browser_"){
                    #[cfg(any(not(target_os="linux"),feature="linux-webkit"))]
                    if let Some(card)=self.w.cards.iter().rev().find(|c|c.kind==BROWSER){
                        ui.label(format!("{} · {}",settings::text("browser",l),card.browser.target_origin(&r.args)));
                        if let Some(d)=card.browser.dialog(){ui.label(d["message"].as_str().unwrap_or(""));}

                    }
                    if r.action=="browser_upload"{ui.colored_label(Color32::YELLOW,["Выберите перечисленные файлы проекта в системном окне. После подтверждения их содержимое получит этот сайт.","Select the listed project files in the system dialog. Confirming will share their contents with this site."][l]);}
                    if matches!(r.action.as_str(),"browser_screenshot"|"browser_read_page"|"browser_observe"){
                        ui.colored_label(Color32::YELLOW,["Агент увидит содержимое открытой страницы. Проверьте, нет ли личных данных.","The agent will see the current page. Check for personal information before allowing access."][l]);
                    }
                }
                if matches!(r.action.as_str(),"get_agent_result"|"observe_agent"|"wait_for_agent"){ui.colored_label(Color32::YELLOW,["Текст видимой части терминала станет доступен оркестратору. Проверьте, что в нём нет секретов.","The orchestrator will see the visible terminal text. Check for secrets before continuing."][l]);}
                if r.action=="spawn_agent"{ui.label(["Каждое последующее делегирование тоже потребует отдельного подтверждения. Лимиты применяются ко всей группе.","Each delegation requires separate approval. Limits apply to the whole group."][l]);}
                ScrollArea::vertical().max_height((ctx.screen_rect().height()-260.).clamp(48.,245.)).show(ui,|ui|{ui.monospace(serde_json::to_string_pretty(&r.args).unwrap_or_default());});
                ui.horizontal(|ui|{
                    if ui.button(["Отклонить","Deny"][l]).clicked(){answer=Some(false)}
                    if ui.button(["Разрешить один раз","Allow once"][l]).clicked(){answer=Some(true)}
                });
            });
            if response.should_close() {
                answer = Some(false)
            }
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        if let Some(yes) = answer
            && let Some((owner, r)) = self.control.request.take()
        {
            self.answer_request(ctx, owner, r, yes);
        }
    }
    fn answer_request(&mut self, ctx: &Context, owner: String, r: Request, yes: bool) {
        if yes && Instant::now() < r.deadline && r.action == "wait_for_agent" {
            let Ok(id) = pid(&r.args) else {
                r.answer(Err("Некорректная сессия".into()));
                return;
            };
            let Some(parent) = self
                .w
                .cards
                .iter()
                .find(|c| bridge(c).is_some_and(|b| b.owner == owner && b.allows(&r.action)))
            else {
                r.answer(Err("Доступ отозван".into()));
                return;
            };
            if !self.control.child(&owner, id) || self.control.waiters.len() >= 32 {
                r.answer(Err("Недоступная сессия".into()));
                return;
            }
            let started = Instant::now();
            let deadline =
                started + Duration::from_secs(bridge::wait_seconds(&r.args, parent.kind == 2));
            self.control.waiters.push(Wait {
                owner,
                id,
                request: r,
                started,
                deadline,
            });
            ctx.request_repaint();
            return;
        }
        if crate::browser::TOOLS.contains(&r.action.as_str()) {
            self.browser_request(ctx, owner, r, yes);
            return;
        }
        let result = if yes && Instant::now() < r.deadline {
            self.approved_action(ctx, &owner, &r)
        } else {
            Err("Действие отклонено".into())
        };
        r.answer(result)
    }
    fn approved_action(
        &mut self,
        ctx: &Context,
        owner: &str,
        r: &Request,
    ) -> Result<Value, String> {
        let parent = self
            .w
            .cards
            .iter()
            .find(|c| bridge(c).is_some_and(|b| b.owner == owner))
            .ok_or("Родительская сессия завершена")?;
        if !bridge(parent).is_some_and(|b| b.allows(&r.action)) {
            return Err("Доступ отозван".into());
        }
        if crate::browser::TOOLS.contains(&r.action.as_str()) {
            if self.w.prefs["browserAgentAccess"] != true {
                return Err("Доступ отозван".into());
            }
            if r.action == "browser_get_activity" {
                return self.control.browser_activity.page(owner, &r.args);
            }
            let mut id = self
                .w
                .cards
                .iter()
                .rev()
                .find(|c| c.kind == BROWSER)
                .map(|c| c.id);
            if id.is_none() && r.action == "browser_new_tab" {
                id = self.w.add(BROWSER, ctx)
            }
            if id.is_none() && r.action == "browser_list_tabs" {
                return Ok(json!({"tabs":[]}));
            }
            let card = self
                .w
                .cards
                .iter_mut()
                .find(|c| Some(c.id) == id)
                .ok_or("Откройте карточку браузера")?;
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            let result =
                card.browser
                    .agent_command(ctx, &self.w.plugins, owner, &r.action, &r.args)?;
            #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
            let result = card.browser.command(&r.action, &r.args)?;
            if result["engine"].is_null() || r.action == "browser_activate_tab" {
                self.jump = id;
                self.full = None;
            }
            self.control.browser_event = Some(Instant::now());
            crate::browser::record(ctx, ["MCP", "MCP"], &r.action, false);
            self.changed(ctx);
            return Ok(result);
        }
        if r.action == "spawn_agent" {
            let (root, depth) = parent
                .options
                .lineage
                .as_ref()
                .map(|(root, d)| (root.as_str(), *d))
                .unwrap_or((owner, 0));
            let live = self
                .w
                .cards
                .iter()
                .filter(|c| {
                    c.options
                        .lineage
                        .as_ref()
                        .is_some_and(|(name, _)| name == root)
                        && (c.preparing.is_some()
                            || c.session.as_ref().is_some_and(|s| !s.closed()))
                })
                .count();
            let (level, further) = delegation(&self.w.prefs, depth, live)?;
            if self
                .control
                .children
                .values()
                .filter(|s| s.as_str() == owner)
                .count()
                >= 16
            {
                return Err(
                    "У одного оркестратора может быть не больше 16 дочерних карточек".into(),
                );
            }
            let target = if r.args.get("sandbox").is_some() {
                Some(
                    self.control
                        .sandboxes
                        .resolve(&r.args, Some(&parent.dir), &self.w.targets)?,
                )
            } else {
                delegated_target(&self.w.targets, &r.args, &parent.dir)?
            };
            let kind = match r.args.get("provider") {
                None => target.as_ref().map_or(parent.kind, |t| t.kind),
                Some(v) => agents::KINDS
                    .into_iter()
                    .find(|&k| v.as_str() == Some(&APPS[k].to_ascii_lowercase()))
                    .ok_or("Агент не поддерживается")?,
            };
            let parent_id = parent.id;
            let dir = if let Some(t) = &target {
                PathBuf::from(&t.cwd)
            } else {
                child_project(&parent.dir, &r.args)?
            };
            let mut options = crate::agents::Launch::child(
                kind,
                &r.args,
                if r.args.get("prompt").is_some() {
                    prompt(&r.args)?
                } else {
                    String::new()
                },
                &parent.options,
            )?;
            if target.is_some() && options.profile != "normal" {
                return Err("Для контейнера нужен ручной режим".into());
            }
            providers::apply_options(
                &mut options,
                &self.w.plugins,
                kind,
                r.args.get("launchOptions"),
                target.is_some(),
            )?;
            if target.is_none()
                && kind == 3
                && let Some(model) = r.args["model"].as_str()
            {
                self.control.models.check(&self.w.prefs, model, ctx)?;
            }
            if target.is_none() && kind == parent.kind {
                options.account.clone_from(&parent.options.account);
            }
            options.lineage = Some((root.to_string(), level));
            options.orchestrator = target.is_none() && further && bridge::supports(kind);
            let previous = std::mem::replace(&mut self.w.directory, dir.display().to_string());
            let pending = self.w.next_thread.take();
            let id = self.w.add_target(kind, ctx, target, options);
            self.w.next_thread = pending;
            self.w.directory = previous;
            let id = id.ok_or("Не удалось добавить карточку")?;
            let card = self.w.cards.last_mut().ok_or("Нет карточки")?;
            if let Some(title) = r.args["title"].as_str() {
                card.title_customized = true;
                card.name = caption(title)
            }
            if card.session.is_none() && card.preparing.is_none() {
                let error = card.error.clone();
                self.w.cards.pop();
                return Err(error);
            }
            card.restart.parent = Some(parent_id);
            let mut result = info(card);
            result["profile"] = json!(card.options.profile);
            if r.args.get("profile").is_none() {
                result["profileInherited"] = json!(true);
            }
            for key in ["model", "effort"] {
                if let Some(value) = r.args.get(key) {
                    result[key] = value.clone();
                }
            }
            if r.args.get("prompt").is_some() {
                result["delivery"] = if card.preparing.is_some()
                    || card.session.as_ref().is_some_and(|s| s.queued.is_some())
                {
                    json!({"stage":"not-written","acceptance":"unconfirmed","reason":"Waiting for the CLI input field"})
                } else {
                    json!({"stage":"submitted","acceptance":"unconfirmed"})
                };
            }
            self.control.children.insert(id, owner.to_owned());
            self.changed(ctx);
            return Ok(result);
        }
        let id = pid(&r.args)?;
        let card = self
            .w
            .cards
            .iter()
            .find(|c| c.id == id && self.control.child(owner, id))
            .ok_or("Сессия недоступна")?;
        match r.action.as_str() {
            "cancel_agent" => {
                self.w.cards.retain(|c| c.id != id);
                self.control.children.remove(&id);
                self.changed(ctx);
                Ok(json!({"cancelled":true}))
            }
            "send_to_agent" => {
                if card.session.as_ref().is_some_and(|s| s.queued.is_some()) {
                    return Err("Первое поручение ещё не доставлено".into());
                }
                let submit = r.args["submit"] != false;
                send_text(card, &prompt(&r.args)?, submit)?;
                let mut result = info(card);
                result["sent"] = json!(true);
                result["delivery"] = json!({"stage":if submit{"submitted"}else{"pasted"},"acceptance":"unconfirmed"});
                Ok(result)
            }
            "observe_agent" | "get_agent_result" => observation(
                card,
                r.args["maxChars"].as_u64().unwrap_or(4096) as usize,
                r.action == "get_agent_result",
            ),
            _ => Err("Неизвестный запрос".into()),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wait_does_not_report_unobserved_turns_as_idle() {
        let second = Duration::from_secs(1);
        assert_eq!(wait_reason(Some("idle"), second / 2, false), None);
        assert_eq!(wait_reason(Some("idle"), second, false), Some("idle"));
        assert_eq!(
            wait_reason(Some("needs_approval"), Duration::ZERO, false),
            Some("needs_approval")
        );
        assert_eq!(
            wait_reason(Some("working"), second * 20, true),
            Some("timeout")
        );
        assert_eq!(wait_reason(None, second * 9, false), None);
        assert_eq!(wait_reason(None, second * 10, false), Some("quiet"));
    }
    #[test]
    fn only_owned_agents_and_allowed_paths() {
        let mut c = Control::default();
        c.children.insert(1, "one".into());
        assert!(!c.child("other", 1));
        assert!(c.child("one", 1));
        assert!(!c.child("one", 2));
        let d = tempfile::tempdir().unwrap();
        assert!(child_project(d.path(), &json!({"cwd":".."})).is_err());
        assert!(child_project(d.path(), &json!({})).is_ok());
        assert!(prompt(&json!({"prompt":"\u{1b}x"})).is_err());
    }
}

#[cfg(test)]
#[test]
fn nested_limits_and_plan_modes() {
    use crate::agents::Launch;
    let p = json!({"orchestrationMaxDepth":2,"orchestrationMaxSubagents":3});
    assert_eq!(delegation(&p, 0, 0).unwrap(), (1, true));
    assert_eq!(delegation(&p, 1, 1).unwrap(), (2, false));
    assert!(delegation(&p, 2, 2).is_err());
    assert!(delegation(&p, 1, 3).is_err());
    let mut parent = Launch::default();
    parent.profile = "plan".into();
    for id in [1, 2] {
        assert_eq!(
            Launch::child(id, &json!({}), "check".into(), &parent)
                .unwrap()
                .profile,
            "plan"
        );
        assert!(Launch::child(id, &json!({"profile":"normal"}), "check".into(), &parent).is_err());
        assert!(Launch::child(id, &json!({"profile":"auto"}), "check".into(), &parent).is_err());
    }
}

fn needs_person(line: &str) -> bool {
    let l = line.to_lowercase();
    [
        "permission",
        "trust",
        "approve",
        "authorization",
        "log in",
        "sign in",
        "select ",
        "[y/n]",
        "allow ",
        "пароль",
        "разрешить",
        "доверять",
    ]
    .iter()
    .any(|k| l.contains(k))
}
pub(crate) fn empty_composer(screen: &str) -> bool {
    let tail = screen.lines().rev().take(10).map(str::trim);
    !tail.clone().any(needs_person) && tail.into_iter().any(|s| matches!(s, "›" | "❯" | ">" | "»"))
}
fn opencode_ready(screen: &str, model: &str) -> bool {
    let Some((_, label)) = model.split_once('/') else {
        return false;
    };
    let normalize = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let Some((_, composer)) = screen.rsplit_once("Ask anything") else {
        return false;
    };
    let expected = normalize(label);
    if expected.is_empty() || screen.lines().any(needs_person) || screen.contains("(unavailable)") {
        return false;
    }
    // ConPTY may wrap the entire screen into a single logical line.
    let mut words = composer.split_whitespace();
    if !words.any(|word| matches!(word, "Build" | "Plan")) {
        return false;
    }
    let mut displayed = String::new();
    for word in words {
        displayed.push_str(&normalize(word));
        if displayed.len() >= expected.len() {
            return displayed == expected;
        }
    }
    false
}
pub fn deliver_queued(c: &mut Card, explicit: bool) -> Result<(), String> {
    let Some(s) = c.session.as_ref() else {
        return Ok(());
    };
    let Some(text) = &s.queued else { return Ok(()) };
    if !explicit
        && (s.busy()
            || s.wrote.load(std::sync::atomic::Ordering::Relaxed)
            || !s
                .term
                .lock()
                .mode()
                .contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE)
            || if c.kind == 3 && !c.options.selected_model().is_empty() {
                !opencode_ready(&s.visible_text(6000), c.options.selected_model())
            } else {
                !empty_composer(&s.visible_text(2048))
            })
    {
        return Ok(());
    }
    send_text(c, text, true)?;
    if let Some(s) = &mut c.session {
        s.queued = None;
    }
    Ok(())
}

#[test]
fn opencode_waits_for_the_requested_model_before_delivering_a_first_task() {
    for text in [
        "Ask anything…\nBuild · Big Pickle OpenCode",
        "Ask anything…\nBuild · Fixture (unavailable)",
        "Ask anything…\nBuild · Fixture-mini Offline test",
        "Ask anything…\nBuild · Big Pickle Fixture",
        "Build · Fixture\nAsk anything…\nPlan · Big Pickle",
        "Build · Fixture",
        "permission required\nAsk anything…\nBuild · Fixture",
    ] {
        assert!(!opencode_ready(text, "localcheck/fixture"));
    }
    assert!(opencode_ready(
        "Ask anything…\nBuild · Fixture Offline test",
        "localcheck/fixture"
    ));
    assert!(opencode_ready(
        "Ask anything…\nPlan · GPT 5.4 Provider",
        "provider/gpt-5.4"
    ));
    assert!(!opencode_ready(
        "Ask anything…\nPlan · GPT 5.4 Provider",
        "provider/gpt-5"
    ));
}
#[test]
fn readiness_and_agent_profiles() {
    assert!(codex_review(
        "Hooks need review\n› Continue without trusting"
    ));
    assert!(codex_review(
        "6 hooks need review before they can run.\nt trust all · enter review · esc close"
    ));
    assert!(!codex_review("OpenAI Codex\n› Implement a feature"));
    use crate::agents::{KINDS, Launch};
    let mut parent = Launch::for_kind(1, &json!({}));
    parent.profile = "normal".into();
    for &k in &KINDS {
        let c = Launch::child(k, &json!({}), String::new(), &parent).unwrap();
        assert_eq!(c.profile, "normal");
        assert!(c.initial.is_none());
        assert!(Launch::child(k, &json!({"profile":"yolo"}), "test".into(), &parent).is_err());
    }
    assert!(empty_composer("workspace\n› \npress ?"));
    for s in [
        "Trust this folder?\n›",
        "❯ user draft",
        "Permission required\n>",
        "Password:",
        "> Allow",
    ] {
        assert!(!empty_composer(s));
    }
}

impl Control {
    pub fn own(&mut self, id: u64, owner: String) {
        self.children.insert(id, owner);
    }
}
impl Canvas {
    pub fn restore_parent(
        &self,
        parent_id: u64,
        child: &Card,
    ) -> Result<(String, String, u8, bool), String> {
        let parent = self
            .w
            .cards
            .iter()
            .find(|c| c.id == parent_id)
            .ok_or("Нет родительской карточки")?;
        let source = bridge(parent)
            .filter(|b| {
                b.allows("spawn_agent")
                    && parent.options.orchestrator
                    && self.w.prefs["agentControlEnabled"] == true
            })
            .ok_or("Оркестратор не запущен")?;
        if child.target.as_ref().is_some_and(|t| {
            !t.allow_agents
                || !t.matches_profile(&self.w.targets)
                || !t.host_path(&child.dir)
                || child.options.profile != "normal"
                || child.restart.controller
        }) || !agents::KINDS.contains(&child.kind)
            || child.dir.to_str().is_none()
            || !agents::child_profiles(child.kind, &parent.options.profile)
                .any(|p| p == child.options.profile)
            || child.restart.controller && !bridge::supports(child.kind)
        {
            return Err("Проверьте режим и среду запуска".into());
        }
        child_project(&parent.dir, &json!({"cwd":child.dir}))?;
        let (root, depth) = parent
            .options
            .lineage
            .clone()
            .unwrap_or_else(|| (source.owner.clone(), 0));
        let live = self
            .w
            .cards
            .iter()
            .filter(|c| {
                c.options
                    .lineage
                    .as_ref()
                    .is_some_and(|(id, _)| *id == root)
                    && (c.preparing.is_some() || c.session.as_ref().is_some_and(|s| !s.closed()))
            })
            .count();
        let (level, more) = delegation(&self.w.prefs, depth, live)?;
        Ok((source.owner.clone(), root, level, more))
    }
}

#[test]
fn regression_delegation_is_limited_to_approved_profile_provider_and_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = root.join("Архив 1");
    std::fs::create_dir(&project).unwrap();
    let cwd = project.display().to_string().replace('\\', "/");
    let mut profile:crate::container::Target=serde_json::from_value(json!({"id":"local-test","engine":"podman","kind":1,"name":"existing","workdir":"/box","cwd":cwd})).unwrap();
    let req = json!({"target":"local-test"});
    let pick = |t: &crate::container::Target, v: &Value, r: &Path| {
        delegated_target(std::slice::from_ref(t), v, r)
    };
    assert!(pick(&profile, &req, root).is_err());
    profile.allow_agents = true;
    assert_eq!(pick(&profile, &req, root).unwrap().unwrap().kind, 1);
    assert!(
        pick(
            &profile,
            &json!({"target":"local-test","provider":"claude"}),
            root
        )
        .is_err()
    );
    assert!(pick(&profile, &json!({"target":"local-test","cwd":root}), root).is_err());
    assert!(
        pick(
            &profile,
            &json!({"target":"local-test","cwd":cwd,"provider":"codex"}),
            root
        )
        .is_ok()
    );
    assert!(pick(&profile, &req, tempfile::tempdir().unwrap().path()).is_err());
    assert!(pick(&profile, &json!({"target":"other"}), root).is_err());
    assert!(pick(&profile, &json!({}), root).unwrap().is_none());
}
