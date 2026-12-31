use super::text;
use serde_json::Value;
use std::collections::HashSet;

pub(crate) fn engine_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id.as_bytes()[id.len() - 1].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

pub(super) fn validate(services: &[Value], permissions: &Value) -> Result<(), String> {
    let mut ids = HashSet::new();
    for engine in services.iter().filter_map(|s| s.get("browserEngine")) {
        if !permissions
            .as_array()
            .is_some_and(|a| a.iter().any(|p| p == "browser:engine"))
        {
            return Err("Browser engines require browser:engine".into());
        }
        let fields = engine.as_object().ok_or("Invalid browser engine")?;
        if fields
            .keys()
            .any(|k| !matches!(k.as_str(), "id" | "title" | "description" | "layout"))
            || fields.get("layout").is_some_and(|v| !v.is_boolean())
        {
            return Err("Invalid browser engine fields".into());
        }
        let id = text(engine, "id", 1, 64)?;
        if !engine_id(id) || matches!(id, "auto" | "chromium") || !ids.insert(id) {
            return Err("Invalid, reserved or duplicate browser engine id".into());
        }
        text(engine, "title", 1, 80)?;
        if fields.contains_key("description") {
            text(engine, "description", 1, 240)?;
        }
    }
    Ok(())
}

#[test]
fn engines_require_permission_valid_ids_and_known_fields() {
    use serde_json::json;
    let mut fixture = json!({"apiVersion":2,"id":"com.example.reader","name":"Reader","version":"1.0.0",
        "description":"Test","services":[{"id":"reader","title":"Reader","entry":"service.mjs",
        "browserEngine":{"id":"text-only","title":"Text only","layout":false}}],"contributions":[],
        "permissions":["browser:engine"]});
    super::validate_manifest(&fixture).unwrap();
    for (field, value) in [
        ("id", json!("auto")),
        ("id", json!("chromium")),
        ("id", json!("unsafe.")),
        ("id", json!("A")),
        ("title", json!("")),
        ("layout", json!("yes")),
        ("url", json!("http://localhost")),
    ] {
        let mut bad = fixture.clone();
        bad["services"][0]["browserEngine"][field] = value;
        assert!(super::validate_manifest(&bad).is_err());
    }
    let mut duplicate = fixture["services"][0].clone();
    duplicate["id"] = json!("another");
    fixture["services"].as_array_mut().unwrap().push(duplicate);
    assert!(super::validate_manifest(&fixture).is_err());
    fixture["services"].as_array_mut().unwrap().pop();
    fixture["permissions"] = json!([]);
    assert!(super::validate_manifest(&fixture).is_err());
}
