//! Workspace shortcut hints and the read-only list of current bindings.
use super::*;
use crate::{glyph, overlays::Shade};

fn overrides(prefs: &Value) -> (Option<&str>, Option<&str>) {
    let wheel = (prefs["canvasWheelCaptureMode"] == "key")
        .then(|| prefs["canvasWheelOverride"].as_str())
        .flatten();
    (wheel, prefs["canvasNavigationOverride"].as_str())
}

pub(crate) fn hint_size(prefs: &Value, expanded: bool) -> Vec2 {
    if prefs["showShortcutHints"] != true {
        return Vec2::ZERO;
    }
    let en = prefs["locale"] == "en";
    if !expanded {
        let px = crate::home::pixel(prefs);
        return vec2(22. + px * if en { 104. } else { 95. }, 18. + 15.4 * px);
    }
    let (wheel, nav) = overrides(prefs);
    let width = if en {
        224.
    } else if wheel.is_some() {
        312.
    } else {
        289.
    };
    let rows = 6 + usize::from(wheel.is_some()) + usize::from(nav.is_some());
    let unbound = [
        "home",
        "renameWindow",
        "closeWindow",
        "toggleFullscreen",
        "focusUp",
    ]
    .iter()
    .filter(|k| prefs["shortcuts"][**k].as_str().is_none_or(str::is_empty))
    .count();
    vec2(width, 70. + 34. * rows as f32 - 15. * unbound as f32)
}

pub(crate) fn hints(ui: &mut Ui, rect: Rect, prefs: &Value, expanded: &mut bool) -> bool {
    let l = usize::from(prefs["locale"] == "en");
    let title = text("keyboardShortcuts", l);
    let head =
        rect.with_max_y((rect.top() + 18. + 15.4 * crate::home::pixel(prefs)).min(rect.bottom()));
    let header = ui
        .interact(head, Id::new("hints"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    header.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, *expanded, title));
    let p = ui.painter();
    p.text(
        head.left_center() + vec2(11., 0.),
        Align2::LEFT_CENTER,
        title,
        fonts::fit(
            ui.ctx(),
            title,
            11. * crate::home::pixel(prefs),
            head.width() - 22.,
        ),
        Color32::WHITE,
    );
    if header.has_focus() {
        p.rect_stroke(head, 9., (1., Color32::WHITE), StrokeKind::Inside);
    }
    if header.clicked() {
        *expanded = !*expanded;
        ui.ctx().request_repaint();
        return false;
    }
    if !*expanded {
        return false;
    }
    let more = rect.with_min_y(rect.bottom() - 33.).shrink2(vec2(11., 0.));
    let inner = rect
        .shrink2(vec2(11., 0.))
        .with_min_y(head.bottom())
        .with_max_y(more.top() - 4.);
    let mut list = ui.new_child(
        UiBuilder::new()
            .id_salt("hint-rows")
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min)),
    );
    list.set_clip_rect(ui.clip_rect().intersect(inner));
    list.spacing_mut().item_spacing.y = 7.;
    let (wheel, nav) = overrides(prefs);
    ScrollArea::vertical()
        .auto_shrink([false, true])
        .max_height(inner.height())
        .show(&mut list, |ui| {
            let mut row = |key: &str, name: &'static str| {
                let value = display(key, cfg!(target_os = "macos"));
                let height = if key.is_empty() { 12. } else { 27. };
                let (row, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                let p = ui.painter();
                let key = p.layout_no_wrap(value, fonts::code(11.), Color32::WHITE);
                let width = (key.size().x + 16.).clamp(52., (row.width() - 55.).max(52.));
                let cap = row.with_max_x(row.left() + width);
                p.rect(
                    cap,
                    7.,
                    Color32::from_white_alpha(26),
                    (1., Color32::from_white_alpha(36)),
                    StrokeKind::Inside,
                );
                p.with_clip_rect(p.clip_rect().intersect(cap)).galley(
                    cap.center() - key.size() * 0.5,
                    key,
                    Color32::WHITE,
                );
                let title = text(name, l);
                p.text(
                    cap.right_center() + vec2(10., 0.),
                    Align2::LEFT_CENTER,
                    title,
                    fonts::fit(ui.ctx(), title, 11., row.width() - width - 10.),
                    Color32::from_white_alpha(169),
                );
            };
            for (action, name) in ACTIONS.iter().filter(|(key, _)| {
                matches!(
                    *key,
                    "home" | "renameWindow" | "closeWindow" | "toggleFullscreen" | "focusUp"
                )
            }) {
                row(
                    prefs["shortcuts"][*action].as_str().unwrap_or_default(),
                    name,
                );
            }
            row(text("shortcutShiftDrag", l), "marqueeSelectionHint");
            if let Some(key) = wheel {
                row(key, "canvasWheelOverrideHint")
            }
            if let Some(key) = nav {
                row(key, "canvasNavigationOverrideHint")
            }
        });
    let response = ui
        .interact(more, Id::new("hints-more"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let label = text("viewAllShortcuts", l);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let p = ui.painter();
    let ink = if response.hovered() || response.has_focus() {
        controls::palette(prefs).secondary
    } else {
        Color32::WHITE
    };
    p.hline(
        more.x_range(),
        more.top(),
        (1., Color32::from_white_alpha(31)),
    );
    p.text(
        more.left_center(),
        Align2::LEFT_CENTER,
        label,
        fonts::strong(11.),
        ink,
    );
    glyph(
        p,
        more.right_center() - vec2(7., 0.),
        "app-window",
        14.,
        ink,
    );
    response.clicked()
}

struct Sheet<'a> {
    prefs: &'a Value,
    l: usize,
    size: f32,
    colors: controls::Palette,
}

impl Sheet<'_> {
    fn binding(&self, name: &str) -> &str {
        self.prefs["shortcuts"][name].as_str().unwrap_or_default()
    }

    fn heading(&self, ui: &mut Ui, name: &'static str) {
        ui.label(
            RichText::new(text(name, self.l))
                .font(fonts::strong(self.size))
                .color(self.colors.fg),
        );
        ui.add_space(6.);
    }

    fn row(&self, ui: &mut Ui, name: &'static str, keys: &[&str]) {
        let c = self.colors;
        ui.label(
            RichText::new(text(name, self.l))
                .size(self.size)
                .color(c.fg),
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(4.);
            for &key in keys {
                let value = if key.is_empty() {
                    text("disabled", self.l).to_owned()
                } else {
                    display(key, cfg!(target_os = "macos"))
                };
                Frame::new()
                    .fill(c.soft)
                    .corner_radius(5.)
                    .stroke((1., c.fg.gamma_multiply(0.15)))
                    .inner_margin(Margin::symmetric(6, 3))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(value)
                                .font(fonts::code(0.92 * self.size))
                                .color(if key.is_empty() { c.muted } else { c.fg }),
                        );
                    });
            }
        });
        ui.add_space((self.size * 0.65 - 2.).max(2.));
    }

    fn group(&self, ui: &mut Ui, column: usize, editor: bool) {
        let key = |action: &str| self.binding(action);
        let title = match column {
            0 => "keyboardCanvas",
            1 => "keyboardNavigation",
            2 => "keyboardTerminal",
            3 if editor => "keyboardCodex",
            _ => return,
        };
        self.heading(ui, title);
        for &(action, label) in ACTIONS {
            let group = if action.starts_with("focus") {
                1
            } else if action.starts_with("codex") {
                3
            } else if terminal(action) {
                2
            } else {
                0
            };
            if column != group
                || action.starts_with("terminalPage")
                || action == "codexSelectAll" && key(action).is_empty()
            {
                continue;
            }
            let label = match action {
                "commandPalette" => "commandPalette",
                "toggleDetail" => "keyboardToggleDetail",
                _ => label,
            };
            self.row(ui, label, &[key(action)]);
        }
        match column {
            0 => {
                self.row(
                    ui,
                    "marqueeSelectionHint",
                    &[text("shortcutShiftDrag", self.l)],
                );
            }
            1 => {
                let (wheel, nav) = overrides(self.prefs);
                let wheel = match self.prefs["canvasWheelCaptureMode"].as_str() {
                    Some("key") => wheel.unwrap_or_default(),
                    Some("always") => text("on", self.l),
                    _ => text("off", self.l),
                };
                self.row(ui, "canvasWheelOverrideHint", &[wheel]);
                self.row(
                    ui,
                    "canvasNavigationOverrideHint",
                    &[nav.unwrap_or_default()],
                );
                self.row(ui, "shortcutMinimapNavigation", &["↑ ↓ ← →"]);
            }
            2 => {
                self.row(
                    ui,
                    "shortcutScrollPages",
                    &[key("terminalPageUp"), key("terminalPageDown")],
                );
                self.row(ui, "shortcutSearchMatches", &["Enter", "Shift+Enter"]);
            }
            3 if editor => {
                ui.label(
                    RichText::new(text("keyboardCodexDescription", self.l))
                        .size(self.size)
                        .color(self.colors.muted),
                );
            }
            _ => {}
        }
    }
}

pub(crate) fn reference(ctx: &Context, prefs: &Value, editor: bool, shade: &mut Shade) -> bool {
    let l = usize::from(prefs["locale"] == "en");
    let id = Id::new("shortcut-reference");
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        return true;
    }
    if !shade.dialog(ctx, "shortcut-reference") {
        return false;
    }
    let screen = ctx.screen_rect().size();
    let c = controls::palette(prefs);
    let pad = (screen.y * 0.025).clamp(16., 28.).round();
    let width = (screen.x - 40.).min(1200.) - 2. * pad;
    let height = (screen.y - 32. - 2. * pad).max(172.);
    let columns = if width >= 836. {
        4
    } else if width >= 396. {
        2
    } else {
        1
    };
    let sheet = Sheet {
        prefs,
        l,
        size: (screen.y * 0.015).clamp(10., 13.),
        colors: c,
    };
    let preset = match prefs["keyboardPreset"].as_str() {
        Some("macos") => "macOS",
        Some("windows") => "Windows",
        Some("linux") => "Linux",
        _ => text("keyboardCustom", l),
    };
    let mut done = false;
    let modal = Modal::new(id)
        .area(Modal::default_area(id).fade_in(false))
        .backdrop_color(Color32::TRANSPARENT)
        .frame(
            Frame::new()
                .fill(c.base.gamma_multiply(shade.opacity))
                .corner_radius(26.)
                .stroke((1., c.fg.gamma_multiply(shade.opacity * 0.12)))
                .inner_margin(pad as i8),
        )
        .show(ctx, |ui| {
            ui.multiply_opacity(shade.opacity);
            ui.set_width(width.max(1.));
            ui.set_max_height(height);
            ui.spacing_mut().item_spacing = vec2((screen.x * 0.02).clamp(14., 28.), 3.);
            ui.spacing_mut().interact_size.y = sheet.size;
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width((width - 68.).max(1.));
                    ui.label(
                        RichText::new(text("keyboardShortcuts", l))
                            .font(fonts::strong((screen.y * 0.025).clamp(18., 24.)))
                            .color(c.fg),
                    );
                    ui.label(
                        RichText::new(format!("{}: {preset}", text("keyboardPreset", l)))
                            .size(sheet.size)
                            .color(c.muted),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    let close =
                        ui.add_sized([32., 32.], Button::new("").fill(c.soft).corner_radius(9.));
                    close.widget_info(|| {
                        WidgetInfo::labeled(WidgetType::Button, true, text("close", l))
                    });
                    if ctx.memory(|m| m.focused().is_none()) {
                        close.request_focus();
                    }
                    glyph(
                        ui.painter(),
                        close.rect.center(),
                        "x",
                        18.,
                        if close.hovered() { c.fg } else { c.muted },
                    );
                    done = close.clicked();
                });
            });
            ui.add_space(10.);
            ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height(ui.available_height().max(1.))
                .show(ui, |ui| {
                    for start in (0..if editor { 4 } else { 3 }).step_by(columns) {
                        ui.columns(columns, |cols| {
                            for (index, col) in cols.iter_mut().enumerate() {
                                sheet.group(col, start + index, editor);
                            }
                        });
                        ui.add_space(9.);
                    }
                    ui.separator();
                    ui.add_space(7.);
                    sheet.heading(ui, "keyboardContexts");
                    let contexts = &[
                        ("shortcutPaletteNavigation", &["↑ ↓", "Enter"][..]),
                        (
                            "shortcutRadialNavigation",
                            &["↑ ↓ ← →", "Enter", "Space"][..],
                        ),
                        ("shortcutRenameConfirm", &["Enter", "Escape"][..]),
                        ("shortcutDismiss", &["Escape"][..]),
                    ];
                    for chunk in contexts.chunks(columns) {
                        ui.columns(columns, |cols| {
                            for (col, (label, keys)) in cols.iter_mut().zip(chunk) {
                                sheet.row(col, label, keys)
                            }
                        });
                    }
                });
        });
    done || modal.should_close()
}
