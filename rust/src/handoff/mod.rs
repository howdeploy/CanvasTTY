//! Build a transfer only from the versions and files explicitly selected in the dialog.
use super::*;
use annotations::{Anchor, Delivery};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

pub(super) mod delivery;
mod dialog;
mod package;
mod report;
#[cfg(test)]
mod tests;
mod text;

type Outcome<T> = Result<T, String>;
const MAX_REMARKS: usize = 50;
const MAX_IMAGES: usize = 9;
const MAX_TEXT: usize = 16_000;
const UNAVAILABLE: &str = "handoffBlockUnavailable";

#[derive(Clone, Debug, PartialEq)]
struct Snapshot {
    card: u64,
    name: String,
    location: Option<PathBuf>,
    id: String,
    number: u64,
    size: u64,
    hash: Option<[u8; 32]>,
}

#[derive(Clone, Debug, PartialEq)]
struct Subject {
    version: Snapshot,
    anchor: Anchor,
}

#[derive(Clone, Debug, PartialEq)]
struct Item {
    number: u64,
    body: String,
    subject: Subject,
    reference: Option<Subject>,
}

#[derive(Clone, Debug, PartialEq)]
struct Request {
    directory: PathBuf,
    number: u64,
    target: (u64, Instant),
    provider: usize,
    items: Vec<Item>,
    editable: Vec<PathBuf>,
    note: String,
    results: Option<PathBuf>,
    lang: usize,
}

impl Remark {
    fn position(&self) -> Anchor {
        if let Some([start, end]) = self.lines {
            Anchor::Lines { start, end }
        } else if let Some([x, y]) = self.point.map(|p| p.map(f64::from)) {
            if let Some([width, height]) = self.extent.map(|p| p.map(f64::from)) {
                Anchor::Region {
                    x,
                    y,
                    width,
                    height,
                }
            } else {
                Anchor::Point { x, y }
            }
        } else {
            self.extra
                .as_ref()
                .and_then(|d| d.anchor.clone())
                .unwrap_or(Anchor::Whole)
        }
    }
}

impl Subject {
    fn new(c: &Card, index: usize, anchor: Anchor) -> Outcome<Self> {
        let m = c.material.as_deref().ok_or(UNAVAILABLE)?;
        let v = m
            .versions
            .get(index)
            .filter(|v| valid_id(&v.id) && v.size <= MAX_VERSION)
            .ok_or(UNAVAILABLE)?;
        if !anchor.valid() {
            return Err(UNAVAILABLE.into());
        }
        Ok(Self {
            version: Snapshot {
                card: c.id,
                id: v.id.clone(),
                number: m.version_number(index),
                name: m
                    .path
                    .file_name()
                    .ok_or(UNAVAILABLE)?
                    .to_string_lossy()
                    .into_owned(),
                location: m.source_path().map(Path::to_path_buf),
                hash: v.hash,
                size: v.size,
            },
            anchor,
        })
    }
}

fn selected(cards: &[Card], numbers: &BTreeSet<u64>) -> Outcome<Vec<Item>> {
    if numbers.is_empty() {
        return Err("handoffBlockNoRemarks".into());
    }
    if numbers.len() > MAX_REMARKS {
        return Err("handoffBlockTooMany".into());
    }
    let mut rows = BTreeMap::new();
    for c in cards {
        let Some(m) = c.material.as_deref() else {
            continue;
        };
        for (i, r) in m.remarks.iter().enumerate() {
            let number = r.number(i);
            if !numbers.contains(&number) {
                continue;
            }
            if !r.needs_work() || rows.contains_key(&number) {
                return Err(UNAVAILABLE.into());
            }
            let subject = Subject::new(c, r.version.ok_or(UNAVAILABLE)?, r.position())?;
            let reference = r
                .reference()
                .map(|link| {
                    let mut found = cards.iter().filter_map(|other| {
                        let index = other
                            .material
                            .as_ref()?
                            .versions
                            .iter()
                            .position(|v| v.id == link.version)?;
                        Some((other, index))
                    });
                    let (other, index) = found.next().ok_or(UNAVAILABLE)?;
                    if found.next().is_some() || other.id == c.id {
                        return Err(UNAVAILABLE.into());
                    }
                    Subject::new(other, index, link.anchor.clone())
                })
                .transpose()?;
            let body = match &r.guest {
                Some(guest) => format!("[Duo guest{}] {}", guest.label(), r.body),
                None => r.body.clone(),
            };
            rows.insert(
                number,
                Item {
                    number,
                    body,
                    subject,
                    reference,
                },
            );
        }
    }
    if rows.len() != numbers.len() {
        return Err(UNAVAILABLE.into());
    }
    Ok(rows.into_values().collect())
}

fn editable_files(items: &[Item]) -> BTreeMap<u64, &Path> {
    items
        .iter()
        .flat_map(|item| std::iter::once(&item.subject).chain(&item.reference))
        .filter_map(|subject| Some((subject.version.card, subject.version.location.as_deref()?)))
        .collect()
}

#[derive(Default)]
pub(crate) struct State {
    dialog: Option<dialog::Dialog>,
    last: Option<(u64, Instant)>,
    turns: Vec<delivery::Turn>,
    reports: Vec<report::Watch>,
}

#[derive(Clone, Copy)]
pub(super) enum Selection {
    All,
    Card,
    One(usize),
}

impl Canvas {
    #[cfg(feature = "visual-tests")]
    pub(crate) fn setup_handoff_check(&mut self, ctx: &Context) {
        use session::tty;
        let root = self.path.parent().unwrap().to_path_buf();
        self.w.cards.clear();
        let l = usize::from(self.w.prefs["locale"] == "en");
        let files = ["outline.md", "timeline.txt"].map(|name| {
            let path = root.join(name);
            fs::File::create_new(&path)
                .unwrap()
                .write_all(b"Mosaic\nFirst pass\nSecond pass")
                .unwrap();
            path
        });
        self.add_materials(ctx, files.to_vec(), None);
        for (c, labels) in self.w.cards.iter_mut().zip([
            ["Уточнить заголовок", "Clarify the heading"],
            ["Проверить порядок глав", "Check the chapter order"],
        ]) {
            let m = c.material.as_mut().unwrap();
            m.rt.lines = Some([1, 2]);
            m.rt.draft = labels[l].to_owned();
            m.add_remark(&self.path).unwrap();
        }
        let id = self.w.add(NOTE, ctx).unwrap();
        let card = self.w.cards.iter_mut().find(|c| c.id == id).unwrap();
        card.kind = 1;
        card.name = "Codex · Mosaic".to_owned();
        card.dir = root.clone();
        #[cfg(windows)]
        let shell = tty::Shell::new("cmd.exe".into(), vec!["/D".into(), "/Q".into()]);
        #[cfg(unix)]
        let shell = tty::Shell::new("/bin/sh".into(), vec!["-s".into()]);
        card.session = Some(
            session::Session::start(
                ctx,
                tty::Options {
                    shell: Some(shell),
                    working_directory: Some(root),
                    ..Default::default()
                },
                screen::size(card.rect(), 14.),
                50,
            )
            .unwrap(),
        );
    }

    #[cfg(feature = "visual-tests")]
    pub(crate) fn handoff_check_ready(&self) -> bool {
        if !self
            .handoffs
            .dialog
            .as_ref()
            .is_some_and(dialog::Dialog::preview_ready)
        {
            return false;
        }
        assert!(
            !self
                .path
                .parent()
                .unwrap()
                .join("materials/handoffs")
                .exists()
        );
        assert!(
            self.w
                .cards
                .iter()
                .filter_map(|c| c.session.as_ref())
                .all(|s| !s.wrote.load(std::sync::atomic::Ordering::Relaxed))
        );
        true
    }

    pub(crate) fn send_all_remarks(&mut self) {
        if self.duo.live() || self.companion.live() || self.material_prompting() {
            return;
        }
        self.w.reconcile_remark_numbers();
        self.handoffs.dialog = Some(dialog::Dialog::open(self, 0, Selection::All));
    }

    pub(crate) fn material_prompting(&self) -> bool {
        self.handoffs.dialog.is_some()
            || self
                .w
                .cards
                .iter()
                .any(|c| c.material.as_ref().is_some_and(|m| m.rt.handoff.is_some()))
    }

    pub(super) fn material_handoff(&mut self, ctx: &Context) {
        if self.duo.live() || self.companion.live() {
            self.handoffs.dialog = None;
            for m in self.w.cards.iter_mut().filter_map(|c| c.material.as_mut()) {
                if m.rt.handoff.take().is_some() {
                    m.rt.status = [
                        "Обмен с агентом доступен в личном окне",
                        "Handoff is only available in a private workspace",
                    ][usize::from(self.w.prefs["locale"] == "en")]
                    .into();
                }
            }
            return;
        }
        self.poll_handoff_turns(ctx);
        self.report_updates(ctx);
        let mut modal = if let Some(existing) = self.handoffs.dialog.take() {
            existing
        } else {
            let Some((card, selection)) = self
                .w
                .cards
                .iter_mut()
                .find_map(|c| Some((c.id, c.material.as_mut()?.rt.handoff.take()?)))
            else {
                return;
            };
            self.w.reconcile_remark_numbers();
            dialog::Dialog::open(self, card, selection)
        };
        if modal.show(self, ctx) {
            self.handoffs.dialog = Some(modal);
        }
    }
}
