//! A per-process overlay for OpenCode. Leave a tool alone if a local rule
//! already governs it. Unreadable or unrecognised policies get no overlay.
use super::*;
use std::collections::HashSet;

const TOOLS: [&str; 6] = ["read", "glob", "grep", "list", "edit", "shell"];

#[derive(Default)]
struct Policy {
    taken: HashSet<String>,
}
impl Policy {
    fn action(&mut self, key: &str) {
        if key.contains(['*', '?']) {
            if key != "canvastty_browser_*" {
                self.taken.extend(TOOLS.map(String::from));
            }
        } else {
            self.taken.insert(match key.to_ascii_lowercase().as_str() {
                "bash" => "shell".into(),
                "write" | "apply_patch" | "patch" => "edit".into(),
                name => name.to_owned(),
            });
        }
    }
    fn inspect(&mut self, doc: &Value) -> Option<()> {
        let values = doc.as_object()?;
        if let Some(rule) = values.get("permission") {
            if let Some(rule) = rule.as_str() {
                if !matches!(rule, "allow" | "ask" | "deny") {
                    return None;
                }
                self.action("*")
            } else {
                for (key, action) in rule.as_object()? {
                    let valid = |a: &Value| matches!(a.as_str(), Some("allow" | "ask" | "deny"));
                    if !valid(action) && !action.as_object()?.values().all(valid) {
                        return None;
                    }
                    self.action(key)
                }
            }
        }
        if let Some(rules) = values.get("permissions") {
            for r in rules.as_array()? {
                if !matches!(r["effect"].as_str(), Some("allow" | "ask" | "deny"))
                    || !r["resource"].is_string()
                {
                    return None;
                }
                self.action(r["action"].as_str()?);
            }
        }
        Some(())
    }
    fn include(&mut self, doc: &Value) -> Option<()> {
        self.inspect(doc)?;
        for key in ["agent", "agents"] {
            if let Some(agents) = doc.get(key)
                && let Some(build) = agents.as_object()?.get("build")
            {
                self.inspect(build)?;
            }
        }
        Some(())
    }
    fn file(&mut self, path: &Path) -> Option<()> {
        if let Err(e) = fs::symlink_metadata(path) {
            return (e.kind() == io::ErrorKind::NotFound).then_some(());
        }
        let data =
            crate::material_text::read(crate::material_text::regular(path).ok()?, 1024 * 1024)
                .ok()?;
        if data.iter().all(u8::is_ascii_whitespace) {
            return Some(());
        }
        self.include(&serde_json::from_slice(&data).ok()?)
    }
    fn local(&mut self, cwd: &Path, env: impl Fn(&str) -> Option<PathBuf>) -> Option<()> {
        let mut roots = Vec::new();
        let home = env("HOME").or_else(|| env("USERPROFILE"));
        if let Some(base) =
            env("XDG_CONFIG_HOME").or_else(|| home.as_ref().map(|h| h.join(".config")))
        {
            let dir = base.join("opencode");
            self.file(&dir.join("config.json"))?;
            roots.push(dir);
        }
        if let Some(override_path) = env("OPENCODE_CONFIG") {
            self.file(&override_path)?;
        }
        if !env("OPENCODE_DISABLE_PROJECT_CONFIG")
            .is_some_and(|v| v.as_os_str() == "1" || v.as_os_str().eq_ignore_ascii_case("true"))
        {
            for dir in cwd.ancestors() {
                self.file(&dir.join("opencode.json"))?;
                self.file(&dir.join("opencode.jsonc"))?;
                roots.push(dir.join(".opencode"));
            }
        }
        if let Some(home) = home {
            roots.push(home.join(".opencode"))
        }
        if let Some(custom) = env("OPENCODE_CONFIG_DIR") {
            roots.push(custom)
        }
        for root in roots {
            for file in ["opencode.json", "opencode.jsonc"] {
                self.file(&root.join(file))?
            }
            for file in ["agent/build.md", "agents/build.md"] {
                if !matches!(fs::symlink_metadata(root.join(file)),Err(e) if e.kind()==io::ErrorKind::NotFound)
                {
                    return None;
                }
            }
        }
        Some(())
    }

    fn apply(&self, doc: &mut Value, old: bool, mode: &str) -> io::Result<()> {
        let edit = mode == "edits";
        let all = mode == "manual";
        if all && self.taken.is_empty() {
            if old {
                doc["permission"] = json!("allow");
            } else {
                doc["permissions"] = json!([{"action":"*","resource":"*","effect":"allow"}]);
            }
            return Ok(());
        }
        let parent = if old { "agent" } else { "agents" };
        let key = if old { "permission" } else { "permissions" };
        let object = |v: &mut Value| -> io::Result<()> {
            if v.is_null() {
                *v = json!({})
            }
            if v.is_object() {
                Ok(())
            } else {
                Err(io::Error::other("Invalid OpenCode agent configuration"))
            }
        };
        object(&mut doc[parent])?;
        object(&mut doc[parent]["build"])?;
        let out = &mut doc[parent]["build"][key];
        if old {
            object(out)?;
            for tool in TOOLS {
                if self.taken.contains(tool) {
                    continue;
                }
                let action = if tool == "shell" { "bash" } else { tool };
                out[action] = match tool {
                    "read" => {
                        json!({"*":"allow","*.env":"ask","*.env.*":"ask","*.env.example":"allow"})
                    }
                    "shell" if edit => json!("ask"),
                    _ => json!("allow"),
                }
            }
        } else {
            if out.is_null() {
                *out = json!([])
            }
            let list = out
                .as_array_mut()
                .ok_or_else(|| io::Error::other("Invalid OpenCode permission rules"))?;
            for action in TOOLS {
                if self.taken.contains(action) || action == "list" {
                    continue;
                }
                let effect = if action == "shell" && edit {
                    "ask"
                } else {
                    "allow"
                };
                list.push(json!({"action":action,"resource":"*","effect":effect}));
                if action == "read" {
                    for (resource, effect) in [
                        ("*.env", "ask"),
                        ("*.env.*", "ask"),
                        ("*.env.example", "allow"),
                    ] {
                        list.push(json!({"action":action,"resource":resource,"effect":effect}));
                    }
                }
            }
        }
        Ok(())
    }
}
pub(super) fn overlay(mode: &str, version: &str, raw: Option<&str>) -> io::Result<Option<String>> {
    if mode.is_empty() {
        return Ok(None);
    }
    if !matches!(mode, "guarded" | "edits" | "manual") {
        return Err(io::Error::other("Invalid OpenCode mode"));
    }
    let mut doc: Value = match raw {
        Some(s) if !s.trim().is_empty() => serde_json::from_str(s)?,
        _ => json!({}),
    };
    let mut policy = Policy::default();
    if let Ok(text) = std::env::var("OPENCODE_PERMISSION")
        && !text.trim().is_empty()
    {
        let rules: Value = serde_json::from_str(&text)?;
        if !rules.is_object() || policy.inspect(&json!({"permission":rules})).is_none() {
            return Err(io::Error::other("Invalid OPENCODE_PERMISSION"));
        }
    }
    if policy.include(&doc).is_none()
        || policy
            .local(&std::env::current_dir()?, |name| {
                std::env::var_os(name)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
            })
            .is_none()
    {
        return Ok(None);
    }
    policy.apply(&mut doc, legacy(version), mode)?;
    Ok(Some(doc.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_existing_tool_rules_in_both_formats() {
        let mut policy = Policy::default();
        let base = json!({"permission":{"edit":"deny"},"agents":{"build":{"permissions":[{"action":"shell","resource":"*","effect":"ask"}]}}});
        policy.include(&base).unwrap();
        for old in [true, false] {
            let mut doc = base.clone();
            policy.apply(&mut doc, old, "guarded").unwrap();
            assert_eq!(doc["permission"], base["permission"]);
            if old {
                let target = &doc["agent"]["build"]["permission"];
                assert!(target.get("edit").is_none() && target.get("bash").is_none());
                assert_eq!(target["read"]["*.env"], "ask");
                assert_eq!(
                    target["read"].as_object().unwrap().keys().next().unwrap(),
                    "*"
                );
            } else {
                let rows = doc["agents"]["build"]["permissions"].as_array().unwrap();
                assert_eq!(rows[0]["effect"], "ask");
                assert_eq!(rows.iter().filter(|v| v["action"] == "shell").count(), 1);
                assert!(!rows.iter().any(|v| v["action"] == "edit"));
            }
        }
        let mut doc = json!({});
        Policy::default().apply(&mut doc, false, "edits").unwrap();
        assert!(
            doc["agents"]["build"]["permissions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["action"] == "shell" && r["effect"] == "ask")
        );
    }
    #[test]
    fn project_or_ambiguous_configuration_never_silently_widens_access() {
        let root = tempfile::tempdir().unwrap();
        let mut policy = Policy::default();
        let path = root.path().join("opencode.json");
        fs::write(&path, r#"{"permission":{"*":"deny"}}"#).unwrap();
        policy.local(root.path(), |_| None).unwrap();
        assert!(TOOLS.iter().all(|s| policy.taken.contains(*s)));
        let mut doc = json!({});
        policy.apply(&mut doc, false, "guarded").unwrap();
        assert_eq!(doc["agents"]["build"]["permissions"], json!([]));
        fs::write(path, "not a valid config").unwrap();
        assert!(Policy::default().local(root.path(), |_| None).is_none());
    }
}
