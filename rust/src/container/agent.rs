//! OpenShell discovery is opt-in per application profile. The CLI cannot supply a gateway or a program.
use super::{
    runtime::{Inventory, Job},
    *,
};
use eframe::egui::Context;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

fn workspace(path: &Path) -> Option<Target> {
    let file = crate::material_text::regular(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata().ok()?;
        if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
            return None;
        }
    }
    let data = crate::material_text::read(file, 64 * 1024).ok()?;
    let mut raw: Value = serde_json::from_slice(&data).ok()?;
    let provider = raw["provider"].as_str()?;
    let kind = agents::KINDS
        .into_iter()
        .find(|&k| APPS[k].to_ascii_lowercase() == provider)?;
    for (key, value) in [
        ("engine", json!("openshell")),
        ("id", json!("workspace")),
        ("name", json!("workspace")),
        ("kind", json!(kind)),
        ("allowAgents", json!(true)),
        ("instance", json!("")),
    ] {
        raw[key] = value;
    }
    let target: Target = serde_json::from_value(raw).ok()?;
    if !target.valid()
        || !Path::new(&target.cwd).is_absolute()
        || [&target.runtime_dir, &target.startup]
            .iter()
            .any(|s| !s.is_empty() && !Path::new(s).is_absolute())
    {
        return None;
    }
    Some(target)
}
fn configured() -> Option<Target> {
    workspace(&crate::profile::config()?.join("agent-openshell.json"))
}
fn route(base: &Target, name: &str, dir: &Path) -> Option<Target> {
    if !valid_name(name) || !dir.is_absolute() {
        return None;
    }
    let root = Path::new(&base.cwd).canonicalize().ok()?;
    let real = dir.canonicalize().ok()?;
    if !real.starts_with(root) || !real.is_dir() {
        return None;
    }
    let cwd = real.to_str()?;
    #[cfg(windows)]
    let cwd = cwd.strip_prefix(r"\\?\").unwrap_or(cwd);
    let (_, key) = binding(base, name, cwd);
    let target = Target {
        id: format!("os-{}", &key[..28]),
        name: name.into(),
        cwd: cwd.into(),
        ..base.clone()
    };
    target.valid().then_some(target)
}
pub(super) fn binding(base: &Target, name: &str, cwd: &str) -> (String, String) {
    fn optional(s: &str) -> Option<&str> {
        (!s.is_empty()).then_some(s)
    }
    let project = json!([
        base.engine,
        name,
        base.workdir,
        optional(&base.gateway),
        optional(&base.workspace),
        optional(&base.runtime_dir),
        optional(&base.agent_home)
    ]);
    let digest = |data: Value| hex::encode(Sha256::digest(data.to_string().as_bytes()));
    let project = digest(project);
    let key = digest(json!([project, APPS[base.kind].to_ascii_lowercase(), cwd]));
    (project, key)
}
pub(super) fn matches(target: &Target) -> bool {
    if !target.id.starts_with("os-") || target.id.len() != 31 || !target.valid() {
        return false;
    }
    configured()
        .and_then(|base| route(&base, &target.name, Path::new(&target.cwd)))
        .is_some_and(|mut allowed| {
            allowed.instance.clone_from(&target.instance);
            &allowed == target
        })
}

#[derive(Default)]
pub(crate) struct AgentWorkspace {
    base: Option<Target>,
    inventory: Inventory,
    pending: Option<Job<Inventory>>,
    refreshed: Option<Instant>,
    problem: Option<&'static str>,
}
fn eligible(state: &str) -> bool {
    matches!(
        state.to_ascii_lowercase().as_str(),
        "ready" | "stopped" | "starting" | "provisioning"
    )
}
impl AgentWorkspace {
    pub(crate) fn waiting(&mut self, ctx: &Context) -> bool {
        let current = configured();
        if current != self.base {
            *self = Self {
                base: current,
                ..Default::default()
            };
        }
        let Some(base) = self.base.as_ref() else {
            return false;
        };
        if let Some(job) = &self.pending {
            let Some(answer) = job.take() else {
                return true;
            };
            self.pending = None;
            self.refreshed = Some(Instant::now());
            match answer {
                Ok(inventory) => {
                    self.inventory = inventory;
                    self.problem = None;
                }
                Err(_) => {
                    self.inventory = Inventory::default();
                    self.problem = Some("unavailable");
                }
            }
            return false;
        }
        if self
            .refreshed
            .is_some_and(|t| t.elapsed() < Duration::from_secs(3))
        {
            return false;
        }
        if crate::cli::launcher("openshell").is_none() {
            self.inventory = Inventory::default();
            self.problem = Some("missing-client");
            self.refreshed = Some(Instant::now());
            return false;
        }
        let target = base.clone();
        self.pending = Some(Job::spawn(ctx, move |stop| {
            runtime::inventory(&target, stop)
        }));
        true
    }
    pub(crate) fn expose(&self, result: &mut Value) {
        let Some(base) = self.base.as_ref() else {
            return;
        };
        let rows = self
            .inventory
            .containers
            .iter()
            .map(|(name, state)| json!({"name":name,"state":state}))
            .collect::<Vec<_>>();
        let id = APPS[base.kind].to_ascii_lowercase();
        result["openShell"] = json!({"gateway":base.gateway,"workspace":base.workspace,"provider":id,"sandboxes":rows});
        if let Some(reason) = self.problem {
            result["openShell"]["problem"] = json!(reason);
        }
        if self
            .inventory
            .containers
            .iter()
            .any(|(_, state)| eligible(state))
            && let Some(provider) = result["providers"]
                .as_array_mut()
                .and_then(|p| p.iter_mut().find(|v| v["id"] == id))
        {
            provider["available"] = json!(true);
        }
    }
    pub(crate) fn resolve(
        &self,
        args: &Value,
        parent: Option<&Path>,
        saved: &[Target],
    ) -> Result<Target, String> {
        let base = self
            .base
            .as_ref()
            .ok_or("No OpenShell workspace is authorized for agent discovery.")?;
        let provider = APPS[base.kind].to_ascii_lowercase();
        if self.problem.is_some() || self.pending.is_some() {
            return Err("OpenShell workspace unavailable.".into());
        }
        if ["thread", "target", "launchOptions"]
            .iter()
            .any(|k| args.get(*k).is_some())
            || args.get("provider").is_some_and(|p| p != &provider)
            || args.get("profile").is_some_and(|p| p != "normal")
        {
            return Err("Use the authorized provider and normal profile without other targets or launch options.".into());
        }
        let cwd = match args.get("cwd") {
            Some(v) => Path::new(v.as_str().ok_or("Invalid sandbox folder")?),
            None => parent.unwrap_or(Path::new(&base.cwd)),
        };
        let canonical = cwd
            .canonicalize()
            .map_err(|_| "Unavailable sandbox folder")?;
        if !cwd.is_absolute()
            || !canonical.is_dir()
            || parent
                .is_some_and(|root| !root.canonicalize().is_ok_and(|p| canonical.starts_with(p)))
        {
            return Err("Folder outside requesting project.".into());
        }
        let requested = args["sandbox"]
            .as_str()
            .filter(|s| valid_name(s))
            .ok_or("Invalid sandbox name")?;
        let choices: Vec<_> = self
            .inventory
            .containers
            .iter()
            .filter(|(_, state)| eligible(state))
            .collect();
        let has = |s: &str| choices.iter().any(|(name, _)| name == s);
        let preferred = format!("{}-{provider}", base.gateway);
        let name = if requested == "auto" {
            let selected = saved
                .iter()
                .filter(|t| {
                    t.engine == "openshell"
                        && t.runtime_dir == base.runtime_dir
                        && t.gateway == base.gateway
                        && t.workspace == base.workspace
                        && t.kind == base.kind
                        && has(&t.name)
                        && Path::new(&t.cwd)
                            .canonicalize()
                            .is_ok_and(|d| canonical.starts_with(d))
                })
                .collect::<Vec<_>>();
            let ready = choices
                .iter()
                .filter(|(_, state)| state.eq_ignore_ascii_case("ready"))
                .collect::<Vec<_>>();
            if selected.len() == 1 {
                &selected[0].name
            } else if ready.len() == 1 {
                &ready[0].0
            } else if has(&preferred) {
                &preferred
            } else if choices.len() == 1 {
                &choices[0].0
            } else {
                return Err("Choose one available OpenShell sandbox by name.".into());
            }
        } else {
            requested
        };
        if !has(name) {
            return Err("OpenShell sandbox unavailable.".into());
        }
        let target =
            route(base, name, cwd).ok_or("Folder outside the authorized OpenShell workspace.")?;
        if saved.iter().any(|item| item.id == target.id) {
            return Err("OpenShell target conflicts with a saved profile.".into());
        }
        Ok(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn setup(dir: &Path) -> AgentWorkspace {
        let path = dir.join("agent-openshell.json");
        let config = json!({"provider":"codex","gateway":"qa","workspace":"test","cwd":dir,
            "runtimeDir":dir.join("private-runtime"),"workdir":"/sandbox","agentHome":"/private-agent",
            "startup":dir.join("configured-startup")});
        fs::write(&path, config.to_string()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let base = workspace(&path).unwrap();
        AgentWorkspace {
            base: Some(base),
            inventory: Inventory {
                containers: [("dev", "READY"), ("old", "stopped"), ("other", "deleted")]
                    .map(|(name, state)| (name.into(), state.into()))
                    .into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn only_authorized_matching_workspaces_can_create_launch_routes() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let sub = project.join("subfolder");
        let outside = tmp.path().join("other");
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let mut agent = setup(&project);
        let args = json!({"sandbox":"auto","cwd":sub});
        let target = agent.resolve(&args, Some(&project), &[]).unwrap();
        assert!(target.valid() && target.allow_agents);
        assert_eq!(target.name, "dev");
        assert_eq!(target.kind, 1);
        assert_eq!(target.id.len(), 31);
        assert!(Path::new(&target.cwd).canonicalize().ok() == sub.canonicalize().ok());
        assert_eq!(
            target,
            agent
                .resolve(&json!({"sandbox":"dev","cwd":sub}), Some(&project), &[])
                .unwrap()
        );
        for bad in [
            json!({"sandbox":"unknown"}),
            json!({"sandbox":"other"}),
            json!({"sandbox":"../dev"}),
            json!({"sandbox":"auto","provider":"claude"}),
            json!({"sandbox":"auto","target":"extra"}),
            json!({"sandbox":"auto","profile":"auto"}),
            json!({"sandbox":"dev","cwd":outside}),
            json!({"sandbox":"dev","thread":"incompatible"}),
            json!({"sandbox":"dev","launchOptions":{}}),
        ] {
            assert!(agent.resolve(&bad, Some(&project), &[]).is_err(), "{bad}");
        }
        assert!(
            agent
                .resolve(&json!({"sandbox":"auto","cwd":project}), Some(&sub), &[])
                .is_err()
        );
        #[cfg(unix)]
        {
            let link = project.join("link");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert!(
                agent
                    .resolve(&json!({"sandbox":"dev","cwd":link}), None, &[])
                    .is_err()
            );
        }
        agent
            .inventory
            .containers
            .push(("another".into(), "ready".into()));
        assert!(agent.resolve(&args, None, &[]).is_err());
        let mut approved = target.clone();
        approved.id = "saved".into();
        assert_eq!(agent.resolve(&args, None, &[approved]).unwrap(), target);
    }
    #[test]
    fn inventory_exposes_names_and_states_without_host_data() {
        let tmp = tempfile::tempdir().unwrap();
        let agent = setup(tmp.path());
        let mut catalog = json!({"providers":[{"id":"codex","available":false}]});
        agent.expose(&mut catalog);
        let json = catalog.to_string();
        assert!(
            !json.contains("private") && !json.contains("startup") && !json.contains("sandbox\"")
        );
        assert_eq!(catalog["openShell"]["gateway"], "qa");
        assert_eq!(catalog["openShell"]["sandboxes"][0]["name"], "dev");
        assert_eq!(catalog["providers"][0]["available"], true);
        let path = tmp.path().join("agent-openshell.json");
        for config in [
            json!({"provider":"terminal","gateway":"qa","workspace":"dev","cwd":tmp.path(),"workdir":"/"}),
            json!({"provider":"codex","gateway":"qa","workspace":"dev","cwd":tmp.path(),"workdir":"/","startup":"relative-command"}),
            json!({"provider":"codex","gateway":"qa","workspace":"dev","cwd":tmp.path(),"workdir":"unsafe"}),
        ] {
            fs::write(&path, config.to_string()).unwrap();
            assert!(workspace(&path).is_none());
        }
    }
}
