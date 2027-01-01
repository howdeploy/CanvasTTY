//! A shared screen is data only. The guest parser has no PTY, clipboard or event callbacks.
use super::*;
use alacritty_terminal::{
    Term,
    event::VoidListener,
    term::{Config, test::TermSize},
    vte::ansi::Processor,
};
use std::collections::HashMap;
mod style;
pub(super) use style::draw;
const LIMIT: usize = 32_768;
const CLEAR: &str = "\x1b[0m\x1b[2J\x1b[H";

#[derive(Default)]
pub(super) struct Output {
    versions: HashMap<u64, (Id, u64)>,
}
impl Output {
    pub fn retain(&mut self, selected: &[sharing::Access]) {
        self.versions
            .retain(|id, _| selected.iter().any(|a| a.card == *id))
    }
    pub fn fill(
        &mut self,
        id: u64,
        row: &mut Value,
        offsets: &Value,
        session: Option<&crate::session::Session>,
    ) {
        let text = row["text"].as_str().unwrap_or_default();
        // Send only the same redacted viewport already visible in the shared card.
        let styled = session.and_then(|s| {
            let palette = *s.events.palette.lock().ok()?;
            style::encode(&s.term.lock(), text, palette)
        });
        let text = styled.as_deref().unwrap_or(text);
        let stamp = Id::new((text, &row["grid"]));
        let mut buffer = String::from(CLEAR);
        let mut length = buffer.len() as u64;
        for c in text.chars() {
            let add = if c == '\n' { 2 } else { c.len_utf16() };
            if length as usize + add > LIMIT {
                break;
            }
            if c == '\n' {
                buffer.push('\r')
            }
            buffer.push(c);
            length += add as u64;
        }
        let state = self.versions.entry(id).or_insert((stamp, length));
        if state.0 != stamp {
            state.0 = stamp;
            state.1 = state.1.saturating_add(length);
        }
        if offsets[id.to_string()].as_u64() != Some(state.1) {
            row["output"] = json!({"buffer":buffer,"startOffset":state.1-length,"outputOffset":state.1,"cols":row["grid"]["cols"],"rows":row["grid"]["rows"]});
        } else if let Some(v) = row.as_object_mut() {
            v.remove("text");
        }
    }
}

fn tail(text: &str, units: usize) -> &str {
    let mut remain = units;
    for (i, c) in text.char_indices().rev() {
        if c.len_utf16() > remain {
            return &text[i + c.len_utf8()..];
        }
        remain -= c.len_utf16();
    }
    text
}
fn start(text: &str, n: usize) -> Option<&str> {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        if units == n {
            return Some(&text[..i]);
        }
        units += c.len_utf16();
        if units > n {
            return None;
        }
    }
    (units == n).then_some(text)
}
fn screen(output: &Value) -> Term<VoidListener> {
    let cols = output["cols"].as_u64().unwrap_or(80).clamp(2, 500) as usize;
    let rows = output["rows"].as_u64().unwrap_or(24).clamp(2, 300) as usize;
    let cfg = Config {
        scrolling_history: 0,
        ..Default::default()
    };
    let mut screen = Term::new(cfg, &TermSize::new(cols, rows), VoidListener);
    let mut parser: Processor = Processor::new();
    if let Some(prefix) = output["restorePrefix"].as_str() {
        parser.advance(&mut screen, tail(prefix, 8192).as_bytes());
    }
    if let Some(bytes) = output["buffer"].as_str() {
        parser.advance(&mut screen, tail(bytes, LIMIT).as_bytes());
    }
    parser.stop_sync(&mut screen);
    screen
}
fn plain(output: &Value) -> String {
    crate::session::screen_text(&screen(output))
        .trim_end()
        .to_owned()
}

// Input and output offsets are UTF-16 code units in the v2.2.2 protocol.
pub(super) fn merge(old: &mut Vec<Value>, next: &mut [Value], incremental: bool) {
    for row in next {
        if !row.is_object() || !row["id"].is_string() {
            continue;
        }
        let index = old.iter().position(|v| v["id"] == row["id"]);
        let mut prior = index.map(|i| old.swap_remove(i)).unwrap_or_default();
        if !row["output"].is_object() {
            if incremental && row["text"].is_null() && prior.is_object() {
                row["output"] = prior["output"].take();
                row["text"] = prior["text"].take();
                if row["grid"].is_object() && row["output"].is_object() {
                    let mut resized = false;
                    for k in ["cols", "rows"] {
                        if row["grid"][k].is_number() && row["output"][k] != row["grid"][k] {
                            resized = true;
                            row["output"][k] = row["grid"][k].clone()
                        }
                    }
                    if resized && row["output"]["buffer"].is_string() {
                        row["text"] = json!(plain(&row["output"]));
                    }
                }
            }
            continue;
        }
        let out = &mut row["output"];
        if incremental
            && !out["buffer"].as_str().is_some_and(|s| s.starts_with(CLEAR))
            && let (Some(offset), Some(end), Some(previous), Some(value)) = (
                out["startOffset"].as_u64(),
                prior["output"]["outputOffset"].as_u64(),
                prior["output"]["buffer"].as_str(),
                out["buffer"].as_str(),
            )
        {
            let first = end.saturating_sub(previous.encode_utf16().count() as u64);
            if let Some(n) = offset.checked_sub(first)
                && let Some(preserved) = start(previous, n as usize)
            {
                let combined = format!("{preserved}{value}");
                let data = tail(&combined, LIMIT);
                out["buffer"] = json!(data);
                if let Some(at) = out["outputOffset"].as_u64() {
                    out["startOffset"] =
                        json!(at.saturating_sub(data.encode_utf16().count() as u64))
                }
                if out["restorePrefix"].is_null() && prior["output"]["restorePrefix"].is_string() {
                    out["restorePrefix"] = prior["output"]["restorePrefix"].take();
                }
            }
        }
        if !row["text"].is_string() {
            let text = if row["output"] == prior["output"] && prior["text"].is_string() {
                prior["text"].take()
            } else {
                json!(plain(&row["output"]))
            };
            row["text"] = text;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_deltas_merge_without_losing_wide_glyphs_or_running_escapes() {
        let payload = "ab你好😀";
        let mut first =
            vec![json!({"id":"a","output":{"cols":60,"rows":5,"buffer":payload,"outputOffset":6}})];
        merge(&mut vec![], &mut first, false);
        assert_eq!(first[0]["text"], payload);
        let mut same = vec![json!({"id":"a","grid":{"cols":91,"rows":8}})];
        merge(&mut first, &mut same, true);
        assert_eq!(same[0]["text"], payload);
        assert_eq!(same[0]["output"]["cols"], 91);
        let mut next = vec![
            json!({"id":"a","output":{"cols":91,"rows":8,"buffer":"\u{1b}[31m!","startOffset":6,"outputOffset":12}}),
        ];
        merge(&mut same, &mut next, true);
        assert_eq!(next[0]["text"], format!("{payload}!"));
        assert_eq!(tail(payload, 1), "");
        assert_eq!(start(payload, 5), None);
        assert_eq!(start(payload, 6), Some(payload));
        let mut other = vec![json!({"id":"b"})];
        merge(&mut next, &mut other, true);
        assert!(other[0]["text"].is_null());
    }
    #[test]
    fn grid_only_update_reflows_the_cached_buffer() {
        let mut cached =
            vec![json!({"id":"a","output":{"cols":12,"rows":4,"buffer":"abcdefghij"}})];
        merge(&mut vec![], &mut cached, false);
        let mut update = vec![json!({"id":"a","grid":{"cols":4,"rows":2}})];
        merge(&mut cached, &mut update, true);
        assert_ne!(update[0]["text"], "abcdefghij");
        assert_eq!(update[0]["text"], plain(&update[0]["output"]));
    }
    #[test]
    fn host_sends_only_changed_visible_screens() {
        let mut state = Output::default();
        let mut row = json!({"text":"line 1\nline 2","grid":{"cols":80,"rows":12}});
        state.fill(9, &mut row, &Value::Null, None);
        assert_eq!(plain(&row["output"]), "line 1\nline 2");
        let end = row["output"]["outputOffset"].clone();
        row.as_object_mut().unwrap().remove("output");
        state.fill(9, &mut row, &json!({"9":end}), None);
        assert!(row.get("output").is_none() && row.get("text").is_none());
        row["text"] = json!("new");
        state.fill(9, &mut row, &json!({"9":end}), None);
        assert_eq!(row["output"]["startOffset"], end);
    }
}
