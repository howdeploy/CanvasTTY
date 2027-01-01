//! Explicit testing profile for trying a release beside an already-running instance.
pub(crate) mod private;
use crate::Workspace;
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub static TESTING: LazyLock<bool> = LazyLock::new(|| {
    let mode = std::env::args_os().nth(1);
    mode.as_deref() == Some(OsStr::new("--test-profile"))
        || cfg!(feature = "visual-tests")
            && matches!(
                mode.as_deref().and_then(OsStr::to_str),
                Some("--session-checks" | "--opencode-checks")
            )
});
#[cfg(test)]
pub fn root() -> Option<directories::ProjectDirs> {
    thread_local! {
        static SANDBOX: tempfile::TempDir = tempfile::tempdir().expect("temporary test profile");
    }
    SANDBOX.with(|dir| directories::ProjectDirs::from_path(dir.path().to_owned()))
}
#[cfg(not(test))]
pub fn root() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("org", "CanvasTTY", "CanvasTTY-Rust")
}
fn scoped(base: &Path, testing: bool) -> PathBuf {
    if testing {
        base.join("testing").join(env!("CARGO_PKG_VERSION"))
    } else {
        base.to_owned()
    }
}
pub fn data() -> Option<PathBuf> {
    Some(scoped(root()?.data_local_dir(), *TESTING))
}
pub fn config() -> Option<PathBuf> {
    Some(scoped(root()?.config_dir(), *TESTING))
}

fn apply_appearance(target: &mut Value, source: &Value) {
    use crate::{agents, settings, workspace::APPS};
    crate::background::inherit_tuning(target, source);
    for key in [
        "expertSettingsEnabled",
        "showShortcutHints",
        "canvasBackgroundPaused",
        "terminalSkinAnimationEnabled",
        "radialLauncherEnabled",
    ] {
        if let Some(flag) = source[key].as_bool() {
            target[key] = json!(flag);
        }
    }
    if let Some(scale) = source["uiScale"]
        .as_f64()
        .filter(|v| (0.85..=1.25).contains(v))
    {
        target["uiScale"] = json!((scale * 20.).round() / 20.);
    }
    for (key, min, max) in [
        ("terminalPaddingPx", 0, 48),
        ("homeClockBackgroundBrightness", 10, 100),
        ("homeClockBackgroundContrast", 0, 200),
    ] {
        if let Some(value) = source[key].as_u64().filter(|v| (min..=max).contains(v)) {
            target[key] = json!(value);
        }
    }
    for key in [
        "locale",
        "uiFont",
        "monoFont",
        "appearanceFont",
        "appSkin",
        "palette",
        "pattern",
        "canvasColor",
        "canvasBackground",
        "canvasBackgroundFit",
        "homeAccentPreset",
        "homeClockFont",
        "homeClockDesign",
        "sessionRowColorMode",
        "terminalSkinDetail",
        "terminalPadding",
        "terminalEngine",
        "terminalBorderSkin",
        "terminalLinkOpenMode",
        "canvasControlsPlacement",
        "minimapPlacement",
        "shortcutHintsPlacement",
        "systemWindowPosition",
    ] {
        let Some(value) = source[key].as_str() else {
            continue;
        };
        let valid = match key {
            "uiFont" | "monoFont" => {
                value.len() <= 128
                    && !value.contains(['/', '\\'])
                    && !value.chars().any(char::is_control)
            }
            "appearanceFont" => matches!(value, "default" | "mono" | "serif"),
            "homeClockFont" => matches!(value, "mono" | "sans" | "serif" | "pixel"),
            "canvasBackground" => crate::catalog::known_canvas(value),
            "canvasBackgroundFit" => matches!(value, "cover" | "contain"),
            "terminalPadding" => matches!(value, "none" | "comfortable" | "spacious" | "custom"),
            "terminalEngine" => matches!(value, "ghostty" | "xterm"),
            "terminalBorderSkin" => crate::border::builtin(value),
            _ => settings::options(key).contains(&value),
        };
        if valid {
            target[key] = json!(value);
        }
    }
    for key in [
        "all", "terminal", "widget", "browser", "files", "material", "note", "plugin",
    ] {
        if let Some(v) = source["windowTransparency"][key]
            .as_u64()
            .filter(|&n| n <= 100)
        {
            target["windowTransparency"][key] = json!(v);
        }
    }
    for key in ["clock", "launcher", "browser", "media", "settings"] {
        if let Some(rgb) = source["homeAccentColors"][key].as_str()
            && rgb.starts_with('#')
            && matches!(rgb.len(), 7 | 9)
            && rgb[1..].bytes().all(|v| v.is_ascii_hexdigit())
        {
            target["homeAccentColors"][key] = json!(rgb)
        }
    }
    for key in [
        "homeLauncherProviders",
        "homeLimitProviders",
        "canvasLauncherItems",
        "radialLauncherItems",
    ] {
        let Some(list) = source[key].as_array() else {
            continue;
        };
        let mut selected = Vec::new();
        for item in list.iter().take(64) {
            let Some(name) = item.as_str() else { continue };
            let valid = match key {
                "homeLimitProviders" => target[key].as_array().is_some_and(|a| a.contains(item)),
                "radialLauncherItems" if matches!(name, "note" | "browser" | "settings") => true,
                "radialLauncherItems" | "canvasLauncherItems" if name == "terminal" => true,
                _ => agents::KINDS
                    .iter()
                    .any(|&k| APPS[k].to_ascii_lowercase() == name),
            };
            if valid && !selected.contains(item) {
                selected.push(item.clone());
                if key == "radialLauncherItems" && selected.len() == 8 {
                    break;
                }
            }
        }
        if !selected.is_empty() || (list.is_empty() && key != "radialLauncherItems") {
            target[key] = Value::Array(selected);
        }
    }
    if let Some(layout) = source["homeLayout"].as_array()
        && (1..=6).contains(&layout.len())
        && layout.iter().all(|item| {
            item.as_object().is_some_and(|obj| obj.len() == 5)
                && ["column", "row", "columnSpan", "rowSpan"]
                    .iter()
                    .all(|k| item[k].is_u64())
                && target["homeLayout"].as_array().is_some_and(|known| {
                    known.iter().any(|row| row["widgetId"] == item["widgetId"])
                })
        })
    {
        let size = &source["homeGridSize"];
        let pair = json!({"homeGridSize":{"columns":size["columns"].as_u64(),"rows":size["rows"].as_u64()},"homeLayout":layout});
        if (12..=48).contains(&size["columns"].as_u64().unwrap_or(0))
            && (8..=36).contains(&size["rows"].as_u64().unwrap_or(0))
            && crate::home::Draft::new(&pair).valid()
            && layout.iter().enumerate().all(|(n, item)| {
                !layout[..n]
                    .iter()
                    .any(|row| row["widgetId"] == item["widgetId"])
            })
        {
            target["homeLayout"] = pair["homeLayout"].clone();
            target["homeGridSize"] = pair["homeGridSize"].clone();
        }
    }
}
pub fn initialize_test(w: &mut Workspace, source_dir: &Path, original_dir: Option<&Path>) {
    #[derive(serde::Deserialize)]
    struct Appearance {
        prefs: Value,
    }
    let read = |path: PathBuf| {
        let file = crate::material_text::regular(&path).ok()?;
        crate::material_text::read(file, crate::workspace::PROFILE_LIMIT as usize).ok()
    };
    // Prefer the native user's choices. First-time migrations often have only
    // Electron settings; never run the normal workspace/session importer here.
    let prefs = ["workspace-v2.json", "workspace.json"]
        .iter()
        .find_map(|name| {
            let bytes = read(source_dir.join(name))?;
            let value = serde_json::from_slice::<Appearance>(&bytes).ok()?.prefs;
            value.is_object().then_some(value)
        })
        .or_else(|| {
            let bytes = read(original_dir?.join("settings.json"))?;
            serde_json::from_slice::<Value>(&bytes)
                .ok()
                .filter(Value::is_object)
        });
    if let Some(prefs) = prefs {
        apply_appearance(&mut w.prefs, &prefs);
    }
    w.imported = true;
    w.prefs["openAniOsEnabled"] = json!(false);
    w.prefs["onboardingCompleted"] = json!(true);
    w.prefs["sessionRestoreMode"] = json!("off");
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_test_uses_original_visual_settings_but_native_choices_win() {
        let tmp = tempfile::tempdir().unwrap();
        let rust = tmp.path().join("native");
        let original = tmp.path().join("original");
        std::fs::create_dir_all(&original).unwrap();
        let path = original.join("settings.json");
        let contents = json!({
            "appSkin":"midnight","palette":"night","homeAccentPreset":"mono",
            "radialLauncherItems":["pi","settings","note"],"radialLauncherEnabled":true,
            "terminalBackground":"desert-night","canvasBackground":"matrix",
            "terminalLinkOpenMode":"external",
            "windowTransparency":{"terminal":9,"unexpected":"private-data"},
            "lastDirectory":"private-path","providerCliOverrides":{"pi":"private-command"},
            "agentAccountProfiles":[{"name":"private-cli"}],"apiProfiles":["private-api"],
            "mediaPath":"private-files","stickyNotes":[{"text":"private-notes"}],
            "sessionRestoreMode":"continue","agentControlEnabled":true
        })
        .to_string();
        std::fs::write(&path, &contents).unwrap();
        let mut w = Workspace::default();
        initialize_test(&mut w, &rust, Some(&original));
        assert_eq!(w.prefs["appSkin"], "midnight");
        assert_eq!(w.prefs["radialLauncherEnabled"], true);
        assert_eq!(
            w.prefs["radialLauncherItems"],
            json!(["pi", "settings", "note"])
        );
        assert_eq!(w.prefs["canvasBackground"], "matrix");
        assert_eq!(w.prefs["terminalLinkOpenMode"], "external");
        assert_eq!(w.prefs["windowTransparency"], json!({"terminal":9}));
        assert!(w.cards.is_empty() && w.imported && w.plan().is_empty());
        assert_eq!(w.prefs["sessionRestoreMode"], "off");
        assert!(!w.prefs.to_string().contains("private-"));
        w.prefs["appSkin"] = json!("atelier");
        w.prefs["radialLauncherEnabled"] = json!(false);
        w.prefs["terminalLinkOpenMode"] = json!("canvas");
        std::fs::create_dir_all(&rust).unwrap();
        w.save(&rust.join("workspace-v2.json")).unwrap();
        let mut next = Workspace::default();
        initialize_test(&mut next, &rust, Some(&original));
        assert_eq!(next.prefs["appSkin"], "atelier");
        assert_eq!(next.prefs["radialLauncherEnabled"], false);
        assert_eq!(next.prefs["terminalLinkOpenMode"], "canvas");
        assert_eq!(std::fs::read_to_string(path).unwrap(), contents);
    }
    #[test]
    fn imported_appearance_keeps_bundled_motion_and_ordered_quick_actions() {
        let mut w = Workspace::default();
        apply_appearance(
            &mut w.prefs,
            &json!({
                "radialLauncherEnabled":true,
                "radialLauncherItems":["codex","codex","no-such-app","opencode","pi","note",
                    "terminal","browser","settings","claude","kimi"],
                "palette":"night","appSkin":"midnight","uiScale":1.05,
                "canvasBackground":"pixel:92020000-0000-4000-8000-000000000005",
                "canvasBackgroundFit":"contain","canvasBackgroundPaused":true,
                "terminalBackground":"desert-night","terminalBackgroundSpeed":1.5,
                "terminalBackgroundPauseInactive":true,"terminalBackgroundPaused":true,
                "terminalBackgroundBrightness":77
            }),
        );
        assert_eq!(w.prefs["radialLauncherEnabled"], true);
        assert_eq!(
            w.prefs["radialLauncherItems"],
            json!([
                "codex", "opencode", "pi", "note", "terminal", "browser", "settings", "claude"
            ])
        );
        assert_eq!(
            w.prefs["canvasBackground"],
            "pixel:92020000-0000-4000-8000-000000000005"
        );
        assert_eq!(w.prefs["canvasBackgroundFit"], "contain");
        assert_eq!(w.prefs["canvasBackgroundPaused"], true);
        assert_eq!(w.prefs["terminalBackground"], "desert-night");
        assert_eq!(w.prefs["terminalBackgroundSpeed"], 1.5);
        assert_eq!(w.prefs["terminalBackgroundBrightness"], 77);
        assert_eq!(w.prefs["terminalBackgroundPaused"], true);
        assert_eq!(w.prefs["terminalBackgroundPauseInactive"], true);
    }
    #[test]
    fn test_appearance_excludes_local_assets_unknown_ids_and_invalid_values() {
        let mut w = Workspace::default();
        let before = w.prefs.clone();
        apply_appearance(
            &mut w.prefs,
            &json!({
                "radialLauncherEnabled":"on","radialLauncherItems":["files","run-me",12],
                "canvasBackground":"rust-art:private","terminalBackground":"../../private",
                "terminalBorderSkin":"custom:private","canvasBackgroundFit":"bad",
                "palette":"private","appSkin":"private","homeAccentPreset":"private",
                "uiScale":50,"terminalBackgroundPaused":"yes","terminalBackgroundSpeed":-1,
                "homeClockWallpaper":"private","appearanceFont":"private"
            }),
        );
        assert_eq!(w.prefs, before);
    }
    #[test]
    fn bundled_frames_are_distinct_from_personal_skin_files() {
        let mut w = Workspace::default();
        let id = "pixel:92020000-0000-4000-8000-000000000005";
        apply_appearance(
            &mut w.prefs,
            &json!({"terminalBorderSkin":id,"terminalSkinAnimationEnabled":false}),
        );
        assert_eq!(w.prefs["terminalBorderSkin"], id);
        assert_eq!(w.prefs["terminalSkinAnimationEnabled"], false);
        for unknown in [
            "custom:local",
            "pixel:11111111-1111-4111-8111-111111111111",
            "pixel:../../file",
        ] {
            apply_appearance(&mut w.prefs, &json!({"terminalBorderSkin":unknown}));
            assert_eq!(w.prefs["terminalBorderSkin"], id);
        }
    }
    #[test]
    fn native_test_paths_do_not_touch_the_real_workspace() {
        let dir = super::root().unwrap();
        assert!(dir.project_path().is_absolute());
        assert!(super::data().unwrap().starts_with(dir.project_path()));
        assert!(super::config().unwrap().starts_with(dir.project_path()));
    }
    #[test]
    fn appearance_is_available_after_importing_a_large_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let mut profile = br#"{"prefs":{"locale":"en"},"presets":[""#.to_vec();
        profile.resize(8 * 1024 * 1024 + 1, b'x');
        profile.extend_from_slice(br#""]}"#);
        std::fs::write(dir.path().join("workspace-v2.json"), profile).unwrap();
        let mut workspace = Workspace::default();
        workspace.prefs["locale"] = json!("ru");
        initialize_test(&mut workspace, dir.path(), None);
        assert_eq!(workspace.prefs["locale"], "en");
        assert!(workspace.cards.is_empty());
    }
    #[test]
    fn test_profile_never_copies_commands_credentials_or_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let normal = scoped(dir.path(), false);
        let staging = scoped(dir.path(), true);
        let _live = Workspace::lock_profile(&normal).unwrap();
        let _private = Workspace::lock_profile(&staging).unwrap();
        let mut w = Workspace::default();
        w.prefs["appSkin"] = json!("midnight");
        w.prefs["uiScale"] = json!(0.9);
        w.prefs["sessionRestoreMode"] = json!("continue");
        w.prefs["providerCliOverrides"] = json!({"codex":"private-command"});
        w.prefs["homeLauncherProviders"] = json!(["codex", "private-cli"]);
        w.prefs["apiProfiles"] = json!(["private-api"]);
        w.prefs["homeLayout"][2]["private"] = json!("private-setting");
        w.directory = "private-project".into();
        w.add(crate::NOTE, &eframe::egui::Context::default());
        w.cards[0].note = "private-note".into();
        let path = normal.join("workspace-v2.json");
        w.save(&path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let (mut isolated, fresh, _) = Workspace::open_profile(&staging).unwrap();
        initialize_test(&mut isolated, &normal, None);
        assert!(isolated.cards.is_empty() && isolated.imported && isolated.plan().is_empty());
        assert_eq!(isolated.prefs["uiScale"], 0.9);
        assert_eq!(isolated.prefs["appSkin"], "midnight");
        assert_eq!(isolated.prefs["sessionRestoreMode"], "off");
        assert_eq!(isolated.prefs["openAniOsEnabled"], false);
        isolated.save(&fresh).unwrap();
        assert!(!std::fs::read_to_string(fresh).unwrap().contains("private-"));
        assert_eq!(std::fs::read(path).unwrap(), before);
    }
}
