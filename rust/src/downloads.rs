//! Downloads are isolated per browser. Only filenames and managed destinations are kept.
use eframe::egui::{Id, Ui};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const MAX: usize = 100;
const RECENT: Duration = Duration::from_secs(5);
struct Transfer {
    id: String,
    tab: u64,
    request: Id,
    name: String,
    path: PathBuf,
    started: i64,
    end: Option<(Instant, i64, bool, u64)>,
}
impl Transfer {
    fn snapshot(&self) -> Value {
        let status = match self.end {
            Some((_, _, true, _)) => "completed",
            Some(_) => "interrupted",
            None => "pending",
        };
        let bytes = self.end.map_or(0, |(_, _, _, n)| n);
        json!({"id":self.id,"tabId":self.tab.to_string(),"fileName":self.name,"savePath":self.path,
            "status":status,"startedAt":self.started,"completedAt":self.end.map(|(_,at,_,_)|at),
            "receivedBytes":bytes,"totalBytes":bytes,"matched":self.end.is_some(),"downloaded":status=="completed"})
    }
}
#[derive(Default)]
pub struct Book {
    rows: VecDeque<Transfer>,
    root: Option<PathBuf>,
    #[cfg(any(test, feature = "visual-tests"))]
    pub sandbox: Option<PathBuf>,
}
pub struct Wait {
    tab: u64,
    active: Option<String>,
    since: Instant,
}
fn filename(name: &str) -> String {
    let leaf = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim()
        .trim_start_matches('.');
    // Reserve room for a short extension before truncating a UTF-8 stem.
    let (stem, suffix) = leaf
        .rsplit_once('.')
        .filter(|(_, ext)| {
            !ext.is_empty() && ext.len() <= 16 && ext.bytes().all(|c| c.is_ascii_alphanumeric())
        })
        .map_or((leaf, ""), |(stem, _)| (stem, &leaf[stem.len()..]));
    let mut out = String::new();
    for ch in stem.chars() {
        if ch.is_control() || matches!(ch,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
            continue;
        }
        if out.len() + ch.len_utf8() + suffix.len() > 180 {
            break;
        }
        out.push(if ":*?\"<>|".contains(ch) { '_' } else { ch });
    }
    let value = out.trim_matches([' ', '.']);
    if value.is_empty() {
        format!("download{suffix}")
    } else {
        format!("{value}{suffix}")
    }
}

impl Book {
    pub fn forget_finished(&mut self) {
        self.rows.retain(|r| r.end.is_none());
    }
    pub fn counts(&self) -> (usize, usize) {
        (
            self.rows.iter().filter(|r| r.end.is_none()).count(),
            self.rows.len(),
        )
    }
    pub fn downloading(&self, tab: u64) -> bool {
        self.rows.iter().any(|r| r.tab == tab && r.end.is_none())
    }
    fn folder(&mut self) -> Option<PathBuf> {
        if self.root.is_none() {
            #[cfg(any(test, feature = "visual-tests"))]
            let folder = self.sandbox.clone();
            #[cfg(not(any(test, feature = "visual-tests")))]
            let folder: Option<PathBuf> = None;
            let parent = folder.or_else(|| {
                directories::UserDirs::new()?
                    .download_dir()
                    .map(|d| d.join("CanvasTTY Rust"))
            })?;
            if !parent.is_absolute() {
                return None;
            }
            fs::create_dir_all(&parent).ok()?;
            if !parent.symlink_metadata().ok()?.is_dir() {
                return None;
            }
            self.root = Some(
                tempfile::Builder::new()
                    .prefix("session-")
                    .tempdir_in(parent)
                    .ok()?
                    .keep(),
            );
        }
        let root = self.root.as_ref()?;
        root.symlink_metadata().ok()?.is_dir().then(|| root.clone())
    }
    pub fn start(&mut self, tab: u64, url: &str, proposed: &Path) -> Option<PathBuf> {
        crate::browser::address(url)?;
        let name = filename(
            proposed
                .file_name()
                .and_then(|v| v.to_str())
                .unwrap_or("download"),
        );
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).ok()?;
        let id = hex::encode(random);
        let path = self.folder()?.join(format!("{id}-{name}"));
        if path.try_exists().ok()? {
            return None;
        }
        if self.rows.len() == MAX {
            self.rows
                .remove(self.rows.iter().rposition(|row| row.end.is_some())?);
        }
        self.rows.push_front(Transfer {
            id,
            tab,
            request: Id::new(url),
            name,
            path: path.clone(),
            started: chrono::Utc::now().timestamp_millis(),
            end: None,
        });
        Some(path)
    }
    pub fn finish(&mut self, tab: u64, url: &str, path: Option<&Path>, ok: bool) -> Option<bool> {
        let request = Id::new(url);
        let row = self.rows.iter_mut().rev().find(|r| {
            r.tab == tab
                && r.end.is_none()
                && path.map_or(r.request == request, |end| r.path == end)
        })?;
        let file = row.path.symlink_metadata().ok().filter(|m| m.is_file());
        let saved = ok && file.is_some();
        row.end = Some((
            Instant::now(),
            chrono::Utc::now().timestamp_millis(),
            saved,
            file.map_or(0, |m| m.len()),
        ));
        Some(saved)
    }
    pub fn wait(&self, tab: u64) -> Wait {
        Wait {
            tab,
            active: self
                .rows
                .iter()
                .find(|row| row.tab == tab && row.end.is_none())
                .map(|row| row.id.clone()),
            since: Instant::now(),
        }
    }
    pub fn result(&self, wait: &Wait) -> Option<Value> {
        let row = self.rows.iter().find(|r| {
            r.tab == wait.tab
                && r.end.is_some_and(|(when, _, _, _)| match &wait.active {
                    Some(id) => id == &r.id,
                    None => wait.since.saturating_duration_since(when) <= RECENT,
                })
        })?;
        Some(row.snapshot())
    }
    pub fn show(&self, ui: &mut Ui, l: usize, limit: usize) -> (bool, Option<(PathBuf, String)>) {
        use eframe::egui::*;
        let mut save = None;
        for row in self.rows.iter().take(limit) {
            let status = match row.end {
                Some((_, _, true, _)) => "browserDownloadCompleted",
                Some(_) => "browserDownloadInterrupted",
                None => "browserDownloadPending",
            };
            ui.push_id(&row.id, |ui| {
                ui.horizontal(|ui| {
                    let (icon, _) = ui.allocate_exact_size(vec2(21., 32.), Sense::hover());
                    crate::skin::glyph(
                        ui.painter(),
                        icon.center(),
                        "download",
                        15.,
                        ui.visuals().text_color(),
                    );
                    ui.vertical(|ui| {
                        let response = ui
                            .add(
                                Label::new(RichText::new(&row.name).strong())
                                    .truncate()
                                    .sense(Sense::click()),
                            )
                            .on_hover_text(row.path.display().to_string());
                        if row.end.is_some_and(|(_, _, ok, _)| ok) {
                            response.context_menu(|ui| {
                                if ui.button(["Сохранить копию…", "Save a copy…"][l]).clicked()
                                {
                                    save = Some((row.path.clone(), row.name.clone()));
                                    ui.close();
                                }
                            });
                        }
                        let state = crate::settings::text(status, l);
                        if let Some((_, _, true, bytes)) = row.end {
                            ui.small(format!("{state}, 100% · {bytes} B"));
                        } else if row.end.is_none()
                            && let Ok(meta) = row.path.symlink_metadata()
                            && meta.is_file()
                        {
                            ui.small(format!("{state} · {} B", meta.len()));
                            ui.ctx().request_repaint_after(Duration::from_millis(350));
                        } else {
                            ui.small(state);
                        }
                    });
                });
            });
        }
        (!self.rows.is_empty(), save)
    }
}

pub fn copy_new(src: &Path, dest: &Path) -> Result<(), String> {
    let parent = dest.parent().ok_or("No parent")?;
    let mut file = crate::material_text::regular(src)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    std::io::copy(&mut file, &mut tmp).map_err(|e| e.to_string())?;
    tmp.persist_noclobber(dest).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completed_before_wait_is_visible_for_five_seconds_and_only_on_its_tab() {
        let d = tempfile::tempdir().unwrap();
        let mut book = Book {
            sandbox: Some(d.path().into()),
            ..Default::default()
        };
        let url = "http://127.0.0.1/fixture.txt";
        let name = Path::new("../fixture.txt");
        let first = book.start(7, url, name).unwrap();
        assert!(first.starts_with(d.path()));
        fs::write(&first, b"CanvasTTY download fixture").unwrap();
        assert_eq!(book.finish(7, url, None, true), Some(true));
        let wait = book.wait(7);
        let recent = book.result(&wait).unwrap();
        assert_eq!(recent["status"], "completed");
        assert_eq!(recent["receivedBytes"], 26);
        assert_eq!(recent["fileName"], "fixture.txt");
        assert_eq!(recent["savePath"], json!(first));
        assert!(book.result(&book.wait(8)).is_none());
        let mut later = book.wait(7);
        later.since += Duration::from_secs(6);
        assert!(book.result(&later).is_none());
        let second = book.start(7, url, name).unwrap();
        assert_eq!(book.counts(), (1, 2));
        assert!(book.downloading(7));
        assert!(!book.downloading(8));
        let active = book.wait(7);
        assert!(book.result(&active).is_none());
        assert_ne!(second, first);
        assert_eq!(book.finish(7, url, Some(&second), false), Some(false));
        assert_eq!(book.result(&active).unwrap()["status"], "interrupted");
        let dest = d.path().join("manual.txt");
        copy_new(&first, &dest).unwrap();
        assert!(copy_new(&first, &dest).is_err());
        assert_eq!(fs::read(dest).unwrap(), b"CanvasTTY download fixture");
        assert_eq!(fs::read(first).unwrap(), b"CanvasTTY download fixture");
        assert_eq!(book.counts(), (0, 2));
        assert!(!book.downloading(7));
    }
    #[test]
    fn long_download_names_preserve_the_real_extension() {
        let name = filename(&format!("{}.pdf", "猫".repeat(90)));
        assert!(name.len() <= 180 && name.ends_with(".pdf"));
        assert!(!filename(&format!("{}.pdf.exe", "x".repeat(176))).ends_with(".pdf"));
    }
    #[test]
    fn filenames_are_single_safe_components() {
        assert_eq!(filename(r"C:\Users\test/..\...a*?b:1.txt"), "a__b_1.txt");
        assert_eq!(filename(" .\n. "), "download");
        assert_eq!(filename("a\u{202e}b"), "ab");
        assert_eq!(filename("猫.文件名 "), "猫.文件名");
        assert_eq!(filename(&"猫".repeat(100)).len(), 180);
    }
}
