//! The native viewport lives outside the UI process. EOF or a missed heartbeat
//! drops the platform window and gives the client back to its window manager.
use super::{Bounds, Result, UNAVAILABLE, platform};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, SyncSender, TrySendError},
    thread,
    time::{Duration, Instant},
};

type Frame = (Option<Bounds>, Vec<Bounds>);
const LEASE: Duration = Duration::from_secs(3);
const READY: &str = "CT_VIEW_READY";
const MAX_CUTS: usize = 512;

pub(super) struct Lease {
    process: Option<Child>,
    pipe: Option<SyncSender<Frame>>,
    last: Option<(Frame, Instant)>,
}

impl Lease {
    pub(super) fn attach(parent: usize, target: usize, pid: u32) -> Result<Self> {
        let mut cmd = Command::new(std::env::current_exe().map_err(|_| UNAVAILABLE)?);
        #[cfg(not(test))]
        cmd.arg("--canvastty-window-host");
        #[cfg(test)]
        cmd.args(["native_window_lifecycle", "--ignored", "--nocapture"])
            .env("CANVASTTY_LEASE_TEST", "1");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| "Could not start native window host")?;
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let (pipe, frames) = mpsc::sync_channel::<Frame>(1);
        let (tx, rx) = mpsc::sync_channel(1);
        let lease = Self {
            process: Some(child),
            pipe: Some(pipe),
            last: None,
        };
        thread::spawn(move || -> io::Result<()> {
            writeln!(input, "[{parent},{target},{pid}]")?;
            let mut line = String::new();
            while output.read_line(&mut line)? > 0 {
                if line.trim_end().ends_with(READY) {
                    let _ = tx.send(());
                    for frame in frames {
                        let mut bytes = serde_json::to_vec(&frame)?;
                        bytes.push(b'\n');
                        input.write_all(&bytes)?;
                    }
                    break;
                }
                line.clear();
            }
            drop(input);
            // Keep stdout open through test harness shutdown and reap all output.
            io::copy(&mut output, &mut io::sink())?;
            Ok(())
        });
        let deadline = Instant::now() + LEASE;
        loop {
            #[cfg(windows)]
            platform::pump(false);
            match rx.recv_timeout(Duration::from_millis(8)) {
                Ok(()) => return Ok(lease),
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
                _ => return Err(UNAVAILABLE),
            }
        }
    }

    pub(super) fn update(&mut self, area: Option<Bounds>, clips: Vec<Bounds>) -> bool {
        if !matches!(self.process.as_mut().unwrap().try_wait(), Ok(None)) {
            return false;
        }
        let frame = if clips.len() > MAX_CUTS {
            (None, vec![])
        } else {
            (area, clips)
        };
        if self
            .last
            .as_ref()
            .is_some_and(|(old, at)| old == &frame && at.elapsed() < Duration::from_millis(400))
        {
            return true;
        }
        match self.pipe.as_ref().unwrap().try_send(frame.clone()) {
            Ok(()) => self.last = Some((frame, Instant::now())),
            Err(TrySendError::Full(_)) => {} // retry on the next repaint without blocking the UI
            Err(TrySendError::Disconnected(_)) => return false,
        }
        true
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        drop(self.pipe.take());
        let mut child = self.process.take().unwrap();
        let deadline = Instant::now() + Duration::from_millis(750);
        while matches!(child.try_wait(), Ok(None)) {
            #[cfg(windows)]
            platform::pump(false);
            if Instant::now() >= deadline {
                // A slow third-party client may still be releasing its parent.
                thread::spawn(move || child.wait());
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn read<T: serde::de::DeserializeOwned>(r: &mut impl BufRead) -> Option<T> {
    let mut line = Vec::new();
    r.take(65536).read_until(b'\n', &mut line).ok()?;
    if line.last() != Some(&b'\n') {
        return None;
    }
    serde_json::from_slice(&line).ok()
}

fn valid(b: &Bounds) -> bool {
    (0..=32767).contains(&b.x)
        && (0..=32767).contains(&b.y)
        && (1..=32767).contains(&b.width)
        && (1..=32767).contains(&b.height)
}

pub(crate) fn run_host() {
    let Some(owner) = platform::parent_process() else {
        return;
    };
    let Some((parent, target, pid)) = read::<(usize, usize, u32)>(&mut io::stdin().lock()) else {
        return;
    };
    if owner == pid || parent == target || !platform::owns(parent, owner) {
        return;
    }
    let Ok(mut window) = platform::Window::attach(parent, target, pid) else {
        return;
    };
    if writeln!(io::stdout().lock(), "{READY}").is_err() {
        return;
    }
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut input = io::stdin().lock();
        while let Some(frame) = read::<Frame>(&mut input) {
            if !frame.0.as_ref().is_none_or(valid)
                || frame.1.len() > MAX_CUTS
                || !frame.1.iter().all(valid)
                || tx.send(frame).is_err()
            {
                break;
            }
        }
    });
    let mut seen = Instant::now();
    while seen.elapsed() < LEASE {
        #[cfg(windows)]
        platform::pump(true);
        #[cfg(windows)]
        let interval = Duration::from_millis(12);
        #[cfg(target_os = "linux")]
        let interval = LEASE.saturating_sub(seen.elapsed());
        match rx.recv_timeout(interval) {
            Ok((area, clips)) => {
                #[cfg(target_os = "linux")]
                let result = window.place_clipped(area, &clips);
                #[cfg(windows)]
                let result = window.place(area.filter(|_| clips.is_empty()));
                if result.is_err() {
                    break;
                }
                seen = Instant::now();
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_only_accepts_whole_bounded_frames() {
        assert!(read::<Frame>(&mut b"[null,[]]\n".as_slice()).is_some());
        assert!(read::<Frame>(&mut b"[null,[]]".as_slice()).is_none());
        let large = format!("{}[null,[]]\n", " ".repeat(65536));
        assert!(read::<Frame>(&mut large.as_bytes()).is_none());
        let b = Bounds {
            x: 0,
            y: 0,
            width: 200,
            height: 300,
        };
        assert!(valid(&b));
        assert!(!valid(&Bounds { x: -1, ..b }));
        assert!(!valid(&Bounds {
            width: u32::MAX,
            ..b
        }));
    }
}
