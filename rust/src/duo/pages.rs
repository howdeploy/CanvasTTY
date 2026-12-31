//! Bounded Duo transfers. The JavaScript client counts offsets in UTF-16 code units.
use serde_json::{Value, json};
use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
const PAGE: usize = 384_000;
const LIMIT: usize = 32 * 1024 * 1024;

fn invalid() -> io::Error {
    io::Error::other("Некорректная часть общего документа Duo")
}
fn token(id: &Value) -> io::Result<&str> {
    id.as_str()
        .filter(|s| {
            (1..=80).contains(&s.len())
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        })
        .ok_or_else(invalid)
}
fn total(value: &Value) -> io::Result<usize> {
    value
        .as_u64()
        .filter(|n| (1..=LIMIT as u64).contains(n))
        .map(|n| n as usize)
        .ok_or_else(invalid)
}
fn wait(last: &mut Option<Instant>, cancel: &AtomicBool) -> io::Result<()> {
    if let Some(t) = last {
        std::thread::sleep(Duration::from_millis(55).saturating_sub(t.elapsed()))
    }
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::other("Сеанс завершён"));
    }
    *last = Some(Instant::now());
    Ok(())
}
fn append(out: &mut String, piece: &Value, remaining: usize) -> io::Result<usize> {
    let s = piece
        .as_str()
        .filter(|s| !s.is_empty() && out.len() + s.len() <= LIMIT)
        .ok_or_else(invalid)?;
    let units = s.encode_utf16().count();
    if units > remaining {
        return Err(invalid());
    }
    out.push_str(s);
    Ok(units)
}
pub(super) fn receive(
    response: &mut Value,
    cancel: &AtomicBool,
    rpc: &mut impl FnMut(Value) -> io::Result<Value>,
) -> io::Result<()> {
    let mut last = None;
    if let Some(spec) = response.get("documentPage").filter(|v| !v.is_null()) {
        let id = token(&spec["id"])?;
        let length = total(&spec["length"])?;
        let mut text = String::new();
        let mut offset = 0;
        while offset < length {
            wait(&mut last, cancel)?;
            let part = rpc(json!({"action":"document-page","pageId":id,"pageOffset":offset}))?;
            let amount = append(&mut text, &part["result"], length - offset)?;
            if amount != PAGE.min(length - offset) {
                return Err(invalid());
            }
            offset += amount;
        }
        let doc: Value = serde_json::from_str(&text)?;
        if !doc["settings"].is_object() {
            return Err(invalid());
        }
        response["document"] = doc;
        response.as_object_mut().unwrap().remove("documentPage");
    }
    if !response["result"]["chunk"].is_null() {
        let first = &response["result"];
        let id = token(&first["chunk"])?;
        let value = (|| -> io::Result<Value> {
            let length = total(&first["total"])?;
            if first["offset"] != 0 {
                return Err(invalid());
            }
            let mut text = String::new();
            let mut offset = append(&mut text, &first["data"], length)?;
            let mut parts = 1;
            while offset < length {
                if parts >= 128 {
                    return Err(invalid());
                }
                wait(&mut last, cancel)?;
                let answer =
                    rpc(json!({"action":"resource","channel":"chunk","args":[id,offset]}))?;
                let part = &answer["result"];
                if part["chunk"] != id || part["total"] != length || part["offset"] != offset {
                    return Err(invalid());
                }
                offset += append(&mut text, &part["data"], length - offset)?;
                parts += 1;
            }
            Ok(serde_json::from_str(&text)?)
        })();
        if value.is_err() && !cancel.load(Ordering::Acquire) {
            let _ = rpc(json!({"action":"resource","channel":"chunk-abandon","args":[id]}));
        }
        response["result"] = json!({"value":value?});
    }
    Ok(())
}

const SETTINGS: [&str; 12] = [
    "homeClockFont",
    "homeClockDesign",
    "homeAccentPreset",
    "homeAccentColors",
    "appearanceFont",
    "mediaFit",
    "appSkin",
    "palette",
    "canvasColor",
    "pattern",
    "homeGridSize",
    "homeLayout",
];
const GONE: &str = "Срок действия части документа истёк";
struct Document {
    id: Option<String>,
    created: Instant,
    key: u64,
    length: usize,
    data: Vec<String>,
}
#[derive(Default)]
pub(super) struct Published {
    pub names: super::edits::Names,
    resources: Value,
    available: std::collections::VecDeque<Document>,
    version: Option<(u64, String)>,
}

fn stamp(w: &crate::Workspace, regions: bool, names: &super::edits::Names) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    regions.hash(&mut h);
    names.hash(&mut h);
    for c in w.cards.iter().filter(|c| c.kind == crate::NOTE) {
        (
            c.id,
            &c.note,
            c.xy.map(f32::to_bits),
            c.wh.map(f32::to_bits),
        )
            .hash(&mut h)
    }
    for k in SETTINGS {
        w.prefs[k].hash(&mut h)
    }
    if regions {
        w.prefs["canvasRegions"].hash(&mut h)
    }
    h.finish()
}
impl Published {
    pub(super) fn set_resources(&mut self, resources: Value) {
        if self.resources != resources {
            self.clear();
            self.resources = resources;
        }
    }
    pub fn clear(&mut self) {
        self.available.clear();
        self.version = None
    }
    pub fn expire(&mut self) {
        self.available.retain(|p| {
            p.created.elapsed() < Duration::from_secs(if p.id.is_some() { 60 } else { 12 })
        });
    }
    pub fn publish(
        &mut self,
        w: &crate::Workspace,
        regions: bool,
        known: Option<&str>,
        out: &mut Value,
    ) -> Result<(), String> {
        use sha2::{Digest, Sha256};
        self.expire();
        let key = stamp(w, regions, &self.names);
        self.available.retain(|p| p.id.is_some() || p.key == key);
        if let Some((old, v)) = &self.version
            && key == *old
        {
            if known == Some(v.as_str()) {
                out["documentVersion"] = json!(v);
                return Ok(());
            }
            // Full replies to terminal commands often repeat the same large document.
            if let Some(i) = self.available.iter().position(|p| p.id.is_none()) {
                let id = crate::pairing::id(16)?;
                let mut page = self.available.remove(i).unwrap();
                out["documentVersion"] = json!(v);
                out["documentPage"] = json!({"id":id,"length":page.length});
                page.id = Some(id);
                page.created = Instant::now();
                self.available.push_back(page);
                return Ok(());
            }
        }
        let mut settings = super::shared_settings(w, regions)?;
        if !self.names.is_empty() {
            for row in settings["stickyNotes"].as_array_mut().unwrap() {
                if let Some(id) = row["id"]
                    .as_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .and_then(|id| self.names.get(&id))
                {
                    row["id"] = json!(id);
                }
            }
        }
        if self.resources.is_null() {
            self.resources = super::resources::empty();
        }
        for key in ["fileCards", "pluginCanvas", "browserCanvas"] {
            settings[key] = self.resources[key].clone();
        }
        if self.resources["mediaPath"].is_string() {
            settings["mediaPath"] = self.resources["mediaPath"].clone();
        }
        for key in [
            "canvasBackground",
            "homeAvatarWallpaper",
            "homeClockWallpaper",
        ] {
            if self.resources[key]
                .as_str()
                .is_some_and(|v| crate::wallpaper::library_id(v).is_some())
            {
                settings[key] = self.resources[key].clone();
            }
        }
        if super::board::bundled(&self.resources).is_some()
            || self.resources["canvasBackground"]
                .as_str()
                .is_some_and(|v| crate::wallpaper::library_id(v).is_some())
        {
            for key in [
                "canvasBackground",
                "canvasBackgroundFit",
                "canvasBackgroundPaused",
            ] {
                settings[key] = self.resources[key].clone();
            }
        }
        // Project the allowed display fields. A saved layout can contain private extension metadata.
        for k in ["appSkin", "palette", "canvasColor", "pattern"] {
            if let Some(v) = w.prefs[k].as_str().filter(|s| {
                s.len() <= 64
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_#".contains(&b))
            }) {
                settings[k] = json!(v);
            }
        }
        super::home::appearance(&w.prefs, &mut settings);
        let size = &w.prefs["homeGridSize"];
        if let (Some(cols), Some(rows)) = (size["columns"].as_u64(), size["rows"].as_u64()) {
            settings["homeGridSize"] = json!({"columns":cols.clamp(12,48),"rows":rows.clamp(8,36)});
        }
        settings["homeLayout"] = Value::Array(
            w.prefs["homeLayout"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| {
                    let id = row["widgetId"].as_str()?;
                    if !matches!(
                        id,
                        "core.limits"
                            | "core.sessions"
                            | "core.clock"
                            | "core.media"
                            | "core.launcher"
                            | "core.settings"
                    ) {
                        return None;
                    }
                    let mut safe = json!({"widgetId":id});
                    for key in ["column", "row", "columnSpan", "rowSpan"] {
                        safe[key] = json!(row[key].as_u64().filter(|n| *n <= 48)?);
                    }
                    Some(safe)
                })
                .take(6)
                .collect(),
        );
        let mut doc = json!({"materials":self.resources["materials"],"plugins":self.resources["plugins"],
            "browser":self.resources["browser"],"storageEvents":[]});
        if self.resources["storageEvents"].is_array() {
            doc["storageEvents"] = self.resources["storageEvents"].clone();
        }
        doc["settings"] = settings;
        let mut data = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
        let version = hex::encode(Sha256::digest(data.as_bytes()));
        out["documentVersion"] = json!(version);
        if data.len() + serde_json::to_vec(&out).map_err(|e| e.to_string())?.len() < 1_399_000 {
            self.version = Some((key, version));
            out["document"] = doc;
            return Ok(());
        }
        drop(doc);
        // UTF-16 pages cannot cut a Rust scalar in half. In the wire JSON, escape
        // supplementary characters before splitting; JSON.parse restores the same text.
        if data.chars().any(|c| c.len_utf16() > 1) {
            use std::fmt::Write;
            let mut safe = String::with_capacity(data.len());
            for ch in data.chars() {
                if ch.len_utf16() == 1 {
                    safe.push(ch)
                } else {
                    for part in ch.encode_utf16(&mut [0; 2]) {
                        write!(safe, "\\u{part:04x}").unwrap();
                    }
                }
                if safe.len() > LIMIT {
                    return Err("Общий документ слишком велик".into());
                }
            }
            data = safe;
        }
        if data.len() > LIMIT {
            return Err("Общий документ слишком велик".into());
        }
        let mut parts = Vec::new();
        let mut start = 0;
        let mut length = 0;
        for (i, _) in data.char_indices() {
            if length != 0 && length % PAGE == 0 {
                parts.push(data[start..i].to_owned());
                start = i;
            }
            length += 1;
        }
        parts.push(data[start..].to_owned());
        let id = crate::pairing::id(16)?;
        out["documentPage"] = json!({"id":id,"length":length});
        if self.available.len() >= 2 {
            self.available.pop_front();
        }
        self.version = Some((key, version));
        self.available.push_back(Document {
            id: Some(id),
            created: Instant::now(),
            key,
            length,
            data: parts,
        });
        Ok(())
    }
    pub(super) fn current_part(
        &mut self,
        w: &crate::Workspace,
        regions: bool,
        command: &Value,
    ) -> Result<String, String> {
        let current = stamp(w, regions, &self.names);
        self.available.retain(|page| page.key == current);
        self.part(command)
    }
    fn part(&mut self, command: &Value) -> Result<String, String> {
        let offset = command["pageOffset"]
            .as_u64()
            .filter(|n| *n < LIMIT as u64 && n.is_multiple_of(PAGE as u64))
            .ok_or(GONE)? as usize;
        let id = command["pageId"].as_str().ok_or(GONE)?;
        let item = self
            .available
            .iter_mut()
            .find(|v| v.id.as_deref() == Some(id) && v.created.elapsed() < Duration::from_secs(60))
            .ok_or(GONE)?;
        let part = offset / PAGE;
        let result = item.data.get(part).ok_or(GONE)?.clone();
        if part + 1 == item.data.len() {
            item.id = None;
            item.created = Instant::now();
        }
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_document_boundaries_and_bad_chunk_rejection() {
        let stop = AtomicBool::new(false);
        let mut value = json!({"documentPage":{"id":"page-1","length":PAGE+3}});
        let body = format!("{{\"settings\":{{\"title\":\"{}\"}}}}", "z".repeat(PAGE));
        let mut called = false;
        assert!(
            receive(&mut value, &stop, &mut |q| {
                called = true;
                assert_eq!(q["pageOffset"], 0);
                Ok(json!({"result":"too short"}))
            })
            .is_err()
        );
        assert!(called);
        assert!(value.get("document").is_none());
        let mut value = json!({"documentPage":{"id":"page-2","length":body.len()}});
        receive(&mut value, &stop, &mut |q| {
            let offset = q["pageOffset"].as_u64().unwrap() as usize;
            Ok(json!({"result":&body[offset..body.len().min(offset+PAGE)]}))
        })
        .unwrap();
        assert_eq!(
            value["document"]["settings"]["title"]
                .as_str()
                .unwrap()
                .len(),
            PAGE
        );
        let mut chunk = json!({"result":{"chunk":"part","offset":0,"total":10,"data":"a"}});
        let mut abandoned = false;
        assert!(
            receive(&mut chunk, &stop, &mut |q| {
                abandoned |= q["channel"] == "chunk-abandon";
                Ok(json!({"result":{"chunk":"wrong","offset":1,"total":10,"data":"b"}}))
            })
            .is_err()
        );
        assert!(abandoned);
    }
    #[test]
    fn unicode_chunks_and_cancellation() {
        let stop = AtomicBool::new(false);
        let mut value = json!({"result":{"chunk":"s","offset":0,"total":5,"data":"\"😀"}});
        receive(&mut value, &stop, &mut |q| {
            assert_eq!(q["args"][1], 3);
            Ok(json!({"result":{"chunk":"s","offset":3,"total":5,"data":"界\""}}))
        })
        .unwrap();
        assert_eq!(value["result"]["value"], "😀界");
        stop.store(true, Ordering::Release);
        let mut value = json!({"documentPage":{"id":"a","length":99}});
        assert!(receive(&mut value, &stop, &mut |_| panic!("cancelled transfer")).is_err());
    }
    #[test]
    fn unchanged_document_is_reused_and_previous_pages_are_revoked() {
        let mut w = crate::Workspace::default();
        let ctx = eframe::egui::Context::default();
        let mut cache = Published::default();
        w.add(crate::NOTE, &ctx);
        w.cards[0].note = "first".into();
        let mut first = json!({});
        cache.publish(&w, false, None, &mut first).unwrap();
        assert_eq!(
            first["document"]["settings"]["stickyNotes"][0]["text"],
            "first"
        );
        let mut unchanged = json!({});
        cache
            .publish(&w, false, first["documentVersion"].as_str(), &mut unchanged)
            .unwrap();
        assert_eq!(unchanged["documentVersion"], first["documentVersion"]);
        assert!(unchanged.get("document").is_none());
        w.cards[0].xy[1] += 34.;
        let mut moved = json!({});
        cache
            .publish(&w, false, first["documentVersion"].as_str(), &mut moved)
            .unwrap();
        assert_ne!(moved["documentVersion"], first["documentVersion"]);
        for _ in 0..32 {
            w.add(crate::NOTE, &ctx);
            w.cards.last_mut().unwrap().note = format!("{}😀", "界".repeat(16000));
        }
        let mut large = json!({});
        cache.publish(&w, false, None, &mut large).unwrap();
        let call = json!({"pageId":large["documentPage"]["id"],"pageOffset":0});
        assert_eq!(cache.part(&call).unwrap().encode_utf16().count(), PAGE);
        let pointer = cache.available[0].data[0].as_ptr();
        let last = json!({"pageId":large["documentPage"]["id"],"pageOffset":PAGE});
        assert!(!cache.part(&last).unwrap().is_empty());
        assert!(cache.part(&last).is_err());
        assert!(cache.part(&json!({"pageOffset":0})).is_err());
        assert_eq!(cache.available.len(), 1);
        let mut repeated = json!({});
        cache.publish(&w, false, None, &mut repeated).unwrap();
        assert_eq!(cache.available[0].data[0].as_ptr(), pointer);
        assert_eq!(repeated["documentVersion"], large["documentVersion"]);
        assert_ne!(repeated["documentPage"]["id"], large["documentPage"]["id"]);
        assert!(cache.part(&call).is_err());
        let again = json!({"pageId":repeated["documentPage"]["id"],"pageOffset":0});
        assert_eq!(cache.part(&again).unwrap().encode_utf16().count(), PAGE);
        cache.available[0].created -= Duration::from_secs(61);
        cache.expire();
        assert!(cache.available.is_empty());
        cache.publish(&w, false, None, &mut repeated).unwrap();
        cache
            .part(&json!({"pageId":repeated["documentPage"]["id"],"pageOffset":PAGE}))
            .unwrap();
        cache.available[0].created -= Duration::from_secs(13);
        cache.expire();
        assert!(cache.available.is_empty());
        cache.publish(&w, false, None, &mut repeated).unwrap();
        let active = json!({"pageId":repeated["documentPage"]["id"],"pageOffset":0});
        w.cards.remove(0);
        assert!(cache.current_part(&w, false, &active).is_err());
        cache.clear();
        assert!(cache.part(&active).is_err());
        assert!(cache.part(&again).is_err());
    }
}
