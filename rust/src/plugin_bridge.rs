//! The native, permission-checked half of the plugin API. A view is bound to
//! one checked package revision. Page messages never select a local path or CLI.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::io::Write;

const QUOTA: usize = 64 * 1024;
const INVALID: &str = "Invalid plugin request";
const REFUSED: &str = "This plugin permission was not granted";
const KEY: &str = "Invalid storage key";

pub(super) struct Bridge {
    pub index: usize,
    entry: usize,
    pub background_alpha: f32,
    pub viewport: Option<(Rect, f32, Pos2)>,
    #[cfg(any(windows, target_os = "linux"))]
    pub desktop: desktop::Desktop,
    last_context: (String, String),
    changes: mpsc::Receiver<Value>,
    jobs: Vec<FileJob>,
    calls: Vec<(u64, services::Ticket)>,
    source: PathBuf,
    revision: String,
    store: PathBuf,
    pending: mpsc::Receiver<String>,
    pub prompt: Option<(u64, Action)>,
    #[cfg(feature = "visual-tests")]
    pub buttons: Option<[Pos2; 2]>,
}
struct FileJob {
    id: u64,
    root: String,
    library: bool,
    result: mpsc::Receiver<Result<Value, &'static str>>,
}
pub(super) enum Action {
    ChooseFolder,
    ChooseLibrary,
    Paste {
        token: String,
        card: u64,
        started: Instant,
        label: String,
    },
    Reveal(String, String),
    Saved,
    Contribution(usize),
    Launch(usize),
    Browser(String),
    External(String),
}
enum ResultKind {
    Appearance(f32),
    File(String),
    Revoke(String),
    Drag(String, Vec2),
    Call(services::Ticket),
    Data(Value),
    Action(Action),
}

pub(super) fn storage_key(key: &str) -> bool {
    (1..=80).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
pub(super) fn store_path(pack: &Pack, profile: &Path) -> PathBuf {
    let mut key = Sha256::new();
    key.update(pack.manifest["id"].as_str().unwrap_or_default().as_bytes());
    key.update([0]);
    if let Some(repo) = &pack.repository {
        key.update(repo.as_bytes())
    } else {
        key.update(pack.root.as_os_str().as_encoded_bytes())
    }
    let name = format!("{}.json", hex::encode(key.finalize()));
    profile.with_file_name("plugin-storage").join(name)
}
pub(super) fn storage(
    path: &Path,
    key: &str,
    update: Option<&Value>,
) -> Result<Value, &'static str> {
    if !storage_key(key) {
        return Err(KEY);
    }
    let error = "Plugin storage cannot be read";
    let mut store = if path.try_exists().map_err(|_| error)? {
        let data = crate::material_text::regular(path)
            .and_then(|f| crate::material_text::read(f, QUOTA))
            .map_err(|_| error)?;
        serde_json::from_slice::<serde_json::Map<String, Value>>(&data).map_err(|_| error)?
    } else {
        Default::default()
    };
    let Some(next) = update else {
        return Ok(store.remove(key).unwrap_or(Value::Null));
    };
    store.insert(key.to_owned(), next.clone());
    let bytes = serde_json::to_vec_pretty(&store).map_err(|_| INVALID)?;
    if bytes.len() > QUOTA {
        return Err("Plugin storage exceeds 64 KiB");
    }
    let folder = path.parent().ok_or(error)?;
    let write_error = "Plugin storage could not be saved";
    std::fs::create_dir_all(folder).map_err(|_| write_error)?;
    let mut file = tempfile::NamedTempFile::new_in(folder).map_err(|_| write_error)?;
    file.write_all(&bytes).map_err(|_| write_error)?;
    file.persist(path).map_err(|_| write_error)?;
    Ok(Value::Null)
}
fn context(p: &Pack, row: &Value, prefs: &Value) -> Value {
    json!({"apiVersion":1,
        "plugin":{"id":p.manifest["id"],"name":p.name,"version":p.manifest["version"],"permissions":p.manifest["permissions"],"modules":p.selected_modules},
        "contribution":{"id":row["id"],"kind":row["kind"],"title":row["title"]},
        "appearance":{"locale":prefs["locale"],"palette":prefs["palette"]},"capabilities":{"canvasAppearance":row["kind"]=="canvas-app"&&p.api.is_some()&&p.scripts==p.api}})
}
pub(super) fn script(initial: &Value) -> String {
    let bindings = include_str!("../assets/plugin/canvas.js");
    let module = STANDARD.encode(include_bytes!("../assets/plugin/canvas_bg.wasm"));
    let data = json!(initial.to_string());
    format!(
        r#"(()=>{{{bindings}
        const bytes=Uint8Array.from(atob("{module}"),c=>c.charCodeAt(0));
        wasm_bindgen.initSync({{module:bytes}});
        wasm_bindgen.install({data});
    }})();"#
    )
}
fn emit(web: &wry::WebView, event: &Value) {
    let literal = json!(event.to_string());
    let _ = web.evaluate_script(&format!("window.__canvasTTYReply?.(JSON.parse({literal}))"));
}
fn reply(web: &wry::WebView, id: u64, result: Result<Value, &str>) {
    let response = match result {
        Ok(value) => json!({"type":"response","id":id,"ok":true,"value":value}),
        Err(message) => json!({"type":"response","id":id,"ok":false,"error":message}),
    };
    emit(web, &response)
}
pub(super) fn sessions(w: &Workspace) -> Value {
    Value::Array(w.cards.iter().filter(|c|crate::border::terminal(c)).take(crate::workspace::MAX_CARDS).map(|c|{
        let now=chrono::Utc::now().timestamp_millis();
        let started=c.session.as_ref().map(|s|now.saturating_sub(s.started.elapsed().as_millis() as i64));
        let exit=c.session.as_ref().and_then(|s|s.events.status.get()).and_then(|e|e.code());
        let title=crate::control::redact::masked_tail(&c.name,160);
        json!({"id":c.id.to_string(),"provider":APPS[c.kind].to_lowercase(),"title":title,"status":crate::card_summary::state(c),"startedAt":started,"exitCode":exit})
    }).collect())
}
fn execute(
    pack: &Pack,
    w: &Workspace,
    store: &Path,
    method: &str,
    args: &Value,
) -> Result<ResultKind, &'static str> {
    let permission = match method {
        "storage.get" | "storage.set" => "storage",
        "media.pickLibrary"
        | "media.listLibraries"
        | "media.scanLibrary"
        | "media.revokeLibrary"
            if pack.extended_api =>
        {
            "media:library"
        }
        "playlists.list" | "playlists.read" if pack.extended_api => "playlists:read",
        "playlists.write" if pack.extended_api => "playlists:write",
        "secrets.get" | "secrets.set" | "secrets.delete" if pack.credential_api => "secrets",
        "service.request" if pack.native.is_some() && pack.native == pack.scripts => "",
        "launcher.open" => "launcher:open",
        "browser.open" => "browser:open",
        "external.open" => "external:open",
        "sessions.list" => "sessions:read",
        "files.list" | "files.stat" | "files.readText" | "files.reveal" | "files.revoke"
        | "files.pickFolder" | "files.roots" | "files.drop" => "files:read",
        "canvas.setAppearance" | "window.open" | "canvas.open" => "",
        _ => return Err("This plugin operation is not supported"),
    };
    if !pack.enabled
        || pack.scripts.is_none()
        || pack.api != pack.scripts
        || !permission.is_empty()
            && !pack.manifest["permissions"]
                .as_array()
                .is_some_and(|list| list.iter().any(|v| v == permission))
    {
        return Err(REFUSED);
    }
    match method {
        "storage.get" | "storage.set" => {
            let key = args["key"].as_str().ok_or(KEY)?;
            let update = if method == "storage.set" {
                Some(args.get("value").ok_or(INVALID)?)
            } else {
                None
            };
            storage(store, key, update).map(ResultKind::Data)
        }
        "files.roots" => pack.roots.list().map(ResultKind::Data),
        "media.pickLibrary" => Ok(ResultKind::Action(Action::ChooseLibrary)),
        "media.listLibraries" => {
            let mut list = pack.libraries.list()?;
            if let Some(a) = list.as_array_mut() {
                a.sort_by_cached_key(|v| v["name"].as_str().unwrap_or_default().to_lowercase())
            }
            Ok(ResultKind::Data(list))
        }
        "media.revokeLibrary"
        | "media.scanLibrary"
        | "playlists.list"
        | "playlists.read"
        | "playlists.write" => {
            let id = args["libraryId"]
                .as_str()
                .filter(|v| pack.libraries.has(v))
                .ok_or(REFUSED)?
                .to_owned();
            Ok(if method == "media.revokeLibrary" {
                ResultKind::Revoke(id)
            } else {
                ResultKind::File(id)
            })
        }
        "service.request" => pack.runtime.call(args).map(ResultKind::Call),
        "secrets.get" | "secrets.set" | "secrets.delete" => services::secret(store, method, args)
            .map(ResultKind::Data)
            .map_err(|_| "The plugin credential store is unavailable."),
        "files.drop" => {
            let token = args["token"].as_str().ok_or(INVALID)?;
            pack.roots.drag_path(token)?;
            let at = vec2(
                args["x"].as_f64().ok_or(INVALID)? as f32,
                args["y"].as_f64().ok_or(INVALID)? as f32,
            );
            Ok(ResultKind::Drag(token.into(), at))
        }
        "files.pickFolder" => Ok(ResultKind::Action(Action::ChooseFolder)),
        "files.list" | "files.stat" | "files.readText" | "files.reveal" | "files.revoke" => {
            let id = args["rootId"]
                .as_str()
                .filter(|v| pack.roots.has(v))
                .ok_or(REFUSED)?
                .to_owned();
            if method == "files.reveal" {
                let path = args
                    .get("relativePath")
                    .map_or(Some(""), Value::as_str)
                    .ok_or(INVALID)?;
                Ok(ResultKind::Action(Action::Reveal(id, path.to_owned())))
            } else if method == "files.revoke" {
                Ok(ResultKind::Revoke(id))
            } else {
                Ok(ResultKind::File(id))
            }
        }
        "canvas.setAppearance" => args["backgroundAlpha"]
            .as_f64()
            .filter(|n| (0.0..=1.0).contains(n))
            .map(|n| ResultKind::Appearance(n as f32))
            .ok_or(INVALID),
        "sessions.list" => Ok(ResultKind::Data(sessions(w))),
        "launcher.open" => {
            let provider = args["provider"].as_str().ok_or(INVALID)?;
            let k = APPS
                .iter()
                .position(|name| name.eq_ignore_ascii_case(provider))
                .filter(|k| !matches!(*k, NOTE | BROWSER | FILES))
                .ok_or(INVALID)?;
            Ok(ResultKind::Action(Action::Launch(k)))
        }
        "window.open" | "canvas.open" => {
            let kind = if method == "window.open" {
                "window"
            } else {
                "canvas-app"
            };
            let entry = args["contributionId"].as_str().ok_or(INVALID)?;
            let index = pack.manifest["contributions"]
                .as_array()
                .and_then(|rows| {
                    rows.iter()
                        .position(|r| r["id"] == entry && r["kind"] == kind)
                })
                .ok_or(INVALID)?;
            Ok(ResultKind::Action(Action::Contribution(index)))
        }
        "browser.open" | "external.open" => {
            let url =
                crate::browser::address(args["url"].as_str().ok_or(INVALID)?).ok_or(INVALID)?;
            Ok(ResultKind::Action(if method == "browser.open" {
                Action::Browser(url)
            } else {
                Action::External(url)
            }))
        }
        _ => Err(INVALID),
    }
}

impl Bridge {
    pub fn new(
        index: usize,
        entry: usize,
        pack: &Pack,
        profile: &Path,
    ) -> (Self, mpsc::SyncSender<String>) {
        let (tx, pending) = mpsc::sync_channel(32);
        let (notice, changes) = mpsc::sync_channel(8);
        pack.subscribers.borrow_mut().push(notice);
        let store = store_path(pack, profile);
        (
            Self {
                index,
                source: pack.root.clone(),
                entry,
                changes,
                last_context: Default::default(),
                background_alpha: 1.,
                viewport: None,
                #[cfg(any(windows, target_os = "linux"))]
                desktop: Default::default(),
                jobs: Vec::new(),
                calls: Vec::new(),
                revision: pack.scripts.clone().unwrap_or_default(),
                store,
                pending,
                prompt: None,
                #[cfg(feature = "visual-tests")]
                buttons: None,
            },
            tx,
        )
    }
    pub fn init(&self, pack: &Pack, index: usize, prefs: &Value) -> String {
        script(&context(
            pack,
            &pack.manifest["contributions"][index],
            prefs,
        ))
    }
    pub fn poll(
        &mut self,
        ctx: &Context,
        w: &Workspace,
        web: &wry::WebView,
        limits: &crate::limits::Monitor,
        blocked: bool,
    ) -> Option<Action> {
        let Some(pack) = w.plugins.get(self.index) else {
            self.prompt = None;
            return None;
        };
        let valid = pack.enabled
            && pack.root == self.source
            && pack.scripts.as_deref() == Some(&self.revision)
            && pack.api == pack.scripts;
        if !valid {
            self.prompt = None;
            self.jobs.clear();
            self.calls.clear();
            self.background_alpha = 1.;
            #[cfg(any(windows, target_os = "linux"))]
            {
                self.desktop = Default::default();
            }
        }
        let locale = w.prefs["locale"].as_str().unwrap_or_default();
        let palette = w.prefs["palette"].as_str().unwrap_or_default();
        if self.last_context.0 != locale || self.last_context.1 != palette {
            self.last_context = (locale.to_owned(), palette.to_owned());
            let value = context(pack, &pack.manifest["contributions"][self.entry], &w.prefs);
            emit(web, &json!({"type":"context","value":value}));
        }
        for event in self.changes.try_iter() {
            if valid {
                emit(web, &event)
            }
        }
        self.calls.retain(|(id, rx)| {
            let value = match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return true,
                Ok(value) => value,
                _ => Err("Plugin service closed".into()),
            };
            match value {
                Ok(v) => reply(web, *id, Ok(v)),
                Err(e) => reply(web, *id, Err(&e)),
            }
            false
        });
        self.jobs.retain(|job| {
            let result = match job.result.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return true,
                Ok(value)
                    if (if job.library {
                        &pack.libraries
                    } else {
                        &pack.roots
                    })
                    .has(&job.root) =>
                {
                    value
                }
                _ => Err(REFUSED),
            };
            reply(web, job.id, result);
            false
        });
        if let Some((id, action)) = &self.prompt {
            if blocked {
                return None;
            }
            let l = usize::from(w.prefs["locale"] == "en");
            let c = controls::palette(&w.prefs);
            let what = match action {
                Action::ChooseLibrary => [
                    "Разрешить доступ к выбранной медиатеке и её плейлистам?",
                    "Allow access to the selected media library and its playlists?",
                ][l],
                Action::ChooseFolder => [
                    "Разрешить плагину читать выбранную папку и её вложенные папки?",
                    "Allow the plugin to read the selected folder and its subfolders?",
                ][l],
                Action::Reveal(_, name) => name,
                Action::Paste { label, .. } => label,
                Action::Saved => return None,
                Action::Launch(k) => crate::launcher::label(*k, l),
                Action::Browser(url) | Action::External(url) => url,
                Action::Contribution(i) => pack.manifest["contributions"][*i]["title"]
                    .as_str()
                    .unwrap_or_default(),
            };
            let mut answer = None;
            let popup = Modal::new("plugin-action".into())
                .frame(
                    Frame::new()
                        .fill(c.base)
                        .corner_radius(13.)
                        .inner_margin(20),
                )
                .show(ctx, |ui| {
                    ui.set_width((ctx.screen_rect().width() - 72.).clamp(190., 420.));
                    ui.heading(["Запрос плагина", "Plugin request"][l]);
                    ui.label(&pack.name);
                    ui.label(what);
                    ui.horizontal_wrapped(|ui| {
                        let deny = ui.button(["Отклонить", "Deny"][l]);
                        let open = ui.add(controls::action(
                            if matches!(action, Action::Paste { .. }) {
                                ["Вставить", "Paste"][l]
                            } else {
                                ["Открыть", "Open"][l]
                            },
                            c.accent,
                        ));
                        if deny.clicked() {
                            answer = Some(false)
                        }
                        if open.clicked() {
                            answer = Some(true)
                        }
                        #[cfg(feature = "visual-tests")]
                        {
                            self.buttons = Some([deny.rect.center(), open.rect.center()]);
                        }
                    });
                });
            if popup.should_close() {
                answer = Some(false)
            }
            if let Some(yes) = answer {
                if yes
                    && matches!(
                        action,
                        Action::ChooseLibrary | Action::ChooseFolder | Action::Reveal(..)
                    )
                {
                    let result = match action {
                        Action::ChooseLibrary => match workshop::folder() {
                            Some(path) => pack.libraries.add(&path),
                            None => Ok(Value::Null),
                        },
                        Action::ChooseFolder => match workshop::folder() {
                            Some(path) => pack.roots.add(&path),
                            None => Ok(Value::Null),
                        },
                        Action::Reveal(root, relative) => {
                            pack.roots.reveal(root, relative).map(|_| Value::Null)
                        }
                        _ => unreachable!(),
                    };
                    let saved = matches!(action, Action::ChooseLibrary | Action::ChooseFolder)
                        && result.as_ref().is_ok_and(Value::is_object);
                    reply(web, *id, result);
                    self.prompt = None;
                    return saved.then_some(Action::Saved);
                }
                reply(web, *id, if yes { Ok(Value::Null) } else { Err(REFUSED) });
                return self.prompt.take().filter(|_| yes).map(|v| v.1);
            }
            return None;
        }
        for _ in 0..8 {
            let Ok(raw) = self.pending.try_recv() else {
                return None;
            };
            let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            let Some(id) = msg["id"].as_u64().filter(|n| *n <= u32::MAX as u64) else {
                continue;
            };
            let method = msg["method"].as_str().unwrap_or_default();
            let args = &msg["params"];
            if !valid {
                reply(web, id, Err(REFUSED));
                continue;
            }
            if method == "limits.get" {
                let answer = if pack.extended_api && services::permission(pack, "limits:read") {
                    Ok(limits.plugin_snapshot())
                } else {
                    Err(REFUSED)
                };
                reply(web, id, answer);
                continue;
            }
            if method.starts_with("hermesHud.") {
                if !pack.extended_api || !services::permission(pack, "hermes:hud") {
                    reply(web, id, Err(REFUSED));
                } else if method == "hermesHud.getState" {
                    reply(web, id, Ok(crate::hermes::hud::status(&w.prefs)));
                } else if !blocked
                    && matches!(method, "hermesHud.open" | "hermesHud.close")
                    && self.calls.len() < 4
                {
                    match crate::hermes::hud::control(&w.prefs, method == "hermesHud.open", ctx) {
                        Ok(ticket) => self.calls.push((id, ticket)),
                        Err(e) => reply(web, id, Err(e)),
                    }
                } else {
                    reply(web, id, Err(INVALID))
                }
                continue;
            }
            #[cfg(any(windows, target_os = "linux"))]
            if method.starts_with("desktopWindows.") {
                let permitted = pack.extended_api
                    && services::permission(pack, "desktop:embed")
                    && pack.manifest["contributions"][self.entry]["kind"] == "canvas-app"
                    && (method == "desktopWindows.status" || !blocked && self.viewport.is_some());
                let answer = self.desktop.request(method, args, permitted);
                reply(web, id, answer);
                ctx.request_repaint();
                continue;
            }
            let request = execute(pack, w, &self.store, method, args).and_then(|result| {
                let ResultKind::Drag(token, at) = result else {
                    return Ok(result);
                };
                if blocked {
                    return Err(REFUSED);
                }
                let (view, zoom, origin) = self.viewport.ok_or(REFUSED)?;
                let point = view.min + at * zoom;
                if !ctx.screen_rect().contains(point) || view.contains(point) {
                    return Err(REFUSED);
                }
                let c = w.terminal_at(origin, point).ok_or(REFUSED)?;
                let started = c
                    .session
                    .as_ref()
                    .filter(|s| !s.closed())
                    .ok_or(REFUSED)?
                    .started;
                let path = pack.roots.drag_path(&token)?;
                let title = if w.prefs["locale"] == "en" {
                    "Paste the file path without submitting?"
                } else {
                    "Вставить путь к файлу без отправки команды?"
                };
                Ok(ResultKind::Action(Action::Paste {
                    token,
                    card: c.id,
                    started,
                    label: format!("{title}\n{} → {}", path.display(), c.name),
                }))
            });
            match request {
                Ok(ResultKind::Drag(..)) => unreachable!(),
                Ok(ResultKind::Call(ticket)) => {
                    self.calls.push((id, ticket));
                    ctx.request_repaint();
                }
                Err(error) => reply(web, id, Err(error)),
                Ok(ResultKind::Appearance(alpha)) => {
                    if pack.manifest["contributions"][self.entry]["kind"] == "canvas-app" {
                        self.background_alpha = alpha;
                        reply(web, id, Ok(Value::Null));
                        ctx.request_repaint();
                    } else {
                        reply(web, id, Err(REFUSED))
                    }
                }
                Ok(ResultKind::Revoke(root)) => {
                    let result = if method == "media.revokeLibrary" {
                        &pack.libraries
                    } else {
                        &pack.roots
                    }
                    .remove(&root);
                    reply(web, id, result.map(|_| Value::Null));
                    if result.is_ok() {
                        ctx.request_repaint();
                        return Some(Action::Saved);
                    }
                }
                Ok(ResultKind::File(root)) => {
                    if self.jobs.len() >= 4 {
                        reply(web, id, Err("Busy. Try again."));
                        continue;
                    }
                    let method = method.to_string();
                    let args = args.clone();
                    let library = method.starts_with("media.") || method.starts_with("playlists.");
                    let roots = if library {
                        &pack.libraries
                    } else {
                        &pack.roots
                    }
                    .clone();
                    let token = root.clone();
                    let wake = ctx.clone();
                    let (tx, result) = mpsc::sync_channel(1);
                    if std::thread::Builder::new()
                        .name("CanvasTTY file preview".into())
                        .spawn(move || {
                            let _ = tx.try_send(if library {
                                roots.library_request(&method, &token, &args)
                            } else {
                                roots.read(&method, &token, &args)
                            });
                            wake.request_repaint();
                        })
                        .is_ok()
                    {
                        self.jobs.push(FileJob {
                            id,
                            root,
                            library,
                            result,
                        })
                    } else {
                        reply(web, id, Err("File worker unavailable"))
                    }
                }
                Ok(ResultKind::Action(action)) => {
                    #[cfg(feature = "visual-tests")]
                    {
                        self.buttons = None;
                    }
                    self.prompt = Some((id, action));
                    ctx.request_repaint();
                    return None;
                }
                Ok(ResultKind::Data(v)) => {
                    reply(web, id, Ok(v));
                    if method == "storage.set" {
                        pack.notify(json!({"type":"storage-change","key":args["key"],"value":args["value"]}));
                        ctx.request_repaint();
                    }
                }
            }
        }
        ctx.request_repaint();
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn storage_is_scoped_bounded_and_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.json");
        assert_eq!(storage(&path, "k", None).unwrap(), Value::Null);
        let record = json!({"message":"你好"});
        storage(&path, "k", Some(&record)).unwrap();
        assert!(storage(&path, "k", Some(&json!("x".repeat(QUOTA)))).is_err());
        assert_eq!(storage(&path, "k", None).unwrap(), record);
        assert!(storage(&path, "../k", None).is_err());
        assert!(!dir.path().join("k").exists());
    }
    #[test]
    fn old_script_trust_never_grants_session_metadata_or_arbitrary_launches() {
        let dir = tempfile::tempdir().unwrap();
        let mut pack = Pack {
            name: "QA".into(),
            root: dir.path().into(),
            repository: None,
            enabled: true,
            manifest: json!({"id":"qa.plugin","permissions":["sessions:read","launcher:open"]}),
            scripts: Some("rev".into()),
            native: None,
            decision_approval: None,
            credential_api: false,
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            runtime: Default::default(),
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            subscribers: Default::default(),
            api: None,
            roots: Default::default(),
            libraries: Default::default(),
            selected_modules: Default::default(),
            approved_hooks: Default::default(),
            extended_api: false,
            session_api: false,
        };
        let mut w = Workspace::default();
        w.add(NOTE, &Context::default());
        w.cards[0].note = "never exported".into();
        assert!(execute(&pack, &w, dir.path(), "sessions.list", &Value::Null).is_err());
        pack.api = pack.scripts.clone();
        assert!(
            matches!(execute(&pack,&w,dir.path(),"sessions.list",&Value::Null),Ok(ResultKind::Data(v)) if v==json!([]))
        );
        assert!(matches!(
            execute(
                &pack,
                &w,
                dir.path(),
                "launcher.open",
                &json!({"provider":"codex"})
            ),
            Ok(ResultKind::Action(Action::Launch(1)))
        ));
        assert!(
            execute(
                &pack,
                &w,
                dir.path(),
                "launcher.open",
                &json!({"provider":"agent --args"})
            )
            .is_err()
        );
        assert!(
            execute(
                &pack,
                &w,
                dir.path(),
                "browser.open",
                &json!({"url":"http://localhost"})
            )
            .is_err()
        );
        pack.scripts = Some("newrev".into());
        assert!(execute(&pack, &w, dir.path(), "sessions.list", &Value::Null).is_err());
    }
}
