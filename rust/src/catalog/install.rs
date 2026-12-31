use super::library::{Theme, directory};
use crate::{
    border,
    transfer::{self, Progress},
    wallpaper,
};
use bytes::Bytes;
use sha2::{Digest, Sha256};
use std::{fs, io, path::Path, sync::atomic::Ordering, time::Duration};

const UPSTREAM: &str = "https://raw.githubusercontent.com/howdeploy/CanvasTTY/a8b3c1d80d522f0f82a5c223dfc4bd319740c880";

fn active(progress: &Progress) -> io::Result<()> {
    if progress.stop.load(Ordering::Acquire) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(())
}

pub(super) fn client() -> ureq::Agent {
    // ureq's body budget covers the entire download, including a 31 MB live theme.
    transfer::client(Duration::from_secs(330), Duration::from_secs(300))
}
pub(super) fn fetch(
    agent: &ureq::Agent,
    path: &str,
    file: &mut fs::File,
    size: u64,
    hash: &str,
    progress: &Progress,
) -> io::Result<()> {
    #[cfg(feature = "visual-tests")]
    if super::library::FIXTURE.get().is_some()
        && std::env::var_os("CANVASTTY_TEST_DOWNLOAD_THEMES").is_none()
    {
        let root = std::env::var_os("CANVASTTY_TEST_REFERENCE").ok_or(io::ErrorKind::NotFound)?;
        return transfer::verify(
            fs::File::open(Path::new(&root).join(path))?,
            file,
            size,
            hash,
            progress,
        );
    }
    let url = format!("{UPSTREAM}/{path}");
    use std::io::Seek;
    let start = progress.received.load(Ordering::Acquire);
    let request = |file: &mut fs::File| {
        let mut response = agent
            .get(&url)
            .header("Accept-Encoding", "identity")
            .call()
            .map_err(io::Error::other)?;
        if !response.status().is_success() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        transfer::verify(response.body_mut().as_reader(), file, size, hash, progress)
    };
    match request(file) {
        Err(e)
            if !matches!(
                e.kind(),
                io::ErrorKind::InvalidData | io::ErrorKind::Interrupted
            ) =>
        {
            active(progress)?;
            file.set_len(0)?;
            file.rewind()?;
            progress.received.store(start, Ordering::Release);
            std::thread::sleep(Duration::from_millis(400));
            active(progress)?;
            request(file)
        }
        r => r,
    }
}

// The source list and all output names are supplied by the embedded v2.2.2 catalogue.
pub(super) fn install(
    root: &Path,
    item: &Theme,
    progress: &Progress,
    mut receive: impl FnMut(&str, &mut fs::File, u64, &str, &Progress) -> io::Result<()>,
    mut rasterize: impl FnMut(Vec<u8>) -> io::Result<Bytes>,
) -> io::Result<u64> {
    active(progress)?;
    fs::create_dir_all(root)?;
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let dest = directory(root, &item.id);
    if let Some(size) = item.size_in(&dest) {
        return Ok(size);
    }
    let repair = dest.try_exists()?;
    if repair
        && (!fs::symlink_metadata(&dest)?.is_dir()
            || !fs::symlink_metadata(dest.join(".canvastty")).is_ok_and(|m| m.is_file()))
    {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let stage = tempfile::Builder::new()
        .prefix(".install-")
        .tempdir_in(root)?;
    let dir = stage.path();
    for (n, (name, size, digest)) in item.files.iter().enumerate() {
        active(progress)?;
        let path = Path::new(name);
        let temp = dir.join(path.file_name().ok_or(io::ErrorKind::InvalidInput)?);
        let mut file = fs::File::create_new(&temp)?;
        receive(name, &mut file, *size, digest, progress)?;
        file.sync_all()?;
        drop(file);
        active(progress)?;
        if item.id.starts_with("pixel:") {
            if n == 0 {
                border::pack::stage_builtin(dir, &item.id, temp.clone())
                    .map_err(io::Error::other)?;
            } else {
                let t = wallpaper::author::by_skin(&item.id).ok_or(io::ErrorKind::InvalidData)?;
                let slot = &t["slots"][if n == 1 { "avatar" } else { "clock" }];
                let art = wallpaper::Art::import(&temp).map_err(io::Error::other)?;
                if hex::encode(Sha256::digest(&art.bytes)) != slot["sha256"] {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                fs::create_dir_all(dir.join("authors"))?;
                fs::write(
                    dir.join(slot["path"].as_str().ok_or(io::ErrorKind::InvalidData)?),
                    &art.bytes,
                )?;
            }
        } else if item.id.starts_with("frame:") {
            let png = rasterize(fs::read(&temp)?)?;
            let reader =
                image::ImageReader::with_format(io::Cursor::new(&png), image::ImageFormat::Png);
            if reader.into_dimensions().map_err(io::Error::other)? != (1536, 1024) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
                .map_err(io::Error::other)?;
            let frames = dir.join("frames");
            fs::create_dir_all(&frames)?;
            let out = frames
                .join(temp.file_name().unwrap())
                .with_extension("webp");
            image.save(out).map_err(io::Error::other)?;
        } else {
            fs::create_dir(dir.join("terminal"))?;
            fs::rename(&temp, super::path(dir, &item.id, true))?;
            continue;
        }
        fs::remove_file(temp)?;
    }
    let bytes = item.size_in(dir).ok_or(io::ErrorKind::InvalidData)?;
    fs::File::create_new(dir.join(".canvastty"))?;
    active(progress)?;
    if repair {
        // Keep the damaged copy intact, including any files the user added.
        let backup = dir.with_extension("previous");
        fs::rename(&dest, &backup)?;
        if let Err(e) = fs::rename(dir, &dest) {
            fs::rename(backup, dest)?;
            return Err(e);
        }
    } else {
        fs::rename(dir, dest)?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::super::library::{INDEX, entry};
    use super::*;

    #[test]
    fn incomplete_cancelled_or_invalid_transfers_leave_no_partial_theme() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let p = Progress::default();
        let item = entry("alpine-dawn").unwrap();
        for corrupt in [false, true] {
            let err = install(
                root,
                item,
                &p,
                |_, f, n, h, p| {
                    let data = vec![0; if corrupt { n as usize } else { 1 }];
                    transfer::verify(&data[..], f, n, h, p)
                },
                |_| unreachable!(),
            )
            .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
            assert_eq!(root.read_dir().unwrap().count(), 0);
        }
        let err = install(
            root,
            item,
            &p,
            |_, _, _, _, p| {
                p.stop.store(true, Ordering::Release);
                Ok(())
            },
            |_| unreachable!(),
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        assert_eq!(root.read_dir().unwrap().count(), 0);
    }

    #[test]
    fn a_repair_preserves_user_files_and_skips_unmanaged_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let item = entry("alpine-dawn").unwrap();
        let dir = directory(tmp.path(), &item.id);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("note"), "mine").unwrap();
        let p = Progress::default();
        let attempt = || {
            install(
                tmp.path(),
                item,
                &p,
                |_, _, _, _, _| Err(io::ErrorKind::Interrupted.into()),
                |_| unreachable!(),
            )
        };
        assert_eq!(attempt().unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        fs::File::create(dir.join(".canvastty")).unwrap();
        assert_eq!(attempt().unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert_eq!(fs::read(dir.join("note")).unwrap(), b"mine");
        let contents = super::super::BUNDLED[0].3;
        let fake:Theme=serde_json::from_value(serde_json::json!({"id":item.id,"files":[["alpine-dawn.webp",contents.len(),hex::encode(Sha256::digest(contents))]],"preview":[0,0]})).unwrap();
        install(
            tmp.path(),
            &fake,
            &p,
            |_, f, n, h, p| transfer::verify(contents, f, n, h, p),
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(fake.size_in(&dir), Some(contents.len() as u64));
        let backup = fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .find(|f| f.path().extension().is_some_and(|s| s == "previous"))
            .unwrap();
        assert_eq!(fs::read(backup.path().join("note")).unwrap(), b"mine");
    }

    #[test]
    #[ignore = "reads the pinned upstream assets or explicitly requests them over HTTPS"]
    fn complete_official_catalogue() {
        let src = std::env::var_os("CANVASTTY_TEST_REFERENCE").map(std::path::PathBuf::from);
        let network = std::env::var_os("CANVASTTY_TEST_DOWNLOAD_THEMES").is_some();
        assert!(src.is_some() || network);
        let tmp = tempfile::tempdir().unwrap();
        let client = client();
        let p = Progress::default();
        for item in INDEX.iter() {
            let dest = directory(tmp.path(), &item.id);
            let copy = |name: &str, f: &mut fs::File, n, h: &str, p: &Progress| {
                if network {
                    fetch(&client, name, f, n, h, p)
                } else {
                    transfer::verify(
                        fs::File::open(src.as_ref().unwrap().join(name))?,
                        f,
                        n,
                        h,
                        p,
                    )
                }
            };
            if item.id.starts_with("frame:") {
                for (name, n, h) in &item.files {
                    copy(name, &mut tempfile::tempfile().unwrap(), *n, h, &p).unwrap();
                }
                continue;
            }
            let size = install(tmp.path(), item, &p, copy, |_| unreachable!())
                .unwrap_or_else(|e| panic!("{}: {e}", item.id));
            assert_eq!(item.size_in(&dest), Some(size));
            assert_eq!(
                install(
                    tmp.path(),
                    item,
                    &p,
                    |_, _, _, _, _| unreachable!(),
                    |_| unreachable!()
                )
                .unwrap(),
                size
            );
            assert!(super::super::path(&dest, &item.id, !item.id.starts_with("pixel:")).is_file());
        }
        assert_eq!(p.received.load(Ordering::Acquire), 121_216_900);
    }
}
