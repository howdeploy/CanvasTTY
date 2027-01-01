use bytes::Bytes;
use eframe::egui::*;
use image::{AnimationDecoder, ImageDecoder};
use image_webp::WebPDecoder;
use std::{
    io::Cursor,
    time::{Duration, Instant},
};

/// A tiled Wayland window can be fully visible without owning the keyboard.
/// Follow media visibility independently of terminal input and pointer capture.
pub(crate) fn motion_paused(ui: &Ui) -> bool {
    #[cfg(target_os = "linux")]
    if crate::wayland_frame::hidden(ui.ctx()) {
        return true;
    }
    ui.style().animation_time == 0. || ui.input(|i| i.viewport().minimized == Some(true))
}

pub struct Motion {
    data: Bytes,
    id: String,
    live: Option<Box<crate::border::stream::Stream>>,
    movie: Option<std::sync::Arc<tempfile::TempPath>>,
    frames: Option<image::Frames<'static>>,
    static_frame: bool,
    decoder: Option<WebPDecoder<Cursor<Bytes>>>,
    pixels: Vec<u8>,
    texture: Option<TextureHandle>,
    due: Instant,
    chunk: usize,
    clear: bool,
}
impl Motion {
    pub fn new(data: &'static [u8]) -> Self {
        Self::from_bytes(Bytes::from_static(data))
    }
    pub fn from_bytes(data: Bytes) -> Self {
        Self {
            data,
            id: String::new(),
            live: None,
            movie: None,
            frames: None,
            static_frame: false,
            decoder: None,
            pixels: vec![],
            texture: None,
            due: Instant::now(),
            chunk: 12,
            clear: true,
        }
    }
    pub fn from_art(art: &crate::wallpaper::Art) -> Self {
        let mut motion = Self::from_bytes(art.bytes.clone());
        motion.movie = art.movie_path();
        motion
    }
    #[cfg(feature = "visual-tests")]
    pub fn frame_count(&self) -> Option<u64> {
        self.live.as_ref().map(|v| v.uploads)
    }
    pub fn release(&mut self) {
        if !self.data.is_empty() || !self.id.is_empty() || self.movie.is_some() {
            *self = Self::from_bytes(Bytes::new())
        }
    }
    pub fn retry_missing(&mut self) {
        if self.data.is_empty() && self.texture.is_none() && self.live.is_none() {
            self.id.clear();
        }
    }
    fn select(&mut self, choice: &str, terminal: bool) -> bool {
        if self.id == choice {
            return self.live.is_some() || self.texture.is_some() || !self.data.is_empty();
        }
        let data = match choice {
            "night-coast" if terminal => {
                Bytes::from_static(include_bytes!("../assets/night-coast.webp"))
            }
            _ => crate::catalog::load(choice, terminal).unwrap_or_default(),
        };
        *self = Self::from_bytes(data);
        self.id = choice.to_owned();
        !self.data.is_empty()
    }
    // WebP frame rectangles are relative to the canvas. A disposal also clears the previous rectangle.
    pub(crate) fn is_static(&self) -> bool {
        self.static_frame
    }
    pub(crate) fn next(&mut self) -> Option<(u32, [usize; 2], ColorImage)> {
        let png = self.data.starts_with(b"\x89PNG");
        let animation = png
            && (self.frames.is_some()
                || image::codecs::png::PngDecoder::new(Cursor::new(self.data.clone()))
                    .ok()?
                    .is_apng()
                    .ok()?);
        if (png && !animation) || self.data.starts_with(b"\xff\xd8") || self.data.starts_with(b"BM")
        {
            let mut image = image::ImageReader::new(Cursor::new(self.data.clone()))
                .with_guessed_format()
                .ok()?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(8192);
            limits.max_image_height = Some(8192);
            limits.max_alloc = Some(160 * 1024 * 1024);
            image.limits(limits);
            let image = image.decode().ok()?.into_rgba8();
            self.static_frame = true;
            return Some((
                0,
                [0, 0],
                ColorImage::from_rgba_unmultiplied(
                    [image.width() as usize, image.height() as usize],
                    &image,
                ),
            ));
        }
        if animation || self.data.starts_with(b"GIF") {
            for _ in 0..2 {
                if self.frames.is_none() {
                    let input = Cursor::new(self.data.clone());
                    self.frames = Some(if animation {
                        let d = image::codecs::png::PngDecoder::new(input).ok()?;
                        if d.total_bytes() > 64 * 1024 * 1024 {
                            return None;
                        }
                        d.apng().ok()?.into_frames()
                    } else {
                        let d = image::codecs::gif::GifDecoder::new(input).ok()?;
                        if d.total_bytes() > 64 * 1024 * 1024 {
                            return None;
                        }
                        d.into_frames()
                    })
                }
                if let Some(Ok(f)) = self.frames.as_mut()?.next() {
                    let delay = Duration::from(f.delay()).as_millis() as u32;
                    let b = f.into_buffer();
                    return Some((
                        delay,
                        [0, 0],
                        ColorImage::from_rgba_unmultiplied(
                            [b.width() as usize, b.height() as usize],
                            &b,
                        ),
                    ));
                }
                self.frames = None
            }
            return None;
        }
        if self.decoder.is_none() {
            let mut dec = WebPDecoder::new(Cursor::new(self.data.clone())).ok()?;
            dec.set_memory_limit(64 * 1024 * 1024);
            if dec.output_buffer_size()? > 32 * 1024 * 1024 {
                return None;
            }
            self.static_frame = !dec.is_animated();
            self.decoder = Some(dec)
        }
        let decoder = self.decoder.as_mut()?;
        let (w, h) = decoder.dimensions();
        let (w, h) = (w as usize, h as usize);
        let n = if decoder.has_alpha() { 4 } else { 3 };
        self.pixels.resize(decoder.output_buffer_size()?, 0);
        if self.static_frame {
            decoder.read_image(&mut self.pixels).ok()?;
            let image = if n == 4 {
                ColorImage::from_rgba_unmultiplied([w, h], &self.pixels)
            } else {
                ColorImage::from_rgb([w, h], &self.pixels)
            };
            return Some((0, [0, 0], image));
        }
        let delay = match decoder.read_frame(&mut self.pixels) {
            Ok(d) => d,
            Err(image_webp::DecodingError::NoMoreFrames) => {
                decoder.reset_animation();
                self.chunk = 12;
                self.clear = true;
                decoder.read_frame(&mut self.pixels).ok()?
            }
            Err(_) => return None,
        };
        let mut region = [0, 0, w, h];
        while let Some(head) = self.data.get(self.chunk..self.chunk + 8) {
            let len = u32::from_le_bytes(head[4..8].try_into().ok()?) as usize;
            let start = self.chunk + 8;
            self.chunk = start + len + (len & 1);
            if &head[..4] != b"ANMF" {
                continue;
            }
            let fr = self.data.get(start..start + 16)?;
            let read = |i: usize| u32::from_le_bytes([fr[i], fr[i + 1], fr[i + 2], 0]) as usize;
            if !self.clear {
                region = [2 * read(0), 2 * read(3), read(6) + 1, read(9) + 1]
            }
            self.clear = fr[15] & 1 != 0;
            break;
        }
        let [x, y, width, height] = region;
        if x + width > w || y + height > h {
            return None;
        }
        let mut pixels = Vec::with_capacity(width * height);
        for row in y..y + height {
            let start = (row * w + x) * n;
            let data = &self.pixels[start..start + width * n];
            if n == 4 {
                pixels.extend(
                    data.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3])),
                )
            } else {
                pixels.extend(
                    data.as_chunks::<3>()
                        .0
                        .iter()
                        .map(|p| Color32::from_rgb(p[0], p[1], p[2])),
                )
            }
        }
        Some((delay, [x, y], ColorImage::new([width, height], pixels)))
    }
    fn update(&mut self, p: &Painter, pause: bool, speed: f32, options: TextureOptions) {
        let now = Instant::now();
        if self.texture.is_none() || (!self.static_frame && !pause && now >= self.due) {
            let Some((delay, origin, image)) = self.next() else {
                return;
            };
            self.due = now
                + Duration::from_millis(delay as u64)
                    .div_f32(speed)
                    .max(Duration::from_millis(16));
            if let Some(t) = &mut self.texture {
                t.set_partial(origin, image, options)
            } else {
                self.texture = Some(p.ctx().load_texture("wallpaper", image, options))
            }
        }
        if self.static_frame {
            self.decoder = None;
            self.pixels = Vec::new();
            self.data = Bytes::new();
        }
        if !pause && !self.static_frame {
            p.ctx()
                .request_repaint_after(self.due.saturating_duration_since(Instant::now()));
        }
    }
    pub fn bounds(&self, r: Rect) -> Rect {
        let Some(t) = self.texture.as_ref() else {
            return r;
        };
        let size = t.size_vec2();
        Rect::from_center_size(r.center(), size * (r.size() / size).min_elem())
    }
    pub fn custom(
        &mut self,
        painter: &Painter,
        r: Rect,
        recipe: &serde_json::Value,
        pause: bool,
        brightness: f32,
        filter: Option<(&eframe::Frame, &mut crate::color_fx::Filter, f32)>,
    ) {
        let options = if recipe["pixelated"] == true {
            TextureOptions::NEAREST
        } else {
            TextureOptions::LINEAR
        };
        if let Some(file) = &self.movie {
            let ctx = painter.ctx();
            let stream = self.live.get_or_insert_with(|| {
                Box::new(crate::border::stream::Stream::movie(
                    ctx,
                    file.clone(),
                    options,
                ))
            });
            self.texture = stream.update(ctx, ctx.cumulative_frame_nr(), pause);
        } else {
            self.update(painter, pause, 1., options);
        }
        if let Some(t) = &self.texture {
            let size = t.size_vec2();
            let ratio = r.size() / size;
            let scale = if recipe["fit"] == "contain" {
                ratio.min_elem()
            } else {
                ratio.max_elem()
            };
            let focus = |k: &str| recipe[k].as_f64().unwrap_or(50.).clamp(0., 100.) as f32 / 100.;
            let anchor = vec2(focus("x"), focus("y"));
            let draw =
                Rect::from_min_size(r.min + (r.size() - size * scale) * anchor, size * scale);
            let painter = painter.with_clip_rect(r.intersect(painter.clip_rect()));
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
            if let Some((frame, filter, contrast)) = filter {
                filter.image(
                    frame,
                    &painter,
                    t.id(),
                    (draw, CornerRadius::ZERO),
                    uv,
                    [brightness, contrast, 1.],
                )
            } else {
                painter.image(
                    t.id(),
                    draw,
                    uv,
                    Color32::from_gray((brightness * 255.) as u8),
                );
            }
        }
    }
    pub fn draw(
        &mut self,
        p: &Painter,
        rect: Rect,
        pause: bool,
        prefs: &serde_json::Value,
        render: Option<(
            &eframe::Frame,
            &mut crate::color_fx::Filter,
            bool,
            CornerRadius,
        )>,
    ) {
        let terminal = render.is_some();
        let key = if terminal {
            "terminalBackground"
        } else {
            "canvasBackground"
        };
        let choice = prefs[key].as_str().unwrap_or_default();
        if !terminal && self.id != choice && crate::border::pack::path(choice).is_some() {
            *self = Self::from_bytes(Bytes::new());
            self.id = choice.to_owned();
            self.live = Some(Box::new(crate::border::stream::Stream::open(
                p.ctx(),
                choice.into(),
            )));
        }
        if !self.select(choice, terminal) {
            return;
        }
        let val = |key: &str, default: f32| prefs[key].as_f64().map_or(default, |v| v as f32);
        let speed = if terminal {
            val("terminalBackgroundSpeed", 1.).clamp(0.25, 2.)
        } else {
            1.
        };
        if let Some(stream) = &mut self.live {
            self.texture = stream.update(p.ctx(), p.ctx().cumulative_frame_nr(), pause);
        } else {
            self.update(p, pause, speed, TextureOptions::LINEAR);
        }
        if let Some(t) = &self.texture {
            let size = t.size_vec2();
            let contain = !terminal && prefs["canvasBackgroundFit"] == "contain";
            let mut draw = rect;
            if contain {
                draw = Rect::from_center_size(rect.center(), size * (rect.size() / size).min_elem())
            }
            let scale = (draw.size() / size).max_elem()
                * if terminal {
                    val("terminalBackgroundScale", 100.).clamp(25., 300.) / 100.
                } else {
                    1.
                };
            if let Some((frame, filter, focused, bottom)) = render {
                let offset = vec2(
                    val("terminalBackgroundOffsetX", 0.).clamp(-50., 50.),
                    val("terminalBackgroundOffsetY", 0.).clamp(-50., 50.),
                ) / 100.;
                let area =
                    Rect::from_center_size(draw.center() + draw.size() * offset, size * scale);
                let part = area.intersect(draw).intersect(p.clip_rect());
                if !part.is_positive() {
                    return;
                }
                // Round the card, never the viewport crop or a shifted image edge.
                let bounds = if bottom == CornerRadius::ZERO {
                    part
                } else {
                    draw
                };
                let uv = Rect::from_min_size(
                    ((bounds.min - area.min) / area.size()).to_pos2(),
                    bounds.size() / area.size(),
                );
                let mut light = val("terminalBackgroundBrightness", 45.).clamp(10., 100.) / 100.;
                if focused && prefs["terminalBackgroundFocusDimming"] == true {
                    light *= 0.35
                }
                filter.image(
                    frame,
                    &p.with_clip_rect(part),
                    t.id(),
                    (bounds, bottom),
                    uv,
                    [
                        light,
                        val("terminalBackgroundContrast", 100.) / 100.,
                        val("terminalBackgroundSaturation", 100.) / 100.,
                    ],
                );
            } else {
                let crop = draw.size() / (size * scale);
                let uv = Rect::from_center_size(pos2(0.5, 0.5), crop);
                p.image(t.id(), draw, uv, Color32::WHITE);
            }
        }
    }
}
pub struct Skin {
    #[cfg(target_os = "macos")]
    pub webm: Option<crate::video::webm::Background>,
    pub frames: crate::border::Cache,
    pub wallpaper: Motion,
    pub coast: Motion,
    pub icon: TextureHandle,
}
impl Skin {
    pub fn provider(&mut self, p: &Painter, index: usize, center: Pos2, size: f32) {
        if !provider_mark(p, index, center, size) {
            icon(p, &self.icon, center, size);
        }
    }
    pub fn new(ctx: &Context) -> Self {
        let load = |bytes: &[u8]| {
            let b = image::load_from_memory(bytes).unwrap().into_rgba8();
            ctx.load_texture(
                "icon",
                ColorImage::from_rgba_unmultiplied([b.width() as usize, b.height() as usize], &b),
                TextureOptions::LINEAR,
            )
        };
        Self {
            #[cfg(target_os = "macos")]
            webm: None,
            frames: Default::default(),
            wallpaper: Motion::from_bytes(Bytes::new()),
            coast: Motion::new(include_bytes!("../assets/night-coast.webp")),
            icon: load(include_bytes!(concat!(env!("OUT_DIR"), "/icon-64.png"))),
        }
    }
}
pub fn provider_mark(p: &Painter, index: usize, center: Pos2, size: f32) -> bool {
    let Some(data) = provider_icon(index) else {
        return false;
    };
    let key = Id::new(("provider-mark", index));
    let tex = p
        .ctx()
        .data(|d| d.get_temp::<TextureHandle>(key))
        .unwrap_or_else(|| {
            let pixels = image::load_from_memory(data).unwrap().into_rgba8();
            let tex = p.ctx().load_texture(
                crate::APPS[index],
                ColorImage::from_rgba_unmultiplied(
                    [pixels.width() as usize, pixels.height() as usize],
                    &pixels,
                ),
                TextureOptions::LINEAR,
            );
            p.ctx().data_mut(|d| d.insert_temp(key, tex.clone()));
            tex
        });
    icon(p, &tex, center, size);
    true
}
pub fn mark(ui: &mut Ui, index: usize) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(28.), Sense::hover());
    if !ui.is_rect_visible(r) {
        return;
    }
    if !provider_mark(
        ui.painter(),
        index,
        r.center(),
        if index == 1 { 29. } else { 23. },
    ) {
        glyph(
            ui.painter(),
            r.center(),
            match index {
                crate::NOTE => "sticky-note",
                crate::BROWSER => "globe",
                0 => "terminal",
                _ => "gear",
            },
            19.,
            ui.visuals().text_color(),
        );
    }
}
fn provider_icon(index: usize) -> Option<&'static [u8]> {
    Some(match index {
        1 => include_bytes!("../assets/codex-128.png"),
        2 => include_bytes!("../assets/providers/claude.png"),
        3 => include_bytes!("../assets/providers/opencode.png"),
        4 => include_bytes!("../assets/providers/kimi.png"),
        5 => include_bytes!("../assets/providers/hermes.png"),
        6 => include_bytes!("../assets/providers/grok.png"),
        7 => include_bytes!("../assets/providers/qwen.png"),
        8 => include_bytes!("../assets/providers/pi.png"),
        11 => include_bytes!("../assets/providers/omp.png"),
        12 => include_bytes!("../assets/providers/cursor.png"),
        13 => include_bytes!("../assets/providers/minimax.png"),
        14 => include_bytes!("../assets/providers/devin.png"),
        15 => include_bytes!("../assets/providers/antigravity.png"),
        _ => return None,
    })
}
#[cfg(test)]
#[test]
fn provider_images() {
    let mut count = 0;
    for i in 0..crate::APPS.len() {
        if let Some(bytes) = provider_icon(i) {
            let img = image::load_from_memory(bytes).unwrap();
            assert!(img.width() > 0);
            count += 1
        }
    }
    assert_eq!(count, 13)
}
pub fn icon(p: &Painter, t: &TextureHandle, center: Pos2, size: f32) {
    p.image(
        t.id(),
        Rect::from_center_size(center, Vec2::splat(size)),
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE,
    );
}
pub fn glyph_button<'a>(name: &'a str, label: &'a str, size: f32) -> impl Widget + 'a {
    move |ui: &mut Ui| {
        let response = ui.add_sized(Vec2::splat(size), Button::new(""));
        let color = ui
            .visuals()
            .override_text_color
            .unwrap_or_else(|| ui.style().interact(&response).text_color());
        glyph(
            ui.painter(),
            response.rect.center(),
            name,
            size * 0.65,
            color,
        );
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, response.enabled(), label));
        response.on_hover_text(label)
    }
}
pub fn glyph(p: &Painter, center: Pos2, name: &str, sz: f32, col: Color32) {
    turned(p, center, name, sz, col, 0.);
}
pub fn spinner(p: &Painter, center: Pos2, sz: f32, col: Color32, period: f64) {
    let angle = std::f32::consts::TAU * crate::easing::cycle(p, center, sz * 0.5, period);
    turned(p, center, "loader-circle", sz, col, angle);
}
pub fn turned(p: &Painter, center: Pos2, name: &str, sz: f32, col: Color32, radians: f32) {
    const NAMES: [&str; 50] = [
        "app-window",
        "arrow-right",
        "blocks",
        "bring-to-front",
        "check",
        "chevron-down",
        "circle-alert",
        "circle-help",
        "clipboard-paste",
        "copy",
        "crosshair",
        "download",
        "ellipsis",
        "file-search",
        "file-text",
        "file",
        "film",
        "focus",
        "folder-open",
        "folder",
        "git-compare",
        "globe",
        "house",
        "image-plus",
        "image",
        "info",
        "loader-circle",
        "message-square-plus",
        "minus",
        "music",
        "palette",
        "pencil",
        "pin",
        "plus",
        "rotate-ccw",
        "rotate-cw",
        "search",
        "send",
        "settings",
        "sliders-horizontal",
        "square-terminal",
        "square",
        "star",
        "sticky-note",
        "trash-2",
        "undo-2",
        "wrench",
        "x",
        "zoom-in",
        "zoom-out",
    ];
    let flipped = name == "chevron-up";
    let backward = name == "arrow-left";
    let name = match name {
        "chevron-up" => "chevron-down",
        "arrow-left" => "arrow-right",
        "home" => "house",
        "fit" => "square",
        "+" => "zoom-in",
        "-" => "zoom-out",
        "find" => "search",
        "gear" => "settings",
        "terminal" => "square-terminal",
        "folder" => "folder-open",
        "adjust" => "sliders-horizontal",
        "media" => "image-plus",
        "grid" => "blocks",
        "close" => "x",
        other => other,
    };
    let Some(i) = NAMES.iter().position(|&n| n == name) else {
        debug_assert!(false, "unknown icon {name}");
        return;
    };
    let id = Id::new("lucide atlas");
    let texture = p
        .ctx()
        .data(|d| d.get_temp::<TextureHandle>(id))
        .unwrap_or_else(|| {
            let image = eframe::icon_data::from_png_bytes(include_bytes!("../assets/lucide.png"))
                .expect("Lucide atlas");
            let tex = p.ctx().load_texture(
                "Lucide",
                ColorImage::from_rgba_unmultiplied(
                    [image.width as usize, image.height as usize],
                    &image.rgba,
                ),
                TextureOptions::LINEAR,
            );
            p.ctx().data_mut(|d| d.insert_temp(id, tex.clone()));
            tex
        });
    let cell = vec2(1. / 8., 1. / 7.);
    let mut uv = Rect::from_min_size(pos2((i % 8) as f32 * cell.x, (i / 8) as f32 * cell.y), cell);
    if flipped {
        std::mem::swap(&mut uv.min.y, &mut uv.max.y);
    }
    if backward {
        std::mem::swap(&mut uv.min.x, &mut uv.max.x);
    }
    let area = Rect::from_center_size(center, Vec2::splat(sz));
    if radians == 0. {
        p.image(texture.id(), area, uv, col);
    } else {
        let mut mesh = Mesh::with_texture(texture.id());
        mesh.add_rect_with_uv(area, uv, col);
        mesh.rotate(emath::Rot2::from_angle(radians), center);
        p.add(mesh);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terminal_backdrop_rounds_card_bottom_not_visible_crop() {
        use eframe::App;
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut w = crate::Workspace {
            pan: [400., 34.],
            ..Default::default()
        };
        w.prefs["terminalBackground"] = "sample".into();
        w.prefs["terminalBackgroundSynchronized"] = true.into();
        w.prefs["terminalBackgroundOffsetX"] = 25.into();
        let id = w.add(crate::NOTE, &ctx).unwrap();
        w.cards[0].kind = 0;
        w.cards[0].xy = [0., 0.];
        w.cards[0].wh = [700., 430.];
        let mut app = crate::Canvas::from_workspace(
            &ctx,
            w,
            dir.path().join("workspace.json"),
            false,
            String::new(),
            false,
        );
        let texture = ctx.load_texture(
            "sample",
            ColorImage::filled([2, 1], Color32::WHITE),
            TextureOptions::LINEAR,
        );
        app.skin.coast.id = "sample".into();
        app.skin.coast.texture = Some(texture.clone());
        app.skin.coast.static_frame = true;
        let mut frame = eframe::Frame::_new_kittest();
        let mut render = |app: &mut crate::Canvas| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024., 720.))),
                events: vec![Event::PointerMoved(pos2(480., 144.))],
                ..Default::default()
            };
            ctx.run(input, |ctx| app.update(ctx, &mut frame))
        };
        for (skin, full, contrast, radius) in [
            ("classic", false, 100, 17),
            ("classic", true, 100, 0),
            ("minimal", false, 120, 6),
            ("sakura", false, 100, 0),
        ] {
            app.full = full.then_some(id);
            app.w.prefs["terminalBorderSkin"] = skin.into();
            app.w.prefs["terminalBackgroundContrast"] = contrast.into();
            let out = render(&mut app);
            let bg = out
                .shapes
                .iter()
                .find(|s| s.shape.texture_id() == texture.id())
                .unwrap();
            if radius == 0 {
                assert!(matches!(bg.shape, Shape::Mesh(_)));
            } else {
                let Shape::Rect(shape) = &bg.shape else {
                    panic!("square backdrop outside terminal corners")
                };
                assert_eq!(
                    shape.corner_radius,
                    CornerRadius {
                        sw: radius,
                        se: radius,
                        ..Default::default()
                    }
                );
                assert_eq!(shape.rect.x_range(), 400.0..=1100.0);
                assert!(
                    bg.clip_rect.left() > shape.rect.left()
                        && bg.clip_rect.right() < shape.rect.right()
                );
                let uv = shape.brush.as_ref().unwrap().uv;
                let visible =
                    emath::RectTransform::from_to(shape.rect, uv).transform_rect(bg.clip_rect);
                assert!(visible.left().abs() < 1e-5 && visible.right() < 1.);
            }
        }
        app.w.prefs["terminalBorderSkin"] = "classic".into();
        app.w.zoom = 0.25;
        let _ = render(&mut app);
        let out = render(&mut app);
        let summary = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Rect(r) if r.fill == Color32::from_rgb(36, 41, 54) => Some(r),
                _ => None,
            })
            .expect("hovered compact terminal");
        assert_eq!(
            summary.corner_radius,
            CornerRadius {
                sw: 4,
                se: 4,
                ..Default::default()
            }
        );
    }

    #[test]
    fn visible_unfocused_canvas_advances_except_when_paused_or_minimized() {
        use eframe::App;
        let dir = tempfile::tempdir().unwrap();
        let ctx = Context::default();
        let mut w = crate::Workspace::default();
        w.prefs["canvasBackground"] = serde_json::json!("test-animation");
        let mut app = crate::Canvas::from_workspace(
            &ctx,
            w,
            dir.path().join("workspace.json"),
            true,
            String::new(),
            false,
        );
        // Use the bundled animated WebP even when the optional pack isn't installed.
        app.skin.wallpaper = Motion::new(include_bytes!("../assets/night-coast.webp"));
        app.skin.wallpaper.id = "test-animation".into();
        let mut frame = eframe::Frame::_new_kittest();
        for (minimized, paused, uploads) in [
            (false, false, true),
            (false, false, true),
            (false, true, false),
            (true, false, false),
            (false, false, true),
        ] {
            app.skin.wallpaper.due = Instant::now();
            app.w.prefs["canvasBackgroundPaused"] = serde_json::json!(paused);
            let mut raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024., 720.))),
                focused: false,
                ..Default::default()
            };
            raw.viewports.get_mut(&ViewportId::ROOT).unwrap().minimized = Some(minimized);
            let output = ctx.run(raw, |ctx| app.update(ctx, &mut frame));
            let id = app.skin.wallpaper.texture.as_ref().unwrap().id();
            assert_eq!(
                output.textures_delta.set.iter().any(|(key, _)| id == *key),
                uploads,
                "minimized={minimized} paused={paused}"
            );
        }
    }

    #[test]
    fn incremental_uploads_match_decoder() {
        let mut scenes = vec![(
            Bytes::from_static(include_bytes!("../assets/night-coast.webp")),
            16,
        )];
        let kisa = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("dist/themes/canvas/92020000-0000-4000-8000-000000000005.webp");
        if kisa.exists() {
            scenes.push((std::fs::read(kisa).unwrap().into(), 60));
        }
        for (data, count) in scenes {
            let mut motion = Motion::from_bytes(data);
            let mut full = vec![];
            let mut uploaded = 0;
            for frame in 0..=count {
                let (_, [x, y], image) = motion.next().expect("valid WebP frame");
                let decoder = motion.decoder.as_ref().unwrap();
                let (w, h) = decoder.dimensions();
                let width = w as usize;
                full.resize(width * h as usize, Color32::TRANSPARENT);
                for (row, line) in image.pixels.chunks_exact(image.width()).enumerate() {
                    let pos = (y + row) * width + x;
                    full[pos..pos + line.len()].copy_from_slice(line)
                }
                let expected = if decoder.has_alpha() {
                    ColorImage::from_rgba_unmultiplied([width, h as usize], &motion.pixels)
                } else {
                    ColorImage::from_rgb([width, h as usize], &motion.pixels)
                };
                assert!(full == expected.pixels, "frame {frame}");
                uploaded += image.pixels.len();
            }
            eprintln!(
                "{} frames: uploaded {:.1}% of full texture volume",
                count + 1,
                uploaded as f32 * 100. / ((count + 1) * full.len()) as f32
            );
        }
    }
}

#[cfg(test)]
#[test]
fn optional_pack_decodes() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("dist/themes");
    if !root.exists() {
        return;
    }
    let mut count = 0;
    for dir in ["terminal", "canvas"] {
        for item in std::fs::read_dir(root.join(dir)).unwrap().flatten() {
            let path = item.path();
            if !matches!(
                path.extension().and_then(|v| v.to_str()),
                Some("gif" | "webp")
            ) {
                continue;
            }
            let mut m = Motion::from_bytes(std::fs::read(&path).unwrap().into());
            let (_, _, frame) = m.next().unwrap_or_else(|| panic!("{}", path.display()));
            assert!(frame.width() > 0 && frame.height() > 0);
            count += 1
        }
    }
    assert_eq!(count, 149)
}

#[cfg(test)]
#[test]
#[ignore = "requires an extracted CanvasTTY v2.2.2 asset tree in CANVASTTY_TEST_ASSETS"]
fn original_wallpaper_packages() {
    use crate::wallpaper::Art;
    let base =
        std::path::PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").expect("assets path"));
    let mut checked = 0;
    for dir in std::fs::read_dir(base).unwrap().flatten().filter(|d| {
        d.file_type().is_ok_and(|t| t.is_dir())
            && d.file_name().to_string_lossy().ends_with("-profile")
    }) {
        for entry in std::fs::read_dir(dir.path()).unwrap().flatten() {
            let p = entry.path();
            if !entry.file_type().is_ok_and(|t| t.is_file())
                || entry.file_name().to_string_lossy().starts_with("._")
                || p.extension().and_then(|s| s.to_str()) != Some("ctwallpaper")
            {
                continue;
            }
            let temp = tempfile::tempdir().unwrap();
            let art = Art::import(&p).unwrap_or_else(|e| panic!("{} {e}", p.display()));
            let mut player = Motion::from_bytes(art.bytes.clone());
            let first = player
                .next()
                .unwrap_or_else(|| panic!("first frame {}", p.display()));
            if !player.static_frame {
                assert!(player.next().is_some(), "second frame {}", p.display());
            }
            let dest = temp.path().join("out.ctwallpaper");
            art.export(&dest).unwrap();
            let reloaded = Art::import(&dest).unwrap();
            assert!(art.bytes == reloaded.bytes && art.recipe == reloaded.recipe);
            eprintln!(
                "{} {:?}",
                p.file_name().unwrap().to_string_lossy(),
                first.2.size
            );
            checked += 1
        }
    }
    assert_eq!(checked, 18);
}
