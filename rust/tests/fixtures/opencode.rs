//! Test-only launcher for the real OpenCode v2 CLI. No host user profile or shared daemon.
use std::{env, fs, path::PathBuf, process::Command};

fn main() -> std::io::Result<()> {
    let cli = env::var_os("CANVASTTY_TEST_OPENCODE")
        .map(PathBuf::from)
        .expect("OpenCode fixture path");
    assert!(cli.is_absolute() && cli.is_file());
    let project = env::current_dir()?;
    assert!(project.ends_with("project") && project.join("opencode.json").is_file());
    let probe = env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--version"));
    let home = project
        .parent()
        .unwrap()
        .join(if probe { "version-home" } else { "open-home" });
    fs::create_dir(&home)?;
    let mut command = Command::new(cli);
    if !probe {
        assert_eq!(
            env::args_os().nth(1).as_deref(),
            Some(std::ffi::OsStr::new("--standalone"))
        );
        let args = env::args().collect::<Vec<_>>();
        if args.get(2).is_some_and(|a| a == "run") {
            assert!(
                args.windows(2)
                    .any(|pair| pair == ["--model", "localcheck/fixture"])
            );
        } else {
            assert!(!args.iter().any(|arg| arg == "--model"));
            assert!(
                env::var("OPENCODE_CONFIG_CONTENT")
                    .unwrap()
                    .contains(r#""model":"localcheck/fixture""#)
            );
        }
    }
    command.args(env::args_os().skip(1)).env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "WINDIR",
        "COMSPEC",
        "PATHEXT",
        "SHELL",
        "TERM",
        "COLORTERM",
        "OPENCODE_CONFIG_CONTENT",
        "CANVASTTY_CLI_HOOKS",
        "CANVASTTY_EVENT_ENDPOINT",
        "CANVASTTY_EVENT_SESSION",
    ] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }
    for key in ["HOME", "USERPROFILE", "TEMP", "TMPDIR", "TMP"] {
        command.env(key, &home);
    }
    for (key, dir) in [
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_STATE_HOME", "state"),
        ("XDG_CACHE_HOME", "cache"),
        ("APPDATA", "roaming"),
        ("LOCALAPPDATA", "local"),
    ] {
        command.env(key, home.join(dir));
    }
    command
        .env("LANG", "en_US.UTF-8")
        // Supply the same local provider before project discovery. The TUI
        // and its private server can start resolving the catalog concurrently.
        .env("OPENCODE_CONFIG", project.join("opencode.json"))
        .env("LOCALCHECK_KEY", "synthetic")
        .env("OPENCODE_DISABLE_AUTOUPDATE", "1")
        .env("OPENCODE_DISABLE_MODELS_FETCH", "1")
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("HTTP_PROXY", "http://127.0.0.1:9")
        .env("NO_PROXY", "127.0.0.1,localhost");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec())
    }
    #[cfg(not(unix))]
    std::process::exit(command.status()?.code().unwrap_or(1))
}
