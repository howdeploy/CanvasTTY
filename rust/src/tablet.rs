//! The only content captured is the eframe window. Transport lives as long as
//! the approved tablet session, and the WebView has no camera or microphone.
use crate::{device_protocol::State, *};
use serde_json::Value;
#[cfg(target_os = "linux")]
#[path = "tablet_gst.rs"]
mod native;
use std::sync::{Arc, mpsc};
#[cfg(not(target_os = "linux"))]
use std::{borrow::Cow, sync::Mutex};
#[cfg(not(target_os = "linux"))]
use wry::{WebView, WebViewBuilder, http::Response};

#[cfg(not(target_os = "linux"))]
const PAGE:&[u8]=br#"<!doctype html><meta charset=utf-8><canvas id=screen width=960 height=540></canvas>
<script src="/bindings.js"></script><script>wasm_bindgen({module_or_path:"/canvas.wasm"}).catch(e=>window.ipc.postMessage("error:"+e.message))</script>"#;
// Some receivers cannot resolve WebKit's randomized mDNS candidates.
// The approved client already knows the LAN address of the HTTP listener.
// Keep the original candidates and offer a direct route only on that interface.
// Never rewrite peer-supplied SDP or expose an interface for USB/loopback.
#[cfg(not(target_os = "linux"))]
fn lan_offer(sdp: &str, state: &State) -> String {
    let Some(ip) = state.approved_lan_ipv4() else {
        return sdp.into();
    };
    let mut out = String::new();
    for line in sdp.split_inclusive('\n') {
        out.push_str(line);
        if !line.starts_with("a=candidate:") || !line.ends_with('\n') {
            continue;
        }
        let fields: Vec<_> = line.split_ascii_whitespace().take(8).collect();
        if fields.len() == 8
            && fields[2].eq_ignore_ascii_case("udp")
            && fields[4].ends_with(".local")
            && fields[6..] == ["typ", "host"]
        {
            let direct = line.replacen(fields[4], &ip.to_string(), 1);
            if out.len() + direct.len() <= 80000 {
                out.push_str(&direct);
            }
        }
    }
    if out.len() >= 80000 { sdp.into() } else { out }
}

#[cfg(all(test, not(target_os = "linux")))]
#[test]
fn candidate_fallback_is_scoped_to_approved_lan_offers() {
    let sdp = "v=0\r\na=candidate:1 1 UDP 42 peer.local 32232 typ host\r\na=candidate:2 1 UDP 41 other.local 32234 typ srflx\r\n";
    let mut state = State::new("http://192.168.9.4:3499".into(), true).unwrap();
    assert_eq!(lan_offer(sdp, &state), sdp);
    state.approved = true;
    let offer = lan_offer(sdp, &state);
    assert!(offer.contains("192.168.9.4 32232 typ host\r\n"));
    assert_eq!(offer.matches("192.168.9.4").count(), 1);
    assert!(offer.contains("peer.local"));
    state.revoke();
    assert_eq!(lan_offer(sdp, &state), sdp);
    for origin in ["http://127.0.0.1:3499", "http://8.8.8.8:3499"] {
        let mut state = State::new(origin.into(), true).unwrap();
        state.approved = true;
        assert_eq!(lan_offer(sdp, &state), sdp);
    }
}
struct Capture(Id);
const NO_ADDRESS: &str = "CanvasLink · WebRTC не нашёл адрес для соединения. Проверьте подключение к локальной сети и повторите.";
fn offer_delay(start: Instant, now: Instant) -> Result<Duration, String> {
    Duration::from_secs(30)
        .checked_sub(now.saturating_duration_since(start))
        .filter(|remaining| !remaining.is_zero())
        .ok_or_else(|| NO_ADDRESS.into())
}
#[cfg(not(target_os = "linux"))]
type Buffer = Arc<Mutex<Option<Arc<ColorImage>>>>;
pub struct Cast {
    #[cfg(feature = "visual-tests")]
    qa_video: bool,
    #[cfg(feature = "visual-tests")]
    qa_stats: bool,
    #[cfg(feature = "visual-tests")]
    qa_ack: bool,
    #[cfg(feature = "visual-tests")]
    qa_frames: u32,
    #[cfg(not(target_os = "linux"))]
    web: WebView,
    #[cfg(target_os = "linux")]
    native: native::Sender,
    incoming: mpsc::Receiver<String>,
    #[cfg(not(target_os = "linux"))]
    frame: Buffer,
    token: Id,
    ready: bool,
    connected: bool,
    awaiting_offer: Option<Instant>,
    pending: bool,
    last: Instant,
    events: std::collections::VecDeque<Value>,
    input: tablet_input::Input,
}
#[cfg(any(not(target_os = "linux"), test))]
fn frame_bytes(image: &ColorImage) -> Option<Vec<u8>> {
    let [w, h] = image.size;
    if w == 0 || h == 0 || w.max(h) > 8192 || w * h > 12_000_000 {
        return None;
    }
    let mut out = Vec::with_capacity(w * h * 4 + 8);
    out.extend_from_slice(&(w as u32).to_le_bytes());
    out.extend_from_slice(&(h as u32).to_le_bytes());
    out.extend(image.pixels.iter().flat_map(|c| c.to_array()));
    Some(out)
}
impl Cast {
    pub fn new(frame: &eframe::Frame, ctx: &Context) -> Result<Self, String> {
        let (tx, incoming) = mpsc::sync_channel(72);
        let context = ctx.clone();
        let emit = move |data: String| {
            if data.len() <= 90_000 && tx.try_send(data).is_ok() {
                context.request_repaint();
            }
        };
        #[cfg(target_os = "linux")]
        let native = {
            let _ = frame;
            native::Sender::new(Arc::new(emit))?
        };
        #[cfg(not(target_os = "linux"))]
        let (web, storage) = {
            let storage: Buffer = Default::default();
            let src = storage.clone();
            let base = if cfg!(windows) {
                "http://ctcast.localhost/"
            } else {
                "ctcast://localhost/"
            };
            let web=WebViewBuilder::new()
            .with_incognito(true)
            .with_visible(false)
            .with_bounds(wry::Rect{position:wry::dpi::PhysicalPosition::new(0,0).into(),size:wry::dpi::PhysicalSize::new(1,1).into()})
            .with_background_throttling(wry::BackgroundThrottlingPolicy::Disabled)
            .with_navigation_handler(move|target|target==base)
            .with_new_window_req_handler(|_,_|wry::NewWindowResponse::Deny)
            .with_permission_handler(|_|wry::PermissionResponse::Deny)
            .with_download_started_handler(|_,_|false)
            .with_ipc_handler(move|request|emit(request.into_body()))
            .with_custom_protocol("ctcast".into(),move|_,request|{
                let (ty,data):(&str,Cow<'static,[u8]>)=match request.uri().path(){
                    "/"=>("text/html; charset=utf-8",Cow::Borrowed(PAGE)),
                    "/bindings.js"=>("text/javascript",Cow::Borrowed(include_bytes!("../assets/rtc/canvas.js"))),
                    "/canvas.wasm"=>("application/wasm",Cow::Borrowed(include_bytes!("../assets/rtc/canvas_bg.wasm"))),
                    "/frame"=>{
                        let bytes=src.lock().ok().and_then(|mut s|s.take()).and_then(|i|frame_bytes(&i));
                        ("application/octet-stream",Cow::Owned(bytes.unwrap_or_default()))
                    }
                    _=>return Response::builder().status(404).body(Cow::Owned(Vec::new())).unwrap()
                };
                Response::builder().header("Content-Type",ty).header("Cache-Control","no-store")
                    .header("X-Content-Type-Options","nosniff").header("Content-Security-Policy","default-src 'none'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
                    .body(data).unwrap()
            })
            .with_url(base).build_as_child(frame).map_err(|e|e.to_string())?;
            (web, storage)
        };
        Ok(Self {
            #[cfg(feature = "visual-tests")]
            qa_video: false,
            #[cfg(feature = "visual-tests")]
            qa_stats: false,
            #[cfg(feature = "visual-tests")]
            qa_ack: false,
            #[cfg(feature = "visual-tests")]
            qa_frames: 0,
            #[cfg(target_os = "linux")]
            native,
            #[cfg(not(target_os = "linux"))]
            web,
            incoming,
            #[cfg(not(target_os = "linux"))]
            frame: storage,
            token: Id::new(getrandom::u64().map_err(|e| e.to_string())?),
            ready: false,
            connected: false,
            awaiting_offer: Some(Instant::now()),
            pending: false,
            last: Instant::now(),
            events: Default::default(),
            input: Default::default(),
        })
    }
    #[cfg(not(target_os = "linux"))]
    fn evaluate(&self, call: &str) -> Result<(), String> {
        self.web.evaluate_script(call).map_err(|e| e.to_string())
    }
    pub fn input(
        &mut self,
        input: &mut openani::RemoteInput,
        raw: &mut RawInput,
        screen: Rect,
        blocked: bool,
    ) {
        if blocked {
            self.events.clear();
            return;
        }
        while let Some(event) = self.events.pop_front() {
            input.deliver(raw, screen, event);
        }
    }
    fn receive(&mut self, text: &str, blocked: bool) -> Result<(), String> {
        let v: Value = serde_json::from_str(text).map_err(|_| "Некорректное событие CanvasLink")?;
        let result = if blocked || self.events.len() >= 64 {
            Err("input-busy")
        } else {
            self.input.parse(&v)
        };
        let reply = match result {
            Ok(events) => {
                self.events.extend(events);
                json!({"type":"input-ok","id":v["id"]})
            }
            Err(e) => json!({"type":"input-error","id":v["id"],"error":e}),
        };
        #[cfg(not(target_os = "linux"))]
        self.evaluate(&format!(
            "wasm_bindgen.respond({})",
            json!(reply.to_string())
        ))?;
        #[cfg(target_os = "linux")]
        self.native.respond(&reply.to_string());
        Ok(())
    }
    fn draw(&mut self, pixels: Arc<ColorImage>) -> Result<(), String> {
        #[cfg(not(target_os = "linux"))]
        {
            *self.frame.lock().map_err(|_| "Frame buffer")? = Some(pixels);
        }
        #[cfg(target_os = "linux")]
        {
            let [w, h] = pixels.size;
            if w == 0 || h == 0 || w.max(h) > 8192 || w * h > 12_000_000 {
                return Err("Invalid frame size".into());
            }
            let bytes = pixels.pixels.iter().flat_map(|c| c.to_array()).collect();
            self.native.draw(bytes, w as u32, h as u32)?;
        }
        #[cfg(feature = "visual-tests")]
        {
            self.qa_frames += 1;
        }
        self.ready = false;
        self.pending = false;
        #[cfg(not(target_os = "linux"))]
        self.evaluate("wasm_bindgen.draw()")?;
        Ok(())
    }
    pub fn update(&mut self, ctx: &Context, s: &mut State, blocked: bool) -> Result<(), String> {
        if !s.approved || s.expired() {
            return Err("Доступ отозван".into());
        }
        while let Some(signal) = s.events.pop_front() {
            match signal["type"].as_str() {
                Some("answer") => {
                    let sdp = signal["sdp"]
                        .as_str()
                        .filter(|v| v.starts_with("v=0") && v.len() < 80000)
                        .ok_or("Нет ответа WebRTC")?;
                    #[cfg(not(target_os = "linux"))]
                    self.evaluate(&format!("wasm_bindgen.answer({})", json!(sdp)))?;
                    #[cfg(target_os = "linux")]
                    self.native.answer(sdp)?;
                }
                Some("disconnect") => return Err("Планшет отключён".into()),
                _ => (),
            }
        }
        while let Ok(msg) = self.incoming.try_recv() {
            #[cfg(feature = "visual-tests")]
            if std::env::args().nth(1).as_deref() == Some("--cast-checks") {
                if msg != "ready" || self.qa_frames < 2 {
                    eprintln!("RTC event {}", msg.split(':').next().unwrap_or("?"));
                }
                if let Some(sdp) = msg
                    .strip_prefix("offer:")
                    .or_else(|| msg.strip_prefix("qa-answer:"))
                {
                    eprintln!(
                        "RTC candidates={} mdns={}",
                        sdp.matches("a=candidate:").count(),
                        sdp.matches(".local ").count()
                    );
                }
                if let Some(answer) = msg.strip_prefix("qa-answer:") {
                    s.events.push_back(json!({"type":"answer","sdp":answer}));
                }
                if msg.starts_with("qa-video:") {
                    eprintln!("{msg}");
                    self.qa_video = true;
                    #[cfg(not(target_os = "linux"))]
                    self.evaluate("wasm_bindgen.telemetry()")?;
                    #[cfg(target_os = "linux")]
                    {
                        self.qa_stats = true;
                    }
                }
                if msg.starts_with("encoder:") {
                    eprintln!("{msg}");
                    self.qa_stats = true;
                }
                if let Some(reply) = msg.strip_prefix("qa-ack:")
                    && serde_json::from_str::<Value>(reply)
                        .is_ok_and(|v| v["id"] == "test-msg" && v["type"] == "input-ok")
                {
                    self.qa_ack = true;
                }
            }
            if msg == "connected" {
                self.connected = true;
                self.awaiting_offer = None;
                ctx.request_repaint();
            } else if msg == "ready" {
                self.ready = true
            } else if msg == "disconnect" {
                return Err("Соединение закрыто".into());
            } else if let Some(data) = msg.strip_prefix("offer:") {
                if !data.lines().any(|line| line.starts_with("a=candidate:")) {
                    return Err(NO_ADDRESS.into());
                }
                if s.signals.len() < 16 && data.len() < 80000 {
                    self.awaiting_offer = None;
                    #[cfg(not(target_os = "linux"))]
                    let data = lan_offer(data, s);
                    s.signals.push(json!({"type":"offer","sdp":data}))
                }
            } else if let Some(text) = msg.strip_prefix("input:")
                && self.connected
            {
                self.receive(text, blocked)?;
                ctx.request_repaint();
            } else if let Some(e) = msg.strip_prefix("error:") {
                return Err(e.chars().take(164).collect());
            }
        }
        // WebView2 can stay in ICE gathering forever on an offline machine.
        if let Some(start) = self.awaiting_offer {
            ctx.request_repaint_after(offer_delay(start, Instant::now())?);
        }
        if self.connected && !blocked {
            if let Some(pixels) = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    Event::Screenshot {
                        image, user_data, ..
                    } if user_data
                        .data
                        .as_ref()
                        .and_then(|v| v.downcast_ref::<Capture>())
                        .is_some_and(|id| id.0 == self.token) =>
                    {
                        Some(image.clone())
                    }
                    _ => None,
                })
            }) {
                self.draw(pixels)?
            }
            if self.pending && self.last.elapsed() > Duration::from_secs(1) {
                self.pending = false
            }
            let frame_time = Duration::from_millis(66);
            if self.ready && !self.pending && self.last.elapsed() >= frame_time {
                self.pending = true;
                self.last = Instant::now();
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::new(Capture(
                    self.token,
                ))));
            }
            ctx.request_repaint_after(frame_time);
        }
        #[cfg(target_os = "linux")]
        {
            let context = gst::glib::MainContext::default();
            for _ in 0..16 {
                if !context.iteration(false) {
                    break;
                }
            }
            if !self.connected {
                ctx.request_repaint_after(Duration::from_millis(30));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn offline_sessions_have_a_bounded_ice_wait() {
    let start = Instant::now();
    assert_eq!(
        offer_delay(start, start + Duration::from_secs(29)).unwrap(),
        Duration::from_secs(1)
    );
    assert_eq!(
        offer_delay(start, start + Duration::from_secs(30)).unwrap_err(),
        NO_ADDRESS
    );
}
#[cfg(test)]
#[test]
fn serializes_only_visible_frame_pixels() {
    let bytes = frame_bytes(&ColorImage::filled([2, 1], Color32::from_rgb(1, 2, 3))).unwrap();
    assert_eq!(bytes, [2, 0, 0, 0, 1, 0, 0, 0, 1, 2, 3, 255, 1, 2, 3, 255]);
}

#[cfg(feature = "visual-tests")]
pub struct Loopback {
    host: Cast,
    #[cfg(target_os = "linux")]
    receiver: Option<native::Receiver>,
    state: State,
    answered: bool,
    dir: std::path::PathBuf,
}
#[cfg(feature = "visual-tests")]
impl Loopback {
    pub fn new(frame: &eframe::Frame, ctx: &Context, dir: std::path::PathBuf) -> Self {
        let ip = std::net::Ipv4Addr::LOCALHOST;
        // Exercise the same interface selection as a LAN pairing, entirely in-process.
        #[cfg(not(target_os = "linux"))]
        let ip = if_addrs::get_if_addrs()
            .unwrap_or_default()
            .into_iter()
            .find_map(|iface| match iface.ip() {
                std::net::IpAddr::V4(v) if v.is_private() => Some(v),
                _ => None,
            })
            .unwrap_or(ip);
        let mut state = State::new(format!("http://{ip}:3499"), true).unwrap();
        state.approved = true;
        Self {
            host: Cast::new(frame, ctx).unwrap(),
            #[cfg(target_os = "linux")]
            receiver: None,
            state,
            answered: false,
            dir,
        }
    }
    pub fn check(&mut self, ctx: &Context) -> bool {
        self.host
            .update(ctx, &mut self.state, false)
            .expect("WebRTC loopback");
        if let Some(offer) = self.state.signals.pop() {
            self.answered = true;
            #[cfg(target_os = "linux")]
            {
                self.receiver = Some(
                    self.host
                        .native
                        .receiver(offer["sdp"].as_str().unwrap())
                        .unwrap(),
                );
            }
            #[cfg(not(target_os = "linux"))]
            {
                let js = r#"(async()=>{
                const pc=window.testReceiver=new RTCPeerConnection();
                pc.oniceconnectionstatechange=()=>window.ipc.postMessage('qa-ice-'+pc.iceConnectionState);
                pc.onconnectionstatechange=()=>window.ipc.postMessage('qa-pc-'+pc.connectionState);
                pc.ondatachannel=e=>{
                    const dc=window.testCommands=e.channel;
                    dc.onopen=()=>dc.send(JSON.stringify({type:'text',text:'test message',seq:1,id:'test-msg'}));
                    dc.onmessage=event=>window.ipc.postMessage('qa-ack:'+event.data);
                };
                pc.ontrack=e=>{
                    const video=document.createElement('video');
                    video.autoplay=true;video.muted=true;video.playsInline=true;document.body.append(video);
                    video.srcObject=e.streams[0];
                    const sample=document.createElement("canvas").getContext("2d");
                    video.ontimeupdate=()=>{if(video.videoWidth&&video.currentTime>0){
                        sample.drawImage(video,video.videoWidth>>1,video.videoHeight>>1,1,1,0,0,1,1);
                        const px=sample.getImageData(0,0,1,1).data;
                        if(px[0]<180 || px[1]>82 || px[2]>98)return;
                        video.ontimeupdate=null;
                        window.ipc.postMessage('qa-video:'+video.videoWidth+'x'+video.videoHeight+' center='+px.join(','));
                    }};
                    awaitPlay(video);
                };
                function awaitPlay(v){v.play().catch(e=>window.ipc.postMessage('error:'+e.message));}
                pc.onicegatheringstatechange=()=>{
                    if(pc.iceGatheringState==='complete')window.ipc.postMessage('qa-answer:'+pc.localDescription.sdp);
                };
                await pc.setRemoteDescription(OFFER_VALUE);
                await pc.setLocalDescription(await pc.createAnswer());
            })().catch(e=>window.ipc.postMessage('error:'+e.message));"#;
                self.host
                    .evaluate(&js.replace("OFFER_VALUE", &offer.to_string()))
                    .unwrap();
            }
        }
        if self.answered
            && self.host.qa_video
            && self.host.qa_ack
            && self.host.events.iter().any(|v| v["text"] == "test message")
            && self.host.qa_frames >= 3
            && (self.host.qa_stats || self.host.qa_frames >= 30)
        {
            self.state.revoke();
            assert!(self.host.update(ctx, &mut self.state, false).is_err());
            let result = format!(
                "Video decoded, input delivered and acknowledged, access revoked. {} frames submitted",
                self.host.qa_frames
            );
            eprintln!("{result}");
            std::fs::write(self.dir.join("stream-check.txt"), result).unwrap();
            return true;
        }
        ctx.request_repaint_after(Duration::from_millis(30));
        false
    }
}
