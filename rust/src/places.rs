use eframe::egui::Context;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

pub struct Place {
    pub path: PathBuf,
    pub labels: [String; 2],
}
#[derive(Default)]
pub struct Places(Option<Arc<OnceLock<Vec<Place>>>>);
impl Places {
    pub fn get(&mut self, ctx: &Context) -> &[Place] {
        let slot = self.0.get_or_insert_with(|| {
            // Mounted volumes and redirected Windows folders can block.
            let data = Arc::new(OnceLock::new());
            let slot = data.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = slot.set(locations());
                ctx.request_repaint();
            });
            data
        });
        slot.get().map_or(&[], Vec::as_slice)
    }
}

fn add(out: &mut Vec<Place>, path: &Path, labels: [&str; 2]) {
    if path.is_dir() && !out.iter().any(|s| s.path == path) {
        out.push(Place {
            path: path.to_owned(),
            labels: labels.map(str::to_owned),
        });
    }
}
fn personal(out: &mut Vec<Place>, home: &Path, desktop: Option<&Path>, downloads: Option<&Path>) {
    add(out, home, ["Домой", "Home"]);
    for (known, label) in [
        (desktop, ["Рабочий стол", "Desktop"]),
        (downloads, ["Загрузки", "Downloads"]),
    ] {
        if let Some(path) = known.filter(|p| *p != home && p.is_dir()) {
            add(out, path, label);
        } else {
            add(out, &home.join(label[1]), label);
        }
    }
}
fn locations() -> Vec<Place> {
    let mut out = Vec::new();
    if let Some(user) = directories::UserDirs::new() {
        personal(
            &mut out,
            user.home_dir(),
            user.desktop_dir(),
            user.download_dir(),
        );
    } else if let Some(user) = directories::BaseDirs::new() {
        personal(&mut out, user.home_dir(), None, None);
    }
    #[cfg(windows)]
    {
        let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
        for drive in b'A'..=b'Z' {
            if mask & (1 << (drive - b'A')) == 0 {
                continue;
            }
            let label = format!("{}:", char::from(drive));
            add(&mut out, Path::new(&format!("{label}\\")), [&label; 2]);
        }
    }
    #[cfg(target_os = "macos")]
    {
        add(&mut out, Path::new("/"), ["Macintosh HD"; 2]);
        if let Ok(names) = std::fs::read_dir("/Volumes") {
            for item in names.flatten() {
                // macOS also lists the startup disk as a symlink to /.
                if item.path().read_link().as_deref().ok() == Some(Path::new("/")) {
                    continue;
                }
                let name = item.file_name();
                let label = name.to_string_lossy();
                add(&mut out, &item.path(), [&label; 2]);
            }
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    add(&mut out, Path::new("/"), ["Filesystem"; 2]);
    out
}

pub fn display(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(share) = raw.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{share}");
        }
        if let Some(drive) = raw
            .strip_prefix(r"\\?\")
            .filter(|p| p.as_bytes().get(1) == Some(&b':'))
        {
            return drive.to_owned();
        }
    }
    raw.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regression_localized_folders_omit_missing_and_duplicate_places() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        let desktop = home.join("Рабочий стол");
        let mut out = vec![];
        std::fs::create_dir(&desktop).unwrap();
        personal(&mut out, home, Some(&desktop), Some(home));
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].labels, ["Домой", "Home"]);
        assert_eq!(out[1].path, desktop);
        std::fs::create_dir(home.join("Downloads")).unwrap();
        personal(&mut out, home, Some(&desktop), None);
        assert_eq!(out.len(), 3);
        assert_eq!(out[2].labels, ["Загрузки", "Downloads"]);
    }
    #[test]
    fn regression_platform_root() {
        let list = locations();
        #[cfg(target_os = "macos")]
        assert_eq!(
            list.iter()
                .filter(|p| p.path == Path::new("/")
                    || p.path.read_link().as_deref().ok() == Some(Path::new("/")))
                .count(),
            1
        );
        #[cfg(windows)]
        {
            assert_eq!(display(Path::new(r"\\?\C:\One Two")), r"C:\One Two");
            assert_eq!(display(Path::new(r"\\?\UNC\host\file")), r"\\host\file");
            assert!(list.iter().any(|item| item.labels[0].ends_with(':')));
        }
        #[cfg(not(windows))]
        assert!(list.iter().any(|item| item.path == Path::new("/")));
    }
}
