#[path = "font_picker.rs"]
mod font_picker;
use eframe::egui::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::LazyLock};

type Pair = [String; 2];
static WORDS: LazyLock<HashMap<String, Pair>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../assets/i18n.json")).unwrap());
static INDEX: LazyLock<Vec<Entry>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../assets/settings.json")).unwrap());
pub const SECTIONS: [&str; 10] = [
    "general",
    "appearance",
    "controls",
    "keyboardShortcuts",
    "agents",
    "browser",
    "devices",
    "plugins",
    "mascots",
    "about",
];
pub fn text(key: &str, l: usize) -> &str {
    WORDS.get(key).map_or(key, |t| t[l].as_str())
}
#[derive(Deserialize)]
struct Entry {
    section: String,
    group: Pair,
    name: Pair,
    #[serde(default)]
    label: String,
    #[serde(default)]
    subtab: String,
    #[serde(default)]
    expert: bool,
    #[serde(default)]
    description: Pair,
    #[serde(default)]
    keywords: Vec<String>,
}
impl Entry {
    fn matches(&self, q: &str) -> bool {
        let s = self
            .group
            .iter()
            .chain(&self.name)
            .chain(&self.description)
            .chain(&self.keywords)
            .map(|s| s.to_lowercase())
            .collect::<Vec<_>>()
            .join(" ");
        q.to_lowercase()
            .split_whitespace()
            .all(|word| s.contains(word))
    }
    fn key(&self) -> &str {
        match self.label.as_str() {
            "expertSettings" => "expertSettingsEnabled",
            "language" => "locale",
            "openAniOs" => "openAniOsEnabled",
            "terminalSessionRestore" => "sessionRestoreMode",
            "canvasPattern" => "pattern",
            "shortcutHints" => "showShortcutHints",
            "attentionQueue" => "attentionQueueVisible",
            "agentChatHistory" => "agentChatHistoryVisible",
            "homeColors" => "homeAccentPreset",
            "homeCustomColors" => "homeAccentColors",
            "sessionRowColors" => "sessionRowColorMode",
            "terminalBordersAndThemes" => "terminalBorderSkin",
            "terminalWheelDirection" => "invertTerminalWheel",
            "canvasWheelDirection" => "invertCanvasWheel",
            "canvasWheelCapture" => "canvasWheelCaptureMode",
            "baseProtection" => "baseProtectionEnabled",
            "agentCliOverrides" => "providerCliOverrides",
            "claudeCodeMcp" => "claudeCodeMcpEnabled",
            "grokAcp" => "grokAcpEnabled",
            "kimiAcp" => "kimiAcpEnabled",
            "browserAgentPresence" => "browserShowAgentPresence",
            "quickLauncher" => "radialLauncherEnabled",
            "homeZoneAgentsAndLimits" => "homeLauncherProviders",
            v => v,
        }
    }
}
pub fn platform(os: &str) -> Value {
    let profiles: Value = serde_json::from_str(include_str!("../assets/platforms.json")).unwrap();
    profiles[os].clone()
}
// Match SettingsStore.createDefaults before applying any saved language choice.
#[cfg(not(windows))]
fn locale_tag(language: &str) -> &'static str {
    if language
        .get(..2)
        .is_some_and(|s| s.eq_ignore_ascii_case("ru"))
    {
        "ru"
    } else {
        "en"
    }
}
#[cfg(target_os = "macos")]
pub(crate) fn initial_locale() -> &'static str {
    objc2_foundation::NSLocale::preferredLanguages()
        .firstObject()
        .map_or("en", |s| locale_tag(&s.to_string()))
}
#[cfg(windows)]
pub(crate) fn initial_locale() -> &'static str {
    use windows_sys::Win32::{
        Globalization::GetUserDefaultUILanguage, System::SystemServices::LANG_RUSSIAN,
    };
    // PRIMARYLANGID is the low ten bits of a LANGID.
    let id = unsafe { GetUserDefaultUILanguage() };
    if u32::from(id & 0x03ff) == LANG_RUSSIAN {
        "ru"
    } else {
        "en"
    }
}
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn initial_locale() -> &'static str {
    unix_locale(|k| std::env::var(k).ok())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn unix_locale(get: impl Fn(&str) -> Option<String>) -> &'static str {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(&get)
        .find(|s| !s.is_empty());
    if matches!(locale.as_deref(), Some("C" | "POSIX")) {
        return "en";
    }
    get("LANGUAGE")
        .filter(|s| !s.is_empty())
        .or(locale)
        .map_or("en", |s| locale_tag(&s))
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn posix_locale_overrides_language_list() {
    for (locale, want) in [("C", "en"), ("POSIX", "en"), ("en_US.UTF-8", "ru")] {
        assert_eq!(
            unix_locale(|k| match k {
                "LC_ALL" => Some(locale.into()),
                "LANGUAGE" => Some("ru:en".into()),
                _ => None,
            }),
            want
        );
    }
}
pub fn defaults() -> Value {
    let mut prefs: Value = serde_json::from_str(include_str!("../assets/defaults.json")).unwrap();
    let os = if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    prefs
        .as_object_mut()
        .unwrap()
        .extend(platform(os).as_object().unwrap().clone());
    prefs
}
pub fn original_dir() -> Option<std::path::PathBuf> {
    Some(directories::BaseDirs::new()?.config_dir().join("canvastty"))
}
pub fn inherit(prefs: &mut Value, source: &Value) {
    crate::accounts::inherit(prefs, source);
    crate::api_profiles::inherit(prefs, source);
    for key in ["homeClockFont", "homeTime", "appearanceFont"] {
        if !source[key].is_null() {
            prefs[key] = source[key].clone()
        }
    }
    for (key, value) in prefs.as_object_mut().unwrap() {
        if matches!(
            key.as_str(),
            "agentAccountProfiles"
                | "apiProfiles"
                | "containerTargets"
                | "browserCanvas"
                | "providerCliOverrides"
                | "pluginCanvas"
                | "fileCards"
                | "stickyNotes"
                | "projectHistory"
                | "mediaPath"
                | "acknowledgedDangerousProfiles"
                | "defaultLaunchProfiles"
                | "defaultLaunchProfile"
                | "agentControlEnabled"
                | "claudeCodeMcpEnabled"
                | "browserSitePermissions"
        ) {
            continue;
        }
        let old = &source[key];
        if !old.is_null() && std::mem::discriminant(old) == std::mem::discriminant(value) {
            *value = old.clone()
        }
    }
}
fn option_label(key: &str, l: usize) -> &str {
    match key {
        "ru" => "Русский",
        "en" => "English",
        "classic" => ["Классика", "Classic"][l],
        "atelier" => ["Ателье", "Atelier"][l],
        "signal" => ["Сигнал", "Signal"][l],
        "greenhouse" => ["Оранжерея", "Greenhouse"][l],
        "midnight" => ["Полночь", "Midnight"][l],
        "warm" => ["Тёплая", "Warm"][l],
        "cool" => ["Холодная", "Cool"][l],
        "mono" => ["Монохром", "Monochrome"][l],
        "custom" => ["Свой вариант", "Custom"][l],
        "new" => ["Новый", "New"][l],
        "minimal" => text("terminalSkinDetailMinimal", l),
        "detailed" => text("terminalSkinDetailDetailed", l),
        "master" => ["Максимальная", "Master"][l],
        "click" => text("minimapInteractionClick", l),
        "drag" => text("minimapInteractionDrag", l),
        "always" => text("on", l),
        "key" => text("canvasWheelCaptureKey", l),
        "hover" => ["Наведение", "Hover"][l],
        "current" => ["Текущий", "Current"][l],
        "all" => ["Все", "All"][l],
        "filtered" => ["Отфильтрованные", "Filtered"][l],
        "monochrome" => text("sessionRowColorsMonochrome", l),
        "status" => text("sessionRowColorsByStatus", l),
        "readOnly" => ["Только чтение", "Read only"][l],
        "cover" => text("cover", l),
        "contain" => text("contain", l),
        "sand" => text("canvasColorSand", l),
        "mist" => text("canvasColorMist", l),
        "rose" => text("canvasColorRose", l),
        "slate" => text("canvasColorSlate", l),
        "left" => text("systemWindowPositionLeft", l),
        "center" => text("systemWindowPositionCenter", l),
        "right" => text("systemWindowPositionRight", l),
        "continue" => ["Продолжать", "Continue"][l],
        "reopen" => ["Открывать заново", "Reopen"][l],
        "top-left" => text("topLeft", l),
        "bottom-left" => text("bottomLeft", l),
        "top-right" => text("topRight", l),
        "bottom-right" => text("bottomRight", l),
        _ => text(key, l),
    }
}
pub(crate) fn options(key: &str) -> &'static [&'static str] {
    match key {
        "locale" => &["ru", "en"],
        "agentChatHistoryExpandMode" => &["click", "hover"],
        "agentChatHistorySearchAgents" => &["current", "all"],
        "agentChatHistorySearchSessions" => &["filtered", "all"],
        "sessionRestoreMode" => &["off", "reopen", "continue"],
        "palette" => &["sage", "lilac", "night"],
        "canvasColor" => &["sage", "lilac", "night", "sand", "mist", "rose", "slate"],
        "pattern" => &["dots", "grid", "waves", "diagonal", "rings", "none"],
        "homeAccentPreset" => &["classic", "warm", "cool", "mono", "custom"],
        "sessionRowColorMode" => &["status", "monochrome"],
        "appSkin" => &["classic", "atelier", "signal", "greenhouse", "midnight"],
        "homeClockDesign" => &["classic", "new"],
        "terminalSkinDetail" => &["minimal", "detailed"],
        "hoverFocusSpeed" | "edgePanSpeed" | "zoomSensitivity" => &["slow", "normal", "fast"],
        "focusActivation" => &["off", "single", "double"],
        "terminalLinkOpenMode" => &["canvas", "external", "ask"],
        "canvasWheelCaptureMode" => &["off", "always", "key"],
        "canvasNavigationOverride" => &["Alt", "Ctrl", "Meta", "Shift"],
        "minimapInteractionMode" => &["click", "drag"],
        "keyboardPreset" => &["macos", "windows", "linux", "custom"],
        "systemWindowPosition" => &["center", "left", "right"],
        k if k.ends_with("Placement") => &["top-left", "top-right", "bottom-left", "bottom-right"],
        _ => &[],
    }
}
fn tabs(section: &str) -> &'static [(&'static str, &'static str)] {
    match section {
        "appearance" => &[
            ("theme", "appearanceTabTheme"),
            ("terminals", "appearanceTabTerminals"),
            ("interface", "appearanceTabInterface"),
            ("home", "appearanceTabHome"),
        ],
        "agents" => &[
            ("launch", "agentsTabLaunch"),
            ("launchers", "agentsTabLaunchers"),
            ("integrations", "agentsTabIntegrations"),
        ],
        "browser" => &[
            ("general", "general"),
            ("permissions", "browserSitePermissions"),
        ],
        "devices" => &[
            ("canvasLink", "canvasLink"),
            ("evenG2", "devicesTabEvenG2"),
            ("webCompanion", "webCompanion"),
        ],
        _ => &[],
    }
}

#[derive(Default)]
pub struct Panel {
    pub(crate) about: crate::about::About,
    pub(crate) borders: crate::border::Picker,
    pub devices: crate::devices::Devices,
    pub suspend: bool,
    pub plain: bool,
    pub companion: Option<crate::companion::Route>,
    pub keyboard: crate::shortcuts::Editor,
    pub api: crate::api_profiles::Editor,
    site: String,
    pub backgrounds: crate::background::Editor,
    pub plugins: crate::plugins::Editor,
    pub mascot: crate::mascot::Creator,
    pub workshop: Option<usize>,
    pub open: bool,
    pub edit_home: bool,
    pub reset_avatar: bool,
    pub(crate) entered: bool,
    accounts: crate::accounts::Editor,
    section: usize,
    tab: String,
    query: String,
    query_row: usize,
    target: Option<usize>,
    history_target: bool,
    reveal: Option<(usize, f64)>,
    highlight: bool,
    pub import: bool,
    pub wizard: Option<u8>,
    pub presets: crate::presets::Presets,
    pub containers: bool,
    profiles: crate::container::Editor,
    pub clear_browser: bool,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub(crate) clearing: Option<crate::browser::storage::Clearing>,
    #[cfg(test)]
    pub rows: Vec<Rect>,
    pub(crate) detected: Vec<String>,
    disclosures: [bool; 6],
    fonts: Vec<String>,
    pub font_changed: bool,
    gallery_tab: usize,
}

impl Panel {
    #[cfg(feature = "visual-tests")]
    pub fn has_query(&self, text: &str) -> bool {
        self.query == text
    }
    #[cfg(feature = "visual-tests")]
    pub fn test_section(&mut self, n: usize) {
        self.open = true;
        self.section = n;
        self.tab.clear();
        self.target = None;
    }

    #[cfg(any(test, feature = "visual-tests"))]
    pub(crate) fn test_launchers(&mut self, index: usize) {
        self.open = true;
        self.section = 4;
        self.tab = "launchers".into();
        self.disclosures[3] = index == 1;
        self.disclosures[4] = index >= 2;
        if index == 3 {
            self.profiles.test_profile();
        }
        self.query.clear();
        self.target = None;
    }
    #[cfg(feature = "visual-tests")]
    pub fn test_deep(&mut self, name: &str) {
        let (page, tab) = match name {
            "account" | "account-new" | "home-agents" | "quick" => (4, "launch"),
            "modes" => (4, "launchers"),
            "secrets" | "api-profiles" | "api-edit" => (4, "integrations"),
            "frames-basic" | "frames-basic-live" => (1, "theme"),
            "frames" | "frames-live" | "frame-form" | "terminal" | "terminal-adjust"
            | "terminal-presets" => (1, "terminals"),
            "canvas-controls" | "canvas-packs" => (1, "theme"),
            "interface" => (1, "interface"),
            "homelayout" | "home-widgets" => (1, "home"),
            "canvaslink" => (6, "canvasLink"),
            "even" => (6, "evenG2"),
            "companion" => (6, "webCompanion"),
            "plugins" => (7, ""),
            "about" => (9, ""),
            _ => unreachable!(),
        };
        self.test_section(page);
        if matches!(name, "frames" | "frames-basic") {
            self.borders.close();
        }
        self.borders.review_live = name.starts_with("frames").then(|| name.ends_with("-live"));
        self.borders.creator = (name == "frame-form").then(Default::default);
        self.backgrounds.tab = match name {
            "terminal-adjust" => 1,
            "terminal-presets" => 2,
            _ => 0,
        };
        self.tab = tab.into();
        self.detected = vec!["—".into(); crate::APPS.len()];
        self.detected[1] = "codex".into();
        self.disclosures = [false; 6];
        if name == "account-new" {
            self.accounts.test_create();
        }
        if name == "plugins" {
            self.plugins.test_results();
        }
        self.test_scroll(name);
    }
    #[cfg(feature = "visual-tests")]
    pub fn test_scroll(&mut self, name: &str) {
        self.target = match name {
            "account" | "account-new" => Some(73),
            "home-agents" => Some(70),
            "quick" => Some(71),
            "modes" => Some(72),
            "secrets" => Some(81),
            "api-profiles" | "api-edit" => Some(82),
            "canvas-packs" => Some(20),
            "terminal" | "terminal-adjust" | "terminal-presets" => Some(26),
            "home-widgets" => Some(999),
            "canvas-controls" => INDEX.iter().position(|x| x.label == "windowTransparency"),
            _ => None,
        };
    }
    pub fn destination(&mut self, label: &str) {
        if let Some((i, item)) = INDEX
            .iter()
            .enumerate()
            .find(|(_, item)| item.label == label)
        {
            self.open = true;
            self.section = SECTIONS
                .iter()
                .position(|s| *s == item.section)
                .unwrap_or_default();
            self.tab = item.subtab.clone();
            self.history_target = label == "agentChatHistoryPlacement";
            self.target = Some(i);
            self.highlight = true;
            self.query.clear();
        }
    }
    pub(crate) fn scan(&mut self, prefs: &Value) {
        self.detected = crate::APPS
            .iter()
            .enumerate()
            .map(|(i, name)| {
                if !crate::agents::KINDS.contains(&i) {
                    return "—".into();
                }
                crate::workspace::provider_program(prefs, &name.to_ascii_lowercase(), None)
                    .map_or_else(|| "—".into(), |path| path.display().to_string())
            })
            .collect()
    }

    pub fn show(
        &mut self,
        ctx: &Context,
        w: &mut crate::Workspace,
        opacity: f32,
        mut sample: Option<crate::clock::ClockSample<'_>>,
    ) -> bool {
        let frame = sample.as_ref().map(|s| s.frame);
        let prefs = &mut w.prefs;
        let colors = crate::controls::palette(prefs);
        let l = usize::from(prefs["locale"] == "en");
        let expert = prefs["expertSettingsEnabled"] == true;
        let mut changed = false;
        let narrow = ctx.screen_rect().width() <= 760.;
        let compact = ctx.screen_rect().width() <= 480.;
        let searching = compact && !self.query.trim().is_empty();
        let icons = compact && !searching;
        let inset = if narrow { 46. } else { 56. };
        let size = (ctx.screen_rect().size()
            - vec2(inset, inset + 1. + crate::titlebar::height(ctx)))
        .clamp(vec2(260., 172.), vec2(1072., 890.));
        let sidebar = if searching {
            size.x
        } else if icons {
            44.
        } else if narrow {
            142.
        } else {
            181.
        };
        let side_offset = match prefs["systemWindowPosition"].as_str() {
            Some("left") => 18.,
            Some("right") => -18.,
            _ => 0.,
        };
        #[cfg(test)]
        self.rows.clear();
        let side = match prefs["systemWindowPosition"].as_str() {
            Some("left") => Align2::LEFT_CENTER,
            Some("right") => Align2::RIGHT_CENTER,
            _ => Align2::CENTER_CENTER,
        };
        let area = Modal::default_area("preferences".into())
            .fade_in(false)
            .interactable(self.open)
            .anchor(side, vec2(side_offset, crate::titlebar::height(ctx) * 0.5));
        let popup=Modal::new("preferences".into()).backdrop_color(Color32::TRANSPARENT).area(area).frame(Frame::new().fill(colors.base.gamma_multiply(opacity)).shadow(crate::controls::popup_shadow(prefs, opacity)).corner_radius(17.).inner_margin(10).stroke((1.,Color32::from_white_alpha(22).gamma_multiply(opacity)))).show(ctx,|ui|{
            ui.multiply_opacity(opacity);
            if !self.open {ui.visuals_mut().disabled_alpha=1.;ui.disable();}
            let origin=ui.cursor().min;
            ui.painter().rect_filled(Rect::from_min_size(origin-Vec2::splat(10.),vec2(sidebar+20.,size.y+20.)),if searching{CornerRadius::same(17)}else{CornerRadius{nw:15,sw:15,ne:0,se:0}},colors.rail);
            ui.visuals_mut().override_text_color=Some(colors.fg);
            ui.spacing_mut().button_padding=vec2(11.,6.);
            ui.spacing_mut().interact_size.y=30.;
            ui.spacing_mut().combo_height=285.;
            ui.set_min_size(size);
            ui.set_max_size(size);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    vec2(sidebar, size.y),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(sidebar);
                        let (row,_)=ui.allocate_exact_size(vec2(sidebar,43.),Sense::hover());
                        let center=if icons { row.center() } else { row.left_center()+vec2(20.,0.) };
                        ui.painter().rect_filled(Rect::from_center_size(center,Vec2::splat(24.)),7.,colors.soft);
                        crate::skin::glyph(ui.painter(),center,"gear",14.,colors.muted);
                        if !icons {
                            ui.painter().text(center+vec2(22.,0.),Align2::LEFT_CENTER,text("settings",l),crate::fonts::strong(15.5),colors.fg);
                        }
                        if searching {
                            let clear=Rect::from_center_size(row.right_center()-vec2(18.,0.),Vec2::splat(32.));
                            if ui.put(clear,crate::skin::glyph_button("close",text("settingsSearch",l),32.)).on_hover_text(["Очистить поиск","Clear search"][l]).clicked(){
                                self.query.clear();
                            }
                        }
                        let (r,_) = ui.allocate_exact_size(vec2(sidebar,34.),Sense::hover());
                        let search_id=Id::new("search-preferences");
                        let focused=ui.memory(|m|m.has_focus(search_id));
                        ui.painter().rect_filled(r,9.,colors.soft);
                        ui.painter().rect_stroke(r,9.,(1.,if focused{colors.accent}else{Color32::from_white_alpha(22)}),StrokeKind::Inside);
                        crate::skin::glyph(ui.painter(),if icons { r.center() }else{r.left_center()+vec2(15.,0.)},"find",13.,colors.muted);
                        let search=ui.put(Rect::from_min_max(r.min+vec2(if icons {5.}else{28.},5.),r.max-vec2(6.,5.)),TextEdit::singleline(&mut self.query)
                                .id(search_id).char_limit(160).frame(false).font(FontId::proportional(12.))
                            .hint_text(RichText::new(if icons {""} else {text("settingsSearch",l)}).color(colors.muted)))
                            .on_hover_text(text("settingsSearch",l));
                        if self.open && !self.entered && ui.is_visible() && search.enabled(){
                            if self.target.is_none(){ search.request_focus(); }
                            self.entered=true;
                        }
                        if search.changed(){self.query_row=0;}
                        ui.add_space(7.);
                        let end=origin.y+size.y-if searching{0.}else{54.};
                        ScrollArea::vertical()
                            .max_height((end-ui.cursor().top()).max(1.))
                            .auto_shrink([false, false])
                            .id_salt("sections")
                            .show(ui, |ui| {
                                if self.query.trim().is_empty() {
                                    let origin=ui.cursor().min.to_vec2();
                                    let highlight=ui.painter().add(Shape::Noop);
                                    for (i, &section) in SECTIONS.iter().enumerate() {
                                        if !expert && matches!(i, 3 | 6 | 8) {
                                            continue;
                                        }
                                        let (row, res) = ui.allocate_exact_size(
                                            vec2(sidebar, 39.),
                                            Sense::click(),
                                        );
                                        #[cfg(test)]
                                        self.rows.push(row);
                                        let accent = if self.section == i {
                                            colors.accent
                                        } else {
                                            colors.soft
                                        };
                                        let foreground = if self.section == i {
                                            Color32::WHITE
                                        } else {
                                            colors.muted
                                        };
                                        let pen = ui
                                            .painter()
                                            .with_clip_rect(row.intersect(ui.clip_rect()));
                                        if self.section==i {
                                            let at=crate::easing::indicator(ctx,Id::new("settings-indicator"),row.translate(-origin),true);
                                            ui.painter().set(highlight,Shape::rect_filled(at.translate(origin),9.,colors.base));
                                        }else if res.hovered(){
                                            pen.rect_filled(row,9.,colors.soft.gamma_multiply(0.72));
                                        }
                                        let center = if icons { row.center() } else { row.left_center() + vec2(18., 0.) };
                                        pen.rect_filled(
                                            Rect::from_center_size(center, Vec2::splat(24.)),
                                            7.,
                                            accent,
                                        );
                                        crate::skin::glyph(
                                            &pen,
                                            center,
                                            [
                                                "app-window", "palette", "adjust", "wrench", "terminal",
                                                "globe", "bring-to-front", "blocks", "image-plus", "info",
                                            ][i],
                                            15.,
                                            if self.section == i {
                                                Color32::BLACK
                                            } else {
                                                foreground
                                            },
                                        );
                                        if icons {
                                            res.widget_info(||WidgetInfo::selected(WidgetType::Button,true,self.section==i,text(section,l)));
                                            res.clone().on_hover_text(text(section,l));
                                        }else{
                                        pen.text(
                                            row.left_center() + vec2(40., 0.),
                                            Align2::LEFT_CENTER,
                                            text(section, l),
                                            crate::fonts::strong(12.),
                                            foreground,
                                        );
                                        }
                                        if res.clicked() {
                                            self.section = i;
                                            self.tab.clear();
                                            self.target = None
                                        }
                                    }
                                } else {
                                    let hits:Vec<_>=INDEX.iter().enumerate().filter(|(_,e)|e.matches(&self.query)).collect();
                                    if hits.is_empty(){ui.weak(text("settingsSearchEmpty",l));}
                                    self.query_row=self.query_row.min(hits.len().saturating_sub(1));
                                    let (up,down,enter)=ui.input(|i|(i.key_pressed(Key::ArrowUp),i.key_pressed(Key::ArrowDown),i.key_pressed(Key::Enter)));
                                    if focused&&up{self.query_row=self.query_row.saturating_sub(1)}
                                    if focused&&down&&self.query_row+1<hits.len(){self.query_row+=1}
                                    for (row,(i,e)) in hits.into_iter().enumerate(){
                                        let selected=self.query_row==row;
                                        let hit=ui.add_sized([sidebar,46.],Button::new(format!("{}\n{}",e.name[l],e.group[l])).wrap().selected(selected));
                                        if selected&&(up||down){hit.scroll_to_me(None);}
                                        if hit.clicked()||((focused||search.lost_focus())&&enter&&selected){
                                            self.section=SECTIONS.iter().position(|k|*k==e.section).unwrap_or(0);
                                            self.tab=e.subtab.clone();
                                            self.target=Some(i);
                                            self.highlight=true;
                                            if !expert && matches!(i,20|24|26|27) {
                                                self.gallery_tab=match i {20=>1,24=>0,_=>2};
                                                self.backgrounds.tab=0;
                                                self.target=Some(24);
                                            } else if e.expert&&!expert{prefs["expertSettingsEnabled"]=json!(true);changed=true;}
                                            self.query.clear();
                                            search.surrender_focus();
                                            break;
                                        }
                                    }
                                }
                            });
                        if searching{return;}
                        let r=Rect::from_min_size(pos2(origin.x,origin.y+size.y-48.),vec2(sidebar,48.));
                        ui.painter().rect_filled(r,9.,if expert{colors.accent.gamma_multiply(0.18)}else{colors.soft});
                        ui.painter().rect_stroke(r,9.,(1.,colors.accent.gamma_multiply(0.65)),StrokeKind::Inside);
                        let switch=ui.scope_builder(UiBuilder::new().max_rect(r.shrink2(vec2(if icons{0.}else{10.},6.))).layout(Layout::left_to_right(Align::Center)),|ui|{
                            if !icons {ui.allocate_ui_with_layout(vec2(sidebar-68.,36.),Layout::top_down(Align::Min),|ui|{
                                let label = text("expertSettings",l);
                                let words = label.replace(' ', "\n");
                                let font = crate::fonts::fit(ui.ctx(), &words, 11., sidebar-70.);
                                ui.set_width(sidebar-68.);
                                ui.label(RichText::new(label).font(font));
                            });}
                            if crate::appearance::switch(ui,prefs,"expertSettingsEnabled"){
                                changed=true;
                                if expert&&matches!(self.section,3|6|8){self.section=0;self.tab.clear();}
                            }
                        });
                        if icons {switch.response.on_hover_text(text("expertSettings",l));}
                    },
                );
                if searching{return;}
                ui.add_space(22.);
                ui.vertical(|ui| {
                    ui.set_width((size.x - sidebar - 40.).max(120.));
                    ui.add_space(1.);
                    let section = SECTIONS[self.section];
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(text("settings", l).to_uppercase())
                                .font(FontId::monospace(9.5))
                                .extra_letter_spacing(1.)
                                    .color(colors.muted),
                            );
                            ui.label(
                                RichText::new(text(section, l))
                                    .font(crate::fonts::strong(18.))
                                    .color(Color32::WHITE),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let (r,resp)=ui.allocate_exact_size(Vec2::splat(35.),Sense::click());
                            ui.painter().rect_filled(r,9.,colors.soft);
                            crate::skin::glyph(ui.painter(),r.center(),"close",14.,if resp.hovered(){colors.fg}else{colors.muted});
                            if resp.clicked() {
                                self.open = false
                            }
                        });
                    });
                    if self.tab.is_empty()
                        && let Some((v, _)) = tabs(section).first()
                    {
                        self.tab = (*v).into()
                    }
                    let has_tabs=expert&&!tabs(section).is_empty();
                    if has_tabs{
                        ui.add_space(8.);
                        let (rule,_)=ui.allocate_exact_size(vec2(ui.available_width(),1.),Sense::hover());
                        ui.painter().hline(rule.x_range(),rule.center().y,(1.,Color32::from_white_alpha(22)));
                        ui.add_space(5.);
                        ui.horizontal_wrapped(|ui| {
                            let options=tabs(section);
                            let labels:Vec<_>=options.iter().map(|(id,key)|if *id=="canvasLink"{"CanvasLink (Android)"}else{text(key,l)}).collect();
                            if let Some(n)=crate::controls::segments(ui,colors,&labels,options.iter().position(|(tab,_)|*tab==self.tab),labels.len()){
                                self.tab=options[n].0.into();self.target=None
                            }
                        });
                    }else{ui.add_space(9.)}
                    let (line,_)=ui.allocate_exact_size(vec2(ui.available_width(),1.),Sense::hover());
                    ui.painter().hline(line.x_range(),line.center().y,(1.,Color32::from_white_alpha(22)));
                    if self.target.is_none() && ui.input(|i|i.raw_scroll_delta!=Vec2::ZERO||i.pointer.any_pressed()||i.key_pressed(Key::Tab)){
                        self.reveal=None;
                    }
                    let column_width=ui.available_width();
                    ScrollArea::new([narrow,true])
                        .max_width(column_width)
                        .auto_shrink([false,true])
                        .id_salt((section, &self.tab))
                        .max_height((size.y - if has_tabs{105.}else{61.}).max(90.))
                        .show(ui, |ui| {
                            ui.set_width((column_width-10.).max(80.));
                            ui.add_space(10.);
                            if section=="devices"{
                                if self.tab=="webCompanion"{
                                    if let Some(route)=crate::companion::settings(ui,l,colors){self.companion=Some(route)}
                                }else{
                                    self.devices.controls(ui,&w.cards,prefs,self.tab=="canvasLink",l,&mut self.companion);
                                }
                                return;
                            }
                            if section=="about"{self.about.show(ui,prefs,l);return;}
                            if section=="plugins"{changed|=self.plugins.show(ui,&mut w.plugins,l,colors);return;}
                            if section=="agents"&&expert&&self.tab=="integrations" {
                                ui.label(RichText::new(text("agentHooks",l)).font(crate::fonts::strong(15.)));
                                ui.label(RichText::new(text("agentHooksDescription",l)).size(12.).color(colors.muted));
                                changed|=crate::controls::hook_row(ui,prefs,"agentLifecycleHooksEnabled",text("canvasTTYStatusHooks",l),text("canvasTTYStatusHooksDescription",l),l,colors);
                                ui.add_space(10.);
                                ui.strong("MCP/ACP");
                            }
                            for pos in 0..INDEX.len() {
                                let i = match pos {19=>20,20=>19,70=>73,71=>70,72=>71,73=>72,_=>pos};
                                let e=&INDEX[i];
                                if i==27|| e.label == "closeWindow" || e.label == "expertSettings"
                                    || (e.section != section&&!(section=="keyboardShortcuts"&&e.label=="keyboardPreset"))
                                    || e.label == section
                                    || (expert && !e.subtab.is_empty() && self.tab != e.subtab)
                                    || (!expert && e.expert && self.target != Some(i)
                                        && !(self.history_target && e.label.starts_with("agentChatHistory")))
                                {
                                    continue;
                                }
                                let k = e.key();
                                if k.starts_with("agentChatHistorySearch") && prefs["agentChatHistoryVisible"]!=true && self.target!=Some(i){continue;}
                                if k=="homeAccentColors"&&prefs["homeAccentPreset"]!="custom"&&self.target!=Some(i){continue}
                                if (k == "hoverFocusSpeed" && prefs["hoverFocus"] != true)
                                    || (k == "edgePanSpeed" && prefs["edgePan"] != true)
                                {
                                    continue;
                                }
                                let sought=self.target==Some(i)||i==26&&self.target==Some(27);
                                let group=ui.push_id(i, |ui| {
                                    let disclosure=match i{73=>Some(0),70=>Some(1),71=>Some(2),72=>Some(3),74=>Some(4),81=>Some(5),_=>None};
                                    if sought {
                                        if let Some(which)=disclosure{self.disclosures[which]=true;}
                                        self.target = None
                                    }
                                    ui.add_space(9.);
                                    if matches!(i,78..=80){
                                        let title=match i{78=>"Claude Code",79=>"Grok Build",_=>"Kimi"};
                                        changed|=crate::controls::hook_row(ui,prefs,k,title,&e.description[l],l,colors);
                                        if i==80{
                                            ui.add_space(12.);
                                            ui.label(RichText::new(text("optionalPluginHooks",l)).font(crate::fonts::strong(12.)));
                                            ui.label(RichText::new(text("optionalPluginHooksDescription",l)).size(11.).color(colors.muted));
                                            ui.label(RichText::new(text("pluginHookSecuritySummary",l)).size(11.).color(Color32::from_rgb(239,208,132)));
                                            #[cfg(any(not(target_os="linux"),feature="linux-webkit"))]
                                            if w.plugins.iter().any(crate::plugins::hooks::has_rows){
                                                for pack in &mut w.plugins {
                                                    changed|=self.plugins.hooks.show(ui,pack,l,colors);
                                                }
                                                ui.small(text("pluginHookActivationNote",l));
                                            }else{
                                                ui.small(text("noOptionalPluginHooks",l));
                                            }
                                            #[cfg(all(target_os="linux",not(feature="linux-webkit")))]
                                            ui.small(["Для хуков расширений нужна полная сборка.","Plugin hooks require the full build."][l]);
                                            ui.separator();
                                        }
                                        return;
                                    }
                                    if i==26 {
                                        changed|=self.backgrounds.show(ui,prefs,&w.cards,l,frame);
                                        return;
                                    }
                                    let mut amount=1.;let mut opacity=1.;
                                    if let Some(which)=disclosure{
                                        let open=&mut self.disclosures[which];
                                        let title=ui.horizontal(|ui|{
                                            let width=(ui.available_width()-128.).clamp(95.,556.);
                                            ui.allocate_ui_with_layout(vec2(width,1.),Layout::top_down(Align::Min),|ui|{
                                                ui.set_width(width);
                                                ui.label(RichText::new(&e.name[l]).font(crate::fonts::strong(12.5)));
                                                if !e.description[l].is_empty(){ui.label(RichText::new(&e.description[l]).size(10.5).color(colors.muted));}
                                            });
                                            let label=if *open{["СВЕРНУТЬ","COLLAPSE"][l]}else{["РАЗВЕРНУТЬ","EXPAND"][l]};
                                            let right=ui.available_rect_before_wrap().right();
                                            let (mut at,_)=ui.allocate_exact_size(vec2(110.,29.),Sense::hover());
                                            at=at.translate(vec2(right-at.right(),0.));
                                            let p=ui.painter();
                                            p.rect_filled(at,8.,colors.accent);
                                            p.text(at.center()-vec2(7.,0.),Align2::CENTER_CENTER,label,crate::fonts::strong(10.5),crate::BASE);
                                            let angle=crate::easing::state(ctx,ui.id().with("turn"),*open,0.24,crate::easing::expand)*std::f32::consts::PI;
                                            let rot=emath::Rot2::from_angle(angle);
                                            let at=at.right_center()-vec2(13.,0.);
                                            p.add(Shape::line([vec2(-3.,-1.5),vec2(0.,1.5),vec2(3.,-1.5)].map(|v|at+rot*v).to_vec(),(1.4,crate::BASE)));
                                        });
                                        let row=title.response.rect.with_max_x(ui.max_rect().right());
                                        let hit=ui.interact(row,ui.id().with("disclosure"),Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                                        hit.widget_info(||WidgetInfo::selected(WidgetType::Button,hit.enabled(),*open,&e.name[l]));
                                        if hit.clicked(){*open = !*open;}
                                        (amount,opacity)=crate::easing::disclosure(ctx,ui.id().with("open"),*open);
                                        ui.add_space(9.);
                                        if amount<=0.{ui.separator();return;}
                                    }
                                    let shortcut=crate::shortcuts::display(prefs["shortcuts"][if i==14{"momEntered"}else{"disableDesign"}].as_str().unwrap_or(""),cfg!(target_os="macos"));
                                    let mut controls = |ui: &mut Ui| {
                                        if matches!(i,14|15){
                                            let state=if i==14{&mut self.suspend}else{&mut self.plain};
                                            if let Some(n)=crate::controls::segments(ui,colors,&[["Включено","On"][l],["Выключено","Off"][l]],Some(usize::from(!*state)),2){
                                                *state=n==0;
                                            }
                                         }else if i==122{changed|=self.mascot.settings(ui,&mut w.mascots,l,colors)}else if matches!(k,"browserActivity"|"browserDownloads"){
                                            if k=="browserDownloads"&&w.cards.iter().chain(w.parked_browser.as_deref()).find(|c|c.kind==crate::BROWSER).is_some_and(|c|c.browser.show_downloads(ui,l,6)){return}
                                            let rows=if k=="browserDownloads"{Vec::new()}else{crate::browser::recent(ui.ctx(), l, false)};if rows.is_empty(){
                                                let empty=if k=="browserDownloads"{["Загрузок пока нет","No downloads yet"][l]}else{["Записей нет","No activity"][l]};
                                                Frame::new().fill(colors.soft).corner_radius(11.).show(ui,|ui|{ui.add_sized([ui.available_width(),45.],Label::new(RichText::new(empty).font(crate::fonts::strong(11.))));});
                                            }
                                            for row in rows{ui.small(row);}
                                        }else if k=="browserOverlapSnapshotFps"{
                                            let values=[0,1,3,6,12,24,30];
                                            if let Some(index)=crate::controls::segments(ui,colors,&["0","1","3","6","12","24","30"],values.iter().position(|n|prefs[k]==*n),3){
                                                prefs[k]=json!(values[index]);changed=true;
                                            }
                                        }else if k=="browserSitePermissions"{
                                            crate::browser::select_site(ui,&mut self.site,&w.cards,prefs,l);
                                        }else if let Some(perm)=crate::browser::permission_key(k){
                                            changed|=crate::browser::toggle_site(ui,&self.site,prefs,perm,l);
                                        }else if k=="browserData"{
                                            if ui.add(Button::new(RichText::new(text("browserDataClear",l)).font(crate::fonts::strong(11.5)).color(crate::BASE)).min_size(vec2(166.,34.)).corner_radius(7.).fill(colors.accent)).clicked(){self.clear_browser=true;self.open=false}
                                        }else if i==81{
                                            changed|=self.api.secrets(ui,prefs,l);
                                        }else if i==82{
                                            changed|=self.api.profiles(ui,prefs,l);
                                        }else if k=="baseProtectionEnabled"{
                                            changed|=crate::controls::bool_choice(ui,prefs,k,l);
                                            ui.weak(["Поддерживаются локальные Codex, Claude Code, OpenCode 2 и Qwen Code. Для других агентов запуск с защитой заблокирован. Это фильтр известных опасных операций. Изоляция ОС выбирается отдельно.","Local Codex, Claude Code, OpenCode 2 and Qwen Code only. Other protected launches are blocked. Filters known unsafe operations. OS isolation is a separate option."][l]);
                                        }else if k=="agentControlEnabled"{
                                            changed|=crate::controls::bool_choice(ui,prefs,k,l);
                                            ui.weak(["Для новых карточек Codex, Claude, Qwen, Kimi, OpenCode и Hermes. Каждый запуск и чтение вывода подтверждаются в приложении.","For new Codex, Claude, Qwen, Kimi, OpenCode and Hermes cards. Launch and output access require approval."][l]);
                                        }else if k=="orchestrationMaxDepth"{
                                            if let Some(v)=crate::controls::segments(ui,colors,&["1","2","3","4"],prefs[k].as_u64().map(|n|n.clamp(1,4)as usize-1),4){prefs[k]=json!(v+1);changed=true;}
                                        }else if k=="orchestrationMaxSubagents"{
                                            let n=prefs[k].as_u64().unwrap_or(8).clamp(1,32);
                                            let mut limits=vec![2,4,8,16,32,n];
                                            limits.sort_unstable();limits.dedup();
                                            let names=limits.iter().map(u64::to_string).collect::<Vec<_>>();
                                            let labels=names.iter().map(String::as_str).collect::<Vec<_>>();
                                            if let Some(index)=crate::controls::segments(ui,colors,&labels,limits.iter().position(|v|*v==n),limits.len()){
                                                prefs[k]=json!(limits[index]);changed=true;
                                            }
                                        }else if k=="agentIsolation"{
                                            if crate::isolation::available(){
                                                let enabled=prefs[k]=="on";
                                                if let Some(i)=crate::controls::segments(ui,colors,&[["Включено","On"][l],["Выключено","Off"][l]],Some(usize::from(!enabled)),2){
                                                    prefs[k]=json!(if i==0{"on"}else{"off"});changed=true
                                                }
                                                ui.weak(["Новые запуски. Запись в .git ограничена. Не заменяет хуки провайдера.","For new sessions. Git metadata writes restricted. Provider hooks are separate."][l]);
                                            }else{ui.weak(["Нет системного механизма изоляции","System isolation unavailable"][l]);}
                                        }else if matches!(i, 69 | 72) {
                                            changed |= crate::agents::defaults(ui, prefs, i == 72)
                                        } else if i == 74 {
                                            changed|=self.profiles.show(ui,&mut w.targets,prefs,&w.directory,false).0;
                                        } else if k == "quickStartTitle" {
                                            if ui
                                                .add(Button::new(RichText::new(text("quickStartLaunch",l)).font(crate::fonts::strong(11.5)).color(crate::BASE)).fill(colors.accent).corner_radius(7.).min_size(vec2(112.,28.)))
                                                .clicked()
                                            {
                                                self.wizard = Some(0);
                                                self.open = false
                                            }
                                        }else if i==3{
                                            changed|=self.presets.show(ui,&w.cards,prefs,&mut w.saved,l,colors);
                                        }else if k=="appSkin"{
                                            let choices=options(k);
                                            let labels=choices.iter().map(|name|option_label(name,l)).collect::<Vec<_>>();
                                            changed|=crate::appearance::skin_choices(ui,prefs,&labels,choices);
                                        }else if k=="terminalBorderSkin"{
                                            if !expert {
                                                let options=[["Рамки","Frames"][l],["Канвас","Canvas"][l],["Фоны терминала","Terminal backgrounds"][l]];
                                                if let Some(tab)=crate::controls::segments(ui,colors,&options,Some(self.gallery_tab),3){
                                                    self.gallery_tab=tab;
                                                }
                                                ui.add_space(8.);
                                            }
                                            changed|=match (expert,self.gallery_tab) {
                                                (false,1)=>self.backgrounds.canvas(ui,prefs,l,&mut self.workshop),
                                                (false,2)=>self.backgrounds.show(ui,prefs,&w.cards,l,frame),
                                                _=>self.borders.choices(ui,prefs,l,&mut self.backgrounds.downloads),
                                            };
                                        }else if k=="terminalEngine"{
                                            let x=prefs[k]=="xterm";
                                            let options=[text("terminalEngineGhostty",l),["xterm · совместимый","xterm · compatible"][l]];
                                            if let Some(index)=crate::controls::segments(ui,colors,&options,Some(usize::from(x)),2){
                                                prefs[k]=json!(if index==1{"xterm"}else{"ghostty"});changed=true;
                                            }
                                        }else if k=="windowTransparency"{
                                            changed|=crate::controls::transparency(ui,prefs,l)
                                        } else if matches!(k, "uiFont" | "monoFont") {
                                            changed|=self.font_picker(ui,prefs,k,l,colors);
                                        }else if i==20{
                                            changed|=self.backgrounds.canvas(ui,prefs,l,&mut self.workshop);
                                        }else if k=="agentCliDetection"{
                                            if ui.add(Button::new(RichText::new(["Обновить список CLI","Refresh CLI list"][l]).font(crate::fonts::strong(11.5)).color(crate::BASE)).fill(colors.accent).min_size(vec2(130.,28.)).corner_radius(7.)).clicked(){self.scan(prefs)}
                                            if !self.detected.is_empty(){ui.weak(format!("{} · {}",["Найдено","Detected"][l],self.detected.iter().filter(|s|s.as_str()!="—").count()));}
                                        }else if k=="providerCliOverrides"{
                                            if self.detected.is_empty(){self.scan(prefs)}
                                            let edited=self.accounts.show(ui,prefs,l,&self.detected);
                                            if self.accounts.rescan{self.scan(prefs);}
                                            changed|=edited;
                                        }else if k=="radialLauncherEnabled"{
                                            if self.detected.is_empty(){self.scan(prefs)}
                                            changed|=crate::agents::launcher_editor(ui,prefs,l,&self.detected,&w.targets)
                                        }else if k=="terminalPadding"{
                                            changed|=crate::controls::terminal_padding(ui,prefs,l,colors,false);
                                        }else if k=="uiScale"{
                                            let mut val=prefs[k].as_f64().unwrap_or(1.);
                                            let label=format!("{val:.2}×");
                                            if crate::controls::slider(ui,&mut val,0.85..=1.25,0.05,&label,colors).changed(){
                                                prefs[k]=json!(val);changed=true;
                                            }
                                        } else if k=="homeLauncherProviders"{
                                            if self.detected.is_empty(){self.scan(prefs)}
                                            changed|=crate::agents::home_choices(ui,prefs,l,&self.detected,&w.targets)
                                        } else if k == "homeAccentColors" {
                                            ui.horizontal(|ui| {
                                                for key in [
                                                    "clock", "launcher", "browser", "settings",
                                                    "media",
                                                ] {
                                                    if let Some(mut c) = prefs[k][key]
                                                        .as_str()
                                                        .and_then(|v| Color32::from_hex(v).ok())
                                                        && ui
                                                            .color_edit_button_srgba(&mut c)
                                                            .changed()
                                                    {
                                                        prefs[k][key] = json!(c.to_hex());
                                                        prefs["homeAccentPreset"] = json!("custom");
                                                        changed = true
                                                    }
                                                }
                                            });
                                        }else if !options(k).is_empty(){
                                            let choices=options(k);let labels:Vec<_>=choices.iter().map(|v|match(k,*v){
                                                ("agentChatHistoryExpandMode","click")=>text("agentChatHistoryExpandClick",l),
                                                ("agentChatHistoryExpandMode","hover")=>text("agentChatHistoryExpandHover",l),
                                                ("agentChatHistorySearchAgents","current")=>text("agentChatHistorySearchCurrentAgent",l),
                                                ("agentChatHistorySearchAgents","all")=>text("agentChatHistorySearchAllAgents",l),
                                                ("agentChatHistorySearchSessions","filtered")=>text("agentChatHistorySearchFiltered",l),
                                                ("agentChatHistorySearchSessions","all")=>text("agentChatHistoryActivityAll",l),
                                                ("sessionRestoreMode","off")=>text("doNotSave",l),("sessionRestoreMode","reopen")=>text("sessionRestoreReopen",l),("sessionRestoreMode","continue")=>text("sessionRestoreContinue",l),
                                                ("homeClockDesign","classic")=>["Старый","Classic"][l],
                                                ("homeClockDesign","new")=>["Новый","New"][l],
                                                ("systemWindowPosition","center")=>text("systemWindowPositionCenter",l),
                                                ("terminalLinkOpenMode","canvas")=>"CanvasTTY",("terminalLinkOpenMode","ask")=>["Спрашивать","Ask"][l],
                                                ("terminalLinkOpenMode","external")=>["Внешний браузер","External browser"][l],
                                                ("keyboardPreset","macos")=>"macOS",("keyboardPreset","windows")=>"Windows",("keyboardPreset","linux")=>"Linux",("keyboardPreset","custom")=>text("keyboardCustom",l),
                                                _=>option_label(v,l)}).collect();
                                            let active=choices.iter().position(|s|prefs[k]==*s);
                                            let selected=if k=="homeAccentPreset"{crate::home::swatches(ui,prefs,l,choices,active)}else if k=="canvasColor"{crate::controls::swatches(ui,choices,&labels,colors,active)}else{crate::controls::segments(ui,colors,&labels,active,if k.ends_with("Placement"){2}else if choices.len()==4{4}else{3})};
                                            if let Some(n)=selected{
                                                let v=choices[n];prefs[k]=json!(v);changed=true;
                                                if k=="keyboardPreset"{crate::shortcuts::preset(prefs,v);self.keyboard=Default::default();}
                                            }
                                        } else if prefs[k].is_boolean()
                                            && matches!(
                                                k,
                                                "expertSettingsEnabled"
                                                    | "browserAgentAccess"| "browserShowAgentPresence"| "browserRestoreTabs"| "browserPauseHiddenTabs"
                                                    | "edgePan"
                                                    | "persistCanvasRegions"
                                                    | "persistStickyNotes" | "persistMaterials" | "openAniOsEnabled"
                                                    | "confirmCloseWindow"
                                                    | "attentionQueueVisible" | "attentionNotifications"| "agentChatHistoryVisible"| "showShortcutHints"
                                                    | "hoverFocus"
                                                    | "snapToGrid"
                                                    | "useScrollWheelToZoom"
                                                    | "invertTerminalWheel"
                                                    | "invertCanvasWheel"
                                                    | "copyOnSelect"
                                            )
                                        {
                                            changed |= crate::controls::bool_choice(ui,prefs,k,l);
                                        } else {
                                            #[cfg(test)]
                                            panic!("Missing control {i} {} {}",e.section,e.name[0]);
                                            #[cfg(not(test))]
                                            ui.weak(
                                                ["Пока недоступно в Rust", "Unavailable in Rust"]
                                                    [l],
                                            );
                                        }
                                    };
                                    let copy = |ui: &mut Ui| {
                                        ui.label(
                                            RichText::new(&e.name[l])
                                                .font(crate::fonts::strong(12.))
                                                .color(Color32::WHITE),
                                        );
                                        if k=="terminalEngine"{
                                            ui.label(RichText::new(["Ghostty обрабатывает вывод через libghostty-vt и рисует символы на GPU. Совместимый режим xterm использует сетку Alacritty.","Ghostty uses libghostty-vt to interpret output and draws glyphs on the GPU. The xterm compatibility mode uses the Alacritty grid."][l]).size(11.).color(colors.muted));
                                        }else if matches!(i,14|15){
                                            let label=if i==14{"hideBackgroundsDescription"}else{"disableDesignDescription"};
                                            ui.label(RichText::new(format!("{} {}",text(label,l),shortcut)).size(11.).color(colors.muted));
                                        }else if !e.description[l].is_empty() && k!="quickStartTitle" {
                                            ui.label(
                                                RichText::new(&e.description[l])
                                                    .size(10.25)
                                                    .line_height(Some(14.7))
                                                    .color(colors.muted),
                                            );
                                        }
                                    };
                                    let width = ui.available_width();
                                    if matches!(k,"terminalBorderSkin"|"appSkin"){
                                        copy(ui);
                                        ui.add_space(8.);
                                        controls(ui)
                                    }else if disclosure.is_some(){
                                        let id=ui.id().with("content-height");
                                        let body=ui.available_rect_before_wrap();
                                        let previous=ctx.data(|d|d.get_temp::<f32>(id)).unwrap_or(80.);
                                        let mut child=ui.new_child(UiBuilder::new().id_salt("expanded").max_rect(body).layout(Layout::top_down(Align::Min)));
                                        if amount<1. {
                                            child.set_clip_rect(ui.clip_rect().intersect(body.with_max_y(body.top()+amount*previous)));
                                            child.multiply_opacity(opacity);
                                        }
                                        controls(&mut child);
                                        let height=child.min_rect().height().max(0.);
                                        if (previous-height).abs()>0.1 {ctx.data_mut(|d|d.insert_temp(id,height));}
                                        ui.add_space(height*amount);
                                    }else if ctx.screen_rect().width()>760. && width > 430. && !matches!(k,"attentionQueuePlacement"|"agentChatHistoryPlacement") && !matches!(i,3|19|20|26|27|66|70|73|81|82|122) {
                                        let heights=ui.id().with("setting-columns");
                                        let difference=ui.data(|d|d.get_temp::<f32>(heights)).unwrap_or_default();
                                        ui.horizontal_top(|ui| {
                                            ui.spacing_mut().item_spacing.x=17.5;
                                            let first=(width-17.5)*0.39;
                                            let left=ui.vertical(|ui|{
                                                ui.set_width(first);
                                                ui.add_space((-difference/2.).max(0.));
                                                let start=ui.cursor().top();
                                                copy(ui);
                                                ui.min_rect().bottom()-start
                                            }).inner;
                                            let right=ui.vertical(|ui|{
                                                ui.set_width(width-first-17.5);
                                                ui.add_space((difference/2.).max(0.));
                                                let start=ui.cursor().top();
                                                controls(ui);
                                                ui.min_rect().bottom()-start
                                            }).inner;
                                            if (difference-(left-right)).abs()>1.{
                                                ui.data_mut(|d|d.insert_temp(heights,left-right));
                                                ctx.request_repaint();
                                            }
                                        });
                                    } else {
                                        copy(ui);
                                        ui.add_space(6.);
                                        controls(ui)
                                    }
                                    ui.add_space(9.);
                                    let (line,_) = ui.allocate_exact_size(vec2(ui.available_width(),1.),Sense::hover());
                                    ui.painter().hline(line.x_range(),line.center().y,(1.,Color32::from_white_alpha(22)));
                                });
                                let rect=group.response.rect;
                                // Search can enable expert mode and reorder the preceding controls on the next frame.
                                let focus_id=Id::new(("settings-search-target",i));
                                if sought{
                                    // An expanding section and a collapsing neighbour both move the scroll target.
                                    self.reveal=Some((i,ui.input(|r|r.time)+0.31));
                                    if std::mem::take(&mut self.highlight){ui.memory_mut(|m|m.request_focus(focus_id));}
                                }
                                let focused=ui.memory(|m|m.has_focus(focus_id));
                                if let Some((_,until))=self.reveal.filter(|(item,_)|*item==i){
                                    let left=until-ui.input(|r|r.time);
                                    if sought||left<=0.{
                                        let align=if focused&&rect.height()<ui.clip_rect().height(){Align::Center}else{Align::Min};
                                        let scroll=if align==Align::Min&&matches!(i,70..=74|81){rect.with_min_y((rect.top()+18.).min(rect.bottom()))}else{rect};
                                        ui.scroll_to_rect_animation(scroll,Some(align),style::ScrollAnimation::none());
                                    }
                                    if left<=0.{self.reveal=None}else{ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));}
                                }
                                if focused{
                                    ui.interact(rect,focus_id,Sense::focusable_noninteractive()).widget_info(||WidgetInfo::labeled(WidgetType::Label,true,&e.name[l]));
                                    ui.painter().rect_stroke(rect.shrink2(vec2(0.,3.)),8.,(1.,colors.accent),StrokeKind::Inside);
                                }
                            }
                            if section=="appearance"&&(!expert||self.tab=="home"){
                                changed|=crate::clock::clock_appearance(ui,prefs,l,sample.as_mut(),&mut self.workshop);
                                ui.separator();
                                ui.horizontal(|ui|{
                                    ui.add_sized([ui.available_width()*0.39,32.],Label::new(RichText::new(["Фон аватарки","Avatar background"][l]).font(crate::fonts::strong(12.5))).halign(Align::Min));
                                    if ui.add_enabled(!prefs["homeAvatarWallpaper"].is_null()||prefs["mediaPath"].is_string(),crate::controls::action(["Сбросить","Reset"][l],colors.accent)).clicked(){
                                        self.reset_avatar=true;
                                        prefs["homeAvatarWallpaper"]=Value::Null;
                                        prefs["mediaPath"]=Value::Null;
                                        changed=true;
                                    }
                                });
                                ui.separator();
                                #[cfg(feature="visual-tests")]
                                if self.target==Some(999){ui.scroll_to_cursor(Some(Align::Min));self.target=None}
                                changed|=crate::home::editor(ui,prefs,l,&w.plugins,&mut self.edit_home);
                            }
                            if section=="keyboardShortcuts"{changed|=self.keyboard.show(ui,prefs,l);}
                        });
                });
            });
        });
        if self.borders.creator.is_some() {
            if self.borders.dialog(ctx, prefs, l) {
                changed = true;
                self.backgrounds.close();
            }
        } else if popup.should_close() {
            self.open = false
        }
        if !self.open || self.section != 1 || (expert && self.tab != "interface") {
            self.history_target = false;
        }
        if !self.open || self.section != 4 || self.tab != "launchers" {
            self.profiles = Default::default();
        }
        if !self.open || self.section != 4 || self.tab != "integrations" || !self.disclosures[5] {
            self.api.clear_secret(ctx);
        }
        let active = |tab: &str, gallery| {
            self.open
                && self.section == 1
                && if expert {
                    self.tab == tab
                } else {
                    self.gallery_tab == gallery
                }
        };
        if !active("terminals", 2) {
            self.backgrounds.close_terminal();
        }
        if !active("terminals", 0) {
            self.borders.close();
        }
        if !active("theme", 1) {
            self.backgrounds.close_canvas();
        }
        if !self.open || self.section != 3 {
            self.keyboard = Default::default();
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_run_locale_yields_to_the_saved_language() {
        #[cfg(not(windows))]
        for (code, expected) in [
            ("ru-RU", "ru"),
            ("RU_ru.UTF-8", "ru"),
            ("en-US", "en"),
            ("de", "en"),
            ("", "en"),
        ] {
            assert_eq!(locale_tag(code), expected);
        }
        let tmp = tempfile::tempdir().unwrap();
        let (mut w, path, fresh) = crate::Workspace::open_profile(tmp.path()).unwrap();
        assert!(fresh);
        assert_eq!(w.prefs["locale"], initial_locale());
        let chosen = if initial_locale() == "ru" { "en" } else { "ru" };
        inherit(&mut w.prefs, &json!({"locale":chosen}));
        assert_eq!(w.prefs["locale"], chosen);
        w.save(&path).unwrap();
        let (saved, _, fresh) = crate::Workspace::open_profile(tmp.path()).unwrap();
        assert!(!fresh);
        assert_eq!(saved.prefs["locale"], chosen);
    }
    #[test]
    fn index_contract() {
        assert_eq!(INDEX.len(), 125);
        assert_eq!(defaults().as_object().unwrap().len(), 121);
        assert!(INDEX.iter().any(|e| e.matches("hover наведен")));
        assert_eq!(
            platform("darwin")["shortcuts"]["openSettings"],
            "Meta+Comma"
        );
        assert_ne!(platform("linux")["shortcuts"]["openSettings"], "Meta+Comma");
        assert!(
            SECTIONS
                .iter()
                .all(|section| INDEX.iter().any(|e| e.section == *section))
        );
    }
}

#[cfg(test)]
mod ui_tests {
    use super::*;
    #[test]
    fn sections_and_search_render() {
        let ctx = Context::default();
        let mut p = Panel {
            open: true,
            disclosures: [true; 6],
            ..Default::default()
        };
        let mut workspace = crate::Workspace::default();
        let prefs = &mut workspace.prefs;
        prefs["expertSettingsEnabled"] = json!(true);
        crate::fonts::apply(&ctx, prefs);
        let before = prefs.clone();
        for (i, s) in SECTIONS.iter().enumerate() {
            p.section = i;
            for (tab, _) in tabs(s).iter().chain([&("", "")]) {
                p.tab = tab.to_string();
                let raw = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 780.))),
                    ..Default::default()
                };
                let _ = ctx.run(raw.clone(), |ctx| {
                    assert!(!p.show(ctx, &mut workspace, 1., None));
                });
                let _ = ctx.run(raw, |ctx| {
                    p.show(ctx, &mut workspace, 1., None);
                });
                assert_eq!(p.rows.len(), SECTIONS.len());
                assert!(
                    p.rows
                        .windows(2)
                        .all(|a| a[0].bottom() <= a[1].top() && a[0].left() == a[1].left())
                );
                assert!(
                    p.rows
                        .iter()
                        .all(|row| row.left() >= 0. && row.right() < 360.)
                );
            }
        }
        assert_eq!(before, workspace.prefs);
    }

    #[test]
    fn english_visible_controls_are_translated_in_every_settings_tab() {
        let ctx = Context::default();
        let mut panel = Panel {
            open: true,
            disclosures: [true; 6],
            detected: vec!["—".into(); crate::APPS.len()],
            ..Default::default()
        };
        let mut w = crate::Workspace::default();
        w.prefs["locale"] = json!("en");
        w.prefs["expertSettingsEnabled"] = json!(true);
        crate::fonts::apply(&ctx, &w.prefs);
        let mut failures = std::collections::BTreeSet::new();
        let mut total = 0;
        for (section, key) in SECTIONS.iter().enumerate() {
            for (tab, _) in tabs(key).iter().chain([&("", "")]) {
                panel.section = section;
                panel.tab = tab.to_string();
                let raw = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1220., 900.))),
                    ..Default::default()
                };
                for pass in 0..3 {
                    let output = ctx.run(raw.clone(), |ctx| {
                        panel.show(ctx, &mut w, 1., None);
                    });
                    if pass != 2 {
                        continue;
                    }
                    for (word, _) in crate::ui_tests::labels(&output) {
                        total += 1;
                        if word != "Русский"
                            && word.chars().any(|ch| matches!(ch, '\u{0400}'..='\u{04ff}'))
                        {
                            failures.insert(format!("{key}/{tab} {word}"));
                        }
                    }
                }
            }
        }
        assert!(total > 100);
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn both_theme_galleries_are_reachable_without_enabling_expert_mode() {
        for phrase in ["скачать все темы", "download all themes"] {
            assert!(INDEX.iter().any(|entry|entry.label=="terminalBordersAndThemes" && entry.matches(phrase)));
        }
        let ctx = Context::default();
        let mut panel = Panel::default();
        let mut w = crate::Workspace::default();
        w.prefs["expertSettingsEnabled"] = json!(false);
        w.prefs["locale"] = json!("en");
        crate::fonts::apply(&ctx, &w.prefs);
        panel.destination("terminalBordersAndThemes");
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1240., 830.))),
                ..Default::default()
            },
            |_| {},
        );
        let mut frame = |events: Vec<Event>| {
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1240., 830.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    panel.show(ctx, &mut w, 1., None);
                },
            );
            crate::ui_tests::labels(&out)
        };
        let mut labels = vec![];
        for _ in 0..22 {
            labels = frame(vec![]);
        }
        for (tab, title) in [
            ("Canvas", "Wallpaper and Home workshop"),
            ("Terminal backgrounds", "Background catalog"),
            ("Frames", text("borderSkinClassic", 1)),
        ] {
            let pos = labels
                .iter()
                .find(|(s, _)| s == tab)
                .unwrap_or_else(|| panic!("{tab} missing"))
                .1
                .center();
            frame(vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }]);
            }
            labels = frame(vec![]);
            assert!(labels.iter().any(|(s, _)| s == title), "{title} missing");
            assert!(labels.iter().any(|(s, _)| s.contains("115.6 MiB")));
        }
        assert_eq!(w.prefs["expertSettingsEnabled"], false);
    }

    #[test]
    fn history_shortcut_keeps_related_controls_visible_without_changing_expert_mode() {
        let ctx = Context::default();
        let mut panel = Panel::default();
        let mut w = crate::Workspace::default();
        w.prefs["agentChatHistoryVisible"] = json!(true);
        w.prefs["locale"] = json!("en");
        w.prefs["expertSettingsEnabled"] = json!(false);
        crate::fonts::apply(&ctx, &w.prefs);
        panel.destination("agentChatHistoryPlacement");
        for n in 0..40 {
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1220., 850.))),
                time: Some(n as f64 / 30.),
                ..Default::default()
            };
            let output = ctx.run(raw, |ctx| {
                panel.show(ctx, &mut w, 1., None);
            });
            if n == 39 {
                let labels = crate::ui_tests::labels(&output);
                for key in [
                    "agentChatHistoryPlacement",
                    "agentChatHistoryExpandMode",
                    "agentChatHistorySearchAgents",
                    "agentChatHistorySearchSessions",
                ] {
                    assert!(
                        labels.iter().any(|(s, rect)| s == text(key, 1)
                            && rect.center().y > 60.
                            && rect.center().y < 790.),
                        "{key}"
                    );
                }
            }
        }
        assert_eq!(w.prefs["expertSettingsEnabled"], false);
    }

    #[test]
    fn type_in_search_and_jump_to_the_selected_preference() {
        let ctx = Context::default();
        let mut panel = Panel {
            open: true,
            ..Default::default()
        };
        let mut w = crate::Workspace::default();
        crate::fonts::apply(&ctx, &w.prefs);
        let render = |panel: &mut Panel, w: &mut crate::Workspace, events| {
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 800.))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                panel.show(ctx, w, 1., None);
            });
        };
        for _ in 0..6 {
            render(&mut panel, &mut w, vec![])
        }
        assert!(ctx.memory(|m| m.has_focus(Id::new("search-preferences"))));
        let index = INDEX
            .iter()
            .position(|e| e.label == "terminalWheelDirection")
            .unwrap();
        let query = INDEX[index].name[0].clone();
        render(&mut panel, &mut w, vec![Event::Text(query.clone())]);
        assert_eq!(panel.query, query);
        render(
            &mut panel,
            &mut w,
            vec![Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(panel.query.is_empty());
        assert_eq!(SECTIONS[panel.section], INDEX[index].section);
        for _ in 0..30 {
            render(&mut panel, &mut w, vec![])
        }
        let focused = ctx.memory(|mem| mem.focused());
        assert!(
            focused.is_some() && focused != Some(Id::new("search-preferences")),
            "the selected setting lost keyboard focus"
        );
        assert!(panel.reveal.is_none());
    }
}
