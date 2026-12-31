use crate::session::tty;
use crate::{container::Target, screen, session::Session};
use eframe::egui::*;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub const APPS: [&str; 17] = [
    "Terminal",
    "Codex",
    "Claude",
    "OpenCode",
    "Kimi",
    "Hermes",
    "Grok",
    "Qwen",
    "Pi",
    "Note",
    "Files",
    "OMP",
    "Cursor",
    "MiniMax",
    "Devin",
    "Antigravity",
    "Browser",
];
pub const NOTE: usize = 9;
pub const BROWSER: usize = 16;
pub const FILES: usize = 10;
pub const HEADER: f32 = 54.;

pub(crate) struct Spawn {
    pub opts: tty::Options,
    pub isolated: Option<tempfile::TempDir>,
    pub hooks: Option<tempfile::TempDir>,
    pub watch: Option<crate::lifecycle::Watch>,
    pub queued: Option<String>,
    pub bridge: Option<crate::control::bridge::Bridge>,
    pub channel: Option<crate::control::channel::Channel>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub extra: crate::plugins::launch::Prepared,
}

pub(crate) enum Starting {
    Local(std::sync::mpsc::Receiver<io::Result<Session>>, i64),
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    Environment(crate::plugins::environment::Pending),
    Container(crate::container::Preparation),
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    Plugins(crate::plugins::launch::Pending),
}

#[derive(Serialize, Deserialize)]
pub struct Card {
    pub id: u64,
    #[serde(default)]
    pub target: Option<Target>,
    #[serde(skip)]
    pub(crate) preparing: Option<Box<Starting>>,
    #[serde(default)]
    pub options: crate::agents::Launch,
    pub kind: usize,
    pub dir: PathBuf,
    pub name: String,
    #[serde(default)]
    pub title_customized: bool,
    pub note: String,
    #[serde(skip)]
    pub note_checked: bool,
    #[serde(skip)]
    pub master_detail: bool,
    pub xy: [f32; 2],
    pub wh: [f32; 2],
    #[serde(skip)]
    pub session: Option<Session>,
    #[serde(skip)]
    pub motion: Option<Box<crate::skin::Motion>>,
    #[serde(default, skip_serializing_if = "crate::files::Files::empty")]
    pub files: crate::files::Files,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<Box<crate::material::Material>>,
    #[serde(skip)]
    pub browser: crate::browser::Browser,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tab: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) plugin_owner: Option<String>,
    #[serde(default)]
    pub thread: Option<String>,
    #[serde(default, skip_serializing_if = "crate::reopen::Record::empty")]
    pub restart: crate::reopen::Record,
    #[serde(skip)]
    pub explicit_resume: bool,
    #[serde(skip)]
    pub error: String,
}
impl Card {
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub fn role(&self) -> &'static str {
        if self.restart.parent.is_some() || self.options.lineage.is_some() {
            "subagent"
        } else if self.options.orchestrator {
            "orchestrator"
        } else {
            "agent"
        }
    }
    pub fn valid(&self) -> bool {
        self.target
            .as_ref()
            .is_none_or(|t| t.valid() && t.kind == self.kind)
            && self.id > 0
            && self.id < u64::MAX
            && self.kind < APPS.len()
            && if let Some(m) = &self.material {
                self.kind == FILES
                    && m.valid()
                    && (220.0..=2400.).contains(&self.wh[0])
                    && (150.0..=1800.).contains(&self.wh[1])
            } else if self.kind == NOTE {
                // Accept larger legacy notes without changing their saved geometry.
                (crate::notes::MIN.x..=2400.).contains(&self.wh[0])
                    && (crate::notes::MIN.y..=1600.).contains(&self.wh[1])
            } else {
                (280.0..=2400.).contains(&self.wh[0]) && (160.0..=1600.).contains(&self.wh[1])
            }
            && self.xy.iter().all(|v| v.abs() <= 1e7)
    }
    pub fn rect(&self) -> Rect {
        Rect::from_min_size(self.xy.into(), self.wh.into())
    }
    pub fn start(
        &mut self,
        ctx: &Context,
        history: usize,
        font: f32,
        prefs: &serde_json::Value,
        packs: &[crate::plugins::Pack],
        restoring: bool,
    ) {
        self.remember_terminal_origin();
        if self.options.environment.is_some() {
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            match crate::plugins::environment::Pending::prepare(self, packs, prefs, restoring) {
                Ok(job) => {
                    self.preparing = Some(Box::new(Starting::Environment(job)));
                    self.error.clear();
                    ctx.request_repaint()
                }
                Err(reason) => self.error = reason,
            }
            #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
            {
                self.error = "Plugin environments require the full build".into();
            }
            return;
        }
        self.start_contributions(ctx, history, font, prefs, packs, restoring);
    }
    fn start_contributions(
        &mut self,
        ctx: &Context,
        history: usize,
        font: f32,
        prefs: &serde_json::Value,
        packs: &[crate::plugins::Pack],
        restoring: bool,
    ) {
        if crate::agents::KINDS.contains(&self.kind) {
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            match crate::plugins::launch::Pending::new(self, packs, restoring) {
                Ok(Some(task)) => {
                    self.preparing = Some(Box::new(Starting::Plugins(task)));
                    self.error.clear();
                    ctx.request_repaint();
                    return;
                }
                Err(reason) => {
                    self.error = reason;
                    return;
                }
                Ok(None) => (),
            }
            #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
            {
                let _ = restoring;
                if !self.options.plugins.is_empty()
                    || crate::plugins::policy_needed(packs, self.kind)
                {
                    self.error = "Plugin launch checks require the full build".into();
                    return;
                }
            }
        }
        self.begin(
            ctx,
            (history, font),
            prefs,
            packs,
            !restoring && self.options.local_client && self.kind != 0,
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            Default::default(),
        );
    }
    fn begin(
        &mut self,
        ctx: &Context,
        (history, font): (usize, f32),
        prefs: &serde_json::Value,
        packs: &[crate::plugins::Pack],
        from_dialog: bool,
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        mut extra: crate::plugins::launch::Prepared,
    ) {
        if matches!(self.kind, NOTE | FILES | BROWSER) {
            return;
        }
        if !self.dir.is_dir() {
            self.error = "Каталог недоступен".into();
            return;
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        let mut planned = None;
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        let visible = if self.options.environment.is_some() {
            serde_json::Value::Object(
                extra
                    .env
                    .iter()
                    .filter(|(key, _)| !extra.secret_names.contains(key))
                    .map(|(key, value)| (key.clone(), value.clone().into()))
                    .collect(),
            )
        } else {
            serde_json::Value::Null
        };
        let mut opts = tty::Options {
            working_directory: Some(self.dir.clone()),
            ..Default::default()
        };
        let mut isolated = None;
        let mut hooks = None;
        let mut watch = None;
        let mut queued = None;
        let mut channel = None;
        let mut bridge = None;
        let guard = prefs["agentIsolation"].as_str().is_some_and(|v| v != "off");
        let review = crate::plugins::decision_budget(packs, self.kind);
        if review.is_some()
            && (guard
                || self.target.is_some()
                || !matches!(self.kind, 1..=3 | 7)
                || cfg!(all(target_os = "linux", not(feature = "linux-webkit"))))
        {
            self.error =
                "Запуск отменён. Здесь невозможно проверить действия агента через плагин.".into();
            return;
        }
        if self.kind != 0
            && ((prefs["baseProtectionEnabled"] == true || guard) && self.target.is_some()
                || prefs["baseProtectionEnabled"] == true && guard && matches!(self.kind, 3 | 7))
        {
            self.error =
                "Для этого запуска недоступны требуемые защитные хуки. Запуск отменён.".into();
            return;
        }
        if self.target.is_some() {
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            if extra.modifies() {
                self.error = "Local launch options cannot be applied to a remote container".into();
                return;
            }
            self.prepare_container(
                ctx,
                self.explicit_resume
                    || (prefs["sessionRestoreMode"] == "continue" && self.thread.is_some()),
                prefs["agentLifecycleHooksEnabled"] == true,
            );
            return;
        } else if self.kind != 0 {
            let app = APPS[self.kind].to_ascii_lowercase();
            let (custom, state) = match crate::accounts::resolve(prefs, &app, &self.options.account)
            {
                Ok(pair) => pair,
                Err(e) => {
                    self.error = e;
                    return;
                }
            };
            let expand = |p: PathBuf| match (p.strip_prefix("~"), directories::BaseDirs::new()) {
                (Ok(suffix), Some(base)) => base.home_dir().join(suffix),
                _ => p,
            };
            let state = state.map(expand);
            if let Some(root) = &state {
                if !root.is_absolute() || !root.is_dir() {
                    self.error = "Не найден каталог профиля аккаунта".into();
                    return;
                }
                let keys: &[&str] = if self.kind == 1 {
                    &["CODEX_HOME"]
                } else {
                    &["CLAUDE_CONFIG_DIR", "CLAUDE_SECURESTORAGE_CONFIG_DIR"]
                };
                for k in keys {
                    opts.env
                        .insert((*k).into(), root.to_string_lossy().into_owned());
                }
                for k in [
                    "OPENAI_API_KEY",
                    "OPENAI_BASE_URL",
                    "CODEX_API_KEY",
                    "ANTHROPIC_API_KEY",
                    "ANTHROPIC_AUTH_TOKEN",
                    "ANTHROPIC_BASE_URL",
                    "CLAUDE_CODE_OAUTH_TOKEN",
                    "ANTHROPIC_CUSTOM_HEADERS",
                    "CLAUDE_CODE_USE_BEDROCK",
                    "CLAUDE_CODE_USE_VERTEX",
                    "CLAUDE_CODE_USE_FOUNDRY",
                ] {
                    opts.env.insert(k.into(), String::new());
                }
            }
            let Some(path) = provider_program(prefs, &app, custom) else {
                self.error = format!("Не найден {app} в PATH");
                return;
            };
            if let Some(search) = crate::cli::launch_path(&app, &path) {
                opts.env.insert("PATH".into(), search);
            }
            let source = &self.options;
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            let restricted;
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            let source = if extra.restrict_auto && self.options.profile == "auto" {
                restricted = {
                    let mut value = self.options.clone();
                    value.profile = "acceptEdits".into();
                    value
                };
                &restricted
            } else {
                source
            };
            let mut args =
                match source.launch_args(self.kind, guard && crate::isolation::enabled(prefs)) {
                    Ok(args) => args,
                    Err(e) => {
                        self.error = e;
                        return;
                    }
                };
            let opencode_options = self.kind == 3
                && crate::guard::opencode::mark_options(
                    &args,
                    &mut opts.env,
                    &source.profile,
                    !guard && prefs["baseProtectionEnabled"] == true,
                );
            let shared = !crate::lifecycle::shared_events(self.kind).is_empty();
            let core = prefs["agentLifecycleHooksEnabled"] == true;
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            let plugin_events = (shared || matches!(self.kind, 1..=3 | 7))
                && crate::plugins::hooks::active(packs, self.kind);
            #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
            let plugin_events = false;
            let lifecycle = !guard
                && (plugin_events || core && (shared || matches!(self.kind, 1..=3 | 7 | 8 | 11)));
            let capture = matches!(self.kind, 1 | 3) && self.options.lineage.is_some()
                || self.kind == 1 && self.options.controlled;
            if lifecycle || review.is_some() || self.kind == 3 && capture {
                match crate::lifecycle::Watch::new(ctx, &mut opts.env, self.kind, capture) {
                    Ok(v) => watch = Some(v),
                    Err(e) => {
                        self.error = e.to_string();
                        return;
                    }
                }
            }
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            if plugin_events && let Some(w) = &mut watch {
                w.enable_plugins(&mut opts.env);
            }
            let protect = prefs["baseProtectionEnabled"] == true;
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            if let Some(ms) = review
                && let Some(w) = &mut watch
            {
                w.enable_reviews(self, &source.profile, ms);
            }
            if protect || lifecycle && !shared || review.is_some() || self.kind == 3 && capture {
                match crate::guard::install(
                    self.kind,
                    &self.dir,
                    &mut args,
                    &mut opts.env,
                    crate::guard::Hooks {
                        protect,
                        lifecycle,
                        review,
                        capture,
                    },
                ) {
                    Ok(dir) => hooks = dir,
                    Err(e) => {
                        self.error = e;
                        return;
                    }
                }
            }
            let use_channel = self.kind == 2 && prefs["claudeCodeMcpEnabled"] == true;
            let browser = !guard
                && cfg!(any(not(target_os = "linux"), feature = "linux-webkit"))
                && crate::control::bridge::supports(self.kind)
                && prefs["browserAgentAccess"] == true;
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            let account = extra.account_home.as_ref();
            #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
            let account = None;
            let home = if shared && (lifecycle || browser || self.options.orchestrator) {
                match crate::control::runtime_hooks::home(self.kind, &self.options.hermes, account)
                {
                    Ok(dir) => dir,
                    Err(error) => {
                        self.error = error;
                        return;
                    }
                }
            } else {
                None
            };
            if self.options.orchestrator || use_channel || browser {
                if guard
                    || self.options.orchestrator
                        && (prefs["agentControlEnabled"] != true
                            || (self.options.initial.is_some() && self.options.lineage.is_none()))
                {
                    self.error = "Каналы управления недоступны в этой сессии".into();
                    return;
                }
                if let Err(e) = crate::control::bridge::configure(
                    self.kind,
                    &mut args,
                    browser,
                    self.options.orchestrator,
                    use_channel,
                ) {
                    self.error = e;
                    return;
                }
                if use_channel {
                    match crate::control::channel::Channel::start(&mut opts.env) {
                        Ok(server) => channel = Some(server),
                        Err(e) => {
                            self.error = e.to_string();
                            return;
                        }
                    }
                }
            }
            if self.options.orchestrator || browser {
                match crate::control::bridge::Bridge::new(
                    ctx,
                    &mut opts.env,
                    self.options.orchestrator,
                    browser,
                ) {
                    Ok(mut b) => {
                        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                        b.plugin_catalog(crate::plugins::tools::present(packs));
                        if let Err(error) = b.prepare(
                            self.kind,
                            &mut args,
                            &mut opts.env,
                            home.as_deref(),
                            prefs["kimiAcpEnabled"] == true,
                            &path,
                        ) {
                            self.error = error;
                            return;
                        }
                        bridge = Some(b);
                    }
                    Err(e) => {
                        self.error = e.to_string();
                        return;
                    }
                }
            }
            if lifecycle && let (Some(home), Some(w)) = (home.as_deref(), watch.as_mut()) {
                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                let subscribed = |native: &str, filter: Option<&str>| {
                    plugin_events
                        && crate::plugins::hooks::subscribed(packs, self.kind, native, filter)
                };
                #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
                let subscribed = |_: &str, _: Option<&str>| false;
                match crate::control::runtime_hooks::install(self.kind, home, core, subscribed) {
                    Ok(lease) => w.profile = lease,
                    Err(error) => {
                        self.error = error;
                        return;
                    }
                }
                if self.kind == 15 {
                    opts.env
                        .insert("CANVASTTY_EVENT_PROVIDER".into(), "antigravity".into());
                }
            }
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            {
                if extra.env.keys().any(|k| {
                    opts.env.keys().any(|old| {
                        if cfg!(windows) {
                            old.eq_ignore_ascii_case(k)
                        } else {
                            old == k
                        }
                    })
                }) {
                    self.error = "Plugin environment conflicts with launch settings".into();
                    return;
                }
                opts.env.extend(extra.env.drain());
                if (self.kind == 4 && prefs["kimiAcpEnabled"] == true
                    || self.kind == 6 && prefs["grokAcpEnabled"] == true)
                    && !extra.args.is_empty()
                {
                    self.error = "This ACP transport does not accept additional CLI flags".into();
                    return;
                }
                args.append(&mut extra.args);
            }
            if (prefs["sessionRestoreMode"] == "continue" || self.explicit_resume)
                && let Some(thread) = &self.thread
            {
                let Some(resume) = crate::history::resume_args(self.kind, thread) else {
                    self.error = "Неверный идентификатор диалога".into();
                    return;
                };
                args.extend(resume)
            } else if self.explicit_resume && self.thread.is_none() {
                match self.kind {
                    1 => args.push("resume".into()),
                    5 => args.extend(["sessions".into(), "browse".into()]),
                    _ => args.push("--continue".into()),
                }
            }
            let acp = (self.kind == 4 && prefs["kimiAcpEnabled"] == true)
                || (self.kind == 6 && prefs["grokAcpEnabled"] == true);
            let path = if acp {
                let resume = if prefs["sessionRestoreMode"] == "continue" || self.explicit_resume {
                    self.thread.clone()
                } else {
                    None
                };
                let recipe = match source.acp(self.kind, path, resume, browser) {
                    Ok(v) => v,
                    Err(e) => {
                        self.error = e;
                        return;
                    }
                };
                args = vec!["--canvastty-acp".into(), recipe];
                match std::env::current_exe() {
                    Ok(p) => p,
                    Err(e) => {
                        self.error = e.to_string();
                        return;
                    }
                }
            } else {
                if let Some(prompt) = self.options.initial.clone() {
                    match self.kind {
                        #[cfg(windows)]
                        _ if crate::cli::batch(&path)
                            && (prompt.contains(['\r', '\n']) || prompt.len() > 1536) =>
                        {
                            queued = Some(prompt)
                        }
                        1 | 2 => args.extend(["--".to_owned(), prompt]),
                        // A cold OpenCode TUI may process --prompt against its
                        // built-in catalog before it has loaded the requested model.
                        3 if !self.options.selected_model().is_empty() => queued = Some(prompt),
                        3 => args.extend(["--prompt".to_owned(), prompt]),
                        7 => args.extend(["--prompt-interactive".to_owned(), prompt]),
                        _ => queued = Some(prompt),
                    }
                }
                path
            };
            let path =
                if self.kind == 3 && (opencode_options || hooks.is_some() || bridge.is_some()) {
                    match crate::guard::opencode::launcher(&path, &mut args) {
                        Ok(program) => program,
                        Err(e) => {
                            self.error = e.to_string();
                            return;
                        }
                    }
                } else {
                    path
                };
            if guard {
                let root = if self.kind == 5 {
                    crate::hermes::profile_home(&self.options.hermes)
                        .ok()
                        .flatten()
                } else {
                    state
                }
                .or_else(|| {
                    directories::BaseDirs::new()
                        .map(|base| {
                            let default_state = format!(".{app}");
                            base.home_dir().join(match app.as_str() {
                                "opencode" => ".config/opencode",
                                "pi" => ".pi/agent",
                                "omp" => ".omp/agent",
                                _ => &default_state,
                            })
                        })
                        .filter(|p| p.is_dir())
                });
                match crate::isolation::wrap(&mut opts, &path, args, root.as_deref()) {
                    Ok((shell, dir)) => {
                        opts.shell = Some(shell);
                        isolated = Some(dir)
                    }
                    Err(e) => {
                        self.error = e;
                        return;
                    }
                }
            } else {
                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                if self.options.environment.is_some() {
                    planned = Some((path, args));
                } else {
                    opts.shell = Some(tty::Shell::new(path.to_string_lossy().into_owned(), args));
                }
                #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
                {
                    opts.shell = Some(tty::Shell::new(path.to_string_lossy().into_owned(), args));
                }
            }
        }
        #[cfg(all(unix, any(test, feature = "visual-tests")))]
        if self.kind == 0
            && self.target.is_none()
            && (cfg!(test)
                || std::env::args().nth(1).as_deref() == Some("--mobile-checks")
                || (std::env::args_os().nth(1).as_deref()
                    == Some(std::ffi::OsStr::new("--workflow-checks"))
                    && std::env::var_os("CANVASTTY_QA_POSIX_SHELL").is_some()))
        {
            opts.shell = Some(tty::Shell::new("/bin/sh".into(), vec![]));
        }
        let spawn = Spawn {
            opts,
            isolated,
            hooks,
            watch,
            queued,
            bridge,
            channel,
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            extra,
        };
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if self.options.environment.is_some() {
            let Some((program, args)) =
                planned.or_else(|| (self.kind == 0).then(crate::plugins::environment::shell))
            else {
                self.error = "The environment requires an explicit launch command".into();
                return;
            };
            match crate::plugins::environment::Pending::wrap(
                self, packs, spawn, program, args, visible,
            ) {
                Ok(job) => {
                    self.preparing = Some(Box::new(Starting::Environment(job)));
                    ctx.request_repaint()
                }
                Err(reason) => self.error = reason,
            }
            return;
        }
        self.spawn(ctx, history, font, prefs, spawn, from_dialog);
    }
    fn spawn(
        &mut self,
        ctx: &Context,
        history: usize,
        font: f32,
        prefs: &serde_json::Value,
        spawn: Spawn,
        from_dialog: bool,
    ) {
        let Spawn {
            mut opts,
            isolated,
            hooks,
            watch,
            queued,
            bridge,
            channel,
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            extra,
        } = spawn;
        let grant = if self.kind != 0
            && (self.options.local_client || self.options.orchestrator)
            && self.options.lineage.is_none()
            && self.target.is_none()
            && self.plugin_owner.is_none()
            && self.options.environment.is_none()
            && isolated.is_none()
        {
            match crate::control::gateway::grant(self.id, self.options.orchestrator, &mut opts.env)
            {
                Ok(value) => value,
                Err(error) => {
                    self.error = error.to_string();
                    return;
                }
            }
        } else {
            None
        };
        if grant.is_none() && self.kind != 0 {
            for key in ["CANVASTTY_CONTROL_CONNECTION", "CANVASTTY_CONTROL_CLI"] {
                if std::env::var_os(key).is_some() {
                    opts.env.insert(key.into(), String::new());
                }
            }
        }
        let size = screen::size(body(self.rect(), HEADER, 1., prefs), font);
        let nested = if self.explicit_resume {
            self.restart.nested_codex.as_ref()
        } else {
            None
        };
        let shell_codex = if self.local_terminal() && opts.shell.is_none() && isolated.is_none() {
            match crate::shell_codex::Observer::attach(ctx, &mut opts, prefs, nested) {
                Ok(observer) => observer,
                Err(e) if nested.is_some() => {
                    self.error = e;
                    return;
                }
                Err(_) => None,
            }
        } else {
            None
        };
        let screen = (history, screen::Palette::from_prefs(prefs));
        let kind = self.kind;
        let disable_status = kind != 0 && prefs["agentLifecycleHooksEnabled"] == false;
        let runtime = ctx.clone();
        let start = move |previous: Option<&Session>| -> io::Result<Session> {
            let mut s =
                Session::start_with_screen(&runtime, opts, size, screen, previous, kind, watch)?;
            if disable_status {
                s.disable_status();
            }
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            if extra.hold_until_exit() {
                s.plugin_files = Some(Box::new(extra));
            }
            s.isolation = isolated;
            s.hooks = hooks;
            if let Some(observer) = &shell_codex {
                observer.bind(&s.events);
            }
            s.shell_codex = shell_codex;
            s.queued = queued;
            s.bridge = bridge;
            s.control_grant = grant;
            s.channel = channel;
            Ok(s)
        };
        let since = chrono::Utc::now().timestamp_millis();
        if from_dialog {
            // The modal owns the new card until the PTY and VT are ready.
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let repaint = ctx.clone();
            match std::thread::Builder::new()
                .name("session-start".into())
                .spawn(move || {
                    let result = start(None);
                    if tx.send(result).is_ok() {
                        repaint.request_repaint();
                    }
                }) {
                Ok(_) => {
                    self.preparing = Some(Box::new(Starting::Local(rx, since)));
                    ctx.request_repaint();
                }
                Err(e) => self.error = e.to_string(),
            }
        } else {
            let previous = self
                .session
                .as_ref()
                .filter(|_| kind == 0 && self.target.is_none());
            let result = start(previous);
            self.finish_start(result, since);
        }
    }
    pub(crate) fn finish_start(&mut self, result: io::Result<Session>, since: i64) {
        match result {
            Ok(s) => {
                if s.isolation.is_some() {
                    self.restart.git_audit_since = Some(since);
                }
                // Preparation and PTY startup can fail. Only consume a prompt on success.
                self.options.initial = None;
                self.restart.running = true;
                self.restart.controller = self.options.orchestrator;
                self.session = Some(s);
                self.error.clear()
            }
            Err(e) => self.error = e.to_string(),
        }
    }
}
pub fn padding(prefs: &serde_json::Value) -> Vec2 {
    match prefs["terminalPadding"].as_str() {
        Some("none") => Vec2::ZERO,
        Some("spacious") => vec2(20., 14.),
        Some("custom") => {
            let x = prefs["terminalPaddingPx"]
                .as_f64()
                .unwrap_or(16.)
                .round()
                .clamp(0., 48.);
            vec2(x as f32, (x * 0.65).round() as f32)
        }
        _ => vec2(12., 8.),
    }
}
pub fn body(rect: Rect, header: f32, z: f32, prefs: &serde_json::Value) -> Rect {
    let inner = rect.with_min_y(rect.top() + header);
    let pad = (padding(prefs) * z).min((inner.size() * 0.5 - Vec2::splat(1.)).max(Vec2::ZERO));
    inner.shrink2(pad)
}
pub use crate::cli::{launcher, provider_program};

#[derive(Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub cards: Vec<Card>,
    pub last_remark: u64,
    pub last_handoff: u64,
    pub parked_browser: Option<Box<Card>>,
    pub mascots: Vec<crate::mascot::Mascot>,
    pub plugins: Vec<crate::plugins::Pack>,
    pub imported: bool,
    pub targets: Vec<Target>,
    pub saved: std::collections::BTreeMap<String, serde_json::Value>,
    pub zoom: f32,
    pub pan: [f32; 2],
    pub history: usize,
    pub font: f32,
    pub prefs: serde_json::Value,
    pub directory: String,
    #[serde(skip)]
    pub next_thread: Option<String>,
    pub last_id: u64,
}
// v2 stores presets (16 MiB) and sessions separately. Rust saves them together.
// v2.2.2 accepts 1024 terminal records in addition to the other canvas items.
pub(crate) const MAX_SESSIONS: usize = 1024;
pub(crate) const MAX_CARDS: usize = MAX_SESSIONS + 128 + 128 + crate::material::MAX_FILES + 1;
pub(crate) const PROFILE_LIMIT: u64 = 32 * 1024 * 1024;

impl Serialize for Workspace {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let Self {
            cards,
            last_remark,
            last_handoff,
            parked_browser,
            mascots,
            plugins,
            imported,
            targets,
            saved,
            zoom,
            pan,
            history,
            font,
            prefs,
            directory,
            last_id,
            next_thread: _,
        } = self;
        let sessions = prefs["sessionRestoreMode"] != "off";
        let allowed = (sessions
            && cards
                .iter()
                .any(|c| c.restart.skip || c.restart.parent.is_some()))
        .then(|| crate::reopen::ids(cards));
        // Borrow large notes, preset snapshots and card data through serialization.
        let rows = cards
            .iter()
            .filter(|c| match c.kind {
                NOTE => prefs["persistStickyNotes"] != false,
                BROWSER => prefs["browserRestoreTabs"] != false,
                FILES => c.material.is_none() || prefs["persistMaterials"] != false,
                _ => sessions && allowed.as_ref().is_none_or(|ids| ids.contains(&c.id)),
            })
            .collect::<Vec<_>>();
        let mut output = serializer.serialize_struct("Workspace", 16)?;
        output.serialize_field("cards", &rows)?;
        output.serialize_field("last_remark", last_remark)?;
        output.serialize_field("last_handoff", last_handoff)?;
        if prefs["browserRestoreTabs"] != false {
            output.serialize_field("parked_browser", parked_browser)?
        } else {
            output.skip_field("parked_browser")?
        }
        output.serialize_field("mascots", mascots)?;
        output.serialize_field("plugins", plugins)?;
        output.serialize_field("imported", imported)?;
        output.serialize_field("targets", targets)?;
        output.serialize_field("saved", saved)?;
        output.serialize_field("zoom", zoom)?;
        output.serialize_field("pan", pan)?;
        output.serialize_field("history", history)?;
        output.serialize_field("font", font)?;
        if prefs["persistCanvasRegions"] == false {
            let mut copy = prefs.clone();
            copy["canvasRegions"] = serde_json::json!([]);
            output.serialize_field("prefs", &copy)?;
        } else {
            output.serialize_field("prefs", prefs)?;
        }
        output.serialize_field("directory", directory)?;
        output.serialize_field("last_id", last_id)?;
        output.end()
    }
}
impl Default for Workspace {
    fn default() -> Self {
        let dir = directories::BaseDirs::new()
            .map(|b| b.home_dir().to_owned())
            .unwrap_or_default();
        Self {
            cards: vec![],
            last_remark: 0,
            last_handoff: 0,
            parked_browser: None,
            mascots: vec![],
            plugins: vec![],
            imported: false,
            targets: vec![],
            saved: Default::default(),
            zoom: 1.,
            pan: [16., 16.],
            history: 5000,
            font: 14.,
            prefs: crate::settings::defaults(),
            directory: dir.to_string_lossy().into_owned(),
            next_thread: None,
            last_id: 0,
        }
    }
}
impl Workspace {
    pub(crate) fn home_only(&self) -> bool {
        crate::sorting::layers(self).next().is_none()
            && !crate::regions::bounds(&self.prefs).is_positive()
    }
    pub fn lock_profile(dir: &Path) -> io::Result<fs::File> {
        fs::create_dir_all(dir)?;
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("workspace-v2.lock"))?;
        lock.try_lock()?;
        Ok(lock)
    }
    pub fn open_profile(dir: &Path) -> io::Result<(Self, PathBuf, bool)> {
        let path = dir.join("workspace-v2.json");
        if path.try_exists()? {
            return Ok((Self::load(&path)?, path, false));
        }
        let old = dir.join("workspace.json");
        if !old.try_exists()? {
            let mut workspace = Self::default();
            workspace.prefs["locale"] = crate::settings::initial_locale().into();
            return Ok((workspace, path, true));
        }
        // Keep the preview's profile independent while either version is still running.
        let workspace = Self::load(&old)?;
        workspace.save(&path)?;
        Ok((workspace, path, false))
    }
    pub(crate) fn card_count(&self) -> usize {
        self.cards.len() + usize::from(self.parked_browser.is_some())
    }
    pub fn load(path: &Path) -> io::Result<Self> {
        let f = match fs::File::open(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            other => other?,
        };
        let mut data = Vec::new();
        f.take(PROFILE_LIMIT + 1).read_to_end(&mut data)?;
        if data.len() as u64 > PROFILE_LIMIT {
            return Err(io::Error::other("Профиль больше 32 МиБ"));
        }
        let mut w: Self = serde_json::from_slice(&data)?;
        let mut ids = std::collections::HashSet::new();
        if !w.prefs.is_object()
            || w.pan.iter().any(|v| v.abs() > 1e7)
            || !(0.12..=2.).contains(&w.zoom)
            || !(10.0..=26.).contains(&w.font)
            || w.history > 5000
            || w.plugins.len() > 32
            || w.mascots.len() > 8
            || w.card_count() > MAX_CARDS
            || w.parked_browser
                .as_ref()
                .is_some_and(|c| c.kind != BROWSER || !c.valid() || !ids.insert(c.id))
            || w.targets.len() > 64
            || w.targets.iter().enumerate().any(|(i, t)| {
                !t.valid()
                    || !t.instance.is_empty()
                    || (!t.id.is_empty() && w.targets[..i].iter().any(|other| other.id == t.id))
            })
            || w.saved.len() > 64
            || w.cards.iter().any(|c| !ids.insert(c.id) || !c.valid())
        {
            return Err(io::Error::other("Некорректный профиль холста"));
        }
        for c in w.cards.iter_mut().chain(w.parked_browser.as_deref_mut()) {
            if c.kind != 8
                || c.target.is_none()
                || c.restart.empty_pi != c.thread
                || !c
                    .thread
                    .as_deref()
                    .is_some_and(|id| crate::history::resume_args(8, id).is_some())
            {
                c.restart.empty_pi = None;
            }
            if !c.local_terminal() {
                c.restart.nested_codex = None;
            }
            if c.kind == 0 {
                c.thread = None;
            }
        }
        let stored = w.prefs.as_object_mut().unwrap();
        for (key, default) in crate::settings::defaults()
            .as_object_mut()
            .unwrap()
            .iter_mut()
        {
            if !stored.contains_key(key) {
                stored.insert(key.clone(), default.take());
            }
        }
        w.prefs["projectHistory"] =
            crate::projects::normalize(&w.prefs["projectHistory"], cfg!(windows));
        // Reserve IDs of closed cards too. A later preset can still refer to them.
        let saved = w
            .saved
            .values()
            .flat_map(|data| {
                data.as_array()
                    .or_else(|| data["cards"].as_array())
                    .into_iter()
                    .flatten()
            })
            .filter_map(|row| row["id"].as_u64());
        w.last_id = w
            .cards
            .iter()
            .map(|c| c.id)
            .chain(saved)
            .chain(w.parked_browser.as_ref().map(|c| c.id))
            .max()
            .unwrap_or_default()
            .max(w.last_id);
        if w.prefs["browserRestoreTabs"] == true {
            for c in w.cards.iter_mut().chain(w.parked_browser.as_deref_mut()) {
                if c.kind == BROWSER {
                    c.browser.restore(&c.urls);
                    c.browser.restore_active(c.active_tab)
                }
            }
        }
        Ok(w)
    }
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if self.card_count() > MAX_CARDS {
            return Err(io::Error::other("Too many workspace cards"));
        }
        let parent = path.parent().ok_or_else(|| io::Error::other("Нет пути"))?;
        fs::create_dir_all(parent)?;
        let mut f = NamedTempFile::new_in(parent)?;
        {
            use std::io::{BufWriter, Write};
            let mut writer = BufWriter::new(&mut f);
            serde_json::to_writer(&mut writer, self)?;
            writer.flush()?;
        }
        if f.as_file().metadata()?.len() > PROFILE_LIMIT {
            return Err(io::Error::other("Профиль больше 32 МиБ"));
        }
        f.as_file().sync_all()?;
        f.persist(path)?;
        Ok(())
    }
    pub fn hide_browser(&mut self, id: u64) {
        if let Some(i) = self
            .cards
            .iter()
            .position(|c| c.id == id && c.kind == BROWSER)
        {
            let mut card = self.cards.remove(i);
            card.browser.hide();
            card.urls = card.browser.saved();
            card.active_tab = card.browser.saved_active();
            if let Some(previous) = self.parked_browser.replace(Box::new(card)) {
                self.cards.push(*previous);
            }
        }
    }
    pub fn add(&mut self, kind: usize, ctx: &Context) -> Option<u64> {
        if kind == BROWSER {
            if let Some(card) = self.parked_browser.take() {
                let id = card.id;
                self.cards.push(*card);
                return Some(id);
            }
            if let Some(c) = self.cards.iter().rev().find(|c| c.kind == BROWSER) {
                return Some(c.id);
            }
        }
        self.add_target(kind, ctx, None, Default::default())
    }
    pub(crate) fn shared_provider(&self, kind: usize, scan: &[String]) -> bool {
        kind == 0
            || (crate::agents::KINDS.contains(&kind)
                && scan.get(kind).is_some_and(|v| !v.is_empty() && v != "—")
                && (self.prefs["baseProtectionEnabled"] != true || matches!(kind, 1..=3 | 7)))
    }
    // Remote clients never inherit an in-progress local resume or change its project.
    pub(crate) fn add_shared(
        &mut self,
        kind: usize,
        ctx: &Context,
        scan: &[String],
        folder: &Path,
        options: crate::agents::Launch,
    ) -> Option<&mut Card> {
        self.add_shared_checked(kind, ctx, scan, folder, options, false)
    }
    // This consumed token is created only by a local, request-specific Duo decision.
    pub(crate) fn add_duo_approved(
        &mut self,
        ctx: &Context,
        scan: &[String],
        approval: crate::duo::Approval,
    ) -> Option<&mut Card> {
        let (kind, folder, options) = approval.into_launch();
        self.add_shared_checked(kind, ctx, scan, &folder, options, true)
    }
    fn add_shared_checked(
        &mut self,
        kind: usize,
        ctx: &Context,
        scan: &[String],
        folder: &Path,
        mut options: crate::agents::Launch,
        host_approved: bool,
    ) -> Option<&mut Card> {
        if !self.shared_provider(kind, scan)
            || !folder.is_absolute()
            || !folder.is_dir()
            || folder.canonicalize().ok().as_deref() != Some(folder)
            || options.needs_confirmation(kind)
            || options.initial.is_some()
            || options.lineage.is_some()
            || options.orchestrator
                && (!host_approved
                    || self.prefs["agentControlEnabled"] != true
                    || !crate::control::bridge::supports(kind))
            || !host_approved && !options.account.is_empty()
            || options.environment.is_some()
            || !options.plugins.is_empty()
            || options.local_client
            || options.confirmed
        {
            return None;
        }
        if kind == 0 {
            options.controlled = true;
        }
        let local = std::mem::replace(&mut self.directory, folder.to_str()?.to_owned());
        let resume = self.next_thread.take();
        let id = self.add_target(kind, ctx, None, options);
        self.next_thread = resume;
        self.directory = local;
        let id = id?;
        let card = self.cards.last().filter(|c| c.id == id)?;
        if card.session.is_none() {
            self.cards.pop();
            return None;
        }
        self.cards.last_mut()
    }
    pub(crate) fn allocate_id(&mut self) -> Option<u64> {
        let id = self
            .cards
            .iter()
            .map(|c| c.id)
            .max()
            .unwrap_or(0)
            .max(self.last_id)
            .max(self.parked_browser.as_ref().map_or(0, |c| c.id))
            .checked_add(1)
            .filter(|i| *i < u64::MAX)?;
        self.last_id = id;
        Some(id)
    }
    pub fn add_target(
        &mut self,
        kind: usize,
        ctx: &Context,
        target: Option<Target>,
        options: crate::agents::Launch,
    ) -> Option<u64> {
        let card = self.prepare_target(kind, ctx, target, options)?;
        Some(self.insert_card(card))
    }

    pub(crate) fn prepare_target(
        &mut self,
        kind: usize,
        ctx: &Context,
        target: Option<Target>,
        options: crate::agents::Launch,
    ) -> Option<Card> {
        if kind >= APPS.len()
            || options.fork_pi
                && (kind != 8
                    || target.is_none()
                    || self.next_thread.is_none()
                    || options.controlled
                    || options.lineage.is_some())
            || target.as_ref().is_some_and(|t| {
                !t.valid()
                    || t.kind != kind
                    || !t.matches_profile(&self.targets)
                    || !t.host_path(Path::new(&self.directory))
                    || !options.fork_pi
                        && self
                            .next_thread
                            .as_ref()
                            .is_some_and(|id| t.thread_in_use(&self.cards, id))
            })
        {
            return None;
        }
        if self.card_count() >= MAX_CARDS {
            return None;
        }
        let id = self.allocate_id()?;
        let wh = if kind == NOTE {
            [300., 220.]
        } else if kind == BROWSER {
            [920., 620.]
        } else if !matches!(kind, BROWSER | FILES)
            && crate::border::pixel(
                self.prefs["terminalBorderSkin"]
                    .as_str()
                    .unwrap_or_default(),
            )
        {
            [960., 640.]
        } else {
            [700., 430.]
        };
        let home = crate::placement::grid(&self.prefs);
        let pos = if kind == BROWSER {
            let slot = self
                .cards
                .iter()
                .filter(|c| crate::border::terminal(c))
                .count()
                + crate::plugins::layers(&self.prefs).count();
            [
                home.right() + 160. + (slot % 2) as f32 * 760.,
                (slot / 2) as f32 * 500. + 20.,
            ]
        } else {
            let mut occupied = crate::sorting::layers(self)
                .map(|(_, r)| r)
                .collect::<Vec<_>>();
            if let Some(regions) = self.prefs["canvasRegions"].as_array() {
                occupied.extend(regions.iter().filter_map(crate::regions::rect))
            }
            crate::placement::next(home, wh.into(), &occupied)
        };
        let mut card = Card {
            preparing: None,
            title_customized: false,
            target,
            options,
            id,
            kind,
            dir: PathBuf::from(&self.directory),
            name: format!(
                "{} · {}",
                APPS[kind],
                Path::new(&self.directory)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
            ),
            note: String::new(),
            note_checked: false,
            master_detail: false,
            xy: pos,
            wh,
            session: None,
            motion: None,
            material: None,
            files: Default::default(),
            browser: Default::default(),
            urls: vec![],
            active_tab: None,
            plugin_owner: None,
            restart: Default::default(),
            explicit_resume: false,
            thread: None,
            error: String::new(),
        };
        if let Some(id) = self.next_thread.take() {
            card.thread = Some(id);
            card.explicit_resume = true
        }
        card.start(
            ctx,
            self.history,
            self.font,
            &self.prefs,
            &self.plugins,
            false,
        );
        card.options.confirmed = false;
        Some(card)
    }
    pub(crate) fn insert_card(&mut self, card: Card) -> u64 {
        let id = card.id;
        if card.session.is_some() && card.target.is_none() && card.options.lineage.is_none() {
            if card.kind == 5 {
                self.prefs["lastHermesProfile"] = serde_json::json!(card.options.hermes)
            }
            self.prefs["lastDirectory"] = serde_json::json!(self.directory);
            crate::projects::record(
                &mut self.prefs["projectHistory"],
                &self.directory,
                chrono::Utc::now().timestamp_millis(),
                cfg!(windows),
            );
        }
        self.cards.push(card);
        id
    }
    #[cfg(test)]
    pub fn inherit_layout(&mut self, dir: &Path) -> io::Result<()> {
        self.inherit_profile(dir, None)
    }
    pub fn inherit_profile(&mut self, dir: &Path, fresh: Option<&Path>) -> io::Result<()> {
        if self.imported {
            return Ok(());
        }
        let mut warnings = vec![];
        if self.cards.is_empty() {
            let path = dir.join("settings.json");
            let source = if path.try_exists()? {
                let data = crate::material_text::regular(&path)
                    .and_then(|f| crate::material_text::read(f, PROFILE_LIMIT as usize))
                    .map_err(io::Error::other)?;
                serde_json::from_slice::<serde_json::Value>(&data)?
            } else {
                serde_json::Value::Null
            };
            if let Some(profile) = fresh
                && source.is_object()
            {
                crate::settings::inherit(&mut self.prefs, &source);
                for target in source["containerTargets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(64)
                    .filter_map(|v| Target::import(v.clone()))
                {
                    if self.targets.len() < 64
                        && !self.targets.iter().any(|old| old.id == target.id)
                    {
                        self.targets.push(target);
                    }
                }
                if let Some(d) = self.prefs["lastDirectory"]
                    .as_str()
                    .filter(|p| !p.is_empty())
                {
                    self.directory = d.to_owned();
                }
                if let Err(e) = crate::wallpaper::inherit(dir, profile, &source, &mut self.prefs) {
                    warnings.push(e.to_string());
                }
            }
            let mut sessions = std::collections::HashMap::new();
            let file = dir.join("terminal-sessions.json");
            if self.prefs["sessionRestoreMode"] != "off" && file.try_exists()? {
                match self.import_file(&file) {
                    Ok(map) => sessions = map,
                    Err(e) => warnings.push(e.to_string()),
                }
            }
            if source.is_object() {
                self.inherit_surfaces(&source, &sessions, false);
                if self.prefs["projectHistory"]
                    .as_array()
                    .is_none_or(|a| a.is_empty())
                {
                    self.prefs["projectHistory"] =
                        crate::projects::normalize(&source["projectHistory"], cfg!(windows));
                }
            }
            crate::browser::inherit(self, dir, &source["browserCanvas"]);
            if let Some(profile) = fresh
                && let Err(e) = crate::material::material_import::inherit(self, dir, profile)
            {
                warnings.push(e.to_string());
            }
        }
        if let Err(e) = crate::presets::inherit(self, dir) {
            warnings.push(e.to_string());
        }
        self.imported = true;
        if !warnings.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                warnings.join(" · "),
            ));
        }
        Ok(())
    }
    pub(crate) fn inherit_surfaces(
        &mut self,
        source: &serde_json::Value,
        sessions: &std::collections::HashMap<String, u64>,
        preset: bool,
    ) {
        for (key, kind) in [("stickyNotes", NOTE), ("fileCards", FILES)] {
            if !preset && kind == NOTE && self.prefs["persistStickyNotes"] == false {
                continue;
            }
            for item in source[key].as_array().into_iter().flatten().take(128) {
                if self.card_count() >= MAX_CARDS {
                    break;
                }
                let Some(dir) = (if kind == FILES {
                    let root = &item["root"];
                    if root["rootType"] == "session" {
                        root["sessionId"]
                            .as_str()
                            .and_then(|id| sessions.get(id))
                            .and_then(|id| {
                                self.cards
                                    .iter()
                                    .find(|c| c.id == *id)
                                    .map(|c| c.dir.clone())
                            })
                    } else {
                        item["folderPath"]
                            .as_str()
                            .or_else(|| root["folderPath"].as_str())
                            .filter(|s| s.len() <= 4096 && !s.chars().any(char::is_control))
                            .map(PathBuf::from)
                            .filter(|d| d.is_absolute())
                    }
                } else {
                    Some(PathBuf::from(&self.directory))
                }) else {
                    continue;
                };
                let xy = ["x", "y"]
                    .map(|k| item["position"][k].as_f64().unwrap_or(0.).clamp(-1e6, 1e6) as f32);
                let wh = [
                    item["size"]["width"].as_f64().unwrap_or(480.).clamp(
                        if kind == NOTE {
                            crate::notes::MIN.x as f64
                        } else {
                            280.
                        },
                        2400.,
                    ) as f32,
                    item["size"]["height"].as_f64().unwrap_or(320.).clamp(
                        if kind == NOTE {
                            crate::notes::MIN.y as f64
                        } else {
                            160.
                        },
                        1600.,
                    ) as f32,
                ];
                let name = if kind == NOTE {
                    if self.prefs["locale"] == "en" {
                        "Note"
                    } else {
                        "Заметка"
                    }
                } else {
                    item["label"]
                        .as_str()
                        .unwrap_or(if self.prefs["locale"] == "en" {
                            "Files"
                        } else {
                            "Файлы"
                        })
                };
                let Some(id) = self.allocate_id() else { break };
                self.cards.push(Card {
                    id,
                    kind,
                    dir,
                    name: name.into(),
                    note: item["text"].as_str().unwrap_or_default().to_owned(),
                    note_checked: false,
                    master_detail: false,
                    xy,
                    wh,
                    target: None,
                    preparing: None,
                    title_customized: false,
                    options: Default::default(),
                    session: None,
                    motion: None,
                    material: None,
                    files: if kind == FILES {
                        crate::files::Files::restore_view(item)
                    } else {
                        Default::default()
                    },
                    browser: Default::default(),
                    urls: vec![],
                    active_tab: None,
                    plugin_owner: None,
                    restart: Default::default(),
                    explicit_resume: false,
                    thread: None,
                    error: String::new(),
                });
            }
        }
    }
    pub fn import(&mut self, path: &Path) -> io::Result<usize> {
        let before = self.cards.len();
        self.import_file(path)?;
        Ok(self.cards.len() - before)
    }
    fn import_file(&mut self, path: &Path) -> io::Result<std::collections::HashMap<String, u64>> {
        let buf = crate::material_text::regular(path)
            .and_then(|file| crate::material_text::read(file, 16 * 1024 * 1024))
            .map_err(io::Error::other)?;
        let source: serde_json::Value = serde_json::from_slice(&buf)?;
        if !matches!(source["version"].as_u64(), Some(1 | 2)) {
            return Err(io::Error::other("Неизвестная версия сессий"));
        }
        let sessions = source["sessions"]
            .as_array()
            .ok_or_else(|| io::Error::other("Нет массива сессий"))?;
        self.import_records(sessions, false)
    }
    pub(crate) fn import_records(
        &mut self,
        sessions: &[serde_json::Value],
        preset: bool,
    ) -> io::Result<std::collections::HashMap<String, u64>> {
        if sessions.len() > MAX_SESSIONS {
            return Err(io::Error::other(format!(
                "{} sessions exceed the limit of {MAX_SESSIONS}",
                sessions.len()
            )));
        }
        let previous_id = self.last_id;
        let before = self.cards.len();
        let mut ids = std::collections::HashMap::new();
        let mut parents = vec![];
        let mut matched = vec![false; before];
        for record in sessions {
            if record["restore"] == false {
                continue;
            }
            let Some(kind) = APPS.iter().position(|p| {
                p.eq_ignore_ascii_case(record["provider"].as_str().unwrap_or_default())
            }) else {
                continue;
            };
            if matches!(kind, NOTE | FILES | BROWSER) {
                continue;
            }
            let Some(dir) = record["cwd"]
                .as_str()
                .filter(|s| s.len() <= 4096 && !s.chars().any(char::is_control))
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
            else {
                continue;
            };
            let Some(options) = crate::agents::Launch::imported(kind, &self.prefs, record) else {
                continue;
            };
            let prepared = !record["environment"].is_null();
            let choice = &record[if prepared {
                "environment"
            } else {
                "environmentChoice"
            }];
            let target = if choice.is_null() {
                None
            } else {
                // Never replace a missing or changed environment with a local shell.
                if !options.account.is_empty() {
                    continue;
                }
                let Some(target) = self
                    .targets
                    .iter()
                    .find(|t| t.restore_binding(choice, &dir, kind, prepared))
                else {
                    continue;
                };
                let mut bound = target.clone();
                if prepared && !choice["ref"]["instance"].is_null() {
                    let Some(value) = choice["ref"]["instance"].as_str().filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    bound.instance = value.to_owned();
                    if !bound.valid() {
                        continue;
                    }
                }
                Some(bound)
            };
            let xy = ["x", "y"].map(|k| {
                record["position"][k]
                    .as_f64()
                    .unwrap_or(0.)
                    .clamp(-1e6, 1e6) as f32
            });
            let Some(source_id) = record["id"].as_str() else {
                continue;
            };
            if !(1..=128).contains(&source_id.len())
                || !source_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                || ids.contains_key(source_id)
            {
                continue;
            }
            let thread = if kind == 0 {
                None
            } else if kind == 1 && record["threadId"].is_null() {
                record["codexThreadId"]
                    .as_str()
                    .map(str::trim)
                    .filter(|id| crate::history::resume_args(kind, id).is_some())
                    .map(str::to_ascii_lowercase)
            } else {
                record["threadId"].as_str().map(String::from)
            };
            // Match each existing card once. Separate sessions may share a directory and position.
            if let Some(index) = self.cards[..before].iter().enumerate().position(|(i, c)| {
                !matched[i]
                    && c.kind == kind
                    && c.thread == thread
                    && c.xy == xy
                    && c.dir == dir
                    && c.target == target
                    && c.options.account == options.account
                    && c.options.environment.is_none()
            }) {
                matched[index] = true;
                ids.insert(source_id.to_owned(), self.cards[index].id);
                continue;
            }
            // Even at capacity, allow matching existing records. Roll back the
            // entire batch if a new card cannot be allocated.
            let Some(id) = (self.card_count() < MAX_CARDS)
                .then(|| self.allocate_id())
                .flatten()
            else {
                self.cards.truncate(before);
                self.last_id = previous_id;
                return Err(io::Error::other(
                    "Session import exceeds workspace capacity",
                ));
            };
            ids.insert(source_id.to_owned(), id);
            let mut restart = crate::reopen::Record {
                controller: record["role"] == "orchestrator",
                shared_terminal: kind == 0 && record["participant"] == "guest",
                ..Default::default()
            };
            if kind == 8
                && prepared
                && target.is_some()
                && let Some(id) = thread.as_deref()
                && choice["ref"]["emptyPiId"] == id
                && crate::history::resume_args(8, id).is_some()
            {
                restart.empty_pi = thread.clone();
            }
            if kind == 0
                && !restart.shared_terminal
                && target.is_none()
                && options.account.is_empty()
                && options.environment.is_none()
                && options.plugins.is_empty()
                && record["parentSessionId"].is_null()
            {
                restart.nested_codex = crate::shell_codex::normalize(&record["nestedCodex"]);
            }
            restart.running = preset
                && target.is_none()
                && (kind != 0
                    || !matches!(record["lastState"].as_str(), Some("exited" | "failed")))
                && options.account.is_empty()
                && !options.needs_confirmation(kind)
                && record["role"] != "subagent";
            if let Some(parent) = record["parentSessionId"].as_str() {
                parents.push((self.cards.len(), parent));
            }
            let size = &record["size"];
            let wh = [
                size["width"].as_f64().unwrap_or(760.).clamp(420., 1600.) as f32,
                size["height"].as_f64().unwrap_or(460.).clamp(260., 1100.) as f32,
            ];
            self.cards.push(Card {
                target,
                preparing: None,
                title_customized: record["titleCustomized"] == true,
                options,
                id,
                kind,
                dir,
                xy,
                wh,
                name: record["title"]
                    .as_str()
                    .unwrap_or(APPS[kind])
                    .chars()
                    .take(180)
                    .collect(),
                note: String::new(),
                note_checked: false,
                master_detail: false,
                material: None,
                files: Default::default(),
                browser: Default::default(),
                urls: vec![],
                active_tab: None,
                plugin_owner: None,
                session: None,
                motion: None,
                error: String::new(),
                restart,
                explicit_resume: false,
                thread,
            });
        }
        for (index, parent) in parents {
            self.cards[index].restart.parent = ids
                .get(parent)
                .copied()
                .filter(|&id| id != self.cards[index].id);
        }
        Ok(ids)
    }
    pub fn zoom_at(&mut self, at: Vec2, factor: f32) {
        if !at.is_finite() || !factor.is_finite() || factor <= 0. {
            return;
        }
        let z = (self.zoom * factor).clamp(0.2, 1.35);
        if z == self.zoom {
            return;
        }
        self.pan = (at - (at - Vec2::from(self.pan)) * (z / self.zoom)).into();
        self.zoom = z;
    }
    pub fn center(&mut self, rect: Rect, view: Vec2) {
        self.zoom = ((view.x - 32.) / rect.width())
            .min((view.y - 32.) / rect.height())
            .clamp(0.2, 1.);
        self.pan = (view * 0.5 - rect.center().to_vec2() * self.zoom).into()
    }
}

#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
impl Workspace {
    pub fn poll_plugin_launches(&mut self, ctx: &Context) -> bool {
        let mut changed = false;
        for card in &mut self.cards {
            if let Some(events) = card
                .session
                .as_ref()
                .and_then(|s| s.watch.as_ref())
                .and_then(|w| w.plugin_events.as_ref())
            {
                for event in events.try_iter().take(8) {
                    crate::plugins::hooks::dispatch(&self.plugins, card.kind, card.id, event);
                }
            }
            if let Some(watch) = card.session.as_mut().and_then(|s| s.watch.as_mut())
                && let Some(checks) = watch.checks.as_mut()
            {
                checks.poll(ctx, &self.plugins);
            }
            if let Some(session) = card
                .session
                .as_mut()
                .filter(|s| s.plugin_files.is_some() && s.closed())
            {
                session.plugin_files = None;
            }
            if matches!(card.preparing.as_deref(), Some(Starting::Environment(_))) {
                let mut task = card.preparing.take().unwrap();
                let Starting::Environment(job) = task.as_mut() else {
                    unreachable!()
                };
                match job.poll(ctx, card, &self.plugins) {
                    Ok(None) => {
                        card.preparing = Some(task);
                        continue;
                    }
                    Ok(Some(Some(spawn))) => {
                        card.spawn(ctx, self.history, self.font, &self.prefs, spawn, false)
                    }
                    Ok(Some(None)) => {
                        card.explicit_resume = job.resume;
                        card.start_contributions(
                            ctx,
                            self.history,
                            self.font,
                            &self.prefs,
                            &self.plugins,
                            job.restoring,
                        );
                        card.explicit_resume = false;
                    }
                    Err(e) => {
                        card.error = e;
                        card.thread = job.prior.take();
                    }
                }
                changed = true;
                continue;
            }
            if !matches!(card.preparing.as_deref(), Some(Starting::Plugins(_))) {
                continue;
            }
            let mut task = card.preparing.take().unwrap();
            let Starting::Plugins(job) = task.as_mut() else {
                unreachable!()
            };
            let answer =
                if card.restart.parent.is_some() && self.prefs["agentControlEnabled"] != true {
                    Err("Agent control was disabled".into())
                } else {
                    job.poll(ctx, card, &self.plugins)
                };
            match answer {
                Ok(None) => {
                    card.preparing = Some(task);
                    continue;
                }
                Ok(Some(extra)) => {
                    card.explicit_resume = job.resume;
                    card.begin(
                        ctx,
                        (self.history, self.font),
                        &self.prefs,
                        &self.plugins,
                        false,
                        extra,
                    );
                    card.explicit_resume = false;
                }
                Err(reason) => card.error = reason,
            }
            if card.session.is_none() && card.preparing.is_none() {
                card.thread = job.previous_thread.take();
            }
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_profiles_move_metadata_only_and_bound_cards_remain_stopped() {
        use serde_json::json;
        let original = tempfile::tempdir().unwrap();
        let profile = tempfile::tempdir().unwrap();
        let cwd = if cfg!(windows) {
            r"C:\Project QA"
        } else {
            "/tmp/Project QA"
        };
        let account = json!({"id":"account-qa","name":"QA","provider":"codex","homePath":cwd,
            "binaryPath":"/bin/test","limitsEnabled":true,"launcherEnabled":true,"extra":"not-an-option"});
        let settings = json!({"agentAccountProfiles":[account],"sessionRestoreMode":"continue",
            "apiProfiles":[{"id":"a","name":"Test","protocol":"openai-compatible","secretRef":"OPENAI_API_KEY","baseUrl":"https://example.invalid/v1"},
             {"id":"b","name":"Do not copy keys","protocol":"google","secretRef":"GOOGLE_API_KEY","token":"not-an-option"}],
            "containerTargets":[{"id":"box","name":"ctdemo","engine":"podman","provider":"terminal","cwd":cwd,"workdir":"/work","allowAgents":true},
            {"id":"remote","name":"example","engine":"openshell","provider":"codex","cwd":cwd,"workdir":"/work","workspace":"demo","gateway":"lab","startup":"/never-execute","allowAgents":true}]});
        fs::write(original.path().join("settings.json"), settings.to_string()).unwrap();
        let mut wrong = account.clone();
        wrong["homePath"] = json!("/a/different/account");
        // These bindings are the v2.2.2 ContainerRuntime.route result for both host paths.
        let identity = if cfg!(windows) {
            "439df7bc727d91d906d9b9ec8de3e86977cf4b601a11164badf7aba423532377"
        } else {
            "7ff693d423ddd8bd6aa2118b53701ecd2514f1e04eafdecf50eec687c7504693"
        };
        let environment = json!({"pluginId":"canvastty.container","kind":"box","ref":{
            "project":"68319f4d2ccace6c13f91ff1ff33798f197f8f0e3d50a69be51d7badebbc9233","identity":identity,"delegated":false}});
        let mut stale = environment.clone();
        stale["ref"]["identity"] = json!("stale");
        let state = json!({"version":1,"sessions":[
           {"provider":"codex","id":"bound","cwd":cwd,"accountProfile":account,"model":"sample-model","effort":"high"},
           {"provider":"codex","id":"invalid","cwd":cwd,"accountProfile":wrong},
           {"provider":"terminal","id":"moved","cwd":cwd,"environment":stale},
           {"provider":"terminal","id":"box","cwd":cwd,"environment":environment},
           {"provider":"terminal","id":"missing","cwd":cwd,"environmentChoice":{"pluginId":"canvastty.container","kind":"gone"}},
           {"provider":"terminal","id":"local","cwd":cwd}
        ]});
        let sessions = original.path().join("terminal-sessions.json");
        fs::write(&sessions, state.to_string()).unwrap();
        let mut w = Workspace::default();
        w.inherit_profile(original.path(), Some(profile.path()))
            .unwrap();
        assert_eq!(w.targets.len(), 2);
        assert!(w.targets.iter().all(|t| !t.allow_agents));
        assert_eq!(w.prefs["apiProfiles"].as_array().unwrap().len(), 1);
        assert_eq!(w.cards.len(), 3);
        assert_eq!(w.cards[0].options.account, "account-qa");
        assert!(crate::accounts::resolve(&w.prefs, "codex", "account-qa").is_err());
        assert_eq!(w.prefs["agentAccountProfiles"][0]["limitsEnabled"], false);
        let args = w.cards[0].options.args(1).unwrap().join(" ");
        assert!(args.contains("sample-model") && args.contains("high"));
        assert_eq!(w.cards[1].target.as_ref().unwrap().id, "box");
        assert!(w.cards[2].target.is_none());
        assert!(
            w.cards
                .iter()
                .all(|c| c.session.is_none() && !c.restart.running)
        );
        assert!(w.plan().is_empty());
        assert_eq!(w.import(&sessions).unwrap(), 0);
        let stored = serde_json::to_string(&w).unwrap();
        assert!(!stored.contains("not-an-option") && !stored.contains("never-execute"));
    }
    #[test]
    fn preview_and_native_workspace_files_do_not_overwrite_each_other() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let old = dir.join("workspace.json");
        let mut initial = Workspace::default();
        initial.prefs["locale"] = serde_json::json!("en");
        initial.add(NOTE, &Context::default());
        initial.cards[0].note = "first".to_string();
        initial.save(&old).unwrap();
        let bytes = fs::read(&old).unwrap();
        let (mut native, path, first) = Workspace::open_profile(dir).unwrap();
        assert!(!first);
        assert_ne!(path, old);
        assert_eq!(native.cards[0].note, "first");
        assert_eq!(native.prefs["locale"], "en");
        native.cards[0].note = "new".to_string();
        native.save(&path).unwrap();
        assert_eq!(fs::read(&old).unwrap(), bytes);
        initial.cards[0].note = "preview".into();
        initial.save(&old).unwrap();
        let (reopened, _, _) = Workspace::open_profile(dir).unwrap();
        assert_eq!(reopened.cards[0].note, "new");
    }
    #[test]
    fn layout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile");
        let mut w = Workspace::default();
        w.add(NOTE, &Context::default());
        w.cards[0].note = "Пример 日本".into();
        let at = vec2(180., 310.);
        let p = (at - Vec2::from(w.pan)) / w.zoom;
        w.zoom_at(at, 1.5);
        assert!(((at - Vec2::from(w.pan)) / w.zoom - p).length() < 0.001);
        w.save(&path).unwrap();
        let loaded = Workspace::load(&path).unwrap();
        assert_eq!(loaded.cards[0].note, "Пример 日本");
        w.prefs["sessionRestoreMode"] = serde_json::json!("reopen");
        w.cards[0].kind = 55;
        w.save(&path).unwrap();
        assert!(Workspace::load(&path).is_err());
    }
}

#[cfg(test)]
mod legacy {
    #[test]
    fn large_session_files_round_trip_with_other_cards() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("terminal-sessions.json");
        let profile = temp.path().join("profile.json");
        let ctx = Context::default();
        for n in [513, MAX_SESSIONS, MAX_SESSIONS + 1] {
            let rows: Vec<_> = (0..n).map(|i| serde_json::json!({
                "id":format!("s-{i}"), "provider":"terminal", "profile":"normal",
                "cwd":temp.path(), "position":{"x":i,"y":1}, "lastState":"exited", "restore":true
            })).collect();
            fs::write(
                &source,
                serde_json::json!({"version":2,"sessions":rows}).to_string(),
            )
            .unwrap();
            let mut w = Workspace::default();
            w.prefs["sessionRestoreMode"] = "reopen".into();
            w.add(NOTE, &ctx).unwrap();
            let browser = w.add(BROWSER, &ctx).unwrap();
            w.hide_browser(browser);
            if n > MAX_SESSIONS {
                assert!(w.import(&source).is_err());
                assert_eq!(w.card_count(), 2);
                continue;
            }
            assert_eq!(w.import(&source).unwrap(), n);
            w.save(&profile).unwrap();
            let mut restored = Workspace::load(&profile).unwrap();
            assert_eq!(restored.card_count(), n + 2);
            assert_eq!(restored.import(&source).unwrap(), 0);
            assert!(restored.cards.iter().all(|c| c.session.is_none()));
        }
    }

    #[test]
    fn failed_import_rolls_back_the_entire_batch() {
        let temp = tempfile::tempdir().unwrap();
        let mut w = Workspace::default();
        let row = |i: usize| serde_json::json!({"id":format!("s-{i}"),"provider":"terminal","profile":"normal","cwd":temp.path(),"position":{"x":i,"y":1}});
        w.import_records(&(0..MAX_SESSIONS).map(row).collect::<Vec<_>>(), false)
            .unwrap();
        w.import_records(
            &(MAX_SESSIONS..MAX_CARDS - 1).map(row).collect::<Vec<_>>(),
            false,
        )
        .unwrap();
        let before = w.last_id;
        assert!(
            w.import_records(&[row(MAX_CARDS), row(MAX_CARDS + 1)], false)
                .is_err()
        );
        assert_eq!(w.card_count(), MAX_CARDS - 1);
        assert_eq!(w.last_id, before);
        assert_eq!(w.import_records(&[row(MAX_CARDS)], false).unwrap().len(), 1);
        assert_eq!(w.import_records(&[row(MAX_CARDS)], false).unwrap().len(), 1);
        assert_eq!(w.card_count(), MAX_CARDS);
    }

    #[test]
    fn importing_a_different_thread_at_the_same_position_is_idempotent() {
        let temp = tempfile::tempdir().unwrap();
        let mut w = Workspace::default();
        let row = |id: &str| serde_json::json!({"id":id,"provider":"codex","cwd":temp.path(),"threadId":format!("{id}-1111-2222-3333-444444444444")});
        let a = row("aaaaaaaa");
        let b = row("bbbbbbbb");
        let one = w.import_records(std::slice::from_ref(&a), false).unwrap();
        let two = w.import_records(std::slice::from_ref(&b), false).unwrap();
        assert_ne!(one["aaaaaaaa"], two["bbbbbbbb"]);
        let next = w.import_records(&[b, a], false).unwrap();
        assert_eq!(next["aaaaaaaa"], one["aaaaaaaa"]);
        assert_eq!(next["bbbbbbbb"], two["bbbbbbbb"]);
        assert_eq!(w.card_count(), 2);
    }
    #[test]
    fn stacked_sessions_keep_distinct_ids_and_legacy_codex_threads() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("terminal-sessions.json");
        let first = serde_json::json!({
            "id": "a", "provider": "codex", "cwd": temp.path(), "profile": "default",
            "position": {"x": 10, "y": 10}, "size": {"width": 650, "height": 400},
            "title": "A", "titleCustomized": true,
            "codexThreadId": " AAAAAAAA-1111-2222-3333-444444444444 "
        });
        let mut second = first.clone();
        second["id"] = "b".into();
        second["threadId"] = "bbbbbbbb-1111-2222-3333-444444444444".into();
        let mut placed = first.clone();
        placed["id"] = "c".into();
        placed["environmentChoice"] = serde_json::json!({"pluginId":"sandbox"});
        let data = serde_json::json!({"version":1, "sessions":[first,second,first,placed]});
        fs::write(&path, data.to_string()).unwrap();
        let mut w = Workspace::default();
        assert_eq!(w.import(&path).unwrap(), 2);
        assert_eq!(w.import(&path).unwrap(), 0);
        assert_eq!(
            w.cards[0].thread.as_deref(),
            Some("aaaaaaaa-1111-2222-3333-444444444444")
        );
        assert_eq!(w.cards[1].thread.as_deref(), second["threadId"].as_str());
        assert!(w.cards.iter().all(|c| c.session.is_none()));
    }

    use super::*;
    #[test]
    fn v2_layout_never_launches_or_changes_source() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("terminal-sessions.json");
        let session = serde_json::json!({"id":"s","provider":"codex","title":"Код","position":{"x":-10,"y":300},"size":{"width":700,"height":450},"cwd":temp.path(),"threadId":"a-1","restore":true});
        let mut ignored = session.clone();
        ignored["restore"] = false.into();
        ignored["position"]["y"] = 0.into();
        let data = serde_json::json!({"version":2,"sessions":[session,ignored]}).to_string();
        fs::write(&source, &data).unwrap();
        let mut w = Workspace::default();
        assert_eq!(w.import(&source).unwrap(), 1);
        assert_eq!(w.import(&source).unwrap(), 0);
        assert_eq!(w.cards[0].wh, [700., 450.]);
        assert_eq!(w.cards[0].xy, [-10., 300.]);
        assert_eq!(w.cards[0].thread.as_deref(), Some("a-1"));
        assert!(w.cards[0].session.is_none());
        assert_eq!(fs::read_to_string(&source).unwrap(), data);
        // Pass CLI discovery, then exercise the refusal before spawning anything.
        let fixture = temp.path().join("fixture.exe");
        fs::write(&fixture, []).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&fixture, fs::Permissions::from_mode(0o700)).unwrap();
        }
        w.prefs["baseProtectionEnabled"] = true.into();
        w.prefs["sessionRestoreMode"] = "continue".into();
        w.prefs["providerCliOverrides"] = serde_json::json!({"codex":fixture,"grok":fixture});
        w.cards[0].start(&Context::default(), 100, 14., &w.prefs, &w.plugins, false);
        assert!(w.cards[0].session.is_none());
        assert!(w.cards[0].error.contains("идентификатор диалога"));
        w.cards[0].kind = 6;
        w.cards[0].start(&Context::default(), 100, 14., &w.prefs, &w.plugins, false);
        assert!(w.cards[0].session.is_none());
        assert!(w.cards[0].error.contains("отменён"));
        assert_eq!(fs::read_to_string(&source).unwrap(), data);
    }
}

#[cfg(test)]
mod roundtrip {
    use super::*;
    #[test]
    fn only_one_writer_per_profile() {
        let first = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let handle = Workspace::lock_profile(first.path()).unwrap();
        assert_eq!(
            Workspace::lock_profile(first.path()).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        let _other = Workspace::lock_profile(other.path()).unwrap();
        drop(handle);
        let _again = Workspace::lock_profile(first.path()).unwrap();
        assert!(!first.path().join("workspace-v2.json").exists());
    }
    #[test]
    fn oversized_save_leaves_the_previous_workspace_intact() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("workspace.json");
        let mut w = Workspace::default();
        w.add(NOTE, &Context::default());
        w.cards[0].note = "kept".into();
        w.prefs["persistStickyNotes"] = true.into();
        w.prefs["persistCanvasRegions"] = false.into();
        w.prefs["canvasRegions"] = serde_json::json!([{"id":"transient"}]);
        w.next_thread = Some("ephemeral".into());
        w.save(&path).unwrap();
        assert_eq!(w.prefs["canvasRegions"][0]["id"], "transient");
        let previous = fs::read(&path).unwrap();
        let saved = Workspace::load(&path).unwrap();
        assert_eq!(saved.cards[0].note, "kept");
        assert!(saved.next_thread.is_none());
        assert_eq!(saved.prefs["canvasRegions"], serde_json::json!([]));
        w.saved.insert(
            "large".into(),
            serde_json::Value::String("x".repeat(PROFILE_LIMIT as usize)),
        );
        assert!(w.save(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), previous);
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn restore_flags_and_home() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("workspace.json");
        let mut w = Workspace::default();
        fs::write(d.path().join("settings.json"),r#"{"stickyNotes":[{"text":"план","position":{"x":17,"y":18},"size":{"width":300,"height":220}}]}"#).unwrap();
        w.inherit_layout(d.path()).unwrap();
        w.inherit_layout(d.path()).unwrap();
        assert_eq!(w.cards.len(), 1);
        assert_eq!(w.cards[0].note, "план");
        assert!(w.cards[0].session.is_none());
        w.save(&path).unwrap();
        let mut w = Workspace::load(&path).unwrap();
        assert_eq!(w.cards[0].xy, [17., 18.]);
        w.prefs["persistStickyNotes"] = false.into();
        w.save(&path).unwrap();
        assert!(Workspace::load(&path).unwrap().cards.is_empty());
        let home = crate::home::bounds(&w.prefs);
        for screen in [vec2(620., 380.), vec2(1920., 1094.)] {
            w.center(home, screen);
            let mapped = Rect::from_min_size(
                (Vec2::from(w.pan) + home.min.to_vec2() * w.zoom).to_pos2(),
                home.size() * w.zoom,
            );
            assert!(Rect::from_min_size(Pos2::ZERO, screen).contains_rect(mapped));
        }
    }
}

#[test]
fn padding_matches_the_four_source_modes_at_all_zooms() {
    let mut p = crate::settings::defaults();
    for (mode, pad) in [
        ("none", Vec2::ZERO),
        ("comfortable", vec2(12., 8.)),
        ("spacious", vec2(20., 14.)),
        ("custom", vec2(17., 11.)),
    ] {
        p["terminalPadding"] = serde_json::json!(mode);
        p["terminalPaddingPx"] = serde_json::json!(17);
        for z in [0.2, 0.55, 1., 1.35] {
            let outer = Rect::from_min_size(pos2(8., 12.), vec2(700., 430.) * z);
            let r = body(outer, HEADER * z, z, &p);
            assert!((r.min - outer.min - (pad + vec2(0., HEADER)) * z).length() < 0.001);
            assert!((outer.max - r.max - pad * z).length() < 0.001);
        }
    }
    p["terminalPaddingPx"] = serde_json::json!(500);
    assert_eq!(padding(&p), vec2(48., 31.));
}
