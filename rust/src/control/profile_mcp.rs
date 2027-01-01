//! Shared Hermes and legacy Kimi MCP settings. Only the inserted bytes belong to our session.
pub(crate) mod runtime;
mod yaml;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak},
};

const CONFLICT: &str = "MCP configuration changed. Review the profile before another launch.";
const JOURNAL: &str = ".canvastty-rs-mcp.json";
const MAX: usize = 4 * 1024 * 1024;
static ACTIVE: LazyLock<Mutex<HashMap<PathBuf, Weak<Lease>>>> = LazyLock::new(Default::default);

fn newline(raw: &str) -> &'static str {
    if raw.contains("\r\n") { "\r\n" } else { "\n" }
}

fn without_insertion(raw: &str, addition: &str) -> Result<String, String> {
    let (before, after) = raw.split_once(addition).ok_or(CONFLICT)?;
    if addition.is_empty() || after.contains(addition) {
        return Err(CONFLICT.into());
    }
    // A line appended by someone else still needs the separator we supplied at EOF.
    let join = if addition.starts_with(['\n', '\r'])
        && addition.ends_with('\n')
        && !before.is_empty()
        && !before.ends_with('\n')
        && !after.is_empty()
        && !after.starts_with(['\r', '\n'])
    {
        newline(addition)
    } else {
        ""
    };
    Ok(format!("{before}{join}{after}"))
}

fn digest(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
        Ok(_) => {}
    }
    let file = crate::material_text::regular(path)?;
    if !crate::material_text::identity(&file)?.1 {
        return Err("Refusing to modify a shared profile file".into());
    }
    String::from_utf8(crate::material_text::read(file, MAX)?)
        .map(Some)
        .map_err(|e| e.to_string())
}
fn write(path: &Path, old: Option<&str>, value: &str) -> Result<(), String> {
    if value.len() > MAX {
        return Err("MCP configuration is too large".into());
    }
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or(CONFLICT)?)
        .map_err(|e| e.to_string())?;
    if old.is_some() {
        let perms = fs::symlink_metadata(path)
            .map_err(|e| e.to_string())?
            .permissions();
        file.as_file()
            .set_permissions(perms)
            .map_err(|e| e.to_string())?;
    }
    file.write_all(value.as_bytes())
        .and_then(|_| file.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    if read(path)?.as_deref() != old {
        return Err(CONFLICT.into());
    }
    if old.is_some() {
        file.persist(path).map_err(|e| e.to_string())?;
    } else {
        file.persist_noclobber(path).map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn parsed(raw: &str) -> Result<Value, String> {
    let value: Value = serde_yaml_ng::from_str(raw).map_err(|_| "Cannot read Hermes YAML")?;
    if value.is_null() {
        return Ok(serde_json::json!({}));
    }
    if !value.is_object() {
        return Err("Expected Hermes configuration mapping".into());
    }
    Ok(value)
}
fn merged(raw: &str, servers: &Value) -> Result<Value, String> {
    let mut data = parsed(raw)?;
    if data["mcp_servers"].is_null() {
        data["mcp_servers"] = serde_json::json!({});
    }
    let table = data["mcp_servers"].as_object_mut().ok_or(CONFLICT)?;
    let values = servers
        .as_object()
        .filter(|v| !v.is_empty())
        .ok_or(CONFLICT)?;
    for (name, server) in values {
        if !matches!(name.as_str(), "canvastty_agents" | "canvastty_browser")
            || table.contains_key(name)
        {
            return Err(CONFLICT.into());
        }
        table.insert(name.clone(), server.clone());
    }
    Ok(data)
}

#[derive(Serialize, Deserialize)]
struct Patch {
    #[serde(default)]
    kimi: bool,
    original: String,
    absent: bool,
    insertion: String,
    servers: Value,
}

impl Patch {
    fn kimi(old: Option<&str>, servers: &Value) -> Result<(Self, String), String> {
        let raw = old.unwrap_or_default();
        let expected = merge_json(raw, servers)?;
        let (offset, insertion) = if raw.trim().is_empty() {
            (raw.len(), expected.to_string())
        } else {
            let json: Value = serde_json::from_str(raw).map_err(|_| CONFLICT)?;
            let (offset, mut members) = if json.get("mcpServers").is_some() {
                let mut places = raw.match_indices("\"mcpServers\"");
                let (start, name) = places.next().ok_or(CONFLICT)?;
                if places.next().is_some() {
                    return Err(CONFLICT.into());
                }
                let tail = raw[start + name.len()..]
                    .trim_start()
                    .strip_prefix(':')
                    .ok_or(CONFLICT)?
                    .trim_start();
                if !tail.starts_with('{') {
                    return Err(CONFLICT.into());
                }
                let body = servers.to_string();
                (
                    raw.len() - tail.len() + 1,
                    body[1..body.len() - 1].to_string(),
                )
            } else {
                (
                    raw.find('{').ok_or(CONFLICT)? + 1,
                    format!("\"mcpServers\":{servers}"),
                )
            };
            if !raw[offset..].trim_start().starts_with('}') {
                members.push(',');
            }
            (offset, members)
        };
        let mut result = raw.to_string();
        result.insert_str(offset, &insertion);
        if serde_json::from_str::<Value>(&result).map_err(|_| CONFLICT)? != expected {
            return Err(CONFLICT.into());
        }
        Ok((
            Self {
                kimi: true,
                original: digest(raw),
                absent: old.is_none(),
                insertion,
                servers: servers.clone(),
            },
            result,
        ))
    }
    fn new(old: Option<&str>, servers: &Value) -> Result<(Self, String), String> {
        let raw = old.unwrap_or_default();
        let expected = merged(raw, servers)?;
        let (result, mut edits) = yaml::insert(raw, "mcp_servers", servers)?;
        if parsed(&result)? != expected || edits.len() != 1 {
            return Err(CONFLICT.into());
        }
        let added = edits.pop().ok_or(CONFLICT)?;
        Ok((
            Self {
                kimi: false,
                original: digest(raw),
                absent: old.is_none(),
                insertion: added,
                servers: servers.clone(),
            },
            result,
        ))
    }
}

fn merge_json(raw: &str, servers: &Value) -> Result<Value, String> {
    let mut config: Value = if raw.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(raw).map_err(|_| CONFLICT)?
    };
    let table = config
        .as_object_mut()
        .ok_or(CONFLICT)?
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or(CONFLICT)?;
    for (name, server) in servers
        .as_object()
        .filter(|s| !s.is_empty())
        .ok_or(CONFLICT)?
    {
        if !matches!(name.as_str(), "canvastty_browser" | "canvastty_agents")
            || table.insert(name.clone(), server.clone()).is_some()
        {
            return Err(CONFLICT.into());
        }
    }
    Ok(config)
}
fn profile_file(home: &Path, kimi: bool) -> PathBuf {
    home.join(if kimi { "mcp.json" } else { "config.yaml" })
}
fn recover(home: &Path) -> Result<(), String> {
    let journal = home.join(JOURNAL);
    let Some(record) = read(&journal)? else {
        return Ok(());
    };
    let patch: Patch = serde_json::from_str(&record).map_err(|_| CONFLICT)?;
    let file = profile_file(home, patch.kimi);
    if let Some(raw) = read(&file)?
        && digest(&raw) != patch.original
    {
        let restored = without_insertion(&raw, &patch.insertion)?;
        // Independent edits survive. Reject changes inside our block, rather than replacing the file from backup.
        let valid = if patch.kimi {
            merge_json(&restored, &patch.servers)?
                == serde_json::from_str::<Value>(&raw).map_err(|_| CONFLICT)?
        } else {
            merged(&restored, &patch.servers)? == parsed(&raw)?
        };
        if !valid {
            return Err(CONFLICT.into());
        }
        if patch.absent && restored.is_empty() {
            if read(&file)?.as_ref() != Some(&raw) {
                return Err(CONFLICT.into());
            }
            fs::remove_file(file).map_err(|e| e.to_string())?;
        } else {
            write(&file, Some(&raw), &restored)?;
        }
    }
    if read(&journal)?.as_ref() != Some(&record) {
        return Err(CONFLICT.into());
    }
    fs::remove_file(journal).map_err(|e| e.to_string())
}

// An fd may briefly be inherited by another thread's child between fork and exec.
// Release our advisory lock now, without waiting for every duplicate to close.
struct ProfileLock(fs::File);
impl Drop for ProfileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn lock(home: &Path) -> Result<ProfileLock, String> {
    profile_lock(home, ".canvastty-rs-mcp.lock")
}
fn profile_lock(home: &Path, name: &str) -> Result<ProfileLock, String> {
    let path = home.join(name);
    if path.is_symlink() {
        return Err(CONFLICT.into());
    }
    let file = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.try_lock()
        .map_err(|_| "A different CanvasTTY process is using this profile")?;
    Ok(ProfileLock(file))
}
pub(super) struct Lease {
    kimi: bool,
    home: PathBuf,
    servers: Value,
    _lock: ProfileLock,
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Err(error) = recover(&self.home) {
            eprintln!("Hermes MCP: {error}");
        }
    }
}
pub(super) fn acquire(home: &Path, servers: Value) -> Result<Arc<Lease>, String> {
    shared(home, servers, false)
}
pub(super) fn shared(home: &Path, servers: Value, kimi: bool) -> Result<Arc<Lease>, String> {
    fs::create_dir_all(home).map_err(|e| e.to_string())?;
    let home = home.canonicalize().map_err(|e| e.to_string())?;
    let mut active = ACTIVE.lock().map_err(|_| CONFLICT)?;
    active.retain(|_, lease| lease.strong_count() > 0);
    if let Some(lease) = active.get(&home).and_then(Weak::upgrade) {
        if lease.kimi != kimi || lease.servers != servers {
            return Err("Profile is already using a different set of CanvasTTY tools".into());
        }
        return Ok(lease);
    }
    let guard = lock(&home)?;
    recover(&home)?;
    let path = profile_file(&home, kimi);
    let old = read(&path)?;
    let (mut patch, modified) = if kimi {
        Patch::kimi(old.as_deref(), &servers)?
    } else {
        Patch::new(old.as_deref(), &servers)?
    };
    if !kimi && runtime::created_hermes_file(&home, &old) {
        patch.absent = true;
    }
    let doc = serde_json::to_string(&patch).map_err(|e| e.to_string())?;
    write(&home.join(JOURNAL), None, &doc)?;
    if let Err(error) = write(&path, old.as_deref(), &modified) {
        let _ = recover(&home);
        return Err(error);
    }
    let lease = Arc::new(Lease {
        kimi,
        home: home.clone(),
        servers,
        _lock: guard,
    });
    active.insert(home, Arc::downgrade(&lease));
    Ok(lease)
}

pub(super) fn kimi_home() -> Option<PathBuf> {
    std::env::var_os("KIMI_CODE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| directories::BaseDirs::new().map(|d| d.home_dir().join(".kimi-code")))
}
pub(super) fn recover_known() {
    runtime::recover_known();
    if let Some(home) = kimi_home()
        && home.join(JOURNAL).is_file()
        && let Ok(_lock) = lock(&home)
        && let Err(error) = recover(&home)
    {
        eprintln!("Kimi MCP: {error}");
    }
    for name in crate::hermes::names() {
        if let Ok(Some(home)) = crate::hermes::profile_home(&name)
            && home.join(JOURNAL).is_file()
            && let Ok(_lock) = lock(&home)
            && let Err(error) = recover(&home)
        {
            eprintln!("Hermes MCP: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({"canvastty_agents":{"command":"/fixture/программа","args":["--mcp-agents"],"enabled":true,"env":{"TOKEN":"${TOKEN}"}}})
    }
    #[test]
    fn last_session_restores_exact_yaml_and_shared_servers() {
        for text in [
            "",
            "# notes\nmodel: test",
            "model: abc\nmcp_servers:\n    other: {enabled: true}\n",
            "mcp_servers: {}\n",
            "mcp_servers: {other: {command: existing}}\n",
            "mcp_servers: # Comment\r\n  local: {}\r\nother: 1\r\n",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("config.yaml");
            fs::write(&file, text).unwrap();
            let a = acquire(dir.path(), sample()).unwrap();
            let b = acquire(dir.path(), sample()).unwrap();
            assert!(acquire(dir.path(), json!({"canvastty_browser":{}})).is_err());
            let modified = fs::read_to_string(&file).unwrap();
            assert_eq!(parsed(&modified).unwrap(), merged(text, &sample()).unwrap());
            drop(a);
            assert_eq!(fs::read_to_string(&file).unwrap(), modified);
            drop(b);
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
            assert!(!dir.path().join(JOURNAL).exists());
        }
    }
    #[test]
    fn absent_file_recovery_and_independent_edits_are_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.yaml");
        drop(acquire(dir.path(), sample()).unwrap());
        assert!(!file.exists());
        let original = "example: 1\n";
        let (record, mut config) = Patch::new(Some(original), &sample()).unwrap();
        config.push_str("unrelated: updated\n");
        fs::write(&file, &config).unwrap();
        fs::write(
            dir.path().join(JOURNAL),
            serde_json::to_string(&record).unwrap(),
        )
        .unwrap();
        recover(dir.path()).unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "example: 1\nunrelated: updated\n"
        );
        let lease = acquire(dir.path(), sample()).unwrap();
        let edited = fs::read_to_string(&file)
            .unwrap()
            .replace("--mcp-agents", "--owned-edit");
        fs::write(&file, &edited).unwrap();
        drop(lease);
        assert!(recover(dir.path()).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    }
    #[test]
    fn invalid_existing_and_linked_configs_are_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.yaml");
        for raw in [
            "mcp_servers: []\n",
            "mcp_servers:\n  canvastty_agents: {command: original}\n",
            "broken: [",
            "x: [null]\nmcp_servers: false\n",
        ] {
            fs::write(&file, raw).unwrap();
            assert!(acquire(dir.path(), sample()).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), raw);
        }
        let other = dir.path().join("shared.yaml");
        fs::write(&file, "model: abc\n").unwrap();
        fs::hard_link(&file, &other).unwrap();
        assert!(acquire(dir.path(), sample()).is_err());
        #[cfg(unix)]
        {
            fs::remove_file(&file).unwrap();
            std::os::unix::fs::symlink(&other, &file).unwrap();
            assert!(acquire(dir.path(), sample()).is_err());
            assert!(file.is_symlink());
        }
        assert_eq!(fs::read_to_string(other).unwrap(), "model: abc\n");
    }
}

#[test]
fn legacy_kimi_config_roundtrip_preserves_other_servers_and_refuses_conflicts() {
    let servers = serde_json::json!({"canvastty_browser":{"command":"synthetic","transport":"stdio","enabled":true}});
    for raw in [
        None,
        Some("{}"),
        Some("{\n \"mcpServers\" : { }, \"other\":3\n}"),
        Some(r#"{ "mcpServers":{"keep":{"args":["a","b"]}} }"#),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("mcp.json");
        if let Some(raw) = raw {
            fs::write(&path, raw).unwrap();
        }
        let lease = shared(tmp.path(), servers.clone(), true).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&fs::read_to_string(&path).unwrap()).unwrap(),
            merge_json(raw.unwrap_or_default(), &servers).unwrap()
        );
        drop(lease);
        assert_eq!(fs::read_to_string(path).ok().as_deref(), raw);
    }
    let conflict = r#"{"mcpServers":{"canvastty_browser":{"command":"person-owned"}}}"#;
    assert!(Patch::kimi(Some(conflict), &servers).is_err());
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("mcp.json");
    fs::write(&path, r#"{"mcpServers":{"keep":true},"version":1}"#).unwrap();
    let lease = shared(tmp.path(), servers, true).unwrap();
    let current = fs::read_to_string(&path)
        .unwrap()
        .replace("\"version\":1", "\"version\":2");
    fs::write(&path, current).unwrap();
    drop(lease);
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        r#"{"mcpServers":{"keep":true},"version":2}"#
    );
}

#[test]
#[cfg(unix)]
fn child_handle_does_not_delay_profile_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let lease = lock(dir.path()).unwrap();
    // Model the extra descriptor held between fork and exec by a concurrent child.
    let inherited = lease.0.try_clone().unwrap();
    assert!(lock(dir.path()).is_err());
    drop(lease);
    let next = lock(dir.path()).unwrap();
    drop(inherited);
    assert!(lock(dir.path()).is_err());
    drop(next);
    assert!(lock(dir.path()).is_ok());
}
