use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
};

pub const LIMIT: usize = 2 * 1024 * 1024;
const BOM: &[u8] = b"\xef\xbb\xbf";
const CONFLICT: &str = "Файл изменён вне CanvasTTY. Ваши правки остались в редакторе.";

pub fn regular(path: &Path) -> Result<File, String> {
    let entry = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !entry.is_file() || entry.is_symlink() {
        return Err("Нужен обычный файл без ссылок".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.is_symlink() {
        return Err("Недопустимая ссылка".into());
    }
    Ok(file)
}

#[cfg(unix)]
pub(crate) fn identity(file: &File) -> Result<([u64; 2], bool), String> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata().map_err(|e| e.to_string())?;
    Ok(([m.dev(), m.ino()], m.nlink() == 1))
}
#[cfg(windows)]
pub(crate) fn identity(file: &File) -> Result<([u64; 2], bool), String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // The borrowed handle stays open until Win32 fills the structure on success.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let info = unsafe { info.assume_init() };
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Ok((
        [u64::from(info.dwVolumeSerialNumber), index],
        info.nNumberOfLinks == 1,
    ))
}

pub fn read(file: File, limit: usize) -> Result<Vec<u8>, String> {
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len > limit as u64 {
        return Err("Файл слишком большой".into());
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err("Файл вырос во время чтения".into());
    }
    Ok(bytes)
}
#[derive(Debug)]
pub struct Text {
    pub body: String,
    pub editable: bool,
    pub original: String,
    pub(crate) bom: bool,
    pub(crate) crlf: bool,
    id: [u64; 2],
    mode: fs::Permissions,
    modified: Option<std::time::SystemTime>,
    pub(crate) hash: [u8; 32],
    pub(crate) read_only: Option<&'static str>,
}
impl Text {
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::from_file(path, regular(path)?)
    }
    pub(crate) fn from_file(path: &Path, file: File) -> Result<Self, String> {
        let (id, single) = identity(&file)?;
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        let mode = metadata.permissions();
        let bytes = read(file, LIMIT)?;
        let bom = bytes.starts_with(BOM);
        let raw = std::str::from_utf8(bytes.strip_prefix(BOM).unwrap_or(&bytes))
            .map_err(|_| "Нужен текст в UTF-8")?;
        if raw.contains('\0') {
            return Err("Двоичный файл".into());
        }
        let pairs = raw.matches("\r\n").count();
        let mixed =
            raw.matches('\r').count() != pairs || (pairs > 0 && raw.matches('\n').count() != pairs);
        let body = raw.replace("\r\n", "\n").replace('\r', "\n");
        let read_only = if !single {
            Some("materialTextReadOnlyLinks")
        } else if mixed {
            Some("materialTextReadOnly")
        } else if mode.readonly() {
            Some("materialTextReadOnlyFile")
        } else if cfg!(unix)
            && path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .is_some_and(|parent| {
                    fs::metadata(parent).is_ok_and(|m| m.permissions().readonly())
                })
        {
            Some("materialTextReadOnlyFolder")
        } else {
            None
        };
        let editable = read_only.is_none();
        Ok(Self {
            editable,
            read_only,
            modified: metadata.modified().ok(),
            hash: Sha256::digest(&bytes).into(),
            id,
            mode,
            bom,
            crlf: pairs != 0,
            original: body.clone(),
            body,
        })
    }
    pub fn dirty(&self) -> bool {
        self.original != self.body
    }

    pub(crate) fn verify(&self, path: &Path) -> Result<(), String> {
        let check = Self::open(path)?;
        if !check.editable
            || check.id != self.id
            || check.modified != self.modified
            || check.mode != self.mode
            || check.body != self.original
            || check.bom != self.bom
            || check.crlf != self.crlf
        {
            return Err(CONFLICT.into());
        }
        Ok(())
    }
    pub(crate) fn validate_edit(&self) -> Result<String, String> {
        if !self.editable {
            return Err("Только чтение".into());
        }
        if self.body.len() > LIMIT || self.body.contains('\0') {
            return Err("Текст содержит NUL или превышает 2 МиБ".into());
        }
        let normalized = self.body.replace("\r\n", "\n").replace('\r', "\n");
        let size = normalized.len()
            + if self.bom { 3 } else { 0 }
            + if self.crlf {
                normalized.matches('\n').count()
            } else {
                0
            };
        if size > LIMIT {
            return Err("После кодирования больше 2 МиБ".into());
        }
        Ok(normalized)
    }
    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        let normalized = self.validate_edit()?;
        self.verify(path)?;
        if normalized == self.original {
            self.body = normalized;
            return Ok(());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or("Неверный путь")?)
            .map_err(|e| e.to_string())?;
        if self.bom {
            tmp.write_all(BOM).map_err(|e| e.to_string())?;
        }
        let converted;
        let out = if self.crlf {
            converted = normalized.replace('\n', "\r\n");
            &converted
        } else {
            &normalized
        };
        tmp.write_all(out.as_bytes()).map_err(|e| e.to_string())?;
        tmp.as_file()
            .set_permissions(self.mode.clone())
            .map_err(|e| e.to_string())?;
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        let (id, _) = identity(tmp.as_file())?;
        let modified = tmp
            .as_file()
            .metadata()
            .map_err(|e| e.to_string())?
            .modified()
            .ok();
        let mut hash = Sha256::new();
        if self.bom {
            hash.update(BOM);
        }
        hash.update(out);
        self.verify(path)?;
        tmp.persist(path).map_err(|e| e.error.to_string())?;
        self.id = id;
        self.modified = modified;
        self.hash = hash.finalize().into();
        self.body = normalized;
        self.crlf = self.crlf && self.body.contains('\n');
        self.original.clone_from(&self.body);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_bom_crlf_permissions_and_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("demo.txt");
        fs::write(&p, "\u{feff}Тест\r\none").unwrap();
        let mut t = Text::open(&p).unwrap();
        assert_eq!(t.body, "Тест\none");
        assert!(t.editable);
        t.body.push_str("\ntwo");
        t.save(&p).unwrap();
        assert!(!t.dirty());
        assert_eq!(
            fs::read_to_string(&p).unwrap(),
            "\u{feff}Тест\r\none\r\ntwo"
        );
        t.body = "next".into();
        t.save(&p).unwrap();
        t.body.push_str(" more");
        t.save(&p).unwrap();
        fs::write(&p, "external").unwrap();
        t.body = "mine".into();
        assert!(t.save(&p).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "external");
        assert!(t.dirty());
    }
    #[test]
    fn rejects_invalid_text_and_links() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("demo.txt");
        for bytes in [vec![255u8], vec![0], vec![b' '; LIMIT + 1]] {
            fs::write(&p, bytes).unwrap();
            assert!(Text::open(&p).is_err());
        }
        for s in ["a\nb\r\n", "a\rb"] {
            fs::write(&p, s).unwrap();
            assert!(!Text::open(&p).unwrap().editable);
        }
        fs::write(&p, "hello").unwrap();
        let mut t = Text::open(&p).unwrap();
        t.body = "new".into();
        fs::hard_link(&p, dir.path().join("linked")).unwrap();
        assert!(t.save(&p).is_err());
        assert!(!Text::open(&p).unwrap().editable);
        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&p, &link).unwrap();
            assert!(regular(&link).is_err());
        }
    }
}
