use super::*;
use image::{DynamicImage, ImageFormat, ImageReader};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Cursor;

const MAX_PACKAGE: u64 = 512 * 1024 * 1024;
const MAX_FOLDERS: usize = 50;
const QUOTA: &str = "materialFailureQuota";
const LARGE: &str = "handoffBlockTooLong";
type Size = (u32, u32);
type Region = [u32; 4];

#[derive(Clone, Copy)]
enum Operation {
    Copy,
    Mark(Region),
    Crop(Region),
}

struct Output {
    name: String,
    snapshot: Snapshot,
    hash: [u8; 32],
    operation: Operation,
}

pub(super) struct Detail {
    pub file: String,
    pub size: Option<Size>,
    pub marked: Option<String>,
    pub crop: Option<String>,
    pub excerpt: Option<String>,
}

pub(super) struct Plan {
    pub request: Request,
    pub full: String,
    pub message: String,
    pub images: Vec<String>,
    files: Vec<Output>,
}

fn checked<T>(value: std::io::Result<T>) -> Outcome<T> {
    value.map_err(|_| UNAVAILABLE.to_owned())
}

fn read_snapshot(dir: &Path, snapshot: &Snapshot) -> Outcome<(Vec<u8>, [u8; 32])> {
    if !valid_id(&snapshot.id) || snapshot.size > MAX_VERSION {
        return Err(UNAVAILABLE.into());
    }
    let file = material_text::regular(&dir.join(&snapshot.id)).map_err(|_| UNAVAILABLE)?;
    if !material_text::identity(&file).map_err(|_| UNAVAILABLE)?.1
        || checked(file.metadata())?.len() != snapshot.size
    {
        return Err(UNAVAILABLE.into());
    }
    let bytes = material_text::read(file, snapshot.size as usize).map_err(|_| UNAVAILABLE)?;
    let hash = Sha256::digest(&bytes).into();
    if bytes.len() as u64 != snapshot.size || snapshot.hash.is_some_and(|expected| expected != hash)
    {
        return Err(UNAVAILABLE.into());
    }
    Ok((bytes, hash))
}

fn stem(name: &str) -> String {
    let source = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let mut result = String::new();
    for c in source.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_') {
            result.push(c);
        } else if !result.is_empty() && !result.ends_with('-') {
            result.push('-')
        }
        if result.len() == 48 {
            break;
        }
    }
    if result.is_empty() {
        "material".into()
    } else {
        result.trim_end_matches('-').into()
    }
}

fn extension(name: &str) -> String {
    let p = Path::new(name);
    if kind(p) == Kind::File {
        return ".bin".into();
    }
    p.extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{}", s.to_ascii_lowercase()))
        .unwrap_or_default()
}

fn clamp(x: i64, y: i64, width: u32, height: u32, size: Size) -> Region {
    let bound = |pos: i64, len: u32, limit: u32| {
        let from = pos.clamp(0, i64::from(limit) - 1);
        let len = (i64::from(len) + pos.min(0)).clamp(1, i64::from(limit) - from);
        (from as u32, len as u32)
    };
    let (x, width) = bound(x, width, size.0);
    let (y, height) = bound(y, height, size.1);
    [x, y, width, height]
}

pub(super) fn pixels(anchor: &Anchor, size: Size) -> Region {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    match *anchor {
        Anchor::Point { x, y } => {
            let side = (w.min(h) * 0.18).round().max(8.);
            clamp(
                (x * w - side / 2. + 0.5).floor() as i64,
                (y * h - side / 2. + 0.5).floor() as i64,
                side as u32,
                side as u32,
                size,
            )
        }
        Anchor::Region {
            x,
            y,
            width,
            height,
        } => clamp(
            (x * w).round() as i64,
            (y * h).round() as i64,
            (width * w).round() as u32,
            (height * h).round() as u32,
            size,
        ),
        _ => [0, 0, size.0, size.1],
    }
}

fn crop([x, y, w, h]: Region, size: Size) -> Region {
    let pad = |v: u32| (f64::from(v) * 0.15).round().max(16.) as u32;
    let (dx, dy) = (pad(w), pad(h));
    clamp(
        i64::from(x) - i64::from(dx),
        i64::from(y) - i64::from(dy),
        w + 2 * dx,
        h + 2 * dy,
        size,
    )
}

fn render(bytes: &[u8], op: Operation) -> Outcome<Vec<u8>> {
    let image = image::load_from_memory(bytes).map_err(|_| UNAVAILABLE)?;
    let image = match op {
        Operation::Copy => return Err(UNAVAILABLE.into()),
        Operation::Crop([x, y, w, h]) => image.crop_imm(x, y, w, h),
        Operation::Mark([x, y, w, h]) => {
            let mut bitmap = image.into_rgba8();
            let side = (f64::from(bitmap.width().min(bitmap.height())) / 180.)
                .round()
                .max(2.) as u32;
            for j in y.saturating_sub(side)..(y + h + side).min(bitmap.height()) {
                for i in x.saturating_sub(side)..(x + w + side).min(bitmap.width()) {
                    if !(x..x + w).contains(&i) || !(y..y + h).contains(&j) {
                        bitmap.put_pixel(i, j, image::Rgba([240, 42, 240, 255]));
                    }
                }
            }
            DynamicImage::ImageRgba8(bitmap)
        }
    };
    let mut output = Cursor::new(Vec::new());
    image
        .write_to(&mut output, ImageFormat::Png)
        .map_err(|_| UNAVAILABLE)?;
    Ok(output.into_inner())
}

fn natural(bytes: &[u8]) -> Option<(ImageFormat, Size)> {
    let img = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let format = img.format()?;
    let (w, h) = img.into_dimensions().ok()?;
    (w > 0 && h > 0).then_some((format, (w, h)))
}

impl Plan {
    pub fn filenames(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|f| f.name.as_str())
    }

    pub fn prepare(request: Request) -> Outcome<Self> {
        if request.items.is_empty()
            || request.items.len() > MAX_REMARKS
            || request.note.encode_utf16().count() > 4000
        {
            return Err(LARGE.into());
        }
        let root = request
            .directory
            .parent()
            .and_then(Path::parent)
            .ok_or(UNAVAILABLE)?;
        let metadata = checked(fs::symlink_metadata(root))?;
        if !metadata.is_dir()
            || metadata.is_symlink()
            || request.directory.try_exists().map_err(|_| UNAVAILABLE)?
        {
            return Err(UNAVAILABLE.into());
        }
        let mut files = Vec::new();
        let mut copies = BTreeMap::<String, (String, [u8; 32])>::new();
        let mut images = Vec::new();
        let mut estimated = 0;
        let mut inspect = |target: &Subject, prefix: &str, reference: bool| -> Outcome<Detail> {
            let version = &target.version;
            let (bytes, hash) = read_snapshot(root, version)?;
            let base = format!("{prefix}-{}-v{}", stem(&version.name), version.number);
            let mut add = |name: String, operation: Operation| -> Outcome<String> {
                estimated += version.size;
                if estimated > MAX_PACKAGE {
                    return Err(LARGE.into());
                }
                files.push(Output {
                    name: name.clone(),
                    snapshot: version.clone(),
                    hash,
                    operation,
                });
                Ok(name)
            };
            let file = if let Some((file, previous)) = copies.get(&version.id) {
                if *previous != hash {
                    return Err(UNAVAILABLE.into());
                }
                file.clone()
            } else {
                let name = add(
                    format!("{base}{}", extension(&version.name)),
                    Operation::Copy,
                )?;
                copies.insert(version.id.clone(), (name.clone(), hash));
                name
            };
            let mut detail = Detail {
                file,
                size: None,
                marked: None,
                crop: None,
                excerpt: None,
            };
            match kind(Path::new(&version.name)) {
                Kind::Image => {
                    if let Some((format, size)) = natural(&bytes) {
                        detail.size = Some(size);
                        if matches!(format, ImageFormat::Png | ImageFormat::Jpeg)
                            && u64::from(size.0) * u64::from(size.1) <= 40_000_000
                            && matches!(target.anchor, Anchor::Point { .. } | Anchor::Region { .. })
                        {
                            let area = pixels(&target.anchor, size);
                            if !reference {
                                detail.marked =
                                    Some(add(format!("{base}-marked.png"), Operation::Mark(area))?)
                            }
                            detail.crop = Some(add(
                                format!("{base}-crop.png"),
                                Operation::Crop(crop(area, size)),
                            )?);
                        }
                    }
                    if reference {
                        images.push(detail.crop.as_ref().unwrap_or(&detail.file).clone());
                    } else {
                        images.push(detail.marked.as_ref().unwrap_or(&detail.file).clone());
                        images.extend(detail.crop.iter().cloned());
                    }
                }
                Kind::Text if bytes.len() <= material_text::LIMIT => {
                    if let Anchor::Lines { start, end } = target.anchor
                        && let Ok(text) = std::str::from_utf8(&bytes)
                        && !text.contains('\0')
                    {
                        let body = text
                            .trim_start_matches('\u{feff}')
                            .replace("\r\n", "\n")
                            .replace('\r', "\n");
                        detail.excerpt = text::excerpt(&body, start, end, request.lang);
                    }
                }
                _ => {}
            }
            Ok(detail)
        };
        let mut details = Vec::new();
        for item in &request.items {
            let subject = inspect(&item.subject, &item.number.to_string(), false)?;
            let reference = item
                .reference
                .as_ref()
                .map(|r| inspect(r, &format!("{}-ref", item.number), true))
                .transpose()?;
            details.push((subject, reference));
        }
        images.truncate(MAX_IMAGES);
        let (full, message) = text::compose(&request, &details, &images);
        if message.encode_utf16().count() > MAX_TEXT {
            return Err(LARGE.into());
        }
        Ok(Self {
            request,
            files,
            images,
            full,
            message,
        })
    }

    pub fn write(&self, protected: &BTreeSet<String>) -> Outcome<()> {
        let folder = &self.request.directory;
        let root = folder.parent().ok_or(UNAVAILABLE)?;
        let versions = root.parent().ok_or(UNAVAILABLE)?;
        let name = folder
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| valid_id(s))
            .ok_or(UNAVAILABLE)?;
        if !checked(fs::symlink_metadata(versions))?.is_dir() || checked(folder.try_exists())? {
            return Err(UNAVAILABLE.into());
        }
        checked(crate::profile::private::private_dir(root))?;
        let mut builder = tempfile::Builder::new();
        builder.prefix(".preparing-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let temp = checked(builder.tempdir_in(root))?;
        let mut total = 0;
        let mut index = BTreeMap::new();
        let mut put = |key: &str, bytes: &[u8]| -> Outcome<()> {
            total += bytes.len() as u64;
            if total > MAX_PACKAGE {
                return Err(LARGE.into());
            }
            let mut open = fs::OpenOptions::new();
            open.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                open.mode(0o600);
            }
            let mut file = checked(open.open(temp.path().join(key)))?;
            checked(file.write_all(bytes))?;
            checked(file.sync_all())?;
            index.insert(key.to_owned(), hex::encode(Sha256::digest(bytes)));
            Ok(())
        };
        for output in &self.files {
            let (bytes, hash) = read_snapshot(versions, &output.snapshot)?;
            if hash != output.hash {
                return Err(UNAVAILABLE.into());
            }
            match output.operation {
                Operation::Copy => put(&output.name, &bytes)?,
                op => put(&output.name, &render(&bytes, op)?)?,
            }
        }
        put("handoff.md", format!("{}\n", self.full).as_bytes())?;
        let receipt =
            serde_json::to_vec(&json!({"package":name,"files":index})).map_err(|_| UNAVAILABLE)?;
        checked(fs::write(temp.path().join(".canvastty.json"), &receipt))?;
        prune(root, protected, total + receipt.len() as u64)?;
        if checked(folder.try_exists())? {
            return Err("handoffBlockAlreadySent".into());
        }
        checked(fs::rename(temp.path(), folder))
    }
}

fn untouched(dir: &Path, entries: &BTreeMap<String, u64>) -> bool {
    let Some(receipt) = material_text::regular(&dir.join(".canvastty.json"))
        .and_then(|f| material_text::read(f, 64 * 1024))
        .ok()
        .and_then(|data| serde_json::from_slice::<Value>(&data).ok())
    else {
        return false;
    };
    let Some(files) = receipt["files"].as_object() else {
        return false;
    };
    if receipt["package"].as_str() != dir.file_name().and_then(|s| s.to_str())
        || files.len() != entries.len()
        || !files.contains_key("handoff.md")
    {
        return false;
    }
    // A user or agent may have edited a copy without changing its length.
    entries.iter().all(|(key, len)| {
        let Some(expected) = files.get(key).and_then(Value::as_str) else {
            return false;
        };
        let Ok(file) = material_text::regular(&dir.join(key)) else {
            return false;
        };
        if *len > MAX_PACKAGE || !material_text::identity(&file).is_ok_and(|(_, single)| single) {
            return false;
        }
        let mut digest = Sha256::new();
        std::io::copy(&mut file.take(*len + 1), &mut digest).is_ok_and(|n| n == *len)
            && hex::encode(digest.finalize()) == expected
    })
}

// Pruning is restricted to packages we created. Never recurse into another directory.
fn prune(root: &Path, protected: &BTreeSet<String>, new_size: u64) -> Outcome<()> {
    let mut dirs = Vec::new();
    let mut used = new_size;
    for file in checked(fs::read_dir(root))? {
        let file = checked(file)?;
        let name = file.file_name().to_string_lossy().into_owned();
        if !valid_id(&name) || !checked(file.file_type())?.is_dir() {
            continue;
        }
        let dir = file.path();
        let mut entries = BTreeMap::new();
        let mut size = 0u64;
        let mut owned = !protected.contains(&name);
        for entry in checked(fs::read_dir(&dir))? {
            let entry = checked(entry)?;
            if !checked(entry.file_type())?.is_file() {
                owned = false;
                continue;
            }
            let len = checked(entry.metadata())?.len();
            size = size.saturating_add(len);
            if entry.file_name() != ".canvastty.json" {
                entries.insert(entry.file_name().to_string_lossy().into_owned(), len);
            }
        }
        used = used.saturating_add(size);
        dirs.push((
            checked(checked(file.metadata())?.modified())?,
            dir,
            size,
            owned,
            entries,
        ));
    }
    if dirs.len() < MAX_FOLDERS && used <= MAX_STORAGE {
        return Ok(());
    }
    dirs.sort_by_key(|d| d.0);
    let mut count = dirs.len();
    let mut remove = Vec::new();
    for (_, dir, size, owned, files) in dirs {
        if !owned || !untouched(&dir, &files) {
            continue;
        }
        count -= 1;
        used -= size;
        remove.push((dir, files));
        if count < MAX_FOLDERS && used <= MAX_STORAGE {
            break;
        }
    }
    if count >= MAX_FOLDERS || used > MAX_STORAGE {
        return Err(QUOTA.into());
    }
    for (dir, files) in remove {
        for name in files.keys() {
            checked(fs::remove_file(dir.join(name)))?;
        }
        checked(fs::remove_file(dir.join(".canvastty.json")))?;
        checked(fs::remove_dir(&dir))?;
    }
    Ok(())
}
