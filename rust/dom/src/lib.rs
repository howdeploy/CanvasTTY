//! Bounded DOM actions in the currently visible document. No page-supplied selectors or code.
mod duo;
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Document, Element, HtmlElement, HtmlInputElement, HtmlOptionElement, HtmlSelectElement,
    HtmlTextAreaElement, Window,
};

type Result<T> = std::result::Result<T, &'static str>;
const STALE: &str = "STALE_REF";
const REFUSED: &str = "Field not available for automation";
const IGNORED: &str = "script,style,noscript,textarea,input,select,[contenteditable],template,[hidden],[inert],[aria-hidden=true]";
const SELECTOR: &str = "button,a[href],input,textarea,select,summary,[role],[contenteditable=true],[tabindex],[draggable=true]";

/// Called on load in the private image document. The SVG source is never a document.
#[wasm_bindgen]
pub fn rasterize_preview() -> Option<String> {
    use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, HtmlImageElement};
    let doc = web_sys::window()?.document()?;
    let image = doc
        .get_element_by_id("preview")?
        .dyn_into::<HtmlImageElement>()
        .ok()?;
    let (w, h) = (image.natural_width(), image.natural_height());
    if w.min(h) == 0 || w.max(h) > 8192 || w.checked_mul(h)? > 8 * 1024 * 1024 {
        return None;
    }
    let canvas = doc
        .create_element("canvas")
        .ok()?
        .dyn_into::<HtmlCanvasElement>()
        .ok()?;
    canvas.set_width(w);
    canvas.set_height(h);
    let context = canvas
        .get_context("2d")
        .ok()??
        .dyn_into::<CanvasRenderingContext2d>()
        .ok()?;
    context
        .draw_image_with_html_image_element_and_dw_and_dh(&image, 0., 0., w.into(), h.into())
        .ok()?;
    canvas.to_data_url().ok()
}

fn attr(e: &Element, k: &str) -> String {
    e.get_attribute(k).unwrap_or_default()
}
fn visible(w: &Window, e: &Element, layout: bool) -> bool {
    if e.closest("[hidden],[inert],[aria-hidden=true],template")
        .ok()
        .flatten()
        .is_some()
    {
        return false;
    }
    if layout {
        let r = e.get_bounding_client_rect();
        if r.width() <= 0. || r.height() <= 0. {
            return false;
        }
    }
    let Some(style) = w.get_computed_style(e).ok().flatten() else {
        return false;
    };
    !matches!(
        style.get_property_value("visibility").as_deref(),
        Ok("hidden" | "collapse")
    ) && style.get_property_value("opacity").as_deref() != Ok("0")
        && style.get_property_value("display").as_deref() != Ok("none")
}
fn clean(s: &str, n: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(n).collect()
}
fn sensitive(e: &Element) -> bool {
    if e.matches("input[type=password],input[type=hidden],[aria-hidden=true]")
        .unwrap_or(true)
    {
        return true;
    }
    for field in ["autocomplete", "id", "name", "aria-label", "placeholder"] {
        let text = attr(e, field).to_lowercase();
        if [
            "password",
            "passwd",
            "passcode",
            "one-time-code",
            "otp",
            "secret",
            "token",
            "credit-card",
            "cc-",
            "cardnumber",
            "парол",
            "код подтверждения",
        ]
        .iter()
        .any(|k| text.contains(k))
        {
            return true;
        }
    }
    false
}
fn label(e: &Element) -> String {
    for key in ["aria-label", "title", "placeholder", "alt"] {
        let s = attr(e, key);
        if !s.trim().is_empty() {
            return clean(s.trim(), 112);
        }
    }
    if !e
        .matches("input,textarea,select,[contenteditable]")
        .unwrap_or(true)
        && let Some(node) = e.dyn_ref::<HtmlElement>()
    {
        return clean(node.inner_text().trim(), 112);
    }
    String::new()
}
fn role(e: &Element) -> String {
    let role = attr(e, "role");
    if !role.is_empty() {
        return clean(&role, 32);
    }
    match e.tag_name().as_str() {
        "A" => "link",
        "BUTTON" => "button",
        "SELECT" => "combobox",
        "TEXTAREA" => "textbox",
        "INPUT" => match attr(e, "type").as_str() {
            "file" => "file",
            "checkbox" => "checkbox",
            "radio" => "radio",
            "button" | "submit" => "button",
            _ => "textbox",
        },
        _ => "element",
    }
    .into()
}
fn page_text(w: &Window, d: &Document, layout: bool) -> String {
    let Some(root) = d.body() else {
        return String::new();
    };
    let Ok(walk) = d.create_tree_walker_with_what_to_show(&root, 4) else {
        return String::new();
    };
    let mut data = String::new();
    for _ in 0..8192 {
        let Ok(Some(n)) = walk.next_node() else { break };
        let Some(e) = n.parent_element() else {
            continue;
        };
        let Some(value) = n.node_value() else {
            continue;
        };
        if value.trim().is_empty()
            || e.closest(IGNORED).ok().flatten().is_some()
            || !visible(w, &e, layout)
        {
            continue;
        }
        for word in value.split_whitespace() {
            if data.len() + word.len() > 51_000 {
                return data;
            }
            if !data.is_empty() {
                data.push(' ')
            }
            data.push_str(word)
        }
    }
    data
}
// WebKit derives timeOrigin from a wall-clock estimate. Keep identity on the actual DOM object
// across separate WASM calls, without adding markup or copying it with cloneNode().
fn identity(w: &Window, node: &js_sys::Object) -> Result<String> {
    use js_sys::{Object, Reflect, Symbol};
    let key = Symbol::for_("CanvasTTY.documentNode").into();
    let descriptor = Reflect::get_own_property_descriptor(node, &key).map_err(|_| STALE)?;
    if !descriptor.is_undefined() {
        return Reflect::get(&descriptor, &"value".into())
            .ok()
            .and_then(|v| v.as_string())
            .filter(|s| s.len() == 16 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            .ok_or(STALE);
    }
    let mut bytes = [0; 8];
    w.crypto()
        .map_err(|_| STALE)?
        .get_random_values_with_u8_array(&mut bytes)
        .map_err(|_| STALE)?;
    let id = format!("{:016x}", u64::from_le_bytes(bytes));
    let attributes = Object::new();
    Reflect::set(&attributes, &"value".into(), &JsValue::from_str(&id)).map_err(|_| STALE)?;
    Reflect::define_property(node, &key, &attributes)
        .map_err(|_| STALE)?
        .then_some(id)
        .ok_or(STALE)
}
fn key(w: &Window, id: &str, e: &Element, index: u32) -> Result<String> {
    let mut h = DefaultHasher::new();
    for s in [
        identity(w, e)?,
        e.tag_name(),
        attr(e, "id"),
        attr(e, "name"),
        attr(e, "type"),
        attr(e, "href"),
        label(e),
    ] {
        s.hash(&mut h);
    }
    Ok(format!("{id}:{index}:{:x}", h.finish()))
}
fn lookup(
    w: &Window,
    d: &Document,
    id: &str,
    item: &Value,
    uploading: bool,
    layout: bool,
) -> Result<Element> {
    let reference = item
        .as_str()
        .or_else(|| item["ref"].as_str())
        .ok_or(STALE)?;
    let i = reference
        .strip_prefix(id)
        .and_then(|s| s.strip_prefix(':'))
        .and_then(|s| s.split(':').next())
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|v| *v < 4096)
        .ok_or(STALE)?;
    let e = d
        .query_selector_all(SELECTOR)
        .map_err(|_| STALE)?
        .item(i)
        .ok_or(STALE)?
        .dyn_into::<Element>()
        .map_err(|_| STALE)?;
    if reference != key(w, id, &e, i)? || !visible(w, &e, layout) {
        return Err(STALE);
    }
    if sensitive(&e)
        || e.matches("input[type=file]").map_err(|_| REFUSED)? != uploading
        || e.matches(":disabled,[aria-disabled=true]").unwrap_or(true)
    {
        return Err(REFUSED);
    }
    Ok(e)
}
fn fire(e: &Element, event: &str) -> Result<()> {
    let init = web_sys::EventInit::new();
    init.set_bubbles(true);
    let ev = web_sys::Event::new_with_event_init_dict(event, &init).map_err(|_| "Invalid event")?;
    e.dispatch_event(&ev).map_err(|_| "Event failed")?;
    Ok(())
}
fn edit(e: &Element, text: &str, replace: bool) -> Result<()> {
    if text.len() > 65536
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        || e.has_attribute("readonly")
    {
        return Err(REFUSED);
    }
    e.dyn_ref::<HtmlElement>()
        .ok_or(REFUSED)?
        .focus()
        .map_err(|_| REFUSED)?;
    if let Some(input) = e.dyn_ref::<HtmlInputElement>() {
        if !matches!(
            input.type_().as_str(),
            "text" | "search" | "url" | "email" | "tel" | "number"
        ) {
            return Err(REFUSED);
        }
        if replace {
            input.set_value(text)
        } else if input.set_range_text(text).is_err() {
            if !matches!(input.type_().as_str(), "email" | "number") {
                return Err(REFUSED);
            }
            input.set_value(&(input.value() + text))
        }
    } else if let Some(area) = e.dyn_ref::<HtmlTextAreaElement>() {
        if replace {
            area.set_value(text)
        } else {
            area.set_range_text(text).map_err(|_| REFUSED)?
        }
    } else if e
        .dyn_ref::<HtmlElement>()
        .is_some_and(HtmlElement::is_content_editable)
    {
        if replace {
            e.set_text_content(Some(text))
        } else {
            let d = e.owner_document().ok_or(STALE)?;
            let selection = d.get_selection().ok().flatten().ok_or(REFUSED)?;
            let range = selection.get_range_at(0).map_err(|_| REFUSED)?;
            if !e.contains(Some(
                &range.common_ancestor_container().map_err(|_| REFUSED)?,
            )) {
                return Err(REFUSED);
            }
            range.delete_contents().map_err(|_| REFUSED)?;
            range
                .insert_node(&d.create_text_node(text))
                .map_err(|_| REFUSED)?;
            selection.collapse_to_end().map_err(|_| REFUSED)?;
        }
    } else {
        return Err(REFUSED);
    }
    fire(e, "input")?;
    fire(e, "change")
}
fn select(e: &Element, args: &Value) -> Result<()> {
    let input = e
        .dyn_ref::<HtmlSelectElement>()
        .ok_or("Select element required")?;
    let values = args["values"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 64 && (input.multiple() || v.len() == 1))
        .ok_or("Invalid selection")?;
    let options = input.options();
    if options.length() > 4096 {
        return Err("Too many options");
    }
    let choices = (0..options.length())
        .filter_map(|i| options.item(i)?.dyn_into::<HtmlOptionElement>().ok())
        .collect::<Vec<_>>();
    if !values.iter().all(|v| {
        choices
            .iter()
            .any(|o| !o.disabled() && v.as_str() == Some(&o.value()))
    }) {
        return Err("Unknown option");
    }
    for option in choices {
        option.set_selected(
            !option.disabled() && values.iter().any(|v| v.as_str() == Some(&option.value())),
        );
    }
    fire(e, "input")?;
    fire(e, "change")
}
fn press(e: &Element, key: &str) -> Result<()> {
    if key.len() > 40 || sensitive(e) || e.matches("input[type=file]").unwrap_or(true) {
        return Err(REFUSED);
    }
    let mut names = key.rsplit('+');
    let last = names.next().ok_or("Key required")?;
    let init = web_sys::KeyboardEventInit::new();
    init.set_bubbles(true);
    init.set_cancelable(true);
    init.set_key(last);
    for modifier in names {
        match modifier.to_ascii_lowercase().as_str() {
            "alt" => init.set_alt_key(true),
            "ctrl" | "control" => init.set_ctrl_key(true),
            "meta" | "cmd" | "command" => init.set_meta_key(true),
            "shift" => init.set_shift_key(true),
            _ => return Err("Invalid modifier"),
        }
    }
    let html = e.dyn_ref::<HtmlElement>().ok_or(REFUSED)?;
    html.focus().map_err(|_| REFUSED)?;
    for name in ["keydown", "keyup"] {
        let ev = web_sys::KeyboardEvent::new_with_keyboard_event_init_dict(name, &init)
            .map_err(|_| "Key unavailable")?;
        let accepted = e.dispatch_event(&ev).map_err(|_| "Event failed")?;
        if name == "keydown" && accepted && last == key {
            match key {
                "Enter" if matches!(e.tag_name().as_str(), "A" | "BUTTON") => html.click(),
                "Enter"
                    if let Some(input) = e.dyn_ref::<HtmlInputElement>()
                        && let Some(form) = input.form() =>
                {
                    form.request_submit()
                        .map_err(|_| "Form submission failed")?
                }
                "Space" | " " if matches!(e.tag_name().as_str(), "BUTTON" | "INPUT") => {
                    html.click()
                }
                _ => (),
            }
        }
    }
    Ok(())
}

fn attach(w: &Window, e: &Element, part: &Value) -> Result<()> {
    use js_sys::{Array, Reflect, Uint8Array};
    use web_sys::{DataTransfer, File};
    let input = e.dyn_ref::<HtmlInputElement>().ok_or(REFUSED)?;
    if w.location().origin().ok().as_deref() != part["origin"].as_str() {
        return Err(STALE);
    }
    let n = part["part"].as_u64().ok_or(REFUSED)?;
    let key = JsValue::from_str("__canvas_upload_parts");
    let state = if n == 0 {
        let a = Array::new();
        a.push(&DataTransfer::new().map_err(|_| REFUSED)?.into());
        a.push(&Array::new());
        if !Reflect::set(e, &key, &a).map_err(|_| REFUSED)? {
            return Err(REFUSED);
        }
        a
    } else {
        let a = Reflect::get(e, &key)
            .map_err(|_| REFUSED)?
            .dyn_into::<Array>()
            .map_err(|_| STALE)?;
        if a.get(2).as_f64() != Some(n as f64) {
            return Err(STALE);
        }
        a
    };
    let transfer = state.get(0).dyn_into::<DataTransfer>().map_err(|_| STALE)?;
    let blocks = state.get(1).dyn_into::<Array>().map_err(|_| STALE)?;
    let text = part["bytes"]
        .as_str()
        .filter(|s| s.len() <= 524288)
        .ok_or(REFUSED)?;
    let bytes: Vec<u8> = w
        .atob(text)
        .map_err(|_| REFUSED)?
        .chars()
        .map(|c| c as u8)
        .collect();
    blocks.push(&Uint8Array::from(bytes.as_slice()));
    state.set(2, JsValue::from_f64((n + 1) as f64));
    if part["end"] == true {
        let name = part["name"].as_str().ok_or(REFUSED)?;
        let file = File::new_with_u8_array_sequence(&blocks, name).map_err(|_| REFUSED)?;
        transfer
            .items()
            .add_with_file(&file)
            .map_err(|_| REFUSED)?
            .ok_or(REFUSED)?;
        state.set(1, Array::new().into());
    }
    if part["last"] == true {
        let _ = Reflect::delete_property(e, &key);
        let files = transfer.files().ok_or(REFUSED)?;
        if files.length() == 0 || files.length() > 1 && !input.multiple() {
            return Err(REFUSED);
        }
        input.set_files(Some(&files));
        if input.files().is_none_or(|v| v.length() != files.length()) {
            return Err(REFUSED);
        }
        fire(e, "input")?;
        fire(e, "change")?;
    }
    Ok(())
}
// The host only gets a yes/no decision, never form values or the page's HTML.
fn can_sleep(w: &Window, d: &Document) -> bool {
    if d.ready_state() != "complete"
        || !matches!(d.query_selector(
            "script,iframe,frame,object,embed,audio,video,canvas,form,input,textarea,select,[contenteditable],[role=textbox],[onbeforeunload],dialog[open]"
        ),Ok(None))
        || !js_sys::Reflect::get(w, &"onbeforeunload".into()).is_ok_and(|v| v.is_null())
        || !js_sys::Reflect::get(d,&"designMode".into()).is_ok_and(|v| v.as_string().is_some_and(|s|s.eq_ignore_ascii_case("off")))
    {
        return false;
    }
    let Ok(nodes) = d.query_selector_all("*") else {
        return false;
    };
    nodes.length() <= 4096
        && (0..nodes.length()).all(|index| {
            nodes.item(index).is_some_and(|node| {
                js_sys::Reflect::get(&node, &"shadowRoot".into()).is_ok_and(|v| v.is_null())
                    && !node.node_name().contains('-')
            })
        })
}

fn execute(q: &Value) -> Result<Value> {
    let w = web_sys::window().ok_or("No window")?;
    let d = w.document().ok_or("No document")?;
    if q["tool"] == "canvastty_duo_page" {
        return duo::apply(&w, &d, q);
    }
    if q["tool"] == "canvastty_idle_check" {
        return Ok(json!({"matched":can_sleep(&w,&d)}));
    }
    let tab = q["tab"].as_str().ok_or(STALE)?;
    let revision = q["revision"].as_u64().ok_or(STALE)?;
    let id = format!("{tab}:{revision}:{}", identity(&w, &d)?);
    let layout = q["engineLayout"] != false;
    let args = &q["args"];
    let get = |name: &str| lookup(&w, &d, &id, &args[name], false, layout);
    let limit = args["limit"].as_u64().unwrap_or(120).clamp(1, 500) as usize;
    let cursor = match args.get("cursor") {
        None => 0,
        Some(v) => v
            .as_str()
            .and_then(|s| s.strip_prefix(&format!("{id}:")))
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|v| *v <= 52_000)
            .ok_or(STALE)?,
    };
    let mut out = json!({"tabId":tab,"documentRevision":revision,"revision":revision});
    match q["tool"].as_str().ok_or("No command")? {
        "browser_observe" => {
            out["title"] = json!(clean(&d.title(), 256));
            let list = d.query_selector_all(SELECTOR).map_err(|_| "No document")?;
            let mut items = vec![];
            let mut bytes = 0;
            for i in cursor as u32..list.length().min(4096) {
                if items.len() == limit || bytes > 52_000 {
                    out["nextCursor"] = json!(format!("{id}:{i}"));
                    break;
                }
                let Some(e) = list.item(i).and_then(|n| n.dyn_into::<Element>().ok()) else {
                    continue;
                };
                if !visible(&w, &e, layout) || sensitive(&e) {
                    continue;
                }
                let mut obj = json!({"ref":key(&w,&id,&e,i)?,"role":role(&e),"name":label(&e),"disabled":e.matches(":disabled,[aria-disabled=true]").unwrap_or(false)});
                if layout {
                    let rect = e.get_bounding_client_rect();
                    obj["bounds"] = json!({"x":rect.x().round(),"y":rect.y().round(),"width":rect.width().round(),"height":rect.height().round()});
                }
                bytes += obj.to_string().len();
                items.push(obj)
            }
            out["elements"] = json!(items);
        }
        "browser_read_page" => {
            let body = page_text(&w, &d, layout);
            let count = (limit * 100).min(16000);
            let text: String = body.chars().skip(cursor).take(count).collect();
            if body.chars().count() > cursor + count {
                out["nextCursor"] = json!(format!("{id}:{}", cursor + count));
            }
            out["text"] = json!(text);
        }
        "browser_upload" => attach(
            &w,
            &lookup(&w, &d, &id, &args["ref"], true, layout)?,
            &q["block"],
        )?,
        "browser_type" => edit(
            &get("ref")?,
            args["text"].as_str().ok_or("Text required")?,
            args["mode"] == "replace",
        )?,
        "browser_click" => {
            let e = get("ref")?;
            if layout {
                e.scroll_into_view();
            }
            e.dyn_into::<HtmlElement>().map_err(|_| REFUSED)?.click();
        }
        "browser_hover" => {
            let e = get("ref")?;
            if layout {
                e.scroll_into_view();
            }
            let init = web_sys::MouseEventInit::new();
            init.set_bubbles(true);
            for name in ["mouseover", "mouseenter", "mousemove"] {
                let ev = web_sys::MouseEvent::new_with_mouse_event_init_dict(name, &init)
                    .map_err(|_| "Mouse event failed")?;
                e.dispatch_event(&ev).map_err(|_| "Mouse event failed")?;
            }
        }
        "browser_select" => select(&get("ref")?, args)?,
        "browser_press" => {
            let e = if args.get("ref").is_some() {
                get("ref")?
            } else {
                d.active_element().ok_or("No focus")?
            };
            press(&e, args["key"].as_str().ok_or("Key required")?)?;
        }
        "browser_scroll" => {
            let (x, y) = match args["direction"].as_str() {
                Some("left") => (-520., 0.),
                Some("right") => (520., 0.),
                Some("up") => (0., -520.),
                _ => (0., 520.),
            };
            let dx = args["deltaX"].as_f64().unwrap_or(x).clamp(-5000., 5000.);
            let dy = args["deltaY"]
                .as_f64()
                .unwrap_or(if args.get("deltaX").is_some() { 0. } else { y })
                .clamp(-5000., 5000.);
            if args.get("ref").is_some() {
                get("ref")?.scroll_by_with_x_and_y(dx, dy)
            } else {
                w.scroll_by_with_x_and_y(dx, dy)
            }
        }
        "browser_drag" => {
            let a = get("ref")?;
            let b = get("targetRef")?;
            let init = web_sys::DragEventInit::new();
            init.set_bubbles(true);
            init.set_cancelable(true);
            init.set_data_transfer(Some(
                &web_sys::DataTransfer::new().map_err(|_| "No drag target")?,
            ));
            for (e, name) in [
                (&a, "dragstart"),
                (&b, "dragenter"),
                (&b, "dragover"),
                (&b, "drop"),
                (&a, "dragend"),
            ] {
                let ev = web_sys::DragEvent::new_with_event_init_dict(name, &init)
                    .map_err(|_| "Drag event failed")?;
                e.dispatch_event(&ev).map_err(|_| "Drag event failed")?;
            }
        }
        "browser_wait_for" => {
            let value = args["value"].as_str().unwrap_or("");
            out["matched"] = json!(match args["condition"].as_str() {
                Some("load") => d.ready_state() == "complete",
                Some("network-idle") =>
                    d.ready_state() == "complete"
                        && w.performance().is_some_and(|p| {
                            let entries = p.get_entries_by_type("resource");
                            let last = entries
                                .length()
                                .checked_sub(1)
                                .and_then(|i| {
                                    js_sys::Reflect::get(&entries.get(i), &"responseEnd".into())
                                        .ok()?
                                        .as_f64()
                                })
                                .unwrap_or_default();
                            p.now() - last >= 500.
                        }),
                Some("text") => !value.is_empty() && page_text(&w, &d, layout).contains(value),
                Some("element") =>
                    !value.is_empty() && lookup(&w, &d, &id, &json!(value), false, layout).is_ok(),
                Some("url") =>
                    !value.is_empty() && w.location().href().is_ok_and(|s| s.contains(value)),
                _ => return Err("Unsupported wait condition"),
            });
        }
        _ => return Err("Unsupported browser operation"),
    }
    Ok(out)
}
#[wasm_bindgen]
pub fn perform(request: &str) -> String {
    let v = serde_json::from_str(request)
        .map_err(|_| "Invalid command")
        .and_then(|q| execute(&q));
    v.unwrap_or_else(|err| json!({"error":err})).to_string()
}
