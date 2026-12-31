//! An approved, project-scoped file selection. Only basenames and bounded blocks enter WebKit.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

const DENIED: &str = "PATH_DENIED";
const CHUNK: usize = 384 * 1024;
const MAX_FILE: u64 = 100 * 1024 * 1024;

struct Source {
    file: File,
    name: String,
    left: u64,
}
pub struct Upload {
    files: VecDeque<Source>,
    part: u32,
    origin: String,
}
fn authorized(path: &Path, root: &Path) -> Result<PathBuf, &'static str> {
    if !path.is_absolute() {
        return Err(DENIED);
    }
    let rel = path.strip_prefix(root).map_err(|_| DENIED)?;
    let mut cursor = root.to_owned();
    for item in rel.components() {
        let std::path::Component::Normal(n) = item else {
            return Err(DENIED);
        };
        let label = n.to_str().ok_or(DENIED)?;
        if !crate::files::safe_name(label)
            || label.starts_with('.')
            || label.chars().any(char::is_control)
            || label.contains([':', '\\'])
        {
            return Err(DENIED);
        }
        cursor.push(n);
        let info = fs::symlink_metadata(&cursor).map_err(|_| DENIED)?;
        if info.is_symlink() {
            return Err(DENIED);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if info.file_attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                != 0
            {
                return Err(DENIED);
            }
        }
    }
    let full = cursor.canonicalize().map_err(|_| DENIED)?;
    if !full.starts_with(root.canonicalize().map_err(|_| DENIED)?) {
        return Err(DENIED);
    }
    let metadata = fs::metadata(&full).map_err(|_| DENIED)?;
    if !metadata.is_file() || metadata.len() > MAX_FILE {
        return Err(DENIED);
    }
    Ok(full)
}
impl Upload {
    pub fn select(root: &Path, args: &Value, origin: String) -> Result<Self, &'static str> {
        let paths = args["paths"]
            .as_array()
            .filter(|a| (1..=20).contains(&a.len()))
            .ok_or(DENIED)?;
        if origin.is_empty() || args.get("ref").is_none() {
            return Err(DENIED);
        }
        let paths = paths
            .iter()
            .map(|v| {
                let p = Path::new(v.as_str().filter(|s| s.len() <= 4096).ok_or(DENIED)?);
                authorized(p, root)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let selected = crate::workshop::pick_files(paths.first().and_then(|p| p.parent()))
            .ok_or("File selection cancelled")?;
        Self::open(paths, selected, origin)
    }
    fn open(
        paths: Vec<PathBuf>,
        selected: Vec<PathBuf>,
        origin: String,
    ) -> Result<Self, &'static str> {
        let mut files = VecDeque::new();
        let mut selected = selected
            .into_iter()
            .map(|p| p.canonicalize().map_err(|_| DENIED))
            .collect::<Result<Vec<_>, _>>()?;
        if paths.is_empty() || paths.len() != selected.len() {
            return Err(DENIED);
        }
        for path in paths {
            let i = selected.iter().position(|v| v == &path).ok_or(DENIED)?;
            selected.swap_remove(i);
            let mut opts = File::options();
            opts.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            }
            let file = opts.open(&path).map_err(|_| DENIED)?;
            let meta = file.metadata().map_err(|_| DENIED)?;
            if !meta.is_file()
                || meta.len() > MAX_FILE
                || path.canonicalize().map_err(|_| DENIED)? != path
            {
                return Err(DENIED);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    return Err(DENIED);
                }
            }
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or(DENIED)?
                .to_owned();
            files.push_back(Source {
                file,
                name,
                left: meta.len(),
            });
        }
        Ok(Self {
            files,
            origin,
            part: 0,
        })
    }
    pub fn pending(&self) -> bool {
        !self.files.is_empty()
    }
    pub fn block(&mut self, origin: &str) -> Result<Value, &'static str> {
        if self.origin != origin {
            return Err("STALE_REF");
        }
        let file = self.files.front_mut().ok_or(DENIED)?;
        let mut bytes = vec![0; file.left.min(CHUNK as u64) as usize];
        file.file.read_exact(&mut bytes).map_err(|_| DENIED)?;
        file.left -= bytes.len() as u64;
        let end = file.left == 0;
        let mut packet = json!({"origin":origin,"part":self.part,"name":file.name,"bytes":STANDARD.encode(bytes),"end":end});
        if end {
            self.files.pop_front();
        }
        packet["last"] = json!(!self.pending());
        self.part += 1;
        Ok(packet)
    }
    #[cfg(feature = "visual-tests")]
    pub fn fixture(dir: &Path, origin: String) -> Self {
        let dir = dir.join("attachments");
        fs::create_dir(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let mut files = vec![];
        for (name, len) in [("first.txt", CHUNK + 3), ("second.txt", 5)] {
            let path = dir.join(name);
            fs::write(&path, vec![b'q'; len]).unwrap();
            files.push(authorized(&path, &dir).unwrap());
        }
        if std::env::var_os("CANVASTTY_QA_PICK_FILES").is_some() {
            eprintln!("Select first.txt and second.txt in the native file chooser");
            return Self::select(&dir, &json!({"paths":files,"ref":"fixture"}), origin).unwrap();
        }
        Self::open(files.clone(), files, origin).unwrap()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_human_selection_only_and_origin_bound_chunks() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("sample.png");
        fs::write(&file, vec![b'a'; CHUNK + 2]).unwrap();
        let other = d.path().join("other.jpg");
        fs::write(&other, b"none").unwrap();
        let p = authorized(&file, d.path()).unwrap();
        assert!(Upload::open(vec![p.clone()], vec![other], "site".into()).is_err());
        let mut t = Upload::open(vec![p], vec![file], "site".into()).unwrap();
        assert!(t.block("other").is_err());
        let a = t.block("site").unwrap();
        assert_eq!(a["name"], "sample.png");
        assert_eq!(a["last"], false);
        assert_eq!(a["bytes"].as_str().unwrap().len(), CHUNK / 3 * 4);
        let b = t.block("site").unwrap();
        assert_eq!(b["last"], true);
        assert_eq!(b["part"], 1);
        assert_eq!(b["bytes"], "YWE=");
        assert!(!t.pending());
    }
    #[test]
    fn no_sensitive_paths_links_or_large_files() {
        let d = tempfile::tempdir().unwrap();
        let outside = tempfile::NamedTempFile::new().unwrap();
        assert!(authorized(outside.path(), d.path()).is_err());
        assert!(authorized(Path::new("relative"), d.path()).is_err());
        for name in [".env", "id_rsa", "key.pem", ".git", "secret.txt"] {
            let path = d.path().join(name);
            fs::write(&path, b"fixture").unwrap();
            assert!(authorized(&path, d.path()).is_err());
        }
        #[cfg(unix)]
        {
            let link = d.path().join("out");
            std::os::unix::fs::symlink(outside.path(), &link).unwrap();
            assert!(authorized(&link, d.path()).is_err());
        }
        let big = d.path().join("large.txt");
        File::create(&big).unwrap().set_len(MAX_FILE + 1).unwrap();
        assert!(authorized(&big, d.path()).is_err());
    }
}
