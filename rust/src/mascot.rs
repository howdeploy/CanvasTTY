use crate::{controls, workshop};
use eframe::egui::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};
#[cfg(feature = "visual-tests")]
#[path = "mascot_checks.rs"]
pub mod checks;
mod command;
mod contact;
mod continuity;
mod exports;
mod files;
mod pipeline;
#[path = "mascot_playback.rs"]
mod playback;
mod preview;
mod projects;
mod review;
mod sprites;
mod workbench;
pub(crate) use command::command;
#[cfg(test)]
mod fixtures;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Deck {
    cols: usize,
    per_sheet: usize,
    cell: [usize; 2],
    sheets: Vec<Sheet>,
    clips: BTreeMap<String, Vec<(usize, f64)>>,
    #[serde(default)]
    deck: Vec<String>,
    #[serde(default)]
    loops: BTreeMap<String, u32>,
    #[serde(default)]
    follow: BTreeMap<String, (String, f64)>,
    #[serde(default)]
    labels: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    frame_names: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    build_id: String,
}
#[derive(Clone, Deserialize, Serialize)]
struct Sheet {
    file: String,
    rows: usize,
}
fn regular(p: &Path, max: u64) -> Result<(), String> {
    let meta = fs::symlink_metadata(p).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > max {
        return Err("Неверный файл маскота или превышен размер".into());
    }
    Ok(())
}
impl Deck {
    fn parse(raw: &[u8]) -> Result<Self, String> {
        // The original player stores JSON in a fixed assignment. Never evaluate scripts.
        let raw = std::str::from_utf8(raw).map_err(|e| e.to_string())?.trim();
        let data = match raw.strip_prefix("window.SPRITE = ") {
            Some(rest) => rest
                .strip_suffix(';')
                .ok_or("Неверное окончание frames.js")?,
            None => raw,
        };
        let d: Self = serde_json::from_str(data).map_err(|e| e.to_string())?;
        d.validate()?;
        Ok(d)
    }
    fn read(p: &Path) -> Result<Self, String> {
        let raw = crate::material_text::read(crate::material_text::regular(p)?, 1024 * 1024)?;
        let d = Self::parse(&raw)?;
        for sheet in &d.sheets {
            regular(&p.with_file_name(&sheet.file), 32 * 1024 * 1024)?
        }
        Ok(d)
    }
    fn validate(&self) -> Result<(), String> {
        if !(1..=64).contains(&self.cols)
            || !(1..=1024).contains(&self.per_sheet)
            || !(1..=64).contains(&self.sheets.len())
            || !(1..=128).contains(&self.clips.len())
            || self.cell.iter().any(|v| !(1..=4096).contains(v))
        {
            return Err("Недопустимая сетка атласа".into());
        }
        let mut names = std::collections::BTreeSet::new();
        for sheet in &self.sheets {
            if !(1..=64).contains(&sheet.rows)
                || !names.insert(sheet.file.to_lowercase())
                || self.cols * self.cell[0] > 8192
                || sheet.rows * self.cell[1] > 8192
                || self.cols * self.cell[0] * sheet.rows * self.cell[1] > 16_777_216
                || sheet.file.len() > 160
                || sheet.file.chars().any(char::is_control)
                || sheet.file.contains(['/', '\\', ':'])
                || sheet.file.contains("..")
                || !matches!(
                    Path::new(&sheet.file)
                        .extension()
                        .and_then(|v| v.to_str())
                        .map(str::to_ascii_lowercase)
                        .as_deref(),
                    Some("png" | "webp" | "jpg" | "jpeg")
                )
            {
                return Err("Неверный путь или размер атласа".into());
            }
        }
        for (key, frames) in &self.clips {
            if key.trim().is_empty()
                || key == "all"
                || key.chars().any(char::is_control)
                || key.len() > 128
                || frames.is_empty()
                || frames.len() > 1024
            {
                return Err("Неверная последовательность".into());
            }
            for &(id, delay) in frames {
                if !delay.is_finite()
                    || !(0.001..=600.).contains(&delay)
                    || !self.frame_names.is_empty() && id >= self.frame_names.len()
                    || self
                        .sheets
                        .get(id / self.per_sheet)
                        .is_none_or(|s| id % self.per_sheet >= s.rows * self.cols)
                {
                    return Err("Неверный кадр атласа".into());
                }
            }
        }
        if self.deck.len() > 1024
            || self.deck.iter().any(|name| !self.clips.contains_key(name))
            || self.frame_names.len() > self.per_sheet * self.sheets.len()
            || self
                .frame_names
                .iter()
                .any(|s| s.len() > 160 || s.chars().any(char::is_control))
            || self.build_id.len() > 128
            || self.build_id.chars().any(char::is_control)
            || self.labels.values().any(|v| v.len() > 256)
            || self.follow.values().any(|(name, p)| {
                name.contains(':') || !self.clips.contains_key(name) || !(0.0..=1.0).contains(p)
            })
            || !self.clips.contains_key("idle") && self.actions().next().is_none()
        {
            return Err("Нужна доступная анимация".into());
        }
        Ok(())
    }
    fn actions(&self) -> impl Iterator<Item = &str> {
        self.deck
            .iter()
            .chain(self.clips.keys().filter(|_| self.deck.is_empty()))
            .map(String::as_str)
            .filter(|&a| a != "idle" && !a.contains(':') && self.clips.contains_key(a))
    }
    #[cfg(test)]
    fn sequence(&self, action: &str) -> Vec<(usize, f64)> {
        let mut out = vec![];
        for key in [
            format!("{action}:in"),
            action.into(),
            format!("{action}:out"),
        ] {
            if let Some(list) = self.clips.get(&key) {
                out.extend_from_slice(list)
            }
        }
        out
    }
    fn uv(&self, id: usize) -> Rect {
        let local = id % self.per_sheet;
        let row = self.sheets[id / self.per_sheet].rows;
        let size = vec2(1. / self.cols as f32, 1. / row as f32);
        Rect::from_min_size(
            (size * vec2((local % self.cols) as f32, (local / self.cols) as f32)).to_pos2(),
            size,
        )
    }
}
fn load_sheet(path: &Path, size: [usize; 2]) -> Result<ColorImage, String> {
    if size[0] > 8192 || size[1] > 8192 || size[0] * size[1] > 16_777_216 {
        return Err("Слишком большой атлас".into());
    }
    let input = crate::material_text::regular(path)?;
    if input.metadata().map_err(|e| e.to_string())?.len() > 32 * 1024 * 1024 {
        return Err("Слишком большой атлас".into());
    }
    let mut reader = image::ImageReader::new(std::io::BufReader::new(input))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(size[0] as u32);
    limits.max_image_height = Some(size[1] as u32);
    limits.max_alloc = Some(160 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|e| e.to_string())?;
    if image.width() as usize != size[0] || image.height() as usize != size[1] {
        return Err("Размеры ячеек не совпадают с атласом".into());
    }
    Ok(ColorImage::from_rgba_unmultiplied(
        size,
        &image.into_rgba8(),
    ))
}
#[derive(Default)]
struct Player {
    deck: Option<Deck>,
    texture: Option<(usize, TextureHandle)>,
    load: Option<(usize, mpsc::Receiver<Result<ColorImage, String>>)>,
    error: String,
    playback: playback::Playback,
    frame: Option<(usize, f64)>,
    shown: Option<usize>,
    next: Option<Instant>,
}
impl Player {
    fn draw(&mut self, ui: &Ui, p: &Path, area: Rect, selected: &str, paused: bool) {
        if !self.error.is_empty() {
            ui.painter().text(
                area.center(),
                Align2::CENTER_CENTER,
                "⚠",
                FontId::proportional(22.),
                Color32::LIGHT_RED,
            );
            return;
        }
        if self.deck.is_none() {
            match Deck::read(p) {
                Ok(d) => self.deck = Some(d),
                Err(e) => {
                    self.error = e;
                    return;
                }
            }
        }
        let now = Instant::now();
        let Some(d) = self.deck.as_ref() else { return };
        if !paused && self.next.is_some_and(|v| v <= now) {
            self.frame = None;
            self.next = None
        }
        let (id, secs) = *self
            .frame
            .get_or_insert_with(|| self.playback.next(d, selected));
        let sheet = id / d.per_sheet;
        if let Some((i, rx)) = &self.load {
            match rx.try_recv() {
                Ok(Ok(image)) => {
                    self.texture = Some((
                        *i,
                        ui.ctx()
                            .load_texture("mascot", image, TextureOptions::LINEAR),
                    ));
                    self.load = None
                }
                Ok(Err(e)) => {
                    self.error = e;
                    self.load = None;
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = "Ошибка чтения атласа".into();
                    self.load = None;
                    return;
                }
                Err(_) => {
                    if let Some((_, t)) = &self.texture
                        && let Some(id) = self.shown
                    {
                        ui.painter().image(t.id(), area, d.uv(id), Color32::WHITE);
                    }
                    return;
                }
            }
        }
        if self.texture.as_ref().is_none_or(|(i, _)| *i != sheet) {
            if let Some((_, t)) = &self.texture
                && let Some(id) = self.shown
            {
                ui.painter().image(t.id(), area, d.uv(id), Color32::WHITE);
            }
            let path = p.with_file_name(&d.sheets[sheet].file);
            let size = [d.cell[0] * d.cols, d.cell[1] * d.sheets[sheet].rows];
            let (tx, rx) = mpsc::sync_channel(1);
            self.load = Some((sheet, rx));
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _ = tx.send(load_sheet(&path, size));
                ctx.request_repaint()
            });
            return;
        }
        if let Some((_, t)) = &self.texture {
            ui.painter().image(t.id(), area, d.uv(id), Color32::WHITE);
            self.shown = Some(id);
        }
        if !paused && (d.clips.len() > 1 || d.clips.values().any(|frames| frames.len() > 1)) {
            let due = *self
                .next
                .get_or_insert_with(|| now + Duration::from_secs_f64(secs));
            ui.ctx()
                .request_repaint_after(due.saturating_duration_since(now))
        }
    }
}
#[derive(Serialize, Deserialize)]
pub struct Mascot {
    path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project: Option<String>,
    name: String,
    pub(crate) xy: [f32; 2],
    height: f32,
    selected: String,
    paused: bool,
    #[serde(default)]
    pub(crate) hidden: bool,
    #[serde(skip)]
    player: Player,
}
fn constrain(bounds: Rect, drag: Rect, aspect: f32, min: f32, max: f32) -> Rect {
    let horizontal =
        (drag.width() - bounds.width()).abs() / aspect > (drag.height() - bounds.height()).abs();
    let target = if horizontal {
        drag.width() / aspect
    } else {
        drag.height()
    };
    let h = target.clamp(min, max).round();
    let w = (h * aspect).round().max(1.);
    let x = if drag.left() != bounds.left() {
        bounds.right() - w
    } else {
        bounds.left()
    };
    let y = if drag.top() != bounds.top() {
        bounds.bottom() - h
    } else {
        bounds.top()
    };
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

impl Mascot {
    fn menu(&mut self, ui: &mut Ui, l: usize) -> bool {
        let Some(d) = &self.player.deck else {
            return false;
        };
        ui.set_min_width(156.);
        ui.visuals_mut().selection.bg_fill = Color32::from_rgb(81, 65, 93);
        ui.spacing_mut().button_padding = vec2(11., 8.);
        let mut seen = std::collections::BTreeSet::new();
        for name in std::iter::once("all")
            .chain(d.clips.contains_key("idle").then_some("idle"))
            .chain(d.actions())
            .filter(|name| seen.insert(*name))
        {
            let label = d.labels.get(name).map_or_else(
                || match name {
                    "all" => ["Всё подряд", "All actions"][l],
                    "idle" => ["Ожидание", "Idle"][l],
                    _ => name,
                },
                String::as_str,
            );
            if ui
                .add_sized(
                    [ui.available_width(), 33.],
                    Button::selectable(
                        self.selected == name,
                        RichText::new(label)
                            .font(crate::fonts::strong(13.))
                            .color(Color32::from_rgb(245, 242, 247)),
                    )
                    .corner_radius(8.)
                    .truncate(),
                )
                .clicked()
            {
                let changed = self.selected != name;
                self.selected = name.into();
                ui.close();
                return changed;
            }
        }
        false
    }
    pub fn layer(&self) -> u64 {
        Id::new(("mascot", &self.path, &self.name)).value()
    }
    pub fn bounds(&self) -> Rect {
        let ratio = self
            .player
            .deck
            .as_ref()
            .map_or(0.6, |d| d.cell[0] as f32 / d.cell[1] as f32);
        Rect::from_min_size(
            self.xy.into(),
            vec2(ratio, 1.) * self.height.clamp(1., 1100.),
        )
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        offset: Pos2,
        z: f32,
        i: usize,
        selection: &crate::sorting::Selection,
        prefs: &serde_json::Value,
    ) -> bool {
        if self.hidden {
            return false;
        }
        let mut changed = false;
        let bounds = selection.preview(ui.ctx(), self.layer(), self.bounds());
        let area = Rect::from_min_size(offset + bounds.min.to_vec2() * z, bounds.size() * z);
        if selection.selected(self.layer()) {
            ui.painter()
                .rect_stroke(area, 6., (2., crate::ACCENT), StrokeKind::Outside);
        }
        if !ui.clip_rect().intersects(area) {
            self.player.texture = None;
            if self
                .player
                .load
                .as_ref()
                .is_some_and(|(_, rx)| !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)))
            {
                self.player.load = None;
            }
            self.player.next = None;
            return false;
        }
        self.player.draw(
            ui,
            &self.path,
            area,
            &self.selected,
            self.paused || crate::skin::motion_paused(ui),
        );
        let l = usize::from(prefs["locale"] == "en");
        let key = Id::new(("mascot", i));
        let res = ui
            .interact(area, key, Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::Grab);
        if !selection.busy()
            && let Some(delta) = crate::resize::drag_delta(&res)
        {
            self.xy = (Vec2::from(self.xy) + delta / z).into();
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            changed = true;
        }
        let ratio = bounds.aspect_ratio();
        let min = (128. / ratio).max(140.);
        let max = (1600. / ratio).clamp(1., 1100.);
        let min = min.min(max);
        if !selection.busy()
            && let Some(r) = crate::resize::edges(
                ui,
                self.layer(),
                area,
                bounds,
                z,
                Vec2::splat(1.),
                Vec2::splat(f32::MAX),
            )
        {
            let fitted = constrain(bounds, r, ratio, min, max);
            self.height = fitted.height();
            self.xy = fitted.min.into();
            changed = true
        }
        let unit = z.min(area.width() / 86.);
        let icon = |x: f32, name: &str, title: &str| {
            let r = Rect::from_center_size(
                area.right_top() + vec2(-x, 25.) * unit,
                Vec2::splat(34. * unit),
            );
            let button = ui
                .interact(r, key.with(name), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, title));
            button
        };
        let gear = icon(63., "gear", ["Выбрать анимацию", "Choose animation"][l]);
        let close = icon(25., "close", ["Закрыть", "Close"][l]);
        let popup = Popup::menu(&gear)
            .anchor(gear.rect.with_max_x(area.right()))
            .align(RectAlign::BOTTOM_END);
        let over = ui.rect_contains_pointer(area)
            || popup.is_open()
            || gear.has_focus()
            || close.has_focus();
        let alpha =
            crate::easing::state(ui.ctx(), key.with("fade"), over, 0.16, crate::easing::ease);
        if alpha > 0. {
            let paint = ui.painter();
            let ink = Color32::from_rgb(245, 242, 247).gamma_multiply(alpha);
            let base = Color32::from_black_alpha(206).gamma_multiply(alpha);
            for (button, name) in [(&gear, "gear"), (&close, "close")] {
                let bg = if button.hovered() {
                    Color32::from_rgb(57, 51, 64)
                } else {
                    Color32::from_rgb(39, 36, 46)
                };
                paint.rect_filled(
                    button.rect,
                    (9. * unit) as u8,
                    bg.gamma_multiply(alpha * 0.91),
                );
                crate::skin::glyph(paint, button.rect.center(), name, 19. * unit, ink);
            }
            let corner = area.right_bottom();
            paint.rect_filled(
                Rect::from_min_max(corner - Vec2::splat(24. * unit), corner),
                CornerRadius {
                    nw: (7. * unit) as u8,
                    ..Default::default()
                },
                base,
            );
            paint.add(Shape::line(
                [vec2(15., 6.), vec2(6., 6.), vec2(6., 15.)]
                    .map(|v| corner - v * unit)
                    .to_vec(),
                (2. * unit, ink),
            ));
        }
        if close.clicked() {
            self.hidden = true;
            self.player = Player::default();
            return true;
        }
        popup
            .frame(
                Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(36, 33, 42, 245))
                    .inner_margin(5)
                    .corner_radius(12.)
                    .stroke((1., Color32::from_rgb(99, 93, 107))),
            )
            .show(|ui| {
                ui.set_width(210.);
                ScrollArea::vertical()
                    .max_height(344.)
                    .show(ui, |ui| changed |= self.menu(ui, l));
            });
        res.context_menu(|ui| {
            let colors = controls::palette(prefs);
            ui.set_min_width(236.);
            ui.strong(&self.name);
            if !self.player.error.is_empty() {
                ui.label(&self.player.error);
            }
            changed |= controls::check(ui, &mut self.paused, ["Пауза", "Pause"][l], colors.accent);
            ui.label(["Размер", "Size"][l]);
            let mut height = f64::from(self.height);
            let label = format!("{height:.0} px");
            if controls::slider(ui, &mut height, 64.0..=1024., 1., &label, colors).changed() {
                self.height = height as f32;
                changed = true;
            }
            changed |= self.menu(ui, l);
        });
        changed
    }
}
#[derive(Default)]
pub struct Creator {
    pub open: bool,
    desk: workbench::Desk,
    file: Option<PathBuf>,
    name: String,
    error: String,
    columns: usize,
    rows: usize,
    fps: usize,
    thumbnail: Option<TextureHandle>,
    size: [u32; 2],
}
fn add(list: &mut Vec<Mascot>, path: PathBuf, name: String) -> Result<(), String> {
    if list.len() >= 8 && !list.iter().any(|m| m.path == path) {
        return Err("Максимум восемь маскотов".into());
    }
    let deck = Deck::read(&path)?;
    let mut m = Mascot {
        path,
        project: None,
        name,
        xy: [60., 80.],
        height: 240.,
        selected: "all".into(),
        paused: false,
        hidden: false,
        player: Player {
            deck: Some(deck),
            ..Default::default()
        },
    };
    if let Some(old) = list.iter_mut().find(|v| v.path == m.path) {
        m.xy = old.xy;
        m.height = old.height;
        m.paused = old.paused;
        *old = m;
    } else {
        list.push(m)
    }
    Ok(())
}
fn source(file: &Path) -> Result<(Vec<u8>, image::RgbaImage, &'static str), String> {
    let bytes = crate::material_text::read(crate::material_text::regular(file)?, 20 * 1024 * 1024)?;
    let (rgba, ext) = decode(&bytes, true)?;
    if rgba.width() < 32 || rgba.height() < 32 || !rgba.pixels().any(|p| p.0[3] != 0) {
        return Err("Нужен видимый персонаж на изображении от 32 до 4096 пикселей".into());
    }
    Ok((bytes, rgba, ext))
}
fn decode(bytes: &[u8], jpeg: bool) -> Result<(image::RgbaImage, &'static str), String> {
    use image::ImageDecoder;
    let ext = match image::guess_format(bytes) {
        Ok(image::ImageFormat::Png) => "png",
        Ok(image::ImageFormat::Jpeg) if jpeg => "jpg",
        _ => return Err("Нужно изображение PNG или JPEG".into()),
    };
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_height = Some(4096);
    limits.max_image_width = Some(4096);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let orientation = if ext == "jpg" {
        Some(decoder.orientation().map_err(|e| e.to_string())?)
    } else {
        None
    };
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    if let Some(orientation) = orientation {
        img.apply_orientation(orientation)
    }
    Ok((img.into_rgba8(), ext))
}
impl Creator {
    fn reset(&mut self, open: bool) {
        self.desk.viewer = None;
        *self = Self {
            open,
            desk: std::mem::take(&mut self.desk),
            ..Default::default()
        };
    }
    fn pick(&mut self, ctx: &Context, f: PathBuf) -> Result<(), String> {
        let (_, img, _) = source(&f)?;
        self.size = [img.width(), img.height()];
        let thumb = image::imageops::thumbnail(&img, 240, 200);
        self.thumbnail = Some(ctx.load_texture(
            "mascot thumbnail",
            ColorImage::from_rgba_unmultiplied(
                [thumb.width() as usize, thumb.height() as usize],
                &thumb,
            ),
            TextureOptions::LINEAR,
        ));
        self.name = f
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .take(52)
            .collect();
        self.file = Some(f);
        self.columns = 1;
        self.rows = 1;
        self.fps = 8;
        self.error.clear();
        Ok(())
    }
    fn create(&self, parent: &Path) -> Result<PathBuf, String> {
        let (bytes, rgba, ext) = source(self.file.as_ref().ok_or("Выберите файл")?)?;
        if self.name.trim().is_empty() || self.name.chars().any(char::is_control) {
            return Err("Укажите имя".into());
        }
        let cols = self.columns;
        let rows = self.rows;
        let (w, h) = (rgba.width() as usize, rgba.height() as usize);
        if !(1..=32).contains(&cols)
            || !(1..=32).contains(&rows)
            || !(1..=60).contains(&self.fps)
            || !w.is_multiple_of(cols)
            || !h.is_multiple_of(rows)
        {
            return Err("Размеры изображения должны делиться на число строк и столбцов".into());
        }
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let dir = tempfile::Builder::new()
            .prefix("mascot-")
            .tempdir_in(parent)
            .map_err(|e| e.to_string())?;
        let file = "character.png";
        let frames: Vec<_> = (0..cols * rows)
            .map(|n| (n, 1. / self.fps as f64))
            .collect();
        let manifest = serde_json::json!({"cols":cols,"perSheet":rows*cols,"cell":[w/cols,h/rows],"sheets":[{"file":file,"rows":rows}],"clips":{"idle":frames}});
        files::store_reference(dir.path(), &bytes, &rgba, ext)?;
        let path = dir.path().join("motion.json");
        fs::write(
            &path,
            serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        Deck::read(&path)?;
        Ok(dir.keep().join("motion.json"))
    }
    pub fn settings(
        &mut self,
        ui: &mut Ui,
        list: &mut Vec<Mascot>,
        l: usize,
        c: crate::controls::Palette,
    ) -> bool {
        let mut changed = false;
        ui.label(RichText::new(["Создавайте анимированных персонажей из PNG или JPG и размещайте их на канвасе.","Create animated characters from PNG or JPG and place them on your canvas."][l]).size(11.).color(c.muted));
        if list.len() < 8 {
            let (r, button) =
                ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::click());
            ui.painter().rect_filled(
                r,
                8.,
                if button.hovered() {
                    c.soft
                } else {
                    c.soft.gamma_multiply(0.7)
                },
            );
            ui.painter().rect_stroke(
                r,
                8.,
                (1., c.accent.gamma_multiply(0.5)),
                StrokeKind::Inside,
            );
            crate::skin::glyph(
                ui.painter(),
                r.center() - vec2(64., 0.),
                "image-plus",
                19.,
                c.fg,
            );
            ui.painter().text(
                r.center() + vec2(10., 0.),
                Align2::CENTER_CENTER,
                ["Создать маскота", "Create mascot"][l],
                crate::fonts::strong(12.),
                c.fg,
            );
            if button.clicked() {
                self.reset(true);
            }
        }
        if self.desk.rows(ui, list, l) {
            self.open = true;
        }
        let mut remove = None;
        for (i, m) in list.iter_mut().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.strong(&m.name);
                changed |= controls::check(ui, &mut m.paused, ["Пауза", "Pause"][l], c.accent);
                if ui
                    .button(if m.hidden {
                        ["На холст", "Show on canvas"][l]
                    } else {
                        ["На Home", "Move to Home"][l]
                    })
                    .clicked()
                {
                    m.hidden = false;
                    m.xy = [60., 80.];
                    changed = true
                }
                if ui.button(["Обновить", "Reload"][l]).clicked() {
                    m.player = Player::default()
                }
                if ui.button(["Экспорт ZIP", "Export ZIP"][l]).clicked() {
                    self.desk.export(ui.ctx(), m.path.clone());
                }
                if ui.button(["Убрать", "Remove"][l]).clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            list.remove(i);
            changed = true;
        }
        changed
    }
}
impl crate::Canvas {
    pub fn mascot_dialog(&mut self, ctx: &Context) {
        let dir = self.path.with_file_name("mascots");
        self.panel.mascot.desk.root = dir.clone();
        if self.panel.mascot.desk.poll(&mut self.w.mascots) {
            self.panel.mascot.reset(false);
            self.panel.open = false;
            self.jump = Some(crate::HOME);
            self.changed(ctx);
        }
        if !self.panel.mascot.open {
            return;
        }
        self.panel.open = false;
        let l = usize::from(self.w.prefs["locale"] == "en");
        let colors = controls::palette(&self.w.prefs);
        let state = &mut self.panel.mascot;
        let mut done = false;
        let mut edit = None;
        let popup=Modal::new("create-mascot".into()).frame(Frame::new().fill(colors.base).corner_radius(17.).inner_margin(18).stroke((1.,colors.muted.gamma_multiply(0.3)))).show(ctx,|ui|{
            ui.spacing_mut().button_padding=vec2(12.,8.);
            ui.spacing_mut().item_spacing=vec2(9.,8.);
            ui.visuals_mut().override_text_color=Some(colors.fg);
            ScrollArea::vertical().max_height((ctx.screen_rect().height()-118.).max(140.)).show(ui,|ui|{
            let viewer=state.desk.viewer.is_some();
            ui.set_width((if viewer{730_f32}else{520_f32}).min(ctx.screen_rect().width()-64.).max(180.));
            if viewer {
                edit=state.desk.show(ui,l,colors.accent);
                if ui.button(["Закрыть","Close"][l]).clicked(){state.open=false;}
                return;
            }
            ui.heading(["Создать маскота","Create mascot"][l]);
            ui.label(["Загрузите PNG или JPEG с персонажем. Подойдёт и лист спрайтов с кадрами одинакового размера.","Pick a PNG or JPEG character or a sheet of equally sized animation frames."][l]);
            let label=if state.file.is_some(){["Изменить изображение","Replace image"][l]}else{["Нажмите или перетащите PNG или JPG персонажа","Click or drop a PNG or JPG character"][l]};
            let file=if ui.add_sized([ui.available_width(),58.],Button::new(label)).clicked(){
                workshop::pick_file("PNG · JPG",&["png","jpg","jpeg"])
            }else{ctx.input(|i|i.raw.dropped_files.first().and_then(|x|x.path.clone()))};
            if let Some(f)=file&&let Err(e)=state.pick(ctx,f){state.error=e;}
            if let Some(t)=&state.thumbnail{
                ui.horizontal(|ui|{
                    let size=vec2(state.size[0]as f32,state.size[1]as f32);
                    ui.image((t.id(),size*(150./size.max_elem())));
                    ui.vertical(|ui|{
                        ui.add(controls::entry(&mut state.name,["Имя","Name"][l]).char_limit(65).desired_width(192.));
                        ui.label(format!("{} × {}",state.size[0],state.size[1]));
                        ui.horizontal(|ui|{ui.label(["Столбцы","Columns"][l]);ui.add(DragValue::new(&mut state.columns).range(1..=32));});
                        ui.horizontal(|ui|{ui.label(["Строки","Rows"][l]);ui.add(DragValue::new(&mut state.rows).range(1..=32));});
                        if state.rows*state.columns>1{
                            let mut fps=state.fps as f64;
                            let label=format!("{} fps",state.fps);
                            if controls::slider(ui,&mut fps,1.0..=60.,1.,&label,colors).changed(){state.fps=fps as usize}
                        }
                    });
                });
            }
            ui.horizontal_wrapped(|ui|{
                if ui.button(["Импорт JSON, JS или ZIP","Import JSON, JS or ZIP"][l]).clicked()&&let Some(p)=workshop::pick_file("motion.json · frames.js · ZIP",&["json","js","zip"]){
                    let name=p.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned();
                    let archive=p.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("zip"));
                    let name=if archive{p.file_stem().unwrap_or_default().to_string_lossy().into_owned()}else{name};
                    let path=if archive{sprites::import(&p,&dir)}else{Ok(p)};
                    match path.and_then(|p|add(&mut self.w.mascots,p,name)){Ok(())=>done=true,Err(e)=>state.error=e}
                }
                if ui.button(["Отмена","Cancel"][l]).clicked(){state.open=false;}
                if state.file.is_some(){
                    let here=ui.add(controls::action(["Разместить","Place on canvas"][l],colors.accent)).clicked();
                    if here{
                        match state.create(&dir).and_then(|p|add(&mut self.w.mascots,p,state.name.clone())){
                            Ok(())=>done=true,Err(e)=>state.error=e
                        }
                    }
                }
            });
            if let Some(file)=&state.file {
                ui.separator();
                ui.label(["Мастерская сохраняет копию изображения. Для Codex откроется отдельный диалог запуска с обычными разрешениями. Установку нужно подтвердить отдельно.","The workbench keeps a copy of your image. Codex opens a separate launch dialog with normal permissions. Installation requires separate approval."][l]);
                ui.horizontal_wrapped(|ui|{
                    let local=ui.button(["Мастерская","Workbench"][l]).clicked();
                    let agent=ui.button(["Анимация с Codex…","Animate with Codex…"][l]).clicked();
                    if local || agent {
                        match projects::prepare(file,&dir,&state.name){
                            Ok(root) if agent=>edit=Some(root),
                            Ok(root)=>state.desk.open(root),
                            Err(e)=>state.error=e
                        }
                    }
                });
            }
            if !state.error.is_empty(){ui.colored_label(Color32::LIGHT_RED,&state.error);}
        });
        });
        let preview = state.desk.open_tab.take();
        if popup.should_close() || !state.open || done || edit.is_some() || preview.is_some() {
            state.reset(false);
            self.panel.open = !done && edit.is_none() && preview.is_none();
        }
        if let Some(url) = preview {
            if let Some(id) = self.w.add(crate::workspace::BROWSER, ctx)
                && let Some(card) = self.w.cards.iter_mut().find(|c| c.id == id)
            {
                match card.browser.command("browser_new_tab", &json!({"url":url})) {
                    Ok(_) => {
                        self.full = None;
                        self.jump = Some(id);
                        self.focus = Some(id);
                        self.changed(ctx);
                    }
                    Err(e) => self.error = e,
                }
            } else {
                self.error = ["Не удалось открыть браузер", "Could not open browser"][l].into();
            }
        }
        if done {
            self.jump = Some(crate::HOME);
            self.changed(ctx);
        }
        if let Some(p) = edit {
            match std::env::current_exe() {
                Ok(exe) => {
                    self.choose(1);
                    self.launch_form.dir = Some(p.display().to_string());
                    self.options.profile = "normal".into();
                    self.options.initial = Some(projects::prompt(&exe));
                }
                Err(e) => self.error = e.to_string(),
            }
        }
    }
}
#[test]
fn local_mascot_keeps_original_and_splits_sheet() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("avatar.png");
    let original = include_bytes!("../assets/codex-128.png");
    fs::write(&path, original).unwrap();
    let mut maker = Creator::default();
    maker.pick(&Context::default(), path.clone()).unwrap();
    maker.columns = 2;
    maker.rows = 2;
    let output = maker.create(&root.path().join("projects")).unwrap();
    let deck = Deck::read(&output).unwrap();
    assert_eq!(deck.sequence("idle").len(), 4);
    assert_eq!(fs::read(&path).unwrap(), original);
    maker.columns = 31;
    assert!(maker.create(&root.path().join("projects")).is_err());
    fs::write(&path, "not a png").unwrap();
    assert!(source(&path).is_err());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clip_order_and_validation() {
        let mut deck:Deck=serde_json::from_str(r#"{"cols":2,"perSheet":4,"cell":[32,32],"sheets":[{"file":"atlas.webp","rows":2}],"clips":{"run:in":[[0,0.3]],"run":[[1,0.2],[2,0.2]],"run:out":[[3,0.5]]}}"#).unwrap();
        assert!(deck.validate().is_ok());
        assert_eq!(
            deck.sequence("run").iter().map(|v| v.0).collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
        assert_eq!(deck.uv(3).min, pos2(0.5, 0.5));
        deck.sheets[0].file = "../secret.webp".into();
        assert!(deck.validate().is_err())
    }
    #[test]
    #[ignore = "requires original mascot fixtures"]
    fn original_mascots() {
        let root = PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap())
            .join("mascot-pipeline/examples/motion-library");
        for set in ["set-a", "set-b", "set-c"] {
            let p = root.join(set).join("motion.json");
            let d = Deck::read(&p).unwrap();
            for sheet in &d.sheets {
                let (w, h) = image::image_dimensions(p.with_file_name(&sheet.file)).unwrap();
                assert_eq!(
                    [w as usize, h as usize],
                    [d.cell[0] * d.cols, d.cell[1] * sheet.rows]
                );
            }
        }
    }
}
