//! Existing OpenShell sandboxes and Podman containers. Never create or replace them.
use crate::{
    agents,
    workspace::{APPS, BROWSER, FILES, NOTE},
};
use serde::{Deserialize, Serialize};
use std::path::Path;

mod agent;
mod editor;
mod pi;
mod runtime;
pub(crate) use agent::AgentWorkspace;
pub use editor::Editor;
pub use runtime::Preparation;

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub engine: String,
    pub name: String,
    #[serde(default)]
    pub gateway: String,
    #[serde(default)]
    pub workspace: String,
    pub workdir: String,
    pub kind: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cwd: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    runtime_dir: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    agent_home: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pi_provider: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    startup: String,
    #[serde(default)]
    pub allow_agents: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instance: String,
}
impl Default for Target {
    fn default() -> Self {
        Self {
            engine: "openshell".into(),
            workdir: "/".into(),
            kind: 0,
            name: String::new(),
            gateway: String::new(),
            workspace: String::new(),
            id: String::new(),
            cwd: String::new(),
            runtime_dir: String::new(),
            agent_home: String::new(),
            pi_provider: String::new(),
            model: String::new(),
            startup: String::new(),
            allow_agents: false,
            instance: String::new(),
        }
    }
}
fn valid_name(s: &str) -> bool {
    s.len() <= 128
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
fn valid_id(s: &str) -> bool {
    valid_name(s)
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
fn absolute(s: &str) -> bool {
    let b = s.as_bytes();
    (s.starts_with('/')
        || b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'\\' | b'/'))
        && s.encode_utf16().count() <= 4096
        && !s.chars().any(char::is_control)
}
fn instance(s: &str) -> bool {
    valid_name(s) && !s.contains('.')
}
impl Target {
    pub fn label(&self) -> &str {
        if self.id.is_empty() {
            &self.name
        } else {
            &self.id
        }
    }
    fn suggested_id(&self) -> String {
        let suffix = APPS[self.kind].to_ascii_lowercase();
        let mut id = String::new();
        for b in self.name.bytes() {
            if id.len() >= 31 - suffix.len() {
                break;
            }
            if b.is_ascii_alphanumeric() {
                id.push(b.to_ascii_lowercase() as char)
            } else if !id.is_empty() && !id.ends_with('-') {
                id.push('-')
            }
        }
        if id.is_empty() {
            return id;
        }
        format!("{}-{suffix}", id.trim_end_matches('-'))
    }
    pub fn valid(&self) -> bool {
        if self.kind >= APPS.len()
            || matches!(self.kind, NOTE | FILES | BROWSER)
            || !matches!(self.engine.as_str(), "openshell" | "podman")
            || !valid_name(&self.name)
            || !self.workdir.starts_with('/')
            || !absolute(&self.workdir)
            || !self.instance.is_empty() && !instance(&self.instance)
        {
            return false;
        }
        if self.id.is_empty() {
            // Original Rust 0.9 routes have no id, grants, local programs or alternate stores.
            return [&self.gateway, &self.workspace]
                .iter()
                .all(|s| s.is_empty() || valid_name(s))
                && [
                    &self.cwd,
                    &self.runtime_dir,
                    &self.startup,
                    &self.model,
                    &self.pi_provider,
                    &self.agent_home,
                ]
                .iter()
                .all(|s| s.is_empty())
                && !self.allow_agents;
        }
        valid_id(&self.id)
            && absolute(&self.cwd)
            && (if self.engine == "openshell" {
                valid_name(&self.gateway) && valid_name(&self.workspace)
            } else {
                self.gateway.is_empty() && self.workspace.is_empty() && self.startup.is_empty()
            })
            && [&self.runtime_dir, &self.startup]
                .iter()
                .all(|s| s.is_empty() || absolute(s))
            && (self.agent_home.is_empty()
                || self.agent_home.starts_with('/') && absolute(&self.agent_home))
            && (self.pi_provider.is_empty() || self.kind == 8 && valid_name(&self.pi_provider))
            && (self.model.is_empty() || agents::valid_model(self.kind, &self.model))
            && (!self.allow_agents || self.kind != 0)
    }
    fn parse_clipboard(text: &str) -> Option<Self> {
        if text.len() > 64 * 1024 {
            return None;
        }
        Self::import(serde_json::from_str(text).ok()?)
    }
    pub(crate) fn import(mut obj: serde_json::Value) -> Option<Self> {
        let provider = obj.get("provider")?.as_str()?;
        let k = APPS
            .iter()
            .position(|s| s.to_ascii_lowercase() == provider)?;
        if obj.get("id")?.as_str()?.is_empty() || obj.get("cwd")?.as_str()?.is_empty() {
            return None;
        }
        obj["kind"] = serde_json::json!(k);
        obj["instance"] = serde_json::json!("");
        obj["allowAgents"] = serde_json::json!(false);
        let mut value: Self = serde_json::from_value(obj).ok()?;
        if !value.valid() {
            return None;
        }
        // Local executables and grants require a separate choice in both import paths.
        value.startup.clear();
        Some(value)
    }
    pub(crate) fn restore_binding(
        &self,
        choice: &serde_json::Value,
        cwd: &Path,
        kind: usize,
        prepared: bool,
    ) -> bool {
        if choice["pluginId"] != "canvastty.container"
            || choice["kind"] != self.id
            || self.kind != kind
            || Path::new(&self.cwd) != cwd
            || !self.valid()
        {
            return false;
        }
        if !prepared {
            return choice["options"].is_null()
                || choice["options"].as_object().is_some_and(|m| m.is_empty());
        }
        let binding = &choice["ref"];
        let (project, identity) = agent::binding(self, &self.name, &self.cwd);
        binding["project"] == project
            && binding["identity"] == identity
            && binding["delegated"] == false
            && binding["sandbox"].is_null()
    }
    pub fn matches_profile(&self, profiles: &[Target]) -> bool {
        if self.id.is_empty() {
            return self.valid();
        }
        let Some(t) = profiles.iter().find(|t| t.id == self.id) else {
            return agent::matches(self);
        };
        let mut snapshot = self.clone();
        snapshot.instance.clear();
        &snapshot == t && t.valid()
    }
    pub fn host_path(&self, path: &Path) -> bool {
        self.id.is_empty()
            || Path::new(&self.cwd).is_absolute()
                && path
                    .canonicalize()
                    .is_ok_and(|d| Path::new(&self.cwd).canonicalize().is_ok_and(|p| p == d))
    }
    pub(crate) fn thread_in_use(&self, cards: &[crate::Card], thread: &str) -> bool {
        cards.iter().any(|card| {
            card.kind == self.kind
                && (card.preparing.is_some() || card.session.as_ref().is_some_and(|s| !s.closed()))
                && card.thread.as_deref().is_some_and(|id| {
                    if matches!(self.kind, 3 | 5 | 13) {
                        id == thread
                    } else {
                        id.eq_ignore_ascii_case(thread)
                    }
                })
                && card.target.as_ref().is_some_and(|t| {
                    t.engine == self.engine
                        && t.name == self.name
                        && t.workdir == self.workdir
                        && t.gateway == self.gateway
                        && t.workspace == self.workspace
                        && t.runtime_dir == self.runtime_dir
                        && t.agent_home == self.agent_home
                })
        })
    }
    pub(crate) fn can_reconnect(&self, card: &crate::Card) -> bool {
        let opt = &card.options;
        let path = |dir: &str| crate::projects::path_identity(dir, false, cfg!(windows));
        !self.id.is_empty()
            && self.kind == card.kind
            && agents::KINDS.contains(&card.kind)
            && card.plugin_owner.is_none()
            && card.preparing.is_none()
            && !card.restart.controller
            && card.restart.parent.is_none()
            && !opt.orchestrator
            && opt.lineage.is_none()
            && opt.plugins.is_empty()
            && opt.environment.is_none()
            && opt.account.is_empty()
            && opt.hermes.is_empty()
            && matches!(opt.profile.as_str(), "" | "normal")
            && card
                .session
                .as_ref()
                .map_or(!card.restart.running, |s| s.closed())
            && card.target.as_ref().is_none_or(|old| {
                old.id == self.id && old.matches_profile(std::slice::from_ref(self))
            })
            && card
                .dir
                .to_str()
                .is_some_and(|dir| path(dir) == path(&self.cwd))
    }
    fn command(
        &self,
        launch: &agents::Launch,
        resume: Option<&str>,
        pi: Option<&pi::Plan>,
    ) -> Result<Vec<String>, String> {
        let mut args = Vec::new();
        if !self.agent_home.is_empty() {
            args.extend(["bash","-c",r#"export HOME="$1"; shift; if [ -f "$HOME/.bashrc" ]; then . "$HOME/.bashrc" || exit 1; fi; cd -- "$1" && shift && exec "$@""#,"canvastty",&self.agent_home,&self.workdir].map(str::to_owned));
        }
        if self.kind == 0 {
            args.extend(["/bin/sh".to_owned(), "-l".into()]);
            return Ok(args);
        }
        let start = args.len();
        args.push(agents::command(&APPS[self.kind].to_ascii_lowercase()).to_owned());
        if !self.pi_provider.is_empty() {
            args.extend(["--provider".into(), self.pi_provider.clone()]);
        }
        args.extend(launch.container_flags(self.kind, &self.model)?);
        if self.kind == 8 {
            let plan = pi.ok_or("Pi requires a session id")?;
            args.extend(plan.args());
            if let Some(app) = &plan.app {
                args.splice(start..start, pi::extension(app));
            }
        } else if let Some(id) = resume {
            if id.is_empty() {
                match self.kind {
                    1 => args.push("resume".into()),
                    5 => args.extend(["sessions".into(), "browse".into()]),
                    _ => args.push("--continue".into()),
                }
            } else {
                args.extend(
                    crate::history::resume_args(self.kind, id).ok_or("Некорректный ID диалога")?,
                );
            }
        }
        Ok(args)
    }
}

impl crate::Workspace {
    pub(crate) fn reconnect_target(
        &mut self,
        id: u64,
        target: &Target,
        thread: &str,
    ) -> Result<(), String> {
        let invalid = "Choose a stopped agent card and a valid conversation in the same project.";
        let [_, thread] = crate::history::resume_args(target.kind, thread).ok_or(invalid)?;
        if !target.matches_profile(&self.targets)
            || target.thread_in_use(&self.cards, &thread)
            || !target.instance.is_empty()
        {
            return Err(invalid.into());
        }
        let card = self
            .cards
            .iter_mut()
            .find(|card| card.id == id && target.can_reconnect(card) && target.host_path(&card.dir))
            .ok_or(invalid)?;
        if card.thread.as_deref() != Some(&thread) || card.target.is_none() {
            card.restart.empty_pi = None;
        }
        card.target.get_or_insert_with(|| target.clone());
        card.thread = Some(thread);
        card.options = card.options.for_container();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
