use crate::workspace::*;
use eframe::egui::*;
use serde_json::{Value, json};

#[derive(Default)]
pub struct Presets {
    name: String,
    error: String,
    fresh: bool,
    remove: Option<String>,
    retired: Option<(String, Value)>,
    open: Option<String>,
    notice: String,
}
impl Presets {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        cards: &[Card],
        prefs: &Value,
        saved: &mut std::collections::BTreeMap<String, Value>,
        l: usize,
        colors: crate::controls::Palette,
    ) -> bool {
        let mut changed = false;
        ui.scope(|ui|{
            ui.set_max_width(ui.available_width().min(542.));
            ui.label(RichText::new(["Сохраняйте набор терминалов, папки, раскладку и привязанные разговоры. Загрузка добавляет недостающие карточки, открытые процессы сохраняются.","Save terminal sets, folders, card layout and linked conversations. Loading adds missing cards and keeps running processes."][l]).size(11.).color(colors.muted));
        });
        ui.add_space(6.);
        let mut replace = None;
        let ready = !cards.is_empty()
            || prefs["canvasRegions"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
            || crate::plugins::layers(prefs).next().is_some();
        ui.horizontal(|ui| {
            let name_field = ui.add(
                TextEdit::singleline(&mut self.name)
                    .hint_text(
                        [
                            "Например, разработка Canvas",
                            "For example, Canvas development",
                        ][l],
                    )
                    .margin(Margin::symmetric(10, 6))
                    .background_color(colors.soft)
                    .char_limit(80)
                    .desired_width((ui.available_width() - 211.).max(84.)),
            );
            let can_save = !self.name.trim().is_empty() && ready;
            if ui
                .add_enabled(
                    can_save,
                    Button::new(
                        RichText::new(["Сохранить текущие сессии", "Save current sessions"][l])
                            .font(crate::fonts::strong(11.5))
                            .color(crate::BASE),
                    )
                    .fill(colors.accent)
                    .min_size(vec2(160., 28.))
                    .corner_radius(7.),
                )
                .clicked()
                || can_save && name_field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
            {
                let name = self.name.trim().to_owned();
                if saved.len() >= 64 || saved.contains_key(&name) {
                    self.error = [
                        "Имя занято или достигнут лимит в 64 пресета",
                        "Name in use or 64 presets reached",
                    ][l]
                        .into()
                } else {
                    replace = Some(name);
                    self.name.clear();
                }
            }
        });
        ui.add_space(6.);
        ui.label(
            RichText::new(["При загрузке", "When loading"][l])
                .size(11.)
                .color(colors.muted),
        );
        ui.add_space(3.);
        if let Some(i) = crate::controls::segments(
            ui,
            colors,
            &[
                crate::settings::text("sessionRestoreContinue", l),
                [
                    "Новые сессии в сохранённых папках",
                    "New sessions in saved folders",
                ][l],
            ],
            Some(usize::from(self.fresh)),
            2,
        ) {
            self.fresh = i == 1
        }
        let mut remove = None;
        ui.add_space(7.);
        if saved.is_empty() {
            ui.label(
                RichText::new(["Сохранённых пресетов пока нет.", "No saved presets yet."][l])
                    .size(11.)
                    .color(colors.muted),
            );
        }
        for (name, data) in saved.iter() {
            Frame::new()
                .fill(colors.soft)
                .corner_radius(9.)
                .inner_margin(9)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width((ui.available_width() - 265.).max(150.));
                            ui.strong(name);
                            let rows = data.as_array().or_else(|| data["cards"].as_array());
                            let count =
                                rows.map_or(0, Vec::len) + crate::plugins::layers(data).count();
                            let tabs: usize = rows
                                .into_iter()
                                .flatten()
                                .filter_map(|r| r["urls"].as_array())
                                .map(Vec::len)
                                .sum();
                            ui.small(format!(
                                "{count} {} · {tabs} {}",
                                ["карточек", "cards"][l],
                                ["вкладок", "tabs"][l]
                            ));
                        });
                        if ui.button(["Открыть", "Open"][l]).clicked() {
                            self.open = Some(name.clone());
                        }
                        if ui
                            .add_enabled(ready, Button::new(["Обновить", "Update"][l]))
                            .clicked()
                        {
                            replace = Some(name.clone());
                        }
                        if self.remove.as_ref() == Some(name) {
                            if ui
                                .button(["Подтвердить удаление", "Confirm removal"][l])
                                .clicked()
                            {
                                remove = Some(name.clone())
                            }
                            if ui.button(["Отмена", "Cancel"][l]).clicked() {
                                self.remove = None
                            }
                        } else if ui.button(["Удалить", "Remove"][l]).clicked() {
                            self.remove = Some(name.clone())
                        }
                    });
                });
        }
        if let Some(name) = replace {
            match snapshot(cards, prefs) {
                Ok(mut data) => {
                    if let Some(id) = saved.get(&name).and_then(|v| v.get("legacyPresetId")) {
                        data["legacyPresetId"] = id.clone();
                    }
                    self.retired = saved.insert(name.clone(), data).map(|old| (name, old));
                    changed = true;
                    self.error.clear();
                    self.notice.clear();
                }
                Err(e) => self.error = e.to_string(),
            }
        }
        if !self.notice.is_empty() {
            ui.label(&self.notice);
        }
        if let Some(name) = remove {
            self.retired = saved.remove(&name).map(|old| (name, old));
            self.remove = None;
            changed = true
        }
        if !self.error.is_empty() {
            ui.colored_label(Color32::LIGHT_RED, &self.error);
        }
        changed
    }
}
/// Original v1 presets use string session identifiers. Reserve native IDs while
/// staging and never start a process just because a file was found.
pub(crate) fn inherit(w: &mut Workspace, dir: &std::path::Path) -> std::io::Result<()> {
    use std::io::{self, Error};
    let file = dir.join("workspace-presets.json");
    if !file.try_exists()? {
        return Ok(());
    }
    let data = crate::material_text::regular(&file)
        .and_then(|f| crate::material_text::read(f, 16 * 1024 * 1024))
        .map_err(Error::other)?;
    let original: Value = serde_json::from_slice(&data)?;
    let invalid = || Error::new(io::ErrorKind::InvalidData, "Invalid CanvasTTY preset file");
    let presets = original["presets"]
        .as_array()
        .filter(|a| original["version"] == 1 && a.len() <= 64)
        .ok_or_else(invalid)?;
    let mut added = std::collections::BTreeMap::new();
    let mut seen = std::collections::HashSet::new();
    let mut next = w.last_id.max(
        w.cards
            .iter()
            .chain(w.parked_browser.as_deref())
            .map(|c| c.id)
            .max()
            .unwrap_or_default(),
    );
    for preset in presets {
        let id = preset["id"]
            .as_str()
            .filter(|v| {
                !v.is_empty()
                    && v.len() <= 80
                    && v.bytes().all(|b| b == b'-' || b.is_ascii_alphanumeric())
            })
            .ok_or_else(invalid)?;
        if !seen.insert(id) {
            return Err(invalid());
        }
        let name = preset["name"]
            .as_str()
            .map(str::trim)
            .filter(|s| {
                !s.is_empty() && s.encode_utf16().count() <= 80 && !s.chars().any(char::is_control)
            })
            .ok_or_else(invalid)?;
        let sessions = preset["sessions"]
            .as_array()
            .filter(|a| a.len() <= crate::workspace::MAX_SESSIONS)
            .ok_or_else(invalid)?;
        if w.saved.values().any(|v| v["legacyPresetId"] == id) {
            continue;
        }
        let mut key = name.to_owned();
        for i in 2..=65 {
            if !added.contains_key(&key) && !w.saved.contains_key(&key) {
                break;
            }
            key = format!("{} ({i})", name.chars().take(74).collect::<String>());
        }
        if w.saved.len() + added.len() >= 64 {
            return Err(Error::other("Too many workspace presets"));
        }
        let layout = &preset["layout"];
        let mut stage = Workspace {
            last_id: next,
            directory: w.directory.clone(),
            targets: w.targets.clone(),
            ..Default::default()
        };
        stage.prefs["locale"] = w.prefs["locale"].clone();
        stage.prefs["agentAccountProfiles"] = w.prefs["agentAccountProfiles"].clone();
        let links = stage.import_records(sessions, true)?;
        if layout.is_object() {
            for field in [
                "stickyNotes",
                "fileCards",
                "pluginCanvas",
                "canvasRegions",
                "browserUrls",
            ] {
                if layout
                    .get(field)
                    .is_some_and(|v| v.as_array().is_none_or(|a| a.len() > 200))
                {
                    return Err(invalid());
                }
            }
            stage.inherit_surfaces(layout, &links, true);
            for field in ["canvasRegions", "pluginCanvas"] {
                if let Some(rows) = layout.get(field) {
                    stage.prefs[field] = rows.clone()
                }
            }
            let urls = layout["browserUrls"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
            crate::browser::import_tabs(&mut stage, &layout["browserCanvas"], urls, None);
            if let Some(card) = stage.parked_browser.take() {
                stage.cards.push(*card)
            }
        }
        next = stage.last_id;
        let mut converted = snapshot(&stage.cards, &stage.prefs)?;
        converted["legacyPresetId"] = json!(id);
        // Validate references, URLs and bounds using the same path as the Open button.
        merge(&mut Workspace::default(), &converted, false).map_err(Error::other)?;
        added.insert(key, converted);
    }
    if !added.is_empty() {
        let total = serde_json::to_vec(&w)?
            .len()
            .saturating_add(serde_json::to_vec(&added)?.len());
        if total > crate::workspace::PROFILE_LIMIT as usize {
            return Err(Error::other(
                "Imported presets would exceed the workspace size limit",
            ));
        }
        w.saved.append(&mut added);
        w.last_id = next;
    }
    Ok(())
}

fn snapshot(cards: &[Card], prefs: &Value) -> Result<Value, serde_json::Error> {
    let mut rows = serde_json::to_value(cards)?;
    for (value, card) in rows.as_array_mut().unwrap().iter_mut().zip(cards) {
        if card.kind == BROWSER {
            value["urls"] = json!(card.browser.saved());
            value["active_tab"] = json!(card.browser.saved_active());
        }
        if let Some(s) = &card.session {
            value["restart"]["running"] = json!(!s.closed());
        }
    }
    Ok(
        json!({"version":2,"cards":rows,"regions":prefs["canvasRegions"],"pluginCanvas":prefs["pluginCanvas"]}),
    )
}
fn merge(w: &mut Workspace, data: &Value, fresh: bool) -> Result<(usize, Vec<u64>), &'static str> {
    let (rows, regions) = if data.is_array() {
        (data, None)
    } else if data["version"] == 2 {
        (
            &data["cards"],
            Some(
                data["regions"]
                    .as_array()
                    .ok_or("Некорректный список областей")?,
            ),
        )
    } else {
        return Err("Неизвестный формат пресета");
    };
    let added: Vec<Card> =
        serde_json::from_value(rows.clone()).map_err(|_| "Некорректный пресет")?;
    let mut ids = std::collections::HashSet::new();
    if added.len() > crate::workspace::MAX_CARDS
        || added.iter().any(|c| {
            !c.valid()
                || !ids.insert(c.id)
                || c.urls.len() > 24
                || c.urls.iter().any(|s| crate::browser::address(s).is_none())
        })
    {
        return Err("Некорректная карточка");
    }
    let mut append_tabs = vec![];
    let mut fresh_cards = vec![];
    for mut card in added {
        if let Some((i, old)) = w
            .cards
            .iter()
            .chain(w.parked_browser.as_deref())
            .enumerate()
            .find(|(_, c)| c.id == card.id || (card.kind == BROWSER && c.kind == BROWSER))
        {
            if old.kind != card.kind || old.target != card.target {
                return Err("Идентификатор карточки занят");
            }
            if card.kind == BROWSER {
                let mut seen: std::collections::HashSet<_> =
                    old.browser.saved().into_iter().collect();
                let missing: Vec<_> = card
                    .urls
                    .iter()
                    .filter_map(|s| crate::browser::restorable(s))
                    .filter(|url| seen.insert(url.clone()))
                    .collect();
                if old.browser.tab_count() + missing.len() > 24 {
                    return Err("Не более 24 вкладок");
                }
                let active = card
                    .active_tab
                    .and_then(|index| card.urls.get(index))
                    .and_then(|url| crate::browser::restorable(url));
                append_tabs.push((i, missing, active));
            }
            continue;
        }
        if fresh {
            card.thread = None
        }
        if card.kind == BROWSER {
            card.browser.restore(&card.urls);
            card.browser.restore_active(card.active_tab)
        }
        fresh_cards.push(card);
    }
    if w.card_count() + fresh_cards.len() > crate::workspace::MAX_CARDS {
        return Err("Слишком много карточек");
    }
    if fresh_cards
        .iter()
        .filter_map(|c| c.restart.parent)
        .any(|id| !ids.contains(&id) && !w.cards.iter().any(|c| c.id == id))
    {
        return Err("В пресете нет оркестратора");
    }
    let mut areas = w.prefs["canvasRegions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(regions) = regions {
        for area in regions {
            if crate::regions::rect(area).is_none() || area["id"].as_str().is_none() {
                return Err("Некорректная область");
            }
            if !areas.iter().any(|a| a["id"] == area["id"]) {
                areas.push(area.clone())
            }
        }
    }
    if areas.len() > 32 {
        return Err("Слишком много областей");
    }
    let mut plugins = w.prefs["pluginCanvas"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let original_len = plugins.len();
    if let Some(raw) = data.get("pluginCanvas") {
        let saved = raw.as_array().ok_or("Некорректные карточки плагинов")?;
        let mut seen = std::collections::HashSet::new();
        if crate::plugins::layers(data)
            .filter(|(id, _)| seen.insert(*id))
            .count()
            != saved.len()
        {
            return Err("Некорректная карточка плагина");
        }
        for item in saved {
            if !plugins.iter().any(|a| a["id"] == item["id"]) {
                plugins.push(item.clone())
            }
        }
        if plugins.len() > 64 {
            return Err("Слишком много карточек плагинов");
        }
    }
    let pending: std::collections::HashSet<_> = fresh_cards
        .iter()
        .filter(|c| c.restart.running && !c.restart.skip)
        .map(|c| c.id)
        .collect();
    let count = fresh_cards.len() + plugins.len() - original_len;
    w.prefs["pluginCanvas"] = Value::Array(plugins);
    for (i, missing, active) in append_tabs {
        if i == w.cards.len()
            && let Some(card) = w.parked_browser.take()
        {
            w.cards.push(*card)
        }
        let browser = &mut w.cards[i].browser;
        browser.restore(&missing);
        if let Some(url) = active {
            browser.select_restored_url(&url);
        }
    }
    w.cards.extend(fresh_cards);
    w.last_id = w.last_id.max(ids.into_iter().max().unwrap_or(0));
    w.prefs["canvasRegions"] = json!(areas);
    let jobs = crate::reopen::order(&w.cards)
        .into_iter()
        .map(|(_, id)| id)
        .filter(|id| pending.contains(id))
        .collect();
    Ok((count, jobs))
}
impl crate::Canvas {
    pub fn load_preset(&mut self, ctx: &Context) {
        if let Some((name, data)) = self.panel.presets.retired.take() {
            self.retire_preset(name, data);
        }
        let Some(name) = self.panel.presets.open.take() else {
            return;
        };
        let Some(data) = self.w.saved.get(&name).cloned() else {
            return;
        };
        let fresh = self.panel.presets.fresh;
        match merge(&mut self.w, &data, fresh) {
            Ok((n, jobs)) => {
                self.panel.presets.error.clear();
                self.panel.presets.notice = format!(
                    "{name} · {} {n}",
                    if self.w.prefs["locale"] == "en" {
                        "Cards added"
                    } else {
                        "Добавлено карточек"
                    }
                );
                self.reopen.extend(jobs.into_iter().map(|id| (id, !fresh)));
                self.changed(ctx);
                ctx.request_repaint();
            }
            Err(e) => self.panel.presets.error = e.into(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preset_merge_preserves_open_sessions() {
        let mut w = Workspace::default();
        w.add(NOTE, &Context::default());
        w.cards[0].note = "keep".into();
        let data = serde_json::to_value(&w.cards).unwrap();
        assert_eq!(merge(&mut w, &data, false), Ok((0, vec![])));
        w.cards[0].note = "changed".into();
        assert_eq!(merge(&mut w, &data, false), Ok((0, vec![])));
        assert_eq!(w.cards[0].note, "changed");
        assert!(merge(&mut w, &serde_json::json!([{"id":0}]), false).is_err());
        assert_eq!(w.cards.len(), 1)
    }

    #[test]
    fn restore_links_regions_and_threads_once() {
        let ctx = Context::default();
        let mut w = Workspace::default();
        let parent = w.add(NOTE, &ctx).unwrap();
        let child = w.add(NOTE, &ctx).unwrap();
        let id = "8d543ba8-dd13-4ff2-a8df-56cdf897737d";
        for c in &mut w.cards {
            c.kind = 1;
            c.restart.running = true;
            c.restart.controller = c.id == parent;
            c.restart.parent = (c.id == child).then_some(parent);
        }
        w.cards[0].thread = Some(id.into());
        w.cards.swap(0, 1);
        let regions = json!([{"id":"a","title":"QA","position":{"x":1,"y":2},"size":{"width":720,"height":480}}]);
        let data = snapshot(
            &w.cards,
            &json!({"canvasRegions":regions,"pluginCanvas":[]}),
        )
        .unwrap();
        w.cards.clear();
        w.saved.insert("QA".into(), data.clone());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ws");
        w.save(&file).unwrap();
        let mut w = Workspace::load(&file).unwrap();
        let extra = w.add(NOTE, &ctx).unwrap();
        assert!(extra > child);
        assert_eq!(merge(&mut w, &data, false), Ok((2, vec![parent, child])));
        assert_eq!(w.prefs["canvasRegions"], regions);
        assert_eq!(w.cards[1].restart.parent, Some(parent));
        assert_eq!(w.cards[2].thread.as_deref(), Some(id));
        w.cards[1].xy[0] += 55.;
        assert_eq!(merge(&mut w, &data, true), Ok((0, vec![])));
        assert_eq!(w.cards[2].thread.as_deref(), Some(id));
        w.cards.truncate(1);
        assert_eq!(merge(&mut w, &data, true), Ok((2, vec![parent, child])));
        assert_eq!(w.cards[2].thread, None);
        let mut bad = data;
        bad["cards"][0]["id"] = json!(child + 100);
        bad["cards"][0]["restart"]["parent"] = json!(900);
        assert!(merge(&mut w, &bad, false).is_err());
        assert_eq!(w.cards.len(), 3);
        assert_eq!(w.last_id, extra);
    }
    #[test]
    fn add_only_missing_browser_tabs_after_validating_the_entire_layout() {
        let mut w = Workspace::default();
        w.add(BROWSER, &Context::default());
        let a = String::from("https://example.org/a");
        let b = String::from("https://example.org/b");
        w.cards[0].browser.restore(std::slice::from_ref(&a));
        let mut data = snapshot(&w.cards, &w.prefs).unwrap();
        data["cards"][0]["urls"] = json!([a, b, b]);
        data["cards"][0]["active_tab"] = json!(2);
        let before = w.cards[0].browser.saved_active();
        data["regions"] = json!([{}]);
        assert!(merge(&mut w, &data, false).is_err());
        assert_eq!(w.cards[0].browser.saved(), std::slice::from_ref(&a));
        assert_eq!(w.cards[0].browser.saved_active(), before);
        data["regions"] = json!([]);
        for _ in 0..2 {
            assert_eq!(merge(&mut w, &data, false), Ok((0, vec![])));
        }
        assert_eq!(w.cards[0].browser.saved(), [a, b]);
        assert_eq!(w.cards[0].browser.saved_active(), Some(1));
        data["cards"][0]["urls"] = json!(["file:///tmp/fixture"]);
        assert!(merge(&mut w, &data, false).is_err());
        assert_eq!(w.cards[0].browser.tab_count(), 2);
    }
    #[test]
    fn loading_a_preset_keeps_the_running_pty_and_its_state() {
        let mut w = Workspace::default();
        let tmp = tempfile::tempdir().unwrap();
        w.directory = tmp.path().to_string_lossy().into_owned();
        w.add(NOTE, &Context::default());
        let card = &mut w.cards[0];
        card.kind = 0;
        use crate::session::tty;
        #[cfg(unix)]
        let shell = tty::Shell::new("/bin/sh".into(), vec![]);
        #[cfg(windows)]
        let shell = tty::Shell::new("cmd.exe".into(), vec!["/D".into()]);
        card.session = Some(
            crate::session::Session::start(
                &Context::default(),
                tty::Options {
                    shell: Some(shell),
                    working_directory: Some(tmp.path().to_path_buf()),
                    ..Default::default()
                },
                crate::screen::size(
                    body(card.rect(), crate::workspace::HEADER, 1., &w.prefs),
                    w.font,
                ),
                50,
            )
            .unwrap(),
        );
        let s = w.cards[0].session.as_ref().expect("shell");
        let before = std::sync::Arc::clone(&s.term);
        let data = snapshot(&w.cards, &w.prefs).unwrap();
        w.cards[0].xy[1] += 70.;
        assert_eq!(merge(&mut w, &data, true), Ok((0, vec![])));
        let s = w.cards[0].session.as_ref().unwrap();
        assert!(std::sync::Arc::ptr_eq(&before, &s.term) && !s.closed());
        #[cfg(unix)]
        s.write("printf 'ct-%s\\n' live\r".into());
        #[cfg(windows)]
        s.write("echo ct-%OS%\r".into());
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let marker = if cfg!(windows) {
            "ct-Windows_NT"
        } else {
            "ct-live"
        };
        loop {
            if s.visible_text(1600).contains(marker) {
                break;
            }
            assert!(
                !s.closed() && std::time::Instant::now() < end,
                "PTY stopped responding"
            );
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        s.write("exit\r".into());
    }
}

#[test]
fn plugin_preset_only_merges_missing_placements_after_validating_all_rows() {
    let mut w = Workspace::default();
    let card = json!({"id":"qa-01","pluginId":"qa.studio","contributionId":"notes","title":"Notes","position":{"x":77,"y":2},"size":{"width":680,"height":440}});
    w.prefs["pluginCanvas"] = json!([card]);
    let data = snapshot(&w.cards, &w.prefs).unwrap();
    w.prefs["pluginCanvas"] = json!([]);
    let mut bad = data.clone();
    bad["pluginCanvas"][0]["position"]["x"] = Value::Null;
    assert!(merge(&mut w, &bad, false).is_err());
    assert_eq!(w.prefs["pluginCanvas"], json!([]));
    bad["pluginCanvas"] = json!([card, card]);
    assert!(merge(&mut w, &bad, false).is_err());
    assert_eq!(merge(&mut w, &data, false), Ok((1, vec![])));
    w.prefs["pluginCanvas"][0]["position"]["x"] = json!(904);
    assert_eq!(merge(&mut w, &data, true), Ok((0, vec![])));
    assert_eq!(w.prefs["pluginCanvas"][0]["position"]["x"], 904);
    assert!(w.plugins.is_empty());
}

#[test]
fn original_presets_map_folders_and_threads_without_live_processes() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("workspace-presets.json");
    let session = json!({"id":"base","provider":"codex","profile":"plan","cwd":dir.path(),"threadId":"e9dada55-1f64-4c69-bd22-a870a2739461","position":{"x":43,"y":99}});
    let layout = json!({"stickyNotes":[{"id":"sticky","text":"проверка 🙂"}],
        "fileCards":[{"id":"file","root":{"rootType":"session","sessionId":"base"},"activeFile":"src/main.rs","expandedFolders":["src","../hidden"]}],
        "browserUrls":["https://example.test/docs?token=private","file:///never"]});
    let file=json!({"version":1,"presets":[{"id":"alpha","name":"Demo","sessions":[session],"layout":layout}]}).to_string();
    std::fs::write(&source, &file).unwrap();
    let mut w = Workspace {
        last_id: 91,
        ..Default::default()
    };
    inherit(&mut w, dir.path()).unwrap();
    inherit(&mut w, dir.path()).unwrap();
    assert_eq!(w.saved.len(), 1);
    assert!(w.cards.is_empty());
    let data = w.saved["Demo"].clone();
    assert!(!data.to_string().contains("private"));
    assert_eq!(data["cards"][0]["options"]["profile"], "plan");
    let (count, jobs) = merge(&mut w, &data, false).unwrap();
    assert_eq!(count, 4);
    assert_eq!(jobs, vec![92]);
    assert!(w.cards.iter().all(|c| c.session.is_none()));
    assert_eq!(w.cards[1].note, "проверка 🙂");
    assert_eq!(w.cards[2].dir, dir.path());
    assert_eq!(data["cards"][2]["files"]["activeFile"], "src/main.rs");
    assert_eq!(data["cards"][2]["files"]["expandedFolders"], json!(["src"]));
    assert!(w.last_id >= 95);
    assert_eq!(merge(&mut w, &data, false).unwrap().0, 0);
    assert_eq!(std::fs::read_to_string(&source).unwrap(), file);
}
#[test]
fn invalid_preset_batch_never_partially_replaces_saved_layouts() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = Workspace::default();
    let row = json!({"id":"one","name":"Session","sessions":[]});
    std::fs::write(
        dir.path().join("workspace-presets.json"),
        json!({"version":1,"presets":[row,row]}).to_string(),
    )
    .unwrap();
    assert!(inherit(&mut w, dir.path()).is_err());
    assert!(w.saved.is_empty());
}
