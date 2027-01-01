//! The on-demand library lives outside installed applications, isolated per profile.
use super::*;
use std::{fs, path::Path};

#[derive(Deserialize)]
pub(super) struct Theme {
    pub id: String,
    pub files: Vec<(String, u64, String)>,
    preview: [usize; 2],
    frame: Option<[usize; 2]>,
}

pub(super) static INDEX: LazyLock<Vec<Theme>> = LazyLock::new(|| {
    serde_json::from_slice(include_bytes!("../../assets/theme-index.json")).unwrap()
});
pub(super) fn entry(id: &str) -> Option<&'static Theme> {
    INDEX.iter().find(|t| t.id == id)
}
pub(super) fn preview(id: &str, frame: bool) -> Option<Bytes> {
    let theme = entry(id)?;
    let [a, b] = if frame { theme.frame? } else { theme.preview };
    Some(Bytes::from_static(
        include_bytes!("../../assets/theme-previews.bin").get(a..b)?,
    ))
}
#[cfg(feature = "visual-tests")]
pub(super) static FIXTURE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
pub(super) fn base() -> Option<PathBuf> {
    #[cfg(feature = "visual-tests")]
    if let Some(dir) = FIXTURE.get() {
        return Some(dir.clone());
    }
    Some(crate::profile::data()?.join("theme-library"))
}
pub(super) fn directory(base: &Path, id: &str) -> PathBuf {
    base.join(id.replace(':', "-"))
}
pub(crate) fn live_root(id: &str) -> Option<PathBuf> {
    if !CANVAS.presets.iter().any(|p| p.id == id) {
        return None;
    }
    let local = directory(&base()?, id);
    if local.is_dir() {
        Some(local)
    } else {
        ROOT.clone()
    }
}
pub(crate) fn frame_path(stem: &str) -> Option<PathBuf> {
    let name = format!("frames/{stem}.webp");
    let id = crate::border::frame_group(stem)?;
    let local = directory(&base()?, &format!("frame:{id}")).join(&name);
    if local.is_file() {
        Some(local)
    } else {
        Some(ROOT.as_ref()?.join(name))
    }
}
pub(super) fn source(id: &str, terminal: bool) -> Option<PathBuf> {
    let item = items(terminal).iter().find(|p| p.id == id)?;
    let local = path(&directory(&base()?, &item.id), &item.id, terminal);
    if local.is_file() {
        return Some(local);
    }
    Some(path(ROOT.as_ref()?, &item.id, terminal))
}

fn bytes_of(path: &Path) -> Option<u64> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    if path.extension().is_some_and(|e| e == "webp") {
        // Check the RIFF length without decoding every frame when the gallery opens.
        let mut header = [0; 12];
        crate::material_text::regular(path)
            .ok()?
            .read_exact(&mut header)
            .ok()?;
        if &header[..4] != b"RIFF"
            || &header[8..] != b"WEBP"
            || u32::from_le_bytes(header[4..8].try_into().unwrap()) as u64 + 8 != meta.len()
        {
            return None;
        }
    }
    Some(meta.len())
}

impl Theme {
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.1).sum()
    }
    pub fn size_in(&self, root: &Path) -> Option<u64> {
        if !fs::symlink_metadata(root).ok()?.is_dir() {
            return None;
        }
        if let Some(uuid) = self.id.strip_prefix("pixel:") {
            let dir = root.join("live").join(uuid);
            let mut total = bytes_of(&dir.join("manifest.json"))?;
            let author = crate::wallpaper::author::by_skin(&self.id)?;
            for slot in ["canvas", "clock", "avatar"] {
                total += bytes_of(&root.join(author["slots"][slot]["path"].as_str()?))?;
            }
            let mut slots = [false; 9];
            for file in fs::read_dir(dir).ok()? {
                let file = file.ok()?.path();
                if let Some(slot) = crate::border::pack::slot(&file).filter(|i| *i < 9) {
                    total += bytes_of(&file)?;
                    slots[slot] = true;
                }
            }
            slots.into_iter().all(|v| v).then_some(total)
        } else if self.id.starts_with("frame:") {
            self.files
                .iter()
                .map(|(name, ..)| {
                    bytes_of(
                        &root
                            .join("frames")
                            .join(Path::new(name).file_name()?)
                            .with_extension("webp"),
                    )
                })
                .sum()
        } else {
            let size = bytes_of(&path(root, &self.id, true))?;
            (size == self.files[0].1).then_some(size)
        }
    }
    pub fn installed(&self, base: Option<&Path>) -> Option<u64> {
        base.and_then(|b| self.size_in(&directory(b, &self.id)))
            .or_else(|| ROOT.as_deref().and_then(|root| self.size_in(root)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_partial_or_truncated_set_is_not_installed() {
        let root = tempfile::tempdir().unwrap();
        let frames = root.path().join("frames");
        fs::create_dir(&frames).unwrap();
        let t = entry("frame:sakura").unwrap();
        let mut path = PathBuf::new();
        for (file, ..) in &t.files {
            assert!(t.size_in(root.path()).is_none());
            path = frames
                .join(Path::new(file).file_name().unwrap())
                .with_extension("webp");
            fs::write(&path, BUNDLED[0].3).unwrap();
        }
        assert_eq!(
            t.size_in(root.path()),
            Some((BUNDLED[0].3.len() * t.files.len()) as u64)
        );
        fs::write(&path, &BUNDLED[0].3[..16]).unwrap();
        assert!(t.size_in(root.path()).is_none());
    }

    #[test]
    fn sizes_previews_and_sources_are_complete_without_network() {
        let mut ids = std::collections::HashSet::new();
        let mut files = std::collections::HashSet::new();
        for t in INDEX.iter() {
            assert!(ids.insert(t.id.replace(':', "-")));
            assert!(
                t.id.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_:".contains(&b))
            );
            for (name, len, hash) in &t.files {
                assert!(files.insert(name));
                assert!(name.starts_with("src/renderer/src/") || name.starts_with("assets/"));
                assert!(!name.contains("..") && !name.contains('\\'));
                assert!((1..=32 * 1024 * 1024).contains(len));
                assert_eq!(hex::decode(hash).unwrap().len(), 32);
            }
            for frame in [true, false] {
                if frame && !t.id.starts_with("pixel:") {
                    continue;
                }
                let b = preview(&t.id, frame).unwrap();
                assert_eq!(image::load_from_memory(&b).unwrap().width(), 168);
            }
        }
        assert_eq!((ids.len(), files.len()), (155, 214));
        assert_eq!(INDEX.iter().map(Theme::bytes).sum::<u64>(), 121_216_900);
        assert!(
            terminals()
                .iter()
                .all(|p| p.id == "night-coast" || entry(&p.id).is_some())
        );
        assert!(CANVAS.presets.iter().all(|p| entry(&p.id).is_some()));
        assert!(
            BUNDLED
                .iter()
                .all(|w| entry(&format!("frame:{}", w.0)).is_some())
        );
        assert!(source("../file", true).is_none());
    }
}
