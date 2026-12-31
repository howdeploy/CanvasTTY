//! Keep a device menu tied to one live, selected terminal. Dispatch generated keys only.
use crate::control::redact::masked_tail;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

fn number(line: &str) -> Option<(bool, usize, &str)> {
    let s = line.trim_start();
    let mark = s.starts_with(['›', '❯', '>']);
    let s = if mark {
        s[s.chars().next()?.len_utf8()..].trim_start()
    } else {
        s
    };
    let (n, label) = s.split_once(['.', ')'])?;
    if !(1..=2).contains(&n.len())
        || !n.bytes().all(|c| c.is_ascii_digit())
        || !label.starts_with(char::is_whitespace)
        || label.trim().is_empty()
    {
        return None;
    }
    Some((mark, n.parse().ok()?, label.trim()))
}
pub(super) fn parse(screen: &str) -> Option<Value> {
    let lines: Vec<_> = screen.lines().collect();
    let mut options = Vec::<String>::new();
    let mut selected = None;
    let mut first = 0;
    let mut last = 0;
    for (i, line) in lines.iter().enumerate() {
        let Some((marked, n, label)) = number(line) else {
            if let Some(option) = options.last_mut()
                && line.starts_with("    ")
                && !line.trim().is_empty()
            {
                let hint = line.to_lowercase();
                if !hint
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|s| matches!(s, "enter" | "esc" | "escape"))
                {
                    option.push(' ');
                    option.push_str(line.trim())
                }
            }
            continue;
        };
        if n != options.len() + 1 {
            if !options.is_empty() {
                break;
            }
            continue;
        }
        if options.is_empty() {
            first = i;
        }
        last = i;
        if marked && selected.replace(options.len()).is_some() {
            return None;
        }
        options.push(label.to_owned());
        if options.len() > 20 {
            return None;
        }
    }
    let selected = selected?;
    if options.len() < 2 {
        return None;
    }
    let tail = lines.get(last + 1..)?.join("\n").to_lowercase();
    if ![
        "enter to confirm",
        "enter to select",
        "enter to submit",
        "esc to go back",
        "esc to cancel",
    ]
    .iter()
    .any(|s| tail.contains(s))
        && !(tail.contains("enter")
            && ["submit", "выбр", "подтверд"]
                .iter()
                .any(|s| tail.contains(s)))
    {
        return None;
    }
    if tail
        .lines()
        .any(|s| s.trim_start().starts_with(['›', '»']) && number(s).is_none())
    {
        return None;
    }
    let prefix = lines[..first].join("\n");
    let title = prefix
        .trim()
        .rsplit("\n\n")
        .next()
        .unwrap_or_default()
        .trim();
    let title = if title.is_empty() {
        "Выберите вариант"
    } else {
        title
    };
    let last_label = options.last()?.to_lowercase();
    let custom = [
        "type something",
        "type your",
        "type a ",
        "type an ",
        "other (",
        "something else",
        "другое",
        "ввести текст",
        "ввести ответ",
        "свой вариант",
        "свой ответ",
    ]
    .iter()
    .any(|s| last_label.starts_with(s))
        || last_label == "other"
        || last_label.starts_with("tell codex") && last_label.contains("differently");
    let rows = options
        .iter()
        .enumerate()
        .map(|(i, label)| json!({"number":i+1,"label":label}))
        .collect::<Vec<_>>();
    Some(
        json!({"kind":"choices","title":title,"options":rows,"selected":selected,"customIndex":custom.then_some(rows.len()-1)}),
    )
}
fn fingerprint(menu: &Value) -> [u8; 32] {
    Sha256::digest(
        json!([menu["title"], menu["options"]])
            .to_string()
            .as_bytes(),
    )
    .into()
}
struct Entry {
    hash: [u8; 32],
    id: String,
}
#[derive(Default)]
pub(crate) struct Menus(HashMap<String, Entry>);
impl Menus {
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn retain(&mut self, sessions: &[Value]) {
        self.0
            .retain(|id, _| sessions.iter().any(|s| s["id"] == *id));
    }
    pub fn view(&mut self, info: &Value, screen: &str) -> Value {
        let id = info["id"].as_str().unwrap_or_default();
        let text = masked_tail(screen, 12000);
        if info["provider"] == "codex"
            && let Some(mut menu) = parse(&text)
        {
            let hash = fingerprint(&menu);
            if self.0.get(id).is_none_or(|e| e.hash != hash)
                && let Ok(token) = crate::pairing::id(16)
            {
                self.0.insert(id.into(), Entry { hash, id: token });
            }
            if let Some(item) = self.0.get(id).filter(|item| item.hash == hash) {
                if item.id.is_empty() {
                    return json!({"session":info,"body":"Selection sent. Waiting for the terminal.","revision":format!("selected-{}",hex::encode(hash)),"interaction":null});
                }
                menu["id"] = json!(item.id);
                return json!({"session":info,"body":menu["title"],"revision":format!("menu-{}-{}",item.id,menu["selected"]),"interaction":menu});
            }
        }
        self.0.remove(id);
        let text = text.trim_end();
        let body = if text.is_empty() {
            "Ready for a task."
        } else {
            text
        };
        json!({"session":info,"body":body,"revision":format!("0-{}",hex::encode(&Sha256::digest(body.as_bytes())[..8])),"interaction":null})
    }
    pub fn current(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }
    pub fn event(&self, display: &Value, b: &Value) -> Option<Value> {
        let id = b["sessionId"].as_str()?;
        let item = self.0.get(id)?;
        let menu = &display["interaction"];
        if item.id.is_empty()
            || menu["id"] != item.id
            || b["menuId"] != item.id
            || display["session"]["id"] != id
        {
            return None;
        }
        let idx = if b["action"] == "custom" {
            menu["customIndex"].as_u64()?
        } else {
            b["index"].as_u64()?
        };
        let label = menu["options"].get(usize::try_from(idx).ok()?)?["label"].as_str()?;
        Some(json!({"type":"choose","id":id,"menuId":item.id,"index":idx,"label":label}))
    }
    pub fn commit(&mut self, event: &Value, screen: &str) -> Option<String> {
        let item = self.0.get_mut(event["id"].as_str()?)?;
        let live = parse(&masked_tail(screen, 12000))?;
        if item.id.is_empty() || event["menuId"] != item.id || fingerprint(&live) != item.hash {
            return None;
        }
        let target = usize::try_from(event["index"].as_u64()?).ok()?;
        if live["options"].get(target)?["label"] != event["label"] {
            return None;
        }
        let selected = live["selected"].as_u64()? as usize;
        item.id.clear();
        Some(
            (if target < selected {
                "\x1b[A"
            } else {
                "\x1b[B"
            })
            .repeat(selected.abs_diff(target))
                + "\r",
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const PROMPT: &str =
        "Choose a folder\n  1. One\n› 2. Two\n  3. Other (type an answer)\nEnter to confirm";
    #[test]
    fn continuations_may_contain_keyboard_hint_substrings() {
        let prompt = PROMPT.replace("One\n", "One\n    center description\n    Esc to cancel\n");
        assert_eq!(
            parse(&prompt).unwrap()["options"][0]["label"],
            "One center description"
        );
    }
    #[test]
    fn a_choice_is_local_to_the_displayed_prompt_and_delivered_once() {
        let mut menus = Menus::default();
        let info = json!({"provider":"codex","id":"a"});
        let view = menus.view(&info, PROMPT);
        assert_eq!(view["interaction"]["selected"], 1);
        let id = &view["interaction"]["id"];
        assert!(id.is_string());
        let mut req = json!({"menuId":id,"action":"choose","index":0,"sessionId":"a"});
        let event = menus.event(&view, &req).unwrap();
        assert!(
            menus
                .commit(&event, &PROMPT.replace("One", "Four"))
                .is_none()
        );
        assert_eq!(menus.commit(&event, PROMPT).unwrap(), "\x1b[A\r");
        assert!(menus.commit(&event, PROMPT).is_none());
        assert_eq!(menus.view(&info, PROMPT)["interaction"], Value::Null);
        menus.view(&info, "Finished");
        let new = menus.view(&info, PROMPT);
        assert_ne!(new["interaction"]["id"], *id);
        assert!(menus.event(&new, &req).is_none());
        req["menuId"] = new["interaction"]["id"].clone();
        req["action"] = json!("custom");
        assert_eq!(menus.event(&new, &req).unwrap()["index"], 2);
        menus.clear();
        assert!(menus.event(&new, &req).is_none());
    }
    #[test]
    fn numbered_prose_and_stale_scroll_back_cannot_be_confirmed() {
        for invalid in [
            PROMPT.replace('›', ""),
            PROMPT.replace("Enter to confirm", ""),
            PROMPT.replace("  1.", "❯ 1."),
            format!("{PROMPT}\n› Next instruction"),
        ] {
            assert!(parse(&invalid).is_none());
        }
        let mut menus = Menus::default();
        let view = menus.view(&json!({"id":"test","provider":"terminal"}), PROMPT);
        assert!(view["interaction"].is_null());
    }
}
