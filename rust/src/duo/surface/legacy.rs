//! Read the full-canvas presentation offered by older Duo hosts. A modern
//! document session never opens this surface or forwards a local input event.
use super::*;
const INTERVAL: Duration = Duration::from_millis(160);

struct Frame {
    id: String,
    size: Vec2,
    base: ColorImage,
    overlay: Option<(Rect, ColorImage)>,
}
fn rect(value: &Value) -> Option<Rect> {
    let number = |key: &str| {
        value[key]
            .as_f64()
            .filter(|v| v.abs() <= 16384.)
            .map(|n| n as f32)
    };
    let size = vec2(number("width")?, number("height")?);
    let origin = pos2(number("x")?, number("y")?);
    (size.min_elem() > 0.).then(|| Rect::from_min_size(origin, size))
}
impl Frame {
    fn decode(v: &Value) -> Option<Self> {
        let id = v["id"].as_str().filter(|id| {
            !id.is_empty()
                && id.len() <= 80
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        })?;
        v["at"].as_f64().filter(|v| v.is_finite())?;
        let size = rect(&v["viewport"])?.size();
        if size.min_elem() < 1. {
            return None;
        }
        let overlay = match v["layers"].as_array()?.as_slice() {
            [] => None,
            [one] => {
                let area = rect(one)?;
                if area.left() < 0.
                    || area.top() < 0.
                    || area.right() > 1.001
                    || area.bottom() > 1.001
                {
                    return None;
                }
                Some((area, decode_image(one)?))
            }
            _ => return None,
        };
        Some(Self {
            id: id.into(),
            size,
            base: decode_image(v)?,
            overlay,
        })
    }
}
#[derive(Default)]
pub(in crate::duo) struct Viewer {
    id: String,
    size: Vec2,
    pending: Option<Instant>,
    received: Option<Instant>,
    fresh: Option<Frame>,
    base: Option<TextureHandle>,
    overlay: Option<(Rect, TextureHandle)>,
    enabled: bool,
    focused: bool,
    buttons: u8,
    keys: Guest,
}
fn upload(ctx: &Context, handle: &mut Option<TextureHandle>, data: ColorImage) {
    if let Some(h) = handle {
        h.set(data, TextureOptions::LINEAR)
    } else {
        *handle = Some(ctx.load_texture("Duo frame", data, TextureOptions::LINEAR))
    }
}
impl Viewer {
    pub(in crate::duo) fn receive(&mut self, v: &Value) {
        if v.is_null() {
            return;
        }
        self.pending = None;
        let Some(frame) = Frame::decode(v) else {
            *self = Self::default();
            return;
        };
        self.id.clone_from(&frame.id);
        self.size = frame.size;
        self.received = Some(Instant::now());
        self.fresh = Some(frame);
    }
    pub(in crate::duo) fn revoke(&mut self) {
        self.enabled = false;
        self.focused = false;
        self.keys.revoke_input();
        self.buttons = 0;
    }
    pub(in crate::duo) fn release(&mut self, link: &Link) {
        if self.focused && !self.id.is_empty() {
            let _ = link.send(
                json!({"action":"surface-input","frameId":self.id,"events":[{"type":"release"}]}),
            );
        }
        self.revoke();
    }
    fn send(&mut self, link: &Link, events: Vec<Value>) {
        if !self.enabled
            || !self.focused
            || self
                .received
                .is_none_or(|at| at.elapsed() > Duration::from_secs(3))
        {
            return;
        }
        for batch in events.chunks(32) {
            if link
                .send(json!({"action":"surface-input","frameId":self.id,"events":batch}))
                .is_err()
            {
                self.release(link);
                break;
            }
        }
    }
    fn input(&mut self, ui: &mut Ui, link: &Link, display: Rect) {
        let hit = ui.interact(
            display,
            Id::new("duo-legacy-display"),
            Sense::click_and_drag(),
        );
        if hit.lost_focus() {
            self.release(link);
            return;
        }
        let mut events = Vec::new();
        for event in ui.input(|i| i.events.clone()) {
            match event {
                eframe::egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } if display.contains(pos) || self.buttons != 0 => {
                    let (button, mask) = match button {
                        PointerButton::Primary => ("left", 1),
                        PointerButton::Secondary => ("right", 2),
                        PointerButton::Middle => ("middle", 4),
                        _ => continue,
                    };
                    if pressed {
                        hit.request_focus();
                        self.focused = true;
                        self.buttons |= mask;
                    } else if self.buttons & mask != 0 {
                        self.buttons &= !mask;
                    } else {
                        continue;
                    }
                    let p = (display.clamp(pos) - display.min) / display.size();
                    events.push(json!({"type":if pressed{"mouseDown"}else{"mouseUp"},"x":p.x,"y":p.y,"button":button,"buttons":self.buttons}));
                }
                eframe::egui::Event::PointerMoved(p)
                    if self.focused && (display.contains(p) || self.buttons != 0) =>
                {
                    let pos = (display.clamp(p) - display.min) / display.size();
                    if events.last().is_some_and(|v| v["type"] == "mouseMove") {
                        events.pop();
                    }
                    events.push(
                        json!({"type":"mouseMove","x":pos.x,"y":pos.y,"buttons":self.buttons}),
                    );
                }
                eframe::egui::Event::PointerGone if self.buttons != 0 => {
                    self.release(link);
                    return;
                }
                _ => {}
            }
        }
        if self.focused && hit.has_focus() {
            let delta = ui.input(|i| i.raw_scroll_delta);
            if let Some(p) = hit.hover_pos()
                && delta != Vec2::ZERO
            {
                let pos = (display.clamp(p) - display.min) / display.size();
                events.push(json!({"type":"mouseWheel","x":pos.x,"y":pos.y,"deltaX":delta.x.clamp(-2000.,2000.),"deltaY":delta.y.clamp(-2000.,2000.)}));
            }
            ui.input(|i| self.keys.keyboard(&i.events, &mut events));
        }
        self.send(link, events)
    }
    pub(in crate::duo) fn show(
        &mut self,
        ui: &mut Ui,
        link: &Link,
        manage: bool,
        blocked: bool,
        l: usize,
    ) {
        let ctx = ui.ctx().clone();
        let can_interact = manage && !blocked && ui.input(|i| i.focused);
        if !can_interact && self.enabled {
            self.release(link);
        }
        if !blocked
            && self
                .pending
                .is_none_or(|t| t.elapsed() > Duration::from_secs(4))
            && self.received.is_none_or(|t| t.elapsed() >= INTERVAL)
            && link.send(json!({"action":"surface"})).is_ok()
        {
            self.pending = Some(Instant::now());
        }
        ctx.request_repaint_after(INTERVAL);
        if let Some(frame) = self.fresh.take() {
            upload(&ctx, &mut self.base, frame.base);
            self.overlay = frame.overlay.map(|(area, bytes)| {
                let mut handle = self.overlay.take().map(|(_, t)| t);
                upload(&ctx, &mut handle, bytes);
                (area, handle.unwrap())
            })
        }
        if self
            .received
            .is_none_or(|time| time.elapsed() > Duration::from_secs(3))
        {
            self.release(link);
            self.base = None;
            self.overlay = None;
            ui.weak(
                [
                    "Ожидание кадра общего холста",
                    "Waiting for a shared canvas frame",
                ][l],
            );
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong(["Общий холст", "Shared canvas"][l]);
            if can_interact {
                let mut on = self.enabled;
                if ui
                    .toggle_value(&mut on, ["Управление", "Control"][l])
                    .changed()
                {
                    if on {
                        self.enabled = true
                    } else {
                        self.release(link)
                    }
                }
                if self.enabled {
                    for (name, label) in [
                        ("home", "HOME"),
                        ("terminal", ["Терминал", "Terminal"][l]),
                        ("note", ["Заметка", "Note"][l]),
                    ] {
                        if ui.button(label).clicked() {
                            let _ = link.send(json!({"action":"surface-action","name":name}));
                        }
                    }
                }
            }
        });
        let Some(image) = self.base.as_ref() else {
            return;
        };
        let viewport = ui.available_rect_before_wrap().intersect(ui.clip_rect());
        if !viewport.is_positive() {
            return;
        }
        let display = Rect::from_center_size(
            viewport.center(),
            self.size * (viewport.size() / self.size).min_elem(),
        );
        let unit = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        ui.painter()
            .image(image.id(), display, unit, Color32::WHITE);
        if let Some((location, cover)) = &self.overlay {
            let area = Rect::from_min_size(
                display.min + location.min.to_vec2() * display.size(),
                location.size() * display.size(),
            );
            ui.painter()
                .with_clip_rect(display)
                .image(cover.id(), area, unit, Color32::WHITE);
        }
        if self.enabled && can_interact {
            self.input(ui, link, display)
        }
    }
}

#[test]
fn presentation_is_bounded_and_separate_from_document_and_personal_input() {
    let (link, queue) = Link::recorder();
    let mut bytes = vec![];
    image::codecs::jpeg::JpegEncoder::new(&mut bytes)
        .encode(&[10, 25, 63], 1, 1, image::ExtendedColorType::Rgb8)
        .unwrap();
    let jpg = format!("{PREFIX}{}", STANDARD.encode(bytes));
    let mut frame = json!({"id":"v2_legacy-1","at":1,"image":jpg,"viewport":{"width":980,"height":700,"x":0,"y":0},"layers":[{"x":0.1,"y":0.1,"width":0.4,"height":0.2,"image":jpg}]});
    let mut view = Viewer::default();
    view.receive(&frame);
    assert!(view.fresh.as_ref().unwrap().overlay.is_some());
    let input = vec![json!({"type":"text","text":"OK"}); 33];
    view.send(&link, input.clone());
    assert!(queue.try_recv().is_err());
    view.enabled = true;
    view.focused = true;
    view.send(&link, input);
    assert_eq!(
        queue.try_recv().unwrap()["events"]
            .as_array()
            .unwrap()
            .len(),
        32
    );
    assert_eq!(queue.try_recv().unwrap()["frameId"], frame["id"]);
    view.release(&link);
    assert_eq!(queue.try_recv().unwrap()["events"][0]["type"], "release");
    assert!(!view.enabled);
    frame["layers"][0]["x"] = json!(0.96);
    view.receive(&frame);
    assert!(view.fresh.is_none());
    let mut guest = Duo {
        link: Some(link),
        ..Default::default()
    };
    guest.accept_snapshot(json!({"fullCanvas":true,"manage":true,"documentSync":false}));
    assert!(guest.share.legacy_view.is_some());
    guest
        .accept_snapshot(json!({"fullCanvas":true,"documentSync":true,"document":{"settings":{}}}));
    assert!(guest.share.legacy_view.is_none());
}

#[test]
#[ignore = "runs the v2.2.2 presentation service with an inert surface on loopback"]
fn original_presentation_uses_only_the_active_frame_and_releases_input() {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
        time::Duration,
    };
    let path = std::path::PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap());
    let mut bytes = vec![];
    image::codecs::jpeg::JpegEncoder::new(&mut bytes)
        .encode(&[50, 20, 201], 1, 1, image::ExtendedColorType::Rgb8)
        .unwrap();
    let mut child=Command::new("node").current_dir(path.parent().unwrap())
        .env("CANVAS_TEST_FRAME",format!("{PREFIX}{}",STANDARD.encode(bytes)))
        .args(["--input-type=module","-e",r#"
import { CanvasDuoService,parseDuoInvite } from './src/main/services/CanvasDuoService.ts';
import { Server } from 'node:net';
import { createInterface } from 'node:readline';
import assert from 'node:assert/strict';
const listen=Server.prototype.listen;
Server.prototype.listen=function(port,host,...args){return listen.call(this,port,host==='0.0.0.0'?'127.0.0.1':host,...args)};
const records=[];
const surface={capture:async()=>({id:'test-frame',at:Date.now(),viewport:{x:0,y:0,width:920,height:600},image:process.env.CANVAS_TEST_FRAME,layers:[]}),
 input:async(id,events)=>{assert.equal(id,'test-frame');records.push(...events);},action:async(name)=>{records.push({type:name})},release:()=>{}};
const service=new CanvasDuoService({listMetadata:()=>[]},{surface});
const wait=createInterface({input:process.stdin})[Symbol.asyncIterator]();
const timer=setTimeout(()=>process.exit(2),30000);
try{
 const {state}=await service.command({action:'host',transport:'lan',selected:[],controlled:[],fullCanvas:true,documentSync:false,manage:true});
 const invite=parseDuoInvite(state.invites[0]);invite.host="127.0.0.1";
 console.log('canvasduo://'+Buffer.from(JSON.stringify(invite)).toString('base64url'));
 await wait.next();
 assert.deepEqual(records,[{type:'text',text:'你好'}, {type:'release'}, {type:'home'}]);
}finally{await service.stop(); clearTimeout(timer);}
"#]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut invitation = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut invitation)
        .unwrap();
    let ctx = Context::default();
    let mut guest = Duo {
        link: Some(lan::join(&ctx, &invitation).expect("test host invitation")),
        ..Default::default()
    };
    let mut workspace = Workspace::default();
    let mut wait = |guest: &mut Duo, until: fn(&Viewer) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            guest.process(&mut workspace, &ctx, &[]);
            assert!(
                guest.live() && Instant::now() < deadline,
                "{}",
                guest.message
            );
            if guest.allowed && guest.share.legacy_view.as_ref().is_some_and(until) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait(&mut guest, |_| true);
    guest.send(json!({"action":"surface"}));
    wait(&mut guest, |v| v.fresh.is_some());
    let view = guest.share.legacy_view.as_mut().unwrap();
    assert_eq!(view.size, vec2(920., 600.));
    let link = guest.link.as_ref().unwrap();
    view.enabled = true;
    view.focused = true;
    view.send(link, vec![json!({"type":"text","text":"你好"})]);
    view.release(link);
    view.fresh = None;
    guest.send(json!({"action":"surface-action","name":"home"}));
    guest.send(json!({"action":"surface"}));
    wait(&mut guest, |v| v.fresh.is_some());
    writeln!(child.stdin.take().unwrap(), "done").unwrap();
    assert!(child.wait().unwrap().success());
}
