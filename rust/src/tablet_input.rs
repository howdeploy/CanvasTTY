use crate::surface_input::valid_events;
use serde_json::{Value, json};
use std::collections::VecDeque;

#[derive(Default)]
pub struct Input {
    latest: u64,
    seen: VecDeque<String>,
}
impl Input {
    pub fn parse(&mut self, v: &Value) -> Result<Vec<Value>, &'static str> {
        let id = v["id"]
            .as_str()
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 80
                    && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
            .ok_or("input-id")?;
        let seq = v["seq"]
            .as_u64()
            .filter(|&n| n > 0 && n < 1 << 53)
            .ok_or("input-expired")?;
        if self.seen.iter().any(|k| k == id) {
            return Ok(vec![]);
        }
        if seq <= self.latest {
            return Err("input-expired");
        }
        let mods = v.get("modifiers").cloned().unwrap_or_else(|| json!([]));
        let events = match v["type"].as_str() {
            Some("pointer") => {
                let method = match v["action"].as_str() {
                    Some("move") => "mouseMove",
                    Some("down") => "mouseDown",
                    Some("up") => "mouseUp",
                    _ => return Err("invalid-pointer"),
                };
                let button = match v["button"].as_u64() {
                    Some(0) => "left",
                    Some(2) => "right",
                    _ => return Err("invalid-button"),
                };
                vec![json!({"type":method,"x":v["x"],"y":v["y"],"button":button,"modifiers":mods})]
            }
            Some("scroll") => vec![
                json!({"type":"mouseWheel","x":v["x"],"y":v["y"],"deltaX":v["dx"],"deltaY":v["dy"],"modifiers":mods}),
            ],
            Some("key") => {
                let key = v["key"].as_str().ok_or("invalid-key")?;
                let special = matches!(
                    key,
                    "Enter"
                        | "Tab"
                        | "Escape"
                        | "Backspace"
                        | "Delete"
                        | "ArrowLeft"
                        | "ArrowRight"
                        | "ArrowDown"
                        | "ArrowUp"
                        | "Home"
                        | "End"
                        | "PageUp"
                        | "PageDown"
                        | "c"
                        | "a"
                        | "v"
                        | "z"
                        | "d"
                );
                let letter = key.len() == 1
                    && key.as_bytes()[0].is_ascii_lowercase()
                    && mods
                        .as_array()
                        .is_some_and(|a| a.iter().any(|m| m == "control" || m == "meta"));
                if !special && !letter {
                    return Err("invalid-key");
                }
                ["keyDown", "keyUp"]
                    .map(|op| json!({"type":op,"key":key,"modifiers":mods}))
                    .to_vec()
            }
            Some("text") => {
                let text = v["text"]
                    .as_str()
                    .filter(|s| {
                        !s.is_empty()
                            && s.encode_utf16().count() <= 8000
                            && s.chars()
                                .all(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                    })
                    .ok_or("invalid-text")?;
                let mut chunks = Vec::new();
                let mut buf = String::new();
                for ch in text.chars() {
                    if buf.len() + ch.len_utf8() > 4096 {
                        chunks.push(json!({"type":"text","text":buf}));
                        buf.clear();
                    }
                    buf.push(ch);
                }
                if !buf.is_empty() {
                    chunks.push(json!({"type":"text","text":buf}));
                }
                chunks
            }
            _ => return Err("invalid-input"),
        };
        if !valid_events(&events) {
            return Err("invalid-input");
        }
        self.latest = seq;
        if self.seen.len() == 256 {
            self.seen.pop_front();
        }
        self.seen.push_back(id.into());
        Ok(events)
    }
}
#[test]
fn pointer_text_and_enter_are_consumed_at_most_once() {
    let mut i = Input::default();
    let mut pointer =
        json!({"type":"pointer","id":"tap","seq":1,"button":0,"action":"down","x":0.4,"y":1.02});
    assert!(i.parse(&pointer).is_err());
    pointer["y"] = json!(0.2);
    assert_eq!(i.parse(&pointer).unwrap()[0]["type"], "mouseDown");
    assert!(i.parse(&pointer).unwrap().is_empty());
    let enter = json!({"type":"key","key":"Enter","modifiers":[],"id":"enter","seq":2});
    assert_eq!(i.parse(&enter).unwrap().len(), 2);
    assert!(i.parse(&enter).unwrap().is_empty());
    let mut msg = json!({"type":"text","text":"д".repeat(8000),"id":"task","seq":1});
    assert!(i.parse(&msg).is_err());
    msg["seq"] = json!(3);
    assert_eq!(
        i.parse(&msg)
            .unwrap()
            .iter()
            .map(|v| v["text"].as_str().unwrap())
            .collect::<String>(),
        "д".repeat(8000)
    );
    assert!(i.parse(&msg).unwrap().is_empty());
}
