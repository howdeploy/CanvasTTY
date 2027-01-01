//! First-run import of CanvasTTY v2.2.2 MaterialService state. Never mutate the Electron store.
use super::*;
use crate::{
    files::{safe_name, shared::verified},
    workspace::{Card, FILES, PROFILE_LIMIT, Workspace},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, ErrorKind},
    path::Component,
};
use tempfile::{NamedTempFile, TempPath};

const INDEX_LIMIT: usize = 16 * 1024 * 1024;
const MAX_REMARKS: usize = 2_000;
const MAX_CAPTURE: u64 = 32 * 1024 * 1024;

fn invalid() -> io::Error {
    io::Error::from(ErrorKind::InvalidData)
}

fn original_id(s: &str) -> bool {
    s.len() == 36
        && s.bytes()
            .all(|b| b == b'-' || b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn sha256(s: &str) -> Option<[u8; 32]> {
    let mut bytes = [0; 32];
    if s.len() != 64 || s.bytes().any(|b| b.is_ascii_uppercase()) {
        return None;
    }
    hex::decode_to_slice(s, &mut bytes).ok()?;
    Some(bytes)
}

// Deterministic but distinct per owner. Closing one card must not remove another's data.
fn id(owner: &str, part: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"CanvasTTY/material/v1/");
    hash.update(owner.as_bytes());
    hash.update(part.as_bytes());
    hex::encode(&hash.finalize()[..16])
}

fn directory(path: &Path) -> io::Result<PathBuf> {
    if !local(path) {
        return Err(invalid());
    }
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || link(&m) {
        return Err(invalid());
    }
    path.canonicalize()
        .and_then(|p| if local(&p) { Ok(p) } else { Err(invalid()) })
}

fn link(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    m.is_symlink()
}

// Preserve the reference (including a missing file with an unsaved draft), never open it here.
fn source(path: &Path, old: &Path, profile: &Path) -> Option<PathBuf> {
    if !local(path) || path.as_os_str().len() > 4096 || path.file_name().is_none() {
        return None;
    }
    let mut current = PathBuf::new();
    let mut missing = false;
    for part in path.components() {
        current.push(part);
        let name = match part {
            Component::Normal(name) => name.to_str()?,
            Component::RootDir | Component::Prefix(_) => continue,
            _ => return None,
        };
        if !safe_name(name) && !(cfg!(target_os = "macos") && current == Path::new("/private"))
            || name.contains([':', '\\'])
            || matches!(current.to_str(), Some("/proc" | "/sys" | "/dev"))
        {
            return None;
        }
        #[cfg(windows)]
        if name.ends_with([' ', '.']) || reserved_device(name) {
            return None;
        }
        if !missing {
            match fs::symlink_metadata(&current) {
                Ok(m) if link(&m) => return None,
                Ok(m) if current == path && !m.is_file() => return None,
                Ok(m) if current != path && !m.is_dir() => return None,
                Ok(_) => (),
                Err(e) if e.kind() == ErrorKind::NotFound => missing = true,
                Err(_) => return None,
            }
        }
    }
    let path = if missing {
        path.into()
    } else {
        current.canonicalize().ok()?
    };
    if !local(&path) || path.starts_with(old) || path.starts_with(profile) {
        return None;
    }
    Some(path)
}

#[cfg(windows)]
fn reserved_device(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.len() == 4
        && stem.as_bytes()[3].is_ascii_digit()
}

struct Store {
    root: PathBuf,
    dest: PathBuf,
    // Count reads even if the original index repeats the same corrupt blob many times.
    read_left: u64,
    free: u64,
    pending: Vec<(TempPath, PathBuf)>,
    skipped: usize,
}

impl Store {
    fn new(root: PathBuf, profile: &Path) -> io::Result<Self> {
        let dest =
            directory(&version_dir(&profile.join("workspace-v2.json")).map_err(|_| invalid())?)?;
        if dest != profile.join("materials") {
            return Err(invalid());
        }
        let mut free = MAX_STORAGE;
        for (i, entry) in fs::read_dir(&dest)?.enumerate() {
            if i >= 16384 {
                return Err(invalid());
            }
            let entry = entry?;
            if entry.file_type()?.is_file() {
                free = free.saturating_sub(entry.metadata()?.len());
            }
        }
        Ok(Self {
            root,
            dest,
            read_left: MAX_STORAGE,
            free,
            pending: vec![],
            skipped: 0,
        })
    }

    fn original(&mut self, name: &str, limit: u64) -> io::Result<File> {
        let (_, file) = verified(&self.root, name).map_err(|_| invalid())?;
        let size = file.metadata()?.len();
        if size > limit || size > self.read_left {
            return Err(invalid());
        }
        self.read_left -= size;
        Ok(file)
    }

    fn stage(&mut self, name: &str, bytes: impl Read, size: u64, hash: [u8; 32]) -> io::Result<()> {
        let target = self.dest.join(name);
        if present(&target)? {
            let (_, file) = verified(&self.dest, name).map_err(|_| invalid())?;
            if file.metadata()?.len() != size || storage::digest(file).ok() != Some(hash) {
                return Err(invalid());
            }
            return Ok(());
        }
        if size > self.free {
            return Err(invalid());
        }
        let mut tmp = NamedTempFile::new_in(&self.dest)?;
        if io::copy(&mut bytes.take(size + 1), &mut tmp)? != size
            || storage::digest(tmp.reopen()?).ok() != Some(hash)
        {
            return Err(invalid());
        }
        tmp.as_file().sync_all()?;
        self.free -= size;
        // Close staged file descriptors, even with 256 cards and 20 versions per card.
        self.pending.push((tmp.into_temp_path(), target));
        Ok(())
    }

    fn publish(self) -> io::Result<()> {
        // A crash during publication can leave verified, unreferenced files. A retry reuses those
        // files and never replaces either a live draft or a file with different contents.
        for (path, target) in self.pending {
            path.persist_noclobber(target).map_err(|e| e.error)?;
        }
        Ok(())
    }

    fn draft(&mut self, owner: &str, material: &mut Material) -> io::Result<()> {
        let name = format!("drafts/{owner}.json");
        let dir = self.root.join("drafts");
        if !present(&dir)? {
            return Ok(());
        }
        if directory(&dir)? != dir {
            return Err(invalid());
        }
        if !present(&self.root.join(&name))? {
            return Ok(());
        }
        let f = self.original(&name, storage::DRAFT_LIMIT as u64)?;
        let bytes = material_text::read(f, storage::DRAFT_LIMIT).map_err(|_| invalid())?;
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Edit {
            base_hash: String,
            text: String,
            updated_at: f64,
        }
        let edit: Edit = serde_json::from_slice(&bytes)?;
        if edit.text.contains('\0') || !edit.updated_at.is_finite() {
            return Err(invalid());
        }
        let draft = storage::Draft {
            path: material.path.clone(),
            base: sha256(&edit.base_hash).ok_or_else(invalid)?,
            body: edit.text,
        };
        let bytes = serde_json::to_vec(&draft)?;
        if bytes.len() > storage::DRAFT_LIMIT {
            return Err(invalid());
        }
        let key = id(owner, "draft");
        self.stage(
            &storage::draft_name(&key),
            &bytes[..],
            bytes.len() as u64,
            Sha256::digest(&bytes).into(),
        )?;
        material.draft_id = Some(key);
        Ok(())
    }
}

fn count(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| (1..=1_000_000_000).contains(n))
}

fn identity(v: &Value) -> Option<[u64; 2]> {
    fn number(n: &Value) -> Option<u64> {
        if let Some(s) = n.as_str() {
            return (s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse().ok())
                .flatten();
        }
        n.as_u64().filter(|n| *n < (1 << 53))
    }
    Some([number(&v["dev"])?, number(&v["ino"])?])
}

fn valid_mime(v: &Value) -> bool {
    v.as_str()
        .and_then(|s| s.split_once('/'))
        .is_some_and(|(a, b)| {
            !a.is_empty()
                && a.bytes().all(|c| c.is_ascii_alphabetic())
                && !b.is_empty()
                && b.bytes().all(|c| {
                    c.is_ascii_alphabetic() || c.is_ascii_digit() || matches!(c, b'.' | b'+' | b'-')
                })
        })
}

fn version(owner: &str, v: &Value) -> Option<Version> {
    let key = v["id"].as_str().filter(|s| original_id(s))?;
    let automatic = match v["reason"].as_str()? {
        "pinned" | "capture" => false,
        "edit" | "remark" => true,
        _ => return None,
    };
    if !valid_mime(&v["mimeType"]) {
        return None;
    }
    Some(Version {
        id: id(owner, key),
        referenced: false,
        size: v["byteSize"].as_u64().filter(|n| *n <= MAX_VERSION)?,
        at: (v["createdAt"].as_f64()? / 1000.) as i64,
        automatic,
        number: Some(count(&v["number"])?),
        hash: Some(sha256(v["sha256"].as_str()?)?),
    })
}

fn remark(
    v: &Value,
    versions: &HashMap<&str, usize>,
    history: &HashMap<&str, &Value>,
) -> Option<Remark> {
    let target = &v["target"];
    let body = v["text"].as_str()?;
    if body.is_empty()
        || body.encode_utf16().count() > 2_000
        || body
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        return None;
    }
    let (sent, done) = match v["status"].as_str()? {
        "open" | "reopened" => (false, false),
        "reported" | "sent" => (true, false),
        "accepted" => (false, true),
        _ => return None,
    };
    let mut r = Remark {
        extra: Some(Box::new(annotations::Detail::from_row(v, history))),
        guest: None,
        body: body.to_owned(),
        done,
        sent,
        version: Some(*versions.get(target["versionId"].as_str()?)?),
        point: None,
        lines: None,
        extent: None,
    };
    annotations::Anchor::parse(&target["anchor"])?.restore(&mut r);
    let reference = &v["reference"];
    if let Some(owner) = reference["materialId"].as_str().filter(|s| original_id(s))
        && let Some(version) = reference["versionId"].as_str().filter(|s| original_id(s))
        && let Some(anchor) = annotations::Anchor::parse(&reference["anchor"])
    {
        // Forward references resolve only after the target blob has passed integrity checks.
        r.details().reference = Some(annotations::Reference {
            version: id(owner, version),
            number: 0,
            name: String::new(),
            anchor,
        });
    }
    Some(r)
}

impl Store {
    fn blob(&mut self, v: &Version, capture: Option<&str>) -> io::Result<()> {
        let hash = v.hash.ok_or_else(invalid)?;
        let file = self.original(&format!("versions/{}", hex::encode(hash)), v.size)?;
        if file.metadata()?.len() != v.size {
            return Err(invalid());
        }
        if let Some(name) = capture {
            let bytes = image_bytes(file, MAX_CAPTURE as usize).map_err(|_| invalid())?;
            if image::guess_format(&bytes).ok() != Some(image::ImageFormat::Png) {
                return Err(invalid());
            }
            self.stage(name, &bytes[..], v.size, hash)?;
            self.stage(&v.id, &bytes[..], v.size, hash)
        } else {
            self.stage(&v.id, file, v.size, hash)
        }
    }

    fn card(
        &mut self,
        w: &mut Workspace,
        data: &Value,
        notes: &[&Value],
        history: &HashMap<&str, &Value>,
    ) -> Option<()> {
        let owner = data["id"].as_str().filter(|s| original_id(s))?;
        if !matches!(
            data["kind"].as_str()?,
            "text" | "file" | "image" | "audio" | "video" | "pdf"
        ) || !valid_mime(&data["mimeType"])
            || !data["createdAt"].is_number()
        {
            return None;
        }
        let name = data["name"].as_str()?.trim();
        if name.is_empty()
            || name.encode_utf16().count() > 255
            || name.chars().any(char::is_control)
        {
            return None;
        }
        let xy = ["x", "y"].map(|k| {
            data["position"][k]
                .as_f64()
                .map(|x| x.clamp(-1e7, 1e7) as f32)
        });
        let size = |k: &str, min, max| {
            data["size"][k]
                .as_f64()
                .filter(|v| *v > 0.)
                .map(|v| v.clamp(min, max) as f32)
        };
        let xy = [xy[0]?, xy[1]?];
        let wh = [size("width", 220., 2400.)?, size("height", 150., 1800.)?];
        let entries = data["versions"]
            .as_array()
            .filter(|v| v.len() <= MAX_VERSIONS)?;
        let capture = match data.get("path")? {
            Value::String(_) => None,
            Value::Null
                if data["kind"] == "image"
                    && data["mimeType"] == "image/png"
                    && entries.len() == 1
                    && entries[0]["reason"] == "capture"
                    && entries[0]["mimeType"] == "image/png" =>
            {
                Some(format!("clip-{}.png", id(owner, "capture")))
            }
            _ => return None,
        };
        let path = if let Some(name) = &capture {
            self.dest.join(name)
        } else {
            source(
                Path::new(data["path"].as_str()?),
                self.root.parent()?,
                self.dest.parent()?,
            )?
        };
        if w.cards
            .iter()
            .any(|c| c.material.as_ref().is_some_and(|m| m.path == path))
        {
            return Some(());
        }
        if w.card_count() >= crate::workspace::MAX_CARDS
            || w.cards.iter().filter(|c| c.material.is_some()).count() >= MAX_FILES
        {
            return None;
        }
        let mut material = Material::new(path);
        material.capture = capture.is_some();
        material.rt = restored_runtime();
        if !material.capture {
            material.source_id = identity(&data["identity"]);
        }
        let mut sorted = entries.iter().collect::<Vec<_>>();
        sorted.sort_by_key(|v| v["number"].as_u64());
        let mut versions = HashMap::new();
        for entry in sorted {
            let Some(v) = version(owner, entry) else {
                self.skipped += 1;
                continue;
            };
            let key = entry["id"].as_str()?;
            if versions.contains_key(key)
                || material
                    .versions
                    .iter()
                    .any(|other| other.number == v.number)
                || self.blob(&v, capture.as_deref()).is_err()
            {
                self.skipped += 1;
                continue;
            }
            versions.insert(key, material.versions.len());
            material.versions.push(v);
        }
        if material.capture && versions.is_empty() {
            return None;
        }
        for note in notes {
            if let Some(r) = remark(note, &versions, history) {
                material.remarks.push(r);
            } else {
                self.skipped += 1;
            }
        }
        material.remarks.sort_by_key(|r| r.number(0));
        if !material.capture
            && kind(&material.path) == Kind::Text
            && self.draft(owner, &mut material).is_err()
        {
            self.skipped += 1;
        }
        if !material.valid() {
            return None;
        }
        let id = w.allocate_id()?;
        w.cards.push(Card {
            id,
            kind: FILES,
            dir: material.path.parent()?.into(),
            name: name.to_owned(),
            xy,
            wh,
            material: Some(Box::new(material)),
            target: None,
            preparing: None,
            options: Default::default(),
            title_customized: false,
            note: String::new(),
            note_checked: false,
            master_detail: false,
            session: None,
            motion: None,
            files: Default::default(),
            browser: Default::default(),
            urls: vec![],
            active_tab: None,
            plugin_owner: None,
            thread: None,
            restart: Default::default(),
            explicit_resume: false,
            error: String::new(),
        });
        Some(())
    }
}

#[derive(Deserialize)]
struct State {
    version: u32,
    materials: Vec<Value>,
    #[serde(default)]
    remarks: Vec<Value>,
    #[serde(default)]
    handoffs: Vec<Value>,
}

fn present(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if link(&m) => Err(invalid()),
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn import(w: &mut Workspace, dir: &Path, profile: &Path) -> io::Result<usize> {
    if w.prefs["persistMaterials"] == false {
        return Ok(0);
    }
    if !local(dir) || !local(profile) {
        return Err(invalid());
    }
    if !present(dir)? {
        return Ok(0);
    }
    let old = directory(dir)?;
    let root = old.join("materials");
    if !present(&root)? {
        return Ok(0);
    }
    if directory(&root)? != root {
        return Err(invalid());
    }
    if !present(&root.join("state.json"))? {
        return Ok(0);
    }
    let (_, state) = verified(&root, "state.json").map_err(|_| invalid())?;
    let bytes = material_text::read(state, INDEX_LIMIT).map_err(|_| invalid())?;
    let state: State = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if state.version != 1
        || state.materials.len() > MAX_FILES
        || state.remarks.len() > MAX_REMARKS
        || state.handoffs.len() > 200
    {
        return Err(invalid());
    }
    if state.materials.is_empty() {
        return Ok(0);
    }
    let profile = directory(profile)?;
    if profile.starts_with(&old) || old.starts_with(&profile) {
        return Err(invalid());
    }
    let mut store = Store::new(root, &profile)?;
    let start = w.cards.len();
    let history = state
        .handoffs
        .iter()
        .filter_map(|h| {
            let key = h["id"].as_str().filter(|s| original_id(s))?;
            Some((key, h))
        })
        .collect();
    let mut notes: HashMap<&str, Vec<&Value>> = HashMap::new();
    let mut seen = HashSet::new();
    for r in &state.remarks {
        if let Some(owner) = r["target"]["materialId"].as_str()
            && let Some(key) = r["id"].as_str().filter(|s| original_id(s))
            && seen.insert(key)
        {
            notes.entry(owner).or_default().push(r);
        } else {
            store.skipped += 1;
        }
    }
    seen.clear();
    for data in &state.materials {
        let key = data["id"].as_str().unwrap_or_default();
        if !seen.insert(key) {
            store.skipped += 1;
            continue;
        }
        let before = (store.pending.len(), store.free, store.skipped);
        let remarks = notes.remove(key).unwrap_or_default();
        if store.card(w, data, &remarks, &history).is_none() {
            store.pending.truncate(before.0);
            store.free = before.1;
            // None of this card's remarks survived, including those parsed before failure.
            store.skipped = before.2 + 1 + remarks.len();
        }
    }
    annotations::refresh_references(&mut w.cards[start..]);
    if serde_json::to_vec(&w)?.len() as u64 > PROFILE_LIMIT {
        return Err(invalid());
    }
    let skipped = store.skipped + notes.values().map(Vec::len).sum::<usize>();
    store.publish()?;
    Ok(skipped)
}

pub(crate) fn inherit(w: &mut Workspace, dir: &Path, profile: &Path) -> io::Result<()> {
    let before = (w.cards.len(), w.last_id);
    let en = w.prefs["locale"] == "en";
    match import(w, dir, profile) {
        Ok(0) => Ok(()),
        Ok(count) => Err(io::Error::new(
            ErrorKind::InvalidData,
            if en {
                format!("Some material records were skipped ({count}).")
            } else {
                format!("Пропущено записей о материалах — {count}.")
            },
        )),
        Err(e) => {
            w.cards.truncate(before.0);
            w.last_id = before.1;
            Err(io::Error::new(
                e.kind(),
                if en {
                    "Could not import materials. The originals were left intact."
                } else {
                    "Не удалось перенести материалы. Исходные данные сохранены."
                },
            ))
        }
    }
}

#[cfg(test)]
#[path = "material_import_tests.rs"]
mod tests;
