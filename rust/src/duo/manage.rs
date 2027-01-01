//! Host-side actions are always scoped to the exact PTY, never just its numeric card ID.
use super::*;
use crate::{
    accounts, agents, pairing,
    workspace::{APPS, Card},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
const DENIED: &str = "Это действие недоступно для выбранной сессии";
const BAD: &str = "Неверные параметры карточки";
fn point(v: &Value) -> Result<Pos2, String> {
    let coord = |k: &str| {
        v[k].as_f64()
            .filter(|x| x.abs() <= 1_000_000.)
            .map(|x| x as f32)
            .ok_or(BAD)
    };
    Ok(pos2(coord("x")?, coord("y")?))
}
impl sharing::Share {
    pub(super) fn terminal_file(
        &self,
        w: &mut Workspace,
        ctx: &Context,
        cmd: &Value,
        open: bool,
        until: Instant,
    ) -> Result<Value, String> {
        let id = cmd["cardId"].as_str().ok_or(BAD)?;
        let raw = cmd["text"]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 8192)
            .ok_or(BAD)?;
        let terminal = self.selected_card(w, id, false)?;
        let xy = terminal.xy;
        let target = (|| {
            if !self.resources.files || terminal.target.is_some() {
                return None;
            }
            let path = crate::session::links::file(raw)?;
            let (path, _) = crate::session::links::resolve(&path, &terminal.dir)?;
            let scope = self.folders.locate(&path)?;
            let (verified, _file) =
                crate::files::shared::verified(&scope.root, &scope.relative).ok()?;
            (verified == path && !scope.revoked.load(std::sync::atomic::Ordering::Acquire))
                .then_some(verified)
        })();
        if Instant::now() >= until {
            return Err(DENIED.into());
        }
        if !open {
            return Ok(json!(target.is_some()));
        }
        let path = target.ok_or(DENIED)?;
        let dir = path.parent().ok_or(DENIED)?;
        let name = path.file_name().and_then(|s| s.to_str()).ok_or(DENIED)?;
        if w.card_count() >= crate::workspace::MAX_CARDS
            || w.cards.iter().filter(|c| c.kind == crate::FILES).count() >= 128
        {
            return Err(DENIED.into());
        }
        let local = w.next_thread.take();
        let created = w.add(crate::FILES, ctx);
        w.next_thread = local;
        let _ = created.ok_or(DENIED)?;
        let card = w.cards.last_mut().ok_or(DENIED)?;
        card.dir = dir.to_owned();
        card.name = dir
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        card.wh = [780., 520.];
        card.xy = xy.map(|n| (n + 60.).clamp(-1e6, 1e6));
        card.files = crate::files::Files::restore_view(&json!({"activeFile":name}));
        Ok(Value::Null)
    }
    pub(super) fn selected_card<'a>(
        &self,
        w: &'a mut Workspace,
        id: &str,
        input: bool,
    ) -> Result<&'a mut Card, String> {
        let n = id
            .parse::<u64>()
            .ok()
            .filter(|v| v.to_string() == id)
            .ok_or(BAD)?;
        let permission = self
            .selected
            .iter()
            .take(self.terminal_limit())
            .find(|p| p.card == n && (!input || p.input))
            .ok_or(DENIED)?;
        w.cards
            .iter_mut()
            .find(|c| permission.matches(c))
            .ok_or_else(|| DENIED.into())
    }

    pub(super) fn terminal_limit(&self) -> usize {
        if self.terminals_only { 8 } else { 128 }
    }
    pub(super) fn can_create(&self, w: &Workspace) -> bool {
        self.allow_create
            && !self.terminals_only
            && self.folders.has_roots()
            && self.selected.len() < self.terminal_limit()
            && w.cards
                .iter()
                .filter(|c| c.kind == 0 || agents::KINDS.contains(&c.kind))
                .count()
                < self.terminal_limit()
    }
    fn created(&mut self, card: &mut Card, at: Pos2) -> Result<u64, String> {
        card.xy = at.into();
        let id = card.id;
        self.selected.push(sharing::Access {
            card: id,
            started: card.session.as_ref().ok_or(DENIED)?.started,
            input: true,
            guest: true,
        });
        Ok(id)
    }

    pub(super) fn manage_terminal(
        &mut self,
        w: &mut Workspace,
        action: &str,
        command: &Value,
    ) -> Result<bool, String> {
        let id = command["cardId"].as_str().ok_or(BAD)?;
        let font = w.font;
        let card = self.selected_card(w, id, true)?;
        let n = card.id;
        match action {
            "rename" => {
                let value = command["text"]
                    .as_str()
                    .filter(|s| {
                        s.encode_utf16().count() <= 160
                            && !s.trim().is_empty()
                            && !s.chars().any(char::is_control)
                    })
                    .ok_or(BAD)?;
                card.name = value.trim().to_owned();
                card.title_customized = true;
            }
            "close" => {
                w.cards.retain(|c| c.id != n);
                self.selected.retain(|c| c.card != n);
                self.drag_preview = None;
                if self.focused.as_deref() == Some(id) {
                    self.focused = None;
                }
            }
            "bounds" => {
                let area = board::bounds(&command["bounds"]).ok_or(BAD)?;
                if !(280.0..=2400.0).contains(&area.width())
                    || !(160.0..=1600.0).contains(&area.height())
                {
                    return Err(BAD.into());
                }
                card.xy = area.min.into();
                card.wh = area.size().into();
                self.drag_preview = None;
            }
            "drag" => {
                if command["active"] == false {
                    self.drag_preview = None
                } else {
                    let at = point(command)?;
                    self.drag_preview = Some((
                        json!({"cardId":id,"author":"guest","x":at.x,"y":at.y,"at":lan::now()}),
                        Instant::now(),
                    ));
                }
                return Ok(false);
            }
            "resize" => {
                let size = |k: &str, max: u64| {
                    command[k]
                        .as_u64()
                        .filter(|v| (2..=max).contains(v))
                        .map(|v| v as u16)
                        .ok_or(BAD)
                };
                let mut grid = crate::screen::size(card.rect(), font);
                grid.num_cols = size("cols", 500)?;
                grid.num_lines = size("rows", 300)?;
                let session = card
                    .session
                    .as_ref()
                    .filter(|s| !s.closed())
                    .ok_or(DENIED)?;
                session.resize(grid);
                return Ok(false);
            }
            _ => return Err(DENIED.into()),
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Session, tty};
    #[test]
    fn guest_terminal_actions_need_live_permissions_and_legal_bounds() {
        let ctx = Context::default();
        let mut w = Workspace::default();
        let id = w.add(NOTE, &ctx).unwrap();
        let card = &mut w.cards[0];
        card.kind = 0;
        #[cfg(windows)]
        let shell = tty::Shell::new("cmd.exe".into(), vec!["/D".into()]);
        #[cfg(unix)]
        let shell = tty::Shell::new("/bin/sh".into(), vec![]);
        card.session = Some(
            Session::start(
                &ctx,
                tty::Options {
                    shell: Some(shell),
                    ..Default::default()
                },
                crate::screen::size(card.rect(), 14.),
                64,
            )
            .unwrap(),
        );
        let mut d = Duo {
            host: true,
            connected: true,
            approved: true,
            ..Default::default()
        };
        d.share.selected.push(sharing::Access {
            card: id,
            started: card.session.as_ref().unwrap().started,
            input: false,
            guest: false,
        });
        let title = json!({"action":"rename","cardId":id.to_string(),"text":"Test 你好"});
        let mut run = |d: &mut Duo, v| d.handle_request(&mut w, &ctx, &[], v);
        assert!(run(&mut d, title.clone()).is_err());
        d.grant(true);
        assert!(run(&mut d, title.clone()).is_err());
        d.share.selected[0].input = true;
        assert!(run(&mut d, title.clone()).unwrap().1);
        let mut bounds = json!({"action":"bounds","cardId":id.to_string(),"bounds":{"position":{"x":-20.25,"y":47},"size":{"width":700,"height":345}}});
        assert!(run(&mut d, bounds.clone()).unwrap().1);
        bounds["bounds"]["size"]["width"] = json!(99999);
        assert!(run(&mut d, bounds).is_err());
        assert!(
            run(
                &mut d,
                json!({"action":"resize","cardId":id.to_string(),"cols":88,"rows":24})
            )
            .is_ok()
        );
        assert!(
            run(
                &mut d,
                json!({"action":"resize","cardId":id.to_string(),"cols":88,"rows":0})
            )
            .is_err()
        );
        let close = json!({"action":"close","cardId":id.to_string()});
        d.grant(false);
        assert!(run(&mut d, close.clone()).is_err());
        assert_eq!(w.cards[0].name, "Test 你好");
        assert_eq!(w.cards[0].xy, [-20.25, 47.]);
        assert_eq!(w.cards[0].wh, [700., 345.]);
        d.grant(true);
        assert!(d.handle_request(&mut w, &ctx, &[], close).unwrap().1);
        assert!(w.cards.is_empty() && d.share.selected.is_empty());
    }
    #[test]
    fn no_implicit_directory_or_unapproved_remote_launcher() {
        let ctx = Context::default();
        let mut w = Workspace::default();
        let mut d = Duo {
            host: true,
            connected: true,
            approved: true,
            ..Default::default()
        };
        let command = json!({"action":"create","provider":"terminal","x":2,"y":10});
        d.grant(true);
        assert!(
            d.handle_request(&mut w, &ctx, &[], command.clone())
                .is_err()
        );
        d.share.allow_create = true;
        assert!(
            d.handle_request(&mut w, &ctx, &[], command.clone())
                .is_err()
        );
        let dir = tempfile::tempdir().unwrap();
        d.share.folders.add(dir.path().to_path_buf()).unwrap();
        for (key, val) in [
            ("cwd", json!("..")),
            ("rootId", json!("not-shared")),
            ("provider", json!("files")),
            ("role", json!("orchestrator")),
            ("profile", json!("yolo")),
            ("accountProfileId", json!("supplied")),
            ("launchOptions", json!({})),
            ("grant", json!(d.grant + 1)),
        ] {
            let mut v = command.clone();
            v[key] = val;
            assert!(d.handle_request(&mut w, &ctx, &[], v).is_err(), "{key}");
        }
        assert!(w.cards.is_empty());
    }
}

// All private identity fields stay on the host. Only opaque, room-scoped revisions
// are handed to the peer. A cosmetic rename or quota-display toggle is harmless.
#[derive(Clone, PartialEq, Eq)]
struct Identity {
    kind: usize,
    configured: Option<PathBuf>,
    program: PathBuf,
    actual: PathBuf,
    modified: std::time::SystemTime,
    len: u64,
    home: Option<(PathBuf, PathBuf)>,
}
fn identity(w: &Workspace, kind: usize, id: &str) -> Option<Identity> {
    if !agents::KINDS.contains(&kind) {
        return None;
    }
    let provider = APPS[kind].to_ascii_lowercase();
    let (configured, home) = accounts::resolve(&w.prefs, &provider, id).ok()?;
    let program = crate::cli::provider_program(&w.prefs, &provider, configured.clone())?;
    if !program.is_absolute() || !program.is_file() {
        return None;
    }
    let actual = program.canonicalize().ok()?;
    let m = std::fs::metadata(&actual).ok()?;
    let home = if let Some(path) = home {
        let full = if let Ok(rest) = path.strip_prefix("~") {
            directories::BaseDirs::new()?.home_dir().join(rest)
        } else {
            path.clone()
        };
        if !full.is_absolute() || !full.is_dir() {
            return None;
        }
        Some((path, full.canonicalize().ok()?))
    } else {
        None
    };
    Some(Identity {
        kind,
        configured,
        program,
        actual,
        modified: m.modified().ok()?,
        len: m.len(),
        home,
    })
}

pub(super) fn supported_profile(kind: usize, profile: &str) -> bool {
    agents::KINDS.contains(&kind)
        && agents::profiles(kind).any(|p| p == profile)
        && profile != "yolo"
        && !(kind == 4 && profile == "auto")
}
pub(super) fn orchestrator(w: &Workspace, kind: usize) -> bool {
    w.prefs["agentControlEnabled"] == true
        && crate::control::bridge::supports(kind)
        && w.prefs["agentIsolation"]
            .as_str()
            .is_none_or(|m| m == "off")
}
#[derive(Default)]
pub(super) struct Permission {
    pub profiles: BTreeSet<String>,
    pub orchestrator: bool,
}
struct Account {
    identity: Identity,
    revision: String,
}

#[derive(Default)]
pub(super) struct Choice {
    pub profile: String,
    pub orchestrator: bool,
    pub account: Option<(String, String)>,
}
#[derive(Default)]
pub(super) struct Launches {
    pub choices: BTreeMap<usize, Permission>,
    accounts: BTreeMap<String, Account>,
    pub detected: Vec<usize>,
    room: String,
    grant: u64,
    pub scope: String,
    peer: Option<String>,
    used: BTreeSet<String>,
    pub pending: Option<Pending>,
    pub status: Value,
    pub offers: BTreeMap<usize, Permission>,
    pub remote: Vec<Value>,
    pub selected: BTreeMap<usize, Choice>,
}
#[derive(PartialEq)]
struct Request {
    id: String,
    peer: String,
    room: String,
    scope: String,
    grant: u64,
    kind: usize,
    profile: String,
    orchestrator: bool,
    account: String,
    identity: Identity,
    directory: PathBuf,
    at: Pos2,
}
pub(super) struct Pending {
    request: Request,
    command: Value,
    until: Instant,
    pub confirmed: bool,
}
pub(super) struct Prompt {
    pub id: String,
    pub valid: bool,
    pub provider: &'static str,
    pub directory: String,
    pub account: String,
    pub profile: String,
    pub orchestrator: bool,
}
// No public constructor, serialization or Clone. The workspace consumes the decision once.
pub(crate) struct Approval(Request);
impl Approval {
    pub(crate) fn into_launch(self) -> (usize, PathBuf, agents::Launch) {
        let r = self.0;
        let mut options = agents::Launch::default();
        options.account = r.account;
        options.profile = r.profile;
        options.orchestrator = r.orchestrator;
        (r.kind, r.directory, options)
    }
}
fn key(value: &Value) -> Result<String, String> {
    value
        .as_str()
        .filter(|s| {
            (1..=80).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        .map(str::to_owned)
        .ok_or_else(|| BAD.into())
}
pub(super) fn safe_name(p: &accounts::Profile) -> bool {
    !p.name.contains(['/', '\\'])
        && [&p.id, &p.name]
            .into_iter()
            .all(|v| crate::control::redact::masked_tail(v, 80) == *v)
}
pub(super) fn redactions(w: &Workspace) -> Vec<String> {
    let mut paths = Vec::new();
    for p in accounts::read_profiles(&w.prefs) {
        for path in [p.home_path, p.binary_path] {
            if path.is_empty() {
                continue;
            }
            if let Ok(rest) = Path::new(&path).strip_prefix("~")
                && let Some(base) = directories::BaseDirs::new()
            {
                paths.push(base.home_dir().join(rest).display().to_string());
            }
            paths.push(path)
        }
    }
    if let Some(overrides) = w.prefs["providerCliOverrides"].as_object() {
        paths.extend(
            overrides
                .values()
                .filter_map(Value::as_str)
                .filter(|s| s.contains(['/', '\\']))
                .map(str::to_owned),
        );
    }
    paths.sort_by_key(|s| std::cmp::Reverse(s.len()));
    paths.dedup();
    paths
}
pub(super) fn scrub(mut text: String, private: &[String]) -> String {
    for path in private {
        if text.contains(path) {
            text = text.replace(path, "[REDACTED]")
        }
    }
    text
}
impl Launches {
    pub fn clear_permits(&mut self) {
        self.revoke();
        self.choices.clear();
        self.accounts.clear();
    }
    pub fn revoke(&mut self) {
        self.scope.clear();
        self.peer = None;
        self.used.clear();
        self.pending = None;
        self.status = Value::Null;
        self.clear_guest();
        for a in self.accounts.values_mut() {
            a.revision.clear();
        }
    }
    pub fn clear_guest(&mut self) {
        self.offers.clear();
        self.remote.clear();
        self.selected.clear();
    }
    pub fn account_enabled(&self, id: &str) -> bool {
        self.accounts.contains_key(id)
    }
    pub fn permit_account(&mut self, w: &Workspace, kind: usize, id: &str, yes: bool) -> bool {
        self.accounts.remove(id);
        if !yes {
            return true;
        }
        if !self.choices.contains_key(&kind) {
            return false;
        }
        let Some(identity) = identity(w, kind, id) else {
            return false;
        };
        self.accounts.insert(
            id.to_owned(),
            Account {
                identity,
                revision: String::new(),
            },
        );
        true
    }
    pub fn remove_provider(&mut self, kind: usize) {
        self.choices.remove(&kind);
        self.accounts.retain(|_, a| a.identity.kind != kind);
    }
    pub fn refresh(&mut self, w: &Workspace, scan: &[String]) {
        self.detected = agents::KINDS
            .into_iter()
            .filter(|&k| w.shared_provider(k, scan))
            .collect();
        self.choices.retain(|kind, _| self.detected.contains(kind));
        for (&kind, permission) in &mut self.choices {
            permission.orchestrator &= orchestrator(w, kind);
        }
        self.accounts
            .retain(|_, a| self.choices.contains_key(&a.identity.kind));
    }
    fn public(&self, w: &Workspace, p: &accounts::Profile) -> Option<Value> {
        let account = self.accounts.get(&p.id)?;
        let kind = account.identity.kind;
        if !safe_name(p)
            || !p.launcher_enabled
            || self
                .choices
                .get(&kind)
                .is_none_or(|p| p.profiles.is_empty())
            || !self.detected.contains(&kind)
            || identity(w, kind, &p.id)? != account.identity
        {
            return None;
        }
        Some(json!({"id":p.id,"name":p.name,"provider":p.provider}))
    }
    pub fn descriptor(&self, w: &Workspace, c: &Card) -> Option<Value> {
        let account = self.accounts.get(&c.options.account)?;
        if c.kind != account.identity.kind || account.revision.is_empty() {
            return None;
        }
        let p = accounts::read_profiles(&w.prefs)
            .into_iter()
            .find(|p| p.id == c.options.account)?;
        self.public(w, &p)
    }
    pub fn publish(
        &mut self,
        w: &Workspace,
        room: &str,
        grant: u64,
        out: &mut Value,
    ) -> Result<(), String> {
        if self.room != room || self.grant != grant || self.scope.is_empty() {
            if !self.room.is_empty() && self.room != room {
                self.choices.clear();
                self.accounts.clear();
            }
            self.revoke();
            self.room = room.to_owned();
            self.grant = grant;
            self.scope = pairing::id(16)?;
        }
        let mut offers = vec![];
        let mut providers = vec![];
        for (&kind, permit) in &self.choices {
            if !self.detected.contains(&kind) || permit.profiles.is_empty() {
                continue;
            }
            let provider = APPS[kind].to_ascii_lowercase();
            providers.push(provider.clone());
            offers.push(json!({"provider":provider,"profiles":permit.profiles,
                "orchestrator":permit.orchestrator && orchestrator(w,kind)}));
        }
        let mut profiles = Vec::new();
        let mut retained = BTreeSet::new();
        for p in accounts::read_profiles(&w.prefs) {
            let Some(mut row) = self.public(w, &p) else {
                continue;
            };
            let acc = self.accounts.get_mut(&p.id).ok_or(DENIED)?;
            if acc.revision.is_empty() {
                acc.revision = pairing::id(16)?;
            }
            row["revision"] = json!(acc.revision);
            row["available"] = json!(true);
            row["launcherEnabled"] = json!(true);
            row["limitsEnabled"] = json!(p.limits_enabled);
            if p.executable_only {
                row["executableOnly"] = json!(true);
            }
            retained.insert(p.id);
            profiles.push(row);
        }
        self.accounts.retain(|id, _| retained.contains(id));
        out["availableProviders"] = json!(providers);
        out["launchScope"] = json!(self.scope);
        out["launchProfiles"] = json!(offers);
        out["accounts"] = json!({"profiles":profiles,"limitProviders":[],"limits":null});
        out["launchStatus"] = self.status.clone();
        Ok(())
    }
    pub fn receive(&mut self, v: &Value) {
        let scope = v["launchScope"]
            .as_str()
            .filter(|s| pairing::valid(s, 16))
            .unwrap_or_default();
        if scope != self.scope {
            self.clear_guest();
            self.scope = scope.to_owned();
        }
        self.offers.clear();
        self.remote.clear();
        self.status = json!({"status":v["launchStatus"]["status"].as_str().unwrap_or_default()});
        if let Some(rows) = v["launchProfiles"].as_array() {
            for row in rows.iter().take(32) {
                let Some(kind) = agents::KINDS
                    .into_iter()
                    .find(|&k| row["provider"] == APPS[k].to_ascii_lowercase())
                else {
                    continue;
                };
                let profiles = agents::profiles(kind)
                    .filter(|p| {
                        supported_profile(kind, p)
                            && row["profiles"]
                                .as_array()
                                .is_some_and(|a| a.iter().any(|n| n == p))
                    })
                    .map(str::to_owned)
                    .collect::<BTreeSet<_>>();
                if !profiles.is_empty() {
                    self.offers.insert(
                        kind,
                        Permission {
                            profiles,
                            orchestrator: row["orchestrator"] == true
                                && crate::control::bridge::supports(kind),
                        },
                    );
                }
            }
        }
        if let Some(rows) = v["accounts"]["profiles"].as_array() {
            for row in rows.iter().take(64) {
                let valid = |k: &str| {
                    row[k].as_str().is_some_and(|s| {
                        !s.trim().is_empty() && s.len() <= 320 && !s.chars().any(char::is_control)
                    })
                };
                if row["available"] == true
                    && row["launcherEnabled"] == true
                    && valid("id")
                    && valid("revision")
                    && valid("name")
                    && matches!(row["provider"].as_str(), Some("codex" | "claude"))
                {
                    self.remote.push(json!({"provider":row["provider"],"id":row["id"],"name":row["name"],"revision":row["revision"]}));
                }
            }
        }
    }
}

impl Duo {
    fn validate_agent(&self, w: &Workspace, scan: &[String], v: &Value) -> Result<Request, String> {
        let share = &self.share;
        let launch = &share.launches;
        if !self.host
            || !self.connected
            || !self.can_edit()
            || !share.can_create(w)
            || share.workspace.is_empty()
            || launch.room != share.workspace
            || launch.scope.is_empty()
            || v["launchScope"] != launch.scope
            || v["grant"] != self.grant
            || launch.grant != self.grant
        {
            return Err(DENIED.into());
        }
        let peer = key(&v["peer"])?;
        if launch.peer.as_ref().is_some_and(|p| p != &peer) {
            return Err(DENIED.into());
        }
        let kind = agents::KINDS
            .into_iter()
            .find(|&n| v["provider"] == APPS[n].to_ascii_lowercase())
            .ok_or(BAD)?;
        let permit = launch.choices.get(&kind).ok_or(DENIED)?;
        let profile = v
            .get("profile")
            .map_or(Some("normal"), Value::as_str)
            .ok_or(BAD)?;
        let role = v
            .get("role")
            .map_or(Some("agent"), Value::as_str)
            .ok_or(BAD)?;
        if !launch.detected.contains(&kind)
            || !w.shared_provider(kind, scan)
            || !permit.profiles.contains(profile)
            || !supported_profile(kind, profile)
            || !matches!(role, "agent" | "orchestrator")
            || role == "orchestrator" && (!permit.orchestrator || !orchestrator(w, kind))
        {
            return Err(DENIED.into());
        }
        let account = match (v.get("accountProfileId"), v.get("accountProfileRevision")) {
            (None, None) => String::new(),
            (Some(Value::String(id)), Some(Value::String(rev))) => {
                let a = launch.accounts.get(id).ok_or(DENIED)?;
                if a.identity.kind != kind || rev.is_empty() || &a.revision != rev {
                    return Err(DENIED.into());
                }
                id.clone()
            }
            _ => return Err(DENIED.into()),
        };
        let identity = identity(w, kind, &account).ok_or(DENIED)?;
        if !account.is_empty()
            && launch
                .accounts
                .get(&account)
                .is_none_or(|a| a.identity != identity)
        {
            return Err(DENIED.into());
        }
        let directory = share.folders.launch_dir(v).ok_or(DENIED)?.to_owned();
        Ok(Request {
            id: key(&v["id"])?,
            peer,
            room: share.workspace.clone(),
            scope: launch.scope.clone(),
            grant: self.grant,
            kind,
            profile: profile.to_owned(),
            orchestrator: role == "orchestrator",
            account,
            identity,
            directory,
            at: point(v)?,
        })
    }
    pub(super) fn request_session(
        &mut self,
        w: &mut Workspace,
        ctx: &Context,
        scan: &[String],
        v: &Value,
    ) -> Result<Option<u64>, String> {
        self.share
            .selected
            .retain(|a| w.cards.iter().any(|c| a.matches(c)));
        if !self.can_edit()
            || !self.approved
            || !self.connected
            || !self.host
            || !self.share.can_create(w)
            || v.get("grant").is_some_and(|g| g != self.grant)
            || v.as_object().is_none_or(|o| {
                o.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "action"
                            | "id"
                            | "peer"
                            | "at"
                            | "grant"
                            | "launchScope"
                            | "provider"
                            | "profile"
                            | "role"
                            | "cwd"
                            | "rootId"
                            | "x"
                            | "y"
                            | "accountProfileId"
                            | "accountProfileRevision"
                    )
                })
            })
        {
            return Err(DENIED.into());
        }
        if v.get("provider").is_none_or(|p| p == "terminal") {
            if v.get("profile").is_some_and(|p| p != "normal")
                || v.get("role").is_some_and(|r| r != "agent")
                || v.get("accountProfileId").is_some()
                || v.get("accountProfileRevision").is_some()
            {
                return Err(DENIED.into());
            }
            let cwd = self.share.folders.launch_dir(v).ok_or(DENIED)?;
            let at = point(v)?;
            let mut options = agents::Launch::default();
            options.profile = "normal".into();
            let card = w.add_shared(0, ctx, scan, cwd, options).ok_or(DENIED)?;
            return self.share.created(card, at).map(Some);
        }
        let request = self.validate_agent(w, scan, v)?;
        let launch = &mut self.share.launches;
        if launch.pending.is_some()
            || launch.used.len() >= 10_000
            || !launch.used.insert(request.id.clone())
        {
            return Err(DENIED.into());
        }
        launch.peer = Some(request.peer.clone());
        launch.status = json!({"id":request.id,"status":"pending"});
        launch.pending = Some(Pending {
            request,
            command: v.clone(),
            confirmed: false,
            until: Instant::now() + Duration::from_secs(60),
        });
        ctx.request_repaint();
        Ok(None)
    }
    fn approve_launch(
        &mut self,
        w: &Workspace,
        scan: &[String],
        id: &str,
    ) -> Result<Approval, String> {
        let p = self.share.launches.pending.take().ok_or(DENIED)?;
        if !p.confirmed
            || p.request.id != id
            || Instant::now() >= p.until
            || p.request != self.validate_agent(w, scan, &p.command)?
        {
            return Err(DENIED.into());
        }
        Ok(Approval(p.request))
    }
    pub(super) fn settle_launch(
        &mut self,
        w: &mut Workspace,
        ctx: &Context,
        scan: &[String],
        id: &str,
        accept: bool,
    ) -> bool {
        let started = if accept {
            self.approve_launch(w, scan, id).and_then(|approval| {
                let at = approval.0.at;
                let card = w.add_duo_approved(ctx, scan, approval).ok_or(DENIED)?;
                // A one-use decision never opts the guest-created agent into startup.
                card.restart.skip = true;
                self.share.created(card, at)
            })
        } else {
            self.share.launches.pending = None;
            Err(DENIED.into())
        };
        self.share.launches.status = match started {
            Ok(card) => json!({"id":id,"status":"started","createdId":card.to_string()}),
            Err(_) => json!({"id":id,"status":"declined"}),
        };
        if accept && started.is_err() {
            self.message = DENIED.into()
        }
        started.is_ok()
    }
    pub(super) fn pending_launch(&self, w: &Workspace, scan: &[String]) -> Option<Prompt> {
        let p = self.share.launches.pending.as_ref()?;
        let r = &p.request;
        let valid = Instant::now() < p.until
            && self
                .validate_agent(w, scan, &p.command)
                .is_ok_and(|now| now == *r);
        let account = accounts::read_profiles(&w.prefs)
            .into_iter()
            .find(|a| a.id == r.account)
            .map(|a| a.name)
            .unwrap_or_default();
        Some(Prompt {
            id: r.id.clone(),
            valid,
            provider: APPS[r.kind],
            directory: r.directory.display().to_string(),
            account,
            profile: r.profile.clone(),
            orchestrator: r.orchestrator,
        })
    }
}

pub(super) fn caption(row: &Value, l: usize) -> String {
    let mut title = row["title"].as_str().unwrap_or("Terminal").to_owned();
    if let Some(name) = row["accountProfile"]["name"]
        .as_str()
        .filter(|s| s.chars().count() <= 80 && !s.chars().any(char::is_control))
    {
        title.push_str(" · ");
        title.push_str(name);
    }
    if row["role"] == "orchestrator" {
        title.push_str([" · Оркестратор", " · Orchestrator"][l]);
    }
    if let Some(p) = row["profile"].as_str().filter(|p| *p != "normal") {
        let label = crate::launch_dialog::mode(p, l);
        if !label.is_empty() {
            title.push_str(" · ");
            title.push_str(label);
        }
    }
    title
}

#[cfg(test)]
mod consent_tests {
    use super::*;
    use std::fs;
    struct Setup {
        tmp: tempfile::TempDir,
        w: Workspace,
        duo: Duo,
        scan: Vec<String>,
        ctx: Context,
    }
    impl Setup {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            for p in ["shared", "private-home", "alternate"] {
                fs::create_dir(tmp.path().join(p)).unwrap();
            }
            let exe = tmp
                .path()
                .join(format!("fixture{}", std::env::consts::EXE_SUFFIX));
            fs::write(&exe, b"synthetic metadata, never executable code").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
            }
            let mut w = Workspace::default();
            w.prefs["agentControlEnabled"] = json!(true);
            w.prefs["agentIsolation"] = json!("off");
            w.prefs["providerCliOverrides"] = json!({"codex":exe});
            w.prefs["agentAccountProfiles"] = json!([{"id":"primary","provider":"codex","name":"Host A","launcherEnabled":true,"homePath":tmp.path().join("private-home"),"binaryPath":exe,"accountScope":"private-scope","extra":"fixture-only"},
                {"id":"other","provider":"codex","name":"Other host profile","launcherEnabled":true,"homePath":tmp.path().join("alternate"),"binaryPath":exe}]);
            let mut scan = vec![String::new(); APPS.len()];
            scan[1] = "synthetic".into();
            let mut duo = Duo {
                host: true,
                approved: true,
                connected: true,
                ..Default::default()
            };
            duo.share.folders.add(tmp.path().join("shared")).unwrap();
            duo.share.allow_create = true;
            duo.share.launches.refresh(&w, &scan);
            duo.grant(true);
            Self {
                tmp,
                w,
                duo,
                scan,
                ctx: Context::default(),
            }
        }
        fn offer(&mut self) {
            let launch = &mut self.duo.share.launches;
            launch.choices.insert(
                1,
                Permission {
                    profiles: BTreeSet::from(["normal".into(), "plan".into()]),
                    orchestrator: true,
                },
            );
            assert!(launch.permit_account(&self.w, 1, "primary", true));
        }
        fn snapshot(&mut self) -> Value {
            self.duo.snapshot(&self.w, false).unwrap()
        }
        fn request(&mut self) -> Value {
            let snapshot = self.snapshot();
            let account = &snapshot["accounts"]["profiles"][0];
            json!({"action":"create","id":"unique","peer":"guest","launchScope":snapshot["launchScope"],"grant":self.duo.grant,
                "provider":"codex","profile":"plan","role":"orchestrator","accountProfileId":account["id"],"accountProfileRevision":account["revision"],"x":20,"y":10})
        }
        fn submit(&mut self, v: &Value) -> Result<(Value, bool), String> {
            self.duo
                .handle_request(&mut self.w, &self.ctx, &self.scan, v.clone())
        }
        fn queue(&mut self, v: &Value) {
            let (response, changed) = self.submit(v).unwrap();
            assert!(!changed && self.w.cards.is_empty());
            assert_eq!(response["launchStatus"]["status"], "pending");
            assert!(response.get("createdId").is_none());
            self.duo.share.launches.pending.as_mut().unwrap().confirmed = true;
        }
        fn approve(&mut self) -> Result<Approval, String> {
            self.duo.approve_launch(&self.w, &self.scan, "unique")
        }
    }

    #[test]
    fn full_canvas_counts_all_host_sessions_while_limited_mode_caps_selection_at_eight() {
        let mut f = Setup::new();
        assert_eq!(f.duo.share.terminal_limit(), 128);
        let mut rows=(0..128).map(|i|json!({"id":format!("t{i}"),"provider":"terminal","profile":"normal","cwd":f.tmp.path(),"position":{"x":i,"y":1}})).collect::<Vec<_>>();
        let last = rows.pop().unwrap();
        f.w.import_records(&rows, false).unwrap();
        assert_eq!(f.w.cards.len(), 127);
        assert_eq!(f.snapshot()["canCreate"], true);
        f.w.import_records(&[last], false).unwrap();
        assert_eq!(f.w.cards.len(), 128);
        assert_eq!(f.snapshot()["canCreate"], false);
        assert!(f.submit(&json!({"action":"create","x":1,"y":2})).is_err());
        f.duo.share.terminals_only = true;
        assert_eq!(f.duo.share.terminal_limit(), 8);
        assert!(f.snapshot().get("accounts").is_none());
        assert!(!f.duo.share.can_create(&f.w));
    }
    #[test]
    fn headless_host_dialog_never_approves_on_open() {
        let mut f = Setup::new();
        f.offer();
        let request = f.request();
        f.submit(&request).unwrap();
        let mut fonts = FontDefinitions::default();
        for name in ["sans-bold", "mono-bold"] {
            fonts.families.insert(
                FontFamily::Name(name.into()),
                fonts.families[&FontFamily::Proportional].clone(),
            );
        }
        f.ctx.set_fonts(fonts);
        for locale in ["ru", "en"] {
            f.w.prefs["locale"] = json!(locale);
            let output = f.ctx.run(RawInput::default(), |ctx| {
                assert!(!f.duo.show(ctx, &mut f.w, &f.scan));
            });
            assert!(!output.shapes.is_empty());
            assert!(!f.duo.share.launches.pending.as_ref().unwrap().confirmed);
            assert!(f.w.cards.is_empty());
        }
    }
    #[cfg(unix)]
    #[test]
    fn approved_native_route_opens_one_scoped_pty_and_guest_terminal_never_observes_codex() {
        let mut f = Setup::new();
        // A temporary no-op executable substitutes for the provider. No real CLI, hooks or profiles.
        let exe = f.w.prefs["agentAccountProfiles"][0]["binaryPath"]
            .as_str()
            .unwrap();
        fs::copy("/usr/bin/true", exe).unwrap();
        for k in [
            "baseProtectionEnabled",
            "agentLifecycleHooksEnabled",
            "browserAgentAccess",
            "agentControlEnabled",
        ] {
            f.w.prefs[k] = json!(false);
        }
        f.offer();
        let mut request = f.request();
        request["role"] = json!("agent");
        f.queue(&request);
        assert!(
            f.duo
                .settle_launch(&mut f.w, &f.ctx, &f.scan, "unique", true)
        );
        assert!(
            !f.duo
                .settle_launch(&mut f.w, &f.ctx, &f.scan, "unique", true)
        );
        assert_eq!(f.w.cards.len(), 1);
        let card = &f.w.cards[0];
        assert!(card.restart.skip && card.session.is_some());
        assert_eq!(card.options.account, "primary");
        let state = f.snapshot();
        assert_eq!(
            state["cards"][0]["accountProfile"],
            json!({"id":"primary","name":"Host A","provider":"codex"})
        );
        assert_eq!(state["cards"][0]["profile"], "plan");
        let terminal =
            json!({"action":"create","provider":"terminal","x":1,"y":2,"grant":f.duo.grant});
        f.submit(&terminal).unwrap();
        let shell = &f.w.cards[1];
        assert!(shell.restart.shared_terminal && !shell.local_terminal());
        assert!(shell.session.as_ref().unwrap().shell_codex.is_none());
    }
    #[test]
    fn host_lists_only_consented_public_descriptors_and_revokes_on_account_change() {
        let mut f = Setup::new();
        let none = f.snapshot();
        assert_eq!(none["availableProviders"], json!([]));
        assert_eq!(none["accounts"]["profiles"], json!([]));
        f.offer();
        let first = f.snapshot();
        assert_eq!(first["availableProviders"], json!(["codex"]));
        assert_eq!(first["accounts"]["profiles"].as_array().unwrap().len(), 1);
        let wire = first.to_string();
        for forbidden in [
            "private-home",
            "binaryPath",
            "homePath",
            "accountScope",
            "private-scope",
            "Other host profile",
            "fixture-only",
            "launchOptions",
            "history",
        ] {
            assert!(!wire.contains(forbidden), "{forbidden}");
        }
        let revision = &first["accounts"]["profiles"][0]["revision"];
        assert!(revision.as_str().is_some_and(|v| pairing::valid(v, 16)));
        f.w.prefs["agentAccountProfiles"][0]["name"] = json!("Renamed");
        f.w.prefs["agentAccountProfiles"][0]["limitsEnabled"] = json!(false);
        let renamed = f.snapshot();
        assert_eq!(renamed["accounts"]["profiles"][0]["revision"], *revision);
        assert_eq!(renamed["accounts"]["profiles"][0]["name"], "Renamed");
        f.w.prefs["agentAccountProfiles"][0]["homePath"] = json!(f.tmp.path().join("alternate"));
        assert_eq!(f.snapshot()["accounts"]["profiles"], json!([]));
        f.offer();
        assert_ne!(
            f.snapshot()["accounts"]["profiles"][0]["revision"],
            *revision
        );
        f.duo.grant(false);
        let revoked = f.snapshot();
        assert!(revoked.get("accounts").is_none() && revoked.get("launchProfiles").is_none());
    }
    #[test]
    fn only_one_local_consent_can_authorize_the_exact_request() {
        let mut f = Setup::new();
        f.offer();
        let request = f.request();
        f.queue(&request);
        assert!(f.submit(&request).is_err());
        let approval = f.approve().unwrap();
        assert!(f.approve().is_err());
        assert!(f.submit(&request).is_err());
        let (kind, dir, launch) = approval.into_launch();
        assert_eq!(kind, 1);
        assert_eq!(dir, f.tmp.path().join("shared").canonicalize().unwrap());
        assert!(launch.orchestrator);
        assert_eq!(launch.profile, "plan");
        assert_eq!(launch.account, "primary");
        assert!(
            !launch.confirmed
                && launch.initial.is_none()
                && launch.plugins.is_empty()
                && launch.environment.is_none()
        );
        // The ordinary entry point cannot turn these fields into a privileged launch.
        assert!(
            f.w.add_shared(kind, &f.ctx, &f.scan, &dir, launch)
                .is_none()
        );
        assert!(f.w.cards.is_empty());
    }
    #[test]
    fn denial_unconfirmed_prompt_and_replay_never_start_a_process() {
        let mut f = Setup::new();
        f.offer();
        let mut request = f.request();
        f.submit(&request).unwrap();
        assert!(f.approve().is_err());
        assert!(f.submit(&request).is_err());
        request["id"] = json!("new-request");
        f.queue(&request);
        assert!(
            !f.duo
                .settle_launch(&mut f.w, &f.ctx, &f.scan, "new-request", false)
        );
        assert_eq!(f.duo.share.launches.status["status"], "declined");
        assert!(f.submit(&request).is_err());
        assert!(f.w.cards.is_empty());
    }
    #[test]
    fn stale_permissions_room_caller_and_account_bindings_fail_at_confirmation() {
        for change in [
            "revoke",
            "regrant",
            "expiry",
            "timeout",
            "peer",
            "workspace",
            "request",
            "provider",
            "profile",
            "role",
            "control",
            "account",
            "rename-bin",
            "binary",
            "disabled",
            "removed",
            "scan",
            "folder",
            "disconnected",
        ] {
            let mut f = Setup::new();
            f.offer();
            let req = f.request();
            f.queue(&req);
            let launch = &mut f.duo.share.launches;
            let account = &mut f.w.prefs["agentAccountProfiles"][0];
            match change {
                "revoke" => f.duo.grant(false),
                "regrant" => f.duo.grant(true),
                "expiry" => f.duo.deadline = Some(Instant::now()),
                "timeout" => launch.pending.as_mut().unwrap().until = Instant::now(),
                "peer" => launch.peer = Some("different".to_owned()),
                "workspace" => f.duo.share.workspace = "other".into(),
                "request" => launch.pending.as_mut().unwrap().command["x"] = json!(320),
                "provider" => launch.remove_provider(1),
                "profile" => {
                    launch.choices.get_mut(&1).unwrap().profiles.remove("plan");
                }
                "role" => launch.choices.get_mut(&1).unwrap().orchestrator = false,
                "control" => f.w.prefs["agentControlEnabled"] = json!(false),
                "account" => account["homePath"] = json!(f.tmp.path().join("alternate")),
                "rename-bin" => account["binaryPath"] = json!(f.tmp.path().join("missing")),
                "binary" => fs::write(account["binaryPath"].as_str().unwrap(), b"changed").unwrap(),
                "disabled" => account["launcherEnabled"] = json!(false),
                "removed" => f.w.prefs["agentAccountProfiles"] = json!([]),
                "scan" => f.scan[1].clear(),
                "folder" => fs::remove_dir(f.tmp.path().join("shared")).unwrap(),
                "disconnected" => f.duo.connected = false,
                _ => unreachable!(),
            }
            assert!(f.approve().is_err(), "{change}");
            assert!(f.w.cards.is_empty(), "{change}");
        }
    }
    #[test]
    fn unknown_agents_profiles_unsafe_fields_and_old_revisions_are_not_requestable() {
        let mut f = Setup::new();
        f.offer();
        let request = f.request();
        for (key, value) in [
            ("profile", json!("yolo")),
            ("profile", json!("acceptEdits")),
            ("role", json!("admin")),
            ("provider", json!("claude")),
            ("provider", json!("files")),
            ("accountProfileId", json!("other")),
            ("accountProfileRevision", json!("fake")),
            ("accountProfileRevision", Value::Null),
            ("launchOptions", json!({})),
            ("command", json!("ignored")),
            ("history", json!([])),
            ("env", json!({})),
            ("threadId", json!("unknown")),
            ("homePath", json!("/path")),
            ("binaryPath", json!("/bin/false")),
            ("launchScope", json!("another")),
            ("peer", Value::Null),
        ] {
            let mut bad = request.clone();
            bad[key] = value;
            assert!(f.submit(&bad).is_err(), "{key}");
        }
        let mut missing = request.clone();
        missing
            .as_object_mut()
            .unwrap()
            .remove("accountProfileRevision");
        assert!(f.submit(&missing).is_err());
        f.duo.grant(false);
        f.duo.grant(true);
        let mut next = f.request();
        assert_ne!(
            next["accountProfileRevision"],
            request["accountProfileRevision"]
        );
        next["accountProfileRevision"] = request["accountProfileRevision"].clone();
        assert!(f.submit(&next).is_err());
        let mut other = Setup::new();
        other.offer();
        let mut foreign = other.request();
        foreign["accountProfileRevision"] = request["accountProfileRevision"].clone();
        assert!(other.submit(&foreign).is_err());
        assert!(f.w.cards.is_empty() && other.w.cards.is_empty());
    }
    #[test]
    fn guest_catalog_and_card_title_never_copy_private_launcher_data() {
        let mut f = Setup::new();
        f.offer();
        let mut snapshot = f.snapshot();
        snapshot["accounts"]["profiles"][0]["binaryPath"] = json!("/not-allowed");
        let mut guest = Launches::default();
        guest.receive(&snapshot);
        assert_eq!(guest.remote.len(), 1);
        assert!(guest.remote[0].get("binaryPath").is_none());
        assert!(guest.offers[&1].profiles.contains("plan"));
        assert!(guest.offers[&1].orchestrator);
        f.w.add(crate::workspace::NOTE, &f.ctx).unwrap();
        let c = &mut f.w.cards[0];
        c.kind = 1;
        c.options.account = "primary".into();
        let public = f
            .duo
            .share
            .launches
            .descriptor(&f.w, &f.w.cards[0])
            .unwrap();
        assert_eq!(
            public,
            json!({"id":"primary","name":"Host A","provider":"codex"})
        );
        let title = caption(
            &json!({"title":"Shared","provider":"codex","profile":"plan","role":"orchestrator","accountProfile":public}),
            1,
        );
        assert!(title.contains("Host A") && title.contains("Orchestrator"));
        let text = format!(
            "{} {}",
            f.w.prefs["agentAccountProfiles"][0]["homePath"]
                .as_str()
                .unwrap(),
            f.w.prefs["agentAccountProfiles"][0]["binaryPath"]
                .as_str()
                .unwrap()
        );
        assert_eq!(scrub(text, &redactions(&f.w)), "[REDACTED] [REDACTED]");
    }
}
