//! A local terminal may host a Codex conversation without becoming a provider card.
//! Only the exact identity and cwd are persisted. No command-line or PTY parsing.
use crate::{cli, history, lifecycle, session::tty, workspace::Card};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

const DIRECTORY: &str = "CANVASTTY_RUST_SHELL_CODEX";
pub(crate) const INVOCATION: &str = "CANVASTTY_SHELL_CODEX_INVOCATION";
const ALIAS: &str = if cfg!(windows) { "codex.exe" } else { "codex" };
const ALIAS_HOST: &str = if cfg!(windows) {
    "codex.host.exe"
} else {
    ALIAS
};

fn install_alias(destination: &Path) -> io::Result<()> {
    let host = env::current_exe()?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(host, destination)
    }
    #[cfg(windows)]
    {
        use std::io::Write;
        link_or_copy(&host, &destination.with_file_name(ALIAS_HOST))?;
        // Non-MSVC builds load WebView2 from beside the executable, including the PTY alias.
        #[cfg(not(target_env = "msvc"))]
        {
            const LOADER: &str = "WebView2Loader.dll";
            link_or_copy(
                &host.with_file_name(LOADER),
                &destination.with_file_name(LOADER),
            )?;
        }
        // PowerShell waits for a console application, but immediately detaches a GUI one.
        fs::File::create_new(destination)?
            .write_all(include_bytes!(concat!(env!("OUT_DIR"), "/codex.exe")))
    }
}

#[cfg(windows)]
fn link_or_copy(source: &Path, destination: &Path) -> io::Result<()> {
    match fs::hard_link(source, destination) {
        // The application and the private TEMP directory can be on different drives.
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            let mut input = fs::File::open(source)?;
            let mut alias = fs::File::create_new(destination)?;
            io::copy(&mut input, &mut alias)?;
            Ok(())
        }
        result => result,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Nested {
    pub thread_id: String,
    pub cwd: String,
}
fn thread(value: &Value) -> Option<String> {
    let raw = value.as_str()?.trim_matches(' ');
    history::resume_args(1, raw).map(|[_, id]| id)
}
fn valid_cwd(text: &str) -> bool {
    let bytes = text.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\');
    (text.starts_with('/') || drive || text.starts_with(r"\\"))
        && text.encode_utf16().count() <= 4096
        && !text.chars().any(|c| c.is_ascii_control())
}
pub(crate) fn normalize(value: &Value) -> Option<Nested> {
    let thread_id = thread(&value["threadId"])?;
    let cwd = value["cwd"].as_str().filter(|s| valid_cwd(s))?.to_owned();
    Some(Nested { thread_id, cwd })
}
pub(crate) fn deserialize<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Nested>, D::Error> {
    Ok(normalize(&Value::deserialize(d)?))
}

// A local process cannot choose the program or provider settings by sending an event.
// These arguments are made once by the host, before this PTY gets a private PATH.
#[derive(Serialize, Deserialize)]
struct Plan {
    program: PathBuf,
    hooks: Vec<String>,
}
pub(crate) struct Tracker {
    pub(crate) events: Option<std::sync::Weak<crate::session::Events>>,
    plan: Plan,
    restore: Option<Nested>,
    active: Option<String>,
    current: Option<Nested>,
    dirty: bool,
}
impl Tracker {
    fn new(plan: Plan, restore: Option<Nested>) -> Self {
        Self {
            events: None,
            plan,
            restore,
            active: None,
            current: None,
            dirty: false,
        }
    }
    pub(crate) fn message(&mut self, v: &Value) -> Option<Value> {
        if self.events.as_ref().is_some_and(|events| {
            events
                .upgrade()
                .is_none_or(|e| e.closed.load(std::sync::atomic::Ordering::Acquire))
        }) {
            return None;
        }
        let id = thread(&v["invocationId"])?;
        let event = v["event"].as_str()?;
        if event == "ShellCodexCli" && self.restore.is_none() {
            return Some(json!({"program":self.plan.program,"hooks":[]}));
        }
        if event == "ShellCodexStart" {
            let resume = self.restore.is_some();
            if let Some(saved) = &self.restore
                && (thread(&v["resume"]).as_deref() != Some(&saved.thread_id)
                    || v["cwd"].as_str().is_none_or(|p| {
                        !valid_cwd(p) || !same_directory(Path::new(p), Path::new(&saved.cwd))
                    }))
            {
                return None;
            }
            self.restore = None;
            self.active = Some(id);
            self.current = None;
            self.dirty = true;
            return Some(
                json!({"program":self.plan.program,"hooks":self.plan.hooks,"restore":resume}),
            );
        }
        if self.active.as_deref() != Some(&id) {
            return None;
        }
        match event {
            "ShellCodexEnd" | "SessionEnd" => {
                self.active = None;
                self.current = None;
                self.dirty = true;
            }
            "CodexThreadSaved" if self.current.is_some() => {}
            "CodexThreadSaved" | "SessionStart" | "UserPromptSubmit" | "PermissionRequest"
            | "PostToolUse" | "Stop" => {
                let nested = normalize(v)?;
                if self.current.as_ref() != Some(&nested) {
                    self.current = Some(nested);
                    self.dirty = true;
                }
            }
            _ => return None,
        }
        Some(json!({"ok":true}))
    }
    pub(crate) fn take(&mut self) -> Option<Option<Nested>> {
        std::mem::take(&mut self.dirty).then(|| self.current.clone())
    }
}

fn same_directory(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(),b.canonicalize()),(Ok(x),Ok(y)) if x==y)
}
fn alias_dir(parent: &Path) -> bool {
    parent
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("canvastty-shell-codex-"))
}
#[cfg(windows)]
pub(crate) fn alias_title(title: &str) -> bool {
    let path = Path::new(title);
    path.parent().is_some_and(alias_dir)
        && path.file_name().is_some_and(|name| {
            name.eq_ignore_ascii_case(ALIAS) || name.eq_ignore_ascii_case(ALIAS_HOST)
        })
}
fn program_name(path: &Path) -> bool {
    #[cfg(unix)]
    {
        path.file_name().is_some_and(|s| s == "codex")
    }
    #[cfg(windows)]
    {
        path.file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case("codex"))
            && (cli::batch(path)
                || path.extension().is_some_and(|e| {
                    e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("com")
                }))
    }
}
fn provider(prefs: &Value, dir: &Path) -> Option<PathBuf> {
    let program = cli::provider_program(prefs, "codex", None)?;
    let parent = program.parent()?;
    if !program.is_absolute()
        || alias_dir(parent)
        || same_directory(parent, dir)
        || !program_name(&program)
        || program.canonicalize().ok()? == env::current_exe().ok()?.canonicalize().ok()?
    {
        return None;
    }
    Some(program)
}
fn local_dir(nested: &Nested) -> Result<&Path, String> {
    let dir = Path::new(&nested.cwd);
    if !dir.is_absolute()
        || nested.cwd.starts_with(r"\\")
        || nested.cwd.starts_with("//")
        || !dir.is_dir()
    {
        return Err("Каталог сохранённой сессии Codex недоступен".into());
    }
    Ok(dir)
}
fn scoped_path(
    base: &std::ffi::OsStr,
    dir: &Path,
    prepend: bool,
) -> io::Result<std::ffi::OsString> {
    let paths = env::split_paths(base).filter(|p| p != dir);
    env::join_paths(prepend.then_some(dir.to_owned()).into_iter().chain(paths))
        .map_err(io::Error::other)
}

pub(crate) struct Observer {
    watch: lifecycle::Watch,
    #[cfg(unix)]
    _private: tempfile::TempDir,
}
impl Observer {
    pub(crate) fn bind(&self, events: &std::sync::Arc<crate::session::Events>) {
        self.watch.bind_shell(std::sync::Arc::downgrade(events))
    }
    pub fn attach(
        ctx: &Context,
        opts: &mut tty::Options,
        prefs: &Value,
        restore: Option<&Nested>,
    ) -> Result<Option<Self>, String> {
        // Never resolve a live account's CLI during tests or a visual check.
        let testing = cfg!(test)
            || *crate::profile::TESTING
            || cfg!(feature = "visual-tests")
                && env::args_os()
                    .nth(1)
                    .is_some_and(|s| s.to_string_lossy().ends_with("-checks"));
        let dir = if let Some(n) = restore {
            local_dir(n)?
        } else {
            opts.working_directory
                .as_deref()
                .ok_or("Не задан каталог терминала")?
        };
        let program = (!testing).then(|| provider(prefs, dir)).flatten();
        let Some(program) = program else {
            return if restore.is_some() {
                Err("Для продолжения диалога нужен доступный локальный Codex".into())
            } else {
                Ok(None)
            };
        };
        let mut hooks = vec!["--no-daemon".into()];
        crate::guard::install(
            1,
            dir,
            &mut hooks,
            &mut HashMap::new(),
            crate::guard::Hooks {
                protect: false,
                lifecycle: true,
                capture: false,
                review: None,
            },
        )?;
        Self::prepare(ctx, opts, Plan { program, hooks }, restore.cloned())
            .map(Some)
            .map_err(|e| e.to_string())
    }
    fn prepare(
        ctx: &Context,
        opts: &mut tty::Options,
        plan: Plan,
        restore: Option<Nested>,
    ) -> io::Result<Self> {
        let mut builder = tempfile::Builder::new();
        builder.prefix("canvastty-shell-codex-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let private = builder.tempdir()?;
        let path = private.path().join(ALIAS);
        install_alias(&path)?;
        let mut vars = HashMap::new();
        let watch = lifecycle::Watch::shell(ctx, &mut vars, Tracker::new(plan, restore.clone()))?;
        let mut receipt = fs::OpenOptions::new();
        receipt.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            receipt.mode(0o600);
        }
        // The capability is never placed in the ordinary shell's environment.
        serde_json::to_writer(receipt.open(private.path().join("session.json"))?, &vars)?;
        let base = opts
            .env
            .get("PATH")
            .map(std::ffi::OsString::from)
            .or_else(|| env::var_os("PATH"))
            .unwrap_or_default();
        let path_value = scoped_path(&base, private.path(), true)?
            .into_string()
            .map_err(|_| io::Error::other("Non-UTF8 PATH"))?;
        let directory = private
            .path()
            .to_str()
            .ok_or_else(|| io::Error::other("Non-UTF8 directory"))?;
        if let Some(nested) = restore {
            let args = history::resume_args(1, &nested.thread_id)
                .ok_or_else(|| io::Error::other("Missing Codex identity"))?;
            opts.working_directory = Some(PathBuf::from(&nested.cwd));
            opts.env.insert("PWD".into(), nested.cwd);
            opts.shell = Some(tty::Shell::new(
                path.to_string_lossy().into_owned(),
                args.into(),
            ));
        }
        opts.env.insert("PATH".into(), path_value);
        opts.env.insert(DIRECTORY.into(), directory.to_owned());
        #[cfg(windows)]
        {
            opts.alias_dir = Some(private);
        }
        Ok(Self {
            watch,
            #[cfg(unix)]
            _private: private,
        })
    }
}

impl Card {
    pub(crate) fn remember_terminal_origin(&mut self) {
        if self.kind == 0
            && (self.options.controlled || self.options.local_client || self.plugin_owner.is_some())
        {
            self.restart.shared_terminal = true;
            self.restart.nested_codex = None;
        }
    }
    pub(crate) fn local_terminal(&self) -> bool {
        self.kind == 0
            && !self.restart.shared_terminal
            && !self.options.controlled
            && !self.options.local_client
            && self.target.is_none()
            && self.options.environment.is_none()
            && self.plugin_owner.is_none()
            && self.options.account.is_empty()
            && self.options.plugins.is_empty()
            && self.options.lineage.is_none()
            && self.restart.parent.is_none()
    }
    pub(crate) fn poll_shell_codex(&mut self) -> bool {
        if !self.local_terminal() {
            return self.restart.nested_codex.take().is_some();
        }
        let Some(s) = self.session.as_mut() else {
            return false;
        };
        let update = s.shell_codex.as_ref().and_then(|o| o.watch.take_shell());
        if s.closed() {
            s.shell_codex = None;
        }
        let Some(update) = update else {
            return false;
        };
        let changed = self.restart.nested_codex != update;
        self.restart.nested_codex = update;
        changed
    }
}

fn invocation() -> io::Result<String> {
    let mut b = [0; 16];
    getrandom::fill(&mut b).map_err(io::Error::other)?;
    b[6] = (b[6] & 15) | 64;
    b[8] = (b[8] & 63) | 128;
    let s = hex::encode(b);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &s[..8],
        &s[8..12],
        &s[12..16],
        &s[16..20],
        &s[20..]
    ))
}
fn interactive(args: &[String]) -> bool {
    let mut it = args.iter().map(String::as_str);
    while let Some(arg) = it.next() {
        let (flag, value) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        match flag {
            "--model" | "-m" | "-C" | "--cd" | "-p" | "--profile" | "-c" | "--config" | "-a"
            | "--ask-for-approval" | "-s" | "--sandbox" | "-i" | "--image" | "--add-dir"
            | "--enable" | "--disable" | "--local-provider" => {
                if value.or_else(|| it.next()).is_none_or(str::is_empty) {
                    return false;
                }
            }
            "--no-daemon" | "--no-alt-screen" | "--search" | "--oss" | "--approve-for-me"
            | "--strict-config" | "--worktree"
                if value.is_none() => {}
            "resume" | "fork" if value.is_none() => {
                return !it
                    .take_while(|s| *s != "--")
                    .any(|s| matches!(s, "--help" | "-h"));
            }
            "--" => return true,
            // A quoted initial prompt is a single argument. It never crosses the socket.
            _ if !arg.starts_with('-') && arg.contains(char::is_whitespace) => return true,
            _ => return false,
        }
    }
    true
}

#[cfg(unix)]
fn prompt() -> io::Result<Command> {
    let program = env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|path| {
            path.is_file()
                && path.parent().is_some_and(|d| {
                    matches!(
                        d.to_str(),
                        Some("/usr/bin" | "/bin" | "/usr/local/bin" | "/opt/homebrew/bin")
                    )
                })
                && matches!(
                    path.file_name().and_then(|v| v.to_str()),
                    Some("bash" | "zsh" | "fish" | "sh" | "dash" | "ksh")
                )
        })
        .unwrap_or_else(|| {
            PathBuf::from(if cfg!(target_os = "macos") {
                "/bin/zsh"
            } else {
                "/bin/sh"
            })
        });
    let mut command = Command::new(program);
    if cfg!(all(not(test), target_os = "macos")) {
        command.arg("-l");
    }
    command.arg("-i");
    Ok(command)
}
#[cfg(windows)]
fn prompt() -> io::Result<Command> {
    let mut command = if let Some(p) = env::var_os("SystemRoot")
        .map(PathBuf::from)
        .map(|p| p.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .filter(|p| p.is_absolute() && p.is_file())
    {
        let mut c = Command::new(p);
        c.args(["-NoLogo", "-NoProfile"]);
        c
    } else {
        let mut c = Command::new(
            cli::command_prompt().ok_or_else(|| io::Error::other("No interactive shell"))?,
        );
        c.arg("/d");
        c
    };
    command.env_remove(INVOCATION);
    Ok(command)
}
fn wait(mut child: std::process::Child) -> io::Result<i32> {
    // The foreground CLI receives Ctrl+C directly through its own terminal.
    #[cfg(unix)]
    let previous = unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 1);
    }
    let result = child.wait();
    #[cfg(unix)]
    if previous != libc::SIG_ERR {
        unsafe {
            libc::signal(libc::SIGINT, previous);
        }
    }
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0);
    }
    Ok(result?.code().unwrap_or(130))
}
fn invoke(dir: &Path, args: Vec<String>) -> io::Result<i32> {
    if !dir.is_absolute()
        || !alias_dir(dir)
        || !fs::symlink_metadata(dir)?.is_dir()
        || dir.join(ALIAS_HOST).canonicalize()? != env::current_exe()?.canonicalize()?
    {
        return Err(io::Error::other("Unrecognized Codex launch"));
    }
    let receipt = crate::material_text::regular(&dir.join("session.json"))
        .and_then(|f| crate::material_text::read(f, 16 * 1024))
        .map_err(io::Error::other)?;
    let channel: HashMap<String, String> = serde_json::from_slice(&receipt)?;
    let id = invocation()?;
    let observe = interactive(&args);
    let resume = if let [cmd, thread] = args.as_slice()
        && cmd == "resume"
    {
        history::resume_args(1, thread).map(|[_, id]| id)
    } else {
        None
    };
    let response = lifecycle::shell_message(
        &channel,
        json!({
            "event":if observe{"ShellCodexStart"}else{"ShellCodexCli"},"invocationId":id,
            "cwd":env::current_dir()?.to_str().filter(|s|valid_cwd(s)),"resume":resume
        }),
    )?;
    let restore = response["restore"] == true;
    let plan: Plan = serde_json::from_value(response)?;
    let launch = || -> io::Result<i32> {
        let program = &plan.program;
        if !program.is_absolute()
            || !program.is_file()
            || program.starts_with(dir)
            || !program_name(program)
        {
            return Err(io::Error::other("Invalid Codex executable"));
        }
        let mut command_args = plan.hooks;
        if args.iter().any(|s| s == "--no-daemon") {
            command_args.retain(|s| s != "--no-daemon")
        }
        command_args.extend(args);
        let mut child = cli::child(program, &command_args)?;
        child.env_remove(DIRECTORY).env_remove(INVOCATION).env(
            "PATH",
            scoped_path(&env::var_os("PATH").unwrap_or_default(), dir, false)?,
        );
        if observe {
            lifecycle::scope_shell(&channel, &mut child)?;
            child.env(INVOCATION, &id);
        }
        wait(child.spawn()?)
    };
    let status = launch();
    if observe {
        let _ =
            lifecycle::shell_message(&channel, json!({"event":"ShellCodexEnd","invocationId":id}));
    }
    if restore {
        if status.is_err() {
            eprintln!("CanvasTTY · Codex could not start");
        }
        let mut shell = prompt()?;
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            return Err(shell.exec());
        }
        #[cfg(windows)]
        {
            return wait(shell.spawn()?);
        }
    }
    status
}
pub(crate) fn dispatch() -> Option<i32> {
    let dir = PathBuf::from(env::var_os(DIRECTORY)?);
    let mut argv = env::args_os();
    if !Path::new(&argv.next()?)
        .file_name()?
        .eq_ignore_ascii_case(ALIAS_HOST)
    {
        return None;
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
    let args = argv
        .map(|s| {
            s.into_string()
                .map_err(|_| io::Error::other("Non-UTF8 argument"))
        })
        .collect::<io::Result<Vec<_>>>();
    Some(
        args.and_then(|args| invoke(&dir, args))
            .unwrap_or_else(|_| {
                eprintln!("CanvasTTY · Scoped Codex launch unavailable");
                1
            }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Workspace, session::Session};
    use alacritty_terminal::event::WindowSize;
    use std::time::{Duration, Instant};
    const FIRST: &str = "00000001-aaaa-4444-8000-222222222222";
    const NEXT: &str = "00000002-aaaa-4444-8000-222222222222";
    const THREAD: &str = "aaaaaaaa-aaaa-4444-8000-111111111111";
    fn dummy() -> Plan {
        Plan {
            program: PathBuf::from("/registered/codex"),
            hooks: vec!["--no-daemon".into()],
        }
    }
    fn signal(event: &str, id: &str, thread: &str) -> Value {
        json!({"event":event,"invocationId":id,"threadId":thread,"cwd":"/project"})
    }
    #[test]
    fn descriptor_keeps_only_exact_identity_and_absolute_cwd() {
        for cwd in ["/tmp/папка ' $(literal)", "C:\\папка с пробелом"] {
            let raw = json!({"threadId":THREAD.to_ascii_uppercase(),"cwd":cwd,"command":"never","prompt":"never","argv":["--last"]});
            assert_eq!(
                serde_json::to_value(normalize(&raw).unwrap()).unwrap(),
                json!({"threadId":THREAD,"cwd":cwd})
            );
        }
        for raw in [
            json!({"threadId":THREAD,"cwd":"relative"}),
            json!({"threadId":"--last","cwd":"/tmp"}),
            json!({"threadId":THREAD,"cwd":"/tmp\nunsafe"}),
            json!({"threadId":format!("{THREAD};x"),"cwd":"/tmp"}),
            json!({"threadId":THREAD,"cwd":format!("/{}","a".repeat(4096))}),
            json!({"threadId":null,"cwd":"/tmp"}),
        ] {
            assert!(normalize(&raw).is_none());
            let record =
                serde_json::from_value::<crate::reopen::Record>(json!({"nestedCodex":raw}))
                    .unwrap();
            assert!(record.nested_codex.is_none());
        }
    }
    #[test]
    fn late_hooks_from_previous_launch_cannot_replace_or_reopen_the_current_thread() {
        let mut tracker = Tracker::new(dummy(), None);
        assert!(
            tracker
                .message(&signal("ShellCodexStart", "bad", THREAD))
                .is_none()
        );
        assert!(
            tracker
                .message(&signal("SessionStart", FIRST, THREAD))
                .is_none()
        );
        for (id, thread) in [(FIRST, NEXT), (NEXT, THREAD)] {
            tracker
                .message(&signal("ShellCodexStart", id, thread))
                .unwrap();
            assert_eq!(tracker.take(), Some(None));
            tracker
                .message(&signal("SessionStart", id, thread))
                .unwrap();
            assert_eq!(tracker.take().flatten().unwrap().thread_id, thread)
        }
        for event in [
            "SessionEnd",
            "ShellCodexEnd",
            "Stop",
            "SessionStart",
            "CodexThreadSaved",
        ] {
            assert!(tracker.message(&signal(event, FIRST, FIRST)).is_none());
        }
        tracker
            .message(&signal("CodexThreadSaved", NEXT, FIRST))
            .unwrap();
        assert_eq!(tracker.current.as_ref().unwrap().thread_id, THREAD);
        assert!(tracker.take().is_none());
        tracker
            .message(&signal("SessionEnd", NEXT, THREAD))
            .unwrap();
        assert_eq!(tracker.take(), Some(None));
        assert!(tracker.message(&signal("Stop", NEXT, THREAD)).is_none());
        assert!(tracker.current.is_none());
        tracker.events = Some(std::sync::Weak::new());
        assert!(
            tracker
                .message(&signal("ShellCodexStart", FIRST, THREAD))
                .is_none()
        );
    }
    #[test]
    fn scoped_lifecycle_never_guesses_a_session_or_leaks_between_terminals() {
        let mut a = HashMap::new();
        let mut b = HashMap::new();
        let ctx = Context::default();
        let left = lifecycle::Watch::shell(&ctx, &mut a, Tracker::new(dummy(), None)).unwrap();
        let right = lifecycle::Watch::shell(&ctx, &mut b, Tracker::new(dummy(), None)).unwrap();
        let send =
            |event: &str, thread: &str| lifecycle::shell_message(&a, signal(event, FIRST, thread));
        send("ShellCodexStart", THREAD).unwrap();
        assert!(send("SessionStart", "unknown").is_err());
        assert_eq!(left.take_shell(), Some(None));
        send("CodexThreadSaved", THREAD).unwrap();
        assert_eq!(left.take_shell().flatten().unwrap().thread_id, THREAD);
        assert!(right.take_shell().is_none());
        send("ShellCodexEnd", THREAD).unwrap();
        assert_eq!(left.take_shell(), Some(None));
        assert!(send("Stop", THREAD).is_err());
        drop(left);
        assert!(send("ShellCodexStart", THREAD).is_err());
    }
    #[test]
    fn imported_metadata_is_limited_to_local_terminals_and_continue_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let mut w = Workspace::default();
        w.prefs["sessionRestoreMode"] = json!("continue");
        let nested = json!({"threadId":THREAD,"cwd":tmp.path(),"command":"do not store"});
        let rows=[("terminal","live","running"),("codex","agent","running"),("terminal","closed","exited")].map(
            |(provider,id,state)|json!({"provider":provider,"id":id,"profile":"normal","cwd":tmp.path(),
                "lastState":state,"threadId":FIRST,"nestedCodex":nested,"position":{"x":0,"y":0},"size":{"width":650,"height":450}}));
        let ids = w.import_records(&rows, true).unwrap();
        let card = &w.cards[0];
        assert_eq!(card.kind, 0);
        assert!(card.thread.is_none());
        assert_eq!(
            card.restart.nested_codex.as_ref().unwrap().thread_id,
            THREAD
        );
        assert!(w.cards[1].restart.nested_codex.is_none());
        assert_eq!(w.cards[1].thread.as_deref(), Some(FIRST));
        assert!(!w.cards[2].restart.running);
        assert!(w.plan().contains(&(ids["live"], true)));
        let file = tmp.path().join("workspace.json");
        w.save(&file).unwrap();
        let saved = fs::read_to_string(&file).unwrap();
        assert!(saved.contains("nestedCodex") && !saved.contains("do not store"));
        let mut w = Workspace::load(&file).unwrap();
        assert_eq!(
            w.cards[0].restart.nested_codex.as_ref().unwrap().thread_id,
            THREAD
        );
        w.prefs["sessionRestoreMode"] = json!("reopen");
        assert!(w.plan().contains(&(ids["live"], false)));
        w.prefs["sessionRestoreMode"] = json!("off");
        assert!(w.plan().is_empty());
        let card = &mut w.cards[0];
        card.options.environment = Some(json!({"pluginId":"other"}));
        assert!(!card.local_terminal());
        assert!(card.poll_shell_codex());
        assert!(card.restart.nested_codex.is_none());
    }
    #[test]
    fn guest_and_local_client_controls_stay_out_of_the_observer_after_restart() {
        for (controlled, client) in [(true, false), (false, true)] {
            let dir = tempfile::tempdir().unwrap();
            let mut w = Workspace::default();
            w.prefs["sessionRestoreMode"] = json!("continue");
            let row = json!({"id":"test","provider":"terminal","cwd":dir.path(),"profile":"normal",
                "nestedCodex":{"threadId":THREAD,"cwd":dir.path()}});
            w.import_records(&[row], true).unwrap();
            let card = &mut w.cards[0];
            assert!(card.local_terminal());
            card.options.controlled = controlled;
            card.options.local_client = client;
            card.remember_terminal_origin();
            assert!(!card.local_terminal() && card.restart.nested_codex.is_none());
            let path = dir.path().join("workspace.json");
            w.save(&path).unwrap();
            let w = Workspace::load(&path).unwrap();
            assert!(w.cards[0].restart.shared_terminal && !w.cards[0].local_terminal());
        }
    }
    #[test]
    fn interactive_commands_only_and_no_recursive_path_override() {
        for args in [
            vec![],
            vec!["resume", THREAD],
            vec!["--model", "example"],
            vec!["--cd", "/project", "resume", THREAD],
            vec!["--approve-for-me", "resume", THREAD],
            vec!["--model=mock", "resume", THREAD],
            vec!["--cd=/project", "resume", THREAD],
            vec!["fork", "--", "--help"],
        ] {
            assert!(interactive(
                &args.into_iter().map(str::to_owned).collect::<Vec<_>>()
            ));
        }
        for args in [
            ["--approve-for-me", "exec"],
            ["--model=mock", "exec"],
            ["resume", "--help"],
            ["fork", "-h"],
        ] {
            assert!(!interactive(&args.map(str::to_owned)));
        }
        for cmd in [
            "--version",
            "exec",
            "app-server",
            "mcp",
            "login",
            "review",
            "--help",
            "completion",
            "unrelated",
        ] {
            assert!(!interactive(&[cmd.into()]))
        }
        let tmp = tempfile::tempdir().unwrap();
        let base = env::join_paths([tmp.path().join("a"), tmp.path().join("b")]).unwrap();
        let scoped = scoped_path(&base, tmp.path(), true).unwrap();
        assert_eq!(env::split_paths(&scoped).next().unwrap(), tmp.path());
        assert_eq!(scoped_path(&scoped, tmp.path(), false).unwrap(), base);
    }

    #[test]
    fn private_alias_never_replaces_an_existing_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(ALIAS);
        fs::write(&path, b"existing").unwrap();
        assert!(install_alias(&path).is_err());
        assert_eq!(fs::read(path).unwrap(), b"existing");
    }

    #[cfg(all(windows, not(target_env = "msvc")))]
    #[test]
    fn private_alias_never_replaces_an_existing_loader() {
        let tmp = tempfile::tempdir().unwrap();
        let loader = tmp.path().join("WebView2Loader.dll");
        fs::write(&loader, b"existing").unwrap();
        assert!(install_alias(&tmp.path().join(ALIAS)).is_err());
        assert_eq!(fs::read(loader).unwrap(), b"existing");
    }

    // The test binary doubles as both private alias and fake provider in a temporary PTY.
    // Child mode never consults installed CLIs or account settings.
    #[test]
    fn exact_resume_returns_to_ordinary_terminal() {
        const FIXTURE: &str = "CANVASTTY_SYNTHETIC_SHELL_CWD";
        const NAME: &str = "shell_codex::tests::exact_resume_returns_to_ordinary_terminal";
        if let Some(dir) = env::var_os(FIXTURE) {
            let dir = PathBuf::from(dir);
            assert!(same_directory(&dir, &env::current_dir().unwrap()));
            if env::var_os(INVOCATION).is_some() {
                assert!(env::var_os(DIRECTORY).is_none());
                assert!(!env::split_paths(&env::var_os("PATH").unwrap()).any(|p| alias_dir(&p)));
                assert!(
                    env::args()
                        .collect::<Vec<_>>()
                        .ends_with(&["resume".to_owned(), THREAD.to_owned()])
                );
                let hook = |event: &str| {
                    lifecycle::provider_event(&json!({"hook_event_name":event,
                    "session_id":THREAD,"cwd":dir,"prompt":"do not store","last_assistant_message":"do not store"}))
                };
                hook("SessionStart").unwrap();
                hook("Stop").unwrap();
                io::stdin().read_line(&mut String::new()).unwrap();
                hook("SessionEnd").unwrap();
                assert!(hook("Stop").is_err());
                return;
            }
            let directory = PathBuf::from(env::var_os(DIRECTORY).unwrap());
            let status = invoke(&directory, vec!["resume".into(), THREAD.into()]).unwrap();
            assert_eq!(status, 0);
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().join("папка ' literal & space");
        fs::create_dir(&cwd).unwrap();
        let ctx = Context::default();
        let nested = Nested {
            thread_id: THREAD.into(),
            cwd: cwd.to_string_lossy().into_owned(),
        };
        let harness = vec![
            "--exact".to_owned(),
            NAME.to_owned(),
            "--nocapture".to_owned(),
        ];
        let mut options = tty::Options {
            working_directory: Some(tmp.path().to_owned()),
            ..Default::default()
        };
        options.env.insert(FIXTURE.into(), nested.cwd.clone());
        options
            .env
            .insert("HOME".into(), tmp.path().to_string_lossy().into_owned());
        #[cfg(unix)]
        {
            options.env.insert("SHELL".into(), "/bin/sh".into());
            options.env.insert("ENV".into(), String::new());
        }
        let program = tmp.path().join(ALIAS);
        install_alias(&program).unwrap();
        let observer = Observer::prepare(
            &ctx,
            &mut options,
            Plan {
                program,
                hooks: harness.clone(),
            },
            Some(nested.clone()),
        )
        .unwrap();
        assert_eq!(options.working_directory.as_deref(), Some(cwd.as_path()));
        let scope = PathBuf::from(&options.env[DIRECTORY]);
        assert!(scope.join(ALIAS).is_file());
        #[cfg(windows)]
        {
            assert!(scope.join(ALIAS_HOST).is_file());
            assert!(alias_title(scope.join(ALIAS).to_str().unwrap()));
            assert!(!alias_title(r"C:\Tools\codex.exe"));
        }
        #[cfg(all(windows, not(target_env = "msvc")))]
        assert!(scope.join("WebView2Loader.dll").is_file());
        let private = fs::read_to_string(scope.join("session.json")).unwrap();
        assert!(
            !private.contains(THREAD)
                && !private.contains("prompt")
                && !private.contains("program")
        );
        options.shell = Some(tty::Shell::new(
            scope.join(ALIAS).to_string_lossy().into_owned(),
            harness,
        ));
        let size = WindowSize {
            num_lines: 20,
            num_cols: 100,
            cell_width: 8,
            cell_height: 16,
        };
        let session = Session::start(&ctx, options, size, 50).unwrap();
        let until = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(Some(saved)) = observer.watch.take_shell() {
                assert_eq!(saved, nested);
                break;
            }
            assert!(
                !session.closed() && Instant::now() < until,
                "synthetic provider did not start"
            );
            std::thread::sleep(Duration::from_millis(15));
        }
        session.write("\r".into());
        loop {
            if observer.watch.take_shell() == Some(None) {
                break;
            }
            assert!(
                !session.closed() && Instant::now() < until,
                "synthetic provider did not release identity"
            );
            std::thread::sleep(Duration::from_millis(15));
        }
        #[cfg(unix)]
        session.write("printf 'ordinary-%s\\n' shell-pty\rexit\r".into());
        #[cfg(windows)]
        {
            let ready = Instant::now() + Duration::from_secs(15);
            while !session.visible_text(5000).ends_with('>') {
                assert!(
                    !session.closed() && Instant::now() < ready,
                    "No shell prompt"
                );
                std::thread::sleep(Duration::from_millis(15));
            }
            session.write("Write-Output ('ordinary-' + 'shell-pty')\rexit\r".into());
        }
        let until = Instant::now() + Duration::from_secs(15);
        while !session.closed() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(session.closed());
        assert!(session.visible_text(5000).contains("ordinary-shell-pty"));
        drop(observer);
        assert!(!scope.exists());
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "requires a freshly built application binary in CANVASTTY_TEST_APP"]
    fn manual_codex_via_real_alias_and_hook_entry_points() {
        use std::{io::Write, process::Stdio};
        const NAME: &str = "shell_codex::tests::manual_codex_via_real_alias_and_hook_entry_points";
        let app = PathBuf::from(env::var_os("CANVASTTY_TEST_APP").unwrap());
        assert!(app.is_absolute() && app.is_file());
        if env::var_os(INVOCATION).is_some() {
            assert!(env::var_os(DIRECTORY).is_none());
            assert!(
                env::args()
                    .collect::<Vec<_>>()
                    .ends_with(&["resume".to_owned(), THREAD.to_owned()])
            );
            let event = |what: &str| {
                let mut child = Command::new(&app)
                    .arg("--canvastty-event")
                    .stdin(Stdio::piped())
                    .spawn()
                    .unwrap();
                let msg = json!({"hook_event_name":what,"session_id":THREAD,"cwd":env::current_dir().unwrap()});
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(msg.to_string().as_bytes())
                    .unwrap();
                assert!(child.wait().unwrap().success());
            };
            event("SessionStart");
            io::stdin().read_line(&mut String::new()).unwrap();
            event("SessionEnd");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().join("local shell");
        fs::create_dir(&cwd).unwrap();
        let program = tmp.path().join(ALIAS);
        std::os::unix::fs::symlink(env::current_exe().unwrap(), &program).unwrap();
        let plan = Plan {
            program,
            hooks: vec![
                "--ignored".into(),
                "--exact".into(),
                NAME.into(),
                "--nocapture".into(),
            ],
        };
        let ctx = Context::default();
        let mut opts = tty::Options {
            shell: Some(tty::Shell::new("/bin/sh".into(), vec!["-i".into()])),
            working_directory: Some(cwd.clone()),
            ..Default::default()
        };
        for var in ["HOME", "PATH"] {
            opts.env
                .insert(var.into(), tmp.path().display().to_string());
        }
        opts.env.insert("ENV".into(), String::new());
        let obs = Observer::prepare(&ctx, &mut opts, plan, None).unwrap();
        let alias = obs._private.path().join(ALIAS);
        fs::remove_file(&alias).unwrap();
        std::os::unix::fs::symlink(&app, &alias).unwrap();
        let size = WindowSize {
            num_lines: 24,
            num_cols: 100,
            cell_width: 8,
            cell_height: 16,
        };
        let s = Session::start(&ctx, opts, size, 30).unwrap();
        obs.bind(&s.events);
        s.write(format!("[ \"$(command -v codex)\" = \"$CANVASTTY_RUST_SHELL_CODEX/codex\" ] || exit 91\rcodex resume {THREAD}\r"));
        let end = Instant::now() + Duration::from_secs(12);
        loop {
            if let Some(Some(thread)) = obs.watch.take_shell() {
                assert_eq!(thread.thread_id, THREAD);
                assert!(same_directory(Path::new(&thread.cwd), &cwd));
                break;
            }
            assert!(
                !s.closed() && Instant::now() < end,
                "manual Codex callback missing"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        s.write("\r".into());
        while obs.watch.take_shell() != Some(None) {
            assert!(
                !s.closed() && Instant::now() < end,
                "manual Codex callback still active"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        s.write("printf 'manual-%s\\n' returned\rexit\r".into());
        while !s.closed() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(s.closed() && s.visible_text(5000).contains("manual-returned"));
    }

    #[test]
    fn audit_quitting_before_next_frame_keeps_the_latest_nested_thread() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        let mut w = Workspace::default();
        w.prefs["sessionRestoreMode"] = json!("continue");
        w.prefs["confirmCloseWindow"] = json!(true);
        let mut card = crate::session::tests::agent_card(0);
        card.restart.running = true;
        let mut vars = HashMap::new();
        let observer = Observer {
            watch: lifecycle::Watch::shell(&ctx, &mut vars, Tracker::new(dummy(), None)).unwrap(),
            #[cfg(unix)]
            _private: tempfile::tempdir().unwrap(),
        };
        let session = card.session.as_mut().unwrap();
        observer.bind(&session.events);
        session.shell_codex = Some(observer);
        w.cards.push(card);
        let mut app =
            crate::Canvas::from_workspace(&ctx, w, path.clone(), false, String::new(), false);
        for event in ["ShellCodexStart", "SessionStart"] {
            lifecycle::shell_message(&vars, signal(event, FIRST, THREAD)).unwrap();
        }
        app.request_exit(&ctx, false);
        assert!(app.quitting && app.save_now());
        let saved = Workspace::load(&path).unwrap();
        assert!(saved.cards[0].restart.running);
        assert_eq!(
            saved.cards[0]
                .restart
                .nested_codex
                .as_ref()
                .unwrap()
                .thread_id,
            THREAD
        );
    }
}
