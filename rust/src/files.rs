use crate::skin::glyph;
use eframe::egui::*;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

#[path = "places.rs"]
mod places;
pub(crate) use places::display as display_path;
#[path = "file_preview.rs"]
pub(crate) mod preview;
#[path = "quick.rs"]
mod quick;
#[cfg(test)]
#[path = "files_regression.rs"]
mod regression;
#[path = "shared_files.rs"]
pub(crate) mod shared;
#[path = "file_view_state.rs"]
mod view_state;
pub(crate) fn reveal(path: &Path) -> Result<(), &'static str> {
    if !path.is_absolute() {
        return Err("Expected an absolute file path");
    }
    #[cfg(target_os = "macos")]
    let child = std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .spawn();
    #[cfg(target_os = "linux")]
    let child = std::process::Command::new("xdg-open")
        .arg(if path.is_dir() {
            path
        } else {
            path.parent().ok_or("Missing file directory")?
        })
        .spawn();
    #[cfg(windows)]
    let child = std::process::Command::new("explorer.exe")
        .arg("/select,")
        .arg(path)
        .spawn();
    let mut child = child.map_err(|_| "Could not open the system file manager")?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

const MAX_ENTRIES: usize = 2_000;
const MAX_PREVIEW: usize = 2_000_000;
#[derive(Default)]
pub struct Files {
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    decoding: Option<Box<crate::preview_image::Preview>>,
    restore: Option<Box<view_state::View>>,
    view_changed: bool,
    places: places::Places,
    root: Option<PathBuf>,
    directory: Option<PathBuf>,
    entries: Vec<Entry>,
    expanding: Option<(PathBuf, Task)>,
    filter: String,
    focus_search: bool,
    address: String,
    preview_name: Option<String>,
    preview: Option<Box<preview::Source>>,
    preview_size: Option<u64>,
    media: Option<&'static str>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    player: Option<Box<crate::embedded::WebView>>,
    status: String,
    image: Option<Box<crate::skin::Motion>>,
    selected: Option<PathBuf>,
    pick: bool,
    results: Option<Vec<Entry>>,
    task: Option<Task>,
    when: Option<Instant>,
    raw: bool,
    active: usize,
}
struct Task {
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<Vec<Entry>, String>>,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release)
    }
}
#[derive(Clone)]
struct Entry {
    name: String,
    path: PathBuf,
    directory: bool,
    expanded: bool,
    depth: usize,
    size: u64,
}

fn search(root: &Path, dir: &Path, q: &str, cancel: &AtomicBool) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_owned(), 0)];
    let q = quick::needle(q);
    if q.is_empty() {
        return out;
    }
    let mut work = 0;
    let mut ranked = vec![];
    'walk: while let Some((base, depth)) = stack.pop() {
        if cancel.load(Ordering::Acquire) {
            return vec![];
        }
        let Ok(entries) = scan_directory(root, &base) else {
            continue;
        };
        for mut item in entries {
            if cancel.load(Ordering::Relaxed) {
                return vec![];
            }
            if item.directory
                && ["node_modules", ".git", "dist", "out", "build", ".cache"]
                    .contains(&item.name.as_str())
            {
                continue;
            }
            if item.directory && depth < 12 && stack.len() < 2048 {
                stack.push((item.path.clone(), depth + 1));
            }
            if !item.directory {
                let path = item
                    .path
                    .strip_prefix(dir)
                    .unwrap_or(&item.path)
                    .to_string_lossy();
                if let Some(key) = quick::key(&path, &q) {
                    item.name = path.replace('\\', "/");
                    ranked.push((key, item));
                }
            }
            work += 1;
            if work >= 150_000 || ranked.len() >= 2_000 {
                break 'walk;
            }
        }
    }
    ranked.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    out.extend(ranked.into_iter().take(500).map(|(_, item)| item));
    out
}
impl Files {
    pub(crate) fn quick_open(&mut self) {
        self.focus_search = true;
    }
    #[cfg(feature = "visual-tests")]
    pub(crate) fn check_image(&mut self, ctx: &Context, path: &Path) {
        let path = path.canonicalize().unwrap();
        assert!(self.navigate(path.parent().unwrap(), ctx, true, 0));
        let item = Entry {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            size: path.metadata().unwrap().len(),
            path,
            depth: 0,
            expanded: false,
            directory: false,
        };
        self.open_preview(ctx, &item);
    }
    #[cfg(feature = "visual-tests")]
    pub fn test_query(&mut self, ctx: &Context, path: &Path, query: &str) {
        assert!(self.navigate(path, ctx, true, 0));
        self.filter = query.into();
        self.task = None;
        self.when = Some(Instant::now());
    }
    #[cfg(feature = "visual-tests")]
    pub fn test_settled(&self, positive: bool) -> bool {
        self.results.as_ref().is_some_and(|v| {
            if positive {
                v.len() == 1 && v[0].name == "other/Centauri.md"
            } else {
                v.is_empty()
            }
        })
    }
    pub fn summary(&self, root: &Path, l: usize) -> (String, String) {
        let dir = self.root.as_deref().unwrap_or(root);
        let label = if dir.as_os_str().is_empty() {
            ["Файлы", "Files"][l].into()
        } else {
            dir.file_name()
                .map_or_else(|| "root".into(), |f| f.to_string_lossy().into_owned())
        };
        let detail = self.preview_name.clone().unwrap_or_else(|| {
            let folder = self.directory.as_deref().unwrap_or(dir);
            if folder.as_os_str().is_empty() {
                crate::settings::text("filesSelectRoot", l).into()
            } else {
                places::display(folder)
            }
        });
        (label, detail)
    }
    pub fn header(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        z: f32,
        id: Id,
        colors: crate::controls::Palette,
        l: usize,
    ) -> bool {
        let p = ui.painter();
        let center = r.left_center() + vec2(26., 0.) * z;
        p.rect_filled(
            r,
            CornerRadius {
                nw: (16. * z) as u8,
                ne: (16. * z) as u8,
                ..Default::default()
            },
            colors.soft,
        );
        p.rect_filled(
            Rect::from_center_size(center, Vec2::splat(31. * z)),
            8.,
            colors.accent.gamma_multiply(0.14),
        );
        glyph(p, center, "folder", 17. * z, colors.accent);
        let draw = p.with_clip_rect(r.with_max_x(r.right() - 95. * z).intersect(ui.clip_rect()));
        let (name, location) = self.summary(Path::new(""), l);
        draw.text(
            center + vec2(27., -8.) * z,
            Align2::LEFT_CENTER,
            name,
            crate::fonts::strong(12. * z),
            colors.fg,
        );
        draw.text(
            center + vec2(27., 9.) * z,
            Align2::LEFT_CENTER,
            location,
            FontId::monospace(10.5 * z),
            colors.muted,
        );
        let mut close = false;
        for (n, icon) in ["close", "folder"].iter().enumerate() {
            let at = r.right_center() - vec2(26. + 34. * n as f32, 0.) * z;
            let button = Rect::from_center_size(at, Vec2::splat(29. * z));
            let res = ui
                .interact(button, id.with(("files-header", n)), Sense::click())
                .on_hover_text(if n == 0 {
                    ["Закрыть", "Close"][l]
                } else {
                    ["Выбрать папку", "Choose folder"][l]
                });
            p.rect_filled(
                button,
                7.,
                Color32::from_white_alpha(if res.hovered() { 43 } else { 17 }),
            );
            glyph(p, at, icon, 16. * z, colors.fg);
            if res.clicked() {
                if n == 0 {
                    close = true
                } else {
                    self.pick = true
                }
            }
        }
        close
    }
    fn refresh_dir(&mut self, dir: &Path, ctx: &Context) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.entries.clear();
        self.expanding = None;
        self.clear_preview();
        self.results = None;
        self.filter.clear();
        self.when = None;
        self.address = places::display(dir);
        self.active = 0;
        self.status.clear();
        self.task = Some(start(ctx, root, dir.into(), String::new()));
    }
    fn toggle_folder(&mut self, path: &Path, ctx: &Context) {
        let Some(i) = self
            .entries
            .iter()
            .position(|e| e.path == path && e.directory)
        else {
            return;
        };
        let Some(root) = self.root.as_ref() else {
            return;
        };
        if self
            .expanding
            .as_ref()
            .is_some_and(|(folder, _)| folder == path)
        {
            self.expanding = None;
        } else if self.entries[i].expanded {
            let depth = self.entries[i].depth;
            let descendants = self.entries[i + 1..]
                .iter()
                .take_while(|entry| entry.depth > depth)
                .count();
            self.entries.drain(i + 1..i + 1 + descendants);
            self.entries[i].expanded = false;
            if self
                .expanding
                .as_ref()
                .is_some_and(|(folder, _)| folder.starts_with(path))
            {
                self.expanding = None
            }
        } else {
            self.expanding = Some((
                path.to_owned(),
                start(ctx, root.clone(), path.to_owned(), String::new()),
            ));
        }
    }
    fn poll_folder(&mut self) {
        let Some((parent, task)) = &self.expanding else {
            return;
        };
        match task.result.try_recv() {
            Ok(Ok(mut items)) => {
                if let Some(i) = self
                    .entries
                    .iter()
                    .position(|e| e.path == *parent && e.directory && !e.expanded)
                {
                    let parent = &mut self.entries[i];
                    for child in &mut items {
                        child.depth = parent.depth + 1;
                    }
                    parent.expanded = true;
                    if self.restore.is_none() {
                        self.view_changed = true;
                    }
                    self.entries.splice(i + 1..i + 1, items);
                }
            }
            Ok(Err(e)) => self.status = e,
            Err(mpsc::TryRecvError::Disconnected) => self.status = "Чтение папки прервано".into(),
            Err(mpsc::TryRecvError::Empty) => return,
        }
        self.expanding = None;
    }
    fn clear_preview(&mut self) {
        self.preview = None;
        self.preview_name = None;
        self.selected = None;
        self.image = None;
        self.preview_size = None;
        self.media = None;
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        {
            self.player = None;
            self.decoding = None;
        }
        self.raw = false;
    }
    fn navigate(&mut self, path: &Path, ctx: &Context, new_root: bool, l: usize) -> bool {
        let Ok(dir) = fs::canonicalize(path) else {
            self.status = ["Папка недоступна", "Folder unavailable"][l].into();
            return false;
        };
        if !dir.is_dir() {
            self.status = ["Выберите папку", "Choose a folder"][l].into();
            return false;
        }
        if new_root || self.root.as_ref().is_none_or(|p| !dir.starts_with(p)) {
            self.root = Some(dir.clone());
        }
        if self.directory.is_some() {
            self.restore = None;
            self.view_changed = true;
        }
        self.directory = Some(dir.clone());
        self.refresh_dir(&dir, ctx);
        true
    }
    fn open_preview(&mut self, ctx: &Context, item: &Entry) {
        self.clear_preview();
        self.status.clear();
        let Some(root) = &self.root else { return };
        let path = &item.path;
        let file = match preview_file(root, path) {
            Ok(f) => f,
            Err(e) => {
                self.status = e.to_string();
                return;
            }
        };
        self.selected = Some(path.clone());
        self.preview_name = Some(item.name.clone());
        self.preview_size = file.metadata().ok().map(|m| m.len());
        let mime = crate::material::mime(path);
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if crate::preview_image::needed(mime) {
            match crate::material_text::read(file, 25 * 1024 * 1024)
                .and_then(|bytes| crate::preview_image::Preview::new(mime, &bytes))
            {
                Ok(preview) => self.decoding = Some(preview),
                Err(e) => self.status = e,
            }
            return;
        }
        if matches!(
            mime,
            "image/png" | "image/gif" | "image/jpeg" | "image/webp" | "image/bmp"
        ) {
            match crate::material::image_bytes(file, 25 * 1024 * 1024) {
                Ok(bytes) => {
                    self.image = Some(Box::new(crate::skin::Motion::from_bytes(bytes.into())))
                }
                Err(e) => self.status = e,
            }
        } else if mime.starts_with("audio/") || mime.starts_with("video/") {
            self.media = Some(mime);
        } else {
            match read_text_file(root, path) {
                Ok(text) => {
                    crate::fonts::ensure(ctx, text.chars());
                    self.preview = Some(Box::new(preview::Source::new(ctx, path, text, true)));
                }
                Err(e) => self.status = e.to_string(),
            }
        }
    }

    pub fn hide(&mut self) {
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(web) = &self.player {
            let _ = web.set_visible(false);
        }
    }

    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    fn preview_media(
        &mut self,
        ui: &mut Ui,
        frame: Option<&eframe::Frame>,
        l: usize,
        mime: &'static str,
    ) {
        let Some(frame) = frame else {
            self.hide();
            ui.weak(
                [
                    "Выберите карточку для просмотра",
                    "Select the card to preview",
                ][l],
            );
            return;
        };
        if self.player.is_none()
            && ui
                .button(["Открыть проигрыватель", "Open player"][l])
                .clicked()
            && let (Some(root), Some(path)) = (&self.root, &self.selected)
        {
            match preview_file(root, path)
                .map_err(|e| e.to_string())
                .and_then(|file| {
                    let size = file.metadata().map_err(|e| e.to_string())?.len();
                    crate::material_media::open(frame, file, mime, size)
                }) {
                Ok(web) => self.player = Some(Box::new(web)),
                Err(e) => self.status = e,
            }
        }
        if let Some(web) = &self.player {
            let rect = ui.available_rect_before_wrap().intersect(ui.clip_rect());
            if !rect.is_positive() {
                self.hide();
                return;
            }
            if let Err(e) = crate::material_media::display(web, ui.ctx(), rect) {
                self.status = e;
                self.player = None;
            }
        }
    }

    #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
    fn preview_media(&mut self, ui: &mut Ui, _: Option<&eframe::Frame>, l: usize, _: &str) {
        ui.weak(["Нужна сборка с WebKit", "A build with WebKit is required"][l]);
    }

    #[cfg(test)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        root: &mut PathBuf,
        z: f32,
        colors: crate::controls::Palette,
        l: usize,
    ) -> Option<PathBuf> {
        self.show_in_frame(ui, root, z, colors, l, None)
    }
    pub fn show_in_frame(
        &mut self,
        ui: &mut Ui,
        root: &mut PathBuf,
        z: f32,
        colors: crate::controls::Palette,
        l: usize,
        frame: Option<&eframe::Frame>,
    ) -> Option<PathBuf> {
        let ctx = ui.ctx().clone();
        let r = ui.max_rect();
        let mut open = None;
        if self.root.is_none() && !root.as_os_str().is_empty() && self.status.is_empty() {
            self.navigate(root, &ctx, true, l);
        }
        self.poll_folder();
        if let Some(task) = &self.task {
            match task.result.try_recv() {
                Ok(data) => {
                    self.task = None;
                    match data {
                        Ok(entries) if self.filter.trim().is_empty() => self.entries = entries,
                        Ok(results) => self.results = Some(results),
                        Err(e) => self.status = e,
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.task = None;
                    self.status = ["Чтение прервано", "Reading interrupted"][l].into();
                }
            }
        }
        self.restore_pending(&ctx);
        let mut goto = None;
        let mut new_root = false;
        let nav = r.with_max_y(r.top() + 44. * z);
        let body = r.with_min_y(nav.bottom());
        let left = body.with_max_x(body.left() + (body.width() * 0.23).min(156. * z));
        let tree = body
            .with_min_x(left.right())
            .with_max_x(left.right() + (body.width() * 0.33).min(241. * z));
        let right = body.with_min_x(tree.right());
        let p = ui.painter().clone();
        p.rect_filled(nav, 0., colors.soft.gamma_multiply(0.7));
        p.rect_filled(
            left,
            CornerRadius {
                sw: (16. * z) as u8,
                ..Default::default()
            },
            colors.soft.gamma_multiply(0.5),
        );
        p.rect_filled(tree, 0., colors.base.gamma_multiply(0.72));
        p.vline(
            left.right(),
            left.y_range(),
            (1., Color32::from_white_alpha(30)),
        );
        p.vline(
            tree.right(),
            tree.y_range(),
            (1., Color32::from_white_alpha(30)),
        );
        let font = FontId::monospace((12. * z).max(9.));
        let address = nav.shrink2(vec2(48., 7.) * z);
        let path = ui.put(
            address,
            TextEdit::singleline(&mut self.address)
                .font(font.clone())
                .hint_text(["Путь к папке…", "Folder path…"][l])
                .margin(5.)
                .char_limit(4096)
                .background_color(colors.base),
        );
        let up =
            Rect::from_center_size(nav.left_center() + vec2(25. * z, 0.), Vec2::splat(30. * z));
        if ui
            .put(
                up,
                crate::skin::glyph_button(
                    "chevron-up",
                    ["На уровень выше", "Go up"][l],
                    up.width(),
                ),
            )
            .clicked()
            && let Some(parent) = self.directory.as_ref().and_then(|d| d.parent())
        {
            goto = Some(parent.to_owned());
        }
        let enter =
            Rect::from_center_size(nav.right_center() - vec2(25. * z, 0.), Vec2::splat(30. * z));
        if ui
            .put(
                enter,
                crate::skin::glyph_button("arrow-right", ["Открыть", "Open"][l], enter.width()),
            )
            .clicked()
            || path.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
        {
            match crate::projects::normalize_directory(&self.address) {
                Some(dir) => goto = Some(dir),
                None => self.status = ["Папка недоступна", "Folder unavailable"][l].into(),
            }
        }
        ui.scope_builder(
            UiBuilder::new()
                .id_salt("places")
                .max_rect(left.shrink(9. * z)),
            |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(left));
                ui.add_space(4. * z);
                ui.label(
                    RichText::new(["МЕСТА", "PLACES"][l])
                        .font(crate::fonts::code(10. * z))
                        .color(colors.muted),
                );
                ScrollArea::vertical().id_salt("places").show(ui, |ui| {
                    for place in self.places.get(&ctx) {
                        let dir = &place.path;
                        let title = &place.labels[l];
                        let (row, resp) = ui.allocate_exact_size(
                            vec2(ui.available_width(), 25. * z),
                            Sense::click(),
                        );
                        if resp.hovered()
                            || self.directory.as_ref() == Some(dir)
                            || (cfg!(windows)
                                && self.address.eq_ignore_ascii_case(&places::display(dir)))
                        {
                            ui.painter().rect_filled(row, 5., colors.soft);
                        }
                        glyph(
                            ui.painter(),
                            row.left_center() + vec2(10. * z, 0.),
                            "folder",
                            14. * z,
                            colors.fg,
                        );
                        ui.painter().text(
                            row.left_center() + vec2(24. * z, 0.),
                            Align2::LEFT_CENTER,
                            title,
                            crate::fonts::strong(12. * z),
                            colors.fg,
                        );
                        if resp.on_hover_text(dir.display().to_string()).clicked() {
                            new_root = true;
                            goto = Some(dir.clone());
                        }
                    }
                });
            },
        );
        let search = tree
            .shrink2(vec2(9., 7.) * z)
            .with_max_y(tree.top() + 41. * z);
        let response = ui.put(
            search,
            TextEdit::singleline(&mut self.filter)
                .font(font.clone())
                .char_limit(128)
                .hint_text(["Поиск файлов…", "Search files…"][l])
                .margin(7.)
                .background_color(colors.soft.gamma_multiply(0.69)),
        );
        if std::mem::take(&mut self.focus_search) {
            response.request_focus();
            if let Some(mut state) = text_edit::TextEditState::load(&ctx, response.id) {
                state.cursor.set_char_range(Some(text::CCursorRange::two(
                    text::CCursor::new(0),
                    text::CCursor::new(self.filter.chars().count()),
                )));
                state.store(&ctx, response.id);
            }
        }
        if response.changed() {
            self.restore = None;
            self.when = Some(Instant::now() + Duration::from_millis(220));
            self.active = 0;
            self.status.clear();
            self.expanding = None;
            self.results = None;
            self.task = None;
            ctx.request_repaint_after(Duration::from_millis(225));
        }
        if self.when.is_some_and(|t| t <= Instant::now()) {
            self.when = None;
            if let (Some(base), Some(dir)) = (self.root.clone(), self.directory.clone()) {
                self.task = Some(start(&ctx, base, dir, self.filter.trim().to_string()));
            }
        }
        // A single-line TextEdit drops focus on Enter. This is still a query, not a row activation.
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            response.request_focus();
        }
        let pending = self.when.is_some() || self.task.is_some();
        let searching = !self.filter.trim().is_empty();
        if pending {
            let area = Rect::from_center_size(
                search.right_center() - vec2(14. * z, 0.),
                Vec2::splat(16. * z),
            );
            ui.put(area, Spinner::new().size(14. * z).color(colors.accent));
        }
        let none = crate::settings::text("filesSelectRoot", l);
        let info = crate::settings::text("filesSelectRootHint", l);
        let mut selected = None;
        let list = tree.with_min_y(search.bottom() + 6. * z).shrink(6. * z);
        if self.directory.is_none() {
            notice(&p, list, none, info, z, colors);
        } else {
            let rows = if searching {
                self.results.as_deref().unwrap_or(&[])
            } else {
                self.entries.as_slice()
            };
            let len = rows.len();
            if len == 0 {
                p.text(
                    list.center(),
                    Align2::CENTER_CENTER,
                    if pending && searching {
                        ["Поиск…", "Searching…"][l]
                    } else if pending {
                        ["Загрузка…", "Loading…"][l]
                    } else if searching {
                        crate::settings::text("filesNoMatches", l)
                    } else {
                        ["Пусто", "No files"][l]
                    },
                    font.clone(),
                    colors.muted,
                );
            }
            let keys = response.has_focus() && !pending;
            if keys && ui.input(|i| i.key_pressed(Key::ArrowDown)) {
                self.active = (self.active + 1).min(len.saturating_sub(1));
            }
            if keys && ui.input(|i| i.key_pressed(Key::ArrowUp)) {
                self.active = self.active.saturating_sub(1);
            }
            ui.scope_builder(UiBuilder::new().id_salt("file-tree").max_rect(list), |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(list));
                ui.spacing_mut().item_spacing.y = 1.;
                ScrollArea::vertical()
                    .id_salt("tree")
                    .show_rows(ui, 23. * z, len, |ui, range| {
                        for i in range {
                            let item = &rows[i];
                            let (row, click) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 23. * z),
                                Sense::click(),
                            );
                            if click.hovered()
                                || self.selected.as_ref() == Some(&item.path)
                                || (keys && self.active == i)
                            {
                                ui.painter().rect_filled(row, 4., colors.soft);
                            }
                            let left = row.left_center()
                                + vec2((11. * item.depth as f32 * z).min(row.width() * 0.45), 0.);
                            if item.directory {
                                let at = left + vec2(6. * z, 0.);
                                let symbol = if item.expanded { "▾" } else { "▸" };
                                ui.painter().text(
                                    at,
                                    Align2::CENTER_CENTER,
                                    symbol,
                                    font.clone(),
                                    colors.muted,
                                );
                            }
                            glyph(
                                ui.painter(),
                                left + vec2(21. * z, 0.),
                                if item.directory { "folder" } else { "file" },
                                13. * z,
                                colors.muted,
                            );
                            let label = crate::card_summary::line(
                                ui.painter(),
                                &item.name,
                                font.clone(),
                                colors.fg,
                                (row.right() - left.x - 32. * z).max(1.),
                                0.,
                            );
                            ui.painter().galley(
                                left + vec2(32. * z, -label.size().y * 0.5),
                                label,
                                colors.fg,
                            );
                            if !item.directory {
                                click.clone().on_hover_text(format!(
                                    "{} · {}",
                                    item.name,
                                    preview::size_label(item.size)
                                ));
                                click.context_menu(|ui| {
                                    if ui.button(["На холст", "On canvas"][l]).clicked() {
                                        open = Some(item.path.clone());
                                        ui.close();
                                    }
                                    if ui.button(["Скопировать путь", "Copy path"][l]).clicked()
                                    {
                                        ui.ctx().copy_text(item.path.display().to_string());
                                        ui.close();
                                    }
                                });
                            }
                            if click.double_clicked() {
                                if item.directory {
                                    goto = Some(item.path.clone())
                                } else {
                                    open = Some(item.path.clone())
                                }
                            }
                            if click.clicked() {
                                self.active = i;
                                selected = Some(item.clone());
                            }
                            if keys
                                && self.active == i
                                && ui.input(|i| {
                                    i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowUp)
                                })
                            {
                                click.scroll_to_me(None)
                            }
                        }
                    });
            });
        }
        if let Some(item) = selected {
            self.restore = None;
            self.view_changed = true;
            // Keep the result row in place for the second click. navigate() resets search.
            if item.directory {
                if !searching {
                    self.toggle_folder(&item.path, &ctx)
                }
            } else {
                self.open_preview(&ctx, &item)
            }
        }
        if self.selected.is_none() && self.directory.is_some() {
            notice(
                &p,
                right,
                ["Файл не выбран", "No file selected"][l],
                [
                    "Выберите файл в дереве или воспользуйтесь быстрым переходом.",
                    "Choose a file from the tree or use quick open.",
                ][l],
                z,
                colors,
            );
        } else if self.selected.is_none() {
            notice(
                &p,
                right.translate(vec2(0., -27. * z)),
                none,
                info,
                z,
                colors,
            );
            let choose =
                Rect::from_center_size(right.center() + vec2(0., 58. * z), vec2(143., 33.) * z);
            if ui
                .put(
                    choose,
                    Button::new(
                        RichText::new(["Выбрать папку", "Choose folder"][l])
                            .font(crate::fonts::strong(12. * z))
                            .color(crate::BASE),
                    )
                    .fill(colors.accent)
                    .corner_radius(9.),
                )
                .clicked()
            {
                self.pick = true
            }
        } else {
            ui.scope_builder(
                UiBuilder::new()
                    .max_rect(right.shrink(9. * z))
                    .id_salt("view"),
                |ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(right));
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button(["На холст", "On canvas"][l]).clicked() {
                            open = self.selected.clone();
                        }
                        if ui.small_button(["Путь", "Copy path"][l]).clicked()
                            && let Some(path) = &self.selected
                        {
                            ui.ctx().copy_text(path.display().to_string());
                        }
                        if let Some(source) = &self.preview {
                            ui.toggle_value(&mut self.raw, ["Текст", "Plain"][l]);
                            if ui.small_button(["Копировать", "Copy"][l]).clicked() {
                                ui.ctx().copy_text(source.text().to_owned());
                            }
                        }
                        if ui.small_button("×").clicked() {
                            self.restore = None;
                            self.view_changed = true;
                            self.clear_preview()
                        }
                    });
                    if let Some(name) = &self.preview_name {
                        let label = self.preview_size.map_or_else(
                            || name.clone(),
                            |n| format!("{name} · {}", preview::size_label(n)),
                        );
                        ui.label(RichText::new(label).font(font.clone()).color(colors.muted));
                    }
                    if self.preview.is_some()
                        && self.preview_size.is_some_and(|n| n > MAX_PREVIEW as u64)
                    {
                        ui.weak(["Показано начало файла", "Showing the beginning of the file"][l]);
                    }
                    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                    if let Some(frame) = frame
                        && self.decoding.is_some()
                    {
                        match crate::preview_image::Preview::poll(
                            &mut self.decoding,
                            frame,
                            ui.ctx(),
                        ) {
                            Some(Ok(png)) => {
                                self.image = Some(Box::new(crate::skin::Motion::from_bytes(png)))
                            }
                            Some(Err(e)) => self.status = e,
                            None => {
                                ui.spinner();
                            }
                        }
                    }
                    if let Some(img) = &mut self.image {
                        img.custom(
                            ui.painter(),
                            ui.available_rect_before_wrap(),
                            &serde_json::json!({"fit":"contain"}),
                            !ctx.input(|i| i.focused),
                            1.,
                            None,
                        );
                    } else if let Some(source) = &mut self.preview {
                        source.show(ui, ui.id().with(&self.selected), self.raw, z, colors, None);
                    } else if let Some(mime) = self.media {
                        self.preview_media(ui, frame, l, mime);
                    }
                },
            );
        }
        if !self.status.is_empty() {
            p.with_clip_rect(right.intersect(ui.clip_rect())).text(
                right.center_bottom() - vec2(0., 17. * z),
                Align2::CENTER_BOTTOM,
                &self.status,
                font,
                Color32::LIGHT_RED,
            );
        }
        if std::mem::take(&mut self.pick)
            && let Some(path) = crate::workshop::folder()
        {
            new_root = true;
            goto = Some(path)
        }
        if let Some(path) = goto
            && self.navigate(&path, &ctx, new_root, l)
        {
            *root = path;
        }
        open.filter(|path| {
            self.root
                .as_ref()
                .is_some_and(|root| preview_file(root, path).is_ok())
        })
    }
}
fn notice(p: &Painter, r: Rect, title: &str, details: &str, z: f32, c: crate::controls::Palette) {
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    glyph(
        &p,
        r.center() - vec2(0., 40. * z),
        "folder",
        26. * z,
        c.muted,
    );
    p.text(
        r.center(),
        Align2::CENTER_CENTER,
        title,
        crate::fonts::strong(15. * z),
        c.fg,
    );
    let text = p.layout(
        details.into(),
        FontId::proportional(12. * z),
        c.muted,
        (r.width() - 26. * z).max(38.),
    );
    p.galley(
        r.center() + vec2(-text.size().x * 0.5, 14. * z),
        text,
        c.muted,
    );
}
fn start(ctx: &Context, root: PathBuf, dir: PathBuf, q: String) -> Task {
    let (tx, result) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    let context = ctx.clone();
    std::thread::spawn(move || {
        let items = if q.is_empty() {
            scan_directory(&root, &dir).map_err(|e| e.to_string())
        } else {
            Ok(search(&root, &dir, &q, &stop))
        };
        if !stop.load(Ordering::Acquire) {
            let _ = tx.send(items);
            context.request_repaint();
        }
    });
    Task { cancel, result }
}

pub(crate) fn safe_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !(lower == ".env"
        || lower.starts_with(".env.")
        || lower == ".ssh"
        || lower == ".aws"
        || lower == ".gnupg"
        || lower == ".config"
        || lower.contains("private")
        || lower.contains("secret")
        || lower.starts_with("id_rsa")
        || lower.starts_with("id_ed25519")
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.ends_with(".p12")
        || lower.ends_with(".pfx")
        || lower.ends_with(".keystore"))
}

fn safe_directory(root: &Path, path: &Path) -> Option<PathBuf> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return None;
    }
    let canonical = fs::canonicalize(path).ok()?;
    (canonical.starts_with(root) && canonical.is_dir()).then_some(canonical)
}

fn scan_directory(root: &Path, dir: &Path) -> std::io::Result<Vec<Entry>> {
    if !dir.starts_with(root) || !fs::canonicalize(dir)?.starts_with(root) {
        return Err(std::io::Error::other("outside root"));
    }
    let mut entries = std::collections::BTreeMap::new();
    for result in fs::read_dir(dir)? {
        let item = match result {
            Ok(item) => item,
            Err(_) => continue,
        };
        let name = item.file_name().to_string_lossy().into_owned();
        if !safe_name(&name) {
            continue;
        }
        let path = item.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        let kind = meta.file_type();
        if kind.is_symlink() {
            continue;
        }
        let directory = kind.is_dir();
        if !directory && !kind.is_file() {
            continue;
        }
        if directory && safe_directory(root, &path).is_none() {
            continue;
        }
        entries.insert(
            (!directory, name.to_lowercase(), name.clone()),
            Entry {
                name,
                path,
                directory,
                expanded: false,
                depth: 0,
                size: meta.len(),
            },
        );
        if entries.len() > MAX_ENTRIES {
            entries.pop_last();
        }
    }
    Ok(entries.into_values().collect())
}
fn preview_file(root: &Path, path: &Path) -> std::io::Result<fs::File> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| std::io::Error::other("outside root"))?;
    let relative = relative
        .to_str()
        .ok_or_else(|| std::io::Error::other("invalid path"))?
        .replace('\\', "/");
    let canonical = shared::resolve_under(root, &relative, view_state::allowed)
        .filter(|p| p == path)
        .ok_or_else(|| std::io::Error::other("outside root or link"))?;
    let file = crate::material_text::regular(&canonical).map_err(std::io::Error::other)?;
    let identity = crate::material_text::identity(&file).map_err(std::io::Error::other)?;
    let check = crate::material_text::regular(&canonical).map_err(std::io::Error::other)?;
    if identity != crate::material_text::identity(&check).map_err(std::io::Error::other)?
        || path.canonicalize()? != canonical
    {
        return Err(std::io::Error::other("file changed while opening"));
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        if let Ok(actual) = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
            && !actual.starts_with(root)
        {
            return Err(std::io::Error::other("outside root"));
        }
    }
    Ok(file)
}
fn read_text_file(root: &Path, path: &Path) -> std::io::Result<String> {
    let file = preview_file(root, path)?;
    let mut bytes = Vec::with_capacity((file.metadata()?.len() as usize).min(MAX_PREVIEW));
    file.take((MAX_PREVIEW + 1) as u64)
        .read_to_end(&mut bytes)?;
    let truncated = bytes.len() > MAX_PREVIEW;
    bytes.truncate(MAX_PREVIEW);
    let sample = &bytes[..bytes.len().min(64 * 1024)];
    let controls = sample
        .iter()
        .filter(|&&b| b.is_ascii_control() && !matches!(b, b'\t' | b'\r' | b'\n'))
        .count();
    if bytes.contains(&0) || controls * 10 > sample.len() * 3 {
        return Err(std::io::Error::other("Двоичный файл"));
    }
    if let Err(e) = std::str::from_utf8(&bytes) {
        if !truncated || e.error_len().is_some() {
            return Err(std::io::Error::other("file is not UTF-8 text"));
        }
        bytes.truncate(e.valid_up_to())
    }
    String::from_utf8(bytes).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dormant_file_cards_keep_heavy_preview_state_out_of_the_card() {
        let size = std::mem::size_of::<Files>();
        eprintln!(
            "Files {size} bytes, Card {} bytes",
            std::mem::size_of::<crate::workspace::Card>()
        );
        assert!(size <= 512);
    }
    #[test]
    fn listing_hides_sensitive_and_external_links() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir(&root).unwrap();
        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(root.join("visible.txt"), "hello").unwrap();
        fs::write(root.join(".env"), "secret").unwrap();
        fs::write(root.join("server.pem"), "key").unwrap();
        fs::write(outside.join("escape.txt"), "no").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("escape-link")).unwrap();
        #[cfg(windows)]
        {
            let link = root.join("escape-link");
            if let Err(e) = std::os::windows::fs::symlink_dir(&outside, &link) {
                // Standard Windows accounts may create junctions without symlink privileges.
                assert_eq!(e.raw_os_error(), Some(1314));
                let result = std::process::Command::new("cmd.exe")
                    .args(["/D", "/C", "mklink", "/J", "escape-link"])
                    .arg(&outside)
                    .current_dir(&root)
                    .output()
                    .unwrap();
                assert!(result.status.success(), "{result:?}");
            }
            assert_eq!(
                link.canonicalize().unwrap(),
                outside.canonicalize().unwrap()
            );
        }
        let root = fs::canonicalize(root).unwrap();
        let entries = scan_directory(&root, &root).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "visible.txt");
        assert!(safe_directory(&root, &entries[0].path).is_none());
    }

    #[test]
    fn folder_tree_opens_nested_children_and_collapses_without_leaving_rows() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let parent = root.join("project");
        let child = parent.join("src");
        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("lib.rs"), "fn main() {}").unwrap();
        let ctx = Context::default();
        let mut files = Files {
            root: Some(root.clone()),
            entries: scan_directory(&root, &root).unwrap(),
            ..Default::default()
        };
        for p in [&parent, &child] {
            files.toggle_folder(p, &ctx);
            let deadline = Instant::now() + Duration::from_secs(4);
            while files.expanding.is_some() && Instant::now() < deadline {
                files.poll_folder();
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        assert_eq!(files.entries.len(), 3);
        assert_eq!(files.entries[2].depth, 2);
        assert_eq!(files.entries[2].name, "lib.rs");
        files.toggle_folder(&parent, &ctx);
        assert_eq!(files.entries.len(), 1);
        assert!(!files.entries[0].expanded);
    }

    #[test]
    fn preview_is_utf8_and_bounded() {
        let temp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let small = root.join("small.txt");
        fs::write(&small, "hello 日本").unwrap();
        assert_eq!(read_text_file(&root, &small).unwrap(), "hello 日本");
        let large = root.join("large.txt");
        fs::write(&large, vec![b'x'; MAX_PREVIEW + 1]).unwrap();
        assert_eq!(read_text_file(&root, &large).unwrap().len(), MAX_PREVIEW);
        fs::write(&large, format!("{}界!", "x".repeat(MAX_PREVIEW - 1))).unwrap();
        assert_eq!(
            read_text_file(&root, &large).unwrap().len(),
            MAX_PREVIEW - 1
        );
        fs::write(&small, [1, 2, 3, 4, 5, b'a']).unwrap();
        assert!(read_text_file(&root, &small).is_err());
    }
}

#[test]
fn recursive_search_excludes_generated_folders_and_secrets() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap();
    for dir in ["src", "node_modules", ".git", "dist", ".ssh"] {
        fs::create_dir(path.join(dir)).unwrap();
        fs::write(path.join(dir).join("пример.txt"), "text").unwrap();
    }
    let flag = AtomicBool::new(false);
    let hits = search(&path, &path, "ПРИМЕР", &flag);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, path.join("src/пример.txt"));
    flag.store(true, Ordering::Release);
    assert!(search(&path, &path, "пример", &flag).is_empty());
}
