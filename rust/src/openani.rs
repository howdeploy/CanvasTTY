use crate::{
    control::bridge::nonce,
    surface_input::{self, Command},
};
use eframe::egui::*;
use interprocess::local_socket::{ListenerOptions, Name, Stream, prelude::*};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(unix)]
fn addr(s: &str) -> io::Result<Name<'_>> {
    s.to_fs_name::<interprocess::local_socket::GenericFilePath>()
}
#[cfg(windows)]
fn addr(s: &str) -> io::Result<Name<'_>> {
    s.trim_start_matches(r"\\.\pipe\")
        .to_ns_name::<interprocess::local_socket::GenericNamespaced>()
}

struct Gateway {
    endpoint: String,
    descriptor: PathBuf,
    stop: Arc<AtomicBool>,
    pending: Receiver<Peer>,
}
struct Peer {
    answer: Option<SyncSender<bool>>,
    input: Receiver<Command>,
    frames: SyncSender<Arc<ColorImage>>,
    closed: Arc<AtomicBool>,
    id: Id,
    rate: u8,
    last: Instant,
    controls: RemoteInput,
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
    }
}

fn send_frame(out: &mut impl Write, frame: &ColorImage) -> io::Result<()> {
    let [w, h] = frame.size;
    if w == 0 || h == 0 {
        return Err(io::Error::other("Empty frame"));
    }
    let scale = (1920. / w as f64).min(1080. / h as f64).min(1.);
    let (x, y) = (
        ((w as f64 * scale).round() as usize).max(1),
        ((h as f64 * scale).round() as usize).max(1),
    );
    writeln!(out, "OA-FRAME {x} {y} 0 0 {x} {y}")?;
    // LocalFrames uses a top-down BGRA bitmap. Keep one short scanline strip in flight.
    let mut strip = Vec::with_capacity(x * 4 * 16);
    for r in 0..y {
        let source = &frame.pixels[(r * h / y) * w..][..w];
        for c in 0..x {
            let [red, green, blue, alpha] = source[c * w / x].to_array();
            strip.extend_from_slice(&[blue, green, red, alpha]);
        }
        if r % 16 == 15 || r + 1 == y {
            out.write_all(&strip)?;
            strip.clear();
        }
    }
    out.flush()
}

fn connect(
    socket: Stream,
    ctx: &Context,
    token: &str,
    offer: &SyncSender<Peer>,
    stop: &AtomicBool,
) -> io::Result<()> {
    let mut socket =
        crate::local_socket::bounded(socket, Duration::from_secs(4), Duration::from_secs(2))?;
    let mut hello = [0; 78];
    socket.read_exact(&mut hello)?;
    if hello.as_slice() != format!("OA-CONNECT 2 {token}\n").as_bytes() {
        return Err(io::Error::other("Bad greeting"));
    }
    let (ack, rx) = mpsc::sync_channel(1);
    let (events, input) = mpsc::sync_channel(64);
    let (frames, images) = mpsc::sync_channel(1);
    let closed = Arc::new(AtomicBool::new(false));
    let request = Peer {
        answer: Some(ack),
        input,
        frames,
        closed: closed.clone(),
        id: Id::new(nonce()?),
        rate: 0,
        last: Instant::now(),
        controls: Default::default(),
    };
    socket.write_all(b"OA-WAIT\n")?;
    if offer.try_send(request).is_err() {
        return socket.write_all(b"OA-ERROR busy\n");
    }
    ctx.request_repaint();
    if rx.recv_timeout(Duration::from_secs(120)) != Ok(true) || stop.load(Ordering::Acquire) {
        closed.store(true, Ordering::Release);
        ctx.request_repaint();
        return socket.write_all(b"OA-ERROR denied\n");
    }
    socket.write_all(b"OA-OS 2\n")?;
    crate::local_socket::read_interval(&mut socket, Duration::from_millis(12))?;
    let mut pending = Vec::with_capacity(256);
    let mut buf = [0; 8192];
    let mut fps = 0;
    while !closed.load(Ordering::Acquire) && !stop.load(Ordering::Acquire) {
        if let Ok(frame) = images.try_recv()
            && fps != 0
        {
            send_frame(&mut socket, &frame)?;
        }
        match socket.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                for &b in &buf[..n] {
                    if b != b'\n' {
                        if pending.len() >= 65536 {
                            return socket.write_all(b"OA-ERROR input\n");
                        }
                        pending.push(b);
                        continue;
                    }
                    let Some(command) = surface_input::parse(&pending) else {
                        return socket.write_all(b"OA-ERROR input\n");
                    };
                    pending.clear();
                    if let Command::Rate(v) = command {
                        fps = v
                    } else if fps <= 8 {
                        continue;
                    }
                    if events.try_send(command).is_err() {
                        return socket.write_all(b"OA-ERROR input\n");
                    }
                    ctx.request_repaint();
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::Interrupted
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e),
        }
    }
    socket.write_all(b"OA-ERROR revoked\n")
}

impl Gateway {
    fn new(dir: &Path, ctx: &Context) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let token = nonce()?;
        #[cfg(unix)]
        let folder = {
            use std::os::unix::fs::PermissionsExt;
            let tmp = tempfile::Builder::new()
                .prefix("ct-oa-")
                .tempdir_in("/tmp")?;
            fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700))?;
            tmp
        };
        #[cfg(unix)]
        let endpoint = folder.path().join("openani.sock").display().to_string();
        #[cfg(windows)]
        let endpoint = format!(r"\\.\pipe\canvastty-openani-{}", &nonce()?[..32]);
        let listener = ListenerOptions::new()
            .name(addr(&endpoint)?)
            .create_sync()?;
        let descriptor = dir.join("openani-os-session.json");
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(
            &mut file,
            &json!({"version":2,"endpoint":endpoint,"token":token}),
        )?;
        file.persist(&descriptor)?;
        let (offers, pending) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("openani-local".into())
            .spawn(move || {
                #[cfg(unix)]
                let _folder = folder;
                while !flag.load(Ordering::Acquire) {
                    let Ok(peer) = listener.accept() else { break };
                    if flag.load(Ordering::Acquire) {
                        break;
                    }
                    let _ = connect(peer, &ctx, &token, &offers, &flag);
                    ctx.request_repaint();
                }
            })?;
        Ok(Self {
            endpoint,
            descriptor,
            stop,
            pending,
        })
    }
}
impl Drop for Gateway {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if fs::read(&self.descriptor)
            .ok()
            .and_then(|v| serde_json::from_slice::<Value>(&v).ok())
            .is_some_and(|v| v["endpoint"] == self.endpoint)
        {
            let _ = fs::remove_file(&self.descriptor);
        }
        if let Ok(name) = addr(&self.endpoint) {
            let _ = Stream::connect(name);
        }
    }
}

const BUTTONS: [PointerButton; 3] = [
    PointerButton::Primary,
    PointerButton::Secondary,
    PointerButton::Middle,
];
#[derive(Default)]
pub struct RemoteInput {
    pointer: Pos2,
    down: [bool; 3],
    keys: Vec<Key>,
}
impl RemoteInput {
    pub fn release(&mut self, input: &mut RawInput) {
        for (i, button) in BUTTONS.into_iter().enumerate() {
            if std::mem::take(&mut self.down[i]) {
                input.events.push(Event::PointerButton {
                    pos: self.pointer,
                    button,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                });
            }
        }
        for key in self.keys.drain(..) {
            input.events.push(Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        }
        input.events.push(Event::PointerGone);
    }
    pub fn deliver(&mut self, raw: &mut RawInput, screen: Rect, v: Value) {
        let has = |key: &str| {
            v["modifiers"]
                .as_array()
                .is_some_and(|m| m.iter().any(|s| s == key))
        };
        let ctrl = has("control");
        let mac_cmd = has("meta");
        let modifiers = Modifiers {
            alt: has("alt"),
            ctrl,
            shift: has("shift"),
            mac_cmd,
            command: if cfg!(target_os = "macos") {
                mac_cmd
            } else {
                ctrl
            },
        };
        let num = |k: &str| v[k].as_f64().unwrap_or_default() as f32;
        let op = v["type"].as_str().unwrap_or_default();
        match op {
            "release" => self.release(raw),
            "text" => {
                if let Some(text) = v["text"].as_str() {
                    raw.events.push(Event::Text(text.into()))
                }
            }
            "keyDown" | "keyUp" => {
                if let Some(key) = v["key"].as_str().and_then(Key::from_name) {
                    let pressed = op == "keyDown";
                    let repeat = pressed && self.keys.contains(&key);
                    if pressed && !repeat {
                        self.keys.push(key)
                    } else if !pressed {
                        self.keys.retain(|&k| k != key)
                    }
                    raw.events.push(Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat,
                        modifiers,
                    });
                }
            }
            _ => {
                let pos = screen.min + vec2(num("x"), num("y")) * screen.size();
                self.pointer = pos;
                raw.events.push(Event::PointerMoved(pos));
                if op == "mouseWheel" {
                    raw.events.push(Event::MouseWheel {
                        unit: MouseWheelUnit::Point,
                        delta: -vec2(num("deltaX"), num("deltaY")),
                        modifiers,
                    });
                } else if matches!(op, "mouseDown" | "mouseUp") {
                    let i = match v["button"].as_str() {
                        Some("right") => 1,
                        Some("middle") => 2,
                        _ => 0,
                    };
                    let pressed = op == "mouseDown";
                    self.down[i] = pressed;
                    raw.events.push(Event::PointerButton {
                        pos,
                        button: BUTTONS[i],
                        pressed,
                        modifiers,
                    });
                }
            }
        }
    }
}

#[derive(Default)]
pub struct Controller {
    pub enabled: bool,
    started: bool,
    gateway: Option<Gateway>,
    peer: Option<Peer>,
    revoke: bool,
    last_request: Option<Instant>,
}
impl Controller {
    pub fn sync(&mut self, dir: &Path, ctx: &Context, on: bool) -> io::Result<()> {
        if !self.enabled || !on {
            self.revoke = true;
            if let Some(peer) = &self.peer {
                peer.closed.store(true, Ordering::Release);
            }
            self.gateway = None;
            self.started = false;
        } else if !self.started {
            self.started = true;
            self.revoke = false;
            self.gateway = Some(Gateway::new(dir, ctx)?);
        }
        Ok(())
    }
    pub fn prompting(&self) -> bool {
        self.peer.as_ref().is_some_and(|c| c.answer.is_some())
    }
    pub fn live(&self) -> bool {
        self.peer.as_ref().is_some_and(|c| c.answer.is_none())
    }
    pub fn input(&mut self, ctx: &Context, raw: &mut RawInput, blocked: bool) {
        let Some(peer) = &mut self.peer else { return };
        let screen = raw.screen_rect.unwrap_or_else(|| ctx.screen_rect());
        if raw.events.iter().any(|e|matches!(e,Event::Key{key:Key::Escape,pressed:true,modifiers,..} if modifiers.ctrl&&modifiers.alt)){
            self.revoke=true;
        }
        if self.revoke || peer.closed.load(Ordering::Acquire) {
            peer.controls.release(raw);
            self.peer = None;
            self.last_request = None;
            return;
        }
        if peer.answer.is_some() {
            return;
        }
        for _ in 0..64 {
            let command = match peer.input.try_recv() {
                Ok(c) => c,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    peer.controls.release(raw);
                    self.peer = None;
                    self.last_request = None;
                    return;
                }
            };
            if let Command::Rate(fps) = command {
                if fps <= 8 && peer.rate > 8 {
                    peer.controls.release(raw);
                }
                peer.rate = fps;
                continue;
            }
            if blocked || peer.rate <= 8 {
                continue;
            }
            match command {
                Command::Input(events) => {
                    for e in events {
                        peer.controls.deliver(raw, screen, e)
                    }
                }
                Command::Paste => ctx.send_viewport_cmd(ViewportCommand::RequestPaste),
                Command::Rate(_) => (),
            }
        }
        ctx.request_repaint();
    }
    pub fn update(&mut self, ctx: &Context, blocked: bool, l: usize) {
        let Some(gateway) = &self.gateway else { return };
        if self.peer.is_none()
            && let Ok(offer) = gateway.pending.try_recv()
        {
            self.peer = Some(offer);
            self.revoke = false;
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        let Some(peer) = &mut self.peer else { return };
        if peer.answer.is_some() {
            let mut decision = None;
            let request=Modal::new("openani-approval".into()).show(ctx,|ui|{
                ui.set_width(434.);
                ui.heading(["Разрешить игре управлять окном CanvasTTY?","Let the game control this CanvasTTY window?"][l]);
                ui.label(["Только если вы открыли CanvasTTY в OpenANImates. Игра увидит окно и сможет вводить команды в терминалы. Отключить можно в заголовке или сочетанием Ctrl+Alt+Esc.","Only allow this if you opened CanvasTTY in OpenANImates. The game can see this window and type in terminals. Disconnect in the title bar or with Ctrl+Alt+Esc."][l]);
                ui.horizontal(|ui|{
                    if ui.button(["Отказать","Deny"][l]).clicked(){decision=Some(false)}
                    if ui.add_enabled(!blocked,Button::new(["Разрешить","Allow"][l])).clicked(){decision=Some(true)}
                });
            });
            if request.should_close() {
                decision = Some(false)
            }
            if let Some(ok) = decision {
                if let Some(reply) = peer.answer.take() {
                    let _ = reply.try_send(ok);
                }
                if !ok {
                    self.peer = None;
                }
            }
            return;
        }
        if Area::new("openani-disconnect".into())
            .fixed_pos(pos2((ctx.screen_rect().width() - 220.) * 0.5, 2.))
            .order(Order::Foreground)
            .show(ctx, |ui| {
                ui.button(
                    RichText::new(["OpenANI OS · отключить", "OpenANI OS · disconnect"][l])
                        .color(Color32::GOLD),
                )
            })
            .inner
            .clicked()
        {
            self.revoke = true;
            ctx.request_repaint();
            return;
        }
        if blocked || self.revoke || peer.rate == 0 {
            return;
        }
        if let Some(pixels) = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Screenshot {
                    user_data, image, ..
                } if user_data.data.as_ref().and_then(|d| d.downcast_ref::<Id>())
                    == Some(&peer.id) =>
                {
                    Some(image.clone())
                }
                _ => None,
            })
        }) {
            let _ = peer.frames.try_send(pixels);
            self.last_request = None;
        }
        let interval = Duration::from_secs_f64(1. / f64::from(peer.rate));
        if peer.last.elapsed() >= interval
            && self
                .last_request
                .is_none_or(|t| t.elapsed() > Duration::from_millis(550))
        {
            peer.last = Instant::now();
            self.last_request = Some(peer.last);
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::new(peer.id)));
        }
        ctx.request_repaint_after(interval);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    fn line(s: &mut BufReader<crate::local_socket::Local>) -> String {
        let mut line = String::new();
        s.read_line(&mut line).unwrap();
        line
    }
    fn hello(g: &Gateway, token: &str) -> BufReader<crate::local_socket::Local> {
        let s = Stream::connect(addr(&g.endpoint).unwrap()).unwrap();
        let mut s = crate::local_socket::bounded(s, Duration::from_secs(3), Duration::from_secs(3))
            .unwrap();
        writeln!(s, "OA-CONNECT 2 {token}").unwrap();
        BufReader::new(s)
    }
    #[test]
    fn local_protocol_requires_auth_consent_and_live_rate() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Context::default();
        let g = Gateway::new(dir.path(), &ctx).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&g.descriptor).unwrap().permissions().mode() & 0o077,
                0
            );
        }
        let descriptor: Value = serde_json::from_slice(&fs::read(&g.descriptor).unwrap()).unwrap();
        assert_eq!(descriptor["version"], 2);
        let token = descriptor["token"].as_str().unwrap();
        let mut s = hello(&g, &"0".repeat(64));
        assert_eq!(line(&mut s), "");
        assert!(g.pending.try_recv().is_err());
        let mut s = hello(&g, token);
        assert_eq!(line(&mut s), "OA-WAIT\n");
        let mut first = g.pending.recv_timeout(Duration::from_secs(1)).unwrap();
        first.answer.take().unwrap().send(false).unwrap();
        assert_eq!(line(&mut s), "OA-ERROR denied\n");
        let mut s = hello(&g, token);
        assert_eq!(line(&mut s), "OA-WAIT\n");
        let mut p = g.pending.recv_timeout(Duration::from_secs(1)).unwrap();
        p.answer.take().unwrap().send(true).unwrap();
        assert_eq!(line(&mut s), "OA-OS 2\n");
        let input = s.get_mut();
        for v in [
            json!({"op":"rate","fps":8}),
            json!({"op":"paste"}),
            json!({"op":"rate","fps":24}),
            json!({"op":"input","events":[{"type":"mouseDown","x":0.5,"y":0.25},{"type":"text","text":"abc"}]}),
        ] {
            writeln!(input, "{v}").unwrap();
        }
        assert_eq!(
            p.input.recv_timeout(Duration::from_secs(1)).unwrap(),
            Command::Rate(8)
        );
        assert_eq!(
            p.input.recv_timeout(Duration::from_secs(1)).unwrap(),
            Command::Rate(24)
        );
        let Command::Input(events) = p.input.recv_timeout(Duration::from_secs(1)).unwrap() else {
            panic!("Missing input")
        };
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(640., 480.));
        let mut raw = RawInput::default();
        for e in events {
            p.controls.deliver(&mut raw, screen, e)
        }
        assert_eq!(p.controls.pointer, pos2(320., 120.));
        assert!(p.controls.down[0]);
        p.controls.release(&mut raw);
        assert!(!p.controls.down[0]);
        assert!(raw.events.contains(&Event::Text("abc".into())));
        p.frames
            .try_send(Arc::new(ColorImage::filled(
                [2, 1],
                Color32::from_rgb(3, 5, 7),
            )))
            .unwrap();
        assert_eq!(line(&mut s), "OA-FRAME 2 1 0 0 2 1\n");
        let mut pixels = [0; 8];
        s.read_exact(&mut pixels).unwrap();
        assert_eq!(pixels, [7, 5, 3, 255, 7, 5, 3, 255]);
        drop(p);
        assert_eq!(line(&mut s), "OA-ERROR revoked\n");
        let descriptor = g.descriptor.clone();
        drop(g);
        assert!(!descriptor.exists());
    }
    #[test]
    fn closing_an_old_instance_keeps_new_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Context::default();
        let old = Gateway::new(dir.path(), &ctx).unwrap();
        let current = Gateway::new(dir.path(), &ctx).unwrap();
        drop(old);
        assert!(current.descriptor.exists());
        drop(current);
    }
}
