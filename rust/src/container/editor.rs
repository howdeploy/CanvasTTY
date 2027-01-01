use super::{
    runtime::{self, Inventory, Job},
    *,
};
use crate::{
    Canvas,
    controls::{self, Palette},
    fonts,
    overlays::Shade,
    skin,
};
use eframe::egui::*;
use serde_json::Value;

#[derive(Default)]
pub struct Editor {
    draft: Option<Target>,
    editing: Option<usize>,
    inventory: Option<Inventory>,
    lookup: Option<Job<Inventory>>,
    error: String,
    shade: Shade,
}
#[derive(Clone, Copy, PartialEq)]
enum Field {
    Engine,
    Runtime,
    Gateway,
    Workspace,
    Name,
    Agent,
    Id,
    Cwd,
    Workdir,
    Home,
    Pi,
    Model,
    Startup,
}

fn button(ui: &mut Ui, label: &str, colors: Palette, primary: bool) -> Response {
    let (background, text) = if primary {
        (colors.accent, crate::BASE)
    } else {
        (colors.soft, colors.fg)
    };
    ui.add(
        Button::new(RichText::new(label).font(fonts::strong(13.)).color(text))
            .wrap()
            .fill(background)
            .corner_radius(8.)
            .min_size(vec2(0., 33.)),
    )
}
fn choice(
    ui: &mut Ui,
    text: &mut String,
    items: &[String],
    states: Option<&[(String, String)]>,
    l: usize,
) -> bool {
    let label = if text.is_empty() {
        ["Выбрать…", "Select…"][l]
    } else {
        text.as_str()
    };
    let mut changed = false;
    ComboBox::from_id_salt("options")
        .width(ui.available_width())
        .selected_text(label)
        .show_ui(ui, |ui| {
            for (n, item) in items.iter().enumerate() {
                let status = states
                    .and_then(|rows| rows.get(n))
                    .map(|v| v.1.as_str())
                    .unwrap_or("");
                let label = if status.is_empty() {
                    item.to_owned()
                } else {
                    format!("{item} · {status}")
                };
                if ui.selectable_label(*text == *item, label).clicked() && *text != *item {
                    text.clone_from(item);
                    changed = true;
                }
            }
        });
    changed
}
fn field(
    ui: &mut Ui,
    which: Field,
    draft: &mut Target,
    inventory: Option<&Inventory>,
    editing: bool,
    l: usize,
) -> bool {
    use Field::*;
    let openshell = draft.engine == "openshell";
    let label = match which {
        Engine => ["Среда", "Environment"][l],
        Runtime => [
            "Отдельный каталог runtime, если есть",
            "Dedicated runtime folder, if used",
        ][l],
        Gateway => "Gateway",
        Workspace => "Workspace",
        Name if openshell => "Sandbox",
        Name => ["Контейнер", "Container"][l],
        Agent => ["Агент", "Agent"][l],
        Id => [
            "ID для запуска · a–z, 0–9, дефис, до 32 знаков",
            "Launch id · a–z, 0–9, hyphen, up to 32 chars",
        ][l],
        Cwd => ["Папка проекта на хосте", "Host project folder"][l],
        Workdir => ["Папка проекта в контейнере", "Container project folder"][l],
        Home => [
            "HOME в контейнере с .bashrc, если нужен",
            "Container HOME with .bashrc, if needed",
        ][l],
        Pi => "Pi · --provider",
        Model => "--model",
        Startup => [
            "Запуск сервисов, если шлюз недоступен",
            "Start services if the gateway is down",
        ][l],
    };
    ui.label(RichText::new(label).font(fonts::strong(12.)));
    if which == Engine {
        let old = openshell;
        ComboBox::from_id_salt("engine")
            .width(ui.available_width())
            .selected_text(if openshell { "OpenShell" } else { "Podman" })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut draft.engine, "openshell".to_owned(), "OpenShell");
                ui.selectable_value(&mut draft.engine, "podman".to_owned(), "Podman");
            });
        return old != (draft.engine == "openshell");
    }
    if which == Agent {
        let old = draft.kind;
        let name = |id: usize| crate::launcher::label(id, l);
        ComboBox::from_id_salt("provider")
            .width(ui.available_width())
            .selected_text(name(draft.kind))
            .show_ui(ui, |ui| {
                for k in std::iter::once(0).chain(agents::KINDS) {
                    ui.selectable_value(&mut draft.kind, k, name(k));
                }
            });
        return old != draft.kind;
    }
    let value = match which {
        Runtime => &mut draft.runtime_dir,
        Gateway => &mut draft.gateway,
        Workspace => &mut draft.workspace,
        Name => &mut draft.name,
        Id => &mut draft.id,
        Cwd => &mut draft.cwd,
        Workdir => &mut draft.workdir,
        Home => &mut draft.agent_home,
        Pi => &mut draft.pi_provider,
        Model => &mut draft.model,
        Startup => &mut draft.startup,
        _ => unreachable!(),
    };
    if let Some(data) = inventory {
        match which {
            Gateway if !data.gateways.is_empty() => {
                return choice(ui, value, &data.gateways, None, l);
            }
            Workspace if !data.workspaces.is_empty() => {
                return choice(ui, value, &data.workspaces, None, l);
            }
            Name if !data.containers.is_empty() => {
                let labels = data
                    .containers
                    .iter()
                    .map(|row| row.0.clone())
                    .collect::<Vec<_>>();
                return choice(ui, value, &labels, Some(&data.containers), l);
            }
            _ => {}
        }
    }
    let hint = match which {
        Runtime => "/…/runtime",
        Id => "my-project",
        Home => "/sandbox/agent_home",
        Model | Pi => "default",
        Startup => [
            "Путь к доверенной программе или пусто",
            "Trusted executable path or blank",
        ][l],
        _ => "",
    };
    let folder = matches!(which, Runtime | Cwd);
    ui.horizontal(|ui| {
        let width = ui.available_width() - if folder { 35. } else { 0. };
        let input = TextEdit::singleline(value)
            .hint_text(hint)
            .font(FontId::proportional(13.))
            .desired_width((width - 14.).max(30.))
            .margin(vec2(6., 6.))
            .char_limit(4096);
        let mut changed = ui.add_enabled(!(which == Id && editing), input).changed();
        if folder
            && ui.add(skin::glyph_button("folder", label, 26.)).clicked()
            && let Some(path) = crate::workshop::folder()
        {
            *value = path.to_string_lossy().into_owned();
            changed = true;
        }
        changed
    })
    .inner
}
impl Editor {
    #[cfg(feature = "visual-tests")]
    pub fn test_podman(&mut self) {
        self.draft = Some(Target {
            engine: "podman".into(),
            name: "demo".into(),
            kind: 1,
            id: "demo-codex".into(),
            ..Default::default()
        });
    }
    #[cfg(any(test, feature = "visual-tests"))]
    pub(crate) fn test_profile(&mut self) {
        self.draft = Some(Target {
            workdir: "/sandbox".into(),
            ..Default::default()
        });
        self.error = "Не найден клиент openshell.".into();
    }
    fn discover(&mut self, ctx: &Context, target: Option<&Target>) {
        self.inventory = None;
        self.lookup = target
            .cloned()
            .map(|v| Job::spawn(ctx, move |stop| runtime::inventory(&v, stop)));
    }
    fn edit(&mut self, ctx: &Context, t: Target, index: Option<usize>, lookup: bool) {
        self.error.clear();
        self.discover(ctx, lookup.then_some(&t));
        self.draft = Some(t);
        self.editing = index;
    }
    fn cancel(&mut self) {
        self.draft = None;
        self.editing = None;
        self.lookup = None;
        self.inventory = None;
        self.error.clear();
    }
    fn persist(
        &mut self,
        items: &mut Vec<Target>,
        t: &Target,
        prefs: &mut Value,
        l: usize,
    ) -> Option<usize> {
        if !t.valid()
            || t.id.is_empty()
            || !t.instance.is_empty()
            || self.editing.is_none() && items.len() >= 64
            || items
                .iter()
                .enumerate()
                .any(|(i, other)| Some(i) != self.editing && other.id == t.id)
        {
            self.error = [
                "Проверь уникальность ID, имена и абсолютные пути в профиле.",
                "Check the unique id, names and absolute paths in this profile.",
            ][l]
                .into();
            return None;
        }
        if let Some(i) = self.editing {
            *items.get_mut(i)? = t.clone();
            self.cancel();
            return Some(i);
        } else if t.kind != 0 {
            crate::agents::choose_provider(prefs, &APPS[t.kind].to_ascii_lowercase(), true);
        }
        items.push(t.clone());
        self.cancel();
        Some(items.len() - 1)
    }
    fn prepare_list(&mut self, ui: &mut Ui, t: &mut Target, l: usize) {
        if let Some(result) = self.lookup.as_ref().and_then(Job::take) {
            self.lookup = None;
            match result {
                Ok(inv) => {
                    if t.gateway.is_empty() {
                        t.gateway.clone_from(&inv.gateway)
                    }
                    if t.workspace.is_empty() {
                        t.workspace.clone_from(&inv.workspace)
                    }
                    self.inventory = Some(inv);
                }
                Err(e) if e.starts_with("Missing ") => {
                    self.error = if l == 0 {
                        format!("Не найден клиент {}.", t.engine)
                    } else {
                        e
                    }
                }
                Err(_) => {
                    self.error = [
                        "Список недоступен. Проверьте подключение или введите имена вручную.",
                        "Check the connection or enter the names manually.",
                    ][l]
                        .into()
                }
            }
        }
        ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::from_white_alpha(9);
        ui.visuals_mut().extreme_bg_color = Color32::from_black_alpha(24);
        ui.visuals_mut().widgets.inactive.bg_stroke =
            Stroke::new(1_f32, Color32::from_white_alpha(47));
        ui.spacing_mut().interact_size.y = 29.;
    }
    fn fields(&mut self, ui: &mut Ui, t: &mut Target, fields: &[Field], l: usize) {
        use Field::*;
        let columns = if ui.available_width() > 730. {
            3
        } else if ui.available_width() > 465. {
            2
        } else {
            1
        };
        for row in fields.chunks(columns) {
            ui.columns(row.len(), |cols| {
                for (col, which) in cols.iter_mut().zip(row.iter().copied()) {
                    let old_id = t.suggested_id();
                    if !col
                        .push_id(which as u8, |ui| {
                            field(
                                ui,
                                which,
                                t,
                                self.inventory.as_ref(),
                                self.editing.is_some(),
                                l,
                            )
                        })
                        .inner
                    {
                        continue;
                    }
                    self.error.clear();
                    if which != Id {
                        t.allow_agents = false
                    }
                    match which {
                        Engine => {
                            t.workdir = if t.engine == "openshell" {
                                "/sandbox"
                            } else {
                                "/"
                            }
                            .into();
                            t.agent_home.clear();
                        }
                        Agent => {
                            t.pi_provider.clear();
                            t.model.clear();
                        }
                        _ => {}
                    }
                    if matches!(which, Engine | Runtime) {
                        t.gateway.clear()
                    }
                    if matches!(which, Engine | Runtime | Gateway) {
                        t.workspace.clear();
                        t.startup.clear()
                    }
                    if matches!(which, Engine | Runtime | Gateway | Workspace) {
                        t.name.clear();
                        let lookup =
                            which == Engine || self.inventory.is_some() && which != Runtime;
                        self.discover(col.ctx(), lookup.then_some(t));
                    }
                    if which != Id && self.editing.is_none() && (t.id.is_empty() || t.id == old_id)
                    {
                        t.id = t.suggested_id();
                    }
                }
            });
            ui.add_space(4.);
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        items: &mut Vec<Target>,
        prefs: &mut Value,
        directory: &str,
        launcher: bool,
    ) -> (bool, Option<(usize, bool)>) {
        use Field::*;
        let colors = controls::palette(prefs);
        let l = usize::from(prefs["locale"] == "en");
        ui.visuals_mut().override_text_color = Some(colors.fg);
        ui.spacing_mut().button_padding = vec2(12., 7.);
        ui.spacing_mut().item_spacing = vec2(8., 6.);
        let mut action = None;
        let mut changed = false;
        if let Some(mut t) = self.draft.take() {
            Frame::new().fill(colors.soft).corner_radius(10.).inner_margin(11).show(ui,|ui|{
                self.prepare_list(ui,&mut t,l);
                if t.engine=="openshell"{self.fields(ui,&mut t,&[Engine,Runtime,Gateway,Workspace],l);}else{self.fields(ui,&mut t,&[Engine,Runtime],l);}
                ui.horizontal_wrapped(|ui|{
                    if ui.add_enabled(self.lookup.is_none(),Button::new(["Обновить список","Refresh list"][l])).clicked(){
                        self.error.clear();self.discover(ui.ctx(),Some(&t))
                    }
                    if (self.lookup.is_some()||self.inventory.is_some()||!self.error.is_empty())&&ui.button(["Ввести вручную","Enter manually"][l]).clicked(){
                        self.error.clear();self.discover(ui.ctx(),None)
                    }
                    if self.lookup.is_some(){ui.spinner();ui.label(["Ищу контейнеры…","Looking for containers…"][l]);}
                    else if let Some(inv)=&self.inventory{
                        if t.engine=="openshell"&&inv.gateway.is_empty(){ui.label(["Выберите или укажите шлюз.","Choose or enter a gateway."][l]);}
                        else if t.engine=="openshell"&&inv.workspace.is_empty(){ui.label(["Выберите рабочее пространство.","Choose a workspace."][l]);}
                        else if inv.containers.is_empty(){ui.label(["Контейнеров не найдено.","No containers found."][l]);}
                    }
                });
                let mut inputs=vec![Name,Agent,Id,Cwd,Workdir,Home];
                if t.kind==8 {inputs.push(Pi)}
                if agents::supports_model(t.kind){inputs.push(Model)}
                if t.engine=="openshell"{inputs.push(Startup)}
                self.fields(ui,&mut t,&inputs,l);
                if !t.startup.is_empty(){ui.label(["Программа будет выполняться на хосте при запуске и восстановлении без дополнительного запроса.","This program can run on the host at launch and restore without another prompt."][l]);}
                if t.kind!=0{
                    crate::controls::check(ui,&mut t.allow_agents,["Разрешить агентам запускать этот профиль","Allow agents to launch this target"][l],colors.accent);
                }
                if self.editing.is_some(){ui.label(["Удаление или смена среды остановит восстановление связанных карточек. Данные контейнера сохранятся.","Removing or changing this target prevents its cards from restoring. Container data is kept."][l]);}
                let mut done=false;
                ui.horizontal_wrapped(|ui|{
                    if let Some(i)=self.editing && i<items.len() && button(ui,["Удалить","Remove"][l],colors,false).clicked(){
                        items.remove(i);changed=true;done=true;self.cancel()
                    }
                    if button(ui,["Отмена","Cancel"][l],colors,false).clicked(){done=true;self.cancel()}
                    ui.add_enabled_ui(self.lookup.is_none(),|ui|{
                        ui.horizontal_wrapped(|ui|{
                            let save=button(ui,["Сохранить","Save"][l],colors,true).clicked();
                            let launch=launcher&&button(ui,["Сохранить и запустить","Save and launch"][l],colors,true).clicked();
                            if (save||launch)&&let Some(i)=self.persist(items,&t,prefs,l){
                                changed=true;done=true;
                                if launch {action=Some((i,false))}
                            }
                        });
                    });
                });
                if !done {self.draft=Some(t);}
            });
        } else {
            for (i, item) in items.iter().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let label = format!(
                            "{}{}\n{} · {} · {}",
                            if launcher {
                                ["Запустить · ", "Launch · "][l]
                            } else {
                                ""
                            },
                            item.label(),
                            item.engine,
                            item.name,
                            crate::launcher::label(item.kind, l)
                        );
                        let launch = button(ui, &label, colors, launcher)
                            .on_hover_text(&item.workdir)
                            .clicked();
                        if launcher && launch {
                            action = Some((i, false))
                        }
                        if launcher
                            && !matches!(item.kind, 0 | 14)
                            && button(ui, ["Продолжить", "Continue"][l], colors, false).clicked()
                        {
                            action = Some((i, true))
                        }
                        if (!launcher && launch)
                            || launcher
                                && ui
                                    .add(skin::glyph_button("pencil", ["Изменить", "Edit"][l], 26.))
                                    .clicked()
                        {
                            let mut old = item.clone();
                            if old.id.is_empty() {
                                old.id = old.suggested_id();
                                if old.cwd.is_empty() {
                                    old.cwd = directory.into();
                                }
                            }
                            self.edit(ui.ctx(), old, Some(i), true)
                        }
                    })
                });
            }
            ui.horizontal_wrapped(|ui| {
                if button(ui, ["+ Профиль", "+ Profile"][l], colors, false).clicked() {
                    let mut t = Target {
                        cwd: directory.to_string(),
                        ..Default::default()
                    };
                    if let Some(last) = items.last() {
                        t.engine.clone_from(&last.engine);
                        t.gateway.clone_from(&last.gateway);
                        t.workspace.clone_from(&last.workspace);
                        t.runtime_dir.clone_from(&last.runtime_dir)
                    }
                    if t.engine == "openshell" {
                        t.workdir = "/sandbox".into();
                    }
                    self.edit(ui.ctx(), t, None, true)
                }
                if button(ui, ["Вставить JSON", "Paste JSON"][l], colors, false).clicked() {
                    match arboard::Clipboard::new()
                        .ok()
                        .and_then(|mut c| c.get_text().ok())
                        .and_then(|s| Target::parse_clipboard(&s))
                    {
                        Some(t) => self.edit(ui.ctx(), t, None, false),
                        None => {
                            self.error = [
                                "В буфере нет профиля OpenShell или Podman в формате JSON.",
                                "Copy an OpenShell or Podman profile as JSON first.",
                            ][l]
                                .into()
                        }
                    }
                }
            });
        }
        if !self.error.is_empty() {
            ui.colored_label(Color32::LIGHT_RED, &self.error);
        }
        (changed, action)
    }
}
impl Canvas {
    pub fn containers(&mut self, ctx: &Context) {
        if !self.panel.containers {
            return;
        }
        let l = usize::from(self.w.prefs["locale"] == "en");
        let colors = controls::palette(&self.w.prefs);
        if !self.target.shade.dialog(ctx, "container") {
            return;
        }
        let opacity = self.target.shade.opacity;
        let screen = ctx.screen_rect();
        let mut action = None;
        let mut changed = false;
        let dialog=Modal::new("container".into()).area(Modal::default_area("container".into()).fade_in(false).anchor(Align2::CENTER_CENTER,vec2(0.,16.)))
            .backdrop_color(Color32::TRANSPARENT).frame(Frame::new().fill(colors.base.gamma_multiply(opacity)).corner_radius(27.).inner_margin(24))
            .show(ctx,|ui|{
                ui.multiply_opacity(opacity);
                ui.set_width((screen.width()-88.).clamp(224.,804.));
                ui.set_max_height((screen.height()-116.).max(210.));
                ui.visuals_mut().override_text_color=Some(colors.fg);
                ui.horizontal(|ui|{
                    ui.label(RichText::new("OpenShell · Podman").font(fonts::strong(25.)));
                    ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                        if ui.add(skin::glyph_button("close",["Закрыть","Close"][l],34.)).clicked(){self.panel.containers=false}
                    });
                });
                ui.add_space(18.);
                ui.separator();
                ui.add_space(5.);
                ui.label(RichText::new(["Выберите профиль или свяжите контейнер с агентом. Если контейнер остановлен, CanvasTTY сначала запустит его.","Choose a profile or pair a container with an agent. Launching a profile starts the container if it is stopped."][l]).size(13.).color(colors.muted));
                ui.add_space(16.);
                ScrollArea::vertical().id_salt("profiles").max_height((screen.height()-216.).max(132.)).show(ui,|ui|{
                    (changed,action)=self.target.show(ui,&mut self.w.targets,&mut self.w.prefs,&self.w.directory,true);
                });
            });
        if let Some((i, resume)) = action {
            let t = self.w.targets[i].clone();
            let dir = if t.cwd.is_empty() {
                self.w.directory.clone()
            } else {
                t.cwd.clone()
            };
            if !Path::new(&dir).is_dir() {
                self.target.error =
                    ["Папка проекта недоступна", "Project folder unavailable"][l].into();
            } else if resume {
                self.choose(t.kind);
                self.launch_form.environment = Some(i);
                self.launch_form.dir = Some(dir);
                self.launch_form.resume = true;
                self.panel.containers = false;
            } else {
                let old = std::mem::replace(&mut self.w.directory, dir);
                self.jump = self.w.add_target(t.kind, ctx, Some(t), Default::default());
                self.w.directory = old;
                if self.jump.is_some() {
                    self.panel.containers = false;
                    changed = true;
                } else {
                    self.target.error = [
                        "Проверьте профиль и папку проекта",
                        "Check the profile and project folder",
                    ][l]
                        .into();
                }
            }
        }
        if dialog.should_close() {
            self.panel.containers = false;
        }
        if !self.panel.containers {
            self.target = Editor::default();
        }
        if changed {
            self.changed(ctx)
        }
    }
}
