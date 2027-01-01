//! Local terminal skins. Parse a closed graphics language, never inject a stylesheet into a webview.
mod css;
mod paint;
#[cfg(test)]
mod tests;

use super::*;
use crate::{files::shared::verified, material_text};
pub(crate) use paint::Frame;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Instant,
};

const LIMIT: usize = 100;
const MANIFEST: usize = 4096;
const MAX_CSS: usize = 64 * 1024;
const INTERVAL: Duration = Duration::from_millis(650);
type Checked<T> = Result<T, &'static str>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    schema_version: u8,
    kind: String,
    id: String,
    name: String,
}
struct Skin {
    name: String,
    revision: String,
    css: String,
    style: css::Sheet,
}
#[derive(Clone, Default)]
struct Entry {
    good: Option<Arc<Skin>>,
    error: Option<&'static str>,
}
#[derive(Default, Clone)]
struct Index {
    rows: BTreeMap<String, Entry>,
    failed: bool,
    loaded: bool,
}

fn slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.split('-').all(|piece| {
            !piece.is_empty()
                && piece
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}
pub(crate) fn valid(id: &str) -> bool {
    id.strip_prefix("custom:").is_some_and(slug)
}
pub(crate) fn fallback(id: &str) -> &str {
    if id.starts_with("custom:") {
        "classic"
    } else {
        id
    }
}

fn folder(path: &Path) -> Checked<PathBuf> {
    let meta = fs::symlink_metadata(path).map_err(|_| "Skin folder is unavailable")?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err("Skin folder cannot be a link");
        }
    }
    if !meta.is_dir() || meta.is_symlink() {
        return Err("Skin folder must be a real directory");
    }
    path.canonicalize()
        .map_err(|_| "Skin folder is unavailable")
}

fn read(dir: &Path, file: &str, limit: usize) -> Checked<String> {
    let (_, f) = verified(dir, file).map_err(|_| "Required file unavailable or linked")?;
    let data =
        material_text::read(f, limit).map_err(|_| "Skin file is too large or unavailable")?;
    let mut text = String::from_utf8(data).map_err(|_| "Invalid UTF-8")?;
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    Ok(text)
}

fn load(root: &Path, slug: &str, last: Option<&Arc<Skin>>) -> Checked<Arc<Skin>> {
    let dir = root.join(slug);
    if folder(&dir)? != dir {
        return Err("Skin folder lies outside the library");
    }
    let data = read(&dir, "manifest.json", MANIFEST)?;
    let doc: Manifest = serde_json::from_str(&data).map_err(|_| "Invalid manifest.json")?;
    let name = doc.name.trim();
    if doc.schema_version != 1
        || doc.kind != "terminal-border"
        || doc.id != slug
        || name.is_empty()
        || name.encode_utf16().count() > 64
        || doc.name.chars().any(char::is_control)
    {
        return Err("Invalid name, type, schema or id");
    }
    let source = read(&dir, "skin.css", MAX_CSS)?;
    let hash = Sha256::new()
        .chain_update(name)
        .chain_update([0])
        .chain_update(&source)
        .finalize();
    let revision = hex::encode(&hash[..8]);
    if let Some(last) = last
        && last.revision == revision
    {
        return Ok(last.clone());
    }
    let (style, css) = css::parse(&source, slug)?;
    Ok(Arc::new(Skin {
        name: name.to_owned(),
        revision,
        css,
        style,
    }))
}

impl Index {
    fn scan(&self, roots: &[PathBuf]) -> Self {
        match self.try_scan(roots) {
            Ok(rows) => Self {
                rows,
                failed: false,
                loaded: true,
            },
            Err(_) => Self {
                rows: self.rows.clone(),
                failed: true,
                loaded: true,
            },
        }
    }
    fn try_scan(&self, roots: &[PathBuf]) -> Checked<BTreeMap<String, Entry>> {
        let mut folders = BTreeMap::new();
        for root in roots {
            if fs::symlink_metadata(root).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
                continue;
            }
            let root = folder(root)?;
            for (i, node) in fs::read_dir(&root)
                .map_err(|_| "Listing failed")?
                .enumerate()
            {
                if i >= 4096 {
                    return Err("Too many entries");
                }
                let Ok(file) = node
                    .map_err(|_| "Listing failed")?
                    .file_name()
                    .into_string()
                else {
                    continue;
                };
                if slug(&file) {
                    folders.insert(file, root.clone());
                }
            }
        }
        let mut rows = BTreeMap::new();
        for (i, (name, root)) in folders.into_iter().enumerate() {
            let id = format!("custom:{name}");
            let last = self.rows.get(&id).and_then(|e| e.good.as_ref());
            let entry = if i >= LIMIT {
                Entry {
                    good: None,
                    error: Some("Only the first 100 terminal skins can be loaded"),
                }
            } else {
                match load(&root, &name, last) {
                    Ok(good) => Entry {
                        good: Some(good),
                        error: None,
                    },
                    Err(reason) => Entry {
                        good: last.cloned(),
                        error: Some(reason),
                    },
                }
            };
            rows.insert(id, entry);
        }
        Ok(rows)
    }

    fn changed(&self, old: &Self) -> bool {
        self.loaded != old.loaded
            || self.failed != old.failed
            || self.rows.len() != old.rows.len()
            || self.rows.iter().any(|(id, item)| {
                old.rows.get(id).is_none_or(|last| {
                    item.error != last.error
                        || item.good.as_ref().map(|g| &g.revision)
                            != last.good.as_ref().map(|g| &g.revision)
                })
            })
    }
    fn share(&self, id: &str, css: bool) -> Option<Value> {
        if !valid(id) || self.failed {
            return None;
        }
        let item = self.rows.get(id)?;
        if item.error.is_some() {
            return None;
        }
        let skin = item.good.as_ref()?;
        let name = if skin.name.contains(['/', '\\']) {
            &id[7..]
        } else {
            &skin.name
        };
        let mut value = json!({"id":id,"name":name,"revision":skin.revision,"status":"ready"});
        if css {
            value["css"] = json!(skin.css);
        }
        Some(value)
    }
}

#[derive(Default)]
struct State {
    index: Arc<Index>,
    last: Option<Instant>,
    busy: bool,
}
struct Registry {
    roots: Vec<PathBuf>,
    state: Mutex<State>,
}
impl Registry {
    fn local() -> Arc<Self> {
        let mut roots = vec![];
        // Legacy data is read only. A native entry with the same slug wins.
        #[cfg(not(any(test, feature = "visual-tests")))]
        if !*crate::profile::TESTING
            && let Some(dir) = crate::settings::original_dir()
        {
            roots.push(dir.join("skins"));
        }
        if let Some(dir) = crate::profile::data() {
            roots.push(dir.join("skins"));
        }
        Arc::new(Self {
            roots,
            state: Mutex::default(),
        })
    }
    fn update(&self, old: &Index, ctx: Option<&Context>) {
        let next = old.scan(&self.roots);
        let changed = next.changed(old);
        {
            let mut s = self.state.lock().unwrap();
            if changed {
                s.index = Arc::new(next);
            }
            s.last = Some(Instant::now());
            s.busy = false;
        }
        if changed && let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }

    // Poll while a custom skin is visible. Watching metadata alone misses in-place edits
    // and replacing an entire directory invalidates native watches on several platforms.
    fn current(self: &Arc<Self>, ctx: Option<&Context>) -> Arc<Index> {
        let mut state = self.state.lock().unwrap();
        let old = state.index.clone();
        if let Some(ctx) = ctx {
            ctx.request_repaint_after(INTERVAL);
        }
        if state.busy || state.last.is_some_and(|at| at.elapsed() < INTERVAL) {
            return old;
        }
        state.busy = true;
        drop(state);
        if let Some(ctx) = ctx {
            let library = self.clone();
            let input = old.clone();
            let repaint = ctx.clone();
            if std::thread::Builder::new()
                .name("terminal-skins".into())
                .spawn(move || library.update(&input, Some(&repaint)))
                .is_err()
            {
                self.state.lock().unwrap().busy = false;
            }
            old
        } else {
            self.update(&old, None);
            self.state.lock().unwrap().index.clone()
        }
    }
}
fn snapshot(ctx: Option<&Context>) -> Arc<Index> {
    #[cfg(test)]
    {
        thread_local! {static LOCAL:Arc<Registry>=Registry::local();}
        LOCAL.with(|lib| lib.current(ctx))
    }
    #[cfg(not(test))]
    {
        static REGISTRY: LazyLock<Arc<Registry>> = LazyLock::new(Registry::local);
        REGISTRY.current(ctx)
    }
}

pub(crate) fn list() -> Value {
    let index = snapshot(None);
    Value::Array(
        index
            .rows
            .keys()
            .filter_map(|id| index.share(id, false))
            .collect(),
    )
}
pub(crate) fn get(id: &str) -> Option<Value> {
    if !valid(id) {
        return None;
    }
    snapshot(None).share(id, true)
}

pub(crate) fn frame(
    ctx: &Context,
    id: &str,
    z: f32,
    selected: bool,
    hover: bool,
    attention: bool,
) -> Option<Frame> {
    if !valid(id) {
        return None;
    }
    let index = snapshot(Some(ctx));
    let skin = index.rows.get(id)?.good.as_ref()?;
    Some(Frame::new(&skin.style, z, selected, hover, attention))
}

pub(super) struct Choice {
    pub id: String,
    pub name: String,
    good: Option<Arc<Skin>>,
    status: String,
    enabled: bool,
}
pub(super) fn choices(ctx: &Context, selected: &str, l: usize) -> Vec<Choice> {
    let index = snapshot(Some(ctx));
    let mut items = Vec::new();
    if index.failed {
        items.push(Choice {
            id: "custom:skin-registry".into(),
            name: "skin-registry".into(),
            good: None,
            status: text("borderSkinListError", l).into(),
            enabled: false,
        });
    } else {
        for (id, entry) in &index.rows {
            let status = entry.error.map_or_else(
                || text("borderSkinReady", l).to_string(),
                |msg| format!("{} · {msg}", text("borderSkinError", l)),
            );
            items.push(Choice {
                id: id.clone(),
                name: entry
                    .good
                    .as_ref()
                    .map_or_else(|| id[7..].to_owned(), |s| s.name.clone()),
                good: entry.good.clone(),
                status,
                enabled: entry.error.is_none(),
            });
        }
    }
    if valid(selected) && !items.iter().any(|i| i.id == selected) {
        items.push(Choice {
            id: selected.into(),
            name: selected[7..].to_owned(),
            good: None,
            status: text(
                if !index.loaded {
                    "borderSkinLoading"
                } else if index.failed {
                    "borderSkinListError"
                } else {
                    "borderSkinUnavailable"
                },
                l,
            )
            .into(),
            enabled: false,
        });
    }
    items
}

impl Choice {
    pub(super) fn show(
        &self,
        ui: &mut Ui,
        selected: bool,
        colors: crate::controls::Palette,
    ) -> bool {
        let width = ui.available_width();
        let (r, response) = ui.allocate_exact_size(
            vec2(width, 116.),
            if self.enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        response.widget_info(|| {
            WidgetInfo::selected(
                WidgetType::RadioButton,
                self.enabled,
                selected,
                format!("{} · {}", self.name, self.status),
            )
        });
        if !ui.is_rect_visible(r) {
            return false;
        }
        let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
        let hover = self.enabled && response.hovered();
        p.rect_filled(
            r,
            7.,
            if hover {
                colors.soft.lerp_to_gamma(colors.secondary, 0.22)
            } else {
                colors.soft
            },
        );
        if selected || response.has_focus() {
            p.rect_stroke(r, 7., (2., colors.accent), StrokeKind::Inside);
        }
        let inner = r.shrink(9.).with_max_y(r.top() + 71.);
        if let Some(skin) = &self.good {
            Frame::new(&skin.style, 0.8, selected, hover, false).preview(&p, inner);
        } else {
            Frame::new(&css::Sheet::default(), 0.8, selected, hover, false).preview(&p, inner);
        }
        for (label, y, color, size) in [
            (
                &self.name,
                84.,
                if hover || selected {
                    colors.fg
                } else {
                    colors.muted
                },
                11.,
            ),
            (
                &self.status,
                101.,
                if self.enabled {
                    colors.muted
                } else {
                    Color32::LIGHT_RED
                },
                10.,
            ),
        ] {
            let galley =
                crate::card_summary::line(&p, label, fonts::strong(size), color, inner.width(), 0.);
            p.galley(
                pos2(inner.left(), r.top() + y - galley.size().y * 0.5),
                galley,
                color,
            );
        }
        let tip = response.on_hover_text(&self.status);
        self.enabled && tip.on_hover_cursor(CursorIcon::PointingHand).clicked()
    }
}
