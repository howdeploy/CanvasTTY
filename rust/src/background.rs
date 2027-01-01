use serde_json::Value;
pub fn for_card(p: &Value, id: u64) -> &Value {
    if let Some(m) = p["terminalBackgroundOverrides"]
        .as_object()
        .filter(|m| !m.is_empty())
        && let Some(v) = m
            .get(&id.to_string())
            .filter(|v| v["terminalBackground"].is_string())
    {
        v
    } else {
        p
    }
}

use crate::{Card, catalog, controls, fonts, settings, skin::Motion};
use eframe::egui::*;
use serde_json::json;
const SPEC: [(&str, f64, f64, f64, &str, &str); 7] = [
    (
        "terminalBackgroundBrightness",
        10.,
        100.,
        1.,
        "Яркость",
        "Brightness",
    ),
    (
        "terminalBackgroundContrast",
        0.,
        200.,
        1.,
        "Контраст",
        "Contrast",
    ),
    (
        "terminalBackgroundSaturation",
        0.,
        200.,
        1.,
        "Насыщенность",
        "Saturation",
    ),
    (
        "terminalBackgroundSpeed",
        0.25,
        2.,
        0.25,
        "Скорость",
        "Speed",
    ),
    ("terminalBackgroundScale", 25., 300., 1., "Масштаб", "Scale"),
    (
        "terminalBackgroundOffsetX",
        -50.,
        50.,
        1.,
        "Сдвиг по горизонтали",
        "Horizontal offset",
    ),
    (
        "terminalBackgroundOffsetY",
        -50.,
        50.,
        1.,
        "Сдвиг по вертикали",
        "Vertical offset",
    ),
];
const READ: &str = "terminalBackgroundReadabilityStrength";
const BG: &str = "terminalBackground";
const OVERRIDES: &str = "terminalBackgroundOverrides";
const SAVED: &str = "terminalBackgroundPresets";
const STAR: &str = "terminalBackgroundFavorites";
const HIDDEN: &str = "terminalBackgroundDeleted";
const SWITCHES: [(&str, &str, &str); 4] = [
    (
        "terminalBackgroundPaused",
        "Приостановить анимацию",
        "Pause animation",
    ),
    (
        "terminalBackgroundReadability",
        "Читаемость текста",
        "Improve readability",
    ),
    (
        "terminalBackgroundPauseOnOutput",
        "Пауза при выводе текста",
        "Pause on output",
    ),
    (
        "terminalBackgroundFocusDimming",
        "Приглушение в фокусе",
        "Focus dimming",
    ),
];
fn has(p: &Value, key: &str, id: &str) -> bool {
    p[key].as_array().is_some_and(|a| a.iter().any(|v| v == id))
}
fn mark(p: &mut Value, key: &str, id: &str) {
    if !p[key].is_array() {
        p[key] = json!([]);
    }
    let a = p[key].as_array_mut().unwrap();
    if a.iter().any(|v| v == id) {
        a.retain(|v| v != id);
    } else if a.len() < 256 {
        a.push(json!(id));
    }
}
/// Only catalog IDs and bounded tuning controls may cross into a test profile.
pub(crate) fn inherit_tuning(target: &mut Value, source: &Value) {
    if let Some(id) = source[BG].as_str()
        && (id == "none" || catalog::terminals().iter().any(|piece| piece.id == id))
    {
        target[BG] = json!(id);
    }
    for (key, min, max, _, _, _) in SPEC.into_iter().chain([(READ, 0., 100., 1., "", "")]) {
        if source[key]
            .as_f64()
            .is_some_and(|v| (min..=max).contains(&v))
        {
            target[key] = source[key].clone();
        }
    }
    for key in SWITCHES.iter().map(|row| row.0).chain([
        "terminalBackgroundPauseInactive",
        "terminalBackgroundSynchronized",
    ]) {
        if let Some(value) = source[key].as_bool() {
            target[key] = json!(value);
        }
    }
}
fn appearance(source: &Value) -> Value {
    static DEFAULTS: std::sync::LazyLock<Value> = std::sync::LazyLock::new(settings::defaults);
    let mut out = json!({});
    out[BG] = source[BG]
        .as_str()
        .filter(|id| *id == "none" || catalog::terminals().iter().any(|item| item.id == *id))
        .unwrap_or("none")
        .into();
    for (key, min, max, _, _, _) in SPEC.into_iter().chain([(READ, 0., 100., 1., "", "")]) {
        out[key] = json!(
            source[key]
                .as_f64()
                .or_else(|| DEFAULTS[key].as_f64())
                .unwrap_or(min)
                .clamp(min, max)
        );
    }
    for (key, _, _) in SWITCHES {
        out[key] = json!(source[key].as_bool().unwrap_or(DEFAULTS[key] == true));
    }
    out
}
fn save(p: &mut Value, scope: Option<u64>, value: Value) {
    let value = appearance(&value);
    if let Some(id) = scope {
        if !p[OVERRIDES].is_object() {
            p[OVERRIDES] = json!({})
        }
        p[OVERRIDES][id.to_string()] = value;
    } else {
        p.as_object_mut()
            .unwrap()
            .extend(value.as_object().unwrap().clone());
    }
}
fn preset(p: &mut Value, name: &str, value: &Value) -> bool {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return false;
    }
    if !p[SAVED].is_array() {
        p[SAVED] = json!([])
    }
    let list = p[SAVED].as_array_mut().unwrap();
    if list.len() >= 64 || list.iter().any(|v| v["name"] == name) {
        return false;
    }
    list.push(json!({"id":format!("preset-{}",chrono::Utc::now().timestamp_micros()),"name":name,"appearance":appearance(value)}));
    true
}

#[path = "background_gallery.rs"]
mod gallery;
fn has_any(p: &Value) -> bool {
    p[BG].as_str().is_some_and(|s| s != "none")
        || p[OVERRIDES].as_object().is_some_and(|v| !v.is_empty())
}
fn disable_all(p: &mut Value) {
    p[BG] = json!("none");
    p[OVERRIDES] = json!({});
}

struct CanvasPreview {
    id: String,
    name: String,
    texture: std::cell::OnceCell<std::sync::Arc<std::sync::OnceLock<Option<TextureHandle>>>>,
}

#[derive(Default)]
pub struct Editor {
    scope: Option<u64>,
    category: String,
    search: String,
    name: String,
    notice: String,
    pub(crate) tab: usize,
    pub(crate) downloads: catalog::Downloads,
    gallery: gallery::Gallery,
    canvas: Vec<CanvasPreview>,
    preset: Option<usize>,
    remove: Option<usize>,
    preview: Option<Box<Motion>>,
    shape: usize,
    filter: crate::color_fx::Filter,
    output: usize,
    last_output: Option<std::time::Instant>,
}
impl Editor {
    pub fn close(&mut self) {
        self.close_terminal();
        self.close_canvas();
    }
    pub(super) fn close_terminal(&mut self) {
        self.preview = None;
        self.gallery = Default::default();
        self.last_output = None;
    }
    #[cfg(feature = "visual-tests")]
    pub(crate) fn previews_ready(&self) -> bool {
        let mut pending = self
            .canvas
            .iter()
            .filter_map(|item| item.texture.get())
            .peekable();
        pending.peek().is_some() && pending.all(|t| t.get().is_some_and(Option::is_some))
    }
    pub(super) fn close_canvas(&mut self) {
        self.canvas.clear();
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        p: &mut Value,
        cards: &[Card],
        l: usize,
        frame: Option<&eframe::Frame>,
    ) -> bool {
        let c = controls::palette(p);
        let mut changed = false;
        ui.spacing_mut().item_spacing = vec2(8., 9.);
        ui.spacing_mut().interact_size.y = 32.;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(["Фоны терминалов", "Terminal backgrounds"][l])
                    .font(fonts::strong(15.)),
            );
            let names = [
                ["Каталог", "Catalog"][l],
                ["Настройка", "Adjust"][l],
                ["Пресеты", "Presets"][l],
            ];
            if ui.available_size_before_wrap().x < 276. {
                ui.end_row()
            }
            let width = ui.available_size_before_wrap().x;
            if let Some(n) = ui
                .allocate_ui_with_layout(vec2(width, 35.), Layout::top_down(Align::Min), |ui| {
                    controls::segments(ui, c, &names, Some(self.tab), 3)
                })
                .inner
                && n != self.tab
            {
                self.tab = n;
                self.close();
            }
        });
        ui.weak(["Анимированные сцены внутри окон терминалов. Выберите фон и настройте его с живым предпросмотром.","Animated scenes inside terminal windows. Choose a background and adjust it with a live preview."][l]);
        let terminals = || {
            cards
                .iter()
                .filter(|card| !matches!(card.kind, crate::NOTE | crate::FILES | crate::BROWSER))
        };
        if !terminals().any(|card| Some(card.id) == self.scope) {
            self.scope = None
        }
        let all = ["Все терминалы — по умолчанию", "All terminals — default"][l];
        let target = |c: &Card| {
            format!(
                "{} · {}",
                if c.name.is_empty() {
                    crate::workspace::APPS[c.kind]
                } else {
                    &c.name
                },
                c.id
            )
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(["Настроить фон для", "Configure background for"][l])
                    .font(fonts::strong(12.5)),
            );
            let label = terminals()
                .find(|c| Some(c.id) == self.scope)
                .map_or_else(|| all.into(), target);
            if ui.available_size_before_wrap().x < 260. {
                ui.end_row()
            }
            let width = ui.available_size_before_wrap().x;
            ui.vertical(|ui| {
                ui.set_width(width);
                ComboBox::from_id_salt("scope")
                    .width(width)
                    .truncate()
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.scope, None, all);
                        for card in terminals() {
                            ui.selectable_value(&mut self.scope, Some(card.id), target(card));
                        }
                    });
                if let Some(id) = self.scope {
                    let own = p[OVERRIDES].get(id.to_string()).is_some();
                    ui.weak(if own {
                        [
                            "У этого терминала своё оформление.",
                            "This terminal has its own appearance.",
                        ][l]
                    } else {
                        [
                            "Использует общие настройки. Правка создаст отдельное оформление.",
                            "Uses global settings. Editing creates an override.",
                        ][l]
                    });
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                own,
                                Button::new(["Использовать общие настройки", "Use defaults"][l]),
                            )
                            .clicked()
                            && let Some(m) = p[OVERRIDES].as_object_mut()
                        {
                            changed |= m.remove(&id.to_string()).is_some();
                        }
                        if ui
                            .button(
                                [
                                    "Убрать фон у этого терминала",
                                    "Remove background for this terminal",
                                ][l],
                            )
                            .clicked()
                        {
                            let mut value = appearance(for_card(p, id));
                            value[BG] = json!("none");
                            save(p, Some(id), value);
                            changed = true;
                        }
                    });
                } else {
                    if ui
                        .add_enabled(
                            has_any(p),
                            controls::action(
                                [
                                    "Отключить фоны всех терминалов",
                                    "Disable backgrounds on all terminals",
                                ][l],
                                c.accent,
                            )
                            .min_size(vec2(width, 32.)),
                        )
                        .clicked()
                    {
                        disable_all(p);
                        changed = true;
                    }
                    if let Some(overrides) = p[OVERRIDES].as_object().filter(|m| !m.is_empty()) {
                        ui.weak(format!(
                            "{} · {}",
                            [
                                "Индивидуальные фоны также будут отключены",
                                "Individual backgrounds will also be disabled"
                            ][l],
                            overrides.len()
                        ));
                    }
                }
            });
        });
        ui.separator();
        if self.tab == 0 {
            return self.gallery(ui, p, l) || changed;
        }
        let mut a = appearance(self.scope.map_or(&*p, |id| for_card(p, id)));
        let size = terminals()
            .find(|c| Some(c.id) == self.scope)
            .or_else(|| terminals().next())
            .map_or([960., 600.], |c| c.wh);
        let mut content = |ui: &mut Ui, editor: &mut Self, a: &mut Value| {
            if editor.tab == 2 {
                changed |= editor.presets(ui, p, a, l, c)
            } else {
                changed |= editor.adjust(ui, p, a, l, c)
            }
        };
        if ui.available_width() > 636. {
            ui.horizontal_top(|ui| {
                let width = ui.available_width() * 0.56;
                ui.vertical(|ui| {
                    ui.set_width(width);
                    content(ui, self, &mut a)
                });
                ui.vertical(|ui| self.live(ui, &a, size, l, c, frame));
            });
        } else {
            content(ui, self, &mut a);
            self.live(ui, &a, size, l, c, frame);
        }
        changed
    }
    fn live(
        &mut self,
        ui: &mut Ui,
        a: &Value,
        size: [f32; 2],
        l: usize,
        c: controls::Palette,
        frame: Option<&eframe::Frame>,
    ) {
        controls::card(ui, c, |ui| {
            ui.strong(["Предпросмотр", "Preview"][l]);
            if let Some(i) = controls::segments(
                ui,
                c,
                &[["Окно", "Window"][l], "16:9", "1:1", "3:5"],
                Some(self.shape),
                4,
            ) {
                self.shape = i;
            }
            let wh = match self.shape {
                1 => vec2(960., 540.),
                2 => vec2(720., 720.),
                3 => vec2(540., 900.),
                _ => Vec2::from(size).max(vec2(240., 160.)),
            };
            ui.strong([">_  Пример терминала", ">_  Terminal example"][l]);
            let scale =
                (ui.available_width() / wh.x).min(ui.ctx().screen_rect().height() * 0.32 / wh.y);
            let (frame_rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), wh.y * scale), Sense::hover());
            let r = Rect::from_center_size(frame_rect.center(), wh * scale);
            let active = a[BG] != "none";
            if ui.is_rect_visible(r) {
                ui.painter()
                    .rect_filled(frame_rect, 4., controls::rgb(0x07090f));
                let pen = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                let timed = self
                    .last_output
                    .is_some_and(|last| last.elapsed() < std::time::Duration::from_secs(3));
                if active && let Some(frame) = frame {
                    let motion = self
                        .preview
                        .get_or_insert_with(|| Box::new(Motion::new(&[])));
                    motion.draw(
                        &pen,
                        r,
                        a["terminalBackgroundPaused"] == true
                            || (a["terminalBackgroundPauseOnOutput"] == true && timed),
                        a,
                        Some((frame, &mut self.filter, false, CornerRadius::ZERO)),
                    );
                }
                let sample = if self.output == 0 {
                    "preview$ _".into()
                } else {
                    format!(
                        "{} #{}",
                        ["Получен вывод", "Output received"][l],
                        self.output
                    )
                };
                let font = (r.width() / 25.).clamp(6., 14.);
                for (i, line) in [
                    "preview$ npm run build",
                    ["Сборка завершена успешно.", "Build completed successfully."][l],
                    &sample,
                ]
                .iter()
                .enumerate()
                {
                    let at = r.min + vec2(font, font * (1. + 1.58 * i as f32));
                    let text = pen.layout_no_wrap((*line).into(), fonts::code(font), c.fg);
                    if a["terminalBackgroundReadability"] == true {
                        let strength = a[READ].as_f64().unwrap_or(60.) as f32 / 100.;
                        pen.rect_filled(
                            Rect::from_min_size(at, text.size()),
                            2.,
                            Color32::BLACK.gamma_multiply(strength),
                        );
                    }
                    pen.galley(at, text, c.fg);
                }
            }
            if !active {
                self.preview = None;
                ui.weak(
                    [
                        "Выберите фон в каталоге.",
                        "Choose a background in the catalog.",
                    ][l],
                );
            }
            ui.weak(format!(
                "{:.0} × {:.0} · {}",
                wh.x,
                wh.y,
                ["Изменения видны сразу", "Changes appear immediately"][l]
            ));
            if ui
                .add_enabled(
                    active
                        && a["terminalBackgroundPauseOnOutput"] == true
                        && a["terminalBackgroundPaused"] != true,
                    Button::new(["Проверить паузу при выводе", "Test pause during output"][l]),
                )
                .clicked()
            {
                self.output = self.output.saturating_add(1);
                self.last_output = Some(std::time::Instant::now());
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(3));
            }
        });
    }
    fn presets(
        &mut self,
        ui: &mut Ui,
        p: &mut Value,
        a: &mut Value,
        l: usize,
        c: controls::Palette,
    ) -> bool {
        let mut changed = false;
        ui.strong(["Пресеты оформления фона", "Background appearance presets"][l]);
        let saved = p[SAVED].as_array().map_or(&[][..], Vec::as_slice);
        self.preset = self.preset.filter(|i| *i < saved.len());
        let label = self
            .preset
            .and_then(|i| saved[i]["name"].as_str())
            .unwrap_or(["Выберите пресет", "Choose a preset"][l]);
        ComboBox::from_id_salt("preset")
            .width(ui.available_width())
            .selected_text(label)
            .show_ui(ui, |ui| {
                for (i, entry) in saved.iter().enumerate().take(64) {
                    if ui
                        .selectable_value(
                            &mut self.preset,
                            Some(i),
                            entry["name"].as_str().unwrap_or("?"),
                        )
                        .changed()
                    {
                        self.remove = None
                    }
                }
            });
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.preset.is_some(),
                    controls::action(["Применить", "Apply"][l], c.accent),
                )
                .clicked()
                && let Some(i) = self.preset
            {
                *a = appearance(&p[SAVED][i]["appearance"]);
                save(p, self.scope, a.clone());
                changed = true;
            }
            if ui
                .add_enabled(
                    self.preset.is_some(),
                    Button::new(["Перезаписать", "Overwrite"][l]),
                )
                .clicked()
                && let Some(i) = self.preset
            {
                p[SAVED][i]["appearance"] = appearance(a);
                changed = true;
            }
            if let Some(i) = self.remove.filter(|i| Some(*i) == self.preset) {
                if ui.button(["Удалить", "Delete"][l]).clicked() {
                    p[SAVED].as_array_mut().unwrap().remove(i);
                    self.preset = None;
                    self.remove = None;
                    changed = true;
                }
                if ui.button(["Отмена", "Cancel"][l]).clicked() {
                    self.remove = None
                }
            } else if ui
                .add_enabled(self.preset.is_some(), Button::new(["Удалить", "Delete"][l]))
                .clicked()
            {
                self.remove = self.preset
            }
        });
        let field = ui.add(
            controls::entry(&mut self.name, ["Название пресета", "Preset name"][l]).char_limit(80),
        );
        let ready = !self.name.trim().is_empty();
        if ui
            .add_enabled(
                ready,
                controls::action(["Сохранить текущий", "Save current"][l], c.accent),
            )
            .clicked()
            || ready && field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
        {
            if preset(p, &self.name, a) {
                self.preset = Some(p[SAVED].as_array().unwrap().len() - 1);
                self.name.clear();
                self.notice.clear();
                self.remove = None;
                changed = true;
            } else {
                self.notice = [
                    "Используйте уникальное имя, максимум 64 пресета",
                    "Use a unique name, up to 64 presets",
                ][l]
                    .into();
            }
        }
        if !self.notice.is_empty() {
            ui.weak(&self.notice);
        }
        changed
    }
    fn adjust(
        &mut self,
        ui: &mut Ui,
        p: &mut Value,
        a: &mut Value,
        l: usize,
        colors: controls::Palette,
    ) -> bool {
        let mut edited = false;
        let mut changed = false;
        for (key, ru, en) in SWITCHES {
            let title = [ru, en][l];
            ui.horizontal(|ui| {
                ui.add_sized([ui.available_width() * 0.49, 32.], Label::new(title));
                edited |= controls::bool_choice_colored(ui, a, key, l, colors);
            });
        }
        for (key, ru, en) in [
            (
                "terminalBackgroundSynchronized",
                "Синхронизация анимаций",
                "Synchronize animations",
            ),
            (
                "terminalBackgroundPauseInactive",
                "Пауза в неактивных терминалах",
                "Pause inactive terminals",
            ),
        ] {
            ui.horizontal(|ui| {
                ui.add_sized([ui.available_width() * 0.49, 32.], Label::new([ru, en][l]));
                changed |= controls::bool_choice(ui, p, key, l);
            });
        }
        for (key, min, max, step, ru, en) in
            SPEC.into_iter()
                .chain([(READ, 0., 100., 1., "Подложка текста", "Text backdrop")])
        {
            let mut value = a[key].as_f64().unwrap_or(min);
            ui.horizontal(|ui| {
                ui.add_sized([ui.available_width() * 0.39, 26.], Label::new([ru, en][l]));
                let label = if key == "terminalBackgroundSpeed" {
                    format!("{value:.2}×")
                } else {
                    format!("{value:.0}%")
                };
                if controls::slider(ui, &mut value, min..=max, step, &label, colors).changed() {
                    a[key] = json!(value);
                    edited = true;
                }
            });
        }
        if edited {
            save(p, self.scope, a.clone());
            changed = true
        }
        changed
    }
}
#[test]
fn two_scopes_and_reusable_presets() {
    let mut p = settings::defaults();
    let mut local = appearance(&p);
    local[BG] = json!("night-coast");
    local["terminalBackgroundContrast"] = json!(300);
    save(&mut p, Some(1), local.clone());
    assert_eq!(for_card(&p, 1)[BG], "night-coast");
    assert_eq!(for_card(&p, 1)["terminalBackgroundContrast"], 200.);
    assert_eq!(for_card(&p, 2)[BG], "none");
    assert!(preset(&mut p, "coast", &local));
    assert!(!preset(&mut p, "coast", &local));
    assert_eq!(p[SAVED][0]["appearance"][BG], "night-coast");
    let before = p[OVERRIDES].clone();
    mark(&mut p, STAR, "night-coast");
    mark(&mut p, HIDDEN, "night-coast");
    mark(&mut p, HIDDEN, "night-coast");
    assert!(has(&p, STAR, "night-coast"));
    assert!(!has(&p, HIDDEN, "night-coast"));
    assert_eq!(p[OVERRIDES], before);
}

#[cfg(test)]
#[test]
fn disable_all_keeps_presets_favorites_and_other_settings() {
    let mut p = settings::defaults();
    let mut a = appearance(&p);
    a[BG] = json!("night-coast");
    save(&mut p, None, a.clone());
    save(&mut p, Some(27), a.clone());
    assert!(preset(&mut p, "coast", &a));
    mark(&mut p, STAR, "night-coast");
    let saved = p[SAVED].clone();
    let clock = p["homeLayout"].clone();
    assert!(has_any(&p));
    disable_all(&mut p);
    assert!(!has_any(&p));
    assert_eq!(p[SAVED], saved);
    assert!(has(&p, STAR, "night-coast"));
    assert_eq!(p["homeLayout"], clock);
    assert_eq!(for_card(&p, 27)[BG], "none");
}
#[cfg(test)]
#[test]
fn editing_tabs_are_nonmutating_and_fit_small_panels() {
    let mut p = settings::defaults();
    let before = p.clone();
    let ctx = Context::default();
    fonts::apply(&ctx, &p);
    for (lang, width) in [(0, 372.), (1, 432.), (0, 858.)] {
        let mut editor = Editor::default();
        for tab in 0..3 {
            editor.tab = tab;
            for _ in 0..2 {
                let _ = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1330.))),
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            let edge = ui.max_rect().right();
                            assert!(!editor.show(ui, &mut p, &[], lang, None));
                            assert!(
                                ui.min_rect().right() <= edge + 1.,
                                "tab {tab} at width {width}: {:?}, edge {edge}",
                                ui.min_rect()
                            );
                        });
                    },
                );
            }
            assert_eq!(p, before);
        }
    }
}

impl Editor {
    /// The desktop's canvas uses a single gallery of bundled backgrounds and installed pixel packs.
    pub(crate) fn canvas(
        &mut self,
        ui: &mut Ui,
        p: &mut Value,
        l: usize,
        workshop: &mut Option<usize>,
    ) -> bool {
        const KEY: &str = "canvasBackground";
        let c = controls::palette(p);
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(controls::action(
                    ["Мастерская обоев и Home", "Wallpaper and Home workshop"][l],
                    c.accent,
                ))
                .clicked()
            {
                *workshop = Some(0);
            }
            if p[KEY] != "none" {
                let paused = p["canvasBackgroundPaused"] == true;
                let title = if paused {
                    ["Продолжить анимацию", "Resume animation"][l]
                } else {
                    ["Приостановить анимацию", "Pause animation"][l]
                };
                if ui.add(controls::action(title, c.accent)).clicked() {
                    p["canvasBackgroundPaused"] = json!(!paused);
                    changed = true;
                }
            }
        });
        let off = p[KEY] == "none";
        let none = Button::new(
            [
                "Без картинки — выбранный цвет и узор",
                "No image — selected color and pattern",
            ][l],
        )
        .corner_radius(7.)
        .stroke((1., if off { c.accent } else { c.soft }))
        .fill(c.soft);
        if ui.add_sized([ui.available_width(), 42.], none).clicked() && !off {
            p[KEY] = json!("none");
            changed = true;
        }
        self.downloads.header(ui, l, c);
        if self.canvas.is_empty() {
            self.canvas.extend(
                catalog::BUNDLED
                    .iter()
                    .map(|row| (row.0, row.1))
                    .chain(
                        catalog::canvases()
                            .iter()
                            .map(|piece| (piece.id.as_str(), piece.name.as_str())),
                    )
                    .map(|(id, name)| CanvasPreview {
                        id: id.into(),
                        name: name.into(),
                        texture: Default::default(),
                    })
                    .chain(
                        crate::border::pack::all()
                            .into_iter()
                            .filter(|item| !item.bundled && !catalog::known_canvas(&item.id))
                            .map(|item| CanvasPreview {
                                id: item.id.clone(),
                                name: item.name.clone(),
                                texture: Default::default(),
                            }),
                    ),
            );
        }
        let columns = if ui.available_width() < 354. { 2 } else { 3 };
        ui.spacing_mut().item_spacing = vec2(9., 9.);
        let idle = self
            .canvas
            .iter()
            .all(|item| item.texture.get().is_none_or(|t| t.get().is_some()));
        let mut pending = Vec::new();
        for row in self.canvas.chunks(columns) {
            ui.columns(columns, |cols| {
                for (ui, item) in cols.iter_mut().zip(row) {
                    let label = if item.id.starts_with("pixel:") {
                        &item.name
                    } else {
                        settings::text(&item.name, l)
                    };
                    let width = ui.available_width();
                    let size = vec2((width - 18.).max(1.), (width - 18.).max(1.) * 2. / 3.);
                    let official = catalog::known_canvas(&item.id);
                    let missing = item.id.starts_with("pixel:")
                        && official
                        && !self.downloads.present(&item.id);
                    let (r, response) = ui.allocate_exact_size(
                        vec2(width, size.y + if official { 62. } else { 42. }),
                        Sense::click(),
                    );
                    let response = response
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(label);
                    let selected = p[KEY] == item.id;
                    response.widget_info(|| {
                        WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, label)
                    });
                    if response.clicked() {
                        if missing {
                            self.downloads.start(ui.ctx(), Some(&item.id));
                        } else if !selected {
                            p[KEY] = json!(item.id);
                            changed = true;
                        }
                    }
                    if !ui.is_rect_visible(r) {
                        continue;
                    }
                    let hover = crate::easing::state(
                        ui.ctx(),
                        response.id.with("hover"),
                        response.hovered(),
                        0.15,
                        crate::easing::ease,
                    );
                    let pen = ui.painter();
                    pen.rect_filled(r, 7., c.soft.lerp_to_gamma(c.secondary, hover * 0.22));
                    if selected || response.has_focus() {
                        pen.rect_stroke(
                            r,
                            7.,
                            (2., if selected { c.accent } else { c.secondary }),
                            StrokeKind::Inside,
                        );
                    }
                    let picture = Rect::from_min_size(r.min + Vec2::splat(9.), size);
                    if idle && item.texture.get().is_none() {
                        let cell = std::sync::Arc::new(std::sync::OnceLock::new());
                        let _ = item.texture.set(cell.clone());
                        pending.push((item.id.clone(), cell));
                    }
                    if let Some(Some(tex)) = item.texture.get().and_then(|v| v.get()) {
                        let ratio = tex.aspect_ratio() / (size.x / size.y);
                        let uv = Rect::from_center_size(
                            pos2(0.5, 0.5),
                            vec2((1. / ratio).min(1.), ratio.min(1.)),
                        );
                        pen.add(
                            epaint::RectShape::filled(picture, 6., Color32::WHITE)
                                .with_texture(tex.id(), uv),
                        );
                    } else {
                        pen.rect_filled(picture, 6., c.base);
                        crate::skin::glyph(pen, picture.center(), "image", 21., c.muted);
                    }
                    let title =
                        crate::card_summary::line(pen, label, fonts::strong(12.), c.fg, size.x, 0.);
                    pen.galley(picture.left_bottom() + vec2(0., 8.), title, c.fg);
                    if official {
                        let key = if item.id.starts_with("pixel:") {
                            std::borrow::Cow::Borrowed(item.id.as_str())
                        } else {
                            std::borrow::Cow::Owned(format!("canvas:{}", item.id))
                        };
                        self.downloads.footer(pen, r, &key, l, c);
                    }
                }
            });
        }
        if !pending.is_empty() {
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                for (key, cell) in pending {
                    if std::sync::Arc::strong_count(&cell) == 1 {
                        break;
                    }
                    let thumb = catalog::canvas_preview(&key)
                        .map(|image| ctx.load_texture(key, image, TextureOptions::NEAREST));
                    let _ = cell.set(thumb);
                    ctx.request_repaint();
                }
            });
        }
        let key = p[KEY].as_str().unwrap_or("none");
        if key.starts_with("pixel:") && !catalog::available(key, false) {
            ui.small(
                [
                    "Выбранный пользовательский фон недоступен.",
                    "The selected custom background is unavailable.",
                ][l],
            );
        }
        if key != "none" && !key.starts_with("wallpaper:") {
            let fit = |ui: &mut Ui| {
                let fit = p["canvasBackgroundFit"] == "contain";
                if let Some(index) = controls::segments(
                    ui,
                    c,
                    &[
                        ["Показать целиком", "Fit"][l],
                        ["Заполнить экран", "Fill"][l],
                    ],
                    Some(usize::from(!fit)),
                    2,
                ) {
                    p["canvasBackgroundFit"] = json!(["contain", "cover"][index]);
                    changed = true;
                }
            };
            let label = ["Масштаб фона", "Background fit"][l];
            if ui.available_width() > 398. {
                ui.horizontal(|ui| {
                    ui.weak(label);
                    ui.vertical(fit);
                });
            } else {
                ui.weak(label);
                ui.vertical(fit);
            }
        }
        changed
    }
}

#[test]
fn canvas_wallpaper_selection_pause_fit_and_release() {
    let ctx = Context::default();
    let mut editor = Editor::default();
    let mut p = settings::defaults();
    fonts::apply(&ctx, &p);
    let frame = |editor: &mut Editor, p: &mut Value, events| {
        let result = ctx.run(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(770., 1650.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    editor.canvas(ui, p, 1, &mut None);
                });
            },
        );
        crate::ui_tests::labels(&result)
    };
    let before = p.clone();
    let labels = frame(&mut editor, &mut p, vec![]);
    assert_eq!(
        labels
            .iter()
            .filter(|(label, _)| label.starts_with("Built in ·"))
            .count(),
        catalog::BUNDLED.len(),
        "the built-in cat canvas and terminal cat use separate assets"
    );
    assert!(
        labels
            .iter()
            .any(|(label, _)| label.contains("Total download · 115.6 MiB"))
    );
    assert_eq!(before, p);
    assert!(
        editor
            .canvas
            .iter()
            .take(12)
            .all(|item| item.texture.get().is_some()),
        "queue every visible built-in preview on the first frame"
    );
    assert_eq!(
        editor.canvas.len(),
        catalog::BUNDLED.len()
            + catalog::canvases().len()
            + crate::border::pack::all()
                .iter()
                .filter(|p| !p.bundled)
                .count()
    );
    assert!(
        !labels
            .iter()
            .any(|(s, _)| s == "—" || s == "canvasBackgroundPaused" || s == "Pause animation")
    );
    for label in [
        settings::text("borderSkinSakura", 1),
        "Pause animation",
        "Fit",
    ] {
        let labels = frame(&mut editor, &mut p, vec![]);
        let pos = labels
            .iter()
            .find(|(s, _)| s == label)
            .unwrap_or_else(|| panic!("{label} missing"))
            .1
            .center();
        frame(&mut editor, &mut p, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                &mut editor,
                &mut p,
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
    }
    assert_eq!(p["canvasBackground"], "sakura");
    assert_eq!(p["canvasBackgroundPaused"], true);
    assert_eq!(p["canvasBackgroundFit"], "contain");
    p["canvasBackground"] = json!("pixel:missing");
    let labels = frame(&mut editor, &mut p, vec![]);
    assert!(
        labels
            .iter()
            .any(|(s, _)| s.contains("custom background is unavailable"))
    );
    assert_eq!(p["canvasBackground"], "pixel:missing");
    editor.close();
    assert!(editor.canvas.is_empty());
}
