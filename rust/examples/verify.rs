//! Run the app's native visual checks, keeping per-scenario logs and a fresh profile.
use std::{
    env, fs,
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const CORE: &[&str] = &[
    "workflow",
    "browser",
    "navigation",
    "page",
    "download",
    "summary",
    "review",
    "visual",
    "mobile",
    "filter",
    "motion",
    "image-svg",
    "image-bmp",
    "image-avif",
];
const EXTERNAL: &[&str] = &[
    "author",
    "border",
    "plugin",
    "service",
    "extension",
    "mascot",
    "media",
    "canvas-mp4",
    "canvas-webm",
    "workshop-mp4",
    "workshop-webm",
    "media-mp4",
    "media-webm",
    "cast",
];

fn parameters(mode: &str) -> Result<(&str, Option<&str>)> {
    if !CORE.contains(&mode)
        && !EXTERNAL.contains(&mode)
        && !(mode == "menu" && cfg!(target_os = "macos"))
    {
        return Err(format!("Unknown check: {mode}").into());
    }
    Ok(match mode.split_once('-') {
        Some((_, ext)) => ("media", Some(ext)),
        None => (mode, None),
    })
}

fn run(app: &Path, folder: &Path, mode: &str) -> Result<()> {
    run_case(app, folder, mode, None)?;
    if mode == "motion" {
        let native = motion_report(&folder.join(mode))?;
        run_case(app, folder, mode, Some(!native))?;
        if motion_report(&folder.join("motion-alternate"))? == native {
            return Err("Both motion checks used the same setting".into());
        }
    }
    Ok(())
}

fn motion_report(folder: &Path) -> Result<bool> {
    let report: serde_json::Value = serde_json::from_slice(&fs::read(folder.join("motion.json"))?)?;
    let reduced = report["reduced"]
        .as_bool()
        .ok_or("Missing motion setting")?;
    if report["frames"]
        .as_array()
        .is_none_or(|frames| frames.len() < 127)
        || report["shots"] != if reduced { 13 } else { 15 }
    {
        return Err("Incomplete motion check".into());
    }
    Ok(reduced)
}

// Only a new, nonempty screenshot extends a long capture run.
fn capture_progress(dir: &Path, previous: &mut usize) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let count = entries
        .flatten()
        .filter(|entry| {
            entry.path().extension().is_some_and(|ext| ext == "png")
                && entry.metadata().is_ok_and(|m| m.is_file() && m.len() > 0)
        })
        .count();
    if count <= *previous {
        return false;
    }
    *previous = count;
    true
}

fn run_case(app: &Path, folder: &Path, mode: &str, reduced: Option<bool>) -> Result<()> {
    let (command, fixture) = parameters(mode)?;
    let mode = if reduced.is_some() {
        "motion-alternate"
    } else {
        mode
    };
    let home = tempfile::tempdir()?;
    let log = fs::File::create_new(folder.join(format!("{mode}.log")))?;
    let mut cmd = Command::new(app);
    cmd.env_remove("CANVASTTY_QA_REDUCED_MOTION");
    if let Some(value) = reduced {
        cmd.env("CANVASTTY_QA_REDUCED_MOTION", if value { "1" } else { "0" });
    }
    cmd.arg(format!("--{command}-checks"))
        .arg(folder.join(mode))
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env_remove("SSH_AUTH_SOCK")
        .env_remove("CANVASTTY_QA_CANVAS_MEDIA")
        .env_remove("CANVASTTY_QA_WORKSHOP_MEDIA");
    #[cfg(windows)]
    cmd.env("APPDATA", home.path().join("Roaming"))
        .env("LOCALAPPDATA", home.path().join("Local"));
    #[cfg(unix)]
    cmd.env("CANVASTTY_QA_POSIX_SHELL", "1")
        .env("SHELL", "/bin/bash");
    if let Some(ext @ ("avif" | "svg" | "bmp")) = fixture {
        let file = home.path().join(format!("green.{ext}"));
        match ext {
            "svg"=>fs::write(&file, br##"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="64"><rect width="96" height="64" fill="#00ff00"/><script>document.querySelector("rect").setAttribute("fill","red")</script></svg>"##)?,
            "bmp"=>image::RgbImage::from_pixel(96,64,image::Rgb([0,255,0])).save(&file)?,
            _=>fs::write(&file,include_bytes!("../tests/fixtures/green.avif"))?,
        }
        cmd.env("CANVASTTY_MEDIA_FIXTURE", &file);
    } else if let Some(ext) = fixture {
        let assets = env::var_os("CANVASTTY_TEST_ASSETS")
            .ok_or("Set CANVASTTY_TEST_ASSETS to v2.2.2/assets")?;
        let root = Path::new(&assets).parent().ok_or("Missing fixture root")?;
        cmd.env(
            "CANVASTTY_MEDIA_FIXTURE",
            root.join(format!("tests/fixtures/live-skins/background.{ext}")),
        );
        if mode.starts_with("workshop-") {
            cmd.env("CANVASTTY_QA_WORKSHOP_MEDIA", "1");
        }
        if mode.starts_with("canvas-") || mode.starts_with("workshop-") {
            cmd.env("CANVASTTY_QA_CANVAS_MEDIA", "1");
        }
    }
    let mut child = cmd.spawn()?;
    println!("{mode} pid={}", child.id());
    let timeout = Duration::from_secs(if command == "cast" { 510 } else { 260 });
    let start = Instant::now();
    let mut last_progress = start;
    let mut next_probe = start;
    let mut captures = 0;
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                return Err(status.to_string().into());
            }
            break;
        }
        let now = Instant::now();
        if now >= next_probe {
            next_probe = now + Duration::from_secs(2);
            if capture_progress(&folder.join(mode), &mut captures) {
                last_progress = now;
                println!("{mode} · {captures} screenshots");
            }
        }
        if now.duration_since(last_progress) >= timeout
            || start.elapsed() >= Duration::from_secs(1800)
        {
            let _ = child.kill();
            child.wait()?;
            return Err(io::Error::new(io::ErrorKind::TimedOut, "visual check timed out").into());
        }
        thread::sleep(Duration::from_millis(100));
    }
    if !folder.join(mode).is_dir() {
        return Err("Missing visual check directory".into());
    }
    if mode.starts_with("image-")
        && !["material.png", "files.png"]
            .iter()
            .all(|name| folder.join(mode).join(name).is_file())
    {
        return Err("Missing image preview screenshots".into());
    }
    if mode == "workflow" {
        let summary: serde_json::Value =
            serde_json::from_slice(&fs::read(folder.join("workflow/workflow.json"))?)?;
        if summary["ghostty"] != "libghostty-vt 1.0.2" {
            return Err("Missing native libghostty-vt render check".into());
        }
        for name in [
            "passed",
            "terminal",
            "engineSwitch",
            "restart",
            "keyboard",
            "search",
            "fullscreen",
            "fileDrop",
            "palette",
            "settings",
            "home",
            "shortcutReference",
            "minimap",
            "canvasMenu",
            "terminalClose",
        ] {
            if summary[name] != true {
                return Err(format!("Workflow did not complete {name}").into());
            }
        }
        for screenshot in [
            "xterm",
            "ghostty",
            "shortcut-hints",
            "shortcut-reference",
            "minimap",
            "canvas-menu",
            "terminal-close",
        ] {
            if !folder
                .join("workflow")
                .join(format!("{screenshot}.png"))
                .is_file()
            {
                return Err(format!("Missing workflow screenshot for {screenshot}").into());
            }
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let folder = env::current_dir()?.join(
        args.next()
            .ok_or("Usage: verify NEW_DIRECTORY [workflow browser ...]")?,
    );
    let mut modes = Vec::new();
    for arg in args {
        let mode = arg.into_string().map_err(|_| "Invalid mode")?;
        parameters(&mode)?;
        if modes.contains(&mode) {
            return Err("Duplicate check".into());
        }
        modes.push(mode);
    }
    if modes.is_empty() {
        modes.extend(CORE.iter().map(|s| s.to_string()));
    }
    let app = env::current_exe()?
        .parent()
        .and_then(Path::parent)
        .ok_or("Missing build directory")?
        .join(format!("canvastty-rs{}", env::consts::EXE_SUFFIX));
    if !app.is_file() {
        return Err("Build the application with --features visual-tests first".into());
    }
    fs::create_dir(&folder)?;
    let mut results = fs::File::create_new(folder.join("results.txt"))?;
    let mut failed = 0;
    for mode in modes {
        let status = match run(&app, &folder, &mode) {
            Ok(()) => "ok".to_owned(),
            Err(e) => {
                failed += 1;
                format!("FAILED {e}")
            }
        };
        println!("{mode} {status}");
        writeln!(results, "{mode} {status}")?;
    }
    if failed > 0 {
        return Err(format!("{failed} visual checks failed, see {}", folder.display()).into());
    }
    Ok(())
}

#[test]
fn motion_report_requires_the_full_sequence_for_each_setting() {
    let dir = tempfile::tempdir().unwrap();
    for (reduced, shots, frames, ok) in [
        (true, 13, 127, true),
        (false, 15, 127, true),
        (false, 15, 126, false),
        (true, 15, 127, false),
        (false, 7, 79, false),
        (true, 7, 40, false),
    ] {
        fs::write(
            dir.path().join("motion.json"),
            serde_json::json!({
                "frames":vec![0;frames],"reduced":reduced,"shots":shots,
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(motion_report(dir.path()).ok(), ok.then_some(reduced));
    }
}

#[test]
fn only_named_checks_can_create_output_paths() {
    assert_eq!(parameters("workflow").unwrap(), ("workflow", None));
    assert_eq!(parameters("canvas-mp4").unwrap(), ("media", Some("mp4")));
    assert_eq!(parameters("image-svg").unwrap(), ("media", Some("svg")));
    for name in [
        "",
        "../browser",
        "media-../../file",
        "browser\\test",
        "--test-profile",
    ] {
        assert!(parameters(name).is_err());
    }
}

#[test]
fn only_new_screenshots_count_as_progress() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut count = 0;
    assert!(!capture_progress(&dir.join("missing"), &mut count));
    fs::write(dir.join("log.txt"), "alive").unwrap();
    fs::write(dir.join("home.png"), []).unwrap();
    assert!(!capture_progress(dir, &mut count));
    fs::write(dir.join("home.png"), [1]).unwrap();
    assert!(capture_progress(dir, &mut count));
    fs::write(dir.join("home.png"), [2]).unwrap();
    assert!(!capture_progress(dir, &mut count));
    fs::write(dir.join("next.png"), [3]).unwrap();
    assert!(capture_progress(dir, &mut count));
    assert_eq!(count, 2);
}
