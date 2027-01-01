//! Validate the complete edit against the live canvas before committing any row.
//! Guest-provided data can only describe inert notes and explicitly shared regions.
use super::*;
use std::collections::{BTreeMap, HashSet};

const INVALID: &str = "Неверная правка общего холста";
const DENIED: &str = "Этот объект не разрешён для совместной правки";

pub(super) type Names = BTreeMap<u64, String>;
pub(super) fn id(card: &crate::Card, names: &Names) -> String {
    names
        .get(&card.id)
        .cloned()
        .unwrap_or_else(|| card.id.to_string())
}
fn check_bounds(row: &Value, note: bool) -> Result<Rect, String> {
    let rect = board::bounds(row).ok_or(INVALID)?;
    let (min, max) = if note {
        (crate::notes::MIN, crate::notes::MAX)
    } else {
        (vec2(360., 240.), vec2(16000., 12000.))
    };
    if rect.size().clamp(min, max) != rect.size() {
        return Err(INVALID.into());
    }
    Ok(rect)
}
fn region(row: &Value) -> Result<Value, String> {
    let r = check_bounds(row, false)?;
    let title = row["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| {
            !s.is_empty() && s.encode_utf16().count() <= 80 && !s.chars().any(char::is_control)
        })
        .ok_or(INVALID)?;
    let color = row["color"]
        .as_str()
        .filter(|s| {
            s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
        })
        .ok_or(INVALID)?;
    Ok(
        json!({"id":row["id"],"title":title,"color":color.to_ascii_uppercase(),
        "position":{"x":r.min.x,"y":r.min.y},"size":{"width":r.width(),"height":r.height()}}),
    )
}
fn note_text(row: &Value) -> Result<&str, String> {
    row["text"]
        .as_str()
        .filter(|s| s.encode_utf16().count() <= crate::notes::LIMIT)
        .ok_or_else(|| INVALID.into())
}
fn valid_key(s: &str) -> bool {
    (1..=80).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn patch(current: Option<Value>, op: &Value, key: &str) -> Result<Option<Value>, String> {
    let note = key == "stickyNotes";
    let allowed = |s: &str| {
        matches!(s, "position" | "size")
            || if note {
                s == "text"
            } else {
                matches!(s, "color" | "title")
            }
    };
    if let Some(fields) = op.get("fields")
        && fields.as_array().is_none_or(|a| {
            a.is_empty() || a.iter().any(|k| k.as_str().is_none_or(|s| !allowed(s)))
        })
    {
        return Err(DENIED.into());
    }
    for item in [&op["before"], &op["after"]] {
        if !item.is_null()
            && (item["id"] != op["id"]
                || item
                    .as_object()
                    .is_none_or(|v| v.keys().any(|k| k != "id" && !allowed(k))))
        {
            return Err(INVALID.into());
        }
    }
    let mut base = json!({});
    base[key] = Value::Array(current.into_iter().collect());
    let mut applied = apply(&base, &json!([op]))?;
    Ok(applied[key].as_array_mut().ok_or(INVALID)?.pop())
}
pub(super) fn apply_edits(
    w: &mut Workspace,
    ops: &Value,
    regions_shared: bool,
    names: &mut Names,
) -> Result<(), String> {
    let edits = ops
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 256)
        .ok_or(INVALID)?;
    if serde_json::to_vec(ops).map_or(true, |b| b.len() > 48_000) {
        return Err(INVALID.into());
    }
    let mut touched = HashSet::new();
    let mut updates = Vec::new();
    let mut inserts = Vec::new();
    let mut removals = HashSet::new();
    let mut regions = None;
    let mut last_id = w.last_id;
    for op in edits {
        let key = op["key"].as_str().ok_or(INVALID)?;
        let name = op["id"].as_str().filter(|s| valid_key(s)).ok_or(INVALID)?;
        if !touched.insert((key, name)) {
            return Err(INVALID.into());
        }
        match key {
            "stickyNotes" => {
                let old = w
                    .cards
                    .iter()
                    .position(|c| c.kind == NOTE && id(c, names) == name);
                let current = old.map(|i| {
                    let mut v = note(&w.cards[i]);
                    v["id"] = json!(name);
                    v
                });
                match (old, patch(current, op, key)?) {
                    (Some(index), None) => {
                        removals.insert(w.cards[index].id);
                    }
                    (Some(index), Some(row)) => {
                        let r = if op["fields"]
                            .as_array()
                            .is_some_and(|f| f.iter().any(|k| k == "position" || k == "size"))
                        {
                            check_bounds(&row, true)?
                        } else {
                            w.cards[index].rect()
                        };
                        updates.push((index, r, note_text(&row)?.to_owned()));
                    }
                    (None, Some(row)) => {
                        let r = check_bounds(&row, true)?;
                        last_id = last_id
                            .checked_add(1)
                            .filter(|id| *id < u64::MAX)
                            .ok_or(INVALID)?;
                        // Non-numeric guest IDs remain stable for the session without entering
                        // the local namespace used for executable sessions.
                        if name.parse::<u64>().is_ok() {
                            return Err(INVALID.into());
                        }
                        let card:crate::Card=serde_json::from_value(json!({
                            "kind":NOTE,"id":last_id,"name":crate::settings::text("stickyNote",usize::from(w.prefs["locale"]=="en")),
                            "note":note_text(&row)?,"dir":w.directory,"xy":[r.min.x,r.min.y],"wh":[r.width(),r.height()]
                        })).map_err(|_|INVALID)?;
                        if !card.valid() {
                            return Err(INVALID.into());
                        }
                        inserts.push((card, name.to_owned()));
                    }
                    _ => return Err(INVALID.into()),
                }
            }
            "canvasRegions" if regions_shared => {
                let list = regions.get_or_insert_with(|| {
                    w.prefs["canvasRegions"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                });
                let idx = list.iter().position(|r| r["id"] == name);
                let updated = patch(idx.map(|i| list[i].clone()), op, key)?;
                match (idx, updated) {
                    (Some(i), Some(row)) => list[i] = region(&row)?,
                    (Some(i), None) => {
                        list.remove(i);
                    }
                    (None, Some(row)) => list.push(region(&row)?),
                    _ => return Err(INVALID.into()),
                }
            }
            _ => return Err(DENIED.into()),
        }
    }
    if regions.as_ref().is_some_and(|v| v.len() > 32)
        || w.cards.iter().filter(|c| c.kind == NOTE).count() - removals.len() + inserts.len() > 128
        || w.cards.len() + usize::from(w.parked_browser.is_some()) - removals.len() + inserts.len()
            > 512
    {
        return Err("Слишком много объектов".into());
    }
    for (index, r, text) in updates {
        let c = &mut w.cards[index];
        c.xy = r.min.into();
        c.wh = r.size().into();
        c.note = text;
        c.note_checked = false
    }
    w.cards.retain(|c| !removals.contains(&c.id));
    names.retain(|id, _| w.cards.iter().any(|c| c.id == *id && c.kind == NOTE));
    for (card, name) in inserts {
        names.insert(card.id, name);
        w.cards.push(card)
    }
    w.last_id = last_id;
    if let Some(list) = regions {
        w.prefs["canvasRegions"] = Value::Array(list)
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn edit(w: &mut Workspace, d: &mut Duo, ops: Value) -> Result<Value, String> {
        d.handle_request(
            w,
            &Context::default(),
            &[],
            json!({"action":"document-edit","ops":ops,"grant":d.grant}),
        )
        .map(|r| r.0["document"]["settings"].clone())
    }
    #[test]
    fn changes_are_atomic_bounded_scoped_and_conflict_checked() {
        let mut w = Workspace::default();
        let mut d = Duo {
            host: true,
            connected: true,
            approved: true,
            ..Default::default()
        };
        let row = json!({"id":"from-guest","text":"你好","position":{"x":12,"y":-10},"size":{"width":300,"height":220}});
        let region = json!({"id":"area","title":"Test","position":{"x":44,"y":55},"size":{"width":400,"height":250},"color":"#FF00AA"});
        let add = json!({"key":"stickyNotes","id":"from-guest","before":null,"after":row});
        let both = json!([add,{"key":"canvasRegions","id":"area","before":null,"after":region}]);
        assert!(edit(&mut w, &mut d, json!([add])).is_err());
        d.grant(true);
        assert!(edit(&mut w, &mut d, both.clone()).is_err());
        assert!(w.cards.is_empty());
        d.region = true;
        let saved = edit(&mut w, &mut d, both.clone()).unwrap();
        assert_eq!(saved["stickyNotes"][0]["id"], "from-guest");
        assert_eq!(w.cards[0].kind, NOTE);
        assert!(w.cards[0].session.is_none());
        assert_eq!(w.prefs["canvasRegions"][0]["title"], "Test");
        assert!(edit(&mut w, &mut d, both).is_err());
        assert_eq!(w.cards.len(), 1);
        let move_note = json!({"key":"stickyNotes","id":"from-guest","before":row,"after":{"id":"from-guest","position":{"x":121,"y":140}},"fields":["position"]});
        let resize = json!({"key":"canvasRegions","id":"area","before":region,"after":{"id":"area","size":{"width":720,"height":480}},"fields":["size"]});
        let mut malformed = resize.clone();
        malformed["after"]["size"]["width"] = json!(-10);
        assert!(edit(&mut w, &mut d, json!([move_note, malformed])).is_err());
        assert_eq!(w.cards[0].xy, [12., -10.]);
        w.cards[0].note = "concurrent edit".into();
        let changed = edit(&mut w, &mut d, json!([move_note, resize])).unwrap();
        assert_eq!(w.cards[0].note, "concurrent edit");
        assert_eq!(w.cards[0].xy, [121., 140.]);
        assert_eq!(
            changed["canvasRegions"][0]["size"]["width"].as_f64(),
            Some(720.)
        );
        let delete = json!([{"key":"stickyNotes","id":"from-guest","before":changed["stickyNotes"][0],"after":null}]);
        w.cards[0].note = "unsent".into();
        assert!(edit(&mut w, &mut d, delete.clone()).is_err());
        w.cards[0].note = "concurrent edit".into();
        d.grant(false);
        assert!(edit(&mut w, &mut d, delete.clone()).is_err());
        d.grant(true);
        edit(&mut w, &mut d, delete).unwrap();
        assert!(w.cards.is_empty() && d.share.pages.names.is_empty());
        assert!(
            edit(
                &mut w,
                &mut d,
                json!([{"key":"providerCliOverrides","id":"other","before":null,"after":row}])
            )
            .is_err()
        );
    }
}
