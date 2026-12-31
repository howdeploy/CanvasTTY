//! Reversible insertions into Hermes YAML. Parse the result before committing a change.
use super::{CONFLICT, parsed};
use serde_json::{Value, json};
use yaml_rust::{
    parser::{Event, Parser},
    scanner::Marker,
};

fn offset(raw: &str, at: Marker) -> usize {
    raw.char_indices()
        .nth(at.index())
        .map_or(raw.len(), |(i, _)| i)
}

fn block_boundary(raw: &str, at: usize, body: String) -> (usize, String) {
    let edge = raw[..at].trim_end_matches([' ', '\t']).len();
    if edge > 0 && !raw[..edge].ends_with('\n') {
        (edge, format!("{}{body}", super::newline(raw)))
    } else {
        (edge, body)
    }
}

fn insert_mapping(raw: &str, mark: Marker, empty: bool, rows: &[(&str, Value)]) -> (usize, String) {
    let at = offset(raw, mark);
    if raw[at..].starts_with('{') {
        let mut value = rows
            .iter()
            .map(|(name, item)| format!("{}: {item}", json!(name)))
            .collect::<Vec<_>>()
            .join(", ");
        if !empty {
            value += ", ";
        }
        (at + 1, value)
    } else {
        // A block mapping may be reported at the colon following the first key.
        let line = raw[..at].rfind('\n').map_or(0, |i| i + 1);
        let indent = &raw[line..line + raw[line..].bytes().take_while(|&b| b == b' ').count()];
        let nl = super::newline(raw);
        let value = rows
            .iter()
            .map(|(name, item)| format!("{indent}{name}: {item}{nl}"))
            .collect();
        (line, value)
    }
}

pub(super) fn insert(
    raw: &str,
    section: &str,
    fields: &Value,
) -> Result<(String, Vec<String>), String> {
    let rows = fields.as_object().ok_or(CONFLICT)?;
    let existing = parsed(raw)?;
    let mut edits = Vec::new();
    let mut parser = Parser::new(raw.chars());
    let mut depth = 0usize;
    let mut root = None;
    let mut group = None;
    let mut parent = String::new();
    let mut key = String::new();
    let mut sequence = None;
    let nl = super::newline(raw);
    // YAML parser marks locate collections even with quoted keys and inline arrays.
    loop {
        let (event, mark) = parser.next().map_err(|_| CONFLICT)?;
        match event {
            Event::StreamEnd => break,
            Event::Scalar(name, ..) if depth == 1 => parent = name,
            Event::Scalar(name, ..) if depth == 2 => key = name,
            Event::MappingStart(_) => {
                if depth == 0 {
                    root = Some(mark);
                }
                if depth == 1 && parent == section {
                    group = Some(mark);
                }
                depth += 1;
            }
            Event::SequenceStart(_) => {
                if depth == 2 && parent == section {
                    sequence = rows
                        .get(&key)
                        .and_then(Value::as_array)
                        .and_then(|items| items.first())
                        .map(|item| (item, mark));
                }
                depth += 1;
            }
            Event::SequenceEnd | Event::MappingEnd => {
                depth = depth.checked_sub(1).ok_or(CONFLICT)?;
                if depth == 2
                    && let Some((item, start)) = sequence.take()
                {
                    let from = offset(raw, start);
                    let to = offset(raw, mark);
                    if raw[from..].starts_with('[') {
                        let values = raw.get(from + 1..to).ok_or(CONFLICT)?.trim_end();
                        let separator = if values.is_empty() || values.ends_with(',') {
                            ""
                        } else {
                            ", "
                        };
                        edits.push((to, format!("{separator}{item}")));
                    } else {
                        edits.push(block_boundary(
                            raw,
                            to,
                            format!("{}- {item}{nl}", " ".repeat(start.col())),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(current) = existing.get(section) {
        if current.is_null() {
            // A section with no value can still carry an end-of-line comment.
            let mut at = 0;
            for line in raw.split_inclusive('\n') {
                let text = line.trim_start();
                if let Some(tail) = text.strip_prefix(section).and_then(|v| v.strip_prefix(':'))
                    && (tail.trim().is_empty() || tail.trim_start().starts_with('#'))
                {
                    edits.push((at + line.len() - tail.len(), format!(" {fields}")));
                    break;
                }
                at += line.len();
            }
        } else {
            let missing = rows
                .iter()
                .filter(|(name, _)| current.get(*name).is_none())
                .map(|(k, item)| (k.as_str(), item.clone()))
                .collect::<Vec<_>>();
            if !missing.is_empty() {
                let empty = current.as_object().ok_or(CONFLICT)?.is_empty();
                edits.push(insert_mapping(raw, group.ok_or(CONFLICT)?, empty, &missing));
            }
        }
    } else if let Some(mark) = root {
        let empty = existing.as_object().ok_or(CONFLICT)?.is_empty();
        edits.push(insert_mapping(
            raw,
            mark,
            empty,
            &[(section, fields.clone())],
        ));
    } else {
        edits.push((0, format!("{section}: {fields}{nl}")));
    }
    edits.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let mut result = raw.to_owned();
    for (at, value) in &edits {
        result.insert_str(*at, value);
    }
    Ok((result, edits.into_iter().map(|(_, v)| v).collect()))
}
