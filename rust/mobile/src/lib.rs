mod client;
mod terminal;
#[path = "../../src/pairing/wire.rs"]
mod wire;
use client::Client;
use serde_json::{Value, json};
use std::{cell::RefCell, fmt::Write};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    Document, Event, HtmlElement, HtmlInputElement, HtmlSelectElement, HtmlTextAreaElement,
};

const PROVIDERS: [(&str, &str); 14] = [
    ("codex", "Codex"),
    ("claude", "Claude"),
    ("qwen", "Qwen Code"),
    ("kimi", "Kimi"),
    ("opencode", "OpenCode"),
    ("hermes", "Hermes"),
    ("grok", "Grok Build"),
    ("omp", "OMP"),
    ("pi", "Pi"),
    ("cursor", "Cursor"),
    ("minimax", "MiniMax Code"),
    ("devin", "Devin"),
    ("antigravity", "Antigravity"),
    ("terminal", "Terminal"),
];
const KEYS: [(&str, &str); 9] = [
    ("ctrl-c", "Ctrl C"),
    ("enter", "Enter"),
    ("up", "↑"),
    ("down", "↓"),
    ("left", "←"),
    ("right", "→"),
    ("tab", "Tab"),
    ("backspace", "⌫"),
    ("escape", "Esc"),
];
const PINS: &str = "canvastty.mobile.pins.v1";

fn window() -> web_sys::Window {
    web_sys::window().unwrap()
}
fn document() -> Document {
    window().document().unwrap()
}
fn element(id: &str) -> HtmlElement {
    document().get_element_by_id(id).unwrap().unchecked_into()
}
fn visible(id: &str, on: bool) {
    element(id).set_hidden(!on)
}
fn enabled(id: &str, on: bool) {
    let e = element(id);
    if on {
        let _ = e.remove_attribute("disabled");
    } else {
        let _ = e.set_attribute("disabled", "");
    }
}
fn set_text(id: &str, text: &str) {
    element(id).set_text_content(Some(text))
}
fn alert(text: &str) {
    set_text("alert", text);
    visible("alert", !text.is_empty())
}
fn draft() -> HtmlTextAreaElement {
    element("message").unchecked_into()
}
fn input(id: &str) -> HtmlInputElement {
    element(id).unchecked_into()
}
fn select(id: &str) -> HtmlSelectElement {
    element(id).unchecked_into()
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn date(v: &Value) -> String {
    v.as_f64().filter(|n| *n > 0.).map_or_else(
        || "Unknown start".into(),
        |n| {
            js_sys::Date::new(&n.into())
                .to_locale_string("default", &JsValue::UNDEFINED)
                .into()
        },
    )
}
fn meta(row: &Value) -> String {
    let label = PROVIDERS
        .iter()
        .find(|(p, _)| row["provider"] == *p)
        .map_or("Terminal", |(_, s)| *s);
    let status = match text(&row["status"]) {
        "working" => "Working",
        "needs_approval" => "Needs attention",
        "done" => "Done",
        "failed" => "Failed",
        "unavailable" => "Activity unknown",
        _ => "Ready",
    };
    format!("{label} · {status}")
}
fn options(available: Option<&Value>) -> String {
    PROVIDERS
        .iter()
        .filter(|(key, _)| available.is_none_or(|v| v[*key] == true))
        .map(|(id, label)| format!("<option value=\"{id}\">{label}</option>"))
        .collect()
}

#[derive(Default)]
struct Ui {
    client: Option<Client>,
    connected: bool,
    overview: Value,
    pins: Vec<String>,
    selected: String,
    menu: bool,
    raw: bool,
    busy: bool,
    polling: bool,
    generation: u64,
    delay: i32,
    timer: Option<i32>,
    last_list: String,
    terminal: terminal::Terminal,
}
thread_local! {
    static APP:RefCell<Ui>=RefCell::new(Ui::default());
    static TICK:Closure<dyn Fn()>=Closure::new(poll);
}
fn update<T>(f: impl FnOnce(&mut Ui) -> T) -> T {
    APP.with(|cell| f(&mut cell.borrow_mut()))
}

impl Ui {
    fn schedule(&mut self, ms: i32) {
        if let Some(id) = self.timer.take() {
            window().clear_timeout_with_handle(id)
        }
        if !document().hidden() && self.client.is_some() {
            self.timer = TICK.with(|cb| {
                window()
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        cb.as_ref().unchecked_ref(),
                        ms,
                    )
                    .ok()
            });
        }
    }
    fn connection(&self) {
        let label = match &self.client {
            None => "Not paired",
            Some(c) if c.pending() => "Awaiting desktop approval",
            _ if self.connected => "Connected",
            _ => "Reconnecting",
        };
        let el = element("connection");
        el.set_class_name(if self.connected {
            "connection online"
        } else {
            "connection"
        });
        el.set_text_content(Some(label));
    }
    fn page(&mut self) {
        self.connection();
        alert("");
        visible("menu", false);
        let body = element("body");
        match &self.client {
            None => {
                body.set_inner_html(r#"<section class="pair-card"><h2>Pair this browser</h2><p>On the desktop, enable the companion, choose shared sessions and open a six-digit pairing code. Approval is required on the desktop.</p>
                <form id="pair"><p>Host: <code id="host"></code>. To pair a different desktop, open its own Tailscale HTTPS or USB loopback /mobile/ address first.</p>
                <label>Six-digit code<input id="pin" type="text" inputmode="numeric" pattern="[0-9]{6}" maxlength="6" autocomplete="one-time-code" required></label>
                <button class="primary" id="request">Request pairing</button></form></section>"#);
                set_text("host", &window().location().origin().unwrap_or_default());
                if client::origin().is_err() {
                    alert(client::UNTRUSTED);
                    enabled("request", false)
                }
            }
            Some(c) if c.pending() => {
                body.set_inner_html(r#"<section class="pair-card"><h2>Waiting for approval</h2><p>Approve this browser in CanvasTTY on the desktop. This page checks the request while it is visible and resumes after reopening.</p><button id="forget">Forget this request</button></section>"#);
                self.schedule(0)
            }
            _ => {
                body.set_inner_html(include_str!("connected.html"));
                select("providers").set_inner_html(&format!(
                    "<option value=\"all\">All providers</option>{}",
                    options(None)
                ));
                element("keys").set_inner_html(&KEYS.iter().map(|(k,label)|format!(r#"<button type="button" aria-label="{k}" id="key-{k}">{label}</button>"#)).collect::<String>());
                visible("menu", true);
                self.toggle(true);
                self.schedule(0);
            }
        }
    }
    fn toggle(&mut self, open: bool) {
        self.menu = open;
        visible("backdrop", open);
        element("session-menu").set_class_name(if open { "sidebar menu-open" } else { "sidebar" });
        let _ = element("menu").set_attribute("aria-expanded", if open { "true" } else { "false" });
        set_text("menu", if open { "Close menu" } else { "Sessions" });
    }
    fn reset_output(&mut self) {
        self.generation += 1;
        self.terminal = Default::default();
        set_text("text", "Waiting for session output…");
        set_text("screen", "");
        visible("gap", false);
        visible("terminal", self.raw);
        visible("text", !self.raw);
        for (id, on) in [("raw", self.raw), ("readable", !self.raw)] {
            let _ = element(id).set_attribute("aria-pressed", if on { "true" } else { "false" });
        }
    }
    fn choose(&mut self, id: String) {
        if self.selected != id {
            self.selected = id;
            self.reset_output();
            draft().set_value("");
            visible("rename-form", false);
        }
    }
    fn rows(&self) -> &[Value] {
        self.overview["sessions"]
            .as_array()
            .map_or(&[], Vec::as_slice)
    }
    fn current(&self) -> Option<&Value> {
        self.rows().iter().find(|row| row["id"] == self.selected)
    }
    fn list(&mut self) {
        let filter = select("providers").value();
        let mut rows = self
            .rows()
            .iter()
            .filter(|v| filter == "all" || v["provider"] == filter)
            .collect::<Vec<_>>();
        let pinned = |v: &Value| self.pins.iter().any(|id| v["id"] == *id);
        rows.sort_by_key(|v| {
            std::cmp::Reverse((pinned(v), v["startedAt"].as_i64().unwrap_or_default()))
        });
        let mut html = String::new();
        for (idx, label) in ["Attention", "Working", "Other sessions · recent first"]
            .iter()
            .enumerate()
        {
            let mut any = false;
            for row in rows.iter().filter(|v| match text(&v["status"]) {
                "needs_approval" | "failed" => idx == 0,
                "working" => idx == 1,
                _ => idx == 2,
            }) {
                if !any {
                    any = true;
                    let _ = write!(
                        &mut html,
                        "<section class=\"session-group\"><h3>{label}</h3>"
                    );
                }
                let id = escape(text(&row["id"]));
                let title = escape(text(&row["title"]));
                let selected = row["id"] == self.selected;
                let pin = pinned(row);
                let _ = write!(
                    &mut html,
                    r#"<div class="session-item{}"><button class="session-select" data-select="{id}" aria-current="{selected}"><span class="session-title">{title}</span><span class="session-meta">{}</span><span class="session-meta">{}</span></button><button class="pin" data-pin="{id}" aria-label="{} {title}" aria-pressed="{pin}">{}</button></div>"#,
                    if selected { " active" } else { "" },
                    meta(row),
                    escape(&date(&row["startedAt"])),
                    if pin { "Unpin" } else { "Pin" },
                    if pin { "★" } else { "☆" }
                );
            }
            if any {
                html.push_str("</section>")
            }
        }
        if rows.is_empty() {
            html = if self.rows().is_empty() {
                "<p class=\"muted\">No sessions shared yet. Select sessions on the desktop.</p>"
            } else {
                "<p class=\"muted\">No sessions for this provider.</p>"
            }
            .into()
        }
        if html != self.last_list {
            element("sessions").set_inner_html(&html);
            self.last_list = html;
        }
    }
    fn buttons(&self) {
        let ready = self.connected && !self.busy;
        let active = ready
            && self.current().is_some_and(|s| s["exitCode"].is_null())
            && self.overview["permissions"]["allowInput"] == true;
        enabled("start", ready && !select("launch").value().is_empty());
        enabled("close", ready);
        enabled(
            "save",
            ready && !input("new-title").value().trim().is_empty(),
        );
        enabled("message", active);
        enabled("send", active && !draft().value().trim().is_empty());
        for (key, _) in KEYS {
            enabled(&format!("key-{key}"), active)
        }
    }
    fn render(&mut self) {
        self.connection();
        self.list();
        let permissions = &self.overview["permissions"];
        visible("create", permissions["allowCreate"] == true);
        let launcher = select("launch");
        let options = options(Some(&self.overview["providers"]));
        if launcher.inner_html() != options {
            let previous = launcher.value();
            launcher.set_inner_html(&options);
            let value = if previous.is_empty() {
                "terminal"
            } else {
                &previous
            };
            if self.overview["providers"][value] == true {
                launcher.set_value(value)
            }
        }
        let current = self.current();
        visible("empty", current.is_none());
        visible("session", current.is_some());
        if let Some(v) = current {
            set_text("title", text(&v["title"]));
            set_text("status", &meta(v));
            let mut start = format!("Started {}", date(&v["startedAt"]));
            if let Some(code) = v["exitCode"].as_i64() {
                let _ = write!(&mut start, " · Exit {code}");
            }
            set_text("started", &start);
            visible("rename", permissions["allowInput"] == true);
            visible("close", permissions["allowClose"] == true);
            visible("input", permissions["allowInput"] == true);
            if permissions["allowInput"] != true {
                visible("rename-form", false);
                draft().set_value("")
            }
        }
        self.buttons();
    }
    fn forget(&mut self) {
        client::forget();
        *self = Self {
            pins: std::mem::take(&mut self.pins),
            generation: self.generation + 1,
            ..Default::default()
        };
        self.page();
    }
}

fn poll() {
    let Some((client, generation)) = update(|ui| {
        if ui.polling || document().hidden() {
            return None;
        }
        let client = ui.client.clone()?;
        ui.polling = true;
        Some((client, ui.generation))
    }) else {
        return;
    };
    spawn_local(async move {
        let result = refresh(&client, generation).await;
        update(|ui| {
            ui.polling = false;
            if ui.generation != generation {
                ui.schedule(0);
                return;
            }
            if let Err(error) = result {
                ui.connected = false;
                ui.connection();
                if !client.pending() {
                    ui.buttons()
                }
                alert(error);
                ui.delay = (ui.delay * 2).clamp(2000, 30_000);
            } else {
                ui.delay = if client.pending() { 1000 } else { 2500 };
            }
            ui.schedule(ui.delay);
        })
    });
}

async fn refresh(client: &Client, generation: u64) -> wire::Result<()> {
    if client.pending() {
        let status = client.status().await?;
        return update(|ui| {
            if ui.generation != generation {
                return Ok(());
            }
            match text(&status["state"]) {
                "approved" => {
                    ui.client.as_mut().unwrap().approved()?;
                    ui.generation += 1;
                    ui.page();
                }
                "rejected" => {
                    ui.forget();
                    alert(
                        "The desktop rejected the request or the code expired. Start pairing again.",
                    )
                }
                _ => alert(""),
            }
            Ok(())
        });
    }
    let overview = client.action(json!({"type":"sessions.overview"})).await?;
    let Some((id, raw, mut cursor)) = update(|ui| {
        if generation != ui.generation || document().hidden() {
            return None;
        }
        ui.overview = overview;
        ui.connected = true;
        if ui.current().is_none() {
            ui.choose(
                ui.rows()
                    .first()
                    .map_or_else(String::new, |s| text(&s["id"]).to_owned()),
            );
        }
        ui.render();
        if !ui.busy && ui.generation == generation {
            alert("")
        }
        if ui.selected.is_empty() || ui.generation != generation {
            return None;
        }
        Some((ui.selected.clone(), ui.raw, ui.terminal.cursor))
    }) else {
        return Ok(());
    };
    if raw {
        let mut pages = vec![];
        for _ in 0..4 {
            let page = client
                .action(json!({"type":"session.output","sessionId":id,"cursor":cursor}))
                .await?;
            if !update(|ui| generation == ui.generation) || document().hidden() {
                return Ok(());
            }
            cursor = page["offset"].as_u64();
            let more = page["hasMore"] == true;
            pages.push(page);
            if !more {
                break;
            }
        }
        update(|ui| ui.terminal.update(&pages))
    } else {
        let view = client
            .action(json!({"type":"session.read","sessionId":id}))
            .await?;
        if update(|ui| ui.generation == generation) && !document().hidden() {
            let el = element("text");
            let data = text(&view["body"]);
            let data = if data.is_empty() {
                "Waiting for session output…"
            } else {
                data
            };
            if el.text_content().as_deref() != Some(data) {
                let follow = el.scroll_height() - el.scroll_top() - el.client_height() < 20;
                el.set_text_content(Some(data));
                if follow {
                    el.set_scroll_top(el.scroll_height());
                }
            }
        }
    }
    Ok(())
}

fn act(ui: &mut Ui, action: Value) {
    if ui.busy || !ui.connected {
        return;
    }
    let Some(client) = ui.client.clone() else {
        return;
    };
    let generation = ui.generation;
    ui.busy = true;
    ui.buttons();
    alert("");
    spawn_local(async move {
        let result = client.action(action.clone()).await;
        update(|ui| {
            ui.busy = false;
            if ui.generation == generation {
                match result {
                    Ok(value) => {
                        match text(&action["type"]) {
                            "session.input" => draft().set_value(""),
                            "session.rename" => visible("rename-form", false),
                            "session.close" => {
                                ui.choose(String::new());
                                ui.toggle(true)
                            }
                            "session.create" => {
                                ui.choose(text(&value["id"]).to_string());
                                ui.toggle(false)
                            }
                            _ => (),
                        }
                        ui.schedule(0);
                    }
                    Err(error) => alert(&format!(
                        "Action outcome may be unknown. {error} Check the desktop before sending again."
                    )),
                }
            }
            if ui.client.as_ref().is_some_and(|c| !c.pending()) {
                ui.buttons()
            }
        })
    });
}
fn submit(ui: &mut Ui, id: &str) {
    match id {
        "pair" if !ui.busy => {
            let code = input("pin").value();
            ui.busy = true;
            enabled("request", false);
            set_text("request", "Pairing…");
            alert("");
            spawn_local(async move {
                let result = client::pair(code).await;
                update(|ui| {
                    ui.busy = false;
                    match result {
                        Ok(client) => {
                            ui.client = Some(client);
                            ui.page()
                        }
                        Err(_) => {
                            enabled("request", true);
                            set_text("request", "Request pairing");
                            alert(
                                "Pairing failed. Check the code and connection, or request a new code on the desktop.",
                            )
                        }
                    }
                });
            })
        }
        "create" => act(
            ui,
            json!({"type":"session.create","provider":select("launch").value()}),
        ),
        "rename-form" => act(
            ui,
            json!({"type":"session.rename","sessionId":ui.selected,"title":input("new-title").value().trim()}),
        ),
        "compose" => act(
            ui,
            json!({"type":"session.input","sessionId":ui.selected,"text":draft().value()}),
        ),
        _ => (),
    }
}
fn click(ui: &mut Ui, target: HtmlElement) {
    let id = target.id();
    match id.as_str() {
        "forget" => ui.forget(),
        "refresh" => ui.schedule(0),
        "menu" | "backdrop" => ui.toggle(!ui.menu),
        "readable" | "raw" if ui.raw != (id == "raw") => {
            ui.raw = id == "raw";
            ui.reset_output();
            ui.schedule(0)
        }
        "rename" => {
            input("new-title").set_value(&element("title").inner_text());
            visible("rename-form", true);
            ui.buttons();
            let _ = input("new-title").focus();
        }
        "cancel" => visible("rename-form", false),
        "close" => {
            if window()
                .confirm_with_message(&format!(
                    "Close {} on the desktop?",
                    element("title").inner_text()
                ))
                .unwrap_or(false)
            {
                act(ui, json!({"type":"session.close","sessionId":ui.selected}))
            }
        }
        _ => {
            if let Some(s) = target.get_attribute("data-select") {
                ui.choose(s);
                ui.toggle(false);
                ui.render();
                ui.schedule(0);
            } else if let Some(s) = target.get_attribute("data-pin") {
                if ui.pins.contains(&s) {
                    ui.pins.retain(|v| v != &s)
                } else {
                    ui.pins.push(s)
                }
                let _ = client::store(PINS, &json!(ui.pins));
                ui.list();
            } else if let Some(key) = id.strip_prefix("key-") {
                act(
                    ui,
                    json!({"type":"session.key","key":key,"sessionId":ui.selected}),
                )
            }
        }
    }
}

fn event(e: Event) {
    let name = e.type_();
    if name == "visibilitychange" {
        update(|ui| ui.schedule(0));
        return;
    }
    if name == "keydown" {
        if e.unchecked_ref::<web_sys::KeyboardEvent>().key() == "Escape" {
            update(|ui| {
                if ui.menu {
                    ui.toggle(false)
                }
            });
        }
        return;
    }
    let Some(el) = e.target().and_then(|v| v.dyn_into::<HtmlElement>().ok()) else {
        return;
    };
    update(|ui| match name.as_str() {
        "click" => {
            if let Ok(Some(target)) = el.closest("button,#backdrop") {
                click(ui, target.unchecked_into());
            }
        }
        "submit" => {
            e.prevent_default();
            submit(ui, &el.id())
        }
        "change" if el.id() == "providers" => ui.list(),
        "input" if el.id() == "pin" => {
            let pin = input("pin");
            let value = pin.value();
            if !value.bytes().all(|b| b.is_ascii_digit()) {
                pin.set_value(
                    &value
                        .chars()
                        .filter(char::is_ascii_digit)
                        .take(6)
                        .collect::<String>(),
                );
            }
        }
        "input" if matches!(el.id().as_str(), "message" | "new-title" | "launch") => ui.buttons(),
        _ => (),
    });
}

#[wasm_bindgen(start)]
pub fn boot() {
    let handler = Closure::wrap(Box::new(event) as Box<dyn FnMut(Event)>);
    let doc = document();
    for name in [
        "click",
        "submit",
        "input",
        "change",
        "keydown",
        "visibilitychange",
    ] {
        doc.add_event_listener_with_callback(name, handler.as_ref().unchecked_ref())
            .unwrap()
    }
    handler.forget();
    update(|ui| {
        ui.client = Client::load_saved();
        ui.pins = client::load(PINS)
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default();
        ui.page();
    });
}
