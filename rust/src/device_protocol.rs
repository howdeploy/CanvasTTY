use crate::pairing::{self, GLASSES, Pairing, Result, TABLET};
use serde_json::{Value, json};
use sha2_current::{Digest, Sha256};
use std::{
    collections::VecDeque,
    net::IpAddr,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;
#[path = "device_choices.rs"]
mod choices;
#[path = "device_speech.rs"]
mod speech;

pub(crate) fn menu_open(screen: &str) -> bool {
    choices::parse(screen).is_some()
}

pub const DENIED: &str = "not-permitted";
type Mobile<'a> = Option<&'a mut dyn FnMut(&Value) -> Result<Value>>;
type Key = Zeroizing<[u8; 32]>;
struct Bootstrap {
    id: String,
    key: Key,
    code: Zeroizing<String>,
    expires: Instant,
}
struct Device {
    id: String,
    key: Key,
    token: Zeroizing<String>,
    seq: u64,
    expires: Instant,
    name: String,
}
struct Packet {
    key: Key,
    route: String,
    id: String,
    owner: String,
    field: &'static str,
}
impl Packet {
    fn send(self, payload: Value) -> Result<Value> {
        let mut response =
            pairing::seal(&self.key[..], &format!("{}/response", self.route), payload)?;
        response["version"] = json!(1);
        response["id"] = json!(self.id);
        response[self.field] = json!(self.owner);
        Ok(response)
    }
}

pub struct State {
    pub pairing: Pairing,
    origin: String,
    computer: String,
    address: Option<IpAddr>,
    bootstrap: Option<Bootstrap>,
    peer: Option<Device>,
    pub approved: bool,
    pub tablet: bool,
    pub allow_input: bool,
    pub allow_close: bool,
    pub allow_create: bool,
    pub allow_browser: bool,
    pub limits: Value,
    pub telemetry: Value,
    pub menus: choices::Menus,
    pub speech: speech::Speech,
    pub sessions: Vec<Value>,
    pub screens: Vec<Value>,
    pub events: VecDeque<Value>,
    pub signals: Vec<Value>,
    seen: VecDeque<(String, Instant)>,
}
fn reply(status: u16, body: Value) -> Value {
    json!({"status":status,"body":body})
}
fn fresh(time: &Value) -> bool {
    time.as_i64()
        .is_some_and(|n| n.abs_diff(chrono::Utc::now().timestamp_millis()) <= 90000)
}
fn matches(val: &Value, expected: &str) -> bool {
    !expected.is_empty()
        && val
            .as_str()
            .is_some_and(|s| bool::from(s.as_bytes().ct_eq(expected.as_bytes())))
}
impl State {
    pub fn new(origin: String, tablet: bool) -> Result<Self> {
        Ok(Self {
            origin,
            tablet,
            pairing: Pairing::new(if tablet { TABLET } else { GLASSES })?,
            computer: pairing::id(32)?,
            address: None,
            bootstrap: None,
            peer: None,
            approved: false,
            allow_input: false,
            allow_close: false,
            allow_create: false,
            allow_browser: false,
            limits: Value::Null,
            telemetry: Value::Null,
            menus: Default::default(),
            speech: Default::default(),
            sessions: vec![],
            screens: vec![],
            events: VecDeque::new(),
            signals: vec![],
            seen: VecDeque::new(),
        })
    }
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn approved_lan_ipv4(&self) -> Option<std::net::Ipv4Addr> {
        if !self.approved || self.expired() {
            return None;
        }
        let addr = self
            .origin
            .strip_prefix("http://")?
            .parse::<std::net::SocketAddrV4>()
            .ok()?;
        addr.ip().is_private().then_some(*addr.ip())
    }
    pub fn expired(&self) -> bool {
        self.peer
            .as_ref()
            .is_some_and(|p| p.expires <= Instant::now())
            || self.peer.is_none()
                && self
                    .bootstrap
                    .as_ref()
                    .is_some_and(|b| b.expires <= Instant::now())
    }
    pub fn name(&self) -> Option<&str> {
        self.peer.as_ref().map(|p| p.name.as_str())
    }
    pub fn binding(&self) -> bool {
        self.bootstrap.is_some()
    }
    pub fn approve(&mut self) {
        self.approve_for(Duration::from_secs(12 * 3600))
    }
    pub fn approve_for(&mut self, ttl: Duration) {
        if !self.expired()
            && let Some(p) = &mut self.peer
        {
            p.expires = Instant::now() + ttl;
            self.approved = true;
        }
    }
    pub fn revoke(&mut self) {
        self.approved = false;
        self.peer = None;
        self.bootstrap = None;
        self.address = None;
        self.events.clear();
        self.signals.clear();
        self.sessions.clear();
        self.screens.clear();
        self.seen.clear();
        self.allow_input = false;
        self.allow_close = false;
        self.allow_create = false;
        self.allow_browser = false;
        self.limits = Value::Null;
        self.telemetry = Value::Null;
        self.menus.clear();
        self.speech = Default::default();
    }
    pub fn route(&mut self, from: IpAddr, path: &str, v: Value) -> Result<Value> {
        self.route_with(from, path, v, None)
    }
    pub fn route_with(
        &mut self,
        from: IpAddr,
        path: &str,
        v: Value,
        mobile: Mobile<'_>,
    ) -> Result<Value> {
        if self.expired() {
            self.revoke()
        }
        if path == "/g2/discover" && !self.tablet {
            return Ok(
                json!({"type":"canvastty-local","version":2,"pairing":self.pairing.available()}),
            );
        }
        if (self.tablet && path == "/pair/start") || (!self.tablet && path == "/g2/pair-start") {
            return self.pairing.start(&v, from);
        }
        if (self.tablet && path == "/pair/finish") || (!self.tablet && path == "/g2/pair-finish") {
            let deadline = self.pairing.until;
            let pin = self.pairing.pin.clone();
            let result = self.pairing.finish(&v, from)?;
            self.address = Some(from);
            if self.tablet {
                let id = pairing::id(16)?;
                let key = Sha256::new()
                    .chain_update(&result.key[..])
                    .chain_update(b"CanvasLink/channel/1")
                    .finalize();
                self.peer = Some(Device {
                    id: id.clone(),
                    name: result.name,
                    key: Zeroizing::new(key.into()),
                    seq: 0,
                    token: Zeroizing::new(String::new()),
                    expires: deadline,
                });
                return Ok(json!({"id":id,"proof":result.proof}));
            }
            let bootstrap = v["id"].as_str().ok_or(DENIED)?.to_owned();
            let connection = json!({"version":1,"computer":self.computer,"key":hex::encode(result.key.as_slice()),"bootstrapId":bootstrap,"origins":[self.origin]});
            let id = pairing::id(16)?;
            let mut packet = pairing::seal(
                &result.key[..],
                &format!("CanvasTTY/local/1/{bootstrap}/legacy/{id}/response"),
                json!({"connection":connection,"code":&*pin}),
            )?;
            packet["id"] = json!(id);
            packet["version"] = json!(1);
            self.bootstrap = Some(Bootstrap {
                id: bootstrap,
                key: result.key,
                code: pin,
                expires: deadline,
            });
            return Ok(json!({"proof":result.proof,"packet":packet}));
        }
        if self.address != Some(from) {
            return Err(DENIED);
        }
        match (self.tablet, path) {
            (true, "/channel") => self.channel(v),
            (false, "/g2/link") => self.link(v, mobile),
            _ => Err(DENIED),
        }
    }
    fn channel(&mut self, v: Value) -> Result<Value> {
        let peer = self.peer.as_mut().ok_or(DENIED)?;
        let seq = v["seq"]
            .as_u64()
            .filter(|&n| n > peer.seq && n < 1 << 53)
            .ok_or(DENIED)?;
        if v["id"] != peer.id {
            return Err(DENIED);
        }
        let prefix = format!("CanvasLink/1/{}/{seq}", peer.id);
        let body = pairing::open(&peer.key[..], &format!("{prefix}/request"), &v, 131072)?;
        peer.seq = seq;
        let mut revoke = false;
        let answer = match body["type"].as_str() {
            Some("poll") => {
                json!({"messages":if self.approved{std::mem::take(&mut self.signals)}else{vec![]},"source":"CanvasTTY"})
            }
            Some("signal") if self.approved && self.events.len() < 16 => {
                let signal = &body["message"];
                if !matches!(
                    signal["type"].as_str(),
                    Some("answer" | "disconnect" | "ping")
                ) {
                    return Err(DENIED);
                }
                self.events.push_back(signal.clone());
                json!({"ok":true})
            }
            Some("revoke") => {
                revoke = true;
                json!({"ok":true})
            }
            _ => return Err(DENIED),
        };
        let mut response = pairing::seal(&peer.key[..], &format!("{prefix}/response"), answer)?;
        response["id"] = json!(peer.id);
        response["seq"] = json!(seq);
        if revoke {
            self.revoke()
        }
        Ok(response)
    }
    fn remember(&mut self, id: &str) -> Result<()> {
        while self
            .seen
            .front()
            .is_some_and(|(_, t)| t.elapsed() >= Duration::from_secs(180))
        {
            self.seen.pop_front();
        }
        if self.seen.len() >= 2048 || self.seen.iter().any(|(prior, _)| prior == id) {
            return Err(DENIED);
        }
        self.seen.push_back((id.into(), Instant::now()));
        Ok(())
    }
    fn open_packet(&mut self, v: Value) -> Result<(Packet, Value)> {
        if v["version"] != 1 || !v.is_object() {
            return Err(DENIED);
        }
        let id = v["id"]
            .as_str()
            .filter(|s| pairing::valid(s, 16))
            .ok_or(DENIED)?;
        let (key, tag, field, owner) = if let Some(b) = &self.bootstrap
            && v["bootstrapId"] == b.id
            && v.get("deviceId").is_none()
        {
            (b.key.clone(), "bootstrap", "bootstrapId", b.id.clone())
        } else if let Some(d) = &self.peer
            && v["deviceId"] == d.id
            && v.get("bootstrapId").is_none()
        {
            (d.key.clone(), "device", "deviceId", d.id.clone())
        } else {
            return Err(DENIED);
        };
        let route = format!("CanvasTTY/local/1/{}/{tag}/{owner}/{id}", self.computer);
        let request = pairing::open(&key[..], &format!("{route}/request"), &v, 1_900_000)?;
        if !fresh(&request["sentAt"]) {
            return Err(DENIED);
        }
        self.remember(id)?;
        Ok((
            Packet {
                key,
                route,
                id: id.into(),
                owner,
                field,
            },
            request,
        ))
    }
    fn link(&mut self, v: Value, mobile: Mobile<'_>) -> Result<Value> {
        let (packet, request) = self.open_packet(v)?;
        self.handle_packet(packet, request, mobile)
    }
    fn handle_packet(
        &mut self,
        packet: Packet,
        request: Value,
        mobile: Mobile<'_>,
    ) -> Result<Value> {
        let response = if request["method"] == "GET"
            && request["path"] == "/g2/api/home"
            && request["token"] == ""
        {
            Ok(reply(401, json!({"error":"unauthorized"})))
        } else if packet.field == "bootstrapId" {
            self.bind(&request)
        } else {
            self.api(&request, mobile)
        };
        let payload = response.unwrap_or_else(|_| reply(403, json!({"error":DENIED})));
        packet.send(payload)
    }
    fn voice_allowed(&self, packet: &Packet, r: &Value) -> bool {
        self.approved
            && self.allow_input
            && !self.expired()
            && !self.tablet
            && packet.field == "deviceId"
            && self
                .peer
                .as_ref()
                .is_some_and(|p| p.id == packet.owner && matches(&r["token"], &p.token))
            && self
                .sessions
                .iter()
                .any(|s| s["id"] == r["body"]["sessionId"])
    }
    // Only a speech request releases the state lock between authorization and a response.
    // A second listener can still cancel it or revoke the device while the local engine runs.
    pub fn device_request(
        shared: &std::sync::Mutex<Self>,
        from: IpAddr,
        path: &str,
        v: Value,
    ) -> Result<Value> {
        let mut s = shared.lock().map_err(|_| DENIED)?;
        if s.tablet || path != "/g2/link" {
            return s.route(from, path, v);
        }
        if s.expired() {
            s.revoke();
        }
        if s.address != Some(from) {
            return Err(DENIED);
        }
        let (packet, mut request) = s.open_packet(v)?;
        if request["path"] != "/g2/api/voice"
            || request["method"] != "POST"
            || packet.field != "deviceId"
        {
            return s.handle_packet(packet, request, None);
        }
        if !s.voice_allowed(&packet, &request) || !fresh(&request["body"]["sentAt"]) {
            return packet.send(reply(403, json!({"error":DENIED})));
        }
        let result = match s.speech.begin(&mut request["body"]) {
            Ok(speech::Start::Run(mut job)) => {
                drop(s);
                let result = job.run();
                let mut guard = shared.lock().map_err(|_| DENIED)?;
                let state = &mut *guard;
                if !state.voice_allowed(&packet, &request) || state.address != Some(from) {
                    state.speech.stop_job(&job);
                    Err(DENIED)
                } else {
                    let open = state.menus.current(&job.session);
                    state.speech.finish(*job, result, &mut state.events, open)
                }
            }
            Ok(speech::Start::Answer(reply)) => Ok(reply),
            Err(e) => Err(e),
        };
        packet.send(result.unwrap_or_else(|code| {
            reply(
                match code {
                    DENIED => 403,
                    "busy" => 429,
                    "invalid-audio" | "invalid-purpose" => 400,
                    _ => 409,
                },
                json!({"error":code}),
            )
        }))
    }
    fn bind(&mut self, r: &Value) -> Result<Value> {
        let pending = self.bootstrap.as_ref().ok_or(DENIED)?;
        if self.peer.is_some()
            || r["path"] != "/g2/api/pair"
            || r["method"] != "POST"
            || !matches(&r["body"]["code"], &pending.code)
        {
            return Err(DENIED);
        }
        let name = r["body"]["name"]
            .as_str()
            .unwrap_or("Even App")
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect();
        let d = Device {
            id: pairing::id(16)?,
            key: Zeroizing::new(pairing::random()?),
            token: Zeroizing::new(pairing::id(32)?),
            name,
            seq: 0,
            expires: pending.expires,
        };
        let answer = reply(
            202,
            json!({"id":d.id,"token":&*d.token,"transportKey":hex::encode(d.key.as_slice()),"state":"pending"}),
        );
        self.peer = Some(d);
        self.bootstrap = None;
        Ok(answer)
    }
    fn api(&mut self, r: &Value, mobile: Mobile<'_>) -> Result<Value> {
        let peer = self.peer.as_ref().ok_or(DENIED)?;
        if !matches(&r["token"], &peer.token) {
            return Err(DENIED);
        }
        let path = r["path"]
            .as_str()
            .filter(|s| s.len() <= 512)
            .ok_or(DENIED)?;
        let method = r["method"].as_str().ok_or(DENIED)?;
        if path == "/g2/api/pair-status" && method == "GET" {
            return Ok(reply(
                200,
                json!({"state":if self.approved{"approved"}else{"pending"}}),
            ));
        }
        if !self.approved {
            return Err(DENIED);
        }
        if let Some(dispatch) = mobile {
            let b = &r["body"];
            if path != "/g2/api/mobile"
                || method != "POST"
                || b["version"] != 1
                || !fresh(&b["sentAt"])
                || b.as_object().is_none_or(|o| o.len() != 4)
            {
                return Err(DENIED);
            }
            let id = b["id"]
                .as_str()
                .filter(|id| pairing::valid(id, 16))
                .ok_or(DENIED)?;
            self.remember(&format!("action/{id}"))?;
            return Ok(match dispatch(&b["action"]) {
                Ok(value) => reply(200, value),
                Err(code) => reply(
                    match code {
                        "invalid-request" => 400,
                        "not-shared" | "not-permitted" => 403,
                        "busy" => 429,
                        _ => 409,
                    },
                    json!({"error":code}),
                ),
            });
        }
        if method == "GET" {
            if path == "/g2/api/home" {
                return Ok(reply(
                    200,
                    json!({"sessions":self.sessions,"limits":self.limits,"localOrigins":[self.origin],"speechAvailable":self.allow_input && self.speech.available(),"speechModel":self.speech.label(),"computerName":"CanvasTTY","features":{"terminalChoices":self.allow_input,"manualInput":self.allow_input,"sessionClose":self.allow_close,"sessionRename":self.allow_input,"projectBrowser":self.allow_browser,"sessionCreate":self.allow_create}}),
                ));
            }
            if let Some(id) = path.strip_prefix("/g2/api/terminal?id=") {
                let display = self
                    .screens
                    .iter()
                    .find(|s| s["session"]["id"] == id)
                    .ok_or(DENIED)?;
                return Ok(reply(200, display.clone()));
            }
            return Err(DENIED);
        }
        if method != "POST" {
            return Err(DENIED);
        }
        let b = &r["body"];
        if path == "/g2/api/device-state" {
            let version = b["clientVersion"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .filter(|ch| !ch.is_control())
                .take(24)
                .collect::<String>();
            let display = if b["display"] == "confirmed" {
                "confirmed"
            } else {
                "unknown"
            };
            let mic = b["microphone"]
                .as_str()
                .filter(|m| matches!(*m, "never" | "on" | "off"))
                .unwrap_or("unknown");
            self.telemetry = json!({"clientVersion":version,"display":display,"microphone":mic});
            return Ok(reply(200, json!({"accepted":true})));
        }
        if path == "/g2/api/cancel" {
            if let Some(id) = b["requestId"].as_str() {
                self.speech.cancel(id);
            }
            return Ok(reply(200, json!({"cancelled":true})));
        }
        if self.events.len() >= 8 || !fresh(&b["sentAt"]) {
            return Err(DENIED);
        }
        let action = b["requestId"]
            .as_str()
            .filter(|s| pairing::valid(s, 16))
            .ok_or(DENIED)?;
        if path != "/g2/api/create" && !self.sessions.iter().any(|s| s["id"] == b["sessionId"]) {
            return Err(DENIED);
        }
        if path == "/g2/api/control" && self.allow_input {
            let session = b["sessionId"].as_str().ok_or(DENIED)?;
            if matches!(b["action"].as_str(), Some("choose" | "custom")) {
                let event = self
                    .screens
                    .iter()
                    .find(|s| s["session"]["id"] == session)
                    .and_then(|s| self.menus.event(s, b))
                    .ok_or(DENIED)?;
                self.remember(&format!("action/{action}"))?;
                self.events.push_back(event);
                return Ok(reply(202, json!({"accepted":true,"pending":true})));
            }
            if self.menus.current(session) {
                return Ok(reply(409, json!({"error":"menu-open"})));
            }
        }
        let cmd = match path {
            "/g2/api/control" if self.allow_input && b["action"] == "text" => "text",
            "/g2/api/session-rename" if self.allow_input => "rename",
            "/g2/api/session-close" if self.allow_close => "close",
            "/g2/api/browser" if self.allow_browser => "browser",
            "/g2/api/create" if self.allow_create => "create",
            _ => return Err(DENIED),
        };
        let text = b["text"]
            .as_str()
            .or_else(|| b["title"].as_str())
            .unwrap_or("");
        if text.len() > 4096
            || text.chars().any(|v| v.is_control() && v != '\n')
            || matches!(cmd, "text" | "rename") && text.trim().is_empty()
        {
            return Err(DENIED);
        }
        self.remember(&format!("action/{action}"))?;
        self.events.push_back(
            json!({"type":cmd,"id":b["sessionId"],"text":text,"provider":b["provider"]}),
        );
        Ok(reply(202, json!({"accepted":true,"pending":true})))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn peer() -> Device {
        Device {
            id: "a".repeat(32),
            key: Zeroizing::new([3; 32]),
            token: Zeroizing::new("f".repeat(64)),
            name: "dummy".into(),
            seq: 0,
            expires: Instant::now() + Duration::from_secs(60),
        }
    }
    fn post_device(s: &std::sync::Mutex<State>, path: &str, body: Value) -> Value {
        let computer = s.lock().unwrap().computer.clone();
        let id = pairing::id(16).unwrap();
        let device = "a".repeat(32);
        let aad = format!("CanvasTTY/local/1/{computer}/device/{device}/{id}");
        let mut packet = pairing::seal(
            &[3; 32],
            &format!("{aad}/request"),
            json!({"method":"POST","path":path,"body":body,
            "token":"f".repeat(64),"sentAt":chrono::Utc::now().timestamp_millis()}),
        )
        .unwrap();
        packet["version"] = json!(1);
        packet["id"] = json!(id);
        packet["deviceId"] = json!(device);
        let response =
            State::device_request(s, "127.0.0.1".parse().unwrap(), "/g2/link", packet).unwrap();
        pairing::open(&[3; 32], &format!("{aad}/response"), &response, 16384).unwrap()
    }
    #[test]
    fn g2_speech_uses_selected_session_cancellation_and_exact_receipts() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use std::sync::{Arc, Mutex};
        let dir = tempfile::tempdir().unwrap();
        let exe = crate::test_provider::fixture(dir.path());
        let mut state = State::new("http://127.0.0.1:3481".into(), false).unwrap();
        state.address = Some("127.0.0.1".parse().unwrap());
        state.peer = Some(peer());
        state.approve();
        state.sessions.push(json!({"id":"1","provider":"codex"}));
        state.speech.fixture(exe.to_str().unwrap());
        let s = Arc::new(Mutex::new(state));
        let make = |id: &str, byte: u8, purpose: &str| {
            json!({"sessionId":"1","purpose":purpose,
            "requestId":id.repeat(32),"sentAt":chrono::Utc::now().timestamp_millis(),
            "audio":STANDARD.encode(vec![byte;6400])})
        };
        let url = "/g2/api/voice";
        assert_eq!(post_device(&s, url, make("1", 8, "input"))["status"], 403);
        s.lock().unwrap().allow_input = true;
        for _ in 0..2 {
            let out = post_device(&s, url, make("1", 8, "input"));
            assert_eq!(out["status"], 200);
            assert_eq!(out["body"]["transcript"], "Тест — 你好");
        }
        assert_eq!(s.lock().unwrap().events.len(), 1);
        assert_eq!(post_device(&s, url, make("1", 9, "input"))["status"], 409);
        assert_eq!(
            post_device(&s, url, make("2", 8, "rename"))["body"]["accepted"],
            true
        );
        assert_eq!(
            post_device(&s, url, make("3", 0, "input"))["body"]["accepted"],
            false
        );
        assert_eq!(s.lock().unwrap().events.len(), 1);
        for (id, revoke) in [("4", false), ("5", true)] {
            let job = make(id, 22, "input");
            let state = s.clone();
            let worker = std::thread::spawn(move || post_device(&state, url, job));
            let deadline = Instant::now() + Duration::from_secs(4);
            while !s.lock().unwrap().speech.busy() {
                assert!(Instant::now() < deadline, "speech job did not start");
                std::thread::sleep(Duration::from_millis(10));
            }
            if revoke {
                s.lock().unwrap().revoke();
                assert_eq!(worker.join().unwrap()["status"], 403);
            } else {
                assert_eq!(
                    post_device(&s, "/g2/api/cancel", json!({"requestId":id.repeat(32)}))["body"]["cancelled"],
                    true
                );
                assert_eq!(worker.join().unwrap()["body"]["cancelled"], true);
            }
            assert!(Instant::now() < deadline);
        }
        assert!(s.lock().unwrap().events.is_empty());
    }
    #[test]
    fn g2_menu_browser_and_telemetry_require_matching_grants() {
        let mut state = State::new("http://127.0.0.1:3481".into(), false).unwrap();
        state.address = Some("127.0.0.1".parse().unwrap());
        state.peer = Some(peer());
        state.approve();
        let info = json!({"id":"1","provider":"codex"});
        let display = state
            .menus
            .view(&info, "Choose\n> 1. First\n  2. Second\nEnter to confirm");
        let menu = display["interaction"]["id"].clone();
        state.screens.push(display);
        state.sessions.push(info);
        let shared = std::sync::Mutex::new(state);
        let action = || json!({"sessionId":"1","requestId":pairing::id(16).unwrap(),"action":"choose","index":1,"menuId":menu,"sentAt":chrono::Utc::now().timestamp_millis()});
        assert_eq!(
            post_device(&shared, "/g2/api/browser", action())["status"],
            403
        );
        assert_eq!(
            post_device(&shared, "/g2/api/control", action())["status"],
            403
        );
        shared.lock().unwrap().allow_input = true;
        assert_eq!(
            post_device(&shared, "/g2/api/control", action())["status"],
            202
        );
        let mut typing = action();
        typing["action"] = json!("text");
        typing["text"] = json!("no");
        assert_eq!(
            post_device(&shared, "/g2/api/control", typing)["status"],
            409
        );
        shared.lock().unwrap().allow_browser = true;
        assert_eq!(
            post_device(&shared, "/g2/api/browser", action())["status"],
            202
        );
        assert_eq!(
            post_device(
                &shared,
                "/g2/api/device-state",
                json!({"clientVersion":"1.2","display":"confirmed","microphone":"on","debug":["discard"]})
            )["status"],
            200
        );
        let mut state = shared.lock().unwrap();
        assert_eq!(state.telemetry["clientVersion"], "1.2");
        assert!(state.telemetry.get("debug").is_none());
        assert_eq!(state.events.len(), 2);
        state.revoke();
        assert!(state.telemetry.is_null() && state.events.is_empty() && !state.allow_browser);
    }
    #[test]
    fn tablet_replay_and_revocation() {
        let ip = "127.0.0.1".parse().unwrap();
        let mut state = State::new("http://127.0.0.1:3499".into(), true).unwrap();
        state.address = Some(ip);
        state.peer = Some(peer());
        let client = |n: usize| {
            let name = "a".repeat(32);
            let mut v = pairing::seal(
                &[3; 32],
                &format!("CanvasLink/1/{name}/{n}/request"),
                json!({"type":"poll"}),
            )
            .unwrap();
            v["id"] = json!(name);
            v["seq"] = json!(n);
            v
        };
        assert!(
            state
                .route("127.0.0.2".parse().unwrap(), "/channel", client(1))
                .is_err()
        );
        state.approve();
        let v = client(1);
        assert!(state.route(ip, "/channel", v.clone()).is_ok());
        assert!(state.route(ip, "/channel", v).is_err());
        state.revoke();
        assert!(state.route(ip, "/channel", client(2)).is_err());
    }
    #[test]
    fn glasses_direction_authorization_and_revocation() {
        let ip = "127.0.0.1".parse().unwrap();
        let mut s = State::new("http://127.0.0.1:3481".into(), false).unwrap();
        s.peer = Some(peer());
        s.address = Some(ip);
        let computer = s.computer.clone();
        let device = "a".repeat(32);
        let request = |id: &str| {
            let aad = format!("CanvasTTY/local/1/{computer}/device/{device}/{id}");
            let mut packet=pairing::seal(&[3;32],&format!("{aad}/request"),json!({"method":"GET","path":"/g2/api/home","token":"f".repeat(64),"sentAt":chrono::Utc::now().timestamp_millis()})).unwrap();
            packet["version"] = json!(1);
            packet["id"] = json!(id);
            packet["deviceId"] = json!(device);
            (packet, aad)
        };
        let (q, aad) = request(&"1".repeat(32));
        let result = s.route(ip, "/g2/link", q.clone()).unwrap();
        assert_eq!(
            pairing::open(&[3; 32], &format!("{aad}/response"), &result, 8192).unwrap()["status"],
            403
        );
        s.approve();
        assert!(s.route(ip, "/g2/link", q).is_err());
        let (q, aad) = request(&"2".repeat(32));
        let result = s.route(ip, "/g2/link", q).unwrap();
        let clear = pairing::open(&[3; 32], &format!("{aad}/response"), &result, 8192).unwrap();
        assert_eq!(clear["status"], 200);
        assert_eq!(clear["body"]["sessions"], json!([]));
        assert_eq!(clear["body"]["features"]["manualInput"], false);
        s.revoke();
        assert!(s.route(ip, "/g2/link", request(&"3".repeat(32)).0).is_err());
    }
}
