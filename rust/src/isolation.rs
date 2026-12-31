use crate::session::tty;
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

pub const ISOLATE_ARG: &str = "--canvastty-isolated-child";
pub fn available() -> bool {
    executable().is_some()
}
pub(crate) fn enabled(prefs: &serde_json::Value) -> bool {
    prefs["agentIsolation"] == "on" && available()
}
fn executable() -> Option<&'static str> {
    let file = if cfg!(target_os = "macos") {
        "/usr/bin/sandbox-exec"
    } else if cfg!(target_os = "linux") {
        "/usr/bin/bwrap"
    } else {
        return None;
    };
    Path::new(file).is_file().then_some(file)
}
fn text(p: &Path) -> Result<String, String> {
    p.to_str()
        .filter(|p| !p.chars().any(|c| c.is_control() || matches!(c, '"' | '\\')))
        .map(str::to_owned)
        .ok_or("Недопустимый путь для профиля изоляции".into())
}
fn safe_env(key: &str) -> bool {
    matches!(
        key,
        "PATH"
            | "HOME"
            | "USER"
            | "LOGNAME"
            | "SHELL"
            | "LANG"
            | "TERM"
            | "COLORTERM"
            | "TERM_PROGRAM"
            | "TZ"
            | "TMPDIR"
            | "TMP"
            | "TEMP"
            | "CANVASTTY_ISOLATION"
            | "CODEX_HOME"
            | "CLAUDE_CONFIG_DIR"
            | "CLAUDE_SECURESTORAGE_CONFIG_DIR"
            | "XDG_CONFIG_HOME"
            | "XDG_DATA_HOME"
            | "XDG_CACHE_HOME"
            | "XDG_STATE_HOME"
            | "SSL_CERT_FILE"
            | "SSL_CERT_DIR"
            | "NO_COLOR"
            | "FORCE_COLOR"
            | "RUST_LOG"
    ) || key.starts_with("LC_")
}
pub fn child(mut args: impl Iterator<Item = OsString>) -> io::Result<()> {
    let path = executable().ok_or_else(|| io::Error::other("Isolation is unavailable"))?;
    let mut cmd = Command::new(path);
    cmd.args(args.by_ref())
        .env_clear()
        .envs(std::env::vars_os().filter(|(k, _)| k.to_str().is_some_and(safe_env)));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(cmd.exec())
    }
    #[cfg(not(unix))]
    {
        std::process::exit(cmd.status()?.code().unwrap_or(1))
    }
}
#[derive(Debug)]
struct Paths {
    project: PathBuf,
    temporary: PathBuf,
    hidden: Vec<PathBuf>,
    state: Option<PathBuf>,
}
fn directory(p: &Path) -> Result<PathBuf, String> {
    p.canonicalize()
        .ok()
        .filter(|p| p.is_dir())
        .ok_or_else(|| "Папка недоступна для изоляции".into())
}
impl Paths {
    fn new(cwd: &Path, tmp: &Path, home: &Path, state: Option<&Path>) -> Result<Self, String> {
        let project = directory(cwd)?;
        let home = directory(home)?;
        let temporary = directory(tmp)?;
        let state = state.map(directory).transpose()?;
        let mut hidden: Vec<_> = [
            ".ssh",
            ".gnupg",
            ".aws",
            ".azure",
            ".kube",
            ".docker",
            ".npmrc",
            ".netrc",
            ".git-credentials",
            ".config/gh",
            ".config/gcloud",
            ".config/glab-cli",
            ".local/share/keyrings",
            "Library/Application Support/canvastty",
            "Library/Application Support/org.CanvasTTY.CanvasTTY-Rust",
            ".config/canvastty",
            ".config/canvastty-rust",
        ]
        .iter()
        .map(|v| home.join(v))
        .collect();
        for path in [
            ".codex",
            ".claude",
            ".gemini",
            ".config/opencode",
            ".hermes",
            ".kimi",
            ".qwen",
            ".pi",
            ".omp",
            ".grok",
            ".cursor",
            ".minimax",
        ] {
            let p = home.join(path);
            if state.as_ref() != Some(&p) {
                hidden.push(p)
            }
        }
        for path in hidden.clone() {
            if let Ok(real) = path.canonicalize()
                && real != path
            {
                hidden.push(real)
            }
        }
        for dir in [&project, &temporary].into_iter().chain(state.as_ref()) {
            if dir.parent().is_none()
                || home.starts_with(dir)
                || hidden
                    .iter()
                    .any(|q| dir.starts_with(q) || q.starts_with(dir))
            {
                return Err("Выберите отдельный каталог проекта вне защищённых папок".into());
            }
        }
        if state
            .as_ref()
            .is_some_and(|p| project.starts_with(p) || p.starts_with(&project))
        {
            return Err("Рабочая папка пересекается с профилем агента".into());
        }
        Ok(Self {
            project,
            temporary,
            hidden,
            state,
        })
    }
    fn rule_paths(&self) -> impl Iterator<Item = &PathBuf> {
        [&self.project, &self.temporary]
            .into_iter()
            .chain(self.state.as_ref())
    }
    fn mac(&self) -> Result<Vec<String>, String> {
        let mut policy = String::from("(version 1)\n(allow default)\n(deny file-write*)\n");
        for path in self.rule_paths() {
            policy.push_str(&format!(
                "(allow file-write* (subpath \"{}\"))\n",
                text(path)?
            ))
        }
        policy.push_str(r#"(allow file-write* (literal "/dev/null") (literal "/dev/zero") (literal "/dev/ptmx") (literal "/dev/dtracehelper") (regex #"^/dev/tty[^/]*$") (regex #"^/dev/fd/"))
(deny signal)
(allow signal (target same-sandbox))
(deny lsopen)
(deny appleevent-send)
(deny user-preference-write)
(deny network-outbound (remote unix-socket))
(allow network-outbound (remote unix-socket (path-literal "/private/var/run/mDNSResponder")))
(allow network-outbound (remote unix-socket (path-literal "/private/var/run/syslog")))
(deny file-write* (regex #"/[.]git(/|$)") (regex #"/[.](claude|codex|opencode)/(settings([.]local)?[.]json|config[.]toml|hooks(/|$))"))
"#);
        policy.push_str(&format!(
            "(allow network-outbound (remote unix-socket (subpath \"{}\")))\n",
            text(&self.temporary)?
        ));
        for p in &self.hidden {
            policy.push_str(&format!(
                "(deny file-read* file-write* (subpath \"{}\"))\n",
                text(p)?
            ))
        }
        if let Some(s) = &self.state {
            for rel in [
                "config.toml",
                "hooks.json",
                "settings.json",
                "settings.local.json",
                "hooks",
                "agents",
                "plugins",
            ] {
                policy.push_str(&format!(
                    "(deny file-write* (subpath \"{}\"))\n",
                    text(&s.join(rel))?
                ))
            }
        }
        Ok(vec!["-p".to_owned(), policy])
    }
    fn linux(&self) -> Result<Vec<String>, String> {
        let mut args: Vec<_> = [
            "--die-with-parent",
            "--new-session",
            "--unshare-pid",
            "--unshare-ipc",
            "--unshare-uts",
            "--ro-bind",
            "/",
            "/",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/run/user",
        ]
        .map(str::to_owned)
        .into();
        for p in self.rule_paths() {
            let name = text(p)?;
            args.extend(["--bind".into(), name.clone(), name])
        }
        for p in &self.hidden {
            if p.is_dir() {
                args.extend(["--tmpfs".into(), text(p)?])
            } else if p.is_file() {
                args.extend(["--ro-bind".into(), "/dev/null".into(), text(p)?])
            }
        }
        for root in self.rule_paths() {
            for rel in [
                ".git",
                ".claude",
                ".codex",
                ".opencode",
                "config.toml",
                "settings.json",
                "hooks.json",
                "settings.local.json",
                "hooks",
                "agents",
                "plugins",
            ] {
                let p = root.join(rel);
                if p.exists() {
                    if p.is_symlink() {
                        return Err("Нельзя защитить символическую ссылку".into());
                    }
                    let v = text(&p)?;
                    args.extend(["--ro-bind".into(), v.clone(), v]);
                }
            }
        }
        args.extend(["--chdir".into(), text(&self.project)?, "--".into()]);
        Ok(args)
    }
}
pub fn wrap(
    opts: &mut tty::Options,
    program: &Path,
    args: Vec<String>,
    state: Option<&Path>,
) -> Result<(tty::Shell, TempDir), String> {
    if !available() {
        return Err("Изоляция агента недоступна. Запуск отменён.".into());
    }
    let tmp = tempfile::Builder::new()
        .prefix("canvas-session-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let dirs = directories::BaseDirs::new().ok_or("Нет домашней папки")?;
    let paths = Paths::new(
        opts.working_directory.as_deref().ok_or("Нет проекта")?,
        tmp.path(),
        dirs.home_dir(),
        state,
    )?;
    let mut params = vec![ISOLATE_ARG.into()];
    params.extend(if cfg!(target_os = "macos") {
        paths.mac()?
    } else {
        paths.linux()?
    });
    params.push(text(program)?);
    params.extend(args);
    for k in ["TMPDIR", "TEMP", "TMP"] {
        opts.env.insert(k.into(), text(&paths.temporary)?);
    }
    opts.env.insert(
        "CANVASTTY_ISOLATION".into(),
        "Права записи ограничены рабочей папкой, состоянием CLI и временной папкой запуска.".into(),
    );
    let path = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok((tty::Shell::new(text(&path)?, params), tmp))
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn paths_and_boundaries() {
        let home = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let project = home.path().join("project");
        fs::create_dir(&project).unwrap();
        assert!(Paths::new(home.path(), temp.path(), home.path(), None).is_err());
        assert!(Paths::new(&project, temp.path(), home.path(), Some(&project)).is_err());
        assert!(text(Path::new("/path/with\"quote")).is_err());
        assert!(!safe_env("OPENAI_API_KEY"));
        assert!(!safe_env("SSH_AUTH_SOCK"));
        let paths = Paths::new(&project, temp.path(), home.path(), None).unwrap();
        #[cfg(windows)]
        let paths = {
            assert!(!available());
            assert!(paths.mac().is_err() && paths.linux().is_err());
            Paths {
                project: "/home/example/project".into(),
                temporary: "/tmp/qa".into(),
                hidden: vec!["/home/example/.ssh".into()],
                state: None,
            }
        };
        assert!(
            paths
                .linux()
                .unwrap()
                .contains(&"--unshare-pid".to_string())
        );
        assert!(paths.mac().unwrap()[1].contains("(deny file-write*)"));
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[cfg_attr(
        target_os = "linux",
        ignore = "requires bubblewrap and a kernel allowing unprivileged namespaces"
    )]
    #[test]
    fn real_sandbox() {
        let home = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let project = home.path().join("work");
        fs::create_dir_all(project.join(".git")).unwrap();
        fs::create_dir_all(home.path().join(".ssh")).unwrap();
        fs::write(home.path().join(".ssh/probe"), "not-a-key").unwrap();
        let paths = Paths::new(&project, temp.path(), home.path(), None).unwrap();
        let args = if cfg!(target_os = "linux") {
            paths.linux()
        } else {
            paths.mac()
        }
        .unwrap();
        let r=Command::new(executable().unwrap()).args(args).args(["/bin/sh","-c",r#"printf ok > "$1/ok" && printf ok > "$2/ok" && ! cat "$3/.ssh/probe" && ! touch "$3/no" && ! touch "$1/.git/config""#,"fixture"]).arg(&project).arg(temp.path()).arg(home.path()).output().unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        assert_eq!(fs::read(project.join("ok")).unwrap(), b"ok");
        assert!(!home.path().join("no").exists());
        assert!(!project.join(".git/config").exists())
    }
}
