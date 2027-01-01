use crate::fonts;
#[path = "setting_slider.rs"]
mod setting_slider;
use eframe::egui::*;
use serde_json::{Value, json};
pub use setting_slider::slider;

/// egui 0.32 doesn't implement Visuals::interact_cursor. Keep native text,
/// drag, resize and link cursors. A modal's backdrop has click + drag sense.
pub(crate) fn pointer_cursor(ctx: &Context) {
    if ctx.output(|o| o.cursor_icon != CursorIcon::Default) {
        return;
    }
    let ids = ctx.interaction_snapshot(|s| s.hovered.iter().copied().collect::<Vec<_>>());
    if ids.into_iter().any(|id| {
        ctx.read_response(id)
            .is_some_and(|r| r.enabled() && r.hovered() && r.sense == Sense::click())
    }) {
        ctx.set_cursor_icon(CursorIcon::PointingHand);
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub accent: Color32,
    pub secondary: Color32,
    pub rail: Color32,
    pub base: Color32,
    pub soft: Color32,
    pub muted: Color32,
    pub fg: Color32,
}
impl Palette {
    pub(crate) fn contrast(self) -> Color32 {
        rgb(match self.accent.to_array() {
            [0x38, 0xbd, 0xf8, _] => 0x040810,
            [0xf5, 0x9e, 0x0b, _] => 0x0f1216,
            [0x34, 0xd3, 0x99, _] => 0x08110b,
            [0xd9, 0x77, 0x46, _] => 0x181512,
            [0xbf, 0xc9, 0xee, _] => 0x362f3a,
            [0xa7, 0xc9, 0x91, _] => 0x252936,
            _ => 0x30313d,
        })
    }
}
pub fn palette(p: &Value) -> Palette {
    let colors = match p["appSkin"].as_str() {
        Some("midnight") => [0x38bdf8, 0x070a10, 0x0f1624, 0x1d2b45, 0x788ba8, 0xf8fafc],
        Some("signal") => [0xf59e0b, 0x0d1014, 0x151920, 0x222a36, 0x8494a8, 0xf8fafc],
        Some("greenhouse") => [0x34d399, 0x0c130f, 0x131f18, 0x203529, 0x7ca387, 0xf0fdf4],
        Some("atelier") => [0xd97746, 0x171614, 0x211f1c, 0x2f2c27, 0x9c9384, 0xf2eee8],
        _ => match p["palette"].as_str() {
            Some("lilac") => [0xbfc9ee, 0x403c48, 0x37333e, 0x494351, 0xbdb8ca, 0xf8f7f1],
            Some("night") => [0xa7c991, 0x212530, 0x161923, 0x2e3341, 0xbfc1cb, 0xf8f7f1],
            _ => [0xb8cf99, 0x3d3c4a, 0x353442, 0x424251, 0xbdbdc7, 0xf8f7f1],
        },
    };
    let [accent, rail, base, soft, muted, fg] = colors.map(rgb);
    let secondary = rgb(match p["appSkin"].as_str() {
        Some("midnight") => 0x818cf8,
        Some("signal") => 0x38bdf8,
        Some("greenhouse") => 0x6ee7b7,
        Some("atelier") => 0xc99a5e,
        _ => match p["palette"].as_str() {
            Some("lilac") => 0xe0dbef,
            Some("night") => 0xd0ddbf,
            _ => 0xd8e1c5,
        },
    });
    Palette {
        accent,
        secondary,
        rail,
        base,
        soft,
        muted,
        fg,
    }
}
pub fn rgb(n: u32) -> Color32 {
    Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}
pub fn canvas_color(s: &str) -> Color32 {
    rgb(match s {
        "sage" => 0xaaa7a2,
        "lilac" => 0xb8adb9,
        "sand" => 0xb9ad96,
        "mist" => 0xa9b9bd,
        "rose" => 0xb9a6ad,
        "slate" => 0x262b36,
        _ => 0x222632,
    })
}
pub fn background(prefs: &Value, kind: &str, color: Color32) -> Color32 {
    let t = &prefs["windowTransparency"];
    let pct = t[kind]
        .as_f64()
        .or_else(|| t["all"].as_f64())
        .unwrap_or(0.)
        .clamp(0., 100.);
    color.gamma_multiply(1. - pct as f32 * 0.01)
}
pub fn popup_shadow(prefs: &Value, opacity: f32) -> epaint::Shadow {
    let color = if prefs["palette"] == "night" {
        Color32::from_black_alpha(122)
    } else {
        Color32::from_rgba_unmultiplied(25, 25, 35, 87)
    };
    epaint::Shadow {
        offset: [0, 30],
        blur: 70,
        spread: 0,
        color: color.gamma_multiply(opacity),
    }
}
pub fn card(ui: &mut Ui, colors: Palette, render: impl FnOnce(&mut Ui)) {
    Frame::new()
        .inner_margin(11)
        .corner_radius(11.)
        .fill(colors.soft)
        .stroke((1., colors.fg.gamma_multiply(0.04)))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8., 7.);
            ui.spacing_mut().interact_size.y = 30.;
            ui.visuals_mut().text_edit_bg_color =
                Some(colors.soft.lerp_to_gamma(colors.base, 0.18));
            ui.visuals_mut().extreme_bg_color = colors.base;
            ui.visuals_mut().widgets.inactive.weak_bg_fill =
                colors.soft.lerp_to_gamma(colors.fg, 0.065);
            render(ui);
        });
}
pub fn action_width(ui: &Ui, label: &str) -> f32 {
    let text = ui
        .painter()
        .layout_no_wrap(label.into(), fonts::strong(12.5), crate::BASE);
    text.size().x.ceil() + ui.spacing().button_padding.x * 2. + 2.
}

pub fn action(label: &str, background: Color32) -> Button<'static> {
    Button::new(
        RichText::new(label.to_owned())
            .font(fonts::strong(12.5))
            .color(crate::BASE),
    )
    .fill(background)
    .corner_radius(8.)
    .min_size(vec2(0., 32.))
    .wrap()
}
pub fn check(ui: &mut Ui, b: &mut bool, label: &str, accent: Color32) -> bool {
    ui.horizontal(|ui| {
        let click = crate::appearance::toggle(ui, b, label, accent);
        let description = ui
            .add(Label::new(label).wrap().sense(Sense::click()))
            .on_hover_cursor(CursorIcon::PointingHand);
        if description.clicked() {
            *b = !*b;
            true
        } else {
            click.changed()
        }
    })
    .inner
}
pub fn entry<'a>(field: &'a mut String, placeholder: &str) -> TextEdit<'a> {
    TextEdit::singleline(field)
        .desired_width(f32::INFINITY)
        .margin(vec2(10., 7.))
        .font(FontId::proportional(13.))
        .char_limit(4096)
        .hint_text(placeholder.to_owned())
}
fn set_transparency(t: &mut Value, key: &str, value: u64) -> bool {
    let inherited = if key == "all" {
        0
    } else {
        t["all"].as_u64().unwrap_or(0)
    };
    if value == inherited {
        return t
            .as_object_mut()
            .and_then(|object| object.remove(key))
            .is_some();
    }
    if t[key] == value {
        return false;
    }
    if !t.is_object() {
        *t = json!({});
    }
    t[key] = json!(value);
    true
}

pub fn transparency(ui: &mut Ui, prefs: &mut Value, l: usize) -> bool {
    let mut changed = false;
    let c = palette(prefs);
    let t = &mut prefs["windowTransparency"];
    let tiles = [
        ("all", "windowAll", "sliders-horizontal"),
        ("terminal", "appearanceTabTerminals", "terminal"),
        ("widget", "windowWidgets", "home"),
        ("browser", "browser", "globe"),
        ("files", "files", "folder"),
        ("material", "windowMaterials", "file-text"),
        ("note", "windowNotes", "sticky-note"),
        ("plugin", "plugins", "blocks"),
    ];
    let count = if ui.available_width() < 580. { 1 } else { 2 };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(9., 9.);
        for row in tiles.chunks(count) {
            ui.columns(count, |columns| {
                for (ui, &(key, label, icon)) in columns.iter_mut().zip(row) {
                    let all = key == "all";
                    let fill = if all {
                        c.base.lerp_to_gamma(c.accent, 0.09)
                    } else {
                        c.base.lerp_to_gamma(c.soft, 0.65)
                    };
                    let stroke = if all {
                        c.accent.gamma_multiply(0.45)
                    } else {
                        c.fg.gamma_multiply(0.10)
                    };
                    Frame::new()
                        .inner_margin(Margin::symmetric(13, 10))
                        .corner_radius(12.)
                        .stroke((1., stroke))
                        .fill(fill)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 7.;
                            let title = crate::settings::text(label, l);
                            let reset = crate::settings::text(
                                if all {
                                    "windowReset"
                                } else {
                                    "windowResetDefault"
                                },
                                l,
                            );
                            let mut value = t[key]
                                .as_u64()
                                .or_else(|| t["all"].as_u64())
                                .unwrap_or(0)
                                .min(100);
                            let enabled = if all {
                                t.as_object().is_some_and(|obj| !obj.is_empty())
                            } else {
                                value != 0
                            };
                            let width = ui.available_width();
                            let small = fonts::strong(10.8);
                            let reset_width = ui
                                .painter()
                                .layout_no_wrap(reset.to_owned(), small.clone(), c.fg)
                                .size()
                                .x
                                + 33.;
                            let stacked = width < reset_width + 138.;
                            let (r, _) = ui.allocate_exact_size(
                                vec2(width, if stacked { 51. } else { 25. }),
                                Sense::hover(),
                            );
                            let center = r.left_top() + vec2(8., 12.5);
                            let right = Rect::from_min_size(
                                r.right_bottom() - vec2(reset_width.min(width), 25.),
                                vec2(reset_width.min(width), 25.),
                            );
                            crate::skin::glyph(ui.painter(), center, icon, 15., c.accent);
                            ui.painter().text(
                                center + vec2(14., 0.),
                                Align2::LEFT_CENTER,
                                title,
                                fonts::fit(
                                    ui.ctx(),
                                    title,
                                    12.35,
                                    if stacked {
                                        width - 22.
                                    } else {
                                        width - reset_width - 26.
                                    },
                                ),
                                c.fg,
                            );
                            let response = ui.interact(
                                right,
                                ui.id().with(("transparency-reset", key)),
                                if enabled {
                                    Sense::click()
                                } else {
                                    Sense::hover()
                                },
                            );
                            response.widget_info(|| {
                                WidgetInfo::labeled(
                                    WidgetType::Button,
                                    enabled,
                                    format!("{title} · {reset}"),
                                )
                            });
                            let hot = crate::easing::state(
                                ui.ctx(),
                                response.id.with("reset-hover"),
                                enabled && (response.hovered() || response.has_focus()),
                                0.18,
                                crate::easing::ease,
                            );
                            let tint = if enabled {
                                c.fg.lerp_to_gamma(c.contrast(), hot)
                            } else {
                                c.muted
                            };
                            if enabled {
                                ui.painter().rect_filled(
                                    right,
                                    7.,
                                    c.base.lerp_to_gamma(c.accent, hot),
                                );
                                if response.clicked() {
                                    if all {
                                        *t = json!({});
                                        changed = true;
                                    } else {
                                        changed |= set_transparency(t, key, 0);
                                    }
                                    value = 0;
                                }
                            }
                            crate::skin::glyph(
                                ui.painter(),
                                right.left_center() + vec2(13., 0.),
                                "rotate-ccw",
                                12.,
                                tint,
                            );
                            ui.painter().text(
                                right.left_center() + vec2(24., 0.),
                                Align2::LEFT_CENTER,
                                reset,
                                small,
                                tint,
                            );
                            if setting_slider::alpha(ui, &mut value, c, title).changed() {
                                changed |= set_transparency(t, key, value);
                            }
                        });
                }
            });
        }
    });
    changed
}
pub fn segments(
    ui: &mut Ui,
    colors: Palette,
    labels: &[&str],
    active: Option<usize>,
    columns: usize,
) -> Option<usize> {
    segment_grid(ui, colors, labels, active, columns, false)
}
pub fn mode_grid(
    ui: &mut Ui,
    colors: Palette,
    labels: &[&str],
    active: Option<usize>,
) -> Option<usize> {
    segment_grid(ui, colors, labels, active, 3, true)
}
fn segment_grid(
    ui: &mut Ui,
    colors: Palette,
    labels: &[&str],
    active: Option<usize>,
    columns: usize,
    wrap: bool,
) -> Option<usize> {
    if labels.is_empty() {
        return None;
    }
    let font = fonts::strong(if wrap { 11. } else { 12. });
    let measure = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.into(), font.clone(), colors.fg)
            .size()
            .x
    };
    let min = if wrap {
        labels
            .iter()
            .flat_map(|s| s.split_whitespace())
            .map(measure)
            .fold(0., f32::max)
            + 8.
    } else {
        labels.iter().map(|s| measure(s)).fold(0., f32::max) + 14.
    };
    let fit = ((ui.available_width() - 6.) / min.max(32.)) as usize;
    let columns = if wrap {
        columns
    } else {
        columns.min(labels.len())
    }
    .min(fit)
    .max(1);
    let pitch = (ui.available_width() - 6.) / columns as f32;
    let mut y = 3.;
    let mut cells = Vec::with_capacity(labels.len());
    let mut copy = Vec::with_capacity(labels.len());
    for row in labels.chunks(columns) {
        let mut height = if wrap { 27_f32 } else { 29_f32 };
        for &name in row {
            let label = ui.painter().layout(
                name.into(),
                font.clone(),
                Color32::PLACEHOLDER,
                (pitch - 7.).max(1.),
            );
            height = height.max(label.size().y + 10.);
            copy.push(label);
        }
        for col in 0..row.len() {
            cells.push(Rect::from_min_size(
                pos2(3. + col as f32 * pitch, y),
                vec2((pitch - 1.).max(1.), height - 1.),
            ));
        }
        y += height + if wrap { 2. } else { 1. };
    }
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), y + 2.), Sense::hover());
    let fill = if wrap {
        colors.base.lerp_to_gamma(colors.soft, 0.78)
    } else {
        colors.soft
    };
    ui.painter().rect_filled(r, 9., fill);
    let mut next = None;
    let cell = |i: usize| cells[i];
    if let Some(i) = active.filter(|i| *i < labels.len()) {
        let indicator =
            crate::easing::indicator(ui.ctx(), ui.next_auto_id().with("segments"), cell(i), false);
        ui.painter()
            .with_clip_rect(ui.clip_rect().intersect(r))
            .rect_filled(indicator.translate(r.min.to_vec2()), 7., colors.accent);
    }
    for (i, label) in labels.iter().enumerate() {
        let rect = cell(i).translate(r.min.to_vec2());
        let resp = ui
            .interact(rect, ui.next_auto_id().with(i), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let selected = active == Some(i);
        resp.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, selected, *label));
        let pen = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        if resp.hovered() || resp.has_focus() {
            pen.rect_filled(rect, 7., Color32::from_white_alpha(20));
        }
        let text = &copy[i];
        pen.galley(
            rect.center() - text.size() * 0.5,
            text.clone(),
            if selected {
                Color32::from_rgb(12, 18, 25)
            } else {
                colors.muted
            },
        );
        if resp.clicked() {
            next = Some(i)
        }
    }
    next
}
pub fn bool_choice(ui: &mut Ui, p: &mut Value, k: &str, l: usize) -> bool {
    let colors = palette(p);
    bool_choice_colored(ui, p, k, l, colors)
}
pub fn bool_choice_colored(ui: &mut Ui, p: &mut Value, k: &str, l: usize, colors: Palette) -> bool {
    let labels = if k.starts_with("persist") {
        [
            crate::settings::text("doNotSave", l),
            crate::settings::text("saveAndContinue", l),
        ]
    } else {
        [
            crate::settings::text("on", l),
            crate::settings::text("off", l),
        ]
    };
    let persist = k.starts_with("persist");
    let selected = usize::from((p[k] == true) == persist);
    if let Some(n) = segments(ui, colors, &labels, Some(selected), 2)
        && n != selected
    {
        p[k] = json!((n == 1) == persist);
        true
    } else {
        false
    }
}
pub fn swatches(
    ui: &mut Ui,
    values: &[&str],
    labels: &[&str],
    colors: Palette,
    selected: Option<usize>,
) -> Option<usize> {
    let mut next = None;
    for (n, chunk) in values.chunks(4).enumerate() {
        ui.columns(4, |cols| {
            for (j, &v) in chunk.iter().enumerate() {
                let i = n * 4 + j;
                let ui = &mut cols[j];
                let (r, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 46.), Sense::click());
                let p = ui.painter();
                p.rect_filled(r, 6., colors.soft);
                if resp.hovered() || selected == Some(i) {
                    p.rect_stroke(r, 6., (1.5, colors.accent), StrokeKind::Inside);
                }
                p.rect_filled(
                    Rect::from_min_size(
                        r.min + Vec2::splat(4.),
                        vec2((r.width() - 8.).max(1.), 21.),
                    ),
                    5.,
                    canvas_color(v),
                );
                p.text(
                    r.center_bottom() - vec2(0., 10.),
                    Align2::CENTER_CENTER,
                    labels[i],
                    fonts::strong(10.),
                    colors.fg,
                );
                if resp.clicked() {
                    next = Some(i)
                }
            }
        });
    }
    next
}
pub fn terminal_padding(ui: &mut Ui, p: &mut Value, l: usize, c: Palette, menu: bool) -> bool {
    let modes = ["none", "comfortable", "spacious", "custom"];
    let names = [
        "terminalPaddingNone",
        "terminalPaddingComfortable",
        "terminalPaddingSpacious",
        "terminalPaddingCustom",
    ]
    .map(|s| crate::settings::text(s, l));
    let current = modes
        .iter()
        .position(|k| p["terminalPadding"] == *k)
        .unwrap_or(1);
    let mut changed = false;
    if let Some(n) = segments(ui, c, &names, Some(current), 4)
        && n != current
    {
        p["terminalPadding"] = json!(modes[n]);
        changed = true;
    }
    if menu || p["terminalPadding"] == "custom" {
        let mut value = crate::workspace::padding(p).x as f64;
        let label = format!("{value:.0} px");
        if slider(ui, &mut value, 0.0..=48., 1., &label, c).changed() {
            p["terminalPadding"] = json!("custom");
            p["terminalPaddingPx"] = json!(value as u32);
            changed = true;
        }
    }
    changed
}

pub fn hook_row(
    ui: &mut Ui,
    prefs: &mut Value,
    key: &str,
    title: &str,
    description: &str,
    l: usize,
    c: Palette,
) -> bool {
    let on = prefs[key] == true;
    if hook_switch(ui, on, title, description, l, c) {
        prefs[key] = json!(!on);
        return true;
    }
    false
}

pub(crate) fn hook_switch(
    ui: &mut Ui,
    on: bool,
    title: &str,
    description: &str,
    l: usize,
    c: Palette,
) -> bool {
    let label = crate::settings::text(if on { "on" } else { "off" }, l);
    let font = fonts::strong(10.5);
    let button_width = (ui
        .painter()
        .layout_no_wrap(label.into(), font.clone(), c.fg)
        .size()
        .x
        + 53.)
        .max(88.);
    let mut clicked = false;
    Frame::new()
        .fill(c.soft)
        .corner_radius(12.)
        .inner_margin(Margin::symmetric(11, 9))
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_width(width);
            let copy = |ui: &mut Ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                ui.label(RichText::new(title).font(fonts::strong(12.5)));
                ui.label(RichText::new(description).size(11.).color(c.muted));
            };
            let button = |ui: &mut Ui| {
                let (r, res) = ui.allocate_exact_size(vec2(button_width, 36.), Sense::click());
                let res = res.on_hover_cursor(CursorIcon::PointingHand);
                clicked = res.clicked();
                res.widget_info(|| {
                    WidgetInfo::selected(WidgetType::Checkbox, res.enabled(), on, title)
                });
                let hover = crate::easing::state(
                    ui.ctx(),
                    res.id.with("hover"),
                    res.hovered(),
                    0.15,
                    crate::easing::ease,
                );
                let phase = crate::easing::state(
                    ui.ctx(),
                    res.id.with("thumb"),
                    on,
                    0.16,
                    crate::easing::ease,
                );
                let ink = if on { crate::BASE } else { c.muted };
                let background = c.soft.lerp_to_gamma(c.accent, phase.max(hover * 0.12));
                let pen = ui.painter();
                pen.rect_filled(r, 10., background);
                if res.has_focus() {
                    pen.rect_stroke(r, 10., (1., c.secondary), StrokeKind::Inside);
                }
                let rail = Rect::from_center_size(r.left_center() + vec2(23., 0.), vec2(28., 17.));
                pen.rect_filled(rail, 9., c.rail.lerp_to_gamma(c.secondary, phase));
                pen.circle_filled(
                    rail.left_center() + vec2(8.5 + 11. * phase, 0.),
                    6.5,
                    c.secondary.lerp_to_gamma(c.rail, phase),
                );
                pen.text(
                    rail.right_center() + vec2(7., 0.),
                    Align2::LEFT_CENTER,
                    crate::settings::text(if on { "on" } else { "off" }, l),
                    font,
                    ink,
                );
            };
            if width > button_width + 164. {
                ui.horizontal(|ui| {
                    let left = width - button_width - ui.spacing().item_spacing.x - 1.;
                    ui.allocate_ui_with_layout(
                        vec2(left, 44.),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(left);
                            copy(ui);
                        },
                    );
                    button(ui)
                });
            } else {
                copy(ui);
                ui.vertical(button);
            }
        });
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matching_the_shared_percent_resumes_inheritance_but_zero_is_a_real_override() {
        let mut t = json!({"all":31,"browser":90});
        assert!(set_transparency(&mut t, "browser", 31));
        assert_eq!(t, json!({"all":31}));
        assert!(!set_transparency(&mut t, "browser", 31));
        assert!(set_transparency(&mut t, "browser", 0));
        assert_eq!(t, json!({"all":31,"browser":0}));
        assert!(set_transparency(&mut t, "all", 0));
        assert!(set_transparency(&mut t, "browser", 0));
        assert_eq!(t, json!({}));
    }
    #[test]
    fn resetting_one_transparency_control_overrides_a_nonzero_shared_value() {
        let ctx = Context::default();
        let mut prefs = crate::settings::defaults();
        crate::fonts::apply(&ctx, &prefs);
        prefs["windowTransparency"] = json!({"all":44,"terminal":77,"files":21});
        let render = |events: Vec<Event>, p: &mut Value| {
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(934., 750.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        transparency(ui, p, 1);
                    });
                },
            );
            crate::ui_tests::labels(&out)
        };
        for _ in 0..3 {
            render(vec![], &mut prefs);
        }
        for (target, expected) in [
            ("Reset", json!({"all":44,"terminal":0,"files":21})),
            ("Reset all", json!({})),
        ] {
            let labels = render(vec![], &mut prefs);
            let pos = labels
                .iter()
                .find(|(s, _)| s == target || target == "Reset" && s == "Reset to 0%")
                .unwrap()
                .1
                .center();
            render(vec![Event::PointerMoved(pos)], &mut prefs);
            for pressed in [true, false] {
                render(
                    vec![Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    }],
                    &mut prefs,
                );
            }
            assert_eq!(prefs["windowTransparency"], expected);
        }
    }
    #[test]
    fn zero_overrides_all() {
        let p = json!({"windowTransparency":{"all":75,"widget":0}});
        assert_eq!(background(&p, "widget", Color32::WHITE), Color32::WHITE);
        assert_eq!(background(&p, "terminal", Color32::WHITE).a(), 64);
    }
}

#[test]
fn hook_status_and_switch_have_one_hit_target_in_both_languages() {
    let ctx = Context::default();
    let mut p = crate::settings::defaults();
    crate::fonts::apply(&ctx, &p);
    let key = "agentLifecycleHooksEnabled";
    let c = palette(&p);
    for (l, width) in [(0, 660.), (1, 270.)] {
        p[key] = json!(false);
        let mut draw = |events| {
            let mut changed = false;
            let shapes = ctx.run(
                RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 430.))),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        changed |= hook_row(ui, &mut p, key, "CanvasTTY", "Preview 你好", l, c);
                    });
                },
            );
            (changed, crate::ui_tests::labels(&shapes))
        };
        draw(vec![]);
        let (_, labels) = draw(vec![]);
        let r = labels
            .iter()
            .find(|(v, _)| v == crate::settings::text("off", l))
            .unwrap()
            .1;
        assert!(r.right() <= width);
        let pos = r.center();
        draw(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let (changed, _) = draw(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
            assert_ne!(changed, pressed);
        }
        assert!(
            draw(vec![])
                .1
                .iter()
                .any(|(v, _)| v == crate::settings::text("on", l))
        );
        assert_eq!(p[key], true);
    }
}
