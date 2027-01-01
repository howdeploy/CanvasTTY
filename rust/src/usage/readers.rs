//! Read accounting fields only. Chat text, tool arguments and environment values never enter a report.
use super::*;
use crate::history::{file_updated, walk, within_no_symlink};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) fn fingerprint(bytes: impl AsRef<[u8]>) -> String {
    hex::encode(&Sha256::digest(bytes)[..12])
}
pub(super) fn identifier(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| {
        !s.is_empty()
            && s.len() <= 180
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
    })
}
fn count(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| *n < 1 << 53)
}
fn optional(v: &Value) -> Option<u64> {
    if v.is_null() { Some(0) } else { count(v) }
}
fn tokens(v: &Value) -> Option<([u64; 3], u64)> {
    let row = [
        count(&v["input_tokens"])?,
        optional(&v["cached_input_tokens"])?,
        count(&v["output_tokens"])?,
    ];
    let reasoning = optional(&v["reasoning_output_tokens"])?;
    (row[1] <= row[0]).then_some((row, reasoning))
}
fn timestamp(v: &Value) -> Option<i64> {
    Some(
        chrono::DateTime::parse_from_rfc3339(v["timestamp"].as_str()?)
            .ok()?
            .timestamp_millis(),
    )
}
#[derive(Default, Serialize, Deserialize)]
struct Codex {
    session: Option<String>,
    app: Option<String>,
    external: bool,
    previous: Option<[u64; 3]>,
    replay: Option<i64>,
}
impl Codex {
    fn event(&mut self, v: &Value, fallback: &str) -> Option<Usage> {
        let p = &v["payload"];
        if v["type"] == "session_meta" {
            let id = identifier(&p["id"]);
            if let Some(session) = &self.session {
                if id.is_some_and(|id| id != session)
                    && let Some(at) = timestamp(v)
                {
                    self.replay = Some(at.saturating_add(5000))
                }
            } else {
                self.session = Some(id.unwrap_or(fallback).into());
                let from = p["originator"].as_str().unwrap_or("").to_ascii_lowercase();
                self.external = from.contains("hermes");
                self.app = Some(String::from(
                    if from.contains("vscode") || from.contains("ide") || from.contains("jetbrains")
                    {
                        "Codex IDE"
                    } else if from.contains("desktop") {
                        "Codex Desktop"
                    } else if from.contains("exec") {
                        "Codex Exec"
                    } else if from.contains("cli") {
                        "Codex CLI"
                    } else {
                        "Codex"
                    },
                ));
            }
            return None;
        }
        if v["type"] != "event_msg" || p["type"] != "token_count" || self.external {
            return None;
        }
        let info = &p["info"];
        let (total, reasoning) = tokens(&info["total_token_usage"])?;
        let at = timestamp(v)?;
        let old = self.previous.replace(total);
        if self.replay.is_some_and(|end| at <= end) {
            return None;
        }
        self.replay = None;
        let last = tokens(&info["last_token_usage"]);
        let covers = |row: [u64; 3]| total.iter().zip(row).all(|(&n, m)| n >= m);
        let [input, cached, output] = match old {
            Some(previous) if covers(previous) => std::array::from_fn(|i| total[i] - previous[i]),
            _ if last.is_some_and(|(row, _)| row == total) => total,
            None if last.is_some_and(|(row, _)| covers(row)) => last?.0,
            _ => return None,
        };
        if input == 0 && output == 0 {
            return None;
        }
        let session = self.session.as_deref().unwrap_or(fallback);
        let id = fingerprint(
            json!([
                "codex",
                session,
                total,
                reasoning,
                last.map(|t| t.0),
                last.map(|t| t.1)
            ])
            .to_string(),
        );
        Some(Usage {
            id,
            provider: "codex".into(),
            app: self.app.as_deref().unwrap_or("Codex").into(),
            session: session.into(),
            from: at,
            to: at,
            input,
            cached: cached.min(input),
            output,
            ..Default::default()
        })
    }
}
#[derive(Serialize, Deserialize)]
struct Claude {
    value: Usage,
    counters: [u64; 4],
}
impl Claude {
    fn parse(v: &Value, fallback: &str) -> Option<Self> {
        let m = &v["message"];
        if v["type"] != "assistant" || m["model"] == "<synthetic>" || v["isApiErrorMessage"] == true
        {
            return None;
        }
        let u = &m["usage"];
        let at = timestamp(v)?;
        Some(Self {
            counters: [
                count(&u["input_tokens"])?,
                optional(&u["cache_read_input_tokens"])?,
                optional(&u["cache_creation_input_tokens"])?,
                count(&u["output_tokens"])?,
            ],
            value: Usage {
                id: fingerprint(format!("claude:{}", identifier(&m["id"])?)),
                provider: "claude".into(),
                app: "Claude Code".into(),
                session: identifier(&v["sessionId"]).unwrap_or(fallback).into(),
                from: at,
                to: at,
                ..Default::default()
            },
        })
    }
    fn push(pending: &mut Option<Self>, message: Self) -> Option<Usage> {
        if let Some(current) = pending
            && current.value.id == message.value.id
        {
            for (n, k) in current.counters.iter_mut().zip(message.counters) {
                *n = (*n).max(k)
            }
            current.value.from = current.value.from.min(message.value.from);
            current.value.to = current.value.to.max(message.value.to);
            None
        } else {
            pending.replace(message).and_then(Self::finish)
        }
    }
    fn finish(mut self) -> Option<Usage> {
        let [input, read, write, output] = self.counters;
        self.value.input = input.checked_add(read)?.checked_add(write)?;
        self.value.cached = read;
        self.value.output = output;
        (self.value.input > 0 || output > 0).then_some(self.value)
    }
}
#[derive(Serialize, Deserialize, Default)]
pub(super) struct Cursor {
    head: String,
    length: usize,
    seen: i64,
    size: u64,
    offset: u64,
    modified: i64,
    codex: Codex,
    pending: Option<Claude>,
    skip: bool,
}
struct Scan<'a> {
    cursors: &'a mut std::collections::HashMap<String, Cursor>,
    budget: u64,
    now: i64,
    stop: &'a AtomicBool,
    lost: bool,
}
impl Scan<'_> {
    fn file(
        &mut self,
        path: &Path,
        claude: bool,
        emit: &mut impl FnMut(Usage),
    ) -> io::Result<bool> {
        let mut file = crate::material_text::regular(path).map_err(io::Error::other)?;
        let (node, _) = crate::material_text::identity(&file).map_err(io::Error::other)?;
        let key = fingerprint(format!("{}:{}:{claude}", node[0], node[1]));
        let size = file.metadata()?.len();
        let modified = file_updated(path);
        let mut head = [0; 256];
        let count = size.min(head.len() as u64) as usize;
        file.read_exact(&mut head[..count])?;
        let cursor = self.cursors.entry(key).or_default();
        if cursor.seen != 0
            && (cursor.length > count
                || cursor.size > size
                || cursor.offset > size
                || cursor.head != fingerprint(&head[..cursor.length])
                || cursor.size == size && cursor.modified != modified)
        {
            self.lost = true;
            *cursor = Cursor::default();
        }
        cursor.head = fingerprint(&head[..count]);
        cursor.length = count;
        cursor.size = size;
        cursor.modified = modified;
        cursor.seen = self.now;
        let fallback = path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.get(s.len().saturating_sub(36)..))
            .filter(|s| s.len() == 36 && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
            .map(str::to_owned)
            .unwrap_or_else(|| {
                format!(
                    "file-{}",
                    &fingerprint(path.to_string_lossy().as_bytes())[..12]
                )
            });
        file.seek(SeekFrom::Start(cursor.offset))?;
        let mut reader = BufReader::with_capacity(256 * 1024, file.take(size - cursor.offset));
        let mut line = Vec::new();
        const MAX_LINE: u64 = 16 * 1024 * 1024;
        while self.budget > 0 && !self.stop.load(Ordering::Relaxed) {
            line.clear();
            let bytes = reader
                .by_ref()
                .take(MAX_LINE + 1)
                .read_until(b'\n', &mut line)? as u64;
            if bytes == 0 {
                break;
            }
            self.budget = self.budget.saturating_sub(bytes);
            if cursor.skip || bytes > MAX_LINE {
                cursor.skip = !line.ends_with(b"\n");
                cursor.offset += bytes;
                self.lost = true;
                continue;
            }
            // A writer may still append to the final record. Never advance over a partial JSON object.
            if !line.ends_with(b"\n") && serde_json::from_slice::<Value>(&line).is_err() {
                break;
            }
            cursor.offset += bytes;
            let Ok(raw) = std::str::from_utf8(&line) else {
                self.lost = true;
                continue;
            };
            if !(if claude {
                raw.contains("\"usage\"")
            } else {
                raw.contains("token_count") || raw.contains("session_meta")
            }) {
                continue;
            }
            let Ok(v) = serde_json::from_str(raw) else {
                self.lost = true;
                continue;
            };
            let row = if claude {
                Claude::parse(&v, &fallback).and_then(|msg| Claude::push(&mut cursor.pending, msg))
            } else {
                cursor.codex.event(&v, &fallback)
            };
            if let Some(row) = row {
                emit(row);
            }
        }
        if cursor.offset == size
            && modified <= self.now - 300_000
            && let Some(row) = cursor.pending.take().and_then(Claude::finish)
        {
            emit(row);
        }
        Ok(cursor.offset == size && !cursor.skip)
    }
}

pub(super) fn collect(h: &mut History, home: &Path, now: i64, stop: &AtomicBool) {
    let _ = collect_delta(h, home, &mut Default::default(), now, stop);
}

pub(super) fn collect_delta(
    h: &mut History,
    home: &Path,
    cursors: &mut std::collections::HashMap<String, Cursor>,
    now: i64,
    stop: &AtomicBool,
) -> bool {
    let mut sources = Vec::new();
    let mut roots = vec![
        (home.join(".codex"), false, "default".to_owned()),
        (home.join(".claude"), true, "default".into()),
        (home.join(".config/claude"), true, "default".into()),
    ];
    if let Some(dirs) = directories::BaseDirs::new()
        && dirs.home_dir() == home
    {
        for (key, claude) in [("CODEX_HOME", false), ("CLAUDE_CONFIG_DIR", true)] {
            if let Some(path) = std::env::var_os(key).map(std::path::PathBuf::from)
                && path.is_absolute()
                && !roots
                    .iter()
                    .any(|(p, kind, _)| p == &path && *kind == claude)
            {
                let label = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(80)
                    .collect();
                roots.push((path, claude, label));
            }
        }
    }
    let mut visited = HashSet::new();
    for (root, claude, profile) in roots {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        let Ok(root) = root.canonicalize() else {
            continue;
        };
        if !visited.insert((root.clone(), claude)) {
            continue;
        }
        let children: &[&str] = if claude {
            &["projects"]
        } else {
            &["sessions", "archived_sessions"]
        };
        for child in children {
            let dir = root.join(child);
            if !within_no_symlink(&root, &dir) {
                continue;
            }
            let mut files = vec![];
            walk(&dir, &mut files, 0);
            if files.len() >= 4096 {
                h.partial = true;
            }
            for path in files {
                let at = file_updated(&path);
                if at >= now - journal::KEEP {
                    sources.push((at, path, claude, profile.clone()));
                }
            }
        }
    }
    sources.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
    let mut ids: std::collections::HashMap<_, _> = h
        .events
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.clone(), i))
        .collect();
    cursors.retain(|_, state| state.seen >= now - journal::KEEP);
    let mut scan = Scan {
        cursors,
        budget: 128 * 1024 * 1024,
        now,
        stop,
        lost: false,
    };
    let mut capped = false;
    for (_, path, claude, profile) in sources {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        if scan.budget == 0 || capped {
            h.partial = true;
            break;
        }
        let mut emit = |mut event: Usage| {
            if event.to < now - journal::KEEP || event.to > now {
                return;
            }
            if let Some(&index) = ids.get(&event.id) {
                let old = &mut h.events[index];
                old.input = old.input.max(event.input);
                old.output = old.output.max(event.output);
                old.cached = old.cached.max(event.cached);
                old.from = old.from.min(event.from);
                old.to = old.to.max(event.to);
                return;
            }
            if h.events.len() >= 500_000 {
                capped = true;
                return;
            }
            event.profile.clone_from(&profile);
            event.timing = "event".to_owned();
            ids.insert(event.id.clone(), h.events.len());
            h.events.push(event);
        };
        match scan.file(&path, claude, &mut emit) {
            Ok(complete) => {
                h.files += 1;
                h.partial |= !complete;
            }
            Err(_) => h.partial = true,
        }
    }
    h.coverage
        .push(format!("Codex + Claude · {} logs", scan.cursors.len()));
    scan.lost || capped
}
#[cfg(test)]
mod tests {
    use super::*;
    fn count_event(t: i64, last: u64, total: u64) -> Value {
        json!({"type":"event_msg","timestamp":chrono::DateTime::from_timestamp(t,0).unwrap().to_rfc3339(),
          "payload":{"type":"token_count","info":{
            "total_token_usage":{"input_tokens":total,"output_tokens":total/2,"cached_input_tokens":total/2},
            "last_token_usage":{"input_tokens":last,"output_tokens":last/2,"cached_input_tokens":last/2}}}})
    }
    #[test]
    fn invalid_timestamp_does_not_consume_a_counter_delta() {
        let mut state = Codex::default();
        state.event(&count_event(1, 100, 100), "a").unwrap();
        let mut bad = count_event(2, 50, 150);
        bad["timestamp"] = json!("not a time");
        assert!(state.event(&bad, "a").is_none());
        let next = state.event(&count_event(3, 50, 200), "a").unwrap();
        assert_eq!((next.input, next.cached, next.output), (100, 50, 50));
    }
    #[test]
    fn totals_deltas_rebases_and_fork_replays() {
        let mut state = Codex::default();
        let first = state.event(&count_event(1, 10, 40), "session").unwrap();
        assert_eq!((first.input, first.cached, first.output), (10, 5, 5));
        assert!(state.event(&count_event(2, 10, 40), "session").is_none());
        assert_eq!(
            state
                .event(&count_event(3, 10, 60), "session")
                .unwrap()
                .input,
            20
        );
        assert!(state.event(&count_event(4, 2, 20), "session").is_none());
        for id in ["a", "b"] {
            state.event(&json!({"type":"session_meta","timestamp":"1970-01-01T00:00:10Z","payload":{"id":id}}),"session");
        }
        assert!(state.event(&count_event(15, 10, 60), "session").is_none());
        assert_eq!(
            state
                .event(&count_event(16, 5, 65), "session")
                .unwrap()
                .input,
            5
        );
    }
    #[test]
    fn claude_streams_take_maxima_without_adding_reasoning() {
        let line = |n, k| {
            json!({"type":"assistant","timestamp":"2026-01-01T00:00:00Z","sessionId":"test",
          "message":{"id":"a","content":"private","usage":{"input_tokens":n,"output_tokens":k,
          "cache_read_input_tokens":7,"cache_creation_input_tokens":3}}})
        };
        let mut pending = None;
        for v in [line(20, 1), line(18, 4)] {
            assert!(Claude::push(&mut pending, Claude::parse(&v, "").unwrap()).is_none())
        }
        let row = pending.unwrap().finish().unwrap();
        assert_eq!((row.input, row.output, row.cached), (30, 4, 7));
        assert_eq!(row.session, "test");
        let mut err = line(3, 4);
        err["isApiErrorMessage"] = json!(true);
        assert!(Claude::parse(&err, "").is_none());
    }
    #[test]
    fn deduplicates_across_archives_and_ignores_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let now = Local::now().timestamp();
        let data = format!(
            "{}\n{}\n",
            json!({"type":"session_meta","payload":{"id":"same","originator":"codex_cli_rs"}}),
            count_event(now, 10, 10)
        );
        for n in ["sessions", "archived_sessions"] {
            let dir = home.join(".codex").join(n);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("test.jsonl"), &data).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            home.join(".codex/sessions/test.jsonl"),
            home.join(".codex/sessions/other.jsonl"),
        )
        .unwrap();
        let mut history = History::default();
        for _ in 0..2 {
            collect(&mut history, &home, now * 1000, &AtomicBool::new(false));
        }
        assert_eq!(history.events.len(), 1);
        assert_eq!(history.events[0].app, "Codex CLI");
        assert_eq!(history.files, 4);
    }
}
