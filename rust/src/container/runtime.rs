use super::*;
use crate::{
    session::{Session, tty},
    workspace::{Card, Workspace, launcher},
};
use eframe::egui::Context;
use serde_json::Value;
use std::{
    collections::HashMap,
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub struct Job<T> {
    result: mpsc::Receiver<Result<T, String>>,
    stop: Arc<AtomicBool>,
}
impl<T: Send + 'static> Job<T> {
    pub(super) fn spawn(
        ctx: &Context,
        task: impl FnOnce(&AtomicBool) -> Result<T, String> + Send + 'static,
    ) -> Self {
        let (tx, result) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::default());
        let cancel = stop.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = task(&cancel);
            if tx.send(result).is_ok() {
                ctx.request_repaint();
            }
        });
        Self { result, stop }
    }
    pub(super) fn take(&self) -> Option<Result<T, String>> {
        match self.result.try_recv() {
            Ok(response) => Some(response),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err("Container client interrupted".into())),
        }
    }
}
impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release)
    }
}
pub type Preparation = Job<(String, tty::Options, Option<String>)>;

struct Client {
    executable: PathBuf,
    cwd: PathBuf,
    prefix: Vec<String>,
    env: HashMap<String, String>,
}
fn local_path(s: &str) -> bool {
    s.is_empty() || absolute(s) && Path::new(s).is_absolute()
}
impl Client {
    fn new(target: &Target, dir: PathBuf) -> Result<Self, String> {
        if !matches!(target.engine.as_str(), "openshell" | "podman")
            || !local_path(&target.runtime_dir)
            || !local_path(&target.startup)
            || !dir.is_absolute()
            || !dir.is_dir()
        {
            return Err("Invalid local container path".into());
        }
        let executable =
            launcher(&target.engine).ok_or_else(|| format!("Missing {} client", target.engine))?;
        let mut env = HashMap::new();
        for key in [
            "HOME",
            "USER",
            "LOGNAME",
            "PATH",
            "LANG",
            "LC_ALL",
            "LC_CTYPE",
            "TERM",
            "COLORTERM",
            "XDG_RUNTIME_DIR",
            "XDG_CONFIG_HOME",
            "XDG_STATE_HOME",
            "XDG_DATA_HOME",
            "DBUS_SESSION_BUS_ADDRESS",
            "SystemRoot",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "TEMP",
            "TMP",
        ] {
            if let Ok(value) = std::env::var(key) {
                env.insert(key.into(), value);
            }
        }
        env.insert("TERM".into(), "xterm-256color".into());
        let mut prefix = vec![];
        if !target.runtime_dir.is_empty() {
            let root = Path::new(&target.runtime_dir);
            let local = |name: &str| root.join(name).to_string_lossy().into_owned();
            for (key, name) in [
                ("XDG_CONFIG_HOME", "config"),
                ("XDG_STATE_HOME", "state"),
                ("XDG_DATA_HOME", "data"),
            ] {
                env.insert(key.into(), local(name));
            }
            if target.engine == "openshell" {
                env.insert("OPENSHELL_LOCAL_TLS_DIR".into(), local("tls"));
            } else {
                env.insert("TMPDIR".into(), local("tmp"));
                for (flag, sub) in [
                    ("--root", "storage"),
                    ("--runroot", "run"),
                    ("--tmpdir", "tmp"),
                    ("--network-config-dir", "networks"),
                ] {
                    prefix.extend([
                        flag.to_string(),
                        root.join("podman").join(sub).to_string_lossy().into_owned(),
                    ]);
                }
            }
        }
        Ok(Self {
            executable,
            cwd: dir,
            prefix,
            env,
        })
    }

    fn select(&mut self, target: &Target) {
        if target.engine == "openshell" {
            for (flag, v) in [
                ("--gateway", &target.gateway),
                ("--workspace", &target.workspace),
            ] {
                if !v.is_empty() {
                    self.prefix.extend([flag.to_string(), v.to_owned()]);
                }
            }
        }
    }

    fn run(
        &self,
        argv: &[&str],
        start: Option<&Path>,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> Result<String, String> {
        if stop.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Err("Container request cancelled".into());
        }
        let mut cmd = if let Some(path) = start {
            let mut cmd = Command::new(path);
            cmd.current_dir(path.parent().ok_or("Invalid program path")?)
                .stdout(Stdio::null());
            cmd
        } else {
            let mut cmd = Command::new(&self.executable);
            cmd.args(&self.prefix)
                .args(argv)
                .current_dir(&self.cwd)
                .stdout(Stdio::piped());
            cmd
        };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        // Client diagnostics may include credentials. Only pass validated, bounded fields to the UI.
        let mut child = cmd
            .env_clear()
            .envs(&self.env)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Cannot launch container client")?;
        let output = child.stdout.take().map(|stdout| {
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let mut text = String::new();
                let _ = tx.send(
                    stdout
                        .take(2_097_153)
                        .read_to_string(&mut text)
                        .ok()
                        .filter(|n| *n <= 2_097_152)
                        .map(|_| text),
                );
            });
            rx
        });
        loop {
            if stop.load(Ordering::Acquire) || Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Container request timed out or was cancelled".into());
            }
            if let Some(status) = child.try_wait().map_err(|_| "Cannot wait for client")? {
                if !status.success() {
                    return Err("Container service unavailable".into());
                }
                return match output {
                    None => Ok(String::new()),
                    Some(rx) => rx
                        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .ok()
                        .flatten()
                        .ok_or_else(|| "Invalid client response".into()),
                };
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
    fn options(mut self, target: &Target, id: &str, agent: Vec<String>) -> tty::Options {
        self.prefix.extend(exec_args(target, id, agent));
        let mut opts = tty::Options {
            working_directory: Some(self.cwd),
            ..Default::default()
        };
        #[cfg(windows)]
        {
            opts.clear_env = true;
            opts.env = self.env;
            opts.shell = Some(tty::Shell::new(
                self.executable.to_string_lossy().into_owned(),
                self.prefix,
            ));
        }
        #[cfg(unix)]
        {
            let mut args = vec!["-i".to_owned()];
            args.extend(self.env.into_iter().map(|(k, v)| format!("{k}={v}")));
            args.push(self.executable.to_string_lossy().into_owned());
            args.extend(self.prefix);
            opts.shell = Some(tty::Shell::new("/usr/bin/env".into(), args));
        }
        opts
    }
}

pub(super) fn exec_args(target: &Target, id: &str, agent: Vec<String>) -> Vec<String> {
    let mut args = if target.engine == "openshell" {
        [
            "sandbox",
            "exec",
            "--name",
            &target.name,
            "--tty",
            "--workdir",
            &target.workdir,
            "--",
        ]
        .map(str::to_owned)
        .to_vec()
    } else {
        ["exec", "-it", "--workdir", &target.workdir, id]
            .map(str::to_owned)
            .to_vec()
    };
    args.extend(agent);
    args
}

#[derive(Default)]
pub(super) struct Inventory {
    pub gateways: Vec<String>,
    pub workspaces: Vec<String>,
    pub gateway: String,
    pub workspace: String,
    pub containers: Vec<(String, String)>,
}
fn clean(v: &Value) -> &str {
    v.as_str().filter(|s| valid_name(s)).unwrap_or_default()
}
fn list(
    resource: &str,
    scope: &str,
    read: &mut impl FnMut(&[&str]) -> Result<Value, String>,
) -> Result<Vec<(String, String)>, String> {
    let field = match resource {
        "workspace" => "workspaces",
        "sandbox" => "sandboxes",
        _ => return Err("Invalid resource".into()),
    };
    let mut rows = vec![];
    let mut names = std::collections::HashSet::new();
    let mut tokens = std::collections::HashSet::new();
    let mut token = String::new();
    let mut legacy = false;
    for offset in (0..10000).step_by(100) {
        let cursor = offset.to_string();
        let old = [
            resource, "list", "-o", "json", "--limit", "100", "--offset", &cursor,
        ];
        let page = if legacy {
            read(&old)?
        } else {
            let mut args = vec![resource, "list", "-o", "json", "--page-size", "100"];
            if !token.is_empty() {
                args.extend(["--page-token", &token]);
            }
            match read(&args) {
                Ok(page) => page,
                // Older OpenShell versions accepted limit/offset and emitted unwrapped arrays.
                Err(_) if offset == 0 => {
                    legacy = true;
                    read(&old)?
                }
                Err(e) => return Err(e),
            }
        };
        if page.is_array() {
            legacy = true;
        }
        let batch = if legacy {
            page.as_array()
        } else {
            page[field].as_array()
        }
        .filter(|rows| rows.len() <= 100)
        .ok_or("Invalid inventory")?;
        let before = rows.len();
        for row in batch {
            let name = clean(&row["name"]);
            if !name.is_empty()
                && (resource == "workspace" || row["workspace"] == scope)
                && names.insert(name.to_owned())
            {
                rows.push((name.to_owned(), clean(&row["phase"]).to_owned()));
            }
        }
        if legacy {
            if batch.len() < 100 || rows.len() == before {
                return Ok(rows);
            }
        } else {
            let next = match page.get("next_page_token") {
                None | Some(Value::Null) => "",
                Some(v) => v.as_str().ok_or("Invalid page token")?,
            };
            if next.is_empty() {
                return Ok(rows);
            }
            if next.len() > 4096
                || next.starts_with('-')
                || next.chars().any(char::is_control)
                || !tokens.insert(next.to_owned())
            {
                return Err("Invalid or repeated page token".into());
            }
            token = next.into();
        }
    }
    Err("Too many inventory pages".into())
}
pub(super) fn inventory(target: &Target, stop: &AtomicBool) -> Result<Inventory, String> {
    if [&target.gateway, &target.workspace]
        .iter()
        .any(|s| !s.is_empty() && !valid_name(s))
    {
        return Err("Invalid connection".into());
    }
    let mut client = Client::new(
        target,
        directories::BaseDirs::new()
            .ok_or("Home unavailable")?
            .home_dir()
            .into(),
    )?;
    let mut out = Inventory::default();
    let deadline = Instant::now() + Duration::from_secs(20);
    let read = |c: &Client, args: &[&str]| -> Result<Value, String> {
        let text = c.run(
            args,
            None,
            stop,
            deadline.min(Instant::now() + Duration::from_secs(8)),
        )?;
        serde_json::from_str(&text).map_err(|_| "Invalid inventory".into())
    };
    if target.engine == "podman" {
        for row in read(&client, &["ps", "--all", "--format", "json"])?
            .as_array()
            .ok_or("Invalid Podman inventory")?
        {
            let names = &row["Names"];
            let name = clean(names.get(0).unwrap_or(names));
            if !name.is_empty() {
                out.containers
                    .push((name.to_owned(), clean(&row["State"]).to_owned()));
            }
        }
        return Ok(out);
    }
    let gateway_list = read(&client, &["gateway", "list", "-o", "json"])?;
    let gateways = gateway_list.as_array().ok_or("Invalid gateway inventory")?;
    out.gateways = gateways
        .iter()
        .map(|row| clean(&row["name"]))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    out.gateway = target.gateway.clone();
    if out.gateway.is_empty() {
        if let Some(row) = gateways
            .iter()
            .find(|row| row["active"] == true && !clean(&row["name"]).is_empty())
        {
            out.gateway = clean(&row["name"]).to_owned()
        } else if out.gateways.len() == 1 {
            out.gateway.clone_from(&out.gateways[0])
        }
    }
    if out.gateway.is_empty() {
        return Ok(out);
    }
    client
        .prefix
        .extend(["--gateway".into(), out.gateway.clone()]);
    match list("workspace", "", &mut |args| read(&client, args)) {
        Ok(rows) => out.workspaces = rows.into_iter().map(|row| row.0).collect(),
        Err(e) if target.workspace.is_empty() => return Err(e),
        Err(_) => {}
    }
    out.workspace = target.workspace.clone();
    if out.workspace.is_empty() && out.workspaces.len() == 1 {
        out.workspace.clone_from(&out.workspaces[0])
    }
    if out.workspace.is_empty() {
        return Ok(out);
    }
    client
        .prefix
        .extend(["--workspace".into(), out.workspace.clone()]);
    out.containers = list("sandbox", &out.workspace, &mut |args| read(&client, args))?;
    Ok(out)
}

fn inspect(target: &Target, text: &str) -> Option<(String, String)> {
    let (id, state) = if target.engine == "openshell" {
        let row = serde_json::from_str::<Value>(text).ok()?;
        if row["name"] != target.name
            || (!target.workspace.is_empty() && row["workspace"] != target.workspace)
        {
            return None;
        }
        (
            row["id"].as_str()?.to_owned(),
            row["phase"].as_str()?.to_ascii_lowercase(),
        )
    } else {
        let mut words = text.split_whitespace();
        (words.next()?.to_owned(), words.next()?.to_ascii_lowercase())
    };
    (instance(&id) && valid_name(&state)).then_some((id, state))
}

fn ensure(
    target: &Target,
    stop: &AtomicBool,
    mut run: impl FnMut(&[&str], Option<&Path>, u64) -> Result<String, String>,
) -> Result<String, String> {
    let os = target.engine == "openshell";
    if os && !target.startup.is_empty() && run(&["gateway", "info"], None, 8).is_err() {
        if stop.load(Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        run(&[], Some(Path::new(&target.startup)), 45).map_err(|_| "Cannot start the gateway")?;
    }
    let mut expected = target.instance.clone();
    let mut started = false;
    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline && !stop.load(Ordering::Acquire) {
        let output = if os {
            run(&["sandbox", "get", &target.name, "-o", "json"], None, 8)
        } else {
            run(
                &[
                    "container",
                    "inspect",
                    "--format",
                    "{{.ID}} {{.State.Status}}",
                    &target.name,
                ],
                None,
                8,
            )
        };
        let (id, state) = output
            .ok()
            .and_then(|text| inspect(target, &text))
            .ok_or("Cannot inspect container. Check the profile and service.")?;
        if !expected.is_empty() && expected != id {
            return Err("The container was replaced. Open a new card for this instance.".into());
        }
        if state == if os { "ready" } else { "running" } {
            return Ok(id);
        }
        if !started
            && (state == "stopped"
                || !os && matches!(state.as_str(), "created" | "configured" | "exited"))
        {
            if stop.load(Ordering::Acquire) {
                break;
            }
            expected.clone_from(&id);
            if os {
                run(&["sandbox", "start", &target.name], None, 75)?;
            } else {
                run(&["start", &id], None, 75)?;
            }
            started = true;
        } else if matches!(state.as_str(), "provisioning" | "starting" | "stopping") {
            expected.clone_from(&id);
            thread::sleep(Duration::from_millis(500));
        } else {
            return Err("The container is not ready".into());
        }
    }
    Err("Container start cancelled or timed out".into())
}

pub(super) fn prepare(
    ctx: &Context,
    target: &Target,
    dir: &Path,
    agent: Vec<String>,
    pi_app: Option<String>,
) -> Preparation {
    let target = target.clone();
    let cwd = dir.to_owned();
    Job::spawn(ctx, move |stop| {
        let mut client = Client::new(&target, cwd)?;
        client.select(&target);
        // A second simultaneous launch must re-check state before issuing another start.
        static START: Mutex<()> = Mutex::new(());
        let _guard = START.lock().map_err(|_| "Client unavailable")?;
        let id = ensure(&target, stop, |args, start, seconds| {
            client.run(
                args,
                start,
                stop,
                Instant::now() + Duration::from_secs(seconds),
            )
        })?;
        let opts = client.options(&target, &id, agent);
        Ok((id, opts, pi_app))
    })
}

impl Card {
    pub fn prepare_container(&mut self, ctx: &Context, resume: bool, observe: bool) {
        let Some(target) = &self.target else { return };
        if !target.valid() || target.kind != self.kind || !target.host_path(&self.dir) {
            self.error = "Профиль не совпадает с проектом".into();
            return;
        }
        let id = resume.then(|| self.thread.as_deref().unwrap_or(""));
        let fork = self.options.fork_pi;
        let plan = if self.kind == 8 {
            match pi::Plan::new(id, self.restart.empty_pi.as_deref(), fork, observe) {
                Ok(plan) => Some(plan),
                Err(e) => {
                    self.error = e;
                    return;
                }
            }
        } else {
            None
        };
        match target.command(&self.options, id, plan.as_ref()) {
            Ok(args) => {
                self.error.clear();
                self.options.fork_pi = false;
                let channel = plan.and_then(|p| {
                    self.restart.empty_pi = p.empty.then(|| p.id.clone());
                    self.thread = Some(p.id);
                    p.app
                });
                self.preparing = Some(Box::new(crate::workspace::Starting::Container(prepare(
                    ctx, target, &self.dir, args, channel,
                ))));
            }
            Err(e) => self.error = e,
        }
    }
}
impl Workspace {
    pub fn poll_containers(&mut self, ctx: &Context) -> bool {
        let mut changed = false;
        for card in &mut self.cards {
            let Some(crate::workspace::Starting::Container(task)) = card.preparing.as_deref()
            else {
                continue;
            };
            let rect = card.rect();
            let Some(target) = &mut card.target else {
                card.preparing = None;
                continue;
            };
            if !target.matches_profile(&self.targets)
                || card.restart.parent.is_some()
                    && (self.prefs["agentControlEnabled"] != true || !target.allow_agents)
            {
                card.preparing = None;
                card.error = "Профиль был изменён или удалён".into();
                changed = true;
                continue;
            }
            let Some(response) = task.take() else {
                continue;
            };
            card.preparing = None;
            changed = true;
            match response.and_then(|(id, opts, pi_app)| {
                if !target.host_path(&card.dir) {
                    return Err("The project folder changed".into());
                }
                let size = crate::screen::size(
                    crate::workspace::body(rect, crate::workspace::HEADER, 1., &self.prefs),
                    self.font,
                );
                let source = pi_app
                    .filter(|_| self.prefs["agentLifecycleHooksEnabled"] == true)
                    .map_or(
                        crate::session::Source::Local(0),
                        crate::session::Source::ContainerPi,
                    );
                let screen = (
                    self.history,
                    crate::screen::Palette::from_prefs(&self.prefs),
                );
                let s = Session::start_with_screen(ctx, opts, size, screen, None, source, None)
                    .map_err(|e| e.to_string())?;
                Ok((id, s))
            }) {
                Ok((id, mut s)) => {
                    target.instance = id;
                    s.queued = card.options.initial.take();
                    card.session = Some(s);
                    card.restart.running = true;
                    card.error.clear();
                }
                Err(e) => card.error = e,
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inspect_start_and_pin_identity() {
        let target = Target {
            engine: "podman".into(),
            name: "box".into(),
            ..Default::default()
        };
        let mut calls = vec![];
        let id = ensure(&target, &AtomicBool::default(), |args, _, _| {
            calls.push(args.join(" "));
            Ok(match calls.len() {
                1 => "id1 exited",
                2 => "",
                _ => "id1 running",
            }
            .into())
        })
        .unwrap();
        assert_eq!(id, "id1");
        assert_eq!(calls[1], "start id1");
        let t = Target {
            instance: id,
            ..target
        };
        assert!(
            ensure(&t, &AtomicBool::default(), |_, _, _| Ok(
                "id2 running".into()
            ))
            .is_err()
        );
    }
    #[test]
    fn gateway_and_sandbox_scope() {
        let t = Target {
            gateway: "gw".into(),
            workspace: "demo".into(),
            startup: "/service".into(),
            name: "test".into(),
            ..Default::default()
        };
        let mut n = 0;
        let id = ensure(&t, &AtomicBool::default(), |args, program, _| {
            n += 1;
            if n == 1 {
                assert_eq!(args, ["gateway", "info"]);
                return Err("not ready".into());
            }
            if n == 2 {
                assert_eq!(program, Some(Path::new("/service")));
                assert!(args.is_empty());
                return Ok(String::new());
            }
            Ok(r#"{"name":"test","workspace":"demo","id":"box-id","phase":"READY"}"#.into())
        })
        .unwrap();
        assert_eq!(id, "box-id");
        assert!(
            inspect(
                &t,
                r#"{"workspace":"other","name":"test","id":"box-id","phase":"ready"}"#
            )
            .is_none()
        );
        assert!(
            inspect(
                &t,
                r#"{"workspace":"demo","name":"test","id":"--bad","phase":"ready"}"#
            )
            .is_none()
        );
    }
    #[test]
    fn scope_and_names_in_inventory() {
        let mut calls = 0;
        let rows = list("sandbox", "demo", &mut |_| {
            calls += 1;
            Ok(Value::Array(vec![
                serde_json::json!({"name":"one","workspace":"demo","phase":"Ready"}),
                serde_json::json!({"name":"two","workspace":"hidden"}),
                serde_json::json!({"name":"--bad","workspace":"demo"}),
            ]))
        })
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(rows, vec![("one".into(), "Ready".into())]);
    }
    #[test]
    fn cli_page_tokens_are_opaque_and_scoped_to_the_requested_workspace() {
        use serde_json::json;
        let mut step = 0;
        let entries=list("sandbox","qa",&mut |args|{
            step+=1;
            match step{
                1=>{assert_eq!(args,["sandbox","list","-o","json","--page-size","100"]);
                    Ok(json!({"sandboxes":[{"name":"one","workspace":"qa","phase":"ready"},{"name":"ignored","workspace":"elsewhere"}],"next_page_token":"next=cursor"}))},
                2=>{assert_eq!(&args[6..],["--page-token","next=cursor"]);
                    Ok(json!({"sandboxes":[{"name":"two","workspace":"qa","phase":"stopped"}],"next_page_token":""}))},
                _=>panic!("unexpected extra page")
            }
        }).unwrap();
        assert_eq!(
            entries,
            vec![
                ("one".into(), "ready".into()),
                ("two".into(), "stopped".into())
            ]
        );
        let mut count = 0;
        assert!(
            list("workspace", "", &mut |_| {
                count += 1;
                Ok(json!({"workspaces":[],"next_page_token":"same"}))
            })
            .is_err()
        );
        assert_eq!(count, 2);
        let mut old = 0;
        let legacy = list("workspace", "", &mut |args| {
            old += 1;
            if old == 1 {
                return Err("Unknown --page-size".into());
            }
            assert_eq!(&args[4..], ["--limit", "100", "--offset", "0"]);
            Ok(json!([{"name":"legacy"}]))
        })
        .unwrap();
        assert_eq!(legacy[0].0, "legacy");
    }
}
