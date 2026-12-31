//! One approved operation against the current top-level browser document.
use crate::{browser::Browser, control::redact::masked_tail, *};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::sync::mpsc;
type Reply = Result<Value, String>;
pub const ACTIONS: [&str; 13] = [
    "browser_observe",
    "browser_read_page",
    "browser_click",
    "browser_hover",
    "browser_type",
    "browser_press",
    "browser_select",
    "browser_scroll",
    "browser_drag",
    "browser_wait_for",
    "browser_screenshot",
    "browser_download_wait",
    "browser_upload",
];
pub(crate) fn bootstrap() -> String {
    // Only the generated bindings, bundled Rust module and JSON data cross the WebView boundary.
    let bindings = include_str!("../assets/dom/canvas.js");
    let module = STANDARD.encode(include_bytes!("../assets/dom/canvas_bg.wasm"));
    format!(
        r#"{bindings}
        const bytes=Uint8Array.from(atob("{module}"),c=>c.charCodeAt(0));
        wasm_bindgen.initSync({{module:bytes}});"#
    )
}
fn script(command: &Value) -> String {
    let boot = bootstrap();
    let request = json!(command.to_string());
    format!(
        r#"(()=>{{try{{
        {boot}
        return wasm_bindgen.perform({request});
    }}catch(e){{return '{{"error":"Page automation unavailable"}}'}}}})()"#
    )
}
#[cfg(not(windows))]
pub(crate) fn idle_probe(web: &wry::WebView, ctx: &Context) -> Option<mpsc::Receiver<bool>> {
    let (tx, rx) = mpsc::sync_channel(1);
    let repaint = ctx.clone();
    let probe = script(&json!({"tool":"canvastty_idle_check"}));
    web.evaluate_script_with_callback(&probe, move |raw| {
        let _ = tx.try_send(response(&raw).is_ok_and(|v| v["matched"] == true));
        repaint.request_repaint();
    })
    .ok()?;
    Some(rx)
}
pub(crate) fn engine_script(command: &Value) -> Option<String> {
    let fields: &[&str] = match command["tool"].as_str()? {
        "browser_observe" | "browser_read_page" => &["cursor", "limit"],
        "browser_click" | "browser_hover" => &["ref"],
        "browser_type" => &["ref", "text", "mode"],
        "browser_select" => &["ref", "values"],
        "browser_press" => &["ref", "key"],
        "browser_scroll" => &["direction", "deltaX", "deltaY"],
        "browser_wait_for" if command["args"]["condition"] != "download" => &["condition", "value"],
        _ => return None,
    };
    let mut scoped = json!({"tool":command["tool"],"tab":command["tab"],"revision":command["revision"],
        "engineLayout":command["engineLayout"],"args":{}});
    for key in fields {
        if let Some(value) = command["args"].get(*key) {
            scoped["args"][key] = value.get("ref").unwrap_or(value).clone();
        }
    }
    Some(script(&scoped))
}
pub(crate) fn response(raw: &str) -> Reply {
    if raw.len() > 124_000 {
        return Err("Page output too large".into());
    }
    let mut data: Value = serde_json::from_str(raw).map_err(|_| "Invalid browser response")?;
    if let Some(s) = data.as_str() {
        data = serde_json::from_str(s).map_err(|_| "Invalid document")?
    }
    if !data.is_object() {
        return Err("Browser returned no document".into());
    }
    if let Some(e) = data["error"].as_str() {
        return Err(clean(e));
    }
    let mut filtered = json!({});
    if let Some(s) = data["title"].as_str() {
        filtered["title"] = json!(clean(s));
    }
    if let Some(s) = data["text"].as_str() {
        filtered["text"] = json!(masked_tail(s, 16_000));
    }
    if let Some(s) = data["matched"].as_bool() {
        filtered["matched"] = json!(s);
    }
    if let Some(s) = data["nextCursor"].as_str().filter(|s| s.len() <= 256) {
        filtered["nextCursor"] = json!(s);
    }
    if let Some(rows) = data["elements"].as_array() {
        let mut elements = vec![];
        for item in rows.iter().take(500) {
            let Some(reference) = item["ref"].as_str().filter(|s| s.len() <= 256) else {
                continue;
            };
            let mut rect = json!({});
            for k in ["x", "y", "width", "height"] {
                rect[k] = json!(item["bounds"][k].as_f64().unwrap_or_default())
            }
            let mut row = json!({"ref":reference,"role":clean(item["role"].as_str().unwrap_or_default()),"name":clean(item["name"].as_str().unwrap_or_default()),"disabled":item["disabled"]==true});
            if item["bounds"].is_object() {
                row["bounds"] = rect;
            }
            elements.push(row);
        }
        filtered["elements"] = json!(elements);
    }
    if filtered.to_string().len() > 92_000 {
        return Err("Reduce the page limit".into());
    }
    Ok(filtered)
}
fn clean(s: &str) -> String {
    masked_tail(s, 256)
}
pub(crate) fn screenshot(image: Option<ColorImage>) -> Reply {
    let image = image.ok_or("No tab preview")?;
    let [w, h] = image.size;
    if w == 0 || h == 0 || w.max(h) > 16_384 || w * h > 16_000_000 {
        return Err("Invalid tab size".into());
    }
    let rgb = image::RgbImage::from_fn(w as u32, h as u32, |x, y| {
        image::Rgb(
            image[(x as usize, y as usize)].to_array()[..3]
                .try_into()
                .unwrap(),
        )
    });
    for max in [980., 720., 480., 300.] {
        let scale = (max / w.max(h) as f64).min(1.);
        let (x, y) = (
            ((w as f64 * scale) as u32).max(1),
            ((h as f64 * scale) as u32).max(1),
        );
        let frame = image::imageops::thumbnail(&rgb, x, y);
        let mut jpg = vec![];
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 77)
            .encode_image(&frame)
            .map_err(|e| e.to_string())?;
        if jpg.len() <= 75_000 {
            return Ok(json!({"image":STANDARD.encode(&jpg),"width":x,"height":y}));
        }
    }
    Err("Screenshot exceeds message limit".into())
}

pub(crate) fn duo_page(
    web: &wry::WebView,
    ctx: &Context,
    address: &str,
    stamp: Option<&str>,
    events: &Value,
    until: Instant,
) -> Result<mpsc::Receiver<Option<String>>, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    let remaining = until
        .saturating_duration_since(Instant::now())
        .as_millis()
        .min(1500);
    let expires = chrono::Utc::now().timestamp_millis() + remaining as i64;
    let query = script(
        &json!({"tool":"canvastty_duo_page","address":address,"stamp":stamp,"events":events,"until":expires}),
    );
    let repaint = ctx.clone();
    web.evaluate_script_with_callback(&query, move |raw| {
        let marker = (|| {
            if raw.len() > 512 {
                return None;
            }
            let mut data: Value = serde_json::from_str(&raw).ok()?;
            if let Some(encoded) = data.as_str() {
                data = serde_json::from_str(encoded).ok()?
            }
            data["stamp"]
                .as_str()
                .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned)
        })();
        let _ = tx.try_send(marker);
        repaint.request_repaint();
    })
    .map_err(|_| "Page request unavailable")?;
    Ok(rx)
}

pub struct Task {
    key: (u64, u64),
    engine: bool,
    revealing: bool,
    engine_origin: Option<String>,
    until: Instant,
    replay: Instant,
    pending: Option<mpsc::Receiver<Reply>>,
    download: Option<crate::downloads::Wait>,
    pub upload: Option<crate::upload::Upload>,
}
impl Task {
    pub fn background(&self) -> bool {
        self.engine && !self.revealing
    }
    pub fn recover_read(&mut self, browser: &mut Browser, tool: &str, args: &Value) -> bool {
        let Some(origin) = self.engine_origin.as_deref() else {
            return false;
        };
        if self.background()
            && matches!(tool, "browser_observe" | "browser_read_page")
            && args.get("cursor").is_none()
            && args.get("expectedRevision").is_none()
            && browser.retry_read(self.key.0, origin)
        {
            self.revealing = true;
            self.pending = None;
            return true;
        }
        false
    }
    pub fn approved(
        browser: &Browser,
        tool: &str,
        args: &Value,
        project: &std::path::Path,
    ) -> Result<Self, String> {
        let mut task = Self::new(browser, tool, args)?;
        if tool == "browser_upload" {
            task.upload = Some(crate::upload::Upload::select(
                project,
                args,
                browser.current_origin(),
            )?);
            task.until = Instant::now() + Duration::from_secs(50);
        }
        Ok(task)
    }
    pub fn new(browser: &Browser, tool: &str, args: &Value) -> Result<Self, String> {
        if !ACTIONS.contains(&tool) || !args.is_object() {
            return Err("Unsupported page action".into());
        }
        let target = browser.agent_target(args);
        let key = match target {
            Some(key) => key,
            None => browser.current_page()?,
        };
        browser.touch(key.0);
        if let Some(tab) = args.get("tabId")
            && tab.as_str().and_then(|s| s.parse::<u64>().ok()) != Some(key.0)
        {
            return Err("Activate the requested tab first".into());
        }
        if let Some(v) = args.get("expectedRevision")
            && v.as_u64() != Some(key.1)
        {
            return Err("STALE_REF".into());
        }
        for name in ["ref", "targetRef"] {
            if let Some(v) = args.get(name)
                && v.is_object()
                && (v
                    .get("tabId")
                    .is_some_and(|t| t.as_str().and_then(|s| s.parse::<u64>().ok()) != Some(key.0))
                    || v.get("documentRevision")
                        .is_some_and(|rev| rev.as_u64() != Some(key.1)))
            {
                return Err("STALE_REF".into());
            }
        }
        let now = Instant::now();
        let mut revealing = false;
        if target.is_some()
            && let Some((engine, _)) = browser.engine_tab(key.0)
            && (matches!(
                tool,
                "browser_screenshot" | "browser_download_wait" | "browser_upload" | "browser_drag"
            ) || tool == "browser_wait_for" && args["condition"] == "download")
        {
            engine.reveal.set(true);
            if matches!(tool, "browser_upload" | "browser_drag") {
                return Err("STALE_REF: observe this tab in the native browser first".into());
            }
            revealing = true;
        }
        let timeout = args["timeoutMs"]
            .as_u64()
            .unwrap_or(15_000)
            .clamp(50, 50_000);
        Ok(Self {
            key,
            engine: target.is_some(),
            revealing,
            engine_origin: target.map(|_| browser.target_origin(args)),
            until: now + Duration::from_millis(timeout),
            replay: now,
            pending: None,
            download: (tool == "browser_download_wait"
                || tool == "browser_wait_for" && args["condition"] == "download")
                .then(|| browser.download_wait(key.0)),
            upload: None,
        })
    }
    pub fn poll(
        &mut self,
        browser: &Browser,
        ctx: &Context,
        tool: &str,
        args: &Value,
    ) -> Option<Reply> {
        let now = Instant::now();
        if now >= self.until {
            return Some(Err("Page operation timed out".into()));
        }
        browser.touch(self.key.0);
        let mut remote = None;
        if self.engine {
            ctx.request_repaint_after(Duration::from_millis(80));
            if let Some((driver, revision)) = browser.engine_tab(self.key.0) {
                if self.revealing || !driver.ready {
                    return None;
                }
                if revision != self.key.1 {
                    if tool != "browser_wait_for" {
                        return Some(Err("STALE_REF".into()));
                    }
                    self.pending = None;
                    self.key.1 = revision;
                }
                remote = Some(driver);
            } else {
                if !self.revealing || !browser.current_page().is_ok_and(|key| key.0 == self.key.0) {
                    return Some(Err("STALE_REF".into()));
                }
                browser.visible_web()?;
                if self.engine_origin.as_deref() != Some(browser.current_origin().as_str()) {
                    return Some(Err("STALE_REF".into()));
                }
                self.key = browser.current_page().ok()?;
                self.engine = false;
                self.revealing = false;
            }
        }
        if let Some(wait) = &self.download {
            if !browser.has_tab(self.key.0) {
                return Some(Err("STALE_REF".into()));
            }
            if let Some(result) = browser.download_result(wait) {
                return Some(Ok(result));
            }
            ctx.request_repaint_after(Duration::from_millis(125));
            return None;
        }
        if remote.is_none() && browser.current_page().ok() != Some(self.key) {
            #[cfg(feature = "visual-tests")]
            eprintln!(
                "Document changed from {:?} to {:?}",
                self.key,
                browser.current_page()
            );
            if tool == "browser_wait_for" && browser.current_page().is_ok_and(|k| k.0 == self.key.0)
            {
                self.key = browser.current_page().unwrap();
                self.pending = None
            } else {
                return Some(Err("STALE_REF".into()));
            }
        }
        if remote.is_none()
            && let Some(dialog) = browser.dialog()
        {
            return Some(Ok(
                json!({"dialog":dialog,"tabId":self.key.0.to_string(),"documentRevision":self.key.1}),
            ));
        }
        ctx.request_repaint_after(Duration::from_millis(80));
        if let Some(rx) = &self.pending {
            return match rx.try_recv() {
                Ok(Ok(mut v)) => {
                    if self.upload.as_ref().is_some_and(|u| u.pending()) {
                        self.pending = None;
                        ctx.request_repaint();
                        return None;
                    }
                    if tool == "browser_wait_for" && v["matched"] != true {
                        self.pending = None;
                        self.replay = now + Duration::from_millis(260);
                        return None;
                    }
                    v["tabId"] = json!(self.key.0.to_string());
                    v["documentRevision"] = json!(self.key.1);
                    v["revision"] = json!(self.key.1);
                    v["url"] = json!(browser.target_origin(args));
                    if self.engine_origin.is_some() && !self.engine {
                        v["notice"] = json!(
                            "This tab moved to the native browser. Use fresh element references."
                        );
                    }
                    Some(Ok(v))
                }
                Ok(Err(e)) => Some(Err(e)),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("Tab closed".into())),
                Err(mpsc::TryRecvError::Empty) => None,
            };
        }
        if now < self.replay {
            return None;
        }
        if let Some(driver) = remote {
            let (tx, rx) = mpsc::sync_channel(1);
            let command =
                json!({"tool":tool,"tab":self.key.0.to_string(),"revision":self.key.1,"args":args});
            if let Err(error) = driver.send(crate::browser::engine::Job::Page(command, tx)) {
                return Some(Err(error));
            }
            self.pending = Some(rx);
            return None;
        }
        let web = browser.visible_web()?;
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending = Some(rx);
        let ctx = ctx.clone();
        if tool == "browser_screenshot" {
            crate::tab_preview::take(web, move |img| {
                std::thread::spawn(move || {
                    let _ = tx.try_send(screenshot(img));
                    ctx.request_repaint();
                });
            });
        } else {
            let mut command =
                json!({"tool":tool,"tab":self.key.0.to_string(),"revision":self.key.1});
            if tool == "browser_upload" {
                let Some(files) = self.upload.as_mut() else {
                    return Some(Err("File selection required".into()));
                };
                command["args"] = json!({"ref":args["ref"]});
                command["block"] = match files.block(&browser.current_origin()) {
                    Ok(v) => v,
                    Err(e) => return Some(Err(e.into())),
                };
            } else {
                command["args"] = args.clone();
            }
            let command = script(&command);
            if let Err(e) = web.evaluate_script_with_callback(&command, move |result| {
                let _ = tx.try_send(response(&result));
                ctx.request_repaint()
            }) {
                return Some(Err(e.to_string()));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn returns_only_bounded_public_fields() {
        let v=response(r#"{"text":"Example TOKEN=secret123","cookies":["private"],"elements":[{"ref":"1:2","name":"Name","value":"private"}]}"#).unwrap();
        let raw = v.to_string();
        assert!(!raw.contains("private") && !raw.contains("secret123"));
        assert_eq!(v["elements"][0]["name"], "Name");
        assert!(response("null").is_err());
    }
    #[test]
    fn limits_image_for_transport() {
        let v = screenshot(Some(ColorImage::filled([1280, 720], ACCENT))).unwrap();
        assert!(v["width"].as_u64().unwrap() <= 980);
        let bytes = STANDARD.decode(v["image"].as_str().unwrap()).unwrap();
        assert!(bytes.len() <= 75_000);
        assert!(image::load_from_memory(&bytes).is_ok());
    }
}
