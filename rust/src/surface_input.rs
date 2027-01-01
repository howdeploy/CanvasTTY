use serde_json::Value;

const MAX_LINE_BYTES: usize = 65_536;
const MAX_EVENTS: usize = 32;
const MAX_TEXT_UNITS: usize = 4_096;
const MAX_NUMBER_ABS: f64 = 100_000.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Rate(u8),
    Paste,
    Input(Vec<Value>),
}

pub fn parse(line: &[u8]) -> Option<Command> {
    if line.len() > MAX_LINE_BYTES {
        return None;
    }
    let value: Value = serde_json::from_slice(line).ok()?;
    let object = value.as_object()?;
    match object.get("op")?.as_str()? {
        "paste" if object.len() == 1 => Some(Command::Paste),
        "rate" if object.len() == 2 => {
            let fps = object.get("fps")?.as_u64()?;
            match fps {
                0 | 8 | 24 | 60 => Some(Command::Rate(fps as u8)),
                _ => None,
            }
        }
        "input" if object.len() == 2 => {
            let events = object.get("events")?.as_array()?;
            valid_events(events).then(|| Command::Input(events.clone()))
        }
        _ => None,
    }
}

pub fn valid_events(events: &[Value]) -> bool {
    !events.is_empty() && events.len() <= MAX_EVENTS && events.iter().all(valid_event)
}

fn valid_event(event: &Value) -> bool {
    let Some(object) = event.as_object() else {
        return false;
    };
    if object.keys().any(|k| is_prototype_name(k)) {
        return false;
    }
    if let Some(modifiers) = object.get("modifiers") {
        let Some(modifiers) = modifiers.as_array() else {
            return false;
        };
        if modifiers.len() > 4
            || !modifiers
                .iter()
                .all(|m| matches!(m.as_str(), Some("shift" | "control" | "alt" | "meta")))
        {
            return false;
        }
    }
    match object.get("type").and_then(Value::as_str) {
        Some("release") => only_keys(object, &["type", "modifiers"]),
        Some("text") => {
            only_keys(object, &["type", "text"])
                && object
                    .get("text")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= MAX_TEXT_UNITS)
        }
        Some("keyDown" | "keyUp") => {
            only_keys(object, &["type", "key", "modifiers"])
                && object
                    .get("key")
                    .and_then(Value::as_str)
                    .is_some_and(valid_key)
        }
        Some("mouseMove" | "mouseDown" | "mouseUp") => {
            only_keys(
                object,
                &[
                    "type",
                    "x",
                    "y",
                    "button",
                    "buttons",
                    "clickCount",
                    "modifiers",
                ],
            ) && valid_coordinates(object)
                && optional_string_in(object, "button", &["left", "middle", "right"])
                && optional_integer_range(object, "buttons", 0, 7)
                && optional_integer_range(object, "clickCount", 1, 3)
        }
        Some("mouseWheel") => {
            only_keys(object, &["type", "x", "y", "deltaX", "deltaY", "modifiers"])
                && valid_coordinates(object)
                && number_in_range(object.get("deltaX"), -2000.0, 2000.0)
                && number_in_range(object.get("deltaY"), -2000.0, 2000.0)
        }
        _ => false,
    }
}

fn only_keys(object: &serde_json::Map<String, Value>, allowed: &[&str]) -> bool {
    object.keys().all(|key| allowed.contains(&key.as_str()))
}

fn is_prototype_name(name: &str) -> bool {
    matches!(
        name,
        "__proto__"
            | "prototype"
            | "constructor"
            | "toString"
            | "toLocaleString"
            | "valueOf"
            | "hasOwnProperty"
            | "isPrototypeOf"
            | "propertyIsEnumerable"
            | "__defineGetter__"
            | "__defineSetter__"
            | "__lookupGetter__"
            | "__lookupSetter__"
    )
}

fn valid_key(key: &str) -> bool {
    if is_prototype_name(key) {
        return false;
    }
    matches!(
        key,
        "Enter"
            | "Escape"
            | "Backspace"
            | "Delete"
            | "Tab"
            | "ArrowLeft"
            | "ArrowRight"
            | "ArrowUp"
            | "ArrowDown"
            | "Home"
            | "End"
            | "PageUp"
            | "PageDown"
            | "Shift"
            | "Control"
            | "Alt"
            | "Meta"
            | " "
            | "Insert"
            | "CapsLock"
    ) || key
        .strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n) && key == format!("F{n}"))
        || (key.len() == 1 && key.as_bytes()[0].is_ascii_graphic())
}

fn valid_coordinates(object: &serde_json::Map<String, Value>) -> bool {
    number_in_range(object.get("x"), 0.0, 1.0) && number_in_range(object.get("y"), 0.0, 1.0)
}

fn number_in_range(value: Option<&Value>, min: f64, max: f64) -> bool {
    value
        .and_then(Value::as_f64)
        .is_some_and(|n| n.is_finite() && n.abs() <= MAX_NUMBER_ABS && n >= min && n <= max)
}

fn optional_string_in(
    object: &serde_json::Map<String, Value>,
    key: &str,
    allowed: &[&str],
) -> bool {
    object
        .get(key)
        .is_none_or(|value| value.as_str().is_some_and(|s| allowed.contains(&s)))
}

fn optional_integer_range(
    object: &serde_json::Map<String, Value>,
    key: &str,
    min: u64,
    max: u64,
) -> bool {
    object
        .get(key)
        .is_none_or(|value| value.as_u64().is_some_and(|n| (min..=max).contains(&n)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_commands_and_rate_limits() {
        assert_eq!(parse(br#"{"op":"paste"}"#), Some(Command::Paste));
        for fps in [0, 8, 24, 60] {
            assert_eq!(
                parse(format!(r#"{{"op":"rate","fps":{fps}}}"#).as_bytes()),
                Some(Command::Rate(fps))
            );
        }
        assert!(parse(br#"{"op":"rate","fps":7}"#).is_none());
        assert!(parse(br#"{"op":"rate","fps":true}"#).is_none());
        assert!(parse(br#"{"op":"paste","extra":0}"#).is_none());
    }

    #[test]
    fn validates_supported_events() {
        let events = vec![
            json!({"type":"mouseMove","x":0.0,"y":1.0,"buttons":7,"clickCount":3,"modifiers":["shift"]}),
            json!({"type":"mouseWheel","x":0.5,"y":0.5,"deltaX":-2000,"deltaY":2000}),
            json!({"type":"keyDown","key":"F24"}),
            json!({"type":"text","text":"hello"}),
            json!({"type":"release"}),
        ];
        assert!(valid_events(&events));
        assert_eq!(
            parse(br#"{"op":"input","events":[{"type":"release"}]}"#),
            Some(Command::Input(vec![json!({"type":"release"})]))
        );
    }

    #[test]
    fn rejects_invalid_events_and_optional_fields() {
        for event in [
            json!({"type":"mouseMove","x":true,"y":0.5}),
            json!({"type":"mouseMove","x":1.01,"y":0.5}),
            json!({"type":"mouseMove","x":0.5,"y":0.5,"buttons":true}),
            json!({"type":"mouseDown","x":0.5,"y":0.5,"clickCount":4}),
            json!({"type":"mouseUp","x":0.5,"y":0.5,"button":"other"}),
            json!({"type":"mouseWheel","x":0.5,"y":0.5,"deltaX":0,"deltaY":false}),
            json!({"type":"text","text":""}),
            json!({"type":"keyDown","key":"constructor"}),
            json!({"type":"release","unexpected":1}),
            json!({"type":"release","__proto__":{}}),
        ] {
            assert!(!valid_events(&[event]));
        }
        assert!(!valid_events(&[]));
        assert!(!valid_events(&vec![
            json!({"type":"release"});
            MAX_EVENTS + 1
        ]));
        assert!(!valid_events(&[
            json!({"type":"release"}),
            json!({"bad":1})
        ]));
    }

    #[test]
    fn enforces_parse_and_text_byte_limits() {
        assert!(parse(&vec![b' '; MAX_LINE_BYTES + 1]).is_none());
        assert!(
            parse(
                format!(
                    r#"{{"op":"input","events":[{{"type":"text","text":"{}"}}]}}"#,
                    "x".repeat(MAX_TEXT_UNITS)
                )
                .as_bytes()
            )
            .is_some()
        );
        assert!(
            parse(
                format!(
                    r#"{{"op":"input","events":[{{"type":"text","text":"{}"}}]}}"#,
                    "x".repeat(MAX_TEXT_UNITS + 1)
                )
                .as_bytes()
            )
            .is_none()
        );
        let huge = format!(r#"{{"op":"paste"}}{}"#, " ".repeat(MAX_LINE_BYTES));
        assert!(parse(huge.as_bytes()).is_none());
    }
}
