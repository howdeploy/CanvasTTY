mod support;
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};
#[test]
fn guard_stdio_is_deny_only_and_reports_no_secret() {
    let folder = tempfile::tempdir().unwrap();
    for data in [
        json!({"tool_name":"Write","tool_input":{"file_path":"demo","content":"fixture-only"}}),
        json!({"tool_name":"Write","tool_input":{"file_path":"../outside","content":"fixture-only"}}),
        json!({"tool_name":"Bash","tool_input":{"command":"pwd"}}),
        json!({"tool_name":"apply_patch","tool_input":{"input":"*** Update File: ../no"}}),
        json!({"tool_name":"Edit","tool_input":{}}),
    ] {
        let mut child = Command::new(support::app())
            .arg("--canvastty-guard")
            .arg(folder.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(data.to_string().as_bytes())
            .unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success());
        if data["tool_input"]["file_path"] == "demo" || data["tool_name"] == "Bash" {
            assert!(result.stdout.is_empty());
        } else {
            let v: Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny");
            assert!(!v.to_string().contains("fixture-only"));
        }
    }
    assert!(std::fs::read_dir(folder.path()).unwrap().next().is_none());
}

#[test]
fn unknown_check_never_opens_a_user_workspace() {
    let profile = tempfile::tempdir().unwrap();
    let mut command = Command::new(support::app());
    for key in [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
    ] {
        command.env(key, profile.path());
    }
    let output = command
        .current_dir(profile.path())
        .arg("--unknown-checks")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(std::fs::read_dir(profile.path()).unwrap().count(), 0);
}

#[test]
fn review_fails_closed_without_a_live_session_and_base_check_runs_first() {
    let dir = tempfile::tempdir().unwrap();
    for (file, base) in [
        ("test.txt", false),
        ("test.txt", true),
        ("../outside", true),
    ] {
        let mut cmd = Command::new(support::app());
        cmd.args(["--canvastty-review", "3000"])
            .env_remove("CANVASTTY_EVENT_ENDPOINT")
            .env_remove("CANVASTTY_EVENT_SESSION");
        if base {
            cmd.arg(dir.path());
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input =
            json!({"tool_name":"Write","tool_input":{"file_path":file,"content":"fixture-only"}});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success());
        let v: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny");
        assert_eq!(
            v.to_string().contains("Tool review unavailable"),
            file == "test.txt"
        );
        assert!(!v.to_string().contains("fixture-only"));
    }
    assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
}
