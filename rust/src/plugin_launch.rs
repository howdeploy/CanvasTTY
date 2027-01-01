//! Opted-in launch services. Desktop requests never pass through a plugin WebView.
use super::{Pack, services};
use crate::{
    agents,
    controls::{self, Palette},
    manifest::launch::{Choice, Kind, Launch},
    workspace::{APPS, Card},
};
use eframe::egui::*;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    sync::mpsc::TryRecvError,
    time::{Duration, Instant},
};
#[path = "plugin_launch/prepare.rs"]
pub(super) mod prepare;
pub(crate) use prepare::{Pending, Prepared};

fn service<'a>(pack: &'a Pack, provider: &str) -> Option<(Launch, &'a str)> {
    if !pack.enabled || pack.native.is_none() || !services::permission(pack, "launch:contribute") {
        return None;
    }
    let row = pack.manifest["services"]
        .as_array()?
        .iter()
        .find(|s| s.get("launch").is_some())?;
    let spec = Launch::read(&row["launch"]).ok()?;
    spec.applies(provider)
        .then_some((spec, row["id"].as_str()?))
}

pub(crate) fn delegated<'a>(pack: &'a Pack, provider: &str) -> Option<(&'a str, &'a str, Launch)> {
    let (spec, _) = service(pack, provider)?;
    if !spec._delegable || spec.fields.is_empty() {
        return None;
    }
    Some((pack.manifest["id"].as_str()?, &pack.name, spec))
}

#[derive(Default)]
struct Choices {
    pending: Option<services::Ticket>,
    values: BTreeMap<String, Vec<Choice>>,
    asked: bool,
}
impl Choices {
    fn load(&mut self, ctx: &Context, pack: &Pack, service: &str, provider: &str, spec: &Launch) {
        if !self.asked {
            let fields: Vec<_> = spec
                .fields
                .iter()
                .filter(|f| f.options_from.is_some())
                .map(|f| &f.key)
                .collect();
            self.asked = true;
            if fields.is_empty() {
                return;
            }
            self.pending = pack
                .runtime
                .request(
                    service,
                    "canvastty.launch.options",
                    &json!({"provider":provider,"fields":fields}),
                    Duration::from_secs(3),
                )
                .ok();
        }
        let Some(ticket) = &self.pending else { return };
        let answer = match ticket.try_recv() {
            Ok(Ok(answer)) => answer,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(50));
                return;
            }
            _ => Value::Null,
        };
        self.pending = None;
        self.merge(spec, &answer);
    }
    fn merge(&mut self, spec: &Launch, answer: &Value) {
        for field in spec.fields.iter().filter(|f| f.options_from.is_some()) {
            let Some(list) = answer[&field.key].as_array() else {
                continue;
            };
            let mut seen: HashSet<_> = field
                .options
                .iter()
                .flatten()
                .map(|o| o.value.as_str())
                .collect();
            let mut choices = vec![];
            for item in list.iter().take(64) {
                let Some(value) = item["value"].as_str().filter(|s| {
                    !s.is_empty()
                        && s.encode_utf16().count() <= 200
                        && !s.chars().any(char::is_control)
                }) else {
                    continue;
                };
                let Some(label) = item["label"].as_str() else {
                    continue;
                };
                let label = label.replace(char::is_control, " ");
                if !label.trim().is_empty() && seen.insert(value) {
                    choices.push(Choice {
                        value: value.into(),
                        label: label.trim().chars().take(120).collect(),
                    });
                }
            }
            self.values.insert(field.key.clone(), choices);
        }
    }
}

#[derive(Default)]
pub(crate) struct Editor {
    expanded: bool,
    choices: BTreeMap<(usize, String, String), Choices>,
}
impl Editor {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        packs: &[Pack],
        launch: &mut agents::Launch,
        kind: usize,
        l: usize,
        c: Palette,
    ) {
        if !agents::KINDS.contains(&kind) {
            return;
        }
        let provider = APPS[kind].to_ascii_lowercase();
        if launch.plugins.is_empty()
            && !packs
                .iter()
                .any(|p| service(p, &provider).is_some_and(|(spec, _)| !spec.fields.is_empty()))
        {
            return;
        }
        let (r, button) = ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::click());
        let label = ["Дополнительно", "Advanced"][l];
        button.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, self.expanded, label));
        let p = ui.painter();
        p.rect_filled(
            r,
            9.,
            Color32::from_white_alpha(if button.hovered() { 108 } else { 67 }),
        );
        p.text(
            r.left_center() + vec2(13., 0.),
            Align2::LEFT_CENTER,
            label,
            crate::fonts::strong(14.),
            crate::BASE,
        );
        crate::skin::glyph(
            p,
            r.right_center() - vec2(18., 0.),
            if self.expanded {
                "chevron-up"
            } else {
                "chevron-down"
            },
            16.,
            crate::BASE,
        );
        if button.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.expanded = !self.expanded;
        }
        if !self.expanded {
            return;
        }
        for p in packs {
            let Some((spec, id)) = service(p, &provider) else {
                continue;
            };
            if spec.fields.is_empty() {
                continue;
            }
            let Some(key) = p.manifest["id"].as_str() else {
                continue;
            };
            ui.push_id(("launch-plugin", key), |ui| {
                controls::card(ui, c, |ui| {
                    ui.visuals_mut().override_text_color = Some(c.fg);
                    let mut chosen = launch.plugins.contains_key(key);
                    if controls::check(
                        ui,
                        &mut chosen,
                        &format!("{} {}", ["Использовать", "Use"][l], p.name),
                        c.accent,
                    ) {
                        if chosen {
                            if let Ok(values) = spec.normalize(&json!({})) {
                                launch.plugins.insert(key.to_owned(), values);
                            }
                        } else {
                            launch.plugins.remove(key);
                        }
                    }
                    let Some(values) = launch.plugins.get_mut(key) else {
                        return;
                    };
                    let choices = self
                        .choices
                        .entry((kind, key.into(), p.native.clone().unwrap_or_default()))
                        .or_default();
                    choices.load(ui.ctx(), p, id, &provider, &spec);
                    for field in &spec.fields {
                        ui.push_id(&field.key, |ui| {
                            let value = &mut values[&field.key];
                            match field.kind {
                                Kind::Boolean => {
                                    let mut b = value.as_bool().unwrap_or_default();
                                    if controls::check(ui, &mut b, &field.label, c.accent) {
                                        *value = b.into();
                                    }
                                }
                                Kind::Text => {
                                    ui.label(&field.label);
                                    if let Value::String(s) = value {
                                        ui.add(
                                            controls::entry(s, "")
                                                .char_limit(field.max_length.unwrap_or(200)),
                                        );
                                    }
                                }
                                Kind::Select => {
                                    ui.label(&field.label);
                                    let all = || {
                                        field.options.iter().flatten().chain(
                                            choices.values.get(&field.key).into_iter().flatten(),
                                        )
                                    };
                                    let caption = all().find(|o| o.value == *value).map_or_else(
                                        || value.as_str().unwrap_or("—"),
                                        |o| o.label.as_str(),
                                    );
                                    ComboBox::from_id_salt("value")
                                        .width(ui.available_width())
                                        .selected_text(caption)
                                        .show_ui(ui, |ui| {
                                            for option in all() {
                                                ui.selectable_value(
                                                    value,
                                                    json!(option.value),
                                                    &option.label,
                                                );
                                            }
                                        });
                                }
                            }
                        });
                    }
                })
            });
        }
        let stale = launch
            .plugins
            .keys()
            .filter(|id| {
                !packs.iter().any(|p| {
                    p.manifest["id"] == id.as_str()
                        && service(p, &provider).is_some_and(|(spec, _)| !spec.fields.is_empty())
                })
            })
            .cloned()
            .collect::<Vec<_>>();
        for id in stale {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!(
                    "{id} · {}",
                    ["Служба недоступна", "Service unavailable"][l]
                ));
                if ui.button(["Убрать", "Remove"][l]).clicked() {
                    launch.plugins.remove(&id);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Workspace, agents, plugins::example};
    use std::{
        fs,
        path::{Path, PathBuf},
    };
    #[test]
    fn invalid_service_choices_and_duplicates_are_not_displayed() {
        let spec=Launch::read(&json!({"fields":[{"key":"mode","kind":"select","label":"Mode","optionsFrom":"service","options":[{"label":"Default","value":"default"}]}]})).unwrap();
        let mut choices = Choices::default();
        choices.merge(&spec,&json!({"mode":[{"value":"default","label":"Other"},{"value":"work","label":"Work"},{"value":"work","label":"Bad"},{"value":"","label":"Bad"},{"value":"control","label":"   "},{"value":"a\nb","label":"Bad"}]}));
        let shown = &choices.values["mode"];
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].label, "Work");
    }

    fn cli(path: &Path) -> PathBuf {
        let app = path.join(if cfg!(windows) {
            "QA launcher.cmd"
        } else {
            "QA launcher"
        });
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::write(
                &app,
                r#"#!/bin/sh
printf '%s\n' "$CTTY_LAUNCH_EXAMPLE" "$CTTY_LAUNCH_PROFILE" "$@" > test-args
cat "$CTTY_LAUNCH_EXAMPLE_FILE" >> test-args
"#,
            )
            .unwrap();
            fs::set_permissions(&app, fs::Permissions::from_mode(0o700)).unwrap();
        }
        #[cfg(windows)]
        fs::write(&app,"@echo off\r\n(echo %CTTY_LAUNCH_EXAMPLE%\r\necho %CTTY_LAUNCH_PROFILE%\r\necho %*\r\ntype \"%CTTY_LAUNCH_EXAMPLE_FILE%\")>test-args\r\n").unwrap();
        app
    }

    #[test]
    #[ignore = "requires v2.2.2 launch services and Node"]
    fn upstream_launch_options_files_and_policy_in_a_real_terminal() {
        let ctx = Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("workspace.json");
        let args = tmp.path().join("test-args");
        let program = cli(tmp.path());
        let mut w = Workspace {
            directory: tmp.path().to_string_lossy().into(),
            ..Default::default()
        };
        w.prefs["providerCliOverrides"]["claude"] = json!(program);
        assert_eq!(
            crate::cli::provider_program(&w.prefs, "claude", None).as_deref(),
            Some(program.as_path())
        );
        for setting in [
            "baseProtectionEnabled",
            "agentLifecycleHooksEnabled",
            "agentControlEnabled",
            "browserEnabled",
        ] {
            w.prefs[setting] = json!(false);
        }
        w.prefs["agentIsolation"] = json!("off");
        w.plugins.push(example(
            "launch-env",
            "b36441cbe85c4906243b58e3ef9539937c6500b84f4bcbd0b7a18cbdcc7fd871",
        ));
        w.plugins.push(example(
            "yolo-guard",
            "8e89397b2f0f6c6cea1d5883f16b0a2c497c04db833d32eb33160a24a3414f21",
        ));
        let tick = |w: &mut Workspace| {
            for pack in &w.plugins {
                pack.runtime
                    .tick(&ctx, pack, &profile, w, &Default::default())
                    .unwrap();
            }
            w.poll_plugin_launches(&ctx);
            std::thread::sleep(Duration::from_millis(10));
        };
        tick(&mut w);
        let (decl, id) = service(&w.plugins[0], "claude").unwrap();
        let mut offered = Choices::default();
        let start = Instant::now();
        loop {
            offered.load(&ctx, &w.plugins[0], id, "claude", &decl);
            if offered.pending.is_none() {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(8));
            for pack in &w.plugins {
                pack.runtime
                    .tick(&ctx, pack, &profile, &w, &Default::default())
                    .unwrap();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(offered.values["profile"].len(), 3);
        let mut options = agents::Launch::for_kind(2, &w.prefs);
        options.profile = "auto".into();
        options.plugins.insert(
            "com.example.launch-env".into(),
            json!({"greeting":"two words","mode":"loud","profile":"local"}),
        );
        let opts = serde_json::to_value(&options).unwrap();
        let next = |w: &mut Workspace| {
            let start = Instant::now();
            while w.cards.last().unwrap().preparing.is_some() {
                assert!(start.elapsed() < Duration::from_secs(10));
                tick(w);
            }
        };
        w.add_target(2, &ctx, None, options.clone()).unwrap();
        assert!(w.cards[0].preparing.is_some() && w.cards[0].session.is_none());
        next(&mut w);
        assert!(w.cards[0].session.is_some(), "{}", w.cards[0].error);
        let start = Instant::now();
        while !w.cards[0].session.as_ref().unwrap().closed() {
            assert!(start.elapsed() < Duration::from_secs(20));
            tick(&mut w);
        }
        tick(&mut w);
        assert!(w.cards[0].session.as_ref().unwrap().plugin_files.is_none());
        let result = fs::read_to_string(&args).unwrap();
        for expected in [
            "TWO WORDS",
            "local",
            "--verbose",
            "claude started",
            "acceptEdits",
        ] {
            assert!(result.contains(expected), "{result}");
        }
        assert_eq!(serde_json::to_value(&w.cards[0].options).unwrap(), opts);
        fs::remove_file(&args).unwrap();
        let mut refused = options.clone();
        refused.profile = "yolo".into();
        refused.confirmed = true;
        w.add_target(2, &ctx, None, refused).unwrap();
        next(&mut w);
        assert!(
            w.cards[1].session.is_none() && w.cards[1].error.contains("YOLO"),
            "{}",
            w.cards[1].error
        );
        let mut stale = options.clone();
        stale.plugins.get_mut("com.example.launch-env").unwrap()["profile"] = json!("stale");
        w.add_target(2, &ctx, None, stale).unwrap();
        next(&mut w);
        assert!(w.cards[2].session.is_none() && w.cards[2].error.contains("stale"));
        w.add_target(2, &ctx, None, options.clone()).unwrap();
        if let Some(crate::workspace::Starting::Plugins(job)) = w.cards[3].preparing.as_deref_mut()
        {
            job.previous_thread = Some("previous-conversation".to_owned());
        } else {
            panic!("Expected pending service");
        }
        w.plugins[0].credential_api = true;
        next(&mut w);
        assert_eq!(w.cards[3].thread.as_deref(), Some("previous-conversation"));
        assert!(!args.exists() && w.cards[3].session.is_none());
        w.plugins[0].credential_api = false;
        w.add_target(2, &ctx, None, options).unwrap();
        w.plugins[0].native = None;
        next(&mut w);
        assert!(!args.exists() && w.cards[4].session.is_none() && !w.cards[4].error.is_empty());
    }
}
