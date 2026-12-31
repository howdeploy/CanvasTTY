//! Build one bounded atlas at a time. Never execute scripts from a legacy package.
use super::{
    BTreeMap, Deck, Path, Sheet, Value,
    files::*,
    fs, json,
    pipeline::{Config, Source, bounds},
};
use image::{Rgba, RgbaImage, imageops};
use std::{
    collections::BTreeSet,
    io::{Cursor, Write},
};

type Bytes = BTreeMap<String, Vec<u8>>;
const PACKAGE: usize = 25_000_000;
const ASSET: usize = 8_000_000;

fn shadow(img: &mut RgbaImage, floor: u32) {
    let bottom = bounds(img).rect[3].saturating_sub(1);
    let lift = floor.saturating_sub(bottom) as f32;
    let (mut left, mut right) = (img.width(), 0);
    for (x, y, p) in img.enumerate_pixels() {
        if y + 60 > bottom && p[3] > 0 {
            left = left.min(x);
            right = right.max(x)
        }
    }
    if left >= right {
        return;
    }
    let cx = (left + right) as f32 / 2.;
    let w = (right - left) as f32 * 1.15 * (1. - lift / 500.).max(0.45);
    let alpha = (110. * (1. - lift / 400.).max(0.3)) as u8;
    let mut mask = image::GrayImage::new(img.width(), img.height());
    for (x, y, p) in mask.enumerate_pixels_mut() {
        if ((x as f32 - cx) / (w * 0.5)).powi(2) + ((y as f32 - floor as f32) / (w * 0.07)).powi(2)
            <= 1.
        {
            p[0] = alpha
        }
    }
    let mask = imageops::blur(&mask, 8.);
    let mut layer = RgbaImage::from_fn(img.width(), img.height(), |x, y| {
        Rgba([0, 0, 0, mask[(x, y)][0]])
    });
    imageops::overlay(&mut layer, img, 0, 0);
    *img = layer
}
pub(super) fn resize(mut img: RgbaImage, w: u32, h: u32) -> RgbaImage {
    if img.dimensions() == (w, h) {
        return img;
    }
    // Premultiply before filtering so transparent padding cannot bleed colour.
    for p in img.pixels_mut() {
        let a = p[3] as u32;
        for c in &mut p.0[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
    let mut out = imageops::resize(&img, w, h, imageops::FilterType::Lanczos3);
    for p in out.pixels_mut() {
        let a = p[3] as u32;
        for c in &mut p.0[..3] {
            *c = (*c as u32 * 255 + a / 2)
                .checked_div(a)
                .unwrap_or_default()
                .min(255) as u8;
        }
    }
    out
}
fn files_hashes(files: &Bytes) -> BTreeMap<String, String> {
    files.iter().map(|(n, b)| (n.clone(), hash(b))).collect()
}
// Bind the runtime ID to every input, including the exact clip table and atlas layout.
fn native_id(
    cfg: &Config,
    sources: &BTreeMap<String, Source>,
    deck: &Deck,
    files: &Bytes,
) -> Result<String> {
    let mut assets = files_hashes(files);
    assets.remove("motion.json");
    assets.remove("frames.js");
    let mut data = deck.clone();
    data.build_id.clear();
    Ok(
        hash(&serde_json::to_vec(&(&cfg.hash, sources, data, assets)).map_err(err)?)[..16]
            .to_owned(),
    )
}
fn list(dir: &Path) -> Result<Bytes> {
    directory(dir)?;
    let mut total = 0;
    let mut files = Bytes::new();
    for entry in fs::read_dir(dir).map_err(err)? {
        let file = entry.map_err(err)?.path();
        let name = file
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or("Недопустимое имя ресурса")?;
        let bytes = read(&file, ASSET)?;
        total += bytes.len();
        if total > PACKAGE || files.len() > 70 {
            return Err("Превышен лимит пакета 25 МБ".into());
        }
        files.insert(name.to_owned(), bytes);
    }
    Ok(files)
}
fn save(dir: &Path, files: &Bytes) -> Result<()> {
    for (name, data) in files {
        write(&dir.join(name), data)?;
    }
    Ok(())
}

pub(super) fn build(cfg: &Config) -> Result<Value> {
    build_with_template(cfg, None)
}

// Only a user-supplied v2.2.2 template is copied into the external host's
// package. Our native player needs the atlas and JSON alone.
fn original_player(template: &Path, cfg: &Config, cw: u32, ch: u32) -> Result<Bytes> {
    directory(template)?;
    let mut files = Bytes::new();
    for (name, digest) in [
        (
            "index.html",
            "60c49504cd916a4812d9a5c8016ea13a734cc5de4a99a2e6aa4deb2f0388b357",
        ),
        (
            "player.js",
            "968681f16451a9ac2b3c5df7676e38707240abdeaab3c74d9f3a285403f6ad15",
        ),
        (
            "canvastty.plugin.json",
            "289b90ea40dc74dad48a890cb55035526aa5841cd9030b973a42b60b02132379",
        ),
    ] {
        let data = String::from_utf8(read(&template.join(name), MB)?)
            .map_err(err)?
            .replace("\r\n", "\n");
        if hash(data.as_bytes()) != digest {
            return Err(format!("Нужен исходный шаблон CanvasTTY v2.2.2 · {name}"));
        }
        files.insert(name.to_owned(), data.into_bytes());
    }
    let entry = files.get_mut("canvastty.plugin.json").unwrap();
    let mut manifest: Value = serde_json::from_slice(entry).map_err(err)?;
    let r = &cfg.recipe;
    manifest["id"] = json!(r.id);
    manifest["name"] = json!(r.name);
    manifest["description"] = json!(
        r.description
            .clone()
            .unwrap_or_else(|| format!("Animated {} mascot for CanvasTTY", r.name))
    );
    manifest["contributions"][0]["title"] = json!(r.name);
    manifest["contributions"][0]["description"] = manifest["description"].clone();
    let size = &mut manifest["contributions"][0]["defaultSize"];
    let height = size["height"].as_f64().ok_or("Нет высоты карточки")?;
    size["width"] = json!(
        (height * cw as f64 / ch as f64)
            .round_ties_even()
            .clamp(128., 1600.) as u32
    );
    *entry = serde_json::to_vec_pretty(&manifest).map_err(err)?;
    crate::manifest::parse(entry)?;
    Ok(files)
}

pub(super) fn build_with_template(cfg: &Config, template: Option<&Path>) -> Result<Value> {
    cfg.current()?;
    let r = &cfg.recipe;
    let (base, source) = cfg.pixels(&cfg.floor)?;
    let (width, height) = base.dimensions();
    let base_bottom = bounds(&base).rect[3];
    if base_bottom == 0 {
        return Err("Пустой опорный кадр".into());
    }
    let floor = r.floor_y.unwrap_or(base_bottom - 1);
    if floor >= height {
        return Err("Недопустимый floor_y".into());
    }
    drop(base);
    let mut sources = BTreeMap::from([(cfg.floor.clone(), source)]);
    let mut placements = BTreeMap::new();
    let (mut x0, mut x1) = (width, 0);
    for name in &cfg.names {
        let (img, src) = cfg.pixels(name)?;
        let b = bounds(&img);
        let [left, top, right, bottom] = b.rect;
        if img.dimensions() != (width, height) || !b.transparent || right == 0 {
            return Err(format!("Проверьте формат, размеры и прозрачность · {name}"));
        }
        let airborne = r.airborne.contains(name);
        let anchor = r.ground_anchors.get(name).copied();
        let shift = match anchor {
            Some(a) if !airborne && a < height => floor as i32 - a as i32,
            Some(_) if !airborne => return Err(format!("Неверная опора · {name}")),
            _ => 0,
        };
        if top as i32 + shift < 0 || bottom as i32 + shift > height as i32 {
            return Err(format!("Сдвиг обрезает кадр · {name}"));
        }
        x0 = x0.min(left);
        x1 = x1.max(right);
        placements.insert(
            name.clone(),
            json!({"source":src.source,"anchor":anchor,"shift_y":shift,"airborne":airborne}),
        );
        sources.insert(name.clone(), src);
    }
    let margin = r.margin_x.unwrap_or(40);
    x0 = x0.saturating_sub(margin);
    x1 = (x1 + margin).min(width);
    let padded = height + r.pad_bottom.unwrap_or(48);
    let scale = r.scale.unwrap_or(1);
    let cw = ((x1 - x0) / scale).max(1);
    let ch = (padded / scale).max(1);
    if cw > 4096 || ch > 4096 || (x1 - x0) * padded > 16_777_216 {
        return Err("Слишком большая ячейка".into());
    }
    let cols = r
        .cols
        .unwrap_or(6)
        .min(cfg.names.len())
        .min((4096 / cw) as usize)
        .min(64);
    let rows = r
        .rows_per_sheet
        .unwrap_or(5)
        .min((4096 / ch) as usize)
        .min(64)
        .min(1024 / cols);
    let per_sheet = cols * rows;
    if per_sheet > 1024 || cfg.names.len().div_ceil(per_sheet) > 64 {
        return Err("Слишком много листов или ячеек".into());
    }
    let mut files = match template {
        Some(dir) => original_player(dir, cfg, cw, ch)?,
        None => Bytes::new(),
    };
    let mut sheets = Vec::new();
    let mut total: usize = files.values().map(Vec::len).sum();
    for chunk in cfg.names.chunks(per_sheet) {
        let rows = chunk.len().div_ceil(cols);
        let mut sheet = RgbaImage::new(cols as u32 * cw, rows as u32 * ch);
        for (i, name) in chunk.iter().enumerate() {
            let (img, src) = cfg.pixels(name)?;
            if sources[name] != src {
                return Err(format!("Кадр изменился при сборке · {name}"));
            }
            let mut cell = RgbaImage::new(x1 - x0, padded);
            let shift = placements[name]["shift_y"].as_i64().unwrap_or_default();
            imageops::replace(&mut cell, &img, -i64::from(x0), shift);
            if r.shadow == Some(true) {
                shadow(&mut cell, floor)
            }
            let cell = resize(cell, cw, ch);
            imageops::replace(
                &mut sheet,
                &cell,
                i64::from((i % cols) as u32 * cw),
                i64::from((i / cols) as u32 * ch),
            );
        }
        let file = format!("sprite-{}.webp", sheets.len());
        let mut bytes = Cursor::new(Vec::new());
        sheet
            .write_to(&mut bytes, image::ImageFormat::WebP)
            .map_err(err)?;
        let bytes = bytes.into_inner();
        total += bytes.len();
        if bytes.len() > ASSET || total > PACKAGE {
            return Err("Уменьшите размер атласа или число строк на листе".into());
        }
        files.insert(file.clone(), bytes);
        sheets.push(Sheet { file, rows });
    }
    let index = cfg
        .names
        .iter()
        .enumerate()
        .map(|(i, n)| (n, i))
        .collect::<BTreeMap<_, _>>();
    let clips = cfg
        .clips
        .iter()
        .map(|(name, steps)| {
            (
                name.clone(),
                steps.iter().map(|(n, t)| (index[n], *t)).collect(),
            )
        })
        .collect();
    let stats = cfg
        .clips
        .iter()
        .map(|(k, v)| {
            (
                k,
                json!({"unique_drawings":v.iter().map(|pair|&pair.0).collect::<BTreeSet<_>>().len(),
        "playback_steps":v.len(),"seconds":(v.iter().map(|v|v.1).sum::<f64>()*1e6).round()/1e6}),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let mut deck = Deck {
        cols,
        per_sheet,
        sheets,
        cell: [cw as usize, ch as usize],
        clips,
        deck: cfg.actions.clone(),
        labels: r.labels.clone(),
        loops: r.loops.clone(),
        follow: r.follow.clone(),
        frame_names: cfg.names.clone(),
        build_id: String::new(),
    };
    deck.validate()?;
    let id = native_id(cfg, &sources, &deck, &files)?;
    deck.build_id = id.clone();
    let (name, data) = if template.is_some() {
        (
            "frames.js",
            format!(
                "window.SPRITE = {};\n",
                serde_json::to_string(&deck).map_err(err)?
            )
            .into_bytes(),
        )
    } else {
        ("motion.json", serde_json::to_vec(&deck).map_err(err)?)
    };
    if data.len() > MB || total + data.len() > PACKAGE {
        return Err("Превышен лимит пакета".into());
    }
    files.insert(name.to_owned(), data);
    let result = json!({"build_id":id,"config_sha256":cfg.hash,"frames":sources,"files":files_hashes(&files),"clips":stats,
        "name":r.name,"id":r.id,"description":r.description,"placement":{"source_canvas":[width,height],"crop_x":x0,
        "crop_width":x1-x0,"padded_height":padded,"scale":scale,"cell":[cw,ch],"floor_y":floor,"frames":placements}});
    cfg.current()?;
    if sources != cfg.sources()? {
        return Err("Исходные кадры изменились при сборке".into());
    }
    publish(cfg, &files, &result)?;
    Ok(result)
}

// Preserve a previous package on rebuild. Never erase unrecognized user files.
fn publish(cfg: &Config, files: &Bytes, build: &Value) -> Result<()> {
    let path = cfg.root.join("build-report.json");
    checked_file(&path)?;
    let parent = parent(&cfg.plugin)?;
    fs::create_dir_all(parent).map_err(err)?;
    let next = tempfile::tempdir_in(parent).map_err(err)?;
    save(next.path(), files)?;
    let mut revision = None;
    if exists(&cfg.plugin)? {
        let old = list(&cfg.plugin)?;
        if !old.is_empty() && json_file(&path)?["files"] != json!(files_hashes(&old)) {
            return Err("В папке плагина есть посторонние изменения".into());
        }
        let revisions = child(&cfg.root, "revisions")?;
        fs::create_dir_all(&revisions).map_err(err)?;
        let dst = revisions.join(format!("build-{:016x}", getrandom::u64().map_err(err)?));
        fs::rename(&cfg.plugin, &dst).map_err(err)?;
        revision = Some(dst)
    }
    let moved = fs::rename(next.path(), &cfg.plugin).map_err(err);
    let renamed = moved.is_ok();
    if let Err(e) = moved.and_then(|_| report(&path, build)) {
        if renamed {
            let _ = fs::rename(&cfg.plugin, next.path());
        }
        if let Some(old) = revision {
            let _ = fs::rename(old, &cfg.plugin);
        }
        return Err(e);
    }
    Ok(())
}

pub(super) struct Build {
    pub report: Value,
    pub deck: Deck,
    pub sources: BTreeMap<String, Source>,
    files: Bytes,
}
impl Build {
    pub fn verify(cfg: &Config) -> Result<Self> {
        cfg.current()?;
        let report = json_file(&cfg.root.join("build-report.json"))?;
        let sources = cfg.sources()?;
        let files = list(&cfg.plugin)?;
        if report["config_sha256"] != cfg.hash
            || report["frames"] != json!(sources)
            || report["files"] != json!(files_hashes(&files))
        {
            return Err("Изменились настройки, исходники или файлы плагина".into());
        }
        let data = if let Some(raw) = files.get("motion.json") {
            raw
        } else {
            let manifest: Value =
                serde_json::from_slice(files.get("canvastty.plugin.json").ok_or("Нет манифеста")?)
                    .map_err(err)?;
            if manifest["id"] != cfg.recipe.id
                || manifest["permissions"] != json!([])
                || manifest.get("services").is_some()
                || manifest.get("hooks").is_some()
                || manifest["contributions"]
                    .as_array()
                    .is_none_or(|v| v.len() != 1)
                || manifest["contributions"][0]["kind"] != "canvas-app"
                || manifest["contributions"][0]["entry"] != "index.html"
                || !files.contains_key("index.html")
                || !files.contains_key("player.js")
            {
                return Err("Нужен статический пакет с одним маскотом".into());
            }
            files.get("frames.js").ok_or("Нет кадров плагина")?
        };
        if data.len() > MB {
            return Err("Слишком большой манифест".into());
        }
        let deck = Deck::parse(data)?;
        if deck.build_id.is_empty()
            || report["build_id"] != deck.build_id
            || files.contains_key("motion.json")
                && (files.len() != deck.sheets.len() + 1
                    || deck.build_id != native_id(cfg, &sources, &deck, &files)?)
            || deck.frame_names != cfg.names
            || deck.deck != cfg.actions
            || cfg.clips.len() != deck.clips.len()
            || cfg.clips.iter().any(|(key, steps)| {
                deck.clips.get(key).is_none_or(|clip| {
                    steps.len() != clip.len()
                        || steps
                            .iter()
                            .zip(clip)
                            .any(|((n, t), (i, d))| n != &deck.frame_names[*i] || t != d)
                })
            })
        {
            return Err("Сборка не совпадает с планом".into());
        }
        let build = Self {
            report,
            deck,
            sources,
            files,
        };
        for i in 0..build.deck.sheets.len() {
            build.atlas(i)?;
        }
        Ok(build)
    }
    pub fn atlas(&self, index: usize) -> Result<RgbaImage> {
        let s = self.deck.sheets.get(index).ok_or("Не найден лист")?;
        let bytes = self.files.get(&s.file).ok_or("В пакете нет листа")?;
        decode_sheet(bytes, &self.deck, s)
    }
    pub fn install(&self, root: &Path) -> Result<std::path::PathBuf> {
        directory(root)?;
        let dir = tempfile::Builder::new()
            .prefix("installed-")
            .tempdir_in(root)
            .map_err(err)?;
        for s in &self.deck.sheets {
            write(&dir.path().join(&s.file), &self.files[&s.file])?;
        }
        let path = dir.path().join("motion.json");
        write(&path, &serde_json::to_vec(&self.deck).map_err(err)?)?;
        Deck::read(&path)?;
        Ok(dir.keep().join("motion.json"))
    }
}

pub(super) fn decode_sheet(bytes: &[u8], deck: &Deck, s: &Sheet) -> Result<RgbaImage> {
    let w = (deck.cell[0] * deck.cols) as u32;
    let h = (deck.cell[1] * s.rows) as u32;
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(err)?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::WebP | image::ImageFormat::Jpeg)
    ) {
        return Err("Неверный формат атласа".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(w);
    limits.max_image_height = Some(h);
    limits.max_alloc = Some(160 * MB as u64);
    reader.limits(limits);
    let img = reader.decode().map_err(err)?;
    if (img.width(), img.height()) != (w, h) {
        return Err("Сетка не совпадает с размером атласа".into());
    }
    Ok(img.into_rgba8())
}
pub(super) fn export(path: &Path, destination: &Path) -> Result<()> {
    let deck = Deck::read(path)?;
    let temp = tempfile::NamedTempFile::new_in(parent(destination)?).map_err(err)?;
    let mut writer = zip::ZipWriter::new(temp);
    let option =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    writer.start_file("motion.json", option).map_err(err)?;
    writer
        .write_all(&serde_json::to_vec(&deck).map_err(err)?)
        .map_err(err)?;
    let mut seen = BTreeSet::new();
    let mut total = 0;
    for s in &deck.sheets {
        if !seen.insert(s.file.to_ascii_lowercase()) {
            return Err("Повторение имени листа".into());
        }
        let bytes = read(&path.with_file_name(&s.file), 32 * MB)?;
        total += bytes.len();
        if total > 128 * MB {
            return Err("Архив больше 128 МБ".into());
        }
        decode_sheet(&bytes, &deck, s)?;
        writer.start_file(&s.file, option).map_err(err)?;
        writer.write_all(&bytes).map_err(err)?;
    }
    writer
        .finish()
        .map_err(err)?
        .persist_noclobber(destination)
        .map_err(err)?;
    Ok(())
}
pub(super) fn import(path: &Path, root: &Path) -> Result<std::path::PathBuf> {
    use std::io::Read;
    super::regular(path, 130 * MB as u64)?;
    let mut zip = zip::ZipArchive::new(crate::material_text::regular(path)?).map_err(err)?;
    let mut data = Vec::new();
    zip.by_name("motion.json")
        .map_err(err)?
        .take(MB as u64 + 1)
        .read_to_end(&mut data)
        .map_err(err)?;
    if data.len() > MB {
        return Err("Слишком большой motion.json".into());
    }
    let deck = Deck::parse(&data)?;
    if zip.len() != deck.sheets.len() + 1 {
        return Err("Лишние или отсутствующие файлы в архиве".into());
    }
    fs::create_dir_all(root).map_err(err)?;
    directory(root)?;
    let dir = tempfile::Builder::new()
        .prefix("mascot-")
        .tempdir_in(root)
        .map_err(err)?;
    let mut total = 0;
    let mut names = BTreeSet::new();
    for s in &deck.sheets {
        if !names.insert(s.file.to_ascii_lowercase()) {
            return Err("Повторение имени листа".into());
        }
        data.clear();
        zip.by_name(&s.file)
            .map_err(err)?
            .take((32 * MB + 1) as u64)
            .read_to_end(&mut data)
            .map_err(err)?;
        total += data.len();
        if data.len() > 32 * MB || total > 128 * MB {
            return Err("Архив слишком большой".into());
        }
        decode_sheet(&data, &deck, s)?;
        write(&dir.path().join(&s.file), &data)?;
    }
    write(
        &dir.path().join("motion.json"),
        &serde_json::to_vec(&deck).map_err(err)?,
    )?;
    Ok(dir.keep().join("motion.json"))
}
