use crate::{manifest, *};
#[path = "plugin_canvas.rs"]
mod canvas;
#[path = "plugin_files.rs"]
mod resources;
pub(crate) use canvas::{Surfaces, layers, store_positions};
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[path = "plugin_bridge.rs"]
mod bridge;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[path = "browser_provider.rs"]
pub(crate) mod browser_provider;
#[cfg(all(
    feature = "visual-tests",
    any(not(target_os = "linux"), feature = "linux-webkit")
))]
#[path = "plugin_checks.rs"]
pub mod checks;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[path = "plugin_decision.rs"]
pub(crate) mod decision;
#[cfg(any(windows, all(target_os = "linux", feature = "linux-webkit")))]
#[path = "desktop/mod.rs"]
pub(crate) mod desktop;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[path = "duo_plugin.rs"]
pub(crate) mod duo_plugin;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[path = "plugin_environment.rs"]
pub(crate) mod environment;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[path = "plugin_launch.rs"]
pub(crate) mod launch;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[path = "services/mod.rs"]
mod services;
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
pub(crate) use services::{cards, hooks, tools};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};

#[derive(Serialize, Deserialize)]
pub struct Pack {
    name: String,
    root: PathBuf,
    enabled: bool,
    manifest: Value,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    scripts: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api: Option<String>,
    #[serde(default, skip_serializing_if = "resources::Roots::empty")]
    roots: resources::Roots,
    #[serde(default, skip_serializing_if = "resources::Roots::empty")]
    libraries: resources::Roots,
    #[serde(default)]
    extended_api: bool,
    #[serde(default)]
    session_api: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    selected_modules: Vec<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    approved_hooks: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    decision_approval: Option<String>,
    #[serde(default)]
    credential_api: bool,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    #[serde(skip)]
    runtime: services::Runtime,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    #[serde(skip)]
    subscribers: std::cell::RefCell<Vec<mpsc::SyncSender<Value>>>,
}
pub(crate) struct HomeWidget<'a> {
    pub index: usize,
    pub id: String,
    pub title: &'a str,
    pub plugin: &'a str,
    pub size: [u64; 2],
    pub enabled: bool,
}
impl Pack {
    /// Inert identity for an explicitly shared canvas placement. No entry points or local grants.
    pub(crate) fn duo_summary(&self) -> Option<Value> {
        let id = self.manifest["id"]
            .as_str()
            .filter(|s| manifest::valid_id(s, 80))?;
        let version = self.manifest["version"]
            .as_str()
            .filter(|s| manifest::semver(s, false).is_some())?;
        let api = self.manifest["apiVersion"]
            .as_u64()
            .filter(|n| matches!(n, 1 | 2))?;
        self.enabled.then(|| json!({
            "manifest":{"apiVersion":api,"id":id,"name":id,
                "version":version,"description":"","contributions":[],"permissions":[]},
            "enabled":false,"sourceUrl":"","installedAt":0,"selectedModules":[],"enabledHooks":[],
            "nativeCodeTrusted":false,"decisionsMayAllow":false
        }))
    }
    fn checked_manifest(&self) -> Result<Value, String> {
        Ok(manifest::modules::selected(
            manifest::check(&self.root)?,
            &self.selected_modules,
        ))
    }
    fn module_picker(&mut self, ui: &mut Ui, l: usize) -> Result<bool, String> {
        let Some(modules) = self.manifest["modules"]
            .as_array()
            .filter(|m| !m.is_empty())
        else {
            return Ok(false);
        };
        let mut next = self.selected_modules.clone();
        ui.strong(["Модули", "Modules"][l]);
        for m in modules {
            let Some(id) = m["id"].as_str() else { continue };
            let mut on = next.iter().any(|s| s == id);
            if ui
                .checkbox(&mut on, m["title"].as_str().unwrap_or(id))
                .changed()
            {
                if on {
                    next.push(id.to_string())
                } else {
                    next.retain(|s| s != id)
                }
            }
            if let Some(description) = m["description"].as_str() {
                ui.small(description);
            }
            if m["permissions"].as_array().is_some_and(|v| !v.is_empty()) {
                ui.small(m["permissions"].to_string());
            }
        }
        if next == self.selected_modules {
            return Ok(false);
        }
        let raw = manifest::check(&self.root)?;
        if raw["id"] != self.manifest["id"]
            || raw["version"] != self.manifest["version"]
            || raw["modules"] != self.manifest["modules"]
        {
            return Err("Plugin source changed. Review the new version.".into());
        }
        self.manifest = manifest::modules::selected(raw, &next);
        self.selected_modules = next;
        self.revoke_api();
        self.approved_hooks.clear();
        self.session_api = false;
        self.native = None;
        self.scripts = None;
        self.decision_approval = None;
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        self.runtime.stop();
        Ok(true)
    }
    fn revoke_api(&mut self) {
        self.roots.clear();
        self.libraries.clear();
        self.extended_api = false;
        self.credential_api = false;
        self.api = None;
    }

    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    fn notify(&self, message: Value) {
        self.subscribers.borrow_mut().retain(|sender| {
            !matches!(
                sender.try_send(message.clone()),
                Err(mpsc::TrySendError::Disconnected(_))
            )
        })
    }
    pub(crate) fn widgets(&self) -> impl Iterator<Item = HomeWidget<'_>> {
        self.manifest["contributions"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(index, row)| {
                if row["kind"] != "home-widget" {
                    return None;
                }
                let id = format!(
                    "plugin:{}:{}",
                    self.manifest["id"].as_str()?,
                    row["id"].as_str()?
                );
                let size = &row["defaultSize"];
                Some(HomeWidget {
                    index,
                    id,
                    title: row["title"].as_str()?,
                    plugin: &self.name,
                    size: [size["columns"].as_u64()?, size["rows"].as_u64()?],
                    enabled: self.enabled,
                })
            })
    }
}
struct Review {
    pack: Pack,
    temporary: Option<tempfile::TempDir>,
}
enum Response {
    Found(Vec<String>),
    Review(Box<Review>),
    Versions(Vec<(String, String)>),
}
#[derive(Default)]
pub struct Editor {
    github: crate::github_auth::Auth,
    path: String,
    review: Option<Box<Review>>,
    notice: String,
    query: String,
    page: usize,
    results: Vec<String>,
    pick: Option<String>,
    versions: Vec<(String, String)>,
    confirm: Option<usize>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    confirm_service: Option<(usize, String)>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    confirm_decision: Option<(usize, String)>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub(crate) hooks: hooks::Editor,
    job: Option<mpsc::Receiver<Result<Response, String>>>,
    pub selected: Option<(usize, usize)>,
}
fn plugin_store() -> Result<PathBuf, String> {
    Ok(crate::profile::data().ok_or("Нет профиля")?.join("plugins"))
}
fn package(input: String) -> Result<Review, String> {
    let path = PathBuf::from(&input);
    let (root, meta, repository, temporary) = if path.is_absolute() {
        let meta = manifest::check(&path)?;
        (path, meta, None, None)
    } else {
        let repo = market::repository(&input)?;
        let (dir, meta) = market::stage(&repo, &plugin_store()?)?;
        (dir.path().to_owned(), meta, Some(repo), Some(dir))
    };
    let selected_modules = manifest::modules::defaults(&meta);
    let pack = Pack {
        name: meta["name"].as_str().unwrap_or_default().into(),
        root,
        enabled: false,
        manifest: manifest::modules::selected(meta, &selected_modules),
        repository,
        scripts: None,
        api: None,
        roots: Default::default(),
        libraries: Default::default(),
        selected_modules,
        approved_hooks: Default::default(),
        extended_api: false,
        session_api: false,
        native: None,
        decision_approval: None,
        credential_api: false,
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        runtime: Default::default(),
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        subscribers: Default::default(),
    };
    Ok(Review { pack, temporary })
}
fn description(ui: &mut Ui, meta: &Value, l: usize, c: controls::Palette) {
    if let Some(v) = meta["minHostVersion"].as_str() {
        let color = match manifest::semver(v, true).map(|n| n.cmp(&[2, 2, 2])) {
            Some(std::cmp::Ordering::Greater) => Color32::LIGHT_RED,
            Some(std::cmp::Ordering::Less) => c.muted,
            _ => c.fg,
        };
        ui.colored_label(color, format!("CanvasTTY:{v}"));
    }
    let key = ["description.ru", "description.en"][l];
    ui.label(
        meta[key]
            .as_str()
            .or_else(|| meta["description"].as_str())
            .unwrap_or_default(),
    );
}
fn action(ui: &mut Ui, c: controls::Palette, title: &str, enabled: bool) -> bool {
    ui.add_enabled(
        enabled,
        controls::action(title, c.accent).min_size(vec2(68., 32.)),
    )
    .clicked()
}
impl Editor {
    #[cfg(feature = "visual-tests")]
    pub fn test_results(&mut self) {
        self.page = 1;
        self.results = [
            "Notebook",
            "Time Tracker",
            "Workspace Tools",
            "Calendar",
            "Example Dock",
            "Projects",
        ]
        .iter()
        .map(|name| format!("example/canvastty-plugin-{}", name.replace(' ', "-")))
        .collect()
    }

    fn request(
        &mut self,
        ctx: &Context,
        f: impl FnOnce() -> Result<Response, String> + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        self.notice.clear();
        let context = ctx.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        self.job = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(f());
            context.request_repaint();
        });
    }
    fn inspect(&mut self, ctx: &Context, input: String) {
        if self.job.is_some() {
            return;
        }
        self.pick = None;
        self.review = None;
        self.request(ctx, move || {
            package(input).map(Box::new).map(Response::Review)
        })
    }
    fn find(&mut self, ctx: &Context, page: usize) {
        if self.job.is_some() {
            return;
        }
        self.pick = None;
        self.review = None;
        self.results.clear();
        self.page = page;
        let query = self.query.clone();
        self.request(ctx, move || {
            market::search(&query, page).map(Response::Found)
        })
    }
    fn check_updates(&mut self, ctx: &Context, packs: &[Pack]) {
        let sources = packs
            .iter()
            .map(|p| {
                (
                    p.manifest["id"].as_str().unwrap_or("").to_owned(),
                    p.repository.clone(),
                    p.root.clone(),
                )
            })
            .collect::<Vec<_>>();
        self.request(ctx, move || {
            let mut versions = vec![];
            for (id, source, path) in sources {
                let meta = if let Some(repo) = source {
                    market::metadata(&repo)?
                } else {
                    manifest::check(&path)?
                };
                if meta["id"] != id {
                    return Err("Изменился идентификатор пакета".into());
                }
                versions.push((id, meta["version"].as_str().unwrap_or_default().to_string()));
            }
            Ok(Response::Versions(versions))
        })
    }
    fn details(
        &mut self,
        ui: &mut Ui,
        packs: &mut Vec<Pack>,
        l: usize,
        colors: controls::Palette,
    ) -> bool {
        let mut changed = false;
        let ready = self.job.is_none();
        if let Some(review) = &mut self.review {
            let p = &mut review.pack;
            if let Err(e) = p.module_picker(ui, l) {
                self.notice = e;
            }
            let old = packs
                .iter()
                .position(|old| old.manifest["id"] == p.manifest["id"]);
            ui.strong(format!("{} · {}", p.name, p.manifest["version"]));
            description(ui, &p.manifest, l, colors);
            ui.small(format!(
                "{} {}",
                ["Запрошено", "Requested"][l],
                p.manifest["permissions"]
            ));
            if let Some(repo) = &p.repository {
                ui.monospace(repo);
            }
            ui.small(["Установка без запуска. Для выполнения сценариев внутри вкладки нужно отдельное подтверждение.","Installs disabled. Running scripts inside the view requires separate confirmation."][l]);
            let label = if old.is_some() {
                ["Заменить версию", "Replace version"][l]
            } else {
                ["Установить", "Install"][l]
            };
            if action(
                ui,
                colors,
                label,
                ready && (old.is_some() || packs.len() < 32),
            ) && let Some(mut r) = self.review.take()
            {
                if let Some(dir) = r.temporary.take() {
                    r.pack.root = dir.keep();
                }
                if let Some(i) = old {
                    packs[i].revoke_api();
                    packs[i] = r.pack
                } else {
                    packs.push(r.pack)
                }
                self.path.clear();
                self.versions.clear();
                self.confirm = None;
                changed = true
            } else if ui.small_button(["Отмена", "Cancel"][l]).clicked() {
                self.review = None;
            }
        }
        if self.review.is_none() {
            self.pick = None
        }
        changed
    }
    fn tiles(&mut self, ui: &mut Ui, c: controls::Palette) {
        let mut chosen = None;
        for repository in &self.results {
            let (rect, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), 50.), Sense::click());
            let selected = self.pick.as_ref() == Some(repository);
            resp.widget_info(|| {
                WidgetInfo::selected(WidgetType::Button, true, selected, repository)
            });
            let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
            let panel = c
                .base
                .lerp_to_gamma(c.soft, if resp.hovered() { 0.95 } else { 0.52 });
            p.rect_filled(rect, 11., panel);
            if selected || resp.has_focus() {
                p.rect_stroke(rect, 11., (1.6, c.accent), StrokeKind::Inside);
            }
            let pic = Rect::from_center_size(rect.left_center() + vec2(24., 0.), Vec2::splat(31.));
            p.rect_filled(pic, 7., c.accent);
            let (owner, repo) = repository.split_once('/').unwrap_or(("", repository));
            let label = repo.strip_prefix("canvastty-plugin-").unwrap_or(repo);
            let name = self
                .review
                .as_ref()
                .filter(|r| r.pack.repository.as_ref() == Some(repository))
                .map_or(label, |r| r.pack.name.as_str());
            p.text(
                pic.center(),
                Align2::CENTER_CENTER,
                name.chars().take(1).collect::<String>().to_uppercase(),
                fonts::strong(14.),
                crate::BASE,
            );
            for (value, color, font, y) in [
                (name, c.fg, fonts::strong(13.), -9.),
                (owner, c.muted, FontId::proportional(12.), 8.),
            ] {
                let mut job = text::LayoutJob::simple_singleline(value.to_owned(), font, color);
                job.wrap = text::TextWrapping::truncate_at_width((rect.width() - 58.).max(1.));
                let galley = p.layout_job(job);
                p.galley(
                    rect.left_center() + vec2(48., y - galley.size().y / 2.),
                    galley,
                    color,
                );
            }
            if resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(repository)
                .clicked()
                && self.job.is_none()
            {
                chosen = Some(repository.clone());
            }
        }
        if let Some(name) = chosen {
            self.inspect(ui.ctx(), name.clone());
            self.pick = Some(name);
        }
    }
    fn detail_panel(
        &mut self,
        ui: &mut Ui,
        packs: &mut Vec<Pack>,
        l: usize,
        c: controls::Palette,
        changed: &mut bool,
    ) {
        controls::card(ui, c, |ui| {
            if let Some(name) = &self.pick {
                ui.label(
                    RichText::new(name)
                        .font(fonts::code(11.))
                        .color(c.muted)
                        .weak(),
                );
                if self.job.is_some() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        ui.label(["Получение манифеста…", "Loading manifest…"][l]);
                        if ui.button(["Отмена", "Cancel"][l]).clicked() {
                            self.job = None;
                            self.pick = None;
                        }
                    });
                } else if self.review.is_some() {
                    *changed |= self.details(ui, packs, l, c);
                } else if !self.notice.is_empty() {
                    ui.label(&self.notice);
                }
            } else {
                ui.add_sized(
                    [ui.available_width(), 68.],
                    Label::new(
                        [
                            "Выберите плагин, чтобы посмотреть описание и разрешения.",
                            "Select a plugin to see its description and permissions.",
                        ][l],
                    )
                    .wrap(),
                );
            }
        });
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        packs: &mut Vec<Pack>,
        l: usize,
        colors: controls::Palette,
    ) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.job {
            match rx.try_recv() {
                Ok(result) => {
                    self.job = None;
                    match result {
                        Ok(Response::Found(rows)) => {
                            self.results = rows;
                            if self.results.is_empty() {
                                self.notice = ["Ничего не найдено", "No matches"][l].into()
                            }
                        }
                        Ok(Response::Versions(versions)) => {
                            self.versions = versions;
                            self.notice = ["Проверка завершена", "Check finished"][l].into()
                        }
                        Ok(Response::Review(r)) => self.review = Some(r),
                        Err(e) => self.notice = e,
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.notice = "Проверка прервана".into()
                }
                _ => (),
            }
        }
        let ready = self.job.is_none();
        let section = |ui: &mut Ui, label: &str| {
            ui.add_space(14.);
            ui.label(
                RichText::new(label)
                    .font(fonts::strong(12.5))
                    .color(colors.fg),
            );
            ui.add_space(6.);
        };
        let field_width = |ui: &Ui, label: &str| {
            let button = controls::action_width(ui, label).max(68.);
            (ui.available_width() - 24. - ui.spacing().item_spacing.x - button).max(70.)
        };
        let inspect = ["Проверить", "Inspect"][l];
        let search = ["Искать", "Search"][l];
        section(ui, ["Установить плагин", "Install plugin"][l]);
        ui.horizontal(|ui| {
            let r = ui.add_enabled(
                ready,
                TextEdit::singleline(&mut self.path)
                    .char_limit(512)
                    .font(fonts::code(12.))
                    .margin(12.)
                    .background_color(colors.soft)
                    .hint_text("https://github.com/owner/repository")
                    .desired_width(
                        (field_width(ui, inspect) - 34. - ui.spacing().item_spacing.x).max(48.),
                    ),
            );
            if r.changed() {
                self.pick = None;
                self.review = None
            }
            if ui
                .add_enabled(ready, Button::new("…").min_size(Vec2::splat(32.)))
                .on_hover_text(["Локальная папка", "Local folder"][l])
                .clicked()
                && let Some(p) = workshop::folder()
            {
                self.path = p.display().to_string();
                self.inspect(ui.ctx(), self.path.clone())
            }
            if action(ui, colors, inspect, ready && !self.path.trim().is_empty())
                || r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
            {
                self.inspect(ui.ctx(), self.path.clone())
            }
        });
        if self.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                if ui.button(["Отмена", "Cancel"][l]).clicked() {
                    self.pick = None;
                    self.job = None;
                }
            });
        }
        if !self.notice.is_empty() {
            ui.label(&self.notice);
        }
        if self.pick.is_none() && self.review.is_some() {
            controls::card(ui, colors, |ui| {
                changed |= self.details(ui, packs, l, colors)
            });
        }
        ui.add_space(12.);
        ui.separator();
        ui.add_space(15.);
        ui.horizontal_wrapped(|ui| {
            ui.strong(["Установленные плагины", "Installed plugins"][l]);
            if ui.available_rect_before_wrap().width() < 208. {
                ui.end_row();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action(
                    ui,
                    colors,
                    ["Проверить обновления", "Check for updates"][l],
                    ready,
                ) {
                    self.check_updates(ui.ctx(), packs)
                }
            });
        });
        ui.add_space(6.);
        if packs.is_empty() {
            Frame::new()
                .fill(colors.soft)
                .corner_radius(10.)
                .show(ui, |ui| {
                    ui.add_sized(
                        [ui.available_width(), 47.],
                        Label::new(
                            RichText::new(crate::settings::text("noPlugins", l))
                                .color(colors.muted)
                                .size(11.),
                        ),
                    );
                });
        }
        let mut remove = None;
        for (i, p) in packs.iter_mut().enumerate() {
            ui.push_id(i,|ui|{
                ui.horizontal_wrapped(|ui|{
                    if controls::check(ui,&mut p.enabled,&p.name,colors.accent){changed=true;if !p.enabled{p.native=None;p.session_api=false;p.decision_approval=None;p.scripts=None;p.approved_hooks.clear();p.revoke_api()}}
                    ui.label(p.manifest["version"].as_str().unwrap_or(""));
                    if ui.button(["Убрать из списка","Forget"][l]).clicked(){remove=Some(i)}
                });
                if let Some((_,v))=self.versions.iter().find(|(id,version)|p.manifest["id"]==*id&&p.manifest["version"]!=*version)
                    &&ui.button(format!("{} {v}",["Проверить версию","Inspect version"][l])).clicked(){
                    self.inspect(ui.ctx(),p.repository.clone().unwrap_or_else(||p.root.display().to_string()));
                }
                description(ui,&p.manifest,l,colors);
                match p.module_picker(ui,l){Ok(updated)=>changed|=updated,Err(e)=>self.notice=e}
                if p.enabled && let Some(key)=p.manifest["settingsContribution"].as_str()
                    && let Some(index)=p.manifest["contributions"].as_array().and_then(|a|a.iter().position(|v|v["id"]==key))
                    && ui.button(["Настройки плагина","Plugin settings"][l]).clicked(){self.selected=Some((i,index));}
                #[cfg(any(not(target_os="linux"),feature="linux-webkit"))]
                if hooks::has_rows(p){
                    ui.strong(crate::settings::text("agentHooks",l));
                    ui.weak(crate::settings::text("pluginHookSecuritySummary",l));
                    changed|=self.hooks.show(ui,p,l,colors);
                }
                #[cfg(any(not(target_os="linux"),feature="linux-webkit"))]
                if p.enabled&&p.manifest["services"].is_array(){
                    controls::card(ui,colors,|ui|{
                        ui.strong(["Службы плагина", "Plugin services"][l]);
                        for service in p.manifest["services"].as_array().into_iter().flatten(){
                            ui.label(service["title"].as_str().unwrap_or_default());
                            if let Some(engine) = service["browserEngine"]["id"].as_str() {
                                ui.weak(format!("{} · {engine}", ["Фоновые вкладки агентов","Agent background tabs"][l]));
                            }
                            if let Some(description)=service["description"].as_str(){ui.weak(description);}
                            ui.monospace(service["entry"].as_str().unwrap_or_default());
                        }
                        if p.native.is_some(){
                            p.runtime.rows(ui,l);
                            changed|=decision::approval(ui,p,i,l,colors,&mut self.confirm_decision);
                            if ui.button(["Остановить и отозвать доверие","Stop and revoke trust"][l]).clicked(){
                                p.runtime.stop();p.native=None;p.session_api=false;p.decision_approval=None;changed=true;
                            }
                        }else if let Some((_,stamp))=self.confirm_service.as_ref().filter(|(index,_)|*index==i){
                            ui.colored_label(Color32::LIGHT_RED,["Служба запускает код через Node.js с правами вашей учётной записи, включая доступ к файлам и сети. Проверяйте исходники. При повторном открытии приложения доверенная версия запустится автоматически.","Services run code through Node.js with your account’s filesystem and network access. Review the source. This trusted version starts again when you reopen the app."][l]);
                            ui.monospace(p.root.to_string_lossy());
                            let perms=p.manifest["permissions"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>();
                            ui.label(perms.join(" · "));
                            if perms.iter().any(|v|v.starts_with("sessions:")) {ui.weak(["Разрешения sessions определяют доступ службы к сеансам. Проверьте чтение экрана и управление вводом перед запуском.","Check the session permissions for screen access and input control before starting the service."][l]);}
                            if ui.add(controls::action(["Доверяю этой версии и запускаю","Trust this version and start"][l],colors.accent)).clicked(){
                                if p.checked_manifest().is_ok_and(|m|m==p.manifest)&&manifest::digest(&p.root).as_ref()==Ok(stamp) {
                                    p.decision_approval=None;p.native=Some(stamp.clone());p.session_api=true;changed=true;
                                }else{self.notice=["Файлы плагина изменились","Plugin files changed"][l].into();}
                                self.confirm_service=None;
                            }
                            if ui.button(["Отмена","Cancel"][l]).clicked(){self.confirm_service=None;}
                        }else if ui.button(["Проверить и включить службы…","Review and enable services…"][l]).clicked(){
                            match manifest::digest(&p.root){
                                Ok(value)=>self.confirm_service=Some((i,value)),
                                Err(e)=>self.notice=e,
                            }
                        }
                    });
                }
                if p.enabled&&let Some(rows)=p.manifest["contributions"].as_array()&&!rows.is_empty(){
                    ui.horizontal_wrapped(|ui|{
                        for (j,c) in rows.iter().enumerate(){if ui.button(c["title"].as_str().unwrap_or("")).clicked(){self.selected=Some((i,j));}}
                    });
                    if p.scripts.is_some(){
                        if ui.button(["Отключить сценарии","Disable scripts"][l]).clicked(){p.scripts=None;p.revoke_api();changed=true}
                        if p.api.is_some(){
                            if ui.button(["Отозвать доступ к API","Revoke API access"][l]).clicked(){p.revoke_api();changed=true}
                        }else if p.scripts.is_some() {
                            ui.label(["Разрешения для этой версии","Permissions for this version"][l]);
                            let requested=p.manifest["permissions"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|s|matches!(*s,"storage"|"sessions:read"|"launcher:open"|"browser:open"|"external:open"|"files:read"|"secrets"|"media:library"|"playlists:read"|"playlists:write"|"desktop:embed"|"hermes:hud"|"limits:read")).collect::<Vec<_>>();
                            ui.label(requested.join(" · "));
                            if requested.contains(&"desktop:embed"){ui.weak(["Плагин увидит названия окон приложений и сможет встраивать их в карточку.","The plugin can see application window titles and embed windows in its card."][l]);}
                            if requested.contains(&"media:library"){ui.weak(["Доступ только к выбранным медиатекам. Запись плейлистов ограничена папкой Playlists.","Access is limited to selected libraries. Playlists can only be written to the Playlists folder."][l]);}
                            if requested.contains(&"hermes:hud"){ui.weak(["Плагин может открывать и закрывать Hermes Desktop.","The plugin can open and close Hermes Desktop."][l]);}
                            if requested.contains(&"secrets"){ui.weak(["Доступ к отдельному хранилищу этого плагина. Не передавайте ему ключи провайдеров.","Access to this plugin’s private vault. Do not enter provider credentials here."][l]);}
                            if requested.contains(&"files:read"){ui.weak(["Файлы только из выбранных вами папок. При отзыве доступа список папок очищается.","File access is limited to folders you choose. Revoking API access clears those grants."][l]);}
                            if requested.contains(&"sessions:read"){ui.weak(["Список сеансов включает названия и статусы, без содержимого терминала.","Session lists include titles and status only."][l]);}
                            ui.weak(["Открытие окон, ссылок и лаунчеров требует отдельного подтверждения.","Opening windows, links and launchers requires separate confirmation."][l]);
                            if ui.add(controls::action(["Разрешить API этой версии","Allow API for this version"][l],colors.secondary)).clicked(){
                                if p.checked_manifest().is_ok_and(|m|m==p.manifest)&&manifest::digest(&p.root).ok()==p.scripts{
                                    p.api=p.scripts.clone();p.extended_api=true;p.credential_api=requested.contains(&"secrets");changed=true;
                                }else{self.notice=["Файлы плагина изменились","Plugin files changed"][l].into()}
                            }
                        }
                    }else if self.confirm==Some(i){
                        ui.small(["Сценарии получат доступ к содержимому собственного окна без доступа к терминалам, хранилищам приложения и сети. Сверьте источник.","Scripts can use their own view. Terminal, app storage and network access are blocked. Check the source."][l]);
                        if ui.button(["Разрешить для этой версии","Allow this version"][l]).clicked(){
                            match manifest::digest(&p.root){Ok(sum)=>{p.scripts=Some(sum);changed=true;},Err(e)=>self.notice=e}
                            self.confirm=None
                        }
                        if ui.button(["Отмена","Cancel"][l]).clicked(){self.confirm=None}
                    }else if ui.button(["Разрешить сценарии…","Allow scripts…"][l]).clicked(){self.confirm=Some(i)}
                }
                ui.separator();
            });
        }
        if let Some(i) = remove {
            packs.remove(i).revoke_api();
            self.confirm = None;
            changed = true;
        }
        ui.add_space(16.);
        ui.separator();
        section(ui, "GitHub OAuth");
        self.github.show(ui, l);
        ui.add_space(13.);
        ui.separator();
        ui.add_space(17.);
        ui.horizontal_wrapped(|ui| {
            ui.strong(["Витрина плагинов", "Plugin showcase"][l]);
            if ui.available_rect_before_wrap().width() < 208. {
                ui.end_row();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action(ui, colors, ["Открыть витрину", "Open showcase"][l], ready)
                {
                    self.query.clear();
                    self.find(ui.ctx(), 1)
                }
            });
        });
        ui.horizontal(|ui| {
            let r = ui.add_enabled(
                ready,
                TextEdit::singleline(&mut self.query)
                    .margin(12.)
                    .font(fonts::code(12.))
                    .background_color(colors.soft)
                    .hint_text(
                        [
                            "Название плагина (canvastty-plugin-…)",
                            "Plugin name (canvastty-plugin-…)",
                        ][l],
                    )
                    .desired_width(field_width(ui, search)),
            );
            if action(ui, colors, search, ready && !self.query.trim().is_empty())
                || ready
                    && !self.query.trim().is_empty()
                    && r.lost_focus()
                    && ui.input(|i| i.key_pressed(Key::Enter))
            {
                self.find(ui.ctx(), 1)
            }
        });
        if !self.results.is_empty() {
            ui.add_space(12.);
            if ui.available_width() >= 528. {
                ui.columns(2, |col| {
                    self.tiles(&mut col[0], colors);
                    self.detail_panel(&mut col[1], packs, l, colors, &mut changed);
                });
            } else {
                self.tiles(ui, colors);
                self.detail_panel(ui, packs, l, colors, &mut changed);
            }
        }
        if self.page > 1 || !self.results.is_empty() {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(self.page > 1 && ready, Button::new("‹"))
                    .clicked()
                {
                    self.find(ui.ctx(), self.page - 1)
                }
                ui.label(self.page.to_string());
                if ui
                    .add_enabled(
                        self.results.len() == market::SHOWCASE_PAGE_SIZE
                            && self.page < 100
                            && ready,
                        Button::new("›"),
                    )
                    .clicked()
                {
                    self.find(ui.ctx(), self.page + 1)
                }
            });
        }
        changed
    }
}

#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
struct Binding {
    index: usize,
    source: PathBuf,
    id: String,
    version: String,
    scripts: Option<String>,
    api: Option<String>,
}
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
impl Binding {
    fn matches(&self, w: &Workspace) -> bool {
        w.plugins.get(self.index).is_some_and(|p| {
            p.enabled
                && p.root == self.source
                && p.manifest["id"] == self.id
                && p.manifest["version"] == self.version
                && p.scripts == self.scripts
                && p.api == self.api
        })
    }
}
#[derive(Default)]
pub struct Preview {
    #[cfg(all(
        feature = "visual-tests",
        any(not(target_os = "linux"), feature = "linux-webkit")
    ))]
    loaded: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    binding: Option<Binding>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    last: Option<(Rect, f32, f32)>,
    size: Option<Vec2>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    web: Option<crate::embedded::WebView>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    bridge: Option<bridge::Bridge>,
    label: String,
}
impl Preview {
    pub fn active(&self) -> bool {
        !self.label.is_empty()
    }
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    fn open(
        &mut self,
        frame: &eframe::Frame,
        ctx: &Context,
        w: &Workspace,
        profile: &Path,
        index: usize,
        j: usize,
    ) -> Result<(), String> {
        use std::borrow::Cow;
        use wry::{WebViewBuilder, http::Response};
        let pack = &w.plugins[index];
        let trust = pack.scripts.as_deref();
        let root = &pack.root;
        let entry = pack.manifest["contributions"][j]["entry"]
            .as_str()
            .ok_or("Нет стартовой страницы")?;
        #[cfg(target_os = "linux")]
        crate::browser::init_gtk(frame)?;
        let cached = if let Some(expected) = trust {
            let (stamp, files) = manifest::snapshot(root)?;
            if stamp != expected {
                return Err("Файлы изменились. Подтвердите новую версию.".into());
            }
            Some(files)
        } else {
            None
        };
        let permitted_files = manifest::modules::assets(&pack.manifest, &pack.selected_modules);
        let active = cached.is_some();
        let root = root.to_path_buf();
        let origin = if cfg!(windows) {
            "http://ctplugin.localhost/"
        } else {
            "ctplugin://localhost/"
        };
        let location = format!("{origin}{entry}");
        let builder = WebViewBuilder::new()
            .with_visible(false)
            .with_incognito(true);
        let mut bridge = None;
        let builder = if active {
            let (host, tx) = bridge::Bridge::new(index, j, pack, profile);
            let script = host.init(pack, j, &w.prefs);
            let wake = ctx.clone();
            bridge = Some(host);
            builder
                .with_initialization_script(&script)
                .with_ipc_handler(move |input| {
                    let data = input.into_body();
                    if (data.len() <= 528000
                        || (data.len() <= 4 * 1024 * 1024 + 4096
                            && data
                                .get(..128)
                                .is_some_and(|head| head.contains("\"playlists.write\""))))
                        && tx.try_send(data).is_ok()
                    {
                        wake.request_repaint();
                    }
                })
        } else {
            builder.with_javascript_disabled()
        };
        let files = (active
            && pack.api == pack.scripts
            && pack.manifest["permissions"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == "files:read")))
        .then(|| pack.roots.clone());
        let libraries = (active
            && pack.api == pack.scripts
            && pack.extended_api
            && services::permission(pack, "media:library"))
        .then(|| pack.libraries.clone());
        let alpha = active && pack.manifest["contributions"][j]["kind"] == "canvas-app";
        #[cfg(feature = "visual-tests")]
        let builder = {
            self.loaded = Default::default();
            let signal = self.loaded.clone();
            let wake = ctx.clone();
            builder.with_on_page_load_handler(move |phase, _| {
                signal.store(
                    matches!(phase, wry::PageLoadEvent::Finished),
                    std::sync::atomic::Ordering::Release,
                );
                wake.request_repaint();
            })
        };
        let web=builder.with_transparent(alpha).with_custom_protocol("ctplugin".into(),move|_,request|{
                if request.uri().path().starts_with("/__media/"){
                    return libraries.as_ref().and_then(|grants|grants.serve_media(request)).unwrap_or_else(||Response::builder().status(404).body(Cow::Borrowed(&[][..])).unwrap());
                }
                if request.uri().path().starts_with("/__files/"){
                    return files.as_ref().and_then(|grants|grants.serve(request)).unwrap_or_else(||Response::builder().status(404).body(Cow::Borrowed(&[][..])).unwrap());
                }
                let relative=request.uri().path().strip_prefix('/').unwrap_or("");
                let mime=match relative.rsplit('.').next(){
                    Some("html")=>"text/html; charset=utf-8",Some("css")=>"text/css; charset=utf-8",
                    Some("js"|"mjs") if active=>"text/javascript; charset=utf-8",Some("json")=>"application/json",Some("png")=>"image/png",Some("webp")=>"image/webp",Some("jpeg"|"jpg")=>"image/jpeg",
                    Some("gif")=>"image/gif",Some("woff2")=>"font/woff2",_=>""
                };
                let data=||if permitted_files.as_ref().is_some_and(|allowed|!allowed.contains(relative)){None}else if let Some(files)=&cached{files.get(relative).cloned()}else{manifest::resource(&root,relative).ok()};
                if !mime.is_empty()&&request.method()=="GET"&&let Some(data)=data(){
                    return Response::builder().header("Content-Type",mime).header("X-Content-Type-Options","nosniff").header("Content-Security-Policy","default-src 'none'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; connect-src 'none'; object-src 'none'; img-src 'self' data:; media-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'").body(Cow::Owned(data)).unwrap()
                }
                Response::builder().status(404).body(Cow::Owned(vec![])).unwrap()
            }).with_navigation_handler(move|target|target.starts_with(origin)&&!target.starts_with(&format!("{origin}__files/"))&&!target.starts_with(&format!("{origin}__media/")))
            .with_permission_handler(|_|wry::PermissionResponse::Deny)
            .with_new_window_req_handler(|_,_|wry::NewWindowResponse::Deny)
            .with_download_started_handler(|_,_|false)
            .with_url(location);
        self.web = Some(crate::embedded::build(web, frame)?);
        self.bridge = bridge;
        Ok(())
    }
    #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
    fn open(
        &mut self,
        _: &eframe::Frame,
        _: &Context,
        _: &Workspace,
        _: &Path,
        _: usize,
        _: usize,
    ) -> Result<(), String> {
        Err("Требуется сборка с WebKitGTK".into())
    }
    fn start(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        w: &Workspace,
        path: &Path,
        index: usize,
        j: usize,
    ) -> Result<(), String> {
        let p = w.plugins.get(index).ok_or("Нет плагина")?;
        if !p.enabled || p.checked_manifest()? != p.manifest {
            return Err("Плагин изменён или выключен".into());
        }
        let row = &p.manifest["contributions"][j];
        self.size = canvas::size(&row["defaultSize"]);
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        {
            self.binding = Some(Binding {
                index,
                source: p.root.clone(),
                id: p.manifest["id"].as_str().unwrap_or_default().into(),
                version: p.manifest["version"].as_str().unwrap_or_default().into(),
                scripts: p.scripts.clone(),
                api: p.api.clone(),
            });
        }
        self.open(frame, ctx, w, path, index, j)?;
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        {
            self.last = None;
        }
        self.label = format!("{} · {}", p.name, row["title"].as_str().unwrap_or(""));
        Ok(())
    }
}

#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
impl Preview {
    fn prompting(&self) -> bool {
        self.bridge.as_ref().is_some_and(|b| b.prompt.is_some())
    }
    fn display(&mut self, ctx: &Context, area: Option<(Rect, f32)>) {
        let Some(web) = &self.web else { return };
        let scale = ctx.pixels_per_point();
        let target = area
            .filter(|(r, _)| r.is_positive())
            .map(|(r, z)| (r, z, scale));
        if self.last != target {
            if let Some((r, z, _)) = target {
                if self.last.is_none_or(|(_, old, _)| z != old) {
                    let _ = web.zoom(f64::from(z));
                }
                let _ = web.set_bounds(wry::Rect {
                    position: wry::dpi::PhysicalPosition::new(
                        (r.left() * scale).round() as i32,
                        (r.top() * scale).round() as i32,
                    )
                    .into(),
                    size: wry::dpi::PhysicalSize::new(
                        (r.width() * scale).round().max(1.) as u32,
                        (r.height() * scale).round().max(1.) as u32,
                    )
                    .into(),
                });
            }
            if self.last.is_some() == target.is_some() || web.set_visible(target.is_some()).is_ok()
            {
                self.last = target;
            }
        }
        #[cfg(target_os = "linux")]
        {
            if let Some((rect, _, _)) = target {
                web.paint(ctx, rect);
            }
            crate::browser::pump_gtk(ctx);
        }
    }
}
impl Canvas {
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    fn plugin_action(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        index: usize,
        action: bridge::Action,
        source: Option<u64>,
    ) {
        match action {
            bridge::Action::Contribution(j) => {
                if let Err(e) = self.open_plugin(ctx, frame, index, j, source) {
                    self.error = e
                }
            }
            bridge::Action::Saved => self.changed(ctx),
            bridge::Action::Paste {
                token,
                card,
                started,
                ..
            } => {
                let path = self
                    .w
                    .plugins
                    .get(index)
                    .and_then(|p| p.roots.drag_path(&token).ok());
                if let Some(path) = path
                    && let Err(e) = self.paste_paths(card, started, &[path])
                {
                    self.error = e;
                }
            }
            bridge::Action::ChooseLibrary
            | bridge::Action::ChooseFolder
            | bridge::Action::Reveal(..) => {}
            bridge::Action::Launch(kind) => self.choose(kind),
            bridge::Action::External(url) => ctx.open_url(OpenUrl::new_tab(url)),
            bridge::Action::Browser(url) => {
                if let Some(id) = self.w.add(BROWSER, ctx)
                    && let Some(c) = self.w.cards.iter_mut().find(|c| c.id == id)
                {
                    c.browser.navigate(url);
                    self.jump = Some(id);
                    self.changed(ctx)
                }
            }
        }
    }
    pub(crate) fn close_plugins(&mut self) {
        // Restore other applications' windows while our native parent is still alive.
        self.plugin_views = Default::default();
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if self.w.prefs["sessionRestoreMode"] == "off" {
            for pack in &self.w.plugins {
                pack.runtime.release_closed(&self.w, true);
            }
        }
    }
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub(crate) fn remove_environment_on_close(&self, id: u64) {
        for pack in &self.w.plugins {
            pack.runtime.remove_on_close(id);
        }
    }
    pub fn plugins(&mut self, ctx: &Context, frame: &eframe::Frame) {
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        {
            for index in 0..self.w.plugins.len() {
                let p = &self.w.plugins[index];
                if let Err(e) = p.runtime.tick(ctx, p, &self.path, &self.w, &self.limits) {
                    self.error = e;
                    p.runtime.stop();
                    self.w.plugins[index].native = None;
                    self.w.plugins[index].decision_approval = None;
                    self.changed(ctx);
                    self.w.plugins[index].session_api = false;
                } else if services::sessions::drain(&mut self.w, index, ctx) {
                    self.changed(ctx);
                }
                self.w.plugins[index].runtime.release_closed(&self.w, false);
                services::cards::poll(ctx, &self.w.plugins[index], &self.w, self.origin);
            }
            if self
                .preview
                .binding
                .as_ref()
                .is_some_and(|b| !b.matches(&self.w))
            {
                self.preview = Default::default();
            }
            self.embedded_plugins(ctx, frame);
        }
        if let Some((i, j)) = self.panel.plugins.selected.take() {
            self.panel.open = false;
            if let Err(e) = self.open_plugin(ctx, frame, i, j, None) {
                self.error = e
            }
        }
        if !self.preview.active() {
            return;
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        let blocked = self.quitting
            || self.panel.open
            || self.control.prompting()
            || self.duo.open
            || self.companion.open
            || self.openani.prompting()
            || self.plugin_views.prompting();
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(host) = self.preview.bridge.as_mut()
            && let Some(web) = &self.preview.web
            && let Some(action) = host.poll(ctx, &self.w, web, &self.limits, blocked)
        {
            let index = host.index;
            self.preview = Default::default();
            self.plugin_action(ctx, frame, index, action, None);
            return;
        }
        let mut open = true;
        let available = (ctx.screen_rect().size() - vec2(36., 90.)).max(vec2(185., 120.));
        Window::new(self.preview.label.clone())
            .open(&mut open)
            .collapsible(false)
            .default_size(self.preview.size.unwrap_or(vec2(670., 450.)).min(available))
            .max_size(available)
            .show(ctx, |ui| {
                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                {
                    let rect = ui.available_rect_before_wrap().intersect(ctx.screen_rect());
                    self.preview.display(
                        ctx,
                        (!blocked && !self.preview.prompting()).then_some((rect, 1.)),
                    );
                }
                ui.allocate_space(ui.available_size());
            });
        if !open || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.preview = Default::default();
        }
    }
}

#[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
pub fn policy_needed(packs: &[Pack], kind: usize) -> bool {
    let provider = APPS[kind].to_ascii_lowercase();
    packs
        .iter()
        .filter(|p| p.enabled && p.native.is_some())
        .any(|p| {
            p.manifest["services"].as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    row.get("launch").is_some_and(|v| {
                        manifest::launch::Launch::read(v)
                            .is_ok_and(|spec| spec.policy && spec.applies(&provider))
                    })
                })
            })
        })
}

#[cfg(all(test, any(not(target_os = "linux"), feature = "linux-webkit")))]
fn example(name: &str, digest: &str) -> Pack {
    let base = std::env::var_os("CANVASTTY_TEST_PLUGINS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap())
                .parent()
                .unwrap()
                .join("examples/plugins")
        });
    let root = base.join(name);
    assert_eq!(crate::manifest::digest(&root).unwrap(), digest);
    let mut p = package(root.to_str().unwrap().to_owned()).unwrap().pack;
    p.enabled = true;
    p.native = Some(digest.to_owned());
    p
}

fn decision_service<'a>(p: &'a Pack, provider: &str) -> Option<&'a Value> {
    if !p.enabled
        || p.native.is_none()
        || !p.manifest["permissions"]
            .as_array()?
            .iter()
            .any(|v| v == "decision:provide")
    {
        return None;
    }
    p.manifest["services"].as_array()?.iter().find(|row| {
        row.get("decide").is_some_and(|rule| {
            rule["appliesTo"]
                .as_array()
                .is_none_or(|apps| apps.iter().any(|a| a == provider))
        })
    })
}

pub fn decision_budget(packs: &[Pack], kind: usize) -> Option<u64> {
    if !matches!(kind, 1 | 2 | 3 | 7) || packs.is_empty() {
        return None;
    }
    let provider = APPS[kind].to_ascii_lowercase();
    packs
        .iter()
        .filter_map(|p| decision_service(p, &provider))
        .take(8)
        .map(|row| {
            row["decide"]["timeoutMs"]
                .as_u64()
                .unwrap_or(3000)
                .clamp(3000, 60_000)
        })
        .max()
}
