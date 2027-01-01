//! Streaming reader and single writer for the v2.2.2 browser audit files.
use crate::{
    material_text,
    profile::private::{self, FileState, state, writable},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, BufRead, BufReader, Error, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const ACTIVE: &str = "browser-audit.jsonl";
const ANCHOR: &str = "browser-audit-anchor.json";
const MAX_LINE: u64 = 512 * 1024;
const RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const INVALID: &str = "Invalid browser audit chain";

fn checksum(body: &mut Value) -> io::Result<String> {
    // All record and detail keys in v1 are ASCII. Its canonical JSON sorts keys recursively.
    body.sort_all_objects();
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(body)?)))
}

fn anchor(line: &Value) -> Value {
    json!({"hash":line["hash"],"previousHash":line["previousHash"],"sequence":line["sequence"]})
}

fn rotated(name: &str) -> bool {
    let Some((stamp, number)) = name
        .strip_prefix("browser-audit-")
        .and_then(|s| s.strip_suffix(".jsonl"))
        .and_then(|s| s.rsplit_once('-'))
    else {
        return false;
    };
    number.parse::<u64>().is_ok()
        && chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%dT%H-%M-%S-%3fZ").is_ok()
}

pub(super) struct Store {
    dir: PathBuf,
    sequence: u64,
    last: Option<String>,
    active: Option<FileState>,
    max_bytes: u64,
}

impl Store {
    pub(super) fn open(root: &Path) -> io::Result<Self> {
        let browser = root.join("browser");
        let dir = browser.join("audit");
        private::private_dir(&browser)?;
        private::private_dir(&dir)?;
        let mut store = Self {
            dir,
            sequence: 0,
            last: None,
            active: None,
            max_bytes: 100 * 1024 * 1024,
        };
        let saved = store.dir.join(ANCHOR);
        let start: Option<Value> = if saved.try_exists()? {
            Some(serde_json::from_str(&private::read_private(&saved, 4096)?)?)
        } else {
            None
        };
        for path in store.segments()? {
            store.read(&path, start.as_ref())?;
        }
        if start.is_some() && store.last.is_none() {
            return Err(Error::other(INVALID));
        }
        store.prune()?;
        Ok(store)
    }

    fn segments(&self) -> io::Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        let mut current = None;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let name = entry.file_name();
            if name == ACTIVE {
                current = Some(entry.path());
            } else if name.to_str().is_some_and(rotated) {
                files.push(entry.path());
            }
        }
        files.sort();
        files.extend(current);
        Ok(files)
    }

    fn read(&mut self, path: &Path, start: Option<&Value>) -> io::Result<()> {
        let active = path.file_name().is_some_and(|f| f == ACTIVE);
        let file = material_text::regular(path).map_err(Error::other)?;
        let mut size = state(&file)?;
        let mut reader = BufReader::new(file);
        let mut line = Vec::new();
        let mut offset = 0;
        loop {
            line.clear();
            let bytes = reader
                .by_ref()
                .take(MAX_LINE + 1)
                .read_until(b'\n', &mut line)? as u64;
            if bytes == 0 {
                break;
            }
            if bytes > MAX_LINE {
                return Err(Error::other(INVALID));
            }
            let whole = line.last() == Some(&b'\n');
            let mut row: Value = match serde_json::from_slice(&line) {
                Ok(v) => v,
                Err(e) if active && !whole && e.is_eof() => {
                    let file = writable(path, Some(&size))?;
                    file.set_len(offset)?;
                    file.sync_all()?;
                    drop(file);
                    size = state(reader.get_ref())?;
                    break;
                }
                Err(e) => return Err(e.into()),
            };
            let seq = row["sequence"]
                .as_u64()
                .ok_or_else(|| Error::other(INVALID))?;
            let follows = match &self.last {
                Some(previous) => {
                    row["previousHash"] == *previous && seq.checked_sub(1) == Some(self.sequence)
                }
                None => start.map_or(row["previousHash"].is_null() && seq == 1, |s| {
                    *s == anchor(&row)
                }),
            };
            let hash = row
                .as_object_mut()
                .and_then(|v| v.remove("hash"))
                .ok_or_else(|| Error::other(INVALID))?;
            if !follows || row["version"] != 1 || hash != checksum(&mut row)? {
                return Err(Error::other(INVALID));
            }
            self.sequence = seq;
            self.last = hash.as_str().map(String::from);
            offset += bytes;
            if !whole {
                if !active {
                    return Err(Error::other(INVALID));
                }
                let mut file = writable(path, Some(&size))?;
                file.write_all(b"\n")?;
                file.sync_all()?;
                drop(file);
                size = state(reader.get_ref())?;
                break;
            }
        }
        if active {
            self.active = Some(size);
        } else if offset == 0 {
            return Err(Error::other(INVALID));
        }
        Ok(())
    }

    fn prune(&self) -> io::Result<()> {
        let paths = self.segments()?;
        if paths.len() < 2 {
            return Ok(());
        }
        let mut total = 0u64;
        let mut keep = paths.len() - 1;
        for (i, p) in paths.iter().enumerate().rev() {
            let m = fs::symlink_metadata(p)?;
            if !m.is_file() {
                return Err(Error::other(INVALID));
            }
            total = total.saturating_add(m.len());
            if total > 5 * self.max_bytes || m.modified()?.elapsed().unwrap_or_default() > RETENTION
            {
                break;
            }
            keep = i;
        }
        if keep == 0 {
            return Ok(());
        }
        let file = material_text::regular(&paths[keep]).map_err(Error::other)?;
        let mut line = Vec::new();
        BufReader::new(file)
            .take(MAX_LINE)
            .read_until(b'\n', &mut line)?;
        if line.is_empty() {
            return Ok(());
        }
        let first = serde_json::from_slice(&line)?;
        private::save_private(&self.dir.join(ANCHOR), &anchor(&first).to_string(), true)?;
        for path in &paths[..keep] {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    pub(super) fn append(&mut self, mut row: Value) -> io::Result<()> {
        let seq = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| Error::other(INVALID))?;
        row["version"] = json!(1);
        row["sequence"] = json!(seq);
        row["previousHash"] = json!(self.last);
        let hash = checksum(&mut row)?;
        row["hash"] = json!(hash);
        let mut line = serde_json::to_vec(&row)?;
        line.push(b'\n');
        if line.len() as u64 > MAX_LINE {
            return Err(Error::other(INVALID));
        }
        let path = self.dir.join(ACTIVE);
        private::private_dir(self.dir.parent().unwrap())?;
        private::private_dir(&self.dir)?;
        let mut file = writable(&path, self.active.as_ref())?;
        let mut size = file.metadata()?.len();
        let rotate = size > 0 && size + line.len() as u64 > self.max_bytes;
        if rotate {
            drop(file);
            let date = chrono::Utc::now().format("%Y-%m-%dT%H-%M-%S-%3fZ");
            let dest = self
                .dir
                .join(format!("browser-audit-{date}-{}.jsonl", self.sequence));
            if dest.try_exists()? {
                return Err(Error::other(INVALID));
            }
            fs::rename(&path, dest)?;
            self.active = None;
            file = writable(&path, None)?;
            size = 0;
        }
        if let Err(e) = file.write_all(&line).and_then(|_| file.sync_all()) {
            let _ = file.set_len(size);
            let _ = file.sync_all();
            return Err(e);
        }
        drop(file);
        // NTFS can commit the last-write timestamp when the write handle closes.
        self.active = Some(state(
            &material_text::regular(&path).map_err(Error::other)?,
        )?);
        self.sequence = seq;
        self.last = Some(hash);
        if rotate {
            self.prune()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs::OpenOptions, time::SystemTime};
    fn event() -> Value {
        json!({"operation":"browser_new_tab","phase":"attempt","details":{"revision":1,"targetHash":null}})
    }
    #[test]
    fn append_resume_and_repair_incomplete_last_write() {
        let root = tempfile::tempdir().unwrap();
        let mut s = Store::open(root.path()).unwrap();
        s.append(event()).unwrap();
        let path = s.dir.join(ACTIVE);
        let row = fs::read(&path).unwrap();
        fs::write(&path, &row[..row.len() - 1]).unwrap();
        let mut resumed = Store::open(root.path()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), row);
        resumed.append(event()).unwrap();
        let good = fs::read(&path).unwrap();
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(br#"{"partial""#)
            .unwrap();
        let mut resumed = Store::open(root.path()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), good);
        assert_eq!(resumed.sequence, 2);
        resumed.append(event()).unwrap();
        let body = fs::read_to_string(&path).unwrap();
        let rows = body
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(rows[2]["previousHash"], rows[1]["hash"]);
        assert_eq!(rows[2]["sequence"], 3);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
    #[test]
    fn invalid_or_replaced_file_stops_further_writes() {
        let root = tempfile::tempdir().unwrap();
        let mut s = Store::open(root.path()).unwrap();
        s.append(event()).unwrap();
        let path = s.dir.join(ACTIVE);
        let changed = fs::read_to_string(&path)
            .unwrap()
            .replace("browser_new_tab", "browser_close_tab");
        fs::write(&path, &changed).unwrap();
        assert!(s.append(event()).is_err());
        assert!(Store::open(root.path()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), changed);
        for invalid in ["[]\n", "null\n", "{\"sequence\":1}\n", "not-json\n"] {
            fs::write(&path, invalid).unwrap();
            assert!(Store::open(root.path()).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
        }
    }
    #[test]
    fn quota_and_age_keep_the_first_remaining_record_anchored() {
        let root = tempfile::tempdir().unwrap();
        let mut s = Store::open(root.path()).unwrap();
        s.max_bytes = 280;
        for _ in 0..9 {
            s.append(event()).unwrap();
        }
        let paths = s.segments().unwrap();
        assert!(paths.len() >= 2 && paths.len() <= 5, "{paths:?}");
        assert_eq!(Store::open(root.path()).unwrap().sequence, 9);
        for p in &paths[..paths.len() - 1] {
            OpenOptions::new()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(SystemTime::now() - RETENTION - Duration::from_secs(60))
                .unwrap();
        }
        let mut open = Store::open(root.path()).unwrap();
        assert_eq!(open.segments().unwrap().len(), 1);
        open.append(event()).unwrap();
        assert_eq!(Store::open(root.path()).unwrap().sequence, 10);
        fs::remove_file(open.dir.join(ANCHOR)).unwrap();
        assert!(Store::open(root.path()).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn no_shared_or_redirected_audit_file() {
        let root = tempfile::tempdir().unwrap();
        let mut s = Store::open(root.path()).unwrap();
        let path = s.dir.join(ACTIVE);
        s.append(event()).unwrap();
        let second = root.path().join("other");
        fs::hard_link(&path, &second).unwrap();
        let before = fs::read(&second).unwrap();
        assert!(s.append(event()).is_err());
        assert!(Store::open(root.path()).is_err());
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&second, &path).unwrap();
        assert!(Store::open(root.path()).is_err());
        assert_eq!(fs::read(second).unwrap(), before);
    }
}
