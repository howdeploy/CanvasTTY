//! Opt-in services use the v2 JSON-RPC contract. A web script grant cannot start native code.
use super::*;
use crate::control::redact;
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
};
pub(crate) mod cards;
pub(crate) mod hooks;
mod process;
pub(super) mod sessions;
pub(crate) mod tools;
use process::Process;

pub(super) type Answer = Result<Value, String>;
pub(super) type Ticket = mpsc::Receiver<Answer>;
const INACTIVE: &str = "The plugin service is not running";
const REFUSED: &str = "This plugin permission was not granted";
struct Request {
    result: mpsc::SyncSender<Answer>,
    deadline: Instant,
}
#[derive(Default)]
struct Service {
    child: Option<Process>,
    next: u64,
    subscription: Option<sessions::Subscription>,
    pending: BTreeMap<u64, Request>,
    crashes: VecDeque<Instant>,
    retry: Option<Instant>,
    started: bool,
    log: VecDeque<String>,
    masks: Vec<redact::Mask>,
}
#[derive(Default)]
pub(super) struct Runtime {
    services: RefCell<BTreeMap<String, Service>>,
    commands: RefCell<Vec<(String, Value)>>,
    environments: RefCell<BTreeMap<u64, (String, Value)>>,
    badges: RefCell<BTreeMap<u64, cards::Badge>>,
    toasts: RefCell<BTreeMap<u64, cards::Toast>>,
    last_review: RefCell<Option<Instant>>,
    store: std::cell::OnceCell<PathBuf>,
    entries: RefCell<Vec<(PathBuf, u64, std::time::SystemTime)>>,
}

pub(super) fn permission(pack: &Pack, id: &str) -> bool {
    pack.manifest["permissions"]
        .as_array()
        .is_some_and(|v| v.iter().any(|p| p == id))
}
pub(super) fn secret(store: &Path, method: &str, args: &Value) -> Answer {
    use sha2::{Digest, Sha256};
    let key = args["key"]
        .as_str()
        .filter(|s| bridge::storage_key(s))
        .ok_or("Invalid secret key")?;
    let namespace = hex::encode(Sha256::digest(store.as_os_str().as_encoded_bytes()));
    let vault = keyring::Entry::new(&format!("org.canvastty.rust.plugins.{namespace}"), key)
        .map_err(|_| "Plugin credential store unavailable")?;
    match method {
        "secrets.get" => match vault.get_password() {
            Ok(value) => Ok(Value::String(value)),
            Err(keyring::Error::NoEntry) => Ok(Value::Null),
            Err(_) => Err("Could not read the plugin secret".into()),
        },
        "secrets.set" => {
            let value = args["value"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 16384 && !s.contains('\0'))
                .ok_or("Invalid secret")?;
            vault
                .set_password(value)
                .map_err(|_| "Could not store the plugin secret")?;
            Ok(Value::Null)
        }
        "secrets.delete" => match vault.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(Value::Null),
            Err(_) => Err("Could not delete the plugin secret".into()),
        },
        _ => Err(REFUSED.into()),
    }
}

impl Service {
    fn note(&mut self, text: &str) {
        if self.log.len() >= 300 {
            self.log.pop_front();
        }
        self.log.push_back(redact::masked_tail(text, 2000));
    }
    fn failed(&mut self, message: &str) {
        self.child = None;
        self.subscription = None;
        self.note(message);
        for (_, pending) in std::mem::take(&mut self.pending) {
            let _ = pending.result.try_send(Err(INACTIVE.into()));
        }
        self.crashes
            .retain(|t| t.elapsed() < Duration::from_secs(600));
        self.crashes.push_back(Instant::now());
        self.retry = (self.crashes.len() <= 5)
            .then(|| Instant::now() + Duration::from_secs(1 << (self.crashes.len() - 1)));
    }
    fn register(&mut self, value: &str) {
        if self.masks.len() < 32
            && !self.masks.iter().any(|m| m.as_str() == value)
            && let Some(m) = redact::register(value)
        {
            self.masks.push(m)
        }
    }
    fn host(
        &mut self,
        pack: &Pack,
        id: &str,
        store: &Path,
        w: &Workspace,
        limits: &crate::limits::Monitor,
        msg: &Value,
    ) -> Answer {
        let params = &msg["params"];
        let method = msg["method"].as_str().ok_or("Missing service method")?;
        match method {
            "event" => {
                let event = params["event"]
                    .as_str()
                    .filter(|v| !v.is_empty() && v.len() <= 128)
                    .ok_or("Invalid service event")?;
                pack.notify(json!({"type":"service-event","value":{"serviceId":id,"event":event,"data":params["data"]}}));
                Ok(Value::Null)
            }
            "log" => {
                self.note(params["message"].as_str().unwrap_or_default());
                Ok(Value::Null)
            }
            "storage.get" | "storage.set" if permission(pack, "storage") => {
                let key = params["key"].as_str().ok_or("Missing storage key")?;
                let update = (method == "storage.set").then(|| &params["value"]);
                let value = bridge::storage(store, key, update)?;
                if let Some(value) = update {
                    pack.notify(json!({"type":"storage-change","key":key,"value":value}))
                }
                Ok(value)
            }
            "redaction.register" => {
                for value in params["values"]
                    .as_array()
                    .ok_or("Expected an array")?
                    .iter()
                    .take(32)
                    .filter_map(Value::as_str)
                {
                    self.register(value)
                }
                Ok(Value::Null)
            }
            "secrets.get" if permission(pack, "secrets") => {
                let value = secret(store, method, params)?;
                if let Some(text) = value.as_str() {
                    self.register(text)
                }
                Ok(value)
            }
            "cards.setBadge" => cards::set(pack, w, params),
            "limits.get" if permission(pack, "limits:read") => Ok(limits.plugin_snapshot()),
            m if m.starts_with("sessions.") && pack.session_api => {
                self.sessions(pack, w, m, params)
            }
            _ => Err(REFUSED.into()),
        }
    }
    fn reply(&mut self, msg: &Value, answer: Answer) {
        if !msg["id"].is_number() && !msg["id"].is_string() {
            return;
        }
        let data = match answer {
            Ok(v) => json!({"jsonrpc":"2.0","id":msg["id"],"result":v}),
            Err(e) => json!({"jsonrpc":"2.0","id":msg["id"],"error":{"code":-32601,"message":e}}),
        };
        if let Some(child) = self.child.as_ref()
            && let Err(e) = child.send(data)
        {
            self.note(&e)
        }
    }
    fn tick(
        &mut self,
        ctx: &Context,
        pack: &Pack,
        id: &str,
        store: &Path,
        w: &Workspace,
        limits: &crate::limits::Monitor,
    ) {
        for _ in 0..12 {
            let Some(item) = self.child.as_ref().and_then(Process::receive) else {
                break;
            };
            let mut msg = match item {
                Ok(v) => v,
                Err(e) => {
                    self.note(&e);
                    continue;
                }
            };
            if msg["method"].is_string() {
                if matches!(
                    msg["method"].as_str(),
                    Some("sessions.create" | "sessions.stop")
                ) && (msg["id"].is_number() || msg["id"].is_string())
                {
                    let mut queue = pack.runtime.commands.borrow_mut();
                    if queue.len() < 32 {
                        queue.push((id.to_owned(), msg))
                    } else {
                        self.reply(&msg, Err("Too many requests".into()))
                    }
                    continue;
                }
                let answer = self.host(pack, id, store, w, limits, &msg);
                self.reply(&msg, answer);
            } else if let Some(n) = msg["id"].as_u64()
                && let Some(req) = self.pending.remove(&n)
            {
                let result = if msg.get("result").is_some() {
                    Ok(msg["result"].take())
                } else {
                    Err(redact::masked_tail(
                        msg["error"]["message"]
                            .as_str()
                            .unwrap_or("Service request failed"),
                        512,
                    ))
                };
                let _ = req.result.try_send(result);
            }
            ctx.request_repaint();
        }
        if self.child.as_mut().is_some_and(|p| !p.running()) {
            self.failed("Plugin service stopped")
        }
        let now = Instant::now();
        self.pending.retain(|_, req| {
            if req.deadline <= now {
                let _ = req.result.try_send(Err("Service request timed out".into()));
                false
            } else {
                ctx.request_repaint_after(req.deadline - now);
                true
            }
        });
    }
}

impl Runtime {
    pub(in crate::plugins) fn remember(&self, id: u64, service: &str, params: Value) {
        self.environments
            .borrow_mut()
            .insert(id, (service.to_owned(), params));
    }
    pub(in crate::plugins) fn remove_on_close(&self, id: u64) {
        if let Some((_, params)) = self.environments.borrow_mut().get_mut(&id) {
            params["keepData"] = json!(false)
        }
    }
    pub(in crate::plugins) fn release_closed(&self, w: &Workspace, quitting: bool) {
        self.environments
            .borrow_mut()
            .retain(|id, (service, params)| {
                if !quitting
                    && w.cards
                        .iter()
                        .any(|c| c.id == *id && c.options.environment.is_some())
                {
                    return true;
                }
                params["reason"] = json!(if quitting { "quit" } else { "closed" });
                if params.get("keepData").is_none() {
                    params["keepData"] = json!(true);
                }
                let _ = self.request(
                    service,
                    "canvastty.environment.release",
                    params,
                    Duration::from_secs(10),
                );
                false
            })
    }
    pub(super) fn store(&self) -> Option<PathBuf> {
        self.store.get().cloned()
    }
    pub(super) fn data_dir(&self) -> Option<PathBuf> {
        let file = self.store.get()?;
        Some(
            file.parent()?
                .with_file_name("plugin-data")
                .join(file.file_stem()?),
        )
    }
    pub(super) fn running(&self, name: &str) -> bool {
        self.services
            .borrow()
            .get(name)
            .is_some_and(|s| s.child.is_some())
    }
    pub(super) fn stop(&self) {
        self.services.borrow_mut().clear();
        self.commands.borrow_mut().clear();
        self.environments.borrow_mut().clear();
        self.badges.borrow_mut().clear();
        self.toasts.borrow_mut().clear();
        self.last_review.replace(None);
        self.entries.borrow_mut().clear();
    }
    pub(super) fn notify(
        &self,
        name: &str,
        method: &str,
        params: &Value,
    ) -> Result<(), &'static str> {
        let services = self.services.borrow();
        let child = services
            .get(name)
            .and_then(|s| s.child.as_ref())
            .ok_or(INACTIVE)?;
        child
            .send(json!({"jsonrpc":"2.0","method":method,"params":params}))
            .map_err(|_| INACTIVE)
    }
    pub(super) fn call(&self, args: &Value) -> Result<Ticket, &'static str> {
        let method = args["method"]
            .as_str()
            .filter(|m| {
                !m.is_empty()
                    && m.len() <= 128
                    && !m.starts_with("canvastty.")
                    && !m.chars().any(char::is_control)
            })
            .ok_or(REFUSED)?;
        let name = args["serviceId"].as_str().ok_or(INACTIVE)?;
        self.request(name, method, &args["params"], Duration::from_secs(15))
    }
    // Reserved canvastty.* methods are available to the desktop, never through a widget request.
    pub(super) fn request(
        &self,
        name: &str,
        method: &str,
        params: &Value,
        limit: Duration,
    ) -> Result<Ticket, &'static str> {
        let mut services = self.services.borrow_mut();
        let service = services.get_mut(name).ok_or(INACTIVE)?;
        let child = service.child.as_ref().ok_or(INACTIVE)?;
        if service.pending.len() >= 64 {
            return Err("Too many outstanding service requests");
        }
        service.next = service.next.wrapping_add(1).max(1);
        let id = service.next;
        child
            .send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .map_err(|_| INACTIVE)?;
        let (result, rx) = mpsc::sync_channel(1);
        service.pending.insert(
            id,
            Request {
                result,
                deadline: Instant::now() + limit,
            },
        );
        Ok(rx)
    }
    pub(super) fn tick(
        &self,
        ctx: &Context,
        pack: &Pack,
        profile: &Path,
        w: &Workspace,
        limits: &crate::limits::Monitor,
    ) -> Result<(), String> {
        let Some(revision) = pack.native.as_deref().filter(|_| pack.enabled) else {
            if !self.services.borrow().is_empty() {
                self.stop()
            }
            return Ok(());
        };
        let entries = pack.manifest["services"].as_array().ok_or(INACTIVE)?;
        let mut services = self.services.borrow_mut();
        let mut snapshot = None;
        let store = self.store.get_or_init(|| bridge::store_path(pack, profile));
        if self
            .last_review
            .borrow()
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(2))
        {
            let mut state = Vec::with_capacity(entries.len() + 1);
            let nested = pack.root.join("metadata/canvastty.plugin.json");
            let manifest_path = if nested.is_file() {
                nested
            } else {
                pack.root.join("canvastty.plugin.json")
            };
            for path in std::iter::once(manifest_path).chain(
                entries
                    .iter()
                    .filter_map(|s| s["entry"].as_str().map(|entry| pack.root.join(entry))),
            ) {
                let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
                if !meta.is_file() || meta.is_symlink() {
                    return Err("Plugin source unavailable".into());
                }
                state.push((
                    path,
                    meta.len(),
                    meta.modified().map_err(|e| e.to_string())?,
                ));
            }
            if *self.entries.borrow() != state {
                let (stamp, files) = manifest::snapshot(&pack.root)?;
                if pack.manifest != pack.checked_manifest()? || stamp != revision {
                    return Err(
                        "Plugin changed. Review this version before starting services.".into(),
                    );
                }
                self.entries.replace(state);
                snapshot = Some(files);
            }
            self.last_review.replace(Some(Instant::now()));
        }
        for entry in entries {
            let id = entry["id"].as_str().ok_or(INACTIVE)?;
            let state = services.entry(id.into()).or_default();
            if !state.started || state.retry.is_some_and(|t| t <= Instant::now()) {
                if snapshot.is_none() {
                    let (stamp, files) = manifest::snapshot(&pack.root)?;
                    if revision != stamp {
                        return Err("Service code changed".into());
                    }
                    snapshot = Some(files);
                }
                let data_dir = self.data_dir().ok_or(INACTIVE)?;
                crate::profile::private::create_user_dirs(&data_dir).map_err(|e| e.to_string())?;
                let path = entry["entry"].as_str().ok_or(INACTIVE)?;
                let files = snapshot.as_ref().ok_or(INACTIVE)?;
                let allowed = manifest::modules::assets(&pack.manifest, &pack.selected_modules);
                let init = json!({"apiVersion":2,"pluginId":pack.manifest["id"],"serviceId":id,"dataDir":data_dir,"locale":w.prefs["locale"],"hostVersion":env!("CARGO_PKG_VERSION")});
                state.started = true;
                state.retry = None;
                match Process::start(ctx, &pack.root, path, files, allowed.as_ref(), init) {
                    Ok(child) => state.child = Some(child),
                    Err(e) => state.failed(&e),
                }
            }
            state.tick(ctx, pack, id, store, w, limits);
            state.notify_sessions(w, pack);
            if let Some(deadline) = state.retry {
                ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
            }
        }
        ctx.request_repaint_after(Duration::from_secs(1));
        Ok(())
    }

    pub(super) fn rows(&self, ui: &mut Ui, l: usize) {
        for (id, entry) in self.services.borrow().iter() {
            let status = if entry.child.is_some() {
                ["Работает", "Running"][l]
            } else if entry.retry.is_some() {
                ["Перезапуск", "Restarting"][l]
            } else {
                ["Остановлено", "Stopped"][l]
            };
            ui.strong(format!("{id} · {status}"));
            if !entry.log.is_empty() {
                ui.collapsing(["Журнал службы", "Service log"][l], |ui| {
                    for line in entry.log.iter().rev().take(50) {
                        ui.monospace(redact::masked_tail(line, 2000));
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn masked_values_are_scoped_to_the_service_and_the_restart_budget_is_bounded() {
        let mut service = Service::default();
        let value = "mock-long-lived-service-only";
        let line = format!("shown {value}");
        assert!(redact::masked_tail(&line, 80).ends_with(value));
        service.register(value);
        assert!(!redact::masked_tail(&line, 80).contains(value));
        service.register(value);
        assert_eq!(service.masks.len(), 1);
        for n in 0..5 {
            service.failed("test");
            let wait = service
                .retry
                .unwrap()
                .saturating_duration_since(Instant::now());
            assert!(wait <= Duration::from_secs(1 << n) && wait > Duration::from_millis(900));
        }
        service.failed("test");
        assert!(service.retry.is_none());
        drop(service);
        assert!(redact::masked_tail(&line, 80).contains(value));
    }
    #[test]
    #[ignore = "private, disposable OS credential store entry"]
    fn plugin_secret_is_scoped_and_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let first = tmp.path().join("test-a");
        let second = tmp.path().join("test-b");
        let args = json!({"key":"demo"});
        let code = crate::pairing::id(24).unwrap();
        secret(&first, "secrets.set", &json!({"key":"demo","value":code})).unwrap();
        let value = secret(&first, "secrets.get", &args);
        let other = secret(&second, "secrets.get", &args);
        secret(&first, "secrets.delete", &args).unwrap();
        assert!(value.is_ok_and(|v| v == code));
        assert!(other.is_ok_and(|v| v.is_null()));
        assert!(secret(&first, "secrets.get", &args).unwrap().is_null());
    }
    #[test]
    #[ignore = "uses the verified v2.2.2 example with a local node runtime"]
    fn original_announcement_rpc_and_revocation() {
        let root = std::env::var_os("CANVASTTY_TEST_PLUGINS")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap())
                    .parent()
                    .unwrap()
                    .join("examples/plugins")
            });
        let folder = root.join("service-echo");
        let digest = manifest::digest(&folder).unwrap();
        assert_eq!(
            digest,
            "2a45b3de652564ff01197fd0d744448e3efdbc2a7b9f5d00b6c3b4a27bc02e60"
        );
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("profile.json");
        let mut pack = package(folder.display().to_string()).unwrap().pack;
        let w = Workspace::default();
        let ctx = Context::default();
        let call = json!({"serviceId":"echo","method":"echo","params":{"text":"Salut · 你好"}});
        pack.enabled = true;
        pack.api = Some(digest.clone());
        pack.scripts = Some(digest.clone());
        pack.runtime
            .tick(&ctx, &pack, &path, &w, &Default::default())
            .unwrap();
        assert!(pack.runtime.call(&call).is_err());
        pack.native = Some("stale".into());
        assert!(
            pack.runtime
                .tick(&ctx, &pack, &path, &w, &Default::default())
                .is_err()
        );
        pack.native = Some(digest);
        let (tx, events) = mpsc::sync_channel(8);
        pack.subscribers.borrow_mut().push(tx);
        pack.runtime
            .tick(&ctx, &pack, &path, &w, &Default::default())
            .unwrap();
        assert!(
            pack.runtime
                .call(&json!({"serviceId":"echo","method":"canvastty.shutdown"}))
                .is_err()
        );
        for count in [1, 2] {
            let reply = pack.runtime.call(&call).unwrap();
            let deadline = Instant::now() + Duration::from_secs(20);
            let response = loop {
                pack.runtime
                    .tick(&ctx, &pack, &path, &w, &Default::default())
                    .unwrap();
                if let Ok(v) = reply.try_recv() {
                    break v.unwrap();
                }
                assert!(
                    Instant::now() < deadline,
                    "Timed out waiting for sample service"
                );
                std::thread::sleep(Duration::from_millis(10));
            };
            assert_eq!(response["count"], count);
            assert_eq!(response["serviceId"], "echo");
            assert_eq!(response["echo"]["text"], "Salut · 你好");
            let list = events.try_iter().collect::<Vec<_>>();
            assert!(
                list.iter()
                    .any(|v| v["type"] == "service-event" && v["value"]["event"] == "echoed")
            );
            assert!(
                list.iter()
                    .any(|v| v["type"] == "storage-change" && v["value"] == count)
            );
        }
        assert_eq!(
            bridge::storage(&bridge::store_path(&pack, &path), "count", None).unwrap(),
            2
        );
        pack.native = None;
        pack.runtime
            .tick(&ctx, &pack, &path, &w, &Default::default())
            .unwrap();
        assert!(pack.runtime.call(&call).is_err());
    }
}
