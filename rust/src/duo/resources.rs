//! One resource cache per Duo workspace. Only a live source grant may serve another page.
use super::*;
use crate::files::shared::DENIED;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

const CHUNK: usize = 512_000;
const MAX: usize = 32 * 1024 * 1024;
struct Entry {
    text: String,
    bytes: usize,
    offset: usize,
    total: usize,
    at: Instant,
    revoked: Arc<AtomicBool>,
}
impl Entry {
    fn live(&self) -> bool {
        !self.revoked.load(Ordering::Acquire) && self.at.elapsed() < Duration::from_secs(180)
    }
    fn piece(&mut self, id: &str) -> Value {
        let end = self
            .text
            .floor_char_boundary((self.bytes + CHUNK).min(self.text.len()));
        let data = &self.text[self.bytes..end];
        let offset = self.offset;
        self.offset += data.encode_utf16().count();
        self.bytes = end;
        self.at = Instant::now();
        json!({"chunk":id,"offset":offset,"total":self.total,"data":data})
    }
}

#[derive(Default, Clone)]
pub(super) struct Chunks(Arc<Mutex<HashMap<String, Entry>>>);
impl Chunks {
    pub(super) fn expire(&self) {
        if let Ok(mut rows) = self.0.lock() {
            rows.retain(|_, entry| entry.live());
        }
    }
    pub(super) fn begin(&self, value: Value, revoked: Arc<AtomicBool>) -> Result<Value, String> {
        if revoked.load(Ordering::Acquire) {
            return Err(DENIED.into());
        }
        let text = serde_json::to_string(&value).map_err(|_| DENIED)?;
        if text.len() <= CHUNK {
            return Ok(json!({"value":value}));
        }
        if text.len() > MAX {
            return Err("Canvas resource is too large".into());
        }
        let mut rows = self.0.lock().map_err(|_| DENIED)?;
        rows.retain(|_, entry| entry.live());
        if rows.len() >= 8 || rows.values().map(|e| e.text.len()).sum::<usize>() + text.len() > MAX
        {
            return Err("Too many active shared resource transfers".into());
        }
        let id = crate::pairing::id(16)?;
        let mut entry = Entry {
            total: text.encode_utf16().count(),
            text,
            bytes: 0,
            offset: 0,
            at: Instant::now(),
            revoked,
        };
        let first = entry.piece(&id);
        if !entry.live() {
            return Err(DENIED.into());
        }
        rows.insert(id, entry);
        Ok(first)
    }
    pub(super) fn next(&self, args: &Value, abandon: bool) -> Result<Value, String> {
        let id = args[0].as_str().ok_or(DENIED)?;
        let mut rows = self.0.lock().map_err(|_| DENIED)?;
        if abandon {
            rows.remove(id);
            return Ok(json!({"value":null}));
        }
        rows.retain(|_, entry| entry.live());
        let entry = rows.get_mut(id).ok_or(DENIED)?;
        if args[1] != entry.offset {
            return Err("Invalid Canvas resource offset".into());
        }
        let piece = entry.piece(id);
        if entry.offset == entry.total {
            rows.remove(id);
        }
        Ok(piece)
    }
}

#[test]
fn resource_pages_are_utf16_bounded_single_session_and_revocable() {
    let chunks = Chunks::default();
    let revoked = Arc::new(AtomicBool::new(false));
    let body = json!({"text":"a😀б".repeat(150_000)});
    let mut packet = json!({"result":chunks.begin(body.clone(),revoked.clone()).unwrap()});
    let first = packet["result"]["chunk"].clone();
    assert!(Chunks::default().next(&json!([first, 0]), false).is_err());
    assert!(chunks.next(&json!([first, 7]), false).is_err());
    pages::receive(&mut packet, &revoked, &mut |q| {
        Ok(json!({"result":chunks.next(&q["args"],false).unwrap()}))
    })
    .unwrap();
    assert_eq!(packet["result"]["value"], body);
    assert!(chunks.0.lock().unwrap().is_empty());
    let one = chunks.begin(body.clone(), revoked.clone()).unwrap();
    let two = chunks.begin(body, revoked.clone()).unwrap();
    chunks.next(&json!([one["chunk"]]), true).unwrap();
    assert_eq!(chunks.0.lock().unwrap().len(), 1);
    revoked.store(true, Ordering::Release);
    assert!(
        chunks
            .next(
                &json!([
                    two["chunk"],
                    two["data"].as_str().unwrap().encode_utf16().count()
                ]),
                false
            )
            .is_err()
    );
    assert!(chunks.0.lock().unwrap().is_empty());
}

fn modified(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|delta| delta.as_millis() as u64)
        .unwrap_or_default()
}

pub(super) fn protocol(
    root: &std::path::Path,
    relative: &str,
    range: &Value,
    revision: Option<u64>,
) -> Result<Value, &'static str> {
    let (path, file) = crate::files::shared::verified(root, relative)?;
    protocol_file(&path, file, range, revision)
}
fn protocol_file(
    path: &std::path::Path,
    mut file: std::fs::File,
    range: &Value,
    revision: Option<u64>,
) -> Result<Value, &'static str> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::io::{Read, Seek, SeekFrom};
    let mime = crate::material::mime(path);
    let media = mime.starts_with("video/") || mime.starts_with("audio/");
    let preview = matches!(
        mime,
        "application/pdf"
            | "image/png"
            | "image/jpeg"
            | "image/webp"
            | "image/gif"
            | "image/bmp"
            | "image/avif"
            | "image/svg+xml"
    );
    if !media && !(revision.is_some() && preview) {
        return Err(DENIED);
    }
    let meta = file.metadata().map_err(|_| DENIED)?;
    if revision.is_some_and(|r| r != modified(&meta)) {
        return Err(DENIED);
    }
    let size = meta.len();
    let mut headers = json!({"content-type":mime,"accept-ranges":"bytes","x-content-type-options":"nosniff",
        "content-security-policy":"default-src 'none'; sandbox"});
    let (status, n) = if range.is_null() {
        if size > 24 * 1024 * 1024 - 4096 {
            return Err("Shared asset is too large. Request a byte range.");
        }
        (200, size)
    } else {
        let (start, end) = range
            .as_str()
            .and_then(|s| s.strip_prefix("bytes="))
            .and_then(|s| s.split_once('-'))
            .ok_or(DENIED)?;
        let number = |s: &str| {
            s.bytes()
                .all(|c| c.is_ascii_digit())
                .then(|| s.parse::<u64>().ok())
                .flatten()
                .ok_or(DENIED)
        };
        let (start, end) = if start.is_empty() {
            (size.saturating_sub(number(end)?), "")
        } else {
            (number(start)?, end)
        };
        if start >= size {
            headers["content-range"] = json!(format!("bytes */{size}"));
            return Ok(json!({"status":416,"headers":headers,"body":""}));
        }
        let end = if end.is_empty() {
            size - 1
        } else {
            number(end)?.min(size - 1)
        }
        .min(start.saturating_add(127_999));
        if end < start {
            return Err(DENIED);
        }
        headers["content-range"] = json!(format!("bytes {start}-{end}/{size}"));
        file.seek(SeekFrom::Start(start)).map_err(|_| DENIED)?;
        (206, end - start + 1)
    };
    let mut data = vec![0; n as usize];
    file.read_exact(&mut data).map_err(|_| DENIED)?;
    let after = file.metadata().map_err(|_| DENIED)?;
    if after.len() != size || after.modified().ok() != meta.modified().ok() {
        return Err(DENIED);
    }
    headers["content-length"] = json!(n.to_string());
    Ok(json!({"status":status,"headers":headers,"body":STANDARD.encode(data)}))
}

#[derive(Default)]
pub(super) struct Exports {
    pub avatar: avatar::Host,
    pub background: Option<&'static str>,
    pub files: bool,
    pub geometry: bool,
    pub material_control: bool,
    pub pins: HashMap<String, Vec<materials::Pin>>,
    pub annotate: bool,
    pub remarks: crate::material::duo_remarks::Session,
    pub plugins: bool,
    pub sites: Vec<String>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub screen: surface::Host,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub navigation: Option<crate::browser::duo::Permit>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub service: service::host::Host,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub data: plugin_data::Host,
    pub guest: Vec<Value>,
    revoked: Arc<AtomicBool>,
    source_stamp: Option<u64>,
}
impl Drop for Exports {
    fn drop(&mut self) {
        self.revoked.store(true, Ordering::Release);
    }
}

pub(super) fn empty() -> Value {
    json!({"fileCards":[],"pluginCanvas":[],"browserCanvas":null,
        "materials":{"revision":0,"materials":[],"remarks":[],"handoffs":[],"storage":{"usedBytes":0,"limitBytes":0}},
        "plugins":[],"browser":{"tabs":[],"activeTabId":null,"visible":false,"agents":[],"downloads":[],"pendingDialog":null}})
}

fn geometry(c: &crate::Card) -> Value {
    json!({"position":{"x":c.xy[0],"y":c.xy[1]},"size":{"width":c.wh[0],"height":c.wh[1]}})
}

impl Exports {
    pub(super) fn move_cards(
        &mut self,
        w: &mut Workspace,
        folders: &folders::Folders,
        command: &Value,
        until: Instant,
    ) -> Result<(), String> {
        if !self.files
            || !self.geometry
            || Instant::now() >= until
            || serde_json::to_vec(command).map_or(true, |v| v.len() > 48_000)
        {
            return Err(DENIED.into());
        }
        let scope = self.snapshot(w, folders);
        let files = command["action"] == "document-edit";
        let entries = if files {
            command["ops"].clone()
        } else if command["channel"] == "materials:set-bounds" {
            json!([{"id":command["args"][0],"bounds":command["args"][1]}])
        } else if command["channel"] == "materials:set-bounds-batch" {
            command["args"][0].clone()
        } else {
            return Err(DENIED.into());
        };
        let rows = entries
            .as_array()
            .filter(|rows| (1..=256).contains(&rows.len()))
            .ok_or(DENIED)?;
        let mut changes = std::collections::BTreeMap::new();
        for row in rows {
            let id = row["id"].as_str().ok_or(DENIED)?;
            let allowed = if files {
                &scope["fileCards"]
            } else {
                &scope["materials"]["materials"]
            };
            let current = allowed
                .as_array()
                .and_then(|items| items.iter().find(|item| item["id"] == id))
                .ok_or(DENIED)?;
            let (prefix, rect, min, max) = if files {
                if row["key"] != "fileCards"
                    || !row["before"].is_object()
                    || !row["after"].is_object()
                    || row["fields"].as_array().is_none_or(|fields| {
                        fields.is_empty() || fields.iter().any(|k| k != "position" && k != "size")
                    })
                {
                    return Err(DENIED.into());
                }
                let next = apply(&json!({"fileCards":[current]}), &json!([row]))?;
                (
                    "files-",
                    board::bounds(&next["fileCards"][0]),
                    vec2(480., 360.),
                    vec2(1600., 1200.),
                )
            } else {
                (
                    "material-",
                    board::bounds(&row["bounds"]),
                    vec2(220., 150.),
                    vec2(2400., 1800.),
                )
            };
            let rect = rect.ok_or(DENIED)?;
            let key = id
                .strip_prefix(prefix)
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or(DENIED)?;
            if changes
                .insert(key, (rect.min, rect.size().clamp(min, max)))
                .is_some()
            {
                return Err(DENIED.into());
            }
        }
        if Instant::now() >= until {
            return Err(DENIED.into());
        }
        for card in &mut w.cards {
            if let Some((at, size)) = changes.get(&card.id) {
                card.xy = (*at).into();
                card.wh = (*size).into();
            }
        }
        Ok(())
    }
    pub fn invalidate(&mut self) {
        self.revoked.store(true, Ordering::Release);
        self.revoked = Arc::default();
        self.source_stamp = None;
    }

    pub fn snapshot(&mut self, w: &Workspace, folders: &folders::Folders) -> Value {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut out = empty();
        out["mediaPath"] = self.avatar.snapshot(w);
        if let Some(id) = self.background {
            if w.prefs["canvasBackground"] == id && board::bundled(&w.prefs).is_some() {
                out["canvasBackground"] = json!(id);
                out["canvasBackgroundPaused"] = json!(w.prefs["canvasBackgroundPaused"] == true);
                out["canvasBackgroundFit"] =
                    json!(if w.prefs["canvasBackgroundFit"] == "contain" {
                        "contain"
                    } else {
                        "cover"
                    });
            } else {
                self.background = None;
            }
        }
        if !self.files || !self.annotate {
            self.remarks = Default::default();
        }
        if !self.files || !self.material_control {
            self.pins.clear();
        }
        if self.files {
            let mut sources = DefaultHasher::new();
            let mut cards = Vec::new();
            let mut materials = Vec::new();
            let mut comments = Vec::new();
            let mut authorized = HashMap::new();
            let mut targets = Vec::new();
            let mut revision = 0u64;
            for c in w.cards.iter().filter(|c| c.kind == crate::FILES) {
                if cards.len() + materials.len() >= 256 {
                    break;
                }
                if let Some(material) = &c.material {
                    let Some(shared) = folders.locate(&material.path) else {
                        continue;
                    };
                    let Ok((_, file)) =
                        crate::files::shared::verified(&shared.root, &shared.relative)
                    else {
                        continue;
                    };
                    let Ok(meta) = file.metadata() else { continue };
                    let id = format!("material-{}", c.id);
                    let mut m = material.duo_metadata(&id);
                    if let Some(pins) = self.pins.get_mut(&id) {
                        pins.retain(|p| p.matches(material, &file, &shared.alias));
                        m["versions"] = Value::Array(pins.iter().map(|p| p.row(&meta)).collect());
                        m["versions"].hash(&mut sources);
                    }
                    if self.annotate
                        && !shared.revoked.load(Ordering::Acquire)
                        && let Some(source) = crate::material::duo_remarks::Source::verified(
                            &file,
                            &shared.alias,
                            &material.path,
                        )
                    {
                        source.key().hash(&mut sources);
                        targets.push((material, id.clone(), source.key()));
                        authorized.insert(id, source);
                    }
                    let updated = modified(&meta);
                    revision = revision.max(updated);
                    m["byteSize"] = json!(meta.len());
                    m["liveRevision"] = json!(updated);
                    m["modifiedAt"] = json!(updated);
                    let mut bounds = geometry(c);
                    m["position"] = bounds["position"].take();
                    m["size"] = bounds["size"].take();
                    (c.id, shared.alias, updated, meta.len()).hash(&mut sources);
                    materials.push(m);
                } else if let Some(shared) = folders.locate(&c.dir).filter(|_| c.dir.is_dir()) {
                    let mut row = geometry(c);
                    row["id"] = json!(format!("files-{}", c.id));
                    row["root"] = json!({"rootType":"folder","folderPath":shared.alias});
                    row["folderPath"] = json!(shared.alias);
                    row["label"] = json!(c.dir.file_name().unwrap_or_default().to_string_lossy());
                    let view = serde_json::to_value(&c.files).unwrap_or_default();
                    row["activeFile"] = json!(view["activeFile"].as_str().filter(|path| {
                        !path.contains(['/', '\\'])
                            && crate::files::shared::verified(&c.dir, path).is_ok()
                    }));
                    row["expandedFolders"] = json!([]);
                    cards.push(row);
                }
            }
            self.remarks.bind(authorized);
            self.pins
                .retain(|id, pins| !pins.is_empty() && materials.iter().any(|m| m["id"] == *id));
            for (material, id, key) in targets {
                comments.extend(self.remarks.visible(material, &id, key));
            }
            let stamp = sources.finish();
            if self.source_stamp != Some(stamp) {
                self.invalidate();
                self.source_stamp = Some(stamp);
            }
            out["fileCards"] = Value::Array(cards);
            out["materials"]["revision"] = json!(revision);
            out["materials"]["materials"] = Value::Array(materials);
            out["materials"]["remarks"] = Value::Array(comments);
        }
        if !self.sites.is_empty()
            && let Some(c) = w.cards.iter().find(|c| c.kind == crate::BROWSER)
        {
            let tabs: Vec<_> = c
                .browser
                .duo_sites()
                .into_iter()
                .filter(|s| self.sites.contains(s))
                .enumerate()
                .map(|(i, url)| {
                    json!({"id":format!("site-{i}"),"url":url,"title":url,
                    "loading":false,"canGoBack":false,"canGoForward":false,"documentRevision":0,
                    "status":"ready","favicon":null,"agents":[],"crashState":null})
                })
                .collect();
            if !tabs.is_empty() {
                out["browserCanvas"] = geometry(c);
                out["browser"]["activeTabId"] = tabs[0]["id"].clone();
                out["browser"]["visible"] = json!(true);
                out["browser"]["tabs"] = Value::Array(tabs);
                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                if let Some(permit) = &self.navigation
                    && permit.card() == c.id
                    && self.sites.iter().any(|site| site == permit.origin())
                    && let Some(snapshot) = permit.snapshot(&c.browser)
                {
                    out["browser"] = snapshot;
                }
                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                self.screen.decorate(&mut out["browser"], w, &self.sites);
                #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
                {
                    out["browser"]["duoFrameAvailable"] = json!(false);
                }
            }
        }
        if self.plugins {
            let enabled: Vec<_> = w.plugins.iter().filter_map(|p| p.duo_summary()).collect();
            let mut visible = Vec::new();
            for row in w.prefs["pluginCanvas"]
                .as_array()
                .into_iter()
                .flatten()
                .take(64)
            {
                let Some(rect) = board::bounds(row) else {
                    continue;
                };
                if row["id"].as_str().is_none_or(|id| {
                    id.is_empty()
                        || id.len() > 80
                        || !id
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
                }) || row["contributionId"]
                    .as_str()
                    .is_none_or(|id| !crate::manifest::valid_id(id, 64))
                    || !enabled
                        .iter()
                        .any(|p| p["manifest"]["id"] == row["pluginId"])
                {
                    continue;
                }
                visible.push(json!({"id":row["id"],"pluginId":row["pluginId"],"contributionId":row["contributionId"],
                    "title":row["pluginId"],"position":{"x":rect.left(),"y":rect.top()},
                    "size":{"width":rect.width(),"height":rect.height()}}));
            }
            out["plugins"] = Value::Array(
                enabled
                    .into_iter()
                    .filter(|p| {
                        visible
                            .iter()
                            .any(|row| row["pluginId"] == p["manifest"]["id"])
                    })
                    .collect(),
            );
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            self.service.decorate(&mut visible, w);
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            {
                out["storageEvents"] = self.data.decorate(w, &mut visible);
            }
            out["pluginCanvas"] = Value::Array(visible);
        }
        out
    }

    pub fn handles(channel: &str, args: &Value) -> bool {
        matches!(
            channel,
            "materials:snapshot" | "materials:read-text" | "plugins:list" | "browser:get-state"
        ) || channel == "protocol"
            && args[0]
                .as_str()
                .is_some_and(|s| s.starts_with("canvastty-material:"))
    }

    pub fn handle(
        &mut self,
        w: &Workspace,
        folders: &folders::Folders,
        req: lan::Request,
        mut base: Value,
    ) {
        let scope = self.snapshot(w, folders);
        let channel = req.command["channel"].as_str().unwrap_or_default();
        let args = &req.command["args"];
        let deny = || {
            let _ = req.reply.try_send(Err(DENIED.into()));
        };
        let mut requested = None;
        let mut pinned = None;
        let id = match channel {
            "materials:snapshot" | "browser:get-state" | "plugins:list" => {
                let key = channel.split(':').next().unwrap();
                base["result"] = json!({"value":scope[key]});
                let _ = req.reply.try_send(Ok(base));
                return;
            }
            "materials:read-text" if args[1].is_null() || args[1].is_string() => {
                pinned = args[1].as_str().map(str::to_owned);
                args[0].as_str().map(str::to_owned)
            }
            "protocol" => args[0]
                .as_str()
                .and_then(|s| url::Url::parse(s).ok())
                .filter(|u| {
                    u.scheme() == "canvastty-material"
                        && (u.path() == "/live"
                            || u.path().starts_with("/v/") && u.query().is_none())
                        && u.username().is_empty()
                        && u.password().is_none()
                        && u.port().is_none()
                        && u.fragment().is_none()
                        && u.query().is_none_or(|v| {
                            v.strip_prefix("r=")
                                .is_some_and(|s| s.parse::<u64>().is_ok())
                        })
                })
                .and_then(|u| {
                    pinned = u.path().strip_prefix("/v/").map(str::to_owned);
                    requested = u
                        .query()
                        .and_then(|q| q.strip_prefix("r=")?.parse::<u64>().ok());
                    u.host_str().map(str::to_owned)
                }),
            _ => None,
        };
        let Some(id) = id else { return deny() };
        let Some(row) = scope["materials"]["materials"]
            .as_array()
            .and_then(|rows| rows.iter().find(|m| m["id"] == id))
        else {
            return deny();
        };
        let revision = row["liveRevision"].as_u64();
        if requested.is_some() && revision != requested {
            return deny();
        }
        let text = channel == "materials:read-text";
        if text && row["kind"] != "text" {
            return deny();
        }
        let Some(shared) = w
            .cards
            .iter()
            .find(|c| c.kind == crate::FILES && id == format!("material-{}", c.id))
            .and_then(|c| c.material.as_ref())
            .and_then(|m| folders.locate(&m.path))
        else {
            return deny();
        };
        let snapshot = if let Some(version) = pinned {
            let Some(file) = self
                .pins
                .get(&id)
                .and_then(|pins| pins.iter().find_map(|p| p.open(&version)))
            else {
                return deny();
            };
            Some(file)
        } else {
            None
        };
        let revoked = self.revoked.clone();
        let chunks = folders.chunks.clone();
        let range = args[1].clone();
        std::thread::spawn(move || {
            let data = if let Some(file) = snapshot {
                let path = shared.root.join(&shared.relative);
                if text {
                    material_reader(&path, file)
                } else {
                    file.metadata()
                        .map_err(|_| DENIED)
                        .and_then(|m| protocol_file(&path, file, &range, Some(modified(&m))))
                }
            } else if text {
                material_text(&shared.root, &shared.relative)
            } else {
                protocol(&shared.root, &shared.relative, &range, revision)
            };
            let result = data.map_err(str::to_owned).and_then(|value| {
                let out = chunks.begin(value, revoked.clone())?;
                if req.until <= Instant::now()
                    || revoked.load(Ordering::Acquire)
                    || shared.revoked.load(Ordering::Acquire)
                {
                    return Err(DENIED.into());
                }
                base["result"] = out;
                Ok(base)
            });
            let _ = req.reply.try_send(result);
        });
    }
}

fn material_text(root: &std::path::Path, relative: &str) -> Result<Value, &'static str> {
    let (path, file) = crate::files::shared::verified(root, relative)?;
    material_reader(&path, file)
}
fn material_reader(path: &std::path::Path, file: std::fs::File) -> Result<Value, &'static str> {
    let size = file.metadata().map_err(|_| DENIED)?.len();
    let text = crate::material_text::Text::from_file(path, file).map_err(|_| DENIED)?;
    Ok(
        json!({"ok":true,"content":{"text":text.body,"byteSize":size,"hash":hex::encode(text.hash),
        "bom":text.bom,"eol":if text.crlf{"crlf"}else{"lf"},"editable":false,"readOnlyReason":"file"}}),
    )
}

impl Exports {
    pub(super) fn controls(
        &mut self,
        ui: &mut Ui,
        w: &Workspace,
        has_roots: bool,
        l: usize,
        accent: Color32,
    ) -> bool {
        let mut changed = false;
        if let Some((id, _)) = board::bundled(&w.prefs) {
            let mut selected = self.background == Some(id);
            if crate::controls::check(
                ui,
                &mut selected,
                [
                    "Показать встроенные обои холста",
                    "Show bundled canvas wallpaper",
                ][l],
                accent,
            ) {
                self.background = selected.then_some(id);
                changed = true;
            }
        } else {
            changed |= self.background.take().is_some();
        }
        if has_roots {
            changed |= crate::controls::check(
                ui,
                &mut self.files,
                [
                    "Показать карточки файлов и материалы из выбранных папок",
                    "Show file cards and materials from selected folders",
                ][l],
                accent,
            );
        } else {
            changed |= std::mem::take(&mut self.files);
        }
        if self.files {
            changed |= crate::controls::check(
                ui,
                &mut self.material_control,
                [
                    "Разрешить добавлять материалы, закреплять версии и убирать карточки вместе с их версиями и замечаниями",
                    "Allow adding materials, pinning versions and removing cards with their versions and remarks",
                ][l],
                accent,
            );
            changed |= crate::controls::check(
                ui,
                &mut self.annotate,
                [
                    "Разрешить гостю оставлять и изменять свои замечания",
                    "Allow guests to leave and edit their own remarks",
                ][l],
                accent,
            );
            changed |= crate::controls::check(
                ui,
                &mut self.geometry,
                [
                    "Разрешить перемещение и изменение размера при управлении",
                    "Allow moving and resizing during control",
                ][l],
                accent,
            );
        } else {
            changed |= std::mem::take(&mut self.geometry);
            changed |= std::mem::take(&mut self.material_control);
            changed |= std::mem::take(&mut self.annotate);
        }
        if self.plugins
            || w.prefs["pluginCanvas"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        {
            changed |= crate::controls::check(
                ui,
                &mut self.plugins,
                [
                    "Показать имена и расположение плагинов",
                    "Show plugin names and positions",
                ][l],
                accent,
            );
        }
        let sites = w
            .cards
            .iter()
            .find(|c| c.kind == crate::BROWSER)
            .map(|c| c.browser.duo_sites())
            .unwrap_or_default();
        let before = self.sites.len();
        self.sites.retain(|s| sites.contains(s));
        changed |= before != self.sites.len();
        if !sites.is_empty() {
            ui.weak(
                [
                    "Сайты браузера. Гость увидит только отмеченные домены.",
                    "Browser sites. The guest will only see selected domains.",
                ][l],
            );
            for site in sites {
                let mut flag = self.sites.contains(&site);
                if crate::controls::check(ui, &mut flag, &site, accent) {
                    if flag {
                        self.sites.push(site);
                    } else {
                        self.sites.retain(|s| s != &site)
                    }
                    changed = true;
                }
            }
        }
        if changed {
            self.invalidate()
        }
        changed
    }

    pub(super) fn receive(&mut self, doc: &Value) {
        self.guest.clear();
        let settings = &doc["settings"];
        let mut push = |row: &Value, kind: &str, title: &str, path: Option<&str>| {
            let Some(rect) = board::bounds(row) else {
                return;
            };
            let id = row["id"].as_str().unwrap_or("browser");
            if id.is_empty()
                || id.len() > 160
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
            {
                return;
            }
            let label: String = title
                .chars()
                .filter(|c| !c.is_control())
                .take(160)
                .collect();
            self.guest.push(json!({"kind":kind,"id":id,"label":label,
                "activeFile":row["activeFile"].as_str().filter(|s|s.len()<=1024 && !s.contains(['/', '\\',':']) && !s.starts_with('.') && crate::files::safe_name(s)),
                "path":path.filter(|s|s.len()<=4096&&!s.chars().any(char::is_control)),
                "position":{"x":rect.left(),"y":rect.top()},"size":{"width":rect.width(),"height":rect.height()}}));
        };
        for item in settings["fileCards"]
            .as_array()
            .into_iter()
            .flatten()
            .take(128)
        {
            if item["root"]["rootType"] == "folder" {
                push(
                    item,
                    "folder",
                    item["label"].as_str().unwrap_or("Files"),
                    item["folderPath"]
                        .as_str()
                        .or_else(|| item["root"]["folderPath"].as_str()),
                );
            }
        }
        for item in doc["materials"]["materials"]
            .as_array()
            .into_iter()
            .flatten()
            .take(256)
        {
            let kind = match item["kind"].as_str() {
                Some("text") => "text",
                Some("image") => "image",
                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                Some("audio" | "video") => "media",
                _ => "material",
            };
            push(
                item,
                kind,
                item["name"].as_str().unwrap_or("Material"),
                None,
            );
        }
        for item in settings["pluginCanvas"]
            .as_array()
            .into_iter()
            .flatten()
            .take(64)
        {
            push(
                item,
                "plugin",
                item["title"].as_str().unwrap_or("Plugin"),
                None,
            );
        }
        let mut sites = doc["browser"]["tabs"]
            .as_array()
            .into_iter()
            .flatten()
            .take(24)
            .filter_map(|v| v["url"].as_str())
            .map(crate::browser::public_url)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        if let Some(origin) = doc["browser"]["duoNavigation"]["origin"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 2048 && crate::browser::public_url(s) == *s)
        {
            sites = vec![origin.to_owned()];
        }
        if !sites.is_empty() {
            push(
                &settings["browserCanvas"],
                "browser",
                &sites.join(" · "),
                None,
            );
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        for row in self.guest.iter_mut().filter(|v| v["kind"] == "media") {
            if let Some(m) = doc["materials"]["materials"]
                .as_array()
                .and_then(|a| a.iter().take(256).find(|m| m["id"] == row["id"]))
            {
                row["byteSize"] = json!(m["byteSize"].as_u64());
                row["liveRevision"] = json!(m["liveRevision"].as_u64());
                row["mimeType"] = json!(m["mimeType"].as_str().filter(|s| s.len() <= 80));
            }
        }
    }
}

#[test]
fn canvas_resources_are_scoped_and_do_not_copy_private_state_or_drafts() {
    use crate::{BROWSER, FILES};
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let share = root.join("shared");
    fs::create_dir(&share).unwrap();
    let note = share.join("note.txt");
    fs::write(&note, b"\xef\xbb\xbfExample\r\nline").unwrap();
    fs::write(share.join(".env"), "sensitive").unwrap();
    fs::write(root.join("outside.txt"), "excluded").unwrap();
    let mut w = Workspace::default();
    w.prefs["homeLayout"][0]["metadata"] = json!({"folderPath":"sensitive"});
    w.prefs["homeGridSize"]["extra"] = json!("sensitive");
    w.prefs["pattern"] = json!({"draft":"sensitive"});
    w.prefs["lastDirectory"] = json!(root);
    let ctx = Context::default();
    w.add(FILES, &ctx).unwrap();
    w.cards[0].dir = share.clone();
    for path in [&note, &share.join(".env"), &root.join("outside.txt")] {
        w.add(FILES, &ctx).unwrap();
        w.cards.last_mut().unwrap().material = Some(Box::new(
            serde_json::from_value(json!({
                "path":path,"versions":[],"remarks":[],"draft_id":"private-draft"
            }))
            .unwrap(),
        ));
    }
    w.add(BROWSER, &ctx).unwrap();
    let browser = &mut w.cards.last_mut().unwrap().browser;
    browser.restore(&[
        "https://example.org/account?token=secret".into(),
        "https://other.test/tab".into(),
        "http://127.0.0.1:4620/".into(),
        "http://localhost./".into(),
        "http://printer./".into(),
        "https://office.local./".into(),
        "http://music.home.arpa/".into(),
    ]);
    assert_eq!(
        browser.duo_sites(),
        ["https://example.org", "https://other.test"]
    );
    w.prefs["pluginCanvas"] = json!([{"id":"item","pluginId":"test.demo","contributionId":"test","title":"sensitive",
        "position":{"x":410,"y":220},"size":{"width":420,"height":320},"internal":"sensitive"}]);
    w.plugins.push(
        serde_json::from_value(json!({"name":"Example","enabled":true,"root":root,
        "manifest":{"apiVersion":2,"id":"test.demo","name":"Example","version":"1.0.0",
            "permissions":["secrets"],"services":[{"entry":"sensitive"}]}}))
        .unwrap(),
    );
    let mut host = Duo {
        host: true,
        connected: true,
        ..Default::default()
    };
    host.share.folders.add(share).unwrap();
    assert!(host.snapshot(&w, false).unwrap().get("document").is_none());
    host.approved = true;
    let first = host.snapshot(&w, false).unwrap();
    assert_eq!(first["document"]["materials"]["materials"], json!([]));
    assert_eq!(first["document"]["settings"]["fileCards"], json!([]));
    host.share.resources.files = true;
    host.share.resources.plugins = true;
    host.share.resources.sites = vec!["https://example.org".into()];
    let shared = host.snapshot(&w, false).unwrap();
    assert_ne!(first["documentVersion"], shared["documentVersion"]);
    let doc = &shared["document"];
    assert_eq!(doc["settings"]["fileCards"].as_array().unwrap().len(), 1);
    assert_eq!(doc["materials"]["materials"].as_array().unwrap().len(), 1);
    assert_eq!(doc["browser"]["tabs"].as_array().unwrap().len(), 1);
    assert_eq!(doc["plugins"][0]["manifest"]["id"], "test.demo");
    assert_eq!(doc["plugins"][0]["nativeCodeTrusted"], false);
    for value in [
        root.to_str().unwrap(),
        "private-draft",
        "sensitive",
        ".env",
        "outside.txt",
        "other.test",
        "/account",
        "127.0.0.1",
        "secret",
        "Example\\r",
    ] {
        assert!(
            !doc.to_string().contains(value),
            "unexpected shared value {value}"
        );
    }
    let mut guest = Duo::default();
    guest.accept_snapshot(shared.clone());
    assert_eq!(guest.share.resources.guest.len(), 4);
    let id = &doc["materials"]["materials"][0]["id"];
    let read = |host: &mut Duo, channel: &str, args: Value| {
        let (reply, rx) = std::sync::mpsc::sync_channel(1);
        host.share.resources.handle(
            &w,
            &host.share.folders,
            lan::Request {
                reply,
                command: json!({"channel":channel,"args":args}),
                until: Instant::now() + Duration::from_secs(3),
            },
            json!({}),
        );
        rx.recv_timeout(Duration::from_secs(3)).unwrap()
    };
    let readme = read(&mut host, "materials:read-text", json!([id, null])).unwrap();
    let content = &readme["result"]["value"]["content"];
    assert_eq!(content["text"], "Example\nline");
    assert_eq!(content["editable"], false);
    assert_eq!(content["eol"], "crlf");
    assert_eq!(content["bom"], true);
    assert!(
        read(
            &mut host,
            "materials:read-text",
            json!([id, "private-draft"])
        )
        .is_err()
    );
    assert!(read(&mut host, "materials:save-text", json!([id, "changed"])).is_err());
    assert_eq!(fs::read(&note).unwrap(), b"\xef\xbb\xbfExample\r\nline");
    host.share.folders = Default::default();
    assert!(read(&mut host, "materials:read-text", json!([id, null])).is_err());
    host.share.terminals_only = true;
    guest.accept_snapshot(host.snapshot(&w, false).unwrap());
    assert!(guest.share.resources.guest.is_empty());
    assert!(guest.share.folders.guest.roots.is_empty());
}

#[test]
fn only_consented_shared_geometry_changes_and_batch_validation_is_atomic() {
    let ctx = Context::default();
    let mut w = Workspace::default();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let path = root.join("document.txt");
    std::fs::write(&path, b"original").unwrap();
    w.add(crate::FILES, &ctx).unwrap();
    w.cards[0].dir = root.clone();
    w.add(crate::FILES, &ctx).unwrap();
    w.cards[1].material = Some(Box::new(
        serde_json::from_value(json!({"path":path,"versions":[],"remarks":[]})).unwrap(),
    ));
    let mut host = Duo {
        host: true,
        connected: true,
        approved: true,
        ..Default::default()
    };
    host.share.folders.add(root).unwrap();
    host.share.resources.files = true;
    let doc = host.snapshot(&w, false).unwrap();
    let current = &doc["document"]["settings"]["fileCards"][0];
    let mut after = current.clone();
    after["position"]["x"] = json!(42.);
    let files = json!({"action":"document-edit","ops":[{"key":"fileCards","id":current["id"],
        "before":current,"after":after,"fields":["position"]}]});
    let id = &doc["document"]["materials"]["materials"][0]["id"];
    let rect = json!({"position":{"x":-25,"y":50},"size":{"width":720,"height":380}});
    let material = json!({"action":"resource","channel":"materials:set-bounds","args":[id,rect]});
    assert!(
        host.handle_request(&mut w, &ctx, &[], material.clone())
            .is_err()
    );
    host.grant(true);
    assert!(
        host.handle_request(&mut w, &ctx, &[], material.clone())
            .is_err()
    );
    host.share.resources.geometry = true;
    let before = w.cards[1].xy;
    let batch = json!({"action":"resource","channel":"materials:set-bounds-batch",
        "args":[[{"id":id,"bounds":rect},{"id":"material-99999","bounds":rect}]]});
    assert!(host.handle_request(&mut w, &ctx, &[], batch).is_err());
    assert_eq!(w.cards[1].xy, before);
    assert!(
        host.handle_request(&mut w, &ctx, &[], material.clone())
            .unwrap()
            .1
    );
    assert_eq!(w.cards[1].xy, [-25., 50.]);
    assert_eq!(w.cards[1].wh, [720., 380.]);
    assert!(
        host.handle_request(&mut w, &ctx, &[], files.clone())
            .unwrap()
            .1
    );
    assert_eq!(w.cards[0].xy[0], 42.);
    let mut wrong = files.clone();
    wrong["ops"][0]["fields"] = json!(["folderPath"]);
    wrong["ops"][0]["after"]["folderPath"] = json!("/other");
    assert!(host.handle_request(&mut w, &ctx, &[], wrong).is_err());
    let mut stale = material.clone();
    stale["grant"] = json!(host.grant);
    host.grant(false);
    host.grant(true);
    assert!(host.handle_request(&mut w, &ctx, &[], stale).is_err());
    host.deadline = Some(Instant::now() - Duration::from_secs(1));
    assert!(host.handle_request(&mut w, &ctx, &[], material).is_err());
    assert!(host.handle_request(&mut w, &ctx, &[], files).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"original");
}

#[test]
fn material_range_rejects_a_stale_revision_before_returning_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let path = dir.join("fixture.wav");
    std::fs::write(&path, vec![0x25; 8192]).unwrap();
    let revision = modified(&std::fs::metadata(&path).unwrap());
    let range = json!("bytes=1000-1999");
    let packet = protocol(&dir, "fixture.wav", &range, Some(revision)).unwrap();
    assert_eq!(packet["status"], 206);
    assert!(protocol(&dir, "fixture.wav", &range, Some(revision.wrapping_add(1))).is_err());
}

#[cfg(test)]
#[test]
fn suffix_ranges_preserve_the_revision_and_byte_limits() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let path = dir.join("fixture.wav");
    std::fs::write(&path, b"0123456789").unwrap();
    let rev = modified(&std::fs::metadata(&path).unwrap());
    let get = |q: &str| protocol(&dir, "fixture.wav", &json!(q), Some(rev));
    let packet = get("bytes=-3").unwrap();
    assert_eq!(packet["headers"]["content-range"], "bytes 7-9/10");
    assert_eq!(packet["body"], "Nzg5");
    assert_eq!(get("bytes=-99").unwrap()["headers"]["content-length"], "10");
    assert_eq!(get("bytes=-0").unwrap()["status"], 416);
    assert!(get("bytes=-").is_err());
    assert!(
        protocol(
            &dir,
            "fixture.wav",
            &json!("bytes=-3"),
            Some(rev.wrapping_add(1))
        )
        .is_err()
    );
}
