//! Folder grants live with the plugin in the isolated workspace and are cleared on API revocation.
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Serialize, Deserialize, Clone)]
struct Grant {
    id: String,
    name: String,
    path: PathBuf,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(transparent)]
pub(super) struct Roots {
    items: Arc<Mutex<Vec<Grant>>>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    #[serde(skip)]
    drags: Arc<Mutex<std::collections::VecDeque<Drag>>>,
}
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
struct Drag {
    root: String,
    relative: String,
    token: String,
    at: std::time::Instant,
}
impl Roots {
    pub(super) fn empty(&self) -> bool {
        self.items.lock().is_ok_and(|g| g.is_empty())
    }
    pub(super) fn clear(&self) {
        if let Ok(mut grants) = self.items.lock() {
            grants.clear()
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Ok(mut drags) = self.drags.lock() {
            drags.clear()
        }
    }
}

#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[path = "plugin_media.rs"]
mod library;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod api {
    use super::*;
    use crate::{files, material_text, pairing};
    use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
    use serde_json::{Value, json};
    use std::{borrow::Cow, fs, io::Read, path::Path};
    use wry::http::{Request, Response};

    const DENIED: &str = "Folder or file is unavailable. Choose the folder again.";
    const BAD: &str = "Invalid file request";
    const TEXT: usize = 256 * 1024;
    const PAGE: usize = 200;
    type Result<T> = std::result::Result<T, &'static str>;
    pub(super) fn permitted(s: &str) -> bool {
        !s.is_empty()
            && !matches!(s, "." | "..")
            && !s.contains([':', '\\', '/'])
            && !s.chars().any(char::is_control)
            && files::safe_name(s)
    }
    pub(super) fn media(path: &Path) -> (&'static str, &'static str) {
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let mime = match ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "avif" => "image/avif",
            "bmp" => "image/bmp",
            "mp4" | "m4v" => "video/mp4",
            "mov" => "video/quicktime",
            "webm" => "video/webm",
            "ogv" => "video/ogg",
            "mp3" => "audio/mpeg",
            "wav" => "audio/wav",
            "ogg" | "oga" | "opus" => "audio/ogg",
            "flac" => "audio/flac",
            "m4a" => "audio/mp4",
            "aac" => "audio/aac",
            "txt" | "md" | "markdown" | "json" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx"
            | "py" | "rs" | "go" | "css" | "html" | "xml" | "yaml" | "yml" | "toml" | "ini"
            | "conf" | "sh" | "zsh" | "bash" | "ps1" | "csv" | "log" | "sql" | "c" | "cpp"
            | "h" | "java" | "rb" | "vue" | "svelte" => return ("text", "text/plain"),
            _ if path.file_name().and_then(|s| s.to_str()).is_some_and(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    ".gitignore" | "readme" | "dockerfile" | "makefile" | "license"
                )
            }) =>
            {
                return ("text", "text/plain");
            }
            _ => return ("file", "application/octet-stream"),
        };
        (mime.split_once('/').unwrap().0, mime)
    }
    impl Grant {
        fn public(&self) -> Value {
            json!({"id":self.id,"name":self.name})
        }
        pub(super) fn resolve(&self, relative: &str) -> Result<PathBuf> {
            files::shared::resolve_under(&self.path, relative, permitted).ok_or(DENIED)
        }
        pub(super) fn open(&self, relative: &str) -> Result<fs::File> {
            let path = self.resolve(relative)?;
            let file = material_text::regular(&path).map_err(|_| DENIED)?;
            if !material_text::identity(&file).is_ok_and(|(_, single)| single)
                || self.resolve(relative)? != path
            {
                return Err(DENIED);
            }
            Ok(file)
        }
        fn entry(&self, relative: &str) -> Result<Value> {
            let path = self.resolve(relative)?;
            let info = fs::symlink_metadata(&path).map_err(|_| DENIED)?;
            let (kind, mime) = if info.is_dir() {
                ("directory", "")
            } else if info.is_file() {
                media(&path)
            } else {
                return Err(DENIED);
            };
            let time = info
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |t| t.as_millis() as u64);
            let stream = matches!(kind, "audio" | "video" | "image").then(|| {
                format!(
                    "{}/__files/{}/{}",
                    if cfg!(windows) {
                        "http://ctplugin.localhost"
                    } else {
                        "ctplugin://localhost"
                    },
                    self.id,
                    utf8_percent_encode(relative, NON_ALPHANUMERIC)
                )
            });
            Ok(
                json!({"name":path.file_name().and_then(|s|s.to_str()).unwrap_or(&self.name),"relativePath":relative,"kind":kind,"mimeType":mime,"size":info.len(),"modifiedAt":time,"streamUrl":stream}),
            )
        }
        fn list(
            &self,
            relative: &str,
            options: &Value,
            guest: Option<&dyn Fn() -> bool>,
        ) -> Result<Value> {
            let offset = options
                .get("offset")
                .map_or(Some(0), Value::as_u64)
                .filter(|n| *n <= 100_000)
                .ok_or(BAD)? as usize;
            let q = options["query"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect::<String>()
                .to_lowercase();
            let hidden = guest.is_none() && options["showHidden"] == true;
            let mut rows = Vec::new();
            for (index, item) in fs::read_dir(self.resolve(relative)?)
                .map_err(|_| DENIED)?
                .flatten()
                .enumerate()
            {
                if let Some(live) = guest {
                    if !live() {
                        return Err(DENIED);
                    }
                    if index >= 4096 {
                        break;
                    }
                }
                let Ok(name) = item.file_name().into_string() else {
                    continue;
                };
                if !permitted(&name)
                    || (!hidden && name.starts_with('.'))
                    || !name.to_lowercase().contains(&q)
                {
                    continue;
                }
                let Ok(t) = item.file_type() else { continue };
                if !t.is_file() && !t.is_dir() {
                    continue;
                }
                if rows.len() >= 100_000 {
                    return Err("Too many files. Narrow the search.");
                }
                rows.push((!t.is_dir(), name))
            }
            rows.sort_by_cached_key(|(file, name)| (*file, natural(name)));
            let total = rows.len();
            let page = rows
                .into_iter()
                .skip(offset)
                .take(PAGE)
                .filter_map(|(_, name)| {
                    if guest.is_some_and(|live| !live()) {
                        return None;
                    }
                    let child = if relative.is_empty() {
                        name
                    } else {
                        format!("{relative}/{name}")
                    };
                    self.entry(&child).ok()
                })
                .collect::<Vec<_>>();
            Ok(
                json!({"entries":page,"total":total,"nextOffset":(offset+PAGE<total).then_some(offset+PAGE)}),
            )
        }
    }
    fn natural(name: &str) -> String {
        let mut key = String::new();
        let mut s = name;
        while !s.is_empty() {
            let n = s.bytes().take_while(u8::is_ascii_digit).count();
            if n > 0 {
                let value = s[..n].trim_start_matches('0');
                key.push(char::from_u32(value.len() as u32 + 1).unwrap_or_default());
                key.push_str(value);
                s = &s[n..];
            } else {
                let at = s.find(|c: char| c.is_ascii_digit()).unwrap_or(s.len());
                key.push_str(&s[..at].to_lowercase());
                s = &s[at..];
            }
        }
        key
    }
    impl Roots {
        pub(super) fn find(&self, id: &str) -> Result<Grant> {
            if !pairing::valid(id, 16) {
                return Err(BAD);
            }
            self.items
                .lock()
                .map_err(|_| DENIED)?
                .iter()
                .find(|v| v.id == id)
                .cloned()
                .ok_or(DENIED)
        }
        pub(in crate::plugins) fn has(&self, id: &str) -> bool {
            self.find(id).is_ok()
        }
        pub(in crate::plugins) fn add(&self, path: &Path) -> Result<Value> {
            let path = path.canonicalize().map_err(|_| DENIED)?;
            if !path.is_dir() || path.parent().is_none() {
                return Err(DENIED);
            }
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or(BAD)?
                .to_owned();
            let mut grants = self.items.lock().map_err(|_| DENIED)?;
            if let Some(v) = grants.iter().find(|v| v.path == path) {
                return Ok(v.public());
            }
            if grants.len() >= 32 {
                return Err("Too many shared folders");
            }
            let grant = Grant {
                path,
                name,
                id: pairing::id(16)?,
            };
            let row = grant.public();
            grants.push(grant);
            Ok(row)
        }
        pub(in crate::plugins) fn list(&self) -> Result<Value> {
            Ok(Value::Array(
                self.items
                    .lock()
                    .map_err(|_| DENIED)?
                    .iter()
                    .map(Grant::public)
                    .collect(),
            ))
        }
        pub(in crate::plugins) fn remove(&self, id: &str) -> Result<()> {
            let mut grants = self.items.lock().map_err(|_| DENIED)?;
            let n = grants.iter().position(|v| v.id == id).ok_or(DENIED)?;
            grants.remove(n);
            drop(grants);
            self.drags
                .lock()
                .map_err(|_| DENIED)?
                .retain(|d| d.root != id);
            Ok(())
        }
        pub(in crate::plugins) fn read(
            &self,
            method: &str,
            id: &str,
            args: &Value,
        ) -> Result<Value> {
            let relative = args
                .get("relativePath")
                .map_or(Some(""), Value::as_str)
                .ok_or(BAD)?;
            let grant = self.find(id)?;
            let mut result = match method {
                "files.list" => grant.list(relative, &args["options"], None)?,
                "files.stat" => grant.entry(relative)?,
                "files.readText" => {
                    let file = grant.open(relative)?;
                    let mut bytes = vec![];
                    file.take(TEXT as u64 + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|_| DENIED)?;
                    let truncated = bytes.len() > TEXT;
                    // Avoid inserting a replacement character for a split UTF-8 code point.
                    bytes.truncate(TEXT);
                    if truncated
                        && let Err(err) = std::str::from_utf8(&bytes)
                        && err.error_len().is_none()
                    {
                        bytes.truncate(err.valid_up_to());
                    }
                    if bytes.contains(&0) {
                        return Err("Binary file has no text preview");
                    }
                    json!({"content":String::from_utf8_lossy(&bytes),"truncated":truncated})
                }
                _ => return Err(BAD),
            };
            self.find(id)?;
            let rows = match method {
                "files.list" => result["entries"]
                    .as_array_mut()
                    .map(Vec::as_mut_slice)
                    .unwrap_or_default(),
                "files.stat" => std::slice::from_mut(&mut result),
                _ => return Ok(result),
            };
            let mut tokens = self.drags.lock().map_err(|_| DENIED)?;
            while tokens
                .front()
                .is_some_and(|d| d.at.elapsed().as_secs() >= 1800)
            {
                tokens.pop_front();
            }
            for row in rows {
                let Some(relative) = row["relativePath"].as_str() else {
                    continue;
                };
                let token = pairing::id(16)?;
                if tokens.len() >= 20_000 {
                    tokens.pop_front();
                }
                tokens.push_back(Drag {
                    root: id.to_string(),
                    relative: relative.to_owned(),
                    token: token.clone(),
                    at: std::time::Instant::now(),
                });
                row["dragToken"] = json!(token);
            }
            Ok(result)
        }
        /// A guest listing must never allocate host drag tokens or evict active local drags.
        pub(in crate::plugins) fn duo_metadata(
            &self,
            method: &str,
            id: &str,
            relative: &str,
            options: &Value,
            live: &dyn Fn() -> bool,
        ) -> Result<Value> {
            if !live() || relative.split('/').any(|part| part.starts_with('.')) {
                return Err(DENIED);
            }
            let grant = self.find(id)?;
            let result = match method {
                "files.list" => grant.list(relative, options, Some(live))?,
                "files.stat" => grant.entry(relative)?,
                _ => return Err(BAD),
            };
            if !live() || !self.has(id) {
                return Err(DENIED);
            }
            Ok(result)
        }
        pub(in crate::plugins) fn drag_path(&self, token: &str) -> Result<PathBuf> {
            if !pairing::valid(token, 16) {
                return Err(BAD);
            }
            let (root, relative) = {
                let items = self.drags.lock().map_err(|_| DENIED)?;
                let d = items
                    .iter()
                    .rev()
                    .find(|d| d.token == token && d.at.elapsed().as_secs() < 1800)
                    .ok_or(DENIED)?;
                (d.root.clone(), d.relative.clone())
            };
            self.find(&root)?.resolve(&relative)
        }
        pub(in crate::plugins) fn reveal(&self, id: &str, relative: &str) -> Result<()> {
            let path = self.find(id)?.resolve(relative)?;
            files::reveal(&path)
        }
        pub(in crate::plugins) fn serve(
            &self,
            req: Request<Vec<u8>>,
        ) -> Option<Response<Cow<'static, [u8]>>> {
            self.stream(req, false)
        }
        pub(in crate::plugins) fn serve_media(
            &self,
            req: Request<Vec<u8>>,
        ) -> Option<Response<Cow<'static, [u8]>>> {
            self.stream(req, true)
        }
        fn stream(
            &self,
            mut req: Request<Vec<u8>>,
            library: bool,
        ) -> Option<Response<Cow<'static, [u8]>>> {
            if req.uri().query().is_some() {
                return None;
            }
            let (id, relative) = req
                .uri()
                .path()
                .strip_prefix(if library { "/__media/" } else { "/__files/" })?
                .split_once('/')?;
            let path = percent_decode_str(relative).decode_utf8().ok()?;
            let mime = if library {
                super::library::audio(Path::new(path.as_ref()))?
            } else {
                let (kind, mime) = media(Path::new(path.as_ref()));
                if !matches!(kind, "image" | "video" | "audio") {
                    return None;
                }
                mime
            };
            let grant = self.find(id).ok()?;
            let file = grant.open(&path).ok()?;
            let size = file.metadata().ok()?.len();
            let owner = id.to_owned();
            *req.uri_mut() = "/content".parse().ok()?;
            let mut response = crate::material_media::serve(req, &Mutex::new(file), mime, size);
            if !self.has(&owner) {
                return None;
            }
            response.headers_mut().insert(
                "Content-Security-Policy",
                "default-src 'none'; sandbox".parse().ok()?,
            );
            Some(response)
        }
    }
}

#[cfg(all(test, any(not(target_os = "linux"), feature = "linux-webkit")))]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::fs;
    use wry::http::Request;
    #[test]
    fn duo_metadata_never_allocates_drag_authority_and_checks_expiry_mid_scan() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("examples");
        fs::create_dir(&root).unwrap();
        for i in 1..=28 {
            fs::write(root.join(format!("item{i}.txt")), "fixture").unwrap();
        }
        fs::write(root.join(".hidden"), "hidden").unwrap();
        let grants = Roots::default();
        let descriptor = grants.add(&root).unwrap();
        let id = descriptor["id"].as_str().unwrap();
        let host = grants
            .read("files.stat", id, &json!({"relativePath":"item1.txt"}))
            .unwrap();
        let token = host["dragToken"].as_str().unwrap();
        assert_eq!(grants.drags.lock().unwrap().len(), 1);
        let rows = grants
            .duo_metadata("files.list", id, "", &json!({"showHidden":true}), &|| true)
            .unwrap();
        assert_eq!(rows["total"], 28);
        assert!(!rows.to_string().contains("dragToken"));
        let calls = std::cell::Cell::new(0);
        assert!(
            grants
                .duo_metadata("files.list", id, "", &Value::Null, &|| {
                    calls.set(calls.get() + 1);
                    calls.get() < 5
                })
                .is_err()
        );
        assert!(
            grants
                .duo_metadata("files.stat", id, "item1.txt", &Value::Null, &|| false)
                .is_err()
        );
        assert!(
            grants
                .duo_metadata("files.stat", id, ".hidden", &Value::Null, &|| true)
                .is_err()
        );
        assert!(
            grants
                .duo_metadata("files.readText", id, "item1.txt", &Value::Null, &|| true)
                .is_err()
        );
        assert_eq!(grants.drags.lock().unwrap().len(), 1);
        assert!(grants.drag_path(token).is_ok());
        grants.clear();
        assert!(
            grants
                .duo_metadata("files.list", id, "", &Value::Null, &|| true)
                .is_err()
        );
    }
    #[test]
    fn scoped_pages_text_media_and_revocation() {
        let original = Roots::default();
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("项目 test");
        fs::create_dir(&cwd).unwrap();
        fs::create_dir(cwd.join("sub")).unwrap();
        fs::write(cwd.join("sub").join("文 .png"), [6, 1, 2, 3, 4, 5]).unwrap();
        fs::write(cwd.join(".test"), "hidden").unwrap();
        fs::write(cwd.join(".env"), "not shared").unwrap();
        fs::write(cwd.join("long.txt"), "文".repeat(100_000)).unwrap();
        fs::write(cwd.join("binary.txt"), [0, 1, 2, 3]).unwrap();
        for i in 1..=204 {
            fs::write(cwd.join(format!("item{i}.rs")), "").unwrap()
        }
        let grant = original.add(&cwd).unwrap();
        assert_eq!(original.add(&cwd).unwrap(), grant);
        assert_eq!(grant["name"], "项目 test");
        assert!(grant.get("path").is_none());
        let roots: Roots = serde_json::from_value(json!(original)).unwrap();
        let id = grant["id"].as_str().unwrap();
        assert!(
            Roots::default()
                .read("files.list", id, &Value::Null)
                .is_err()
        );
        let list = roots.read("files.list", id, &json!({})).unwrap();
        assert_eq!(list["entries"][0]["kind"], "directory");
        assert_eq!(list["nextOffset"], 200);
        assert_eq!(list["total"], 207);
        let page = roots
            .read("files.list", id, &json!({"options":{"offset":200}}))
            .unwrap();
        assert!(page["nextOffset"].is_null());
        assert_eq!(page["entries"].as_array().unwrap().len(), 7);
        let filtered = roots
            .read("files.list", id, &json!({"options":{"query":"iTeM"}}))
            .unwrap();
        assert_eq!(filtered["entries"][1]["name"], "item2.rs");
        let hidden = roots
            .read(
                "files.list",
                id,
                &json!({"options":{"query":".test","showHidden":true}}),
            )
            .unwrap();
        assert_eq!(hidden["total"], 1);
        let text = roots
            .read("files.readText", id, &json!({"relativePath":"long.txt"}))
            .unwrap();
        assert_eq!(text["truncated"], true);
        assert!(text["content"].as_str().unwrap().starts_with("文文文"));
        for name in [
            "binary.txt",
            "../escape",
            ".env",
            "/etc",
            "sub/../long.txt",
            "C:\\invalid",
            "sub//file",
            "long.txt:alternate",
        ] {
            assert!(
                roots
                    .read("files.readText", id, &json!({"relativePath":name}))
                    .is_err(),
                "{name}"
            );
        }
        let media = roots
            .read("files.stat", id, &json!({"relativePath":"sub/文 .png"}))
            .unwrap();
        let token = media["dragToken"].as_str().unwrap();
        assert_eq!(
            roots.drag_path(token).unwrap(),
            cwd.join("sub/文 .png").canonicalize().unwrap()
        );
        assert!(original.drag_path(token).is_err());
        let url = media["streamUrl"].as_str().unwrap();
        assert!(!url.contains(&cwd.to_string_lossy()[..]));
        let request = || {
            Request::builder()
                .uri(url)
                .header("Range", "bytes=1-3")
                .body(vec![])
                .unwrap()
        };
        let response = roots.serve(request()).unwrap();
        assert_eq!(response.status(), 206);
        assert_eq!(response.body().as_ref(), [1, 2, 3]);
        let live = roots.clone();
        roots.remove(id).unwrap();
        assert!(!live.has(id));
        assert!(live.drag_path(token).is_err());
        assert!(live.serve(request()).is_none());
        assert!(live.read("files.list", id, &Value::Null).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn a_replaced_root_does_not_redirect_existing_grants() {
        let root = tempfile::tempdir().unwrap();
        let chosen = root.path().join("chosen");
        let private = root.path().join("outside");
        fs::create_dir(&chosen).unwrap();
        fs::create_dir(&private).unwrap();
        fs::write(private.join("test.txt"), "not shared").unwrap();
        std::os::unix::fs::symlink(private.join("test.txt"), chosen.join("file.txt")).unwrap();
        fs::hard_link(private.join("test.txt"), chosen.join("hard.txt")).unwrap();
        let roots = Roots::default();
        let grant = roots.add(&chosen).unwrap();
        let id = grant["id"].as_str().unwrap();
        let read = |name| roots.read("files.readText", id, &json!({"relativePath":name}));
        assert!(read("file.txt").is_err() && read("hard.txt").is_err());
        fs::rename(&chosen, root.path().join("old")).unwrap();
        std::os::unix::fs::symlink(private, &chosen).unwrap();
        assert!(read("test.txt").is_err());
    }
}
