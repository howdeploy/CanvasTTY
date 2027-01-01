#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
pub(crate) mod hud;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn root() -> Option<PathBuf> {
    std::env::var_os("HERMES_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| directories::BaseDirs::new().map(|d| d.home_dir().join(".hermes")))
}
pub(crate) fn valid_profile_name(name: &str) -> bool {
    name.len() <= 64
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !matches!(name, "hermes" | "test" | "tmp" | "root" | "sudo")
}
fn available(root: &Path, name: &str) -> bool {
    if name == "default" {
        return true;
    }
    if !valid_profile_name(name) {
        return false;
    }
    let base = root.join("profiles");
    let dir = base.join(name);
    if !dir.is_dir()
        || base
            .join(".deleted")
            .join(name)
            .try_exists()
            .unwrap_or(true)
    {
        return false;
    }
    [
        "config.yaml",
        ".env",
        "SOUL.md",
        "profile.yaml",
        "auth.json",
        "state.db",
    ]
    .iter()
    .any(|marker| {
        fs::symlink_metadata(dir.join(marker)).is_ok_and(|m| m.is_file() || m.is_symlink())
    })
}
pub fn names() -> Vec<String> {
    let mut items = vec!["default".to_owned()];
    if let Some(root) = root()
        && let Ok(list) = fs::read_dir(root.join("profiles"))
    {
        for file in list.flatten().take(512) {
            if let Some(name) = file.file_name().to_str()
                && name != "default"
                && available(&root, name)
            {
                items.push(name.into());
            }
        }
    }
    items[1..].sort();
    items
}
pub fn profile_home(name: &str) -> Result<Option<PathBuf>, String> {
    if name.is_empty() {
        return Ok(None);
    }
    let root = root().ok_or("Нет каталога Hermes")?;
    if !available(&root, name) {
        return Err("Выбранный профиль Hermes удалён или недоступен".into());
    }
    Ok(Some(if name == "default" {
        root
    } else {
        root.join("profiles").join(name)
    }))
}
#[test]
fn only_live_hermes_profiles_are_offered() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let base = root.join("profiles");
    for name in ["work", "tmp", "empty", "gone"] {
        fs::create_dir_all(base.join(name)).unwrap();
        if name != "empty" {
            fs::write(base.join(name).join("profile.yaml"), "profile").unwrap();
        }
    }
    fs::create_dir_all(base.join(".deleted/gone")).unwrap();
    assert!(available(root, "default"));
    assert!(available(root, "work"));
    for name in ["gone", "tmp", "../work", "empty", "", "bad name"] {
        assert!(!available(root, name));
    }
}
