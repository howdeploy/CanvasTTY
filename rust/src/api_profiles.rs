use crate::{controls, fonts};
use eframe::egui::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::LazyLock;
use zeroize::{Zeroize, Zeroizing};

const SERVICE: &str = "org.canvastty.rust.providers";
const IDS: [&str; 10] = [
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "XAI_API_KEY",
    "GOOGLE_API_KEY",
    "ZAI_API_KEY",
    "MINIMAX_API_KEY",
    "OPENROUTER_API_KEY",
    "DEEPSEEK_API_KEY",
    "DEVIN_API_KEY",
    "CURSOR_API_KEY",
];
const PROVIDERS: [&str; 10] = [
    "OpenAI",
    "Anthropic",
    "xAI",
    "Google AI",
    "Z.AI",
    "MiniMax",
    "OpenRouter",
    "DeepSeek",
    "Devin",
    "Cursor",
];
const PROTOCOLS: [&str; 3] = ["openai-compatible", "anthropic-compatible", "google"];
static PRESETS: LazyLock<Vec<Profile>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../assets/api-presets.json")).unwrap());

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Profile {
    id: String,
    name: String,
    protocol: String,
    secret_ref: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    base_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    default_model: String,
}
pub(crate) fn inherit(prefs: &mut Value, source: &Value) {
    for row in source["apiProfiles"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
    {
        // The schema accepts known key names only. The keyring is never copied.
        if let Ok(profile) = serde_json::from_value::<Profile>(row.clone()) {
            let _ = profile.save(prefs, None);
        }
    }
}
impl Profile {
    fn valid(&self) -> bool {
        let text = |s: &str, n| {
            !s.trim().is_empty()
                && s.encode_utf16().count() <= n
                && !s.chars().any(char::is_control)
        };
        text(&self.id, 64)
            && text(&self.name, 80)
            && PROTOCOLS.contains(&self.protocol.as_str())
            && IDS.contains(&self.secret_ref.as_str())
            && (self.default_model.is_empty() || text(&self.default_model, 200))
            && (self.base_url.is_empty()
                || text(&self.base_url, 500)
                    && url::Url::parse(&self.base_url).is_ok_and(|u| {
                        u.scheme() == "https"
                            && u.host().is_some()
                            && u.password().is_none()
                            && u.username().is_empty()
                            && u.query().is_none()
                            && u.fragment().is_none()
                    }))
    }
    fn save(&self, p: &mut Value, editing: Option<&str>) -> Result<(), &'static str> {
        if !self.valid() {
            return Err("Укажите название, провайдера и адрес HTTPS без параметров доступа");
        }
        let rows = p["apiProfiles"]
            .as_array_mut()
            .ok_or("Повреждён список профилей")?;
        if rows
            .iter()
            .any(|r| r["id"] == self.id && Some(&*self.id) != editing)
        {
            return Err("Профиль уже существует");
        }
        if let Some(key) = editing {
            let item = rows
                .iter_mut()
                .find(|r| r["id"] == key)
                .ok_or("Профиль удалён")?;
            *item = json!(self)
        } else {
            if rows.len() >= 32 {
                return Err("Максимум 32 профиля");
            }
            rows.push(json!(self));
        }
        Ok(())
    }
}

fn store(entry: &keyring::Entry, key: &str) -> Result<(), &'static str> {
    if key.trim().is_empty() || key.len() > 16 * 1024 || key.chars().any(char::is_control) {
        return Err("Нужен ключ из одной строки до 16 КиБ");
    }
    entry
        .set_password(key)
        .map_err(|_| "Не удалось записать ключ. Проверьте системное хранилище.")
}
fn remove(entry: &keyring::Entry) -> Result<(), &'static str> {
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err("Системное хранилище не удалило ключ"),
    }
}
#[derive(Default)]
pub struct Editor {
    keys: [Zeroizing<String>; IDS.len()],
    delete_key: Option<usize>,
    drafts: std::collections::HashMap<String, Profile>,
    error: String,
}
impl Editor {
    fn wipe_key(&mut self, ctx: &Context, n: usize) {
        self.keys[n].zeroize();
        ctx.data_mut(|d| {
            d.remove::<eframe::egui::text_edit::TextEditState>(Id::new(("provider-api-key", n)))
        });
    }
    pub fn clear_secret(&mut self, ctx: &Context) {
        self.delete_key = None;
        for n in 0..self.keys.len() {
            if self.keys[n].capacity() > 0 {
                self.wipe_key(ctx, n)
            }
        }
    }
    pub fn secrets(&mut self, ui: &mut Ui, p: &mut Value, l: usize) -> bool {
        let colors = controls::palette(p);
        let mut action = None;
        for (n, &id) in IDS.iter().enumerate() {
            let known = p["providerSecretsConfigured"][id] == true;
            ui.push_id(id, |ui| {
                controls::card(ui, colors, |ui| {
                    let row = ui.available_width() > 900.;
                    let identity = |ui: &mut Ui| {
                        ui.label(RichText::new(PROVIDERS[n]).font(fonts::strong(13.)));
                        ui.label(
                            RichText::new(if known {
                                ["Сохранён", "Stored"][l]
                            } else {
                                crate::settings::text("providerSecretNotConfigured", l)
                            })
                            .color(if known { colors.accent } else { colors.muted })
                            .size(11.5),
                        );
                    };
                    if !row {
                        ui.horizontal_wrapped(identity);
                    }
                    ui.horizontal(|ui| {
                        if row {
                            ui.allocate_ui_with_layout(
                                vec2(134., 1.),
                                Layout::top_down(Align::Min),
                                identity,
                            );
                        }
                        // Reserve both buttons including margins before giving the remainder to the editor.
                        let label = ["Сохранить", "Save"][l];
                        let button_width = |title: &str| {
                            ui.painter()
                                .layout_no_wrap(title.into(), fonts::strong(12.5), colors.fg)
                                .size()
                                .x
                                .ceil()
                                + 2. * ui.spacing().button_padding.x
                                + ui.spacing().item_spacing.x
                                + 4.
                        };
                        let mut space = button_width(label);
                        if known && row {
                            space += button_width(["Очистить", "Clear"][l]);
                        }
                        let w = (ui.available_width() - space - 20.).max(46.);
                        let field = ui.add(
                            TextEdit::singleline(&mut *self.keys[n])
                                .password(true)
                                .id(Id::new(("provider-api-key", n)))
                                .hint_text(id)
                                .margin(vec2(9., 7.))
                                .font(FontId::proportional(13.))
                                .char_limit(16384)
                                .desired_width(w),
                        );
                        crate::edit_menu::sensitive(&field);
                        let valid = !self.keys[n].trim().is_empty();
                        if ui
                            .add_enabled(valid, controls::action(label, colors.secondary))
                            .clicked()
                            || valid
                                && field.lost_focus()
                                && ui.input(|i| i.key_pressed(Key::Enter))
                        {
                            action = Some((n, false));
                        }
                        if known && row && ui.button(["Очистить", "Clear"][l]).clicked() {
                            self.delete_key = Some(n);
                        }
                    });
                    if known && !row && ui.button(["Очистить", "Clear"][l]).clicked() {
                        self.delete_key = Some(n);
                    }
                    if known && self.delete_key == Some(n) {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add(controls::action(
                                    ["Удалить ключ", "Delete key"][l],
                                    Color32::LIGHT_RED,
                                ))
                                .clicked()
                            {
                                action = Some((n, true));
                            }
                            if ui.button(["Отмена", "Cancel"][l]).clicked() {
                                self.delete_key = None;
                            }
                        });
                    }
                })
            });
            ui.add_space(5.);
        }
        let mut changed = false;
        if let Some((n, clear)) = action {
            let id = IDS[n];
            let result = keyring::Entry::new(
                if *crate::profile::TESTING {
                    concat!("org.canvastty.rust.test.", env!("CARGO_PKG_VERSION"))
                } else {
                    SERVICE
                },
                id,
            )
            .map_err(|_| "Системное хранилище недоступно")
            .and_then(|entry| {
                if clear {
                    remove(&entry)
                } else {
                    store(&entry, self.keys[n].trim())
                }
            });
            self.wipe_key(ui.ctx(), n);
            self.delete_key = None;
            match result {
                Ok(()) => {
                    if !p["providerSecretsConfigured"].is_object() {
                        p["providerSecretsConfigured"] = json!({});
                    }
                    p["providerSecretsConfigured"][id] = json!(!clear);
                    self.error.clear();
                    changed = true;
                }
                Err(e) => self.error = e.into(),
            }
        }
        if !self.error.is_empty() {
            ui.colored_label(Color32::LIGHT_RED, &self.error);
        }
        changed
    }
    fn add_preset(p: &mut Value, template: &Profile) -> Result<(), &'static str> {
        let mut item = template.clone();
        if let Some(rows) = p["apiProfiles"].as_array() {
            let mut n = 2;
            while rows.iter().any(|s| s["id"] == item.id) {
                item.id = format!("{}-{n}", template.id);
                n += 1;
            }
        }
        item.save(p, None)
    }
    #[cfg(feature = "visual-tests")]
    pub(crate) fn sample(p: &mut Value) {
        let _ = Self::add_preset(p, &PRESETS[0]);
    }
    pub fn profiles(&mut self, ui: &mut Ui, p: &mut Value, l: usize) -> bool {
        let mut changed = false;
        let c = controls::palette(p);
        let t = |key: &'static str| crate::settings::text(key, l);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(7., 7.);
            ui.spacing_mut().button_padding = vec2(12., 7.);
            ui.visuals_mut().widgets.hovered.weak_bg_fill = c.secondary;
            ui.visuals_mut().widgets.inactive.weak_bg_fill = c.soft;
            for item in PRESETS.iter() {
                let mut label = text::LayoutJob::default();
                label.append(
                    &format!("+ {}\n", item.name),
                    0.,
                    TextFormat::simple(fonts::strong(11.), c.fg),
                );
                label.append(
                    &secret_label(&item.secret_ref).to_uppercase(),
                    0.,
                    TextFormat::simple(fonts::strong(9.), c.muted),
                );
                let button = Button::new(label).corner_radius(10.);
                let ready = p["apiProfiles"]
                    .as_array()
                    .is_some_and(|rows| rows.len() < 32);
                if ui
                    .add_enabled(ready, button)
                    .on_hover_text(format!("{} {}", item.protocol, item.base_url))
                    .clicked()
                {
                    match Self::add_preset(p, item) {
                        Ok(()) => {
                            changed = true;
                            self.error.clear()
                        }
                        Err(e) => self.error = e.into(),
                    }
                }
            }
        });
        let mut removed = None;
        let mut save = None;
        for row in p["apiProfiles"].as_array().into_iter().flatten().take(32) {
            let Ok(profile) = serde_json::from_value::<Profile>(row.clone()) else {
                continue;
            };
            if !profile.valid() {
                continue;
            }
            let mut draft = self
                .drafts
                .remove(&profile.id)
                .unwrap_or_else(|| profile.clone());

            ui.push_id(&profile.id,|ui|controls::card(ui,c,|ui|{
                let name=|ui:&mut Ui,d:&mut Profile|{ui.add(controls::entry(&mut d.name,t("apiProfileFieldName")).char_limit(80));};
                let protocol=|ui:&mut Ui,d:&mut Profile|{
                    let labels=["OpenAI-compatible","Anthropic-compatible","Google"];
                    let selected=PROTOCOLS.iter().position(|v|*v==d.protocol).unwrap_or_default();
                    ComboBox::from_id_salt("protocol").width(ui.available_width()).selected_text(labels[selected])
                        .show_ui(ui,|ui|{for (i,id) in PROTOCOLS.iter().enumerate(){ui.selectable_value(&mut d.protocol,(*id).into(),labels[i]);}})
                        .response.on_hover_text(t("apiProfileFieldProtocol"));
                };
                let secret=|ui:&mut Ui,d:&mut Profile|{
                    ComboBox::from_id_salt("key").width(ui.available_width()).selected_text(secret_label(&d.secret_ref))
                        .show_ui(ui,|ui|{for id in IDS{ui.selectable_value(&mut d.secret_ref,id.into(),secret_label(id));}})
                        .response.on_hover_text(t("apiProfileFieldSecret"));
                };
                let model=|ui:&mut Ui,d:&mut Profile|{ui.add(controls::entry(&mut d.default_model,t("apiProfileFieldModel")).char_limit(200));};
                let wide=ui.available_width()>=432.;
                if wide{ui.columns(2,|cols|{name(&mut cols[0],&mut draft);protocol(&mut cols[1],&mut draft)})}
                else {name(ui,&mut draft);protocol(ui,&mut draft)}
                ui.add(controls::entry(&mut draft.base_url,"https://…").char_limit(500)).on_hover_text(t("apiProfileFieldBaseUrl"));
                if wide{ui.columns(2,|cols|{secret(&mut cols[0],&mut draft);model(&mut cols[1],&mut draft)})}
                else {secret(ui,&mut draft);model(ui,&mut draft)}
                let mut next=draft.clone();
                for value in [&mut next.name,&mut next.base_url,&mut next.default_model]{*value=value.trim().to_owned()}
                let valid=next.valid();
                if !valid { ui.colored_label(Color32::LIGHT_RED,["Проверьте название и адрес HTTPS без параметров доступа.","Check the name and enter an HTTPS URL without credentials or a query."][l]); }
                ui.horizontal_wrapped(|ui|{
                    if ui.add_enabled(valid&&next!=profile,controls::action(t("apiProfileSave"),c.secondary)).clicked(){
                        save=Some(next)
                    }
                    if ui.button(t("apiProfileRemove")).clicked(){removed=Some(profile.id.clone())}
                });

            }));
            if draft != profile
                && removed.as_ref() != Some(&profile.id)
                && save.as_ref().is_none_or(|v| v.id != profile.id)
            {
                self.drafts.insert(profile.id, draft);
            }
        }
        if let Some(profile) = save {
            match profile.save(p, Some(&profile.id)) {
                Ok(()) => {
                    changed = true;
                    self.error.clear();
                }
                Err(e) => {
                    self.error = e.into();
                    self.drafts.insert(profile.id.clone(), profile);
                }
            }
        }
        if let Some(id) = removed
            && let Some(items) = p["apiProfiles"].as_array_mut()
        {
            items.retain(|v| v["id"] != id);
            self.drafts.remove(&id);
            self.error.clear();
            changed = true;
        }
        if !self.error.is_empty() {
            ui.colored_label(Color32::LIGHT_RED, &self.error);
        }
        changed
    }
}
fn secret_label(id: &str) -> &str {
    if id == "GOOGLE_API_KEY" {
        "Google"
    } else {
        IDS.iter()
            .position(|item| *item == id)
            .map_or(id, |i| PROVIDERS[i])
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profiles_reject_duplicate_and_credentials_in_urls() {
        let mut p = json!({"apiProfiles":[]});
        assert_eq!(PRESETS.len(), 10);
        for profile in PRESETS.iter() {
            profile.save(&mut p, None).unwrap();
            assert!(profile.save(&mut p, None).is_err())
        }
        let mut update = PRESETS[0].clone();
        update.default_model = "trial".into();
        update.save(&mut p, Some(&update.id)).unwrap();
        assert_eq!(p["apiProfiles"][0]["defaultModel"], "trial");
        for url in [
            "http://example.com",
            "https://name:pass@example.com",
            "https://example.com/path?token=hi",
        ] {
            update.base_url = url.into();
            assert!(!update.valid());
        }
        update.base_url.clear();
        update.secret_ref = "UNKNOWN".into();
        assert!(!update.valid());
    }
    #[test]
    fn disposable_credential() {
        let mock = keyring::mock::default_credential_builder();
        let entry = keyring::Entry::new_with_credential(
            mock.build(None, "canvastty-fake-test", "demo").unwrap(),
        );
        assert!(store(&entry, "").is_err());
        store(&entry, "synthetic-test").unwrap();
        assert_eq!(entry.get_password().unwrap(), "synthetic-test");
        remove(&entry).unwrap();
        assert!(matches!(entry.get_password(), Err(keyring::Error::NoEntry)));
    }
}

#[cfg(test)]
#[test]
#[ignore = "explicit test of an isolated OS vault entry"]
fn native_vault_lifecycle() {
    let id = format!("test-{:016x}", getrandom::u64().unwrap());
    let entry = keyring::Entry::new("org.canvastty.rust.tests", &id).unwrap();
    let value = Zeroizing::new(format!("local-fixture-{:016x}", getrandom::u64().unwrap()));
    store(&entry, &value).expect("vault write");
    let result = entry.get_password().map(Zeroizing::new);
    remove(&entry).expect("vault cleanup");
    assert!(result.is_ok_and(|s| *s == *value));
    assert!(matches!(entry.get_password(), Err(keyring::Error::NoEntry)));
}

#[test]
fn presets_and_independent_inline_drafts_preserve_the_other_profiles() {
    let mut p = crate::settings::defaults();
    for _ in 0..3 {
        Editor::add_preset(&mut p, &PRESETS[0]).unwrap();
    }
    let ids: Vec<_> = p["apiProfiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["openai", "openai-2", "openai-3"]);
    let mut editor = Editor::default();
    for i in [0, 1] {
        let mut next = serde_json::from_value::<Profile>(p["apiProfiles"][i].clone()).unwrap();
        next.name = format!("Provider {i} 你好");
        editor.drafts.insert(next.id.clone(), next);
    }
    let ctx = Context::default();
    crate::fonts::apply(&ctx, &p);
    let frame = |editor: &mut Editor, p: &mut Value, events, width| {
        let mut changed = false;
        let output = ctx.run(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1200.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    changed |= editor.profiles(ui, p, 1);
                });
            },
        );
        (changed, crate::ui_tests::labels(&output))
    };
    let original = p.clone();
    for width in [348., 800.] {
        let (changed, labels) = frame(&mut editor, &mut p, vec![], width);
        assert!(!changed);
        assert!(labels.iter().any(|(s, _)| s.contains("+ OpenAI")));
        assert_eq!(labels.iter().filter(|(s, _)| s == "Save").count(), 3);
    }
    assert_eq!(p, original);
    let (_, labels) = frame(&mut editor, &mut p, vec![], 800.);
    let pos = labels.iter().find(|(s, _)| s == "Save").unwrap().1.center();
    let mut changed = false;
    frame(&mut editor, &mut p, vec![Event::PointerMoved(pos)], 800.);
    for pressed in [true, false] {
        changed |= frame(
            &mut editor,
            &mut p,
            vec![Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            }],
            800.,
        )
        .0;
    }
    assert!(changed);
    assert_eq!(p["apiProfiles"][0]["name"], "Provider 0 你好");
    assert_eq!(p["apiProfiles"][1], original["apiProfiles"][1]);
    assert_eq!(editor.drafts.len(), 1);
    assert_eq!(editor.drafts["openai-2"].name, "Provider 1 你好");
    assert!(
        p["apiProfiles"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v.get("secret").is_none())
    );
}
