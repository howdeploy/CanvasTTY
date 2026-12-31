//! Native workbench shared by local projects and opt-in Codex sessions.
use super::{
    Deck, Mascot, Path, PathBuf, Player, Value, continuity, controls,
    files::*,
    fs,
    pipeline::{self, Config},
    playback, projects, sprites,
};
use eframe::egui::*;
use std::{
    sync::mpsc,
    time::{Duration, Instant, SystemTime},
};

enum Job {
    Qa(Option<String>),
    Build,
    Measure,
    Preview(String),
    Install(Value),
    Export(PathBuf, PathBuf),
}
enum Done {
    Refresh(String),
    Installed(PathBuf, Value),
}
type Pending = (PathBuf, mpsc::Receiver<Result<Done>>);

impl Job {
    fn execute(self, root: &Path) -> Result<Done> {
        match self {
            Self::Install(approved) => {
                projects::install(root, &approved).map(|p| Done::Installed(p, approved))
            }
            Self::Export(path, target) => {
                sprites::export(&path, &target)?;
                Ok(Done::Refresh(target.display().to_string()))
            }
            task => {
                let cfg = Config::open(&root.join("character.json"))?;
                let status = match task {
                    Self::Qa(notes) => {
                        pipeline::qa(&cfg, notes.as_deref())?["visual_review"]["status"].to_string()
                    }
                    Self::Build => sprites::build(&cfg)?["build_id"].to_string(),
                    Self::Preview(action) => {
                        super::exports::preview(&cfg, &action, 2, 520)?["animated"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned()
                    }
                    Self::Measure => {
                        let report = continuity::measure(&cfg, &sprites::Build::verify(&cfg)?)?;
                        format!(
                            "continuity-report.json · {}",
                            report["flags"].as_array().map_or(0, Vec::len)
                        )
                    }
                    _ => unreachable!(),
                };
                Ok(Done::Refresh(status))
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Desk {
    pub root: PathBuf,
    pub viewer: Option<Viewer>,
    preview: Option<super::preview::Preview>,
    pub open_tab: Option<String>,
    pub message: String,
    rows: Vec<(PathBuf, Value)>,
    refresh: Option<Instant>,
    job: Option<Pending>,
}
impl Desk {
    pub fn open(&mut self, path: PathBuf) {
        self.viewer = Some(Viewer {
            dir: path,
            ..Default::default()
        });
        self.refresh = None;
        self.message.clear()
    }
    pub fn rows(&mut self, ui: &mut Ui, mascots: &[Mascot], l: usize) -> bool {
        if self.preview.is_some()
            && ui
                .button(["Остановить локальный просмотр", "Stop local preview"][l])
                .clicked()
        {
            self.preview = None;
        }
        if self.refresh.is_none_or(|v| v <= Instant::now()) {
            self.rows = projects::list(&self.root);
            self.refresh = Some(Instant::now() + Duration::from_secs(3));
        }
        ui.ctx().request_repaint_after(Duration::from_secs(3));
        let mut open = None;
        for (path, v) in &self.rows {
            ui.separator();
            let name = v["name"].as_str().unwrap_or_default();
            ui.horizontal_wrapped(|ui| {
                ui.strong(name);
                ui.label(match v["status"].as_str() {
                    Some("ready") => ["Установлен", "Installed"][l],
                    Some("failed") => ["Ошибка", "Failed"][l],
                    _ => ["В работе", "In progress"][l],
                });
                if let Some(id) = v["installedBuildId"].as_str() {
                    ui.monospace(id);
                }
                if ui.button(["Мастерская", "Workbench"][l]).clicked() {
                    open = Some(path.clone())
                }
            });
            let registered = mascots
                .iter()
                .find(|m| m.project.as_deref() == v["id"].as_str());
            if let Some(d) = registered.and_then(|m| m.player.deck.as_ref()) {
                ui.small(format!(
                    "{} · {}",
                    ["Загружена сборка", "Loaded build"][l],
                    d.build_id
                ));
            }
            if let Some(error) = v["error"].as_str() {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    format!("{} · {error}", v["errorStage"].as_str().unwrap_or_default()),
                );
            }
            if let Ok(result) = json_file(&path.join("mascot-result.json"))
                && result["status"] == "ready_for_host"
                && result["installationApproved"] == true
                && (registered.is_none() || v["installedBuildId"] != result["buildId"])
            {
                let label = if v["error"].is_string() {
                    ["Повторить установку…", "Retry installation…"][l]
                } else {
                    ["Проверить сборку…", "Review build…"][l]
                };
                if ui.button(label).clicked() {
                    open = Some(path.clone())
                }
            }
        }
        if self.job.is_some() {
            ui.spinner();
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        if let Some(path) = open {
            self.open(path);
            true
        } else {
            false
        }
    }
    fn start(&mut self, ctx: &Context, dir: PathBuf, job: Job) {
        if self.job.is_some() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.job = Some((dir.clone(), rx));
        self.message.clear();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let install = matches!(job, Job::Install(_));
            let result = job.execute(&dir);
            if install && let Err(e) = &result {
                let _ = projects::failure(&dir, "package/review validation", e);
            }
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    pub fn export(&mut self, ctx: &Context, path: PathBuf) {
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        let Some(dest) = crate::workshop::download("CanvasTTY-mascot.zip") else {
            return;
        };
        #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
        let dest = match fs::create_dir_all(&self.root)
            .map_err(err)
            .and_then(|_| directory(&self.root))
            .and_then(|_| projects::id())
        {
            Ok(id) => self.root.join(format!("mascot-{id}.zip")),
            Err(e) => {
                self.message = e;
                return;
            }
        };
        self.start(ctx, PathBuf::new(), Job::Export(path, dest))
    }
    pub fn poll(&mut self, list: &mut Vec<Mascot>) -> bool {
        let Some((root, rx)) = &self.job else {
            return false;
        };
        let result = match rx.try_recv() {
            Ok(Ok(Done::Installed(path, approval))) => {
                let result = projects::register(list, root, path, &approval);
                if let Err(e) = &result {
                    let _ = projects::failure(root, "card load", e);
                }
                result.map(|_| None)
            }
            Ok(Ok(Done::Refresh(status))) => Ok(Some(status)),
            Ok(Err(e)) => Err(e),
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => Err("Ошибка фоновой проверки".into()),
        };
        self.job = None;
        self.refresh = None;
        if let Some(view) = &mut self.viewer {
            view.next = None;
            view.confirm = false;
        }
        self.message = match result {
            Ok(None) => {
                self.viewer = None;
                return true;
            }
            Ok(Some(v)) => v,
            Err(e) => e,
        };
        false
    }
    pub fn show(&mut self, ui: &mut Ui, l: usize, accent: Color32) -> Option<PathBuf> {
        let view = self.viewer.as_mut()?;
        ui.heading(["Мастерская маскота", "Mascot workbench"][l]);
        ui.monospace(view.dir.display().to_string());
        let mut launch = None;
        let mut job = None;
        if view.next.is_none_or(|v| v <= Instant::now()) {
            view.next = Some(Instant::now() + Duration::from_secs(3));
            view.error = view.refresh().err().unwrap_or_default()
        }
        ui.ctx().request_repaint_after(Duration::from_secs(3));
        ui.horizontal_wrapped(|ui| {
            if ui.button(["Обновить", "Refresh"][l]).clicked() {
                view.next = None;
                view.image = None;
            }
            if ui.button(["Открыть Codex…", "Open Codex…"][l]).clicked() {
                launch = Some(view.dir.clone())
            }
            if ui.button(["Копировать путь", "Copy path"][l]).clicked() {
                ui.ctx().copy_text(view.dir.display().to_string())
            }
        });
        ui.horizontal_wrapped(|ui|{
            let active=self.preview.as_ref().is_some_and(|p|p.project==view.dir);
            if ui.button(["Просмотр в браузере","Browser preview"][l])
                .on_hover_text(["Только этот проект, доступ по локальной ссылке до остановки просмотра или закрытия приложения.","Read-only localhost link for this project until stopped or the application exits."][l]).clicked(){
                if !active{
                    match super::preview::Preview::start(&view.dir){
                        Ok(p)=>self.preview=Some(p),
                        Err(e)=>{self.message=e;return}
                    }
                }
                if let Some(p)=&self.preview{
                    if cfg!(any(not(target_os="linux"),feature="linux-webkit")){
                        self.open_tab=Some(p.url.clone());
                    }else{
                        ui.ctx().copy_text(p.url.clone());
                        self.message=["Ссылка скопирована","Link copied"][l].to_owned();
                    }
                }
            }
            if active && ui.button(["Остановить просмотр","Stop preview"][l]).clicked(){self.preview=None;}
        });
        view.preview(ui, l);
        if !view.error.is_empty() {
            ui.colored_label(Color32::LIGHT_RED, &view.error);
        }
        ui.add_enabled_ui(self.job.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button(["Проверить кадры", "Check frames"][l]).clicked() {
                    job = Some(Job::Qa(None))
                }
                if ui.button(["Собрать атлас", "Build atlas"][l]).clicked() {
                    job = Some(Job::Build)
                }
                if ui.button(["Сравнить опоры", "Check supports"][l]).clicked() {
                    job = Some(Job::Measure)
                }
                let selectable = view
                    .player
                    .deck
                    .as_ref()
                    .is_some_and(|d| d.deck.contains(&view.selected));
                if ui
                    .add_enabled(
                        selectable,
                        Button::new(
                            [
                                "Экспорт WebP и листа кадров",
                                "Export WebP and contact sheet",
                            ][l],
                        ),
                    )
                    .on_disabled_hover_text(
                        ["Выберите действие в списке", "Select an action first"][l],
                    )
                    .clicked()
                {
                    job = Some(Job::Preview(view.selected.clone()))
                }
            });
            ui.collapsing(
                ["Визуальная проверка кадров", "Full-size review"][l],
                |ui| {
                    ui.label(
                        [
                            "Просмотрите каждый оригинал в полном размере и опишите результат.",
                            "Inspect every source at full size and describe the result.",
                        ][l],
                    );
                    ui.add(
                        TextEdit::multiline(&mut view.notes)
                            .desired_rows(3)
                            .desired_width(ui.available_width()),
                    );
                    if ui
                        .add_enabled(
                            view.notes.trim().chars().count() >= 20,
                            Button::new(
                                ["Подтвердить просмотр кадров", "Approve visual review"][l],
                            ),
                        )
                        .clicked()
                    {
                        job = Some(Job::Qa(Some(view.notes.clone())));
                    }
                },
            );
            let r = &view.result;
            if let Some(id) = r["buildId"].as_str() {
                ui.separator();
                ui.strong(format!(
                    "{} · {} · {id}",
                    r["name"].as_str().unwrap_or_default(),
                    r["delivery"].as_str().unwrap_or_default()
                ));
                if let Some(limits) = r["limitations"].as_array() {
                    for item in limits.iter().filter_map(|v| v.as_str()) {
                        ui.colored_label(Color32::YELLOW, item);
                    }
                }
                if r["status"] == "ready_for_host" && r["installationApproved"] == true {
                    ui.checkbox(
                        &mut view.confirm,
                        [
                            "Разрешаю установить или заменить маскота именно этой сборкой",
                            "Allow installing or replacing the mascot with this build",
                        ][l],
                    );
                    if ui
                        .add_enabled(
                            view.confirm,
                            controls::action(
                                ["Проверить и установить", "Verify and install"][l],
                                accent,
                            ),
                        )
                        .clicked()
                    {
                        job = Some(Job::Install(view.result.clone()));
                    }
                } else {
                    ui.label(["Запрос на установку не получен", "No installation request"][l]);
                }
            }
        });
        if !view.log.is_empty() {
            ui.collapsing(
                ["Открыть полный журнал", "Open full log"][l],
                |ui| {
                    ui.monospace(&view.log);
                },
            );
        }
        if self.job.is_some() {
            ui.spinner();
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        let path = view.dir.clone();
        if let Some(task) = job {
            self.start(ui.ctx(), path, task);
        }
        launch
    }
}
#[derive(Default)]
pub(super) struct Viewer {
    dir: PathBuf,
    next: Option<Instant>,
    motion: PathBuf,
    player: Player,
    selected: String,
    step: usize,
    manual: bool,
    images: Vec<PathBuf>,
    frames: PathBuf,
    image: Option<(PathBuf, TextureHandle)>,
    selected_file: usize,
    result: Value,
    confirm: bool,
    error: String,
    log: String,
    notes: String,
    stamp: Option<SystemTime>,
    zoom: bool,
}
impl Viewer {
    fn source_image(&self, path: &Path) -> Result<ColorImage> {
        if path == self.frames.join("qa-sheet.png") {
            let input = crate::material_text::regular(path)?;
            let (w, h) = image::ImageReader::with_format(
                std::io::BufReader::new(input),
                image::ImageFormat::Png,
            )
            .into_dimensions()
            .map_err(err)?;
            return super::load_sheet(path, [w as usize, h as usize]);
        }
        let (_, img, _) = super::source(path)?;
        Ok(ColorImage::from_rgba_unmultiplied(
            [img.width() as usize, img.height() as usize],
            img.as_raw(),
        ))
    }
    fn refresh(&mut self) -> Result<()> {
        projects::record(&self.dir)?;
        let result = json_file(&self.dir.join("mascot-result.json")).unwrap_or_default();
        if self.result != result {
            self.confirm = false;
            self.result = result;
        }
        self.log = read(&self.dir.join("installation-error.log"), MB)
            .map(|v| String::from_utf8_lossy(&v).into_owned())
            .unwrap_or_default();
        let mut images = Vec::new();
        let mut groups = vec![child(&self.dir, "references")?];
        let config = self.dir.join("character.json");
        let cfg = if exists(&config)? {
            Some(Config::open(&config)?)
        } else {
            None
        };
        self.frames = if let Some(cfg) = &cfg {
            cfg.frames.clone()
        } else {
            child(&self.dir, "frames")?
        };
        groups.push(self.frames.clone());
        for group in groups {
            if let Ok(entries) = fs::read_dir(group) {
                let mut files = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.extension().and_then(|s| s.to_str()).is_some_and(|ext| {
                            matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg")
                        }) && super::regular(p, 20 * MB as u64).is_ok()
                    })
                    .take(1024)
                    .collect::<Vec<_>>();
                files.sort();
                images.extend(files);
            }
        }
        self.images = images;
        if let Some(cfg) = cfg {
            let mut motion = cfg.plugin.join("motion.json");
            if !exists(&motion)? {
                motion = cfg.plugin.join("frames.js");
            }
            if exists(&motion)? {
                let stamp = fs::symlink_metadata(&motion).map_err(err)?.modified().ok();
                if self.motion != motion || stamp != self.stamp {
                    let deck = Deck::read(&motion)?;
                    self.motion = motion;
                    self.stamp = stamp;
                    self.player = Player {
                        deck: Some(deck),
                        ..Default::default()
                    };
                    self.selected = "all".to_owned();
                    self.manual = false;
                    self.step = 0;
                    self.confirm = false;
                    self.notes.clear();
                }
                return Ok(());
            }
        }
        self.player = Player::default();
        self.motion.clear();
        Ok(())
    }
    fn preview(&mut self, ui: &mut Ui, l: usize) {
        let mut source = None;
        if let Some(d) = &self.player.deck {
            ui.strong(format!("{} · {}", ["Сборка", "Build"][l], d.build_id));
            ui.horizontal_wrapped(|ui| {
                ComboBox::from_id_salt("mascot-action")
                    .selected_text(&self.selected)
                    .show_ui(ui, |ui| {
                        for name in std::iter::once("all").chain(d.clips.keys().map(String::as_str))
                        {
                            if ui.selectable_label(self.selected == name, name).clicked() {
                                self.selected = name.to_owned();
                                self.step = 0;
                                self.manual = name.contains(':');
                                self.player.playback = Default::default();
                                self.player.frame = None;
                                self.player.next = None;
                            }
                        }
                    });
                if self.selected != "all"
                    && !self.selected.contains(':')
                    && ui
                        .checkbox(&mut self.manual, ["По шагам", "Step through"][l])
                        .changed()
                {
                    self.player.frame = None;
                    self.player.next = None;
                    self.player.playback = Default::default();
                }
            });
            if self.manual {
                let sequence = playback::review_steps(d, &self.selected);
                if !sequence.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("◀").clicked() {
                            self.step = (self.step + sequence.len() - 1) % sequence.len();
                        }
                        if ui.button("▶").clicked() {
                            self.step = (self.step + 1) % sequence.len();
                        }
                        let (clip, step, id, t) = sequence[self.step % sequence.len()];
                        let name = d
                            .frame_names
                            .get(id)
                            .cloned()
                            .unwrap_or_else(|| format!("#{id}"));
                        ui.label(format!(
                            "{} / {} · {clip} [{step}] · {name} · {t} s",
                            self.step + 1,
                            sequence.len()
                        ));
                        self.player.frame = Some((id, t));
                        source = pipeline::frame_file(&self.frames, &name).ok().flatten();
                    });
                }
            }
        }
        if self.images.is_empty() && self.player.deck.is_none() {
            return;
        }
        if source.is_none() && !self.images.is_empty() {
            self.selected_file = self.selected_file.min(self.images.len() - 1);
            ui.horizontal_wrapped(|ui| {
                let selected = &self.images[self.selected_file];
                ComboBox::from_id_salt("mascot-image")
                    .selected_text(selected.file_name().unwrap_or_default().to_string_lossy())
                    .show_ui(ui, |ui| {
                        for (i, p) in self.images.iter().enumerate() {
                            ui.selectable_value(
                                &mut self.selected_file,
                                i,
                                p.file_name().unwrap_or_default().to_string_lossy(),
                            );
                        }
                    });
                ui.checkbox(&mut self.zoom, ["Полный размер", "Full size"][l]);
            });
            source = self.images.get(self.selected_file).cloned();
        }
        if let Some(path) = source
            && self.image.as_ref().is_none_or(|v| v.0 != path)
        {
            self.image = None;
            match self.source_image(&path) {
                Ok(img) => {
                    self.image = Some((
                        path,
                        ui.ctx()
                            .load_texture("mascot source", img, TextureOptions::LINEAR),
                    ));
                }
                Err(e) => {
                    ui.colored_label(Color32::LIGHT_RED, e);
                }
            }
        }
        ui.horizontal(|ui| {
            let w = ui.available_width() * 0.48;
            if let Some((_, t)) = &self.image {
                let size = t.size_vec2();
                if self.zoom {
                    ScrollArea::both()
                        .max_width(w)
                        .max_height(350.)
                        .show(ui, |ui| {
                            ui.image((t.id(), size));
                        });
                } else {
                    ui.image((t.id(), size * (w / size.x).min(280. / size.y)));
                }
            }
            if let Some(deck) = &self.player.deck {
                let size = vec2(deck.cell[0] as f32, deck.cell[1] as f32);
                let (rect, _) =
                    ui.allocate_exact_size(size * (w / size.x).min(280. / size.y), Sense::hover());
                self.player
                    .draw(ui, &self.motion, rect, &self.selected, self.manual)
            }
        });
        if !self.player.error.is_empty() {
            ui.colored_label(Color32::LIGHT_RED, &self.player.error);
        }
    }
}
