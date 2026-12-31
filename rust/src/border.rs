//! Frame layout follows v2.2.2 SkinLayout.ts. Only visible artwork stays resident.
mod creator;
pub(crate) mod custom;
pub mod pack;
pub(crate) mod stream;
use crate::{
    controls::rgb,
    easing, fonts,
    settings::text,
    skin::glyph,
    workspace::{BROWSER, Card, FILES, NOTE},
};
use eframe::egui::*;
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, OnceLock},
    time::Duration,
};

pub(crate) fn builtin(id: &str) -> bool {
    SKINS.iter().any(|item| item.0 == id)
        || id.starts_with("pixel:") && crate::catalog::known_canvas(id)
}
const SKINS: [(&str, &str); 15] = [
    ("classic", "borderSkinClassic"),
    ("minimal", "borderSkinMinimal"),
    ("glass", "borderSkinGlass"),
    ("cyber", "borderSkinCyber"),
    ("nord", "borderSkinNord"),
    ("gradient", "borderSkinGradient"),
    ("cybercore", "borderSkinCybercore"),
    ("titanium", "borderSkinTitanium"),
    ("retro", "borderSkinRetro"),
    ("sakura", "borderSkinSakura"),
    ("matrix", "borderSkinMatrix"),
    ("forest-cabin", "borderSkinForestCabin"),
    ("gold-black", "borderSkinGoldBlack"),
    ("cat", "borderSkinCat"),
    ("gothic-eclipse", "borderSkinGothicEclipse"),
];

#[derive(Deserialize)]
pub struct Layout {
    art: [f32; 4],
    surface: [f32; 4],
    buttons: [f32; 4],
    files: [Arc<str>; 3],
}
type Layouts = HashMap<String, HashMap<String, Arc<Layout>>>;
static LAYOUTS: LazyLock<Layouts> =
    LazyLock::new(|| serde_json::from_str(include_str!("../assets/pixel-layout.json")).unwrap());

pub(crate) fn frame_group(file: &str) -> Option<&'static str> {
    LAYOUTS
        .iter()
        .find(|(_, levels)| {
            levels
                .values()
                .any(|level| level.files.iter().any(|f| &**f == file))
        })
        .map(|(id, _)| id.as_str())
}
pub fn pixel(id: &str) -> bool {
    SKINS[9..].iter().any(|(name, _)| *name == id) || pack::get(id).is_some()
}
pub fn layout(skin: &str, detail: &str, full: bool) -> Option<Arc<Layout>> {
    let level = if full { "master" } else { detail };
    if skin.starts_with("pixel:") {
        return pack::layout(skin, level);
    }
    let levels = LAYOUTS.get(skin)?;
    levels
        .get(level)
        .or_else(|| levels.get("detailed"))
        .cloned()
}
pub fn terminal(c: &Card) -> bool {
    !matches!(c.kind, NOTE | BROWSER | FILES)
}

pub fn accent(id: &str) -> Color32 {
    rgb(match id {
        "minimal" => 0xd5dfe6,
        "glass" => 0xdff5ff,
        "cyber" => 0x50d9de,
        "nord" => 0x8fa8b3,
        "gradient" => 0xd28ac3,
        "cybercore" => 0x29c7ed,
        "titanium" => 0x728ba9,
        "retro" => 0xdbc7a4,
        "sakura" => 0xe77ca7,
        "matrix" => 0x36e886,
        "forest-cabin" => 0xefab68,
        "gold-black" => 0xf2c04d,
        "cat" => 0xf5a742,
        "gothic-eclipse" => 0xdb7955,
        _ => 0xffffff,
    })
}
pub fn radius(skin: &str) -> f32 {
    match skin {
        "minimal" => 6.,
        "cyber" => 7.,
        "glass" | "gradient" => 13.,
        "nord" => 9.,
        "cybercore" => 4.,
        "titanium" => 3.,
        "retro" => 2.,
        _ => 17.,
    }
}
pub fn edge(skin: &str, z: f32) -> Stroke {
    let scale = match skin {
        "titanium" => 4.,
        "retro" => 5.,
        "gradient" | "cyber" | "nord" | "cybercore" => 2.,
        _ => 1.,
    };
    let c = match skin {
        "minimal" => accent(skin).gamma_multiply(0.42),
        "glass" => accent(skin).gamma_multiply(0.6),
        "classic" | "" => Color32::from_white_alpha(20),
        _ => accent(skin),
    };
    Stroke::new(scale * z, c)
}
pub fn surface_color(name: &str, app: &str) -> Color32 {
    if pixel(name) {
        return rgb(0x0a0a0d);
    }
    rgb(match app {
        "midnight" => 0x171a24,
        "signal" => 0x171a20,
        "greenhouse" => 0x14201b,
        "atelier" => 0x202026,
        _ => 0x202430,
    })
}

fn gradient(p: &Painter, r: Rect, vertical: bool, stops: &[(f32, u32)], opacity: f32) {
    if !r.is_positive() || opacity <= 0. {
        return;
    }
    let mut mesh = Mesh::default();
    for (index, &(k, hex)) in stops.iter().enumerate() {
        let c = if hex == 0 {
            Color32::TRANSPARENT
        } else {
            rgb(hex).gamma_multiply(opacity)
        };
        let a = r.min
            + if vertical {
                vec2(0., r.height() * k)
            } else {
                vec2(r.width() * k, 0.)
            };
        let b = a + if vertical {
            vec2(r.width(), 0.)
        } else {
            vec2(0., r.height())
        };
        mesh.colored_vertex(a, c);
        mesh.colored_vertex(b, c);
        let i = index as u32 * 2;
        if i >= 2 {
            mesh.add_triangle(i - 2, i - 1, i);
            mesh.add_triangle(i, i - 1, i + 1);
        }
    }
    p.add(mesh);
}
pub fn header(
    p: &Painter,
    r: Rect,
    skin: &str,
    z: f32,
    base: Color32,
    curve: CornerRadius,
    animate: bool,
) {
    let stops: &[(f32, u32)] = match skin {
        "glass" => &[(0., 0x4c5966), (0.55, 0x454d61), (1., 0x63526a)],
        "cyber" => &[(0., 0x123c44), (0.68, 0x202c3c), (1., 0x432b4b)],
        "nord" => &[(0., 0x526e7a), (1., 0x344b58)],
        "gradient" => &[(0., 0x564152), (0.5, 0x51445d), (1., 0x315b67)],
        "cybercore" => &[
            (0., 0x24516a),
            (0.08, 0x162c40),
            (0.46, 0x0d1725),
            (0.94, 0x18364a),
            (1., 0x2ed0ef),
        ],
        "titanium" => &[
            (0., 0xd1dfeb),
            (0.04, 0x879bb2),
            (0.13, 0x526982),
            (0.48, 0x26364c),
            (0.88, 0x384f69),
            (1., 0x101a28),
        ],
        "retro" => &[
            (0., 0xfff5de),
            (0.12, 0xe9d9b9),
            (0.88, 0xc3ad88),
            (1., 0x8b785d),
        ],
        _ => &[],
    };
    if stops.is_empty() {
        p.rect_filled(
            r,
            curve,
            if skin == "minimal" {
                rgb(0x292d33).gamma_multiply(base.a() as f32 / 255.)
            } else {
                base
            },
        );
        return;
    }
    gradient(
        p,
        r,
        !matches!(skin, "cyber" | "gradient"),
        stops,
        base.a() as f32 / 255.,
    );
    if !animate || p.ctx().style().animation_time == 0. {
        return;
    }
    let (period, delay, colors): (f64, f64, &[(f32, u32)]) = match skin {
        "cybercore" => (
            9.,
            0.,
            &[
                (0.38, 0),
                (0.41, 0x38d7f2),
                (0.43, 0x38d7f2),
                (0.43, 0),
                (0.46, 0),
                (0.47, 0xd8fbff),
                (0.49, 0xd8fbff),
                (0.49, 0),
                (0.52, 0),
                (0.53, 0x38d7f2),
                (0.56, 0x38d7f2),
                (0.6, 0),
            ],
        ),
        "titanium" => (
            12.,
            1.8,
            &[
                (0.43, 0),
                (0.47, 0xb9cbdc),
                (0.5, 0xf5fbff),
                (0.53, 0xa9bfd2),
                (0.58, 0),
            ],
        ),
        "retro" => (
            16.,
            2.7,
            &[
                (0.42, 0),
                (0.47, 0xbf8954),
                (0.5, 0xffe5b0),
                (0.53, 0xc88c56),
                (0.59, 0),
            ],
        ),
        _ => return,
    };
    if !p.ctx().input(|i| i.focused) {
        return;
    }
    let elapsed = p.ctx().input(|i| i.time) - delay;
    if elapsed < 0. {
        p.ctx()
            .request_repaint_after(Duration::from_secs_f64(-elapsed));
        return;
    }
    let phase = ((elapsed / period) % 1.) as f32;
    let alpha = sweep(phase);
    let track = Rect::from_min_max(
        r.min + vec2((r.width() * 0.08).clamp(34. * z, 68. * z), z),
        r.right_top() + vec2(-(r.width() * 0.10).clamp(44. * z, 88. * z), 3. * z),
    );
    let strip = Rect::from_min_size(
        track.min - vec2(track.width() * (1. - phase), 0.),
        vec2(track.width() * 2., track.height()),
    );
    gradient(
        &p.with_clip_rect(p.clip_rect().intersect(track)),
        strip,
        false,
        colors,
        alpha,
    );
    p.ctx().request_repaint_after(Duration::from_millis(16));
}
fn sweep(phase: f32) -> f32 {
    let t = phase.min(1. - phase);
    if t < 0.19 {
        t / 0.19 * 0.48
    } else {
        0.48 + (t - 0.19) / 0.31 * 0.2
    }
}

impl Layout {
    fn artwork(&self, state: usize) -> &Arc<str> {
        if self.files[state].as_ref() == "gold_black_l1_working" {
            &self.files[0]
        } else {
            &self.files[state]
        }
    }
    pub fn surface(&self, rect: Rect) -> Rect {
        let [x, y, r, b] = self.surface;
        Rect::from_min_max(
            rect.min + vec2(x, y) * rect.size(),
            rect.min + vec2(r, b) * rect.size(),
        )
    }
    fn plaque(&self, rect: Rect) -> Rect {
        let [x, y, w, h] = self.buttons;
        Rect::from_min_size(
            rect.min + vec2(x, y) * rect.size(),
            vec2(w, h) * rect.size(),
        )
    }
    pub fn buttons(
        &self,
        ui: &Ui,
        rect: Rect,
        id: Id,
        color: Color32,
        full: bool,
        l: usize,
    ) -> Option<usize> {
        let r = self.plaque(rect);
        let size = (r.height() - 4.).min((r.width() - 20.) / 4.).clamp(7., 22.);
        let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        p.rect_filled(r, 3., rgb(0x17161e));
        for (n, icon) in [
            "close",
            if full { "copy" } else { "square" },
            "adjust",
            "find",
        ]
        .iter()
        .enumerate()
        {
            let center = pos2(
                r.right() - 4. - (n as f32 + 0.5) * (r.width() - 8.) / 4.,
                r.center().y,
            );
            let btn = Rect::from_center_size(center, Vec2::splat(size));
            let tooltip = match n {
                0 => text("close", l),
                1 => text(
                    if full {
                        "exitFullscreen"
                    } else {
                        "enterFullscreen"
                    },
                    l,
                ),
                2 => ["Параметры окна", "Window options"][l],
                _ => ["Поиск по выводу", "Search output"][l],
            };
            let response = ui
                .interact(btn, id.with(("pixel-action", n)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tooltip);
            if response.hovered() {
                p.rect_filled(btn, 3., color.gamma_multiply(0.21));
            }
            glyph(&p, center, icon, size * 0.74, color);
            if response.clicked() {
                return Some(n);
            }
        }
        None
    }
}

fn load(path: &std::path::Path, thumbnail: bool) -> Option<ColorImage> {
    let data =
        crate::material_text::read(crate::material_text::regular(path).ok()?, 8 * 1024 * 1024)
            .ok()?;
    let decoder = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(data)).ok()?;
    use image::ImageDecoder;
    if decoder.dimensions() != (1536, 1024) {
        return None;
    }
    let image = image::DynamicImage::from_decoder(decoder).ok()?;
    let image = if thumbnail {
        image.thumbnail_exact(288, 192)
    } else {
        image
    }
    .into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        &image,
    ))
}
#[derive(Clone)]
struct Art {
    key: Arc<str>,
    handle: TextureHandle,
    uv: Rect,
}
struct Display {
    current: Art,
    fading: Vec<(Art, f64)>,
    frame: u64,
}
struct Asset {
    frame: u64,
    handle: Arc<OnceLock<Option<TextureHandle>>>,
}
#[derive(Default)]
pub struct Cache {
    assets: HashMap<Arc<str>, Asset>,
    live: HashMap<Arc<str>, stream::Stream>,
    cards: HashMap<u64, Display>,
}
impl Cache {
    pub fn retry_missing(&mut self) {
        self.assets
            .retain(|_, a| !a.handle.get().is_some_and(Option::is_none));
    }
    pub fn finish(&mut self, ctx: &Context) {
        if self.cards.is_empty() && self.assets.is_empty() && self.live.is_empty() {
            return;
        }
        let n = ctx.cumulative_frame_nr();
        self.cards.retain(|_, card| card.frame == n);
        self.assets.retain(|_, art| art.frame == n);
        self.live.retain(|_, art| art.frame == n);
    }
    fn get(&mut self, ctx: &Context, key: &Arc<str>, paused: bool) -> Option<TextureHandle> {
        let frame = ctx.cumulative_frame_nr();
        if key.starts_with("pixel:") {
            let stream = self
                .live
                .entry(key.clone())
                .or_insert_with(|| stream::Stream::open(ctx, key.clone()));
            return stream.update(ctx, frame, paused);
        }
        let entry = self.assets.entry(key.clone()).or_insert_with(|| {
            let key = key.clone();
            let handle = Arc::new(OnceLock::new());
            let result = handle.clone();
            if let Some(path) = crate::catalog::frame_path(&key) {
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let texture = load(&path, false).map(|image| {
                        ctx.load_texture(key.as_ref(), image, TextureOptions::NEAREST)
                    });
                    let _ = result.set(texture);
                    ctx.request_repaint();
                });
            } else {
                let _ = result.set(None);
            }
            Asset { frame, handle }
        });
        entry.frame = frame;
        entry.handle.get()?.clone()
    }
    pub fn draw(
        &mut self,
        p: &Painter,
        rect: Rect,
        id: u64,
        layout: &Layout,
        state: usize,
        paused: bool,
    ) {
        let key = layout.artwork(state);
        let frame = p.ctx().cumulative_frame_nr();
        let now = p.ctx().input(|i| i.time);
        if let Some(texture) = self.get(p.ctx(), key, paused) {
            let [x, y, x2, y2] = layout.art;
            let art = Art {
                key: key.clone(),
                handle: texture,
                uv: Rect::from_min_max(pos2(x, y), pos2(x2, y2)),
            };
            let current = self.cards.entry(id).or_insert_with(|| Display {
                current: art.clone(),
                frame,
                fading: vec![],
            });
            if current.current.key != *key {
                let old = std::mem::replace(&mut current.current, art);
                if p.ctx().style().animation_time != 0. {
                    current.fading.push((old, now));
                }
            }
        }
        let Some(view) = self.cards.get_mut(&id) else {
            p.rect_stroke(rect, 5., (2., Color32::LIGHT_BLUE), StrokeKind::Inside);
            return;
        };
        view.frame = frame;
        p.image(
            view.current.handle.id(),
            rect,
            view.current.uv,
            Color32::WHITE,
        );
        if key != &layout.files[state] && rect.width() >= 64. {
            let origin = rect.center_top();
            p.rect_filled(
                Rect::from_min_size(origin + vec2(-8., 4.), vec2(16., 8.)),
                0.,
                rgb(0x6b4a0b),
            );
            for x in [-5., -1., 3.] {
                p.rect_filled(
                    Rect::from_min_size(origin + vec2(x, 6.), vec2(3., 4.)),
                    0.,
                    rgb(0xf2bc37),
                );
            }
        }
        view.fading.retain(|(_, t)| now - *t < 0.18);
        for (old, t) in view.fading.iter().rev() {
            let alpha = 1. - easing::bezier(((now - t) / 0.18) as f32, 0.42, 0., 0.58, 1.);
            p.image(
                old.handle.id(),
                rect,
                old.uv,
                Color32::WHITE.gamma_multiply(alpha),
            );
            p.ctx().request_repaint();
        }
    }
    #[cfg(feature = "visual-tests")]
    pub fn ready(&self, id: u64, layout: &Layout, state: usize) -> bool {
        self.cards.get(&id).is_some_and(|d| {
            d.current.key == *layout.artwork(state)
                && d.fading.is_empty()
                && self.live.get(&d.current.key).is_none_or(|v| v.uploads >= 2)
        })
    }
}

#[derive(Default)]
pub struct Picker {
    pub(crate) author: crate::wallpaper::author::Panel,
    pub creator: Option<Box<creator::Creator>>,
    thumbs: HashMap<Arc<str>, Arc<OnceLock<Option<TextureHandle>>>>,
    #[cfg(feature = "visual-tests")]
    pub(crate) review_live: Option<bool>,
}
impl Picker {
    pub(crate) fn close(&mut self) {
        self.thumbs.clear();
        self.creator = None;
        self.author.leave_preview();
    }
    #[cfg(feature = "visual-tests")]
    pub(crate) fn review_ready(&self) -> bool {
        let Some(root) = crate::catalog::ROOT.as_ref() else {
            return true;
        };
        let live = self.review_live == Some(true);
        if !root.join(if live { "live" } else { "frames" }).is_dir() {
            return true;
        }
        self.thumbs
            .values()
            .all(|cell| cell.get().is_some_and(Option::is_some))
            && self
                .thumbs
                .keys()
                .filter(|key| key.starts_with("pixel:") == live)
                .count()
                >= 6
    }
    fn thumb(&mut self, p: &Painter, skin: &str, missing: Option<&str>) -> Option<TextureHandle> {
        if let Some(id) = missing {
            let handle = self.thumbs.entry(Arc::from(id)).or_default();
            return handle
                .get_or_init(|| {
                    crate::catalog::frame_thumb(id)
                        .map(|image| p.ctx().load_texture(id, image, TextureOptions::LINEAR))
                })
                .clone();
        }
        let key = layout(skin, "detailed", false)?.files[0].clone();
        if let Some(cell) = self.thumbs.get(&key) {
            return cell.get()?.clone();
        }
        // Decode only visible thumbnails, one at a time to bound the memory spike.
        if self.thumbs.values().all(|cell| cell.get().is_some()) {
            let path = if key.starts_with("pixel:") {
                pack::path(&key)?
            } else {
                crate::catalog::frame_path(&key)?
            };
            let cell = Arc::new(OnceLock::new());
            self.thumbs.insert(key.clone(), cell.clone());
            let ctx = p.ctx().clone();
            std::thread::spawn(move || {
                let value = if key.starts_with("pixel:") {
                    crate::catalog::frame_preview(&key).or_else(|| pack::poster(&path))
                } else {
                    load(&path, true)
                }
                .map(|image| ctx.load_texture(key.as_ref(), image, TextureOptions::LINEAR));
                let _ = cell.set(value);
                ctx.request_repaint();
            });
        }
        None
    }
    pub fn choices(
        &mut self,
        ui: &mut Ui,
        prefs: &mut serde_json::Value,
        l: usize,
        downloads: &mut crate::catalog::Downloads,
    ) -> bool {
        let selected = prefs["terminalBorderSkin"].as_str().unwrap_or("classic");
        let selected = if selected.starts_with("custom:") && !custom::valid(selected) {
            "classic"
        } else {
            selected
        };
        let colors = crate::controls::palette(prefs);
        let mut next = None;
        let columns = if ui.available_width() < 354. { 2 } else { 3 };
        downloads.header(ui, l, colors);
        ui.spacing_mut().item_spacing = vec2(8., 8.);
        let packs = pack::all();
        let local = custom::choices(ui.ctx(), selected, l);
        let mut custom_rows = local.iter();
        let choices = SKINS
            .iter()
            .copied()
            .chain(local.iter().map(|p| (p.id.as_str(), p.name.as_str())))
            .chain(packs.iter().map(|p| (p.id.as_str(), p.name.as_str())))
            .chain(
                crate::catalog::canvases()
                    .iter()
                    .filter(|t| !packs.iter().any(|p| p.id == t.id))
                    .map(|t| (t.id.as_str(), t.name.as_str())),
            )
            .collect::<Vec<_>>();
        #[cfg(feature = "visual-tests")]
        let mut seeking = self.review_live;
        for row in choices.chunks(columns) {
            ui.columns(columns, |cols| {
                for (col, &(id, key)) in cols.iter_mut().zip(row) {
                    if id.starts_with("custom:") {
                        if let Some(item) = custom_rows.next()
                            && item.show(col, selected == id, colors)
                        {
                            next = Some(id);
                        }
                        continue;
                    }
                    let is_pixel = pixel(id) || id.starts_with("pixel:");
                    let theme = if !is_pixel || !crate::catalog::known_canvas(id) {
                        None
                    } else if id.starts_with("pixel:") {
                        Some(id.to_owned())
                    } else {
                        Some(format!("frame:{id}"))
                    };
                    let available = theme.as_deref().is_none_or(|key| downloads.present(key));
                    let width = col.available_width();
                    let height = if is_pixel {
                        (width - 18.) * 2. / 3.
                    } else {
                        62.4
                    };
                    let (r, response) = col.allocate_exact_size(
                        vec2(width, height + if theme.is_some() { 59. } else { 39. }),
                        Sense::click(),
                    );
                    let response = response.on_hover_cursor(CursorIcon::PointingHand);
                    let title = if id.starts_with("pixel:") {
                        key
                    } else {
                        text(key, l)
                    };
                    response.widget_info(|| {
                        WidgetInfo::selected(WidgetType::RadioButton, true, id == selected, title)
                    });
                    if available {
                        self.author.button(col, id, prefs, l);
                    }
                    #[cfg(feature = "visual-tests")]
                    if is_pixel
                        && available
                        && seeking == Some(id.starts_with("pixel:"))
                        && let Some(layout) = layout(id, "detailed", false)
                        && (self.review_ready() || !self.thumbs.contains_key(&layout.files[0]))
                    {
                        // Exercise the same lazy loading as scrolling through the gallery.
                        response.scroll_to_me_animation(
                            Some(Align::Min),
                            style::ScrollAnimation::none(),
                        );
                        seeking = None;
                    }
                    if !col.is_rect_visible(r) {
                        continue;
                    }
                    let p = col.painter().with_clip_rect(col.clip_rect().intersect(r));
                    let hover = easing::hover(&response, 0.15);
                    p.rect_filled(
                        r,
                        7.,
                        colors.soft.lerp_to_gamma(colors.secondary, 0.22 * hover),
                    );
                    if selected == id || response.has_focus() {
                        p.rect_stroke(r, 7., (2., colors.accent), StrokeKind::Inside);
                    }
                    let preview = r.shrink(9.).with_max_y(r.top() + 9. + height);
                    p.rect_filled(
                        preview,
                        6.,
                        if is_pixel {
                            surface_color(id, "")
                        } else {
                            rgb(0x202430)
                        },
                    );
                    if is_pixel {
                        if let Some(texture) =
                            self.thumb(&p, id, theme.as_deref().filter(|_| !available))
                        {
                            p.image(
                                texture.id(),
                                preview,
                                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                Color32::WHITE,
                            );
                        } else if available
                            && layout(id, "detailed", false).is_some_and(|l| {
                                self.thumbs
                                    .get(&l.files[0])
                                    .is_none_or(|v| v.get().is_none())
                            })
                        {
                            Spinner::new().paint_at(
                                col,
                                Rect::from_center_size(preview.center(), Vec2::splat(20.)),
                            );
                        } else {
                            p.text(
                                preview.center(),
                                Align2::CENTER_CENTER,
                                text("borderSkinUnavailable", l),
                                fonts::strong(11.),
                                colors.muted,
                            );
                        }
                    } else {
                        let top = preview.with_max_y(preview.top() + 17.5);
                        let cap = if id == "minimal" {
                            rgb(0x292d33)
                        } else {
                            rgb(0x353a48)
                        };
                        header(
                            &p,
                            top,
                            id,
                            1.,
                            cap,
                            CornerRadius {
                                nw: 6,
                                ne: 6,
                                ..Default::default()
                            },
                            false,
                        );
                        for i in 0..3 {
                            p.circle_filled(
                                top.left_center() + vec2(9. + 7.6 * i as f32, 0.),
                                2.2,
                                Color32::from_white_alpha(170),
                            );
                        }
                        for (i, fraction, tint) in [(0, 0.68, 0x9ec4b7), (1, 0.43, 0xaeb8c9)] {
                            let start = top.left_bottom() + vec2(8., 9. + i as f32 * 9.);
                            p.rect_filled(
                                Rect::from_min_size(
                                    start,
                                    vec2((top.width() - 16.).max(1.) * fraction, 3.5),
                                ),
                                2.,
                                rgb(tint).gamma_multiply(0.75),
                            );
                        }
                        p.rect_stroke(
                            preview,
                            radius(id).min(6.),
                            edge(id, 1.),
                            StrokeKind::Inside,
                        );
                    }
                    let label = crate::card_summary::line(
                        &p,
                        title,
                        fonts::fit(col.ctx(), title, 11., r.width() - 18.),
                        if selected == id || response.hovered() {
                            colors.fg
                        } else {
                            colors.muted
                        },
                        r.width() - 18.,
                        0.,
                    );
                    p.galley(
                        preview.left_bottom() + vec2(0., 16. - label.size().y * 0.5),
                        label,
                        colors.fg,
                    );
                    if let Some(ref key) = theme {
                        downloads.footer(&p, r, key, l, colors);
                    }
                    if response.clicked() {
                        if available {
                            next = Some(id)
                        } else {
                            downloads.start(col.ctx(), theme.as_deref());
                        }
                    }
                }
            });
        }
        let title = ["Создать тему / живой скин", "Create theme / live skin"][l];
        if ui
            .add_sized(
                [ui.available_width(), 46.],
                Button::new(RichText::new(format!("+   {title}")).color(colors.fg))
                    .corner_radius(6.)
                    .stroke((1., colors.accent.gamma_multiply(0.65)))
                    .fill(colors.soft),
            )
            .clicked()
        {
            self.creator = Some(Default::default());
        }
        self.author.preview(ui, selected, prefs, l);
        if let Some(id) = next
            && id != selected
        {
            prefs["terminalBorderSkin"] = id.into();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regression_geometry_for_all_pixel_frames() {
        for &(name, _) in &SKINS[9..] {
            for d in ["minimal", "detailed", "master"] {
                let spec = layout(name, d, false).unwrap();
                assert_eq!(
                    spec.artwork(1) == spec.artwork(0),
                    name == "gold-black" && d == "minimal"
                );
                let frame = Rect::from_min_size(Pos2::ZERO, vec2(960., 640.));
                assert!(
                    frame.contains_rect(spec.surface(frame))
                        && frame.contains_rect(spec.plaque(frame))
                );
                assert!(spec.surface(frame).size().min_elem() > 290.);
                assert_eq!(
                    layout(name, d, true).unwrap().files,
                    layout(name, "master", false).unwrap().files
                );
            }
        }
        let r = layout("sakura", "detailed", false)
            .unwrap()
            .surface(Rect::from_min_size(pos2(175., 147.), vec2(768., 512.)));
        assert!(
            (r.left() - 218.68).abs() < 0.05 && (r.top() - 202.92).abs() < 0.05,
            "{r:?}"
        );
        assert_eq!(sweep(0.), 0.);
        assert_eq!(sweep(0.5), 0.68);
        assert!(sweep(1.).abs() < 0.001);
    }
}

/// Entering pixel styling expands small terminals once. A later manual resize is retained.
pub fn expand(cards: &mut [Card], focused: Option<u64>) -> bool {
    let size = vec2(960., 640.);
    let mut occupied = cards
        .iter()
        .filter(|c| terminal(c) && c.rect().size() == size)
        .map(Card::rect)
        .collect::<Vec<_>>();
    let mut changed = cards
        .iter_mut()
        .filter(|c| terminal(c) && c.rect().size() != size)
        .collect::<Vec<_>>();
    changed.sort_by(|a, b| {
        a.xy[0]
            .total_cmp(&b.xy[0])
            .then(a.xy[1].total_cmp(&b.xy[1]))
    });
    let mut moved = false;
    for c in changed {
        let mut r = Rect::from_min_size(c.xy.into(), size);
        while let Some(collision) = occupied.iter().find(|other| {
            r.left() < other.right() + 40.
                && r.right() + 40. > other.left()
                && r.top() < other.bottom() + 40.
                && r.bottom() + 40. > other.top()
        }) {
            r = Rect::from_min_size(pos2(collision.right() + 40., r.top()), size);
        }
        if r.min.x.abs() > 1e7 {
            continue;
        }
        c.wh = size.into();
        c.xy = r.min.into();
        moved |= focused == Some(c.id);
        occupied.push(r);
    }
    moved
}
#[test]
fn regression_entering_pixel_styling_preserves_notes_and_separates_windows() {
    let mut w = crate::Workspace::default();
    let ctx = Context::default();
    for _ in 0..3 {
        w.add(NOTE, &ctx).unwrap();
    }
    let note = w.cards[2].rect();
    for c in &mut w.cards[..2] {
        c.kind = 0;
        c.xy = [300., 110.];
    }
    let focus = Some(w.cards[0].id);
    assert!(expand(&mut w.cards, focus));
    assert_eq!(w.cards[1].xy, [1300., 110.]);
    assert_eq!(w.cards[2].rect(), note);
    assert!(!expand(&mut w.cards, focus));
}
