//! CanvasTTY 2.2.2 DuoFileTransferService. One paced stream per drop, never submit input.
use super::*;
use crate::{material::drop_text, pairing};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
};

const FILE: u64 = 32 * 1024 * 1024;
const SESSION: u64 = 4 * FILE;
const CHUNK: usize = 30_000;
const DENIED: &str = "Duo file access was revoked";
const INVALID: &str = "Invalid Duo file transfer";
const LIMIT: &str = "Duo upload limit reached";
const IO: &str = "Duo file could not be read or written";
const MISMATCH: &str = "Duo file checksum or offset mismatch";
type Result<T> = std::result::Result<T, &'static str>;

fn digest(file: &mut fs::File, len: u64) -> Result<String> {
    file.rewind().map_err(|_| IO)?;
    let mut hash = Sha256::new();
    if std::io::copy(&mut file.take(len + 1), &mut hash).map_err(|_| IO)? != len {
        return Err(MISMATCH);
    }
    file.rewind().map_err(|_| IO)?;
    Ok(hex::encode(hash.finalize()))
}
fn target_name(raw: &str) -> Result<String> {
    let name = raw.trim().trim_end_matches(['.', ' ']);
    if name.is_empty()
        || raw.encode_utf16().count() > 180
        || raw.contains(['/', '\\'])
        || raw.chars().any(char::is_control)
    {
        return Err(INVALID);
    }
    Ok(format!(
        "file-{}",
        name.replace(['<', '>', ':', '"', '|', '?', '*'], "_")
    ))
}

struct Pending {
    file: fs::File,
    dir: tempfile::TempDir,
    name: String,
    size: u64,
    hash: String,
    offset: u64,
    reservation: Reservation,
}

struct Reservation {
    budget: Arc<AtomicU64>,
    size: u64,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.budget.fetch_sub(self.size, Ordering::AcqRel);
    }
}

#[derive(Default)]
struct Inbox {
    root: PathBuf,
    budget: Arc<AtomicU64>,
    active: HashMap<String, Pending>,
}
impl Inbox {
    fn receive(&mut self, args: &Value, valid: impl Fn() -> bool) -> Result<Value> {
        if !valid() {
            return Err(DENIED);
        }
        let args = args
            .as_array()
            .filter(|a| (2..=3).contains(&a.len()))
            .ok_or(INVALID)?;
        let action = args[0].as_str().ok_or(INVALID)?;
        if action == "begin" {
            let data = &args[1];
            let name = target_name(data["name"].as_str().ok_or(INVALID)?)?;
            let size = data["size"]
                .as_u64()
                .filter(|&size| size <= FILE)
                .ok_or(LIMIT)?;
            let hash = data["hash"]
                .as_str()
                .filter(|s| pairing::valid(s, 32))
                .ok_or(INVALID)?
                .to_string();
            if self.active.len() >= 4 {
                return Err(LIMIT);
            }
            self.budget
                .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                    (n + size <= SESSION).then_some(n + size)
                })
                .map_err(|_| LIMIT)?;
            let reservation = Reservation {
                budget: self.budget.clone(),
                size,
            };
            let id = pairing::id(16)?;
            fs::create_dir_all(&self.root).map_err(|_| IO)?;
            if self.root.is_symlink() {
                return Err(IO);
            }
            let mut builder = tempfile::Builder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                builder.permissions(fs::Permissions::from_mode(0o700));
            }
            let dir = builder
                .prefix("import-")
                .tempdir_in(&self.root)
                .map_err(|_| IO)?;
            let mut options = fs::OpenOptions::new();
            options.create_new(true).read(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let file = options
                .open(dir.path().join("upload.part"))
                .map_err(|_| IO)?;
            if !valid() {
                return Err(DENIED);
            }
            self.active.insert(
                id.clone(),
                Pending {
                    file,
                    dir,
                    name,
                    size,
                    hash,
                    offset: 0,
                    reservation,
                },
            );
            return Ok(json!({"id":id}));
        }
        let id = args[1].as_str().ok_or(INVALID)?;
        let item = self.active.get_mut(id).ok_or(INVALID)?;
        match action {
            "cancel" => {
                self.active.remove(id);
                Ok(Value::Null)
            }
            "chunk" => {
                let part = args.get(2).ok_or(INVALID)?;
                if part["offset"].as_u64() != Some(item.offset) {
                    return Err(MISMATCH);
                }
                let encoded = part["data"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= CHUNK * 4 / 3)
                    .ok_or(INVALID)?;
                let data = STANDARD.decode(encoded).map_err(|_| INVALID)?;
                if data.is_empty() || item.offset + data.len() as u64 > item.size {
                    return Err(INVALID);
                }
                if item.file.write_all(&data).is_err() || !valid() {
                    self.active.remove(id);
                    return Err(IO);
                }
                item.offset += data.len() as u64;
                Ok(json!({"offset":item.offset}))
            }
            "commit" if item.offset == item.size => {
                let mut entry = self.active.remove(id).ok_or(INVALID)?;
                if digest(&mut entry.file, entry.size)? != entry.hash {
                    return Err(MISMATCH);
                }
                let destination = entry.dir.path().join(&entry.name);
                let text =
                    drop_text(std::slice::from_ref(&destination), cfg!(windows)).ok_or(IO)?;
                if !valid() {
                    return Err(DENIED);
                }
                drop(entry.file);
                fs::rename(entry.dir.path().join("upload.part"), &destination).map_err(|_| IO)?;
                if !valid() {
                    return Err(DENIED);
                }
                // Completed files survive disconnect. Their bytes still count toward this session.
                let _ = entry.dir.keep();
                entry.reservation.size = 0;
                Ok(json!({"text":text,"hash":entry.hash,"bytes":entry.size}))
            }
            _ => Err(INVALID),
        }
    }
}

type Request = (lan::Request, Value);
struct Worker {
    send: mpsc::SyncSender<Request>,
    stop: Arc<AtomicBool>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct Host {
    worker: Option<Worker>,
    budget: Arc<AtomicU64>,
    #[cfg(test)]
    pub root: Option<PathBuf>,
}
impl Host {
    pub fn revoke(&mut self) {
        self.worker = None;
    }
    pub fn receive(&mut self, req: lan::Request, base: Value, until: Instant) {
        if self.worker.is_none() {
            #[cfg(test)]
            let root = self.root.clone();
            #[cfg(not(test))]
            let root = crate::profile::data().map(|dir| dir.join("Duo Imports"));
            let Some(root) = root else {
                let _ = req.reply.try_send(Err(IO.into()));
                return;
            };
            let (send, receive) = mpsc::sync_channel::<Request>(4);
            let stop = Arc::new(AtomicBool::new(false));
            self.worker = Some(Worker {
                send,
                stop: stop.clone(),
            });
            let mut inbox = Inbox {
                root,
                budget: self.budget.clone(),
                ..Default::default()
            };
            std::thread::spawn(move || {
                for (request, mut snapshot) in receive {
                    let valid = || {
                        !stop.load(Ordering::Acquire) && Instant::now() < until.min(request.until)
                    };
                    let result = inbox.receive(&request.command["args"], valid).map(|data| {
                        snapshot["result"] = json!({"value":data});
                        snapshot
                    });
                    let _ = request.reply.try_send(result.map_err(str::to_owned));
                }
            });
        }
        if let Err(e) = self.worker.as_ref().unwrap().send.try_send((req, base)) {
            let (req, _) = match e {
                mpsc::TrySendError::Full(v) | mpsc::TrySendError::Disconnected(v) => v,
            };
            let _ = req.reply.try_send(Err(LIMIT.into()));
        }
    }
}

impl Duo {
    pub(super) fn can_receive_files(&self, w: &Workspace) -> bool {
        self.host
            && self.connected
            && !self.share.terminals_only
            && self.can_edit()
            && self.share.selected.iter().any(|r| {
                r.input
                    && w.cards
                        .iter()
                        .any(|c| r.matches(c) && c.session.as_ref().is_some_and(|s| !s.closed()))
            })
    }
}

#[path = "send_files.rs"]
mod outgoing;
pub(super) use outgoing::Guest;
#[cfg(test)]
mod tests {
    use super::*;

    fn begin(name: &str, data: &[u8]) -> Value {
        json!(["begin",{"name":name,"size":data.len(),"hash":hex::encode(Sha256::digest(data))}])
    }
    fn chunk(id: &Value, offset: usize, data: &[u8]) -> Value {
        json!(["chunk",id,{"offset":offset,"data":STANDARD.encode(data)}])
    }
    #[test]
    fn committed_transfers_survive_disconnect_and_partial_uploads_do_not() {
        let dir = tempfile::tempdir().unwrap();
        let mut inbox = Inbox {
            root: dir.path().to_owned(),
            ..Default::default()
        };
        let payload = b"file contents";
        let id = inbox
            .receive(&begin("NUL: 'x' 你好.md. ", payload), || true)
            .unwrap()["id"]
            .clone();
        assert!(inbox.receive(&chunk(&id, 1, payload), || true).is_err());
        assert!(inbox.receive(&chunk(&id, 0, &[]), || true).is_err());
        let first = inbox
            .receive(&chunk(&id, 0, &payload[..4]), || true)
            .unwrap();
        assert_eq!(first["offset"], 4);
        assert!(inbox.receive(&chunk(&id, 0, payload), || true).is_err());
        assert!(inbox.receive(&json!(["commit", id]), || true).is_err());
        inbox
            .receive(&chunk(&id, 4, &payload[4..]), || true)
            .unwrap();
        let result = inbox.receive(&json!(["commit", id]), || true).unwrap();
        assert_eq!(result["bytes"], payload.len());
        assert_eq!(result["hash"], hex::encode(Sha256::digest(payload)));
        let location = fs::read_dir(dir.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
            .join("file-NUL_ 'x' 你好.md");
        assert_eq!(
            result["text"],
            drop_text(std::slice::from_ref(&location), cfg!(windows)).unwrap()
        );
        assert!(inbox.receive(&json!(["commit", id]), || true).is_err());
        inbox.receive(&begin("second", payload), || true).unwrap();
        let budget = inbox.budget.clone();
        drop(inbox);
        assert_eq!(budget.load(Ordering::Acquire), payload.len() as u64);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(fs::read(location).unwrap(), payload);
    }
    #[test]
    fn validation_capacity_hash_and_revocation() {
        let dir = tempfile::tempdir().unwrap();
        let mut inbox = Inbox {
            root: dir.path().to_owned(),
            ..Default::default()
        };
        for name in [
            "", " .  ", "..", "../file", "..\\file", "foo\nbar", "long\r",
        ] {
            assert!(inbox.receive(&begin(name, &[]), || true).is_err());
        }
        assert!(inbox.receive(&begin("file", &[]), || false).is_err());
        let mut max = begin("file", b"a");
        max[1]["size"] = json!(FILE + 1);
        assert!(inbox.receive(&max, || true).is_err());
        max[1]["size"] = json!(FILE);
        let ids: Vec<_> = (0..4)
            .map(|_| inbox.receive(&max, || true).unwrap()["id"].clone())
            .collect();
        assert_eq!(inbox.budget.load(Ordering::Acquire), SESSION);
        assert!(inbox.receive(&begin("file", b"a"), || true).is_err());
        for id in ids {
            inbox.receive(&json!(["cancel", id]), || true).unwrap();
        }
        assert_eq!(inbox.budget.load(Ordering::Acquire), 0);
        let id = inbox.receive(&begin("file", b"a"), || true).unwrap()["id"].clone();
        inbox.receive(&chunk(&id, 0, b"b"), || true).unwrap();
        assert_eq!(
            inbox.receive(&json!(["commit", id]), || true),
            Err(MISMATCH)
        );
        let id = inbox.receive(&begin("empty", &[]), || true).unwrap()["id"].clone();
        let checks = std::cell::Cell::new(0);
        assert_eq!(
            inbox.receive(&json!(["commit", id]), || {
                checks.set(checks.get() + 1);
                checks.get() < 3
            }),
            Err(DENIED)
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
