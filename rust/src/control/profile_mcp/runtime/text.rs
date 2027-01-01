//! Patch only our entries. The journal contains no original profile values.
use super::super::{newline, without_insertion};
use super::{CONFLICT, ENTRY, Hook, Record, parsed};
use serde_json::{Value, json};

const START: &str = "# >>> CanvasTTY lifecycle hooks >>>";
const END: &str = "# <<< CanvasTTY lifecycle hooks <<<";

fn kimi_block(hooks: &[Hook], nl: &str, inline: bool) -> String {
    let mut body = format!("{START}{nl}");
    for hook in hooks {
        let event = json!(hook.event);
        let command = json!(hook.command);
        if inline {
            body += &format!("{{event = {event}, command = {command}, timeout = 3}},{nl}");
        } else {
            body +=
                &format!("[[hooks]]{nl}event = {event}{nl}command = {command}{nl}timeout = 3{nl}");
        }
    }
    body + END + nl
}

pub(super) fn kimi(raw: &str, hooks: &[Hook]) -> Result<(String, Vec<String>), String> {
    if raw.contains(START) || raw.contains(END) {
        return Err(CONFLICT.into());
    }
    let doc = toml_edit::Document::parse(raw).map_err(|_| "Cannot read Kimi config.toml")?;
    let current = doc.as_table().get("hooks");
    let nl = newline(raw);
    let mut value = raw.to_owned();
    let (offset, added, count) = if let Some(array) = current.and_then(|item| item.as_array()) {
        if !array.iter().all(|v| v.is_inline_table()) {
            return Err(CONFLICT.into());
        }
        let end = array
            .span()
            .and_then(|v| v.end.checked_sub(1))
            .ok_or(CONFLICT)?;
        if raw.as_bytes().get(end) != Some(&b']') {
            return Err(CONFLICT.into());
        }
        let prefix = if array.is_empty() || array.trailing_comma() {
            " "
        } else {
            ","
        };
        (
            end,
            format!("{prefix}{nl}{}", kimi_block(hooks, nl, true)),
            array.len(),
        )
    } else {
        let prefix = if raw.is_empty() || raw.ends_with('\n') {
            ""
        } else {
            nl
        };
        (
            raw.len(),
            format!("{prefix}{}", kimi_block(hooks, nl, false)),
            current
                .and_then(|i| i.as_array_of_tables())
                .map_or(0, |a| a.len()),
        )
    };
    value.insert_str(offset, &added);
    let merged = toml_edit::Document::parse(&value).map_err(|_| "Unsupported Kimi hook layout")?;
    let entries = merged.as_table().get("hooks").ok_or(CONFLICT)?;
    let total = entries
        .as_array_of_tables()
        .map(|a| a.len())
        .or_else(|| entries.as_array().map(|a| a.len()));
    if total != Some(count + hooks.len()) {
        return Err(CONFLICT.into());
    }
    Ok((value, vec![added]))
}

fn rule(h: &Hook) -> Value {
    json!({"command": h.command, "timeout":3})
}

fn merged(raw: &str, hooks: &[Hook]) -> Result<Value, String> {
    let mut data = parsed(raw)?;
    let map = data
        .as_object_mut()
        .ok_or(CONFLICT)?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or(CONFLICT)?;
    for h in hooks {
        let list = map
            .entry(&h.event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or(CONFLICT)?;
        if list.iter().any(|row| row["command"] == h.command) {
            return Err(CONFLICT.into());
        }
        list.push(rule(h));
    }
    Ok(data)
}

pub(super) fn hermes(raw: &str, hooks: &[Hook]) -> Result<(String, Vec<String>), String> {
    let expected = merged(raw, hooks)?;
    let mut fields = json!({});
    for hook in hooks {
        fields[&hook.event] = json!([rule(hook)]);
    }
    let (updated, changes) = super::super::yaml::insert(raw, "hooks", &fields)?;
    if parsed(&updated)? != expected {
        return Err(CONFLICT.into());
    }
    Ok((updated, changes))
}

pub(super) fn restore(raw: &str, record: &Record) -> Result<String, String> {
    if record.additions.is_empty() || record.additions.len() > record.hooks.len() + 1 {
        return Err(CONFLICT.into());
    }
    let mut result = raw.to_owned();
    for addition in record.additions.iter().rev() {
        if !addition.contains(ENTRY) {
            return Err(CONFLICT.into());
        }
        result = without_insertion(&result, addition)?;
    }
    if record.kind == 4 {
        let nl = newline(&record.additions[0]);
        let added = &record.additions[0];
        let inline = added.starts_with([',', ' ']);
        let block = kimi_block(&record.hooks, nl, inline);
        let body = if inline { &added[1..] } else { added.as_str() };
        if record.additions.len() != 1
            || (body != block && body != format!("{nl}{block}"))
            || toml_edit::Document::parse(&result).is_err()
        {
            return Err(CONFLICT.into());
        }
    } else if merged(&result, &record.hooks)? != parsed(raw)? {
        return Err(CONFLICT.into());
    }
    Ok(result)
}
