//! Bundled v2.2.2 themes. Only the validated appearance fields change together.
use super::{Art, MAX_IMAGE, checked_recipe, read, regular, title};
use crate::{
    border, catalog,
    settings::text,
    skin::Motion,
    workshop::{Artwork, PREFIX},
};
use eframe::egui::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{LazyLock, mpsc},
};

const SLOTS: [&str; 3] = ["canvas", "avatar", "clock"];
const KEYS: [&str; 3] = [
    "canvasBackground",
    "homeAvatarWallpaper",
    "homeClockWallpaper",
];
const APPEARANCE: [&str; 11] = [
    "palette",
    "appSkin",
    "canvasColor",
    "pattern",
    "canvasBackgroundFit",
    "canvasBackgroundPaused",
    "terminalBackground",
    "terminalSkinDetail",
    "homeClockFont",
    "homeAccentPreset",
    "homeAccentColors",
];
static THEMES: LazyLock<Vec<Value>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../assets/author-themes.json")).unwrap());

pub(crate) fn named(id: &str) -> Option<&'static Value> {
    THEMES.iter().find(|item| item["id"] == id)
}
pub(crate) fn catalogue() -> Value {
    Value::Array(
        THEMES
            .iter()
            .filter(|t| border::pack::get(t["skin"].as_str().unwrap()).is_some_and(|p| p.bundled))
            .map(|t| json!({"id":t["id"],"name":t["name"],"skin":t["skin"]}))
            .collect(),
    )
}
pub(crate) fn preview(t: &Value, slot: &str) -> Result<bytes::Bytes, String> {
    let index = SLOTS
        .iter()
        .position(|v| *v == slot)
        .ok_or("Invalid preview slot")?;
    Ok(media(
        &catalog::live_root(t["skin"].as_str().unwrap()).ok_or("Missing theme pack")?,
        t,
        index,
    )?
    .bytes)
}
pub(crate) fn by_skin(id: &str) -> Option<&'static Value> {
    THEMES.iter().find(|t| t["skin"] == id)
}
fn media(root: &Path, theme: &Value, slot: usize) -> Result<Art, String> {
    let entry = &theme["slots"][SLOTS[slot]];
    let file = root.join(entry["path"].as_str().ok_or("Missing theme media")?);
    let data = read(regular(&file)?, MAX_IMAGE)?;
    if hex::encode(Sha256::digest(&data)) != entry["sha256"] {
        return Err("Invalid author wallpaper digest".into());
    }
    Art::from_media(
        data,
        title(&entry["name"])?,
        checked_recipe(&entry["recipe"])?,
        Some(entry),
    )
}

struct Ready {
    theme: &'static Value,
    media: [Art; 3],
    names: [String; 3],
    created: Vec<(usize, PathBuf)>,
}
impl Ready {
    fn prepare(root: &Path, dir: &Path, t: &'static Value) -> Result<Self, String> {
        let mut ready = Self {
            theme: t,
            media: [media(root, t, 0)?, media(root, t, 1)?, media(root, t, 2)?],
            names: Default::default(),
            created: vec![],
        };
        for (i, art) in ready.media.iter().enumerate() {
            let (stem, new) = art.store(dir)?;
            if new {
                ready
                    .created
                    .push((i, dir.join(format!("{stem}.ctwallpaper"))));
            }
            ready.names[i] = format!("{PREFIX}{stem}");
        }
        Ok(ready)
    }
    fn apply(mut self, prefs: &mut Value) -> [Option<Artwork>; 3] {
        let t = self.theme;
        for k in APPEARANCE {
            if let Some(v) = t["settings"].get(k) {
                prefs[k] = v.clone();
            }
        }
        for (key, id) in KEYS.into_iter().zip(&self.names) {
            prefs[key] = json!(id);
        }
        prefs["appearanceFont"] = t["font"].clone();
        prefs["terminalBorderSkin"] = t["skin"].clone();
        prefs["terminalSkinAnimationEnabled"] = json!(true);
        self.created.clear();
        self.media.each_ref().map(|a| Some(Artwork::new(a)))
    }
}
impl Drop for Ready {
    fn drop(&mut self) {
        // If the job failed or the host lost control, remove only unchanged files it created.
        for (i, path) in &self.created {
            if let Ok(data) = self.media[*i].package()
                && regular(path)
                    .and_then(|f| read(f, data.len()))
                    .is_ok_and(|stored| stored == data)
            {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Panel {
    selected: String,
    tab: usize,
    frame: u64,
    screen: border::Cache,
    media: Option<Motion>,
    loading: Option<mpsc::Receiver<Result<Art, String>>>,
    remote: Option<crate::duo::themes::Change>,
    requested: Option<&'static Value>,
    job: Option<mpsc::Receiver<Result<Ready, String>>>,
    notice: Option<(&'static Value, bool)>,
    read_only: bool,
}

fn task<T: Send + 'static>(
    ctx: &Context,
    run: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> mpsc::Receiver<Result<T, String>> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(run());
        ctx.request_repaint();
    });
    rx
}
impl Panel {
    #[cfg(feature = "visual-tests")]
    pub(crate) fn test_request(
        &mut self,
        index: usize,
        first: bool,
    ) -> (&'static str, &'static str) {
        let t = &THEMES[index];
        if first {
            self.requested = Some(t);
        } else if self.job.is_none() {
            assert!(
                self.notice
                    .is_some_and(|(done, ok)| ok && done["id"] == t["id"]),
                "Could not load {}",
                t["id"]
            );
        }
        (t["id"].as_str().unwrap(), t["skin"].as_str().unwrap())
    }
    pub(crate) fn button(&mut self, ui: &mut Ui, id: &str, prefs: &Value, l: usize) {
        let Some(t) = by_skin(id) else { return };
        let label = if self.job.is_some() {
            "authorThemeApplying"
        } else {
            "authorThemeApply"
        };
        let style = crate::controls::palette(prefs).accent;
        if ui
            .add_enabled(
                !self.read_only && self.job.is_none(),
                Button::new(RichText::new(text(label, l)).size(10.5).color(crate::BASE))
                    .min_size(vec2(ui.available_width(), 28.))
                    .fill(style),
            )
            .clicked()
        {
            self.requested = Some(t);
            self.notice = None;
        }
        if self.job.is_none()
            && let Some((selected, ok)) = self.notice
            && selected["skin"] == id
        {
            ui.weak(text(
                if ok {
                    "authorThemeApplied"
                } else {
                    "authorThemeApplyFailed"
                },
                l,
            ));
        }
    }
    fn clear_preview(&mut self) {
        self.media = None;
        self.loading = None;
        self.screen = Default::default();
    }
    pub(crate) fn leave_preview(&mut self) {
        // Applying a theme is asynchronous and can outlive the settings page.
        // Release the preview only, keeping the request, job and Duo reply alive.
        if !self.selected.is_empty() {
            self.clear_preview();
            self.selected.clear();
            self.frame = 0;
            self.tab = 0;
        }
    }
    pub(crate) fn preview(&mut self, ui: &mut Ui, id: &str, prefs: &Value, l: usize) {
        if self.selected != id {
            self.clear_preview();
            self.tab = 0;
            self.selected = id.to_owned();
        }
        if !border::pixel(id) {
            return;
        }
        self.frame = ui.ctx().cumulative_frame_nr();
        if let Some(t) = by_skin(id) {
            self.button(ui, id, prefs, l);
            let previous = self.tab;
            ui.horizontal_wrapped(|ui| {
                for (i, title) in [
                    ["Терминал", "Terminal"],
                    ["Холст", "Canvas"],
                    ["Аватар", "Avatar"],
                    ["Часы", "Clock"],
                ]
                .iter()
                .enumerate()
                {
                    ui.selectable_value(&mut self.tab, i, title[l]);
                }
            });
            if previous != self.tab {
                self.clear_preview();
                if self.tab > 0 {
                    let index = self.tab - 1;
                    self.loading = Some(task(ui.ctx(), move || {
                        media(
                            &catalog::live_root(t["skin"].as_str().unwrap())
                                .ok_or("Missing theme pack")?,
                            t,
                            index,
                        )
                    }));
                }
            }
            if self.read_only {
                ui.weak(
                    [
                        "Применять тему может только хост.",
                        "Host control is required to apply a theme.",
                    ][l],
                );
            }
        }
        let width = ui.available_width().max(1.);
        let (area, _) = ui.allocate_exact_size(
            vec2(width, (width * 0.56).clamp(104., 240.)),
            Sense::hover(),
        );
        if !ui.is_rect_visible(area) {
            return;
        }
        let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(area));
        let colors = crate::controls::palette(prefs);
        p.rect_filled(area, 8., colors.soft);
        let pause = crate::skin::motion_paused(ui);
        if self.tab == 0 {
            if let Some(layout) = border::layout(
                id,
                prefs["terminalSkinDetail"].as_str().unwrap_or("detailed"),
                false,
            ) {
                let height = (area.height() - 8.).min(area.width() / 1.5);
                let bounds = Rect::from_center_size(area.center(), vec2(1.5 * height, height));
                self.screen.draw(
                    &p,
                    bounds,
                    ui.id().value(),
                    &layout,
                    0,
                    pause || prefs["terminalSkinAnimationEnabled"] == false,
                );
                self.screen.finish(ui.ctx());
            }
            return;
        }
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(Ok(art)) => {
                    self.media = Some(Motion::from_art(&art));
                    self.loading = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    Spinner::new()
                        .paint_at(ui, Rect::from_center_size(area.center(), Vec2::splat(18.)));
                    return;
                }
                _ => self.loading = None,
            }
        }
        if let Some(movie) = &mut self.media {
            movie.custom(
                &p,
                area,
                &json!({"fit":"contain","pixelated":true}),
                pause,
                1.,
                None,
            );
        } else {
            p.text(
                area.center(),
                Align2::CENTER_CENTER,
                ["Предпросмотр недоступен", "Preview unavailable"][l],
                FontId::proportional(12.),
                colors.muted,
            );
        }
    }
}
impl crate::Canvas {
    pub(crate) fn author_jobs(&mut self, ctx: &Context) {
        let dir = self.path.with_file_name("wallpapers");
        let panel = &mut self.panel.borders.author;
        panel.read_only = self.duo.shared();
        if panel.frame != 0 && ctx.cumulative_frame_nr().saturating_sub(panel.frame) > 1 {
            panel.clear_preview();
            panel.frame = 0;
            panel.tab = 0;
        }
        if let Some(req) = self.duo.take_theme() {
            if req.valid(&self.duo)
                && !panel.read_only
                && panel.requested.is_none()
                && panel.job.is_none()
                && let Some(t) = named(req.id())
            {
                panel.requested = Some(t);
                panel.remote = Some(req);
            } else {
                req.finish(None);
            }
        }
        if let Some(t) = panel.requested.take()
            && !panel.read_only
            && panel.job.is_none()
        {
            panel.notice = Some((t, false));
            panel.job = Some(task(ctx, move || {
                if border::pack::get(t["skin"].as_str().unwrap()).is_none() {
                    return Err("Missing terminal theme".into());
                }
                Ready::prepare(
                    &catalog::live_root(t["skin"].as_str().unwrap()).ok_or("Missing theme pack")?,
                    &dir,
                    t,
                )
            }));
        }
        let Some(rx) = &panel.job else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("Incomplete theme import".into()),
        };
        panel.job = None;
        let remote = panel.remote.take();
        if remote.as_ref().is_some_and(|r| !r.valid(&self.duo)) {
            if let Some(req) = remote {
                req.finish(None);
            }
            return;
        }
        match result {
            Ok(ready) if !panel.read_only => {
                panel.notice = Some((ready.theme, true));
                let result = json!({"terminalBorderSkin":ready.theme["skin"],"terminalSkinAnimationEnabled":true,
                            "appearanceFont":ready.theme["font"],"palette":ready.theme["settings"]["palette"]});
                self.art = ready.apply(&mut self.w.prefs);
                if let Some(req) = remote {
                    req.finish(Some(result));
                }
                if border::expand(&mut self.w.cards, self.focus) && !self.home_active {
                    self.jump = self.focus;
                }
                crate::appearance::theme(ctx, &self.w.prefs);
                self.changed(ctx);
            }
            other => {
                if let Some(req) = remote {
                    req.finish(None);
                }
                if let Err(e) = other {
                    self.error = e;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn basic_appearance_keeps_frame_previews_and_pending_author_action() {
        let ctx = Context::default();
        let mut w = crate::Workspace::default();
        w.prefs["expertSettingsEnabled"] = json!(false);
        w.prefs["terminalBorderSkin"] = json!("sakura");
        crate::fonts::apply(&ctx, &w.prefs);
        let mut panel = crate::settings::Panel::default();
        panel.destination("appSkin");
        panel.borders.author.requested = Some(&THEMES[0]);
        let paint = |panel: &mut crate::settings::Panel, w: &mut crate::Workspace| {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1250., 800.))),
                    ..Default::default()
                },
                |ctx| {
                    panel.show(ctx, w, 1., None);
                },
            );
        };
        for _ in 0..3 {
            paint(&mut panel, &mut w);
        }
        assert_eq!(panel.borders.author.selected, "sakura");
        assert!(panel.borders.author.requested.is_some());
        panel.destination("language");
        paint(&mut panel, &mut w);
        assert!(
            panel.borders.author.requested.is_some(),
            "changing tabs cannot discard Apply"
        );
    }
    #[test]
    fn six_profiles_change_only_appearance() {
        assert_eq!(THEMES.len(), 6);
        let art = Art::generate(7, "night", 40, 40).unwrap();
        for t in THEMES.iter() {
            assert!(
                t["settings"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|k| APPEARANCE.contains(&k.as_str()))
            );
            for slot in SLOTS {
                let item = &t["slots"][slot];
                assert!(checked_recipe(&item["recipe"]).is_ok());
                assert_eq!(item["sha256"].as_str().unwrap().len(), 64);
            }
            let mut prefs = crate::settings::defaults();
            prefs["homeTime"] = json!({"timers":[{"label":"personal"}]});
            prefs["shortcuts"] = json!({"newTerminal":"custom"});
            prefs["agentControlEnabled"] = json!(true);
            let before = prefs.clone();
            let ready = Ready {
                theme: t,
                media: [art.clone(), art.clone(), art.clone()],
                names: ["one".into(), "two".into(), "three".into()],
                created: vec![],
            };
            let applied = ready.apply(&mut prefs);
            assert!(applied.iter().all(Option::is_some));
            for (k, v) in before.as_object().unwrap() {
                if !APPEARANCE.contains(&k.as_str())
                    && !KEYS.contains(&k.as_str())
                    && ![
                        "appearanceFont",
                        "terminalBorderSkin",
                        "terminalSkinAnimationEnabled",
                    ]
                    .contains(&k.as_str())
                {
                    assert_eq!(v, &prefs[k], "{k}");
                }
            }
            assert_eq!(prefs["terminalBorderSkin"], t["skin"]);
            assert_eq!(prefs["appearanceFont"], t["font"]);
            assert_eq!(prefs["terminalSkinAnimationEnabled"], true);
        }
    }
    #[test]
    #[ignore = "requires the full v2.2.2 media pack"]
    fn original_author_slots_and_rollback() {
        let root = catalog::ROOT.as_deref().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let count = || std::fs::read_dir(dir.path()).unwrap().count();
        let mut prefs = crate::settings::defaults();
        for t in THEMES.iter() {
            let n = count();
            drop(Ready::prepare(root, dir.path(), t).unwrap());
            assert_eq!(count(), n);
            let ready = Ready::prepare(root, dir.path(), t).unwrap();
            ready.apply(&mut prefs);
            assert_eq!(count(), n + 3);
            assert_eq!(prefs["terminalBorderSkin"], t["skin"]);
            for k in KEYS {
                assert!(
                    crate::workshop::art_path(dir.path(), prefs[k].as_str().unwrap())
                        .unwrap()
                        .is_file()
                );
            }
        }
        drop(Ready::prepare(root, dir.path(), &THEMES[0]).unwrap());
        assert_eq!(count(), 18, "reused assets must survive cancellation");
        let incomplete = tempfile::tempdir().unwrap();
        let rel = THEMES[0]["slots"]["canvas"]["path"].as_str().unwrap();
        std::fs::create_dir(incomplete.path().join("canvas")).unwrap();
        std::fs::write(incomplete.path().join(rel), b"damaged").unwrap();
        assert!(Ready::prepare(incomplete.path(), dir.path(), &THEMES[0]).is_err());
        assert_eq!(count(), 18);
    }
}
