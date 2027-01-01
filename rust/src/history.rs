mod antigravity;
mod metadata;
mod paths;
pub(crate) mod sqlite;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    io::{BufRead, BufReader, Read},
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub kind: usize,
    pub id: String,
    pub cwd: PathBuf,
    pub title: String,
    pub updated: i64,
    aliases: Vec<String>,
}

const MAX_FILES: usize = 4096;
const MAX_BYTES: u64 = 512 * 1024;
const MAX_LINE: usize = 64 * 1024;

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn safe_text(s: &str, max: usize) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}
fn absolute_cwd(v: &Value) -> PathBuf {
    v.as_str()
        .filter(|s| s.encode_utf16().count() <= 4096 && !s.contains('\0'))
        .map(|s| PathBuf::from(crate::projects::trim_path(s, cfg!(windows))))
        .filter(|p| p.is_absolute())
        .unwrap_or_default()
}
fn make(kind: usize, id: &str, cwd: &Value, title: &str, updated: i64) -> Option<Record> {
    if !(1..=8_640_000_000_000_000).contains(&updated) {
        return None;
    }
    let [_, id] = resume_args(kind, id)?;
    let title = safe_text(title, 256);
    Some(Record {
        kind,
        title: if title.is_empty() {
            format!("{} · {id}", crate::APPS[kind].to_ascii_lowercase())
        } else {
            title
        },
        id,
        cwd: absolute_cwd(cwd),
        updated,
        aliases: Vec::new(),
    })
}
pub(crate) fn within_no_symlink(home: &Path, path: &Path) -> bool {
    let Ok(home) = fs::canonicalize(home) else {
        return false;
    };
    let Ok(rel) = path.strip_prefix(&home) else {
        return false;
    };
    let mut cur = home;
    for part in rel.components() {
        if !matches!(part, Component::Normal(_)) {
            return false;
        }
        cur.push(part);
        let Ok(meta) = fs::symlink_metadata(&cur) else {
            return false;
        };
        if meta.file_type().is_symlink() {
            return false;
        }
    }
    true
}
pub(crate) fn walk(root: &Path, files: &mut Vec<PathBuf>, depth: usize) {
    walk_matching(root, files, depth, &|p| {
        p.extension().is_some_and(|e| e == "jsonl")
    })
}
fn walk_matching(
    root: &Path,
    files: &mut Vec<PathBuf>,
    depth: usize,
    accept: &dyn Fn(&Path) -> bool,
) {
    if depth > 6 || files.len() >= MAX_FILES {
        return;
    }
    let Ok(rd) = fs::read_dir(root) else {
        return;
    };
    for entry in rd.flatten() {
        if files.len() >= MAX_FILES {
            break;
        }
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            walk_matching(&entry.path(), files, depth + 1, accept);
        } else if ft.is_file() && accept(&entry.path()) {
            files.push(entry.path());
        }
    }
}
pub(crate) fn file_updated(path: &Path) -> i64 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| (d.as_millis().min(i64::MAX as u128)) as i64)
        .unwrap_or(0)
}
fn datetime(raw: &str) -> Option<i64> {
    use chrono::DateTime;
    let raw = raw.trim();
    let value = raw.split_once(" m=").map_or(raw, |(s, _)| s);
    let date = DateTime::parse_from_rfc3339(value)
        .or_else(|_| {
            let without_zone = value
                .rsplit_once(' ')
                .filter(|(prefix, _)| prefix.split_whitespace().count() >= 3)
                .map_or(value, |(v, _)| v);
            DateTime::parse_from_str(without_zone, "%Y-%m-%d %H:%M:%S%.f %z")
        })
        .or_else(|_| DateTime::parse_from_rfc3339(&value.replace(" UTC", "Z")))
        .ok()?
        .timestamp_millis();
    (date > 0).then_some(date)
}
fn timestamp(value: &Value) -> Option<i64> {
    datetime(value.as_str()?)
}

fn project_key(path: &Path) -> String {
    if path.as_os_str().is_empty() {
        return String::new();
    }
    crate::projects::path_identity(&path.to_string_lossy(), false, cfg!(windows))
}

fn database(root: &Path, kind: usize) -> Option<PathBuf> {
    let path = match kind {
        1 => {
            fs::read_dir(root)
                .ok()?
                .flatten()
                .filter_map(|entry| {
                    let name = entry.file_name().into_string().ok()?;
                    let version = name
                        .strip_prefix("state_")?
                        .strip_suffix(".sqlite")?
                        .parse::<u32>()
                        .ok()?;
                    entry
                        .file_type()
                        .ok()?
                        .is_file()
                        .then_some((version, entry.path()))
                })
                .max_by_key(|(version, _)| *version)?
                .1
        }
        3 => root.join("opencode.db"),
        5 => root.join("state.db"),
        13 => {
            let current = root.join("v2/sqlite/runtime-state.sqlite");
            if current.try_exists().unwrap_or(true) {
                current
            } else {
                root.join("v2/chats/local-runtime.sqlite")
            }
        }
        15 => root.join("conversation_summaries.db"),
        _ => return None,
    };
    (within_no_symlink(root, &path) && path.is_file()).then_some(path)
}

/// Scanning never starts a CLI. Explicit stores may be symlinks, links inside them are not followed.
pub fn read(home: &Path, kind: usize) -> Result<Vec<Record>, String> {
    let use_env = directories::BaseDirs::new().is_some_and(|d| d.home_dir() == home);
    let mut roots = paths::stores(home, kind, |k| {
        use_env.then(|| std::env::var(k).ok()).flatten()
    });
    for path in &mut roots {
        if let Ok(actual) = path.canonicalize() {
            *path = actual;
        }
    }
    let Some(root) = roots.first() else {
        return Ok(vec![]);
    };
    let mut records = match kind {
        2 | 7 | 8 | 11 => roots
            .iter()
            .flat_map(|path| metadata::jsonl_store(path, kind))
            .collect(),
        4 => metadata::kimi(root, &roots[1]),
        6 | 12 => metadata::sidecars(root, kind),
        _ => {
            if let Some(path) = database(root, kind) {
                sqlite::read(&path, kind).map_err(|e| e.to_string())?
            } else if kind == 1 {
                metadata::codex(root)
            } else {
                vec![]
            }
        }
    };
    records.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| b.id.cmp(&a.id)));
    let mut ids = HashSet::new();
    records.retain(|r| ids.insert(r.id.clone()));
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sqlite_fixture_is_read_only_metadata() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join(".hermes");
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("state.db");
        let db = Connection::open(&p).unwrap();
        db.execute(
            "CREATE TABLE sessions(id TEXT,cwd TEXT,title TEXT,started_at INTEGER)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO sessions VALUES (?1,?2,?3,?4)",
            (
                "20260928_120000_aaaaaa01",
                t.path().to_str().unwrap(),
                "fixture",
                1700000000_i64,
            ),
        )
        .unwrap();
        drop(db);
        let got = read(t.path(), 5).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "20260928_120000_aaaaaa01");
        assert_eq!(got[0].updated, 1700000000000);
    }
    #[test]
    fn jsonl_fixture_reads_header_and_title_without_message_text() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join(".pi/agent/sessions");
        fs::create_dir_all(&dir).unwrap();
        let rows = "{\"type\":\"session\",\"id\":\"11111111-1111-4111-8111-111111111111\",\"cwd\":\"/tmp/project\"}\n{\"type\":\"user\",\"content\":\"secret transcript\"}\n{\"type\":\"title\",\"title\":\"fixture title\"}\n";
        fs::write(
            dir.join("a.jsonl"),
            rows.replace(
                "\"/tmp/project\"",
                &serde_json::to_string(&t.path()).unwrap(),
            ),
        )
        .unwrap();
        let got = read(t.path(), 8).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title, "fixture title");
        assert!(!got[0].title.contains("secret"));
    }
}

pub fn resume_args(kind: usize, id: &str) -> Option<[String; 2]> {
    fn uuid(s: &str) -> bool {
        s.len() == 36
            && s.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
    }
    if !valid_id(id) {
        return None;
    }
    let valid = match kind {
        1 | 2 | 6 | 7 | 8 | 11 | 12 | 15 => uuid(id),
        3 => id.strip_prefix("ses_").is_some_and(|v| {
            !v.is_empty() && v.len() <= 120 && v.bytes().all(|b| b.is_ascii_alphanumeric())
        }),
        4 => uuid(
            id.strip_prefix("session_")
                .or_else(|| id.strip_prefix("ses_"))
                .unwrap_or(id),
        ),
        5 => {
            let mut parts = id.split('_');
            let digits = |v: &str, n| v.len() == n && v.bytes().all(|b| b.is_ascii_digit());
            parts.next().is_some_and(|s| digits(s, 8))
                && parts.next().is_some_and(|s| digits(s, 6))
                && parts.next().is_some_and(|s| {
                    (6..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
                })
                && parts.next().is_none()
        }
        13 => id.as_bytes()[0].is_ascii_alphanumeric(),
        _ => false,
    };
    valid.then(|| {
        [
            match kind {
                1 => "resume",
                3 | 4 | 8 | 11 | 13 => "--session",
                _ => "--resume",
            }
            .into(),
            if matches!(kind, 3 | 5 | 13) {
                id.into()
            } else {
                id.to_ascii_lowercase()
            },
        ]
    })
}

mod hud;
pub use hud::History;
#[cfg(test)]
#[test]
fn exact_resume_only() {
    let id = "12345678-1234-1234-abcd-1234567890ab";
    assert_eq!(resume_args(1, id).unwrap()[0], "resume");
    assert_eq!(resume_args(2, id).unwrap()[0], "--resume");
    assert_eq!(resume_args(3, "ses_abc123").unwrap()[0], "--session");
    assert!(resume_args(1, "--help").is_none());
    assert!(resume_args(1, "invalid").is_none());
    assert!(resume_args(13, "-test").is_none());
}

#[cfg(test)]
#[test]
fn reads_correct_codex_db_and_ignores_children() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join(".codex");
    fs::create_dir_all(&root).unwrap();
    for version in [9, 10] {
        let db = Connection::open(root.join(format!("state_{version}.sqlite"))).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT,cwd TEXT,name TEXT,title TEXT,updated_at_ms INTEGER,attached_thread_parent_id TEXT);").unwrap();
        for parent in ["", "parent"] {
            db.execute(
                "INSERT INTO threads VALUES(?1,?2,'',?3,1000,?4)",
                (
                    "11111111-1111-4111-8111-111111111111",
                    t.path().to_str().unwrap(),
                    version.to_string(),
                    parent,
                ),
            )
            .unwrap();
        }
    }
    let rows = read(t.path(), 1).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "10")
}

#[cfg(test)]
mod fixtures;
