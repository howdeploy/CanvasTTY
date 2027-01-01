//! Read only a new report in the results folder selected for this submission.
//! Folder permissions are transient and are never restored from saved JSON.
use super::*;

#[derive(Deserialize)]
struct Report {
    fixed: Vec<u64>,
    note: Option<String>,
}

pub(super) struct Watch {
    path: PathBuf,
    directory: [u64; 2],
    number: u64,
    selected: BTreeSet<u64>,
    next: Instant,
}

fn directory_id(path: &Path) -> Option<[u64; 2]> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_dir() || meta.is_symlink() {
        return None;
    }
    Some(material_text::identity(&file).ok()?.0)
}

impl Watch {
    pub fn new(request: &Request) -> Option<Self> {
        let dir = request.results.as_ref()?.canonicalize().ok()?;
        if !local(&dir) {
            return None;
        }
        let path = dir.join(format!("canvastty-report-{}.json", request.number));
        if fs::symlink_metadata(&path).err()?.kind() != std::io::ErrorKind::NotFound {
            return None;
        }
        Some(Self {
            path,
            directory: directory_id(&dir)?,
            number: request.number,
            selected: request.items.iter().map(|r| r.number).collect(),
            next: Instant::now(),
        })
    }

    fn read(&self) -> Option<Report> {
        let file = material_text::regular(&self.path).ok()?;
        if !material_text::identity(&file).ok()?.1
            || directory_id(self.path.parent()?)? != self.directory
        {
            return None;
        }
        let bytes = material_text::read(file, 65536).ok()?;
        let mut report: Report = serde_json::from_slice(&bytes).ok()?;
        if report.fixed.len() > MAX_REMARKS {
            return None;
        }
        if let Some(note) = &mut report.note {
            note.retain(|c| !c.is_control() || matches!(c, '\t' | '\n'));
            if note.encode_utf16().count() > 2000 {
                return None;
            }
        }
        Some(report)
    }
}

impl Canvas {
    pub(super) fn report_updates(&mut self, ctx: &Context) {
        if self.handoffs.reports.is_empty() {
            return;
        }
        let mut changed = false;
        let now = Instant::now();
        self.handoffs.reports.retain_mut(|watch| {
            if now < watch.next {
                return true;
            }
            watch.next = now + Duration::from_secs(2);
            if watch.path.parent().and_then(directory_id) != Some(watch.directory) {
                return false;
            }
            let data = watch.read();
            let mut pending = false;
            for mark in self
                .w
                .cards
                .iter_mut()
                .filter_map(|c| c.material.as_mut())
                .flat_map(|m| &mut m.remarks)
            {
                if !mark.sent || mark.done {
                    continue;
                }
                let Some(detail) = mark.extra.as_mut() else {
                    continue;
                };
                let Some(number) = detail.number.filter(|n| watch.selected.contains(n)) else {
                    continue;
                };
                if detail
                    .handoff
                    .as_ref()
                    .is_none_or(|receipt| receipt.number != watch.number)
                {
                    continue;
                }
                if let Some(report) = &data
                    && report.fixed.contains(&number)
                {
                    let note = report.note.clone().unwrap_or_default();
                    if !detail.reported || detail.report.as_ref() != Some(&note) {
                        detail.reported = true;
                        detail.report = Some(note);
                        changed = true;
                    }
                }
                pending |= !detail.reported;
            }
            pending
        });
        if changed {
            self.changed(ctx);
        }
        if !self.handoffs.reports.is_empty() {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
    }
}
