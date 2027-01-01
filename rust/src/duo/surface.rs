//! v2.2.2 DuoRemoteBrowser protocol. Page requests are distinct from file replies.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod host;
pub(super) mod legacy;
pub(super) mod navigation;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
pub(super) use host::Host;
const PREFIX: &str = "data:image/jpeg;base64,";
const KEYS: &[&str] = &[
    "Enter",
    "Backspace",
    "Delete",
    "ArrowLeft",
    "ArrowRight",
    "Home",
    "End",
    "ArrowUp",
    "ArrowDown",
    "PageUp",
    "PageDown",
];
const POLL: Duration = Duration::from_millis(450);

fn decode(frame: &Value, expected: &str) -> Option<ColorImage> {
    if frame["tabId"] != expected {
        return None;
    }
    decode_image(frame)
}
fn decode_image(frame: &Value) -> Option<ColorImage> {
    let jpg = frame["image"]
        .as_str()
        .filter(|s| s.len() <= 400_000)?
        .strip_prefix(PREFIX)?;
    let bytes = STANDARD.decode(jpg).ok()?;
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let rgba = reader.decode().ok()?.into_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 || w.saturating_mul(h) > 4_194_304 {
        return None;
    }
    Some(ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        rgba.as_raw(),
    ))
}

#[derive(Default)]
pub(super) struct Guest {
    id: String,
    view: bool,
    can_input: bool,
    input: bool,
    input_pending: Option<Instant>,
    composing: bool,
    queue: std::collections::VecDeque<Value>,
    pending: Option<Instant>,
    next: Option<Instant>,
    last: Option<Instant>,
    failed: bool,
    fresh: Option<ColorImage>,
    texture: Option<TextureHandle>,
    area: Option<Rect>,
}
impl Guest {
    pub(super) fn receive(&mut self, browser: &Value) {
        let id = browser["activeTabId"]
            .as_str()
            .filter(|id| {
                !id.is_empty()
                    && id.len() <= 160
                    && !id.chars().any(char::is_control)
                    && browser["duoFrameAvailable"] != false
                    && browser["visible"] != false
                    && browser["tabs"].as_array().is_some_and(|a| {
                        a.iter().take(24).any(|t| {
                            t["id"] == *id
                                && !crate::browser::public_url(t["url"].as_str().unwrap_or(""))
                                    .is_empty()
                        })
                    })
            })
            .unwrap_or_default();
        if self.id != id {
            *self = Self {
                id: id.into(),
                ..Default::default()
            }
        }
        self.can_input = !self.id.is_empty() && browser["duoInputAllowed"] != false;
        if !self.can_input {
            self.revoke_input();
        }
    }
    pub(super) fn revoke_input(&mut self) {
        self.queue.clear();
        self.input_pending = None;
        self.composing = false;
        self.input = false;
        self.area = None
    }
    fn hide(&mut self) {
        self.view = false;
        self.revoke_input();
        self.texture = None;
        self.fresh = None;
        self.last = None;
        self.next = None;
        self.pending = None;
    }
    pub(super) fn reply(&mut self, channel: &str, value: &Value, ok: bool) {
        if !self.view {
            return;
        }
        if channel == "browser-input" {
            self.input_pending = None;
            if !ok {
                self.revoke_input();
                self.failed = true
            }
            return;
        }
        if self.pending.take().is_none() {
            return;
        }
        self.next = Some(Instant::now() + POLL);
        self.fresh = ok.then(|| decode(value, &self.id)).flatten();
        self.failed = self.fresh.is_none();
        if self.failed {
            self.revoke_input();
            self.texture = None;
            self.last = None;
        } else {
            self.last = Some(Instant::now())
        }
    }
    pub(super) fn take_area(&mut self) -> Option<Rect> {
        self.area.take()
    }
    fn poll(&mut self, link: &Link, ctx: &Context) {
        if self
            .pending
            .is_some_and(|t| t.elapsed() > Duration::from_secs(7))
        {
            self.hide();
            self.failed = true;
            return;
        }
        if self.pending.is_none() && self.next.is_none_or(|t| t <= Instant::now()) {
            if link
                .send(json!({"action":"resource","channel":"browser-frame","args":[]}))
                .is_err()
            {
                self.hide();
                self.failed = true;
                return;
            }
            self.pending = Some(Instant::now());
        }
        ctx.request_repaint_after(self.next.map_or(POLL, |t| {
            t.saturating_duration_since(Instant::now())
                .clamp(Duration::from_millis(80), POLL)
        }));
    }
    fn send(&mut self, link: &Link, events: Vec<Value>, grant: u64) {
        if !self.input
            || self
                .last
                .is_none_or(|t| t.elapsed() > Duration::from_secs(4))
        {
            return;
        }
        if self.queue.len() + events.len() > 256
            || self
                .input_pending
                .is_some_and(|t| t.elapsed() > Duration::from_secs(7))
        {
            self.revoke_input();
            self.failed = true;
            return;
        }
        self.queue.extend(events);
        if self.queue.is_empty() || self.input_pending.is_some() {
            return;
        }
        let mut bytes = 0;
        let count = self
            .queue
            .iter()
            .take(32)
            .take_while(|v| {
                bytes += serde_json::to_vec(*v).map_or(32769, |data| data.len() + 1);
                bytes <= 32768
            })
            .count();
        let events: Vec<_> = self.queue.drain(..count).collect();
        let command = json!({"action":"resource","channel":"browser-input","args":[self.id,events],"grant":grant});
        if count == 0 || link.send(command).is_err() {
            self.revoke_input();
            self.failed = true;
        } else {
            self.input_pending = Some(Instant::now())
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, manage: bool, l: usize) {
        if !self.view {
            if ui.button(["Показать страницу", "View page"][l]).clicked() {
                self.view = true;
                self.failed = false;
            }
        } else {
            if ui.button(["Скрыть", "Hide"][l]).clicked() {
                self.hide();
                return;
            }
            if manage
                && self.can_input
                && self.texture.is_some()
                && ui.checkbox(&mut self.input, ["Ввод", "Input"][l]).changed()
                && !self.input
            {
                self.revoke_input();
            }
        }
        if self.failed {
            ui.weak(["Страница недоступна", "Page unavailable"][l]);
        }
    }

    fn input_events(&mut self, ui: &mut Ui, display: Rect, grant: u64) -> Vec<Value> {
        let hit = ui.interact(
            display,
            Id::new(("duo-browser", &self.id, grant)),
            Sense::click(),
        );
        let mut events = Vec::new();
        if let Some(at) = hit.hover_pos().filter(|p| display.contains(*p)) {
            let pos = (at - display.min) / display.size();
            if hit.clicked() {
                hit.request_focus();
                for kind in ["mouseDown", "mouseUp"] {
                    events.push(json!({"type":kind,"button":"left","x":pos.x,"y":pos.y}));
                }
            }
            let delta = ui.input(|i| i.raw_scroll_delta);
            if delta != Vec2::ZERO {
                let dx = delta.x.clamp(-2000., 2000.);
                let dy = delta.y.clamp(-2000., 2000.);
                events
                    .push(json!({"type":"mouseWheel","deltaX":dx,"deltaY":dy,"x":pos.x,"y":pos.y}));
            }
        }
        if hit.lost_focus() {
            events.push(json!({"type":"release"}));
            self.composing = false;
        }
        if hit.has_focus() {
            let border = (2., ui.visuals().selection.stroke.color);
            ui.painter()
                .rect_stroke(display, 0., border, StrokeKind::Inside);
            ui.input(|input| self.keyboard(&input.events, &mut events));
        }
        events
    }
    fn keyboard(&mut self, keys: &[eframe::egui::Event], events: &mut Vec<Value>) {
        use eframe::egui::Event as Input;
        let mut committed = None;
        for e in keys {
            let text = match e {
                Input::Ime(ImeEvent::Commit(s)) => {
                    self.composing = false;
                    committed = Some(s);
                    s
                }
                Input::Ime(ImeEvent::Preedit(s)) => {
                    self.composing = !s.is_empty();
                    continue;
                }
                Input::Ime(ImeEvent::Disabled | ImeEvent::Enabled) => {
                    self.composing = false;
                    continue;
                }
                Input::Text(s) if !self.composing && committed.take() != Some(s) => s,
                Input::Paste(s) => s,
                Input::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.is_none() && !self.composing => {
                    let name = match key {
                        Key::ArrowLeft => "ArrowLeft",
                        Key::ArrowRight => "ArrowRight",
                        Key::ArrowUp => "ArrowUp",
                        Key::ArrowDown => "ArrowDown",
                        _ => key.name(),
                    };
                    if KEYS.contains(&name) {
                        events.push(json!({"type":"keyDown","key":name}));
                        events.push(json!({"type":"keyUp","key":name}));
                    }
                    continue;
                }
                _ => continue,
            };
            let mut chunk = String::new();
            let mut units = 0;
            for c in text.chars() {
                if c.is_control() && !matches!(c, '\n' | '\t') {
                    continue;
                }
                if units + c.len_utf16() > 4096 {
                    events.push(json!({"type":"text","text":chunk}));
                    if events.len() > 256 {
                        return;
                    }
                    units = 0;
                    chunk.clear();
                }
                units += c.len_utf16();
                chunk.push(c);
            }
            if !chunk.is_empty() {
                events.push(json!({"type":"text","text":chunk}));
            }
            if events.len() > 256 {
                return;
            }
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        link: &Link,
        manage: bool,
        grant: u64,
        l: usize,
    ) {
        if self.id.is_empty()
            || rect.width() < 150.
            || rect.height() < 70.
            || !ui.is_rect_visible(rect)
        {
            return;
        }
        let focused = ui.input(|i| i.focused);
        if self
            .last
            .is_some_and(|t| t.elapsed() > Duration::from_secs(4))
        {
            self.texture = None;
            self.fresh = None;
            self.last = None;
        }
        if !manage || !focused || self.last.is_none() {
            self.revoke_input()
        }
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(rect));
            ui.horizontal_wrapped(|ui| self.toolbar(ui, manage && focused, l));
            if !self.view {
                return;
            }
            if focused {
                self.poll(link, ui.ctx());
            }
            if let Some(image) = self.fresh.take() {
                if let Some(tex) = self.texture.as_mut() {
                    tex.set(image, TextureOptions::LINEAR)
                } else {
                    self.texture = Some(ui.ctx().load_texture(
                        "duo-page",
                        image,
                        TextureOptions::LINEAR,
                    ))
                }
            }
            let Some(tex) = self.texture.as_ref() else {
                return;
            };
            let space = ui.available_rect_before_wrap();
            if !space.is_positive() {
                return;
            }
            let s = tex.size_vec2();
            let scale = (space.width() / s.x).min(space.height() / s.y);
            let display = Rect::from_center_size(space.center(), s * scale);
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
            ui.painter().image(tex.id(), display, uv, Color32::WHITE);
            if self.input {
                self.area = Some(display);
                let events = self.input_events(ui, display, grant);
                self.send(link, events, grant)
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guest_keyboard_translates_arrow_keys_and_chunks_unicode_paste_without_duplication() {
        use eframe::egui::Event as Input;
        let mut guest = Guest {
            id: "T".into(),
            input: true,
            view: true,
            last: Some(Instant::now()),
            ..Default::default()
        };
        let paste = "a".repeat(4095) + "🐈";
        let mut events = Vec::new();
        guest.keyboard(
            &[
                Input::Ime(ImeEvent::Commit("文".into())),
                Input::Text("文".into()),
                Input::Key {
                    key: Key::ArrowLeft,
                    physical_key: None,
                    modifiers: Modifiers::default(),
                    pressed: true,
                    repeat: false,
                },
                Input::Paste(paste.clone()),
            ],
            &mut events,
        );
        assert_eq!(events.len(), 5);
        assert_eq!(events[0]["text"], "文");
        assert_eq!(events[1]["key"], "ArrowLeft");
        assert_eq!(events[2]["type"], "keyUp");
        assert_eq!(
            events[3]["text"].as_str().unwrap().to_owned() + events[4]["text"].as_str().unwrap(),
            paste
        );
        let (link, rx) = Link::recorder();
        guest.send(&link, vec![json!({"type":"text","text":"a"}); 40], 5);
        assert_eq!(
            rx.try_recv().unwrap()["args"][1].as_array().unwrap().len(),
            32
        );
        guest.send(&link, vec![], 5);
        assert!(rx.try_recv().is_err());
        guest.reply("browser-input", &Value::Null, true);
        guest.send(&link, vec![], 5);
        assert_eq!(
            rx.try_recv().unwrap()["args"][1].as_array().unwrap().len(),
            8
        );
        guest.send(&link, vec![json!({"type":"text","text":"pending"})], 5);
        guest.revoke_input();
        assert!(guest.queue.is_empty());
    }
    #[test]
    fn guest_preview_is_opt_in_scoped_and_cleared_on_switch_or_error() {
        let mut guest = Guest::default();
        let mut meta = json!({"activeTabId":"A","visible":true,"tabs":[
            {"id":"A","url":"https://example.invalid"},
            {"id":"B","url":"https://example.invalid/two"}]});
        guest.receive(&meta);
        assert_eq!(guest.id, "A");
        assert!(!guest.view && !guest.input);
        let (link, out) = Link::recorder();
        let ctx = Context::default();
        guest.view = true;
        guest.poll(&link, &ctx);
        assert_eq!(
            out.try_recv().unwrap(),
            json!({"action":"resource","channel":"browser-frame","args":[]})
        );
        guest.poll(&link, &ctx);
        assert!(out.try_recv().is_err());
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .encode(&[10, 20, 30], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        let frame = json!({"tabId":"A","image":format!("{PREFIX}{}",STANDARD.encode(&bytes))});
        guest.reply("browser-frame", &frame, true);
        assert_eq!(guest.fresh.as_ref().unwrap().size, [1, 1]);
        assert!(decode(&frame, "B").is_none());
        assert!(
            decode(
                &json!({"tabId":"A","image":"data:image/png;base64,AAAA"}),
                "A"
            )
            .is_none()
        );
        guest.input = true;
        guest.send(&link, vec![json!({"type":"text","text":"local"})], 4);
        let cmd = out.try_recv().unwrap();
        assert!(cmd["grant"] == 4 && cmd["channel"] == "browser-input" && cmd["args"][0] == "A");
        guest.reply("browser-input", &Value::Null, false);
        assert!(!guest.input);
        meta["activeTabId"] = json!("B");
        guest.receive(&meta);
        assert!(!guest.view && guest.fresh.is_none());
        guest.reply("browser-frame", &frame, true);
        assert!(guest.fresh.is_none());
        meta["duoFrameAvailable"] = json!(false);
        guest.receive(&meta);
        assert!(guest.id.is_empty());
    }
}
