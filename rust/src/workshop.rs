use crate::{Canvas, skin::Motion, wallpaper::Art};
use eframe::egui::*;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

const KEYS: [&str; 3] = [
    "canvasBackground",
    "homeAvatarWallpaper",
    "homeClockWallpaper",
];
pub(crate) const PREFIX: &str = "rust-art:";
pub(crate) fn art_path(dir: &Path, id: &str) -> Option<PathBuf> {
    let name = id.strip_prefix(PREFIX)?;
    if name.is_empty()
        || name.len() > 160
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return None;
    }
    Some(dir.join(format!("{name}.ctwallpaper")))
}

pub struct Artwork {
    motion: Motion,
    pub recipe: Value,
}
impl Artwork {
    #[cfg(feature = "visual-tests")]
    pub(crate) fn frame_count(&self) -> Option<u64> {
        self.motion.frame_count()
    }

    pub(crate) fn new(art: &Art) -> Self {
        Self {
            motion: Motion::from_art(art),
            recipe: art.recipe.clone(),
        }
    }
    pub fn draw(
        &mut self,
        p: &Painter,
        r: Rect,
        pause: bool,
        light: f32,
        filter: Option<(&eframe::Frame, &mut crate::color_fx::Filter, f32)>,
    ) {
        self.motion.custom(p, r, &self.recipe, pause, light, filter)
    }
}
#[derive(Default)]
pub struct Workshop {
    pub open: bool,
    pub target: usize,
    current: Option<Art>,
    preview: Option<Motion>,
    names: Vec<String>,
    legacy: Vec<(String, String)>,
    pending: Option<std::sync::mpsc::Receiver<Result<Art, String>>>,
    path: String,
    seed: u32,
    palette: usize,
    notice: String,
    remove: bool,
}
impl Workshop {
    pub fn open(&mut self, target: usize, dir: &Path) {
        self.open = true;
        self.target = target;
        self.notice.clear();
        self.remove = false;
        self.names = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|f| f.is_file()))
            .filter_map(|e| {
                let p = e.path();
                (p.extension()? == "ctwallpaper").then(|| {
                    p.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                })
            })
            .take(256)
            .collect();
        self.names.sort();
        if !*crate::profile::TESTING
            && !cfg!(any(test, feature = "visual-tests"))
            && let Some(dir) = crate::settings::original_dir()
        {
            self.legacy = crate::wallpaper::original_catalog(&dir);
        }
    }
    pub fn restore(dir: &Path, p: &Value) -> [Option<Artwork>; 3] {
        KEYS.map(|k| {
            let path = art_path(dir, p[k].as_str()?)?;
            let art = Art::import(&path).ok()?;
            Some(Artwork::new(&art))
        })
    }
    fn load(&mut self, art: Result<Art, String>) {
        self.pending = None;
        self.remove = false;
        match art {
            Ok(a) => {
                self.preview = Some(Motion::from_art(&a));
                self.current = Some(a);
                self.notice.clear()
            }
            Err(e) => self.notice = e,
        }
    }
    fn read(&mut self, ctx: &Context, load: impl FnOnce() -> Result<Art, String> + Send + 'static) {
        if self.pending.is_some() {
            return;
        }
        let (send, rx) = std::sync::mpsc::channel();
        self.pending = Some(rx);
        self.current = None;
        self.preview = None;
        self.notice.clear();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            if send.send(load()).is_ok() {
                ctx.request_repaint();
            }
        });
    }
    fn close(&mut self) {
        self.open = false;
        self.current = None;
        self.preview = None;
        self.legacy.clear();
        self.pending = None;
        self.path.clear();
        self.names.clear()
    }
}

#[cfg(all(target_os = "linux", feature = "linux-webkit"))]
mod picker {
    use super::{Path, PathBuf};
    use gtk::{
        FileChooserAction as Action, FileChooserNative, FileFilter, ResponseType, prelude::*,
    };

    // GTK patterns are case-sensitive. Keep the native chooser's serializable filters.
    fn patterns(ext: &str) -> Vec<String> {
        if ext.len() > 4 {
            return vec![
                format!("*.{ext}"),
                format!("*.{}", ext.to_ascii_uppercase()),
            ];
        }
        let mut variants = vec![String::from("*.")];
        for ch in ext.chars() {
            if ch.is_ascii_alphabetic() {
                for i in 0..variants.len() {
                    let mut upper = variants[i].clone();
                    upper.push(ch.to_ascii_uppercase());
                    variants.push(upper);
                    variants[i].push(ch.to_ascii_lowercase());
                }
            } else {
                for s in &mut variants {
                    s.push(ch);
                }
            }
        }
        variants
    }
    #[test]
    fn native_media_filter_includes_mixed_case() {
        assert_eq!(patterns("png").len(), 8);
        assert!(patterns("png").contains(&"*.Png".into()));
        assert!(patterns("mp4").contains(&"*.mP4".into()));
    }

    // Keep the file chooser and WebKit on GTK's main thread.
    fn choose(
        action: Action,
        name: Option<&str>,
        multiple: bool,
        folder: Option<&Path>,
        filter: Option<(&str, &[&str])>,
    ) -> Option<Vec<PathBuf>> {
        gtk::init().ok()?;
        let dialog =
            FileChooserNative::new(Some("CanvasTTY"), None::<&gtk::Window>, action, None, None);
        dialog.set_select_multiple(multiple);
        if let Some(folder) = folder {
            dialog.set_current_folder(folder);
        }
        if let Some(name) = name {
            dialog.set_current_name(name);
            dialog.set_do_overwrite_confirmation(true);
        }
        if let Some((label, extensions)) = filter {
            let types = FileFilter::new();
            types.set_name(Some(label));
            for ext in extensions {
                for pattern in patterns(ext) {
                    types.add_pattern(&pattern);
                }
            }
            dialog.add_filter(types);
        }
        let display = gtk::gdk::Display::default()?;
        let restore = (display.type_().name() == "GdkX11Display")
            .then(crate::plugins::desktop::picker_focus)
            .flatten();
        let files = (dialog.run() == ResponseType::Accept).then(|| dialog.filenames());
        // Without an active WebView, GTK may never get another iteration to unmap the chooser.
        dialog.destroy();
        if let Some(restore) = restore {
            display.sync();
            restore();
        } else {
            display.flush();
        }
        files
    }
    pub fn pick_files(folder: Option<&Path>) -> Option<Vec<PathBuf>> {
        choose(Action::Open, None, true, folder, None)
    }
    pub fn pick_file(filter: &str, extensions: &[&str]) -> Option<PathBuf> {
        choose(Action::Open, None, false, None, Some((filter, extensions)))?.pop()
    }
    pub fn folder() -> Option<PathBuf> {
        choose(Action::SelectFolder, None, false, None, None)?.pop()
    }
    pub fn download(name: &str) -> Option<PathBuf> {
        choose(Action::Save, Some(name), false, None, None)?.pop()
    }
    pub(super) fn export_path() -> Option<PathBuf> {
        choose(
            Action::Save,
            Some("CanvasTTY.ctwallpaper"),
            false,
            None,
            Some(("CanvasTTY", &["ctwallpaper"])),
        )?
        .pop()
    }
}
#[cfg(not(target_os = "linux"))]
mod picker {
    use super::{Path, PathBuf};
    use rfd::FileDialog;
    pub fn pick_files(folder: Option<&Path>) -> Option<Vec<PathBuf>> {
        let mut dialog = FileDialog::new();
        if let Some(folder) = folder {
            dialog = dialog.set_directory(folder);
        }
        dialog.pick_files()
    }
    pub fn pick_file(filter: &str, extensions: &[&str]) -> Option<PathBuf> {
        FileDialog::new().add_filter(filter, extensions).pick_file()
    }
    pub fn folder() -> Option<PathBuf> {
        FileDialog::new().pick_folder()
    }
    pub fn download(name: &str) -> Option<PathBuf> {
        FileDialog::new()
            .set_title("CanvasTTY · Сохранить загрузку")
            .set_file_name(name)
            .save_file()
    }
    pub(super) fn export_path() -> Option<PathBuf> {
        FileDialog::new()
            .set_file_name("CanvasTTY.ctwallpaper")
            .add_filter("CanvasTTY", &["ctwallpaper"])
            .save_file()
    }
}
#[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
mod picker {
    use super::{Path, PathBuf};
    pub fn pick_files(_: Option<&Path>) -> Option<Vec<PathBuf>> {
        None
    }
    pub fn pick_file(_: &str, _: &[&str]) -> Option<PathBuf> {
        None
    }
    pub fn folder() -> Option<PathBuf> {
        None
    }
    pub(super) fn export_path() -> Option<PathBuf> {
        None
    }
}
pub use picker::*;
impl Canvas {
    pub fn art_dir(&self) -> PathBuf {
        self.path.with_file_name("wallpapers")
    }
    pub fn workshop(&mut self, ctx: &Context) {
        self.author_jobs(ctx);
        let dir = self.art_dir();
        if let Some(index) = self.panel.workshop.take() {
            self.panel.open = false;
            self.workshop.open(index, &dir)
        }
        let s = &mut self.workshop;
        if !s.open {
            return;
        }
        let l = usize::from(self.w.prefs["locale"] == "en");
        if let Some(job) = &s.pending {
            match job.try_recv() {
                Ok(result) => s.load(result),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200))
                }
                Err(_) => s.load(Err(
                    ["Ошибка чтения обоев", "Wallpaper import failed"][l].into()
                )),
            }
        }
        let colors = crate::controls::palette(&self.w.prefs);
        let key = KEYS[s.target];
        let mut dirty = false;
        let mut open = true;
        Window::new(["Мастерская обоев и Home", "Wallpaper workshop & Home"][l])
            .default_width(660.)
            .vscroll(true)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button(
                            [
                                "Загрузить медиа или .ctwallpaper",
                                "Load media or .ctwallpaper",
                            ][l],
                        )
                        .clicked()
                        && let Some(p) = pick_file(
                            "CanvasTTY",
                            &[
                                "ctwallpaper",
                                "png",
                                "apng",
                                "jpg",
                                "jpeg",
                                "webp",
                                "gif",
                                "mp4",
                                "webm",
                            ],
                        )
                    {
                        s.path = p.display().to_string();
                        s.read(ctx, move || Art::import(&p))
                    }
                    let mut pick = None;
                    let mut legacy = None;
                    ComboBox::from_id_salt("library")
                        .selected_text(["Мои обои", "Wallpapers"][l])
                        .show_ui(ui, |ui| {
                            for name in &s.names {
                                if ui.selectable_label(false, name).clicked() {
                                    pick = Some(name.clone())
                                }
                            }
                            if !s.legacy.is_empty() {
                                ui.separator();
                                ui.weak(["Из CanvasTTY", "From CanvasTTY"][l]);
                                for (name, id) in &s.legacy {
                                    if ui
                                        .push_id(id, |ui| ui.selectable_label(false, name))
                                        .inner
                                        .clicked()
                                    {
                                        legacy = Some(id.clone());
                                    }
                                }
                            }
                        });
                    if let Some(name) = pick
                        && let Some(file) = art_path(&dir, &format!("{PREFIX}{name}"))
                    {
                        s.read(ctx, move || Art::import(&file))
                    }
                    if let Some(id) = legacy
                        && let Some(root) = crate::settings::original_dir()
                    {
                        s.read(ctx, move || crate::wallpaper::registered(&root, &id))
                    }
                    if s.pending.is_some() {
                        ui.spinner();
                    }
                    if ui.button(["Убрать фон", "Remove background"][l]).clicked() {
                        self.art[s.target] = None;
                        if s.target == 1 {
                            self.w.prefs["mediaPath"] = Value::Null;
                            self.avatar = None;
                        }
                        self.w.prefs[key] = if s.target == 0 {
                            json!("none")
                        } else {
                            Value::Null
                        };
                        dirty = true
                    }
                });
                ui.horizontal(|ui| {
                    let field = ui.add(
                        TextEdit::singleline(&mut s.path)
                            .hint_text(
                                [
                                    "Путь к файлу или перетащите его сюда",
                                    "Path or drop a file here",
                                ][l],
                            )
                            .desired_width(ui.available_width() - 104.),
                    );
                    if ui.button(["Открыть", "Open"][l]).clicked()
                        || field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
                    {
                        let file = PathBuf::from(&s.path);
                        s.read(ctx, move || Art::import(&file))
                    }
                });
                if let Some(p) =
                    ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()))
                {
                    s.path = p.display().to_string();
                    s.read(ctx, move || Art::import(&p))
                }
                ui.horizontal(|ui| {
                    for (i, name) in [
                        "Canvas",
                        ["Home · аватарка", "Home · avatar"][l],
                        ["Home · часы", "Home · clock"][l],
                    ]
                    .iter()
                    .enumerate()
                    {
                        ui.selectable_value(&mut s.target, i, *name);
                    }
                });
                if let Some(art) = s.current.as_mut() {
                    ui.add(
                        crate::controls::entry(
                            &mut art.name,
                            ["Название обоев", "Wallpaper name"][l],
                        )
                        .char_limit(100),
                    );
                    let w = ui.available_width().min(620.);
                    let (r, _) =
                        ui.allocate_exact_size(vec2(w, (w * 0.5).min(255.)), Sense::hover());
                    ui.painter().rect_filled(r, 6., crate::BASE);
                    let recipe = &mut art.recipe;
                    let mut refresh = false;
                    if let Some(m) = &mut s.preview {
                        m.custom(ui.painter(), r, recipe, !ctx.input(|i| i.focused), 1., None)
                    }
                    if s.target == 2 {
                        ui.painter().rect_filled(
                            r,
                            6.,
                            Color32::from_black_alpha(
                                (recipe["dim"].as_f64().unwrap_or(0.35) * 255.) as u8,
                            ),
                        );
                        crate::fonts::clock_style(
                            ui.painter(),
                            r.center(),
                            "12:34",
                            64.,
                            &recipe["clockFont"],
                            Color32::WHITE,
                        );
                    }
                    ui.horizontal_wrapped(|ui| {
                        for (k, name) in [
                            ("cover", ["Заполнить с обрезкой", "Fill / crop"][l]),
                            ("contain", ["Показать целиком", "Fit all"][l]),
                        ] {
                            if ui.selectable_label(recipe["fit"] == k, name).clicked() {
                                recipe["fit"] = json!(k)
                            }
                        }
                        let mut v = recipe["pixelated"] == true;
                        if crate::controls::check(
                            ui,
                            &mut v,
                            ["Чёткие пиксели", "Crisp pixels"][l],
                            colors.accent,
                        ) {
                            recipe["pixelated"] = json!(v);
                            refresh = true
                        }
                    });
                    for (k, name, max) in [
                        ("x", "X", 100.),
                        ("y", "Y", 100.),
                        ("dim", ["Затемнение", "Dim"][l], 0.9),
                    ] {
                        let mut v = recipe[k].as_f64().unwrap_or(0.);
                        ui.horizontal(|ui| {
                            ui.add_sized([115., 32.], Label::new(name).halign(Align::Min));
                            let label = format!("{:.0}%", if k == "dim" { v * 100. } else { v });
                            if crate::controls::slider(
                                ui,
                                &mut v,
                                0.0..=max,
                                if k == "dim" { 0.01 } else { 1. },
                                &label,
                                colors,
                            )
                            .changed()
                            {
                                recipe[k] = json!(v)
                            }
                        });
                    }
                    if s.target == 2 {
                        ui.horizontal(|ui| {
                            for font in ["mono", "sans", "serif", "pixel"] {
                                if ui
                                    .selectable_label(recipe["clockFont"] == font, font)
                                    .clicked()
                                {
                                    recipe["clockFont"] = json!(font)
                                }
                            }
                        });
                    }
                    if refresh {
                        s.preview = Some(Motion::from_art(art));
                    }
                    ui.horizontal_wrapped(|ui| {
                        for apply in [false, true] {
                            let title = if apply {
                                ["Сохранить и применить", "Save and apply"][l]
                            } else {
                                ["Сохранить в библиотеку", "Save to library"][l]
                            };
                            if ui.button(title).clicked() {
                                match art.save(&dir) {
                                    Ok(name) => {
                                        if !s.names.contains(&name) {
                                            s.names.push(name.clone())
                                        }
                                        if apply {
                                            self.w.prefs[KEYS[s.target]] =
                                                json!(format!("{PREFIX}{name}"));
                                            if s.target == 1 {
                                                self.w.prefs["mediaPath"] = Value::Null;
                                                self.avatar = None;
                                            }
                                            if s.target == 2 {
                                                self.w.prefs["homeClockFont"] =
                                                    art.recipe["clockFont"].clone();
                                            }
                                            self.art[s.target] = Some(Artwork::new(art));
                                            dirty = true;
                                        }
                                        s.notice = ["Сохранено", "Saved"][l].into()
                                    }
                                    Err(e) => s.notice = e,
                                }
                            }
                        }
                        if ui
                            .button(["Экспорт .ctwallpaper", "Export .ctwallpaper"][l])
                            .clicked()
                            && let Some(p) = export_path()
                        {
                            s.notice = art
                                .export(&p)
                                .map(|_| p.display().to_string())
                                .unwrap_or_else(|e| e)
                        }
                    });
                }
                ui.collapsing(
                    ["Пиксельный генератор", "Pixel generator"][l],
                    |ui| {
                        let palettes = ["night", "forest", "sunset"];
                        ui.horizontal_wrapped(|ui| {
                            for (i, name) in palettes.iter().enumerate() {
                                ui.selectable_value(&mut s.palette, i, *name);
                            }
                            ui.add(DragValue::new(&mut s.seed).prefix("Seed "));
                            if ui
                                .button(["Сгенерировать PNG", "Generate PNG"][l])
                                .clicked()
                            {
                                s.load(Art::generate(s.seed, palettes[s.palette], 1920, 1080))
                            }
                        });
                    },
                );
                ui.label(&s.notice);
            });
        if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            s.close()
        }
        if dirty {
            self.changed(ctx)
        }
    }
}
