//! Containerized Pi has a PTY, but no path to the desktop executable or its IPC socket.
#[path = "../src/pi.rs"]
mod pi;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "node:fs")]
extern "C" {
    #[wasm_bindgen(catch,js_name=existsSync)]
    fn exists(path: &str) -> Result<bool, JsValue>;
}
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch,js_namespace=["process","stdout"])]
    fn write(text: &str) -> Result<(), JsValue>;
}

#[wasm_bindgen]
pub fn activate(api: JsValue, channel: String) -> Result<(), JsValue> {
    pi::bind(api, move |event, id, manager| {
        if id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
            let state = if event == "UserPromptSubmit" {
                "working"
            } else {
                "idle"
            };
            let empty = pi::read(&manager, "getSessionFile")
                .is_some_and(|p| !p.is_empty() && exists(&p) == Ok(false));
            let msg = String::from("\u{1b}]7501;app=")
                + &channel
                + ":state="
                + state
                + ":session="
                + &id
                + ":empty=";
            let _ = write(&(msg + if empty { "1\u{7}" } else { "0\u{7}" }));
        }
        js_sys::Promise::resolve(&JsValue::UNDEFINED)
    })
}
