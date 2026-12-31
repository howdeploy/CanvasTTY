//! Some WebKitGTK builds lack AVIF. Use libavif's decoder out of process
//! with the same pixel and dimension limits as the private preview page.
use crate::material_text;
use bytes::Bytes;
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc::{self, TryRecvError},
    time::{Duration, Instant},
};

pub(super) struct Decode {
    result: mpsc::Receiver<Option<Bytes>>,
    cancel: mpsc::Sender<()>,
}

impl Drop for Decode {
    fn drop(&mut self) {
        let _ = self.cancel.send(());
    }
}

impl Decode {
    pub fn start(bytes: &[u8]) -> Option<Self> {
        if bytes.get(4..8)? != b"ftyp" || !matches!(bytes.get(8..12)?, b"avif" | b"avis") {
            return None;
        }
        let mut path = PathBuf::from("/usr/bin/avifdec");
        if !path.is_file() {
            path = std::env::current_exe()
                .ok()?
                .parent()?
                .join("libexec/avifdec");
            if !path.is_file() {
                return None;
            }
        }
        let (send, result) = mpsc::sync_channel(1);
        let (cancel, stop) = mpsc::channel();
        let data = bytes.to_vec();
        std::thread::Builder::new()
            .name("avif-preview".into())
            .spawn(move || {
                let _ = send.send(decode(path, &data, stop));
            })
            .ok()?;
        Some(Self { result, cancel })
    }

    pub fn poll(&self) -> Result<Option<Bytes>, TryRecvError> {
        self.result.try_recv()
    }
}

fn decode(executable: PathBuf, data: &[u8], stop: mpsc::Receiver<()>) -> Option<Bytes> {
    let dir = tempfile::tempdir().ok()?;
    let input = dir.path().join("input.avif");
    let output = dir.path().join("preview.png");
    std::fs::write(&input, data).ok()?;
    let mut child = Command::new(executable)
        .args([
            "--jobs",
            "2",
            "--size-limit",
            "8388608",
            "--dimension-limit",
            "8192",
            "--depth",
            "8",
        ])
        .arg(input)
        .arg(&output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None)
                if start.elapsed() < Duration::from_secs(10)
                    && matches!(
                        stop.recv_timeout(Duration::from_millis(40)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) =>
            {
                ()
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let png = material_text::read(material_text::regular(&output).ok()?, super::LIMIT).ok()?;
    super::checked_png(png)
}

#[test]
fn rejects_other_containers_without_invoking_a_decoder() {
    assert!(Decode::start(b"").is_none());
    assert!(Decode::start(b"0000ftypmp42").is_none());
}
