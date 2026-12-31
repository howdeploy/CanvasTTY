//! Mirrors the status transitions in v2.2.2 AttentionNotifications.ts.
//! The in-app queue updates immediately. Only OS alerts wait for stability.
use crate::{Card, Context, control};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
const WAIT: Duration = Duration::from_millis(2500);
const COOLDOWN: Duration = Duration::from_secs(15);
#[derive(Default)]
struct State {
    status: &'static str,
    due: Option<Instant>,
    last: Option<Instant>,
    restoring: bool,
}
impl State {
    fn observe(&mut self, status: &'static str, enabled: bool, now: Instant) -> bool {
        if !enabled {
            self.due = None
        }
        if status != self.status {
            self.status = status;
            self.due = (enabled && status == "needs_approval").then_some(now + WAIT);
            let quiet = self.restoring;
            if status != "starting" {
                self.restoring = false
            }
            if status == "failed" {
                return enabled && !quiet;
            }
        }
        if self.due.is_some_and(|at| at <= now) {
            self.due = None;
            if self
                .last
                .is_none_or(|t| now.saturating_duration_since(t) >= COOLDOWN)
            {
                self.last = Some(now);
                return true;
            }
        }
        false
    }
}
#[derive(Default)]
pub(crate) struct Notifications(HashMap<u64, State>);
impl Notifications {
    pub fn restoring(&mut self, id: u64) {
        self.0.entry(id).or_default().restoring = true;
    }
    pub fn update(
        &mut self,
        ctx: &Context,
        cards: &[Card],
        journal: &crate::about::journal::Journal,
        enabled: bool,
        l: usize,
    ) {
        use crate::about::journal::Event;
        let now = Instant::now();
        self.0.retain(|id, _| {
            let active = cards.iter().any(|c| c.id == *id);
            if !active {
                journal.record(Event::Closed { id: *id });
            }
            active
        });
        for c in cards.iter().filter(|c| crate::border::terminal(c)) {
            let state = self.0.entry(c.id).or_default();
            let status = if c.preparing.is_some() {
                "starting"
            } else {
                crate::card_summary::state(c)
            };
            if status != state.status {
                journal.record(Event::Status {
                    id: c.id,
                    provider: crate::workspace::APPS[c.kind].into(),
                    status: status.into(),
                    exit_code: c
                        .session
                        .as_ref()
                        .and_then(|s| s.events.status.get()?.code()),
                });
            }
            if state.observe(status, enabled, now)
                && !cfg!(any(test, feature = "visual-tests"))
                && !*crate::profile::TESTING
            {
                let body = if status == "failed" {
                    ["Сессия завершилась с ошибкой", "Session failed"][l]
                } else {
                    ["Требуется подтверждение", "Needs approval"][l]
                };
                let title = if c.name.is_empty() {
                    crate::workspace::APPS[c.kind]
                } else {
                    &c.name
                };
                show(control::redact::masked_tail(title, 160), body)
            }
            if let Some(due) = state.due {
                ctx.request_repaint_after(due.saturating_duration_since(now))
            }
        }
    }
}
#[cfg(not(target_os = "macos"))]
fn show(title: String, body: &'static str) {
    let _ = std::thread::Builder::new()
        .name("CanvasTTY notification".into())
        .spawn(move || {
            let _ = notify_rust::Notification::new()
                .appname("CanvasTTY")
                .summary(&title)
                .body(body)
                .show();
        });
}
#[cfg(target_os = "macos")]
#[allow(deprecated)]
fn show(title: String, body: &'static str) {
    use objc2_foundation::{NSString, NSUserNotification, NSUserNotificationCenter};
    let item = NSUserNotification::new();
    item.setTitle(Some(&NSString::from_str(&title)));
    item.setInformativeText(Some(&NSString::from_str(body)));
    NSUserNotificationCenter::defaultUserNotificationCenter().deliverNotification(&item);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn brief_requests_cancel_and_long_requests_obey_cooldown() {
        let mut s = State::default();
        let t = Instant::now();
        assert!(!s.observe("needs_approval", true, t));
        assert!(!s.observe("idle", true, t + Duration::from_secs(1)));
        assert!(!s.observe("idle", true, t + WAIT));
        assert!(!s.observe("needs_approval", true, t + WAIT));
        assert!(s.observe("needs_approval", true, t + WAIT * 2));
        assert!(!s.observe("needs_approval", true, t + WAIT * 3));
        assert!(!s.observe("working", true, t + WAIT * 3));
        assert!(!s.observe("needs_approval", true, t + WAIT * 3));
        assert!(!s.observe("needs_approval", true, t + WAIT * 4));
        assert!(!s.observe("working", true, t + COOLDOWN));
        assert!(!s.observe("needs_approval", true, t + COOLDOWN + WAIT));
        assert!(s.observe("needs_approval", true, t + COOLDOWN + WAIT * 2));
    }
    #[test]
    fn restore_failures_are_silent_and_disabled_alerts_are_not_replayed() {
        let mut s = State {
            restoring: true,
            ..Default::default()
        };
        let now = Instant::now();
        assert!(!s.observe("starting", true, now));
        assert!(!s.observe("failed", true, now));
        assert!(!s.observe("needs_approval", true, now));
        assert!(!s.observe("needs_approval", false, now + WAIT));
        assert!(!s.observe("needs_approval", true, now + COOLDOWN));
        assert!(s.observe("failed", true, now + COOLDOWN));
    }
}
