//! The browser engine service owns an isolated target. Do not enumerate or attach to existing pages.
use super::navigation_url;
use crate::plugins::{
    Pack,
    browser_provider::{self, Provider},
};
use eframe::egui::Context;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket, protocol::WebSocketConfig};
use url::Url;

type Reply = Result<Value, String>;
const OPEN: Duration = Duration::from_secs(10);
const COMMAND: Duration = Duration::from_secs(30);
const UNAVAILABLE: &str = "Browser engine unavailable";

#[derive(Default)]
pub struct Policy {
    retry: BTreeMap<(String, String, String), Instant>,
    native: VecDeque<String>,
}
impl Policy {
    pub fn select(&mut self, packs: &[Pack], request: &str, url: &str) -> Option<Provider> {
        if request == "chromium" || self.remembered(url) {
            return None;
        }
        self.retry.retain(|_, deadline| *deadline > Instant::now());
        browser_provider::available(packs)
            .into_iter()
            .find(|provider| {
                if request == "auto" {
                    !self.retry.contains_key(&(
                        provider.plugin.clone(),
                        provider.service.clone(),
                        provider.engine.clone(),
                    ))
                } else {
                    provider.engine == request
                }
            })
    }
    pub fn unavailable(&mut self, provider: &Provider) {
        self.retry.insert(
            (
                provider.plugin.clone(),
                provider.service.clone(),
                provider.engine.clone(),
            ),
            Instant::now() + Duration::from_secs(60),
        );
    }
    pub fn remembered(&self, url: &str) -> bool {
        navigation_url(url).is_some_and(|u| {
            u.host_str().is_some_and(|host| {
                self.native
                    .iter()
                    .any(|s| s == host.strip_prefix("www.").unwrap_or(host))
            })
        })
    }
    pub fn remember(&mut self, url: &str) {
        if let Some(host) = navigation_url(url).and_then(|u| {
            u.host_str()
                .map(|h| h.strip_prefix("www.").unwrap_or(h).to_owned())
        }) {
            self.native.retain(|s| s != &host);
            self.native.push_back(host);
            if self.native.len() > 200 {
                self.native.pop_front();
            }
        }
    }
}

pub enum Job {
    Navigate(String),
    History(i8),
    Reload,
    Page(Value, SyncSender<Reply>),
}
pub enum Update {
    Ready,
    Url(String),
    Loaded,
    Failed,
}

pub struct Tab {
    pub provider: Provider,
    pub ready: bool,
    pub reveal: std::cell::Cell<bool>,
    tx: SyncSender<Job>,
    events: Receiver<Update>,
    cancel: Arc<AtomicBool>,
}
impl Tab {
    pub fn open(
        ctx: &Context,
        provider: &Provider,
        packs: &[Pack],
        id: u64,
        url: String,
    ) -> Result<Self, &'static str> {
        let ticket = provider.open(packs, id)?;
        let (commands, rx) = mpsc::sync_channel(16);
        let (tx, events) = mpsc::sync_channel(64);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let repaint = ctx.clone();
        let layout = provider.layout;
        let worker = std::thread::Builder::new()
            .name("browser-engine".into())
            .spawn(move || {
                if let Ok(Ok(value)) = ticket.recv_timeout(OPEN)
                    && !stop.load(Ordering::Acquire)
                    && let Some(endpoint) = value["webSocketUrl"].as_str()
                    && let Ok(mut driver) =
                        Driver::connect(endpoint, tx.clone(), repaint.clone(), stop)
                {
                    let _ = driver.run(rx, url, layout);
                }
                let _ = tx.try_send(Update::Failed);
                repaint.request_repaint();
            });
        if worker.is_err() {
            provider.close(packs, id);
            return Err(UNAVAILABLE);
        }
        Ok(Self {
            provider: provider.clone(),
            ready: false,
            reveal: Default::default(),
            tx: commands,
            events,
            cancel,
        })
    }

    pub fn poll(&self) -> Option<Update> {
        match self.events.try_recv() {
            Ok(update) => Some(update),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Update::Failed),
        }
    }
    pub fn send(&self, job: Job) -> Result<(), String> {
        self.tx.try_send(job).map_err(|_| UNAVAILABLE.to_owned())
    }
}
impl Drop for Tab {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

fn endpoint(raw: &str) -> Option<(Url, SocketAddr)> {
    if raw.len() > 512 || raw.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if url.scheme() != "ws"
        || url.fragment().is_some()
        || url.password().is_some()
        || !url.username().is_empty()
    {
        return None;
    }
    let port = url.port().filter(|p| *p != 0)?;
    // Resolve localhost without DNS and never follow a handshake redirect.
    let ip = match url.host_str()? {
        "127.0.0.1" | "localhost" => IpAddr::V4(Ipv4Addr::LOCALHOST),
        "[::1]" => IpAddr::V6(Ipv6Addr::LOCALHOST),
        _ => return None,
    };
    Some((url, SocketAddr::new(ip, port)))
}

struct Driver {
    socket: WebSocket<TcpStream>,
    next: u64,
    target: String,
    session: String,
    updates: SyncSender<Update>,
    repaint: Context,
    stop: Arc<AtomicBool>,
}
impl Driver {
    fn connect(
        raw: &str,
        updates: SyncSender<Update>,
        repaint: Context,
        stop: Arc<AtomicBool>,
    ) -> Result<Self, ()> {
        let (url, addr) = endpoint(raw).ok_or(())?;
        let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|_| ())?;
        tcp.set_read_timeout(Some(Duration::from_secs(3)))
            .map_err(|_| ())?;
        tcp.set_write_timeout(Some(Duration::from_secs(3)))
            .map_err(|_| ())?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(1024 * 1024))
            .max_frame_size(Some(1024 * 1024));
        let (socket, _) = tungstenite::client::client_with_config(url.as_str(), tcp, Some(config))
            .map_err(|_| ())?;
        socket
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(100)))
            .map_err(|_| ())?;
        let mut driver = Self {
            socket,
            next: 0,
            target: String::new(),
            session: String::new(),
            updates,
            repaint,
            stop,
        };
        let created = driver.call("Target.createTarget", json!({"url":"about:blank"}))?;
        driver.target = identifier(&created["targetId"])?;
        let attached = driver.call(
            "Target.attachToTarget",
            json!({"targetId":driver.target,"flatten":true}),
        )?;
        driver.session = identifier(&attached["sessionId"])?;
        driver.call("Page.enable", json!({}))?;
        Ok(driver)
    }

    fn event(&self, event: Update) -> Result<(), ()> {
        self.updates.try_send(event).map_err(|_| ())?;
        self.repaint.request_repaint();
        Ok(())
    }

    fn receive(&mut self) -> Result<Option<Value>, ()> {
        let bytes = match self.socket.read() {
            Ok(Message::Text(text)) => text.as_bytes().to_vec(),
            Ok(Message::Binary(data)) => data.to_vec(),
            Ok(Message::Ping(_) | Message::Pong(_)) => return Ok(None),
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Ok(None);
            }
            _ => return Err(()),
        };
        let packet: Value = serde_json::from_slice(&bytes).map_err(|_| ())?;
        if packet["id"].is_u64() {
            return Ok(Some(packet));
        }
        let p = &packet["params"];
        let method = packet["method"].as_str().unwrap_or_default();
        if matches!(
            method,
            "Target.detachedFromTarget" | "Target.targetDestroyed"
        ) && (p["sessionId"] == self.session || p["targetId"] == self.target)
        {
            return Err(());
        }
        if packet["sessionId"] == self.session && !self.session.is_empty() {
            match method {
                "Page.frameNavigated" if p["frame"]["parentId"].is_null() => {
                    if let Some(url) = p["frame"]["url"].as_str().and_then(navigation_url) {
                        self.event(Update::Url(url.into()))?;
                    }
                }
                "Page.loadEventFired" => self.event(Update::Loaded)?,
                _ => (),
            }
        }
        Ok(None)
    }

    fn call(&mut self, method: &'static str, params: Value) -> Result<Value, ()> {
        if self.stop.load(Ordering::Acquire) {
            return Err(());
        }
        self.next += 1;
        let mut msg = json!({"id":self.next,"method":method,"params":params});
        if !self.session.is_empty() {
            msg["sessionId"] = json!(self.session)
        }
        self.socket
            .send(Message::Text(msg.to_string().into()))
            .map_err(|_| ())?;
        let deadline = Instant::now()
            + if self.session.is_empty() {
                OPEN
            } else {
                COMMAND
            };
        while !self.stop.load(Ordering::Acquire) && Instant::now() < deadline {
            if let Some(packet) = self.receive()?
                && packet["id"] == self.next
                && (packet["sessionId"].is_null() || packet["sessionId"] == self.session)
            {
                if !packet["error"].is_null() {
                    return Err(());
                }
                return Ok(packet["result"].clone());
            }
        }
        Err(())
    }
    fn navigate(&mut self, url: &str) -> Result<(), ()> {
        let safe = navigation_url(url).ok_or(())?;
        let result = self.call("Page.navigate", json!({"url":safe.as_str()}))?;
        if result["errorText"].as_str().is_some_and(|s| !s.is_empty()) {
            return Err(());
        }
        Ok(())
    }
    fn run(&mut self, requests: Receiver<Job>, url: String, layout: bool) -> Result<(), ()> {
        self.navigate(&url)?;
        self.event(Update::Ready)?;
        while !self.stop.load(Ordering::Acquire) {
            match requests.try_recv() {
                Err(mpsc::TryRecvError::Disconnected) => break,
                Err(mpsc::TryRecvError::Empty) => {
                    self.receive()?;
                }
                Ok(Job::Navigate(url)) => self.navigate(&url)?,
                Ok(Job::Reload) => {
                    self.call("Page.reload", json!({}))?;
                }
                Ok(Job::History(step)) => {
                    let history = self.call("Page.getNavigationHistory", json!({}))?;
                    let Some(index) = history["currentIndex"]
                        .as_u64()
                        .and_then(|i| i.checked_add_signed(step.into()))
                    else {
                        self.event(Update::Loaded)?;
                        continue;
                    };
                    if let Some(id) = history["entries"][index as usize]["id"].as_i64() {
                        self.call("Page.navigateToHistoryEntry", json!({"entryId":id}))?;
                    } else {
                        self.event(Update::Loaded)?;
                    }
                }
                Ok(Job::Page(mut command, reply)) => {
                    command["engineLayout"] = json!(layout);
                    let Some(script) = crate::page::engine_script(&command) else {
                        let _ = reply.try_send(Err("Unsupported browser engine action".into()));
                        continue;
                    };
                    let result = self.call(
                        "Runtime.evaluate",
                        json!({"expression":script,"awaitPromise":true,"returnByValue":true}),
                    );
                    let Ok(result) = result else {
                        let _ = reply.try_send(Err(UNAVAILABLE.into()));
                        return Err(());
                    };
                    let Some(raw) = result["result"]["value"].as_str() else {
                        let _ = reply.try_send(Err(UNAVAILABLE.into()));
                        return Err(());
                    };
                    let response = crate::page::response(raw);
                    let unavailable = response
                        .as_ref()
                        .is_err_and(|s| s == "Page automation unavailable");
                    let _ = reply.try_send(response);
                    self.repaint.request_repaint();
                    if unavailable {
                        return Err(());
                    }
                }
            }
        }
        Ok(())
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        if !self.target.is_empty() {
            let close = json!({"id":self.next+1,"method":"Target.closeTarget","params":{"targetId":self.target}});
            let _ = self.socket.send(Message::Text(close.to_string().into()));
        }
        let _ = self.socket.close(None);
    }
}
fn identifier(value: &Value) -> Result<String, ()> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or(())
}

#[test]
fn only_explicit_local_plugin_endpoints_are_accepted() {
    for url in [
        "ws://127.0.0.1:4000/page",
        "ws://[::1]:8271/ws",
        "ws://localhost:9000",
    ] {
        assert!(endpoint(url).unwrap().1.ip().is_loopback());
    }
    for url in [
        "ws://local:8800",
        "ws://127.0.0.1",
        "wss://127.0.0.1:8800",
        "ws://localhost:5/#fragment",
        "ws://name@127.0.0.1:3180/",
        "ws://192.0.2.1:8997",
        "ws://127.0.0.1:0",
    ] {
        assert!(endpoint(url).is_none());
    }
}

#[test]
fn remembers_only_recent_http_sites() {
    let mut policy = Policy::default();
    policy.remember("https://WWW.Example.org/path");
    assert!(policy.remembered("http://example.org:1234/different"));
    assert!(!policy.remembered("https://other.example.org"));
    for i in 0..200 {
        policy.remember(&format!("https://{i}.example.org"));
    }
    assert!(!policy.remembered("http://example.org"));
}

#[test]
fn isolated_driver_creates_only_its_own_target_and_filters_answers() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}/page", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut socket = tungstenite::accept(tcp).unwrap();
        for op in [
            "Target.createTarget",
            "Target.attachToTarget",
            "Page.enable",
            "Page.navigate",
            "Runtime.evaluate",
            "Page.getNavigationHistory",
            "Page.navigateToHistoryEntry",
            "Page.reload",
            "Target.closeTarget",
        ] {
            let message = socket.read().unwrap();
            let item: Value = serde_json::from_slice(&message.into_data()).unwrap();
            assert_eq!(item["method"], op);
            if !op.starts_with("Target.") {
                assert_eq!(item["sessionId"], "synthetic-session");
            }
            let body = &item["params"];
            let data = match op {
                "Target.createTarget" => {
                    assert_eq!(body, &json!({"url":"about:blank"}));
                    json!({"targetId":"new-tab"})
                }
                "Target.attachToTarget" => {
                    assert_eq!(body, &json!({"targetId":"new-tab","flatten":true}));
                    json!({"sessionId":"synthetic-session"})
                }
                "Page.navigate" => {
                    assert_eq!(body["url"], "https://fixture.invalid/doc");
                    json!({})
                }
                "Runtime.evaluate" => {
                    let expression = body["expression"].as_str().unwrap();
                    assert!(expression.contains("wasm_bindgen.perform"));
                    assert!(!expression.contains("private-profile-path"));
                    json!({"result":{"type":"string","value":json!({"text":"Fixture","cookies":"hidden",
                        "elements":[{"ref":"1","name":"entry"}]}).to_string()}})
                }
                "Page.getNavigationHistory" => {
                    json!({"currentIndex":1,"entries":[{"id":7},{"id":12}]})
                }
                "Page.navigateToHistoryEntry" => {
                    assert_eq!(body["entryId"], 7);
                    json!({})
                }
                "Target.closeTarget" => {
                    assert_eq!(body["targetId"], "new-tab");
                    break;
                }
                _ => json!({}),
            };
            socket
                .send(Message::Text(
                    json!({"id":item["id"],"result":data}).to_string().into(),
                ))
                .unwrap();
        }
    });
    let (tx, events) = mpsc::sync_channel(24);
    let mut driver = Driver::connect(
        &endpoint,
        tx,
        Context::default(),
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    let (jobs, rx) = mpsc::sync_channel(8);
    let (reply, answer) = mpsc::sync_channel(1);
    jobs.send(Job::Page(
        json!({"tool":"browser_observe","tab":"7","revision":1,
        "args":{"profile":"private-profile-path"}}),
        reply,
    ))
    .unwrap();
    jobs.send(Job::History(-1)).unwrap();
    jobs.send(Job::Reload).unwrap();
    drop(jobs);
    driver
        .run(rx, "https://fixture.invalid/doc".into(), false)
        .unwrap();
    drop(driver);
    assert!(matches!(events.recv().unwrap(), Update::Ready));
    let got = answer.recv().unwrap().unwrap();
    assert_eq!(got["text"], "Fixture");
    assert!(got["elements"][0].get("bounds").is_none());
    assert!(!got.to_string().contains("hidden"));
    server.join().unwrap();
    for tool in [
        "browser_upload",
        "browser_screenshot",
        "browser_drag",
        "browser_execute_script",
    ] {
        assert!(crate::page::engine_script(&json!({"tool":tool})).is_none());
    }
}
