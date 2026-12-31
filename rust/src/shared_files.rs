//! Explicitly selected Duo roots. Reuse the local Files filters, limits, and sorting.
use super::*;
use crate::material_text;
use serde_json::{Value, json};

pub const DENIED: &str = "Папка или файл недоступны в этом сеансе";
fn permitted(part: &str) -> bool {
    !part.is_empty()
        && !part.starts_with('.')
        && safe_name(part)
        && !part.contains(['/', '\\', ':'])
        && !part.chars().any(char::is_control)
}
pub(crate) fn resolve(root: &Path, relative: &str) -> Option<PathBuf> {
    resolve_under(root, relative, permitted)
}
pub(crate) fn resolve_under(
    root: &Path,
    relative: &str,
    allow: fn(&str) -> bool,
) -> Option<PathBuf> {
    if relative.len() > 4096
        || !root.is_absolute()
        || fs::canonicalize(root).ok()?.as_path() != root
    {
        return None;
    }
    let mut path = root.to_owned();
    if !relative.is_empty() {
        for part in relative.split('/') {
            if !allow(part) {
                return None;
            }
            path.push(part);
            let meta = fs::symlink_metadata(&path).ok()?;
            if meta.is_symlink() {
                return None;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return None;
                }
            }
        }
    }
    let actual = fs::canonicalize(&path).ok()?;
    (actual == path && actual.starts_with(root)).then_some(actual)
}
pub(crate) fn verified(root: &Path, relative: &str) -> Result<(PathBuf, fs::File), &'static str> {
    let path = resolve(root, relative).ok_or(DENIED)?;
    let f = material_text::regular(&path).map_err(|_| DENIED)?;
    let (id, single) = material_text::identity(&f).map_err(|_| DENIED)?;
    // Verify the opened object still has the selected parent, including after a rename.
    if !single || !fs::canonicalize(&path).is_ok_and(|p| p == path && p.starts_with(root)) {
        return Err(DENIED);
    }
    let check = material_text::regular(&path).map_err(|_| DENIED)?;
    if material_text::identity(&check).map_err(|_| DENIED)? != (id, true) {
        return Err(DENIED);
    }
    drop(check);
    Ok((path, f))
}
fn contents(root: &Path, relative: &str) -> Result<Value, &'static str> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (path, f) = verified(root, relative)?;
    let size = f.metadata().map_err(|_| DENIED)?.len();
    let mime = crate::material::mime(&path);
    if mime.starts_with("audio/") || mime.starts_with("video/") {
        return Ok(json!({"kind":"media","size":size,"mediaType":mime}));
    }
    let image = mime.starts_with("image/");
    // A base64 result must still fit the 32 MiB resource envelope.
    const IMAGE_LIMIT: u64 = 24 * 1024 * 1024 - 4096;
    if image && size > IMAGE_LIMIT {
        return Ok(json!({"kind":"too-large","reason":"too-large","size":size}));
    }
    let limit = if image {
        IMAGE_LIMIT
    } else {
        MAX_PREVIEW as u64
    };
    let mut bytes = Vec::new();
    f.take(limit).read_to_end(&mut bytes).map_err(|_| DENIED)?;
    if bytes.len() as u64 != limit.min(size) {
        return Err(DENIED);
    }
    if matches!(mime, "image/svg+xml" | "image/avif") {
        return Ok(
            json!({"kind":"image","size":size,"mediaType":mime,"dataUrl":format!("data:{mime};base64,{}",STANDARD.encode(&bytes))}),
        );
    }
    if let Ok(
        kind @ (image::ImageFormat::Png
        | image::ImageFormat::Jpeg
        | image::ImageFormat::Gif
        | image::ImageFormat::WebP),
    ) = image::guess_format(&bytes)
    {
        if size > limit {
            return Ok(json!({"kind":"too-large","reason":"too-large","size":size}));
        }
        let mime = kind.to_mime_type();
        return Ok(
            json!({"kind":"image","size":size,"mediaType":mime,"dataUrl":format!("data:{mime};base64,{}",STANDARD.encode(bytes))}),
        );
    }
    let truncated = size > limit;
    let sample = &bytes[..bytes.len().min(64 * 1024)];
    if sample.contains(&0)
        || sample
            .iter()
            .filter(|&&b| b < 32 && !matches!(b, 9 | 10 | 13))
            .count()
            * 10
            > sample.len() * 3
    {
        return Ok(json!({"kind":"unsupported","reason":"binary"}));
    }
    if let Err(e) = std::str::from_utf8(&bytes)
        && truncated
        && e.error_len().is_none()
    {
        bytes.truncate(e.valid_up_to());
    }
    if let Ok(text) = String::from_utf8(bytes)
        && !text.contains('\0')
    {
        return Ok(json!({"kind":"text","content":text,"size":size,"truncated":truncated}));
    }
    Ok(json!({"kind":"unsupported","reason":"binary"}))
}
pub fn request(
    root: &Path,
    channel: &str,
    arg: &str,
    cancel: &AtomicBool,
) -> Result<Value, &'static str> {
    if cancel.load(Ordering::Acquire) {
        return Err(DENIED);
    }
    match channel {
        "files:list" => {
            let dir = resolve(root, arg).ok_or(DENIED)?;
            let entries = scan_directory(root, &dir).map_err(|_| DENIED)?;
            let mut rows = vec![];
            let mut budget = 0;
            for entry in entries {
                if cancel.load(Ordering::Acquire) {
                    return Err(DENIED);
                }
                let path = if arg.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{arg}/{}", entry.name)
                };
                if resolve(root, &path).is_none() {
                    continue;
                }
                let size = if entry.directory {
                    None
                } else {
                    fs::metadata(&entry.path).ok().map(|m| m.len())
                };
                let row = json!({"relativePath":path,"name":entry.name,"kind":if entry.directory{"directory"}else{"file"},"size":size});
                budget += serde_json::to_vec(&row).map_err(|_| DENIED)?.len() + 1;
                if budget > 900000 {
                    return Err("Слишком много файлов. Уточните поиск.");
                }
                rows.push(row);
            }
            Ok(Value::Array(rows))
        }
        "files:search" if arg.chars().count() <= 128 => {
            let base = resolve(root, "").ok_or(DENIED)?;
            let hits = search(&base, &base, arg, cancel);
            let truncated = hits.len() >= 500;
            let paths = hits
                .into_iter()
                .filter(|item| resolve(&base, &item.name).is_some())
                .map(|item| item.name)
                .collect::<Vec<_>>();
            let result = json!({"relativePaths":paths,"truncated":truncated});
            if serde_json::to_vec(&result).map_or(true, |v| v.len() > 900000) {
                return Err("Слишком много совпадений");
            }
            Ok(result)
        }
        "files:read" => contents(root, arg),
        _ => Err(DENIED),
    }
}
#[test]
fn selected_roots_allow_typed_and_bounded_reads_only() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let off = AtomicBool::new(false);
    fs::create_dir(root.join("тест")).unwrap();
    fs::write(root.join("тест/sample.txt"), "你好").unwrap();
    fs::write(root.join(".env"), "never").unwrap();
    fs::write(root.join("large.txt"), "а".repeat(MAX_PREVIEW)).unwrap();
    fs::write(root.join("binary.txt"), vec![1; 192 * 1024 + 1]).unwrap();
    let read = |channel, path| request(&root, channel, path, &off);
    assert_eq!(read("files:list", "").unwrap()[0]["kind"], "directory");
    assert_eq!(
        read("files:search", "sample").unwrap()["relativePaths"],
        json!(["тест/sample.txt"])
    );
    assert_eq!(
        read("files:read", "тест/sample.txt").unwrap()["content"],
        "你好"
    );
    let text = read("files:read", "large.txt").unwrap();
    assert_eq!(text["truncated"], true);
    assert_eq!(text["content"].as_str().unwrap().len(), MAX_PREVIEW);
    assert_eq!(
        read("files:read", "binary.txt").unwrap()["kind"],
        "unsupported"
    );
    for p in [
        ".env",
        ".git/HEAD",
        "../file",
        "тест/../.env",
        "/tmp/file",
        "a\\b",
        "C:\\root",
    ] {
        assert!(read("files:read", p).is_err());
    }
    assert!(read("files:write", "тест/sample.txt").is_err());
    #[cfg(unix)]
    {
        let other = tempfile::tempdir().unwrap();
        fs::write(other.path().join("outside"), "NO").unwrap();
        std::os::unix::fs::symlink(other.path(), root.join("linked")).unwrap();
        assert!(read("files:read", "linked/outside").is_err());
        fs::hard_link(other.path().join("outside"), root.join("copy")).unwrap();
        assert!(read("files:read", "copy").is_err());
    }
    off.store(true, Ordering::Release);
    assert!(read("files:list", "").is_err());
}
