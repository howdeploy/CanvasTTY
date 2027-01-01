//! Normalized v2.2.2 anchors, status and the delivery summary shown by RemarkPanel.
//! A summary never carries a session identifier, a command, a result folder or a provider token.
use super::*;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(super) enum Anchor {
    Whole,
    Point {
        x: f64,
        y: f64,
    },
    Region {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
    Lines {
        start: usize,
        end: usize,
    },
    Page {
        page: u32,
    },
    Time {
        start: f64,
        end: Option<f64>,
    },
}

const MAX_TIME: f64 = 7. * 24. * 60. * 60.;
pub(super) const MAX_LINE: usize = 10_000_000;
pub(super) fn clock(value: f64) -> String {
    let ticks = (10. * value).round() as u64;
    let hours = ticks / 36_000;
    let min = ticks / 600 % 60;
    let sec = ticks / 10 % 60;
    let mut stamp = if hours != 0 {
        format!("{hours}:{min:02}:{sec:02}")
    } else {
        format!("{min}:{sec:02}")
    };
    if !ticks.is_multiple_of(10) {
        stamp.push_str(&format!(".{}", ticks % 10));
    }
    stamp
}

impl Anchor {
    pub(super) fn parse(v: &Value) -> Option<Self> {
        // The original distinguishes an explicit null end from a missing end.
        if v["kind"] == "time" && v.get("end").is_none() {
            return None;
        }
        let a = Self::deserialize(v).ok()?;
        a.valid().then_some(a)
    }

    pub(super) fn valid(&self) -> bool {
        let unit = |x: f64| (0.0..=1.).contains(&x);
        match *self {
            Self::Whole => true,
            Self::Point { x, y } => unit(x) && unit(y),
            Self::Region {
                x,
                y,
                width,
                height,
            } => {
                [x, y, width, height].into_iter().all(unit)
                    && width as f32 > 0.
                    && height as f32 > 0.
                    && width + x <= 1.000001
                    && height + y <= 1.000001
            }
            Self::Lines { start, end } => start >= 1 && end >= start && end <= MAX_LINE,
            Self::Page { page } => (1..=100_000).contains(&page),
            Self::Time { start, end } => {
                (0.0..=MAX_TIME).contains(&start) && end.is_none_or(|v| v > start && v <= MAX_TIME)
            }
        }
    }

    pub(super) fn label(&self, l: usize) -> String {
        let t = |key| settings::text(key, l);
        match *self {
            Self::Whole => t("remarkWhole").into(),
            Self::Point { x, y } => format!("{:.1}%, {:.1}%", 100. * x, 100. * y),
            Self::Region {
                x,
                y,
                width,
                height,
            } => format!(
                "{:.1}%, {:.1}% · {:.1}% × {:.1}%",
                100. * x,
                100. * y,
                100. * width,
                100. * height
            ),
            Self::Lines { start, end } if start == end => format!("L{start}"),
            Self::Lines { start, end } => format!("L{start}–{end}"),
            Self::Page { page } => format!("{} {page}", t("remarkAnchorPage")),
            Self::Time { start, end } => {
                let span = end.map_or_else(String::new, |value| format!("–{}", clock(value)));
                format!("{} {}{span}", t("remarkAnchorTime"), clock(start))
            }
        }
    }

    pub(super) fn restore(self, r: &mut Remark) {
        match self {
            Self::Whole => (),
            Self::Point { x, y } => r.point = Some([x as f32, y as f32]),
            Self::Region {
                x,
                y,
                width,
                height,
            } => {
                r.point = Some([x as f32, y as f32]);
                r.extent = Some([width as f32, height as f32]);
            }
            Self::Lines { start, end } => r.lines = Some([start, end]),
            a => r.details().anchor = Some(a),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Reference {
    pub version: String,
    pub number: u64,
    pub name: String,
    pub anchor: Anchor,
}
impl Reference {
    pub(super) fn label(&self, l: usize) -> String {
        format!(
            "{} · {} · v{} · {}",
            settings::text("remarkReference", l),
            self.name,
            self.number,
            self.anchor.label(l)
        )
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Delivery {
    Submitted,
    Pasted,
    Failed,
    Started,
    Ended,
}
impl Delivery {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Submitted => "deliverySubmitted",
            Self::Pasted => "deliveryPasted",
            Self::Failed => "deliveryFailed",
            Self::Started => "deliveryTurnStarted",
            Self::Ended => "deliveryTurnEnded",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Handoff {
    pub number: u64,
    pub provider: String,
    pub state: Delivery,
}

fn safe_provider(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

impl Handoff {
    fn parse(row: &Value) -> Option<Self> {
        let d = &row["delivery"];
        let state = match d["state"].as_str()? {
            // An interrupted delivery is never resumed by the importer.
            "failed" | "sending" => Delivery::Failed,
            "pasted" => Delivery::Pasted,
            "submitted" if d["turnEndedAt"].is_number() => Delivery::Ended,
            "submitted" if d["turnStartedAt"].is_number() => Delivery::Started,
            "submitted" => Delivery::Submitted,
            _ => return None,
        };
        let provider = row["provider"].as_str().filter(|p| safe_provider(p))?;
        let label = APPS
            .iter()
            .find(|label| label.eq_ignore_ascii_case(provider))
            .copied()
            .unwrap_or(provider);
        Some(Self {
            number: row["number"]
                .as_u64()
                .filter(|n| (1..=1_000_000_000).contains(n))?,
            provider: label.to_string(),
            state,
        })
    }

    fn label(&self, l: usize) -> String {
        format!(
            "{} #{} → {} · {}",
            settings::text("handoffTitle", l),
            self.number,
            self.provider,
            settings::text(self.state.key(), l)
        )
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Detail {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<Anchor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<Reference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handoff: Option<Handoff>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    pub reported: bool,
    pub reopened: bool,
}

impl Detail {
    pub(super) fn valid(&self) -> bool {
        self.number.is_none_or(|n| (1..=1_000_000_000).contains(&n))
            && self
                .anchor
                .as_ref()
                .is_none_or(|a| matches!(a, Anchor::Page { .. } | Anchor::Time { .. }) && a.valid())
            && self.reference.as_ref().is_none_or(|r| {
                valid_id(&r.version)
                    && r.name.encode_utf16().count() <= 255
                    && !r.name.chars().any(char::is_control)
                    && r.anchor.valid()
            })
            && self
                .handoff
                .as_ref()
                .is_none_or(|h| safe_provider(&h.provider) && h.number > 0)
            && self
                .report
                .as_ref()
                .is_none_or(|s| s.encode_utf16().count() <= 2000 && !s.contains('\0'))
    }
    pub(super) fn from_row(row: &Value, history: &HashMap<&str, &Value>) -> Self {
        let handoff = row["handoffIds"]
            .as_array()
            .and_then(|ids| ids.last()?.as_str())
            .and_then(|key| history.get(key))
            .and_then(|h| Handoff::parse(h));
        let report = row["report"].as_object().and_then(|r| {
            if r.get("handoffId")?.as_str()?.len() != 36 || !r.get("at")?.is_number() {
                return None;
            }
            let note = r.get("note").and_then(Value::as_str).unwrap_or_default();
            (note.encode_utf16().count() <= 2000 && !note.contains('\0')).then(|| note.to_string())
        });
        Self {
            number: row["number"]
                .as_u64()
                .filter(|n| (1..=1_000_000_000).contains(n)),
            reported: row["status"] == "reported",
            reopened: row["status"] == "reopened",
            handoff,
            report,
            ..Default::default()
        }
    }
    pub(super) fn show(&self, ui: &mut Ui, l: usize) {
        if let Some(r) = &self.reference {
            ui.weak(r.label(l));
        }
        if let Some(h) = &self.handoff {
            ui.weak(h.label(l));
        }
        if let Some(note) = &self.report {
            let text = if note.is_empty() {
                settings::text("remarkAgentNoNote", l)
            } else {
                note
            };
            ui.label(format!("{} {text}", settings::text("remarkAgentSays", l)));
        }
    }
}

impl Remark {
    pub(super) fn details(&mut self) -> &mut Detail {
        self.extra.get_or_insert_with(Default::default)
    }
    pub(super) fn number(&self, index: usize) -> u64 {
        self.extra
            .as_ref()
            .and_then(|d| d.number)
            .unwrap_or(index as u64 + 1)
    }
    pub(super) fn reference(&self) -> Option<&Reference> {
        self.extra.as_ref()?.reference.as_ref()
    }
    pub(super) fn needs_work(&self) -> bool {
        !self.done && !self.sent
    }
    pub(super) fn status(&self) -> &'static str {
        if self.done {
            "remarkStatusAccepted"
        } else if self.sent {
            if self.extra.as_ref().is_some_and(|d| d.reported) {
                "remarkStatusReported"
            } else {
                "remarkStatusSent"
            }
        } else if self.extra.as_ref().is_some_and(|d| d.reopened) {
            "remarkStatusReopened"
        } else {
            "remarkStatusOpen"
        }
    }
    pub(super) fn resolve(&mut self, done: bool) {
        if let Some(g) = &mut self.guest {
            g.detach();
        }
        self.done = done;
        self.sent = false;
        let d = self.details();
        d.reported = false;
        d.reopened = !done;
    }
    pub(super) fn record_delivery(&mut self, handoff: Handoff, submit: bool) {
        if !self.needs_work() {
            return;
        }
        if submit {
            self.sent = true;
            if let Some(g) = &mut self.guest {
                g.detach();
            }
            let d = self.details();
            d.report = None;
            d.reopened = false;
            d.reported = false;
        }
        self.details().handoff = Some(handoff);
    }
}

impl Workspace {
    // Older Rust workspaces numbered remarks within a card. Preserve unambiguous numbers.
    pub(crate) fn reconcile_remark_numbers(&mut self) {
        let mut used = std::collections::HashSet::new();
        let mut unnumbered = Vec::new();
        for material in self.cards.iter_mut().filter_map(|c| c.material.as_mut()) {
            material.rt.new_remark = false;
            for remark in &mut material.remarks {
                let details = remark.details();
                if let Some(receipt) = &details.handoff {
                    self.last_handoff = self.last_handoff.max(receipt.number);
                }
                if let Some(number) = details.number.filter(|n| used.insert(*n)) {
                    self.last_remark = self.last_remark.max(number);
                } else {
                    unnumbered.push(details);
                }
            }
        }
        for details in unnumbered {
            if self.last_remark >= 1_000_000_000 {
                self.last_remark = 0;
            }
            self.last_remark += 1;
            while !used.insert(self.last_remark) {
                self.last_remark = self.last_remark % 1_000_000_000 + 1;
            }
            details.number = Some(self.last_remark);
        }
    }
}

/// Resolve both directions together, only on import, removal, edits or relinking.
/// A version id is independent of the target's card id, filename and array position.
pub(super) fn refresh_references(cards: &mut [Card]) {
    let mut versions = HashMap::new();
    for card in cards.iter() {
        let Some(m) = &card.material else { continue };
        let name = if card.name.encode_utf16().count() <= 255
            && !card.name.chars().any(char::is_control)
        {
            card.name.as_str()
        } else {
            "…"
        };
        for (i, v) in m.versions.iter().enumerate() {
            versions.insert(v.id.clone(), (name.to_owned(), m.version_number(i), false));
        }
    }
    for m in cards.iter_mut().filter_map(|c| c.material.as_mut()) {
        for d in m.remarks.iter_mut().filter_map(|r| r.extra.as_mut()) {
            let Some(r) = d.reference.as_mut() else {
                continue;
            };
            if let Some((name, number, locked)) = versions.get_mut(&r.version) {
                r.name.clone_from(name);
                r.number = *number;
                *locked = true;
            } else {
                d.reference = None;
            }
        }
        m.rt.refresh_links = false;
    }
    for m in cards.iter_mut().filter_map(|c| c.material.as_mut()) {
        for v in &mut m.versions {
            v.referenced = versions[&v.id].2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn media_clocks_and_pages_use_the_original_bounds_and_rounding() {
        for (value, want) in [
            (json!({"kind":"time","start":0.0,"end":null}), "0:00"),
            (
                json!({"kind":"time","start":59.96,"end":3600.77}),
                "1:00–1:00:00.8",
            ),
            (
                json!({"kind":"time","start":61.11,"end":604800}),
                "1:01.1–168:00:00",
            ),
            (json!({"kind":"page","page":100000}), "100000"),
        ] {
            let a = Anchor::parse(&value).unwrap();
            assert!(a.label(1).ends_with(want));
            assert!(a.label(0).ends_with(want));
            assert_eq!(
                Anchor::parse(&serde_json::to_value(&a).unwrap()).unwrap(),
                a
            );
        }
        for bad in [
            json!({"kind":"time","start":3,"end":3}),
            json!({"kind":"time","start":3}),
            json!({"kind":"time","start":-1,"end":null}),
            json!({"kind":"time","start":0,"end":604800.1}),
            json!({"kind":"page","page":0}),
            json!({"kind":"page","page":100001}),
            json!({"kind":"page","page":1.1}),
        ] {
            assert!(Anchor::parse(&bad).is_none());
        }
    }

    #[test]
    fn interrupted_delivery_is_never_resumed_and_paste_does_not_submit() {
        let old =
            Handoff::parse(&json!({"provider":"codex","number":7,"delivery":{"state":"sending"}}))
                .unwrap();
        assert_eq!(old.label(1), "Handoff #7 → Codex · Not delivered");
        let mut r: Remark =
            serde_json::from_value(json!({"body":"Test","done":false,"version":null,"point":null}))
                .unwrap();
        r.record_delivery(
            Handoff {
                number: 8,
                provider: "Codex".into(),
                state: Delivery::Pasted,
            },
            false,
        );
        assert!(r.needs_work());
        r.record_delivery(
            Handoff {
                number: 9,
                provider: "Codex".into(),
                state: Delivery::Submitted,
            },
            true,
        );
        assert_eq!(r.status(), "remarkStatusSent");
        assert!(!r.needs_work());
        r.resolve(true);
        assert_eq!(r.status(), "remarkStatusAccepted");
        r.resolve(false);
        assert_eq!(r.status(), "remarkStatusReopened");
        assert!(r.needs_work());
        let restored: Remark = serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
        assert_eq!(restored.status(), "remarkStatusReopened");
        assert_eq!(restored.extra.unwrap().handoff.unwrap().number, 9);
    }
}
