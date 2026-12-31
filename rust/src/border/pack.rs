//! Version 1 pixel packs. Only known slots become files. Archive paths are never extracted.
use super::Layout;
use crate::{
    material_text::{read, regular},
    pairing,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, RwLock},
};

pub(super) const SLOTS: [&str; 10] = [
    "minimal_idle",
    "minimal_working",
    "minimal_completed",
    "detailed_idle",
    "detailed_working",
    "detailed_completed",
    "master_idle",
    "master_working",
    "master_completed",
    "background",
];
pub(super) const LEVELS: [&str; 3] = ["minimal", "detailed", "master"];
const MIB: usize = 1024 * 1024;
const TOTAL: usize = 150 * MIB;
const FORMATS: [&str; 5] = ["png", "webp", "gif", "mp4", "webm"];
type Levels<T> = BTreeMap<String, T>;
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(super) struct Insets {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}
impl Default for Insets {
    fn default() -> Self {
        Self {
            left: 8.,
            right: 8.,
            top: 17.,
            bottom: 13.,
        }
    }
}
impl Insets {
    fn valid(self) -> bool {
        [self.left, self.right, self.top, self.bottom]
            .iter()
            .all(|n| (2.0..=35.0).contains(n))
            && self.left + self.right <= 55.
            && self.top + self.bottom <= 55.
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Plaque {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}
impl Default for Plaque {
    fn default() -> Self {
        Self {
            left: 73.,
            top: 7.,
            width: 18.,
            height: 6.,
        }
    }
}
impl Plaque {
    fn valid(self) -> bool {
        self.left >= 0.
            && self.top >= 0.
            && self.width >= 8.
            && self.height >= 2.
            && self.left + self.width <= 100.
            && self.top + self.height <= 100.
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Geometry {
    schema_version: u8,
    #[serde(default)]
    aperture: Insets,
    #[serde(skip_serializing_if = "Option::is_none")]
    apertures: Option<Levels<Insets>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    controls: Option<Levels<Plaque>>,
}
impl Geometry {
    fn check(&self) -> Result<()> {
        fn valid<T: Copy>(map: &Levels<T>, ok: fn(T) -> bool) -> bool {
            map.len() == 3 && LEVELS.iter().all(|&k| map.get(k).copied().is_some_and(ok))
        }
        if self.schema_version != 1
            || !self.aperture.valid()
            || self
                .apertures
                .as_ref()
                .is_some_and(|items| !valid(items, Insets::valid))
            || self
                .controls
                .as_ref()
                .is_some_and(|items| !valid(items, Plaque::valid))
        {
            return Err("Invalid theme layout".into());
        }
        Ok(())
    }
}

pub struct Pack {
    pub id: String,
    pub name: String,
    pub bundled: bool,
    pub(crate) summary: Value,
    levels: [Arc<Layout>; 3],
    paths: Vec<PathBuf>,
}
fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit() && !b.is_ascii_uppercase()
            }
        })
}
fn valid_name(s: &str) -> bool {
    !s.trim().is_empty() && s.encode_utf16().count() <= 64 && !s.chars().any(char::is_control)
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
impl Pack {
    fn read(dir: &Path, bundled: bool) -> Result<Self> {
        let key = dir
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| valid_id(s))
            .ok_or("Unknown theme ID")?;
        if dir.is_symlink() {
            return Err("Theme directory is a link".into());
        }
        let manifest: Value =
            serde_json::from_slice(&read(regular(&dir.join("manifest.json"))?, 32 * 1024)?)
                .map_err(err)?;
        let id = format!("pixel:{key}");
        let name = manifest["name"]
            .as_str()
            .filter(|s| valid_name(s))
            .ok_or("Missing theme name")?
            .trim()
            .to_owned();
        if manifest["id"] != id {
            return Err("Theme ID does not match the directory".into());
        }
        let geometry: Geometry = serde_json::from_value(manifest.clone()).map_err(err)?;
        geometry.check()?;
        let apertures = geometry.apertures.clone().unwrap_or_else(|| {
            LEVELS
                .map(|name| (name.to_owned(), geometry.aperture))
                .into()
        });
        let mut summary =
            json!({"id":id,"name":name,"aperture":apertures["detailed"],"apertures":apertures});
        if let Some(controls) = &geometry.controls {
            summary["controls"] = json!(controls);
        }
        if let Some(hash) = manifest["bundledSha256"]
            .as_str()
            .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            summary["bundledSha256"] = json!(hash);
        }
        let mut paths = Vec::with_capacity(10);
        for (i, slot) in SLOTS.iter().enumerate() {
            if bundled && i == 9 {
                break;
            }
            let format = manifest["media"][slot]["format"].as_str().unwrap_or("png");
            if !FORMATS.contains(&format) || i != 9 && matches!(format, "mp4" | "webm") {
                return Err("Bad media type".into());
            }
            let path = dir.join(format!("{slot}.{format}"));
            if !path.is_file() || path.is_symlink() {
                return Err(format!("Missing {slot}"));
            }
            if let Some(animated) = manifest["media"][slot]["animated"].as_bool() {
                let mut media = json!({"format":format,"animated":animated});
                for key in ["width", "height"] {
                    if let Some(value) = manifest["media"][slot][key]
                        .as_u64()
                        .filter(|v| (1..=8192).contains(v))
                    {
                        media[key] = json!(value);
                    }
                }
                summary["media"][slot] = media;
            }
            paths.push(path);
        }
        let levels = std::array::from_fn(|i| {
            let a = geometry
                .apertures
                .as_ref()
                .map_or(geometry.aperture, |set| set[LEVELS[i]]);
            let b = geometry
                .controls
                .as_ref()
                .map_or_else(Plaque::default, |set| set[LEVELS[i]]);
            Arc::new(Layout {
                art: [0., 0., 1., 1.],
                surface: [a.left, a.top, 100. - a.right, 100. - a.bottom].map(|v| v / 100.),
                buttons: [b.left, b.top, b.width, b.height].map(|v| v / 100.),
                files: std::array::from_fn(|state| {
                    Arc::from(format!("{id}/{}", SLOTS[i * 3 + state]))
                }),
            })
        });
        Ok(Self {
            id,
            name,
            bundled,
            summary,
            levels,
            paths,
        })
    }
}

fn user_root() -> Option<PathBuf> {
    Some(crate::profile::data()?.join("pixel-skins"))
}
static PACKS: LazyLock<RwLock<Vec<Arc<Pack>>>> = LazyLock::new(|| {
    let mut packs: Vec<_> = crate::catalog::canvases()
        .iter()
        .filter_map(|t| {
            let dir = crate::catalog::live_root(&t.id)?.join("live");
            if dir.is_symlink() {
                return None;
            }
            Pack::read(&dir.join(t.id.strip_prefix("pixel:")?), true)
                .ok()
                .map(Arc::new)
        })
        .collect();
    if let Some(entries) = user_root()
        .filter(|d| !d.is_symlink())
        .and_then(|p| fs::read_dir(p).ok())
    {
        for entry in entries.flatten() {
            if packs.len() >= 100 {
                break;
            }
            if let Ok(pack) = Pack::read(&entry.path(), false)
                && !packs.iter().any(|item| item.id == pack.id)
            {
                packs.push(Arc::new(pack))
            }
        }
    }
    packs.sort_by(|a, b| b.bundled.cmp(&a.bundled).then(a.id.cmp(&b.id)));
    RwLock::new(packs)
});
pub fn all() -> Vec<Arc<Pack>> {
    PACKS.read().map(|g| g.clone()).unwrap_or_default()
}
pub fn get(id: &str) -> Option<Arc<Pack>> {
    id.strip_prefix("pixel:").filter(|s| valid_id(s))?;
    PACKS.read().ok()?.iter().find(|p| p.id == id).cloned()
}
pub(super) fn layout(id: &str, detail: &str) -> Option<Arc<Layout>> {
    let index = LEVELS.iter().position(|&s| s == detail).unwrap_or(1);
    Some(get(id)?.levels[index].clone())
}
pub fn path(key: &str) -> Option<PathBuf> {
    let (id, slot) = key.split_once('/').unwrap_or((key, "background"));
    let index = SLOTS.iter().position(|&s| s == slot)?;
    get(id)?.paths.get(index).cloned()
}

pub(crate) fn slot(path: &Path) -> Option<usize> {
    let name = path.file_stem()?.to_str()?;
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "png" | "apng" | "gif" | "webp" | "mp4" | "webm"
    ) {
        return None;
    }
    SLOTS
        .iter()
        .position(|known| known.eq_ignore_ascii_case(name))
}
pub(super) enum Source {
    Archive(PathBuf),
    Files(Box<[PathBuf; 10]>),
}
fn bounded(input: impl Read, size: u64, limit: usize) -> Result<Vec<u8>> {
    if size == 0 || size > limit as u64 {
        return Err("Invalid theme file size".into());
    }
    let mut data = Vec::with_capacity(size as usize);
    input.take(size + 1).read_to_end(&mut data).map_err(err)?;
    if data.len() as u64 != size {
        return Err("Incomplete theme file".into());
    }
    Ok(data)
}
struct Archive {
    zip: zip::ZipArchive<fs::File>,
    entries: [usize; 10],
}
impl Archive {
    fn open(path: &Path, geometry: &mut Geometry) -> Result<Self> {
        let input = regular(path)?;
        if input.metadata().map_err(err)?.len() > TOTAL as u64 {
            return Err("ZIP must fit within 150 MiB".into());
        }
        let mut zip = zip::ZipArchive::new(input).map_err(err)?;
        if zip.len() > 100 {
            return Err("Too many entries in theme ZIP".into());
        }
        let mut entries = [usize::MAX; 10];
        let mut layout = false;
        for n in 0..zip.len() {
            let item = zip.by_index(n).map_err(err)?;
            if item.is_dir() {
                continue;
            }
            let path = item.enclosed_name().ok_or("Unsafe ZIP path")?;
            if !item.is_file() || item.is_symlink() || item.encrypted() {
                return Err("Expected regular files in theme ZIP".into());
            }
            if path.file_name().is_some_and(|p| p == "layout.json") {
                if layout {
                    return Err("Duplicate theme layout".into());
                }
                let size = item.size();
                *geometry = serde_json::from_slice(&bounded(item, size, 4096)?).map_err(err)?;
                layout = true;
            } else if let Some(i) = slot(&path) {
                if entries[i] != usize::MAX {
                    return Err(format!("Duplicate {}", SLOTS[i]));
                }
                entries[i] = n;
            }
        }
        if entries.contains(&usize::MAX) {
            return Err("Theme ZIP requires nine frames and a background".into());
        }
        Ok(Self { zip, entries })
    }
    fn data(&mut self, i: usize, limit: usize) -> Result<Vec<u8>> {
        let input = self.zip.by_index(self.entries[i]).map_err(err)?;
        let size = input.size();
        bounded(input, size, limit)
    }
}
/// Count image descriptors without decoding pixels. Extension and compressed-data blocks may contain marker bytes.
pub(crate) fn animated_gif(data: &[u8]) -> Option<bool> {
    fn palette(flags: u8) -> usize {
        if flags & 128 == 0 {
            0
        } else {
            3 << (1 + (flags & 7))
        }
    }
    let mut bytes = data.get(13 + palette(*data.get(10)?)..)?;
    let mut frames = 0;
    loop {
        match bytes.first()? {
            0x3b => return (bytes.len() == 1 && frames > 0).then_some(frames > 1),
            0x21 => bytes = bytes.get(2..)?,
            0x2c => {
                frames += 1;
                bytes = bytes.get(11 + palette(*bytes.get(9)?)..)?;
            }
            _ => return None,
        }
        loop {
            let n = usize::from(*bytes.first()?);
            bytes = bytes.get(1 + n..)?;
            if n == 0 {
                break;
            }
        }
    }
}

fn image_info(data: &[u8]) -> Result<(&'static str, bool, u32, u32)> {
    let reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(err)?;
    let (format, animated) = match reader.format() {
        Some(image::ImageFormat::WebP)
            if data.len() >= 12
                && u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize + 8
                    == data.len() =>
        {
            (
                "webp",
                image_webp::WebPDecoder::new(Cursor::new(data))
                    .map_err(err)?
                    .is_animated(),
            )
        }
        Some(image::ImageFormat::Gif) => ("gif", animated_gif(data).ok_or("Incomplete GIF")?),
        Some(image::ImageFormat::Png) if data.ends_with(b"IEND\xaeB\x60\x82") => (
            "png",
            image::codecs::png::PngDecoder::new(Cursor::new(data))
                .map_err(err)?
                .is_apng()
                .map_err(err)?,
        ),
        _ => return Err("Expected PNG, APNG, WebP or GIF".into()),
    };
    let (width, height) = reader.into_dimensions().map_err(err)?;
    if !(320..=4096).contains(&width) || !(200..=4096).contains(&height) {
        return Err("Theme artwork must be between 320×200 and 4096×4096".into());
    }
    Ok((format, animated, width, height))
}

fn make_id() -> Result<String> {
    let mut bytes = pairing::random::<16>()?;
    bytes[6] = bytes[6] & 15 | 64;
    bytes[8] = bytes[8] & 63 | 128;
    let s = hex::encode(bytes);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &s[..8],
        &s[8..12],
        &s[12..16],
        &s[16..20],
        &s[20..]
    ))
}

fn save(root: &Path, name: &str, source: Source, apertures: Option<[Insets; 3]>) -> Result<Pack> {
    if !valid_name(name) {
        return Err("Invalid theme name".into());
    }
    let mut geometry = Geometry {
        schema_version: 1,
        aperture: Insets::default(),
        apertures: None,
        controls: None,
    };
    let mut archive = match &source {
        Source::Archive(path) => Some(Archive::open(path, &mut geometry)?),
        _ => None,
    };
    geometry.check()?;
    if let Some(settings) = apertures {
        geometry.apertures = Some(LEVELS.into_iter().map(String::from).zip(settings).collect());
        geometry.check()?;
    }
    fs::create_dir_all(root).map_err(err)?;
    if root.is_symlink() {
        return Err("Theme directory is a link".into());
    }
    let staging = tempfile::Builder::new()
        .prefix(".install-")
        .tempdir_in(root)
        .map_err(err)?;
    let id = make_id()?;
    let mut meta = serde_json::to_value(&geometry).map_err(err)?;
    meta["id"] = json!(format!("pixel:{id}"));
    meta["name"] = json!(name.trim());
    let mut total = 0;
    let mut frames = None;
    for (i, slot) in SLOTS.iter().enumerate() {
        let limit = (TOTAL - total).min(if i == 9 { 80 * MIB } else { 20 * MIB });
        let bytes = match (&mut archive, &source) {
            (Some(zip), _) => zip.data(i, limit)?,
            (_, Source::Files(paths)) => read(regular(&paths[i])?, limit)?,
            _ => unreachable!(),
        };
        total += bytes.len();
        let format = if i == 9
            && (bytes.get(4..8) == Some(b"ftyp") || bytes.starts_with(b"\x1a\x45\xdf\xa3"))
        {
            let format = if bytes.starts_with(b"\x1a\x45\xdf\xa3") {
                "webm"
            } else {
                "mp4"
            };
            meta["media"][slot] = json!({"format":format,"animated":true});
            format
        } else {
            if bytes.len() > 20 * MIB {
                return Err("Image exceeds 20 MiB".into());
            }
            let (format, animated, width, height) = image_info(&bytes)?;
            if i != 9 && *frames.get_or_insert((width, height)) != (width, height) {
                return Err("All nine terminal frames must have the same dimensions".into());
            }
            meta["media"][slot] =
                json!({"format":format,"animated":animated,"width":width,"height":height});
            format
        };
        let target = staging.path().join(format!("{slot}.{format}"));
        fs::write(&target, &bytes).map_err(err)?;
        drop(bytes);
        if matches!(format, "mp4" | "webm") {
            crate::video::validate(&target)?;
        }
    }
    let (w, h) = frames.ok_or("Missing theme artwork")?;
    meta["width"] = json!(w);
    meta["height"] = json!(h);
    fs::write(
        staging.path().join("manifest.json"),
        serde_json::to_vec(&meta).map_err(err)?,
    )
    .map_err(err)?;
    let dest = root.join(id);
    if dest.try_exists().map_err(err)? {
        return Err("Duplicate theme ID".into());
    }
    fs::rename(staging.path(), &dest).map_err(err)?;
    Pack::read(&dest, false)
}

// Use the same ten-slot validation as custom packs, but keep official IDs stable.
pub(crate) fn stage_builtin(root: &Path, id: &str, archive: PathBuf) -> Result<()> {
    let preset = crate::catalog::canvases()
        .iter()
        .find(|v| v.id == id)
        .ok_or("Unknown live theme")?;
    let key = id
        .strip_prefix("pixel:")
        .filter(|s| valid_id(s))
        .ok_or("Invalid theme ID")?;
    let tmp = tempfile::tempdir_in(root).map_err(err)?;
    let pack = save(tmp.path(), &preset.name, Source::Archive(archive), None)?;
    let folder = pack.paths[0].parent().ok_or("Missing artwork")?;
    let mut meta: Value =
        serde_json::from_slice(&read(regular(&folder.join("manifest.json"))?, 32768)?)
            .map_err(err)?;
    meta["id"] = json!(id);
    meta["apertures"] = preset.apertures.clone();
    let target = root.join("live").join(key);
    fs::create_dir_all(&target).map_err(err)?;
    for file in &pack.paths[..9] {
        fs::rename(file, target.join(file.file_name().unwrap())).map_err(err)?;
    }
    let bg = crate::catalog::path(root, id, false);
    fs::create_dir_all(bg.parent().unwrap()).map_err(err)?;
    fs::rename(&pack.paths[9], bg).map_err(err)?;
    fs::write(
        target.join("manifest.json"),
        serde_json::to_vec(&meta).map_err(err)?,
    )
    .map_err(err)?;
    Pack::read(&target, true).map(|_| ())
}
pub(crate) fn refresh_builtin(id: &str) -> Result<()> {
    let root = crate::catalog::live_root(id).ok_or("Missing theme")?;
    let dir = root
        .join("live")
        .join(id.strip_prefix("pixel:").ok_or("Invalid theme")?);
    let pack = Pack::read(&dir, true)?;
    let mut packs = PACKS.write().map_err(err)?;
    if let Some(current) = packs.iter_mut().find(|p| p.id == id) {
        if !current.bundled {
            return Err("Theme ID already in use".into());
        }
        *current = Arc::new(pack);
    } else {
        packs.push(Arc::new(pack));
    }
    Ok(())
}

pub(super) fn install(
    name: &str,
    source: Source,
    settings: Option<[Insets; 3]>,
) -> Result<Arc<Pack>> {
    static INSTALL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _exclusive = INSTALL.lock().map_err(err)?;
    if PACKS.read().map_err(err)?.len() >= 100 {
        return Err("Maximum of 100 themes reached".into());
    }
    let pack = Arc::new(save(
        &user_root().ok_or("Unavailable theme directory")?,
        name,
        source,
        settings,
    )?);
    PACKS.write().map_err(err)?.push(pack.clone());
    Ok(pack)
}

pub(crate) fn install_archive(
    path: &Path,
    name: &str,
    values: Option<&Value>,
) -> Result<Arc<Pack>> {
    let settings = values
        .map(|data| {
            let levels: Levels<Insets> = serde_json::from_value(data.clone()).map_err(err)?;
            if levels.len() != LEVELS.len()
                || !LEVELS
                    .iter()
                    .all(|key| levels.get(*key).is_some_and(|v| v.valid()))
            {
                return Err("Invalid theme apertures".to_owned());
            }
            Ok(LEVELS.map(|key| levels[key]))
        })
        .transpose()?;
    install(name, Source::Archive(path.to_owned()), settings)
}

pub fn poster(path: &Path) -> Option<eframe::egui::ColorImage> {
    if crate::video::supported_path(path) {
        regular(path).ok()?;
        let mut video = crate::video::Reader::open(path).ok()?;
        let (_, _, frame) = video.next()?;
        let [w, h] = frame.size;
        let scale = (w as f32 / 288.).max(h as f32 / 192.).max(1.);
        let shape = [
            (w as f32 / scale).round().max(1.) as usize,
            (h as f32 / scale).round().max(1.) as usize,
        ];
        let pixels = (0..shape[0] * shape[1])
            .map(|i| frame[((i % shape[0]) * w / shape[0], (i / shape[0]) * h / shape[1])])
            .collect();
        return Some(eframe::egui::ColorImage::new(shape, pixels));
    }
    let raw = read(regular(path).ok()?, 20 * MIB).ok()?;
    let reader = image::ImageReader::new(Cursor::new(&raw))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * MIB as u64);
    let mut reader = reader;
    reader.limits(limits);
    let thumb = reader.decode().ok()?.thumbnail(288, 192).into_rgba8();
    Some(eframe::egui::ColorImage::from_rgba_unmultiplied(
        [thumb.width() as usize, thumb.height() as usize],
        thumb.as_raw(),
    ))
}

#[cfg(feature = "visual-tests")]
pub(crate) fn movie_fixture(dir: &Path, path: &Path) -> Result<String> {
    let frame = dir.join("motion-frame.webp");
    fs::write(&frame, include_bytes!("../../assets/gallery/sakura.webp")).map_err(err)?;
    let files = std::array::from_fn(|i| {
        if i == 9 {
            path.to_owned()
        } else {
            frame.clone()
        }
    });
    let pack = save(
        &dir.join("movie-pack"),
        "Test motion",
        Source::Files(Box::new(files)),
        None,
    )?;
    let id = pack.id.clone();
    PACKS.write().map_err(err)?.push(Arc::new(pack));
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn sample(width: u32) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(width, 200, image::Rgba([21, 20, 70, 255]))
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        buf.into_inner()
    }
    fn setup(path: &Path, layout: &str, n: usize, duplicate: bool) {
        let mut writer = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let png = sample(320);
        writer.start_file("theme/layout.json", options).unwrap();
        writer.write_all(layout.as_bytes()).unwrap();
        for slot in SLOTS.iter().take(n) {
            writer
                .start_file(format!("theme/{slot}.png"), options)
                .unwrap();
            writer.write_all(&png).unwrap();
        }
        if duplicate {
            writer
                .start_file("nested/Minimal_Idle.PNG", options)
                .unwrap();
            writer.write_all(&png).unwrap();
        }
        writer.finish().unwrap();
    }
    #[test]
    fn layout_identity_and_limits() {
        for _ in 0..5 {
            assert!(valid_id(&make_id().unwrap()));
        }
        assert!(!valid_id("../bad"));
        assert!(!valid_name("bad\nname"));
        assert!(valid_name("Дом · 你好"));
        assert!(Insets::default().valid());
        assert!(
            !Insets {
                left: 30.,
                right: 26.,
                ..Default::default()
            }
            .valid()
        );
        assert!(
            !Plaque {
                left: 85.,
                width: 20.,
                ..Default::default()
            }
            .valid()
        );
        assert_eq!(slot(Path::new("path/DETAILED_WORKING.APNG")), Some(4));
        assert!(bounded("abcdef".as_bytes(), 5, 40).is_err());
        assert!(bounded("abcdef".as_bytes(), 8, 40).is_err());
        assert!(bounded("abcdef".as_bytes(), 6, 5).is_err());
        assert!(image_info(&sample(318)).is_err());
    }
    #[test]
    fn gif_metadata_counts_descriptors_and_ignores_markers_in_subblocks() {
        let mut data = b"GIF89a\x01\0\x01\0\0\0\0".to_vec();
        let frame = b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0";
        data.extend_from_slice(b"\x21\xfe\x02\x2c\x3b\0");
        data.extend_from_slice(frame);
        assert_eq!(animated_gif(&data), None);
        data.push(0x3b);
        assert_eq!(animated_gif(&data), Some(false));
        data.pop();
        data.extend_from_slice(frame);
        data.push(0x3b);
        assert_eq!(animated_gif(&data), Some(true));
    }

    #[test]
    fn archive_or_ten_files_reopen_and_fail_atomically() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("store");
        let path = temp.path().join("箱.zip");
        let install = || save(&root, "Steel", Source::Archive(path.clone()), None);
        let valid = r#"{"schemaVersion":1}"#;
        for (layout, n, dup) in [
            (valid, 9, false),
            (valid, 10, true),
            (
                r#"{"schemaVersion":1,"aperture":{"left":1,"right":3,"top":3,"bottom":5}}"#,
                10,
                false,
            ),
            (r#"{"schemaVersion":2}"#, 10, false),
        ] {
            setup(&path, layout, n, dup);
            assert!(install().is_err());
            assert!(!root.exists() || fs::read_dir(&root).unwrap().next().is_none());
        }
        setup(&path, valid, 10, false);
        let pack = install().unwrap();
        assert_eq!(pack.name, "Steel");
        assert_eq!(pack.summary["apertures"]["minimal"]["left"], 8.0);
        assert_eq!(pack.summary["media"]["minimal_idle"]["format"], "png");
        assert!(pack.summary.get("paths").is_none());
        assert_eq!(pack.levels[1].surface, [0.08, 0.17, 0.92, 0.87]);
        let files: [PathBuf; 10] = pack.paths.try_into().unwrap();
        assert!(poster(&files[8]).is_some());
        let customized = Insets {
            left: 14.,
            ..Default::default()
        };
        let second = save(
            &root,
            "All files",
            Source::Files(Box::new(files.clone())),
            Some([customized; 3]),
        )
        .unwrap();
        assert_eq!(second.levels[2].surface[0], 0.14);
        assert_ne!(pack.id, second.id);
        let corrupt = temp.path().join("corrupt.png");
        let mut bad = files.clone();
        bad[8] = corrupt.clone();
        fs::write(&corrupt, sample(326)).unwrap();
        assert!(save(&root, "Mixed", Source::Files(Box::new(bad.clone())), None).is_err());
        fs::write(&corrupt, b"invalid").unwrap();
        assert!(save(&root, "Bad", Source::Files(Box::new(bad)), None).is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        assert!(Pack::read(files[8].parent().unwrap(), false).is_ok());
    }
    #[test]
    #[ignore = "reads the six original theme ZIPs"]
    fn original_live_themes() {
        let assets = PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap());
        let presets = assets.join("live-terminal-presets");
        let catalog: Value =
            serde_json::from_slice(&fs::read(presets.join("catalog.json")).unwrap()).unwrap();
        let expected: Value =
            serde_json::from_str(include_str!("../../assets/canvas-catalog.json")).unwrap();
        assert_eq!(catalog, expected);
        let tmp = tempfile::tempdir().unwrap();
        let dest = std::env::var_os("CANVASTTY_BUILD_LIVE").map(PathBuf::from);
        if let Some(out) = &dest {
            fs::create_dir(out).unwrap();
        }
        for entry in catalog["presets"].as_array().unwrap() {
            let id = entry["id"]
                .as_str()
                .unwrap()
                .strip_prefix("pixel:")
                .unwrap();
            assert!(valid_id(id));
            let archive = presets.join(entry["archive"].as_str().unwrap());
            let p = save(
                tmp.path(),
                entry["name"].as_str().unwrap(),
                Source::Archive(archive),
                None,
            )
            .unwrap();
            let folder = p.paths[0].parent().unwrap();
            let mut meta: Value =
                serde_json::from_slice(&fs::read(folder.join("manifest.json")).unwrap()).unwrap();
            for (i, level) in LEVELS.iter().enumerate() {
                let left = entry["apertures"][level]["left"].as_f64().unwrap() as f32;
                assert!((p.levels[i].surface[0] * 100. - left).abs() < 0.001);
            }
            if let Some(out) = &dest {
                // Background media is already in themes/canvas. Ship it only once.
                let target = out.join(id);
                fs::create_dir(&target).unwrap();
                for file in p.paths.iter().take(9) {
                    fs::copy(file, target.join(file.file_name().unwrap())).unwrap();
                }
                meta["id"] = entry["id"].clone();
                meta["apertures"] = entry["apertures"].clone();
                fs::write(
                    target.join("manifest.json"),
                    serde_json::to_vec(&meta).unwrap(),
                )
                .unwrap();
                let installed = Pack::read(&target, true).unwrap();
                assert!(installed.bundled && installed.paths.len() == 9);
            }
        }
    }
}
