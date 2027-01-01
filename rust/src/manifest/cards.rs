use super::{text, valid_id};
use serde_json::Value;
use std::collections::HashSet;

pub(super) fn validate<'a>(rows: &'a Value, ids: &mut HashSet<&'a str>) -> Result<(), String> {
    let rows = rows
        .as_array()
        .filter(|v| (1..=8).contains(&v.len()))
        .ok_or("Expected one to eight card actions")?;
    for row in rows {
        let obj = row.as_object().ok_or("Invalid card action")?;
        if obj
            .keys()
            .any(|key| !matches!(key.as_str(), "id" | "title" | "when"))
        {
            return Err("Unknown card action field".into());
        }
        let id = text(row, "id", 1, 64)?;
        if !valid_id(id, 64) || !ids.insert(id) {
            return Err("Invalid or duplicate card action".into());
        }
        text(row, "title", 1, 40)?;
        let Some(filter) = obj.get("when") else {
            continue;
        };
        for (key, list) in filter.as_object().ok_or("Expected a card filter")? {
            let values = list
                .as_array()
                .filter(|v| (1..=16).contains(&v.len()))
                .ok_or("Invalid card filter list")?;
            for value in values {
                let s = value.as_str().ok_or("Expected a card filter name")?;
                if !match key.as_str() {
                    "providers" => {
                        s == "terminal"
                            || crate::agents::KINDS
                                .iter()
                                .any(|&i| s == crate::workspace::APPS[i].to_ascii_lowercase())
                    }
                    "roles" => matches!(s, "agent" | "orchestrator" | "subagent"),
                    "environmentKinds" => {
                        (1..=32).contains(&s.len())
                            && !s.starts_with('-')
                            && s.bytes()
                                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    }
                    _ => false,
                } {
                    return Err("Unknown card action filter".into());
                }
            }
        }
    }
    Ok(())
}
#[test]
fn validates_scoped_actions_and_plugin_wide_uniqueness() {
    use serde_json::json;
    let rows = json!([{"id":"run","title":"Run","when":{"roles":["agent"],"providers":["codex"]}}]);
    let mut ids = HashSet::new();
    validate(&rows, &mut ids).unwrap();
    assert!(validate(&rows, &mut ids).is_err());
    for bad in [
        json!({"roles":[]}),
        json!({"providers":["note"]}),
        json!({"environmentKinds":["../etc"]}),
        json!({"unknown":["thing"]}),
    ] {
        assert!(
            validate(
                &json!([{"id":"a","title":"A","when":bad}]),
                &mut HashSet::new()
            )
            .is_err()
        )
    }
}
