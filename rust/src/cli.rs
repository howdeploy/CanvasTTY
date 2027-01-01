//! Native CLI discovery in the same order as providerCliRegistry.ts.
use serde_json::Value;
use std::{
    env,
    path::{Path, PathBuf},
};

#[cfg(windows)]
pub fn batch(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}
fn executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(raw) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        // Check the calling user's effective ability to run the file, including ACLs.
        unsafe { libc::access(raw.as_ptr(), libc::X_OK) == 0 }
    }
    #[cfg(windows)]
    {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("com"))
            || batch(path) && command_prompt().is_some()
    }
}

#[cfg(windows)]
fn system(name: &str) -> Option<PathBuf> {
    let path = PathBuf::from(env::var_os("SystemRoot").or_else(|| env::var_os("WINDIR"))?)
        .join("System32")
        .join(name);
    (path.is_absolute() && path.is_file()).then_some(path)
}
#[cfg(windows)]
pub fn command_prompt() -> Option<PathBuf> {
    env::var_os("ComSpec")
        .map(PathBuf::from)
        .filter(|p| {
            p.is_absolute()
                && p.is_file()
                && p.file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("cmd.exe"))
        })
        .or_else(|| system("cmd.exe"))
}
#[cfg(windows)]
pub fn shell() -> std::io::Result<crate::session::tty::Shell> {
    use crate::session::tty::Shell;
    if let Some(path) =
        system(r"WindowsPowerShell\v1.0\powershell.exe").or_else(|| launcher("pwsh"))
    {
        return Ok(Shell::new(
            path.to_string_lossy().into_owned(),
            vec!["-NoLogo".into(), "-NoProfile".into()],
        ));
    }
    command_prompt()
        .map(|p| Shell::new(p.to_string_lossy().into_owned(), vec!["/d".into()]))
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "No PowerShell, pwsh or cmd.exe",
            )
        })
}

static STARTUP: std::sync::LazyLock<Option<PathBuf>> =
    std::sync::LazyLock::new(|| env::current_dir().ok());

fn search_paths(path: &std::ffi::OsStr, startup: Option<&Path>) -> Vec<PathBuf> {
    env::split_paths(path)
        .filter_map(|dir| {
            let dir = dir.to_str().map_or_else(
                || dir.clone(),
                |s| PathBuf::from(if cfg!(windows) { s.trim() } else { s }.trim_matches('"')),
            );
            if dir.as_os_str().is_empty() {
                return None;
            }
            if dir.is_absolute() {
                Some(dir)
            } else {
                Some(startup?.join(dir))
            }
        })
        .collect()
}
fn directories(app: &str) -> Vec<PathBuf> {
    let mut paths = search_paths(&env::var_os("PATH").unwrap_or_default(), STARTUP.as_deref());
    #[cfg(target_os = "macos")]
    paths.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    #[cfg(target_os = "linux")]
    paths.extend(["/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    if let Some(base) = directories::BaseDirs::new() {
        if let Some(dir) = match app {
            "kimi" => Some(".kimi-code/bin"),
            "opencode" => Some(".opencode/bin"),
            "grok" => Some(".grok/bin"),
            "minimax" => Some(".minimax-code/bin"),
            _ => None,
        } {
            paths.push(base.home_dir().join(dir))
        }
        #[cfg(windows)]
        if app == "codex" {
            paths.push(base.data_local_dir().join(r"Programs\OpenAI\Codex\bin"))
        }
        for d in [".local/bin", ".npm-global/bin", ".bun/bin", ".cargo/bin"] {
            paths.push(base.home_dir().join(d))
        }
        #[cfg(windows)]
        paths.push(base.data_dir().join("npm"));
    }
    paths
}

fn verified_cursor(path: &Path) -> bool {
    path.canonicalize().is_ok_and(|real| {
        real.parent().is_some_and(|dir| {
            dir.iter().any(|name| {
                ["cursor", ".cursor", "cursor-agent"]
                    .iter()
                    .any(|v| name.eq_ignore_ascii_case(v))
            })
        })
    })
}
fn search(paths: &[PathBuf], name: &str, providers: bool, check_cursor: bool) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['/', '\\']) || matches!(name, "." | "..") {
        return None;
    }
    #[cfg(windows)]
    let extensions: &[&str] = if Path::new(name).extension().is_some_and(|ext| {
        ["exe", "com", "cmd", "bat"]
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
    }) {
        &[""]
    } else if providers {
        &[".exe", ".com", ".cmd", ".bat"]
    } else {
        &[".exe", ".com"]
    };
    #[cfg(unix)]
    let extensions = &[""];
    #[cfg(unix)]
    let _ = providers;
    for dir in paths {
        for ext in extensions {
            let path = dir.join(format!("{name}{ext}"));
            if executable(&path) && (!check_cursor || verified_cursor(&path)) {
                return Some(path);
            }
        }
    }
    None
}
pub fn launcher(command: &str) -> Option<PathBuf> {
    search(&directories(command), command, false, false)
}
pub fn provider_program(prefs: &Value, app: &str, custom: Option<PathBuf>) -> Option<PathBuf> {
    let paths = directories(app);
    let profile = custom.is_some();
    let option = custom.or_else(|| {
        prefs["providerCliOverrides"][app]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    });
    if let Some(p) = option {
        if let Some(name) = p.to_str()
            && !profile
            && let Some(found) = search(&paths, name, true, false)
        {
            return Some(found);
        }
        let p = if let Ok(rest) = p.strip_prefix("~") {
            directories::BaseDirs::new()?.home_dir().join(rest)
        } else if !profile && p.is_relative() && p.components().count() > 1 {
            STARTUP.as_ref()?.join(p)
        } else {
            p
        };
        if p.is_absolute() && executable(&p) {
            return Some(p);
        }
        if profile {
            return None;
        }
    }
    search(&paths, crate::agents::command(app), true, false).or_else(|| {
        if app == "cursor" {
            search(&paths, "agent", true, true)
        } else {
            None
        }
    })
}
pub fn child(path: &Path, args: &[String]) -> std::io::Result<std::process::Command> {
    use std::process::Command;
    #[cfg(windows)]
    if batch(path) {
        use std::os::windows::process::CommandExt;
        let (program, line) = crate::session::tty::batch_line(path, args)?;
        let mut cmd = Command::new(program);
        cmd.raw_arg(line);
        return Ok(cmd);
    }
    let mut cmd = Command::new(path);
    cmd.args(args);
    Ok(cmd)
}
pub fn launch_path(_app: &str, program: &Path) -> Option<String> {
    // Provider-specific search directories are private to discovery. Add only the chosen executable's folder.
    let mut entries = directories("");
    if let Some(parent) = program.parent() {
        entries.push(parent.to_owned())
    }
    let mut seen = std::collections::HashSet::new();
    entries.retain(|p| {
        p.is_absolute()
            && seen.insert(if cfg!(windows) {
                PathBuf::from(p.to_string_lossy().to_lowercase())
            } else {
                p.clone()
            })
            && p.is_dir()
    });
    env::join_paths(entries).ok()?.into_string().ok()
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(dir: &Path, name: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let file = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&file, "test").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        file
    }
    #[cfg(unix)]
    #[test]
    fn preserve_spaces_in_unix_path_entries() {
        assert_eq!(
            search_paths("/tmp/a :/tmp/b".as_ref(), None),
            [PathBuf::from("/tmp/a "), PathBuf::from("/tmp/b")]
        );
    }
    #[test]
    fn relative_and_quoted_path_entries_are_bound_to_startup_without_empty_searches() {
        let tmp = tempfile::tempdir().unwrap();
        let input = if cfg!(windows) {
            r#";"agent tools";;more;"#
        } else {
            r#":"agent tools"::more:"#
        };
        assert_eq!(
            search_paths(input.as_ref(), Some(tmp.path())),
            [tmp.path().join("agent tools"), tmp.path().join("more")]
        );
        assert!(search_paths(input.as_ref(), None).is_empty());
    }
    #[test]
    fn cursor_fallback_requires_vendor_path_and_override_accepts_spaces() {
        let root = tempfile::tempdir().unwrap();
        let vendor = root.path().join(".cursor").join("bin");
        fixture(root.path(), "agent");
        let known = fixture(&vendor, "agent");
        let paths = [root.path().to_owned(), vendor];
        assert_eq!(search(&paths, "agent", true, true), Some(known));
        let path = fixture(root.path(), "My CLI");
        let p = serde_json::json!({"providerCliOverrides":{"codex":path}});
        assert_eq!(provider_program(&p, "codex", None), Some(path.clone()));
        assert!(provider_program(&p, "codex", Some(root.path().join("missing"))).is_none());
        assert!(
            env::split_paths(&launch_path("codex", &path).unwrap()).any(|dir| dir == root.path())
        );
    }
    #[cfg(unix)]
    #[test]
    fn non_executable_files_do_not_shadow_the_program() {
        let root = tempfile::tempdir().unwrap();
        let next = root.path().join("actual");
        let program = fixture(&next, "agent");
        std::fs::write(root.path().join("agent"), b"not a command").unwrap();
        assert_eq!(
            search(&[root.path().to_owned(), next], "agent", true, false),
            Some(program)
        );
    }
    #[cfg(windows)]
    #[test]
    fn windows_cli_extension_order_and_cmd_validation() {
        let root = tempfile::tempdir().unwrap();
        let paths = [root.path().to_owned()];
        let dotted = fixture(root.path(), "my.tool");
        assert_eq!(search(&paths, "my.tool", true, false), Some(dotted));
        let cmd = root.path().join("example.cmd");
        let com = root.path().join("example.com");
        let exe = root.path().join("example.exe");
        std::fs::write(&cmd, b"@echo off").unwrap();
        assert_eq!(search(&paths, "example", true, false).as_ref(), Some(&cmd));
        assert!(search(&paths, "example", false, false).is_none());
        std::fs::write(&com, b"com").unwrap();
        assert_eq!(search(&paths, "example", true, false), Some(com));
        std::fs::write(&exe, b"exe").unwrap();
        assert_eq!(search(&paths, "example", true, false), Some(exe));
        assert!(crate::session::tty::batch_line(&cmd, &["first\nsecond".into()]).is_err());
        assert!(crate::session::tty::batch_line(&cmd, &["q".repeat(8191)]).is_err());
        assert!(crate::session::tty::batch_line(Path::new("relative.cmd"), &[]).is_err());
        assert!(command_prompt().unwrap().is_absolute());
    }
    #[cfg(all(windows, feature = "visual-tests"))]
    #[test]
    #[ignore = "requires a matching visual-tests executable in CANVASTTY_TEST_APP"]
    fn windows_provider_arguments_roundtrip_in_conpty_and_child_process() {
        use crate::session::{Session, tty};
        use alacritty_terminal::event::WindowSize;
        use std::{
            os::windows::process::CommandExt,
            process::Command,
            time::{Duration, Instant},
        };
        let binary =
            PathBuf::from(env::var_os("CANVASTTY_TEST_APP").expect("matching application"));
        assert!(binary.is_absolute() && binary.is_file());
        let root = tempfile::Builder::new()
            .prefix("ct agent (QA) ")
            .tempdir()
            .unwrap();
        let script = root.path().join("agent.cmd");
        std::fs::write(
            &script,
            b"@echo off\r\n@\"%CANVASTTY_TEST_APP%\" --provider-argv-checks %*\r\n",
        )
        .unwrap();
        let args = vec![
            "--settings".into(),
            serde_json::json!({"name":"Привет QA","path":"C:\\Tools\\CLI Agent"}).to_string(),
            "".into(),
            "x&y".into(),
            "one two".into(),
            "a\"b".into(),
            "folder with space\\".into(),
            "100%".into(),
            "!hello!".into(),
        ];
        let (cmd, line) = tty::batch_line(&script, &args).unwrap();
        let out = Command::new(cmd)
            .raw_arg(line)
            .current_dir(root.path())
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out.status);
        let got: Vec<String> = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("{e} · {}", String::from_utf8_lossy(&out.stdout)));
        assert_eq!(got, args);
        let session = Session::start(
            &eframe::egui::Context::default(),
            tty::Options {
                working_directory: Some(root.path().into()),
                shell: Some(tty::Shell::new(script.display().to_string(), args.clone())),
                ..Default::default()
            },
            WindowSize {
                num_cols: 250,
                num_lines: 12,
                cell_height: 16,
                cell_width: 9,
            },
            50,
        )
        .unwrap();
        let start = Instant::now();
        while !session.closed() {
            assert!(start.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(20))
        }
        let text = session.visible_text(4096);
        assert!(
            text.contains(&serde_json::to_string(&args).unwrap()),
            "{text:?}"
        );
    }
}
