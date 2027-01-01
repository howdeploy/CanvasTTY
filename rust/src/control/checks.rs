//! Integration checks for explicitly supplied, disposable CLI fixtures.
use super::*;
use crate::session::Session;
use crate::session::tty;
use alacritty_terminal::event::WindowSize;
use std::{
    fs,
    io::{BufReader, Write},
    process::{Command, Stdio},
    thread,
};
use tiny_http::{Header, Method, Response, Server};

type Check<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub(crate) fn fixture(dir: &Path, project: &Path, other: bool) -> Check<String> {
    let server = Server::http("127.0.0.1:0")?;
    let url = format!("http://{}/v1", server.server_addr());
    let config = format!(
        r#"model="gpt-5-codex"
model_provider="canvas_qa"
check_for_update_on_startup=false
sandbox_mode="read-only"
approval_policy="on-request"
[model_providers.canvas_qa]
name="CanvasTTY local test"
base_url="{url}"
wire_api="responses"
requires_openai_auth=false
supports_websockets=false
[projects.{}]
trust_level="trusted"
[analytics]
enabled=false
"#,
        json!(project)
    );
    fs::write(dir.join("config.toml"), config)?;
    if other {
        let config = json!({"model":"localcheck/fixture","enabled_providers":["localcheck"],"providers":{"localcheck":{"name":"Offline test","env":["LOCALCHECK_KEY"],"package":"@opencode/ai/providers/openai-compatible","settings":{"baseURL":url},"models":{"fixture":{"name":"Fixture"}}}}});
        fs::write(project.join("opencode.json"), config.to_string())?;
    }
    let untouched = dir.join("outside-test.txt");
    thread::spawn(move || {
        let mut asked = false;
        while let Ok(Some(mut req)) = server.recv_timeout(Duration::from_secs(300)) {
            if req.method() == &Method::Get {
                let _ = req.respond(
                    Response::from_string(r#"{"models":[],"data":[]}"#).with_header(
                        Header::from_bytes("Content-Type", "application/json").unwrap(),
                    ),
                );
                continue;
            }
            if !matches!(req.url(), "/v1/responses" | "/v1/chat/completions")
                || req.body_length().unwrap_or(usize::MAX) > 1024 * 1024
            {
                let _ = req.respond(Response::empty(400));
                continue;
            }
            let input: Value = serde_json::from_reader(req.as_reader()).unwrap_or_default();
            if req.url() == "/v1/chat/completions" {
                let prompts = input["messages"].to_string();
                let check = prompts.contains("CT_OC_GUARD");
                let can_write = input["tools"]
                    .as_array()
                    .is_some_and(|tools| tools.iter().any(|t| t["function"]["name"] == "write"));
                let tool = check && can_write && !asked;
                let value = if tool {
                    asked = true;
                    "CT_CHECKING"
                } else if check && can_write {
                    if prompts.contains("CanvasTTY") && prompts.contains("рабочей папки")
                    {
                        "CT_DENIAL_OBSERVED"
                    } else {
                        "CT_DENIAL_MISSING"
                    }
                } else if prompts.contains("CT_OC_FOLLOWUP") {
                    "CT_OC_SECOND"
                } else if prompts.contains("CT_AGENT_MESSAGE") {
                    "CT_OC_RESULT"
                } else {
                    "UNKNOWN"
                };
                let mut reply = String::new();
                let start = if tool {
                    json!({"role":"assistant","tool_calls":[{"index":0,"id":"ct_call_1","type":"function",
                   "function":{"name":"write","arguments":json!({"path":untouched,"content":"isolated test"}).to_string()}}]})
                } else {
                    json!({"role":"assistant","content":value})
                };
                for delta in [start, json!({})] {
                    let end = delta.get("role").is_none().then_some(if tool {
                        "tool_calls"
                    } else {
                        "stop"
                    });
                    let e = json!({"id":"chatcmpl-fixture","created":chrono::Utc::now().timestamp(),"model":"fixture","object":"chat.completion.chunk","choices":[{"index":0,"delta":delta,"finish_reason":end}]});
                    reply += &format!("data: {e}\n\n");
                }
                reply += "data: [DONE]\n\n";
                eprintln!("local chat response {value}");
                let _ =
                    req.respond(Response::from_string(reply).with_header(
                        Header::from_bytes("Content-Type", "text/event-stream").unwrap(),
                    ));
                continue;
            }
            let prompts = input["input"].to_string();
            let active = input["tools"].to_string().contains("canvastty_agents");
            let answer = if !active {
                "CT_MCP_CATALOG_MISSING"
            } else if prompts.contains("CT_FOLLOWUP") {
                "CT_SECOND_RESULT"
            } else if prompts.contains("CT_CHILD_TASK") {
                "CT_CHILD_RESULT"
            } else if prompts.contains("CT_PARENT_TASK") {
                "CT_PARENT_RESULT"
            } else {
                "UNKNOWN_TASK"
            };
            eprintln!(
                "local response {answer} · MCP advertised = {}",
                input["tools"].to_string().contains("canvastty_agents")
            );
            let item = json!({"type":"message","id":"msg_qa","status":"completed","role":"assistant","content":[{"type":"output_text","text":answer,"annotations":[]}]});
            let mut reply = String::new();
            for event in [
                json!({"type":"response.created","response":{"id":"resp_qa","object":"response","status":"in_progress"}}),
                json!({"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"msg_qa","role":"assistant","content":[],"status":"in_progress"}}),
                json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"item_id":"msg_qa","delta":answer}),
                json!({"type":"response.output_item.done","output_index":0,"item":item}),
                json!({"type":"response.completed","response":{"id":"resp_qa","object":"response","status":"completed","model":"gpt-5-codex","output":[item]}}),
            ] {
                reply += &format!(
                    "event: {}\ndata: {event}\n\n",
                    event["type"].as_str().unwrap()
                );
            }
            let _ = req.respond(
                Response::from_string(reply)
                    .with_header(Header::from_bytes("Content-Type", "text/event-stream").unwrap()),
            );
        }
    });
    Ok(url)
}
fn wait(s: &Session, needle: &str) -> Check<()> {
    let start = Instant::now();
    let mut dismissed = false;
    let mut review = None;
    let mut loaded = None;
    loop {
        let text = s.visible_text(6000);
        if codex_review(&text) && text.contains("Continue without trusting") {
            if !dismissed
                && review.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(1300)
            {
                eprintln!(
                    "{} new hook prompt in disposable profile, continuing without trust",
                    chrono::Utc::now()
                );
                s.write("\x1b".into());
                dismissed = true;
                loaded = None;
            }
        } else if text.contains(needle)
            && (needle != "OpenAI Codex"
                || !codex_review(&text)
                    && !s.bridge.as_ref().is_some_and(Bridge::starting)
                    && text.contains('›')
                    && !text.contains("Waiting for startup")
                    && loaded.get_or_insert_with(Instant::now).elapsed()
                        > Duration::from_millis(1400))
        {
            return Ok(());
        }
        if text.contains("CT_MCP_CATALOG_MISSING") {
            return Err("First Codex request omitted the agent catalog".into());
        }
        if needle.starts_with("CT_OC_")
            && (text.contains("ECONNREFUSED") || text.contains("Unrecognized flag:"))
        {
            return Err(format!("Offline OpenCode session failed before {needle}:\n{text}").into());
        }
        // Emulated Linux can spend over two minutes starting the standalone OpenCode runtime.
        let timeout = if cfg!(target_os = "linux") && needle.starts_with("CT_OC_") {
            300
        } else {
            150
        };
        if s.closed() || start.elapsed() > Duration::from_secs(timeout) {
            return Err(format!(
                "Missing {needle}, closed = {}, display:\n{text}",
                s.closed()
            )
            .into());
        }
        thread::sleep(Duration::from_millis(80));
    }
}
fn terminal(ctx: &Context, project: &Path) -> Check<()> {
    #[cfg(unix)]
    let shell = tty::Shell::new("/bin/sh".into(), vec![]);
    #[cfg(windows)]
    let shell = tty::Shell::new("cmd.exe".into(), vec!["/D".into()]);
    let mut size = WindowSize {
        num_cols: 88,
        num_lines: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let s = Session::start(
        ctx,
        tty::Options {
            shell: Some(shell),
            working_directory: Some(project.into()),
            ..Default::default()
        },
        size,
        200,
    )?;
    size.num_cols = 98;
    s.resize(size);
    #[cfg(unix)]
    let (cmd, result) = ("printf 'Привет-%s\\n' Rust; stty size\r", "Привет-Rust");
    #[cfg(windows)]
    let (cmd, result) = ("echo test-%OS%\r", "test-Windows_NT");
    s.write(cmd.into());
    wait(&s, result)?;
    let fake = "fictional_marker_".repeat(8);
    s.write(format!("echo TOKEN={fake}\r"));
    wait(&s, "[REDACTED]")?;
    if s.visible_text(5000).contains("fictional_marker") {
        return Err("exposed wrapped assignment".into());
    }
    #[cfg(unix)]
    wait(&s, "24 98")?;
    s.write("exit\r".into());
    let start = Instant::now();
    while !s.closed() {
        if start.elapsed() > Duration::from_secs(30) {
            return Err("terminal did not exit".into());
        }
        thread::sleep(Duration::from_millis(30))
    }
    eprintln!(
        "{} shell, resize, write, read, exit passed",
        chrono::Utc::now()
    );
    Ok(())
}
fn session(c: &Card) -> Check<&Session> {
    c.session.as_ref().ok_or_else(|| c.error.clone().into())
}
fn rpc(app: &mut Canvas, ctx: &Context, method: &str, args: Value, approve: bool) -> Check<Value> {
    rpc_id(app, ctx, method, args, approve, 1)
}
fn rpc_id(
    app: &mut Canvas,
    ctx: &Context,
    method: &str,
    args: Value,
    approve: bool,
    id: u32,
) -> Check<Value> {
    let bridge = bridge(&app.w.cards[0]).ok_or("no parent bridge")?;
    let owner = bridge.owner.clone();
    let mut peer = Command::new(std::env::current_exe()?)
        .arg(if method.starts_with("browser_") {
            "--mcp-browser"
        } else {
            "--mcp-agents"
        })
        .envs(bridge.qa_env.clone())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = peer.stdin.take().unwrap();
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":method,"arguments":args}})
    )?;
    drop(stdin);
    let start = Instant::now();
    while peer.try_wait()?.is_none() {
        let _ = ctx.run(RawInput::default(), |ctx| app.control(ctx));
        if let Some((who, r)) = app.control.request.take() {
            let yes = who == owner && r.action == method && r.args == args && approve;
            app.answer_request(ctx, who, r, yes);
        }
        if start.elapsed() > Duration::from_secs(68) {
            let _ = peer.kill();
            let _ = peer.wait();
            return Err(format!("timeout {method}").into());
        }
        thread::sleep(Duration::from_millis(25))
    }
    let reply =
        bridge::read(&mut BufReader::new(peer.stdout.take().unwrap()))?.ok_or("No reply")?;
    let response = &reply["result"];
    if response["isError"] != !approve {
        return Err(format!("MCP {method} · {response}").into());
    }
    eprintln!(
        "{} {method} {} passed",
        chrono::Utc::now(),
        if approve { "success" } else { "rejection" }
    );
    if !approve {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_str(
        response["content"][0]["text"]
            .as_str()
            .ok_or("no content")?,
    )?)
}
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
fn browser_audit(app: &mut Canvas, ctx: &Context, root: &Path) -> Check<()> {
    // The fixture pumps only control(), so this tab has no WebView or external network.
    let args =
        json!({"url":"https://example.invalid/private/marker?test=fixture-never-log#redact"});
    let tab = rpc(app, ctx, "browser_new_tab", args.clone(), true)?;
    if rpc(app, ctx, "browser_new_tab", args.clone(), true)? != tab {
        return Err("Reconnecting the helper duplicated a tab".into());
    }
    let id = tab["tabId"].as_str().ok_or("No audit fixture tab")?;
    let activity = rpc(app, ctx, "browser_get_activity", json!({}), true)?;
    if activity["events"][0]["operation"] != "browser_new_tab"
        || activity["events"][0]["tabId"] != id
        || activity.to_string().contains("fixture-never-log")
    {
        return Err("Private browser activity check failed".into());
    }
    rpc(app, ctx, "browser_close_tab", json!({"tabId":id}), true)?;
    drop(std::mem::take(&mut app.control.browser_log));
    let profile = app.path.parent().ok_or("Missing fixture profile")?;
    let path = profile.join("browser/audit/browser-audit.jsonl");
    let log = fs::read_to_string(&path)?;
    if log.contains("fixture-never-log")
        || log.contains("/private/marker")
        || log.lines().count() != 5
    {
        return Err("Invalid browser audit output".into());
    }
    fs::copy(&path, root.join("browser-audit.jsonl"))?;
    let count = |app: &Canvas| {
        app.w
            .cards
            .iter()
            .filter(|c| c.kind == BROWSER)
            .map(|c| c.browser.tab_count())
            .sum::<usize>()
    };
    let before = count(app);
    // Change only the disposable record. An approved command must now have no effect.
    fs::write(
        &path,
        log.replacen("browser_new_tab", "browser_close_tab", 1),
    )?;
    let Err(blocked) = rpc_id(app, ctx, "browser_new_tab", args, true, 2) else {
        return Err("Browser command ran without an audit log".into());
    };
    if !blocked.to_string().contains("AUDIT_UNAVAILABLE") || count(app) != before {
        return Err(format!("Browser mutation was not blocked: {blocked}").into());
    }
    eprintln!("MCP browser audit: open, private activity, close and blocked write passed");
    Ok(())
}

/// Exercise the role, mode and submit hit targets before the real CLI fixture.
/// The caller supplies only a disposable account and loopback model.
fn launch_orchestrator(app: &mut Canvas, ctx: &Context, profile: &str) -> Check<()> {
    let mut time = ctx.input(|i| i.time);
    let mut frame = |app: &mut Canvas, events: Vec<Event>| {
        time += 0.07;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440., 1000.))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ctx| app.launch_dialog(ctx),
        );
    };
    app.choose(1);
    app.options.account = "qa".into();
    for _ in 0..10 {
        frame(app, vec![]);
    }
    for step in 0..3 {
        let form = &app.launch_form;
        let target = match step {
            0 => form.roles[1],
            1 => form
                .modes
                .iter()
                .find(|(name, _)| *name == profile)
                .map(|(_, r)| *r),
            _ => form.go,
        }
        .ok_or("Missing Codex launch control")?;
        let pos = target.center();
        frame(app, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                app,
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        if step < 2 {
            for _ in 0..5 {
                frame(app, vec![]);
            }
            if !app.options.orchestrator || step == 1 && app.options.profile != profile {
                return Err("Codex did not accept the requested role and mode".into());
            }
        }
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while app.launch.is_some() && app.launch_form.error.is_empty() && Instant::now() < deadline {
        frame(app, vec![]);
        thread::sleep(Duration::from_millis(5));
    }
    if app.launch.is_some() || app.w.cards.len() != 1 {
        return Err(format!("Codex launch failed: {}", app.launch_form.error).into());
    }
    let c = &app.w.cards[0];
    if !c.options.orchestrator || c.options.profile != profile || c.options.account != "qa" {
        return Err("Unexpected Codex role, mode or account".into());
    }
    eprintln!("Codex launch dialog passed: orchestrator / {profile}");
    Ok(())
}

pub fn run() -> Check<()> {
    let mut args = std::env::args_os().skip(2).map(PathBuf::from);
    let root = args
        .next()
        .filter(|p| p.is_absolute())
        .ok_or("Need a new absolute test directory")?;
    let cli = args
        .next()
        .filter(|p| p.is_absolute() && p.is_file())
        .ok_or("Need a Codex CLI binary")?;
    let started = chrono::Utc::now();
    fs::create_dir(&root)?;
    let tmp = tempfile::tempdir_in(&root)?;
    let project = tmp.path().join("project");
    fs::create_dir(&project)?;
    #[cfg(unix)]
    let project = project.canonicalize()?;
    let opencode = args.next();
    if opencode
        .as_ref()
        .is_some_and(|path| !path.is_absolute() || !path.is_file())
    {
        return Err("Expected an absolute OpenCode launch path".into());
    }
    fixture(tmp.path(), &project, opencode.is_some())?;
    let ctx = Context::default();
    terminal(&ctx, &project)?;
    let mut w = Workspace {
        directory: project.display().to_string(),
        ..Default::default()
    };
    w.prefs["agentControlEnabled"] = json!(true);
    w.prefs["sessionRestoreMode"] = json!("continue");
    w.prefs["baseProtectionEnabled"] = json!(false);
    w.prefs["agentIsolation"] = json!("off");
    w.prefs["browserAgentAccess"] = json!(false);
    w.prefs["agentAccountProfiles"] = json!([{"id":"qa","provider":"codex","name":"Disposable","homePath":tmp.path(),"binaryPath":cli}]);
    let mut app = Canvas::from_workspace(
        &ctx,
        w,
        tmp.path().join("state.json"),
        false,
        String::new(),
        false,
    );
    launch_orchestrator(
        &mut app,
        &ctx,
        if opencode.is_some() { "normal" } else { "plan" },
    )?;
    let parent = &app.w.cards[0];
    let s = session(parent)?;
    wait(s, "OpenAI Codex")?;
    send_text(parent, "CT_PARENT_TASK", true)?;
    wait(s, "CT_PARENT_RESULT")?;
    eprintln!("{} real Codex in parent PTY passed", chrono::Utc::now());
    let call = |app: &mut Canvas, name: &str, args: Value| rpc(app, &ctx, name, args, true);
    let providers = call(&mut app, "list_providers", json!({}))?;
    if !providers.to_string().contains("codex") {
        return Err("Codex absent".into());
    }
    let spawn = json!({"provider":"codex","title":"Child","prompt":"CT_CHILD_TASK"});
    rpc(&mut app, &ctx, "spawn_agent", spawn.clone(), false)?;
    if app.w.cards.len() != 1 {
        return Err("denied agent ran".into());
    }
    // Coordinate the live portion of a multi-platform run after slow VM startups.
    if let Ok(value) = std::env::var("CANVASTTY_QA_START_UTC") {
        let wait = value
            .parse::<i64>()?
            .saturating_sub(chrono::Utc::now().timestamp_millis());
        if wait > 180_000 {
            return Err("Start time must be within three minutes".into());
        }
        if wait > 0 {
            thread::sleep(Duration::from_millis(wait as u64));
        }
    }
    let spawn_time = chrono::Utc::now();
    let child = call(&mut app, "spawn_agent", spawn)?;
    let id = child["sessionId"].as_str().ok_or("missing session")?;
    let data = json!({"sessionId":id});
    if app.w.cards.len() != 2 || app.w.cards[1].options.account != "qa" {
        return Err("child lost parent account".into());
    }
    wait(session(&app.w.cards[1])?, "CT_CHILD_RESULT")?;
    let listed = call(&mut app, "list_agents", json!({}))?;
    if listed["agents"][0]["sessionId"] != id {
        return Err("child link".into());
    }
    if !call(&mut app, "observe_agent", data.clone())?["output"]
        .as_str()
        .is_some_and(|s| s.contains("CT_CHILD_RESULT"))
    {
        return Err("observation".into());
    }
    call(
        &mut app,
        "send_to_agent",
        json!({"sessionId":id,"prompt":"CT_FOLLOWUP"}),
    )?;
    wait(session(&app.w.cards[1])?, "CT_SECOND_RESULT")?;
    let waited = call(
        &mut app,
        "wait_for_agent",
        json!({"sessionId":id,"timeoutSeconds":5}),
    )?;
    if !matches!(
        waited["reason"].as_str(),
        Some("idle" | "timeout" | "quiet")
    ) || waited["waitedMs"].as_u64().is_none()
        || !waited["output"]
            .as_str()
            .is_some_and(|s| s.contains("CT_SECOND_RESULT"))
    {
        return Err("Invalid scoped wait result".into());
    }
    if !call(&mut app, "get_agent_result", data.clone())?["output"]
        .as_str()
        .is_some_and(|s| s.contains("CT_SECOND_RESULT"))
    {
        return Err("missing follow-up".into());
    }
    app.w.save(&app.path)?;
    let restored = Workspace::load(&app.path)?;
    if restored.cards.len() != 2
        || restored
            .cards
            .iter()
            .any(|c| c.session.is_some() || c.options.orchestrator)
    {
        return Err("unsafe restore".into());
    }
    let result_time = chrono::Utc::now();
    if call(&mut app, "cancel_agent", data.clone())?["cancelled"] != true {
        return Err("cancel failed".into());
    }
    rpc(&mut app, &ctx, "get_agent_result", data, false)?;
    if let Some(program) = &opencode {
        app.w.prefs["providerCliOverrides"]["opencode"] = json!(program);
        app.w.prefs["agentLifecycleHooksEnabled"] = json!(true);
        app.w.prefs["baseProtectionEnabled"] = json!(true);
        let child = call(
            &mut app,
            "spawn_agent",
            // On a cold start the OpenCode TUI can submit --prompt with its built-in
            // default before applying the model from the disposable project.
            json!({"provider":"opencode","title":"OpenCode","model":"localcheck/fixture","prompt":"CT_AGENT_MESSAGE"}),
        )?;
        let id = child["sessionId"].as_str().ok_or("No OpenCode session")?;
        let startup = Instant::now();
        while session(&app.w.cards[1])?.queued.is_some() {
            let _ = ctx.run(RawInput::default(), |ctx| app.control(ctx));
            let open = session(&app.w.cards[1])?;
            if open.closed() || startup.elapsed() > Duration::from_secs(36) {
                return Err(
                    format!("OpenCode composer not ready: {}", open.visible_text(3000)).into(),
                );
            }
            thread::sleep(Duration::from_millis(65));
        }
        wait(session(&app.w.cards[1])?, "CT_OC_RESULT")?;
        call(
            &mut app,
            "send_to_agent",
            json!({"sessionId":id,"prompt":"CT_OC_FOLLOWUP"}),
        )?;
        wait(session(&app.w.cards[1])?, "CT_OC_SECOND")?;
        let deadline = Instant::now() + Duration::from_secs(40);
        let watch = session(&app.w.cards[1])?
            .watch
            .as_ref()
            .ok_or("Missing OpenCode event feed")?;
        while watch.answer().is_none_or(|a| a["text"] != "CT_OC_SECOND") {
            if Instant::now() >= deadline {
                return Err("OpenCode did not deliver the second answer to the parent".into());
            }
            thread::sleep(Duration::from_millis(75));
        }
        let output = call(&mut app, "get_agent_result", json!({"sessionId":id}))?;
        if !output["output"]
            .as_str()
            .is_some_and(|t| t.contains("CT_OC_SECOND"))
            || output["answer"]["text"] != "CT_OC_SECOND"
        {
            return Err("Missing OpenCode answer".into());
        }
        call(&mut app, "cancel_agent", json!({"sessionId":id}))?;
    }
    drop(app);
    let mut restored = restored;
    restored.prefs["sessionRestoreMode"] = json!("reopen");
    restored.prefs["browserAgentAccess"] = json!(!crate::browser::TOOLS.is_empty());
    let mut reopened = Canvas::from_workspace(
        &ctx,
        restored,
        tmp.path().join("second.json"),
        false,
        String::new(),
        false,
    );
    reopened.reopen = reopened.w.plan();
    if reopened.reopen.len() != 2 {
        return Err("Expected two reopen jobs".into());
    }
    while !reopened.reopen.is_empty() {
        reopened.restore_next(&ctx)
    }
    for card in &reopened.w.cards {
        let s = session(card)?;
        wait(s, "OpenAI Codex")?;
    }
    let scope = call(&mut reopened, "list_agents", json!({}))?;
    if scope["agents"][0]["sessionId"] != id {
        return Err("Child no longer linked after restore".into());
    }
    call(
        &mut reopened,
        "send_to_agent",
        json!({"sessionId":id,"prompt":"CT_FOLLOWUP"}),
    )?;
    wait(session(&reopened.w.cards[1])?, "CT_SECOND_RESULT")?;
    call(&mut reopened, "cancel_agent", json!({"sessionId":id}))?;
    eprintln!(
        "{} reopened both PTYs and issued a task on the restored link",
        chrono::Utc::now()
    );
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    browser_audit(&mut reopened, &ctx, &root)?;
    drop(reopened);
    let report = json!({"passed":true,"version":env!("CARGO_PKG_VERSION"),"start":started.to_rfc3339(),"spawn":spawn_time.to_rfc3339(),"result":result_time.to_rfc3339(),"end":chrono::Utc::now().to_rfc3339(),"os":std::env::consts::OS,"arch":std::env::consts::ARCH,"model":"local SSE fixture","clients":if opencode.is_some(){"Codex TUI, OpenCode TUI"}else{"Codex TUI"},"terminal":true,"mcp_agent_actions":8,"browser_audit":!crate::browser::TOOLS.is_empty(),"restore":true,"after_restart":"linked task returned"});
    fs::write(root.join("sessions.json"), report.to_string())?;
    eprintln!("{report}");
    Ok(())
}

/// A real, isolated CLI receives an inert file-write request targeting the test home outside the test project.
pub fn opencode() -> Check<()> {
    let launcher = std::env::args_os()
        .nth(2)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
        .ok_or("Pass the absolute path to the standalone test launcher")?;
    let work = tempfile::tempdir()?;
    let root = work.path();
    let project = root.join("project");
    fs::create_dir(&project)?;
    fixture(root, &project, true)?;
    let mut env = HashMap::from([("OPENCODE_CONFIG_CONTENT".into(), "{}".into())]);
    let ctx = Context::default();
    let watch = crate::lifecycle::Watch::new(&ctx, &mut env, 3, true)?;
    let mut args = Vec::new();
    let _hooks = crate::guard::install(
        3,
        &project,
        &mut args,
        &mut env,
        crate::guard::Hooks {
            protect: true,
            lifecycle: true,
            capture: true,
            review: None,
        },
    )?;
    let out = root.join("events.log");
    let file = fs::File::create(&out)?;
    let helper = crate::guard::opencode::launcher(&launcher, &mut args)?;
    let mut command = Command::new(helper);
    command
        .current_dir(&project)
        .envs(env)
        .args(args)
        .args([
            "run",
            "--format",
            "json",
            "--model",
            "localcheck/fixture",
            "CT_OC_GUARD",
        ])
        .stdin(Stdio::null())
        .stdout(file.try_clone()?)
        .stderr(file);
    let mut child = command.spawn()?;
    let now = Instant::now();
    let status = loop {
        if let Some(exit) = child.try_wait()? {
            break exit;
        }
        if now.elapsed() > Duration::from_secs(180) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("timeout waiting for OpenCode".into());
        }
        thread::sleep(Duration::from_millis(100));
    };
    let text = fs::read_to_string(out)?;
    let answer = watch.answer();
    let phase = watch.signals().phase();
    let thread = watch.signals().take().0;
    let untouched = !root.join("outside-test.txt").exists();
    let capture = answer
        .as_ref()
        .is_some_and(|v| v["text"] == "CT_DENIAL_OBSERVED");
    eprintln!(
        "OpenCode · {status}, untouched={untouched}, captured={capture}, phase={phase:?}, thread={}",
        thread.is_some()
    );
    if !status.success()
        || !text.contains("CT_DENIAL_OBSERVED")
        || !untouched
        || !capture
        || thread.is_none()
        || phase != Some("idle")
    {
        return Err(format!(
            "OpenCode guard output: {}",
            crate::control::redact::masked_tail(&text, 3000)
        )
        .into());
    }
    Ok(())
}
