//! Bounded project I/O. Never follow a reference outside the selected project.
use super::{Path, PathBuf, Value, fs};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Write};

pub(super) type Result<T> = std::result::Result<T, String>;
pub(super) const MB: usize = 1024 * 1024;
pub(super) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
pub(super) fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(super) fn read(p: &Path, max: usize) -> Result<Vec<u8>> {
    crate::material_text::regular(p)
        .and_then(|f| crate::material_text::read(f, max))
        .map_err(|e| format!("{} · {e}", p.display()))
}
pub(super) fn json_file(p: &Path) -> Result<Value> {
    serde_json::from_slice(&read(p, 8 * MB)?).map_err(|e| format!("{} · {e}", p.display()))
}
pub(super) fn digest(p: &Path) -> Result<String> {
    Ok(hash(&read(p, 20 * MB)?))
}

// Workspaces are allowed to live below a user-selected symlink. Entries inside them
// must be real directories and files, including the final upload and result.
pub(super) fn directory(p: &Path) -> Result<()> {
    let m = fs::symlink_metadata(p).map_err(err)?;
    if !m.is_dir() || m.is_symlink() {
        return Err(format!("Нужна папка без ссылки · {}", p.display()));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("Недопустимая точка повторной обработки".into());
        }
    }
    Ok(())
}
pub(super) fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(err(e)),
    }
}
pub(super) fn child(root: &Path, name: &str) -> Result<PathBuf> {
    if name.is_empty()
        || name.len() > 240
        || name.contains(['\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err(format!("Недопустимое имя папки · {name}"));
    }
    let mut path = root.to_owned();
    for part in name.split('/') {
        if part.is_empty() || part.starts_with('.') || part.ends_with(['.', ' ']) {
            return Err(format!("Недопустимый путь · {name}"));
        }
        path.push(part);
        if exists(&path)? {
            directory(&path)?;
        }
    }
    Ok(path)
}
pub(super) fn checked_file(p: &Path) -> Result<()> {
    if exists(p)? && !crate::material_text::identity(&crate::material_text::regular(p)?)?.1 {
        return Err(format!("Несколько жёстких ссылок · {}", p.display()));
    }
    Ok(())
}
pub(super) fn parent(p: &Path) -> Result<&Path> {
    let parent = p.parent().ok_or("Укажите путь к файлу")?;
    Ok(if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    })
}
pub(super) fn publish(temp: tempfile::NamedTempFile, p: &Path) -> Result<()> {
    match temp.persist(p) {
        Ok(_) => Ok(()),
        #[cfg(windows)]
        Err(e) if e.error.kind() == std::io::ErrorKind::PermissionDenied && p.is_file() => {
            // MoveFileExW cannot replace a preview while a local HTTP response still reads it.
            checked_file(p)?;
            replace_open_preview(e.file, p).map_err(err)
        }
        Err(e) => Err(err(e)),
    }
}
#[cfg(windows)]
fn replace_open_preview(mut temp: tempfile::NamedTempFile, p: &Path) -> std::io::Result<()> {
    use std::{
        io, mem,
        os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    };
    use windows_sys::Win32::{
        Storage::FileSystem::{
            DELETE, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_RENAME_INFO,
            FileRenameInfoEx, SetFileAttributesW, SetFileInformationByHandle,
        },
        System::WindowsProgramming::{
            FILE_RENAME_FLAG_POSIX_SEMANTICS, FILE_RENAME_FLAG_REPLACE_IF_EXISTS,
        },
    };
    let to = std::path::absolute(p)?
        .as_os_str()
        .encode_wide()
        .collect::<Vec<_>>();
    if to.contains(&0) || to.len() > 32767 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let source = temp
        .path()
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let handle = fs::OpenOptions::new()
        .access_mode(DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(temp.path())?;
    let len = mem::size_of_val(to.as_slice());
    let capacity = mem::size_of::<FILE_RENAME_INFO>() + len;
    let mut raw = vec![0usize; capacity.div_ceil(mem::size_of::<usize>())];
    // The zeroed, pointer-aligned buffer includes the variable-size UTF-16 name.
    // POSIX replacement keeps existing readers on the old, complete file.
    unsafe {
        let info = raw.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        (*info).Anonymous.Flags =
            FILE_RENAME_FLAG_REPLACE_IF_EXISTS | FILE_RENAME_FLAG_POSIX_SEMANTICS;
        (*info).FileNameLength = len as u32;
        std::ptr::copy_nonoverlapping(
            to.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast(),
            to.len(),
        );
        if SetFileAttributesW(source.as_ptr(), FILE_ATTRIBUTE_NORMAL) == 0
            || SetFileInformationByHandle(
                handle.as_raw_handle(),
                FileRenameInfoEx,
                info.cast(),
                capacity as u32,
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    temp.disable_cleanup(true);
    Ok(())
}
pub(super) fn write(p: &Path, data: &[u8]) -> Result<()> {
    let dir = parent(p)?;
    directory(dir)?;
    checked_file(p)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    temp.write_all(data).map_err(err)?;
    publish(temp, p)
}
pub(super) fn report(p: &Path, v: &impl serde::Serialize) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(v).map_err(err)?;
    bytes.push(b'\n');
    write(p, &bytes)
}
pub(super) fn store_reference(
    dir: &Path,
    bytes: &[u8],
    img: &image::RgbaImage,
    ext: &str,
) -> Result<()> {
    if ext == "jpg" {
        write(&dir.join("character.jpg"), bytes)?;
        let mut png = Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png)
            .map_err(err)?;
        write(&dir.join("character.png"), png.get_ref())
    } else {
        write(&dir.join("character.png"), bytes)
    }
}
pub(super) fn prepare(input: &Path, project: &Path) -> Result<Value> {
    let (bytes, img, ext) = super::source(input)?;
    if exists(project)? {
        directory(project)?;
        if fs::read_dir(project).map_err(err)?.next().is_some() {
            return Err("Папка проекта занята".into());
        }
    } else {
        fs::create_dir_all(project).map_err(err)?;
    }
    let refs = project.join("references");
    fs::create_dir(&refs).map_err(err)?;
    fs::create_dir(project.join("frames")).map_err(err)?;
    store_reference(&refs, &bytes, &img, ext)?;
    Ok(
        serde_json::json!({"original":refs.join(format!("character.{ext}")),"reference":refs.join("character.png"),
        "dimensions":[img.width(),img.height()],"background_removal_required":img.pixels().all(|p|p[3]==255)}),
    )
}
