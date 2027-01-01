//! A library grant is independent of the file explorer. Only playable resources
//! and playlist documents are exposed to the plugin, never absolute paths.
use super::{
    Grant, Roots,
    api::{media, permitted},
};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
type Result<T> = std::result::Result<T, &'static str>;
const SIZE: usize = 4 * 1024 * 1024;
const BAD: &str = "Invalid playlist or library request";
const UNAVAILABLE: &str = "Music library access is unavailable";
const TOO_BIG: &str = "Playlist file exceeds 4 MB";
const UNSAFE: &str = "The library Playlists entry is not a safe directory";

pub(super) fn audio(path: &Path) -> Option<&'static str> {
    let (kind, mime) = media(path);
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("webm"))
    {
        Some("audio/webm")
    } else {
        (kind == "audio").then_some(mime)
    }
}
fn playlist(relative: &str) -> bool {
    match Path::new(relative)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "json" => relative.starts_with("Playlists/"),
        "pls" | "m3u" | "m3u8" => true,
        _ => false,
    }
}
fn info(id: &str, name: &str, size: u64) -> Value {
    json!({"id":id,"name":name,"relativePath":id,"size":size})
}
impl Grant {
    fn scan(&self, tracks: bool, guest: Option<&dyn Fn() -> bool>) -> Result<Value> {
        let mut dirs = vec![String::new()];
        let mut rows = Vec::new();
        let limit = match (guest.is_some(), tracks) {
            (true, true) => 1024,
            (true, false) => 128,
            (false, true) => 20_000,
            (false, false) => 2_000,
        };
        let mut visited = 0;
        'walk: while let Some(relative) = dirs.pop() {
            if guest.is_some_and(|live| !live()) {
                return Err(UNAVAILABLE);
            }
            let path = self.resolve(&relative)?;
            for entry in fs::read_dir(path).map_err(|_| UNAVAILABLE)? {
                if let Some(live) = guest {
                    visited += 1;
                    if visited > 4096 {
                        break 'walk;
                    }
                    if !live() {
                        return Err(UNAVAILABLE);
                    }
                }
                let entry = entry.map_err(|_| UNAVAILABLE)?;
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if !permitted(&name)
                    || guest.is_some() && (name.starts_with('.') || name.len() > 240)
                {
                    continue;
                }
                let id = if relative.is_empty() {
                    name.clone()
                } else {
                    format!("{relative}/{name}")
                };
                if guest.is_some() && (id.len() > 1024 || id.split('/').count() > 8) {
                    continue;
                }
                let Ok(ty) = entry.file_type() else { continue };
                if ty.is_dir() {
                    if id.len() <= 4096 && self.resolve(&id).is_ok() {
                        dirs.push(id)
                    }
                    continue;
                }
                if !ty.is_file() {
                    continue;
                }
                let path = Path::new(&name);
                let mime = audio(path);
                if if tracks {
                    mime.is_none()
                } else {
                    !playlist(&id)
                } {
                    continue;
                }
                let Ok(file) = self.open(&id) else { continue };
                let size = file.metadata().map_err(|_| UNAVAILABLE)?.len();
                let mut row = info(&id, &name, size);
                if tracks {
                    let origin = if cfg!(windows) {
                        "http://ctplugin.localhost"
                    } else {
                        "ctplugin://localhost"
                    };
                    let encoded = utf8_percent_encode(&id, NON_ALPHANUMERIC);
                    row["name"] = json!(path.file_stem().and_then(|v| v.to_str()));
                    row["mimeType"] = json!(mime);
                    row["streamUrl"] = json!(format!("{origin}/__media/{}/{encoded}", self.id));
                }
                rows.push(row);
                if rows.len() >= limit {
                    break 'walk;
                }
            }
        }
        rows.sort_by_cached_key(|v| {
            v["relativePath"]
                .as_str()
                .unwrap_or_default()
                .to_lowercase()
        });
        Ok(Value::Array(rows))
    }
}
impl Roots {
    pub(in crate::plugins) fn duo_root_identity(&self, id: &str) -> Option<[u64; 2]> {
        let root = self.find(id).ok()?;
        let path = root.resolve("").ok()?;
        if !path.is_dir() || path.parent().is_none() {
            return None;
        }
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            };
            options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
        }
        let file = options.open(&path).ok()?;
        if root.resolve("").ok()? != path || !file.metadata().ok()?.is_dir() {
            return None;
        }
        Some(crate::material_text::identity(&file).ok()?.0)
    }
    pub(in crate::plugins) fn duo_audio(&self, id: &str, relative: &str) -> bool {
        let Some(grant) = self.find(id).ok() else {
            return false;
        };
        audio(Path::new(relative)).is_some() && grant.open(relative).is_ok()
    }
    pub(in crate::plugins) fn guest_library_request(
        &self,
        method: &str,
        id: &str,
        args: &Value,
        live: &dyn Fn() -> bool,
    ) -> Result<Value> {
        if !live() {
            return Err(UNAVAILABLE);
        }
        self.checked_library_request(method, id, args, Some(live))
    }
    pub(in crate::plugins) fn library_request(
        &self,
        method: &str,
        id: &str,
        args: &Value,
    ) -> Result<Value> {
        self.checked_library_request(method, id, args, None)
    }
    fn checked_library_request(
        &self,
        method: &str,
        id: &str,
        args: &Value,
        guest: Option<&dyn Fn() -> bool>,
    ) -> Result<Value> {
        let grant = self.find(id)?;
        let result = match method {
            "media.scanLibrary" => grant.scan(true, guest)?,
            "playlists.list" => grant.scan(false, guest)?,
            "playlists.read" => {
                let path = args["playlistId"]
                    .as_str()
                    .filter(|s| playlist(s))
                    .ok_or(BAD)?;
                let mut bytes = Vec::new();
                grant
                    .open(path)?
                    .take(SIZE as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| UNAVAILABLE)?;
                if bytes.len() > SIZE {
                    return Err(TOO_BIG);
                }
                json!(String::from_utf8_lossy(&bytes))
            }
            "playlists.write" => {
                let name = args["name"]
                    .as_str()
                    .filter(|s| permitted(s) && s.encode_utf16().count() <= 180)
                    .ok_or(BAD)?;
                let relative = format!("Playlists/{name}");
                if !playlist(&relative) {
                    return Err(BAD);
                }
                let content = args["content"].as_str().ok_or(BAD)?;
                if content.len() > SIZE {
                    return Err(TOO_BIG);
                }
                let dest = grant.resolve("")?.join("Playlists");
                if !dest.try_exists().map_err(|_| UNSAFE)? {
                    fs::create_dir(&dest).map_err(|_| UNSAFE)?;
                }
                let safe = grant.resolve("Playlists").map_err(|_| UNSAFE)?;
                if !safe.is_dir() {
                    return Err(UNSAFE);
                }
                let mut file = tempfile::NamedTempFile::new_in(&safe).map_err(|_| UNSAFE)?;
                file.write_all(content.as_bytes())
                    .map_err(|_| UNAVAILABLE)?;
                if grant.resolve("Playlists")? != safe {
                    return Err(UNSAFE);
                }
                // Keep revocation and the atomic replacement serialized.
                let grants = self.items.lock().map_err(|_| UNAVAILABLE)?;
                if !grants.iter().any(|g| g.id == id && g.path == grant.path) {
                    return Err(UNAVAILABLE);
                }
                if let Some(live) = guest {
                    if !live() {
                        return Err(UNAVAILABLE);
                    }
                    file.persist_noclobber(safe.join(name))
                        .map_err(|_| UNAVAILABLE)?;
                } else {
                    file.persist(safe.join(name)).map_err(|_| UNAVAILABLE)?;
                }
                info(&relative, name, content.len() as u64)
            }
            _ => return Err(BAD),
        };
        self.find(id)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wry::http::Request;
    #[test]
    fn library_uses_opaque_scoped_streams_and_playlist_only_writes() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("A")).unwrap();
        fs::write(temp.path().join("A/Проба one.WAV"), [1, 2, 3, 4]).unwrap();
        fs::write(temp.path().join("data.json"), "{}").unwrap();
        fs::write(temp.path().join("old.m3u"), "").unwrap();
        let library = Roots::default();
        let grant = library.add(temp.path()).unwrap();
        let id = grant["id"].as_str().unwrap();
        let call = |m: &str, v: Value| library.library_request(m, id, &v);
        let tracks = call("media.scanLibrary", Value::Null).unwrap();
        assert_eq!(tracks.as_array().unwrap().len(), 1);
        assert_eq!(tracks[0]["name"], "Проба one");
        let url = tracks[0]["streamUrl"].as_str().unwrap();
        let request = || {
            Request::get(url)
                .header("Range", "bytes=1-2")
                .body(vec![])
                .unwrap()
        };
        assert_eq!(
            library.serve_media(request()).unwrap().body().as_ref(),
            [2, 3]
        );
        assert!(Roots::default().serve_media(request()).is_none());
        assert!(
            library
                .serve_media(
                    Request::get(format!("/__media/{id}/data.json"))
                        .body(vec![])
                        .unwrap()
                )
                .is_none()
        );
        let list = call("playlists.list", Value::Null).unwrap();
        assert_eq!(list.as_array().unwrap().len(), 1);
        assert_eq!(list[0]["name"], "old.m3u");
        let write = |name: &str| call("playlists.write", json!({"name":name,"content":"[]"}));
        for invalid in ["../out.m3u", "x.txt", "x\\y.pls", "x:foo.json", "y/z.m3u8"] {
            assert!(write(invalid).is_err())
        }
        let file = write("Тест.json").unwrap();
        let read = |name: &str| call("playlists.read", json!({"playlistId":name}));
        assert_eq!(read(file["id"].as_str().unwrap()).unwrap(), "[]");
        assert!(read("data.json").is_err());
        assert!(read("Playlists/../data.json").is_err());
        library.remove(id).unwrap();
        assert!(library.serve_media(request()).is_none());
        assert!(write("revoked.m3u").is_err());
    }
    #[cfg(unix)]
    #[test]
    fn rejects_symlink_in_place_of_playlists() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), dir.path().join("Playlists")).unwrap();
        let grants = Roots::default();
        let row = grants.add(dir.path()).unwrap();
        assert!(
            grants
                .library_request(
                    "playlists.write",
                    row["id"].as_str().unwrap(),
                    &json!({"name":"x.m3u","content":""})
                )
                .is_err()
        );
        assert!(!other.path().join("x.m3u").exists());
    }
}
