use super::*;
use std::{
    fs::File,
    time::{Duration, SystemTime},
};

#[derive(Clone, PartialEq)]
pub(super) struct Stamp {
    id: [u64; 2],
    modified: Option<SystemTime>,
    size: u64,
    read_only: bool,
}
impl Stamp {
    pub(super) fn from(file: &File) -> Result<Self, String> {
        let (id, single) = material_text::identity(file)?;
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        Ok(Self {
            id,
            modified: metadata.modified().ok(),
            size: metadata.len(),
            read_only: !single || metadata.permissions().readonly(),
        })
    }
}

#[derive(Default)]
pub(super) struct Watch {
    pub(super) stamp: Option<Stamp>,
    checked: Option<Instant>,
    pub missing: bool,
    moved: Option<PathBuf>,
    pub relink: Option<PathBuf>,
}

fn renamed(path: &Path, id: [u64; 2]) -> Option<PathBuf> {
    let mut hit = None;
    for entry in fs::read_dir(path.parent()?).ok()?.take(2_000).flatten() {
        if !entry.file_type().ok()?.is_file() {
            continue;
        }
        let p = entry.path();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let Ok(meta) = entry.metadata() else { continue };
            if [meta.dev(), meta.ino()] != id {
                continue;
            }
        }
        let Ok(file) = material_text::regular(&p) else {
            continue;
        };
        if material_text::identity(&file).is_ok_and(|(key, single)| single && key == id)
            && hit.replace(p).is_some()
        {
            return None;
        }
    }
    hit
}

impl Material {
    pub(super) fn remember_source(&mut self, file: &File) -> Result<(), String> {
        let stamp = Stamp::from(file)?;
        self.rt.size = stamp.size;
        self.source_id = Some(stamp.id);
        self.rt.watch = Watch {
            stamp: Some(stamp),
            checked: Some(Instant::now()),
            ..Default::default()
        };
        Ok(())
    }

    pub(super) fn refresh_source(&mut self, ctx: &Context, profile: &Path, l: usize) -> bool {
        if !self.rt.active || self.rt.viewing.is_some() || self.capture || !local(&self.path) {
            return false;
        }
        let interval = Duration::from_millis(1500);
        if let Some(last) = self.rt.watch.checked
            && last.elapsed() < interval
        {
            ctx.request_repaint_after(interval.saturating_sub(last.elapsed()));
            return false;
        }
        self.rt.watch.checked = Some(Instant::now());
        ctx.request_repaint_after(interval);
        let stamp = material_text::regular(&self.path).and_then(|f| Stamp::from(&f));
        let Ok(stamp) = stamp else {
            if !self.rt.watch.missing {
                self.rt.watch.missing = true;
                self.rt.watch.moved = self.source_id.and_then(|id| renamed(&self.path, id));
                self.rt.status = ["Исходный файл недоступен", "Source file unavailable"][l].into();
                self.hide();
            }
            return false;
        };
        if self.rt.watch.stamp.as_ref() == Some(&stamp) && !self.rt.watch.missing {
            return false;
        }
        if self.dirty() {
            self.rt.conflict = self.rt.text.as_ref().is_some_and(Text::dirty);
            self.rt.status = [
                "Файл на диске изменился. Черновик сохранён в карточке.",
                "The file changed on disk. Your draft is still in this card.",
            ][l]
                .into();
            self.rt.watch.stamp = Some(stamp);
            return false;
        }
        let editing = self.rt.edit;
        let details = self.rt.details;
        self.open(profile, None);
        self.rt.edit = editing && self.rt.text.as_ref().is_some_and(|t| t.editable);
        self.rt.details = details;
        true
    }

    pub(super) fn relink_button(&mut self, ui: &mut Ui, l: usize) {
        if self.capture || self.rt.viewing.is_some() {
            return;
        }
        let ready = !self.dirty()
            && self.draft_id.is_none()
            && self.rt.choice.is_none()
            && !self.rt.picking;
        if let Some(moved) = &self.rt.watch.moved {
            ui.label(moved.display().to_string());
            if ui
                .add_enabled(
                    ready,
                    Button::new(["Привязать найденный файл", "Relink moved file"][l]),
                )
                .clicked()
            {
                self.rt.watch.relink = Some(moved.clone());
            }
        }
        if ui
            .add_enabled(
                ready,
                Button::new(["Сменить файл", "Relink file"][l]).small(),
            )
            .clicked()
            && let Some(path) = crate::workshop::pick_files(self.path.parent())
                .and_then(|files| files.into_iter().next())
        {
            self.rt.watch.relink = Some(path);
        }
    }
}
impl Canvas {
    pub(super) fn relink_material(&mut self, index: usize, path: PathBuf) -> Result<(), String> {
        if !local(&path) {
            return Err("Нужен локальный файл".into());
        }
        let canonical = path.canonicalize().map_err(|e| e.to_string())?;
        if !local(&canonical) {
            return Err("Нужен локальный файл".into());
        }
        material_text::regular(&canonical)?;
        if self
            .w
            .cards
            .iter()
            .enumerate()
            .any(|(i, c)| i != index && c.material.as_ref().is_some_and(|m| m.path == canonical))
        {
            return Err("Этот материал уже есть на холсте".into());
        }
        let card = &mut self.w.cards[index];
        let m = card.material.as_mut().ok_or("Материал удалён")?;
        if m.capture
            || m.dirty()
            || m.draft_id.is_some()
            || std::mem::discriminant(&kind(&m.path)) != std::mem::discriminant(&kind(&canonical))
        {
            return Err("Нужен файл того же типа без несохранённых правок".into());
        }
        let mut next = Material::new(canonical.clone());
        next.load(&self.path, None)?;
        next.remarks = std::mem::take(&mut m.remarks);
        next.versions = std::mem::take(&mut m.versions);
        next.rt.retired = std::mem::take(&mut m.rt.retired);
        card.dir = canonical.parent().ok_or("Нет папки")?.to_owned();
        card.name = canonical
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        **m = next;
        annotations::refresh_references(&mut self.w.cards);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clean_text_follows_disk_but_dirty_text_keeps_its_content_and_rename_is_identified() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("old.txt");
        let next = tmp.path().join("renamed.txt");
        let profile = tmp.path().join("profile.json");
        fs::write(&source, "old").unwrap();
        let mut m = Material::new(source.clone());
        let ctx = Context::default();
        m.load(&profile, None).unwrap();
        fs::write(&source, "updated").unwrap();
        m.rt.watch.checked = None;
        assert!(m.refresh_source(&ctx, &profile, 1));
        assert_eq!(m.rt.text.as_ref().unwrap().body, "updated");
        m.rt.text.as_mut().unwrap().body = "local".into();
        fs::write(&source, "external update").unwrap();
        m.rt.watch.checked = None;
        assert!(!m.refresh_source(&ctx, &profile, 1));
        assert!(m.rt.conflict);
        assert_eq!(m.rt.text.as_ref().unwrap().body, "local");
        fs::rename(&source, &next).unwrap();
        m.rt.watch.checked = None;
        m.refresh_source(&ctx, &profile, 1);
        assert_eq!(m.rt.watch.moved.as_deref(), Some(next.as_path()));
    }
}
