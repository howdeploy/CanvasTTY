#[path = "author.rs"]
pub(crate) mod author;
use crate::material_text::{read, regular};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use bytes::Bytes;
use image::{ImageFormat, ImageReader, Rgba, RgbaImage};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
    sync::Arc,
};

const MAX_IMAGE: usize = 20 * 1024 * 1024;
const MAX_MOVIE: usize = 80 * 1024 * 1024;
const MAX_PACKAGE: usize = 113 * 1024 * 1024;
const MAX_DIM: u32 = 8192;
const MAX_PIXELS: u64 = 36_000_000;

#[derive(Clone)]
struct Movie {
    file: Arc<tempfile::TempPath>,
    size: [usize; 2],
    ext: &'static str,
}
#[derive(Clone)]
pub struct Art {
    movie: Option<Movie>,
    pub bytes: Bytes,
    pub name: String,
    pub recipe: Value,
}

fn fail<T>(message: &str) -> Result<T, String> {
    Err(message.to_owned())
}
fn valid_dimensions(w: u32, h: u32) -> Result<(), String> {
    if w == 0 || h == 0 || w > MAX_DIM || h > MAX_DIM || w as u64 * h as u64 > MAX_PIXELS {
        return fail("Resolution must be within 8192 px per side and 36 megapixels.");
    }
    Ok(())
}
pub(crate) fn inspect(bytes: &[u8]) -> Result<(ImageFormat, u32, u32), String> {
    inspect_limit(bytes, MAX_IMAGE)
}
fn inspect_limit(bytes: &[u8], limit: usize) -> Result<(ImageFormat, u32, u32), String> {
    if bytes.is_empty() || bytes.len() > limit {
        return fail("Images must be at most 20 MB.");
    }
    let format =
        image::guess_format(bytes).map_err(|_| "Invalid or unsupported image.".to_owned())?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    ) {
        return fail("Only PNG, JPG, GIF and WebP images are supported.");
    }
    let reader = ImageReader::with_format(Cursor::new(bytes), format);
    let (w, h) = reader
        .into_dimensions()
        .map_err(|_| "Invalid image data.".to_owned())?;
    valid_dimensions(w, h)?;

    Ok((format, w, h))
}
fn recipe(value: Value) -> Result<Value, String> {
    let r = if value.is_object() { value } else { json!({}) };
    let num =
        |key: &str, default: f64| r[key].as_f64().filter(|v| v.is_finite()).unwrap_or(default);
    let w = r["width"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(1920);
    let h = r["height"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(1080);
    valid_dimensions(w, h)?;
    let fit = r["fit"]
        .as_str()
        .filter(|v| *v == "cover" || *v == "contain")
        .unwrap_or("cover");
    let font = r["clockFont"]
        .as_str()
        .filter(|v| ["mono", "sans", "serif", "pixel"].contains(v))
        .unwrap_or("mono");
    let x = num("x", 50.);
    let y = num("y", 50.);
    let dim = num("dim", 0.35);
    if !(0. ..=100.).contains(&x) || !(0. ..=100.).contains(&y) || !(0. ..=0.9).contains(&dim) {
        return fail("Wallpaper settings are invalid.");
    }
    Ok(
        json!({"fit":fit,"x":x,"y":y,"width":w,"height":h,"pixelated":r["pixelated"].as_bool().unwrap_or(false),"clockFont":font,"dim":dim}),
    )
}
fn checked_recipe(r: &Value) -> Result<Value, String> {
    if !r["pixelated"].is_boolean()
        || !matches!(r["fit"].as_str(), Some("cover" | "contain"))
        || !matches!(
            r["clockFont"].as_str(),
            Some("mono" | "sans" | "pixel" | "serif")
        )
        || !["x", "y", "dim"].iter().all(|k| r[k].is_number())
        || !["width", "height"]
            .iter()
            .all(|k| r[k].as_u64().is_some_and(|n| (1..=8192).contains(&n)))
    {
        return fail("Invalid wallpaper recipe");
    }
    recipe(r.clone())
}
fn title(name: &Value) -> Result<String, String> {
    name.as_str()
        .filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= 100)
        .map(|s| s.trim().to_owned())
        .ok_or_else(|| "Invalid wallpaper name".into())
}
pub(crate) fn library_id(id: &str) -> Option<&str> {
    let name = id.strip_prefix("wallpaper:")?;
    (name.len() == 36
        && name.bytes().enumerate().all(|(i, ch)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                ch == b'-'
            } else {
                ch.is_ascii_digit() || (b'a'..=b'f').contains(&ch)
            }
        }))
    .then_some(name)
}

fn registry_entry(dir: &Path, id: &str) -> Result<(std::path::PathBuf, Value), String> {
    let key = library_id(id).ok_or("Invalid wallpaper id")?;
    let root = dir.join("wallpapers");
    let folder = root.join(key);
    for p in [&root, &folder] {
        if !fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !m.is_symlink()) {
            return fail("Missing wallpaper folder");
        }
    }
    let data = read(regular(&folder.join("wallpaper.json"))?, 16384)?;
    let info: Value = serde_json::from_slice(&data).map_err(|_| "Invalid wallpaper metadata")?;
    if info["id"] != id || !info["media"]["animated"].is_boolean() {
        return fail("Invalid wallpaper metadata");
    }
    Ok((folder, info))
}

pub(crate) fn original_catalog(dir: &Path) -> Vec<(String, String)> {
    let root = dir.join("wallpapers");
    if !fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir() && !m.is_symlink()) {
        return vec![];
    }
    let mut rows: Vec<_> = fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .take(512)
        .filter_map(|item| {
            let id = format!("wallpaper:{}", item.file_name().to_str()?);
            let (_, info) = registry_entry(dir, &id).ok()?;
            Some((title(&info["name"]).ok()?, id))
        })
        .take(100)
        .collect();
    rows.sort();
    rows
}

pub(crate) fn registered(dir: &Path, id: &str) -> Result<Art, String> {
    let (folder, info) = registry_entry(dir, id)?;
    let media = &info["media"];
    let Some(ext @ ("png" | "webp" | "gif" | "mp4" | "webm")) = media["format"].as_str() else {
        return fail("Unknown wallpaper format");
    };
    let name = title(&info["name"])?;
    let settings = checked_recipe(&info["recipe"])?;
    let limit = if matches!(ext, "mp4" | "webm") {
        MAX_MOVIE
    } else {
        MAX_IMAGE
    };
    let data = read(regular(&folder.join(format!("media.{ext}")))?, limit)?;
    let art = Art::from_media(data, name, settings, Some(media))?;
    let actual = if let Some(movie) = &art.movie {
        movie.ext
    } else {
        match image::guess_format(&art.bytes) {
            Ok(ImageFormat::Png) => "png",
            Ok(ImageFormat::WebP) => "webp",
            Ok(ImageFormat::Gif) => "gif",
            _ => return fail("Unknown wallpaper format"),
        }
    };
    if actual != ext {
        return fail("Wallpaper format mismatch");
    }
    Ok(art)
}

// Convert only selected items on the first launch. The Workshop reads other entries on demand.
pub(crate) fn inherit(
    dir: &Path,
    profile: &Path,
    source: &Value,
    prefs: &mut Value,
) -> std::io::Result<()> {
    let mut missed = 0;
    for key in [
        "canvasBackground",
        "homeAvatarWallpaper",
        "homeClockWallpaper",
    ] {
        let Some(id) = source[key].as_str().filter(|s| s.starts_with("wallpaper:")) else {
            continue;
        };
        let item = registered(dir, id).and_then(|art| art.save(&profile.join("wallpapers")));
        match item {
            Ok(name) => prefs[key] = json!(format!("{}{name}", crate::workshop::PREFIX)),
            Err(_) => {
                missed += 1;
                prefs[key] = if key == "canvasBackground" {
                    json!("none")
                } else {
                    Value::Null
                };
            }
        }
    }
    if let Some(name) = source["mediaPath"].as_str().filter(|s| !s.is_empty()) {
        if home_file(name).is_ok() {
            prefs["mediaPath"] = json!(name)
        } else {
            missed += 1;
        }
    }
    if missed > 0 {
        let text = if prefs["locale"] == "en" {
            "Wallpaper or avatar files skipped"
        } else {
            "Пропущено файлов обоев или аватаров"
        };
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{text} · {missed}"),
        ));
    }
    Ok(())
}

const MAX_HOME: usize = 25 * 1024 * 1024;
fn home_file(name: &str) -> Result<fs::File, String> {
    let path = Path::new(name);
    let supported = |p: &Path| {
        p.extension().and_then(|s| s.to_str()).is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "png" | "apng" | "gif" | "webp" | "jpg" | "jpeg"
            )
        })
    };
    if !path.is_absolute()
        || name.len() > 4096
        || name.chars().any(char::is_control)
        || !supported(path)
    {
        return fail("Invalid Home image path");
    }
    #[cfg(windows)]
    if !matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_)))
    {
        return fail("Home image must be local");
    }
    let parent = path
        .parent()
        .ok_or("Home image folder missing")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let target = path.canonicalize().map_err(|e| e.to_string())?;
    if !target.starts_with(parent) || !supported(&target) {
        return fail("Home image outside selected folder");
    }
    let file = regular(&target)?;
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX_HOME as u64 {
        return fail("Home image too large");
    }
    Ok(file)
}
pub(crate) fn home_image(name: &str) -> Result<crate::skin::Motion, String> {
    let data = read(home_file(name)?, MAX_HOME)?;
    inspect_limit(&data, MAX_HOME)?;
    Ok(crate::skin::Motion::from_bytes(data.into()))
}

impl Art {
    fn from_media(
        data: Vec<u8>,
        name: String,
        recipe: Value,
        expected: Option<&Value>,
    ) -> Result<Self, String> {
        let ext = if data.get(4..8) == Some(b"ftyp") {
            Some("mp4")
        } else if data.starts_with(b"\x1a\x45\xdf\xa3") {
            Some("webm")
        } else {
            None
        };
        let (movie, bytes, [w, h]) = if let Some(ext) = ext {
            if data.len() > MAX_MOVIE {
                return fail("Video must be at most 80 MB.");
            }
            let mut f = tempfile::Builder::new()
                .suffix(&format!(".{ext}"))
                .tempfile()
                .map_err(|e| e.to_string())?;
            f.write_all(&data).map_err(|e| e.to_string())?;
            let file = Arc::new(f.into_temp_path());
            drop(data);
            let path = file.clone();
            let size = std::thread::spawn(move || crate::video::dimensions(&path))
                .join()
                .map_err(|_| "Video probe failed")??;
            (Some(Movie { file, size, ext }), Bytes::new(), size)
        } else {
            let (_, w, h) = inspect(&data)?;
            (None, Bytes::from(data), [w as usize, h as usize])
        };
        if expected.is_some_and(|source| {
            source["width"].as_u64() != Some(w as u64)
                || source["height"].as_u64() != Some(h as u64)
        }) {
            return fail("Media dimensions do not match.");
        }
        Ok(Self {
            movie,
            bytes,
            name,
            recipe,
        })
    }
    pub(crate) fn movie_path(&self) -> Option<Arc<tempfile::TempPath>> {
        self.movie.as_ref().map(|m| m.file.clone())
    }
    pub fn import(path: &Path) -> Result<Self, String> {
        let data = read(regular(path)?, MAX_PACKAGE)?;
        if data.starts_with(b"{\"schemaVersion\"")
            || path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("ctwallpaper"))
        {
            if data.len() > MAX_PACKAGE {
                return fail("Wallpaper package is too large.");
            }
            let v: Value = serde_json::from_slice(&data)
                .map_err(|_| "Invalid wallpaper package.".to_owned())?;
            if v["schemaVersion"] != 1 || v["kind"] != "canvastty-wallpaper" {
                return fail("Invalid wallpaper package.");
            }
            drop(data);
            let source = &v["source"];
            let encoded = source["base64"]
                .as_str()
                .ok_or_else(|| "Invalid wallpaper package.".to_owned())?;
            if encoded.len() > MAX_MOVIE.div_ceil(3) * 4 {
                return fail("Oversized media");
            }
            let raw = STANDARD
                .decode(encoded)
                .map_err(|_| "Invalid base64 media.".to_owned())?;

            return Self::from_media(
                raw,
                title(&v["name"])?,
                checked_recipe(&v["recipe"])?,
                Some(source),
            );
        }
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Wallpaper")
            .chars()
            .take(100)
            .collect();
        Self::from_media(data, name, recipe(Value::Null)?, None)
    }
    pub fn generate(seed: u32, palette: &str, width: u32, height: u32) -> Result<Self, String> {
        valid_dimensions(width, height)?;
        let colors: [[u8; 3]; 4] = match palette {
            "night" => [
                [0x11, 0x18, 0x27],
                [0x22, 0x29, 0x4b],
                [0x45, 0x45, 0x71],
                [0x8e, 0xe3, 0xe8],
            ],
            "forest" => [
                [0x10, 0x2c, 0x2c],
                [0x1b, 0x4b, 0x40],
                [0x39, 0x76, 0x5d],
                [0xc3, 0xd9, 0x95],
            ],
            "sunset" => [
                [0x36, 0x1d, 0x47],
                [0x71, 0x38, 0x5b],
                [0xbd, 0x62, 0x68],
                [0xff, 0xce, 0x99],
            ],
            _ => return fail("Unknown palette."),
        };
        let mut image = RgbaImage::from_pixel(
            width,
            height,
            Rgba([colors[0][0], colors[0][1], colors[0][2], 255]),
        );
        let unit = ((width as f64 / 320.).round() as u32).max(1);
        let mut state = seed;
        let mut random = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state as f64 / 4294967296.
        };
        let mut rect = |x: i64, y: i64, rw: u32, rh: u32, c: [u8; 3]| {
            let x0 = x.max(0) as u32;
            let y0 = y.max(0) as u32;
            for yy in y0..(y0.saturating_add(rh).min(height)) {
                for xx in x0..(x0.saturating_add(rw).min(width)) {
                    image.put_pixel(xx, yy, Rgba([c[0], c[1], c[2], 255]));
                }
            }
        };
        for _ in 0..90 {
            let x = (random() * width as f64 / unit as f64).floor() as u32 * unit;
            let y = (random() * height as f64 * 0.6 / unit as f64).floor() as u32 * unit;
            rect(x as i64, y as i64, unit, unit, colors[3]);
        }
        rect(
            ((width as f64 * 0.72 / unit as f64).round() as u32 * unit) as i64,
            ((height as f64 * 0.16 / unit as f64).round() as u32 * unit) as i64,
            18 * unit,
            18 * unit,
            colors[3],
        );
        for layer in 0..3 {
            let c = colors[if layer == 2 { 0 } else { layer + 1 }];
            let mut y = height as f64 * (0.45 + layer as f64 * 0.15);
            let mut x = 0;
            while x < width {
                y = (y + (random() - 0.49) * unit as f64 * 12.)
                    .clamp(height as f64 * 0.25, height as f64 * 0.9);
                rect(
                    x as i64,
                    (y / unit as f64).round() as i64 * unit as i64,
                    unit * 4,
                    height,
                    c,
                );
                x += unit * 4;
            }
        }

        let mut out = Cursor::new(Vec::new());
        image
            .write_to(&mut out, ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            movie: None,
            bytes: Bytes::from(out.into_inner()),
            name: "Generated wallpaper".into(),
            recipe: recipe(json!({"width":width,"height":height}))?,
        })
    }
    fn package(&self) -> Result<Vec<u8>, String> {
        let name = title(&json!(self.name))?;
        let (ext, w, h, encoded) = if let Some(movie) = &self.movie {
            let data = read(regular(&movie.file)?, MAX_MOVIE)?;
            (
                movie.ext,
                movie.size[0] as u32,
                movie.size[1] as u32,
                STANDARD.encode(data),
            )
        } else {
            let (format, w, h) = inspect(&self.bytes)?;
            let ext = match format {
                ImageFormat::Gif => "gif",
                ImageFormat::WebP => "webp",
                ImageFormat::Png => "png",
                ImageFormat::Jpeg => "jpg",
                _ => return fail("Unknown image"),
            };
            (ext, w, h, STANDARD.encode(&self.bytes))
        };
        let mut p = json!({"schemaVersion":1,"kind":"canvastty-wallpaper","name":name,"recipe":checked_recipe(&self.recipe)?,"source":{"file":format!("media.{ext}"),"width":w,"height":h}});
        p["source"]["base64"] = Value::String(encoded);
        serde_json::to_vec(&p).map_err(|e| e.to_string())
    }
    pub fn save(&self, root: &Path) -> Result<String, String> {
        self.store(root).map(|(name, _)| name)
    }
    fn store(&self, root: &Path) -> Result<(String, bool), String> {
        fs::create_dir_all(root).map_err(|e| e.to_string())?;
        if !fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
            return fail("Недоступный каталог обоев");
        }
        let bytes = self.package()?;
        let base: String = self
            .name
            .trim()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let base = base.trim_matches('-');
        let base = if base.is_empty() { "Wallpaper" } else { base };
        for i in 0..256 {
            let stem = if i == 0 {
                base.to_owned()
            } else {
                format!("{base}-{i}")
            };
            let file = root.join(format!("{stem}.ctwallpaper"));
            if let Ok(meta) = fs::symlink_metadata(&file) {
                if meta.is_file()
                    && meta.len() == bytes.len() as u64
                    && fs::read(&file).is_ok_and(|v| v == bytes)
                {
                    return Ok((stem, false));
                }
                continue;
            }
            publish(&file, &bytes).map_err(|e| e.to_string())?;
            return Ok((stem, true));
        }
        fail("Слишком много обоев с одинаковым названием")
    }
    pub fn export(&self, path: &Path) -> Result<(), String> {
        publish(path, &self.package()?).map_err(|e| e.to_string())
    }
}
fn publish(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    f.write_all(bytes)?;
    f.as_file().sync_all()?;
    f.persist_noclobber(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_and_avatar_move_to_a_separate_profile_once() {
        let source = tempfile::tempdir().unwrap();
        let profile = tempfile::tempdir().unwrap();
        let key = "6f5c954c-7248-4c64-bbb4-b69accc028fb";
        let id = format!("wallpaper:{key}");
        let folder = source.path().join("wallpapers").join(key);
        fs::create_dir_all(&folder).unwrap();
        let art = Art::generate(1, "forest", 64, 48).unwrap();
        let summary = json!({"id":id,"name":"Лето","recipe":art.recipe,"media":{"width":64,"height":48,"format":"png","animated":false}});
        fs::write(folder.join("wallpaper.json"), summary.to_string()).unwrap();
        let media = folder.join("media.png");
        fs::write(&media, &art.bytes).unwrap();
        assert_eq!(
            original_catalog(source.path()),
            vec![("Лето".into(), id.clone())]
        );
        let settings = json!({"canvasBackground":id,"homeClockWallpaper":id,"mediaPath":media,
            "locale":"en","agentControlEnabled":true,"providerCliOverrides":{"codex":"do-not-run"}});
        fs::write(source.path().join("settings.json"), settings.to_string()).unwrap();
        let mut w = crate::Workspace::default();
        w.inherit_profile(source.path(), Some(profile.path()))
            .unwrap();
        assert_eq!(w.prefs["locale"], "en");
        assert_ne!(w.prefs["agentControlEnabled"], true);
        assert!(w.prefs["providerCliOverrides"]["codex"].is_null());
        assert_eq!(w.prefs["canvasBackground"], w.prefs["homeClockWallpaper"]);
        assert!(home_image(w.prefs["mediaPath"].as_str().unwrap()).is_ok());
        let name = w.prefs["canvasBackground"].as_str().unwrap();
        let migrated = crate::workshop::art_path(&profile.path().join("wallpapers"), name).unwrap();
        let copy = Art::import(&migrated).unwrap();
        assert_eq!(copy.bytes, art.bytes);
        assert_eq!(copy.name, "Лето");
        w.inherit_profile(source.path(), Some(profile.path()))
            .unwrap();
        assert_eq!(
            profile
                .path()
                .join("wallpapers")
                .read_dir()
                .unwrap()
                .count(),
            1
        );
        assert_eq!(fs::read(&media).unwrap(), art.bytes);
        assert!(registered(source.path(), "wallpaper:../../etc").is_err());
        fs::write(
            folder.join("wallpaper.json"),
            summary
                .to_string()
                .replace("64,", "65,")
                .replace("64}", "65}"),
        )
        .unwrap();
        assert!(registered(source.path(), &id).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn avatar_symlink_must_stay_in_the_selected_folder() {
        use std::os::unix::fs::symlink;
        let folder = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let path = folder.path().join("é.png");
        fs::write(&path, b"image").unwrap();
        for (dir, inside) in [(folder.path(), true), (other.path(), false)] {
            let alias = dir.join("avatar.png");
            symlink(&path, &alias).unwrap();
            assert_eq!(home_file(alias.to_str().unwrap()).is_ok(), inside);
        }
    }
    #[test]
    #[ignore = "requires CANVASTTY_MEDIA_FIXTURE and the native decoder"]
    fn native_background_workshop_package() {
        let path = std::path::PathBuf::from(std::env::var_os("CANVASTTY_MEDIA_FIXTURE").unwrap());
        let art = Art::import(&path).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("test.ctwallpaper");
        art.export(&file).unwrap();
        let mut input: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(input["source"]["width"], 320);
        assert_eq!(input["source"]["height"], 200);
        let restored = Art::import(&file).unwrap();
        let movie = restored.movie_path().unwrap();
        assert_eq!(fs::read(&*movie).unwrap(), fs::read(&path).unwrap());
        let snapshot = movie.to_path_buf();
        drop(restored);
        assert!(snapshot.exists());
        drop(movie);
        assert!(!snapshot.exists());
        input["source"]["width"] = json!(201);
        fs::write(&file, input.to_string()).unwrap();
        assert!(Art::import(&file).is_err());
    }
    #[test]
    fn roundtrip_and_nonoverwrite() {
        let d = tempfile::tempdir().unwrap();
        let art = Art::generate(7, "night", 64, 48).unwrap();
        let stem = art.save(d.path()).unwrap();
        assert_eq!(stem, "Generated-wallpaper");
        let loaded = Art::import(&d.path().join(format!("{stem}.ctwallpaper"))).unwrap();
        assert_eq!(loaded.bytes, art.bytes);
        assert_eq!(art.save(d.path()).unwrap(), stem);
        let dest = d.path().join("out.ctwallpaper");
        art.export(&dest).unwrap();
        assert!(art.export(&dest).is_err());
    }
    #[test]
    fn rejects_invalid_and_oversize() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("bad.png");
        fs::write(&p, b"not an image").unwrap();
        assert!(Art::import(&p).is_err());
        let big = d.path().join("large.png");
        fs::write(&big, vec![0u8; MAX_IMAGE + 1]).unwrap();
        assert!(Art::import(&big).is_err());
    }
}
