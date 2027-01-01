//! Shared Pi and OMP SDK entry points. A subagent never owns the card's status.
use js_sys::{Function, Promise, Reflect};
use wasm_bindgen::{JsCast, prelude::*};

fn get(v: &JsValue, key: &str) -> JsValue {
    Reflect::get(v, &key.into()).unwrap_or(JsValue::UNDEFINED)
}
pub(super) fn read(manager: &JsValue, method: &str) -> Option<String> {
    get(manager, method)
        .dyn_into::<Function>()
        .ok()?
        .call0(manager)
        .ok()?
        .as_string()
}

pub(super) fn bind(
    api: JsValue,
    report: impl Fn(&'static str, String, JsValue) -> Promise + Clone + 'static,
) -> Result<(), JsValue> {
    let on = get(&api, "on").dyn_into::<Function>()?;
    for (name, event) in [
        ("session_start", "SessionStart"),
        ("session_switch", "SessionStart"),
        ("session_branch", "SessionStart"),
        ("session_fork", "SessionStart"),
        ("agent_start", "UserPromptSubmit"),
        ("agent_end", "Stop"),
    ] {
        let send = report.clone();
        let handler =
            Closure::<dyn Fn(JsValue, JsValue) -> Promise>::new(move |_, ctx: JsValue| {
                let manager = get(&ctx, "sessionManager");
                if get(&get(&ctx, "agent"), "kind") != "sub"
                    && let Some(id) =
                        read(&manager, "getSessionId").filter(|s| !s.is_empty() && s.len() <= 128)
                {
                    return send(event, id, manager);
                }
                Promise::resolve(&JsValue::UNDEFINED)
            });
        on.call2(&api, &name.into(), &handler.into_js_value())?;
    }
    Ok(())
}
