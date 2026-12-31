//! A single explicitly selected, revision-checked canvas plugin for this control grant.
//! Its guest store has no reference to the host plugin's private store.
use super::*;
use crate::plugins::{
    Pack,
    duo_plugin::data::{self, Access, GuestStore, Root},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
#[path = "plugin_forms.rs"]
mod forms;
pub(super) use forms::Guest;

pub(super) const GET: &str = "plugins:storage-get";
pub(super) const SET: &str = "plugins:storage-set";
pub(super) const LIB: &str = "plugins:media-list-libraries";
pub(super) const SCAN: &str = "plugins:media-scan-library";
pub(super) const LIST: &str = "plugins:playlists-list";
pub(super) const READ: &str = "plugins:playlists-read";
pub(super) const WRITE: &str = "plugins:playlists-write";
pub(super) const FILES: &str = "plugins:files-request";
pub(super) const BROWSE: &str = "plugins:open-browser";
const DENIED: &str = "Plugin data is not available for this selection";
const LEGACY: &str = "This write requires a Duo client with per-request confirmation";
pub(super) fn handles(channel: &str) -> bool {
    matches!(
        channel,
        GET | SET | LIB | SCAN | LIST | READ | WRITE | FILES | BROWSE
    )
}
pub(super) fn media(channel: &str, args: &Value) -> bool {
    channel == "protocol"
        && args[0]
            .as_str()
            .is_some_and(|s| s.starts_with("canvastty-media://"))
}
fn fields(value: &Value) -> bool {
    let text = |s: &str| {
        s.encode_utf16().count() <= 2000
            && !s
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    };
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => true,
        Value::String(s) => text(s),
        Value::Object(obj) if obj.len() == 1 => value["text"].as_str().is_some_and(text),
        _ => false,
    }
}
fn placements(w: &Workspace) -> impl Iterator<Item = &Value> {
    w.prefs["pluginCanvas"]
        .as_array()
        .into_iter()
        .flatten()
        .take(64)
        .filter(|row| board::bounds(row).is_some())
}
fn binding<'a>(w: &'a Workspace, access: &Access, verify: bool) -> Option<(&'a Pack, &'a Value)> {
    let mut found = placements(w).filter(|v| v["id"] == access.placement);
    let row = found.next()?;
    if found.next().is_some() {
        return None;
    }
    let pack = w.plugins.iter().find(|p| access.bound(p, row, verify))?;
    Some((pack, row))
}
enum Mutation {
    Storage {
        key: String,
        value: Value,
    },
    Playlist {
        library: String,
        name: String,
        content: String,
    },
}
struct Decision {
    id: String,
    scope: String,
    peer: String,
    until: Instant,
    change: Mutation,
    reviewed: bool,
}
struct Job {
    request: lan::Request,
    base: Value,
    rx: mpsc::Receiver<Option<Value>>,
}
enum Read {
    Scan(Root),
    List(Root),
    Contents(Root, String),
    Files(Root, String, Value),
    Range(Root, String, String),
}
enum Dispatch {
    Immediate(Value),
    Worker(Read),
}
struct Grant {
    access: Access,
    until: Instant,
    scope: String,
    peer: Option<String>,
    storage: Option<GuestStore>,
    event: Value,
    version: u64,
    files: Option<Root>,
    media: Option<Root>,
    stream: bool,
    browse: bool,
    write: bool,
    tracks: BTreeMap<String, String>,
    used: BTreeSet<String>,
    decision: Value,
    pending: Option<Decision>,
    job: Option<Job>,
    revoked: Arc<AtomicBool>,
    reviewed: Instant,
}
impl Drop for Grant {
    fn drop(&mut self) {
        self.stop()
    }
}
impl Grant {
    fn new(access: Access, w: &Workspace, until: Instant) -> Option<Self> {
        binding(w, &access, true)?;
        if Instant::now() >= until {
            return None;
        }
        Some(Self {
            access,
            until: until.min(Instant::now() + Duration::from_secs(300)),
            scope: crate::pairing::id(16).ok()?,
            peer: None,
            storage: None,
            event: Value::Null,
            version: 0,
            files: None,
            media: None,
            stream: false,
            browse: false,
            write: false,
            tracks: Default::default(),
            used: Default::default(),
            decision: Value::Null,
            pending: None,
            job: None,
            revoked: Arc::default(),
            reviewed: Instant::now(),
        })
    }
    fn stop(&mut self) {
        self.revoked.store(true, Ordering::Release);
        self.tracks.clear();
        self.pending = None;
        self.decision = Value::Null;
        if let Some(job) = self.job.take() {
            let _ = job.request.reply.try_send(Err(DENIED.into()));
        }
    }
    fn renew(&mut self) {
        self.stop();
        if let Ok(scope) = crate::pairing::id(16) {
            self.scope = scope;
            self.revoked = Arc::default();
        }
    }
    fn valid(&self, w: &Workspace, verify: bool) -> bool {
        if self.revoked.load(Ordering::Acquire) || Instant::now() >= self.until {
            return false;
        }
        let Some((pack, _)) = binding(w, &self.access, verify) else {
            return false;
        };
        self.files.as_ref().is_none_or(|r| r.live(pack))
            && self.media.as_ref().is_none_or(|r| r.live(pack))
    }
    fn select(&mut self, w: &Workspace, library: bool, id: Option<&str>) -> bool {
        let Some((pack, row)) = binding(w, &self.access, true) else {
            return false;
        };
        let selected = if let Some(id) = id {
            let Some(root) = self.access.select(pack, row, library, id) else {
                return false;
            };
            Some(root)
        } else {
            None
        };
        self.renew();
        if library {
            self.media = selected;
            self.write = false;
            self.stream = false
        } else {
            self.files = selected
        }
        true
    }
    fn store(&mut self, key: Option<&str>) -> bool {
        if !self.access.storage {
            return false;
        }
        let next = if let Some(key) = key {
            let Some(store) = GuestStore::new(key) else {
                return false;
            };
            Some(store)
        } else {
            None
        };
        self.renew();
        self.storage = next;
        self.event = Value::Null;
        true
    }
    fn descriptor(&self) -> Value {
        json!({"scope":self.scope,"storageKey":self.storage.as_ref().map(|s|s.key.as_str()),"browser":self.browse && self.access.browser,
            "library":self.media.as_ref().map(Root::descriptor),"files":self.files.as_ref().map(Root::descriptor),
            "read":self.media.is_some() && self.access.read, "write":self.media.is_some() && self.write && self.access.write,
            "stream":self.media.is_some() && self.stream,"decision":self.decision})
    }
    fn stage(&mut self, cmd: &Value) -> Result<Value, &'static str> {
        let args = cmd["args"].as_array().ok_or(DENIED)?;
        if cmd["duoDataScope"] != self.scope || !cmd["grant"].is_u64() {
            return Err(LEGACY);
        }
        let id = cmd["duoDecisionId"]
            .as_str()
            .filter(|s| crate::pairing::valid(s, 16))
            .ok_or(LEGACY)?;
        if self.pending.is_some() || self.used.contains(id) || self.used.len() >= 64 {
            return Err(DENIED);
        }
        let change = match (cmd["channel"].as_str(), args.as_slice()) {
            (Some(SET), [_, name, value]) if fields(value) => {
                let key = &self
                    .storage
                    .as_ref()
                    .filter(|s| *name == s.key)
                    .ok_or(DENIED)?
                    .key;
                Mutation::Storage {
                    key: key.clone(),
                    value: value.clone(),
                }
            }
            (Some(WRITE), [_, key, name, body]) if self.write && self.access.write => {
                let library = &self
                    .media
                    .as_ref()
                    .filter(|r| *key == r.alias)
                    .ok_or(DENIED)?
                    .alias;
                let name = name
                    .as_str()
                    .filter(|s| {
                        data::part(s) && data::playlist(s) && s.encode_utf16().count() <= 180
                    })
                    .ok_or(DENIED)?;
                let text = body
                    .as_str()
                    .filter(|s| data::references(name, s).is_some())
                    .ok_or(DENIED)?;
                Mutation::Playlist {
                    library: library.clone(),
                    name: name.to_owned(),
                    content: text.into(),
                }
            }
            _ => return Err(DENIED),
        };
        let peer = self.peer.clone().ok_or(DENIED)?;
        self.used.insert(id.to_owned());
        self.pending = Some(Decision {
            id: id.into(),
            scope: self.scope.clone(),
            peer,
            until: self.until.min(Instant::now() + Duration::from_secs(60)),
            change,
            reviewed: false,
        });
        self.decision = json!({"id":id,"status":"pending"});
        Ok(json!({"pending":id}))
    }
    fn decide(&mut self, w: &Workspace, id: &str, accept: bool) -> bool {
        if self.pending.as_ref().is_none_or(|p| p.id != id) {
            return false;
        }
        let Some(proposal) = self.pending.take() else {
            return false;
        };
        let approved = accept
            && proposal.reviewed
            && proposal.scope == self.scope
            && self.peer.as_ref() == Some(&proposal.peer)
            && self.valid(w, true);
        let live = || {
            approved
                && Instant::now() < proposal.until
                && Instant::now() < self.until
                && !self.revoked.load(Ordering::Acquire)
        };
        let mut result = None;
        if live() {
            match proposal.change {
                Mutation::Storage { key, value } => {
                    if let Some(store) = self.storage.as_ref().filter(|s| s.key == key)
                        && fields(&value)
                        && live()
                    {
                        result = store.write(&value);
                        if result.is_some() {
                            self.version = self.version.saturating_add(1);
                            self.event = json!({"pluginId":self.access.plugin,"key":key,"value":value,"version":self.version});
                        }
                    }
                }
                Mutation::Playlist {
                    library,
                    name,
                    content,
                } => {
                    if self.write
                        && self.access.write
                        && let Some(root) = self.media.as_ref().filter(|r| r.alias == library)
                    {
                        result = root.create(&name, &content, &live)
                    }
                }
            }
        }
        let ok = result.is_some();
        self.decision =
            json!({"id":proposal.id,"status":if ok{"approved"}else{"declined"},"value":result});
        ok
    }
    fn authorize<'a>(&mut self, cmd: &'a Value) -> Result<(&'a str, &'a [Value]), &'static str> {
        if cmd["action"] != "resource"
            || !self.access.storage && matches!(cmd["channel"].as_str(), Some(GET | SET))
        {
            return Err(DENIED);
        }
        let args = cmd["args"].as_array().ok_or(DENIED)?;
        let channel = cmd["channel"].as_str().ok_or(DENIED)?;
        let peer = cmd["peer"]
            .as_str()
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 80
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
            })
            .ok_or(DENIED)?;
        if self.peer.as_ref().is_some_and(|s| s != peer)
            || cmd.get("duoDataScope").is_some_and(|id| id != &self.scope)
        {
            return Err(DENIED);
        }
        if channel != "protocol"
            && args.first().and_then(Value::as_str) != Some(&self.access.plugin)
        {
            return Err(DENIED);
        }
        self.peer.get_or_insert_with(|| peer.to_owned());
        Ok((channel, args))
    }
    fn operation(&mut self, cmd: &Value) -> Result<Dispatch, &'static str> {
        let (channel, args) = self.authorize(cmd)?;
        let library = |id: &Value| {
            self.media
                .as_ref()
                .filter(|r| *id == r.alias)
                .cloned()
                .ok_or(DENIED)
        };
        match (channel, args) {
            (GET, [_, key]) => self
                .storage
                .as_ref()
                .filter(|s| *key == s.key)
                .and_then(GuestStore::read)
                .map(Dispatch::Immediate)
                .ok_or(DENIED),
            (SET | WRITE, _) => self.stage(cmd).map(Dispatch::Immediate),
            (LIB, [_]) if self.access.media => Ok(Dispatch::Immediate(Value::Array(
                self.media.iter().map(Root::descriptor).collect(),
            ))),
            (SCAN, [_, id]) if self.access.media => Ok(Dispatch::Worker(Read::Scan(library(id)?))),
            (LIST, [_, id]) if self.access.read => Ok(Dispatch::Worker(Read::List(library(id)?))),
            (READ, [_, id, path]) if self.access.read => {
                let path = path.as_str().filter(|s| data::playlist(s)).ok_or(DENIED)?;
                Ok(Dispatch::Worker(Read::Contents(library(id)?, path.into())))
            }
            (FILES, [_, method, params]) if self.access.files => {
                if method == "files.roots" {
                    return Ok(Dispatch::Immediate(Value::Array(
                        self.files.iter().map(Root::descriptor).collect(),
                    )));
                }
                let method = method
                    .as_str()
                    .filter(|m| matches!(*m, "files.list" | "files.stat"))
                    .ok_or(DENIED)?;
                let root = self
                    .files
                    .as_ref()
                    .filter(|r| params["rootId"] == r.alias)
                    .cloned()
                    .ok_or(DENIED)?;
                Ok(Dispatch::Worker(Read::Files(
                    root,
                    method.into(),
                    params.clone(),
                )))
            }
            ("protocol", [url, range]) if self.stream => {
                let path = self
                    .tracks
                    .get(url.as_str().ok_or(DENIED)?)
                    .ok_or(DENIED)?
                    .clone();
                let root = self.media.clone().ok_or(DENIED)?;
                Ok(Dispatch::Worker(Read::Range(
                    root,
                    path,
                    range.as_str().ok_or(DENIED)?.into(),
                )))
            }
            _ => Err(DENIED),
        }
    }
}
#[derive(Default)]
pub(super) struct Host {
    selected: Option<Grant>,
    key: String,
    failed: bool,
}
fn answer(req: lan::Request, mut base: Value, value: Result<Value, &'static str>) {
    let result = value
        .map(|data| {
            base["result"] = json!({"value":data});
            base
        })
        .map_err(str::to_owned);
    let _ = req.reply.try_send(result);
}
impl Host {
    pub(super) fn revoke(&mut self) {
        *self = Self::default();
    }
    pub(super) fn verify(&mut self, w: &Workspace) {
        if self.selected.as_ref().is_some_and(|g| !g.valid(w, true)) {
            self.revoke()
        }
    }
    pub(super) fn browser_request(&mut self, w: &Workspace, cmd: &Value) -> Result<Value, String> {
        let grant = self
            .selected
            .as_mut()
            .filter(|g| g.browse && g.access.browser && g.valid(w, true))
            .ok_or(DENIED)?;
        let (BROWSE, [_, url]) = grant.authorize(cmd)? else {
            return Err(DENIED.into());
        };
        if !url.is_string() {
            return Err(DENIED.into());
        }
        let mut request = cmd.clone();
        request["channel"] = json!("browser:new-tab");
        request["args"] = json!([url]);
        Ok(request)
    }
    pub(super) fn decorate(&self, w: &Workspace, rows: &mut [Value]) -> Value {
        if let Some(g) = self.selected.as_ref().filter(|g| g.valid(w, false))
            && (g.storage.is_some() || g.files.is_some() || g.media.is_some() || g.browse)
            && let Some(row) = rows
                .iter_mut()
                .find(|r| r["pluginId"] == g.access.plugin && r["id"] == g.access.placement)
        {
            row["duoData"] = g.descriptor();
            if !g.event.is_null() && g.storage.is_some() {
                return json!([g.event]);
            }
        }
        json!([])
    }
    pub(super) fn request(&mut self, w: &Workspace, ctx: &Context, req: lan::Request, base: Value) {
        self.verify(w);
        let Some(g) = self
            .selected
            .as_mut()
            .filter(|g| g.job.is_none() && Instant::now() < req.until)
        else {
            return answer(req, base, Err(DENIED));
        };
        let read = match g.operation(&req.command) {
            Ok(Dispatch::Worker(read)) => read,
            Ok(Dispatch::Immediate(value)) => {
                ctx.request_repaint();
                return answer(req, base, Ok(value));
            }
            Err(e) => return answer(req, base, Err(e)),
        };
        let revoked = g.revoked.clone();
        let until = g.until.min(req.until);
        let stream = g.stream;
        let plugin = g.access.plugin.clone();
        let repaint = ctx.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let worker = move || {
            let valid = || !revoked.load(Ordering::Acquire) && Instant::now() < until;
            let data = if valid() {
                match read {
                    Read::Scan(root) => root.scan(true, &plugin, stream, &valid),
                    Read::List(root) => root.scan(false, &plugin, false, &valid),
                    Read::Contents(root, path) => root.contents(&path, &valid),
                    Read::Files(root, method, params) => root.files(&method, &params, &valid),
                    Read::Range(root, path, range) => root.range(&path, &range),
                }
            } else {
                None
            };
            let _ = tx.try_send(data.filter(|_| valid()));
            repaint.request_repaint();
        };
        if std::thread::Builder::new()
            .name("Duo plugin data".into())
            .spawn(worker)
            .is_err()
        {
            return answer(req, base, Err(DENIED));
        }
        g.job = Some(Job {
            request: req,
            base,
            rx,
        });
        ctx.request_repaint_after(Duration::from_millis(40));
    }
    pub(super) fn tick(
        &mut self,
        w: &Workspace,
        ctx: &Context,
        chunks: &resources::Chunks,
        enabled: bool,
    ) {
        let Some(g) = &mut self.selected else {
            return;
        };
        let review = g.reviewed.elapsed() >= Duration::from_secs(1);
        if !enabled || !g.valid(w, review) {
            self.revoke();
            return;
        }
        if review {
            g.reviewed = Instant::now();
        }
        if let Some(d) = &g.pending
            && Instant::now() >= d.until
        {
            let id = d.id.clone();
            g.decide(w, &id, false);
        }
        let Some(mut job) = g.job.take() else {
            return;
        };
        let data = match job.rx.try_recv() {
            Ok(Some(data)) if Instant::now() < job.request.until && g.valid(w, true) => data,
            Err(TryRecvError::Empty) if Instant::now() < job.request.until => {
                g.job = Some(job);
                ctx.request_repaint_after(Duration::from_millis(40));
                return;
            }
            _ => return answer(job.request, job.base, Err(DENIED)),
        };
        if job.request.command["channel"] == SCAN {
            g.tracks.clear();
            if g.stream {
                g.tracks
                    .extend(data.as_array().into_iter().flatten().filter_map(|row| {
                        Some((
                            row["streamUrl"].as_str()?.into(),
                            row["id"].as_str()?.into(),
                        ))
                    }));
            }
        }
        let result = chunks.begin(data, g.revoked.clone()).map(|packet| {
            job.base["result"] = packet;
            job.base
        });
        let _ = job.request.reply.try_send(result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::fs;

    const PLUGIN: &str = "com.example.player";
    fn placement(plugin: &str, contribution: &str) -> Value {
        json!({"id":"test-1","pluginId":plugin,"contributionId":contribution,
            "position":{"x":0,"y":0},"size":{"width":460,"height":300}})
    }
    fn command(channel: &str, args: Value) -> Value {
        json!({"action":"resource","channel":channel,"args":args,"peer":"test-peer","grant":7})
    }
    fn approved(w: &Workspace) -> Grant {
        let row = &w.prefs["pluginCanvas"][0];
        let profile = Access::candidate(&w.plugins[0], row).unwrap();
        Grant::new(profile, w, Instant::now() + Duration::from_secs(300)).unwrap()
    }
    struct Rig {
        home: tempfile::TempDir,
        w: Workspace,
        host: Host,
        music: String,
        album: String,
        files: String,
    }
    impl Rig {
        fn new() -> Self {
            let home = tempfile::tempdir().unwrap();
            let root = home.path();
            let mut w = Workspace::default();
            let mut pack = data::fixture(&root.join("package"));
            for dir in ["Music/Album", "Other", "Selected"] {
                fs::create_dir_all(root.join(dir)).unwrap();
            }
            fs::write(root.join("Music/Album/track.mp3"), [0, 1, 2, 3, 4, 5]).unwrap();
            fs::write(root.join("Music/notes.txt"), "ignored").unwrap();
            fs::write(root.join("Music/.hidden.mp3"), "ignored").unwrap();
            fs::write(
                root.join("Music/favorites.m3u8"),
                "#EXTM3U\nAlbum/track.mp3\n",
            )
            .unwrap();
            fs::write(root.join("Music/unrelated.json"), r#"{"secret":true}"#).unwrap();
            fs::write(root.join("Other/not-shared.mp3"), "never").unwrap();
            fs::write(root.join("Selected/note.txt"), "not a guest message").unwrap();
            fs::write(root.join("Selected/.env"), "hidden").unwrap();
            let music = data::example_library(&mut pack, &root.join("Music"), true);
            let album = data::example_library(&mut pack, &root.join("Other"), true);
            let files = data::example_library(&mut pack, &root.join("Selected"), false);
            w.plugins.push(pack);
            w.prefs["pluginCanvas"] = json!([placement(PLUGIN, "player")]);
            let host = Host {
                selected: Some(approved(&w)),
                ..Default::default()
            };
            Self {
                home,
                w,
                host,
                music,
                album,
                files,
            }
        }
        fn grant(&self) -> &Grant {
            self.host.selected.as_ref().unwrap()
        }
        fn select(&mut self) -> String {
            let g = self.host.selected.as_mut().unwrap();
            assert!(g.select(&self.w, true, Some(&self.music)));
            g.media.as_ref().unwrap().alias.clone()
        }
        fn rpc(&mut self, cmd: Value) -> Result<Value, String> {
            let (tx, rx) = mpsc::sync_channel(1);
            let ctx = Context::default();
            let chunks = resources::Chunks::default();
            let until = Instant::now() + Duration::from_secs(3);
            self.host.request(
                &self.w,
                &ctx,
                lan::Request {
                    command: cmd,
                    reply: tx,
                    until,
                },
                json!({}),
            );
            loop {
                self.host.tick(&self.w, &ctx, &chunks, true);
                if let Ok(answer) = rx.try_recv() {
                    return answer.map(|mut result| result["result"]["value"].take());
                }
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(7));
            }
        }
        fn write(&self, channel: &str, args: Value) -> Value {
            let mut cmd = command(channel, args);
            cmd["duoDataScope"] = json!(self.grant().scope);
            cmd["duoDecisionId"] = json!(crate::pairing::id(16).unwrap());
            cmd
        }
        fn settle(&mut self, id: &str, reviewed: bool, accept: bool) -> bool {
            let grant = self.host.selected.as_mut().unwrap();
            if let Some(p) = &mut grant.pending {
                p.reviewed = reviewed;
            }
            grant.decide(&self.w, id, accept)
        }
    }
    #[test]
    fn guest_storage_is_isolated_empty_and_each_mutation_is_approved_once() {
        let mut r = Rig::new();
        let get = command(GET, json!([PLUGIN, "note"]));
        assert!(r.rpc(get.clone()).is_err());
        let g = r.host.selected.as_mut().unwrap();
        assert!(g.store(Some("note")));
        assert_eq!(r.rpc(get.clone()).unwrap(), Value::Null);
        for key in [
            "token",
            "secret",
            "session_cookie",
            "password",
            "__proto__",
            "../note",
            "draft",
        ] {
            assert!(!data::key(key));
        }
        let args = json!([PLUGIN,"note",{"text":"Тест 你好"}]);
        assert_eq!(r.rpc(command(SET, args.clone())).unwrap_err(), LEGACY);
        for bad in [
            json!([PLUGIN,"other",{"text":"not allowed"}]),
            json!([PLUGIN,"note",{"text":"ok","token":"no"}]),
            json!([PLUGIN, "note", "x".repeat(2001)]),
        ] {
            let cmd = r.write(SET, bad);
            assert!(r.rpc(cmd).is_err())
        }
        for (reviewed, accept) in [(false, true), (true, false), (true, true)] {
            let cmd = r.write(SET, args.clone());
            let id = cmd["duoDecisionId"].as_str().unwrap().to_owned();
            assert_eq!(r.rpc(cmd.clone()).unwrap(), json!({"pending":id}));
            assert_eq!(r.rpc(get.clone()).unwrap(), Value::Null);
            assert!(r.rpc(cmd.clone()).is_err());
            assert_eq!(r.settle(&id, reviewed, accept), reviewed && accept);
            assert!(!r.settle(&id, true, true));
            assert!(r.rpc(cmd).is_err());
        }
        assert_eq!(r.rpc(get.clone()).unwrap(), args[2]);
        assert_eq!(r.grant().event["value"], args[2]);
        let mut wrong = get.clone();
        wrong["peer"] = json!("other");
        assert!(r.rpc(wrong).is_err());
        r.host.revoke();
        assert!(r.rpc(get.clone()).is_err());
        let mut fresh = approved(&r.w);
        fresh.store(Some("note"));
        r.host.selected = Some(fresh);
        assert_eq!(r.rpc(get).unwrap(), Value::Null);
    }

    #[test]
    fn scan_and_playback_use_aliases_only_for_the_explicit_library_and_return_bounded_bytes() {
        let mut r = Rig::new();
        assert_eq!(r.rpc(command(LIB, json!([PLUGIN]))).unwrap(), json!([]));
        let library = r.select();
        let listed = r.rpc(command(LIB, json!([PLUGIN]))).unwrap();
        assert_eq!(listed, json!([{"id":library,"name":"Music"}]));
        assert!(!listed.to_string().contains(&r.music));
        assert!(!listed.to_string().contains(r.home.path().to_str().unwrap()));
        for id in [&r.music.clone(), &r.album.clone()] {
            assert!(r.rpc(command(SCAN, json!([PLUGIN, id]))).is_err());
        }
        let scan = command(SCAN, json!([PLUGIN, library]));
        let redacted = r.rpc(scan.clone()).unwrap();
        assert_eq!(redacted[0]["streamUrl"], "");
        assert_eq!(redacted.as_array().unwrap().len(), 1);
        r.host.selected.as_mut().unwrap().stream = true;
        let url = format!("canvastty-media://{PLUGIN}/{library}/Album/track.mp3");
        let request = command("protocol", json!([url, "bytes=1-3"]));
        assert!(r.rpc(request.clone()).is_err());
        let tracks = r.rpc(scan).unwrap();
        assert_eq!(tracks[0]["name"], "track");
        assert_eq!(tracks[0]["mimeType"], "audio/mpeg");
        assert_eq!(tracks[0]["relativePath"], "Album/track.mp3");
        assert_eq!(tracks[0]["size"], 6);
        assert_eq!(tracks[0]["streamUrl"], url);
        let bytes = r.rpc(request.clone()).unwrap();
        assert_eq!(bytes["status"], 206);
        assert_eq!(bytes["headers"]["content-range"], "bytes 1-3/6");
        assert_eq!(
            STANDARD.decode(bytes["body"].as_str().unwrap()).unwrap(),
            [1, 2, 3]
        );
        let mut player = media::Player::default();
        assert!(player.plugin(&tracks[0], PLUGIN, &library).is_ok());
        assert!(player.plugin(&tracks[0], PLUGIN, "different").is_err());
        assert!(r.rpc(command("protocol", json!([url, null]))).is_err());
        assert!(
            r.rpc(command("protocol", json!([url, "bytes=10-1"])))
                .is_err()
        );
        data::revoke_fixture(&mut r.w.plugins[0]);
        assert!(r.rpc(request).is_err());
        assert!(r.host.selected.is_none());
    }

    #[test]
    fn playlist_documents_are_relative_to_one_library_and_create_never_replaces_a_file() {
        let mut r = Rig::new();
        let library = r.select();
        let list = r.rpc(command(LIST, json!([PLUGIN, library]))).unwrap();
        assert_eq!(list[0]["id"], "favorites.m3u8");
        assert_eq!(
            r.rpc(command(READ, json!([PLUGIN, library, list[0]["id"]])))
                .unwrap(),
            "#EXTM3U\nAlbum/track.mp3\n"
        );
        let base = r.home.path().join("Music");
        fs::write(base.join("outside.m3u8"), "/home/test/track.mp3").unwrap();
        for path in ["unrelated.json", "outside.m3u8", "../Other/private.m3u8"] {
            assert!(
                r.rpc(command(READ, json!([PLUGIN, library, path])))
                    .is_err()
            );
        }
        let contents = "#EXTM3U\nAlbum/song.flac\n";
        fs::write(base.join("Album/song.flac"), [0; 32]).unwrap();
        let args = json!([PLUGIN, library, "road-trip.m3u8", contents]);
        assert!(r.rpc(r.write(WRITE, args.clone())).is_err());
        r.host.selected.as_mut().unwrap().write = true;
        for (name, body) in [
            ("../out.m3u8", contents),
            ("test.json", contents),
            ("test.m3u8", "https://elsewhere.invalid/audio.mp3"),
            ("test.m3u8", "../Other/not-shared.mp3"),
            ("test.m3u8", "file:///tmp/local.wav"),
        ] {
            let cmd = r.write(WRITE, json!([PLUGIN, library, name, body]));
            assert!(r.rpc(cmd).is_err());
        }
        let cmd = r.write(WRITE, args.clone());
        let id = r.rpc(cmd).unwrap()["pending"].as_str().unwrap().to_owned();
        let target = base.join("Playlists/road-trip.m3u8");
        assert!(!target.exists());
        assert!(r.settle(&id, true, true));
        assert_eq!(fs::read_to_string(&target).unwrap(), contents);
        assert_eq!(
            r.grant().decision["value"]["relativePath"],
            "Playlists/road-trip.m3u8"
        );
        let next = r.write(
            WRITE,
            json!([PLUGIN, library, "road-trip.m3u8", "Album/track.mp3"]),
        );
        let id = r.rpc(next).unwrap()["pending"].as_str().unwrap().to_owned();
        assert!(!r.settle(&id, true, true));
        assert_eq!(fs::read_to_string(&target).unwrap(), contents);
    }

    #[test]
    fn revoking_the_grant_or_changing_the_placement_or_package_cancels_a_pending_write() {
        for change in ["expiry", "revision", "placement", "root", "permission"] {
            let mut r = Rig::new();
            let lib = r.select();
            r.host.selected.as_mut().unwrap().write = true;
            let cmd = r.write(WRITE, json!([PLUGIN, lib, "test.m3u", "Album/track.mp3"]));
            let id = r.rpc(cmd).unwrap()["pending"].as_str().unwrap().to_owned();
            match change {
                "expiry" => {
                    r.host
                        .selected
                        .as_mut()
                        .unwrap()
                        .pending
                        .as_mut()
                        .unwrap()
                        .until = Instant::now()
                }
                "revision" => fs::write(r.home.path().join("package/app.html"), "changed").unwrap(),
                "placement" => r.w.prefs["pluginCanvas"] = json!([]),
                "permission" => data::revoke_fixture(&mut r.w.plugins[0]),
                "root" => {
                    let old = r.home.path().join("Music");
                    fs::rename(&old, r.home.path().join("Previous")).unwrap();
                    fs::create_dir_all(old.join("Album")).unwrap();
                    fs::write(old.join("Album/track.mp3"), "different").unwrap();
                }
                _ => unreachable!(),
            }
            assert!(!r.settle(&id, true, true), "{change}");
            assert!(!r.home.path().join("Music/Playlists").exists(), "{change}");
        }
    }

    #[test]
    fn files_rpc_projects_only_metadata_and_never_exposes_launch_or_secret_routes() {
        let mut r = Rig::new();
        let g = r.host.selected.as_mut().unwrap();
        assert!(g.select(&r.w, false, Some(&r.files)));
        let alias = g.files.as_ref().unwrap().alias.clone();
        let folders = r
            .rpc(command(FILES, json!([PLUGIN, "files.roots", {}])))
            .unwrap();
        assert_eq!(folders, json!([{"id":alias,"name":"Selected"}]));
        let rows = r
            .rpc(command(
                FILES,
                json!([PLUGIN,"files.list",{"rootId":alias,"showHidden":true}]),
            ))
            .unwrap();
        assert_eq!(rows["entries"].as_array().unwrap().len(), 1);
        assert_eq!(rows["entries"][0]["name"], "note.txt");
        assert!(rows["entries"][0].get("dragToken").is_none());
        assert!(rows["entries"][0]["streamUrl"].is_null());
        assert!(!rows.to_string().contains("not a guest message"));
        for method in [
            "files.readText",
            "files.pickFolder",
            "files.reveal",
            "files.revoke",
            "files.drop",
            "secrets.get",
            "launcher.open",
        ] {
            assert!(
                r.rpc(command(
                    FILES,
                    json!([PLUGIN,method,{"rootId":alias,"relativePath":"note.txt"}])
                ))
                .is_err()
            )
        }
        for method in [
            "plugins:service-request",
            "plugins:secrets-get",
            "plugins:file-drop-text",
            "plugins:media-pick-library",
        ] {
            assert!(!handles(method));
            assert!(r.rpc(command(method, json!([PLUGIN]))).is_err());
        }
    }

    #[test]
    fn plugin_browser_needs_current_plugin_and_site_permissions_and_never_opens_a_personal_tab() {
        let Rig {
            home, mut w, host, ..
        } = Rig::new();
        let card = w.add(crate::BROWSER, &Context::default()).unwrap();
        let site = "https://demo.invalid";
        w.cards[0].browser.restore(&[format!("{site}/private")]);
        let original = w.cards[0].browser.saved();
        let mut resources = resources::Exports::default();
        resources.plugins = true;
        resources.data = host;
        resources.sites.push(site.into());
        let go = command(BROWSE, json!([PLUGIN, format!("{site}/shared")]));
        assert!(resources.navigate(&mut w, &go, true).is_err());
        resources.navigation =
            crate::browser::duo::Permit::new(card, site, Instant::now() + Duration::from_secs(90));
        assert!(resources.navigate(&mut w, &go, true).is_err());
        resources.data.selected.as_mut().unwrap().browse = true;
        assert!(resources.navigate(&mut w, &go, false).is_err());
        assert!(resources.navigate(&mut w, &go, true).unwrap().is_null());
        assert_eq!(w.cards[0].browser.saved(), original);
        for cmd in [
            command(BROWSE, json!(["other", "/"])),
            command(BROWSE, json!([PLUGIN, "https://elsewhere.invalid/private"])),
            command(BROWSE, json!([PLUGIN, "file:///local"])),
            command(BROWSE, json!([PLUGIN, "/", "extra"])),
            json!({"action":"resource","channel":BROWSE,"args":go["args"],"peer":"different"}),
            json!({"action":"resource","channel":BROWSE,"args":go["args"],"peer":"test-peer","duoDataScope":"expired"}),
        ] {
            assert!(resources.navigate(&mut w, &cmd, true).is_err());
        }
        fs::write(home.path().join("package/app.html"), "other version").unwrap();
        assert!(resources.navigate(&mut w, &go, true).is_err());
        assert_eq!(w.cards[0].browser.saved(), original);
    }
    #[test]
    fn playlist_formats_allow_only_bounded_relative_audio_references() {
        let p = "Album/track.mp3";
        let mut rig = Rig::new();
        let alias = rig.select();
        rig.host.selected.as_mut().unwrap().write = true;
        for file in ["list.m3u", "list.m3u8", "list.pls", "list.json"] {
            let content = data::append_track(file, "", p).unwrap();
            assert_eq!(data::references(file, &content).unwrap(), [p]);
            let request = rig.write(WRITE, json!([PLUGIN, alias, file, content]));
            let id = rig.rpc(request).unwrap()["pending"]
                .as_str()
                .unwrap()
                .to_owned();
            assert!(rig.settle(&id, true, true));
            let reply = rig
                .rpc(command(
                    READ,
                    json!([PLUGIN, alias, format!("Playlists/{file}")]),
                ))
                .unwrap();
            assert_eq!(reply, content);
        }
        for (name, content) in [
            ("p.m3u", "https://invalid.example/song.mp3"),
            ("p.m3u", "file:///tmp/a.wav"),
            ("p.m3u8", "#EXT-X-KEY:example"),
            ("p.pls", "[playlist]\nFile1=../other.mp3\nNumberOfEntries=1"),
            ("p.pls", "[playlist]\nFile1=track.mp3\nNumberOfEntries=2"),
            ("p.json", r#"{"token":"example"}"#),
            ("p.json", r#"["/home/user/song.mp3"]"#),
            ("p.json", r#"["Album/other.txt"]"#),
        ] {
            assert!(data::references(name, content).is_none());
        }
        assert!(data::references("p.m3u", &"track.mp3\n".repeat(129)).is_none());
        assert!(!data::part("file\u{202e}mp3"));
    }

    #[test]
    fn enter_alone_does_not_accept_a_guest_write_and_a_timed_out_prompt_cannot_be_approved() {
        let mut r = Rig::new();
        r.host.selected.as_mut().unwrap().store(Some("note"));
        let cmd = r.write(SET, json!([PLUGIN,"note",{"text":"guest text"}]));
        let ticket = r.rpc(cmd).unwrap()["pending"].as_str().unwrap().to_owned();
        let ctx = Context::default();
        for pressed in [true, false] {
            let mut raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(860., 510.))),
                ..Default::default()
            };
            raw.events.push(eframe::egui::Event::Key {
                key: Key::Enter,
                physical_key: Some(Key::Enter),
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
            let _ = ctx.run(raw, |ctx| {
                r.host.confirm(ctx, &r.w);
            });
            assert_eq!(
                r.grant().storage.as_ref().unwrap().read().unwrap(),
                Value::Null
            );
        }
        let active = r.host.selected.as_mut().unwrap();
        active.pending.as_mut().unwrap().until = Instant::now();
        r.host.tick(&r.w, &ctx, &resources::Chunks::default(), true);
        assert_eq!(r.grant().decision["status"], "declined");
        assert!(!r.settle(&ticket, true, true));
        assert_eq!(
            r.grant().storage.as_ref().unwrap().read().unwrap(),
            Value::Null
        );
    }

    #[test]
    fn expired_access_denies_a_new_request_a_pending_job_and_an_older_chunk() {
        let mut rig = Rig::new();
        let id = rig.select();
        let chunks = resources::Chunks::default();
        let grant = rig.host.selected.as_mut().unwrap();
        let grant_token = grant.revoked.clone();
        let start = chunks
            .begin(json!("z".repeat(520000)), grant_token.clone())
            .unwrap();
        let (tx, rx) = mpsc::sync_channel(1);
        let (answer, done) = mpsc::sync_channel(1);
        let request = lan::Request {
            command: command(SCAN, json!([PLUGIN, id])),
            reply: answer,
            until: Instant::now() + Duration::from_secs(1),
        };
        grant.job = Some(Job {
            request,
            base: json!({}),
            rx,
        });
        tx.send(Some(json!([{"id":"not delivered"}]))).unwrap();
        grant.until = Instant::now();
        rig.host.tick(&rig.w, &Context::default(), &chunks, true);
        assert!(done.try_recv().unwrap().is_err());
        assert!(grant_token.load(Ordering::Acquire));
        assert!(
            chunks
                .next(&json!([start["chunk"], 512000]), false)
                .is_err()
        );
        assert!(rig.rpc(command(SCAN, json!([PLUGIN, id]))).is_err());
    }
}
