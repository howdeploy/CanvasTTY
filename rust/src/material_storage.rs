//! Draft bytes stay out of the workspace. A replacement may start only after the index is durable.
use super::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Duration;

pub(super) const DRAFT_LIMIT: usize = material_text::LIMIT * 7;
const NO_SLOT: &str = "Все 20 версий закреплены или связаны с замечаниями";
const NO_SPACE: &str = "В хранилище версий больше 1 ГиБ";

#[derive(Clone, Copy)]
pub(super) enum Action {
    Save,
    SaveWithoutVersion,
    Discard,
    Rebase,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Draft {
    pub(super) path: PathBuf,
    pub(super) base: [u8; 32],
    pub(super) body: String,
}

pub(super) fn id() -> Result<String, String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(hex::encode(bytes))
}

pub(super) fn digest(file: fs::File) -> Result<[u8; 32], String> {
    let mut hash = Sha256::new();
    let n = std::io::copy(&mut file.take(MAX_VERSION + 1), &mut hash).map_err(|e| e.to_string())?;
    if n > MAX_VERSION {
        return Err("Превышен размер версии".into());
    }
    Ok(hash.finalize().into())
}

pub(super) fn draft_name(id: &str) -> String {
    format!("draft-{id}.json")
}

impl Material {
    pub(super) fn version_number(&self, index: usize) -> u64 {
        self.versions
            .get(index)
            .and_then(|v| v.number)
            .unwrap_or(index as u64 + 1)
    }

    pub(super) fn remark_snapshot(&mut self, profile: &Path) -> Result<(), String> {
        let last = self.versions.last().map(|v| (v.id.clone(), v.automatic));
        self.snapshot(profile, false)?;
        // The attached remark protects this snapshot until removal. Preserve explicit pins.
        if let Some(v) = self.versions.last_mut() {
            v.automatic = last.is_none_or(|(id, auto)| id != v.id || auto);
        }
        Ok(())
    }

    pub(super) fn snapshot(&mut self, profile: &Path, automatic: bool) -> Result<(), String> {
        let file = material_text::regular(&self.path)?;
        self.snapshot_file(profile, automatic, file)
    }

    pub(super) fn snapshot_file(
        &mut self,
        profile: &Path,
        automatic: bool,
        file: fs::File,
    ) -> Result<(), String> {
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        if size > MAX_VERSION {
            return Err("Максимум 100 МиБ на версию".into());
        }
        let dir = version_dir(profile)?;
        let mut temp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
        let written = std::io::copy(&mut file.take(size + 1), temp.as_file_mut())
            .map_err(|e| e.to_string())?;
        if written != size {
            return Err("Размер файла изменился".into());
        }
        temp.flush().map_err(|e| e.to_string())?;
        let hash = digest(temp.reopen().map_err(|e| e.to_string())?)?;
        let visible = self.rt.text.as_ref().map(|t| t.hash).or(self.rt.image_hash);
        if automatic && visible.is_none()
            || self.rt.viewing.is_none() && visible.is_some_and(|h| h != hash)
        {
            return Err("Файл изменился. Перезагрузите его перед созданием версии.".into());
        }
        if let Some(last) = self.versions.last_mut()
            && last.size == size
            && valid_id(&last.id)
            && material_text::regular(&dir.join(&last.id))
                .and_then(digest)
                .is_ok_and(|v| v == hash)
        {
            if !automatic {
                last.automatic = false
            }
            return Ok(());
        }
        let prune = if self.versions.len() >= MAX_VERSIONS {
            Some(
                self.versions
                    .iter()
                    .enumerate()
                    .position(|(i, v)| {
                        v.automatic
                            && !v.referenced
                            && self.rt.viewing != Some(i)
                            && !self.remarks.iter().any(|r| r.version == Some(i))
                    })
                    .ok_or(NO_SLOT)?,
            )
        } else {
            None
        };
        let mut used = 0u64;
        for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.path() == temp.path()
                || !entry.file_type().map_err(|e| e.to_string())?.is_file()
            {
                continue;
            }
            used = used.saturating_add(entry.metadata().map_err(|e| e.to_string())?.len());
        }
        if used.saturating_add(size) > MAX_STORAGE {
            return Err(NO_SPACE.into());
        }
        let number = if self.versions.is_empty() {
            1
        } else {
            self.version_number(self.versions.len() - 1)
                .checked_add(1)
                .ok_or(NO_SLOT)?
        };
        let id = id()?;
        temp.as_file().sync_all().map_err(|e| e.to_string())?;
        temp.persist_noclobber(dir.join(&id))
            .map_err(|e| e.error.to_string())?;
        if let Some(i) = prune {
            for (index, version) in self.versions.iter_mut().enumerate() {
                version.number.get_or_insert(index as u64 + 1);
            }
            self.rt.retired.push(self.versions.remove(i).id);
            for index in self
                .remarks
                .iter_mut()
                .filter_map(|r| r.version.as_mut())
                .chain(self.rt.viewing.as_mut())
            {
                if *index > i {
                    *index -= 1
                }
            }
        }
        self.versions.push(Version {
            id,
            referenced: false,
            size,
            at: chrono::Utc::now().timestamp(),
            automatic,
            number: Some(number),
            hash: Some(hash),
        });
        Ok(())
    }

    pub(super) fn stored_draft(&self, profile: &Path) -> Result<Option<Draft>, String> {
        let Some(id) = &self.draft_id else {
            return Ok(None);
        };
        if !valid_id(id) {
            return Err("Неверный идентификатор черновика".into());
        }
        let path = version_dir(profile)?.join(draft_name(id));
        let bytes = material_text::read(material_text::regular(&path)?, DRAFT_LIMIT)?;
        let draft: Draft = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if draft.path != self.path || draft.body.contains('\0') {
            return Err("Черновик не соответствует материалу".into());
        }
        Ok(Some(draft))
    }

    fn retired_files(mut self, profile: &Path) -> Vec<String> {
        if self.capture
            && let Ok(dir) = version_dir(profile)
            && let Some(name) = self.path.file_name().and_then(|s| s.to_str())
            && name.starts_with("clip-")
            && dir.join(name).canonicalize().ok().as_deref() == Some(self.path.as_path())
        {
            self.rt.retired.push(name.into());
        }
        self.retire_draft();
        self.rt
            .retired
            .extend(self.versions.into_iter().map(|v| v.id));
        self.rt.retired
    }

    fn retire_draft_file(&mut self) {
        if let Some(id) = self.draft_id.take().filter(|id| valid_id(id)) {
            self.rt.retired.push(draft_name(&id));
        }
    }

    fn retire_draft(&mut self) {
        self.retire_draft_file();
        self.rt.base = None;
        self.rt.draft_due = None;
    }

    fn store_draft(&mut self, profile: &Path) -> Result<(), String> {
        let t = self.rt.text.as_ref().ok_or("Нет текста")?;
        if !t.dirty() {
            self.retire_draft();
            return Ok(());
        }
        if t.body.len() > DRAFT_LIMIT || t.body.contains('\0') {
            return Err("Черновик превышает допустимый размер или содержит NUL".into());
        }
        let dir = version_dir(profile)?;
        let draft = Draft {
            path: self.path.clone(),
            base: self.rt.base.unwrap_or(t.hash),
            body: t.body.clone(),
        };
        let bytes = serde_json::to_vec(&draft).map_err(|e| e.to_string())?;
        if bytes.len() > DRAFT_LIMIT {
            return Err("Черновик больше 14 МиБ".into());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
        tmp.write_all(&bytes).map_err(|e| e.to_string())?;
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        if let Some(old) = &self.draft_id {
            self.stored_draft(profile)?;
            tmp.persist(dir.join(draft_name(old)))
                .map_err(|e| e.error.to_string())?;
        } else {
            let id = id()?;
            tmp.persist_noclobber(dir.join(draft_name(&id)))
                .map_err(|e| e.error.to_string())?;
            self.draft_id = Some(id);
        }
        Ok(())
    }

    pub(super) fn schedule_draft(&mut self) {
        self.rt.display_diff = None;
        if self.rt.text.as_ref().is_some_and(Text::dirty) {
            self.rt
                .draft_due
                .get_or_insert_with(|| Instant::now() + Duration::from_millis(300));
        } else {
            self.retire_draft();
        }
    }

    fn prepare_save(&mut self, profile: &Path, unversioned: bool) -> Result<(), String> {
        let t = self.rt.text.as_ref().ok_or("Нет текста")?;
        if self.rt.viewing.is_some() || self.rt.conflict {
            return Err("Проверьте версию на диске".into());
        }
        let normalized = t.validate_edit()?;
        if let Err(e) = t.verify(&self.path) {
            self.rt.conflict = true;
            return Err(e);
        }
        if !unversioned
            && normalized != t.original
            && let Err(e) = self.snapshot(profile, true)
        {
            self.rt.allow_unversioned = matches!(e.as_str(), NO_SLOT | NO_SPACE);
            return Err(e);
        }
        Ok(())
    }

    pub(super) fn reload_for_edit(&mut self, keep: bool) -> Result<(), String> {
        let handle = material_text::regular(&self.path)?;
        let mut latest =
            Text::from_file(&self.path, handle.try_clone().map_err(|e| e.to_string())?)?;
        self.remember_source(&handle)?;
        if keep {
            let previous = self.rt.text.as_mut().ok_or("Нет текста")?;
            latest.body = std::mem::take(&mut previous.body);
            self.rt.base = Some(latest.hash);
        } else {
            self.retire_draft();
            self.rt.page_ends.clear();
        }
        self.rt.text = Some(latest);
        self.rt.source = None;
        self.rt.live_version = None;
        self.rt.conflict = false;
        self.rt.edit = keep;
        self.rt.display_diff = None;
        self.rt.status.clear();
        self.rt.confirm_discard = false;
        self.rt.allow_unversioned = false;
        Ok(())
    }
}

fn saved_materials(preset: &Value) -> impl Iterator<Item = &Value> {
    preset
        .as_array()
        .or_else(|| preset["cards"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|card| card.get("material").filter(|m| m.is_object()))
}

impl Canvas {
    fn process_text_action(
        &mut self,
        index: usize,
        ctx: &Context,
        keep: bool,
    ) -> Result<(), String> {
        let m = self.w.cards[index].material.as_mut().unwrap();
        let action = m.rt.action.take();
        if matches!(action, Some(Action::Discard)) {
            m.reload_for_edit(false)?;
        } else if matches!(action, Some(Action::Rebase)) {
            m.reload_for_edit(true)?;
            m.schedule_draft();
        }
        let save = matches!(action, Some(Action::Save | Action::SaveWithoutVersion));
        let flush = m.rt.draft_due.is_some_and(|at| {
            let remaining = at.saturating_duration_since(Instant::now());
            if remaining.is_zero() || self.quitting || self.close.is_some() {
                return true;
            }
            ctx.request_repaint_after(remaining);
            false
        });
        if (flush || save) && keep {
            let old = m.draft_id.is_some();
            m.store_draft(&self.path)?;
            m.rt.draft_due = None;
            if !old && m.draft_id.is_some() && !self.save_now() {
                return Err(self.error.clone());
            }
        }
        if save {
            let without = matches!(action, Some(Action::SaveWithoutVersion));
            self.w.cards[index]
                .material
                .as_mut()
                .unwrap()
                .prepare_save(&self.path, without)?;
            // Commit recovery metadata before replacing any bytes in the user's working file.
            if !self.save_now() {
                return Err(self.error.clone());
            }
            let m = self.w.cards[index].material.as_mut().unwrap();
            let t = m.rt.text.as_mut().ok_or("Нет текста")?;
            let previous_len = t.body.len();
            if let Err(e) = t.save(&m.path) {
                m.rt.conflict = t.verify(&m.path).is_err();
                return Err(e);
            }
            if previous_len != t.body.len() {
                m.rt.page_ends.clear();
            }
            m.retire_draft();
            m.remember_source(&material_text::regular(&m.path)?)?;
            m.rt.status.clear();
            m.rt.display_diff = None;
            m.rt.edit = false;
            m.rt.source = None;
            m.rt.live_version = None;
            m.rt.allow_unversioned = false;
            m.rt.page = 0;
        }
        if !self.w.cards[index]
            .material
            .as_ref()
            .unwrap()
            .rt
            .retired
            .is_empty()
        {
            if !self.save_now() {
                return Err(self.error.clone());
            }
            let retired =
                std::mem::take(&mut self.w.cards[index].material.as_mut().unwrap().rt.retired);
            self.collect_material_files(retired);
        }
        Ok(())
    }

    pub(crate) fn process_material_actions(&mut self, ctx: &Context) {
        self.reference_actions(ctx);
        if self
            .w
            .cards
            .iter()
            .any(|c| c.material.as_ref().is_some_and(|m| m.rt.new_remark))
        {
            self.w.reconcile_remark_numbers();
            self.changed(ctx);
        }
        self.material_handoff(ctx);
        let keep = self.w.prefs["persistMaterials"] != false;
        for i in 0..self.w.cards.len() {
            let Some(m) = self.w.cards[i].material.as_mut() else {
                continue;
            };
            if let Some(path) = m.rt.watch.relink.take() {
                match self.relink_material(i, path) {
                    Ok(()) => self.changed(ctx),
                    Err(e) => self.w.cards[i].material.as_mut().unwrap().rt.status = e,
                }
                continue;
            }
            if !keep && m.draft_id.is_some() && m.rt.text.is_some() && m.rt.viewing.is_none() {
                m.retire_draft_file();
                m.rt.draft_due = Some(Instant::now());
            }
            if m.rt.action.is_none()
                && m.rt.retired.is_empty()
                && (!keep || m.rt.draft_due.is_none())
            {
                continue;
            }
            if let Err(e) = self.process_text_action(i, ctx, keep) {
                let m = self.w.cards[i].material.as_mut().unwrap();
                m.rt.status = e;
                if keep {
                    m.rt.draft_due = None;
                }
                if self.quitting {
                    self.quitting = false;
                }
            }
        }
    }

    pub(crate) fn retire_preset(&mut self, name: String, data: Value) {
        let files: Vec<_> = saved_materials(&data)
            .filter_map(|v| Material::deserialize(v).ok())
            .filter(Material::valid)
            .flat_map(|m| m.retired_files(&self.path))
            .collect();
        if files.is_empty() {
            return;
        }
        if self.save_now() {
            self.collect_material_files(files);
        } else {
            self.w.saved.insert(name, data);
        }
    }

    pub(crate) fn collect_material_files(&self, files: Vec<String>) {
        if files.is_empty() {
            return;
        }
        let Ok(dir) = version_dir(&self.path) else {
            return;
        };
        let Ok(canonical) = dir.canonicalize() else {
            return;
        };
        let mut pending: std::collections::HashSet<_> = files.into_iter().collect();
        let retain = |pending: &mut std::collections::HashSet<String>,
                      path: Option<&Path>,
                      draft: Option<&str>| {
            if let Some(p) = path
                && (p.parent() == Some(&dir) || p.parent() == Some(&canonical))
                && let Some(name) = p.file_name().and_then(|n| n.to_str())
            {
                pending.remove(name);
            }
            if let Some(id) = draft {
                pending.remove(&draft_name(id));
            }
        };
        for m in self.w.cards.iter().filter_map(|c| c.material.as_ref()) {
            retain(&mut pending, Some(&m.path), m.draft_id.as_deref());
            for version in &m.versions {
                pending.remove(&version.id);
            }
        }
        for m in self.w.saved.values().flat_map(saved_materials) {
            retain(
                &mut pending,
                m["path"].as_str().map(Path::new),
                m["draft_id"].as_str(),
            );
            for id in m["versions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v["id"].as_str())
            {
                pending.remove(id);
            }
        }
        for name in pending {
            let valid = valid_id(&name)
                || name
                    .strip_prefix("clip-")
                    .and_then(|s| s.strip_suffix(".png"))
                    .is_some_and(valid_id)
                || name
                    .strip_prefix("draft-")
                    .and_then(|s| s.strip_suffix(".json"))
                    .is_some_and(valid_id);
            if !valid {
                continue;
            }
            let file = dir.join(name);
            if fs::symlink_metadata(&file).is_ok_and(|m| m.is_file())
                && let Err(e) = fs::remove_file(file)
            {
                eprintln!("Material cleanup: {e}")
            }
        }
    }

    pub(crate) fn close_material(&mut self, id: u64) -> bool {
        let Some(i) = self
            .w
            .cards
            .iter()
            .position(|c| c.id == id && c.material.is_some())
        else {
            return true;
        };
        let card = self.w.cards.remove(i);
        let removed = &card.material.as_ref().unwrap().versions;
        let mut detached = vec![];
        for (j, c) in self.w.cards.iter_mut().enumerate() {
            let Some(m) = &mut c.material else { continue };
            for (k, r) in m.remarks.iter_mut().enumerate() {
                if r.reference()
                    .is_some_and(|link| removed.iter().any(|v| v.id == link.version))
                {
                    detached.push((j, k, r.details().reference.take()));
                }
            }
        }
        annotations::refresh_references(&mut self.w.cards);
        if !self.save_now() {
            for (j, k, reference) in detached {
                self.w.cards[j].material.as_mut().unwrap().remarks[k]
                    .details()
                    .reference = reference;
            }
            self.w.cards.insert(i, card);
            annotations::refresh_references(&mut self.w.cards);
            return false;
        }
        self.clear_reference_to(id);
        self.collect_material_files(card.material.unwrap().retired_files(&self.path));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Context, Canvas, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = Context::default();
        let root = tmp.path().canonicalize().unwrap();
        let source = root.join("пример.txt");
        fs::write(&source, "\u{feff}old\r\nbody").unwrap();
        let w = Workspace {
            directory: root.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let mut app = Canvas::from_workspace(
            &ctx,
            w,
            root.join("index.json"),
            false,
            String::new(),
            false,
        );
        app.add_materials(&ctx, vec![source.clone()], None);
        assert_eq!(app.w.cards.len(), 1);
        (tmp, ctx, app, source)
    }
    fn material(app: &mut Canvas) -> &mut Material {
        app.w.cards[0].material.as_deref_mut().unwrap()
    }
    fn edit(app: &mut Canvas, s: &str) {
        let m = material(app);
        m.rt.text.as_mut().unwrap().body = s.into();
        m.rt.draft_due = Some(Instant::now());
    }

    #[test]
    fn durable_draft_and_before_save_snapshot_keep_private_bytes_and_permissions() {
        let (_tmp, ctx, mut app, source) = setup();
        edit(&mut app, "новая\nстрока");
        app.process_material_actions(&ctx);
        assert!(app.save_now());
        let profile = app.path.clone();
        let dir = version_dir(&profile).unwrap();
        let draft = dir.join(draft_name(material(&mut app).draft_id.as_ref().unwrap()));
        assert!(draft.is_file());
        let index = fs::read_to_string(&profile).unwrap();
        assert!(!index.contains("новая") && !index.contains("old\\r\\nbody"));
        let mut w = Workspace::load(&profile).unwrap();
        let m = w.cards[0].material.as_mut().unwrap();
        m.load(&profile, None).unwrap();
        assert_eq!(m.rt.text.as_ref().unwrap().body, "новая\nстрока");
        assert!(m.dirty() && !m.rt.conflict);
        m.rt.action = Some(Action::Save);
        app.w = w;
        app.process_material_actions(&ctx);
        assert!(!material(&mut app).dirty());
        assert!(!draft.exists());
        let v = &material(&mut app).versions[0];
        let blob = dir.join(&v.id);
        assert_eq!(fs::read_to_string(&blob).unwrap(), "\u{feff}old\r\nbody");
        assert_eq!(
            fs::read_to_string(&source).unwrap(),
            "\u{feff}новая\r\nстрока"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o077, 0);
            assert_eq!(fs::metadata(&blob).unwrap().permissions().mode() & 0o077, 0);
        }
        let id = app.w.cards[0].id;
        assert!(app.close_material(id));
        assert!(source.is_file() && !blob.exists());
        assert!(Workspace::load(&profile).unwrap().cards.is_empty());
    }

    #[test]
    fn failed_metadata_and_concurrent_replacement_never_overwrite_source() {
        let (_tmp, ctx, mut app, src) = setup();
        edit(&mut app, "mine");
        app.process_material_actions(&ctx);
        let previous = app.path.with_file_name("old-index.json");
        fs::rename(&app.path, previous).unwrap();
        fs::create_dir(&app.path).unwrap();
        material(&mut app).rt.action = Some(Action::Save);
        app.process_material_actions(&ctx);
        assert!(material(&mut app).dirty());
        assert_eq!(material(&mut app).versions.len(), 1);
        assert!(!material(&mut app).rt.status.is_empty());
        assert_eq!(fs::read_to_string(&src).unwrap(), "\u{feff}old\r\nbody");
        let id = app.w.cards[0].id;
        assert!(!app.close_material(id));
        assert_eq!(app.w.cards.len(), 1);
        fs::remove_dir(&app.path).unwrap();
        fs::write(&src, "theirs").unwrap();
        material(&mut app).rt.action = Some(Action::Save);
        app.process_material_actions(&ctx);
        assert!(material(&mut app).rt.conflict);
        assert_eq!(material(&mut app).rt.text.as_ref().unwrap().body, "mine");
        assert_eq!(fs::read_to_string(&src).unwrap(), "theirs");
        material(&mut app).rt.action = Some(Action::Rebase);
        app.process_material_actions(&ctx);
        assert_eq!(fs::read_to_string(&src).unwrap(), "theirs");
        material(&mut app).rt.action = Some(Action::Save);
        app.process_material_actions(&ctx);
        assert_eq!(fs::read_to_string(&src).unwrap(), "mine");
        let path = app.path.clone();
        let m = material(&mut app);
        m.load(&path, Some(m.versions.len() - 1)).unwrap();
        assert_eq!(m.rt.text.as_ref().unwrap().body, "theirs");
    }

    #[test]
    fn repeated_snapshot_reuses_bytes_and_an_overflow_draft_survives_a_refusal() {
        let (_tmp, ctx, mut app, src) = setup();
        let profile = app.path.clone();
        let m = material(&mut app);
        m.pin(&profile).unwrap();
        m.pin(&profile).unwrap();
        assert_eq!(m.versions.len(), 1);
        edit(&mut app, &"X".repeat(material_text::LIMIT + 1));
        material(&mut app).rt.action = Some(Action::Save);
        app.process_material_actions(&ctx);
        assert!(material(&mut app).dirty());
        assert_eq!(fs::read_to_string(&src).unwrap(), "\u{feff}old\r\nbody");
        assert!(app.save_now());
        let mut w = Workspace::load(&profile).unwrap();
        let m = w.cards[0].material.as_mut().unwrap();
        m.load(&profile, None).unwrap();
        assert_eq!(
            m.rt.text.as_ref().unwrap().body.len(),
            material_text::LIMIT + 1
        );
        m.rt.action = Some(Action::Discard);
        app.w = w;
        app.process_material_actions(&ctx);
        assert!(!material(&mut app).dirty());
        assert!(material(&mut app).draft_id.is_none());
    }

    #[test]
    fn remark_anchor_is_restored_only_for_the_matching_disk_version() {
        let (_tmp, _ctx, mut app, src) = setup();
        let profile = app.path.clone();
        let m = material(&mut app);
        m.rt.draft = "Look here".into();
        m.rt.lines = Some([1, 2]);
        m.add_remark(&profile).unwrap();
        assert!(app.save_now());
        let mut w = Workspace::load(&profile).unwrap();
        let m = w.cards[0].material.as_mut().unwrap();
        m.load(&profile, None).unwrap();
        assert_eq!(m.rt.live_version, Some(0));
        assert_eq!(m.remarks[0].lines, Some([1, 2]));
        fs::write(&src, "new text").unwrap();
        m.load(&profile, None).unwrap();
        assert_eq!(m.rt.live_version, None);
    }

    #[test]
    fn material_autosave_keeps_first_deadline_and_rearms_after_repaint() {
        let (_tmp, ctx, mut app, _) = setup();
        let m = material(&mut app);
        m.rt.text.as_mut().unwrap().body.push('1');
        m.schedule_draft();
        let due = m.rt.draft_due;
        m.rt.text.as_mut().unwrap().body.push('2');
        m.schedule_draft();
        assert_eq!(m.rt.draft_due, due);
        for _ in 0..4 {
            let out = ctx.run(RawInput::default(), |ctx| app.process_material_actions(ctx));
            assert!(
                material(&mut app).draft_id.is_some()
                    || out.viewport_output[&ViewportId::ROOT].repaint_delay
                        <= Duration::from_millis(300)
            );
        }
    }

    #[test]
    fn material_autosave_does_not_resurrect_undone_edits_on_quick_exit() {
        let (_tmp, ctx, mut app, _) = setup();
        app.w.prefs["confirmCloseWindow"] = false.into();
        edit(&mut app, "undone edit");
        app.process_material_actions(&ctx);
        let m = material(&mut app);
        assert!(m.draft_id.is_some());
        let t = m.rt.text.as_mut().unwrap();
        t.body.clone_from(&t.original);
        m.schedule_draft();
        app.process_material_actions(&ctx);
        app.request_exit(&ctx, true);
        assert!(app.approved);
        let mut restored = Workspace::load(&app.path).unwrap();
        let m = restored.cards[0].material.as_mut().unwrap();
        m.load(&app.path, None).unwrap();
        assert_eq!(m.rt.text.as_ref().unwrap().body, "old\nbody");
    }

    #[test]
    fn disabled_persistence_never_writes_a_draft() {
        let (_tmp, ctx, mut app, _src) = setup();
        app.w.prefs["persistMaterials"] = false.into();
        edit(&mut app, "volatile");
        app.process_material_actions(&ctx);
        assert!(app.save_now());
        assert!(Workspace::load(&app.path).unwrap().cards.is_empty());
        assert!(material(&mut app).draft_id.is_none());
        assert!(!app.path.parent().unwrap().join("materials").exists());
    }

    #[test]
    fn audit_exit_checks_all_dirty_materials_during_note_close_dialog() {
        let (_tmp, ctx, mut app, _) = setup();
        app.w.prefs["persistMaterials"] = false.into();
        app.w.prefs["confirmCloseWindow"] = false.into();
        app.w.prefs["locale"] = "en".into();
        edit(&mut app, "only in memory");
        app.process_material_actions(&ctx);
        let note = app.w.add(NOTE, &ctx).unwrap();
        app.request_card_close(&ctx, note);
        let frame = eframe::Frame::_new_kittest();
        let draw = |app: &mut Canvas| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 600.))),
                ..Default::default()
            };
            crate::ui_tests::labels(&ctx.run(input, |ctx| app.dialogs(ctx, &frame)))
        };
        draw(&mut app);
        let card = draw(&mut app);
        assert!(card.iter().any(|(s, _)| s == "Close card?"));
        assert!(!card.iter().any(|(s, _)| s.starts_with("Unsaved edits")));
        app.request_exit(&ctx, true);
        assert!(app.quitting && !app.approved);
        assert!(
            draw(&mut app)
                .iter()
                .any(|(s, _)| s.starts_with("Unsaved edits"))
        );
    }

    #[test]
    fn audit_reenabled_persistence_restores_edits_without_another_keystroke() {
        let (_tmp, ctx, mut app, source) = setup();
        edit(&mut app, "unsaved text");
        for _ in 0..2 {
            app.w.prefs["persistMaterials"] = false.into();
            app.process_material_actions(&ctx);
            assert!(app.save_now());
            assert!(Workspace::load(&app.path).unwrap().cards.is_empty());
            assert!(material(&mut app).draft_id.is_none());
            app.w.prefs["persistMaterials"] = true.into();
            app.process_material_actions(&ctx);
            let mut restored = Workspace::load(&app.path).unwrap();
            let m = restored.cards[0].material.as_mut().unwrap();
            m.load(&app.path, None).unwrap();
            assert_eq!(m.rt.text.as_ref().unwrap().body, "unsaved text");
        }
        assert_eq!(fs::read_to_string(source).unwrap(), "\u{feff}old\r\nbody");
    }

    fn recover_after_change(replacement: Option<&[u8]>) {
        let (_tmp, ctx, mut app, path) = setup();
        let profile = app.path.clone();
        edit(&mut app, "unsaved");
        app.process_material_actions(&ctx);
        if let Some(bytes) = replacement {
            fs::write(&path, bytes).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
        app.w = Workspace::load(&profile).unwrap();
        app.close = Some(app.w.cards[0].id);
        assert!(app.dirty_materials_for_close());
        material(&mut app).open(&profile, None);
        assert_eq!(material(&mut app).rt.recovered.as_deref(), Some("unsaved"));
        assert!(app.dirty_materials_for_close());
        fs::write(path, "restored source").unwrap();
        let m = material(&mut app);
        m.load(&profile, None).unwrap();
        assert!(m.rt.conflict && m.rt.recovered.is_none());
        assert_eq!(m.rt.text.as_ref().unwrap().body, "unsaved");
    }

    #[test]
    fn audit_close_warns_before_deleting_only_recoverable_draft() {
        recover_after_change(None);
    }

    #[test]
    fn audit_invalid_utf8_source_still_offers_recovered_draft() {
        recover_after_change(Some(&[0xff]));
        recover_after_change(Some(b"binary\0"));
    }

    fn png(profile: &Path) -> PathBuf {
        capture_png(
            profile,
            arboard::ImageData {
                width: 1,
                height: 1,
                bytes: vec![255, 50, 30, 255].into(),
            },
        )
        .unwrap()
    }

    #[test]
    fn audit_clipboard_capture_survives_in_saved_preset() {
        let (_tmp, ctx, mut app, _) = setup();
        let subdir = app.path.with_file_name("subdir");
        fs::create_dir(&subdir).unwrap();
        app.path = subdir.join("..").join("index.json");
        let path = png(&app.path);
        app.add_materials(&ctx, vec![path.clone()], None);
        let card = &mut app.w.cards[1];
        card.material.as_mut().unwrap().capture = true;
        let id = card.id;
        app.retire_preset("old".into(), json!(app.w.cards));
        assert!(path.is_file());
        app.w.saved.insert(
            "saved".into(),
            json!({"version":2, "cards":app.w.cards, "regions":[], "pluginCanvas":[]}),
        );
        assert!(app.close_material(id));
        let restored = Workspace::load(&app.path).unwrap();
        let mut m: Material =
            serde_json::from_value(restored.saved["saved"]["cards"][1]["material"].clone())
                .unwrap();
        m.load(&app.path, None).unwrap();
        assert!(m.rt.image.is_some() && path.is_file());
        app.w
            .saved
            .insert("other".into(), restored.saved["saved"].clone());
        let old = app.w.saved.remove("saved").unwrap();
        app.retire_preset("saved".into(), old);
        assert!(path.is_file());
        let old = app.w.saved.insert("other".into(), json!([])).unwrap();
        app.retire_preset("other".into(), old);
        assert!(!path.exists());
    }

    #[test]
    fn legacy_preset_retains_snapshot_and_draft_when_original_card_closes() {
        let (_tmp, ctx, mut app, _) = setup();
        let profile = app.path.clone();
        material(&mut app).pin(&profile).unwrap();
        edit(&mut app, "saved draft");
        app.process_material_actions(&ctx);
        app.w.saved.insert("saved".into(), json!(app.w.cards));
        assert!(app.close_material(app.w.cards[0].id));
        let restored = Workspace::load(&profile).unwrap();
        let mut m: Material =
            serde_json::from_value(restored.saved["saved"][0]["material"].clone()).unwrap();
        m.load(&profile, Some(0)).unwrap();
        assert_eq!(m.rt.text.as_ref().unwrap().body, "old\nbody");
        m.load(&profile, None).unwrap();
        assert_eq!(m.rt.text.as_ref().unwrap().body, "saved draft");
        let dir = version_dir(&profile).unwrap();
        let draft = dir.join(draft_name(m.draft_id.as_ref().unwrap()));
        let snapshot = dir.join(&m.versions[0].id);
        app.path = dir.clone();
        let old = app.w.saved.remove("saved").unwrap();
        app.retire_preset("saved".into(), old);
        assert!(draft.is_file() && snapshot.is_file());
        app.path = profile;
        let old = app.w.saved.remove("saved").unwrap();
        app.retire_preset("saved".into(), old);
        assert!(!draft.exists() && !snapshot.exists() && m.path.is_file());
    }

    #[test]
    fn audit_line_remark_never_attaches_to_unseen_external_revision() {
        let (_tmp, ctx, mut app, path) = setup();
        let profile = app.path.clone();
        let m = material(&mut app);
        m.rt.lines = Some([2, 2]);
        m.rt.draft = "Check the second line".into();
        fs::write(&path, "unrelated").unwrap();
        m.rt.watch = Default::default();
        m.refresh_source(&ctx, &profile, 1);
        assert!(m.add_remark(&profile).is_err());
        assert!(m.versions.is_empty() && m.remarks.is_empty());
        assert_eq!(m.rt.draft, "Check the second line");
        assert_eq!(m.rt.lines, Some([2, 2]));
        fs::write(path, "\u{feff}old\r\nbody").unwrap();
        m.add_remark(&profile).unwrap();
        assert_eq!(m.remarks[0].lines, Some([2, 2]));
    }

    #[test]
    fn image_remark_rejects_replacement_before_watcher_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("index.json");
        let mut m = Material::new(png(&profile));
        m.load(&profile, None).unwrap();
        m.rt.point = Some([0.5, 0.5]);
        m.rt.draft = "Center".into();
        fs::write(&m.path, "unrelated").unwrap();
        assert!(m.add_remark(&profile).is_err());
        assert_eq!(m.rt.draft, "Center");
        assert!(m.versions.is_empty() && m.remarks.is_empty());
    }
}
