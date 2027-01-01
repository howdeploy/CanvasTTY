//! Review local Git metadata changed during isolated sessions. Never invoke Git or a hook.
use crate::{material_text, settings, workspace::Workspace};
use eframe::egui::*;
use std::{
    collections::{HashSet, VecDeque},
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc,
    time::UNIX_EPOCH,
};

const DISABLED: &str = ".disabled-by-canvastty";
const CONFLICT: &str = "Git metadata changed after review. Check the repository again.";

fn actionable(section: &str, nested: bool, key: &str, value: &str) -> bool {
    let toggle = matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "" | "yes" | "true" | "on" | "1" | "no" | "false" | "off" | "0"
    );
    match (section, nested, key) {
        ("core", false, "fsmonitor") | ("pager", false, _) => !toggle,
        ("alias", false, _) => value.trim_start().starts_with('!'),
        (
            "core",
            false,
            "hookspath" | "sshcommand" | "gitproxy" | "editor" | "pager" | "askpass",
        )
        | ("sequence", false, "editor")
        | ("gpg", _, "program")
        | ("credential", _, "helper")
        | ("include", false, "path")
        | ("includeif", true, "path")
        | ("filter", true, "process" | "clean" | "smudge")
        | ("diff", true, "textconv" | "command")
        | ("diff", false, "external")
        | ("merge", true, "driver")
        | ("interactive", false, "difffilter")
        | ("web", false, "browser")
        | ("browser" | "man" | "difftool" | "mergetool", true, "cmd")
        | ("uploadpack", false, "packobjectshook")
        | ("sendemail", false, "smtpserver" | "tocmd" | "cccmd") => true,
        _ => false,
    }
}
fn section(line: &str) -> Option<(String, Option<String>, usize)> {
    let start = line.trim_start().strip_prefix('[')?;
    let mut quoted = false;
    let mut escape = false;
    for (i, c) in start.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        match c {
            '\\' => escape = true,
            '"' => quoted = !quoted,
            ']' if !quoted => {
                let inside = start[..i].trim();
                let (name, sub) = if let Some((a, b)) = inside.split_once('"') {
                    (a.trim_end(), Some(b.strip_suffix('"')?.to_owned()))
                } else if let Some((a, b)) = inside.split_once('.') {
                    (a, Some(b.to_ascii_lowercase()))
                } else {
                    (inside, None)
                };
                if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    return None;
                }
                return Some((
                    name.to_ascii_lowercase(),
                    sub,
                    line.len() - start.len() + i + 1,
                ));
            }
            _ => (),
        }
    }
    None
}

// Record exact line spans. Keep unrelated sections, comments, order, BOM and line endings.
fn clean(text: &str) -> (String, Vec<String>) {
    let mut lines = text.split_inclusive('\n');
    let mut output = String::with_capacity(text.len());
    let mut findings = Vec::new();
    let (mut name, mut sub) = (String::new(), None);
    while let Some(first) = lines.next() {
        let mut head = 0;
        if first.trim_start().starts_with('[') {
            let Some((s, p, end)) = section(first) else {
                name.clear();
                output.push_str(first);
                continue;
            };
            name = s;
            sub = p;
            head = end;
        }
        let Some((key, tail)) = first[head..].split_once('=') else {
            output.push_str(first);
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        if name.is_empty()
            || key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            output.push_str(first);
            continue;
        }
        let mut value = String::new();
        let at = output.len();
        output.push_str(first);
        let mut quoted = false;
        let mut line = tail;
        loop {
            let mut escape = false;
            for c in line.trim_end_matches('\n').chars() {
                if escape {
                    value.push(c);
                    escape = false;
                    continue;
                }
                match c {
                    '\\' => escape = true,
                    '"' => quoted = !quoted,
                    '#' | ';' if !quoted => break,
                    _ => value.push(c),
                }
            }
            if !escape {
                break;
            }
            let Some(next) = lines.next() else { break };
            output.push_str(next);
            line = next;
        }
        if actionable(&name, sub.is_some(), &key, &value) {
            let label = if let Some(ref nested) = sub {
                format!("{name}.{nested}.{key}")
            } else {
                format!("{name}.{key}")
            };
            let summary = if name == "credential" || value.contains("://") || value.contains('@') {
                format!("{name}.…{key}")
            } else {
                crate::control::redact::masked_tail(&format!("{label} = {}", value.trim()), 160)
            };
            findings.push(summary.chars().filter(|c| !c.is_control()).collect());
            output.truncate(at);
            if head > 0 {
                output.push_str(&first[..head]);
                if first.ends_with('\n') {
                    output.push('\n')
                }
            }
        }
    }
    (output, findings)
}

fn millis(time: std::time::SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
fn modified(m: &fs::Metadata) -> i64 {
    let last = m
        .modified()
        .map_or(0, millis)
        .max(m.created().map_or(0, millis));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        last.max(
            m.ctime()
                .saturating_mul(1000)
                .saturating_add(m.ctime_nsec() / 1_000_000),
        )
    }
    #[cfg(not(unix))]
    {
        last
    }
}
fn pointer(file: &Path, base: &Path, prefix: &str) -> Option<PathBuf> {
    let bytes = material_text::read(material_text::regular(file).ok()?, 4096).ok()?;
    let value = std::str::from_utf8(&bytes)
        .ok()?
        .strip_prefix(prefix)?
        .trim();
    if value.is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    #[cfg(windows)]
    if value.starts_with(['\\', '/']) {
        return None;
    }
    base.join(value).canonicalize().ok()
}
fn git_dirs(work: &Path) -> Option<(PathBuf, PathBuf)> {
    let entry = work.join(".git");
    let meta = fs::symlink_metadata(&entry).ok()?;
    let git = if meta.is_file() {
        pointer(&entry, work, "gitdir:")?
    } else if meta.is_dir() && !meta.is_symlink() && entry.canonicalize().ok()? == entry {
        entry
    } else {
        return None;
    };
    let common = pointer(&git.join("commondir"), &git, "").unwrap_or_else(|| git.clone());
    if !git.is_dir() || !common.is_dir() {
        return None;
    }
    // Do not trust a text pointer to an unrelated folder as a Git directory.
    if (git != work.join(".git") || common != git)
        && (!git.join("HEAD").is_file()
            || !common.join("objects").is_dir()
            || !common.join("refs").is_dir())
    {
        return None;
    }
    Some((git, common))
}
struct Change {
    path: PathBuf,
    identity: [u64; 2],
    modified: i64,
    size: u64,
    config: Option<[u8; 32]>,
    entries: Vec<String>,
}
impl Change {
    fn inspect(path: PathBuf, since: i64, label: Option<String>) -> Option<Self> {
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file()
            || meta.is_symlink()
            || modified(&meta) < since.saturating_sub(50)
            || path.canonicalize().ok()? != path
        {
            return None;
        }
        let file = material_text::regular(&path).ok()?;
        let (identity, true) = material_text::identity(&file).ok()? else {
            return None;
        };
        let (entries, config) = if let Some(label) = label {
            (vec![label], None)
        } else {
            if meta.len() > 1024 * 1024 {
                return None;
            }
            let text = material_text::Text::from_file(&path, file).ok()?;
            let (_, entries) = clean(&text.body);
            if entries.is_empty() {
                return None;
            }
            (entries, Some(text.hash))
        };
        Some(Self {
            path,
            identity,
            modified: modified(&meta),
            size: meta.len(),
            config,
            entries,
        })
    }
    fn verify(&self) -> Result<FileState, String> {
        let file = material_text::regular(&self.path)?;
        let meta = file.metadata().map_err(err)?;
        if self.path.canonicalize().map_err(err)? != self.path
            || material_text::identity(&file)? != (self.identity, true)
            || meta.len() != self.size
            || modified(&meta) != self.modified
        {
            return Err(CONFLICT.into());
        }
        if let Some(hash) = self.config {
            let mut text = material_text::Text::from_file(&self.path, file)?;
            if text.hash != hash || !text.editable {
                return Err(CONFLICT.into());
            }
            let (body, keys) = clean(&text.body);
            if keys != self.entries {
                return Err(CONFLICT.into());
            }
            text.body = body;
            Ok(FileState::Config(Box::new(text)))
        } else {
            let mut dest = self.path.as_os_str().to_owned();
            dest.push(DISABLED);
            let dest = PathBuf::from(dest);
            if dest.try_exists().map_err(err)? {
                return Err(format!("{} already exists", dest.display()));
            }
            Ok(FileState::Disable(dest))
        }
    }
    fn apply(&self) -> Result<(), String> {
        match self.verify()? {
            FileState::Config(mut text) => text.save(&self.path),
            FileState::Disable(dest) => {
                // Create exclusively. Never overwrite an earlier disabled file.
                fs::hard_link(&self.path, &dest).map_err(err)?;
                fs::remove_file(&self.path).map_err(err)
            }
        }
    }
}
enum FileState {
    Config(Box<material_text::Text>),
    Disable(PathBuf),
}
fn err(e: io::Error) -> String {
    e.to_string()
}

fn scan(root: &Path, since: i64) -> Vec<Change> {
    let mut changes = vec![];
    let Ok(root) = root.canonicalize() else {
        return changes;
    };
    if root.parent().is_none() {
        return changes;
    }
    let mut todo = VecDeque::from([(root, 0)]);
    let mut seen = HashSet::new();
    let mut visited = 0;
    while let Some((dir, depth)) = todo.pop_front() {
        if visited >= 5000 || changes.len() >= 512 {
            break;
        }
        visited += 1;
        if let Some((git, common)) = git_dirs(&dir) {
            let mut check = |path, label| {
                if changes.len() < 512
                    && let Some(v) = Change::inspect(path, since, label)
                {
                    changes.push(v)
                }
            };
            check(git.join("config.worktree"), None);
            if seen.insert(common.clone()) {
                check(common.join("config"), None);
                if common != git {
                    check(common.join("config.worktree"), None)
                }
                check(
                    common.join("info/attributes"),
                    Some("info/attributes".to_owned()),
                );
                let hooks = common.join("hooks");
                if hooks.canonicalize().ok().as_ref() == Some(&hooks)
                    && let Ok(files) = fs::read_dir(&hooks)
                {
                    for f in files.flatten().take(2048) {
                        let name = f.file_name().to_string_lossy().to_string();
                        if !name.ends_with(".sample") && !name.ends_with(DISABLED) {
                            check(f.path(), Some(format!("hooks/{name}")));
                        }
                    }
                }
            }
        }
        if depth >= 8 {
            continue;
        }
        if let Ok(children) = fs::read_dir(&dir) {
            for e in children.flatten() {
                if todo.len() + visited >= 5000 {
                    break;
                }
                if !e.file_type().is_ok_and(|t| t.is_dir())
                    || matches!(
                        e.file_name().to_str(),
                        Some(
                            ".git"
                                | "target"
                                | "build"
                                | "dist"
                                | "node_modules"
                                | ".venv"
                                | "venv"
                                | "__pycache__"
                        )
                    )
                {
                    continue;
                }
                if e.path().canonicalize().ok().as_ref() == Some(&e.path()) {
                    todo.push_back((e.path(), depth + 1));
                }
            }
        }
    }
    changes
}

#[derive(Clone, PartialEq, Eq)]
struct Job {
    id: u64,
    cwd: PathBuf,
    since: i64,
    title: String,
}
impl Job {
    fn current(&self, w: &Workspace) -> bool {
        w.cards.iter().any(|c| {
            c.id == self.id && c.dir == self.cwd && c.restart.git_audit_since == Some(self.since)
        })
    }
    fn clear(&self, w: &mut Workspace) {
        if let Some(c) = w.cards.iter_mut().find(|c| {
            c.id == self.id && c.dir == self.cwd && c.restart.git_audit_since == Some(self.since)
        }) {
            c.restart.git_audit_since = None;
        }
    }
}
struct Report {
    job: Job,
    changes: Vec<Change>,
    error: String,
}
#[derive(Default)]
pub(crate) struct Reviews {
    watching: Vec<Job>,
    queued: VecDeque<Job>,
    busy: Option<(Job, mpsc::Receiver<Vec<Change>>)>,
    reports: VecDeque<Report>,
}
impl Reviews {
    pub fn open(&self) -> bool {
        !self.reports.is_empty()
    }
    fn schedule(&mut self, job: Job) {
        let same = |j: &Job| j.id == job.id && j.cwd == job.cwd && j.since == job.since;
        if !self.queued.iter().any(same)
            && !self.busy.as_ref().is_some_and(|(j, _)| same(j))
            && !self.reports.iter().any(|r| same(&r.job))
        {
            self.queued.push_back(job)
        }
    }
    pub fn tick(&mut self, w: &mut Workspace, ctx: &Context) -> bool {
        let mut changed = false;
        if let Some((_, rx)) = &self.busy {
            match rx.try_recv() {
                Ok(changes) => {
                    let (job, _) = self.busy.take().unwrap();
                    if changes.is_empty() {
                        job.clear(w);
                        changed = true;
                    } else {
                        self.reports.push_back(Report {
                            job,
                            changes,
                            error: String::new(),
                        });
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.busy = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        // A closed card still owes the review it started. Never transfer that
        // decision to a new session in a reused card.
        let mut active = Vec::new();
        for c in &w.cards {
            let Some(since) = c.restart.git_audit_since else {
                continue;
            };
            if !crate::agents::KINDS.contains(&c.kind) || since <= 0 || !c.dir.is_absolute() {
                continue;
            }
            let job = Job {
                id: c.id,
                cwd: c.dir.clone(),
                since,
                title: c.name.clone(),
            };
            if c.session
                .as_ref()
                .is_some_and(|s| s.isolation.is_some() && !s.closed())
            {
                active.push(job)
            } else {
                self.schedule(job)
            }
        }
        for job in std::mem::replace(&mut self.watching, active) {
            if !self
                .watching
                .iter()
                .any(|j| j.id == job.id && j.cwd == job.cwd && j.since == job.since)
            {
                self.schedule(job)
            }
        }
        if self.busy.is_none()
            && self.reports.len() < 8
            && let Some(job) = self.queued.pop_front()
        {
            let pending = job.clone();
            let (tx, rx) = mpsc::channel();
            self.busy = Some((job, rx));
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(scan(&pending.cwd, pending.since));
                ctx.request_repaint()
            });
        }
        changed
    }
    pub fn show(&mut self, w: &mut Workspace, ctx: &Context) -> bool {
        let Some(report) = self.reports.front_mut() else {
            return false;
        };
        let lang = usize::from(w.prefs["locale"] == "en");
        let label = |key: &'static str| settings::text(key, lang);
        let mut keep = false;
        let mut disable = false;
        Modal::new("git-review".into()).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 50.).clamp(200., 650.));
            ui.heading(label("gitRiskTitle"));
            if !report.job.current(w) {
                ui.strong(label("gitRiskClosed"));
            }
            ui.label(&report.job.title);
            ui.label(label("gitRiskDetail"));
            ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() * 0.45).max(72.))
                .show(ui, |ui| {
                    for item in &report.changes {
                        ui.monospace(item.path.display().to_string());
                        for key in &item.entries {
                            ui.label(key);
                        }
                    }
                });
            if !report.error.is_empty() {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    format!("{} {}", label("gitRiskFailed"), report.error),
                );
            }
            ui.horizontal_wrapped(|ui| {
                disable = ui.button(label("gitRiskNeutralize")).clicked();
                keep = ui.button(label("gitRiskKeep")).clicked();
            });
        });
        if disable {
            let result = report
                .changes
                .iter()
                .try_for_each(|c| c.verify().map(drop))
                .and_then(|_| report.changes.iter().try_for_each(Change::apply));
            if let Err(e) = result {
                report.error = e;
                return false;
            }
        }
        if keep || disable {
            let resolved = self.reports.pop_front().unwrap();
            resolved.job.clear(w);
            ctx.request_repaint();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let git = tmp
            .path()
            .canonicalize()
            .unwrap()
            .join("project")
            .join(".git");
        for dir in ["hooks", "info", "objects", "refs"] {
            fs::create_dir_all(git.join(dir)).unwrap()
        }
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        (tmp, git)
    }
    #[test]
    fn removes_only_reported_entries_including_inline_and_wrapped_keys() {
        let input = "[core]\n  bare=false\n  fsmonitor=true\n  editor = dummy\\\n  suffix\n[alias]\n here = status\n tool = \"!fixture\"\n[filter \"Fixture\"] clean = dummy\n  required = yes\n[diff.demo]\n textconv = no-command\n[user]\n name = Test\n";
        let (cleaned, labels) = clean(input);
        assert_eq!(labels.len(), 4);
        assert_eq!(
            cleaned,
            "[core]\n  bare=false\n  fsmonitor=true\n[alias]\n here = status\n[filter \"Fixture\"]\n  required = yes\n[diff.demo]\n[user]\n name = Test\n"
        );
        assert!(clean(&cleaned).1.is_empty());
        assert!(
            !clean("[credential]\n helper = PRIVATE_FIXTURE\n")
                .1
                .join("")
                .contains("PRIVATE_FIXTURE")
        );
    }
    #[test]
    fn reports_before_remediation_and_refuses_changed_files_and_existing_backups() {
        let (root, git) = fixture();
        let file = git.join("config");
        let content = b"\xef\xbb\xbf[core]\r\n   editor = demo\r\n   bare = false\r\n";
        fs::write(&file, content).unwrap();
        fs::write(git.join("hooks/pre-commit"), "inert fixture").unwrap();
        fs::write(git.join("hooks/pre-push.sample"), "sample").unwrap();
        fs::write(git.join("info/attributes"), "test").unwrap();
        let skip = root.path().join("target/.git");
        fs::create_dir_all(&skip).unwrap();
        fs::write(skip.join("config"), content).unwrap();
        assert!(scan(root.path(), chrono::Utc::now().timestamp_millis() + 20000).is_empty());
        let report = scan(root.path(), 1);
        assert_eq!(report.len(), 3);
        assert_eq!(fs::read(&file).unwrap(), content);
        let target = git.join("hooks/pre-commit.disabled-by-canvastty");
        fs::write(&target, "existing").unwrap();
        let hook = report
            .iter()
            .find(|c| c.path.ends_with("pre-commit"))
            .unwrap();
        assert!(hook.apply().is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "existing");
        fs::remove_file(&target).unwrap();
        let config = report.iter().find(|c| c.path == file).unwrap();
        fs::write(&file, "[user]\n name = updated\n").unwrap();
        assert!(config.apply().is_err());
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "[user]\n name = updated\n"
        );
        fs::write(&file, content).unwrap();
        for item in scan(root.path(), 1) {
            item.apply().unwrap();
        }
        assert_eq!(
            fs::read(&file).unwrap(),
            b"\xef\xbb\xbf[core]\r\n   bare = false\r\n"
        );
        assert_eq!(fs::read_to_string(target).unwrap(), "inert fixture");
        assert!(git.join("info/attributes.disabled-by-canvastty").is_file());
        assert!(scan(root.path(), 1).is_empty());
    }
    #[test]
    fn linked_worktree_checks_common_and_local_metadata_once() {
        let (dir, git) = fixture();
        let sibling = dir.path().join("linked");
        fs::create_dir(&sibling).unwrap();
        let private = git.join("worktrees/review");
        fs::create_dir_all(&private).unwrap();
        fs::write(
            sibling.join(".git"),
            "gitdir: ../project/.git/worktrees/review\n",
        )
        .unwrap();
        fs::write(private.join("HEAD"), "ref: refs/heads/test\n").unwrap();
        fs::write(private.join("commondir"), "../..\n").unwrap();
        fs::write(private.join("config.worktree"), "[core]\n pager=fixture").unwrap();
        fs::write(git.join("config"), "[include]\n path=example").unwrap();
        let found = scan(dir.path(), 1);
        assert_eq!(found.len(), 2);
        assert!(
            found
                .iter()
                .any(|c| c.path == private.join("config.worktree"))
        );
        assert!(found.iter().any(|c| c.path == git.join("config")));
    }
    #[test]
    fn persisted_session_is_checked_in_background_and_closing_keeps_the_report() {
        let (dir, git) = fixture();
        let path = git.join("config");
        fs::write(&path, "[core]\n editor=local-fixture\n").unwrap();
        let ctx = Context::default();
        let mut w = Workspace::default();
        w.add(crate::NOTE, &ctx).unwrap();
        w.cards[0].kind = 1;
        w.cards[0].dir = dir.path().canonicalize().unwrap();
        w.cards[0].restart.git_audit_since = Some(1);
        let mut checks = Reviews::default();
        checks.tick(&mut w, &ctx);
        w.cards.clear();
        let before = std::time::Instant::now();
        while !checks.open() {
            assert!(before.elapsed().as_secs() < 5);
            checks.tick(&mut w, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(5))
        }
        assert_eq!(checks.reports.len(), 1);
        assert!(!checks.reports[0].job.current(&w));
        for lang in ["ru", "en"] {
            w.prefs["locale"] = serde_json::json!(lang);
            let _ = ctx.run(Default::default(), |ctx| {
                assert!(!checks.show(&mut w, ctx));
            });
        }
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "[core]\n editor=local-fixture\n"
        );
    }
}
