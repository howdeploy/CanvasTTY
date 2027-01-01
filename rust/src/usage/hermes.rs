//! Hermes stores cumulative counters. Read a consistent snapshot and count only changes since the last poll.
use super::*;
use crate::history::sqlite::cols;
use readers::{fingerprint, identifier};
use rusqlite::{Connection, OpenFlags, Row};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Baseline {
    node: String,
    at: i64,
    rows: BTreeMap<String, [u64; 5]>,
}
fn stores(home: &Path) -> BTreeMap<PathBuf, String> {
    let mut roots = vec![home.join(".hermes")];
    if directories::BaseDirs::new().is_some_and(|base| base.home_dir() == home)
        && let Some(dir) = std::env::var_os("HERMES_HOME")
            .map(PathBuf::from)
            .filter(|v| v.is_absolute())
    {
        if let Some(profiles) = dir.parent()
            && profiles.ends_with("profiles")
            && let Some(parent) = profiles.parent()
        {
            roots.push(parent.to_owned());
        }
        roots.push(dir);
    }
    let mut paths = BTreeMap::new();
    let mut add = |root: &Path| {
        let Ok(file) = root.join("state.db").canonicalize() else {
            return;
        };
        if file.is_file() {
            let label = if root.ends_with(".hermes") {
                "default".into()
            } else {
                root.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .take(80)
                    .collect()
            };
            paths.entry(file).or_insert(label);
        }
    };
    for root in roots {
        add(&root);
        let Ok(entries) = fs::read_dir(root.join("profiles")) else {
            continue;
        };
        let mut dirs = entries
            .flatten()
            .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
            .collect::<Vec<_>>();
        dirs.sort_by_key(|entry| (entry.path().is_symlink(), entry.file_name()));
        for entry in dirs {
            add(&entry.path());
        }
    }
    paths
}

// A default read-only SQLite handle can create -shm in the provider store.
fn connection(path: &Path) -> io::Result<Connection> {
    let side = |ext: &str| -> io::Result<Option<u64>> {
        let mut sibling = path.as_os_str().to_owned();
        sibling.push(ext);
        match fs::symlink_metadata(sibling) {
            Ok(meta) if meta.is_file() => Ok(Some(meta.len())),
            Ok(_) => Err(io::Error::other("Unexpected SQLite side file")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    };
    let wal = side("-wal")?.unwrap_or_default();
    let shm = side("-shm")?;
    if wal != 0 && shm.is_none() {
        return Err(io::Error::other("Hermes WAL index missing"));
    }
    let mut url =
        url::Url::from_file_path(path).map_err(|_| io::Error::other("Invalid database path"))?;
    url.set_query(Some(if wal == 0 {
        "mode=ro&immutable=1"
    } else {
        "mode=ro&readonly_shm=1"
    }));
    let db = Connection::open_with_flags(
        url.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(io::Error::other)?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA busy_timeout=2000")
        .map_err(io::Error::other)?;
    Ok(db)
}

fn query(db: &Connection) -> io::Result<String> {
    let mut parts = Vec::new();
    for (table, id, key, first) in [
        ("session_model_usage", "session_id", "m", "first_seen"),
        ("sessions", "id", "s", "started_at"),
    ] {
        let c = cols(db, table);
        if ![id, "input_tokens", "output_tokens"]
            .iter()
            .all(|name| c.contains(*name))
        {
            continue;
        }
        let fallback = if key == "s" && !parts.is_empty() {
            " WHERE NOT EXISTS (SELECT 1 FROM session_model_usage u WHERE u.session_id=sessions.id)"
        } else {
            ""
        };
        let col = |name: &'static str, otherwise: &'static str| {
            if c.contains(name) { name } else { otherwise }
        };
        let read = col("cache_read_tokens", "0");
        let write = col("cache_write_tokens", "0");
        let start = col(first, "NULL");
        let changed = if key == "m" {
            col("last_seen", "NULL")
        } else {
            "NULL"
        };
        let fields = [
            "model",
            "billing_provider",
            "billing_base_url",
            "billing_mode",
            "task",
        ]
        .map(|field| format!("COALESCE({},'')", col(field, "''")))
        .join(",");
        parts.push(format!("SELECT '{key}',{id},input_tokens,output_tokens,{read},{write},{start},{changed},{fields} FROM {table}{fallback}"));
    }
    if parts.is_empty() {
        return Err(io::Error::other("No Hermes accounting columns"));
    }
    Ok(parts.join(" UNION ALL "))
}
fn stamp(row: &Row, i: usize) -> Option<i64> {
    let sec = row.get::<_, f64>(i).ok()?;
    (sec.is_finite() && sec > 0.).then_some((sec * 1000.).ceil() as i64)
}
fn counter(row: &Row, i: usize) -> Option<u64> {
    match row.get_ref(i).ok()? {
        rusqlite::types::ValueRef::Null => Some(0),
        rusqlite::types::ValueRef::Integer(n) if (0..1 << 53).contains(&n) => Some(n as u64),
        rusqlite::types::ValueRef::Real(n)
            if n.fract() == 0.0 && n >= 0. && n < (1u64 << 53) as f64 =>
        {
            Some(n as u64)
        }
        _ => None,
    }
}
#[derive(Default)]
struct Poll {
    next: Baseline,
    events: HashMap<String, Vec<Usage>>,
    lost: bool,
    invalid: bool,
}
fn changes(
    path: &Path,
    profile: &str,
    previous: Option<&Baseline>,
    now: i64,
    stop: &AtomicBool,
) -> io::Result<Poll> {
    let handle = crate::material_text::regular(path).map_err(io::Error::other)?;
    let ([device, inode], _) = crate::material_text::identity(&handle).map_err(io::Error::other)?;
    let node = format!("{device}:{inode}");
    let previous = previous.filter(|v| v.node == node && v.at <= now && v.at > 0);
    let mut poll = Poll {
        next: Baseline {
            node,
            at: now,
            ..Default::default()
        },
        ..Default::default()
    };
    let db = connection(path)?;
    let mut stmt = db.prepare(&query(&db)?).map_err(io::Error::other)?;
    let mut rows = stmt.query([]).map_err(io::Error::other)?;
    while let Some(row) = rows.next().map_err(io::Error::other)? {
        if stop.load(Ordering::Relaxed) {
            return Err(io::Error::other("Collection cancelled"));
        }
        if poll.next.rows.len() >= 500_000 {
            return Err(io::Error::other("Too many Hermes counters"));
        }
        let text = |i: usize| {
            row.get_ref(i)
                .ok()
                .and_then(|v| v.as_str().ok())
                .unwrap_or_default()
        };
        let key = text(0);
        let session = text(1);
        if session.is_empty() {
            poll.invalid = true;
            continue;
        }
        let id = if key == "m" {
            json!([key, session, text(8), text(9), text(10), text(11), text(12)])
        } else {
            json!([key, session])
        };
        let hash = fingerprint(id.to_string());
        let old = previous.and_then(|base| base.rows.get(&hash).copied());
        let [Some(input), Some(output), Some(read), Some(write)] =
            [2, 3, 4, 5].map(|i| counter(row, i))
        else {
            poll.invalid = true;
            if let Some(old) = old {
                poll.next.rows.insert(hash, old);
            }
            continue;
        };
        let input = input + read + write;
        let changed = stamp(row, 7).unwrap_or(now);
        let active = changed >= now - journal::KEEP;
        if active || key == "s" {
            poll.next.rows.insert(
                hash.clone(),
                [input, output, read, now as u64, changed as u64],
            );
        }
        let base = old.or_else(|| {
            let at = previous?.at;
            (stamp(row, 6)? > at).then_some([0, 0, 0, at as u64, at as u64])
        });
        let Some(base) =
            base.filter(|b| b[0] <= input && b[1] <= output && b[2] <= read && b[3] <= now as u64)
        else {
            poll.lost |= active && (input != 0 || output != 0);
            continue;
        };
        let from = base[3] as i64;
        let input = input - base[0];
        let output = output - base[1];
        if input == 0 && output == 0 {
            continue;
        }
        let session = identifier(&Value::String(session.into()))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("hermes-{}", &fingerprint(session)[..12]));
        poll.events.entry(session.clone()).or_default().push(Usage {
            id: fingerprint(json!(["hermes", hash, base]).to_string()),
            provider: if text(9).trim().eq_ignore_ascii_case("openai-codex") {
                "codex"
            } else {
                "unknown"
            }
            .into(),
            app: "Hermes".into(),
            profile: profile.into(),
            session,
            from,
            to: if changed > from && changed <= now {
                changed
            } else {
                now
            },
            input,
            output,
            cached: (read - base[2]).min(input),
            timing: "poll-delta".into(),
        });
    }
    Ok(poll)
}

pub(super) fn collect(
    h: &mut History,
    home: &Path,
    baselines: &mut BTreeMap<String, Baseline>,
    now: i64,
    stop: &AtomicBool,
) -> bool {
    let mut lost = false;
    let mut candidates: HashMap<String, (u128, String, Vec<Usage>)> = HashMap::new();
    baselines.retain(|_, db| db.at >= now - journal::KEEP);
    for (path, label) in stores(home) {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let key = fingerprint(path.to_string_lossy().as_bytes());
        match changes(&path, &label, baselines.get(&key), now, stop) {
            Ok(poll) => {
                h.files += 1;
                h.partial |= poll.invalid;
                lost |= poll.lost;
                h.coverage
                    .push(format!("Hermes {label} · {}", poll.next.rows.len()));
                baselines.insert(key.clone(), poll.next);
                // A copied database is a replica. Retain just the largest change for a session.
                for (session, events) in poll.events {
                    let total = events
                        .iter()
                        .map(|e| u128::from(e.input) + u128::from(e.output))
                        .sum();
                    let current = candidates.entry(session).or_default();
                    if total > current.0 || (total == current.0 && key < current.1) {
                        *current = (total, key.clone(), events);
                    }
                }
            }
            Err(_) => {
                h.partial = true;
                h.coverage
                    .push(format!("Hermes {label} · SQLite unavailable"));
            }
        }
    }
    let mut seen: HashSet<_> = h.events.iter().map(|e| e.id.clone()).collect();
    for (_, _, events) in candidates.into_values() {
        h.events
            .extend(events.into_iter().filter(|e| seen.insert(e.id.clone())));
    }
    lost
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: i64 = 1_800_000_000_000;
    fn fixture(dir: &Path) -> Connection {
        fs::create_dir_all(dir).unwrap();
        let db = Connection::open(dir.join("state.db")).unwrap();
        db.execute_batch("CREATE TABLE sessions(id TEXT,input_tokens INTEGER,output_tokens INTEGER,billing_provider TEXT,started_at REAL,secret TEXT);
            CREATE TABLE session_model_usage(session_id TEXT,model TEXT,input_tokens INTEGER,output_tokens INTEGER,cache_read_tokens INTEGER,cache_write_tokens INTEGER,first_seen REAL,last_seen REAL,billing_provider TEXT);
            INSERT INTO sessions VALUES ('one',1000,200,'openai-codex',1799999900,'private-text');
            INSERT INTO session_model_usage VALUES ('one','model',12,2,3,1,1799999990,1799999998,'openai-codex')").unwrap();
        db
    }

    #[test]
    fn baselines_and_deltas_prefer_per_model_counters_and_ignore_clones() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join(".hermes");
        let db = fixture(&root);
        let other = fixture(&root.join("profiles/clone"));
        let mut state = BTreeMap::new();
        let stop = AtomicBool::new(false);
        let mut h = History::default();
        assert!(collect(&mut h, tmp.path(), &mut state, NOW, &stop));
        assert_eq!(state.len(), 2);
        assert!(h.events.is_empty());
        db.execute_batch("UPDATE session_model_usage SET input_tokens=60,output_tokens=8,cache_read_tokens=13,cache_write_tokens=3,last_seen=1800000007.1;
            UPDATE sessions SET input_tokens=2000;
            INSERT INTO sessions VALUES('two',15,7,'anthropic',1800000002,NULL)").unwrap();
        other.execute_batch("UPDATE session_model_usage SET input_tokens=20,output_tokens=6,last_seen=1800000007").unwrap();
        assert!(!collect(
            &mut h,
            tmp.path(),
            &mut state,
            NOW + 60_000,
            &stop
        ));
        assert_eq!(h.events.len(), 2);
        let first = h.events.iter().find(|e| e.session == "one").unwrap();
        assert_eq!(first.provider, "codex");
        assert_eq!(first.profile, "default");
        assert_eq!((first.input, first.output, first.cached), (60, 6, 10));
        assert_eq!((first.from, first.to), (NOW, NOW + 7100));
        assert!(
            h.events
                .iter()
                .any(|e| e.session == "two" && e.provider == "unknown" && e.input == 15)
        );
        let encoded = serde_json::to_string(&state).unwrap();
        assert!(!encoded.contains("private-text") && !encoded.contains("model"));
        let mut restored = serde_json::from_str(&encoded).unwrap();
        assert!(!collect(
            &mut h,
            tmp.path(),
            &mut restored,
            NOW + 120_000,
            &stop
        ));
        assert_eq!(h.events.len(), 2);
        db.execute_batch("UPDATE session_model_usage SET input_tokens=10")
            .unwrap();
        assert!(collect(
            &mut h,
            tmp.path(),
            &mut restored,
            NOW + 180_000,
            &stop
        ));
        assert_eq!(h.events.len(), 2);
        assert!(!root.join("state.db-shm").exists());
        assert!(!root.join("state.db-wal").exists());
    }
    #[test]
    fn wal_snapshot_never_creates_side_files_or_rebaselines_on_error() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join(".hermes");
        let db = fixture(&root);
        db.execute_batch("PRAGMA journal_mode=WAL; UPDATE sessions SET output_tokens=10;")
            .unwrap();
        let mut state = BTreeMap::new();
        let stop = AtomicBool::new(false);
        let mut h = History::default();
        assert!(collect(&mut h, tmp.path(), &mut state, NOW, &stop));
        assert_eq!(state.len(), 1);
        drop(db);
        let bytes = fs::read(root.join("state.db")).unwrap();
        assert!(!collect(
            &mut h,
            tmp.path(),
            &mut state,
            NOW + 60_000,
            &stop
        ));
        assert!(!root.join("state.db-shm").exists());
        assert!(!root.join("state.db-wal").exists());
        let saved = serde_json::to_string(&state).unwrap();
        fs::write(root.join("state.db-wal"), [1, 2, 3]).unwrap();
        collect(&mut h, tmp.path(), &mut state, NOW + 120_000, &stop);
        assert!(h.partial);
        assert_eq!(serde_json::to_string(&state).unwrap(), saved);
        assert_eq!(fs::read(root.join("state.db")).unwrap(), bytes);
        assert!(!root.join("state.db-shm").exists());
    }
}
