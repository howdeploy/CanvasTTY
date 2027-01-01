//! Cross-card picking is transient. Only the validated snapshot id enters the profile.
use super::*;
use annotations::{Anchor, Reference};

#[derive(Default)]
pub(super) struct Picker {
    owner: u64,
    pub lines: Option<[usize; 2]>,
    pub ready: Option<Anchor>,
}

pub(super) struct Choice {
    card: u64,
    path: PathBuf,
    name: String,
    stamp: watch::Stamp,
    anchor: Anchor,
}

impl Material {
    pub(super) fn reference_field(&mut self, ui: &mut Ui, l: usize) {
        if self.rt.editing_remark.is_some() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if let Some(target) = &self.rt.choice {
                ui.label(format!("{} · {}", target.name, target.anchor.label(l)));
                if ui
                    .small_button("×")
                    .on_hover_text(settings::text("remarkClearReference", l))
                    .clicked()
                {
                    self.rt.choice = None;
                }
            } else if self.rt.picking {
                ui.label(settings::text("remarkPickBanner", l));
                if ui.small_button(["Отмена", "Cancel"][l]).clicked() {
                    self.rt.picking = false;
                }
            } else if ui
                .small_button(settings::text("remarkAddReference", l))
                .clicked()
            {
                self.rt.picking = true;
            }
        });
    }
    pub(super) fn reference_target(&mut self, ui: &mut Ui, l: usize) {
        let Some(picker) = &mut self.rt.picker else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.strong(settings::text("remarkReference", l));
            if ui.small_button(settings::text("remarkWhole", l)).clicked() {
                picker.ready = Some(Anchor::Whole);
            }
            if let Some([start, end]) = picker.lines {
                let span = Anchor::Lines { start, end };
                if ui
                    .small_button(format!("{} {}", ["Выбрать", "Use"][l], span.label(l)))
                    .clicked()
                {
                    picker.ready = Some(Anchor::Lines { start, end });
                }
            } else if self.rt.text.is_some() {
                ui.weak(settings::text("remarkDrawLinesHint", l));
            } else if self.rt.image.is_some() {
                ui.weak(settings::text("remarkDrawHint", l));
            }
        });
    }

    fn can_pick(&self) -> bool {
        self.rt.active
            && !self.rt.details
            && !self.rt.edit
            && !self.rt.watch.missing
            && self.rt.watch.stamp.is_some()
            && self.rt.viewing.is_none()
            && !self.dirty()
    }

    fn choice(&mut self, id: u64, name: &str) -> Option<Choice> {
        if !self.can_pick()
            || name.encode_utf16().count() > 255
            || name.chars().any(char::is_control)
        {
            return None;
        }
        let anchor = self.rt.picker.as_mut()?.ready.take()?;
        if !matches!(
            (&anchor, kind(&self.path)),
            (Anchor::Whole, _)
                | (Anchor::Point { .. } | Anchor::Region { .. }, Kind::Image)
                | (Anchor::Lines { .. }, Kind::Text)
        ) {
            return None;
        }
        Some(Choice {
            card: id,
            path: self.path.clone(),
            name: name.to_owned(),
            anchor,
            stamp: self.rt.watch.stamp.clone()?,
        })
    }
}

impl Choice {
    fn check(&self, target: &Material) -> Result<(), String> {
        if self.path != target.path
            || !self.anchor.valid()
            || !target.can_pick()
            || target.rt.watch.stamp.as_ref() != Some(&self.stamp)
            || watch::Stamp::from(&material_text::regular(&target.path)?)? != self.stamp
        {
            return Err("Материал изменился. Выберите ссылку ещё раз".into());
        }
        Ok(())
    }
}

// Pinning can recycle an unreferenced version. Preserve indices if the other snapshot fails.
pub(crate) struct Previous {
    versions: Vec<Version>,
    remarks: Vec<Option<usize>>,
    retired: usize,
    live: Option<usize>,
    viewing: Option<usize>,
}

impl Previous {
    pub(crate) fn new(m: &Material) -> Self {
        Self {
            versions: m.versions.clone(),
            remarks: m.remarks.iter().map(|r| r.version).collect(),
            retired: m.rt.retired.len(),
            live: m.rt.live_version,
            viewing: m.rt.viewing,
        }
    }
    pub(crate) fn restore(self, m: &mut Material) -> Vec<String> {
        let orphan = m
            .versions
            .iter()
            .filter(|v| !self.versions.iter().any(|old| old.id == v.id))
            .map(|v| v.id.clone())
            .collect();
        m.versions = self.versions;
        for (r, index) in m.remarks.iter_mut().zip(self.remarks) {
            r.version = index;
        }
        m.rt.retired.truncate(self.retired);
        m.rt.live_version = self.live;
        m.rt.viewing = self.viewing;
        orphan
    }
}

impl Canvas {
    pub(super) fn clear_reference_to(&mut self, closed: u64) {
        for m in self.w.cards.iter_mut().filter_map(|c| c.material.as_mut()) {
            if m.rt
                .choice
                .as_ref()
                .is_some_and(|choice| choice.card == closed)
            {
                m.rt.choice = None;
                m.rt.save_reference = false;
            }
        }
    }

    fn save_reference(&mut self, owner: usize) -> Result<(), String> {
        let owner_card = &self.w.cards[owner];
        let m = owner_card.material.as_ref().ok_or("Материал удалён")?;
        let choice = m.rt.choice.as_ref().ok_or("Ссылка сброшена")?;
        if choice.card == owner_card.id
            || m.rt.editing_remark.is_some()
            || m.rt.draft.trim().is_empty()
        {
            return Err("Неверная ссылка".into());
        }
        let index = self
            .w
            .cards
            .iter()
            .position(|c| c.id == choice.card && c.material.is_some())
            .ok_or("Связанный материал закрыт")?;
        let (source, target) = if owner < index {
            let (left, right) = self.w.cards.split_at_mut(index);
            (&mut left[owner], &mut right[0])
        } else {
            let (left, right) = self.w.cards.split_at_mut(owner);
            (&mut right[0], &mut left[index])
        };
        let m = source.material.as_mut().unwrap();
        let dest = target.material.as_mut().unwrap();
        let choice = m.rt.choice.as_ref().unwrap();
        choice.check(dest)?;
        let previous = Previous::new(dest);
        dest.remark_snapshot(&self.path)?;
        let i = dest.versions.len() - 1;
        let reference = Reference {
            version: dest.versions[i].id.clone(),
            number: dest.version_number(i),
            name: choice.name.clone(),
            anchor: choice.anchor.clone(),
        };
        let checked = choice.check(dest).and_then(|_| {
            if dest
                .rt
                .text
                .as_ref()
                .is_some_and(|t| Some(t.hash) != dest.versions[i].hash)
            {
                return Err("Связанный текст изменился".into());
            }
            m.add_remark(&self.path)
        });
        if let Err(e) = checked {
            let orphans = previous.restore(dest);
            self.collect_material_files(orphans);
            return Err(e);
        }
        dest.versions[i].referenced = true;
        dest.rt.live_version = Some(i);
        m.remarks.last_mut().unwrap().details().reference = Some(reference);
        m.rt.choice = None;
        Ok(())
    }

    pub(super) fn reference_actions(&mut self, ctx: &Context) {
        let mut owner = None;
        let mut pending = None;
        let mut active = false;
        let mut refresh = false;
        for (i, c) in self.w.cards.iter_mut().enumerate() {
            let Some(m) = c.material.as_mut() else {
                continue;
            };
            if m.rt.picking {
                if !m.rt.details || ctx.input(|input| input.key_pressed(Key::Escape)) {
                    m.rt.picking = false;
                } else {
                    owner = Some(c.id);
                }
            }
            if std::mem::take(&mut m.rt.save_reference) {
                pending = Some(i);
            }
            active |= m.rt.picker.is_some();
            refresh |= m.rt.refresh_links;
        }
        if refresh {
            annotations::refresh_references(&mut self.w.cards);
        }
        if let Some(i) = pending {
            match self.save_reference(i) {
                Ok(()) => self.changed(ctx),
                Err(e) => self.w.cards[i].material.as_mut().unwrap().rt.status = e,
            }
        }
        if !active && owner.is_none() {
            return;
        }
        let mut selected = None;
        for c in &mut self.w.cards {
            let Some(m) = &mut c.material else { continue };
            if let Some(source) = owner
                && source != c.id
                && m.can_pick()
            {
                if m.rt.picker.as_ref().is_none_or(|p| p.owner != source) {
                    m.rt.picker = Some(Box::new(Picker {
                        owner: source,
                        ..Default::default()
                    }));
                    ctx.request_repaint();
                } else if let Some(choice) = m.choice(c.id, &c.name) {
                    selected = Some((source, choice));
                }
            } else if m.rt.picker.take().is_some() {
                ctx.request_repaint();
            }
        }
        if let Some((source, choice)) = selected {
            for m in self.w.cards.iter_mut().filter_map(|c| c.material.as_mut()) {
                m.rt.picker = None;
            }
            if let Some(m) = self
                .w
                .cards
                .iter_mut()
                .find(|c| c.id == source)
                .and_then(|c| c.material.as_mut())
            {
                m.rt.choice = Some(Box::new(choice));
                m.rt.picking = false;
                m.rt.focus_remark = true;
                self.jump = Some(source);
                ctx.request_repaint();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Context, Canvas) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let ctx = Context::default();
        let files = ["owner.txt", "reference.txt"].map(|name| {
            let path = root.join(name);
            fs::write(&path, "One\nTwo\nThree").unwrap();
            path
        });
        let w = Workspace {
            directory: root.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let mut app = Canvas::from_workspace(
            &ctx,
            w,
            root.join("workspace-v2.json"),
            false,
            String::new(),
            false,
        );
        app.add_materials(&ctx, files.to_vec(), None);
        (tmp, ctx, app)
    }
    fn material(app: &mut Canvas, i: usize) -> &mut Material {
        app.w.cards[i].material.as_mut().unwrap()
    }
    fn select(app: &mut Canvas, ctx: &Context) {
        let source = &mut material(app, 0).rt;
        source.details = true;
        source.picking = true;
        source.draft = "Сверить пример".into();
        app.reference_actions(ctx);
        let picker = material(app, 1).rt.picker.as_mut().unwrap();
        picker.ready = Some(Anchor::Lines { start: 1, end: 2 });
        app.reference_actions(ctx);
        assert!(material(app, 0).rt.choice.is_some() && material(app, 1).rt.picker.is_none());
    }

    #[test]
    fn new_remarks_on_different_cards_keep_distinct_numbers_after_restart() {
        let (_tmp, ctx, mut app) = setup();
        let profile = app.path.clone();
        for index in [0, 1] {
            let m = material(&mut app, index);
            m.rt.draft = "Review".to_owned();
            m.add_remark(&profile).unwrap();
            app.process_material_actions(&ctx);
        }
        assert_eq!(material(&mut app, 0).remarks[0].number(0), 1);
        assert_eq!(material(&mut app, 1).remarks[0].number(0), 2);
        material(&mut app, 1).remarks.clear();
        assert!(app.save_now());
        let w: Workspace = serde_json::from_slice(&fs::read(&profile).unwrap()).unwrap();
        let mut restored =
            Canvas::from_workspace(&ctx, w, profile.clone(), false, String::new(), false);
        let m = material(&mut restored, 0);
        m.rt.draft = "Another review".into();
        m.add_remark(&profile).unwrap();
        restored.process_material_actions(&ctx);
        assert_eq!(material(&mut restored, 0).remarks[1].number(1), 3);
    }

    #[test]
    fn blank_canvas_offers_all_open_remarks_and_escape_closes_only_the_handoff() {
        let (_tmp, ctx, mut app) = setup();
        app.w.prefs["locale"] = json!("en");
        let profile = app.path.clone();
        for i in [0, 1] {
            let m = material(&mut app, i);
            m.rt.draft = format!("Revision {i}");
            m.add_remark(&profile).unwrap();
        }
        app.w.pan = [4000., 4000.];
        app.origin = pos2(4000., 4000.);
        app.menu = Some(pos2(90., 90.));
        let press = |key| Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let frame = |app: &mut Canvas, events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.launcher(ctx);
                    app.process_material_actions(ctx)
                },
            )
        };
        frame(&mut app, vec![]);
        let labels = crate::ui_tests::labels(&frame(&mut app, vec![]));
        assert!(labels.iter().any(|(name, _)| name == "Send to agent…"));
        app.menus.choice = Some(7);
        frame(&mut app, vec![press(Key::Enter)]);
        let labels = crate::ui_tests::labels(&frame(&mut app, vec![]));
        assert!(app.material_prompting() && app.menu.is_none());
        for file in ["owner.txt", "reference.txt"] {
            assert!(
                labels
                    .iter()
                    .any(|(label, _)| label.contains(file) && label.contains("agent may edit"))
            );
        }
        frame(&mut app, vec![press(Key::Escape)]);
        assert!(!app.material_prompting());
        assert!(
            app.w
                .cards
                .iter()
                .all(|c| c.material.as_ref().unwrap().has_work())
        );
    }

    #[test]
    fn handoff_owns_keyboard_focus_and_never_spills_over_a_small_viewport() {
        for (width, height) in [(400., 300.), (840., 600.), (1440., 900.)] {
            let (_tmp, ctx, mut app) = setup();
            let profile = app.path.clone();
            let m = material(&mut app, 0);
            m.rt.draft = "Change the last heading".into();
            m.add_remark(&profile).unwrap();
            m.request_handoff();
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(width, height));
            let mut labels = Vec::new();
            for _ in 0..5 {
                let out = ctx.run(
                    RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| app.material_handoff(ctx),
                );
                labels = crate::ui_tests::labels(&out);
            }
            assert!(
                ctx.memory(|m| m.focused().is_some()),
                "no initial dialog focus"
            );
            let send = settings::text("handoffSend", usize::from(app.w.prefs["locale"] == "en"));
            let rect = labels
                .iter()
                .find(|(text, _)| text == send)
                .expect("send button")
                .1;
            assert!(screen.contains_rect(rect), "{width}x{height}: {rect:?}");
        }
    }

    #[test]
    fn handoff_dialog_shows_the_selected_version_and_its_reference_before_sending() {
        let (_tmp, ctx, mut app) = setup();
        app.w.prefs["locale"] = json!("en");
        select(&mut app, &ctx);
        app.save_reference(0).unwrap();
        material(&mut app, 0).request_handoff();
        let mut labels = Vec::new();
        for _ in 0..4 {
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.))),
                    ..Default::default()
                },
                |ctx| app.material_handoff(ctx),
            );
            labels = crate::ui_tests::labels(&output);
        }
        let screen = labels
            .iter()
            .map(|(s, _)| s.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        for expected in [
            "WORKING FILES",
            "owner.txt",
            "reference.txt",
            "Pick folder",
            "No agent sessions",
        ] {
            assert!(screen.contains(expected), "Missing {expected} in {screen}");
        }
        assert!(material(&mut app, 0).remarks[0].needs_work());
        assert!(
            !app.path
                .parent()
                .unwrap()
                .join("materials/handoffs")
                .exists()
        );
    }

    #[test]
    fn typing_keeps_focus_through_the_first_character_and_command_enter_commits() {
        let (_tmp, ctx, mut app) = setup();
        let profile = app.path.clone();
        let m = material(&mut app, 0);
        m.rt.focus_remark = true;
        let mut frame = |events: Vec<Event>| {
            let input = RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    m.relink_button(ui, 1);
                    ScrollArea::vertical().show(ui, |ui| m.remark_panel(ui, &profile, 1));
                });
            });
        };
        frame(vec![]);
        for ch in "Test 123".chars() {
            frame(vec![Event::Text(ch.to_string())]);
        }
        frame(vec![Event::Key {
            key: Key::Enter,
            physical_key: Some(Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }]);
        assert_eq!(m.remarks.len(), 1);
        assert_eq!(m.remarks[0].body, "Test 123");
        assert!(m.rt.draft.is_empty());
    }

    #[test]
    fn referenced_snapshot_survives_relink_and_failed_close_then_detaches_on_removal() {
        let (_tmp, ctx, mut app) = setup();
        select(&mut app, &ctx);
        material(&mut app, 0).rt.save_reference = true;
        app.reference_actions(&ctx);
        let link = material(&mut app, 0).remarks[0]
            .reference()
            .unwrap()
            .clone();
        assert_eq!(link.anchor, Anchor::Lines { start: 1, end: 2 });
        let target = material(&mut app, 1);
        assert!(target.versions[0].referenced && target.versions[0].automatic);
        assert_eq!(link.version, target.versions[0].id);
        assert!(
            material(&mut app, 0)
                .handoff(1, None)
                .contains("reference.txt · v1 · L1–2")
        );
        assert!(app.save_now());
        app.w = Workspace::load(&app.path).unwrap();
        let source = app.path.with_file_name("moved.txt");
        fs::write(&source, "Relinked").unwrap();
        app.relink_material(1, source.clone()).unwrap();
        assert_eq!(
            material(&mut app, 0).remarks[0].reference().unwrap().name,
            "moved.txt"
        );
        let target = app.w.cards[1].id;
        let profile = app.path.clone();
        app.path = profile.with_file_name("unwritable");
        fs::create_dir(&app.path).unwrap();
        assert!(!app.close_material(target));
        assert!(material(&mut app, 0).remarks[0].reference().is_some());
        assert!(material(&mut app, 1).versions[0].referenced);
        app.path = profile;
        assert!(app.close_material(target));
        assert!(material(&mut app, 0).remarks[0].reference().is_none());
        assert!(
            Workspace::load(&app.path).unwrap().cards[0]
                .material
                .as_ref()
                .unwrap()
                .remarks[0]
                .reference()
                .is_none()
        );
        assert!(!version_dir(&app.path).unwrap().join(link.version).exists());
        assert_eq!(fs::read_to_string(source).unwrap(), "Relinked");
    }

    #[test]
    fn changed_closed_or_stale_reference_never_retargets_or_discards_the_draft() {
        for case in 0..3 {
            let (_tmp, ctx, mut app) = setup();
            select(&mut app, &ctx);
            match case {
                0 => fs::write(&material(&mut app, 1).path, "External edit").unwrap(),
                1 => {
                    app.w.cards.pop();
                }
                _ => {
                    material(&mut app, 0).rt.draft = "x".repeat(2001);
                }
            }
            let before = material(&mut app, 0).rt.draft.clone();
            assert!(app.save_reference(0).is_err());
            assert_eq!(material(&mut app, 0).rt.draft, before);
            assert!(
                app.w
                    .cards
                    .iter()
                    .all(|c| c.material.as_ref().unwrap().versions.is_empty())
            );
            assert_eq!(
                fs::read_dir(version_dir(&app.path).unwrap())
                    .unwrap()
                    .count(),
                0
            );
        }
    }
}
