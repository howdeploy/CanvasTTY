use super::*;
use crate::{control::redact, manifest};
use serde::Deserialize;
use std::{collections::HashMap, fs, io::Write, path::PathBuf, sync::mpsc};
const REFUSED: &str = "Plugin launch settings are invalid";
const MISSING: &str = "Plugin launch service changed or was disabled. Review the launch options.";
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Reply {
    env: BTreeMap<String, String>,
    secret_env: BTreeMap<String, String>,
    args: Vec<String>,
    files: Vec<File>,
    third_party_model: bool,
    refuse: Option<Refusal>,
}
#[derive(Deserialize)]
struct Refusal {
    reason: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct File {
    rel_path: String,
    content: String,
}

#[derive(Default)]
pub(crate) struct Prepared {
    pub env: HashMap<String, String>,
    pub account_home: Option<(PathBuf, PathBuf)>,
    pub args: Vec<String>,
    pub restrict_auto: bool,
    directory: Option<tempfile::TempDir>,
    pub(in crate::plugins) masks: Vec<redact::Mask>,
    pub(crate) secret_names: Vec<String>,
}

impl Prepared {
    pub(crate) fn hold_until_exit(&self) -> bool {
        self.directory.is_some() || !self.masks.is_empty()
    }
    pub(crate) fn modifies(&self) -> bool {
        !self.env.is_empty() || !self.args.is_empty() || self.hold_until_exit()
    }
}
pub(in crate::plugins) fn variable(key: &str) -> bool {
    let name = key.to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 128
        && !name.as_bytes()[0].is_ascii_digit()
        && name
            .bytes()
            .all(|v| v.is_ascii_uppercase() || v == b'_' || v.is_ascii_digit())
        && !["CANVASTTY_", "ELECTRON_", "DYLD_", "LD_", "GIT_CONFIG_"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
        && !matches!(
            name.as_str(),
            "NODE_OPTIONS"
                | "PATH"
                | "TERM"
                | "COLORTERM"
                | "SHELL"
                | "COMSPEC"
                | "BASH_ENV"
                | "ENV"
                | "ZDOTDIR"
        )
}

fn controlled(provider: &str, value: &str) -> bool {
    let arg = value.to_ascii_lowercase();
    let flag = arg.split('=').next().unwrap_or_default();
    if arg.contains("dangerously")
        || arg.contains("bypass")
        || matches!(
            flag,
            "--full-auto"
                | "--approve-for-me"
                | "--ask-for-approval"
                | "--sandbox"
                | "--permission-mode"
                | "--approval-mode"
                | "--force"
                | "--approve-mcps"
                | "--always-approve"
                | "--auto"
                | "--agent"
                | "--mode"
                | "--plan"
                | "--yolo"
                | "--continue"
                | "--resume"
                | "--session"
                | "--last"
                | "--conversation"
                | "--fork-session"
                | "--allow-all"
                | "--yes"
                | "--trust"
                | "--no-confirm"
                | "--skip-confirmation"
                | "--skip-permissions"
                | "--"
        )
    {
        return true;
    }
    if matches!(
        (provider, flag),
        ("claude" | "qwen" | "cursor", "-c" | "-r")
            | ("qwen", "-y")
            | ("cursor", "-f")
            | ("opencode", "-c" | "-s" | "--server" | "--standalone")
            | ("codex", "-a" | "-s" | "resume" | "fork" | "exec")
            | (
                "claude",
                "--bare"
                    | "--safe-mode"
                    | "--allowedtools"
                    | "--allowed-tools"
                    | "--permission-prompt-tool"
                    | "--permission-prompts"
                    | "--settings"
            )
    ) {
        return true;
    }
    let part = arg
        .strip_prefix("--config=")
        .or_else(|| arg.strip_prefix("-c"))
        .unwrap_or(&arg);
    if let Some((key, _)) = part.split_once('=')
        && ([
            "approval_policy",
            "approvals_reviewer",
            "sandbox_mode",
            "sandbox_workspace_write",
        ]
        .iter()
        .any(|s| key.contains(s))
            || key.trim().starts_with("hooks"))
    {
        return true;
    }
    false
}

fn expand_path(value: String, dir: &str, windows: bool) -> String {
    // cmd.exe's TYPE treats a slash as a switch even for a quoted absolute path.
    if windows
        && let Some((before, rel)) = value.split_once("{launchFiles}/")
        && file_path(rel)
    {
        return format!("{before}{dir}\\{}", rel.replace('/', "\\"));
    }
    value.replace("{launchFiles}", dir)
}

fn file_path(path: &str) -> bool {
    path.split('/').count() <= 4
        && path.split('/').all(|s| {
            (1..=64).contains(&s.len())
                && !s.bytes().all(|b| b == b'.')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}

struct Input {
    plugin: String,
    data_root: Option<PathBuf>,
    chosen: bool,
    vault: Option<PathBuf>,
    value: Value,
}
impl Input {
    fn apply(self, provider: &str, run: &mut Prepared) -> Result<(), String> {
        let reply = if self.value.is_null() {
            Reply::default()
        } else {
            serde_json::from_value::<Reply>(self.value).map_err(|_| REFUSED)?
        };
        if let Some(refusal) = reply.refuse {
            let note = refusal.reason.replace(char::is_control, " ");
            return Err(format!(
                "{} · {}",
                self.plugin,
                redact::masked_tail(note.trim(), 240)
            ));
        }
        let modifies = !reply.files.is_empty()
            || !reply.args.is_empty()
            || !reply.env.is_empty()
            || !reply.secret_env.is_empty();
        if !self.chosen && modifies {
            return Err("An unselected launch policy may only refuse or tighten the launch".into());
        }
        if reply.env.len() > 32
            || reply.secret_env.len() > 16
            || reply.args.len() > 32
            || reply.files.len() > 16
            || reply.files.iter().map(|f| f.content.len()).sum::<usize>() > 256 * 1024
        {
            return Err(REFUSED.into());
        }
        if reply.args.iter().any(|s| {
            s.is_empty()
                || s.encode_utf16().count() > 1024
                || s.chars().any(char::is_control)
                || controlled(provider, s)
        }) {
            return Err("A plugin tried to change a protected launch argument".into());
        }
        let mut directory = None;
        if !reply.files.is_empty() {
            if !manifest::valid_id(&self.plugin, 80) {
                return Err(REFUSED.into());
            }
            if run.directory.is_none() {
                let mut builder = tempfile::Builder::new();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    builder.permissions(fs::Permissions::from_mode(0o700));
                }
                run.directory = Some(
                    builder
                        .prefix("ct-launch-")
                        .tempdir()
                        .map_err(|e| e.to_string())?,
                );
            }
            let root = run.directory.as_ref().unwrap().path().join(&self.plugin);
            for file in reply.files {
                if !file_path(&file.rel_path) {
                    return Err(REFUSED.into());
                }
                let dst = root.join(&file.rel_path);
                fs::create_dir_all(dst.parent().ok_or(REFUSED)?).map_err(|e| e.to_string())?;
                let mut open = fs::OpenOptions::new();
                open.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    open.mode(0o600);
                }
                open.open(dst)
                    .and_then(|mut f| f.write_all(file.content.as_bytes()))
                    .map_err(|e| e.to_string())?;
            }
            directory = Some(root.to_str().ok_or(REFUSED)?.to_owned());
        }
        let expand = |s: String| match &directory {
            Some(dir) => expand_path(s, dir, cfg!(windows)),
            None => s,
        };
        let mut add = |key: String, s: String| -> Result<(), String> {
            if !variable(&key) || s.len() > 8192 || s.contains('\0') {
                return Err(REFUSED.into());
            }
            if run.env.keys().any(|old| {
                if cfg!(windows) {
                    old.eq_ignore_ascii_case(&key)
                } else {
                    old == &key
                }
            }) {
                return Err(format!("Duplicate plugin environment variable {key}"));
            }
            run.env.insert(key, s);
            Ok(())
        };
        for (key, s) in reply.env {
            let value = expand(s);
            let expected = match provider {
                "grok" => "GROK_HOME",
                "kimi" => "KIMI_CODE_HOME",
                _ => "",
            };
            if (key == expected || cfg!(windows) && key.eq_ignore_ascii_case(expected))
                && let Some(base) = &self.data_root
            {
                run.account_home = Some((base.clone(), PathBuf::from(&value)));
            }
            add(key, value)?;
        }
        for (key, name) in reply.secret_env {
            let value = services::secret(
                self.vault
                    .as_deref()
                    .ok_or("Missing permission for the plugin secret store")?,
                "secrets.get",
                &json!({"key":name}),
            )?;
            let value = value
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("Required plugin secret is missing")?;
            let mask = redact::register(value).ok_or("Unable to mask plugin secret")?;
            run.masks.push(mask);
            run.secret_names.push(key.clone());
            add(key, value.to_owned())?;
        }
        run.args.extend(reply.args.into_iter().map(expand));
        run.restrict_auto |= reply.third_party_model;
        Ok(())
    }
}

struct Task {
    plugin: String,
    service: String,
    stamp: String,
    credentials: bool,
    options: Option<Value>,
    reply: Option<services::Ticket>,
    completed: bool,
}
pub(crate) struct Pending {
    tasks: Vec<Task>,
    values: Vec<Input>,
    start: Instant,
    end: Option<mpsc::Receiver<Result<Prepared, String>>>,
    restoring: bool,
    pub resume: bool,
    pub previous_thread: Option<String>,
}

impl Pending {
    pub fn new(card: &Card, packs: &[Pack], restoring: bool) -> Result<Option<Self>, String> {
        let mut tasks = Vec::new();
        let provider = APPS[card.kind].to_ascii_lowercase();
        let requested = &card.options.plugins;
        if requested.len() > 16 {
            return Err(REFUSED.into());
        }
        for pack in packs {
            let Some((decl, id)) = service(pack, &provider) else {
                continue;
            };
            let plugin = pack.manifest["id"].as_str().ok_or(REFUSED)?;
            let options = requested
                .get(plugin)
                .map(|o| decl.normalize(o))
                .transpose()?;
            if options.is_some() && decl.fields.is_empty() {
                return Err(REFUSED.into());
            }
            if options.is_some() || decl.policy {
                tasks.push(Task {
                    plugin: plugin.into(),
                    service: id.into(),
                    stamp: pack.native.clone().ok_or(MISSING)?,
                    credentials: pack.credential_api,
                    options,
                    reply: None,
                    completed: false,
                });
            }
        }
        if tasks.iter().filter(|v| v.options.is_some()).count() != requested.len() {
            return Err(MISSING.into());
        }
        if tasks.is_empty() {
            return Ok(None);
        }
        tasks.sort_by(|a, b| a.plugin.cmp(&b.plugin));
        Ok(Some(Self {
            tasks,
            values: vec![],
            start: Instant::now(),
            end: None,
            restoring,
            resume: card.explicit_resume,
            previous_thread: card.thread.clone(),
        }))
    }
    pub fn poll(
        &mut self,
        ctx: &Context,
        card: &Card,
        packs: &[Pack],
    ) -> Result<Option<Prepared>, String> {
        if self.start.elapsed() >= TIMEOUT {
            return Err("Launch service did not answer in 5 seconds".into());
        }
        let provider = APPS[card.kind].to_ascii_lowercase();
        if packs.iter().any(|p| {
            service(p, &provider).is_some_and(|(spec, _)| {
                spec.policy && !self.tasks.iter().any(|t| p.manifest["id"] == t.plugin)
            })
        }) {
            return Err(MISSING.into());
        }
        for task in &mut self.tasks {
            let pack = packs
                .iter()
                .find(|p| {
                    p.enabled
                        && p.manifest["id"] == task.plugin
                        && p.native.as_ref() == Some(&task.stamp)
                        && p.credential_api == task.credentials
                })
                .ok_or(MISSING)?;
            if task.completed {
                continue;
            }
            if task.reply.is_none() && pack.runtime.running(&task.service) {
                let options = &card.options;
                let profile = if options.profile.is_empty() {
                    "normal"
                } else {
                    &options.profile
                };
                let mut data = json!({"sessionId":card.id.to_string(),"provider":provider,"profile":profile,"role":card.role(),
                    "cwd":card.dir.to_str().ok_or(REFUSED)?,"restoring":self.restoring,"resume":self.resume,
                    "chosen":task.options.is_some(),"options":task.options.as_ref().unwrap_or(&json!({})),"environment":card.options.environment.as_ref().map(|e|json!({"pluginId":e["pluginId"],"kind":e["kind"]}))});
                if let Some(parent) = card.restart.parent {
                    data["parentSessionId"] = json!(parent.to_string());
                }
                task.reply = Some(pack.runtime.request(
                    &task.service,
                    "canvastty.launch.prepare",
                    &data,
                    TIMEOUT,
                )?);
            }
            let Some(ticket) = &task.reply else { continue };
            let value = match ticket.try_recv() {
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => return Err(MISSING.into()),
                Ok(answer) => answer?,
            };
            let vault = if pack.credential_api && services::permission(pack, "secrets") {
                pack.runtime.store()
            } else {
                None
            };
            self.values.push(Input {
                plugin: task.plugin.clone(),
                data_root: pack.runtime.data_dir(),
                chosen: task.options.is_some(),
                vault,
                value,
            });
            task.completed = true;
            task.reply = None;
        }
        if self.end.is_none() && self.tasks.iter().all(|t| t.completed) {
            let mut inputs = std::mem::take(&mut self.values);
            inputs.sort_by(|a, b| a.plugin.cmp(&b.plugin));
            let (tx, rx) = mpsc::sync_channel(1);
            self.end = Some(rx);
            let wake = ctx.clone();
            std::thread::spawn(move || {
                let mut prepared = Prepared::default();
                let result = inputs
                    .into_iter()
                    .try_for_each(|input| input.apply(&provider, &mut prepared));
                let _ = tx.send(result.map(|()| prepared));
                wake.request_repaint();
            });
        }
        if let Some(rx) = &self.end {
            match rx.try_recv() {
                Ok(v) => return v.map(Some),
                Err(TryRecvError::Disconnected) => return Err(MISSING.into()),
                Err(TryRecvError::Empty) => (),
            }
        }
        ctx.request_repaint_after(Duration::from_millis(35));
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input(chosen: bool, value: Value) -> Input {
        Input {
            plugin: "org.test".into(),
            data_root: None,
            chosen,
            vault: None,
            value,
        }
    }
    #[test]
    fn contributor_home_is_resolved_only_when_a_profile_adapter_needs_it() {
        for (provider, key) in [("kimi", "KIMI_CODE_HOME"), ("grok", "GROK_HOME")] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("plugin-data/org.test");
            crate::profile::private::create_user_dirs(&root).unwrap();
            let dir = root.join("accounts/sample");
            let mut chosen = input(true, json!({"env":{(key):dir}}));
            chosen.data_root = Some(root);
            let mut run = Prepared::default();
            chosen.apply(provider, &mut run).unwrap();
            assert!(
                !dir.exists(),
                "preparing the environment should not create account folders"
            );
            assert_eq!(run.env[key], dir.to_str().unwrap());
            let kind = if provider == "kimi" { 4 } else { 6 };
            assert_eq!(
                crate::control::runtime_hooks::home(kind, "", run.account_home.as_ref()).unwrap(),
                Some(dir)
            );
        }
    }
    #[test]
    fn no_silent_policy_override_and_no_credential_or_core_changes() {
        let mut result = Prepared::default();
        input(false, Value::Null)
            .apply("claude", &mut result)
            .unwrap();
        input(false, json!({"thirdPartyModel":true}))
            .apply("claude", &mut result)
            .unwrap();
        assert!(result.restrict_auto);
        assert!(
            input(false, json!({"env":{"ANY":"x"}}))
                .apply("claude", &mut result)
                .is_err()
        );
        for v in [
            json!({"unknown":1}),
            json!({"refuse":{"reason":"denied"}}),
            json!({"args":["--permission-mode"]}),
            json!({"args":["--settings","{}"]}),
            json!({"secretEnv":{"KEY":"missing"}}),
            json!({"env":{"PATH":"."}}),
            json!({"files":[{"relPath":"../../file","content":"no"}]}),
            json!({"files":[{"relPath":"same","content":"a"},{"relPath":"same","content":"b"}]}),
        ] {
            assert!(
                input(true, v)
                    .apply("claude", &mut Prepared::default())
                    .is_err()
            );
        }
    }
    #[test]
    fn tokenized_paths_use_native_separators_and_leave_other_text_intact() {
        let value = "--settings={launchFiles}/conf/one.txt";
        assert_eq!(
            expand_path(value.into(), r"C:\Workspace temp", true),
            r"--settings=C:\Workspace temp\conf\one.txt"
        );
        assert_eq!(
            expand_path(value.into(), "/tmp/path", false),
            "--settings=/tmp/path/conf/one.txt"
        );
        assert_eq!(
            expand_path("https://local.invalid/path".into(), "C:", true),
            "https://local.invalid/path"
        );
    }
    #[test]
    fn run_files_do_not_survive_a_declined_or_completed_launch() {
        let mut prepared = Prepared::default();
        input(true,json!({"env":{"APP_PATH":"{launchFiles}/note.txt"},"args":["--verbose"],"files":[{"relPath":"note.txt","content":"hello"}]})).apply("claude",&mut prepared).unwrap();
        let file = PathBuf::from(&prepared.env["APP_PATH"]);
        assert_eq!(fs::read_to_string(&file).unwrap(), "hello");
        assert_eq!(prepared.args, ["--verbose"]);
        assert!(
            input(true, json!({"env":{"APP_PATH":"other"}}))
                .apply("claude", &mut prepared)
                .is_err()
        );
        drop(prepared);
        assert!(!file.exists());
    }
}
