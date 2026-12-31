//! Bounded local metadata readers. Only complete JSONL records may supply a title or working directory.
use super::*;
use std::io::{Seek, SeekFrom};

pub(super) fn summary(path: &Path) -> Option<Value> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    serde_json::from_reader(fs::File::open(path).ok()?.take(MAX_BYTES + 1)).ok()
}

fn prompt(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        return safe_text(text, 256);
    }
    let mut text = String::new();
    for part in value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v["text"].as_str())
    {
        if !text.is_empty() {
            text.push(' ');
        }
        text.extend(part.chars().take(256));
        if text.len() >= 1024 {
            break;
        }
    }
    safe_text(&text, 256)
}

// A transcript can contain very large single-line tool results. Skip those without allocating the line.
fn visit_lines(path: &Path, keys: &[&str], mut visit: impl FnMut(Value)) {
    let Ok(file) = fs::File::open(path) else {
        return;
    };
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader
            .by_ref()
            .take((MAX_LINE + 1) as u64)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => break,
            Ok(_) if line.len() > MAX_LINE && !line.ends_with(b"\n") => {
                if reader.skip_until(b'\n').is_err() {
                    break;
                }
                continue;
            }
            _ => {}
        }
        if let Ok(raw) = std::str::from_utf8(&line)
            && (keys.is_empty() || keys.iter().any(|key| raw.contains(key)))
            && let Ok(row) = serde_json::from_str(raw)
        {
            visit(row);
        }
    }
}

fn edges(path: &Path) -> Option<Vec<Value>> {
    let mut file = fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let limit = MAX_LINE as u64;
    let mut rows = Vec::new();
    for offset in [0, limit.max(size.saturating_sub(limit))] {
        if offset >= size {
            break;
        }
        let start = offset.saturating_sub(1);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut bytes = Vec::new();
        file.by_ref()
            .take(limit + offset - start)
            .read_to_end(&mut bytes)
            .ok()?;
        let mut lines = bytes.split(|b| *b == b'\n');
        if offset > 0 {
            lines.next();
        }
        if start + (bytes.len() as u64) < size {
            lines.next_back();
        }
        rows.extend(lines.filter_map(|line| serde_json::from_slice::<Value>(line).ok()));
    }
    Some(rows)
}
fn jsonl(path: &Path, kind: usize) -> Option<Record> {
    let rows = edges(path)?;
    let header = rows.iter().find(|v| {
        if matches!(kind, 8 | 11) {
            v["type"] == "session"
        } else {
            v["sessionId"].is_string() && v["cwd"].is_string()
        }
    })?;
    if header["isSidechain"] == true {
        return None;
    }
    let id = header["sessionId"]
        .as_str()
        .or_else(|| header["id"].as_str())
        .or_else(|| path.file_stem()?.to_str())?;
    let mut title = header["title"].as_str().unwrap_or_default().to_owned();
    let mut rename = |v: &Value| {
        let value = match v["type"].as_str().unwrap_or_default() {
            "session_info" => v["name"].as_str(),
            "title" | "title_change" => v["title"].as_str(),
            "custom-title" => v["customTitle"].as_str(),
            "summary" if title.is_empty() => v["summary"].as_str(),
            _ if v["subtype"] == "custom_title" => v["systemPayload"]["customTitle"].as_str(),
            _ => None,
        };
        if let Some(name) = value {
            title = safe_text(name, 256);
        }
    };
    for row in &rows {
        rename(row);
    }
    if matches!(kind, 2 | 8) && fs::metadata(path).is_ok_and(|m| m.len() > 2 * MAX_LINE as u64) {
        visit_lines(path, &["custom-title", "summary", "session_info"], |v| {
            if matches!(
                v["type"].as_str(),
                Some("custom-title" | "summary" | "session_info")
            ) {
                rename(&v)
            }
        });
    }
    if title.is_empty()
        && let Some(row) = rows.iter().find(|r| {
            r["type"] == "user" || (r["type"] == "message" && r["message"]["role"] == "user")
        })
    {
        let msg = &row["message"];
        if let Some(value) = [&msg["content"], &msg["parts"], msg, &row["content"]]
            .into_iter()
            .find(|v| !v.is_null())
        {
            title = prompt(value);
        }
    }
    make(kind, id, &header["cwd"], &title, file_updated(path))
}

pub(super) fn jsonl_store(dir: &Path, kind: usize) -> Vec<Record> {
    let mut files = Vec::new();
    walk(dir, &mut files, 0);
    files
        .into_iter()
        .filter(|p| {
            kind != 2
                || !p
                    .strip_prefix(dir)
                    .unwrap_or(p)
                    .iter()
                    .any(|v| v == "subagents")
        })
        .filter_map(|p| jsonl(&p, kind))
        .collect()
}

fn first_line(path: &Path) -> Option<Value> {
    let file = fs::File::open(path).ok()?;
    let mut line = String::new();
    BufReader::new(file.take(MAX_LINE as u64 + 1))
        .read_line(&mut line)
        .ok()?;
    if line.len() > MAX_LINE && !line.ends_with('\n') {
        return None;
    }
    serde_json::from_str(&line).ok()
}
pub(super) fn codex(root: &Path) -> Vec<Record> {
    let mut titles = std::collections::HashMap::new();
    let index = root.join("session_index.jsonl");
    if within_no_symlink(root, &index) && index.is_file() {
        visit_lines(&index, &[], |v| {
            if let Some(id) = v["id"].as_str()
                && valid_id(id)
            {
                titles.insert(
                    id.to_owned(),
                    (
                        safe_text(v["thread_name"].as_str().unwrap_or_default(), 256),
                        timestamp(&v["updated_at"]),
                    ),
                );
            }
        });
    }
    let mut files = Vec::new();
    for name in ["sessions", "archived_sessions"] {
        let dir = root.join(name);
        if within_no_symlink(root, &dir) {
            walk(&dir, &mut files, 0);
        }
    }
    files
        .into_iter()
        .filter_map(|path| {
            if !path.file_name()?.to_str()?.starts_with("rollout-") {
                return None;
            }
            let row = first_line(&path)?;
            if row["type"] != "session_meta" {
                return None;
            }
            let header = &row["payload"];
            let source = &header["source"];
            if !source["subagent"].is_null()
                || source
                    .as_str()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .is_some_and(|v| !v["subagent"].is_null())
            {
                return None;
            }
            let id = header["id"]
                .as_str()
                .or_else(|| header["session_id"].as_str())?;
            let index = titles.get(id);
            let at = index
                .and_then(|v| v.1)
                .or_else(|| timestamp(&header["timestamp"]))
                .or_else(|| timestamp(&row["timestamp"]))
                .unwrap_or_default();
            make(
                1,
                id,
                &header["cwd"],
                index.map_or("", |v| &v.0),
                file_updated(&path).max(at),
            )
        })
        .collect()
}
fn grok(path: &Path) -> Option<Record> {
    let v = summary(path)?;
    let info = &v["info"];
    let date = ["last_active_at", "updated_at", "created_at"]
        .into_iter()
        .find_map(|key| timestamp(&v[key]))?;
    let title = v["generated_title"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| v["session_summary"].as_str())
        .unwrap_or_default();
    make(6, info["id"].as_str()?, &info["cwd"], title, date)
}
fn cursor(path: &Path) -> Option<Record> {
    let dir = path.parent()?;
    let v = summary(&dir.join("meta.json"))?;
    if v["schemaVersion"] != 1 || v["hasConversation"] != true || v["isSubagent"] == true {
        return None;
    }
    make(
        12,
        dir.file_name()?.to_str()?,
        &v["cwd"],
        v["title"].as_str().unwrap_or_default(),
        v["updatedAtMs"]
            .as_i64()
            .or_else(|| v["createdAtMs"].as_i64())?,
    )
}
pub(super) fn sidecars(root: &Path, kind: usize) -> Vec<Record> {
    let (dir, filename) = if kind == 6 {
        ("sessions", "summary.json")
    } else {
        ("chats", "store.db")
    };
    let dir = root.join(dir);
    let mut files = Vec::new();
    if within_no_symlink(root, &dir) {
        walk_matching(&dir, &mut files, 0, &|p| {
            p.file_name().is_some_and(|v| v == filename)
        });
    }
    files
        .into_iter()
        .filter_map(|path| {
            if kind == 6 {
                grok(&path)
            } else {
                cursor(&path)
            }
        })
        .collect()
}
fn kimi_code(path: &Path) -> Option<Record> {
    let dir = path.parent()?;
    let id = dir.file_name()?.to_str()?;
    if !id.starts_with("session_") && !id.starts_with("ses_") {
        return None;
    }
    let v = summary(path)?;
    if v["version"] != 2 || v["id"] != id || v["custom"]["child_session_kind"] == "child" {
        return None;
    }
    let mut title = prompt(&v["title"]);
    if title.is_empty() {
        title = prompt(&v["lastPrompt"]);
    }
    let wire = dir.join("agents/main/wire.jsonl");
    if title.is_empty() && within_no_symlink(dir, &wire) && wire.is_file() {
        visit_lines(&wire, &["turn.prompt"], |row| {
            if row["type"] == "turn.prompt"
                && row["agentId"] == "main"
                && row["origin"]["kind"] == "user"
            {
                let next = prompt(&row["input"]);
                if !next.is_empty() {
                    title = next;
                }
            }
        });
    }
    make(
        4,
        id,
        &v["cwd"],
        &title,
        v["updatedAt"]
            .as_i64()
            .or_else(|| v["createdAt"].as_i64())?,
    )
}

pub(super) fn kimi(modern: &Path, legacy: &Path) -> Vec<Record> {
    use md5::{Digest, Md5};
    let mut files = Vec::new();
    let current = modern.join("sessions");
    if within_no_symlink(modern, &current) {
        walk_matching(&current, &mut files, 0, &|p| {
            p.file_name().is_some_and(|v| v == "state.json")
        });
    }
    let mut out: Vec<_> = files.iter().filter_map(|p| kimi_code(p)).collect();
    let migrated: HashSet<_> = out
        .iter()
        .filter_map(|r| {
            r.id.strip_prefix("session_")
                .or_else(|| r.id.strip_prefix("ses_"))
                .map(str::to_owned)
        })
        .collect();
    let Some(config) = summary(&legacy.join("kimi.json")) else {
        return out;
    };
    for item in config["work_dirs"].as_array().into_iter().flatten() {
        if !item["kaos"].is_null() && item["kaos"] != "local" && item["kaos"] != "" {
            continue;
        }
        let Some(cwd) = item["path"].as_str() else {
            continue;
        };
        let dir = legacy
            .join("sessions")
            .join(format!("{:x}", Md5::digest(cwd)));
        if !within_no_symlink(legacy, &dir) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if out.len() >= MAX_FILES {
                return out;
            }
            let Ok(id) = entry.file_name().into_string() else {
                continue;
            };
            if !entry.file_type().is_ok_and(|t| t.is_dir())
                || migrated.contains(&id.to_ascii_lowercase())
                || resume_args(4, &id).is_none()
            {
                continue;
            }
            let context = entry.path().join("context.jsonl");
            if !fs::symlink_metadata(&context).is_ok_and(|t| t.is_file()) {
                continue;
            }
            let state = summary(&entry.path().join("state.json")).unwrap_or_default();
            let mut title = state["custom_title"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| state["title"].as_str())
                .unwrap_or_default()
                .to_owned();
            if (title.is_empty() || title == "Untitled")
                && let Some(rows) = edges(&context)
                && let Some(user) = rows.iter().find(|r| r["role"] == "user")
            {
                title = prompt(&user["content"]);
            }
            if let Some(record) = make(4, &id, &item["path"], &title, file_updated(&context)) {
                out.push(record);
            }
        }
    }
    out
}
