use super::launch::Launch;
use crate::workspace::APPS;
use serde_json::{Value, json};
use std::collections::HashSet;

pub(crate) fn fields(spec: &Value) -> Result<Launch, String> {
    Launch::read(&json!({"fields":spec.get("fields").cloned().unwrap_or(json!([]))}))
}
#[cfg(any(test, not(target_os = "linux"), feature = "linux-webkit"))]
pub(crate) fn applies(spec: &Value, kind: usize) -> bool {
    spec.get("appliesTo").is_none_or(|a| {
        a.as_array()
            .is_some_and(|values| values.iter().any(|s| s == &APPS[kind].to_ascii_lowercase()))
    })
}
pub(super) fn validate<'a>(kinds: &'a Value, ids: &mut HashSet<&'a str>) -> Result<(), String> {
    for row in kinds
        .as_array()
        .filter(|list| (1..=8).contains(&list.len()))
        .ok_or("Expected one to eight environment kinds")?
    {
        if row.as_object().is_none_or(|obj| {
            obj.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "kind" | "label" | "description" | "appliesTo" | "fields" | "keeps"
                )
            })
        }) {
            return Err("Invalid environment fields".into());
        }
        let id = super::text(row, "kind", 1, 32)?;
        if id.starts_with('-')
            || !id
                .bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase() || b == b'-')
            || !ids.insert(id)
        {
            return Err("Invalid or duplicate environment kind".into());
        }
        super::text(row, "label", 1, 80)?;
        if row.get("description").is_some() {
            super::text(row, "description", 1, 240)?;
        }
        if let Some(v) = row.get("appliesTo")
            && v.as_array().is_none_or(|a| {
                a.is_empty()
                    || a.iter().any(|s| {
                        s != "terminal"
                            && !crate::agents::KINDS
                                .iter()
                                .any(|&k| s == &APPS[k].to_ascii_lowercase())
                    })
            })
        {
            return Err("Unknown environment provider".into());
        }
        if let Some(v) = row.get("keeps")
            && v.as_object().is_none_or(|obj| {
                obj.iter().any(|(k, v)| {
                    !matches!(k.as_str(), "launch" | "isolated" | "confines") || !v.is_boolean()
                })
            })
        {
            return Err("Invalid environment guarantees".into());
        }
        fields(row)?;
    }
    Ok(())
}
#[test]
fn reject_unknown_guarantees_and_reused_ids() {
    let list = json!([{"kind":"worktree","label":"Branch","appliesTo":["terminal"],"keeps":{"launch":true}}]);
    let mut ids = HashSet::new();
    validate(&list, &mut ids).unwrap();
    assert!(validate(&list, &mut ids).is_err());
    assert!(applies(&list[0], 0));
    assert!(!applies(&list[0], 1));
    for bad in [json!({"magic":true}), json!({"launch":"false"})] {
        assert!(
            validate(
                &json!([{"kind":"worktree","label":"X","keeps":bad}]),
                &mut HashSet::new()
            )
            .is_err()
        )
    }
}
