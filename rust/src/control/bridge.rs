// One scoped local endpoint for each session that has an enabled MCP integration.
use eframe::egui::Context;
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, ListenerOptions, Name, Stream, prelude::*,
};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

const ENDPOINT: &str = "CANVASTTY_RUST_ENDPOINT";
const TOKEN: &str = "CANVASTTY_RUST_CAPABILITY";
const MAX: u64 = 128 * 1024;
#[path = "provider_mcp.rs"]
mod provider;
pub(crate) use provider::acp_servers;

pub(crate) fn supports(kind: usize) -> bool {
    matches!(kind, 1..=5 | 7)
}
pub struct Request {
    pub action: String,
    pub args: Value,
    pub deadline: Instant,
    pub(super) browser_id: Option<String>,
    reply: SyncSender<Result<Value, String>>,
}
impl Request {
    pub(super) fn local_spawn(args: Value, deadline: Instant) -> Self {
        Self {
            action: "spawn_agent".into(),
            args,
            deadline,
            browser_id: None,
            reply: mpsc::sync_channel(1).0,
        }
    }
    pub fn answer(self, value: Result<Value, String>) {
        let _ = self.reply.try_send(value);
    }
}
pub struct Bridge {
    pub incoming: Receiver<Request>,
    kimi_config: Option<tempfile::NamedTempFile>,
    shared_config: Option<Arc<super::profile_mcp::Lease>>,
    stop: Arc<AtomicBool>,
    agent_catalog: Arc<AtomicBool>,
    plugin_catalog: Arc<AtomicBool>,
    address: String,
    agents: bool,
    browser: bool,
    pub(super) replay: std::cell::RefCell<super::audit::Replay>,
    pub owner: String,
    #[cfg(feature = "visual-tests")]
    pub(super) qa_env: [(String, String); 2],
}
pub(crate) fn endpoint(owner: &str) -> io::Result<(String, Option<tempfile::TempDir>)> {
    let mut temp = None;
    let address = if GenericNamespaced::is_supported() {
        format!("canvastty-{}", &owner[..32])
    } else {
        let dir = tempfile::Builder::new().prefix("ct-").tempdir_in("/tmp")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
        }
        let p = dir.path().join("agents").display().to_string();
        temp = Some(dir);
        p
    };
    Ok((address, temp))
}
pub(crate) fn name(address: &str) -> io::Result<Name<'_>> {
    if GenericNamespaced::is_supported() {
        address.to_ns_name::<GenericNamespaced>()
    } else {
        address.to_fs_name::<GenericFilePath>()
    }
}
pub(crate) fn nonce() -> io::Result<String> {
    let mut b = [0; 32];
    getrandom::fill(&mut b).map_err(io::Error::other)?;
    Ok(b.iter().map(|n| format!("{n:02x}")).collect())
}
pub(crate) fn read<R: BufRead>(reader: &mut R) -> io::Result<Option<Value>> {
    read_bounded(reader, MAX)
}
pub(crate) fn read_bounded<R: BufRead>(reader: &mut R, limit: u64) -> io::Result<Option<Value>> {
    let mut bytes = Vec::new();
    let n = reader.take(limit + 1).read_until(b'\n', &mut bytes)?;
    if n == 0 {
        return Ok(None);
    }
    if n as u64 > limit || bytes.last() != Some(&b'\n') {
        return Err(io::Error::other("Invalid message length"));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(io::Error::other)
}
pub(crate) fn write<W: Write>(writer: &mut W, msg: &Value) -> io::Result<()> {
    write_bounded(writer, msg, MAX)
}
pub(crate) fn write_bounded<W: Write>(writer: &mut W, msg: &Value, limit: u64) -> io::Result<()> {
    let mut data = serde_json::to_vec(msg)?;
    data.push(b'\n');
    if data.len() as u64 > limit {
        return Err(io::Error::other("Message too long"));
    }
    writer.write_all(&data)?;
    writer.flush()
}
pub(super) fn wait_seconds(args: &Value, claude: bool) -> u64 {
    args["timeoutSeconds"]
        .as_u64()
        .unwrap_or(55)
        .clamp(1, if claude { 600 } else { 50 })
}
fn reply_timeout(tool: &str, args: &Value) -> Duration {
    if crate::browser::TOOLS.contains(&tool) {
        return Duration::from_secs(120);
    }
    Duration::from_secs(if tool == "wait_for_agent" {
        wait_seconds(args, true) + 60
    } else {
        60
    })
}
fn dispatch(
    peer: Stream,
    token: &str,
    tx: &SyncSender<Request>,
    ctx: &Context,
    agent_catalog: &AtomicBool,
    plugin_catalog: &AtomicBool,
) -> io::Result<()> {
    let mut peer =
        crate::local_socket::bounded(peer, Duration::from_secs(3), Duration::from_secs(3))?;
    let Some(v) = read(&mut BufReader::new(&mut peer))? else {
        return Ok(());
    };
    if v["cap"].as_str() != Some(token) {
        return Err(io::Error::other("Access denied"));
    }
    let Some(tool) = v["name"].as_str().filter(|s| s.len() <= 80) else {
        return Err(io::Error::other("Invalid tool"));
    };
    if !v["args"].is_object() {
        return Err(io::Error::other("Invalid arguments"));
    }
    if tool == "@agent-catalog"
        && (v["args"]["includePlugins"] != true || !plugin_catalog.load(Ordering::Acquire))
    {
        // The built-in tool list is local to the stdio bridge. Waiting for an idle
        // GUI here can time out a provider's mandatory startup handshake.
        agent_catalog.store(true, Ordering::Release);
        ctx.request_repaint();
        return write(
            &mut peer,
            &if v["args"]["includePlugins"] == true {
                json!({"ok":[]})
            } else {
                json!({"ok":true})
            },
        );
    }
    let (reply, rx) = mpsc::sync_channel(1);
    let browser = crate::browser::TOOLS.contains(&tool);
    let timeout = Duration::from_secs(if browser { 120 } else { 60 });
    let request = Request {
        action: tool.into(),
        args: v["args"].clone(),
        deadline: Instant::now() + timeout,
        browser_id: if browser {
            v.get("mcpId")
                .filter(|id| !id.is_null())
                .map(|id| super::audit::request_id(id, tool, &v["args"]))
        } else {
            None
        },
        reply,
    };
    let result = if tx.try_send(request).is_err() {
        Err("Занято".into())
    } else {
        ctx.request_repaint();
        rx.recv_timeout(reply_timeout(tool, &v["args"]))
            .unwrap_or_else(|_| Err("Истекло время ожидания".into()))
    };
    if tool == "@agent-catalog" && result.is_ok() {
        agent_catalog.store(true, Ordering::Release);
        ctx.request_repaint();
    }
    write(
        &mut peer,
        &match result {
            Ok(v) => json!({"ok":v}),
            Err(e) => json!({"error":e}),
        },
    )
}
impl Bridge {
    pub(crate) fn plugin_catalog(&self, available: bool) {
        self.plugin_catalog
            .store(self.agents && available, Ordering::Release);
    }
    pub fn starting(&self) -> bool {
        self.agents && !self.agent_catalog.load(Ordering::Acquire)
    }
    pub fn allows(&self, action: &str) -> bool {
        if action.starts_with("browser_") {
            self.browser && crate::browser::TOOLS.contains(&action)
        } else {
            self.agents
        }
    }
    pub fn restrict(&mut self, agents: bool, browser: bool) -> bool {
        self.agents &= agents;
        if self.browser && !browser {
            *self.replay.get_mut() = Default::default();
        }
        self.browser &= browser;
        if !self.agents {
            self.plugin_catalog(false);
        }
        self.agents || self.browser
    }
    pub fn new(
        ctx: &Context,
        env: &mut std::collections::HashMap<String, String>,
        agents: bool,
        browser: bool,
    ) -> io::Result<Self> {
        let owner = nonce()?;
        let (address, temp) = endpoint(&owner)?;
        let listener = ListenerOptions::new().name(name(&address)?).create_sync()?;
        let token = nonce()?;
        env.insert(ENDPOINT.into(), address.clone());
        env.insert(TOKEN.into(), token.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let agent_catalog = Arc::new(AtomicBool::new(false));
        let connected = Arc::clone(&agent_catalog);
        let plugin_catalog = Arc::new(AtomicBool::new(false));
        let plugins = plugin_catalog.clone();
        let (tx, incoming) = mpsc::sync_channel(8);
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _root = temp;
            let active = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            while !flag.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok(peer) => {
                        if flag.load(Ordering::Acquire) {
                            break;
                        }
                        if active.load(Ordering::Acquire) >= 8 {
                            continue;
                        }
                        active.fetch_add(1, Ordering::AcqRel);
                        let (tx, ctx, token, active) =
                            (tx.clone(), ctx.clone(), token.clone(), active.clone());
                        let connected = Arc::clone(&connected);
                        let plugins = plugins.clone();
                        thread::spawn(move || {
                            let _ = dispatch(peer, &token, &tx, &ctx, &connected, &plugins);
                            active.fetch_sub(1, Ordering::Release);
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            incoming,
            kimi_config: None,
            shared_config: None,
            stop,
            agent_catalog,
            plugin_catalog,
            address,
            agents,
            browser,
            replay: Default::default(),
            owner,
            #[cfg(feature = "visual-tests")]
            qa_env: [ENDPOINT, TOKEN].map(|key| (key.into(), env[key].clone())),
        })
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(addr) = name(&self.address) {
            let _ = Stream::connect(addr);
        }
    }
}

pub fn configure(
    kind: usize,
    args: &mut Vec<String>,
    browser: bool,
    agents: bool,
    channel: bool,
) -> Result<(), String> {
    if browser && crate::browser::TOOLS.is_empty() {
        return Err("Browser MCP requires the full build".into());
    }
    let bin = std::env::current_exe().map_err(|e| e.to_string())?;
    let command = bin.to_str().ok_or("Путь к программе не в UTF-8")?;
    let mut servers = json!({});
    let mut allowed = Vec::new();
    if channel && kind != 2 {
        return Err("Claude channel requested for another provider".into());
    }
    for (name, mode) in [
        ("canvastty_agents", "--mcp-agents"),
        ("canvastty_browser", "--mcp-browser"),
        ("canvastty_input", "--claude-channel"),
    ] {
        if mode == "--mcp-browser" && !browser
            || mode == "--mcp-agents" && !agents
            || mode == "--claude-channel" && !channel
        {
            continue;
        }
        match kind {
            1 => {
                let startup = if mode == "--mcp-agents" {
                    ",required=true,startup_timeout_sec=45"
                } else {
                    ""
                };
                args.extend(["-c".into(),format!("mcp_servers.{name}={{command={},args=[\"{mode}\"],env_vars=[\"{ENDPOINT}\",\"{TOKEN}\"],enabled=true{startup}}}",json!(command))]);
            }
            2 => servers[name] = json!({"type":"stdio","command":command,"args":[mode]}),
            7 => {
                let tools = provider::tools(name);
                allowed.extend(tools.iter().map(|tool| format!("mcp__{name}__{tool}")));
                servers[name] = json!({"type":"stdio","command":command,"args":[mode]});
                if name == "canvastty_browser" {
                    servers[name]["includeTools"] = json!(tools);
                }
            }
            3..=5 => (),
            _ => return Err("Этот агент не поддерживает подключение MCP".into()),
        }
    }
    if matches!(kind, 2 | 7) {
        if channel {
            args.extend(["--channels".into(), "server:canvastty_input".into()]);
        }
        args.extend([
            "--mcp-config".into(),
            json!({"mcpServers":servers}).to_string(),
        ]);
        if kind == 7 {
            args.extend(["--allowed-tools".into(), allowed.join(",")]);
        }
    }
    Ok(())
}
fn call(addr: &str, token: &str, tool: &str, args: &Value) -> Result<Value, String> {
    call_id(addr, token, tool, args, None)
}
fn call_id(
    addr: &str,
    token: &str,
    tool: &str,
    args: &Value,
    id: Option<&Value>,
) -> Result<Value, String> {
    let peer = Stream::connect(name(addr).map_err(|e| e.to_string())?)
        .map_err(|_| "Сессия оркестратора недоступна".to_owned())?;
    let mut peer = crate::local_socket::bounded(
        peer,
        reply_timeout(tool, args) + Duration::from_secs(5),
        Duration::from_secs(3),
    )
    .map_err(|e| e.to_string())?;
    write(
        &mut peer,
        &json!({"cap":token,"name":tool,"args":args,"mcpId":id}),
    )
    .map_err(|e| e.to_string())?;
    let v = read(&mut BufReader::new(&mut peer))
        .map_err(|e| e.to_string())?
        .ok_or("Нет ответа от CanvasTTY")?;
    if let Some(e) = v["error"].as_str() {
        Err(e.into())
    } else {
        Ok(v["ok"].clone())
    }
}

pub fn serve(browser: bool) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let cfg: Value = serde_json::from_str(include_str!("../../assets/mcp.json"))?;
    let c = &cfg[if browser { "browser" } else { "orchestration" }];
    let tools: Vec<_> = c["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| {
            !browser || crate::browser::TOOLS.contains(&t["name"].as_str().unwrap_or_default())
        })
        .collect();
    let addr = std::env::var(ENDPOINT).unwrap_or_default();
    let token = std::env::var(TOKEN).unwrap_or_default();
    let mut extensions: Vec<Value> = Vec::new();
    while let Some(msg) = read(&mut input)? {
        let Some(id) = msg.get("id") else { continue };
        let result = match msg["method"].as_str() {
            Some("initialize") => {
                json!({"protocolVersion":match msg["params"]["protocolVersion"].as_str(){Some("2024-11-05")=>"2024-11-05",Some("2025-06-18")=>"2025-06-18",_=>"2025-03-26"},"capabilities":{"tools":{}},"serverInfo":{"name":c["serverName"],"version":env!("CARGO_PKG_VERSION")}})
            }
            Some("ping") => json!({}),
            Some("tools/list") => {
                // Startup banners can be visible before the MCP client has its tools.
                if !browser && !addr.is_empty() && token.len() == 64 {
                    let list=call(&addr,&token,"@agent-catalog",&json!({"includePlugins":cfg!(any(not(target_os="linux"),feature="linux-webkit"))})).map_err(io::Error::other)?;
                    extensions = list.as_array().cloned().unwrap_or_default();
                }
                json!({"tools":tools.iter().copied().chain(extensions.iter()).collect::<Vec<_>>()})
            }
            Some("tools/call") => {
                let tool = msg["params"]["name"].as_str().unwrap_or("");
                let args = msg["params"]
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let plugin = !browser && extensions.iter().any(|e| e["name"] == tool);
                let value = if plugin {
                    call(
                        &addr,
                        &token,
                        "@plugin-call",
                        &json!({"tool":tool,"input":args}),
                    )
                } else if !tools.iter().any(|t| t["name"] == tool) {
                    Err("Инструмент не доступен".into())
                } else if addr.is_empty() || token.len() != 64 {
                    Err("Нужен запуск из карточки-оркестратора".to_owned())
                } else {
                    call_id(&addr, &token, tool, &args, browser.then_some(id))
                };
                match value {
                    Ok(v) if plugin => {
                        json!({"isError":false,"content":[{"type":"text","text":v}]})
                    }
                    Ok(v) if tool == "browser_screenshot" && v["image"].is_string() => {
                        json!({"isError":false,"content":[{"type":"image","mimeType":"image/jpeg","data":v["image"]}]})
                    }
                    Ok(v) => {
                        json!({"isError":false,"content":[{"type":"text","text":v.to_string()}]})
                    }
                    Err(e) => json!({"isError":true,"content":[{"type":"text","text":e}]}),
                }
            }
            _ => {
                write(
                    &mut output,
                    &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}),
                )?;
                continue;
            }
        };
        write(
            &mut output,
            &json!({"jsonrpc":"2.0","id":id,"result":result}),
        )?
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plugin_catalog_waits_for_the_host_only_while_extensions_are_authorized() {
        let mut env = Default::default();
        let mut server = Bridge::new(&Context::default(), &mut env, true, true).unwrap();
        server.plugin_catalog(true);
        let (addr, token) = (env[ENDPOINT].clone(), env[TOKEN].clone());
        let worker = thread::spawn(move || {
            call(
                &addr,
                &token,
                "@agent-catalog",
                &json!({"includePlugins":true}),
            )
        });
        let req = server
            .incoming
            .recv_timeout(Duration::from_secs(4))
            .unwrap();
        assert_eq!(req.action, "@agent-catalog");
        assert!(server.starting());
        let tools = json!([{"name":"fixture"}]);
        req.answer(Ok(tools.clone()));
        assert_eq!(worker.join().unwrap().unwrap(), tools);
        assert!(!server.starting());
        assert!(server.restrict(false, true));
        server.plugin_catalog(true);
        assert_eq!(
            call(
                &env[ENDPOINT],
                &env[TOKEN],
                "@agent-catalog",
                &json!({"includePlugins":true})
            )
            .unwrap(),
            json!([])
        );
        assert!(server.incoming.try_recv().is_err());
    }
    #[test]
    fn scoped_requests() {
        assert_eq!(wait_seconds(&json!({}), false), 50);
        assert_eq!(wait_seconds(&json!({}), true), 55);
        assert_eq!(wait_seconds(&json!({"timeoutSeconds":601}), true), 600);
        assert_eq!(wait_seconds(&json!({"timeoutSeconds":601}), false), 50);
        let mut env = Default::default();
        let server = Bridge::new(&Context::default(), &mut env, true, false).unwrap();
        let address = env[ENDPOINT].clone();
        assert!(call(&address, "wrong", "list_agents", &json!({})).is_err());
        assert!(call(&address, "wrong", "@agent-catalog", &json!({})).is_err());
        assert!(server.starting());
        assert_eq!(
            call(&address, &env[TOKEN], "@agent-catalog", &json!({})).unwrap(),
            true
        );
        assert!(!server.starting());
        assert_eq!(
            call(
                &address,
                &env[TOKEN],
                "@agent-catalog",
                &json!({"includePlugins":true})
            )
            .unwrap(),
            json!([])
        );
        assert!(server.incoming.try_recv().is_err());
        let worker = thread::spawn(move || call(&address, &env[TOKEN], "list_agents", &json!({})));
        let req = server
            .incoming
            .recv_timeout(Duration::from_secs(4))
            .unwrap();
        assert_eq!(req.action, "list_agents");
        req.answer(Ok(json!([])));
        assert_eq!(worker.join().unwrap().unwrap(), json!([]));
    }
}

#[cfg(all(test, any(not(target_os = "linux"), feature = "linux-webkit")))]
#[test]
fn browser_only_session_cannot_spawn_and_revocation_is_immediate() {
    let mut b = Bridge::new(&Context::default(), &mut Default::default(), false, true).unwrap();
    assert!(b.allows("browser_read_page"));
    assert!(!b.allows("spawn_agent") && !b.allows("browser_run_script"));
    assert!(!b.restrict(true, false));
    assert!(!b.allows("browser_read_page") && !b.allows("spawn_agent"));
}
