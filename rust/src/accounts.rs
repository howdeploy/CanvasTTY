use eframe::egui::{self, Ui};
use serde_json::{Value, json};
use std::path::PathBuf;

const KEY: &str = "agentAccountProfiles";

#[derive(Clone, Debug)]
pub(crate) struct Profile {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) provider: String,
    pub(crate) home_path: String,
    pub(crate) binary_path: String,
    pub(crate) executable_only: bool,
    pub(crate) launcher_enabled: bool,
    pub(crate) limits_enabled: bool,
}

#[derive(Default)]
pub struct Editor {
    pub rescan: bool,
    drafting: bool,
    focus_name: bool,
    selected: Option<String>,
    name: String,
    provider: String,
    home_path: String,
    binary_path: String,
    executable_only: bool,
    launcher_enabled: bool,
    limits_enabled: bool,
    error: String,
}

fn tr(lang: usize, en: &'static str, ru: &'static str) -> &'static str {
    if lang == 1 { en } else { ru }
}

fn profile_check(
    ui: &mut Ui,
    value: &mut bool,
    label: &str,
    colors: crate::controls::Palette,
) -> bool {
    ui.scope(|ui| {
        ui.spacing_mut().icon_width = 14.;
        ui.spacing_mut().icon_width_inner = 9.;
        ui.spacing_mut().icon_spacing = 9.;
        ui.spacing_mut().interact_size.y = 22.;
        let widgets = &mut ui.visuals_mut().widgets;
        for state in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            state.corner_radius = egui::CornerRadius::same(3);
            state.bg_fill = if *value { colors.accent } else { colors.soft };
            state.bg_stroke =
                egui::Stroke::new(1_f32, if *value { colors.accent } else { colors.muted });
            state.fg_stroke = egui::Stroke::new(1.75_f32, crate::BASE);
        }
        widgets.hovered.bg_stroke = egui::Stroke::new(1.5_f32, colors.accent);
        ui.checkbox(
            value,
            egui::RichText::new(label)
                .font(crate::fonts::strong(11.))
                .color(colors.fg),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .changed()
    })
    .inner
}

fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.chars().any(char::is_control)
        && (path.starts_with('/')
            || path.starts_with("~/")
            || path.starts_with("\\\\")
            || path.as_bytes().get(1) == Some(&b':')
                && path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && path
                    .as_bytes()
                    .get(2)
                    .is_some_and(|b| *b == b'/' || *b == b'\\'))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn parse_profile(p: &Value) -> Option<Profile> {
    let id = p.get("id")?.as_str()?.trim();
    let provider = p.get("provider")?.as_str()?;
    let name = p.get("name")?.as_str()?.trim();
    let home_path = p
        .get("homePath")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let binary_path = p
        .get("binaryPath")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let executable_only = p.get("executableOnly").and_then(Value::as_bool) == Some(true);
    if !valid_id(id)
        || !matches!(provider, "codex" | "claude")
        || name.is_empty()
        || name.chars().count() > 80
        || name.chars().any(char::is_control)
        || (executable_only && (!home_path.is_empty() || !valid_path(binary_path)))
        || (!executable_only && !valid_path(home_path))
        || (!binary_path.is_empty() && !valid_path(binary_path))
    {
        return None;
    }
    Some(Profile {
        id: id.to_owned(),
        name: name.to_owned(),
        provider: provider.to_owned(),
        home_path: home_path.to_owned(),
        binary_path: binary_path.to_owned(),
        executable_only,
        launcher_enabled: p.get("launcherEnabled").and_then(Value::as_bool) != Some(false),
        limits_enabled: !executable_only
            && p.get("limitsEnabled").and_then(Value::as_bool) != Some(false),
    })
}

pub(crate) fn read_profiles(prefs: &Value) -> Vec<Profile> {
    let Some(items) = prefs.get(KEY).and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    items
        .iter()
        .take(64)
        .filter_map(parse_profile)
        .filter(|p| seen.insert(p.id.clone()))
        .collect()
}

pub(crate) fn inherit(prefs: &mut Value, source: &Value) {
    for mut profile in read_profiles(source) {
        if prefs[KEY].as_array().is_some_and(|rows| {
            rows.iter()
                .any(|r| r["id"].as_str().is_some_and(|id| id.trim() == profile.id))
        }) {
            continue;
        }
        // Seeing a launch path in the old settings does not approve running it.
        profile.launcher_enabled = false;
        profile.limits_enabled = false;
        let id = profile.id.clone();
        update_profile(prefs, &id, Some(profile));
    }
}

pub(crate) fn matching_id(prefs: &Value, provider: &str, row: &Value) -> Option<String> {
    let old = read_profiles(&json!({"agentAccountProfiles":[row]})).pop()?;
    read_profiles(prefs)
        .into_iter()
        .find(|p| {
            p.provider == provider
                && p.provider == old.provider
                && p.id == old.id
                && p.home_path == old.home_path
                && p.binary_path == old.binary_path
                && p.executable_only == old.executable_only
        })
        .map(|p| p.id)
}

// Patch just the edited row. Other versions may have additional fields or providers.
fn update_profile(prefs: &mut Value, id: &str, next: Option<Profile>) -> bool {
    if !prefs.is_object() {
        return false;
    }
    if prefs.get(KEY).is_none_or(Value::is_null) {
        prefs[KEY] = json!([])
    }
    let Some(items) = prefs[KEY].as_array_mut() else {
        return false;
    };
    let index = items
        .iter()
        .take(64)
        .position(|v| parse_profile(v).is_some_and(|p| p.id == id));
    let Some(p) = next else {
        if let Some(i) = index {
            items.remove(i);
            return true;
        }
        return false;
    };
    if p.id != id {
        return false;
    }
    let mut v = index.map_or_else(|| json!({}), |i| items[i].clone());
    v["id"] = json!(id);
    v["name"] = json!(p.name);
    v["provider"] = json!(p.provider);
    v["homePath"] = json!(p.home_path);
    v["launcherEnabled"] = json!(p.launcher_enabled);
    v["limitsEnabled"] = json!(p.limits_enabled);
    if p.executable_only {
        v["executableOnly"] = json!(true);
    } else {
        v.as_object_mut().unwrap().remove("executableOnly");
    }
    if !p.binary_path.is_empty() {
        v["binaryPath"] = json!(p.binary_path);
    } else {
        v.as_object_mut().unwrap().remove("binaryPath");
    }
    if let Some(i) = index {
        items[i] = v
    } else if items.len() < 64
        && !items
            .iter()
            .any(|v| v["id"].as_str().is_some_and(|n| n.trim() == id))
    {
        items.push(v)
    } else {
        return false;
    }
    true
}
fn profile_from_editor(e: &Editor, id: String) -> Result<Profile, String> {
    let name = e.name.trim();
    let home = e.home_path.trim();
    let binary = e.binary_path.trim();
    if !matches!(e.provider.as_str(), "codex" | "claude") {
        return Err("Выберите поддерживаемого агента / Choose a supported agent".into());
    }
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err("Неверное имя профиля / Invalid profile name".into());
    }
    if e.executable_only {
        if !home.is_empty() || !valid_path(binary) {
            return Err(
                "Укажите абсолютный путь к исполняемому файлу / Enter an absolute executable path"
                    .into(),
            );
        }
    } else if !valid_path(home) {
        return Err("Укажите абсолютный домашний путь / Enter an absolute home path".into());
    }
    if !binary.is_empty() && !valid_path(binary) {
        return Err("Неверный путь к исполняемому файлу / Invalid executable path".into());
    }
    Ok(Profile {
        id,
        name: name.to_owned(),
        provider: e.provider.clone(),
        home_path: home.to_owned(),
        binary_path: binary.to_owned(),
        executable_only: e.executable_only,
        launcher_enabled: e.launcher_enabled,
        limits_enabled: !e.executable_only && e.limits_enabled,
    })
}

impl Editor {
    #[cfg(feature = "visual-tests")]
    pub fn test_create(&mut self) {
        self.drafting = true;
        self.provider = "codex".into();
        self.launcher_enabled = true;
        self.limits_enabled = true;
    }

    pub fn show(&mut self, ui: &mut Ui, prefs: &mut Value, lang: usize, scan: &[String]) -> bool {
        use crate::{APPS, agents, controls, skin};
        let profiles = read_profiles(prefs);
        crate::fonts::ensure(
            ui.ctx(),
            profiles.iter().flat_map(|p| {
                p.name
                    .chars()
                    .chain(p.home_path.chars())
                    .chain(p.binary_path.chars())
            }),
        );
        let t = |k: &'static str| crate::settings::text(k, lang);
        let colors = controls::palette(prefs);
        let mut changed = false;
        let mut paths_changed = false;
        self.rescan = false;
        if self.provider.is_empty() {
            self.provider = "codex".into();
        }
        let provider_index = |s: &str| {
            agents::KINDS
                .into_iter()
                .find(|&i| APPS[i].eq_ignore_ascii_case(s))
                .unwrap_or(1)
        };
        ui.horizontal(|ui| {
            let kind = provider_index(&self.provider);
            skin::mark(ui, kind);
            let present = agents::available(scan, kind);
            let status = t(if present {
                "accountProfileCliFound"
            } else {
                "agentCliNotFound"
            });
            let status_font = egui::FontId::proportional(10.5);
            let right = ui
                .painter()
                .layout_no_wrap(status.into(), status_font.clone(), colors.muted)
                .size()
                .x;
            let width = (ui.available_width() - right - ui.spacing().item_spacing.x - 1.).max(88.);
            ui.add_enabled_ui(!self.drafting, |ui| {
                egui::ComboBox::from_id_salt("account-provider")
                    .width(width)
                    .selected_text(crate::launcher::label(kind, lang))
                    .show_ui(ui, |ui| {
                        for id in agents::KINDS {
                            if prefs["expertSettingsEnabled"] != true
                                && !matches!(id, 1 | 2)
                                && id != kind
                                && prefs["providerCliOverrides"][APPS[id].to_ascii_lowercase()]
                                    .as_str()
                                    .is_none_or(str::is_empty)
                            {
                                continue;
                            }
                            if ui
                                .selectable_label(kind == id, crate::launcher::label(id, lang))
                                .clicked()
                            {
                                self.provider = APPS[id].to_lowercase();
                                self.error.clear()
                            }
                        }
                    });
            });
            ui.label(
                egui::RichText::new(status)
                    .font(status_font)
                    .color(colors.muted),
            );
        });
        ui.add_space(6.);
        let provider = self.provider.clone();
        let mut path = prefs["providerCliOverrides"][&provider]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        controls::card(ui, colors, |ui| {
            ui.strong(tr(lang, "Default", "По умолчанию"));
            ui.add_enabled_ui(!self.drafting, |ui| {
                ui.horizontal(|ui| {
                    let reset = if path.is_empty() { 0. } else { 92. };
                    let field = controls::entry(
                        &mut path,
                        tr(lang, "Default (from PATH)", "По умолчанию (из PATH)"),
                    )
                    .desired_width((ui.available_width() - reset - 24.).max(64.));
                    let input = ui.add(field);
                    paths_changed |= input.changed();
                    self.rescan = input.lost_focus();
                    if reset > 0. && ui.button(tr(lang, "Reset", "Сбросить")).clicked() {
                        path.clear();
                        paths_changed = true;
                        self.rescan = true
                    }
                });
            });
        });
        if paths_changed {
            prefs["providerCliOverrides"][&provider] = json!(path);
            changed = true;
        }
        if !matches!(provider.as_str(), "codex" | "claude") {
            return changed;
        }
        let mut remove = None;
        let var = if provider == "codex" {
            "CODEX_HOME"
        } else {
            "CLAUDE_CONFIG_DIR"
        };
        for profile in profiles.iter().filter(|p| p.provider == provider) {
            if self.drafting && self.selected.as_ref() == Some(&profile.id) {
                continue;
            }
            ui.add_space(6.);
            ui.push_id(&profile.id, |ui| {
                controls::card(ui, colors, |ui| {
                    ui.strong(&profile.name);
                    let path = if !profile.binary_path.is_empty() {
                        profile.binary_path.as_str()
                    } else if path.is_empty() {
                        t("accountProfileBinaryDefault")
                    } else {
                        path.as_str()
                    };
                    ui.label(
                        egui::RichText::new(path)
                            .monospace()
                            .size(11.)
                            .color(colors.muted),
                    );
                    if !profile.home_path.is_empty() {
                        ui.label(
                            egui::RichText::new(format!("{var}={}", profile.home_path))
                                .monospace()
                                .size(11.)
                                .color(colors.muted),
                        );
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.weak(format!(
                            "{} · {}",
                            t("homeLauncherColumn"),
                            t(if profile.launcher_enabled {
                                "on"
                            } else {
                                "off"
                            })
                        ));
                        if !profile.home_path.is_empty() {
                            ui.weak(format!(
                                "{} · {}",
                                t("homeLimitsColumn"),
                                t(if profile.limits_enabled { "on" } else { "off" })
                            ));
                        }
                    });
                    ui.add_enabled_ui(!self.drafting, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(t("accountProfileEdit")).clicked() {
                                self.selected = Some(profile.id.clone());
                                self.name = profile.name.clone();
                                self.home_path = profile.home_path.clone();
                                self.binary_path = profile.binary_path.clone();
                                self.executable_only = profile.executable_only;
                                self.launcher_enabled = profile.launcher_enabled;
                                self.limits_enabled = profile.limits_enabled;
                                self.error.clear();
                                self.drafting = true;
                                self.focus_name = true;
                            }
                            if ui.button(t("accountProfileRemove")).clicked() {
                                remove = Some(profile.id.clone())
                            }
                        })
                    });
                })
            });
        }
        if let Some(id) = remove {
            changed |= update_profile(prefs, &id, None);
            self.selected = None;
        }
        let mut save = false;
        ui.add_space(7.);
        if self.drafting {
            egui::Frame::new()
                .inner_margin(10)
                .corner_radius(10.)
                .stroke((1., colors.fg.gamma_multiply(0.2)))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing = egui::vec2(7., 7.);
                    ui.visuals_mut().text_edit_bg_color = Some(colors.soft);
                    let legend = t(if self.selected.is_some() {
                        "accountProfileEdit"
                    } else {
                        "accountProfileAdd"
                    });
                    ui.strong(format!(
                        "{} · {legend}",
                        crate::launcher::label(provider_index(&provider), lang)
                    ));
                    let mut submit = false;
                    let mut input = |ui: &mut Ui, widget: egui::TextEdit| {
                        let response = ui.add(widget);
                        if response.changed() {
                            self.error.clear()
                        }
                        submit |=
                            response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        response
                    };
                    ui.label(egui::RichText::new(t("accountProfileName")).size(11.));
                    let name = input(ui, controls::entry(&mut self.name, "").char_limit(80));
                    if std::mem::take(&mut self.focus_name) {
                        name.request_focus()
                    }
                    ui.label(egui::RichText::new(t("accountProfileBinary")).size(11.));
                    let hint = if path.is_empty() {
                        t("accountProfileBinaryDefault")
                    } else {
                        &path
                    };
                    input(ui, controls::entry(&mut self.binary_path, hint));
                    ui.label(
                        egui::RichText::new(format!("{} · {var}", t("accountProfileHome")))
                            .size(11.),
                    );
                    ui.horizontal(|ui| {
                        let width = (ui.available_width() - 144.).max(55.);
                        input(
                            ui,
                            controls::entry(
                                &mut self.home_path,
                                if provider == "codex" {
                                    "~/.codex-work"
                                } else {
                                    "~/.claude-work"
                                },
                            )
                            .desired_width(width),
                        );
                        if ui.button(t("accountProfileBrowse")).clicked()
                            && let Some(dir) = crate::workshop::folder()
                        {
                            self.home_path = dir.to_string_lossy().into_owned();
                        }
                    });
                    ui.label(
                        egui::RichText::new(t("accountProfileHomeHelp"))
                            .color(colors.muted)
                            .size(10.5),
                    );
                    self.executable_only = self.home_path.trim().is_empty();
                    profile_check(
                        ui,
                        &mut self.launcher_enabled,
                        t("accountProfileShowLauncher"),
                        colors,
                    );
                    ui.add_enabled_ui(!self.executable_only, |ui| {
                        let mut checked = !self.executable_only && self.limits_enabled;
                        if profile_check(ui, &mut checked, t("accountProfileShowUsage"), colors) {
                            self.limits_enabled = checked;
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        save = ui
                            .add(controls::action(t("accountProfileSave"), colors.accent))
                            .clicked()
                            || submit;
                        if ui.button(t("cancel")).clicked() {
                            self.drafting = false;
                            self.selected = None;
                            self.error.clear();
                            save = false;
                        }
                    });
                });
        } else if ui
            .add_enabled_ui(prefs[KEY].as_array().is_none_or(|a| a.len() < 64), |ui| {
                ui.add_sized(
                    [ui.available_width(), 33.],
                    controls::action(
                        tr(lang, "+ Add profile", "+ Добавить профиль"),
                        colors.accent,
                    ),
                )
            })
            .inner
            .clicked()
        {
            *self = Self {
                provider,
                drafting: true,
                focus_name: true,
                executable_only: true,
                launcher_enabled: true,
                limits_enabled: true,
                ..Default::default()
            };
        }
        let mut saved = false;
        if save {
            self.error.clear();
            let id = self
                .selected
                .clone()
                .unwrap_or_else(|| format!("account-{}", chrono::Utc::now().timestamp_micros()));
            match profile_from_editor(self, id.clone()) {
                Ok(profile) => {
                    saved = update_profile(prefs, &id, Some(profile));
                    if saved {
                        self.selected = None;
                        self.drafting = false;
                        self.rescan = true
                    } else {
                        self.error = t("settingsFailed").into()
                    }
                }
                Err(_) => self.error = t("accountProfileInvalid").into(),
            }
        }
        if !self.error.is_empty() {
            ui.colored_label(egui::Color32::LIGHT_RED, &self.error);
        }
        changed || saved
    }
}

pub fn configured_cli(p: &Value, provider: &str) -> (bool, bool) {
    if !matches!(provider, "codex" | "claude") {
        return (false, false);
    }
    read_profiles(p)
        .iter()
        .filter(|a| a.provider == provider && !a.binary_path.is_empty())
        .fold((false, false), |(launch, limits), a| {
            (launch || a.launcher_enabled, limits || a.limits_enabled)
        })
}
pub fn has_profiles(p: &Value, provider: &str) -> bool {
    read_profiles(p)
        .iter()
        .any(|a| a.launcher_enabled && a.provider == provider)
}
pub fn choose(ui: &mut Ui, prefs: &Value, provider: &str, selected: &mut String, lang: usize) {
    let profiles = read_profiles(prefs);
    crate::fonts::ensure(ui.ctx(), profiles.iter().flat_map(|p| p.name.chars()));
    let eligible: Vec<_> = profiles
        .iter()
        .filter(|p| p.provider == provider && p.launcher_enabled)
        .collect();
    egui::ComboBox::from_id_salt(("account-profile", provider))
        .selected_text(
            eligible
                .iter()
                .find(|p| p.id == *selected)
                .map(|p| p.name.as_str())
                .unwrap_or_else(|| {
                    if selected.is_empty() {
                        tr(lang, "Default account", "Аккаунт по умолчанию")
                    } else {
                        tr(lang, "Unavailable account", "Аккаунт недоступен")
                    }
                }),
        )
        .show_ui(ui, |ui| {
            ui.selectable_value(
                selected,
                String::new(),
                tr(lang, "Default account", "Аккаунт по умолчанию"),
            );
            for p in eligible {
                ui.selectable_value(selected, p.id.clone(), &p.name);
            }
        });
}

pub fn resolve(
    prefs: &Value,
    provider: &str,
    id: &str,
) -> Result<(Option<PathBuf>, Option<PathBuf>), String> {
    if id.is_empty() {
        return Ok((None, None));
    }
    let p = read_profiles(prefs)
        .into_iter()
        .find(|p| p.id == id && p.provider == provider && p.launcher_enabled)
        .ok_or_else(|| "Invalid or unavailable account profile".to_owned())?;
    let binary = if p.binary_path.is_empty() {
        None
    } else {
        Some(PathBuf::from(p.binary_path))
    };
    let home = if p.executable_only || p.home_path.is_empty() {
        None
    } else {
        Some(PathBuf::from(p.home_path))
    };
    Ok((binary, home))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_profiles_do_not_hide_valid_rows() {
        let valid = json!({"id":"work","provider":"codex","name":"Work","homePath":"~/work"});
        let mut prefs = json!({"agentAccountProfiles":[{"id":"work","name":"broken","provider":"codex"},valid]});
        assert_eq!(read_profiles(&prefs).len(), 1);
        assert!(update_profile(&mut prefs, "work", None));
        assert!(read_profiles(&prefs).is_empty());
    }
    #[test]
    fn importing_a_profile_respects_an_existing_trimmed_id() {
        let mut prefs =
            json!({"agentAccountProfiles":[{"id":" work ","name":"keep","provider":"future"}]});
        let original = prefs.clone();
        inherit(
            &mut prefs,
            &json!({"agentAccountProfiles":[{"id":"work","name":"new","provider":"codex","homePath":"~/other"}]}),
        );
        assert_eq!(prefs, original);
    }
    #[test]
    fn resolve_validates_and_returns_only_metadata_paths() {
        let prefs = json!({"agentAccountProfiles":[{"id":"p1","name":"Work","provider":"codex","homePath":"~/work","binaryPath":"/opt/codex"}]});
        assert_eq!(
            resolve(&prefs, "codex", "p1").unwrap(),
            (
                Some(PathBuf::from("/opt/codex")),
                Some(PathBuf::from("~/work"))
            )
        );
        assert_eq!(resolve(&prefs, "codex", "").unwrap(), (None, None));
        assert!(resolve(&prefs, "claude", "p1").is_err());
    }
    #[test]
    fn editing_a_profile_preserves_other_versions_and_companion_settings() {
        let other = json!({"id":"opaque","provider":"future","name":"Other","homePath":"~/unused","extended":[3,7]});
        let mut prefs = json!({"agentAccountProfiles":[other,{"id":"work","provider":"codex","name":"Work","homePath":"~/profile","feature":"keep"}],"locale":"en"});
        let edit = Editor {
            provider: "codex".into(),
            name: "Work edited".into(),
            binary_path: "~/bin/codex".into(),
            executable_only: true,
            limits_enabled: true,
            launcher_enabled: true,
            ..Default::default()
        };
        let p = profile_from_editor(&edit, "work".into()).unwrap();
        assert!(update_profile(&mut prefs, "work", Some(p)));
        assert_eq!(prefs[KEY][0], other);
        assert_eq!(prefs[KEY][1]["feature"], "keep");
        assert_eq!(prefs[KEY][1]["limitsEnabled"], false);
        assert_eq!(
            resolve(&prefs, "codex", "work").unwrap(),
            (Some(PathBuf::from("~/bin/codex")), None)
        );
        let p = profile_from_editor(
            &Editor {
                home_path: "~/profile".into(),
                binary_path: String::new(),
                executable_only: false,
                ..edit
            },
            "work".into(),
        )
        .unwrap();
        assert!(update_profile(&mut prefs, "work", Some(p)));
        assert!(
            prefs[KEY][1].get("binaryPath").is_none()
                && prefs[KEY][1].get("executableOnly").is_none()
        );
        assert_eq!(
            resolve(&prefs, "codex", "work").unwrap(),
            (None, Some(PathBuf::from("~/profile")))
        );
        assert!(update_profile(&mut prefs, "work", None));
        assert_eq!(prefs[KEY], json!([other]));
        assert_eq!(prefs["locale"], "en");
    }
    #[test]
    fn rejects_invalid_paths_and_ids() {
        assert!(!valid_path("relative/path"));
        assert!(valid_path("~/profile"));
        assert!(!valid_id("../bad"));
    }
}
