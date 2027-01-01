//! Native v2 environment provider calls. A saved card cannot fall back to a local shell.
use super::{Pack, launch::prepare::variable, services};
use crate::{
    control::redact,
    manifest::environments as schema,
    session::tty,
    workspace::{APPS, Card, Spawn},
};
use eframe::egui::*;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::TryRecvError,
    time::{Duration, Instant},
};

const MISSING: &str = "The selected environment needs its original trusted plugin. The session was not started locally.";
const INVALID: &str = "Invalid environment service reply";
type Result<T> = std::result::Result<T, String>;
fn trusted(p: &Pack) -> bool {
    p.enabled
        && p.native.is_some()
        && p.session_api
        && services::permission(p, "environment:provide")
}
fn choices(packs: &[Pack], provider: usize) -> impl Iterator<Item = (&Pack, &str, &Value)> {
    packs.iter().filter(|p| trusted(p)).flat_map(move |p| {
        p.manifest["services"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(move |s| {
                s["environments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(move |kind| {
                        schema::applies(kind, provider).then_some((p, s["id"].as_str()?, kind))
                    })
            })
    })
}
fn lookup<'a>(
    packs: &'a [Pack],
    provider: usize,
    e: &Value,
) -> Result<(&'a Pack, &'a str, &'a Value)> {
    choices(packs, provider)
        .find(|(p, _, s)| p.manifest["id"] == e["pluginId"] && e["kind"] == s["kind"])
        .ok_or_else(|| MISSING.into())
}
pub(crate) fn editor(
    ui: &mut Ui,
    packs: &[Pack],
    kind: usize,
    current: &mut Option<Value>,
    l: usize,
) {
    let rows = choices(packs, kind).collect::<Vec<_>>();
    if rows.is_empty() && current.is_none() {
        return;
    }
    let local = ["На этом компьютере", "Local"][l];
    let selected = current
        .as_ref()
        .map_or(local, |v| v["label"].as_str().unwrap_or(local));
    ComboBox::from_id_salt("plugin-environment").selected_text(selected).show_ui(ui,|ui|{
        ui.selectable_value(current,None,local);
        for (p,_,spec) in rows {
            let active=current.as_ref().is_some_and(|v|v["pluginId"]==p.manifest["id"] && v["kind"]==spec["kind"]);
            let title=spec["label"].as_str().unwrap_or_default();
            if ui.selectable_label(active,format!("{title} · {}",p.name)).clicked() && !active {
                *current=Some(json!({"pluginId":p.manifest["id"],"kind":spec["kind"],"label":title,"options":{}}));
            }
        }
    });
    let Some(e) = current else { return };
    let Ok((_, _, spec)) = lookup(packs, kind, e) else {
        ui.label(MISSING);
        return;
    };
    if let Some(help) = spec["description"].as_str() {
        ui.small(help);
    }
    let Ok(fields) = schema::fields(spec) else {
        return;
    };
    for field in fields.fields {
        let value = &mut e["options"][&field.key];
        if value.is_null() {
            *value = field.initial()
        }
        use crate::manifest::launch::Kind;
        match field.kind {
            Kind::Boolean => {
                let mut on = *value == true;
                if ui.checkbox(&mut on, &field.label).changed() {
                    *value = json!(on)
                }
            }
            Kind::Text => {
                ui.label(&field.label);
                let mut input = value.as_str().unwrap_or_default().to_owned();
                if ui
                    .add(
                        TextEdit::singleline(&mut input)
                            .char_limit(field.max_length.unwrap_or(200)),
                    )
                    .changed()
                {
                    *value = json!(input)
                }
            }
            Kind::Select => {
                let items = field.options.unwrap_or_default();
                let label = items
                    .iter()
                    .find(|item| *value == item.value)
                    .map(|item| item.label.as_str())
                    .unwrap_or_default();
                ComboBox::from_id_salt(("env-option", &field.key))
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for item in items {
                            ui.selectable_value(value, json!(item.value), item.label);
                        }
                    });
            }
        }
    }
}
pub(crate) fn choice(packs: &[Pack], kind: usize, choice: &Value) -> Result<Value> {
    let (p, _, decl) = lookup(packs, kind, choice)?;
    let fields = schema::fields(decl)?;
    let options = fields.normalize(choice.get("options").unwrap_or(&json!({})))?;
    Ok(
        json!({"pluginId":p.manifest["id"],"kind":decl["kind"],"options":options,"label":decl["label"]}),
    )
}
fn directory(path: &Value) -> Result<PathBuf> {
    path.as_str()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .ok_or_else(|| "Environment directory does not exist".into())
}
fn reason(value: &Value) -> String {
    let text = value["refuse"]["reason"]
        .as_str()
        .or_else(|| value["stopped"]["reason"].as_str())
        .unwrap_or(INVALID);
    redact::masked_tail(text, 240)
}
fn plain(value: &Value) -> Result<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| {
            !s.is_empty() && s.encode_utf16().count() <= 80 && !s.chars().any(char::is_control)
        })
        .ok_or_else(|| INVALID.into())
}
fn refs(e: &Value, id: u64) -> Value {
    json!({"sessionId":id.to_string(),"kind":e["kind"],"ref":e["ref"]})
}

pub(crate) struct Pending {
    step: &'static str,
    params: Value,
    revision: String,
    reply: Option<services::Ticket>,
    end: Instant,
    pub restoring: bool,
    pub resume: bool,
    pub prior: Option<String>,
    spawn: Option<Box<Spawn>>,
}
impl Pending {
    pub fn prepare(card: &Card, packs: &[Pack], prefs: &Value, restoring: bool) -> Result<Self> {
        let e = card.options.environment.as_ref().ok_or(MISSING)?;
        let (pack, _, spec) = lookup(packs, card.kind, e)?;
        if card.target.is_some()
            || card.options.lineage.is_some()
            || !card.options.account.is_empty()
        {
            return Err("Choose one session environment".into());
        }
        if card.kind != 0 && prefs["agentIsolation"].as_str().is_some_and(|v| v != "off") {
            return Err(
                "The configured isolation mode cannot be applied to this environment".into(),
            );
        }
        if spec["keeps"]["launch"] != true
            && card.kind != 0
            && (!matches!(card.options.profile.as_str(), "" | "normal")
                || card.options.orchestrator
                || prefs["baseProtectionEnabled"] == true
                || crate::plugins::decision_budget(packs, card.kind).is_some())
        {
            return Err(
                "The environment cannot preserve the requested launch profile and protections"
                    .into(),
            );
        }
        let (step, params, seconds) = if let Some(reference) = e.get("ref") {
            if reference.to_string().len() > 4096 || plain(&e["label"]).is_err() {
                return Err(INVALID.into());
            }
            ("resume", refs(e, card.id), 10)
        } else {
            let validated = choice(packs, card.kind, e)?;
            (
                "prepare",
                json!({"sessionId":card.id.to_string(),"kind":e["kind"],"cwd":card.dir,"provider":APPS[card.kind].to_ascii_lowercase(),"options":validated["options"]}),
                15,
            )
        };
        Ok(Self {
            step,
            params,
            revision: pack.native.clone().ok_or(MISSING)?,
            reply: None,
            end: Instant::now() + Duration::from_secs(seconds),
            restoring,
            resume: card.explicit_resume,
            prior: card.thread.clone(),
            spawn: None,
        })
    }
    pub fn wrap(
        card: &Card,
        packs: &[Pack],
        spawn: Spawn,
        program: PathBuf,
        args: Vec<String>,
        visible: Value,
    ) -> Result<Self> {
        let e = card.options.environment.as_ref().ok_or(MISSING)?;
        let (pack, _, _) = lookup(packs, card.kind, e)?;
        #[cfg(windows)]
        if crate::cli::batch(&program) {
            return Err("A Windows batch launcher cannot run inside a plugin environment".into());
        }
        let params = json!({"sessionId":card.id.to_string(),"kind":e["kind"],"ref":e["ref"],"provider":APPS[card.kind].to_lowercase(),
            "command":program,"args":args,"env":visible,"secretEnvNames":spawn.extra.secret_names,"cwd":card.dir});
        Ok(Self {
            step: "wrap",
            params,
            revision: pack.native.clone().ok_or(MISSING)?,
            reply: None,
            end: Instant::now() + Duration::from_secs(5),
            restoring: false,
            resume: false,
            prior: card.thread.clone(),
            spawn: Some(Box::new(spawn)),
        })
    }
    pub fn poll(
        &mut self,
        ctx: &Context,
        card: &mut Card,
        packs: &[Pack],
    ) -> Result<Option<Option<Spawn>>> {
        let e = card.options.environment.as_mut().ok_or(MISSING)?;
        let (pack, service, _) = lookup(packs, card.kind, e)?;
        if pack.native.as_ref() != Some(&self.revision) {
            return Err(MISSING.into());
        }
        let now = Instant::now();
        if now >= self.end {
            return Err(format!("Environment {} timed out", self.step));
        }
        ctx.request_repaint_after(self.end - now);
        if self.reply.is_none() {
            if !pack.runtime.running(service) {
                ctx.request_repaint_after(Duration::from_millis(100));
                return Ok(None);
            }
            self.reply = Some(pack.runtime.request(
                service,
                &format!("canvastty.environment.{}", self.step),
                &self.params,
                self.end - now,
            )?)
        }
        let value = match self.reply.as_ref().unwrap().try_recv() {
            Ok(v) => v?,
            Err(TryRecvError::Empty) => return Ok(None),
            _ => return Err(MISSING.into()),
        };
        if value.get("refuse").is_some() || value.get("stopped").is_some() {
            return Err(reason(&value));
        }
        match self.step {
            "prepare" => {
                if value.as_object().is_none_or(|o| {
                    o.keys()
                        .any(|k| !matches!(k.as_str(), "ref" | "label" | "cwd"))
                }) || value.get("ref").is_none_or(|r| r.to_string().len() > 4096)
                {
                    return Err(INVALID.into());
                }
                let label = plain(&value["label"])?;
                if let Some(cwd) = value.get("cwd") {
                    card.dir = directory(cwd)?;
                }
                *e = json!({"kind":e["kind"],"pluginId":e["pluginId"],"label":label,"ref":value["ref"]});
            }
            "resume" if value == json!({"ok":true}) => {}
            "wrap" => {
                let mut job = self.spawn.take().ok_or(INVALID)?;
                wrapped(&value, &mut job, pack)?;
                return Ok(Some(Some(*job)));
            }
            _ => return Err(INVALID.into()),
        }
        pack.runtime.remember(card.id, service, refs(e, card.id));
        Ok(Some(None))
    }
}
fn wrapped(reply: &Value, job: &mut Spawn, pack: &Pack) -> Result<()> {
    if reply.as_object().is_none_or(|o| {
        o.keys()
            .any(|k| !matches!(k.as_str(), "command" | "args" | "cwd" | "env" | "secretEnv"))
    }) {
        return Err(INVALID.into());
    }
    let name = reply["command"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control))
        .ok_or(INVALID)?;
    let program = if Path::new(name).is_absolute() {
        PathBuf::from(name)
    } else if name.len() <= 128
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
    {
        crate::cli::launcher(name).ok_or(INVALID)?
    } else {
        return Err(INVALID.into());
    };
    if !program.is_file() {
        return Err(INVALID.into());
    }
    let args = match reply.get("args") {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .filter(|a| a.len() <= 256)
            .ok_or(INVALID)?
            .iter()
            .map(|arg| {
                arg.as_str()
                    .filter(|s| s.len() <= 8192 && !s.contains('\0'))
                    .map(String::from)
                    .ok_or(INVALID)
            })
            .collect::<std::result::Result<Vec<_>, _>>()?,
    };
    if let Some(path) = reply.get("cwd") {
        job.opts.working_directory = Some(directory(path)?);
    }
    for (field, limit) in [("env", 64), ("secretEnv", 16)] {
        let Some(fields) = reply.get(field) else {
            continue;
        };
        for (k, v) in fields
            .as_object()
            .filter(|o| o.len() <= limit)
            .ok_or(INVALID)?
        {
            if !variable(k)
                || job.opts.env.keys().any(|old| {
                    if cfg!(windows) {
                        k.eq_ignore_ascii_case(old)
                    } else {
                        k == old
                    }
                })
            {
                return Err("Environment variable conflicts with launch settings".into());
            }
            let mut data = v
                .as_str()
                .filter(|s| s.len() <= 8192 && !s.contains('\0'))
                .ok_or(INVALID)?
                .to_owned();
            if field == "secretEnv" {
                if !services::permission(pack, "secrets") {
                    return Err("Missing secrets permission".into());
                }
                let stored = services::secret(
                    &pack.runtime.store().ok_or(MISSING)?,
                    "secrets.get",
                    &json!({"key":data}),
                )?;
                data = stored
                    .as_str()
                    .filter(|s| !s.is_empty() && !s.contains('\0'))
                    .ok_or("Missing environment secret")?
                    .into();
                job.extra
                    .masks
                    .push(redact::register(&data).ok_or(INVALID)?);
            }
            job.opts.env.insert(k.clone(), data);
        }
    }
    job.opts.shell = Some(tty::Shell::new(
        program.to_string_lossy().into_owned(),
        args,
    ));
    Ok(())
}

pub fn shell() -> (PathBuf, Vec<String>) {
    #[cfg(unix)]
    return (
        std::env::var_os("SHELL")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_file())
            .unwrap_or_else(|| PathBuf::from("/bin/sh")),
        vec![],
    );
    #[cfg(windows)]
    {
        if let Some(p) = crate::cli::launcher("pwsh").or_else(|| crate::cli::launcher("powershell"))
        {
            return (p, vec!["-NoLogo".into(), "-NoProfile".into()]);
        }
        (
            crate::cli::command_prompt().unwrap_or_default(),
            vec!["/d".into()],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Workspace, agents::Launch};
    #[test]
    fn untrusted_environment_never_becomes_a_local_shell() {
        let mut w = Workspace::default();
        let ctx = Context::default();
        let mut launch = Launch::for_kind(0, &w.prefs);
        launch.environment =
            Some(json!({"pluginId":"org.unknown","kind":"sample","ref":{},"label":"Unavailable"}));
        w.add_target(0, &ctx, None, launch).unwrap();
        let card = &w.cards[0];
        assert!(card.session.is_none() && card.preparing.is_none());
        assert_eq!(card.error, MISSING);
    }
    #[test]
    #[ignore = "requires the v2.2.2 example, Git and Node.js"]
    fn original_worktree_environment() {
        let mut pack = crate::plugins::example(
            "env-worktree",
            "06219f4d67ea05b84c3df8f5f1f358128aec68ac4940095d7fc0b1290ba325f2",
        );
        pack.session_api = true;
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("test project");
        let profile = root.path().join("workspace.json");
        std::fs::create_dir(&project).unwrap();
        for args in [
            vec!["init", "-q"],
            vec![
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "fixture",
            ],
        ] {
            assert!(
                std::process::Command::new("git")
                    .current_dir(&project)
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_CONFIG_GLOBAL", root.path().join("empty-config"))
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let ctx = Context::default();
        let mut w = Workspace {
            directory: project.to_string_lossy().into_owned(),
            ..Default::default()
        };
        w.plugins.push(pack);
        let mut launch = Launch::for_kind(0, &w.prefs);
        launch.environment = Some(
            json!({"pluginId":"com.example.env-worktree","kind":"worktree","options":{"branch":"scope-test"}}),
        );
        let id = w.add_target(0, &ctx, None, launch).unwrap();
        let poll = |w: &mut Workspace| {
            let start = Instant::now();
            while w.cards[0].preparing.is_some() && start.elapsed() < Duration::from_secs(22) {
                let p = &w.plugins[0];
                p.runtime
                    .tick(&ctx, p, &profile, w, &Default::default())
                    .unwrap();
                w.poll_plugin_launches(&ctx);
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(w.cards[0].session.is_some(), "{}", w.cards[0].error);
        };
        poll(&mut w);
        let cwd = w.cards[0].dir.clone();
        assert!(cwd.exists() && cwd.starts_with(root.path()) && cwd != project);
        assert_eq!(
            w.cards[0].options.environment.as_ref().unwrap()["ref"]["branch"],
            "scope-test"
        );
        let request = w.plugins[0]
            .runtime
            .request(
                "worktree",
                "canvastty.environment.describe",
                &refs(w.cards[0].options.environment.as_ref().unwrap(), id),
                Duration::from_secs(3),
            )
            .unwrap();
        let end = Instant::now() + Duration::from_secs(4);
        loop {
            let p = &w.plugins[0];
            p.runtime
                .tick(&ctx, p, &profile, &w, &Default::default())
                .unwrap();
            if let Ok(value) = request.try_recv() {
                assert_eq!(value.unwrap()["label"], "worktree scope-test");
                break;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10))
        }
        w.cards[0].session = None;
        w.cards[0].start(&ctx, w.history, w.font, &w.prefs, &w.plugins, true);
        poll(&mut w);
        assert_eq!(w.cards[0].dir, cwd);
        w.cards.clear();
        w.plugins[0].runtime.release_closed(&w, false);
        w.plugins[0].runtime.stop();
        assert!(cwd.is_dir());
    }
}
