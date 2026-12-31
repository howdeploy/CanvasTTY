//! The local journal accepts typed events, never a terminal buffer, path or free-form message.
use crate::{material_text, profile::private};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

const SIZE: usize = 1024 * 1024;
const FILES: [&str; 4] = [
    "application.jsonl",
    "application.1.jsonl",
    "application.2.jsonl",
    "application.3.jsonl",
];

#[derive(Serialize, Deserialize)]
#[serde(tag = "event", content = "details")]
pub(crate) enum Event {
    #[serde(rename = "process.started")]
    Started,
    #[serde(rename = "ready")]
    Ready,
    #[serde(rename = "session.status")]
    Status {
        id: u64,
        provider: String,
        status: String,
        #[serde(rename = "exitCode")]
        exit_code: Option<i32>,
    },
    #[serde(rename = "session.closed")]
    Closed { id: u64 },
    #[serde(rename = "report.sent")]
    Sent,
    #[serde(rename = "report.failed")]
    Failed,
    #[serde(rename = "shutdown.started")]
    Shutdown,
}

#[derive(Serialize, Deserialize)]
struct Record {
    at: String,
    #[serde(rename = "runId")]
    run: String,
    #[serde(flatten)]
    event: Event,
}
impl Record {
    fn line(&self) -> io::Result<String> {
        let (scope, level) = match &self.event {
            Event::Status {
                provider, status, ..
            } => {
                if !crate::workspace::APPS.contains(&provider.as_str())
                    || !matches!(
                        &**status,
                        "starting"
                            | "working"
                            | "idle"
                            | "needs_approval"
                            | "done"
                            | "failed"
                            | "unavailable"
                    )
                {
                    return Err(io::Error::other("Unknown diagnostic status"));
                }
                (
                    "terminal",
                    if status == "failed" { "error" } else { "info" },
                )
            }
            Event::Started | Event::Shutdown => ("application", "info"),
            Event::Ready => ("startup", "info"),
            Event::Closed { .. } => ("terminal", "info"),
            Event::Sent => ("diagnostics", "info"),
            Event::Failed => ("diagnostics", "error"),
        };
        let mut data = serde_json::to_value(self)?;
        data["scope"] = json!(scope);
        data["level"] = json!(level);
        Ok(data.to_string())
    }
}

// Even a locally edited log must not add fields or arbitrary strings to a report.
fn files(dir: &Path, size: usize) -> io::Result<Vec<Value>> {
    private::private_dir(dir)?;
    let mut logs = Vec::new();
    for name in FILES.iter().rev() {
        let path = dir.join(name);
        if !path.try_exists()? && !path.is_symlink() {
            continue;
        }
        let content = private::read_private(&path, size)?;
        if !content.is_empty() && !content.ends_with('\n') {
            return Err(io::Error::other("Incomplete diagnostic entry"));
        }
        for line in content.split_terminator('\n') {
            let row: Record = serde_json::from_str(line)?;
            if row.run.len() != 36
                || !row.run.bytes().enumerate().all(|(i, b)| {
                    if matches!(i, 8 | 13 | 18 | 23) {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                })
                || row.at.len() > 40
                || chrono::DateTime::parse_from_rfc3339(&row.at).is_err()
                || row.line()? != line
            {
                return Err(io::Error::other("Unrecognized diagnostic entry"));
            }
        }
        logs.push(json!({"name":name,"content":content}));
    }
    Ok(logs)
}

struct Store {
    dir: PathBuf,
    active: Option<private::FileState>,
    size: usize,
}
impl Store {
    fn open(dir: PathBuf, size: usize) -> io::Result<Self> {
        files(&dir, size)?;
        let path = dir.join(FILES[0]);
        let active = if path.try_exists()? {
            Some(state(&path)?)
        } else {
            None
        };
        Ok(Self { dir, active, size })
    }
    fn append(&mut self, row: &Record) -> io::Result<()> {
        let line = row.line()? + "\n";
        private::private_dir(&self.dir)?;
        let path = self.dir.join(FILES[0]);
        let mut file = private::writable(&path, self.active.as_ref())?;
        let n = file.metadata()?.len() as usize;
        if n > 0 && n + line.len() > self.size {
            drop(file);
            files(&self.dir, self.size)?;
            for pair in FILES.windows(2).rev() {
                let old = self.dir.join(pair[0]);
                if old.try_exists()? {
                    fs::rename(old, self.dir.join(pair[1]))?;
                }
            }
            file = private::writable(&path, None)?;
        }
        file.write_all(line.as_bytes())?;
        drop(file);
        self.active = Some(state(&path)?);
        Ok(())
    }
}
fn state(path: &Path) -> io::Result<private::FileState> {
    private::state(&material_text::regular(path).map_err(io::Error::other)?)
}

enum Job {
    Entry(Record),
    Collect(mpsc::Sender<io::Result<Vec<Value>>>),
}
#[derive(Default)]
pub(crate) struct Journal {
    run: String,
    tx: Option<mpsc::SyncSender<Job>>,
    worker: Option<thread::JoinHandle<()>>,
    dropped: Cell<u64>,
}

#[derive(Default)]
pub(super) struct Snapshot {
    pub run: String,
    pub dropped: u64,
    logs: Option<mpsc::Receiver<io::Result<Vec<Value>>>>,
}
impl Snapshot {
    pub fn read(self) -> Option<Vec<Value>> {
        self.logs?.recv_timeout(Duration::from_secs(5)).ok()?.ok()
    }
}

impl Journal {
    pub(crate) fn start(dir: PathBuf) -> Self {
        let Ok(run) = super::network::uuid() else {
            return Self::default();
        };
        let (tx, rx) = mpsc::sync_channel(256);
        let worker = thread::Builder::new()
            .name("diagnostics".into())
            .spawn(move || {
                let mut store = Store::open(dir, SIZE);
                for job in rx {
                    match job {
                        Job::Entry(row) => {
                            if let Ok(log) = &mut store
                                && let Err(error) = log.append(&row)
                            {
                                store = Err(error);
                            }
                        }
                        Job::Collect(reply) => {
                            let logs = store
                                .as_ref()
                                .map_err(|_| io::Error::other("Log storage unavailable"))
                                .and_then(|s| files(&s.dir, s.size));
                            let _ = reply.send(logs);
                        }
                    }
                }
            })
            .ok();
        let journal = Self {
            run,
            tx: Some(tx),
            worker,
            dropped: Cell::new(0),
        };
        journal.record(Event::Started);
        journal
    }
    pub(crate) fn record(&self, event: Event) {
        let Some(tx) = &self.tx else { return };
        let row = Record {
            at: chrono::Utc::now().to_rfc3339(),
            run: self.run.clone(),
            event,
        };
        if tx.try_send(Job::Entry(row)).is_err() {
            self.dropped.set(self.dropped.get().saturating_add(1));
        }
    }
    pub(super) fn snapshot(&self) -> Snapshot {
        let (tx, rx) = mpsc::channel();
        let logs = self
            .tx
            .as_ref()
            .and_then(|q| q.try_send(Job::Collect(tx)).ok())
            .map(|()| rx);
        Snapshot {
            run: self.run.clone(),
            dropped: self.dropped.get(),
            logs,
        }
    }
}
impl Drop for Journal {
    fn drop(&mut self) {
        // The worker is joined below. Wait for room for the final entry as well.
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Job::Entry(Record {
                at: chrono::Utc::now().to_rfc3339(),
                run: self.run.clone(),
                event: Event::Shutdown,
            }));
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_changes_only_once_and_closing_flushes_without_titles_paths_or_output() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("logs");
        let journal = Journal::start(dir.clone());
        let ctx = crate::Context::default();
        let mut w = crate::Workspace::default();
        let id = w.add(crate::NOTE, &ctx).unwrap();
        w.cards[0].kind = 1;
        w.cards[0].name = "private text".into();
        w.cards[0].error = "private error".into();
        w.cards[0].dir = tmp.path().join("private project");
        let mut alerts = crate::attention::Notifications::default();
        for _ in 0..5 {
            alerts.update(&ctx, &w.cards, &journal, false, 0);
        }
        alerts.update(&ctx, &[], &journal, false, 0);
        let logs = journal.snapshot().read().unwrap();
        let body = logs[0]["content"].as_str().unwrap();
        assert_eq!(body.matches("session.status").count(), 1);
        assert!(body.contains("Codex") && body.contains("failed") && !body.contains("private"));
        let last: Value = serde_json::from_str(body.lines().last().unwrap()).unwrap();
        assert_eq!(last["event"], "session.closed");
        assert_eq!(last["details"]["id"], id);
        drop(journal);
        let path = dir.join(FILES[0]);
        assert!(fs::read_to_string(&path).unwrap().ends_with("\n"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        }
        let next = Journal::start(dir);
        let persisted = next.snapshot().read().unwrap();
        let body = persisted[0]["content"].as_str().unwrap();
        assert!(body.contains("shutdown.started"));
        assert_eq!(body.matches("process.started").count(), 2);
    }

    #[test]
    fn four_file_rotation_is_chronological_and_rejects_tampering() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("logs");
        let mut store = Store::open(dir.clone(), 320).unwrap();
        for id in 1..=16 {
            store
                .append(&Record {
                    at: chrono::Utc::now().to_rfc3339(),
                    run: super::super::network::uuid().unwrap(),
                    event: Event::Closed { id },
                })
                .unwrap();
        }
        let logs = files(&dir, 320).unwrap();
        assert_eq!(logs.len(), 4);
        for (index, file) in logs.iter().enumerate() {
            let row: Value = serde_json::from_str(file["content"].as_str().unwrap()).unwrap();
            assert_eq!(row["details"]["id"], index + 13);
        }
        let path = dir.join(FILES[0]);
        let old = fs::read_to_string(&path).unwrap();
        let changed = old.replace("\"level\":", "\"prompt\":\"never share\",\"level\":");
        fs::write(&path, &changed).unwrap();
        assert!(files(&dir, 320).is_err());
        let repeat = Journal::start(dir);
        assert!(repeat.snapshot().read().is_none());
        drop(repeat);
        assert_eq!(fs::read_to_string(path).unwrap(), changed);
    }

    #[test]
    fn a_link_in_the_log_directory_is_never_shared_or_written_to() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("logs");
        private::private_dir(&dir).unwrap();
        let other = tmp.path().join("unrelated");
        private::save_private(&other, "unrelated", false).unwrap();
        fs::hard_link(&other, dir.join(FILES[0])).unwrap();
        let journal = Journal::start(dir);
        assert!(journal.snapshot().read().is_none());
        drop(journal);
        assert_eq!(fs::read_to_string(other).unwrap(), "unrelated");
    }
}
