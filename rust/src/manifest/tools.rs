use super::text;
use serde_json::Value;
use std::collections::HashSet;
pub(super) fn validate<'a>(tools: &'a Value, names: &mut HashSet<&'a str>) -> Result<(), String> {
    for tool in tools
        .as_array()
        .filter(|a| (1..=16).contains(&a.len()))
        .ok_or("Expected one to sixteen tools")?
    {
        let row = tool.as_object().ok_or("Invalid tool definition")?;
        if row
            .keys()
            .any(|k| !matches!(k.as_str(), "name" | "description" | "inputSchema" | "roles"))
        {
            return Err("Unknown plugin tool field".into());
        }
        let name = text(tool, "name", 1, 40)?;
        if !name.as_bytes()[0].is_ascii_lowercase()
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            || !names.insert(name)
        {
            return Err("Invalid or duplicate plugin tool name".into());
        }
        text(tool, "description", 1, 1000)?;
        let schema = &tool["inputSchema"];
        if schema["type"] != "object"
            || schema.to_string().len() > 8192
            || schema.get("properties").is_some_and(|p| !p.is_object())
            || schema.get("required").is_some_and(|r| {
                r.as_array()
                    .is_none_or(|a| a.iter().any(|v| !v.is_string()))
            })
        {
            return Err("Invalid tool input schema".into());
        }
        if tool["roles"].as_array().is_none_or(|a| {
            a.is_empty()
                || a.iter()
                    .any(|s| !matches!(s.as_str(), Some("orchestrator" | "agent" | "subagent")))
        }) {
            return Err("Invalid plugin tool roles".into());
        }
    }
    Ok(())
}

#[test]
fn duplicate_names_and_invalid_schema_are_rejected() {
    use serde_json::json;
    let mut tools = json!([{"name":"preview","roles":["agent"],"description":"preview","inputSchema":{"type":"object"}}]);
    let mut names = HashSet::new();
    validate(&tools, &mut names).unwrap();
    assert!(validate(&tools, &mut names).is_err());
    tools[0]["inputSchema"]["required"] = json!([false]);
    assert!(validate(&tools, &mut HashSet::new()).is_err());
}
