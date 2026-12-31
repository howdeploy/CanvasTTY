use super::*;
use crate::{
    controls::{self, Palette},
    files::shared::{DENIED, request},
    pairing, workshop,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

struct Root {
    path: PathBuf,
    alias: String,
    name: String,
    revoked: Arc<AtomicBool>,
    handles: Vec<Handle>,
}
struct Handle {
    id: String,
    path: PathBuf,
    alias: String,
    revoked: Arc<AtomicBool>,
}
impl Drop for Handle {
    fn drop(&mut self) {
        self.revoked.store(true, Ordering::Release)
    }
}
impl Handle {
    fn descriptor(&self) -> Value {
        let label = self.path.file_name().unwrap_or_default().to_string_lossy();
        json!({"rootId":self.id,"label":label,"available":true,"rootType":"folder","folderPath":self.alias})
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        self.revoked.store(true, Ordering::Release)
    }
}
#[derive(Default)]
pub(super) struct Folders {
    roots: Vec<Root>,
    pub(super) chunks: resources::Chunks,
    pub guest: Guest,
}

pub(super) struct SharedPath {
    pub root: PathBuf,
    pub relative: String,
    pub alias: String,
    pub revoked: Arc<AtomicBool>,
}
impl Folders {
    pub(super) fn file_for_alias(&self, alias: &str) -> Option<(PathBuf, std::fs::File)> {
        let (root, relative) = self
            .roots
            .iter()
            .find_map(|root| Some((root, alias.strip_prefix(&root.alias)?.strip_prefix('/')?)))?;
        if root.revoked.load(Ordering::Acquire) {
            return None;
        }
        crate::files::shared::verified(&root.path, relative).ok()
    }
    pub(super) fn locate(&self, path: &std::path::Path) -> Option<SharedPath> {
        self.roots.iter().find_map(|root| {
            let relative = path
                .strip_prefix(&root.path)
                .ok()?
                .iter()
                .map(|part| part.to_str())
                .collect::<Option<Vec<_>>>()?
                .join("/");
            if crate::files::shared::resolve(&root.path, &relative)? != path {
                return None;
            }
            let alias = if relative.is_empty() {
                root.alias.clone()
            } else {
                format!("{}/{relative}", root.alias)
            };
            Some(SharedPath {
                root: root.path.clone(),
                relative,
                alias,
                revoked: root.revoked.clone(),
            })
        })
    }
    pub(super) fn add(&mut self, folder: PathBuf) -> Result<(), String> {
        let path = folder.canonicalize().map_err(|_| DENIED)?;
        if !path.is_dir() || path.parent().is_none() || self.roots.len() >= 8 {
            return Err(DENIED.into());
        }
        if self.roots.iter().any(|r| r.path == path) {
            return Ok(());
        }
        let name = path
            .file_name()
            .ok_or(DENIED)?
            .to_string_lossy()
            .into_owned();
        self.roots.push(Root {
            path,
            name,
            alias: format!("/Duo/{}", pairing::id(12)?),
            revoked: Arc::default(),
            handles: vec![],
        });
        Ok(())
    }
    pub(super) fn has_roots(&self) -> bool {
        !self.roots.is_empty()
    }
    pub(super) fn launch_dir(&self, request: &Value) -> Option<&std::path::Path> {
        let dir = match (request.get("cwd"), request.get("rootId")) {
            (Some(path), None) => &self.roots.iter().find(|r| path == &r.alias)?.path,
            (None, Some(id)) => &self.handles().find(|h| id == &h.id)?.path,
            (None, None) => &self.roots.first()?.path,
            _ => return None,
        };
        crate::files::shared::resolve(dir, "").map(|_| dir.as_path())
    }
    fn handles(&self) -> impl Iterator<Item = &Handle> {
        self.roots.iter().flat_map(|r| &r.handles)
    }
    fn register(&mut self, alias: &str) -> Result<Value, &'static str> {
        if self.handles().count() >= 256 {
            return Err(DENIED);
        }
        let root = self
            .roots
            .iter_mut()
            .find(|r| {
                alias == r.alias
                    || alias
                        .strip_prefix(&r.alias)
                        .is_some_and(|p| p.starts_with('/'))
            })
            .ok_or(DENIED)?;
        let relative = alias
            .strip_prefix(&root.alias)
            .unwrap()
            .strip_prefix('/')
            .unwrap_or("");
        let path = crate::files::shared::resolve(&root.path, relative)
            .filter(|p| p.is_dir())
            .ok_or(DENIED)?;
        let handle = Handle {
            id: pairing::id(16).map_err(|_| DENIED)?,
            path,
            alias: alias.to_owned(),
            revoked: Arc::default(),
        };
        let value = handle.descriptor();
        root.handles.push(handle);
        Ok(value)
    }
    pub fn descriptors(&self) -> Value {
        Value::Array(
            self.roots
                .iter()
                .map(|r| json!({"path":r.alias,"label":r.name}))
                .collect(),
        )
    }
    pub fn controls(&mut self, ui: &mut Ui, l: usize, select: bool) -> Result<bool, String> {
        let previous = self.roots.len();
        let mut removed = false;
        let mut add = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong(["Доступные папки", "Shared folders"][l]);
            if select && self.roots.len() < 8 {
                add = ui.button(["Добавить папку", "Add folder"][l]).clicked();
            }
        });
        if add && let Some(path) = workshop::folder() {
            self.add(path)?;
        }
        if self.roots.is_empty() {
            ui.weak(
                [
                    "Папки не выбраны. Доступ к файлам закрыт.",
                    "No folders selected. File access is closed.",
                ][l],
            );
        } else {
            ui.weak(
                [
                    "Гость сможет читать файлы этих папок.",
                    "The guest can read files in these folders.",
                ][l],
            );
            self.roots.retain(|r| {
                let mut keep = true;
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(crate::skin::glyph_button(
                            "close",
                            ["Убрать папку", "Remove folder"][l],
                            28.,
                        ))
                        .clicked()
                    {
                        removed = true;
                        keep = false
                    }
                    ui.label(r.path.display().to_string());
                });
                keep
            });
        }
        Ok(removed || self.roots.len() != previous)
    }
    pub fn handle(&mut self, req: lan::Request, mut snapshot: Value, manage: bool) {
        let channel = req.command["channel"].as_str().unwrap_or_default();
        let args = &req.command["args"];
        let denied = || {
            let _ = req.reply.try_send(Err(DENIED.into()));
        };
        if req.until <= Instant::now()
            || args.as_array().is_none_or(|s| s.len() > 6)
            || serde_json::to_string(args).map_or(true, |s| s.encode_utf16().count() > 48_000)
        {
            return denied();
        }
        let value=match channel {
            "chunk"|"chunk-abandon"=>{
                let result=self.chunks.next(args,channel=="chunk-abandon").map(|v|{snapshot["result"]=v;snapshot});
                let _=req.reply.try_send(result);
                return
            }
            "files:locations"=>Value::Array(self.roots.iter().enumerate().map(|(i,r)|json!({"label":r.name,"path":r.alias,"kind":if i==0{"home"}else{"disk"}})).collect()),
            "files:list-roots" if manage=>Value::Array(self.handles().map(Handle::descriptor).collect()),
            "files:register-root" if args[0]["rootType"]=="folder"=>{
                let Some(alias)=args[0]["folderPath"].as_str() else {return denied()};
                let Ok(value)=self.register(alias) else {return denied()};
                value
            },
            "files:close-root"=>{
                let Some(root)=self.roots.iter_mut().find(|r|r.handles.iter().any(|h|h.id==args[0])) else{return denied()};
                root.handles.retain(|h|h.id!=args[0]);
                self.chunks.expire();
                json!(true)
            },
            "files:resolve-path" if manage=>{
                let Some(handle)=self.handles().find(|h|h.id==args[0]) else{return denied()};
                let Some(arg)=args[1].as_str() else{return denied()};
                if crate::files::shared::resolve(&handle.path,arg).is_none(){return denied()}
                json!(if arg.is_empty(){handle.alias.clone()}else{format!("{}/{arg}",handle.alias)})
            },
            "files:list"|"files:read"|"files:search"|"protocol"=>{
                let (key,arg)=if channel=="protocol" {
                    let Some(url)=args[0].as_str().and_then(|s|url::Url::parse(s).ok()).filter(|u|
                        u.scheme()=="canvastty-preview" && u.username().is_empty() && u.password().is_none() &&
                        u.fragment().is_none() && u.query().is_none() && u.port().is_none()) else {return denied()};
                    let Some(key)=url.host_str() else{return denied()};
                    let Some(arg)=url.path().strip_prefix('/').and_then(|p|percent_encoding::percent_decode_str(p).decode_utf8().ok()) else{return denied()};
                    (key.to_owned(),arg.into_owned())
                } else {
                    let (Some(key),Some(arg))=(args[0].as_str(),args[1].as_str()) else{return denied()};
                    (key.to_owned(),arg.to_owned())
                };
                let Some(handle)=self.handles().find(|h|h.id==key) else{return denied()};
                let path=handle.path.clone();
                let revoked=handle.revoked.clone();
                let channel=channel.to_owned();
                let range=args[1].clone();
                let chunks=self.chunks.clone();
                std::thread::spawn(move||{
                    let result=if channel=="protocol" {
                        resources::protocol(&path,&arg,&range,None)
                    } else {
                        request(&path,&channel,&arg,&revoked)
                    };
                    let result=result.map_err(str::to_owned).and_then(|mut v|{
                        if v["kind"]=="media" {
                            let escaped=percent_encoding::utf8_percent_encode(&arg,percent_encoding::NON_ALPHANUMERIC);
                            v["url"]=json!(format!("canvastty-preview://{key}/{escaped}"));
                        }
                        let out=chunks.begin(v,revoked.clone())?;
                        if req.until<=Instant::now() || revoked.load(Ordering::Acquire){return Err(DENIED.into())}
                        snapshot["result"]=out;
                        Ok(snapshot)
                    });
                    let _=req.reply.try_send(result);
                });
                return
            },
            _=>return denied(),
        };
        snapshot["result"] = json!({"value":value});
        let _ = req.reply.try_send(Ok(snapshot));
    }
}

#[derive(Default)]
pub(super) struct Guest {
    pub(super) edits: materials::Guest,
    pinned: bool,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub(super) player: media::Player,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pending_file: Option<String>,
    pub(super) roots: Vec<(String, String)>,
    path: String,
    root_id: String,
    initial_file: Option<String>,
    dir: String,
    query: String,
    rows: Vec<Value>,
    text: String,
    picture: Option<crate::skin::Motion>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    decoding: Option<Box<crate::preview_image::Preview>>,
    pending: Option<&'static str>,
    material: Option<String>,
    page: usize,
    truncated: bool,
}
impl Guest {
    pub(super) fn revoke_edits(&mut self) {
        self.edits = Default::default();
        if std::mem::take(&mut self.pinned) {
            self.material = None;
            self.text.clear();
            self.clear_picture();
            self.pending = None;
        }
    }
    pub fn refresh(&mut self, snapshot: &Value) {
        self.roots = snapshot["sharedFolders"]
            .as_array()
            .into_iter()
            .flatten()
            .take(8)
            .filter_map(|row| {
                Some((
                    row["path"].as_str()?.chars().take(4096).collect(),
                    row["label"].as_str()?.chars().take(128).collect(),
                ))
            })
            .collect();
        if !self.path.is_empty()
            && !self.roots.iter().any(|(path, _)| {
                path == &self.path
                    || self
                        .path
                        .strip_prefix(path)
                        .is_some_and(|tail| tail.starts_with('/'))
            })
        {
            *self = Self {
                roots: std::mem::take(&mut self.roots),
                ..Default::default()
            };
        }
    }
    pub(super) fn retain_preview(&mut self, rows: &[Value]) {
        if self.material.as_ref().is_some_and(|id| {
            !rows.iter().any(|row| {
                if row["id"] != *id {
                    return false;
                }
                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                if row["kind"] == "media" {
                    return self.player.matches(row);
                }
                matches!(row["kind"].as_str(), Some("text" | "image"))
            })
        }) {
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            {
                self.player = Default::default();
            }
            self.material = None;
            self.pending = None;
            self.text.clear();
            self.clear_picture();
        }
    }
    pub(super) fn open_resource(&mut self, link: &Link, row: &Value) -> Result<(), String> {
        if self.pending.is_some() {
            return Err("Duo request pending".into());
        }
        let id = row["id"].as_str().ok_or(DENIED)?;
        self.pinned = false;
        let (channel, args) = match row["kind"].as_str() {
            Some("folder") => {
                let path = row["path"].as_str().ok_or(DENIED)?;
                self.initial_file = row["activeFile"].as_str().map(str::to_owned);
                self.path = path.to_owned();
                self.material = None;
                self.root_id.clear();
                self.rows.clear();
                self.query.clear();
                self.dir.clear();
                (
                    "files:register-root",
                    json!([{"rootType":"folder","folderPath":path}]),
                )
            }
            Some("text") => {
                self.material = Some(id.to_owned());
                ("materials:read-text", json!([id, null]))
            }
            Some("image") => {
                self.material = Some(id.to_owned());
                (
                    "protocol",
                    json!([format!("canvastty-material://{id}/live"), null]),
                )
            }
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            Some("media") => {
                self.player.material(row)?;
                self.material = Some(id.to_owned());
                self.text.clear();
                self.clear_picture();
                self.truncated = false;
                return Ok(());
            }
            _ => return Err(DENIED.into()),
        };
        self.query(link, channel, args)
    }
    fn query(&mut self, link: &Link, channel: &'static str, args: Value) -> Result<(), String> {
        if self.pending.is_some() {
            return Ok(());
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        {
            self.pending_file = if channel == "files:read" {
                args[1].as_str().map(str::to_owned)
            } else {
                None
            };
        }
        link.send(json!({"action":"resource","channel":channel,"args":args}))?;
        self.pending = Some(channel);
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        {
            self.player = Default::default();
        }
        self.page = 0;
        self.truncated = false;
        self.text.clear();
        self.clear_picture();
        Ok(())
    }
    pub fn fail(&mut self) {
        self.initial_file = None;
        self.pending = None
    }
    pub fn result(&mut self, link: &Link, mut data: Value) -> Result<(), String> {
        let Some(kind) = self.pending.take() else {
            return Ok(());
        };
        match kind {
            "files:register-root" => {
                self.root_id = data["rootId"]
                    .as_str()
                    .filter(|s| s.len() <= 160)
                    .ok_or(DENIED)?
                    .to_string();
                self.query(link, "files:list", json!([self.root_id, ""]))?;
            }
            "files:list" => {
                self.rows = std::mem::take(
                    data.as_array_mut()
                        .filter(|a| a.len() <= 2000)
                        .ok_or(DENIED)?,
                );
                if let Some(file) = self.initial_file.take()
                    && self
                        .rows
                        .iter()
                        .any(|r| r["relativePath"] == file && r["kind"] == "file")
                {
                    self.query(link, "files:read", json!([self.root_id, file]))?;
                }
            }
            "files:search" => {
                self.rows = data["relativePaths"]
                    .as_array()
                    .ok_or(DENIED)?
                    .iter()
                    .take(500)
                    .filter_map(|v| {
                        let path = v.as_str()?;
                        Some(json!({"name":path,"relativePath":path,"kind":"file"}))
                    })
                    .collect();
            }
            "materials:read-text" if data["ok"] == true && self.material.is_some() => {
                self.text = data["content"]["text"]
                    .as_str()
                    .filter(|s| s.len() <= 2_000_000)
                    .ok_or(DENIED)?
                    .to_string();
            }
            "protocol" if data["status"] == 200 && self.material.is_some() => {
                self.image(
                    data["body"].as_str().ok_or(DENIED)?,
                    data["headers"]["content-type"].as_str().unwrap_or(""),
                )?;
            }
            "files:read" => {
                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                if data["kind"] == "media" {
                    let file = self.pending_file.take().ok_or(DENIED)?;
                    return self.player.file(&data, &self.root_id, &file);
                }
                if data["kind"] == "text" {
                    self.truncated = data["truncated"] == true;
                    self.text = data["content"]
                        .as_str()
                        .filter(|s| s.len() <= 2_000_000)
                        .ok_or(DENIED)?
                        .into();
                } else if data["kind"] == "image" {
                    let raw = data["dataUrl"]
                        .as_str()
                        .and_then(|s| s.split_once(";base64,"))
                        .ok_or(DENIED)?
                        .1;
                    self.image(
                        raw,
                        data["mediaType"]
                            .as_str()
                            .or_else(|| {
                                data["dataUrl"]
                                    .as_str()?
                                    .strip_prefix("data:")?
                                    .split_once(';')
                                    .map(|(m, _)| m)
                            })
                            .unwrap_or(""),
                    )?;
                } else {
                    return Err("Нет доступного предпросмотра".into());
                }
            }
            _ => return Err(DENIED.into()),
        }
        Ok(())
    }
    fn clear_picture(&mut self) {
        self.picture = None;
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        {
            self.decoding = None;
        }
    }
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub(super) fn poll_image(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
    ) -> Result<(), String> {
        if let Some(result) = crate::preview_image::Preview::poll(&mut self.decoding, frame, ctx) {
            self.picture = Some(crate::skin::Motion::from_bytes(result?));
        }
        Ok(())
    }
    fn image(&mut self, raw: &str, _mime: &str) -> Result<(), String> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let bytes = STANDARD.decode(raw).map_err(|_| DENIED)?;
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if crate::preview_image::needed(_mime) {
            self.decoding = Some(crate::preview_image::Preview::new(_mime, &bytes)?);
            return Ok(());
        }
        let (w, h) = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|_| DENIED)?
            .into_dimensions()
            .map_err(|_| DENIED)?;
        if w > 4096 || h > 4096 || w.saturating_mul(h) > 4_194_304 {
            return Err(DENIED.into());
        }
        self.picture = Some(crate::skin::Motion::from_bytes(bytes.into()));
        Ok(())
    }
    fn preview(&mut self, ui: &mut Ui, l: usize) {
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        self.player.show(ui, l);
        if self.truncated {
            ui.weak(
                [
                    "Показаны только первые 2 МБ файла.",
                    "Showing only the first 2 MB of this file.",
                ][l],
            );
        }
        if !self.text.is_empty() {
            const PAGE: usize = 32 * 1024;
            let count = self.text.len().div_ceil(PAGE);
            if count > 1 {
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.page > 0, Button::new("‹")).clicked() {
                        self.page -= 1;
                    }
                    ui.label(format!("{} / {count}", self.page + 1));
                    if ui
                        .add_enabled(self.page + 1 < count, Button::new("›"))
                        .clicked()
                    {
                        self.page += 1;
                    }
                });
            }
            let start = self.text.floor_char_boundary(self.page * PAGE);
            let end = self
                .text
                .floor_char_boundary(((self.page + 1) * PAGE).min(self.text.len()));
            let section = &self.text[start..end];
            crate::fonts::ensure(ui.ctx(), section.chars());
            ScrollArea::both()
                .id_salt("guest-text")
                .max_height(220.)
                .show(ui, |ui| {
                    ui.monospace(section);
                });
        } else if let Some(picture) = &mut self.picture {
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 220.), Sense::hover());
            if ui.is_rect_visible(rect) {
                picture.custom(
                    ui.painter(),
                    rect,
                    &json!({"fit":"contain"}),
                    false,
                    1.,
                    None,
                )
            }
        }
    }
    pub fn show(&mut self, link: &Link, ui: &mut Ui, c: Palette, l: usize) -> Result<(), String> {
        if self.roots.is_empty() && self.material.is_none() && !self.edits.has_files() {
            return Ok(());
        }
        let mut command = None;
        let mut add = None;
        controls::card(ui, c, |ui| {
            ui.strong(["Общие файлы", "Shared files"][l]);
            if self.pending.is_some() {
                ui.spinner();
                return;
            }
            if self.material.is_some() {
                ui.weak(
                    [
                        "Материал хоста · только чтение",
                        "Host material · read only",
                    ][l],
                );
                self.preview(ui, l);
                if ui.button(["Закрыть", "Close"][l]).clicked() {
                    self.pinned = false;
                    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                    {
                        self.player = Default::default();
                    }
                    self.material = None;
                    self.text.clear();
                    self.clear_picture();
                }
                return;
            }
            if let Some((id, ch, args)) = self.edits.show(link, ui, l) {
                self.material = Some(id);
                self.pinned = true;
                command = Some((ch, args));
                return;
            }
            ui.horizontal_wrapped(|ui| {
                for (root, name) in &self.roots {
                    if ui.selectable_label(self.path == *root, name).clicked() {
                        self.path.clone_from(root);
                        self.initial_file = None;
                        self.rows.clear();
                        self.root_id.clear();
                        self.dir.clear();
                        self.query.clear();
                        command = Some((
                            "files:register-root",
                            json!([{"rootType":"folder","folderPath":root}]),
                        ));
                    }
                }
            });
            if self.root_id.is_empty() {
                return;
            }
            ui.horizontal(|ui| {
                let input = ui.add(
                    controls::entry(&mut self.query, ["Поиск файлов", "Search files"][l])
                        .desired_width((ui.available_width() - 131.).max(54.))
                        .char_limit(128),
                );
                if ui.button(["Найти", "Find"][l]).clicked()
                    || input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
                {
                    self.rows.clear();
                    self.dir.clear();
                    command = if self.query.trim().is_empty() {
                        Some(("files:list", json!([self.root_id, ""])))
                    } else {
                        Some(("files:search", json!([self.root_id, self.query])))
                    }
                }
            });
            if !self.dir.is_empty() && ui.button(format!("↑  {}", self.dir)).clicked() {
                self.dir = self
                    .dir
                    .rsplit_once('/')
                    .map_or(String::new(), |(dir, _)| dir.to_owned());
                command = Some(("files:list", json!([self.root_id, self.dir])));
            }
            ScrollArea::vertical()
                .id_salt("duo-files")
                .max_height(200.)
                .show_rows(ui, 24., self.rows.len(), |ui, range| {
                    for row in &self.rows[range] {
                        let Some(path) = row["relativePath"].as_str() else {
                            continue;
                        };
                        let folder = row["kind"] == "directory";
                        let name = row["name"].as_str().unwrap_or(path);
                        ui.horizontal(|ui| {
                            if !folder
                                && self.edits.can_add()
                                && ui
                                    .small_button("+")
                                    .on_hover_text(["Добавить на холст", "Add to canvas"][l])
                                    .clicked()
                            {
                                add = Some(format!("{}/{path}", self.path));
                            }
                            if ui
                                .add(
                                    Button::new(if folder {
                                        format!("▸ {name}")
                                    } else {
                                        name.to_owned()
                                    })
                                    .truncate(),
                                )
                                .clicked()
                            {
                                if folder {
                                    self.dir = path.to_owned();
                                }
                                command = Some((
                                    if folder { "files:list" } else { "files:read" },
                                    json!([self.root_id, path]),
                                ));
                            }
                        });
                    }
                });
            self.preview(ui, l);
        });
        if let Some(path) = add {
            self.edits.send(
                link,
                materials::ADD,
                json!([[path],{"x":1650,"y":0,"auto":true}]),
            )?;
        } else if let Some((channel, args)) = command {
            self.query(link, channel, args)?
        }
        Ok(())
    }
}

#[test]
fn host_drop_revokes_open_viewers_and_invalidates_the_old_handle() {
    use std::time::Duration;
    let folder = tempfile::tempdir().unwrap();
    let mut f = Folders::default();
    f.add(folder.path().to_owned()).unwrap();
    let mut roots = Guest::default();
    roots.refresh(&json!({"sharedFolders":f.descriptors()}));
    let path = roots.roots[0].0.clone();
    assert!(!path.contains(&folder.path().display().to_string()));
    let send = |f: &mut Folders, channel: &str, args: Value| {
        let (reply, rx) = std::sync::mpsc::sync_channel(1);
        f.handle(
            lan::Request {
                command: json!({"channel":channel,"args":args}),
                until: Instant::now() + Duration::from_secs(2),
                reply,
            },
            json!({}),
            false,
        );
        rx.recv_timeout(Duration::from_secs(2)).unwrap()
    };
    let register = send(
        &mut f,
        "files:register-root",
        json!([{"rootType":"folder","folderPath":path}]),
    )
    .unwrap();
    let id = &register["result"]["value"]["rootId"];
    assert!(send(&mut f, "files:list", json!([id, ""])).is_ok());
    roots.root_id = id.as_str().unwrap().into();
    roots.path = path;
    roots.text = "shared body".into();
    f.roots.clear();
    roots.refresh(&json!({"sharedFolders":f.descriptors()}));
    assert!(roots.text.is_empty() && roots.root_id.is_empty() && roots.roots.is_empty());
    assert!(send(&mut f, "files:list", json!([id, ""])).is_err());
}

#[cfg(test)]
impl Guest {
    pub(super) fn request_fixture(&mut self, link: &Link, step: usize) {
        match step {
            0 => {
                assert_eq!(self.roots.len(), 1);
                self.path.clone_from(&self.roots[0].0);
                self.query(
                    link,
                    "files:register-root",
                    json!([{"rootType":"folder","folderPath":self.path}]),
                )
            }
            1 => self.query(link, "files:search", json!([self.root_id, "example"])),
            _ => self.query(link, "files:read", json!([self.root_id, "example.txt"])),
        }
        .unwrap()
    }
    pub(super) fn fixture_ready(&self) -> bool {
        self.pending.is_none()
    }
    pub(super) fn assert_fixture(&self, step: usize) {
        if step < 2 {
            assert_eq!(self.rows.len(), 1);
            assert_eq!(self.rows[0]["relativePath"], "example.txt");
        } else {
            assert!(self.text.starts_with("original 你好"));
            assert_eq!(self.text.len(), "original 你好".len() + 520_000)
        }
    }
}

#[test]
fn nested_consented_roots_stream_ranges_and_close_pending_transfers() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let sub = base.join("docs");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("sample.wav"), vec![0x43; 170_000]).unwrap();
    fs::write(sub.join("тест.txt"), "Тест😀".repeat(100_000)).unwrap();
    fs::write(sub.join(".env"), "not shared").unwrap();
    let mut f = Folders::default();
    f.add(base.clone()).unwrap();
    let alias = format!("{}/docs", f.roots[0].alias);
    let mut request = |channel: &str, args: Value, manage: bool| {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        f.handle(
            lan::Request {
                command: json!({"channel":channel,"args":args}),
                reply: tx,
                until: Instant::now() + Duration::from_secs(3),
            },
            json!({}),
            manage,
        );
        rx.recv_timeout(Duration::from_secs(3))
            .unwrap()
            .map(|mut packet| packet["result"].take())
    };
    for path in [format!("{alias}/.."), base.display().to_string()] {
        assert!(
            request(
                "files:register-root",
                json!([{"rootType":"folder","folderPath":path}]),
                true
            )
            .is_err()
        );
    }
    let register = request(
        "files:register-root",
        json!([{"rootType":"folder","folderPath":alias}]),
        false,
    )
    .unwrap();
    let id = &register["value"]["rootId"];
    assert!(!register.to_string().contains(base.to_str().unwrap()));
    assert!(request("files:list-roots", json!([]), false).is_err());
    assert_eq!(
        request("files:list-roots", json!([]), true).unwrap()["value"][0],
        register["value"]
    );
    assert!(request("files:resolve-path", json!([id, "тест.txt"]), false).is_err());
    assert_eq!(
        request("files:resolve-path", json!([id, "тест.txt"]), true).unwrap()["value"],
        format!("{alias}/тест.txt")
    );
    for file in [".env", "../.env", "unknown"] {
        assert!(request("files:read", json!([id, file]), false).is_err());
    }
    let media = request("files:read", json!([id, "sample.wav"]), false).unwrap();
    let url = &media["value"]["url"];
    let part = request("protocol", json!([url, "bytes=5-160000"]), false).unwrap();
    assert_eq!(part["value"]["status"], 206);
    assert_eq!(
        part["value"]["headers"]["content-range"],
        "bytes 5-128004/170000"
    );
    assert_eq!(
        STANDARD
            .decode(part["value"]["body"].as_str().unwrap())
            .unwrap(),
        vec![0x43; 128_000]
    );
    assert!(request("protocol", json!([url, "bytes=20-5"]), false).is_err());
    assert!(request("protocol", json!(["file:///private", null]), true).is_err());
    let part = request("files:read", json!([id, "тест.txt"]), false).unwrap();
    let next = json!([
        part["chunk"],
        part["data"].as_str().unwrap().encode_utf16().count()
    ]);
    assert!(request("files:close-root", json!([id]), false).is_ok());
    assert!(request("chunk", next, false).is_err());
    assert!(request("protocol", json!([url, null]), true).is_err());
}
