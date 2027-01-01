use eframe::egui::*;
use fontdb::{Database, Family, Query, Weight};
use serde_json::Value;
use std::sync::LazyLock;

static FONTS: LazyLock<Database> = LazyLock::new(|| {
    let mut db = Database::new();
    db.load_system_fonts();
    db
});

pub fn names() -> Vec<String> {
    let mut names = FONTS
        .faces()
        .filter_map(|f| f.families.first().map(|v| v.0.clone()))
        .collect::<Vec<_>>();
    names.sort_unstable();
    names.dedup();
    names
}
fn named(mono: bool) -> FontFamily {
    FontFamily::Name(if mono { "mono-bold" } else { "sans-bold" }.into())
}
pub fn strong(size: f32) -> FontId {
    FontId::new(size, named(false))
}
pub fn home(prefs: &Value, size: f32) -> FontId {
    match prefs["appearanceFont"].as_str() {
        Some("mono") => code(size),
        Some("serif") => FontId::new(size, FontFamily::Name("serif".into())),
        _ => strong(size),
    }
}
pub fn fit(ctx: &Context, text: &str, size: f32, width: f32) -> FontId {
    let natural = ctx.fonts(|f| {
        f.layout_no_wrap(text.into(), strong(size), Color32::WHITE)
            .size()
            .x
    });
    strong(size * (width / natural.max(1.)).clamp(0.75, 1.))
}
pub fn code(size: f32) -> FontId {
    FontId::new(size, named(true))
}

fn system(names: &[&str], bold: bool) -> Option<(String, FontData)> {
    system_weight(names, if bold { Weight::BOLD } else { Weight::NORMAL })
}
fn system_weight(names: &[&str], weight: Weight) -> Option<(String, FontData)> {
    let families = names
        .iter()
        .filter(|n| !n.is_empty())
        .map(|n| Family::Name(n))
        .collect::<Vec<_>>();
    let query = Query {
        families: &families,
        weight,
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    let db = if names.first().is_some_and(|s| s.is_empty())
        || matches!(names, ["Trebuchet MS", _, ..] | ["Georgia", _, ..])
    {
        static DEFAULTS: LazyLock<Database> = LazyLock::new(|| {
            let mut db = Database::new();
            for file in [
                "Supplemental/Georgia Bold.ttf",
                "Menlo.ttc",
                "Supplemental/Trebuchet MS.ttf",
                "Supplemental/Trebuchet MS Bold.ttf",
            ] {
                let _ = db.load_font_file(std::path::Path::new("/System/Library/Fonts").join(file));
            }
            let mut dirs = vec![std::path::PathBuf::from("/Library/Fonts")];
            if let Some(base) = directories::BaseDirs::new() {
                dirs.push(base.home_dir().join("Library/Fonts"))
            }
            for dir in dirs {
                if let Ok(entries) = std::fs::read_dir(dir) {
                    for entry in entries.flatten() {
                        let name = entry.file_name().to_string_lossy().to_lowercase();
                        if (name.starts_with("jetbrainsmono") || name.starts_with("cascadia"))
                            && !name.contains("nerd")
                        {
                            let _ = db.load_font_file(entry.path());
                        }
                    }
                }
            }
            db
        });
        if DEFAULTS.query(&query).is_some() {
            &*DEFAULTS
        } else {
            &*FONTS
        }
    } else {
        &*FONTS
    };
    #[cfg(not(target_os = "macos"))]
    let db = &*FONTS;
    let id = db.query(&query)?;
    let info = db.face(id)?;
    db.with_face_data(id, |bytes, index| {
        // Menlo Regular and Bold are different faces in the same 2 MiB collection.
        #[cfg(target_os="macos")]
        if matches!(&info.source,fontdb::Source::File(path) if path==std::path::Path::new("/System/Library/Fonts/Menlo.ttc")){
            static MENLO:std::sync::OnceLock<Vec<u8>>=std::sync::OnceLock::new();
            let mut font=FontData::from_static(MENLO.get_or_init(||bytes.to_vec()));
            font.index=index;
            return (info.post_script_name.clone(),font)
        }
        let mut f = FontData::from_owned(bytes.to_vec());
        f.index = index;
        (info.post_script_name.clone(), f)
    })
}
fn install(def: &mut FontDefinitions, key: String, data: FontData, chain: &mut Vec<String>) {
    let Ok(face) = ttf_parser::Face::parse(&data.font, data.index) else {
        return;
    };
    if face.glyph_index('a').is_none() {
        return;
    }
    def.font_data
        .entry(key.clone())
        .or_insert_with(|| data.into());
    chain.push(key)
}

const CJK_NAME: &str = "CanvasTTY CJK fallback";
#[derive(Clone, Default)]
struct Cjk {
    face: Option<std::sync::Arc<FontData>>,
    system: Option<std::sync::Arc<FontData>>,
    extended: bool,
}
fn inflate(data: &[u8]) -> Option<FontData> {
    use std::io::Read;
    let expected =
        u32::from_le_bytes(data.get(data.len().checked_sub(4)?..)?.try_into().ok()?) as usize;
    if !(1..=12 * 1024 * 1024).contains(&expected) {
        return None;
    }
    let mut bytes = Vec::with_capacity(expected + 1);
    flate2::read::GzDecoder::new(data)
        .take(expected as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() != expected {
        return None;
    }
    let face = ttf_parser::Face::parse(&bytes, 0).ok()?;
    face.glyph_index('你')?;
    face.glyph_index('好')?;
    Some(FontData::from_owned(bytes))
}
fn cjk_font(ch: char) -> bool {
    matches!(ch,'\u{2e80}'..='\u{9fff}'|'\u{f900}'..='\u{faff}'|'\u{ff01}'..='\u{ffef}')
}
fn add_cjk(def: &mut FontDefinitions, cjk: &Cjk) {
    // A local fallback for extra symbols must not displace the 29,240 bundled characters.
    for (key, source) in [(CJK_NAME, &cjk.face), ("CanvasTTY system CJK", &cjk.system)] {
        let Some(font) = source else { continue };
        def.font_data.insert(key.into(), font.clone());
        for names in def.families.values_mut() {
            if !names.iter().any(|v| v == key) {
                names.push(key.into());
            }
        }
    }
}
// The embedded subset never changes. Keep its 8 KiB coverage map instead of parsing it on every terminal frame.
fn common_glyph(data: &FontData, ch: char) -> bool {
    static COVERAGE: std::sync::OnceLock<Box<[u64]>> = std::sync::OnceLock::new();
    let bits = COVERAGE.get_or_init(|| {
        let mut bits = vec![0u64; 1024];
        if let Ok(face) = ttf_parser::Face::parse(&data.font, data.index)
            && let Some(table) = face.tables().cmap
        {
            for sub in table.subtables.into_iter().filter(|t| t.is_unicode()) {
                sub.codepoints(|code| {
                    if code <= 0xffff && sub.glyph_index(code).is_some() {
                        bits[code as usize / 64] |= 1 << (code % 64);
                    }
                });
            }
        }
        bits.into_boxed_slice()
    });
    bits.get(ch as usize / 64)
        .is_some_and(|word| word & (1 << (ch as u32 % 64)) != 0)
}
pub fn ensure_input(ctx: &Context) {
    let first = ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                Event::Text(t)
                | Event::Paste(t)
                | Event::Ime(ImeEvent::Commit(t) | ImeEvent::Preedit(t))
                    if !t.is_ascii() =>
                {
                    Some(t.as_str())
                }
                _ => None,
            })
            .flat_map(str::chars)
            .find(|c| cjk_font(*c))
    });
    if let Some(ch) = first {
        ensure(ctx, std::iter::once(ch))
    }
}
/// Avoid loading the extra typeface in a workspace which never uses CJK.
pub fn ensure(ctx: &Context, chars: impl Iterator<Item = char>) {
    let mut ideographs = chars.filter(|c| cjk_font(*c)).peekable();
    if ideographs.peek().is_none() {
        return;
    }
    let key = Id::new(CJK_NAME);
    let mut cjk = ctx.data(|d| d.get_temp::<Cjk>(key)).unwrap_or_default();
    if cjk.extended {
        return;
    }
    let fresh = cjk.face.is_none();
    if fresh {
        cjk.face = inflate(include_bytes!("../assets/NotoSansSC.ttf.gz")).map(std::sync::Arc::new);
    }
    let Some(data) = cjk.face.as_ref() else {
        return;
    };
    let missing = ideographs.find(|ch| !common_glyph(data, *ch));
    if let Some(ch) = missing {
        cjk.extended = true;
        let extra = (|| {
            let (_, system) = system(
                &[
                    "PingFang SC",
                    "Hiragino Sans GB",
                    "Heiti SC",
                    "Microsoft YaHei",
                    "Noto Sans CJK SC",
                    "Noto Sans SC",
                    "SimSun",
                ],
                false,
            )?;
            let face = ttf_parser::Face::parse(&system.font, system.index).ok()?;
            face.glyph_index(ch)?;
            face.glyph_index('你')?;
            face.glyph_index('好')?;
            Some(system)
        })();
        if let Some(font) = extra {
            cjk.system = Some(std::sync::Arc::new(font));
        }
    } else if !fresh {
        return;
    }
    let mut def = ctx.fonts(|f| f.lock().fonts.definitions().clone());
    add_cjk(&mut def, &cjk);
    ctx.data_mut(|d| d.insert_temp(key, cjk));
    ctx.set_fonts(def);
    ctx.request_repaint();
}

/// egui 0.32 allocates a row as wide as the GPU allows, even for a single clock glyph.
/// Start with a narrower, empty glyph cache. Keep native image limits and the same rasterizer.
pub fn configure(ctx: &Context) {
    ctx.options_mut(|o| o.preload_font_glyphs = false);
    ctx.on_begin_pass(
        "CanvasTTY font atlas",
        std::sync::Arc::new(|ctx| {
            let (atlas, scale) = ctx.fonts(|f| (f.texture_atlas(), f.pixels_per_point()));
            let side = if scale <= 2. { 2048 } else { 4096 };
            if matches!(atlas.lock().size(),[width,32] if width>side) {
                let alpha = ctx.style().visuals.text_alpha_from_coverage;
                *atlas.lock() = epaint::TextureAtlas::new([side, 32], alpha);
            }
        }),
    );
}

pub fn apply(ctx: &Context, prefs: &Value) {
    let mut def = FontDefinitions::default();
    let ui = prefs["uiFont"].as_str().unwrap_or_default();
    let mono = [
        prefs["monoFont"].as_str().unwrap_or_default(),
        "JetBrains Mono",
        "Cascadia Code",
        "Menlo",
        "Consolas",
        #[cfg(target_os = "linux")]
        "Noto Sans Mono",
        "DejaVu Sans Mono",
        "Liberation Mono",
    ];
    for is_mono in [false, true] {
        let family = if is_mono {
            FontFamily::Monospace
        } else {
            FontFamily::Proportional
        };
        let fallback = def.families[&family].clone();
        for bold in [false, true] {
            let mut chain = Vec::new();
            if is_mono {
                if let Some((name, data)) = system(&mono, bold) {
                    install(&mut def, name, data, &mut chain)
                }
            } else {
                if !ui.is_empty()
                    && let Some((name, data)) = system(&[ui], bold)
                {
                    install(&mut def, name, data, &mut chain)
                }
                let data = if bold {
                    include_bytes!("../assets/InstrumentSans-700.ttf").as_slice()
                } else {
                    include_bytes!("../assets/InstrumentSans-400.ttf").as_slice()
                };
                install(
                    &mut def,
                    format!("Instrument Sans {}", if bold { 700 } else { 400 }),
                    FontData::from_static(data),
                    &mut chain,
                );
                if let Some((name, data)) = system(
                    &[
                        "Trebuchet MS",
                        "Segoe UI",
                        "Noto Sans",
                        "DejaVu Sans",
                        "Liberation Sans",
                    ],
                    bold,
                ) {
                    install(&mut def, name, data, &mut chain)
                }
            }
            chain.extend(fallback.iter().cloned());
            def.families
                .insert(if bold { named(is_mono) } else { family.clone() }, chain);
        }
    }
    let mut clock = Vec::new();
    if let Some((name, data)) = system_weight(&mono, Weight::BLACK) {
        install(&mut def, name, data, &mut clock)
    }
    clock.extend(def.families[&named(true)].iter().cloned());
    clock.dedup();
    def.families
        .insert(FontFamily::Name("clock-mono".into()), clock);
    let mut note_face = def.families[&named(false)].clone();
    note_face.sort_by_key(|name| {
        ![
            "Trebuchet",
            "SegoeUI",
            "NotoSans",
            "DejaVuSans",
            "LiberationSans",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    });
    def.families
        .insert(FontFamily::Name("note".into()), note_face);
    let mut serif = def.families[&named(false)].clone();
    if let Some((key, data)) = system(
        &[
            "Georgia",
            "Times New Roman",
            "Liberation Serif",
            "DejaVu Serif",
        ],
        true,
    ) {
        let mut chain = vec![];
        install(&mut def, key, data, &mut chain);
        chain.extend(serif);
        serif = chain;
    }
    def.families.insert(FontFamily::Name("serif".into()), serif);
    if let Some(cjk) = ctx.data(|d| d.get_temp::<Cjk>(Id::new(CJK_NAME))) {
        add_cjk(&mut def, &cjk);
    }
    ctx.set_fonts(def);
    ctx.style_mut(|style| {
        style.text_styles.insert(TextStyle::Heading, strong(16.));
        style.text_styles.insert(TextStyle::Button, strong(13.));
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(13.));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(13.));
    });
}
pub fn clock_style(
    p: &Painter,
    center: Pos2,
    value: &str,
    size: f32,
    style: &serde_json::Value,
    color: Color32,
) {
    if style == "pixel" {
        const BITS: [[u8; 7]; 11] = [
            [14, 27, 27, 27, 27, 27, 14],
            [6, 14, 6, 6, 6, 6, 15],
            [14, 27, 3, 6, 12, 24, 31],
            [30, 3, 3, 14, 3, 3, 30],
            [3, 7, 15, 27, 31, 3, 3],
            [31, 24, 24, 30, 3, 3, 30],
            [14, 24, 24, 30, 27, 27, 14],
            [31, 3, 6, 6, 12, 12, 12],
            [14, 27, 27, 14, 27, 27, 14],
            [14, 27, 27, 15, 3, 3, 14],
            [0, 1, 1, 0, 1, 1, 0],
        ];
        let units = value
            .chars()
            .map(|c| if c == ':' { 2 } else { 6 })
            .sum::<usize>()
            .saturating_sub(1);
        let pitch = (size * 0.70 / 7.).min(size * value.len() as f32 * 0.55 / units.max(1) as f32);
        let mut start = center - vec2(units as f32, 7.) * pitch * 0.5;
        for c in value.chars() {
            let width = if c == ':' { 1 } else { 5 };
            let glyph = &BITS[c.to_digit(10).unwrap_or(10) as usize];
            for (y, row) in glyph.iter().enumerate() {
                for x in 0..width {
                    if row & (1 << (width - x - 1)) != 0 {
                        p.rect_filled(
                            Rect::from_min_size(
                                start + vec2(x as f32, y as f32) * pitch,
                                Vec2::splat(pitch + 0.1),
                            ),
                            0.,
                            color,
                        );
                    }
                }
            }
            start.x += (width + 1) as f32 * pitch;
        }
        return;
    }
    let id = match style.as_str() {
        Some("sans") => strong(size),
        Some("serif") => FontId::new(size, FontFamily::Name("serif".into())),
        _ => FontId::new(size, FontFamily::Name("clock-mono".into())),
    };
    let gap = -0.08 * size;
    let glyphs: Vec<_> = value
        .chars()
        .map(|ch| p.layout_no_wrap(ch.to_string(), id.clone(), color))
        .collect();
    let width = glyphs.iter().map(|g| g.size().x + gap).sum::<f32>() - gap;
    let mut x = center.x - width / 2.;
    for g in glyphs {
        let sz = g.size();
        p.galley(pos2(x, center.y - sz.y / 2.), g, color);
        x += sz.x + gap;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_fonts() {
        let ctx = Context::default();
        apply(&ctx, &crate::settings::defaults());
        let _ = ctx.run(RawInput::default(), |ctx| {
            ctx.fonts(|fonts| {
                for id in [
                    FontId::monospace(14.),
                    code(14.),
                    strong(13.),
                    FontId::proportional(13.),
                ] {
                    assert!(fonts.has_glyph(&id, 'Я') && fonts.has_glyph(&id, 'A'));
                }
                let id = FontId::monospace(14.);
                assert!((fonts.glyph_width(&id, '1') - fonts.glyph_width(&id, 'W')).abs() < 0.1);
                let advance = fonts.glyph_width(&id, '0');
                let clock = FontId::new(42., FontFamily::Name("clock-mono".into()));
                assert!("09:55".chars().all(|c| fonts.has_glyph(&clock, c)));
                eprintln!("mono advance {advance:.2}");
                if cfg!(target_os = "macos") {
                    assert!((advance - 14. * 0.602).abs() < 0.2)
                }
            });
        });
    }
}

#[test]
fn embedded_font_keeps_all_cjk_glyphs_within_runtime_limits() {
    let bytes = std::fs::read("assets/NotoSansSC.ttf.gz").unwrap();
    assert!(bytes.len() <= 8 * 1024 * 1024);
    let font = std::sync::Arc::new(inflate(&bytes).unwrap());
    let face = ttf_parser::Face::parse(&font.font, font.index).unwrap();
    let mut def = FontDefinitions::empty();
    def.families.insert(FontFamily::Monospace, Vec::new());
    let mut cjk = Cjk {
        face: Some(font.clone()),
        ..Default::default()
    };
    add_cjk(&mut def, &cjk);
    cjk.system =
        Some(FontData::from_static(include_bytes!("../assets/InstrumentSans-400.ttf")).into());
    add_cjk(&mut def, &cjk);
    assert_eq!(
        def.families[&FontFamily::Monospace],
        [CJK_NAME, "CanvasTTY system CJK"]
    );
    let fonts = epaint::text::Fonts::new(1., 2048, Default::default(), def);
    let id = FontId::monospace(15.);
    let count = (0x2e80..=0xffef)
        .filter_map(char::from_u32)
        .filter(|ch| cjk_font(*ch) && face.glyph_index(*ch).is_some())
        .inspect(|ch| assert!(fonts.has_glyph(&id, *ch), "U+{:04X}", *ch as u32))
        .count();
    assert_eq!(count, 29_240);
}

#[test]
fn cjk_common_coverage_matches_embedded_face_and_rejects_corrupt_font() {
    let compressed = include_bytes!("../assets/NotoSansSC.ttf.gz");
    assert!(inflate(&compressed[..compressed.len() - 4]).is_none());
    let data = inflate(compressed).unwrap();
    let face = ttf_parser::Face::parse(&data.font, data.index).unwrap();
    for code in 0x2e80..=0xffff {
        if let Some(ch) = char::from_u32(code).filter(|ch| cjk_font(*ch)) {
            assert_eq!(
                common_glyph(&data, ch),
                face.glyph_index(ch).is_some(),
                "{ch}"
            );
        }
    }
    assert!("你好龘".chars().all(|ch| common_glyph(&data, ch)));
}

#[cfg(target_os = "macos")]
#[test]
fn macos_startup_font_choices_match_the_full_index() {
    for (names, bold) in [
        (
            &[
                "Trebuchet MS",
                "Segoe UI",
                "Noto Sans",
                "DejaVu Sans",
                "Liberation Sans",
            ][..],
            false,
        ),
        (
            &[
                "Trebuchet MS",
                "Segoe UI",
                "Noto Sans",
                "DejaVu Sans",
                "Liberation Sans",
            ][..],
            true,
        ),
        (
            &[
                "Georgia",
                "Times New Roman",
                "Liberation Serif",
                "DejaVu Serif",
            ][..],
            true,
        ),
    ] {
        let (name, font) = system(names, bold).unwrap();
        let (indexed, other) = system(&names[..1], bold).unwrap();
        assert_eq!(name, indexed);
        assert_eq!(font.font, other.font);
        assert_eq!(font.index, other.index);
    }
    let (_, regular) = system(&["", "Menlo"], false).unwrap();
    let (_, bold) = system(&["", "Menlo"], true).unwrap();
    assert_eq!(regular.font.as_ptr(), bold.font.as_ptr());
    assert_ne!(regular.index, bold.index);
}

#[test]
fn compact_atlas_preserves_full_resolution_images_and_font_metrics() {
    fn measure(compact: bool) -> (Vec<Vec2>, usize) {
        let ctx = Context::default();
        if compact {
            configure(&ctx);
        }
        apply(&ctx, &serde_json::Value::Null);
        let mut metrics = vec![];
        let mut area = 0;
        for pass in 0..3 {
            let mut input = RawInput {
                max_texture_side: Some(8192),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(2.);
            let _ = ctx.run(input, |ctx| {
                assert_eq!(ctx.input(|i| i.max_texture_side), 8192);
                if pass == 0 {
                    ensure(ctx, "你好龘".chars());
                }
                ctx.fonts(|f| {
                    for (text, font) in [
                        ("11:59", strong(108.)),
                        ("Терминал — 123", code(15.)),
                        ("Hello", FontId::proportional(14.)),
                    ] {
                        metrics.push(f.layout_no_wrap(text.into(), font, Color32::WHITE).size());
                    }
                    if pass > 0 {
                        assert!(f.has_glyph(&code(15.), '你') && f.has_glyph(&code(15.), '龘'));
                    }
                    let [w, h] = f.font_image_size();
                    area = area.max(w * h);
                });
            });
        }
        (metrics, area)
    }
    let original = measure(false);
    let compact = measure(true);
    assert_eq!(original.0, compact.0);
    assert!(
        compact.1 < original.1,
        "atlas {} vs {}",
        compact.1,
        original.1
    );
}
