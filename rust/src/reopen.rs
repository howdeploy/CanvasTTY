//! Local startup intent only. Never store PTY contents, prompts, endpoints or permission grants.
use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Record {
    #[serde(rename = "gitAuditSince", skip_serializing_if = "Option::is_none")]
    pub(crate) git_audit_since: Option<i64>,
    pub running: bool,
    #[serde(rename = "emptyPiId", skip_serializing_if = "Option::is_none")]
    pub(crate) empty_pi: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) shared_terminal: bool,
    #[serde(
        default,
        rename = "nestedCodex",
        deserialize_with = "crate::shell_codex::deserialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) nested_codex: Option<crate::shell_codex::Nested>,
    pub controller: bool,
    pub parent: Option<u64>,
    pub skip: bool,
}
impl Record {
    fn select_nested(&mut self, resume: bool) -> Option<crate::shell_codex::Nested> {
        let old = self.nested_codex.take();
        if resume {
            self.nested_codex.clone_from(&old);
        }
        old
    }
    pub fn empty(&self) -> bool {
        *self == Self::default()
    }
}

impl Card {
    // A final save can precede the next repaint after a CLI switches conversations.
    pub(crate) fn sync_session(&mut self) -> bool {
        let Some(session) = self.session.as_ref() else {
            return false;
        };
        let mut changed = self.restart.running && session.closed();
        if changed {
            self.restart.running = false;
        }
        let (thread, attention, empty) = session.signals.take();
        if attention {
            session
                .events
                .attention
                .store(true, std::sync::atomic::Ordering::Release);
        }
        if let Some(id) = thread {
            if self.kind == 8 && self.target.is_some() {
                let marker = empty.then(|| id.clone());
                changed |= marker != self.restart.empty_pi;
                self.restart.empty_pi = marker;
            }
            changed |= self.thread.as_ref() != Some(&id);
            self.thread = Some(id);
        }
        changed
    }
}
pub fn order(cards: &[Card]) -> Vec<(usize, u64)> {
    let by_id: HashMap<_, _> = cards.iter().map(|c| (c.id, c)).collect();
    let mut ordered = Vec::new();
    for c in cards {
        if matches!(c.kind, NOTE | BROWSER | FILES) {
            continue;
        }
        let mut current = c;
        for depth in 0..=4 {
            if current.restart.skip {
                break;
            }
            let Some(parent) = current.restart.parent else {
                ordered.push((depth, c.id));
                break;
            };
            let Some(next) = by_id.get(&parent) else {
                break;
            };
            if !next.restart.controller || !crate::control::bridge::supports(next.kind) {
                break;
            }
            current = next;
        }
    }
    ordered.sort_by_key(|v| v.0);
    ordered
}

pub fn ids(cards: &[Card]) -> HashSet<u64> {
    order(cards).into_iter().map(|(_, id)| id).collect()
}

fn eligible(kind: usize, count: usize) -> bool {
    matches!(kind, 1 | 5) || count == 1 && agents::KINDS.contains(&kind)
}

impl Workspace {
    pub fn plan(&self) -> VecDeque<(u64, bool)> {
        if !matches!(
            self.prefs["sessionRestoreMode"].as_str(),
            Some("reopen" | "continue")
        ) {
            return VecDeque::new();
        }
        let live: HashSet<_> = self
            .cards
            .iter()
            .filter(|c| c.restart.running && c.session.is_none())
            .map(|c| c.id)
            .collect();
        order(&self.cards)
            .into_iter()
            .map(|(_, id)| id)
            .filter(|id| live.contains(id))
            .map(|id| (id, self.prefs["sessionRestoreMode"] == "continue"))
            .collect()
    }
}

pub(crate) enum Request<'a> {
    Automatic,
    Manual,
    Selected(&'a agents::Launch),
}

impl Canvas {
    pub fn restart_card(&mut self, id: u64, resume: bool, ctx: &Context) {
        self.restart_with(id, resume, ctx, Request::Manual);
    }

    pub(crate) fn restart_with(
        &mut self,
        id: u64,
        resume: bool,
        ctx: &Context,
        request: Request<'_>,
    ) {
        let Some(index) = self.w.cards.iter().position(|c| c.id == id) else {
            return;
        };
        let c = &self.w.cards[index];
        if matches!(c.kind, NOTE | FILES | BROWSER)
            || c.preparing.is_some()
            || c.session.as_ref().is_some_and(|s| !s.closed())
        {
            return;
        }
        if resume
            && let (Some(t), Some(thread)) = (&c.target, &c.thread)
            && t.thread_in_use(&self.w.cards, thread)
        {
            self.w.cards[index].error = if self.w.prefs["locale"] == "en" {
                "This conversation is already open in another card."
            } else {
                "Этот диалог уже открыт в другой карточке."
            }
            .into();
            self.changed(ctx);
            return;
        }
        let count = self
            .w
            .cards
            .iter()
            .filter(|other| {
                other.kind == c.kind
                    && other.dir == c.dir
                    && other.target == c.target
                    && other.options.account == c.options.account
            })
            .count();
        let parent = c.restart.parent;
        let parent_details = if let Some(parent) = parent {
            match self.restore_parent(parent, c) {
                Ok(value) => Some(value),
                Err(e) => {
                    let c = &mut self.w.cards[index];
                    c.error = e;
                    c.restart.running = false;
                    self.changed(ctx);
                    return;
                }
            }
        } else {
            None
        };
        let card = &mut self.w.cards[index];
        card.restart.running = false;
        if card
            .target
            .as_ref()
            .is_some_and(|t| !t.matches_profile(&self.w.targets))
        {
            card.error = "Профиль был изменён или удалён".into();
            self.changed(ctx);
            return;
        }
        if resume && card.thread.is_none() && card.kind != 0 && !eligible(card.kind, count) {
            card.error = if self.w.prefs["locale"] == "en" {
                "Multiple sessions here. Choose a conversation in history."
            } else {
                "В этой папке несколько сессий. Выберите диалог в истории."
            }
            .into();
            self.changed(ctx);
            return;
        }
        let local = agents::KINDS.contains(&card.kind)
            && card.target.is_none()
            && card.options.environment.is_none()
            && card.plugin_owner.is_none()
            && card.restart.parent.is_none()
            && card.options.lineage.is_none()
            && !card.options.controlled;
        let confirm = card.options.needs_confirmation(card.kind);
        if confirm && !local {
            card.error = [
                "Повторно выберите режим в окне запуска.",
                "Choose the profile again in the launcher.",
            ][usize::from(self.w.prefs["locale"] == "en")]
            .into();
            self.changed(ctx);
            return;
        }
        let role_unavailable =
            card.restart.controller && self.w.prefs["agentControlEnabled"] != true;
        match request {
            Request::Manual if local && (confirm || role_unavailable) => {
                self.launch = Some(card.kind);
                self.launch_form = launch_dialog::Form::restart(card, resume);
                self.options = card.options.clone();
                self.options.confirmed = false;
                self.options.orchestrator = card.restart.controller;
                if confirm {
                    self.options.profile = "normal".into();
                }
                ctx.request_repaint();
                return;
            }
            Request::Selected(options) => {
                if !local {
                    return;
                }
                card.options = options.clone();
            }
            _ => {
                // Automatic restoration never replays a manual permission grant.
                if confirm {
                    card.options.profile = "normal".into();
                }
                card.options.orchestrator = card.restart.controller;
            }
        }
        if let Some((_, lineage, depth, more)) = &parent_details {
            card.options.lineage = Some((lineage.clone(), *depth));
            card.options.orchestrator &= *more;
        }
        let old = card.thread.take();
        let prior_nested = card.restart.select_nested(resume && card.local_terminal());
        if resume {
            card.thread.clone_from(&old);
        }
        card.explicit_resume = resume
            && (card.restart.nested_codex.is_some()
                || card.thread.is_some()
                || eligible(card.kind, count));
        if card.kind != 0 || card.target.is_some() {
            card.session = None;
        }
        card.start(
            ctx,
            self.w.history,
            self.w.font,
            &self.w.prefs,
            &self.w.plugins,
            true,
        );
        card.options.confirmed = false;
        card.explicit_resume = false;
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(crate::workspace::Starting::Plugins(pending)) = card.preparing.as_deref_mut() {
            pending.previous_thread.clone_from(&old);
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(crate::workspace::Starting::Environment(job)) = card.preparing.as_deref_mut() {
            job.prior.clone_from(&old);
        }
        if card.session.is_none() && card.preparing.is_none() {
            card.thread = old;
            if card.local_terminal() {
                card.restart.nested_codex = prior_nested;
            }
        } else if let Some((owner, ..)) = parent_details {
            self.control.own(id, owner);
        }
        self.changed(ctx);
    }
    pub fn restore_next(&mut self, ctx: &Context) {
        if self.quitting {
            return;
        }
        if let Some((id, resume)) = self.reopen.pop_front() {
            self.notifications.restoring(id);
            self.restart_with(id, resume, ctx, Request::Automatic);
            if !self.reopen.is_empty() {
                ctx.request_repaint();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stub(w: &mut Workspace, parent: Option<u64>) -> u64 {
        let id = w.add(NOTE, &Context::default()).unwrap();
        let c = w.cards.last_mut().unwrap();
        c.kind = 1;
        c.restart = Record {
            git_audit_since: None,
            running: true,
            empty_pi: None,
            controller: true,
            parent,
            skip: false,
            nested_codex: None,
            shared_terminal: false,
        };
        id
    }
    #[test]
    fn reopening_a_terminal_clears_only_the_nested_resume_request() {
        let mut record:Record=serde_json::from_value(json!({"running":true,"nestedCodex":{"threadId":"aaaaaaaa-aaaa-4444-8000-111111111111","cwd":"/local"}})).unwrap();
        let saved = record.select_nested(true);
        assert!(saved.is_some());
        assert_eq!(record.nested_codex, saved);
        assert_eq!(record.select_nested(false), saved);
        assert!(record.nested_codex.is_none());
        assert!(record.running);
    }
    #[test]
    fn off_stopped_opt_out_and_parent_order() {
        let mut w = Workspace::default();
        let root = stub(&mut w, None);
        let child = stub(&mut w, Some(root));
        let stopped = stub(&mut w, None);
        w.cards[2].restart.running = false;
        w.cards.swap(0, 1);
        assert!(w.plan().is_empty());
        w.prefs["sessionRestoreMode"] = json!("reopen");
        assert_eq!(w.plan(), [(root, false), (child, false)]);
        w.cards[1].restart.skip = true;
        assert!(w.plan().is_empty());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("profile");
        w.save(&file).unwrap();
        let again = Workspace::load(&file).unwrap();
        assert_eq!(again.cards.len(), 1);
        assert_eq!(again.cards[0].id, stopped);
        assert!(again.plan().is_empty());
        w.cards[1].restart.skip = false;
        w.cards[1].restart.parent = Some(child);
        assert!(w.plan().is_empty());
    }
    #[test]
    fn startup_uses_restore_mode_without_replaying_manual_permissions() {
        let ctx = Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let cli = crate::test_provider::fixture(tmp.path());
        let thread = "aaaaaaaa-aaaa-4444-8000-111111111111";
        for (mode, saved, expected) in [
            ("continue", Some(thread), format!("resume {thread}")),
            ("continue", None, "resume".into()),
            ("reopen", Some(thread), String::new()),
        ] {
            let mut w = Workspace {
                prefs: json!({
                    "sessionRestoreMode": mode, "agentIsolation": "off",
                    "agentLifecycleHooksEnabled": false, "baseProtectionEnabled": false,
                    "browserAgentAccess": false,
                    "agentAccountProfiles": [{"provider": "codex", "id": "qa", "name": "Test",
                        "homePath": tmp.path(), "binaryPath": cli}]
                }),
                ..Default::default()
            };
            stub(&mut w, None);
            let card = &mut w.cards[0];
            card.restart.controller = false;
            card.wh = [700., 430.];
            card.options.profile = "yolo".into();
            card.options.account = "qa".into();
            card.dir = tmp.path().to_owned();
            card.thread = saved.map(String::from);
            let file = tmp.path().join("workspace-v2.json");
            w.save(&file).unwrap();
            let (w, path, _) = Workspace::open_profile(tmp.path()).unwrap();
            let mut app = Canvas::from_workspace(&ctx, w, path, false, String::new(), false);
            app.reopen = app.w.plan();
            app.restore_next(&ctx);
            let card = &app.w.cards[0];
            assert!(app.launch.is_none());
            assert_eq!(card.options.profile, "normal");
            assert!(!card.options.confirmed);
            crate::session::tests::assert_resume(card, &expected);
        }
    }
    #[test]
    fn audit_ambiguous_continue_must_not_start_a_fresh_claude_chat() {
        let ctx = Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let mut w = Workspace::default();
        w.prefs["sessionRestoreMode"] = "continue".into();
        w.prefs["locale"] = "en".into();
        for _ in 0..2 {
            stub(&mut w, None);
            let card = w.cards.last_mut().unwrap();
            card.kind = 2;
            card.dir = tmp.path().to_owned();
            card.restart.controller = false;
            card.options.account = "missing".into();
        }
        let path = tmp.path().join("workspace.json");
        let mut app = Canvas::from_workspace(&ctx, w, path, false, String::new(), false);
        app.reopen = app.w.plan();
        app.restore_next(&ctx);
        app.restore_next(&ctx);
        assert!(
            app.w
                .cards
                .iter()
                .all(|c| c.session.is_none() && c.error.contains("history"))
        );
        app.w.cards[0].error.clear();
        app.restart_card(app.w.cards[0].id, true, &ctx);
        assert!(app.w.cards[0].error.contains("history"));
    }
    #[test]
    fn avoid_ambiguous_latest_thread() {
        assert!(eligible(1, 2) && eligible(5, 2));
        assert!(!eligible(2, 2) && eligible(2, 1) && !eligible(0, 1));
    }
}
