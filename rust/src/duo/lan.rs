//! CanvasDuoService v2.2.2 LAN transport. Only a host-selected local interface is bound.
use super::*;
use crate::pairing;
use base64::engine::general_purpose::STANDARD;
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use tiny_http::{Header, Method, Response, Server};
use zeroize::Zeroizing;

#[cfg(feature = "duo-p2p")]
#[path = "peer.rs"]
pub(crate) mod peer;

const PREFIX: &str = "canvasduo://";
const REQUEST: &str = "CanvasDuo/1/request";
const RESPONSE: &str = "CanvasDuo/1/response";
const LIMIT: usize = 2 * 1024 * 1024;
const DENIED: &str = "Не удалось подтвердить запрос Canvas Duo";
const BAD: &str = "Неверное приглашение Canvas Duo";
const TTL: Duration = Duration::from_secs(3600);
pub struct Request {
    pub command: Value,
    pub reply: SyncSender<Result<Value, String>>,
    pub until: Instant,
}
pub fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn local(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v) if v.is_loopback() || v.is_private() || v.is_link_local() || (v.octets()[0]==100 && (64..=127).contains(&v.octets()[1])))
}
pub(crate) fn decode_invite(s: &str) -> Result<Value, String> {
    let encoded = s
        .trim()
        .strip_prefix(PREFIX)
        .filter(|s| s.len() <= 1788)
        .ok_or(BAD)?;
    let bytes = Zeroizing::new(URL_SAFE_NO_PAD.decode(encoded).map_err(|_| BAD)?);
    let v: Value = serde_json::from_slice(&bytes).map_err(|_| BAD)?;
    Ok(v)
}
fn parse_invite(s: &str) -> Result<(SocketAddr, Zeroizing<[u8; 32]>), String> {
    let v = decode_invite(s)?;
    let ip: IpAddr = v["host"].as_str().ok_or(BAD)?.parse().map_err(|_| BAD)?;
    let n = v["port"]
        .as_u64()
        .filter(|p| (1..=65535).contains(p))
        .ok_or(BAD)? as u16;
    if v["version"] != 1 || !local(ip) {
        return Err(BAD.into());
    }
    let key = secret(&v["key"])?;
    Ok(((ip, n).into(), key))
}
fn secret(v: &Value) -> Result<Zeroizing<[u8; 32]>, String> {
    let mut key = Zeroizing::new([0; 32]);
    let raw = v.as_str().filter(|s| s.len() == 43).ok_or(BAD)?;
    if URL_SAFE_NO_PAD
        .decode_slice(raw, &mut key[..])
        .map_err(|_| BAD)?
        != 32
    {
        return Err(BAD.into());
    }
    Ok(key)
}
fn seal(key: &[u8], aad: &str, value: Value) -> io::Result<Vec<u8>> {
    let (nonce, data) = pairing::seal_bytes(key, aad, value).map_err(io::Error::other)?;
    let (text, tag) = data.split_at(data.len() - 16);
    Ok(serde_json::to_vec(
        &json!({"nonce":STANDARD.encode(nonce),"tag":STANDARD.encode(tag),"data":STANDARD.encode(text)}),
    )?)
}
fn open(key: &[u8], aad: &str, body: &[u8]) -> Option<Value> {
    let packet: Value = serde_json::from_slice(body).ok()?;
    let nonce: [u8; 12] = STANDARD
        .decode(packet["nonce"].as_str()?)
        .ok()?
        .try_into()
        .ok()?;
    let tag: [u8; 16] = STANDARD
        .decode(packet["tag"].as_str()?)
        .ok()?
        .try_into()
        .ok()?;
    let mut data = STANDARD.decode(packet["data"].as_str()?).ok()?;
    data.extend_from_slice(&tag);
    pairing::open_bytes(key, aad, nonce, data).ok()
}
#[derive(Default)]
struct Room {
    peer: Option<String>,
    requests: [VecDeque<Instant>; 7],
    seen: HashMap<String, Instant>,
    last: Option<Instant>,
}
impl Room {
    fn authorize(&mut self, command: &Value) -> Option<(String, bool)> {
        fn identifier(v: &Value) -> Option<&str> {
            v.as_str().filter(|s| {
                (1..=80).contains(&s.len())
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
        }
        let id = identifier(&command["id"])?;
        let peer = identifier(&command["peer"])?;
        let first = self.peer.is_none();
        let t = Instant::now();
        // CanvasDuoService meters bulk traffic separately from pointer and control messages.
        let (lane, cap) = match (command["action"].as_str(), command["channel"].as_str()) {
            (Some("resource"), Some("file-upload")) => (1, 16),
            (Some("resource"), Some("chunk" | "chunk-abandon")) => (2, 22),
            (Some("cursor"), _) if command["cardId"] == "canvas" => (3, 20),
            (Some("drag"), _) => (4, 20),
            (Some("document-page"), _) => (5, 22),
            (Some("heartbeat"), _) => (6, 4),
            _ => (0, 30),
        };
        let requests = &mut self.requests[lane];
        while requests
            .front()
            .is_some_and(|at| t.duration_since(*at) >= Duration::from_secs(1))
        {
            requests.pop_front();
        }
        if requests.len() >= cap
            || self.peer.as_deref().is_some_and(|v| v != peer)
            || command["at"].as_i64()?.abs_diff(now()) > 60000
        {
            return None;
        }
        requests.push_back(t);
        self.seen
            .retain(|_, at| t.duration_since(*at) <= Duration::from_secs(120));
        if self.seen.len() >= 10000 || self.seen.contains_key(id) {
            return None;
        }
        self.seen.insert(id.into(), t);
        if first {
            self.peer = Some(peer.into());
        }
        self.last = Some(t);
        Some((id.into(), first))
    }
}
fn receive(req: &mut tiny_http::Request, addr: SocketAddr, key: &[u8]) -> Option<Value> {
    if req.url() != "/duo"
        || req.method() != &Method::Post
        || !local(req.remote_addr()?.ip())
        || req.headers().iter().any(|h| h.field.equiv("Origin"))
        || !req
            .headers()
            .iter()
            .any(|h| h.field.equiv("Host") && h.value.as_str() == addr.to_string())
    {
        return None;
    }
    let n = req.body_length().filter(|n| *n <= 65536)?;
    let mut buf = vec![0; n];
    req.as_reader().read_exact(&mut buf).ok()?;
    open(key, REQUEST, &buf)
}
type Reply = Result<Value, String>;
fn dispatch(
    command: Value,
    first: bool,
    event: &dyn Fn(Event) -> io::Result<()>,
) -> io::Result<(Receiver<Reply>, Instant)> {
    if first {
        event(Event::Joined)?
    }
    let (reply, rx) = mpsc::sync_channel(1);
    let until = Instant::now() + Duration::from_secs(6);
    event(Event::Request(Request {
        command,
        reply,
        until,
    }))?;
    Ok((rx, until))
}
fn response(id: &str, result: Reply) -> Value {
    match result {
        Ok(snapshot) => json!({"id":id,"ok":true,"snapshot":snapshot}),
        Err(error) => json!({"id":id,"ok":false,"error":error}),
    }
}
pub fn host(ctx: &Context, ip: IpAddr) -> Result<(Link, String), String> {
    if !local(ip) {
        return Err("Укажите локальный адрес IPv4".into());
    }
    let server = Server::http((ip, 0)).map_err(|e| e.to_string())?;
    let addr = server.server_addr().to_ip().ok_or(BAD)?;
    let key = Zeroizing::new(pairing::random::<32>()?);
    let invite = json!({"version":1,"host":ip.to_string(),"port":addr.port(),"key":URL_SAFE_NO_PAD.encode(&key[..])});
    let invitation = format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(invite.to_string()));
    let link = Link::run(ctx, true, move |stopped, _, event| {
        let mut room = Room::default();
        let expires = Instant::now() + TTL;
        while !stopped.load(Ordering::Acquire) {
            if room.last.is_none() && Instant::now() >= expires {
                return Err(io::Error::other("Срок приглашения истёк"));
            }
            if room
                .last
                .is_some_and(|t| t.elapsed() > Duration::from_secs(15))
            {
                return Err(io::Error::other("Duo не отвечает"));
            }
            let Some(mut http) = server.recv_timeout(Duration::from_millis(120))? else {
                continue;
            };
            let request = receive(&mut http, addr, &key[..])
                .and_then(|msg| room.authorize(&msg).map(|(id, first)| (msg, id, first)));
            let Some((command, id, first)) = request else {
                let _ = http.respond(Response::empty(403));
                continue;
            };
            if stopped.load(Ordering::Acquire) {
                break;
            }
            let leave = command["action"] == "leave";
            let (rx, until) = dispatch(command, first, event)?;
            let result = match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(result) => response(&id, result),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    response(&id, Err("Canvas Duo: время ожидания ответа истекло".into()))
                }
            };
            if stopped.load(Ordering::Acquire) {
                break;
            }
            let mut response = Response::from_data(seal(&key[..], RESPONSE, result)?);
            for (k, v) in [
                ("Content-Type", "application/json"),
                ("Cache-Control", "no-store"),
                ("X-Content-Type-Options", "nosniff"),
            ] {
                response.add_header(Header::from_bytes(k, v).unwrap())
            }
            let _ = http.respond(response);
            if leave {
                break;
            }
        }
        Ok(())
    });
    Ok((link, invitation))
}
fn request(key: &[u8], peer: &str, mut command: Value) -> io::Result<(String, Vec<u8>)> {
    let id = pairing::id(16).map_err(io::Error::other)?;
    command["id"] = json!(id);
    command["peer"] = json!(peer);
    command["at"] = json!(now());
    let data = seal(key, REQUEST, command)?;
    if data.len() > 65536 {
        return Err(io::Error::other("Слишком большая правка Duo"));
    }
    Ok((id, data))
}
fn unpack(id: &str, key: &[u8], bytes: &[u8]) -> io::Result<Value> {
    let denied = || io::Error::other(DENIED);
    let mut result = open(key, RESPONSE, bytes).ok_or_else(denied)?;
    if result["id"] != id {
        return Err(denied());
    }
    if result["ok"] != true {
        return Ok(
            json!({"error":result["error"].as_str().unwrap_or(DENIED).chars().take(360).collect::<String>()}),
        );
    }
    let snapshot = &mut result["snapshot"];
    if snapshot["cards"].as_array().is_none_or(|a| a.len() > 128)
        || snapshot["comments"]
            .as_array()
            .is_none_or(|a| a.len() > 100)
        || snapshot["cursors"].as_array().is_none_or(|a| a.len() > 8)
    {
        return Err(io::Error::other(
            "Неподдерживаемый размер или формат общего холста",
        ));
    }
    Ok(snapshot.take())
}

fn guest(
    stopped: &AtomicBool,
    queue: Receiver<Value>,
    event: &dyn Fn(Event) -> io::Result<()>,
    mut rpc: impl FnMut(Value) -> io::Result<Value>,
) -> io::Result<()> {
    let mut first = true;
    let mut next = Instant::now();
    let mut version: Option<String> = None;
    let mut offsets = json!({});
    while !stopped.load(Ordering::Acquire) {
        let poll = Instant::now() >= next;
        let mut command = if poll {
            if let Some(ref v) = version {
                json!({"action":"updates","documentVersion":v,"outputOffsets":offsets})
            } else {
                json!({"action":"snapshot"})
            }
        } else {
            match queue.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(v) => v,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            }
        };
        if stopped.load(Ordering::Acquire) {
            break;
        }
        // Keep the local transfer ticket out of the wire message and out of the Files reply queue.
        let upload = command
            .as_object_mut()
            .and_then(|o| o.remove("_upload"))
            .and_then(|id| id.as_u64());
        let player = command
            .as_object_mut()
            .and_then(|o| o.remove("_player"))
            .and_then(|v| v.as_u64());
        // An ambiguous terminal input or edit must never be sent twice.
        let route = command["channel"]
            .as_str()
            .filter(|channel| {
                command["action"] == "resource"
                    && (crate::duo::themes::handles(channel)
                        || crate::duo::materials::handles(&command["channel"])
                        || crate::duo::remarks::handles(&command["channel"])
                        || crate::duo::service::data_channel(channel)
                        || crate::duo::surface::navigation::handles(channel)
                        || matches!(
                            *channel,
                            "browser-frame"
                                | crate::duo::avatar::CHANNEL
                                | "browser-input"
                                | crate::duo::service::CHANNEL
                        ))
            })
            .map(str::to_owned);
        let mut response = rpc(command)?;
        crate::duo::pages::receive(&mut response, stopped, &mut rpc)?;
        // Slow peers must still get a turn to send queued edits between polls.
        if poll {
            next = Instant::now() + Duration::from_millis(250);
        }
        // A private response route is derived from our command, never supplied by the peer.
        if let Some(obj) = response.as_object_mut() {
            obj.remove("_channel");
            obj.remove("_player");
            if let Some(ticket) = player {
                obj.insert("_player".into(), json!(ticket));
            }
            if let Some(route) = route {
                obj.insert("_channel".to_owned(), json!(route));
            }
        }
        if response["documentSync"] == true && response["document"]["settings"].is_object() {
            version = response["documentVersion"]
                .as_str()
                .filter(|v| pairing::valid(v, 32))
                .map(str::to_owned);
        } else if response["documentSync"] == false || response["error"].is_string() {
            version = None;
        }
        if response["partial"] != true
            && response["documentSync"] == true
            && let Some(cards) = response["cards"].as_array()
        {
            let mut next = json!({});
            for row in cards {
                if let Some(id) = row["id"].as_str().filter(|v| v.len() <= 160)
                    && let Some(at) = row["output"]["outputOffset"]
                        .as_u64()
                        .or_else(|| offsets[id].as_u64())
                {
                    next[id] = json!(at);
                }
            }
            offsets = next;
        }
        if first {
            if let Some(e) = response["error"].as_str() {
                return Err(io::Error::other(e.to_owned()));
            }
            event(Event::Joined)?;
            first = false
        }
        if let Some(ticket) = upload {
            let result = response
                .as_object_mut()
                .and_then(|o| o.remove("result"))
                .and_then(|mut r| r.as_object_mut()?.remove("value"))
                .ok_or_else(|| {
                    response["error"]
                        .as_str()
                        .unwrap_or("Duo upload rejected")
                        .chars()
                        .take(220)
                        .collect()
                });
            if result.is_ok() {
                event(Event::Message(response))?;
            }
            event(Event::Upload(ticket, result))?;
        } else {
            event(Event::Message(response))?;
        }
    }
    if !first {
        let _ = rpc(json!({"action":"leave"}));
    }
    Ok(())
}
pub fn join(ctx: &Context, invite: &str) -> Result<Link, String> {
    let decoded = decode_invite(invite)?;
    if decoded["version"] == 3 {
        #[cfg(feature = "duo-p2p")]
        return peer::join(ctx, &decoded, None);
        #[cfg(not(feature = "duo-p2p"))]
        return Err("P2P доступен в полной сборке".into());
    }
    let (addr, key) = parse_invite(invite)?;
    let peer = pairing::id(16)?;
    let url = format!("http://{addr}/duo");
    Ok(Link::run(ctx, true, move |stopped, queue, event| {
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(8)))
            .build()
            .new_agent();
        guest(stopped, queue, event, |command| {
            let (id, data) = request(&key[..], &peer, command)?;
            let denied = || io::Error::other(DENIED);
            let mut response = agent
                .post(url.as_str())
                .header("Content-Type", "application/json")
                .send(data.as_slice())
                .map_err(|error|match error {
                    ureq::Error::Timeout(_) => io::Error::new(io::ErrorKind::TimedOut, "Canvas Duo: нет ответа. Проверьте адрес хоста и доступность выбранной сети."),
                    ureq::Error::Io(e) => io::Error::new(e.kind(), "Canvas Duo: не удалось установить соединение с хостом."),
                    _ => denied(),
                })?;
            if response.status() != 200 {
                return Err(denied());
            }
            let bytes = response
                .body_mut()
                .with_config()
                .limit(LIMIT as u64)
                .read_to_vec()
                .map_err(|_| denied())?;
            unpack(&id, &key[..], &bytes)
        })
    }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upload_limit_leaves_room_for_control() {
        let mut room = Room::default();
        let mut command =
            json!({"peer":"qa","at":now(),"action":"resource","channel":"file-upload"});
        for n in 0..17 {
            command["id"] = n.to_string().into();
            assert_eq!(room.authorize(&command).is_some(), n < 16);
        }
        for action in ["heartbeat", "input", "drag", "document-page", "cursor"] {
            assert!(
                room.authorize(
                    &json!({"peer":"qa","at":now(),"id":action,"action":action,"cardId":"canvas"})
                )
                .is_some()
            );
        }
    }
    #[test]
    fn one_room_one_guest_and_no_repeated_input() {
        let mut room = Room::default();
        let mut command = json!({"peer":"qa-first","id":"one","at":now()});
        assert_eq!(room.authorize(&command), Some(("one".to_owned(), true)));
        assert!(room.authorize(&command).is_none());
        command["id"] = json!("two");
        command["peer"] = json!("qa-other");
        assert!(room.authorize(&command).is_none());
        command["peer"] = json!("qa-first");
        command["at"] = json!(now() - 61000);
        assert!(room.authorize(&command).is_none());
        command["at"] = json!(now());
        assert_eq!(room.authorize(&command), Some(("two".to_owned(), false)));
        assert!(parse_invite("canvasduo://").is_err());
        assert!(!local("0.0.0.0".parse().unwrap()));
        assert!(!local("1.1.1.1".parse().unwrap()));
    }
}

#[cfg(test)]
#[test]
fn private_reply_routes_are_local_and_strip_untrusted_peer_labels() {
    let stopped = AtomicBool::new(false);
    let (tx, queue) = mpsc::sync_channel(3);
    for cmd in [
        json!({"action":"resource","channel":"protocol","args":[],"_player":17}),
        json!({"action":"resource","channel":"browser-frame","args":[]}),
        json!({"action":"resource","channel":"files:read","args":[]}),
    ] {
        tx.send(cmd).unwrap();
    }
    let seen = std::cell::Cell::new(0);
    guest(&stopped,queue,&|message|{
        if let Event::Message(reply)=message{
            match reply["tag"].as_str(){
                Some("protocol")=>{assert_eq!(reply["_player"],17);assert!(reply.get("_channel").is_none());}
                Some("browser-frame")=>{assert!(reply.get("_player").is_none());assert_eq!(reply["_channel"],"browser-frame");}
                Some("files:read")=>{assert!(reply.get("_player").is_none() && reply.get("_channel").is_none());stopped.store(true,Ordering::Release);}
                _=>return Ok(()),
            }
            seen.set(seen.get()+1);
        }
        Ok(())
    },|cmd|{
        assert!(cmd.get("_player").is_none() && cmd.get("_channel").is_none());
        Ok(json!({"tag":cmd["channel"],"partial":true,"_channel":"plugins:service-request","_player":999}))
    }).unwrap();
    assert_eq!(seen.get(), 3);
}

#[cfg(test)]
#[test]
fn slow_snapshot_does_not_starve_queued_input() {
    let stopped = AtomicBool::new(false);
    let (tx, queue) = mpsc::sync_channel(1);
    tx.send(json!({"action":"comment"})).unwrap();
    let mut calls = Vec::new();
    guest(&stopped, queue, &|_| Ok(()), |cmd| {
        calls.push(cmd["action"].as_str().unwrap().to_owned());
        if calls.len() == 1 {
            std::thread::sleep(Duration::from_millis(280));
        } else {
            stopped.store(true, Ordering::Release);
        }
        Ok(json!({"partial":true}))
    })
    .unwrap();
    assert_eq!(calls, ["snapshot", "comment", "leave"]);
}

#[test]
fn link_local_room_is_supported_on_direct_cables() {
    assert!(local("169.254.10.5".parse().unwrap()));
    assert!(!local("203.0.113.5".parse().unwrap()));
}
