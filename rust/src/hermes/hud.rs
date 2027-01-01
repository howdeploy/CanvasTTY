//! Hermes Desktop v1 runtime file and CLI control, shared by all plugin cards.
use super::root;
use crate::cli;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::Path,
    process::Stdio,
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct State {
    version: u8,
    pid: u32,
    hud_open: bool,
    started_at: f64,
    updated_at: f64,
}
#[cfg(unix)]
fn alive(pid: u32) -> bool {
    pid <= i32::MAX as u32
        && (unsafe { libc::kill(pid as i32, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}
#[cfg(windows)]
fn alive(pid: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let running = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
        CloseHandle(handle);
        running
    }
}
fn state(dir: &Path) -> Value {
    let invalid = || json!({"state":"error","message":"Hermes Desktop runtime state is invalid."});
    let file = match fs::File::open(dir.join("desktop-runtime.json")) {
        Ok(f) if f.metadata().is_ok_and(|m| m.is_file() && m.len() <= 16384) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return json!({"state":"stopped"}),
        _ => return invalid(),
    };
    let Ok(data) = serde_json::from_reader::<_, State>(file.take(16385)) else {
        return invalid();
    };
    if data.version != 1
        || data.pid == 0
        || !data.started_at.is_finite()
        || !data.updated_at.is_finite()
    {
        return invalid();
    }
    if alive(data.pid) {
        json!({"state":"running","hudOpen":data.hud_open})
    } else {
        json!({"state":"stopped"})
    }
}
static TRANSITION: Mutex<()> = Mutex::new(());
pub(crate) fn status(prefs: &Value) -> Value {
    if cli::provider_program(prefs, "hermes", None).is_none() {
        return json!({"state":"unavailable","reason":"cli-not-found","message":"Hermes CLI not found."});
    }
    root().map_or_else(
        || json!({"state":"error","message":"Hermes home not found."}),
        |dir| state(&dir),
    )
}
pub(crate) fn control(
    prefs: &Value,
    open: bool,
    ctx: &eframe::egui::Context,
) -> Result<std::sync::mpsc::Receiver<Result<Value, String>>, &'static str> {
    let program = cli::provider_program(prefs, "hermes", None).ok_or("Hermes CLI not found")?;
    let dir = root().ok_or("Hermes home not found")?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let ctx = ctx.clone();
    let mut cmd = cli::child(
        &program,
        &[
            "desktop".into(),
            "--skip-build".into(),
            if open { "--hud" } else { "--quit" }.into(),
        ],
    )
    .map_err(|_| "Invalid Hermes CLI")?;
    if let Some(path) = cli::launch_path("hermes", &program) {
        cmd.env("PATH", path);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    std::thread::Builder::new()
        .name("Hermes HUD".into())
        .spawn(move || {
            let mut run = || -> Result<Value, String> {
                let _guard = TRANSITION
                    .lock()
                    .map_err(|_| "Hermes control unavailable")?;
                let ready = |s: &Value| {
                    if open {
                        s["state"] == "running" && s["hudOpen"] == true
                    } else {
                        s["state"] == "stopped"
                    }
                };
                let current = state(&dir);
                if ready(&current) {
                    return Ok(current);
                }
                let mut child = cmd
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|_| "Hermes Desktop failed to launch")?;
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                let end = Instant::now() + Duration::from_secs(if open { 45 } else { 15 });
                while Instant::now() < end {
                    let snapshot = state(&dir);
                    if ready(&snapshot) {
                        return Ok(snapshot);
                    }
                    if snapshot["state"] == "error" {
                        return Err("Invalid Hermes Desktop status".into());
                    }
                    std::thread::sleep(Duration::from_millis(200))
                }
                Err("Hermes Desktop status did not change in time".into())
            };
            let _ = tx.send(run());
            ctx.request_repaint();
        })
        .map_err(|_| "Hermes worker unavailable")?;
    Ok(rx)
}
#[test]
fn only_a_live_complete_runtime_is_running() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("desktop-runtime.json");
    assert_eq!(state(temp.path())["state"], "stopped");
    let mut record =
        json!({"pid":std::process::id(),"version":1,"hudOpen":true,"startedAt":1,"updatedAt":2});
    fs::write(&file, record.to_string()).unwrap();
    assert_eq!(
        state(temp.path()),
        json!({"state":"running","hudOpen":true})
    );
    record["unknown"] = true.into();
    fs::write(&file, record.to_string()).unwrap();
    assert_eq!(state(temp.path())["state"], "error");
}
