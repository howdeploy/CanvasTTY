//! Temporary commands in the CLI's profile. Session-specific state stays in the child environment.
use super::{Patch, digest, parsed, profile_lock, read, write};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak},
};
#[cfg(test)]
mod tests;
mod text;

const CONFLICT: &str = "The agent's hook settings changed. CanvasTTY left them untouched.";
const JOURNAL: &str = ".canvastty-rs-runtime.json";
const LOCK: &str = ".canvastty-rs-runtime.lock";
const ENTRY: &str = "--canvastty-event";
const PLUGIN: &str = "canvastty-runtime";

pub(crate) fn home(
    kind: usize,
    profile: &str,
    account: Option<&(PathBuf, PathBuf)>,
) -> Result<Option<PathBuf>, String> {
    if matches!(kind, 4 | 6)
        && let Some((root, path)) = account
        && let Some(valid) = account_home(root, path)?
    {
        return Ok(Some(valid));
    }
    let explicit = match kind {
        4 => "KIMI_CODE_HOME",
        5 => "HERMES_HOME",
        6 => "GROK_HOME",
        15 => "",
        _ => return Ok(None),
    };
    let custom = (!explicit.is_empty())
        .then(|| std::env::var_os(explicit))
        .flatten()
        .map(PathBuf::from);
    if let Some(path) = custom.as_ref()
        && !path.is_absolute()
    {
        return Err(format!("{explicit} must be an absolute path"));
    }
    if (cfg!(test) || *crate::profile::TESTING) && custom.is_none() {
        return Ok(None);
    }
    let user = directories::BaseDirs::new();
    Ok(match kind {
        4 => super::kimi_home(),
        5 => crate::hermes::profile_home(if profile.is_empty() {
            "default"
        } else {
            profile
        })?,
        6 => custom.or_else(|| user.map(|d| d.home_dir().join(".grok"))),
        15 => user.map(|d| d.home_dir().join(".gemini/config")),
        _ => None,
    })
}

pub(crate) fn install(
    kind: usize,
    home: &Path,
    core: bool,
    subscribed: impl Fn(&str, Option<&str>) -> bool,
) -> Result<Option<Arc<Lease>>, String> {
    let rules = commands(kind, core, subscribed)?;
    if rules.is_empty() {
        return Ok(None);
    }
    acquire(home, kind, rules).map(Some)
}

pub(super) fn recover_known() {
    for kind in [4, 5, 6, 15] {
        let profiles = if kind == 5 {
            crate::hermes::names()
        } else {
            vec![String::new()]
        };
        for profile in profiles {
            if let Ok(Some(dir)) = home(kind, &profile, None)
                && let Err(error) = try_recover(&dir, kind)
            {
                eprintln!("CanvasTTY status hooks: {error}");
            }
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Hook {
    event: String,
    matcher: Option<String>,
    command: String,
}

fn commands(
    kind: usize,
    core: bool,
    subscribed: impl Fn(&str, Option<&str>) -> bool,
) -> Result<Vec<Hook>, String> {
    let app = std::env::current_exe().map_err(|e| e.to_string())?;
    commands_for(&app, kind, core, subscribed)
}
fn commands_for(
    app: &Path,
    kind: usize,
    core: bool,
    subscribed: impl Fn(&str, Option<&str>) -> bool,
) -> Result<Vec<Hook>, String> {
    let mut out = Vec::new();
    for &(event, signal) in crate::lifecycle::shared_events(kind) {
        let filters: &[Option<&str>] = if event == "Notification" {
            &[Some("permission_prompt"), Some("idle_prompt")]
        } else {
            &[None]
        };
        for &matcher in filters {
            if !(core && signal.is_some() || subscribed(event, matcher)) {
                continue;
            }
            let mut argv = vec![app, Path::new(ENTRY), Path::new(event)];
            if let Some(value) = matcher {
                argv.push(Path::new(value));
            }
            out.push(Hook {
                event: event.into(),
                matcher: matcher.map(str::to_owned),
                command: crate::guard::hook_command(kind, &argv)?,
            });
        }
    }
    Ok(out)
}

fn json_hooks(kind: usize, hooks: &[Hook]) -> String {
    let mut groups = serde_json::Map::new();
    for hook in hooks {
        let command = json!({"type":"command","command":hook.command,"timeout":3});
        let row = if kind == 6 {
            let mut v = json!({"hooks":[command]});
            if let Some(ref matcher) = hook.matcher {
                v["matcher"] = json!(matcher);
            }
            v
        } else if hook.event == "PostToolUse" {
            json!({"matcher":"*","hooks":[command]})
        } else {
            command
        };
        groups
            .entry(&hook.event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap()
            .push(row);
    }
    let key = if kind == 6 { "hooks" } else { PLUGIN };
    format!("{}\n", json!({(key):groups}))
}

fn filename(kind: usize) -> Result<&'static str, String> {
    match kind {
        4 => Ok("config.toml"),
        5 => Ok("config.yaml"),
        6 => Ok("hooks/canvastty-runtime-hooks.json"),
        15 => Ok("plugins/canvastty-runtime/hooks.json"),
        _ => Err(CONFLICT.into()),
    }
}

fn directory(path: &Path, create: bool) -> Result<(), String> {
    if !path.is_absolute() {
        return Err(CONFLICT.into());
    }
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() && !crate::guard::is_link(&m) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o022 != 0 {
                    return Err(CONFLICT.into());
                }
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && create => {
            crate::profile::private::private_dir(path).map_err(|e| e.to_string())
        }
        _ => Err(CONFLICT.into()),
    }
}

fn paths(home: &Path, kind: usize, create: bool) -> Result<Vec<(PathBuf, Option<String>)>, String> {
    let mut path = home.to_path_buf();
    let name = Path::new(filename(kind)?);
    for child in name.parent().ok_or(CONFLICT)? {
        path.push(child);
        directory(&path, create)?;
    }
    let mut files = vec![];
    if kind == 15 {
        files.push((
            path.join("plugin.json"),
            Some(format!("{}\n", json!({"name":PLUGIN}))),
        ));
    }
    files.push((home.join(name), None));
    Ok(files)
}

// The journal has just our commands and inserted text, never a copy of the user's settings.
#[derive(Serialize, Deserialize)]
struct Record {
    kind: usize,
    hooks: Vec<Hook>,
    absent: bool,
    original: String,
    additions: Vec<String>,
}

pub(super) fn created_hermes_file(home: &Path, raw: &Option<String>) -> bool {
    let Some(raw) = raw else {
        return false;
    };
    read(&home.join(JOURNAL))
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Record>(&s).ok())
        .is_some_and(|r| r.kind == 5 && r.absent && r.additions == std::slice::from_ref(raw))
}

fn remove(path: &Path, expected: &str) -> Result<(), String> {
    if read(path)?.as_deref() != Some(expected) {
        return Err(CONFLICT.into());
    }
    fs::remove_file(path).map_err(|e| e.to_string())
}

pub(crate) fn account_home(base: &Path, candidate: &Path) -> Result<Option<PathBuf>, String> {
    let Ok(suffix) = candidate.strip_prefix(base) else {
        return Ok(None);
    };
    if !base.is_absolute()
        || suffix.as_os_str().is_empty()
        || !suffix
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Ok(None);
    }
    let mut path = base.to_owned();
    directory(base.parent().ok_or(CONFLICT)?, false)?;
    directory(&path, false)?;
    for part in suffix {
        path.push(part);
        directory(&path, true)?;
    }
    Ok(Some(path))
}

pub(super) fn try_recover(home: &Path, kind: usize) -> Result<(), String> {
    if !home.join(JOURNAL).is_file() {
        return Ok(());
    }
    directory(home, false)?;
    let _lock = profile_lock(home, LOCK)?;
    recover(home, kind)
}

fn recover(home: &Path, kind: usize) -> Result<(), String> {
    reconcile(home, kind, None)
}

fn reconcile(home: &Path, kind: usize, live: Option<&[Hook]>) -> Result<(), String> {
    let journal = home.join(JOURNAL);
    let Some(saved) = read(&journal)? else {
        return if live.is_none() {
            Ok(())
        } else {
            Err(CONFLICT.into())
        };
    };
    let record: Record = serde_json::from_str(&saved).map_err(|_| CONFLICT)?;
    if record.kind != kind
        || live.is_some_and(|commands| commands != record.hooks)
        || record.hooks.is_empty()
        || record.hooks.len() > 16
        || record.hooks.iter().any(|h| {
            !h.command.contains(ENTRY)
                || !crate::lifecycle::shared_events(kind)
                    .iter()
                    .any(|(name, _)| *name == h.event)
        })
    {
        return Err(CONFLICT.into());
    }
    let mut edits = Vec::new();
    for (path, manifest) in paths(home, kind, false)? {
        let Some(content) = read(&path)? else {
            if live.is_some() {
                return Err(CONFLICT.into());
            }
            continue;
        };
        if kind == 4 || kind == 5 {
            if digest(&content) == record.original {
                if live.is_some() {
                    return Err(CONFLICT.into());
                }
                continue;
            }
            let restored = text::restore(&content, &record)?;
            if live.is_some() {
                continue;
            }
            if !(record.absent && restored.is_empty()) {
                write(&path, Some(&content), &restored)?;
                continue;
            }
        } else if content != manifest.unwrap_or_else(|| json_hooks(kind, &record.hooks)) {
            return Err(CONFLICT.into());
        }
        edits.push((path, content));
    }
    if live.is_some() {
        return Ok(());
    }
    for (path, content) in edits.iter().rev() {
        remove(path, content)?;
    }
    remove(&journal, &saved)
}

static ACTIVE: LazyLock<Mutex<HashMap<PathBuf, Weak<Lease>>>> = LazyLock::new(Default::default);
pub(crate) struct Lease {
    home: PathBuf,
    kind: usize,
    hooks: Vec<Hook>,
    _lock: super::ProfileLock,
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Err(e) = recover(&self.home, self.kind) {
            eprintln!("CanvasTTY status hooks: {e}");
        }
    }
}

fn acquire(home: &Path, kind: usize, hooks: Vec<Hook>) -> Result<Arc<Lease>, String> {
    filename(kind)?;
    if hooks.is_empty() {
        return Err(CONFLICT.into());
    }
    directory(home, true)?;
    let home = home.canonicalize().map_err(|e| e.to_string())?;
    let mut active = ACTIVE.lock().map_err(|_| CONFLICT)?;
    active.retain(|_, weak| weak.strong_count() > 0);
    if let Some(lease) = active.get(&home).and_then(Weak::upgrade) {
        if lease.kind != kind || !hooks.iter().all(|h| lease.hooks.contains(h)) {
            return Err(CONFLICT.into());
        }
        reconcile(&home, kind, Some(&lease.hooks))?;
        return Ok(lease);
    }
    let guard = profile_lock(&home, LOCK)?;
    recover(&home, kind)?;
    let mut files = paths(&home, kind, true)?;
    let (path, _) = files.pop().ok_or(CONFLICT)?;
    let old = read(&path)?;
    let raw = old.as_deref().unwrap_or_default();
    let (value, additions) = match kind {
        4 => text::kimi(raw, &hooks)?,
        5 => text::hermes(raw, &hooks)?,
        _ => {
            if old.is_some()
                || files
                    .iter()
                    .any(|(path, _)| !matches!(read(path), Ok(None)))
            {
                return Err(CONFLICT.into());
            }
            (json_hooks(kind, &hooks), vec![])
        }
    };
    let absent = old.is_none()
        || kind == 5
            && read(&home.join(super::JOURNAL))?
                .and_then(|s| serde_json::from_str::<Patch>(&s).ok())
                .is_some_and(|p| !p.kimi && p.absent && p.insertion == raw);
    let record = Record {
        kind,
        hooks: hooks.clone(),
        absent,
        original: digest(raw),
        additions,
    };
    let doc = serde_json::to_string(&record).map_err(|e| e.to_string())?;
    write(&home.join(JOURNAL), None, &doc)?;
    let install = || {
        for (file, manifest) in files {
            write(&file, None, manifest.as_deref().ok_or(CONFLICT)?)?;
        }
        write(&path, old.as_deref(), &value)
    };
    if let Err(e) = install() {
        let _ = recover(&home, kind);
        return Err(e);
    }
    let lease = Arc::new(Lease {
        home: home.clone(),
        kind,
        hooks,
        _lock: guard,
    });
    active.insert(home, Arc::downgrade(&lease));
    Ok(lease)
}
