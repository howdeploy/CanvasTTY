//! Rust callbacks for OpenCode's SDK and the Pi and OMP extension APIs.
use js_sys::{Array, Function, JSON, Object, Promise, Reflect};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, future_to_promise};
#[wasm_bindgen(module = "node:child_process")]
extern "C" {
    #[wasm_bindgen(catch,js_name=execFileSync)]
    fn send_event(file: &str, args: &Array, options: &JsValue) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch,js_name=execFile)]
    fn exec_file(
        file: &str,
        args: &Array,
        options: &JsValue,
        callback: &Function,
    ) -> Result<JsValue, JsValue>;
}
type Answer = Result<JsValue, JsValue>;
fn get(v: &JsValue, key: &str) -> JsValue {
    Reflect::get(v, &key.into()).unwrap_or(JsValue::UNDEFINED)
}
fn set(v: &JsValue, key: &str, value: &JsValue) -> Result<(), JsValue> {
    if Reflect::set(v, &key.into(), value)? {
        Ok(())
    } else {
        Err("Cannot set hook parameter".into())
    }
}
fn object(pairs: &[(&str, JsValue)]) -> JsValue {
    let v = Object::new();
    for (k, x) in pairs {
        let _ = set(&v, k, x);
    }
    v.into()
}
fn call(v: &JsValue, key: &str, arg: &JsValue) -> Answer {
    get(v, key)
        .dyn_into::<Function>()
        .map_err(|_| JsValue::from_str(key))?
        .call1(v, arg)
}
fn string(v: &JsValue, key: &str) -> Option<String> {
    get(v, key)
        .as_string()
        .filter(|s| !s.is_empty() && s.len() <= 400)
}
fn config() -> Answer {
    let raw = get(
        &get(&get(&js_sys::global(), "process"), "env"),
        "CANVASTTY_CLI_HOOKS",
    );
    JSON::parse(&raw.as_string().ok_or("Missing CanvasTTY launch settings")?)
}
async fn invoke(cfg: &JsValue, args: &Array, body: JsValue) -> Answer {
    let raw = JSON::stringify(&body)?;
    if raw.length() > 2 * 1024 * 1024 {
        return Err("Tool input too large".into());
    }
    let bin = get(cfg, "app")
        .as_string()
        .ok_or("Invalid CanvasTTY helper")?;
    let options = object(&[
        ("timeout", get(cfg, "timeout")),
        ("maxBuffer", 32768u32.into()),
        ("windowsHide", true.into()),
        ("encoding", "utf8".into()),
    ]);
    let output = JsFuture::from(Promise::new(&mut |resolve, reject| {
        let response = Closure::once_into_js(move |error: JsValue, stdout: JsValue| {
            let _ = resolve.call1(
                &JsValue::UNDEFINED,
                &if error.is_null() || error.is_undefined() {
                    stdout
                } else {
                    JsValue::UNDEFINED
                },
            );
        });
        let launch = || -> Answer {
            let child = exec_file(&bin, args, &options, response.unchecked_ref())?;
            let stdin = get(&child, "stdin");
            get(&stdin, "once")
                .dyn_into::<Function>()?
                .call2(&stdin, &"error".into(), &reject)?;
            call(&stdin, "end", &raw)
        };
        if let Err(err) = launch() {
            let _ = reject.call1(&JsValue::UNDEFINED, &err);
        }
    }))
    .await?;
    let text = output
        .as_string()
        .ok_or("CanvasTTY helper did not respond")?;
    if text.trim().is_empty() {
        Ok(JsValue::NULL)
    } else {
        JSON::parse(&text)
    }
}

fn rewrite(args: &JsValue, keys: &[(&str, &str)]) -> JsValue {
    let out = Object::new();
    for (src, dst) in keys {
        let mut value = get(args, src);
        if value.is_undefined() {
            value = get(args, dst)
        }
        if if *dst == "replace_all" {
            value.as_bool().is_some()
        } else {
            value.is_string()
        } {
            let _ = set(&out, dst, &value);
        }
    }
    out.into()
}
const EDIT: &[(&str, &str)] = &[
    ("oldString", "old_string"),
    ("newString", "new_string"),
    ("replaceAll", "replace_all"),
];
fn tool(name: &str, args: JsValue) -> Option<JsValue> {
    let (kind, input) = match name {
        "bash" | "shell" => (
            "bash",
            rewrite(&args, &[("command", "command"), ("workdir", "workdir")]),
        ),
        "write" | "edit" | "multiedit" => {
            let input = rewrite(&args, &[("path", "file_path"), ("filePath", "file_path")]);
            let kind = match name {
                "write" => {
                    let _ = set(&input, "content", &get(&args, "content"));
                    "Write"
                }
                "edit" => {
                    let replaced = rewrite(&args, EDIT);
                    for &(_, dst) in EDIT {
                        let _ = set(&input, dst, &get(&replaced, dst));
                    }
                    "Edit"
                }
                _ => {
                    let values = get(&args, "edits");
                    let edits = Array::new();
                    if Array::is_array(&values) {
                        for v in values
                            .unchecked_into::<Array>()
                            .iter()
                            .filter(JsValue::is_object)
                        {
                            edits.push(&rewrite(&v, EDIT));
                        }
                    }
                    let _ = set(&input, "edits", &edits);
                    "MultiEdit"
                }
            };
            (kind, input)
        }
        "patch" | "apply_patch" => ("apply_patch", rewrite(&args, &[("patchText", "patch")])),
        _ => return None,
    };
    Some(object(&[("tool_name", kind.into()), ("tool_input", input)]))
}
async fn read_answer(client: JsValue, session: String) -> Option<String> {
    let sdk = get(&client, "session");
    let current = object(&[("sessionID", session.as_str().into())]);
    let prior = object(&[("path", object(&[("id", session.into())]))]);
    for args in [current, prior] {
        let Ok(response) = call(&sdk, "messages", &args) else {
            continue;
        };
        let Ok(response) = JsFuture::from(Promise::resolve(&response)).await else {
            continue;
        };
        let rows = if Array::is_array(&response) {
            response
        } else {
            get(&response, "data")
        };
        if !Array::is_array(&rows) {
            continue;
        }
        let rows = rows.unchecked_into::<Array>();
        for i in (0..rows.length()).rev() {
            let msg = rows.get(i);
            if get(&get(&msg, "info"), "role") != "assistant" {
                continue;
            }
            let parts = get(&msg, "parts");
            if !Array::is_array(&parts) {
                continue;
            }
            let mut answer = String::new();
            for v in parts.unchecked_into::<Array>().iter() {
                if get(&v, "type") == "text"
                    && get(&v, "synthetic") != true
                    && get(&v, "ignored") != true
                    && let Some(piece) = get(&v, "text").as_string()
                {
                    if !answer.is_empty() {
                        answer.push('\n')
                    }
                    answer.push_str(&piece);
                    if answer.len() > 36000 {
                        answer =
                            answer[answer.ceil_char_boundary(answer.len() - 35000)..].to_owned()
                    }
                }
            }
            if !answer.trim().is_empty() {
                return Some(answer.trim().to_owned());
            }
        }
        break;
    }
    None
}
async fn final_answer(client: JsValue, id: String) -> JsValue {
    let timeout = Promise::new(&mut |resolve, _| {
        let global = js_sys::global();
        let scheduled = get(&global, "setTimeout")
            .dyn_into::<Function>()
            .and_then(|timer| timer.call2(&global, &resolve, &2000u32.into()));
        if scheduled.is_err() {
            let _ = resolve.call0(&JsValue::UNDEFINED);
        }
    });
    let answer = future_to_promise(async move {
        Ok(read_answer(client, id)
            .await
            .map(JsValue::from)
            .unwrap_or(JsValue::UNDEFINED))
    });
    JsFuture::from(Promise::race(&Array::of2(&answer, &timeout)))
        .await
        .unwrap_or(JsValue::UNDEFINED)
}
async fn reply(client: &JsValue, id: &str) -> bool {
    let api = get(client, "permission");
    let result = if get(&api, "reply").is_function() {
        call(
            &api,
            "reply",
            &object(&[("requestID", id.into()), ("reply", "once".into())]),
        )
    } else {
        call(
            &get(client, "_client"),
            "post",
            &object(&[
                ("url", "/permission/{requestID}/reply".into()),
                ("path", object(&[("requestID", id.into())])),
                ("body", object(&[("reply", "once".into())])),
                (
                    "headers",
                    object(&[("Content-Type", "application/json".into())]),
                ),
            ]),
        )
    };
    let Ok(r) = result else { return false };
    let Ok(r) = JsFuture::from(Promise::resolve(&r)).await else {
        return false;
    };
    r == true
        || r.is_object()
            && !get(&r, "error").is_truthy()
            && get(&get(&r, "response"), "ok") != false
}
struct Hooks {
    cfg: JsValue,
    client: JsValue,
    root: RefCell<Option<String>>,
    allowed: RefCell<std::collections::VecDeque<(String, String)>>,
}
fn call_key(input: &JsValue) -> Option<(String, String)> {
    Some((
        string(input, "sessionID").unwrap_or_default(),
        string(input, "callID").or_else(|| string(input, "id"))?,
    ))
}
impl Hooks {
    async fn before(&self, input: JsValue, args: JsValue) -> Answer {
        let Some(name) = string(&input, "tool") else {
            return Ok(JsValue::UNDEFINED);
        };
        let Some(body) = tool(&name, args) else {
            return Ok(JsValue::UNDEFINED);
        };
        let key = call_key(&input);
        if let Some(key) = &key {
            self.allowed.borrow_mut().retain(|v| v != key)
        }
        let args = get(&self.cfg, "guard").dyn_into::<Array>()?;
        let reply = invoke(&self.cfg, &args, body)
            .await
            .map_err(|_| js_sys::Error::new("CanvasTTY could not check the tool call"))?;
        if reply.is_null() {
            return Ok(JsValue::UNDEFINED);
        }
        let result = get(&reply, "hookSpecificOutput");
        if get(&result, "permissionDecision") == "allow" {
            if let Some(key) = key {
                let mut allowed = self.allowed.borrow_mut();
                if allowed.len() >= 64 {
                    allowed.pop_front();
                }
                allowed.push_back(key);
            }
            return Ok(JsValue::UNDEFINED);
        }
        Err(js_sys::Error::new(
            &get(&result, "permissionDecisionReason")
                .as_string()
                .unwrap_or_else(|| "CanvasTTY blocked this tool call".into()),
        )
        .into())
    }
    async fn event(&self, event: JsValue) {
        let Some(name) = string(&event, "type") else {
            return;
        };
        let props = get(&event, "properties");
        let info = get(&props, "info");
        let id = string(&props, "sessionID").or_else(|| string(&props, "sessionId"));
        if name == "permission.asked"
            && let Some(request) = string(&props, "id")
            && let Some(call) = string(&get(&props, "tool"), "callID")
        {
            let target = (id.clone().unwrap_or_default(), call);
            let used = {
                let mut allowed = self.allowed.borrow_mut();
                let at = allowed.iter().position(|v| v == &target);
                at.and_then(|j| allowed.remove(j)).is_some()
            };
            if used && reply(&self.client, &request).await {
                return;
            }
        }
        let events = get(&self.cfg, "events") == true;
        if !events && get(&self.cfg, "capture") != true {
            return;
        }
        let start =
            name == "session.created" || name == "session.updated" && self.root.borrow().is_none();
        let kind = if start {
            let session = if info.is_object() { &info } else { &props };
            if get(session, "parentID").is_truthy() || get(session, "parentId").is_truthy() {
                return;
            }
            *self.root.borrow_mut() = string(session, "id").or(id);
            "SessionStart"
        } else {
            if id.is_some() && id != *self.root.borrow() {
                return;
            }
            match name.as_str() {
                "session.status" => {
                    let status = get(&props, "status");
                    match status
                        .as_string()
                        .or_else(|| string(&status, "type"))
                        .as_deref()
                    {
                        Some("busy" | "retry") => "UserPromptSubmit",
                        Some("idle") => "Idle",
                        _ => return,
                    }
                }
                "session.idle" => "Stop",
                "permission.asked" | "question.asked" => "PermissionRequest",
                "permission.replied" | "question.replied" | "question.rejected" => "PostToolUse",
                "session.error" => "StopFailure",
                "session.deleted" => "SessionEnd",
                _ => return,
            }
        };
        let Some(id) = self.root.borrow().clone() else {
            return;
        };
        if kind == "SessionEnd" {
            *self.root.borrow_mut() = None
        }
        if !events && kind != "Stop" {
            return;
        }
        let body = object(&[
            ("hook_event_name", kind.into()),
            ("session_id", id.as_str().into()),
        ]);
        if kind == "Stop" && get(&self.cfg, "capture") == true {
            let text = final_answer(self.client.clone(), id).await;
            let _ = set(&body, "last_assistant_message", &text);
        }
        let _ = invoke(&self.cfg, &Array::of1(&"--canvastty-event".into()), body).await;
    }
}
mod pi;

#[wasm_bindgen(js_name=CanvasTTYSession)]
pub fn session_extension(api: JsValue) -> Result<(), JsValue> {
    let cfg = config()?;
    pi::bind(api, move |event, id, _| {
        let cfg = cfg.clone();
        future_to_promise(async move {
            let body = object(&[("hook_event_name", event.into()), ("session_id", id.into())]);
            let _ = invoke(&cfg, &Array::of1(&"--canvastty-event".into()), body).await;
            Ok(JsValue::UNDEFINED)
        })
    })
}

#[wasm_bindgen(js_name=CanvasTTYLifecycle)]
pub fn plugin(input: JsValue) -> Answer {
    let cfg = config()?;
    let decisions = Array::is_array(&get(&cfg, "guard"));
    let hooks = Rc::new(Hooks {
        cfg,
        client: get(&input, "client"),
        root: RefCell::default(),
        allowed: RefCell::default(),
    });
    let events = hooks.clone();
    let event = Closure::<dyn Fn(JsValue) -> Promise>::new(move |v| {
        let hooks = events.clone();
        future_to_promise(async move {
            hooks.event(get(&v, "event")).await;
            Ok(JsValue::UNDEFINED)
        })
    });
    let out = object(&[("event", event.into_js_value())]);
    if decisions {
        let before = Closure::<dyn Fn(JsValue, JsValue) -> Promise>::new(move |input, v| {
            let hooks = hooks.clone();
            future_to_promise(async move { hooks.before(input, get(&v, "args")).await })
        });
        set(&out, "tool.execute.before", &before.into_js_value())?;
    }
    Ok(out)
}

// OpenCode 2 exposes a scoped stream of typed events rather than the v1 message history API.
async fn consume(h: Rc<Hooks>, stream: JsValue) -> Result<(), JsValue> {
    let events = get(&h.cfg, "events") == true;
    let capture = get(&h.cfg, "capture") == true;
    let mut last_id = None;
    let mut text = String::new();
    loop {
        let next = JsFuture::from(Promise::resolve(&call(
            &stream,
            "next",
            &JsValue::UNDEFINED,
        )?))
        .await?;
        if get(&next, "done") == true {
            return Ok(());
        }
        let evt = get(&next, "value");
        let Some(name) = string(&evt, "type") else {
            continue;
        };
        let data = get(&evt, "data");
        let Some(id) = string(&data, "sessionID") else {
            continue;
        };
        if name == "session.execution.started" && h.root.borrow().is_none() {
            *h.root.borrow_mut() = Some(id.clone());
        }
        if h.root.borrow().as_ref() != Some(&id) {
            continue;
        }
        let kind = match name.as_str() {
            "session.execution.started" => {
                last_id = None;
                text.clear();
                "UserPromptSubmit"
            }
            "session.text.ended" if capture => {
                let msg = string(&data, "assistantMessageID");
                if last_id != msg {
                    text.clear();
                    last_id = msg
                }
                if let Some(piece) = get(&data, "text").as_string() {
                    if !text.is_empty() {
                        text.push('\n')
                    }
                    text.push_str(&piece);
                    if text.len() > 36_000 {
                        text = text[text.ceil_char_boundary(text.len() - 35_000)..].to_string()
                    }
                }
                continue;
            }
            "session.execution.succeeded" => "Stop",
            "session.execution.failed"
            | "session.execution.interrupted"
            | "session.execution.cancelled" => "StopFailure",
            "permission.asked" | "question.asked" => "PermissionRequest",
            "permission.replied" | "question.replied" | "question.rejected" => "PostToolUse",
            "session.removed" => "SessionEnd",
            _ => continue,
        };
        if !events && kind != "Stop" {
            continue;
        }
        let body = object(&[("hook_event_name", kind.into()), ("session_id", id.into())]);
        if kind == "Stop" && capture && !text.trim().is_empty() {
            set(&body, "last_assistant_message", &text.trim().into())?;
        }
        // OpenCode 2 may stop its private server as soon as the last event has been emitted.
        if let Some(app) = get(&h.cfg, "app").as_string() {
            let options = object(&[
                ("input", JSON::stringify(&body)?.into()),
                ("timeout", 3000u32.into()),
                ("windowsHide", true.into()),
            ]);
            let _ = send_event(&app, &Array::of1(&"--canvastty-event".into()), &options);
        }
        if kind == "SessionEnd" {
            *h.root.borrow_mut() = None
        }
    }
}
async fn register(api: &JsValue, name: &str, handler: JsValue) -> Answer {
    let promise = get(api, "hook")
        .dyn_into::<Function>()?
        .call2(api, &name.into(), &handler)?;
    JsFuture::from(Promise::resolve(&promise)).await
}

#[wasm_bindgen]
pub async fn setup(ctx: JsValue) -> Answer {
    let cfg = config()?;
    let decisions = Array::is_array(&get(&cfg, "guard"));
    let h = Rc::new(Hooks {
        cfg,
        client: ctx.clone(),
        root: RefCell::default(),
        allowed: RefCell::default(),
    });
    if decisions {
        let hook = h.clone();
        let before = Closure::<dyn Fn(JsValue) -> Promise>::new(move |v| {
            let h = hook.clone();
            future_to_promise(async move {
                let args = get(&v, "input");
                h.before(v, args).await
            })
        });
        register(&get(&ctx, "tool"), "execute.before", before.into_js_value()).await?;
        let hook = h.clone();
        let policy = Closure::<dyn Fn(JsValue)>::new(move |event| {
            let source = get(&event, "source");
            if get(&event, "effect") != "ask" || get(&source, "type") != "tool" {
                return;
            }
            if let (Some(id), Some(call)) = (string(&event, "sessionID"), string(&source, "id")) {
                let target = (id, call);
                let mut allowed = hook.allowed.borrow_mut();
                if let Some(index) = allowed.iter().position(|v| v == &target) {
                    allowed.remove(index);
                    let _ = set(&event, "effect", &"allow".into());
                }
            }
        });
        register(&get(&ctx, "permission"), "evaluate", policy.into_js_value()).await?;
        let hook = h.clone();
        let after = Closure::<dyn Fn(JsValue)>::new(move |event| {
            if let Some(key) = call_key(&event) {
                hook.allowed.borrow_mut().retain(|v| v != &key)
            }
        });
        register(&get(&ctx, "tool"), "execute.after", after.into_js_value()).await?;
    }
    if get(&h.cfg, "events") != true && get(&h.cfg, "capture") != true {
        return Ok(JsValue::UNDEFINED);
    }
    let events = call(&get(&ctx, "event"), "subscribe", &JsValue::UNDEFINED)?;
    let iter = Reflect::get(&events, &js_sys::Symbol::async_iterator())?
        .dyn_into::<Function>()?
        .call0(&events)?;
    let active = iter.clone();
    wasm_bindgen_futures::spawn_local(async move {
        let _ = consume(h, active).await;
    });
    Ok(Closure::<dyn Fn()>::new(move || {
        let _ = call(&iter, "return", &JsValue::UNDEFINED);
    })
    .into_js_value())
}
