use super::*;
use serde_json::{Value, json};

fn profile_dir() -> tempfile::TempDir {
    let mut builder = tempfile::Builder::new();
    builder.prefix("ct-profile-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder.tempdir().unwrap()
}

fn observed(home: &Path, kind: usize) -> Result<Arc<Lease>, String> {
    acquire(home, kind, commands(kind, true, |_, _| false)?)
}

#[test]
fn shared_hook_files_follow_each_format_and_are_removed_after_the_last_card() {
    for (kind, file) in [
        (4, "config.toml"),
        (5, "config.yaml"),
        (6, "hooks/canvastty-runtime-hooks.json"),
        (15, "plugins/canvastty-runtime/hooks.json"),
    ] {
        let tmp = profile_dir();
        let home = tmp.path();
        let path = home.join(file);
        let first = observed(home, kind).unwrap();
        let before = read(&path).unwrap().unwrap();
        assert!(before.contains("--canvastty-event"));
        assert!(!before.contains("CANVASTTY_EVENT_SESSION"));
        match kind {
            4 => {
                assert!(before.contains("[[hooks]]"));
                assert!(before.contains("TurnStarted"));
                assert!(!before.contains("UserPromptSubmit"));
            }
            5 => {
                let data = parsed(&before).unwrap();
                assert_eq!(data["hooks"]["pre_llm_call"][0]["timeout"], 3);
                assert!(data["hooks"]["pre_llm_call"][0].get("type").is_none());
            }
            6 => {
                let data: Value = serde_json::from_str(&before).unwrap();
                assert_eq!(
                    data["hooks"]["Notification"][0]["matcher"],
                    "permission_prompt"
                );
                assert_eq!(data["hooks"]["Notification"][1]["matcher"], "idle_prompt");
                assert_eq!(
                    data["hooks"]["StopCancelled"][0]["hooks"][0]["type"],
                    "command"
                );
            }
            15 => {
                let data: Value = serde_json::from_str(&before).unwrap();
                let entries = &data["canvastty-runtime"];
                assert_eq!(entries["PreInvocation"][0]["type"], "command");
                assert!(entries.get("SessionStart").is_none());
                assert!(path.with_file_name("plugin.json").is_file());
            }
            _ => unreachable!(),
        }
        let last = observed(home, kind).unwrap();
        drop(first);
        assert_eq!(read(&path).unwrap().unwrap(), before);
        drop(last);
        assert!(!path.exists());
        assert!(!path.with_file_name("plugin.json").exists());
    }
}

#[test]
fn inline_kimi_lists_keep_comments_separators_and_user_rules() {
    for original in [
        "hooks = []\nmodel = \"keep\"",
        "hooks = [{event='Stop', command='echo ok'}] # keep\n",
        "hooks = [\r\n  {event = 'Stop', command = '你好'}, # keep\r\n]\r\n",
    ] {
        let dir = profile_dir();
        let path = dir.path().join("config.toml");
        fs::write(&path, original).unwrap();
        let lease = observed(dir.path(), 4).unwrap();
        let expanded = read(&path).unwrap().unwrap();
        let doc = toml_edit::Document::parse(&expanded).unwrap();
        let rules = doc.as_table()["hooks"].as_array().unwrap();
        assert_eq!(rules.len(), 8 + usize::from(original.contains("Stop")));
        if original.contains("Stop") {
            assert_eq!(
                rules.get(0).unwrap().as_inline_table().unwrap()["event"].as_str(),
                Some("Stop")
            );
        }
        drop(lease);
        assert_eq!(read(&path).unwrap().as_deref(), Some(original));
    }
}

#[test]
fn interrupted_profile_install_removes_only_owned_files() {
    for kind in [4, 5, 6, 15] {
        let dir = profile_dir();
        let home = dir.path();
        let path = home.join(filename(kind).unwrap());
        let lease = observed(home, kind).unwrap();
        let journal = fs::read(home.join(JOURNAL)).unwrap();
        let hooks = fs::read(&path).unwrap();
        let manifest = path.with_file_name("plugin.json");
        let entry = fs::read(&manifest).ok();
        drop(lease);
        for written in [false, true] {
            fs::write(home.join(JOURNAL), &journal).unwrap();
            if let Some(bytes) = &entry {
                fs::write(&manifest, bytes).unwrap();
            }
            if written {
                fs::write(&path, &hooks).unwrap();
            }
            try_recover(home, kind).unwrap();
            assert!(!path.exists() && !manifest.exists() && !home.join(JOURNAL).exists());
        }
    }
}

#[test]
fn existing_text_and_its_line_endings_survive_concurrent_independent_edits() {
    for (kind, name, text, edits) in [
        (
            4,
            "config.toml",
            "# notes\r\n[ui]\r\ncolor = false",
            "\r\n[more]\r\nactive = true\r\n",
        ),
        (
            4,
            "config.toml",
            "[[hooks]]\nevent = \"Stop\"\ncommand = \"existing\"\n",
            "\n# edited\n",
        ),
        (
            5,
            "config.yaml",
            "model: abc\nhooks:\n    pre_llm_call:\n      - command: existing\n    other: []\n",
            "unrelated: 2\n",
        ),
        (
            5,
            "config.yaml",
            "model: abc\r\nhooks: {} # local\r\n",
            "unrelated: 2\r\n",
        ),
        (
            5,
            "config.yaml",
            "model: abc\nhooks: {pre_llm_call: [{command: existing}]}",
            " \nmore: true\n",
        ),
    ] {
        let tmp = profile_dir();
        let path = tmp.path().join(name);
        fs::write(&path, text).unwrap();
        let held = observed(tmp.path(), kind).unwrap_or_else(|e| panic!("fixture {text:?}: {e}"));
        let mut config = read(&path).unwrap().unwrap();
        if text.contains("existing") {
            assert!(config.contains("existing"));
        }
        if kind == 5 && text.contains("existing") {
            let data = parsed(&config).unwrap();
            let rules = data["hooks"]["pre_llm_call"].as_array().unwrap();
            assert_eq!(rules.len(), 2);
            assert_eq!(rules[0]["command"], "existing");
        }
        config.push_str(edits);
        fs::write(&path, config).unwrap();
        drop(held);
        assert_eq!(read(&path).unwrap().unwrap(), format!("{text}{edits}"));
    }
}

#[test]
fn profiles_reject_malformed_files_links_and_unowned_commands_without_overwriting_them() {
    for (kind, name, text) in [
        (4, "config.toml", "[[bad"),
        (4, "config.toml", "# >>> CanvasTTY lifecycle hooks >>>"),
        (5, "config.yaml", "hooks: [no]"),
        (5, "config.yaml", "hooks:\n  pre_llm_call: false\n"),
        (6, "hooks/canvastty-runtime-hooks.json", "{}"),
        (15, "plugins/canvastty-runtime/plugin.json", "{}"),
    ] {
        let tmp = profile_dir();
        let path = tmp.path().join(name);
        crate::profile::private::private_dir(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        assert!(observed(tmp.path(), kind).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        if matches!(kind, 4 | 5) {
            fs::write(&path, "").unwrap();
            fs::hard_link(&path, tmp.path().join("another")).unwrap();
            assert!(observed(tmp.path(), kind).is_err());
        }
    }
}

#[test]
fn hermes_overlays_can_close_in_any_order_without_changing_yaml_boundaries() {
    for original in [
        "",
        "model: demo",
        "# keep",
        "model: 你好\r\n# last comment",
        "hooks:\n  pre_llm_call:\n    - command: user",
        "mcp_servers:\n  user: {command: another}",
        "hooks: {}\r\nmcp_servers: {}\r\n",
        "{model: abc, hooks: {pre_llm_call: []}}",
        "---\nmodel: abc\n...\n",
    ] {
        for mcp_first in [true, false] {
            for close_mcp in [true, false] {
                let dir = profile_dir();
                let home = dir.path();
                let file = home.join("config.yaml");
                fs::write(&file, original).unwrap();
                let mcp = || {
                    super::super::acquire(home, json!({"canvastty_agents":{"command":"fixture"}}))
                        .unwrap_or_else(|e| panic!("MCP {original:?}: {e}"))
                };
                let status =
                    || observed(home, 5).unwrap_or_else(|e| panic!("hooks {original:?}: {e}"));
                let (mcp, status) = if mcp_first {
                    (mcp(), status())
                } else {
                    let hook = status();
                    (mcp(), hook)
                };
                if close_mcp {
                    drop(mcp);
                    drop(status);
                } else {
                    drop(status);
                    drop(mcp);
                }
                assert_eq!(
                    read(&file).unwrap().as_deref(),
                    Some(original),
                    "mcp_first={mcp_first}, close_mcp={close_mcp}, base={original:?}"
                );
                for journal in [JOURNAL, super::super::JOURNAL] {
                    assert!(!home.join(journal).exists(), "{original:?}");
                }
            }
        }
    }
}

#[test]
fn a_user_line_added_after_a_temporary_section_remains_a_separate_line() {
    for (kind, name, text, added) in [
        (
            4,
            "config.toml",
            "model = 'demo'",
            "[other]\nname = 'test'\n",
        ),
        (5, "config.yaml", "model: demo", "other: test\n"),
        (5, "config.yaml", "# keep comment", "other: test\n"),
    ] {
        let dir = profile_dir();
        let profile = dir.path().join(name);
        fs::write(&profile, text).unwrap();
        let lease = observed(dir.path(), kind).unwrap();
        let mut current = fs::read_to_string(&profile).unwrap();
        if !current.ends_with('\n') {
            current.push('\n');
        }
        current.push_str(added);
        fs::write(&profile, current).unwrap();
        drop(lease);
        assert_eq!(
            fs::read_to_string(&profile).unwrap(),
            format!("{text}\n{added}")
        );
    }
}

#[test]
fn hermes_keeps_status_commands_and_mcp_independently() {
    let tmp = profile_dir();
    let file = tmp.path().join("config.yaml");
    for mcp_first in [true, false] {
        let add = || {
            super::super::acquire(
                tmp.path(),
                json!({"canvastty_agents":{"command":"fixture"}}),
            )
            .unwrap()
        };
        let launch = || observed(tmp.path(), 5).unwrap();
        let (mcp, hooks) = if mcp_first {
            (add(), launch())
        } else {
            let hooks = launch();
            (add(), hooks)
        };
        let text = read(&file).unwrap().unwrap();
        assert!(text.contains("mcp_servers:") && text.contains("hooks:"));
        drop(mcp);
        assert!(read(&file).unwrap().unwrap().contains("hooks:"));
        drop(hooks);
        assert!(!file.exists());
    }
}

#[test]
fn recovery_does_not_apply_changed_hooks_or_overwrite_existing_profile_files() {
    for (kind, name) in [
        (4, "config.toml"),
        (5, "config.yaml"),
        (6, "hooks/canvastty-runtime-hooks.json"),
        (15, "plugins/canvastty-runtime/hooks.json"),
    ] {
        let tmp = profile_dir();
        let path = tmp.path().join(name);
        let held = observed(tmp.path(), kind).unwrap();
        let before = read(&path).unwrap().unwrap();
        let modified = before.replace(ENTRY, "unrelated");
        fs::write(&path, &modified).unwrap();
        assert!(observed(tmp.path(), kind).is_err());
        drop(held);
        assert_eq!(read(&path).unwrap().as_ref(), Some(&modified));
        assert!(try_recover(tmp.path(), kind).is_err());
        fs::write(&path, &before).unwrap();
        try_recover(tmp.path(), kind).unwrap();
        assert!(!path.exists() && !tmp.path().join(JOURNAL).exists());
        try_recover(tmp.path(), kind).unwrap();
    }
}

#[test]
fn committed_plugin_triggers_are_independent_of_the_status_setting() {
    let tmp = profile_dir();
    for kind in [4, 5, 6, 15] {
        assert!(commands(kind, false, |_, _| false).unwrap().is_empty());
        let only = commands(kind, false, |name, filter| {
            matches!(name, "UserPromptSubmit" | "post_tool_call" | "PostToolUse")
                && filter.is_none()
        })
        .unwrap();
        assert!(
            only.iter()
                .all(|v| v.matcher.is_none() && !v.command.contains("SessionStart"))
        );
        let held = acquire(tmp.path(), kind, only).unwrap();
        let text = read(&tmp.path().join(filename(kind).unwrap()))
            .unwrap()
            .unwrap();
        assert!(!text.contains("TurnStarted") && !text.contains("PreInvocation"));
        drop(held);
    }
}

#[test]
fn a_launch_contributor_can_select_only_its_own_nested_private_home() {
    let tmp = profile_dir();
    let base = tmp.path().join("plugin-data/first");
    crate::profile::private::private_dir(&base).unwrap();
    for bad in [
        base.clone(),
        base.join("../second/test"),
        tmp.path().join("plugin-data/second/other"),
        PathBuf::from("relative"),
    ] {
        assert_eq!(account_home(&base, &bad).unwrap(), None);
        if bad != base {
            assert!(!bad.exists());
        }
    }
    let valid = base.join("accounts/один");
    assert_eq!(account_home(&base, &valid).unwrap().as_ref(), Some(&valid));
    assert!(valid.is_dir());
    #[cfg(unix)]
    {
        let outside = tmp.path().join("not-a-profile");
        fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, base.join("alias")).unwrap();
        assert!(account_home(&base, &base.join("alias/another")).is_err());
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&base, fs::Permissions::from_mode(0o770)).unwrap();
        assert!(account_home(&base, &valid).is_err());
    }
}

#[test]
#[ignore = "executes the generated command against CANVASTTY_TEST_APP in a disposable profile"]
fn provider_commands_drive_the_real_host_and_never_share_the_session_token() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let binary = PathBuf::from(std::env::var_os("CANVASTTY_TEST_APP").unwrap());
    assert!(binary.is_absolute() && binary.is_file());
    let ctx = eframe::egui::Context::default();
    for (kind, name, phase) in [
        (4, "TurnStarted", "working"),
        (5, "pre_approval_request", "needs_approval"),
        (6, "Notification", "needs_approval"),
        (15, "PreInvocation", "working"),
    ] {
        let tmp = profile_dir();
        let mut env = HashMap::new();
        let first = crate::lifecycle::Watch::new(&ctx, &mut env, kind, false).unwrap();
        let second = crate::lifecycle::Watch::new(&ctx, &mut HashMap::new(), kind, false).unwrap();
        let rules = commands_for(&binary, kind, true, |_, _| false).unwrap();
        let held = acquire(tmp.path(), kind, rules.clone()).unwrap();
        let line = &rules.iter().find(|h| h.event == name).unwrap().command;
        let text = read(&tmp.path().join(filename(kind).unwrap()))
            .unwrap()
            .unwrap();
        for secret in env.values() {
            assert!(!text.contains(secret) && !line.contains(secret));
        }
        let id = if kind == 5 {
            "20261108_090111_abcdef"
        } else {
            "01234567-89ab-4def-8012-3456789abcde"
        };
        #[cfg(unix)]
        let mut cmd = {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", line]);
            cmd
        };
        #[cfg(windows)]
        let mut cmd = {
            use std::os::windows::process::CommandExt;
            let mut cmd = Command::new(crate::cli::command_prompt().unwrap());
            cmd.raw_arg(format!(r#"/D /V:OFF /S /C "{line}""#));
            cmd
        };
        cmd.env_clear();
        for var in ["PATH", "SystemRoot", "WINDIR", "COMSPEC", "PATHEXT", "LANG"] {
            if let Some(value) = std::env::var_os(var) {
                cmd.env(var, value);
            }
        }
        for var in ["HOME", "USERPROFILE", "TMP", "TEMP", "TMPDIR"] {
            cmd.env(var, tmp.path());
        }
        if kind == 15 {
            cmd.env("CANVASTTY_EVENT_PROVIDER", "antigravity")
                .env("ANTIGRAVITY_CONVERSATION_ID", id);
        }
        let mut child = cmd
            .current_dir(tmp.path())
            .envs(env)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        if kind != 15 {
            writeln!(child.stdin.as_mut().unwrap(), "{}", json!({"sessionId":id})).unwrap();
        }
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
        assert_eq!(first.signals().phase(), Some(phase), "{kind}");
        assert_eq!(first.signals().take().0.as_deref(), Some(id));
        assert_eq!(second.signals().phase(), None);
        drop(held);
    }
}
