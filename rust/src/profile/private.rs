//! Shared no-follow checks for control files and local journals.
use crate::material_text;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Error, Seek, SeekFrom, Write},
    path::Path,
    time::SystemTime,
};

// Apply owner-only permissions to new directories without changing existing user paths.
pub(crate) fn create_user_dirs(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(path)
}
pub(crate) fn private_dir(path: &Path) -> io::Result<()> {
    create_user_dirs(path)?;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || metadata.is_symlink() {
        return Err(io::Error::other("Invalid control directory"));
    }
    private(&metadata)
}
fn private(meta: &fs::Metadata) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() } {
            return Err(io::Error::other(
                "Control files must be private and owned by this user",
            ));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return Err(io::Error::other("Control files cannot be reparse points"));
        }
    }
    Ok(())
}
pub(crate) fn read_private(path: &Path, cap: usize) -> io::Result<String> {
    let file = material_text::regular(path).map_err(io::Error::other)?;
    private(&file.metadata()?)?;
    if !material_text::identity(&file).map_err(io::Error::other)?.1 {
        return Err(io::Error::other("Shared control files are not allowed"));
    }
    let bytes = material_text::read(file, cap).map_err(io::Error::other)?;
    String::from_utf8(bytes).map_err(io::Error::other)
}
pub(crate) fn save_private(path: &Path, value: &str, replace: bool) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing control directory"))?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(value.as_bytes())?;
    file.as_file().sync_all()?;
    if replace {
        if path.is_symlink() {
            return Err(io::Error::other("Cannot replace a link"));
        }
        file.persist(path)?;
    } else {
        file.persist_noclobber(path)?;
    }
    Ok(())
}

#[derive(PartialEq)]
pub(crate) struct FileState {
    id: [u64; 2],
    size: u64,
    modified: SystemTime,
}

pub(crate) fn state(file: &File) -> io::Result<FileState> {
    let meta = file.metadata()?;
    private(&meta)?;
    let (id, single) = material_text::identity(file).map_err(Error::other)?;
    if !meta.is_file() || !single {
        return Err(Error::other("Unsafe or changed private file"));
    }
    Ok(FileState {
        id,
        size: meta.len(),
        modified: meta.modified()?,
    })
}

pub(crate) fn writable(path: &Path, expected: Option<&FileState>) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(expected.is_none());
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut file = options.open(path)?;
    let actual = state(&file)?;
    if expected.is_some_and(|s| *s != actual) {
        return Err(Error::other("Unsafe or changed private file"));
    }
    file.seek(SeekFrom::End(0))?;
    Ok(file)
}
