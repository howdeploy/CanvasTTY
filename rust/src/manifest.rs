pub(crate) mod browser;
mod cards;
pub(crate) mod environments;
pub(crate) mod launch;
pub(crate) mod modules;
mod tools;
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
};

const MANIFEST: &str = "canvastty.plugin.json";
const MAX_ENTRIES: usize = 500;
pub const MAX_MANIFEST: u64 = 128 * 1024;
const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_TOTAL: u64 = 25 * 1024 * 1024;

fn err(message: impl std::fmt::Display) -> String {
    message.to_string()
}

/// Validate a local CanvasTTY plugin directory without executing its contents.
pub fn check(root: &Path) -> Result<Value, String> {
    let root = checked_root(root)?;
    let mut total = 0u64;
    let mut count = 0usize;
    scan(&root, &root, &mut count, &mut total)?;
    let preferred = root.join("metadata").join(MANIFEST);
    let manifest_path = if preferred.try_exists().map_err(err)? {
        preferred
    } else {
        root.join(MANIFEST)
    };
    let bytes = read_checked(&root, &manifest_path, MAX_MANIFEST)?;
    let value = parse(&bytes)?;
    modules::verify(&root, &value)?;
    let contributions = value["contributions"]
        .as_array()
        .ok_or("contributions must be an array")?;
    for contribution in contributions
        .iter()
        .chain(value["services"].as_array().into_iter().flatten())
        .chain(value["hooks"].as_array().into_iter().flatten())
    {
        let entry = contribution["entry"]
            .as_str()
            .ok_or("contribution entry must be a string")?;
        let _ = resource(&root, entry)?;
        if let Some(icon) = contribution.get("icon").and_then(Value::as_str) {
            let _ = resource(&root, icon)?;
        }
    }
    Ok(value)
}

/// Read one bounded regular file beneath a plugin root.
pub fn resource(root: &Path, relative: &str) -> Result<Vec<u8>, String> {
    let root = checked_root(root)?;
    let rel = safe_relative(relative)?;
    let path = root.join(rel);
    read_checked(&root, &path, MAX_FILE)
}

fn checked_root(root: &Path) -> Result<PathBuf, String> {
    let meta = fs::symlink_metadata(root).map_err(err)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("plugin root must be a real directory".into());
    }
    fs::canonicalize(root).map_err(err)
}

pub(crate) fn safe_relative(s: &str) -> Result<PathBuf, String> {
    if s.is_empty()
        || s.contains([':', '%', '?', '#'])
        || s.chars().any(char::is_control)
        || s.contains('\\')
        || s.starts_with('/')
        || s.starts_with("//")
        || s.as_bytes().get(1) == Some(&b':')
    {
        return Err("path must be a safe relative path".into());
    }
    let p = Path::new(s);
    let mut clean = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(part) if !part.is_empty() => clean.push(part),
            _ => return Err("path traversal or non-relative path rejected".into()),
        }
    }
    if clean.as_os_str().is_empty() {
        return Err("empty path".into());
    }
    Ok(clean)
}

fn read_checked(root: &Path, path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    if !path.starts_with(root) {
        return Err("path outside plugin root".into());
    }
    let rel = path.strip_prefix(root).map_err(err)?;
    let mut cursor = root.to_path_buf();
    for component in rel.components() {
        cursor.push(component);
        let meta = fs::symlink_metadata(&cursor).map_err(err)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err("reparse points are not allowed".into());
            }
        }
        if meta.file_type().is_symlink() {
            return Err("symlinks are not allowed".into());
        }
        if cursor != path && !meta.is_dir() {
            return Err("path parent is not a directory".into());
        }
    }
    let meta = fs::symlink_metadata(path).map_err(err)?;
    if !meta.is_file() || meta.len() > limit {
        return Err("not a regular file or file exceeds size limit".into());
    }
    use std::io::Read;
    let mut data = Vec::new();
    fs::File::open(path)
        .map_err(err)?
        .take(limit + 1)
        .read_to_end(&mut data)
        .map_err(err)?;
    if data.len() as u64 > limit {
        return Err("file exceeds size limit".into());
    }
    Ok(data)
}

fn scan(root: &Path, dir: &Path, count: &mut usize, total: &mut u64) -> Result<(), String> {
    for item in fs::read_dir(dir).map_err(err)? {
        let item = item.map_err(err)?;
        *count += 1;
        if *count > MAX_ENTRIES {
            return Err("plugin contains more than 500 entries".into());
        }
        let path = item.path();
        let meta = fs::symlink_metadata(&path).map_err(err)?;
        let ty = meta.file_type();
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err("reparse points are not allowed".into());
            }
        }
        if ty.is_symlink() {
            return Err("symlinks and junctions are not allowed".into());
        }
        if ty.is_dir() {
            scan(root, &path, count, total)?;
        } else if ty.is_file() {
            if meta.len() > MAX_FILE {
                return Err("file exceeds 8 MiB".into());
            }
            *total = total
                .checked_add(meta.len())
                .ok_or("plugin size overflow")?;
            if *total > MAX_TOTAL {
                return Err("plugin exceeds 25 MiB".into());
            }
            if !path.starts_with(root) {
                return Err("path outside plugin root".into());
            }
        } else {
            return Err("device or special files are not allowed".into());
        }
    }
    Ok(())
}

pub(crate) fn valid_id(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.is_ascii()
        && s.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'_' || b == b'-'
        })
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.as_bytes().last().unwrap().is_ascii_alphanumeric()
        && !s.contains("..")
}
fn text<'a>(v: &'a Value, key: &str, min: usize, max: usize) -> Result<&'a str, String> {
    let s = v
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{key} must be a string"))?;
    if !(min..=max).contains(&s.trim().encode_utf16().count()) {
        return Err(format!("invalid {key} length"));
    }
    Ok(s)
}
pub fn parse(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() as u64 > MAX_MANIFEST {
        return Err("Plugin manifest exceeds 128 KiB".into());
    }
    let v = serde_json::from_slice(bytes).map_err(err)?;
    validate_manifest(&v)?;
    Ok(v)
}

pub fn semver(s: &str, allow_build: bool) -> Option<[u32; 3]> {
    fn suffix(s: &str) -> bool {
        !s.is_empty()
            && s.bytes()
                .all(|v| v.is_ascii_alphanumeric() || matches!(v, b'.' | b'-'))
    }
    let mut input = s.trim();
    if let Some((head, build)) = input.split_once('+') {
        if !allow_build || !suffix(build) {
            return None;
        }
        input = head;
    }
    if let Some((head, pre)) = input.split_once('-') {
        if !suffix(pre) {
            return None;
        }
        input = head;
    }
    crate::about::version(input)
}

fn permissions(perms: &Value) -> Result<(), String> {
    let a = perms.as_array().ok_or("permissions must be an array")?;
    if a.len() > 32 {
        return Err("too many permissions".into());
    }
    let known = [
        "storage",
        "secrets",
        "sessions:read",
        "limits:read",
        "launcher:open",
        "external:open",
        "browser:open",
        "media:library",
        "files:read",
        "playlists:read",
        "playlists:write",
        "hermes:hud",
        "desktop:embed",
        "network",
        "launch:contribute",
        "environment:provide",
        "decision:provide",
        "tools:agents",
        "sessions:events",
        "sessions:read-screen",
        "sessions:launch",
        "sessions:control",
        "sessions:control-any",
        "cards:decorate",
        "browser:engine",
    ];
    let mut seen = HashSet::new();
    for p in a {
        let s = p.as_str().ok_or("permission must be string")?;
        if !known.contains(&s) || !seen.insert(s) {
            return Err("unknown or duplicate permission".into());
        }
    }
    Ok(())
}
fn validate_manifest(v: &Value) -> Result<(), String> {
    let o = v.as_object().ok_or("manifest must be an object")?;
    let allowed: HashSet<&str> = [
        "apiVersion",
        "id",
        "name",
        "version",
        "description",
        "description.ru",
        "description.en",
        "icon",
        "author",
        "homepage",
        "platforms",
        "minHostVersion",
        "permissions",
        "modules",
        "coreFiles",
        "settingsContribution",
        "hooks",
        "contributions",
        "services",
    ]
    .into_iter()
    .collect();
    if o.keys().any(|k| !allowed.contains(k.as_str())) {
        return Err("unknown or executable manifest field".into());
    }
    if !matches!(v["apiVersion"].as_u64(), Some(1 | 2)) {
        return Err("only apiVersion 1 or 2 static plugins are supported".into());
    }
    let id = text(v, "id", 3, 80)?;
    if id == "host"
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
        || !id.as_bytes()[0].is_ascii_alphanumeric()
        || !id.as_bytes().last().unwrap().is_ascii_alphanumeric()
        || id.contains("..")
    {
        return Err("invalid plugin id".into());
    }
    for (key, min, max) in [
        ("name", 1, 80),
        ("version", 1, 40),
        ("description", 1, 2000),
    ] {
        text(v, key, min, max)?;
    }
    semver(v["version"].as_str().unwrap(), false).ok_or("invalid semantic version")?;
    if let Some(platforms) = v.get("platforms") {
        let mut seen = HashSet::new();
        for item in platforms.as_array().ok_or("platforms must be an array")? {
            let name = item.as_str().ok_or("invalid platform")?;
            if !(1..=32).contains(&name.len())
                || name.starts_with('-')
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || !seen.insert(name)
            {
                return Err("invalid or duplicate platform".into());
            }
        }
        if !seen.contains("canvastty") {
            return Err("Plugin does not support CanvasTTY".into());
        }
    }
    if let Some(min) = v.get("minHostVersion") {
        min.as_str()
            .and_then(|s| semver(s, true))
            .ok_or("invalid minimum CanvasTTY version")?;
    }
    for k in ["description.ru", "description.en"] {
        if v.get(k).is_some() {
            text(v, k, 1, 2000)?;
        }
    }
    if v.get("homepage").is_some() {
        let link = url::Url::parse(text(v, "homepage", 1, 300)?).map_err(err)?;
        if !matches!(link.scheme(), "http" | "https") {
            return Err("expected HTTP(S) homepage".into());
        }
    }
    if let Some(icon) = v.get("icon") {
        let s = icon.as_str().ok_or("icon must be string")?;
        safe_relative(s)?;
    }
    if let Some(author) = v.get("author")
        && author
            .as_str()
            .is_none_or(|s| s.is_empty() || s.len() > 120)
    {
        return Err("invalid author".into());
    }
    permissions(&v["permissions"])?;
    modules::validate(v)?;
    let combined;
    let v = if let Some(list) = v["modules"].as_array() {
        let ids = list
            .iter()
            .filter_map(|m| m["id"].as_str().map(String::from))
            .collect::<Vec<_>>();
        combined = modules::selected(v.clone(), &ids);
        &combined
    } else {
        v
    };
    let mut count = 0;
    if let Some(raw) = v.get("services") {
        let services = raw.as_array().ok_or("services must be an array")?;
        if v["apiVersion"] != 2 || !(1..=8).contains(&services.len()) {
            return Err("one to eight services require apiVersion 2".into());
        }
        count = services.len();
        browser::validate(services, &v["permissions"])?;
        let mut has_launch = false;
        let mut has_decide = false;
        let mut card_action_ids = HashSet::new();
        let mut env_ids = HashSet::new();
        let mut tool_names = HashSet::new();
        let mut names = HashSet::new();
        for item in services {
            let fields = item.as_object().ok_or("invalid service")?;
            if fields.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "id" | "title"
                        | "description"
                        | "entry"
                        | "launch"
                        | "decide"
                        | "tools"
                        | "environments"
                        | "cardActions"
                        | "module"
                        | "browserEngine"
                )
            }) {
                return Err("unsupported service capability".into());
            }
            if let Some(list) = item.get("tools") {
                if !v["permissions"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|p| p == "tools:agents"))
                {
                    return Err("Plugin tools require tools:agents".into());
                }
                tools::validate(list, &mut tool_names)?;
            }
            if let Some(kinds) = item.get("environments") {
                if !v["permissions"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|p| p == "environment:provide"))
                {
                    return Err("Environment service requires environment:provide".into());
                }
                environments::validate(kinds, &mut env_ids)?;
            }
            if let Some(actions) = item.get("cardActions") {
                if !v["permissions"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|p| p == "cards:decorate"))
                {
                    return Err("Card actions require cards:decorate".into());
                }
                cards::validate(actions, &mut card_action_ids)?;
            }
            if let Some(rule) = item.get("decide") {
                if has_decide
                    || !v["permissions"]
                        .as_array()
                        .is_some_and(|items| items.iter().any(|p| p == "decision:provide"))
                {
                    return Err("Expected a single decision:provide service".into());
                }
                let row = rule.as_object().ok_or("Invalid plugin decision service")?;
                if row
                    .keys()
                    .any(|k| !matches!(k.as_str(), "events" | "appliesTo" | "timeoutMs"))
                    || rule["events"].as_array().is_none_or(|events| {
                        events.is_empty() || events.iter().any(|e| e != "pre-tool")
                    })
                    || row
                        .get("timeoutMs")
                        .is_some_and(|ms| ms.as_u64().is_none_or(|t| !(1000..=60_000).contains(&t)))
                    || row.get("appliesTo").is_some_and(|apps| {
                        apps.as_array().is_none_or(|a| {
                            a.is_empty()
                                || a.iter().any(|name| {
                                    !crate::agents::KINDS.iter().any(|&k| {
                                        name == &crate::workspace::APPS[k].to_ascii_lowercase()
                                    })
                                })
                        })
                    })
                {
                    return Err("Invalid plugin tool check settings".into());
                }
                has_decide = true;
            }
            if let Some(launch) = item.get("launch") {
                if has_launch
                    || !v["permissions"]
                        .as_array()
                        .is_some_and(|items| items.iter().any(|p| p == "launch:contribute"))
                {
                    return Err(
                        "Only one service with launch:contribute may define launch fields".into(),
                    );
                }
                launch::Launch::read(launch)?;
                has_launch = true;
            }
            let id = text(item, "id", 1, 64)?;
            if !valid_id(id, 64) || !names.insert(id) {
                return Err("duplicate or invalid service id".into());
            }
            text(item, "title", 1, 80)?;
            if fields.contains_key("description") {
                text(item, "description", 1, 240)?;
            }
            let entry = safe_relative(text(item, "entry", 1, 180)?)?;
            if !matches!(
                entry.extension().and_then(|v| v.to_str()),
                Some("js" | "mjs" | "cjs")
            ) {
                return Err("expected a bundled JavaScript service".into());
            }
        }
    }
    let cs = v["contributions"]
        .as_array()
        .ok_or("contributions must be an array")?;
    if (count == 0 && cs.is_empty() && v.get("hooks").is_none()) || cs.len() > 32 {
        return Err("one to 32 contributions required".into());
    }
    let mut ids = HashSet::new();
    for c in cs {
        let co = c.as_object().ok_or("contribution must be object")?;
        if co.keys().any(|k| {
            ![
                "id",
                "kind",
                "title",
                "description",
                "entry",
                "icon",
                "module",
                "defaultSize",
                "minSize",
            ]
            .contains(&k.as_str())
        }) {
            return Err("unknown contribution field".into());
        }
        let cid = text(c, "id", 1, 64)?;
        if !valid_id(cid, 64) || !ids.insert(cid) {
            return Err("invalid or duplicate contribution id".into());
        }
        let kind = text(c, "kind", 1, 32)?;
        if !["home-widget", "canvas-app", "window"].contains(&kind) {
            return Err("unsupported contribution kind".into());
        }
        text(c, "title", 1, 80)?;
        if let Some(d) = c.get("description")
            && d.as_str().is_none_or(|s| s.is_empty() || s.len() > 240)
        {
            return Err("invalid contribution description".into());
        }
        let entry = text(c, "entry", 1, 180)?;
        if !entry.ends_with(".html") {
            return Err("only static HTML entries are allowed".into());
        }
        safe_relative(entry)?;
        let size = c
            .get("defaultSize")
            .and_then(Value::as_object)
            .ok_or("defaultSize required")?;
        let keys: &[&str] = if kind == "home-widget" {
            &["columns", "rows"]
        } else {
            &["width", "height"]
        };
        if size.keys().any(|k| !keys.contains(&k.as_str()))
            || keys.iter().any(|k| !size.contains_key(*k))
        {
            return Err("invalid defaultSize".into());
        }
        if kind == "home-widget" {
            for k in keys {
                let n = size[*k].as_u64().ok_or("invalid widget size")?;
                if n == 0 || n > 48 {
                    return Err("invalid widget size".into());
                }
            }
        } else {
            for k in keys {
                let n = size[*k].as_f64().ok_or("invalid window size")?;
                if !(320.0..=1600.0).contains(&n) && *k == "width"
                    || !(220.0..=1100.0).contains(&n) && *k == "height"
                {
                    return Err("invalid window size".into());
                }
            }
        }
    }
    Ok(())
}
pub type Snapshot = std::collections::BTreeMap<String, Vec<u8>>;
pub fn snapshot(root: &Path) -> Result<(String, Snapshot), String> {
    use sha2::{Digest, Sha256};
    let root = checked_root(root)?;
    let mut hash = Sha256::new();
    let mut files = Snapshot::new();
    let mut stack = vec![root.clone()];
    let mut used = 0;
    let mut count = 0;
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir).map_err(err)? {
            count += 1;
            if count > MAX_ENTRIES {
                return Err("Слишком много файлов".into());
            }
            let path = entry.map_err(err)?.path();
            let ty = fs::symlink_metadata(&path).map_err(err)?.file_type();
            if ty.is_dir() {
                if !fs::canonicalize(&path).map_err(err)?.starts_with(&root) {
                    return Err("Путь вне плагина".into());
                }
                stack.push(path);
            } else if ty.is_file() {
                let name = path
                    .strip_prefix(&root)
                    .map_err(err)?
                    .to_str()
                    .ok_or("UTF-8")?
                    .replace('\\', "/");
                let data = resource(&root, &name)?;
                used += data.len() as u64;
                if used > MAX_TOTAL {
                    return Err("Превышен объём плагина".into());
                }
                if files.insert(name, data).is_some() {
                    return Err("Повторяющийся ресурс".into());
                }
            } else {
                return Err("Необычный тип файла".into());
            }
        }
    }
    for (name, data) in &files {
        hash.update((name.len() as u64).to_be_bytes());
        hash.update(name.as_bytes());
        hash.update((data.len() as u64).to_be_bytes());
        hash.update(data);
    }
    Ok((format!("{:x}", hash.finalize()), files))
}
pub fn digest(root: &Path) -> Result<String, String> {
    snapshot(root).map(|(digest, _)| digest)
}
#[test]
fn changing_assets_invalidates_script_permission() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("test.js");
    fs::write(&f, b"example").unwrap();
    let (first, cache) = snapshot(tmp.path()).unwrap();
    fs::write(&f, b"updated").unwrap();
    assert_ne!(first, digest(tmp.path()).unwrap());
    assert_eq!(cache["test.js"], b"example");
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn metadata_and_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        let path = p.join(MANIFEST);
        let mut metadata = json!({"apiVersion":1,"id":"test.app","name":"Test","version":"0.0.1","description":"demo","permissions":[],"contributions":[{"id":"card","kind":"canvas-app","title":"Card","entry":"start.html","defaultSize":{"width":460,"height":300}}]});
        fs::write(&path, metadata.to_string()).unwrap();
        fs::write(p.join("start.html"), "hello").unwrap();
        assert_eq!(check(p).unwrap(), metadata);
        for (field, value) in [
            ("id", json!("host")),
            ("version", json!("1.0.0-")),
            ("version", json!("1..0")),
            ("name", json!("   ")),
            ("minHostVersion", json!("1.0")),
            ("platforms", json!([])),
            ("platforms", json!(["foreign"])),
            ("platforms", json!(["canvastty", "canvastty"])),
            ("platforms", json!(["canvastty", " invalid"])),
            ("homepage", json!("file:///local")),
        ] {
            let mut invalid = metadata.clone();
            invalid[field] = value;
            assert!(
                validate_manifest(&invalid).is_err(),
                "accepted {}",
                invalid[field]
            );
        }
        let mut compatible = metadata.clone();
        compatible["minHostVersion"] = json!("2.2.2-beta+1");
        compatible["platforms"] = json!(["extra", "canvastty"]);
        validate_manifest(&compatible).unwrap();
        fs::write(&path, format!("{}{}", metadata, " ".repeat(128 * 1024))).unwrap();
        assert!(check(p).is_err());
        fs::write(&path, metadata.to_string()).unwrap();
        for unsafe_name in [
            "..",
            "../file",
            "/file",
            "C:\\windows",
            "%2e%2e/file",
            "start.html:more",
        ] {
            assert!(resource(p, unsafe_name).is_err())
        }
        metadata["services"] = json!([]);
        fs::write(&path, metadata.to_string()).unwrap();
        assert!(check(p).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&path, p.join("link")).unwrap();
            assert!(resource(p, "link").is_err())
        }
    }
    #[test]
    fn caps_single_asset() {
        let d = tempfile::tempdir().unwrap();
        let f = fs::File::create(d.path().join("big")).unwrap();
        f.set_len(MAX_FILE + 1).unwrap();
        assert!(resource(d.path(), "big").is_err());
    }
    #[test]
    #[ignore = "requires upstream examples"]
    fn original_kit() {
        let path = std::path::PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap())
            .parent()
            .unwrap()
            .join("examples/plugins/studio-kit");
        assert_eq!(check(&path).unwrap()["id"], "com.example.studio-kit")
    }
}

#[test]
#[ignore = "requires the original CanvasTTY v2.2.2 examples"]
fn original_plugin_manifest_set() {
    let root = PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap())
        .parent()
        .unwrap()
        .join("examples/plugins");
    let mut count = 0;
    for folder in fs::read_dir(root)
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().is_dir())
    {
        let path = folder.path();
        let value = check(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(value["id"].is_string());
        count += 1;
    }
    assert_eq!(count, 11)
}
