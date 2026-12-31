//! CanvasTTY v1 control framing. All requests reach the UI thread only after local authentication.
use super::*;
use crate::control::bridge::nonce;
#[cfg(unix)]
use interprocess::local_socket::GenericFilePath;
#[cfg(windows)]
use interprocess::local_socket::GenericNamespaced;
use interprocess::local_socket::{ListenerOptions, Name, Stream, prelude::*};
use serde::Deserialize;
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};
use subtle::ConstantTimeEq;

pub(super) const CONNECTION: &str = "CANVASTTY_CONTROL_CONNECTION";
pub(super) const CLI: &str = "CANVASTTY_CONTROL_CLI";
pub(super) const SERVICE: &str = "canvastty-agent-control";
pub(super) const REQUEST: usize = 128 * 1024;
pub(super) const RESPONSE: usize = 256 * 1024;
const REFUSAL: &str =
    "CanvasTTY refused this request. Use the private connection provided at launch.";
pub(super) const METHODS: &[&str] = &[
    "open",
    "create",
    "providers",
    "list",
    "status",
    "screen",
    "send",
    "result",
    "interrupt",
    "choose",
    "dismiss",
    "skin-list",
    "skin-install",
    "skin-select",
    "wallpaper-list",
    "wallpaper-install",
    "wallpaper-select",
];

pub(super) fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}
pub(super) fn secret(id: &str, size: usize) -> bool {
    id.len() == size
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub(super) fn root() -> io::Result<PathBuf> {
    Ok(crate::profile::config()
        .ok_or_else(|| io::Error::other("No configuration directory"))?
        .join("agent-control"))
}
pub(in crate::control) use crate::profile::private::{private_dir, read_private, save_private};
pub(super) fn read_line(peer: &mut crate::local_socket::Local, max: usize) -> io::Result<Vec<u8>> {
    let mut line = Vec::new();
    let n = BufReader::new(peer)
        .take((max + 1) as u64)
        .read_until(b'\n', &mut line)?;
    if n > max || line.pop() != Some(b'\n') {
        return Err(io::Error::other("Invalid control message size"));
    }
    Ok(line)
}
pub(super) fn send(peer: &mut crate::local_socket::Local, v: &Value, max: usize) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(v)?;
    bytes.push(b'\n');
    if bytes.len() > max {
        return Err(io::Error::other("Control message too large"));
    }
    peer.write_all(&bytes)?;
    peer.flush()
}

#[cfg(unix)]
pub(super) fn address(path: &str) -> io::Result<Name<'_>> {
    if !Path::new(path).is_absolute() {
        return Err(io::Error::other("Expected local socket"));
    }
    path.to_fs_name::<GenericFilePath>()
}
#[cfg(windows)]
pub(super) fn address(path: &str) -> io::Result<Name<'_>> {
    let name = path
        .strip_prefix(r"\\.\pipe\")
        .filter(|s| !s.contains(['/', '\\']) && !s.is_empty())
        .ok_or_else(|| io::Error::other("Expected local named pipe"))?;
    name.to_ns_name::<GenericNamespaced>()
}

#[derive(Clone)]
pub(super) struct SessionScope {
    pub id: u64,
    pub key: String,
    pub open_only: bool,
}
pub(super) struct Call {
    pub owner: String,
    pub scope: Option<SessionScope>,
    pub id: String,
    pub method: String,
    pub params: Value,
    pub reply: mpsc::SyncSender<Answer>,
    pub deadline: Instant,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    v: u8,
    id: String,
    instance_id: String,
    token: String,
    controller: String,
    method: String,
    params: Value,
}
struct Hub {
    endpoint: String,
    instance: String,
    token_hash: String,
    dir: PathBuf,
    grants: Mutex<HashMap<String, SessionScope>>,
    stopped: AtomicBool,
}
impl Hub {
    fn authenticate(&self, r: &Request) -> Option<(String, Option<SessionScope>)> {
        if self.stopped.load(Ordering::Acquire)
            || r.v != 1
            || r.instance_id != self.instance
            || !secret(&r.token, 64)
            || !secret(&r.controller, 64)
            || !valid_id(&r.id)
            || !METHODS.contains(&r.method.as_str())
            || !r.params.is_object()
        {
            return None;
        }
        let token = hash(&r.token);
        if bool::from(self.token_hash.as_bytes().ct_eq(token.as_bytes())) {
            return Some((hash(&r.controller), None));
        }
        let grants = self.grants.lock().ok()?;
        let grant = grants
            .values()
            .find(|s| bool::from(s.key.as_bytes().ct_eq(token.as_bytes())))?;
        if grant.open_only && !matches!(r.method.as_str(), "open" | "providers") {
            return None;
        }
        Some((grant.key.clone(), Some(grant.clone())))
    }
    fn publish(&self, dir: &Path, token: &str, session: bool) -> io::Result<()> {
        let path = dir.join(format!("token-{}", self.instance));
        save_private(&path, token, false)?;
        let mut descriptor = json!({"v":1,"service":SERVICE,"instanceId":self.instance,"endpoint":self.endpoint,
            "tokenFile":path,"pid":std::process::id(),"supportsPlacementSessionId":!session});
        if session {
            descriptor["scope"] = json!("session");
            save_private(
                &dir.join("controller.json"),
                &json!({"v":1,"instanceId":self.instance,"controller":nonce()?}).to_string(),
                false,
            )?;
        }
        save_private(
            &dir.join("connection.json"),
            &descriptor.to_string(),
            !session,
        )
    }
    fn serve(&self, stream: Stream, tx: &mpsc::SyncSender<Call>, ctx: &Context) -> io::Result<()> {
        let mut peer =
            crate::local_socket::bounded(stream, Duration::from_secs(3), Duration::from_secs(3))?;
        let bytes = read_line(&mut peer, REQUEST)?;
        let request = serde_json::from_slice::<Request>(&bytes).ok();
        let auth = request.as_ref().and_then(|r| self.authenticate(r));
        let (Some(r), Some((owner, scope))) = (request, auth) else {
            if bytes.windows(6).any(|s| s == b" HTTP/") {
                let response = format!(
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{REFUSAL}",
                    REFUSAL.len()
                );
                return peer.write_all(response.as_bytes());
            }
            return send(
                &mut peer,
                &json!({"v":1,"id":null,"ok":false,"error":{"code":"REFUSED","message":REFUSAL}}),
                RESPONSE,
            );
        };
        let (reply, response) = mpsc::sync_channel(1);
        let timeout = timeout(&r.method);
        let id = r.id;
        let result = if tx
            .try_send(Call {
                owner,
                scope,
                id: id.clone(),
                method: r.method,
                params: r.params,
                reply,
                deadline: Instant::now() + timeout,
            })
            .is_err()
        {
            Err(Failure::new("BUSY", "CanvasTTY control queue is full"))
        } else {
            ctx.request_repaint();
            response
                .recv_timeout(timeout)
                .unwrap_or_else(|_| Err(Failure::new("CLOSED", "Control request stopped")))
        };
        let answer = match result {
            Ok(result) => json!({"v":1,"id":id,"ok":true,"result":result}),
            Err(error) => json!({"v":1,"id":id,"ok":false,"error":error}),
        };
        send(&mut peer, &answer, RESPONSE)
    }
}

pub(super) fn timeout(method: &str) -> Duration {
    Duration::from_secs(match method {
        "send" => 65,
        "open" | "create" | "providers" | "skin-install" | "wallpaper-install" => 120,
        _ => 8,
    })
}
static CURRENT: Mutex<Weak<Hub>> = Mutex::new(Weak::new());
pub(crate) struct Grant {
    hub: Weak<Hub>,
    key: String,
    _directory: tempfile::TempDir,
}
impl Grant {
    pub(super) fn matches(&self, scope: &SessionScope) -> bool {
        self.key == scope.key
    }
}
impl Drop for Grant {
    fn drop(&mut self) {
        if let Some(hub) = self.hub.upgrade()
            && let Ok(mut grants) = hub.grants.lock()
        {
            grants.remove(&self.key);
        }
    }
}
pub(crate) fn grant(
    id: u64,
    orchestrator: bool,
    env: &mut HashMap<String, String>,
) -> io::Result<Option<Grant>> {
    let Some(hub) = CURRENT
        .lock()
        .map_err(|_| io::Error::other("Busy"))?
        .upgrade()
    else {
        return Ok(None);
    };
    if hub.stopped.load(Ordering::Acquire) {
        return Ok(None);
    }
    let sessions = hub.dir.join("sessions");
    private_dir(&sessions)?;
    let dir = tempfile::Builder::new()
        .prefix("client-")
        .tempdir_in(sessions)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
    }
    let token = nonce()?;
    hub.publish(dir.path(), &token, true)?;
    let key = hash(&token);
    let descriptor = dir.path().join("connection.json");
    let binary = std::env::current_exe()?;
    let utf8 = |p: &Path| {
        p.to_str()
            .map(str::to_owned)
            .ok_or_else(|| io::Error::other("Control path must be UTF-8"))
    };
    env.insert(CONNECTION.into(), utf8(&descriptor)?);
    env.insert(CLI.into(), utf8(&binary)?);
    hub.grants
        .lock()
        .map_err(|_| io::Error::other("Busy"))?
        .insert(
            key.clone(),
            SessionScope {
                id,
                key: key.clone(),
                open_only: !orchestrator,
            },
        );
    Ok(Some(Grant {
        hub: Arc::downgrade(&hub),
        key,
        _directory: dir,
    }))
}

pub(super) struct Endpoint {
    pub rx: mpsc::Receiver<Call>,
    hub: Arc<Hub>,
    _lock: fs::File,
}
impl Endpoint {
    pub fn start(ctx: &Context, dir: &Path) -> io::Result<Self> {
        private_dir(dir)?;
        let dir = dir.canonicalize()?;
        let lock = dir.join("server.lock");
        if lock.is_symlink() {
            return Err(io::Error::other("Invalid control lock"));
        }
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock)?;
        lock.try_lock()
            .map_err(|_| io::Error::other("Agent control is already enabled"))?;
        let instance = nonce()?[..32].to_owned();
        let token = nonce()?;
        #[cfg(unix)]
        let (endpoint, socket) = {
            use std::os::unix::fs::PermissionsExt;
            let folder = tempfile::Builder::new()
                .prefix("canvastty-gateway-")
                .tempdir_in("/tmp")?;
            fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o700))?;
            let path = folder.path().join("control.sock").display().to_string();
            (path, folder)
        };
        #[cfg(windows)]
        let endpoint = format!(r"\\.\pipe\canvastty-agent-control-{instance}");
        let listener = ListenerOptions::new()
            .name(address(&endpoint)?)
            .create_sync()?;
        let hub = Arc::new(Hub {
            endpoint,
            instance,
            dir,
            token_hash: hash(&token),
            grants: Default::default(),
            stopped: AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::sync_channel(32);
        let service = Self {
            rx,
            hub: hub.clone(),
            _lock: lock,
        };
        let descriptor = hub.dir.join("connection.json");
        if descriptor.try_exists()? {
            let old: Value = serde_json::from_str(&read_private(&descriptor, 16 * 1024)?)?;
            if old["service"] != SERVICE {
                return Err(io::Error::other("Unexpected control descriptor"));
            }
        }
        hub.publish(&hub.dir, &token, false)?;
        *CURRENT.lock().map_err(|_| io::Error::other("Busy"))? = Arc::downgrade(&hub);
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("agent-control".into())
            .spawn(move || {
                #[cfg(unix)]
                let _socket = socket;
                let peers = Arc::new(AtomicUsize::new(0));
                while let Ok(stream) = listener.accept() {
                    if hub.stopped.load(Ordering::Acquire) {
                        break;
                    }
                    if peers.load(Ordering::Acquire) >= 32 {
                        continue;
                    }
                    peers.fetch_add(1, Ordering::AcqRel);
                    let (hub, ctx, tx, peers) =
                        (hub.clone(), ctx.clone(), tx.clone(), peers.clone());
                    thread::spawn(move || {
                        let _ = hub.serve(stream, &tx, &ctx);
                        peers.fetch_sub(1, Ordering::AcqRel);
                    });
                }
            })?;
        Ok(service)
    }
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        self.hub.stopped.store(true, Ordering::Release);
        if let Ok(name) = address(&self.hub.endpoint) {
            let _ = Stream::connect(name);
        }
        let path = self.hub.dir.join("connection.json");
        if let Ok(raw) = read_private(&path, 16 * 1024)
            && serde_json::from_str::<Value>(&raw)
                .is_ok_and(|v| v["instanceId"] == self.hub.instance)
        {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_file(self.hub.dir.join(format!("token-{}", self.hub.instance)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_client_owns_only_its_own_grant_and_loses_access_at_exit() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("private-control");
        let endpoint = Endpoint::start(&Context::default(), &folder).unwrap();
        let descriptor = folder.join("connection.json");
        let connect = |desc: &Path, method: &str, client: Option<&str>| {
            let mut args = vec![
                method.to_owned(),
                "--connection".into(),
                desc.display().to_string(),
            ];
            if let Some(file) = client {
                args.extend([
                    "--client-file".to_owned(),
                    folder.join(file).display().to_string(),
                ]);
            }
            thread::spawn(move || cli::execute(&args, &mut nonce().unwrap()))
        };
        let mut seen = String::new();
        for path in ["one.json", "one.json", "two.json"] {
            let thread = connect(&descriptor, "list", Some(path));
            let call = endpoint.rx.recv_timeout(Duration::from_secs(4)).unwrap();
            if seen.is_empty() {
                seen = call.owner.clone();
            }
            assert_eq!(call.owner == seen, path == "one.json");
            assert!(call.scope.is_none());
            call.reply.send(Ok(json!({"sessions":[]}))).unwrap();
            assert_eq!(thread.join().unwrap().unwrap(), json!({"sessions":[]}));
        }
        let mut env = HashMap::new();
        let grant = grant(72, false, &mut env).unwrap().unwrap();
        let scoped = PathBuf::from(&env[CONNECTION]);
        assert_ne!(scoped, descriptor);
        let thread = connect(&scoped, "providers", None);
        let call = endpoint.rx.recv_timeout(Duration::from_secs(4)).unwrap();
        let scope = call.scope.as_ref().unwrap();
        assert_eq!(scope.id, 72);
        assert!(scope.open_only && grant.matches(scope));
        call.reply.send(Ok(json!({"providers":[]}))).unwrap();
        assert!(thread.join().unwrap().is_ok());
        assert_eq!(
            connect(&scoped, "list", None)
                .join()
                .unwrap()
                .unwrap_err()
                .code,
            "REFUSED"
        );
        assert_eq!(
            connect(&scoped, "skin-list", None)
                .join()
                .unwrap()
                .unwrap_err()
                .code,
            "REFUSED"
        );
        drop(grant);
        assert!(!scoped.exists());
        assert!(endpoint.rx.try_recv().is_err());
        drop(endpoint);
        assert!(!descriptor.exists());
        let next = Endpoint::start(&Context::default(), &folder).unwrap();
        assert_eq!(
            connect(&descriptor, "list", Some("one.json"))
                .join()
                .unwrap()
                .unwrap_err()
                .code,
            "INVALID_PARAMS"
        );
        drop(next);
    }
    #[cfg(unix)]
    #[test]
    fn refuses_paths_shared_with_other_users_or_pointing_to_another_file() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("local");
        save_private(&path, "test", false).unwrap();
        let alias = tmp.path().join("alias");
        symlink(&path, &alias).unwrap();
        assert!(read_private(&alias, 40).is_err());
        assert!(save_private(&alias, "new", true).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_private(&path, 40).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "test");
    }
}
