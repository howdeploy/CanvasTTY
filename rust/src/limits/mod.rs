//! Selected HOME quota rows. Network responses and account credentials never enter the workspace.
pub(crate) mod jobs;
mod source;
#[cfg(test)]
mod tests;
mod view;
mod windows;

use crate::{accounts, agents, workspace::APPS};
use eframe::egui::Context;
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, TryRecvError},
    },
    time::{Duration, Instant},
};

const PROTOCOL: &str = "limitProtocolError";
const KINDS: [usize; 7] = [1, 2, 7, 4, 3, 6, 15];

struct Policy {
    enabled: bool,
    collect_history: bool,
}
fn interactive_limits(interactive: bool, testing: bool, offline: bool) -> Policy {
    // Real windows may read the selected providers in either workspace.
    // Running the visual harness or a test must never start account queries.
    let enabled = interactive && !offline;
    Policy {
        enabled,
        collect_history: enabled && !testing,
    }
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    #[serde(skip)]
    observed: bool,
    #[serde(skip)]
    scope: Option<String>,
    id: String,
    bucket_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    bucket_label: Option<String>,
    slot: &'static str,
    label: Option<String>,
    used: Option<f64>,
    limit: Option<f64>,
    #[serde(rename = "windowMinutes")]
    minutes: Option<u32>,
    #[serde(rename = "usedPercent")]
    percent: Option<f64>,
    #[serde(rename = "resetsAt")]
    reset: Option<i64>,
    #[serde(skip)]
    bucket: Option<String>,
    #[serde(rename = "isDefaultBucket")]
    main: bool,
}
type ReadResult = Result<Vec<Window>, &'static str>;

#[derive(PartialEq, Eq, Clone)]
struct Scope {
    kind: usize,
    profile: Option<String>,
    name: String,
    home: Option<PathBuf>,
    cli: PathBuf,
}
fn absolute_home(path: &str) -> Option<PathBuf> {
    let p = PathBuf::from(path);
    if let Ok(suffix) = p.strip_prefix("~") {
        return Some(directories::BaseDirs::new()?.home_dir().join(suffix));
    }
    p.is_absolute().then_some(p)
}
fn plan(prefs: &Value, detected: &[String]) -> Vec<Scope> {
    let mut rows = vec![];
    let home = prefs["homeLayout"]
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v["widgetId"] == "core.limits"));
    if !home {
        return rows;
    }
    let profiles = accounts::read_profiles(prefs);
    for kind in KINDS {
        let provider = APPS[kind].to_ascii_lowercase();
        let selected = prefs["homeLimitProviders"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == &provider));
        if !selected {
            continue;
        }
        let cli = detected
            .get(kind)
            .filter(|v| agents::available(detected, kind) && !v.is_empty())
            .map(PathBuf::from);
        let mut profiles = profiles
            .iter()
            .filter(|p| p.provider == provider && !p.executable_only)
            .peekable();
        if profiles.peek().is_none() {
            if let Some(cli) = cli {
                rows.push(Scope {
                    kind,
                    cli,
                    profile: None,
                    name: String::new(),
                    home: None,
                })
            }
            continue;
        }
        for p in profiles.filter(|p| p.limits_enabled) {
            if let Some(dir) = absolute_home(&p.home_path)
                && let Some(cli) = absolute_home(&p.binary_path).or_else(|| cli.clone())
            {
                rows.push(Scope {
                    kind,
                    cli,
                    profile: Some(p.id.clone()),
                    name: p.name.clone(),
                    home: Some(dir),
                })
            }
        }
    }
    rows
}
struct Row {
    target: Scope,
    data: Vec<Window>,
    problem: Option<&'static str>,
    retry_at: Instant,
    checked_at: i64,
    fetched_at: Option<i64>,
}
impl Row {
    fn update(&mut self, result: ReadResult, now: Instant) {
        self.checked_at = chrono::Utc::now().timestamp_millis();
        self.retry_at = now
            + Duration::from_secs(if matches!(result, Err("limitRateLimited")) {
                300
            } else {
                60
            });
        match result {
            Ok(windows) => {
                // A weekly session-log fallback can be displayed, but is not a fresh CLI response.
                let replay = self.target.kind == 1 && windows.iter().any(|w| !w.observed);
                self.fetched_at = (!replay).then_some(self.checked_at);
                self.problem = replay.then_some("limitRefreshError");
                self.data = windows;
            }
            Err(e) => {
                if !matches!(e, "limitTimeout" | "limitRateLimited" | "limitRefreshError") {
                    self.data.clear();
                    self.fetched_at = None;
                }
                self.problem = Some(e);
            }
        }
    }

    fn plugin_value(&self) -> Value {
        use serde_json::json;
        let source = match self.target.kind {
            1 => "codex-app-server",
            2 => "claude-usage-api",
            3 => "opencode-go-usage-api",
            4 => "kimi-usage-api",
            6 => "grok-billing-api",
            7 => "qwen-cli",
            15 => "antigravity-cli",
            _ => unreachable!(),
        };
        let mut row =
            json!({"provider": APPS[self.target.kind].to_ascii_lowercase(), "source":source});
        // Only public profile labels and IDs are part of the plugin API. Never serialize Scope.
        if let Some(id) = &self.target.profile {
            row["accountProfileId"] = json!(id);
            row["accountProfileName"] = json!(self.target.name);
        }
        if let Some(at) = self.fetched_at {
            row["fetchedAt"] = json!(at);
            row["windows"] = json!(self.data);
            row["state"] = json!("available");
        }
        if let Some(reason) = self.problem {
            if self.fetched_at.is_some() {
                row["state"] = json!("stale");
                row["failedAt"] = json!(self.checked_at);
            } else {
                row["state"] = json!("unavailable");
                row["checkedAt"] = json!(self.checked_at);
            }
            row["reason"] = json!(match reason {
                "limitCliNotFound" => "cli-not-found",
                "limitNotAuthenticated" => "not-authenticated",
                "limitSessionExpired" => "session-expired",
                "limitSubscriptionRequired" => "subscription-required",
                "limitUnsupported" => "unsupported-protocol",
                "limitTimeout" => "timeout",
                "limitRateLimited" => "rate-limited",
                "limitApiProfile" => "api-profile",
                _ => "protocol-error",
            });
        }
        row
    }
}

struct Batch {
    replies: mpsc::Receiver<(usize, ReadResult)>,
    cancel: Arc<jobs::Pool>,
}
impl Drop for Batch {
    fn drop(&mut self) {
        self.cancel.stop()
    }
}

#[derive(Default)]
pub struct Monitor {
    enabled: bool,
    journal: crate::usage::Journal,
    rows: Vec<Row>,
    batch: Option<Batch>,
    next_sync: Option<Instant>,
}
impl Monitor {
    pub(crate) fn default_snapshot(&self) -> Value {
        let mut snapshot = self.plugin_snapshot()["snapshot"].take();
        if let Some(rows) = snapshot["providers"].as_array_mut() {
            rows.retain(|row| row.get("accountProfileId").is_none());
            if rows.is_empty() {
                return Value::Null;
            }
        }
        snapshot
    }
    pub(crate) fn plugin_snapshot(&self) -> Value {
        let providers = self
            .rows
            .iter()
            .filter(|r| !matches!(r.problem, Some("limitLoading" | "limitUnavailable")))
            .map(Row::plugin_value)
            .collect::<Vec<_>>();
        serde_json::json!({"state":"ready","snapshot":{"fetchedAt":self.rows.iter().map(|r|r.checked_at).max().unwrap_or_default(),"providers":providers}})
    }
    pub fn invalidate(&mut self) {
        self.next_sync = None;
    }
    fn sync(&mut self, targets: Vec<Scope>, now: Instant, enabled: bool) {
        if self.enabled == enabled && self.rows.iter().map(|r| &r.target).eq(targets.iter()) {
            return;
        }
        self.enabled = enabled;
        self.batch = None;
        self.rows = targets
            .into_iter()
            .map(|target| {
                let problem = if target.kind == 7 {
                    "limitUnsupported"
                } else if enabled {
                    "limitLoading"
                } else {
                    "limitUnavailable"
                };
                Row {
                    target,
                    problem: Some(problem),
                    data: vec![],
                    retry_at: now,
                    checked_at: chrono::Utc::now().timestamp_millis(),
                    fetched_at: None,
                }
            })
            .collect();
    }
    fn measurements(rows: &[Row]) -> Vec<crate::usage::Sample> {
        let mut samples = Vec::new();
        for row in rows {
            if !matches!(row.target.kind, 1 | 2)
                || row.target.profile.is_some()
                || row.problem.is_some()
            {
                continue;
            }
            let Some(at) = row.fetched_at else {
                continue;
            };
            for w in row.data.iter().filter(|w| w.observed) {
                if let Some(percent) = w.percent {
                    samples.push(crate::usage::Sample::new(
                        &APPS[row.target.kind].to_ascii_lowercase(),
                        &w.id,
                        w.scope.clone(),
                        at,
                        w.reset,
                        percent,
                    ));
                }
            }
        }
        samples
    }
    pub fn poll(
        &mut self,
        ctx: &Context,
        prefs: &Value,
        scan: &[String],
        _usage: bool,
        read: bool,
    ) {
        static OFFLINE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
            std::env::args_os()
                .skip(1)
                .any(|arg| arg == "--no-limit-reads")
        });
        let policy = interactive_limits(read && !cfg!(test), *crate::profile::TESTING, *OFFLINE);
        self.tick(ctx, prefs, scan, policy);
    }
    fn tick(&mut self, ctx: &Context, prefs: &Value, scan: &[String], policy: Policy) {
        let now = Instant::now();
        if self.enabled != policy.enabled || self.next_sync.is_none_or(|time| now >= time) {
            self.sync(plan(prefs, scan), now, policy.enabled);
            self.next_sync = Some(now + Duration::from_millis(500));
        }
        if !policy.enabled {
            return;
        }
        if policy.collect_history {
            self.journal
                .poll(ctx, now, || Self::measurements(&self.rows));
        }
        if let Some(batch) = &self.batch {
            loop {
                match batch.replies.try_recv() {
                    Ok((i, result)) => self.rows[i].update(result, now),
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => {
                        self.batch = None;
                        break;
                    }
                }
            }
        }
        let Some(next) = self
            .rows
            .iter()
            .filter(|r| r.target.kind != 7)
            .map(|r| r.retry_at)
            .min()
        else {
            return;
        };
        if next > now {
            ctx.request_repaint_after(next - now);
            return;
        }
        let jobs: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.target.kind != 7 && row.retry_at <= now)
            .map(|(i, row)| (i, row.target.clone()))
            .collect();
        let (tx, replies) = mpsc::channel();
        let cancel = Arc::new(jobs::Pool::default());
        // Keep at most two short-lived CLI or HTTP readers active, including multi-account setups.
        let lanes = jobs.len().min(2);
        let jobs = Arc::new(jobs);
        for lane in 0..lanes {
            let (tx, ctx, jobs, stop) = (tx.clone(), ctx.clone(), jobs.clone(), cancel.clone());
            std::thread::spawn(move || {
                for (i, scope) in jobs.iter().skip(lane).step_by(lanes) {
                    if stop.stopped() {
                        break;
                    }
                    let result = source::read(scope, &stop);
                    if tx.send((*i, result)).is_err() {
                        break;
                    }
                    ctx.request_repaint()
                }
                drop(tx);
                ctx.request_repaint()
            });
        }
        self.batch = Some(Batch { replies, cancel });
    }
    pub fn weekly(&self) -> Option<(u8, i64)> {
        let row = self
            .rows
            .iter()
            .find(|r| r.target.kind == 1 && r.target.profile.is_none())?;
        let w = row
            .data
            .iter()
            .find(|w| w.main && w.minutes == Some(10_080) && w.reset.is_some())?;
        Some((w.percent?.round() as u8, w.reset? / 1000))
    }
}

#[cfg(feature = "visual-tests")]
impl Monitor {
    pub fn sample(&mut self, prefs: &mut Value, name: &str) {
        use serde_json::json;
        let now = Instant::now();
        let reset = chrono::Utc::now().timestamp_millis() + 50_000_000;
        self.batch = None;
        self.next_sync = Some(now + Duration::from_secs(300));
        self.rows.clear();
        let mut add = |kind, label: &str, windows: ReadResult| {
            let mut row = Row {
                target: Scope {
                    kind,
                    profile: (!label.is_empty()).then(|| label.to_owned()),
                    name: label.into(),
                    home: None,
                    cli: PathBuf::new(),
                },
                retry_at: now,
                checked_at: chrono::Utc::now().timestamp_millis(),
                fetched_at: None,
                problem: None,
                data: vec![],
            };
            row.update(windows, now);
            self.rows.push(row);
        };
        let bucket = |n| Window {
            observed: true,
            ..Window::new(Some(10_080), Some(n), Some(reset))
        };
        match name {
            "limits-one" => add(1, "", Ok(vec![bucket(35.)])),
            "limits-multiple" => {
                add(1, "", Ok(vec![bucket(16.2)]));
                add(2, "", Err("limitNotAuthenticated"));
                add(7, "", Err("limitUnsupported"));
                let mut a = bucket(84.);
                a.bucket = Some("Gemini".into());
                let mut b = bucket(0.);
                b.bucket = Some("Claude / GPT".into());
                add(15, "", Ok(vec![a, b]));
            }
            "limits-accounts" => {
                add(1, "Личный профиль", Ok(vec![bucket(26.5)]));
                add(1, "Workspace · 你好", Ok(vec![bucket(100.)]));
                add(
                    2,
                    "QA profile with a very long descriptive name",
                    Err("limitSessionExpired"),
                );
            }
            _ => (),
        }
        prefs["homeLimitProviders"] = json!(["codex", "claude", "qwen", "antigravity"]);
    }
}
