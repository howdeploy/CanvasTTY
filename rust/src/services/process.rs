//! Native plugin processes load the approved revision, including relative imports.
use super::*;
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};
use zeroize::Zeroizing;

const MAX: usize = 1024 * 1024;
enum Message {
    Rpc(Value),
    Log(String),
}
pub(super) struct Process {
    child: Option<Child>,
    out: mpsc::SyncSender<Zeroizing<Vec<u8>>>,
    input: mpsc::Receiver<Message>,
    queued: Arc<AtomicUsize>,
    directory: Option<tempfile::TempDir>,
}

pub(super) fn stage(
    entry: &str,
    files: &manifest::Snapshot,
    allowed: Option<&std::collections::HashSet<String>>,
) -> Result<tempfile::TempDir, String> {
    if !matches!(
        manifest::safe_relative(entry)?
            .extension()
            .and_then(|s| s.to_str()),
        Some("js" | "mjs" | "cjs")
    ) || !files.contains_key(entry)
        || allowed.is_some_and(|set| !set.contains(entry))
    {
        return Err(INACTIVE.into());
    }
    let mut builder = tempfile::Builder::new();
    builder.prefix("ct-plugin-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder.tempdir().map_err(|e| e.to_string())?;
    for (name, bytes) in files {
        if allowed.is_some_and(|set| !set.contains(name)) {
            continue;
        }
        let path = dir.path().join(manifest::safe_relative(name)?);
        std::fs::create_dir_all(path.parent().ok_or(INACTIVE)?)
            .and_then(|()| std::fs::File::create_new(path))
            .and_then(|mut file| file.write_all(bytes))
            .map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

pub(super) fn command(node: &Path, root: &Path, entry: &Path) -> Command {
    let mut c = Command::new(node);
    c.env_clear().current_dir(root).arg(entry);
    for name in [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "LANG",
        "LANGUAGE",
        "TERM",
        "TZ",
        "TMPDIR",
        "TMP",
        "TEMP",
        "XDG_RUNTIME_DIR",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "SystemRoot",
        "windir",
        "ComSpec",
        "PATHEXT",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "ProgramData",
        "HOMEDRIVE",
        "HOMEPATH",
    ] {
        if let Some(value) = std::env::var_os(name) {
            c.env(name, value);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    c.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

// Drain an oversized line in bounded chunks without accepting its suffix as a new request.
fn frames(stream: impl Read, errors: bool, send: mpsc::SyncSender<Message>, ctx: Context) {
    let mut stream = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        let Ok(n) = stream
            .by_ref()
            .take(MAX as u64 + 2)
            .read_until(b'\n', &mut line)
        else {
            break;
        };
        if n == 0 {
            break;
        }
        let message = if n > MAX + 1 || n > MAX && line.last() != Some(&b'\n') {
            if line.last() != Some(&b'\n') && stream.skip_until(b'\n').is_err() {
                break;
            }
            Message::Log("Message exceeded 1 MiB".into())
        } else if errors {
            Message::Log(
                String::from_utf8_lossy(&line)
                    .trim()
                    .chars()
                    .take(2000)
                    .collect(),
            )
        } else {
            match serde_json::from_slice::<Value>(&line) {
                Ok(v) if v["jsonrpc"] == "2.0" => Message::Rpc(v),
                _ => Message::Log("Invalid JSON-RPC message".into()),
            }
        };
        if send.send(message).is_err() {
            break;
        }
        ctx.request_repaint();
    }
    ctx.request_repaint();
}
impl Process {
    pub(super) fn start(
        ctx: &Context,
        root: &Path,
        entry: &str,
        files: &manifest::Snapshot,
        allowed: Option<&std::collections::HashSet<String>>,
        init: Value,
    ) -> Result<Self, String> {
        let node =
            crate::cli::launcher("node").ok_or("Node.js is required for this plugin service")?;
        let directory = stage(entry, files, allowed)?;
        let path = directory.path().join(entry);
        let mut child = command(&node, root, &path)
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let (out, queue) = mpsc::sync_channel::<Zeroizing<Vec<u8>>>(64);
        let (lines, input) = mpsc::sync_channel(8);
        let queued = Arc::new(AtomicUsize::new(0));
        let count = queued.clone();
        let process = Self {
            child: Some(child),
            out,
            input,
            queued,
            directory: Some(directory),
        };
        thread::Builder::new()
            .name("Plugin input".into())
            .spawn(move || {
                while let Ok(bytes) = queue.recv() {
                    count.fetch_sub(bytes.len(), Ordering::Relaxed);
                    if stdin.write_all(&bytes).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let wake = ctx.clone();
        let tx = lines.clone();
        thread::Builder::new()
            .name("Plugin output".into())
            .spawn(move || frames(stdout, false, tx, wake))
            .map_err(|e| e.to_string())?;
        let wake = ctx.clone();
        thread::Builder::new()
            .name("Plugin errors".into())
            .spawn(move || frames(stderr, true, lines, wake))
            .map_err(|e| e.to_string())?;
        process.send(json!({"jsonrpc":"2.0","method":"canvastty.initialize","params":init}))?;
        Ok(process)
    }
    pub(super) fn send(&self, data: Value) -> Result<(), String> {
        let mut bytes = Zeroizing::new(serde_json::to_vec(&data).map_err(|e| e.to_string())?);
        if bytes.len() > MAX {
            return Err("Plugin request exceeds 1 MiB".into());
        }
        bytes.push(b'\n');
        let n = bytes.len();
        let used = self.queued.fetch_add(n, Ordering::Relaxed);
        if used + n > 4 * MAX || self.out.try_send(bytes).is_err() {
            self.queued.fetch_sub(n, Ordering::Relaxed);
            return Err("Plugin service queue is full or closed".into());
        }
        Ok(())
    }
    pub(super) fn running(&mut self) -> bool {
        self.child
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }
    pub(super) fn receive(&self) -> Option<Result<Value, String>> {
        match self.input.try_recv().ok()? {
            Message::Log(text) => Some(Err(text)),
            Message::Rpc(v) => Some(Ok(v)),
        }
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        if !self.running() {
            return;
        }
        let _ = self.send(json!({"jsonrpc":"2.0","method":"canvastty.shutdown"}));
        let mut child = self.child.take().unwrap();
        let directory = self.directory.take();
        thread::spawn(move || {
            let _directory = directory;
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                thread::sleep(Duration::from_millis(40));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}

#[test]
#[ignore = "requires Node.js for a disposable plugin package"]
fn service_keeps_checked_entry_and_relative_assets_in_one_snapshot() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("services")).unwrap();
    std::fs::create_dir(root.path().join("assets")).unwrap();
    let entry = "services/worker.mjs";
    std::fs::write(root.path().join(entry), b"\n").unwrap();
    std::fs::write(root.path().join("assets/title.txt"), b"old").unwrap();
    let (_, files) = manifest::snapshot(root.path()).unwrap();
    std::fs::write(root.path().join("assets/title.txt"), b"changed").unwrap();
    let app = Process::start(
        &Context::default(),
        root.path(),
        entry,
        &files,
        None,
        json!({}),
    )
    .unwrap();
    let package = app.directory.as_ref().unwrap().path();
    assert!(
        package.join(entry).is_file(),
        "preserve the location used by relative imports"
    );
    assert_eq!(
        std::fs::read(package.join("assets/title.txt")).unwrap(),
        b"old"
    );
}

#[test]
fn staging_excludes_disabled_modules_and_rejects_unchecked_entry_paths() {
    let entry = "services/live.mjs";
    let mut files = manifest::Snapshot::from([
        (entry.to_owned(), vec![10]),
        ("package.json".into(), b"{}".to_vec()),
        ("other/off.mjs".into(), vec![10]),
    ]);
    let selected = std::collections::HashSet::from([entry.to_owned(), "package.json".into()]);
    let dir = stage(entry, &files, Some(&selected)).unwrap();
    assert!(dir.path().join(entry).is_file() && dir.path().join("package.json").is_file());
    assert!(!dir.path().join("other").exists());
    assert!(stage("other/off.mjs", &files, Some(&selected)).is_err());
    assert!(stage("package.json", &files, None).is_err());
    assert!(stage("unknown.js", &files, None).is_err());
    files.insert("../outside".into(), vec![10]);
    assert!(stage(entry, &files, None).is_err());
}

#[test]
fn oversized_frames_cannot_become_commands() {
    let mut data = vec![b'x'; MAX + 9];
    data.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":9}\n{\"jsonrpc\":\"2.0\",\"id\":10}\n");
    let (tx, rx) = mpsc::sync_channel(4);
    frames(data.as_slice(), false, tx, Context::default());
    assert!(matches!(rx.try_recv().unwrap(), Message::Log(_)));
    assert!(matches!(rx.try_recv().unwrap(),Message::Rpc(v) if v["id"]==10));
    assert!(rx.try_recv().is_err());
}
