use crate::workspace::APPS;
use eframe::egui::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::LazyLock;

pub const KINDS: [usize; 13] = [1, 2, 7, 4, 3, 5, 6, 11, 8, 12, 13, 14, 15];

static MODES: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../assets/launch-profiles.json")).unwrap());
// These CLIs have no native Auto mode. Only a local, OS-isolated launch can offer it.
pub(crate) fn contained_auto(kind: usize) -> bool {
    matches!(kind, 5 | 8 | 11 | 12 | 13)
}
pub fn profiles(kind: usize) -> impl Iterator<Item = &'static str> {
    available_profiles(kind, false)
}
pub(crate) fn available_profiles(
    kind: usize,
    isolated: bool,
) -> impl Iterator<Item = &'static str> {
    let name = APPS[kind].to_lowercase();
    [
        "auto",
        "normal",
        "ask",
        "askCached",
        "acceptEdits",
        "dontAsk",
        "autonomous",
        "plan",
        "readOnly",
        "yolo",
    ]
    .into_iter()
    .filter(move |key| supported(kind, &name, key, isolated))
}
fn supported(kind: usize, name: &str, key: &str, isolated: bool) -> bool {
    MODES[name][key].is_array() || key == "auto" && isolated && contained_auto(kind)
}
pub fn command(name: &str) -> &str {
    match name {
        "cursor" => "cursor-agent",
        "minimax" => "mcode",
        "antigravity" => "agy",
        _ => name,
    }
}
pub(crate) fn efforts(kind: usize) -> &'static [&'static str] {
    match kind {
        1 => &["minimal", "low", "medium", "high", "xhigh"],
        2 => &["low", "medium", "high", "xhigh", "max"],
        6 => &["low", "medium", "high", "xhigh"],
        _ => &[],
    }
}
fn rank(profile: &str) -> Option<u8> {
    Some(match profile {
        "plan" | "readOnly" => 0,
        "normal" | "ask" | "askCached" => 1,
        "acceptEdits" | "dontAsk" => 2,
        "auto" | "autonomous" => 3,
        _ => return None,
    })
}
pub(crate) fn child_profiles(kind: usize, parent: &str) -> impl Iterator<Item = &'static str> {
    let ceiling = if parent == "yolo" {
        "auto"
    } else if parent.is_empty() {
        "normal"
    } else {
        parent
    };
    [
        ceiling,
        "auto",
        "acceptEdits",
        "normal",
        "ask",
        "askCached",
        "dontAsk",
        "autonomous",
        "plan",
        "readOnly",
    ]
    .into_iter()
    .enumerate()
    .filter_map(move |(index, candidate)| {
        if (index > 0 && candidate == ceiling)
            || (kind == 4 && candidate == "auto")
            || rank(candidate)? > rank(ceiling)?
        {
            return None;
        }
        profiles(kind).find(|&p| p == candidate)
    })
}
pub(crate) fn supports_model(kind: usize) -> bool {
    matches!(kind,1..=4|6..=8|11|12)
}
pub fn valid_model(kind: usize, m: &str) -> bool {
    !m.is_empty()
        && !(!supports_model(kind)
            || m.encode_utf16().count() > 200
            || m.starts_with('-')
            || m.chars().any(|c| c.is_whitespace() || c.is_control())
            || (kind == 3
                && !m
                    .split_once('/')
                    .is_some_and(|(p, m)| !p.is_empty() && !m.is_empty()))
            || (kind == 4
                && (!m.as_bytes()[0].is_ascii_alphanumeric()
                    || !m
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b)))))
}
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Launch {
    pub profile: String,
    pub account: String,
    pub hermes: String,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub plugins: std::collections::BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<Value>,
    #[serde(skip)]
    pub confirmed: bool,
    #[serde(skip)]
    pub(crate) controlled: bool,
    #[serde(skip)]
    pub(crate) local_client: bool,
    #[serde(skip)]
    pub(crate) fork_pi: bool,
    #[serde(skip)]
    pub orchestrator: bool,
    #[serde(skip)]
    pub initial: Option<String>,
    #[serde(skip)]
    pub lineage: Option<(String, u8)>,
    model: String,
    effort: String,
}
impl Launch {
    pub(crate) fn selected_model(&self) -> &str {
        &self.model
    }
    pub(crate) fn imported(kind: usize, prefs: &Value, record: &Value) -> Option<Self> {
        let mut options = Self::for_kind(kind, prefs);
        options.profile = record["profile"]
            .as_str()
            .filter(|&profile| profiles(kind).any(|p| p == profile))
            .unwrap_or("normal")
            .to_owned();
        if !record["accountProfile"].is_null() {
            options.account = crate::accounts::matching_id(
                prefs,
                &APPS[kind].to_ascii_lowercase(),
                &record["accountProfile"],
            )?;
        }
        if let Some(m) = record["model"].as_str().filter(|m| valid_model(kind, m)) {
            options.model = m.to_owned();
        }
        if let Some(e) = record["effort"]
            .as_str()
            .filter(|e| efforts(kind).contains(e))
        {
            options.effort = e.to_owned();
        }
        if kind == 5
            && let Some(name) = record["hermesProfile"].as_str()
        {
            if !crate::hermes::valid_profile_name(name) {
                return None;
            }
            options.hermes = name.to_owned();
        }
        Some(options)
    }
    pub fn acp_options(profile: &str, model: &str, effort: &str) -> Self {
        Self {
            profile: profile.to_owned(),
            model: model.to_owned(),
            effort: effort.to_owned(),
            ..Default::default()
        }
    }
    pub fn acp(
        &self,
        kind: usize,
        path: std::path::PathBuf,
        resume: Option<String>,
        browser: bool,
    ) -> Result<String, String> {
        serde_json::to_string(&crate::acp::Recipe {
            kind,
            path,
            profile: self.profile.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            resume,
            browser,
            orchestrator: self.orchestrator,
            initial: self.initial.clone(),
        })
        .map_err(|e| e.to_string())
    }

    pub fn child(kind: usize, args: &Value, prompt: String, parent: &Self) -> Result<Self, String> {
        if !KINDS.contains(&kind) {
            return Err("Неподдерживаемый провайдер".into());
        }
        let mut allowed = child_profiles(kind, &parent.profile);
        let profile = match args.get("profile") {
            Some(requested) => allowed.find(|&p| requested == p),
            None if args.get("target").is_some() || args.get("sandbox").is_some() => {
                allowed.find(|&p| p == "normal")
            }
            None => allowed.next(),
        }
        .ok_or("Режим недоступен для этого агента или превышает полномочия оркестратора")?;
        for key in ["model", "effort"] {
            if args
                .get(key)
                .is_some_and(|value| value.as_str().is_none_or(str::is_empty))
            {
                return Err(format!("Invalid {key}"));
            }
        }
        let launch = Self {
            profile: profile.to_owned(),
            initial: (!prompt.is_empty()).then_some(prompt),
            model: args["model"].as_str().unwrap_or_default().into(),
            effort: args["effort"].as_str().unwrap_or_default().into(),
            ..Default::default()
        };
        launch.args(kind)?;
        Ok(launch)
    }
    pub fn for_kind(kind: usize, prefs: &Value) -> Self {
        let name = APPS[kind].to_ascii_lowercase();
        let requested = prefs["defaultLaunchProfiles"][&name]
            .as_str()
            .or_else(|| prefs["defaultLaunchProfile"].as_str())
            .unwrap_or("normal");
        Self {
            hermes: if kind == 5 {
                prefs["lastHermesProfile"]
                    .as_str()
                    .unwrap_or("default")
                    .to_string()
            } else {
                String::new()
            },
            profile: if requested != "yolo" && MODES[&name][requested].is_array() {
                requested.into()
            } else {
                "normal".into()
            },
            ..Default::default()
        }
    }
    pub(crate) fn for_dialog(kind: usize, prefs: &Value) -> Self {
        Self::from_defaults(kind, prefs, crate::isolation::enabled(prefs))
    }
    fn from_defaults(kind: usize, prefs: &Value, isolated: bool) -> Self {
        let name = APPS[kind].to_ascii_lowercase();
        let requested = [
            &prefs["defaultLaunchProfiles"][&name],
            &prefs["defaultLaunchProfile"],
        ]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|key| rank(key).is_some())
        .unwrap_or("auto");
        let profile = [
            requested,
            "auto",
            "acceptEdits",
            "normal",
            "plan",
            "readOnly",
        ]
        .into_iter()
        .find(|&key| rank(key) <= rank(requested) && supported(kind, &name, key, isolated))
        .unwrap_or("normal");
        Self {
            profile: profile.into(),
            ..Self::for_kind(kind, prefs)
        }
    }
    pub fn needs_confirmation(&self, kind: usize) -> bool {
        self.profile == "yolo" || kind == 4 && self.profile == "auto"
    }
    pub fn args(&self, kind: usize) -> Result<Vec<String>, String> {
        self.launch_args(kind, false)
    }
    pub(crate) fn launch_args(&self, kind: usize, isolated: bool) -> Result<Vec<String>, String> {
        let name = APPS[kind].to_ascii_lowercase();
        let profile = if self.profile.is_empty() {
            "normal"
        } else {
            &self.profile
        };
        // A role is distinct from who initiated the session. Only a local
        // dialog can confirm the parent. A child cannot inherit that decision.
        if self.needs_confirmation(kind)
            && (!self.confirmed
                || self.lineage.is_some()
                || self.initial.is_some()
                || self.controlled
                || self.orchestrator && (!self.local_client || self.environment.is_some()))
        {
            return Err("Этот режим требует отдельного подтверждения при ручном запуске".into());
        }
        let flags = if profile == "auto" && contained_auto(kind) {
            if !isolated
                || !self.local_client
                || self.controlled
                || self.lineage.is_some()
                || self.initial.is_some()
                || self.environment.is_some()
            {
                return Err("Для авторежима этого агента нужна локальная изоляция ОС".into());
            }
            &MODES[&name]["yolo"]
        } else {
            &MODES[&name][profile]
        }
        .as_array()
        .ok_or("Режим недоступен для этого агента")?;
        let mut args: Vec<_> = flags
            .iter()
            .map(|s| s.as_str().unwrap().to_owned())
            .collect();
        if kind == 5 && !self.hermes.is_empty() {
            crate::hermes::profile_home(&self.hermes)?;
            args.splice(0..0, ["-p".into(), self.hermes.clone()]);
        }
        args.extend(self.container_flags(kind, "")?);
        Ok(args)
    }
    pub fn for_container(&self) -> Self {
        Self {
            model: self.model.clone(),
            effort: self.effort.clone(),
            ..Default::default()
        }
    }
    pub fn container_flags(&self, kind: usize, fallback: &str) -> Result<Vec<String>, String> {
        let mut args = Vec::new();
        let m = if self.model.is_empty() {
            fallback
        } else {
            &self.model
        };
        if !m.is_empty() {
            if !valid_model(kind, m) {
                return Err("Неверный идентификатор модели".into());
            }
            args.extend(["--model".into(), m.to_owned()]);
        }
        if !self.effort.is_empty() {
            if !efforts(kind).contains(&self.effort.as_str()) {
                return Err("Уровень рассуждений недоступен".into());
            }
            let e = self.effort.clone();
            args.extend(match kind {
                1 => ["-c".into(), format!("model_reasoning_effort=\"{e}\"")],
                2 => ["--effort".into(), e],
                _ => ["--reasoning-effort".into(), e],
            })
        }
        Ok(args)
    }
    pub fn controls(&mut self, ui: &mut Ui, kind: usize, l: usize) {
        let default = ["По умолчанию", "Default"][l];
        if kind > 0 {
            if supports_model(kind) {
                ui.label(crate::settings::text("apiProfileFieldModel", l));
                ui.add(
                    TextEdit::singleline(&mut self.model)
                        .hint_text(default)
                        .char_limit(200)
                        .desired_width(f32::INFINITY),
                );
            }
            if !efforts(kind).is_empty() {
                ui.label(["Уровень рассуждений", "Reasoning effort"][l]);
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.effort, String::new(), default);
                    for &e in efforts(kind) {
                        ui.selectable_value(&mut self.effort, e.to_owned(), e);
                    }
                });
            }
        }
    }
}
pub fn defaults(ui: &mut Ui, prefs: &mut Value, per_agent: bool) -> bool {
    let mut changed = false;
    if per_agent {
        let l = usize::from(prefs["locale"] == "en");
        let colors = crate::controls::palette(prefs);
        ui.spacing_mut().item_spacing.y = 7.;
        for kind in KINDS {
            let name = APPS[kind].to_ascii_lowercase();
            let keys = available_profiles(kind, crate::isolation::enabled(prefs))
                .filter(|v| *v != "yolo")
                .collect::<Vec<_>>();
            let mut labels = vec![crate::settings::text("inheritDefaultLaunchProfile", l)];
            labels.extend(keys.iter().map(|k| crate::launch_dialog::mode(k, l)));
            let choice = &prefs["defaultLaunchProfiles"][&name];
            let actual = Launch::for_dialog(kind, prefs);
            let active = if choice.is_string() {
                keys.iter()
                    .position(|k| *k == actual.profile)
                    .map(|i| i + 1)
            } else {
                Some(0)
            };
            let fallback = prefs["defaultLaunchProfiles"][&name]
                .as_str()
                .or_else(|| prefs["defaultLaunchProfile"].as_str())
                .filter(|requested| *requested != actual.profile)
                .and_then(|_| keys.iter().position(|k| *k == actual.profile))
                .map(|idx| {
                    crate::settings::text("defaultLaunchProfileFallback", l)
                        .replace("{profile}", labels[idx + 1])
                });
            ui.push_id(kind, |ui| {
                let mut picked = None;
                Frame::new()
                    .fill(colors.soft)
                    .corner_radius(10.)
                    .inner_margin(Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let identity = |ui: &mut Ui| {
                            ui.horizontal(|ui| {
                                crate::skin::mark(ui, kind);
                                ui.label(
                                    RichText::new(crate::launcher::label(kind, l))
                                        .font(crate::fonts::strong(12.)),
                                );
                                if let Some(note) = &fallback {
                                    ui.label(RichText::new(note).size(10.5).color(colors.muted));
                                }
                            });
                        };
                        let mut options = |ui: &mut Ui| {
                            picked = crate::controls::mode_grid(ui, colors, &labels, active);
                        };
                        if ui.available_width() > 456. {
                            let width = ui.available_width();
                            ui.allocate_ui_with_layout(
                                vec2(width, 1.),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    let buttons = ui.allocate_ui_with_layout(
                                        vec2(182., 1.),
                                        Layout::top_down(Align::Min),
                                        |ui| {
                                            ui.set_width(182.);
                                            options(ui);
                                        },
                                    );
                                    ui.allocate_ui_with_layout(
                                        vec2(ui.available_width(), buttons.response.rect.height()),
                                        Layout::left_to_right(Align::Center),
                                        identity,
                                    );
                                },
                            );
                        } else {
                            identity(ui);
                            options(ui);
                        }
                    });
                if let Some(v) = picked {
                    if v == 0 {
                        if let Some(map) = prefs["defaultLaunchProfiles"].as_object_mut() {
                            changed |= map.remove(&name).is_some();
                        }
                    } else if active != Some(v) {
                        prefs["defaultLaunchProfiles"][&name] = json!(keys[v - 1]);
                        changed = true
                    }
                }
            });
        }
    } else {
        let keys = [
            "auto",
            "normal",
            "ask",
            "askCached",
            "acceptEdits",
            "dontAsk",
            "autonomous",
            "plan",
            "readOnly",
        ];
        let labels = if prefs["locale"] == "en" {
            [
                "Auto",
                "Manual",
                "Ask",
                "Remember",
                "Accept edits",
                "Don’t ask",
                "Autonomous",
                "Plan",
                "Read only",
            ]
        } else {
            [
                "Авто",
                "Вручную",
                "Запросы",
                "Запоминать разрешения",
                "Правки",
                "Без запросов",
                "Автономный",
                "План",
                "Только чтение",
            ]
        };
        if let Some(i) = crate::controls::segments(
            ui,
            crate::controls::palette(prefs),
            &labels,
            keys.iter()
                .position(|k| prefs["defaultLaunchProfile"] == *k),
            3,
        ) {
            prefs["defaultLaunchProfile"] = json!(keys[i]);
            changed = true;
        }
    }
    changed
}
pub(crate) fn choose_provider(p: &mut Value, id: &str, on: bool) {
    let mut home = Vec::new();
    for kind in KINDS {
        let name = APPS[kind].to_ascii_lowercase();
        if if name == id {
            on
        } else {
            p["homeLauncherProviders"]
                .as_array()
                .is_some_and(|list| list.iter().any(|v| v == &name))
        } {
            home.push(name);
        }
    }
    p["homeLauncherProviders"] = json!(home);
    if let Some(list) = p["canvasLauncherItems"].as_array_mut() {
        if on && !list.iter().any(|v| v == id) {
            list.push(json!(id));
        } else if !on && list.iter().any(|v| v != id) {
            list.retain(|v| v != id);
        }
    }
}
pub fn available(scan: &[String], kind: usize) -> bool {
    !KINDS.contains(&kind) || scan.is_empty() || scan.get(kind).is_some_and(|path| path != "—")
}
pub fn install_link(provider: &str) -> Option<&'static str> {
    static LINKS: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../assets/provider-install.json")).unwrap()
    });
    LINKS[provider].as_str()
}
pub fn routes(
    p: &Value,
    scan: &[String],
    targets: &[crate::container::Target],
    kind: usize,
) -> (bool, bool) {
    if available(scan, kind) {
        return (true, true);
    }
    let (profile, limits) = crate::accounts::configured_cli(p, &APPS[kind].to_ascii_lowercase());
    (profile || targets.iter().any(|t| t.kind == kind), limits)
}

fn install_button(ui: &mut Ui, key: &str, l: usize, accent: Color32) {
    if let Some(url) = install_link(key)
        && ui
            .add(crate::controls::action(
                crate::settings::text("install", l),
                accent,
            ))
            .on_hover_text(url)
            .clicked()
    {
        ui.ctx().open_url(OpenUrl::new_tab(url.to_owned()));
    }
}

fn agent_name(ui: &mut Ui, kind: usize, detail: &str, l: usize, colors: crate::controls::Palette) {
    crate::skin::mark(ui, kind);
    ui.label(
        RichText::new(crate::launcher::label(kind, l))
            .font(crate::fonts::strong(12.))
            .color(colors.fg),
    );
    if !detail.is_empty() && ui.available_width() > 213. {
        ui.add(Label::new(RichText::new(detail).size(10.75).color(colors.muted)).truncate());
    }
}

fn order_menu(response: &Response, p: &mut Value, key: &str, l: usize) -> bool {
    let mut changed = false;
    response.context_menu(|ui| {
        if let Some(items) = p[key].as_array_mut() {
            let mut move_to = None;
            let mut remove = None;
            for (i, id) in items.iter().enumerate() {
                let Some(index) = id.as_str().and_then(|v| {
                    APPS.iter()
                        .position(|k| v.eq_ignore_ascii_case(k))
                        .or_else(|| (v == "settings").then_some(50))
                }) else {
                    continue;
                };
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(i > 0, Button::new("↑"))
                        .on_hover_text(["Выше", "Up"][l])
                        .clicked()
                    {
                        move_to = Some((i, i - 1));
                    }
                    if ui
                        .add_enabled(i + 1 < items.len(), Button::new("↓"))
                        .on_hover_text(["Ниже", "Down"][l])
                        .clicked()
                    {
                        move_to = Some((i, i + 1));
                    }
                    ui.label(crate::launcher::label(index, l));
                    if key == "canvasLauncherItems"
                        && ui
                            .add_enabled(items.len() > 1, Button::new("−"))
                            .on_hover_text(["Убрать", "Remove"][l])
                            .clicked()
                    {
                        remove = Some(i)
                    }
                });
            }
            if let Some((i, j)) = move_to {
                items.swap(i, j);
                changed = true;
            } else if let Some(i) = remove {
                items.remove(i);
                changed = true;
            }
            if key == "canvasLauncherItems" && items.len() < KINDS.len() + 1 {
                ui.menu_button(["Добавить", "Add"][l], |ui| {
                    for k in KINDS.into_iter().chain([0]) {
                        let name = APPS[k].to_ascii_lowercase();
                        if !items.iter().any(|v| v == &name)
                            && ui.button(crate::launcher::label(k, l)).clicked()
                        {
                            items.push(json!(name));
                            changed = true;
                            ui.close();
                        }
                    }
                });
            }
        }
        if ui.button(crate::settings::text("useDefaults", l)).clicked() {
            p[key] = crate::settings::defaults()[key].clone();
            changed = true;
            ui.close();
        }
    });
    changed
}

pub fn home_choices(
    ui: &mut Ui,
    p: &mut Value,
    l: usize,
    scan: &[String],
    targets: &[crate::container::Target],
) -> bool {
    let mut changed = false;
    let colors = crate::controls::palette(p);
    let defaults = crate::settings::defaults();
    let t = |k: &'static str| crate::settings::text(k, l);
    let launch = t("homeLauncherColumn");
    let limits = t("homeLimitsColumn");
    let width = ui.available_width();
    let col = (width * 0.19).clamp(50., 72.);
    ui.spacing_mut().item_spacing.y = 7.;
    ui.horizontal(|ui| {
        ui.set_width(width);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(10.);
            for name in [limits, launch] {
                let text = ui.add_sized(
                    vec2(col, 18.),
                    Label::new(
                        RichText::new(name)
                            .font(crate::fonts::strong(11.))
                            .color(colors.muted),
                    )
                    .sense(Sense::click()),
                );
                if name == launch {
                    changed |= order_menu(
                        &text.on_hover_text(t("canvasLauncherItems")),
                        p,
                        "canvasLauncherItems",
                        l,
                    );
                }
            }
        });
    });
    for kind in KINDS {
        let key = APPS[kind].to_ascii_lowercase();
        let local = available(scan, kind);
        let (launcher, limits_cli) = routes(p, scan, targets, kind);
        let missing = !launcher && !limits_cli;
        let desc = if missing {
            t("limitCliNotFound")
        } else if !local && (limits_cli || crate::accounts::configured_cli(p, &key).0) {
            t("accountProfileConfiguredCli")
        } else {
            ""
        };
        ui.push_id(kind, |ui| {
            Frame::new()
                .fill(colors.soft)
                .corner_radius(10.)
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    let w = ui.available_width();
                    ui.set_width(w);
                    let row = if missing { 42. } else { 30. };
                    ui.allocate_ui_with_layout(
                        vec2(w, row),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let rest = if missing {
                                crate::controls::action_width(ui, t("install"))
                            } else {
                                col * 2. + ui.spacing().item_spacing.x
                            };
                            let wide = (w - rest - ui.spacing().item_spacing.x).max(28.);
                            ui.allocate_ui_with_layout(
                                vec2(wide, row),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_width(wide);
                                    agent_name(ui, kind, desc, l, colors)
                                },
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if missing {
                                    install_button(ui, &key, l, colors.accent);
                                    return;
                                }
                                for (property, label, enabled) in [
                                    ("homeLimitProviders", limits, limits_cli),
                                    ("homeLauncherProviders", launch, launcher),
                                ] {
                                    let item = json!(&key);
                                    ui.allocate_ui_with_layout(
                                        vec2(col, row),
                                        Layout::centered_and_justified(Direction::LeftToRight),
                                        |ui| {
                                            if property == "homeLimitProviders"
                                                && (!enabled
                                                    || !defaults[property]
                                                        .as_array()
                                                        .is_some_and(|v| v.contains(&item)))
                                            {
                                                ui.weak("—");
                                                return;
                                            }
                                            let mut on = p[property]
                                                .as_array()
                                                .is_some_and(|v| v.contains(&item));
                                            let a11y = format!(
                                                "{} — {label}",
                                                crate::launcher::label(kind, l)
                                            );
                                            let hit = ui
                                                .add_enabled_ui(enabled, |ui| {
                                                    crate::appearance::toggle(
                                                        ui,
                                                        &mut on,
                                                        &a11y,
                                                        colors.accent,
                                                    )
                                                })
                                                .inner;
                                            if hit
                                                .on_hover_text(if on { t("on") } else { t("off") })
                                                .changed()
                                            {
                                                if property == "homeLauncherProviders" {
                                                    choose_provider(p, &key, on)
                                                } else if let Some(selected) =
                                                    p[property].as_array_mut()
                                                {
                                                    if on {
                                                        selected.push(item)
                                                    } else {
                                                        selected.retain(|v| v != &item)
                                                    }
                                                    if let Some(order) =
                                                        defaults[property].as_array()
                                                    {
                                                        selected.sort_by_key(|v| {
                                                            order.iter().position(|n| n == v)
                                                        });
                                                    }
                                                }
                                                changed = true;
                                            }
                                        },
                                    );
                                }
                            });
                        },
                    );
                });
        });
    }
    changed
}

fn radial_names(p: &Value, scan: &[String], targets: &[crate::container::Target]) -> Vec<String> {
    let mut out = Vec::with_capacity(8);
    for id in p["radialLauncherItems"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if (matches!(id, "terminal" | "browser" | "settings" | "note")
            || APPS
                .iter()
                .position(|k| id.eq_ignore_ascii_case(k))
                .is_some_and(|k| KINDS.contains(&k) && routes(p, scan, targets, k).0))
            && !out.iter().any(|v| v == id)
        {
            out.push(id.to_owned());
            if out.len() == 8 {
                break;
            }
        }
    }
    out
}

fn set_radial(p: &mut Value, key: &str, on: bool, active: &[String]) -> bool {
    let Some(list) = p["radialLauncherItems"].as_array_mut() else {
        return false;
    };
    if on {
        if list.len() >= 8 || list.iter().any(|v| v == key) {
            return false;
        }
        list.push(json!(key));
    } else {
        if !list.iter().any(|v| v == key) || (active.len() <= 1 && active.iter().any(|v| v == key))
        {
            return false;
        }
        list.retain(|v| v != key);
    }
    true
}
pub fn launcher_editor(
    ui: &mut Ui,
    p: &mut Value,
    l: usize,
    scan: &[String],
    targets: &[crate::container::Target],
) -> bool {
    let colors = crate::controls::palette(p);
    let mut changed = false;
    let t = |k: &'static str| crate::settings::text(k, l);
    let width = ui.available_width().min(234.);
    ui.allocate_ui_with_layout(vec2(width, 1.), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        changed |= crate::controls::bool_choice_colored(ui, p, "radialLauncherEnabled", l, colors)
    });
    let prop = "radialLauncherItems";
    let active = radial_names(p, scan, targets);
    let count = active.len();
    let saved = p[prop].as_array().map_or(0, Vec::len);
    Frame::new()
        .inner_margin(6)
        .corner_radius(11.)
        .fill(colors.soft)
        .stroke((1., colors.accent.gamma_multiply(0.16)))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.;
            let mut title = t("quickLauncherCount").replace("{count}", &saved.to_string());
            if count < saved {
                title.push_str(&format!(" · {}: {count}", ["Видно", "Visible"][l]));
            }
            ui.horizontal(|ui| {
                ui.add_space(8.);
                let header = ui.add(
                    Label::new(
                        RichText::new(title.to_uppercase())
                            .font(crate::fonts::strong(10.))
                            .color(colors.muted),
                    )
                    .sense(Sense::click()),
                );
                changed |= order_menu(&header, p, prop, l);
            });
            for kind in KINDS
                .into_iter()
                .chain([0, crate::NOTE, crate::BROWSER, 50])
            {
                let key = if kind == 50 {
                    "settings".into()
                } else {
                    APPS[kind].to_ascii_lowercase()
                };
                if !routes(p, scan, targets, kind).0 {
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), 37.),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add_space(5.);
                            agent_name(ui, kind, t("limitCliNotFound"), l, colors);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(6.);
                                if p[prop]
                                    .as_array()
                                    .is_some_and(|rows| rows.iter().any(|v| v == &key))
                                    && ui.small_button(["Убрать", "Remove"][l]).clicked()
                                {
                                    changed |= set_radial(p, &key, false, &active);
                                }
                                install_button(ui, &key, l, colors.accent)
                            });
                        },
                    );
                    continue;
                }
                let on = active.contains(&key);
                let enabled = if on { count > 1 } else { saved < 8 };
                let title = if kind == 0 {
                    "Terminal"
                } else {
                    crate::launcher::label(kind, l)
                };
                let desc = format!("{}: {title}", t(if on { "disable" } else { "enable" }));
                let hit = ui
                    .add_enabled_ui(enabled, |ui| {
                        let (rect, response) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 37.), Sense::click());
                        response.widget_info(|| {
                            WidgetInfo::selected(WidgetType::Checkbox, enabled, on, &desc)
                        });
                        if ui.is_rect_visible(rect) {
                            let painter = ui.painter();
                            if response.hovered() || response.has_focus() {
                                painter.rect_filled(rect, 7., colors.fg.gamma_multiply(0.07));
                            }
                            let center = pos2(rect.left() + 23., rect.center().y);
                            painter.rect_filled(
                                Rect::from_center_size(center, Vec2::splat(26.)),
                                6.,
                                colors.base,
                            );
                            let tint = if on { colors.fg } else { colors.muted };
                            let stroke =
                                Stroke::new(1.6_f32, if on { colors.accent } else { tint });
                            painter.hline(center.x - 5. ..=center.x + 5., center.y, stroke);
                            if !on {
                                painter.vline(center.x, center.y - 5. ..=center.y + 5., stroke);
                            }
                            let mark = center + vec2(40., 0.);
                            let mut left = rect.left() + 48.;
                            if kind == 0 || KINDS.contains(&kind) {
                                if !crate::skin::provider_mark(painter, kind, mark, 22.) {
                                    crate::skin::glyph(painter, mark, "terminal", 17., tint)
                                }
                                left += 29.;
                            }
                            painter.text(
                                pos2(left, center.y),
                                Align2::LEFT_CENTER,
                                title,
                                crate::fonts::strong(12.),
                                tint,
                            );
                        }
                        response
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(desc)
                    })
                    .inner;
                if hit.clicked() {
                    changed |= set_radial(p, &key, !on, &active);
                }
            }
            ui.separator();
            if ui
                .add_sized(
                    vec2(ui.available_width(), 37.),
                    Button::new(RichText::new(t("useDefaults")).color(colors.muted)).frame(false),
                )
                .clicked()
            {
                p[prop] = crate::settings::defaults()[prop].clone();
                changed = true;
            }
        });
    changed
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unsupported_defaults_use_the_reference_profile_order() {
        for (kind, requested, expected) in [
            (1, "readOnly", "plan"),
            (3, "dontAsk", "acceptEdits"),
            (2, "autonomous", "auto"),
            (11, "auto", "acceptEdits"),
            (11, "plan", "normal"),
            (12, "ask", "normal"),
            (0, "auto", "normal"),
        ] {
            let prefs = json!({"defaultLaunchProfile":requested});
            assert_eq!(
                Launch::for_dialog(kind, &prefs).profile,
                expected,
                "{} {requested}",
                APPS[kind]
            );
        }
        let prefs =
            json!({"defaultLaunchProfile":"normal","defaultLaunchProfiles":{"codex":"readOnly"}});
        assert_eq!(Launch::for_dialog(1, &prefs).profile, "plan");
    }

    #[test]
    #[ignore = "requires Node with TypeScript support and CanvasTTY v2.2.2 in CANVASTTY_TEST_REFERENCE"]
    fn original_profile_menus_and_defaults() {
        let reference = std::env::var_os("CANVASTTY_TEST_REFERENCE").unwrap();
        let data = std::process::Command::new("node")
            .current_dir(reference)
            .args(["--input-type=module", "-e", r#"
                import {LAUNCH_PROFILES as modes, availableProfiles, resolveDefaultLaunchProfile} from './src/shared/autoMode.ts';
                const choices = [...modes, null, "unknown"];
                const rows = [];
                for (const id of process.argv.slice(1)) for (const isolated of [false, true]) {
                  const defaults = [];
                  for (const global of choices) for (const personal of choices) {
                    const prefs = {defaultLaunchProfile:global,defaultLaunchProfiles:{[id]:personal}};
                    defaults.push([prefs, resolveDefaultLaunchProfile(id, prefs, isolated)]);
                  }
                  rows.push([availableProfiles(id, isolated), defaults]);
                }
                console.log(JSON.stringify(rows));
            "#])
            .args(KINDS.map(|kind| APPS[kind].to_ascii_lowercase()))
            .output().unwrap();
        assert!(
            data.status.success(),
            "{}",
            String::from_utf8_lossy(&data.stderr)
        );
        type Row = (Vec<String>, Vec<(Value, String)>);
        let rows: Vec<Row> = serde_json::from_slice(&data.stdout).unwrap();
        assert_eq!(rows.len(), 2 * KINDS.len());
        for (i, (menu, cases)) in rows.into_iter().enumerate() {
            let kind = KINDS[i / 2];
            let isolated = i % 2 == 1;
            assert_eq!(available_profiles(kind, isolated).collect::<Vec<_>>(), menu);
            for (prefs, expected) in cases {
                assert_eq!(
                    Launch::from_defaults(kind, &prefs, isolated).profile,
                    expected,
                    "{} {prefs}",
                    APPS[kind]
                );
            }
        }
    }

    #[test]
    fn contained_auto_requires_a_local_launch_with_os_isolation() {
        for kind in KINDS.into_iter().filter(|&k| contained_auto(k)) {
            assert!(!profiles(kind).any(|p| p == "auto"));
            assert_eq!(available_profiles(kind, true).next(), Some("auto"));
            let mut launch =
                Launch::from_defaults(kind, &json!({"defaultLaunchProfile":"auto"}), true);
            assert_eq!(launch.profile, "auto");
            assert!(launch.launch_args(kind, true).is_err());
            launch.local_client = true;
            assert!(launch.args(kind).is_err());
            assert!(launch.launch_args(kind, true).is_ok(), "{}", APPS[kind]);
            let reloaded: Launch =
                serde_json::from_value(serde_json::to_value(&launch).unwrap()).unwrap();
            assert!(reloaded.launch_args(kind, true).is_err());
            launch.lineage = Some(("parent".into(), 1));
            assert!(launch.launch_args(kind, true).is_err());
            assert!(!child_profiles(kind, "auto").any(|p| p == "auto"));
        }
    }

    #[test]
    fn original_cli_arguments() {
        let mut p = Launch {
            profile: "normal".into(),
            model: "model1".into(),
            effort: "xhigh".into(),
            ..Default::default()
        };
        assert_eq!(
            p.args(1).unwrap(),
            [
                "--model",
                "model1",
                "-c",
                "model_reasoning_effort=\"xhigh\""
            ]
        );
        assert_eq!(
            p.args(2).unwrap(),
            ["--model", "model1", "--effort", "xhigh"]
        );
        p.model = "--other".into();
        assert!(p.args(1).is_err());
        p.effort.clear();
        p.model = "a/b".into();
        assert!(p.args(3).is_ok());
        assert!(p.args(4).is_err());
        p.model.clear();
        p.profile = "auto".into();
        assert!(p.args(4).is_err())
    }
}

#[test]
fn detection_filters_launchers_without_changing_saved_choices() {
    let mut detected = vec![String::from("—"); APPS.len()];
    assert!(available(&detected, 0));
    for kind in KINDS {
        assert!(!available(&detected, kind));
        let id = APPS[kind].to_ascii_lowercase();
        let url = install_link(&id)
            .and_then(|s| url::Url::parse(s).ok())
            .unwrap();
        assert_eq!(url.scheme(), "https");
        detected[kind] = "cli".into();
        assert!(available(&detected, kind));
    }
    assert!(install_link("unknown").is_none());
}

#[test]
fn unavailable_radial_entries_still_count_towards_the_eight_saved_slots() {
    let mut p = crate::settings::defaults();
    let before = p.clone();
    let mut scan = vec!["—".to_owned(); APPS.len()];
    scan[1] = "codex".to_owned();
    scan[4] = "kimi".to_owned();
    let active = radial_names(&p, &scan, &[]);
    assert_eq!(active, ["codex", "note", "terminal", "browser", "settings"]);
    let mut hidden = p.clone();
    assert!(set_radial(&mut hidden, "claude", false, &active));
    assert!(set_radial(&mut hidden, "kimi", true, &active));
    let all = radial_names(&p, &[], &[]);
    assert!(!set_radial(&mut p, "kimi", true, &all));
    assert!(!set_radial(&mut p, "note", false, &["note".into()]));
    assert!(!set_radial(&mut p, "kimi", true, &active));
    assert_eq!(before, p);
    assert!(set_radial(&mut p, "note", false, &active));
    let active = radial_names(&p, &scan, &[]);
    assert!(set_radial(&mut p, "kimi", true, &active));
    assert_eq!(
        p["radialLauncherItems"],
        json!([
            "codex", "claude", "qwen", "opencode", "terminal", "browser", "settings", "kimi"
        ])
    );
    assert_eq!(p["canvasLauncherItems"], before["canvasLauncherItems"]);
    assert_eq!(p["radialLauncherEnabled"], before["radialLauncherEnabled"]);
}

#[test]
fn delegated_modes_follow_the_parent_and_never_elevate() {
    let launch = |parent: &str, k, params: Value| {
        Launch::child(
            k,
            &params,
            String::new(),
            &Launch::acp_options(parent, "", ""),
        )
    };
    assert_eq!(launch("auto", 1, json!({})).unwrap().profile, "auto");
    assert_eq!(launch("yolo", 1, json!({})).unwrap().profile, "auto");
    assert_eq!(
        launch("auto", 11, json!({})).unwrap().profile,
        "acceptEdits"
    );
    assert_eq!(launch("auto", 4, json!({})).unwrap().profile, "normal");
    assert_eq!(
        launch("plan", 12, json!({"profile":"readOnly"}))
            .unwrap()
            .profile,
        "readOnly"
    );
    assert_eq!(
        launch("auto", 1, json!({"target":"first"}))
            .unwrap()
            .profile,
        "normal"
    );
    assert!(launch("normal", 1, json!({"profile":"acceptEdits"})).is_err());
    assert!(launch("plan", 5, json!({})).is_err());
    assert!(launch("auto", 1, json!({"profile":"yolo"})).is_err());
    assert!(launch("auto", 1, json!({"model":false})).is_err());
    assert!(launch("auto", 1, json!({"effort":""})).is_err());
    for parent in [
        "readOnly",
        "ask",
        "askCached",
        "acceptEdits",
        "auto",
        "yolo",
    ] {
        for k in KINDS {
            for mode in child_profiles(k, parent) {
                assert_ne!(mode, "yolo");
                assert!(rank(mode).unwrap() <= rank(parent).unwrap_or(3));
                assert!(launch(parent, k, json!({"profile":mode})).is_ok());
            }
        }
    }
}
