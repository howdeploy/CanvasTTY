use crate::{
    material_text::{self, Text},
    text_diff::{self, Row},
    *,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

#[path = "material_annotations.rs"]
mod annotations;
#[path = "duo_remarks.rs"]
pub(crate) mod duo_remarks;
#[path = "handoff/mod.rs"]
pub(crate) mod handoff;
#[path = "material_import.rs"]
pub(crate) mod material_import;
#[path = "material_reference.rs"]
mod reference;
pub(crate) use reference::Previous;
#[path = "material_remarks.rs"]
mod remarks;
#[path = "material_storage.rs"]
mod storage;
#[path = "material_watch.rs"]
mod watch;
use storage::Action;

pub(crate) const MAX_FILES: usize = 256;
const MAX_VERSION: u64 = 100 * 1024 * 1024;
const MAX_STORAGE: u64 = 1024 * 1024 * 1024;
const MAX_VERSIONS: usize = 20;
const CHUNK: usize = 32 * 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Image,
    Text,
    Video(&'static str),
    Audio(&'static str),
    Pdf,
    File,
}
pub(crate) fn mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        "jpeg" | "jpg" => "image/jpeg",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "m4v" | "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "ogv" => "video/ogg",
        "webm" => "video/webm",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "oga" | "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "md" | "markdown" => "text/markdown",
        "txt" | "log" | "toml" | "ini" | "vue" | "svelte" | "astro" | "fish" | "ps1" | "lua"
        | "dart" | "r" => "text/plain",
        "csv" => "text/csv",
        "tsv" => "text/tab-separated-values",
        "json" | "jsonc" => "application/json",
        "yaml" | "yml" => "text/yaml",
        "xml" => "text/xml",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "scss" => "text/x-scss",
        "less" => "text/x-less",
        "js" | "mjs" | "cjs" | "jsx" => "text/javascript",
        "ts" | "mts" | "cts" | "tsx" => "text/typescript",
        "py" => "text/x-python",
        "rb" => "text/x-ruby",
        "go" => "text/x-go",
        "rs" => "text/x-rust",
        "java" => "text/x-java",
        "kt" => "text/x-kotlin",
        "swift" => "text/x-swift",
        "c" | "h" => "text/x-c",
        "cc" | "cpp" | "hpp" => "text/x-c++",
        "cs" => "text/x-csharp",
        "php" => "text/x-php",
        "sh" | "bash" | "zsh" => "text/x-shellscript",
        "sql" => "text/x-sql",
        "diff" | "patch" => "text/x-diff",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}
fn kind(path: &Path) -> Kind {
    match mime(path) {
        "application/octet-stream" => Kind::File,
        "application/pdf" => Kind::Pdf,
        v if v.starts_with("image/") => Kind::Image,
        v if v.starts_with("audio/") => Kind::Audio(v),
        v if v.starts_with("video/") => Kind::Video(v),
        _ => Kind::Text,
    }
}
pub(crate) fn image_bytes(file: fs::File, limit: usize) -> Result<Vec<u8>, String> {
    let data = material_text::read(file, limit)?;
    let image = image::ImageReader::new(std::io::Cursor::new(&data))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let (w, h) = image.into_dimensions().map_err(|e| e.to_string())?;
    if w == 0 || h == 0 || w.max(h) > 8192 || u64::from(w) * u64::from(h) > 8 * 1024 * 1024 {
        return Err("Изображение слишком большое".into());
    }
    Ok(data)
}
fn dimensions(k: Kind, p: &Path) -> [f32; 2] {
    match k {
        Kind::Image => {
            if let Ok((w, h)) = image::image_dimensions(p)
                && w > 0
                && h > 0
            {
                let scale = (440. / w.max(h) as f32).min(1.);
                [
                    ((w as f32 * scale).round()).max(220.),
                    ((h as f32 * scale).round() + 54.).max(150.),
                ]
            } else {
                [420., 320.]
            }
        }
        Kind::Text => [520., 400.],
        Kind::Audio(_) => [420., 170.],
        Kind::Video(_) => [560., 380.],
        _ => [360., 230.],
    }
}

#[derive(Serialize, Deserialize)]
pub struct Material {
    pub path: PathBuf,
    versions: Vec<Version>,
    remarks: Vec<Remark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    draft_id: Option<String>,
    #[serde(default)]
    capture: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_id: Option<[u64; 2]>,
    #[serde(skip, default = "restored_runtime")]
    rt: Runtime,
}
#[derive(Clone, Serialize, Deserialize)]
struct Version {
    id: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    referenced: bool,
    size: u64,
    at: i64,
    #[serde(default)]
    automatic: bool,
    #[serde(default)]
    number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hash: Option<[u8; 32]>,
}
#[derive(Serialize, Deserialize)]
struct Remark {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    extra: Option<Box<annotations::Detail>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    guest: Option<duo_remarks::Origin>,
    body: String,
    done: bool,
    point: Option<[f32; 2]>,
    version: Option<usize>,
    #[serde(default)]
    sent: bool,
    #[serde(default)]
    extent: Option<[f32; 2]>,
    #[serde(default)]
    lines: Option<[usize; 2]>,
}

fn restored_runtime() -> Runtime {
    Runtime {
        pending_open: true,
        ..Default::default()
    }
}
#[derive(Default)]
struct Runtime {
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    preview: Option<Box<crate::preview_image::Preview>>,
    converted: Option<bytes::Bytes>,
    watch: watch::Watch,
    active: bool,
    headed: bool,
    pending_open: bool,
    source: Option<crate::files::preview::Source>,
    live_version: Option<usize>,
    handoff: Option<handoff::Selection>,
    extent: Option<[f32; 2]>,
    lines: Option<[usize; 2]>,
    drawing: Option<Pos2>,
    editing_remark: Option<usize>,
    deleting_remark: Option<usize>,
    refresh_links: bool,
    new_remark: bool,
    focus_remark: bool,
    picking: bool,
    picker: Option<Box<reference::Picker>>,
    choice: Option<Box<reference::Choice>>,
    save_reference: bool,
    action: Option<Action>,
    draft_due: Option<Instant>,
    base: Option<[u8; 32]>,
    retired: Vec<String>,
    conflict: bool,
    recovered: Option<String>,
    confirm_discard: bool,
    allow_unversioned: bool,
    #[cfg(feature = "visual-tests")]
    autostart: bool,
    viewing: Option<usize>,
    text: Option<Text>,
    fonts_checked: bool,
    image: Option<skin::Motion>,
    image_hash: Option<[u8; 32]>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    web: Option<crate::embedded::WebView>,
    status: String,
    details: bool,
    edit: bool,
    page: usize,
    page_ends: Vec<usize>,
    display_diff: Option<Vec<Row>>,
    draft: String,
    point: Option<[f32; 2]>,
    marking: bool,
    size: u64,
}
fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
fn version_dir(profile: &Path) -> Result<PathBuf, String> {
    let p = profile
        .parent()
        .ok_or("Папка профиля не найдена")?
        .join("materials");
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&p).map_err(|e| e.to_string())?;
    if fs::symlink_metadata(&p)
        .map_err(|e| e.to_string())?
        .is_symlink()
    {
        return Err("Ссылки в хранилище недопустимы".into());
    }
    Ok(p)
}
impl Material {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            versions: vec![],
            remarks: vec![],
            draft_id: None,
            capture: false,
            source_id: None,
            rt: Runtime::default(),
        }
    }
    #[cfg(feature = "visual-tests")]
    pub fn start_test_player(&mut self) {
        self.rt.autostart = true;
    }
    pub fn valid(&self) -> bool {
        self.path.is_absolute()
            && self.draft_id.as_deref().is_none_or(valid_id)
            && self.versions.len() <= MAX_VERSIONS
            && self
                .versions
                .iter()
                .all(|v| v.size <= MAX_VERSION && valid_id(&v.id))
            && self.remarks.len() <= 2_000
            && self.remarks.iter().all(|r| {
                !r.body.is_empty()
                    && r.extra.as_ref().is_none_or(|d| d.valid())
                    && r.body.chars().count() <= 2000
                    && r.version.is_none_or(|i| i < self.versions.len())
                    && r.lines
                        .is_none_or(|[a, b]| a > 0 && a <= b && b <= annotations::MAX_LINE)
                    && r.extent.is_none_or(|size| {
                        r.point.is_some_and(|at| {
                            (0..2).all(|i| size[i] > 0. && (size[i] + at[i]) <= 1.00001)
                        })
                    })
                    && r.point
                        .is_none_or(|p| p.into_iter().all(|f| (0.0..=1.).contains(&f)))
            })
    }
    pub fn dirty(&self) -> bool {
        self.rt.text.as_ref().is_some_and(Text::dirty) || !self.rt.draft.trim().is_empty()
    }
    fn unsaved(&self) -> bool {
        // Keep reload available for recovered drafts when the source becomes readable again.
        self.dirty()
            || self.rt.recovered.is_some()
            || self.draft_id.is_some() && (self.rt.text.is_none() || self.rt.viewing.is_some())
    }
    pub fn summary_kind(&self, l: usize) -> &'static str {
        crate::settings::text(
            match kind(&self.path) {
                Kind::Text => "materialKindText",
                Kind::Image => "materialKindImage",
                Kind::Video(_) => "materialKindVideo",
                Kind::Audio(_) => "materialKindAudio",
                Kind::Pdf => "materialKindPdf",
                Kind::File => "materialKindFile",
            },
            l,
        )
    }
    pub(crate) fn duo_metadata(&self, id: &str) -> serde_json::Value {
        let category = match kind(&self.path) {
            Kind::Text => "text",
            Kind::Image => "image",
            Kind::Audio(_) => "audio",
            Kind::Video(_) => "video",
            Kind::Pdf => "pdf",
            Kind::File => "file",
        };
        let name = self.path.file_name().unwrap_or_default().to_string_lossy();
        json!({"id":id,"kind":category,"name":name,"mimeType":mime(&self.path),
            "state":"ready","location":null,"movedTo":null,"origin":null,"draft":null,
            "versions":[],"liveRevision":0,"byteSize":null,"modifiedAt":null,"createdAt":0})
    }
    pub fn draw_thumbnail(&mut self, p: &Painter, r: Rect) -> bool {
        if let Some(image) = &mut self.rt.image {
            image.custom(p, r, &json!({"fit":"contain"}), true, 1., None);
            return true;
        }
        false
    }
    pub fn icon(&self) -> &'static str {
        match kind(&self.path) {
            Kind::Text => "file-text",
            Kind::Image => "image",
            Kind::Audio(_) => "music",
            Kind::Video(_) => "film",
            _ => "file",
        }
    }
    fn current(&self, profile: &Path) -> Result<PathBuf, String> {
        if let Some(i) = self.rt.viewing {
            let id = &self.versions.get(i).ok_or("Версия не найдена")?.id;
            if !valid_id(id) {
                return Err("Неверная версия".into());
            }
            return Ok(version_dir(profile)?.join(id));
        }
        Ok(self.path.clone())
    }
    pub(crate) fn source_path(&self) -> Option<&Path> {
        (!self.capture && local(&self.path)).then_some(self.path.as_path())
    }
    pub(crate) fn has_work(&self) -> bool {
        self.remarks.iter().any(Remark::needs_work)
    }
    pub(crate) fn request_handoff(&mut self) {
        if self.has_work() {
            self.rt.handoff = Some(handoff::Selection::Card);
        }
    }
    pub(crate) fn pin(&mut self, profile: &Path) -> Result<(), String> {
        if self.dirty() {
            return Err("Сначала сохраните изменения".into());
        }
        self.snapshot(profile, false)
    }
    pub(crate) fn guest_can_close(&self) -> bool {
        !self.dirty() && !self.capture && self.draft_id.is_none() && self.rt.recovered.is_none()
    }
    pub(crate) fn guest_pin(
        &mut self,
        profile: &Path,
        file: fs::File,
        remark: bool,
    ) -> Result<(PathBuf, u64, i64), String> {
        if !self.guest_can_close() {
            return Err("unavailable".into());
        }
        let previous = self.versions.last().map(|v| (v.id.clone(), v.automatic));
        self.snapshot_file(profile, false, file)?;
        if remark && let Some(v) = self.versions.last_mut() {
            v.automatic = previous.is_none_or(|(id, automatic)| id != v.id || automatic);
        }
        let v = self.versions.last().ok_or("unavailable")?;
        Ok((
            version_dir(profile)?.join(&v.id),
            v.size,
            v.at.saturating_mul(1000),
        ))
    }
    pub(crate) fn has_snapshot(&self, file: &Path) -> bool {
        self.versions
            .iter()
            .any(|v| file.file_name() == Some(std::ffi::OsStr::new(&v.id)))
    }
    pub fn hide(&mut self) {
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(web) = &self.rt.web {
            let _ = web.set_visible(false);
        }
    }
    fn load(&mut self, profile: &Path, version: Option<usize>) -> Result<(), String> {
        if self.dirty() {
            return Err("Сохраните или отмените правки".into());
        }
        self.rt = Runtime {
            viewing: version,
            active: true,
            retired: std::mem::take(&mut self.rt.retired),
            ..Default::default()
        };
        let path = self.current(profile)?;
        if !local(&path) {
            return Err("Нужен локальный файл".into());
        }
        if version.is_none()
            && let Some(draft) = self.stored_draft(profile)?
        {
            self.rt.base = Some(draft.base);
            self.rt.recovered = Some(draft.body);
        }
        let file = material_text::regular(&path)?;
        if version.is_none() {
            self.remember_source(&file)?;
        } else {
            self.rt.size = file.metadata().map_err(|e| e.to_string())?.len();
        }
        let mut loaded_hash = None;
        match kind(&self.path) {
            Kind::Text => {
                let mut t = Text::from_file(&path, file)?;
                loaded_hash = Some(t.hash);
                t.editable &= version.is_none();
                if let Some(body) = self.rt.recovered.take() {
                    self.rt.conflict = self.rt.base != Some(t.hash) && body != t.original;
                    t.body = body;
                    self.rt.edit = t.editable && t.dirty();
                }
                self.rt.text = Some(t);
            }
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            Kind::Image if crate::preview_image::needed(mime(&self.path)) => {
                let data = material_text::read(file, 32 * 1024 * 1024)?;
                if version.is_none() {
                    use sha2::Digest;
                    loaded_hash = Some(sha2::Sha256::digest(&data).into());
                }
                self.rt.preview =
                    Some(crate::preview_image::Preview::new(mime(&self.path), &data)?);
            }
            Kind::Image => {
                let data = image_bytes(file, 32 * 1024 * 1024)?;
                if version.is_none() {
                    use sha2::Digest;
                    loaded_hash = Some(sha2::Sha256::digest(&data).into());
                }
                self.rt.image = Some(skin::Motion::from_bytes(data.into()));
            }
            _ => (),
        }
        if version.is_none() && loaded_hash.is_some() {
            if self.rt.text.is_none() {
                self.rt.image_hash = loaded_hash;
            }
            self.rt.live_version = self.versions.iter().rposition(|v| v.hash == loaded_hash);
        }
        Ok(())
    }
    fn open(&mut self, profile: &Path, v: Option<usize>) {
        if let Err(e) = self.load(profile, v) {
            self.rt.status = e;
        }
    }
    fn compare(&mut self) {
        if let Some(t) = &self.rt.text {
            let left = t.original.split('\n').collect::<Vec<_>>();
            let right = t.body.split('\n').collect::<Vec<_>>();
            self.rt.display_diff = text_diff::rows(&left, &right, 3);
            if self.rt.display_diff.is_none() {
                self.rt.status = "Слишком много строк или изменений для сравнения".into()
            }
        }
    }
    fn handoff(&self, l: usize, only: Option<&std::collections::BTreeSet<u64>>) -> String {
        let mut out = String::new();
        for (i, r) in self.remarks.iter().enumerate() {
            if !r.needs_work() || only.is_some_and(|set| !set.contains(&r.number(i))) {
                continue;
            }
            if out.is_empty() {
                out = format!(
                    "{} · {}\n",
                    ["Материал", "Material"][l],
                    self.path.display()
                );
            }
            if let Some(origin) = &r.guest {
                out.push_str(&format!("[Duo guest{}] ", origin.label()));
            }
            if let Some(v) = r.version {
                out.push_str(&format!("[v{}] ", self.version_number(v)));
            }
            if let Some([x, y]) = r.point {
                out.push_str(&format!("[{:.1}%, {:.1}%] ", x * 100., y * 100.));
            }
            if let Some([w, h]) = r.extent {
                out.push_str(&format!("[{:.1}% × {:.1}%] ", w * 100., h * 100.));
            }
            if let Some([a, b]) = r.lines {
                out.push_str(&format!("[L{a}-L{b}] "));
            }
            if let Some(anchor) = r.extra.as_ref().and_then(|d| d.anchor.as_ref()) {
                out.push_str(&format!("[{}] ", anchor.label(l)));
            }
            if let Some(reference) = r.reference() {
                out.push_str(&format!("[{}] ", reference.label(l)));
            }
            out.push_str(&r.body);
            out.push('\n');
        }
        out
    }
    fn remark_panel(&mut self, ui: &mut Ui, profile: &Path, l: usize) -> bool {
        let mut changed = false;
        let mut selected = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(self.rt.viewing.is_none(), ["Файл", "Live"][l])
                .clicked()
            {
                selected = Some(None)
            }
            for (i, v) in self.versions.iter().enumerate() {
                if ui
                    .selectable_label(
                        self.rt.viewing == Some(i),
                        format!("v{}", self.version_number(i)),
                    )
                    .on_hover_text(format!("{} B", v.size))
                    .clicked()
                {
                    selected = Some(Some(i))
                }
            }
            if ui.button(["Закрепить версию", "Pin version"][l]).clicked() {
                match self.pin(profile) {
                    Ok(()) => {
                        changed = true;
                        self.rt.status.clear()
                    }
                    Err(e) => self.rt.status = e,
                }
            }
        });
        if let Some(v) = selected {
            self.open(profile, v);
            return changed;
        }
        if let Some([a, b]) = self.rt.lines {
            ui.label(format!(
                "{} {a}–{b}",
                settings::text("remarkAnchorLines", l)
            ));
        }
        if let Some([x, y]) = self.rt.point {
            ui.label(format!("{:.1}% · {:.1}%", x * 100., y * 100.));
        }
        let editor_id = Id::new(("material-remark-editor", &self.path));
        let focused = ui.memory(|m| m.has_focus(editor_id));
        let save = focused && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
        let cancel = focused
            && !self.rt.picking
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let editor = ui.add(
            TextEdit::multiline(&mut self.rt.draft)
                .id(editor_id)
                .char_limit(2000)
                .desired_width(f32::INFINITY)
                .desired_rows(2)
                .hint_text(["Замечание", "Remark"][l]),
        );
        if std::mem::take(&mut self.rt.focus_remark) {
            editor.request_focus();
        }
        self.reference_field(ui, l);
        ui.horizontal_wrapped(|ui| {
            let label = if self.rt.editing_remark.is_some() {
                ["Сохранить", "Save"][l]
            } else {
                ["Добавить", "Add"][l]
            };
            let can_save = !self.rt.picking && !self.rt.draft.trim().is_empty();
            if ui.add_enabled(can_save, Button::new(label)).clicked() || can_save && save {
                if self.rt.choice.is_some() {
                    self.rt.save_reference = true;
                } else {
                    match self.add_remark(profile) {
                        Ok(()) => changed = true,
                        Err(e) => self.rt.status = e,
                    }
                }
            }
            if ui
                .button(["Скопировать для агента", "Copy for agent"][l])
                .clicked()
            {
                ui.ctx().copy_text(self.handoff(l, None))
            }
            if cancel
                || (!self.rt.draft.is_empty()
                    || self.rt.editing_remark.is_some()
                    || self.rt.choice.is_some())
                    && ui.button(["Отменить", "Discard draft"][l]).clicked()
            {
                self.rt.draft.clear();
                self.rt.choice = None;
                self.rt.picking = false;
                self.rt.editing_remark = None;
                self.rt.point = None;
                self.rt.extent = None;
                self.rt.lines = None;
            }
        });
        let mut remove = None;
        for (i, r) in self.remarks.iter_mut().enumerate() {
            ui.horizontal_wrapped(|ui| {
                let mut label = format!("#{}", r.number(i));
                if let Some(origin) = &r.guest {
                    label.push_str([" · гость Duo", " · Duo guest"][l]);
                    label.push_str(&origin.label());
                }
                if r.status() != "remarkStatusOpen" {
                    label.push_str(&format!(" · {}", settings::text(r.status(), l)));
                }
                if let Some(anchor) = r.extra.as_ref().and_then(|d| d.anchor.as_ref()) {
                    label.push_str(&format!(" · {}", anchor.label(l)));
                }
                if let Some([start, end]) = r.lines {
                    label.push_str(&format!(
                        " · {}",
                        annotations::Anchor::Lines { start, end }.label(l)
                    ));
                }
                if let Some(version) = r.version
                    && self
                        .rt
                        .viewing
                        .or(self.rt.live_version)
                        .is_some_and(|n| n != version)
                {
                    label.push_str(&format!(" · {}", settings::text("remarkOlderVersion", l)));
                }
                let mut accepted = r.done;
                if ui.checkbox(&mut accepted, label).changed() {
                    r.resolve(accepted);
                    changed = true
                }
                if r.sent && ui.small_button(["Вернуть", "Reopen"][l]).clicked() {
                    r.resolve(false);
                    changed = true
                }
                if self.rt.deleting_remark == Some(i) {
                    if ui.small_button(["Отмена", "Cancel"][l]).clicked() {
                        self.rt.deleting_remark = None
                    }
                    if ui.small_button(["Удалить", "Delete"][l]).clicked() {
                        remove = Some(i)
                    }
                } else {
                    if r.needs_work()
                        && ui
                            .small_button(settings::text("handoffSendToAgent", l))
                            .clicked()
                    {
                        self.rt.handoff = Some(handoff::Selection::One(i));
                    }
                    if ui
                        .add_enabled(
                            self.rt.draft.is_empty()
                                && !self.rt.picking
                                && self.rt.choice.is_none()
                                && r.needs_work(),
                            Button::new(["Править", "Edit"][l]).small(),
                        )
                        .clicked()
                    {
                        self.rt.editing_remark = Some(i);
                        self.rt.focus_remark = true;
                        self.rt.draft = r.body.clone();
                    }
                    if ui.small_button("×").clicked() {
                        self.rt.deleting_remark = Some(i);
                    }
                }
            });
            ui.label(&r.body);
            if let Some(label) = r.guest.as_ref().and_then(|g| g.reference_label(l)) {
                ui.weak(label);
            }
            if let Some(d) = &r.extra {
                d.show(ui, l);
            }
            ui.separator();
        }
        if let Some(i) = remove {
            self.rt.refresh_links |= self.remarks.remove(i).reference().is_some();
            self.rt.deleting_remark = None;
            self.rt.editing_remark = self
                .rt
                .editing_remark
                .and_then(|n| (n != i).then_some(n.saturating_sub(usize::from(n > i))));
            changed = true;
        }
        changed
    }
    fn clipboard_image(&self, profile: &Path) -> Result<image::DynamicImage, String> {
        if let Some(png) = &self.rt.converted {
            return image::load_from_memory_with_format(png, image::ImageFormat::Png)
                .map_err(|e| e.to_string());
        }
        let bytes = image_bytes(
            material_text::regular(&self.current(profile)?)?,
            32 * 1024 * 1024,
        )?;
        image::load_from_memory(&bytes).map_err(|e| e.to_string())
    }
    #[cfg(feature = "visual-tests")]
    pub fn verify_image_copy(&self, profile: &Path) {
        let image = self.clipboard_image(profile).unwrap().to_rgb8();
        assert_eq!(image.dimensions(), (96, 64));
        let [r, g, b] = image.get_pixel(20, 20).0;
        assert!(r < 36 && g > 210 && b < 36);
    }
    fn copy_image_button(&mut self, ui: &mut Ui, profile: &Path, l: usize) {
        if ui
            .small_button(["Копировать изображение", "Copy image"][l])
            .clicked()
        {
            let image = self.clipboard_image(profile);
            match image {
                Ok(data) => {
                    let rgba = data.to_rgba8();
                    ui.ctx().copy_image(ColorImage::from_rgba_unmultiplied(
                        [rgba.width() as usize, rgba.height() as usize],
                        &rgba,
                    ));
                }
                Err(e) => self.rt.status = e,
            }
        }
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        frame: &eframe::Frame,
        profile: &Path,
        enabled: bool,
        (z, colors, l): (f32, controls::Palette, usize),
    ) -> bool {
        let mut changed = false;
        let headed = std::mem::take(&mut self.rt.headed);
        if std::mem::take(&mut self.rt.pending_open) {
            self.open(profile, None)
        }
        if !self.rt.active {
            if ui
                .button(["Открыть материал", "Open material"][l])
                .clicked()
            {
                self.open(profile, None)
            }
            ui.weak(self.path.display().to_string());
            return false;
        }
        if !self.rt.fonts_checked
            && let Some(text) = &self.rt.text
        {
            crate::fonts::ensure(ui.ctx(), text.body.chars());
            self.rt.fonts_checked = true;
        }
        changed |= self.refresh_source(ui.ctx(), profile, l);
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(result) =
            crate::preview_image::Preview::poll(&mut self.rt.preview, frame, ui.ctx())
        {
            match result {
                Ok(png) => {
                    self.rt.image = Some(skin::Motion::from_bytes(png.clone()));
                    self.rt.converted = Some(png);
                }
                Err(e) => self.rt.status = e,
            }
        }
        self.reference_target(ui, l);
        if self.rt.details && (ui.max_rect().width() < 340. || ui.max_rect().height() < 220.) {
            self.hide();
            if let Some(image) = &mut self.rt.image {
                image.custom(
                    ui.painter(),
                    ui.max_rect(),
                    &json!({"fit":"contain"}),
                    true,
                    1.,
                    None,
                );
            }
            let mut open = true;
            Window::new(["Замечания и версии", "Remarks and versions"][l])
                .id(ui.id().with("compact-remarks"))
                .open(&mut open)
                .collapsible(false)
                .default_width(390.)
                .default_height(300.)
                .vscroll(true)
                .show(ui.ctx(), |ui| {
                    if self.rt.image.is_some() {
                        self.copy_image_button(ui, profile, l)
                    }
                    if !self.rt.status.is_empty() {
                        ui.colored_label(Color32::LIGHT_RED, &self.rt.status);
                    }
                    changed |= self.remark_panel(ui, profile, l);
                });
            if !open {
                self.rt.details = false;
            }
            return changed;
        }
        let dirty = self.rt.text.as_ref().is_some_and(Text::dirty);
        let edit_id = ui.id().with(("material-editor", self.rt.page));
        if !headed || self.rt.details || self.rt.edit || dirty {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .small_button(if self.rt.details {
                        ["Назад", "Back"][l].to_string()
                    } else {
                        format!(
                            "{} · {}",
                            ["Замечания", "Remarks"][l],
                            self.remarks.iter().filter(|r| r.needs_work()).count()
                        )
                    })
                    .clicked()
                {
                    self.rt.details = !self.rt.details
                }
                if !self.capture
                    && ui
                        .small_button(["Путь", "Path"][l])
                        .on_hover_text(self.path.display().to_string())
                        .clicked()
                {
                    ui.ctx().copy_text(self.path.display().to_string());
                }
                if ui
                    .add_enabled(
                        !self.dirty(),
                        crate::skin::glyph_button("rotate-cw", ["Перезагрузить", "Reload"][l], 20.),
                    )
                    .clicked()
                {
                    self.open(profile, self.rt.viewing);
                }
                if let Some(t) = &mut self.rt.text
                    && t.editable
                    && !self.rt.details
                {
                    if ui
                        .small_button(if self.rt.edit {
                            ["Просмотр", "View"][l]
                        } else {
                            ["Править", "Edit"][l]
                        })
                        .clicked()
                    {
                        self.rt.edit = !self.rt.edit;
                        self.rt.display_diff = None;
                    }
                    let save_shortcut =
                        self.rt.edit && ui.memory(|m| m.has_focus(edit_id)) && save_chord(ui);
                    if dirty
                        && !self.rt.conflict
                        && (ui
                            .small_button(settings::text("materialTextSave", l))
                            .clicked()
                            || save_shortcut)
                    {
                        self.rt.action = Some(Action::Save);
                    }
                    if dirty
                        && ui
                            .small_button(settings::text("materialTextDiscard", l))
                            .clicked()
                    {
                        self.rt.confirm_discard = true;
                    }
                    if dirty
                        && ui
                            .small_button(crate::settings::text("compareDifference", l))
                            .clicked()
                    {
                        if self.rt.display_diff.is_none() {
                            self.compare()
                        } else {
                            self.rt.display_diff = None
                        }
                    }
                }
                if self.rt.image.is_some() {
                    self.copy_image_button(ui, profile, l);
                    if !headed {
                        ui.toggle_value(&mut self.rt.marking, ["Точка", "Pin"][l]);
                    }
                }
            });
        }
        if self.rt.watch.missing || self.rt.details {
            self.relink_button(ui, l);
        }
        if self.rt.marking && self.rt.text.is_some() {
            ui.weak(
                [
                    "Выберите номер строки. Shift расширяет диапазон.",
                    "Choose a line number. Hold Shift to extend.",
                ][l],
            );
            if let Some([a, b]) = self.rt.lines
                && ui
                    .button(format!("{} {a}–{b}", settings::text("remarkAdd", l)))
                    .clicked()
            {
                self.rt.details = true;
                self.rt.marking = false;
            }
        }
        if let Some(draft) = &self.rt.recovered {
            ui.label(settings::text("materialTextDraftBanner", l));
            if ui
                .button(["Скопировать черновик", "Copy draft"][l])
                .clicked()
            {
                ui.ctx().copy_text(draft.clone());
            }
        }
        if self.rt.confirm_discard {
            ui.horizontal_wrapped(|ui| {
                ui.label(["Отменить правки?", "Discard changes?"][l]);
                if ui.button(["Отмена", "Cancel"][l]).clicked() {
                    self.rt.confirm_discard = false
                }
                if ui
                    .button(settings::text("materialTextDiscard", l))
                    .clicked()
                {
                    self.rt.action = Some(Action::Discard)
                }
            });
        }
        if self.rt.conflict {
            ui.colored_label(
                Color32::LIGHT_RED,
                settings::text("materialTextConflict", l),
            );
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(settings::text("materialTextKeepMine", l))
                    .clicked()
                {
                    self.rt.action = Some(Action::Rebase)
                }
                if ui
                    .button(settings::text("materialTextTakeDisk", l))
                    .clicked()
                {
                    self.rt.confirm_discard = true
                }
            });
        }
        if self.rt.allow_unversioned
            && ui
                .small_button(settings::text("materialTextSaveUnkept", l))
                .clicked()
        {
            self.rt.action = Some(Action::SaveWithoutVersion)
        }
        if let Some(reason) = self.rt.text.as_ref().and_then(|t| t.read_only) {
            ui.weak(settings::text(reason, l));
        }
        if !self.rt.status.is_empty() {
            ui.colored_label(Color32::LIGHT_RED, &self.rt.status);
        }
        if self.rt.details {
            self.hide();
            ScrollArea::vertical().show(ui, |ui| changed |= self.remark_panel(ui, profile, l));
        } else if let Some(t) = &mut self.rt.text {
            if let Some(rows) = &self.rt.display_diff {
                let before = t.original.split('\n').collect::<Vec<_>>();
                let after = t.body.split('\n').collect::<Vec<_>>();
                ScrollArea::both().show_rows(ui, 16., rows.len(), |ui, range| {
                    for i in range {
                        let (prefix, line, color) = match rows[i] {
                            Row::Same(a, _) => {
                                (format!(" {a} "), before[a - 1], Color32::LIGHT_GRAY)
                            }
                            Row::Added(b) => (format!("+{b} "), after[b - 1], Color32::LIGHT_GREEN),
                            Row::Removed(a) => {
                                (format!("-{a} "), before[a - 1], Color32::LIGHT_RED)
                            }
                            Row::Skip(n) => (format!("⋯ {n}"), "", Color32::GRAY),
                        };
                        ui.label(
                            RichText::new(format!(
                                "{prefix}{}",
                                line.chars().take(1500).collect::<String>()
                            ))
                            .monospace()
                            .color(color),
                        );
                    }
                });
            } else if self.rt.edit && t.editable {
                if edit_text(ui, t, &mut self.rt.page, &mut self.rt.page_ends) {
                    self.rt.source = None;
                    self.schedule_draft();
                }
            } else {
                let source = self.rt.source.get_or_insert_with(|| {
                    crate::files::preview::Source::new(ui.ctx(), &self.path, t.body.clone(), false)
                });
                let lines = self
                    .rt
                    .picker
                    .as_ref()
                    .and_then(|p| p.lines)
                    .or(self.rt.lines)
                    .or_else(|| {
                        self.remarks
                            .iter()
                            .find(|r| {
                                !r.done
                                    && r.lines.is_some()
                                    && (r.version == self.rt.viewing
                                        || self.rt.viewing.is_none()
                                            && r.version == self.rt.live_version)
                            })
                            .and_then(|r| r.lines)
                    });
                if let Some(line) = source.show(ui, ui.id().with("text"), false, z, colors, lines) {
                    if let Some(picker) = &mut self.rt.picker {
                        let from = if ui.input(|i| i.modifiers.shift) {
                            picker.lines.map_or(line, |r| r[0])
                        } else {
                            line
                        };
                        picker.lines = Some([from.min(line), from.max(line)]);
                        return changed;
                    }
                    let from = if ui.input(|i| i.modifiers.shift) {
                        self.rt.lines.map_or(line, |r| r[0])
                    } else {
                        line
                    };
                    self.rt.lines = Some([line.min(from), line.max(from)]);
                    self.rt.marking = true;
                }
            }
        } else if let Some(image) = &mut self.rt.image {
            let r = ui.available_rect_before_wrap();
            image.custom(
                ui.painter(),
                r,
                &json!({"fit":"contain"}),
                !enabled,
                1.,
                None,
            );
            let photo = image.bounds(r);
            self.image_anchors(ui, photo);
        } else {
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            if self.rt.preview.is_some() {
                ui.spinner();
                return changed;
            }
            self.player(ui, frame, profile, enabled, l)
        }
        changed
    }
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    fn player(
        &mut self,
        ui: &mut Ui,
        frame: &eframe::Frame,
        profile: &Path,
        enabled: bool,
        l: usize,
    ) {
        let mime = match kind(&self.path) {
            Kind::Audio(m) | Kind::Video(m) => m,
            _ => {
                ui.weak(format!(
                    "{} · {} B",
                    ["Нет предпросмотра", "No preview"][l],
                    self.rt.size
                ));
                return;
            }
        };
        if !enabled {
            self.hide();
            ui.weak(["Выберите карточку", "Select this card"][l]);
            return;
        }
        #[cfg(feature = "visual-tests")]
        let auto = std::mem::take(&mut self.rt.autostart);
        #[cfg(not(feature = "visual-tests"))]
        let auto = false;
        if self.rt.web.is_none()
            && (auto
                || ui
                    .button(["Открыть проигрыватель", "Open player"][l])
                    .clicked())
        {
            match self
                .current(profile)
                .and_then(|p| material_text::regular(&p))
                .and_then(|f| material_media::open(frame, f, mime, self.rt.size))
            {
                Ok(web) => self.rt.web = Some(web),
                Err(e) => self.rt.status = e,
            }
        }
        if let Some(web) = self.rt.web.as_ref() {
            let rect = ui.available_rect_before_wrap().intersect(ui.clip_rect());
            if !rect.is_positive() {
                self.hide();
                return;
            }
            if let Err(e) = material_media::display(web, ui.ctx(), rect) {
                self.rt.status = e;
                self.rt.web = None
            }
        }
    }
    #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
    fn player(&mut self, ui: &mut Ui, _: &eframe::Frame, _: &Path, _: bool, l: usize) {
        ui.weak(
            [
                "Предпросмотр недоступен в этой сборке",
                "No preview in this build",
            ][l],
        );
    }
}

fn save_chord(ui: &Ui) -> bool {
    ui.input_mut(|i|{
        let Some(index)=i.events.iter().position(|e|{
            matches!(e,Event::Key{key,physical_key,modifiers,pressed:true,repeat:false,..}
                if physical_key.unwrap_or(*key)==Key::S && modifiers.command && !modifiers.shift && !modifiers.alt)
        }) else {return false};
        i.events.remove(index);
        true
    })
}

fn edit_text(ui: &mut Ui, t: &mut Text, page: &mut usize, ends: &mut Vec<usize>) -> bool {
    // Each page has its own undo history. Never pull bytes from its neighbour after an edit.
    if ends.is_empty() {
        ends.extend(
            (CHUNK..t.body.len())
                .step_by(CHUNK)
                .map(|i| t.body.floor_char_boundary(i)),
        );
        ends.push(t.body.len());
        for page in 0..ends.len() {
            let id = ui.id().with(("material-editor", page));
            if let Some(mut state) = TextEdit::load_state(ui.ctx(), id) {
                state.clear_undoer();
                TextEdit::store_state(ui.ctx(), id, state);
            }
        }
    }
    let pages = ends.len();
    *page = (*page).min(pages - 1);
    if pages > 1 {
        ui.horizontal(|ui| {
            if ui.small_button("‹").clicked() {
                *page = page.saturating_sub(1)
            }
            ui.label(format!("{} / {pages}", *page + 1));
            if ui.small_button("›").clicked() {
                *page = (*page + 1).min(pages - 1)
            }
        });
    }
    let edit_id = ui.id().with(("material-editor", *page));
    let start = if *page == 0 { 0 } else { ends[*page - 1] };
    let end = ends[*page];
    ScrollArea::vertical()
        .id_salt(*page)
        .show(ui, |ui| {
            let widget = |ui: &mut Ui, text: &mut dyn TextBuffer| {
                ui.add(
                    TextEdit::multiline(text)
                        .id(edit_id)
                        .font(FontId::monospace(13.))
                        .frame(false)
                        .desired_width(f32::INFINITY),
                )
            };
            if t.editable {
                if pages == 1 {
                    let changed = widget(ui, &mut t.body).changed();
                    ends[0] = t.body.len();
                    changed
                } else {
                    let mut chunk = t.body[start..end].to_string();
                    if widget(ui, &mut chunk).changed() {
                        t.body.replace_range(start..end, &chunk);
                        for offset in &mut ends[*page..] {
                            *offset = *offset - (end - start) + chunk.len();
                        }
                        true
                    } else {
                        false
                    }
                }
            } else {
                widget(ui, &mut &t.body[start..end]);
                false
            }
        })
        .inner
}

impl Card {
    pub(crate) fn set_material(&mut self, path: PathBuf, open: Option<&Path>) {
        self.name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.dir = path.parent().unwrap_or(Path::new("/")).into();
        self.wh = dimensions(kind(&path), &path);
        let mut m = Material::new(path);
        if let Some(profile) = open {
            m.open(profile, None)
        } else {
            m.rt.pending_open = true;
        }
        self.material = Some(Box::new(m));
    }
}

impl Canvas {
    pub(crate) fn add_materials(&mut self, ctx: &Context, paths: Vec<PathBuf>, at: Option<Pos2>) {
        let mut point = at.map(|p| ((p - self.origin) / self.w.zoom).to_pos2());
        let first = point.map_or(0., |p| p.x);
        let mut column = 0;
        let mut height = 0f32;
        let mut count = self.w.cards.iter().filter(|c| c.material.is_some()).count();
        for path in paths {
            if count >= MAX_FILES || self.w.card_count() >= crate::workspace::MAX_CARDS {
                self.error = "Достигнут лимит карточек".into();
                break;
            }
            if !local(&path) {
                self.error = "Нужен локальный абсолютный путь".into();
                continue;
            }
            let Some(path) = path.canonicalize().ok().filter(|p| local(p)) else {
                self.error = "Файл недоступен".into();
                continue;
            };
            let folder = path.is_dir();
            if !folder && let Err(e) = material_text::regular(&path) {
                self.error = e;
                continue;
            }
            if let Some(existing) = self
                .w
                .cards
                .iter()
                .find(|c| c.material.as_ref().is_some_and(|m| m.path == path))
            {
                self.jump = Some(existing.id);
                continue;
            }
            let Some(id) = self.w.add(FILES, ctx) else {
                self.error = "Невозможно добавить карточку".into();
                break;
            };
            let c = self.w.cards.last_mut().unwrap();
            if folder {
                c.name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                c.dir = path;
            } else {
                c.set_material(path, (at.is_none() || column == 0).then_some(&self.path));
                count += 1;
            }
            if let Some(p) = point.as_mut() {
                c.xy = (*p).into();
                height = height.max(c.wh[1]);
                p.x += c.wh[0] + 24.;
                column += 1;
                if column == 4 {
                    p.x = first;
                    p.y += height + 24.;
                    column = 0;
                    height = 0.;
                }
            } else {
                self.jump = Some(id);
            }
            self.focus = Some(id);
            self.changed(ctx);
        }
    }
    pub(crate) fn dirty_materials(&self) -> bool {
        self.w
            .cards
            .iter()
            .any(|c| c.material.as_deref().is_some_and(Material::unsaved))
    }
    pub(crate) fn dirty_materials_for_close(&self) -> bool {
        if self.quitting {
            return self.dirty_materials();
        }
        self.w.cards.iter().any(|c| {
            self.close == Some(c.id) && c.material.as_deref().is_some_and(Material::unsaved)
        })
    }
    pub(crate) fn drop_target(&self, at: Pos2) -> Option<&Card> {
        if let Some(id) = self.full {
            return self
                .w
                .cards
                .iter()
                .find(|c| c.id == id && crate::border::terminal(c));
        }
        self.w.terminal_at(self.origin, at)
    }
    pub(crate) fn paste_paths(
        &mut self,
        id: u64,
        started: Instant,
        paths: &[PathBuf],
    ) -> Result<(), String> {
        let c = self
            .w
            .cards
            .iter()
            .find(|c| {
                c.id == id
                    && c.session
                        .as_ref()
                        .is_some_and(|s| s.started == started && !s.closed())
            })
            .ok_or("Terminal closed")?;
        let text = drop_text(paths, cfg!(windows)).ok_or_else(|| {
            settings::text(
                "terminalFileDropFailed",
                usize::from(self.w.prefs["locale"] == "en"),
            )
            .to_string()
        })?;
        control::send_text(c, &text, false)?;
        self.focus = Some(id);
        self.find = None;
        Ok(())
    }
    pub(crate) fn material_drop(&mut self, ctx: &Context) {
        if self.modal() {
            return;
        }
        let (paths, at) = ctx.input(|i| {
            (
                i.raw
                    .dropped_files
                    .iter()
                    .filter_map(|f| f.path.clone())
                    .take(MAX_FILES + 1)
                    .collect::<Vec<_>>(),
                i.pointer.latest_pos(),
            )
        });
        if paths.is_empty() {
            return;
        }
        if paths.len() > MAX_FILES {
            self.error = ["Слишком много файлов", "Too many files"]
                [usize::from(self.w.prefs["locale"] == "en")]
            .into();
            return;
        }
        if let Some(c) = at.and_then(|pos| self.drop_target(pos)) {
            if let Some(s) = c.session.as_ref().filter(|s| !s.closed())
                && let Err(e) = self.paste_paths(c.id, s.started, &paths)
            {
                self.error = e;
            }
        } else if self.full.is_none() {
            self.add_materials(ctx, paths, at);
        }
    }
}

impl Workspace {
    pub(crate) fn terminal_at(&self, origin: Pos2, at: Pos2) -> Option<&Card> {
        let point = ((at - origin) / self.zoom).to_pos2();
        if crate::plugins::layers(&self.prefs).any(|(_, area)| area.contains(point)) {
            return None;
        }
        self.cards
            .iter()
            .rev()
            .find(|c| c.rect().contains(point))
            .filter(|c| crate::border::terminal(c))
    }
}
// Same host-default shell quoting and trailing space as terminalFileDrop.ts.
pub(crate) fn drop_text(paths: &[PathBuf], windows: bool) -> Option<String> {
    let mut output = String::new();
    for path in paths {
        if !path.is_absolute() {
            return None;
        }
        let raw = path.to_str()?;
        if raw.chars().any(char::is_control) {
            return None;
        }
        let raw = if windows {
            if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
                std::borrow::Cow::Owned(format!(r"\\{unc}"))
            } else {
                std::borrow::Cow::Borrowed(raw.strip_prefix(r"\\?\").unwrap_or(raw))
            }
        } else {
            std::borrow::Cow::Borrowed(raw)
        };
        output.push('\'');
        output.push_str(&raw.replace('\'', if windows { "''" } else { r#"'"'"'"# }));
        output.push_str("' ");
        if output.len() > 256 * 1024 {
            return None;
        }
    }
    (!output.is_empty()).then_some(output)
}
#[test]
fn native_drop_is_quoted_and_never_submitted() {
    let path = std::env::temp_dir().join("mock space ' file 你好");
    let files = vec![path.clone(), path.clone()];
    let unix = drop_text(&files, false).unwrap();
    assert!(unix.contains(r#"mock space '"'"' file 你好' "#));
    assert!(
        drop_text(&files, true)
            .unwrap()
            .contains("mock space '' file 你好' ")
    );
    assert_eq!(unix, drop_text(&files[..1], false).unwrap().repeat(2));
    assert!(!unix.contains(['\r', '\n']));
    assert!(drop_text(&[], false).is_none());
    assert!(drop_text(&[path.join("file\nfoo")], false).is_none());
    assert!(drop_text(&[PathBuf::from("foo")], false).is_none());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audit_undo_page_one_preserves_first_byte_of_page_two() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("pages.txt");
        let key = |key, modifiers| Event::Key {
            key,
            modifiers,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
        };
        for (count, tail) in [(CHUNK, "BC"), (CHUNK - 1, "🦀Ж你")] {
            let original = "A".repeat(count) + tail;
            fs::write(&path, &original).unwrap();
            let mut t = Text::open(&path).unwrap();
            let ctx = Context::default();
            let mut ends = vec![];
            let frame = |t: &mut Text, ends: &mut Vec<usize>, mut page: usize, time, events| {
                let input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 600.))),
                    time: Some(time),
                    events,
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        let id = ui.id().with(("material-editor", page));
                        ui.memory_mut(|m| m.request_focus(id));
                        edit_text(ui, t, &mut page, ends);
                    });
                });
            };
            let undo = || vec![key(Key::Z, Modifiers::COMMAND)];
            let delete = vec![key(Key::Backspace, Modifiers::NONE)];
            frame(&mut t, &mut ends, 0, 0.0, vec![]);
            frame(&mut t, &mut ends, 0, 0.1, delete);
            assert!(t.body == original[1..]);
            frame(&mut t, &mut ends, 1, 0.2, vec![Event::Text("✓".into())]);
            frame(&mut t, &mut ends, 0, 0.3, undo());
            assert!(t.body == original.clone() + "✓");
            frame(&mut t, &mut ends, 1, 0.4, undo());
            assert!(t.body == original);
            fs::write(&path, "external replacement").unwrap();
            t = Text::open(&path).unwrap();
            ends.clear();
            frame(&mut t, &mut ends, 0, 0.5, undo());
            assert_eq!(t.body, "external replacement");
        }
    }

    #[test]
    fn snapshots_are_read_only_and_independent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("demo.rs");
        let profile = dir.path().join("workspace.json");
        fs::write(&path, "one").unwrap();
        let mut m = Material::new(path.clone());
        m.load(&profile, None).unwrap();
        m.pin(&profile).unwrap();
        fs::write(&path, "two").unwrap();
        m.load(&profile, Some(0)).unwrap();
        let t = m.rt.text.as_ref().unwrap();
        assert_eq!(t.body, "one");
        assert!(!t.editable);
        m.remarks.push(Remark {
            extra: None,
            guest: None,
            body: "note".into(),
            version: Some(0),
            sent: false,
            lines: None,
            extent: None,
            point: Some([0.12, 0.8]),
            done: false,
        });
        assert!(m.handoff(1, None).contains("[v1] [12.0%, 80.0%] note"));
        m.load(&profile, None).unwrap();
        let t = m.rt.text.as_mut().unwrap();
        assert_eq!(t.body, "two");
        t.body.push_str(" edited");
        assert!(m.pin(&profile).is_err());
        assert!(m.load(&profile, None).is_err());
        assert!(m.dirty());
        assert_eq!(fs::read_to_string(path).unwrap(), "two");
        m.versions[0].id = "../test".into();
        assert!(!m.valid());
    }
    #[test]
    fn duo_metadata_never_includes_local_paths_or_draft_content() {
        let root = tempfile::tempdir().unwrap();
        let mut m = Material::new(root.path().join("private-parent").join("hello.RS"));
        m.rt.draft = "untouched remark".into();
        m.draft_id = Some("c".repeat(32));
        let meta = m.duo_metadata("card");
        assert_eq!(meta["name"], "hello.RS");
        assert_eq!(meta["mimeType"], "text/x-rust");
        assert!(
            meta["location"].is_null() && meta["draft"].is_null() && meta["versions"] == json!([])
        );
        assert!(
            !meta.to_string().contains("private-parent") && !meta.to_string().contains("untouched")
        );
    }
    #[test]
    fn recognizes_material_types() {
        for (name, w, h) in [
            ("a.txt", 520., 400.),
            ("a.MP4", 560., 380.),
            ("song.ogg", 420., 170.),
            ("b.pdf", 360., 230.),
            ("binary", 360., 230.),
        ] {
            assert_eq!(dimensions(kind(Path::new(name)), Path::new(name)), [w, h]);
        }
    }
}

fn local(path: &Path) -> bool {
    let s = path.to_string_lossy();
    if !path.is_absolute() || s.chars().any(char::is_control) || s.starts_with("//") {
        return false;
    }
    #[cfg(windows)]
    return matches!(path.components().next(),Some(std::path::Component::Prefix(p))
        if matches!(p.kind(),std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)));
    #[cfg(not(windows))]
    !(cfg!(target_os = "macos") && (s.starts_with("/net/") || s.starts_with("/Network/")))
}
fn local_paths(text: &str) -> Vec<PathBuf> {
    let mut paths = vec![];
    for raw in text.lines().filter(|s| !s.trim().is_empty()) {
        // Absolute Unix paths can end with significant spaces. Keep URI parsing separate.
        let line = if cfg!(unix) && raw.trim_start().starts_with('/') {
            raw.trim_start()
        } else {
            raw.trim()
        };
        if paths.len() == 16 {
            return vec![];
        }
        let path = if line.starts_with("file://") {
            let Ok(uri) = url::Url::parse(line) else {
                return vec![];
            };
            if !matches!(uri.host_str(), None | Some("localhost"))
                || !uri.username().is_empty()
                || uri.password().is_some()
                || uri.query().is_some()
                || uri.fragment().is_some()
            {
                return vec![];
            }
            let Ok(path) = uri.to_file_path() else {
                return vec![];
            };
            path
        } else {
            PathBuf::from(line)
        };
        if !local(&path) {
            return vec![];
        }
        paths.push(path);
    }
    paths
}

fn capture_png(profile: &Path, pixels: arboard::ImageData<'_>) -> Result<PathBuf, String> {
    let (w, h) = (pixels.width, pixels.height);
    if w == 0
        || h == 0
        || w.max(h) > 8192
        || w * h > 8 * 1024 * 1024
        || pixels.bytes.len() != w * h * 4
    {
        return Err("Некорректный размер изображения".into());
    }
    let dir = version_dir(profile)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    image::write_buffer_with_format(
        tmp.as_file_mut(),
        &pixels.bytes,
        w as u32,
        h as u32,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    let mut used = 0u64;
    for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_type().map_err(|e| e.to_string())?.is_file() {
            used = used.saturating_add(entry.metadata().map_err(|e| e.to_string())?.len());
        }
    }
    if used > MAX_STORAGE {
        return Err("Лимит хранилища 1 ГиБ".into());
    }
    let path = dir.join(format!("clip-{}.png", storage::id()?));
    tmp.persist_noclobber(&path)
        .map_err(|e| e.error.to_string())?;
    Ok(path)
}
impl Canvas {
    pub fn clipboard_material(&mut self, ctx: &Context, at: Pos2) -> Result<(), String> {
        let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        let mut files = clipboard.get().file_list().unwrap_or_default();
        if files.is_empty()
            && let Ok(text) = clipboard.get_text()
        {
            files = local_paths(&text);
        }
        if files.len() > MAX_FILES || !files.iter().all(|p| local(p)) {
            return Err("Нужен список локальных файлов".into());
        }
        if !files.is_empty() {
            self.add_materials(ctx, files, Some(at));
            return Ok(());
        }
        if self.w.card_count() >= crate::workspace::MAX_CARDS
            || self.w.cards.iter().filter(|c| c.material.is_some()).count() >= MAX_FILES
        {
            return Err("Достигнут лимит карточек".into());
        }
        let image = clipboard
            .get_image()
            .map_err(|_| "Нет изображения или пути к файлу в буфере обмена")?;
        let path = capture_png(&self.path, image)?;
        let count = self.w.cards.len();
        self.add_materials(ctx, vec![path.clone()], Some(at));
        if let Some(card) = self.w.cards.get_mut(count)
            && let Some(m) = &mut card.material
        {
            m.capture = true;
            card.name = format!(
                "clipboard-{}.png",
                chrono::Local::now().format("%Y%m%d-%H%M%S")
            );
        } else {
            fs::remove_file(path).map_err(|e| e.to_string())?;
            return Err("Не удалось добавить изображение".into());
        }
        Ok(())
    }
}

#[test]
fn clipboard_png_stores_exact_rgba_in_a_private_file_and_rejects_bad_shapes() {
    use std::borrow::Cow;
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("index.json");
    let bytes = [255, 34, 0, 127, 0, 80, 200, 255];
    let sample = |width| arboard::ImageData {
        width,
        height: 1,
        bytes: Cow::Borrowed(&bytes),
    };
    assert!(capture_png(&profile, sample(3)).is_err());
    assert!(capture_png(&profile, sample(usize::MAX)).is_err());
    let file = capture_png(&profile, sample(2)).unwrap();
    assert_eq!(image::open(&file).unwrap().to_rgba8().as_raw(), &bytes);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o077, 0);
    }
    let canonical = dir.path().join("file with spaces.txt");
    assert_eq!(
        local_paths(url::Url::from_file_path(&canonical).unwrap().as_str()),
        vec![canonical]
    );
    assert!(local_paths("file://remote/share/name.txt").is_empty());
    assert!(local_paths("file:///tmp/bad%00.txt").is_empty());
}

#[test]
fn clipboard_paths_require_a_small_local_list() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(local_paths(dir.path().to_str().unwrap()).len(), 1);
    assert!(local_paths("read me").is_empty());
    assert!(local_paths("//not-a-local-path/file").is_empty());
    assert!(local_paths(format!("{}\n", dir.path().display()).repeat(17).as_str()).is_empty());
}

#[cfg(unix)]
#[test]
fn plain_clipboard_path_preserves_trailing_spaces() {
    let dir = tempfile::tempdir().unwrap();
    let note = dir.path().join("note.txt ");
    fs::write(&note, b"first").unwrap();
    fs::write(dir.path().join("note.txt"), b"second").unwrap();
    let text = format!("{}\r\n", note.display());
    assert_eq!(local_paths(&text), vec![note]);
}
