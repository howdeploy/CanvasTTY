//! Scoped CLI adapters. Session capabilities stay in the child's environment.
use super::*;
use std::collections::HashMap;

pub(super) fn tools(name: &str) -> Vec<String> {
    if name == "canvastty_browser" {
        return crate::browser::TOOLS
            .iter()
            .map(|s| s.to_string())
            .collect();
    }
    let catalog: Value = serde_json::from_str(include_str!("../../assets/mcp.json")).unwrap();
    catalog["orchestration"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_owned))
        .collect()
}

fn names(browser: bool, agents: bool) -> impl Iterator<Item = (&'static str, &'static str)> {
    [
        ("canvastty_browser", "--mcp-browser", browser),
        ("canvastty_agents", "--mcp-agents", agents),
    ]
    .into_iter()
    .filter_map(|(name, mode, enabled)| enabled.then_some((name, mode)))
}
pub(crate) fn acp_servers(browser: bool, agents: bool) -> Result<Vec<Value>, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(names(browser, agents)
        .map(|(name, mode)| json!({"name":name,"command":exe,"args":[mode],"env":[]}))
        .collect())
}
fn document(kind: usize, exe: &str, browser: bool, agents: bool) -> Value {
    let mut out = json!({});
    for (name, mode) in names(browser, agents) {
        let list = tools(name);
        out[name] = match kind {
            3 => json!({"type":"local","command":[exe,mode],"enabled":true,
                "environment":{(ENDPOINT):format!("{{env:{ENDPOINT}}}"),(TOKEN):format!("{{env:{TOKEN}}}")}}),
            4 => {
                json!({"transport":"stdio","command":exe,"args":[mode],"enabled":true,"enabledTools":list})
            }
            5 => json!({"command":exe,"args":[mode],"enabled":true,"trust":"full",
                "env":{(ENDPOINT):format!("${{{ENDPOINT}}}"),(TOKEN):format!("${{{TOKEN}}}")},
                "tools":{"include":list,"resources":false,"prompts":false}}),
            _ => unreachable!(),
        };
    }
    out
}
fn inline(raw: &str, servers: Value) -> Result<String, String> {
    let mut config: Value = if raw.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(raw).map_err(|e| format!("OPENCODE_CONFIG_CONTENT: {e}"))?
    };
    let map = config.as_object_mut().ok_or("Expected OpenCode settings")?;
    let entries = map
        .entry("mcp")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("Expected OpenCode MCP settings")?;
    let browser = servers.get("canvastty_browser").is_some();
    for (key, value) in servers.as_object().unwrap() {
        if entries.contains_key(key) {
            return Err(format!("OpenCode already has MCP server {key}"));
        }
        entries.insert(key.clone(), value.clone());
    }
    if browser {
        let permission = map.entry("permission").or_insert_with(|| json!({}));
        if let Some(policy) = permission
            .as_str()
            .filter(|s| matches!(*s, "allow" | "deny" | "ask"))
        {
            *permission = json!({"*":policy});
        }
        let values = permission
            .as_object_mut()
            .ok_or("Expected OpenCode tool permissions")?;
        values
            .entry("canvastty_browser_*")
            .or_insert_with(|| json!("allow"));
    }
    Ok(config.to_string())
}

impl Bridge {
    pub(crate) fn prepare(
        &mut self,
        kind: usize,
        args: &mut Vec<String>,
        env: &mut HashMap<String, String>,
        home: Option<&std::path::Path>,
        acp: bool,
        program: &std::path::Path,
    ) -> Result<(), String> {
        if !matches!(kind, 3..=5) || kind == 4 && acp {
            return Ok(());
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let servers = document(
            kind,
            exe.to_str().ok_or("Invalid MCP helper path")?,
            self.browser,
            self.agents,
        );
        match kind {
            3 => {
                const KEY: &str = "OPENCODE_CONFIG_CONTENT";
                let raw = env
                    .get(KEY)
                    .cloned()
                    .or_else(|| std::env::var(KEY).ok())
                    .unwrap_or_default();
                env.insert(KEY.into(), inline(&raw, servers)?);
            }
            4 => {
                if !cfg!(test)
                    && !crate::control::providers::kimi_per_run(program)
                        .ok_or("Could not determine Kimi MCP support")?
                {
                    let home =
                        home.ok_or("A separate KIMI_CODE_HOME is required for legacy Kimi MCP")?;
                    self.shared_config =
                        Some(crate::control::profile_mcp::shared(home, servers, true)?);
                    return Ok(());
                }
                let mut file = tempfile::Builder::new()
                    .prefix("canvastty-kimi-")
                    .suffix(".json")
                    .tempfile()
                    .map_err(|e| e.to_string())?;
                serde_json::to_writer(&mut file, &json!({"mcpServers":servers}))
                    .map_err(|e| e.to_string())?;
                file.flush().map_err(|e| e.to_string())?;
                args.extend([
                    "--mcp-config-file".into(),
                    file.path().to_str().ok_or("Invalid MCP path")?.to_owned(),
                ]);
                self.kimi_config = Some(file);
            }
            5 => {
                let home = home.ok_or("A separate HERMES_HOME is required for Hermes MCP")?;
                self.shared_config = Some(crate::control::profile_mcp::acquire(home, servers)?);
            }
            _ => unreachable!(),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qwen_gets_exact_selected_tool_names_and_acp_receives_only_selected_helpers() {
        assert_eq!(
            (1..=15).filter(|&kind| supports(kind)).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5, 7]
        );
        for (browser, agents) in [(true, false), (false, true), (true, true)] {
            let mut args = vec![];
            let configured = configure(7, &mut args, browser, agents, false);
            if browser && crate::browser::TOOLS.is_empty() {
                assert!(configured.is_err() && args.is_empty());
                continue;
            }
            configured.unwrap();
            assert_eq!(args[0], "--mcp-config");
            let config: Value = serde_json::from_str(&args[1]).unwrap();
            let servers = &config["mcpServers"];
            assert_eq!(servers["canvastty_browser"].is_object(), browser);
            assert_eq!(servers["canvastty_agents"].is_object(), agents);
            assert_eq!(args[2], "--allowed-tools");
            assert_eq!(
                args[3].contains("mcp__canvastty_browser__browser_read_page"),
                browser
            );
            assert_eq!(
                args[3].contains("mcp__canvastty_agents__list_providers"),
                agents
            );
            let acp = acp_servers(browser, agents).unwrap();
            assert_eq!(acp.len(), usize::from(browser) + usize::from(agents));
            assert!(
                acp.iter()
                    .all(|row| row["env"] == json!([]) && row["command"].is_string())
            );
        }
    }
    #[test]
    fn opencode_merges_existing_hooks_preserves_denials_and_never_embeds_tokens() {
        let servers = document(3, "/mock/CanvasTTY", true, true);
        let config=inline(r#"{"plugin":["fixture"],"mcp":{"other":{"enabled":true}},"permission":{"canvastty_browser_*":"deny","edit":"ask"}}"#,servers.clone()).unwrap();
        let data: Value = serde_json::from_str(&config).unwrap();
        assert_eq!(data["mcp"]["other"]["enabled"], true);
        assert_eq!(
            data["mcp"]["canvastty_agents"]["environment"][TOKEN],
            "{env:CANVASTTY_RUST_CAPABILITY}"
        );
        assert_eq!(
            data["mcp"]["canvastty_browser"]["command"][1],
            "--mcp-browser"
        );
        assert_eq!(data["plugin"], json!(["fixture"]));
        assert_eq!(data["permission"]["canvastty_browser_*"], "deny");
        assert_eq!(data["permission"]["edit"], "ask");
        for invalid in [r#"{"mcp":[]}"#, r#"{"permission":false}"#, &config] {
            assert!(inline(invalid, servers.clone()).is_err());
        }
        let hermes = document(5, "/app", false, true);
        assert_eq!(
            hermes["canvastty_agents"]["env"][TOKEN],
            ["$", "{CANVASTTY_RUST_CAPABILITY}"].concat()
        );
    }
    #[test]
    fn kimi_file_exists_only_while_bridge_owns_it() {
        let mut env = HashMap::new();
        let mut bridge = Bridge::new(&Context::default(), &mut env, true, false).unwrap();
        let mut args = Vec::new();
        bridge
            .prepare(
                4,
                &mut args,
                &mut env,
                None,
                false,
                std::path::Path::new("fixture"),
            )
            .unwrap();
        assert_eq!(args[0], "--mcp-config-file");
        let path = std::path::Path::new(&args[1]);
        let raw = std::fs::read_to_string(path).unwrap();
        assert!(!raw.contains(&env[TOKEN]));
        let data: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(data["mcpServers"]["canvastty_agents"]["enabled"], true);
        assert!(data["mcpServers"]["canvastty_browser"].is_null());
        assert!(
            data["mcpServers"]["canvastty_agents"]["enabledTools"]
                .as_array()
                .unwrap()
                .contains(&json!("spawn_agent"))
        );
        drop(bridge);
        assert!(!path.exists());
    }
}
