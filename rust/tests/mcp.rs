mod support;
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn stdio_catalog_and_unbound_calls() {
    let mut child = Command::new(support::app())
        .arg("--mcp-agents")
        .env_remove("CANVASTTY_RUST_ENDPOINT")
        .env_remove("CANVASTTY_RUST_CAPABILITY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut tx = child.stdin.take().unwrap();
    for request in [
        json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"spawn_agent","arguments":{"provider":"codex","prompt":"fixture"}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"unknown"}),
    ] {
        writeln!(tx, "{request}").unwrap();
    }
    drop(tx);
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    let output: Vec<Value> = serde_json::Deserializer::from_slice(&result.stdout)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert_eq!(output.len(), 4);
    assert_eq!(output[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(output[1]["result"]["tools"].as_array().unwrap().len(), 8);
    assert_eq!(output[2]["result"]["isError"], true);
    assert_eq!(output[3]["error"]["code"], -32601)
}

#[test]
fn browser_tools_do_not_expose_agent_or_script_interfaces() {
    let mut child = Command::new(support::app())
        .arg("--mcp-browser")
        .env_remove("CANVASTTY_RUST_ENDPOINT")
        .env_remove("CANVASTTY_RUST_CAPABILITY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut tx = child.stdin.take().unwrap();
    for request in [
        json!({"jsonrpc":"2.0","id":0,"method":"initialize"}),
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"spawn_agent","arguments":{}}}),
    ] {
        writeln!(tx, "{request}").unwrap();
    }
    drop(tx);
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    let output: Vec<Value> = serde_json::Deserializer::from_slice(&result.stdout)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        output[0]["result"]["serverInfo"]["name"],
        "canvastty_browser"
    );
    let tools = output[1]["result"]["tools"].as_array().unwrap();
    if cfg!(all(target_os = "linux", not(feature = "linux-webkit"))) {
        assert!(tools.is_empty());
    } else {
        assert_eq!(tools.len(), 23);
        for name in [
            "browser_observe",
            "browser_screenshot",
            "browser_type",
            "browser_read_page",
            "browser_upload",
            "browser_handle_dialog",
        ] {
            assert!(tools.iter().any(|v| v["name"] == name))
        }
    }
    assert!(tools.iter().all(
        |tool| tool["name"].as_str().unwrap().starts_with("browser_")
            && !tool.to_string().contains("execute_javascript")
    ));
    assert_eq!(output[2]["result"]["isError"], true);
}
