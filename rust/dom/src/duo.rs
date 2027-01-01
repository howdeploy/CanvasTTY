//! Internal Duo events affect the approved page only. No OS input, file pickers or credential fields.
use super::*;

fn allowed(w: &Window, d: &Document, href: &str) -> bool {
    if d.ready_state() != "complete"
        || w.location().href().as_deref() != Ok(href)
        || !matches!(
            d.query_selector(
                "iframe,frame,object,embed,input[type=password],input[type=file],input[type=email],input[type=tel],input[autocomplete=username],dialog[open],[role=dialog],[role=alertdialog]"
            ),
            Ok(None)
        )
    {
        return false;
    }
    let Ok(fields) = d.query_selector_all("input:not([type=hidden]),textarea,[contenteditable]")
    else {
        return false;
    };
    fields.length() <= 256
        && (0..fields.length()).all(|i| {
            fields
                .item(i)
                .and_then(|n| n.dyn_into::<Element>().ok())
                .is_some_and(|e| {
                    !sensitive(&e)
                        && ["autocomplete", "id", "name", "aria-label", "placeholder"]
                            .iter()
                            .all(|name| {
                                let descriptor = attr(&e, name).to_lowercase();
                                ![
                                    "login",
                                    "username",
                                    "passkey",
                                    "webauthn",
                                    "логин",
                                    "код входа",
                                ]
                                .iter()
                                .any(|s| descriptor.contains(s))
                            })
                })
        })
}
// Text selection offsets are UTF-16 units in both engines. Never split a surrogate pair.
fn keyboard(e: &Element, key: &str) -> Result<()> {
    macro_rules! update {
        ($field:expr,$multiline:expr) => {{
            let field = $field;
            let start = field.selection_start().ok().flatten().ok_or(REFUSED)?;
            let end = field.selection_end().ok().flatten().ok_or(REFUSED)?;
            let value = field.value();
            if value.len() > 1_048_576 {
                return Err(REFUSED);
            }
            let mut at = 0;
            let mut before = 0;
            let mut after = None;
            for c in value.chars() {
                if at < start {
                    before = at
                }
                at += c.len_utf16() as u32;
                if at > end && after.is_none() {
                    after = Some(at)
                }
            }
            let after = after.unwrap_or(at);
            let position = match key {
                "Home" => 0,
                "End" => at,
                "ArrowLeft" => {
                    if start < end {
                        start
                    } else {
                        before
                    }
                }
                "ArrowRight" => {
                    if start < end {
                        end
                    } else {
                        after
                    }
                }
                "Backspace" | "Delete" | "Enter" => {
                    let a = if start == end && key == "Backspace" {
                        before
                    } else {
                        start
                    };
                    let b = if start == end && key == "Delete" {
                        after
                    } else {
                        end
                    };
                    let insert = if key == "Enter" {
                        if !$multiline {
                            return Err(REFUSED);
                        }
                        "\n"
                    } else {
                        ""
                    };
                    field
                        .set_range_text_with_start_and_end(insert, a, b)
                        .map_err(|_| REFUSED)?;
                    fire(e, "input")?;
                    fire(e, "change")?;
                    a + insert.len() as u32
                }
                _ => return Err(REFUSED),
            };
            field
                .set_selection_range(position, position)
                .map_err(|_| REFUSED)
        }};
    }
    if let Some(input) = e
        .dyn_ref::<HtmlInputElement>()
        .filter(|i| matches!(i.type_().as_str(), "text" | "search" | "url"))
    {
        update!(input, false)
    } else if let Some(area) = e.dyn_ref::<HtmlTextAreaElement>() {
        update!(area, true)
    } else {
        Err(REFUSED)
    }
}

fn target(w: &Window, d: &Document, x: &Value, y: &Value) -> Result<Element> {
    let position = |n: &Value, extent: Option<f64>| -> Result<f32> {
        let f = n
            .as_f64()
            .filter(|v| (0.0..=1.0).contains(v))
            .ok_or(REFUSED)?;
        let length = extent.filter(|v| *v >= 1. && *v <= 32768.).ok_or(REFUSED)?;
        Ok(((length - 1.) * f).round() as f32)
    };
    let x = position(x, w.inner_width().ok().and_then(|v| v.as_f64()))?;
    let y = position(y, w.inner_height().ok().and_then(|v| v.as_f64()))?;
    let raw = d.element_from_point(x, y).ok_or(REFUSED)?;
    let e = raw
        .closest("input,textarea,button,select,a,label,[role=button],[contenteditable]")
        .map_err(|_| REFUSED)?
        .unwrap_or(raw);
    if !visible(w,&e,true) || sensitive(&e) || e.matches(
        "a[download],a[target],label,input[type=file],input[type=submit],input[type=image],button[type=submit],form button:not([type=button]),:disabled,[aria-disabled=true]"
    ).unwrap_or(true) {return Err(REFUSED)}
    if e.tag_name() == "A" {
        let origin = js_sys::Reflect::get(&e, &"origin".into())
            .ok()
            .and_then(|v| v.as_string());
        if origin.is_none() || origin != w.location().origin().ok() {
            return Err(REFUSED);
        }
    }
    Ok(e)
}

pub(super) fn apply(w: &Window, d: &Document, q: &Value) -> Result<Value> {
    let href = q["address"].as_str().ok_or(REFUSED)?;
    let stamp = identity(w, d).map_err(|_| REFUSED)?;
    let events = q["events"]
        .as_array()
        .filter(|a| a.len() <= 32)
        .ok_or(REFUSED)?;
    if !allowed(w, d, href)
        || ((!events.is_empty() || !q["stamp"].is_null()) && q["stamp"] != stamp)
    {
        return Err(REFUSED);
    }
    for event in events {
        if !allowed(w, d, href) || q["until"].as_f64().is_none_or(|t| js_sys::Date::now() >= t) {
            return Err(REFUSED);
        }
        match event["type"].as_str() {
            Some("mouseDown" | "mouseUp" | "mouseMove") => {
                let e = target(w, d, &event["x"], &event["y"])?;
                let html = e.dyn_ref::<HtmlElement>().ok_or(REFUSED)?;
                if event["type"] == "mouseDown" {
                    html.focus().map_err(|_| REFUSED)?;
                } else if event["type"] == "mouseUp" {
                    html.click();
                } else {
                    let init = web_sys::MouseEventInit::new();
                    init.set_bubbles(true);
                    let hover =
                        web_sys::MouseEvent::new_with_mouse_event_init_dict("mousemove", &init)
                            .map_err(|_| REFUSED)?;
                    html.dispatch_event(&hover).map_err(|_| REFUSED)?;
                }
            }
            Some("mouseWheel") => {
                let delta = |name: &str| {
                    event[name]
                        .as_f64()
                        .filter(|n| n.abs() <= 2000.)
                        .ok_or(REFUSED)
                };
                w.scroll_by_with_x_and_y(-delta("deltaX")?, -delta("deltaY")?);
            }
            Some("text" | "keyDown") => {
                let field = d.active_element().ok_or(REFUSED)?;
                if target(w, d, &event["x"], &event["y"])? != field
                    || !visible(w, &field, true)
                    || sensitive(&field)
                    || field.matches(":disabled,[readonly]").unwrap_or(true)
                {
                    return Err(REFUSED);
                }
                if event["type"] == "text" {
                    let text = event["text"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 4096)
                        .ok_or(REFUSED)?;
                    edit(&field, text, false)?;
                } else {
                    let key = event["key"].as_str().ok_or(REFUSED)?;
                    match key {
                        "ArrowUp" | "ArrowDown" | "PageUp" | "PageDown" => {
                            let distance = match key {
                                "ArrowUp" => -48.,
                                "ArrowDown" => 48.,
                                "PageUp" => -400.,
                                _ => 400.,
                            };
                            w.scroll_by_with_x_and_y(0., distance);
                        }
                        _ => keyboard(&field, key)?,
                    }
                }
            }
            Some("keyUp" | "release") => (),
            _ => return Err(REFUSED),
        }
    }
    Ok(json!({"stamp":stamp}))
}
