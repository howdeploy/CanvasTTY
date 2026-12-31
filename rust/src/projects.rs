use serde_json::{Map, Value};
use std::collections::HashMap;

fn valid_text(s: &str, max: usize) -> bool {
    s.encode_utf16().count() <= max && !s.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
}

fn absolute(path: &str, win: bool) -> bool {
    if win {
        let b = path.as_bytes();
        (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\'))
            || (b.len() >= 2 && matches!(b[0], b'/' | b'\\') && b[0] == b[1])
    } else {
        path.starts_with('/')
    }
}

pub(crate) fn trim_path(path: &str, win: bool) -> String {
    let root_len = if win {
        let b = path.as_bytes();
        if b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'/' | b'\\')
        {
            3
        } else if path.starts_with("\\\\") || path.starts_with("//") {
            2
        } else if path.starts_with(['/', '\\']) {
            1
        } else {
            0
        }
    } else if path.starts_with('/') {
        1
    } else {
        0
    };
    let mut end = path.len();
    while end > root_len && (path[..end].ends_with('/') || win && path[..end].ends_with('\\')) {
        end -= 1;
    }
    path[..end].to_string()
}

pub(crate) fn path_identity(path: &str, environment: bool, win: bool) -> String {
    if environment {
        let mut p = path.to_string();
        loop {
            let suffix = if win {
                p.ends_with("/.") || p.ends_with("\\.")
            } else {
                p.ends_with("/.")
            };
            if suffix {
                p.truncate(p.len() - 2);
            } else {
                break;
            }
        }
        if p.is_empty() {
            return "/".into();
        }
        if win && p.len() == 2 && p.as_bytes()[1] == b':' {
            p.push('\\');
        }
        return p;
    }
    let slash = |c: char| if win { c == '/' || c == '\\' } else { c == '/' };
    let chars: Vec<char> = path.chars().collect();
    let prefix_len = if win && chars.len() >= 2 && slash(chars[0]) && slash(chars[1]) {
        2
    } else if !chars.is_empty() && slash(chars[0]) {
        1
    } else {
        0
    };
    let prefix = if prefix_len == 2 {
        "\\\\"
    } else if prefix_len == 1 {
        if win { "\\" } else { "/" }
    } else {
        ""
    };
    let mut parts = Vec::new();
    let mut part = String::new();
    for &c in &chars[prefix_len..] {
        if slash(c) {
            if !part.is_empty() && part != "." {
                parts.push(std::mem::take(&mut part));
            } else {
                part.clear();
            }
        } else {
            part.push(c);
        }
    }
    if !part.is_empty() && part != "." {
        parts.push(part);
    }
    let mut id = format!("{}{}", prefix, parts.join(if win { "\\" } else { "/" }));
    if win {
        if id.len() == 2 && id.as_bytes()[1] == b':' {
            id.push('\\');
        }
        id.make_ascii_lowercase();
    } else if id.is_empty() {
        id.push('/');
    }
    id
}

fn environment_key(value: Option<&Value>) -> Option<String> {
    let Some(env) = value else {
        return Some("null".into());
    };
    let obj = env.as_object()?;
    let plugin = obj.get("pluginId")?.as_str()?;
    let kind = obj.get("kind")?.as_str()?;
    if plugin.is_empty()
        || plugin.len() > 200
        || kind.is_empty()
        || kind.len() > 128
        || !valid_text(plugin, 200)
        || !valid_text(kind, 128)
    {
        return None;
    }
    let options = obj.get("options")?.as_object()?;
    if options.len() != 1 {
        return None;
    }
    let digest = options.get("digest")?.as_str()?;
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    serde_json::to_string(&(plugin, kind, digest)).ok()
}

fn entry_key(path: &str, env: Option<&Value>, win: bool) -> Option<String> {
    let e = environment_key(env)?;
    Some(format!(
        "{}\0{}",
        path_identity(path, env.is_some(), win),
        e
    ))
}

pub fn normalize(rows: &Value, win: bool) -> Value {
    let Some(rows) = rows.as_array() else {
        return Value::Array(Vec::new());
    };
    let mut entries: HashMap<String, Value> = HashMap::new();
    let mut order = Vec::new();
    for row in rows {
        let Some(obj) = row.as_object() else { continue };
        let Some(path) = obj.get("path").and_then(Value::as_str) else {
            continue;
        };
        let Some(at) = obj.get("lastLaunchedAt").and_then(Value::as_i64) else {
            continue;
        };
        let Some(favorite) = obj.get("favorite").and_then(Value::as_bool) else {
            continue;
        };
        if !valid_text(path, 4096)
            || !absolute(path, win)
            || !(1..=9_007_199_254_740_991).contains(&at)
        {
            continue;
        }
        let env = obj.get("environment");
        if env.is_some_and(|v| v.as_object().is_none_or(|o| o.len() != 3)) {
            continue;
        }
        if env.is_some() && environment_key(env).is_none() {
            continue;
        }
        let saved = trim_path(path, win);
        let key = entry_key(&saved, env, win).unwrap();
        let mut clean = Map::new();
        clean.insert("path".into(), Value::String(saved));
        if let Some(env) = env {
            clean.insert("environment".into(), env.clone());
        }
        clean.insert("lastLaunchedAt".into(), Value::from(at));
        clean.insert("favorite".into(), Value::Bool(favorite));
        if let Some(old) = entries.get_mut(&key) {
            let old_at = old["lastLaunchedAt"].as_i64().unwrap_or(0);
            if at > old_at {
                clean.insert(
                    "favorite".into(),
                    Value::Bool(favorite || old["favorite"].as_bool().unwrap_or(false)),
                );
                *old = Value::Object(clean);
            } else if favorite {
                old["favorite"] = Value::Bool(true);
            }
        } else {
            order.push(key.clone());
            entries.insert(key, Value::Object(clean));
        }
    }
    let mut values: Vec<Value> = order
        .into_iter()
        .filter_map(|k| entries.remove(&k))
        .collect();
    values.sort_by(|a, b| {
        b["lastLaunchedAt"]
            .as_i64()
            .cmp(&a["lastLaunchedAt"].as_i64())
    });
    Value::Array(values)
}

pub fn record(rows: &mut Value, path: &str, at: i64, win: bool) {
    if at <= 0 || !valid_text(path, 4096) || !absolute(path, win) {
        return;
    }
    let current = normalize(rows, win);
    let new_key = entry_key(&trim_path(path, win), None, win).unwrap();
    if current.as_array().is_some_and(|a| {
        a.iter().any(|v| {
            entry_key(v["path"].as_str().unwrap_or(""), v.get("environment"), win).as_deref()
                == Some(&new_key)
                && v["lastLaunchedAt"].as_i64().unwrap_or(0) > at
        })
    }) {
        return;
    }
    let mut combined = vec![
        serde_json::json!({"path": trim_path(path, win), "lastLaunchedAt": at, "favorite": false}),
    ];
    if let Some(existing) = current.as_array() {
        for row in existing {
            let k = entry_key(
                row["path"].as_str().unwrap_or(""),
                row.get("environment"),
                win,
            );
            if k.as_deref() == Some(&new_key) {
                combined[0]["favorite"] = Value::Bool(row["favorite"].as_bool().unwrap_or(false));
            } else {
                combined.push(row.clone());
            }
        }
    }
    *rows = normalize(&Value::Array(combined), win);
}

pub fn favorite(rows: &mut Value, index: usize, value: bool) -> bool {
    let Some(entry) = rows
        .as_array_mut()
        .and_then(|a| a.get_mut(index))
        .filter(|v| v.is_object())
    else {
        return false;
    };
    entry["favorite"] = Value::Bool(value);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_drive_identity_ignores_case() {
        let rows = serde_json::json!([
            {"path":"C:\\Work\\.","lastLaunchedAt":4,"favorite":false},
            {"path":"c:/work/","lastLaunchedAt":8,"favorite":true}
        ]);
        let got = normalize(&rows, true);
        assert_eq!(got.as_array().unwrap().len(), 1);
        assert_eq!(got[0]["path"], "c:/work");
        assert_eq!(got[0]["favorite"], true);
    }

    #[test]
    fn posix_paths_collapse_components_and_sort_recent_first() {
        let rows = serde_json::json!([
            {"path":"/a//./b/","lastLaunchedAt":2,"favorite":false},
            {"path":"/a/b","lastLaunchedAt":5,"favorite":false},
            {"path":"/z","lastLaunchedAt":9,"favorite":false}
        ]);
        let got = normalize(&rows, false);
        assert_eq!(got.as_array().unwrap().len(), 2);
        assert_eq!(got[0]["path"], "/z");
        assert_eq!(got[1]["lastLaunchedAt"], 5);
    }

    #[test]
    fn rejects_relative_and_malformed_entries() {
        let rows = serde_json::json!([
            {"path":"relative","lastLaunchedAt":1,"favorite":false},
            {"path":"/ok\u{0}bad","lastLaunchedAt":2,"favorite":false},
            {"path":"/ok","lastLaunchedAt":0,"favorite":false}
        ]);
        assert_eq!(normalize(&rows, false), serde_json::json!([]));
    }

    #[test]
    fn record_and_favorite() {
        let mut rows = serde_json::json!([
            {"path":"/a","lastLaunchedAt":2,"favorite":true},
            {"path":"/b","lastLaunchedAt":5,"favorite":false}
        ]);
        record(&mut rows, "/a/", 7, false);
        assert_eq!(rows[0]["path"], "/a");
        assert_eq!(rows[0]["favorite"], true);
        assert!(favorite(&mut rows, 1, true));
        assert_eq!(rows[1]["favorite"], true);
        assert!(!favorite(&mut rows, 8, true));
    }
}

pub fn clipboard(text: &str) -> Option<String> {
    let path = text
        .split(['\r', '\n'])
        .map(|s| {
            let s = s.trim();
            if s.len() > 1
                && ((s.starts_with('"') && s.ends_with('"'))
                    || (s.starts_with('\'') && s.ends_with('\'')))
            {
                s[1..s.len() - 1].trim()
            } else {
                s
            }
        })
        .find(|s| {
            absolute(s, true)
                || s.starts_with('/')
                || s.to_ascii_lowercase().starts_with("file://")
                || s.starts_with("~/")
        })?;
    if !valid_text(path, 4096) {
        return None;
    }
    if !path.to_ascii_lowercase().starts_with("file://") {
        return Some(path.into());
    }
    let url = url::Url::parse(path).ok()?;
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let mut buf = percent_encoding::percent_decode_str(url.path())
        .decode_utf8()
        .ok()?
        .into_owned();
    if let Some(host) = url.host_str().filter(|n| !n.is_empty()) {
        buf = format!("//{host}{buf}")
    } else if buf.starts_with('/') && absolute(&buf[1..], true) {
        buf.remove(0);
    }
    if buf.is_empty() || !valid_text(&buf, 4096) {
        return None;
    }
    Some(buf)
}
pub fn normalize_directory(directory: &str) -> Option<std::path::PathBuf> {
    let input = directory.trim();
    if !valid_text(input, 4096) {
        return None;
    }
    let p = if input == "~" || input.starts_with("~/") {
        directories::BaseDirs::new()?
            .home_dir()
            .join(input.strip_prefix("~/").unwrap_or(""))
    } else {
        input.into()
    };
    (p.is_absolute() && p.is_dir()).then_some(p)
}
#[test]
fn clipboard_selects_one_valid_text_path() {
    assert_eq!(
        clipboard(
            "# file list\r\ncopy\r\n\"file:///home/demo/%D0%A2%D0%B5%D1%81%D1%82%201\"\n/tmp/other"
        )
        .unwrap(),
        "/home/demo/Тест 1"
    );
    assert_eq!(clipboard("file:///C:/Project%20A").unwrap(), "C:/Project A");
    assert_eq!(clipboard("'~/my folder'").unwrap(), "~/my folder");
    assert!(clipboard("relative").is_none());
    assert!(clipboard("file:///tmp/%00foo").is_none());
}
