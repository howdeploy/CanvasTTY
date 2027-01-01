//! Optional plugin modules own a disjoint set of files and explicit extra permissions.
use super::{MAX_ENTRIES, MAX_FILE, MAX_TOTAL, resource, safe_relative, text, valid_id};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

fn only(row: &Value, fields: &[&str]) -> Result<(), String> {
    if row
        .as_object()
        .is_none_or(|v| v.keys().any(|k| !fields.contains(&k.as_str())))
    {
        return Err("Unexpected plugin declaration".into());
    }
    Ok(())
}
fn files<'a>(
    items: &'a Value,
    owner: &'a str,
    owned: &mut HashMap<&'a str, &'a str>,
) -> Result<(), String> {
    let mut total = 0;
    for item in items
        .as_array()
        .filter(|a| (1..=MAX_ENTRIES).contains(&a.len()))
        .ok_or("Expected plugin assets")?
    {
        only(item, &["path", "sha256", "bytes"])?;
        let path = text(item, "path", 1, 180)?;
        safe_relative(path)?;
        if matches!(
            path,
            "canvastty.plugin.json" | "metadata/canvastty.plugin.json"
        ) || owned.insert(path, owner).is_some()
        {
            return Err("Duplicate or reserved module asset".into());
        }
        let digest = text(item, "sha256", 64, 64)?;
        total += item["bytes"]
            .as_u64()
            .filter(|n| *n <= MAX_FILE)
            .ok_or("Invalid module asset size")?;
        if total > MAX_TOTAL || digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("Invalid asset size or checksum".into());
        }
    }
    Ok(())
}
fn hooks(v: &Value) -> Result<(), String> {
    let Some(list) = v.get("hooks") else {
        return Ok(());
    };
    let mut ids = HashSet::new();
    for hook in list
        .as_array()
        .filter(|v| (1..=16).contains(&v.len()))
        .ok_or("Invalid plugin hooks")?
    {
        only(
            hook,
            &[
                "id",
                "title",
                "description",
                "entry",
                "providers",
                "events",
                "module",
            ],
        )?;
        let id = text(hook, "id", 1, 64)?;
        if !valid_id(id, 64) || !ids.insert(id) {
            return Err("Invalid or duplicate hook id".into());
        }
        text(hook, "title", 1, 80)?;
        if hook.get("description").is_some() {
            text(hook, "description", 1, 240)?;
        }
        let entry = safe_relative(text(hook, "entry", 1, 180)?)?;
        if !matches!(
            entry.extension().and_then(|v| v.to_str()),
            Some("js" | "mjs" | "cjs")
        ) {
            return Err("Invalid hook entry".into());
        }
        for key in ["providers", "events"] {
            let mut seen = HashSet::new();
            for item in hook[key]
                .as_array()
                .filter(|a| !a.is_empty())
                .ok_or("Invalid hook filter")?
            {
                let s = item.as_str().ok_or("Expected hook filter name")?;
                let valid = if key == "providers" {
                    crate::agents::KINDS
                        .iter()
                        .any(|&i| crate::workspace::APPS[i].to_ascii_lowercase() == s)
                } else {
                    matches!(
                        s,
                        "session-start"
                            | "prompt-submit"
                            | "permission-request"
                            | "permission-result"
                            | "after-tool"
                            | "stop"
                            | "session-end"
                    )
                };
                if !valid || !seen.insert(s) {
                    return Err("Invalid or duplicate hook filter".into());
                }
            }
        }
    }
    Ok(())
}
pub(super) fn validate(v: &Value) -> Result<(), String> {
    hooks(v)?;
    let mut owned = HashMap::new();
    if let Some(core) = v.get("coreFiles") {
        files(core, "", &mut owned)?
    }
    let mut modules = HashMap::new();
    if let Some(input) = v.get("modules") {
        for item in input
            .as_array()
            .filter(|a| a.len() <= 16)
            .ok_or("Invalid module list")?
        {
            only(
                item,
                &[
                    "id",
                    "title",
                    "description",
                    "defaultSelected",
                    "permissions",
                    "files",
                ],
            )?;
            let id = text(item, "id", 1, 64)?;
            if !valid_id(id, 64) || modules.insert(id, item).is_some() {
                return Err("Invalid or duplicate module id".into());
            }
            text(item, "title", 1, 80)?;
            if item.get("description").is_some() {
                text(item, "description", 1, 240)?;
            }
            if item.get("defaultSelected").is_some_and(|v| !v.is_boolean()) {
                return Err("Expected boolean defaultSelected".into());
            }
            super::permissions(&item["permissions"])?;
            files(&item["files"], id, &mut owned)?;
        }
        if !modules.is_empty() && v.get("coreFiles").is_none() {
            return Err("Missing core files for modular plugin".into());
        }
    }
    for key in ["services", "contributions", "hooks"] {
        for entry in v[key].as_array().into_iter().flatten() {
            let id = entry
                .get("module")
                .map_or(Some(""), Value::as_str)
                .ok_or("Invalid module reference")?;
            if entry.get("module").is_some() && !modules.contains_key(id) {
                return Err("Unknown module".into());
            }
            if !modules.is_empty() {
                for file in [Some(&entry["entry"]), entry.get("icon")]
                    .into_iter()
                    .flatten()
                {
                    if owned
                        .get(file.as_str().ok_or("Invalid module path")?)
                        .copied()
                        != Some(id)
                    {
                        return Err("Entry belongs to a different module".into());
                    }
                }
            }
            if key == "services" {
                for (field, permission) in [
                    ("tools", "tools:agents"),
                    ("launch", "launch:contribute"),
                    ("decide", "decision:provide"),
                    ("environments", "environment:provide"),
                    ("browserEngine", "browser:engine"),
                    ("cardActions", "cards:decorate"),
                ] {
                    if entry.get(field).is_some()
                        && ![Some(v), modules.get(id).copied()]
                            .into_iter()
                            .flatten()
                            .any(|decl| {
                                decl["permissions"]
                                    .as_array()
                                    .is_some_and(|a| a.iter().any(|p| p == permission))
                            })
                    {
                        return Err(format!("Service requires {permission}"));
                    }
                }
            }
        }
    }
    if let Some(setting) = v.get("settingsContribution")
        && !v["contributions"].as_array().is_some_and(|a| {
            a.iter()
                .any(|e| e["id"] == *setting && e["kind"] == "canvas-app")
        })
    {
        return Err("Settings must refer to a canvas app".into());
    }
    Ok(())
}

pub(crate) fn defaults(v: &Value) -> Vec<String> {
    v["modules"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["defaultSelected"] != false)
        .filter_map(|m| m["id"].as_str().map(str::to_owned))
        .collect()
}
pub(crate) fn selected(mut v: Value, enabled: &[String]) -> Value {
    if v.get("modules").is_none() {
        return v;
    }
    let active = |id: &Value| enabled.iter().any(|s| id == s);
    let mut merged = v["permissions"].as_array().cloned().unwrap_or_default();
    for m in v["modules"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| active(&m["id"]))
    {
        for p in m["permissions"].as_array().into_iter().flatten() {
            if !merged.contains(p) {
                merged.push(p.clone())
            }
        }
    }
    v["permissions"] = Value::Array(merged);
    for key in ["contributions", "services", "hooks"] {
        if let Some(entries) = v.get_mut(key).and_then(Value::as_array_mut) {
            entries.retain(|row| row.get("module").is_none_or(active));
            if key != "contributions" && entries.is_empty() {
                v.as_object_mut().unwrap().remove(key);
            }
        }
    }
    if let Some(settings) = v.get("settingsContribution")
        && !v["contributions"]
            .as_array()
            .is_some_and(|a| a.iter().any(|item| item["id"] == *settings))
    {
        v.as_object_mut().unwrap().remove("settingsContribution");
    }
    v
}
#[cfg(any(test, not(target_os = "linux"), feature = "linux-webkit"))]
pub(crate) fn assets(v: &Value, enabled: &[String]) -> Option<HashSet<String>> {
    let modules = v["modules"].as_array().filter(|a| !a.is_empty())?;
    Some(
        std::iter::once(&v["coreFiles"])
            .chain(
                modules
                    .iter()
                    .filter(|m| enabled.iter().any(|s| m["id"] == *s))
                    .map(|m| &m["files"]),
            )
            .flat_map(|v| v.as_array().into_iter().flatten())
            .filter_map(|a| a["path"].as_str().map(String::from))
            .collect(),
    )
}
pub(super) fn verify(root: &Path, v: &Value) -> Result<(), String> {
    for files in std::iter::once(&v["coreFiles"]).chain(
        v["modules"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| &m["files"]),
    ) {
        for item in files.as_array().into_iter().flatten() {
            let path = item["path"].as_str().ok_or("Missing module file")?;
            let data = resource(root, path)?;
            if item["bytes"].as_u64() != Some(data.len() as u64)
                || !item["sha256"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&hex::encode(Sha256::digest(&data))))
            {
                return Err(format!("Module checksum mismatch: {path}"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn selected_modules_own_assets_and_do_not_share_undeclared_permissions() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        let asset = |name: &str| {
            std::fs::write(root.join(name), name).unwrap();
            json!({"path":name,"bytes":name.len(),"sha256":hex::encode(Sha256::digest(name.as_bytes()))})
        };
        let mut manifest = json!({
            "id":"org.test.modules","name":"Modules","version":"1.0.0","apiVersion":2,
            "description":"Optional tools","permissions":["storage"],"coreFiles":[asset("base.css")],
            "settingsContribution":"config",
            "modules":[{"id":"tools","title":"Tools","permissions":["limits:read"],"defaultSelected":false,"files":[asset("main.html"),asset("hook.mjs")]}],
            "contributions":[{"id":"config","module":"tools","kind":"canvas-app","entry":"main.html","title":"Controls","defaultSize":{"width":420,"height":300}}],
            "hooks":[{"id":"status","module":"tools","title":"Activity","entry":"hook.mjs","events":["stop"],"providers":["codex"]}]
        });
        let save =
            |v: &Value| std::fs::write(root.join("canvastty.plugin.json"), v.to_string()).unwrap();
        save(&manifest);
        let raw = super::super::check(root).unwrap();
        let off = selected(raw.clone(), &defaults(&raw));
        assert_eq!(off["permissions"], json!(["storage"]));
        assert_eq!(off["contributions"], json!([]));
        assert!(off.get("settingsContribution").is_none() && off.get("hooks").is_none());
        assert!(!assets(&off, &[]).unwrap().contains("hook.mjs"));
        let on = selected(raw, &["tools".into()]);
        assert_eq!(on["permissions"], json!(["storage", "limits:read"]));
        assert_eq!(on["hooks"][0]["id"], "status");
        assert!(
            assets(&on, &["tools".into()])
                .unwrap()
                .contains("main.html")
        );
        std::fs::write(root.join("main.html"), "different").unwrap();
        assert!(super::super::check(root).unwrap_err().contains("checksum"));
        manifest["hooks"][0]["entry"] = "base.css".into();
        assert!(super::super::validate_manifest(&manifest).is_err());
    }
}
