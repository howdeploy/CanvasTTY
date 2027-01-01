use serde_json::{Map, Value, json};
use std::collections::HashSet;

const KEYS: &[&str] = &[
    "canvasRegions",
    "stickyNotes",
    "fileCards",
    "pluginCanvas",
    "browserCanvas",
    "homeLayout",
    "homeGridSize",
    "homeTime",
    "homeAvatarWallpaper",
    "homeClockWallpaper",
    "homeClockFont",
    "homeClockDesign",
    "homeClockBackgroundBrightness",
    "homeClockBackgroundContrast",
    "palette",
    "appSkin",
    "appearanceFont",
    "canvasBackground",
    "canvasBackgroundPaused",
    "canvasBackgroundFit",
    "canvasColor",
    "pattern",
    "windowTransparency",
    "mediaPath",
    "mediaFit",
    "homeAccentPreset",
    "homeAccentColors",
    "terminalBorderSkin",
    "terminalBackground",
    "terminalBackgroundBrightness",
    "terminalBackgroundContrast",
    "terminalBackgroundSaturation",
    "terminalBackgroundPaused",
    "terminalBackgroundSpeed",
    "terminalBackgroundScale",
    "terminalBackgroundOffsetX",
    "terminalBackgroundOffsetY",
    "terminalBackgroundReadability",
    "terminalBackgroundReadabilityStrength",
    "terminalBackgroundOverrides",
    "terminalSkinDetail",
    "terminalSkinAnimationEnabled",
];
const COLLECTIONS: &[&str] = &["canvasRegions", "stickyNotes", "fileCards", "pluginCanvas"];
const MAX_OPS: usize = 256;
const MAX_BYTES: usize = 48_000;
const MAX_ITEMS: usize = 256;
const MAX_ID: usize = 160;
const MAX_FIELDS: usize = 32;

fn is_collection(key: &str) -> bool {
    COLLECTIONS.contains(&key)
}
fn bounded(v: &Value) -> Result<(), String> {
    if serde_json::to_vec(v)
        .map_err(|_| "Invalid shared document edit.".to_string())?
        .len()
        > MAX_BYTES
    {
        return Err("Invalid shared document edit.".into());
    }
    Ok(())
}
fn valid_objects(v: &Value) -> Result<&Vec<Value>, String> {
    let a = v
        .as_array()
        .ok_or_else(|| "Invalid shared collection.".to_string())?;
    if a.len() > MAX_ITEMS {
        return Err("Invalid shared collection.".into());
    }
    let mut ids = HashSet::new();
    for item in a {
        let id = item
            .as_object()
            .and_then(|o| o.get("id"))
            .and_then(Value::as_str)
            .ok_or_else(|| "Shared objects need an id.".to_string())?;
        if id.len() > MAX_ID || !ids.insert(id) {
            return Err("Shared objects need an id.".into());
        }
    }
    Ok(a)
}
fn object_id(v: &Value) -> Option<&str> {
    v.as_object()?.get("id")?.as_str()
}
pub fn diff(base: &Value, patch: &Value) -> Result<Value, String> {
    bounded(base)?;
    bounded(patch)?;
    let base_obj = base
        .as_object()
        .ok_or_else(|| "Invalid shared settings.".to_string())?;
    let patch_obj = patch
        .as_object()
        .ok_or_else(|| "Invalid shared settings.".to_string())?;
    let mut ops = Vec::new();
    for key in KEYS {
        let Some(next) = patch_obj.get(*key) else {
            continue;
        };
        let old = base_obj.get(*key).cloned().unwrap_or(Value::Null);
        if equivalent(&old, next) {
            continue;
        }
        if is_collection(key) {
            let old_items = if old.is_null() {
                &[][..]
            } else {
                valid_objects(&old)?.as_slice()
            };
            let new_items = valid_objects(next)?;
            let mut ids = Vec::new();
            for item in old_items.iter().chain(new_items.iter()) {
                let id = object_id(item).ok_or_else(|| "Shared objects need an id.".to_string())?;
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            for id in ids {
                let before = old_items
                    .iter()
                    .find(|v| object_id(v) == Some(id))
                    .cloned()
                    .unwrap_or(Value::Null);
                let after = new_items
                    .iter()
                    .find(|v| object_id(v) == Some(id))
                    .cloned()
                    .unwrap_or(Value::Null);
                if equivalent(&before, &after) {
                    continue;
                }
                let mut op = Map::new();
                op.insert("key".into(), json!(key));
                op.insert("id".into(), json!(id));
                op.insert("before".into(), before.clone());
                op.insert("after".into(), after.clone());
                if !before.is_null() && !after.is_null() {
                    let (Some(b), Some(a)) = (before.as_object(), after.as_object()) else {
                        return Err("Invalid shared object.".into());
                    };
                    let names: HashSet<String> = b
                        .keys()
                        .chain(a.keys())
                        .filter(|f| f.as_str() != "id")
                        .cloned()
                        .collect();
                    let fields: Vec<Value> = names
                        .into_iter()
                        .filter(|f| match (b.get(f), a.get(f)) {
                            (Some(b), Some(a)) => !equivalent(a, b),
                            _ => true,
                        })
                        .map(|f| json!(f))
                        .collect();
                    op.insert("fields".into(), Value::Array(fields));
                }
                ops.push(Value::Object(op));
            }
        } else {
            ops.push(json!({"key":key,"before":old,"after":next}));
        }
        if ops.len() > MAX_OPS {
            return Err("Invalid shared document edit.".into());
        }
    }
    let result = Value::Array(ops);
    bounded(&result)?;
    Ok(result)
}

// A coordinate written as 120.0 by Rust becomes 120 on a JSON round trip through JS.
fn equivalent(a: &Value, b: &Value) -> bool {
    a == b
        || match (a, b) {
            (Value::Number(x), Value::Number(y)) => x
                .as_f64()
                .is_some_and(|n| n.abs() < 9007199254740992. && Some(n) == y.as_f64()),
            (Value::Object(a), Value::Object(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .all(|(k, v)| b.get(k).is_some_and(|r| equivalent(v, r)))
            }
            (Value::Array(a), Value::Array(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| equivalent(x, y))
            }
            _ => false,
        }
}
pub fn apply(base: &Value, ops: &Value) -> Result<Value, String> {
    let list = ops
        .as_array()
        .ok_or_else(|| "Invalid shared document edit.".to_string())?;
    if list.len() > MAX_OPS {
        return Err("Invalid shared document edit.".into());
    }
    bounded(ops)?;
    let settings = base
        .as_object()
        .ok_or_else(|| "Invalid shared settings.".to_string())?;
    let mut changed = Map::new();
    for op in list {
        let o = op
            .as_object()
            .ok_or_else(|| "This setting is private to each participant.".to_string())?;
        let key = o
            .get("key")
            .and_then(Value::as_str)
            .filter(|k| KEYS.contains(k) && !["__proto__", "constructor", "prototype"].contains(k))
            .ok_or_else(|| "This setting is private to each participant.".to_string())?;
        let before = o
            .get("before")
            .ok_or_else(|| "Invalid shared document edit.".to_string())?;
        let after = o
            .get("after")
            .ok_or_else(|| "Invalid shared document edit.".to_string())?;
        let current = changed
            .get(key)
            .or_else(|| settings.get(key))
            .cloned()
            .unwrap_or_else(|| {
                if is_collection(key) {
                    Value::Array(Vec::new())
                } else {
                    Value::Null
                }
            });
        if is_collection(key) {
            let id = o
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty() && id.len() <= MAX_ID)
                .ok_or_else(|| "Invalid shared object.".to_string())?;
            let items =
                valid_objects(&current).map_err(|_| "Invalid shared object.".to_string())?;
            let item = items.iter().find(|v| object_id(v) == Some(id));
            let new_value = if after.is_null() {
                if !equivalent(item.unwrap_or(&Value::Null), before) {
                    return Err("Объект изменён другим участником. Повторите действие.".into());
                }
                Value::Array(
                    items
                        .iter()
                        .filter(|v| object_id(v) != Some(id))
                        .cloned()
                        .collect(),
                )
            } else if before.is_null() {
                if item.is_some() || object_id(after) != Some(id) {
                    return Err("Shared object already exists.".into());
                }
                let mut out = items.clone();
                out.push(after.clone());
                Value::Array(out)
            } else {
                let Some(item) = item else {
                    return Err("Shared object was removed.".into());
                };
                let (Some(b), Some(a), Some(current_obj)) =
                    (before.as_object(), after.as_object(), item.as_object())
                else {
                    return Err("Shared object was removed.".into());
                };
                let fields = o
                    .get("fields")
                    .and_then(Value::as_array)
                    .filter(|f| f.len() <= MAX_FIELDS)
                    .ok_or_else(|| "Shared object was removed.".to_string())?;
                let mut next = current_obj.clone();
                for f in fields {
                    let field = f
                        .as_str()
                        .ok_or_else(|| "Invalid shared object field.".to_string())?;
                    if ["id", "__proto__", "constructor", "prototype"].contains(&field) {
                        return Err("Invalid shared object field.".into());
                    }
                    let oldv = current_obj.get(field).cloned().unwrap_or(Value::Null);
                    let bv = b.get(field).cloned().unwrap_or(Value::Null);
                    let av = a.get(field).cloned().unwrap_or(Value::Null);
                    if !equivalent(&oldv, &bv) && !equivalent(&oldv, &av) {
                        return Err("Поле изменено другим участником. Повторите действие.".into());
                    }
                    if a.contains_key(field) {
                        next.insert(field.to_string(), av);
                    } else {
                        next.remove(field);
                    }
                }
                Value::Array(
                    items
                        .iter()
                        .map(|v| {
                            if object_id(v) == Some(id) {
                                Value::Object(next.clone())
                            } else {
                                v.clone()
                            }
                        })
                        .collect(),
                )
            };
            changed.insert(key.to_string(), new_value);
        } else {
            if !equivalent(&current, before) && !equivalent(&current, after) {
                return Err("Настройка изменена другим участником. Повторите действие.".into());
            }
            changed.insert(key.to_string(), after.clone());
        }
        if changed.len() > MAX_OPS {
            return Err("Invalid shared document edit.".into());
        }
    }
    let out = Value::Object(changed);
    bounded(&out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn simultaneous_changes_and_fields() {
        let base = json!({"palette":"a", "stickyNotes":[{"id":"n1","text":"old","x":1},{"id":"n2","text":"keep"}]});
        let patch = json!({"palette":"b", "stickyNotes":[{"id":"n1","text":"new","x":1},{"id":"n2","text":"keep"},{"id":"n3","text":"added"}]});
        let ops = diff(&base, &patch).expect("diff");
        let applied = apply(&base, &ops).expect("apply");
        assert_eq!(applied["palette"], "b");
        assert_eq!(applied["stickyNotes"][0]["text"], "new");
        assert_eq!(applied["stickyNotes"].as_array().map(Vec::len), Some(3));
    }
    #[test]
    fn rejects_invalid_keys_and_malformed_input() {
        assert!(
            apply(
                &json!({}),
                &json!([{"key":"private","before":null,"after":1}])
            )
            .is_err()
        );
        assert!(apply(&json!({}), &json!({})).is_err());
        assert!(diff(&json!({}), &json!({"stickyNotes":"bad"})).is_err());
    }
    #[test]
    fn enforces_limits() {
        let ops = Value::Array(
            (0..257)
                .map(|_| json!({"key":"palette","before":null,"after":1}))
                .collect(),
        );
        assert!(apply(&json!({}), &ops).is_err());
        let id = "x".repeat(MAX_ID + 1);
        assert!(diff(&json!({}), &json!({"stickyNotes":[{"id":id}]})).is_err());
    }
}
