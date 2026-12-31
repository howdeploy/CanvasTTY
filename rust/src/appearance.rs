use eframe::egui::*;
use serde_json::{Value, json};

pub fn switch(ui: &mut Ui, prefs: &mut Value, key: &str) -> bool {
    themed_switch(ui, prefs, key, crate::controls::palette(prefs).accent)
}
pub fn themed_switch(ui: &mut Ui, prefs: &mut Value, key: &str, accent: Color32) -> bool {
    let mut on = prefs[key] == true;
    let response = toggle(ui, &mut on, key, accent);
    if response.changed() {
        prefs[key] = json!(on);
    }
    response.changed()
}
pub fn toggle(ui: &mut Ui, value: &mut bool, label: &str, accent: Color32) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(44., 24.), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    let on = *value;
    let thumb = crate::easing::state(
        ui.ctx(),
        response.id.with("thumb"),
        on,
        0.34,
        crate::easing::toggle,
    );
    let track = crate::easing::state(
        ui.ctx(),
        response.id.with("track"),
        on,
        0.28,
        crate::easing::ease,
    );
    let pressed = crate::easing::state(
        ui.ctx(),
        response.id.with("press"),
        response.is_pointer_button_down_on(),
        0.18,
        crate::easing::toggle,
    );
    let p = ui.painter();
    let base = ui.visuals().window_fill.lerp_to_gamma(Color32::BLACK, 0.24);
    p.rect_filled(rect, 12., base.lerp_to_gamma(accent, track));
    let center = pos2(
        rect.left() + 12. + pressed * 2. + thumb * (20. - 4. * pressed),
        rect.center().y,
    );
    p.rect_filled(
        Rect::from_center_size(center, vec2(18. + 4. * pressed, 18.)),
        9.,
        Color32::WHITE.lerp_to_gamma(crate::BASE, track),
    );
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, response.enabled(), on, label));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn surface(prefs: &Value) -> (Color32, Color32) {
    use crate::controls::rgb;
    match prefs["appSkin"].as_str() {
        Some("midnight") => (rgb(0x090c13), rgb(0x05080d)),
        Some("greenhouse") => (rgb(0x0e1511), rgb(0x090e0b)),
        Some("atelier") => (rgb(0x191816), rgb(0x141312)),
        Some("signal") => (rgb(0x0f1216), rgb(0x0b0d10)),
        _ => (
            crate::controls::canvas_color(prefs["canvasColor"].as_str().unwrap_or("sage")),
            rgb(0x292a35),
        ),
    }
}

/// The application style picker mirrors the chrome, sidebar and content of
/// each skin. CSS rem units here are independent of the canvas camera zoom.
pub(crate) fn skin_choices(
    ui: &mut Ui,
    prefs: &mut Value,
    labels: &[&str],
    choices: &[&str],
) -> bool {
    let colors = crate::controls::palette(prefs);
    let viewport = ui.ctx().screen_rect().width() * ui.ctx().zoom_factor();
    let cols = if viewport <= 480. || ui.available_width() < 235. {
        1
    } else if viewport <= 768. || ui.available_width() < 460. {
        2
    } else {
        4
    };
    let gap = 10.;
    let pitch = (ui.available_width() + gap) / cols as f32;
    let mut selection = None;
    for (row, items) in choices.chunks(cols).enumerate() {
        if row > 0 {
            ui.add_space((gap - ui.spacing().item_spacing.y).max(0.));
        }
        let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), 119.), Sense::hover());
        for (i, &name) in items.iter().enumerate() {
            let title = labels[row * cols + i];
            let selected = prefs["appSkin"] == name;
            let card = Rect::from_min_size(
                strip.min + vec2(pitch * i as f32, 0.),
                vec2(pitch - gap, strip.height()),
            );
            let response = ui
                .interact(card, ui.id().with(("app-skin", name)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            response.widget_info(|| {
                WidgetInfo::selected(WidgetType::RadioButton, true, selected, title)
            });
            if response.clicked() && !selected {
                selection = Some(name);
            }
            if !ui.is_rect_visible(card) {
                continue;
            }
            let hover = crate::easing::hover(&response, 0.15);
            let pen = ui.painter().with_clip_rect(ui.clip_rect().intersect(card));
            pen.rect_filled(
                card,
                7.,
                colors.soft.lerp_to_gamma(colors.secondary, 0.22 * hover),
            );
            if selected || response.has_focus() {
                pen.rect_stroke(card, 7., (2., colors.accent), StrokeKind::Inside);
            }
            let demo = Rect::from_min_max(
                card.min + vec2(11., 11.),
                card.right_top() + vec2(-11., 87.),
            );
            let v = json!({"appSkin":name});
            let skin = crate::controls::palette(&v);
            let (base, bar, rail) = if name == "classic" {
                (
                    crate::controls::rgb(0x121418),
                    crate::controls::rgb(0x1d212a),
                    crate::controls::rgb(0x161a22),
                )
            } else {
                let (bg, title) = surface(&v);
                (bg, title, skin.rail)
            };
            pen.rect_filled(demo, 6., base);
            let top = demo.with_max_y(demo.top() + 19.);
            pen.rect_filled(
                top,
                CornerRadius {
                    nw: 6,
                    ne: 6,
                    ..Default::default()
                },
                bar,
            );
            pen.circle_filled(
                top.left_center() + vec2(10., 0.),
                2.4,
                Color32::from_white_alpha(130),
            );
            let side = demo
                .with_min_y(top.bottom())
                .with_max_x(demo.left() + demo.width() * 0.25);
            pen.rect_filled(
                side,
                CornerRadius {
                    sw: 6,
                    ..Default::default()
                },
                rail,
            );
            pen.vline(
                side.right(),
                side.y_range(),
                (1., Color32::from_white_alpha(20)),
            );
            let content = demo
                .with_min_x(side.right())
                .with_min_y(top.bottom())
                .shrink(6.);
            for (line, ratio, color) in [
                (0., 0.40, skin.accent),
                (1., 0.70, Color32::from_white_alpha(56)),
            ] {
                pen.rect_filled(
                    Rect::from_min_size(
                        content.min + vec2(0., line * 9.),
                        vec2(ratio * content.width(), 4.),
                    ),
                    2.,
                    color,
                );
            }
            pen.rect_stroke(
                demo,
                6.,
                (1., skin.muted.gamma_multiply(0.36)),
                StrokeKind::Inside,
            );
            pen.text(
                card.left_bottom() + vec2(11., -18.),
                Align2::LEFT_CENTER,
                title,
                crate::fonts::fit(ui.ctx(), title, 12.6, card.width() - 20.),
                if selected {
                    colors.fg
                } else {
                    colors.muted.lerp_to_gamma(colors.fg, hover)
                },
            );
        }
    }
    if let Some(name) = selection {
        prefs["appSkin"] = json!(name);
        return true;
    }
    false
}
pub fn canvas(p: &Painter, view: Rect, prefs: &Value) {
    p.rect_filled(view, 0., surface(prefs).0);
    let pat = prefs["pattern"].as_str().unwrap_or("dots");
    if pat == "none" {
        return;
    }
    let [r, g, b, a] = match prefs["canvasColor"].as_str() {
        Some("night") => [216, 224, 237, 26],
        Some("slate") => [220, 228, 241, 28],
        Some("lilac") => [255, 248, 255, 41],
        Some("sand") => [255, 250, 238, 46],
        Some("mist") => [244, 251, 252, 46],
        Some("rose") => [255, 245, 249, 43],
        _ => [250, 248, 235, 41],
    };
    let col = Color32::from_rgba_unmultiplied(r, g, b, a);
    let line = Stroke::new(1_f32, col);
    let view_p = p.with_clip_rect(view.intersect(p.clip_rect()));
    let p = &view_p;
    match pat {
        "diagonal" => {
            let pitch = 48. * std::f32::consts::SQRT_2;
            let mut x = 23.5 * std::f32::consts::SQRT_2;
            while x < view.width() + view.height() {
                p.line_segment([view.min + vec2(x, 0.), view.min + vec2(0., x)], line);
                x += pitch;
            }
        }
        "waves" => {
            for y in 0..=(view.height() / 48.) as usize {
                for x in 0..=(view.width() / 96.) as usize {
                    let left = view.min + vec2(96. * x as f32, 24. + 48. * y as f32);
                    for i in 0..=1 {
                        let start = left + vec2(i as f32 * 48., 0.);
                        let h = if i == 0 { -15. } else { 15. };
                        p.add(eframe::egui::epaint::CubicBezierShape::from_points_stroke(
                            [
                                start,
                                start + vec2(12., h),
                                start + vec2(36., h),
                                start + vec2(48., 0.),
                            ],
                            false,
                            Color32::TRANSPARENT,
                            Stroke::new(1.5_f32, col),
                        ));
                    }
                }
            }
        }
        "grid" => {
            for x in 0..=(view.width() / 40.) as usize {
                p.vline(view.left() + x as f32 * 40., view.y_range(), line);
            }
            for y in 0..=(view.height() / 40.) as usize {
                p.hline(view.x_range(), view.top() + y as f32 * 40., line);
            }
        }
        _ => {
            let rings = pat == "rings";
            let space = if rings { 40. } else { 20. };
            let key = Id::new(("canvas pattern", rings));
            let tex = p
                .ctx()
                .data(|d| d.get_temp::<TextureHandle>(key))
                .unwrap_or_else(|| {
                    let size = (space * 2.) as usize;
                    let mut bitmap = ColorImage::filled([size, size], Color32::TRANSPARENT);
                    for y in 0..size {
                        for x in 0..size {
                            let d = (vec2(x as f32 + 0.5, y as f32 + 0.5) * 0.5
                                - Vec2::splat(space * 0.5))
                            .length();
                            let coverage = if rings {
                                (1. - (d - 7.75).abs()) * 2.
                            } else {
                                (1.45 - d) * 2.
                            };
                            bitmap[(x, y)] =
                                Color32::from_white_alpha((255. * coverage.clamp(0., 1.)) as u8);
                        }
                    }
                    let tex =
                        p.ctx()
                            .load_texture("pattern", bitmap, TextureOptions::LINEAR_REPEAT);
                    p.ctx().data_mut(|d| d.insert_temp(key, tex.clone()));
                    tex
                });
            p.image(
                tex.id(),
                view,
                Rect::from_min_size(Pos2::ZERO, view.size() / space),
                col,
            );
        }
    }
}
pub fn suspend(
    p: &mut Value,
    backgrounds: bool,
    plain: bool,
) -> Vec<(&'static str, Option<Value>)> {
    if !backgrounds && !plain {
        return vec![];
    }
    let Some(map) = p.as_object_mut() else {
        return vec![];
    };
    let mut backup = Vec::with_capacity(11);
    let mut put = |key: &'static str, v| backup.push((key, map.insert(key.into(), v)));
    if plain {
        put("appSkin", json!("classic"));
        put("terminalBorderSkin", json!("classic"));
        put("terminalSkinAnimationEnabled", json!(false));
        put("homeClockFont", json!("mono"));
        put("windowTransparency", json!({}));
        put("canvasColor", json!("sage"));
    }
    put("pattern", json!(if backgrounds { "none" } else { "dots" }));
    put("canvasBackground", json!("none"));
    put("terminalBackground", json!("none"));
    put("homeClockWallpaper", Value::Null);
    put("terminalBackgroundOverrides", json!({}));
    backup
}
pub fn restore(p: &mut Value, backup: Vec<(&'static str, Option<Value>)>) {
    let Some(map) = p.as_object_mut() else { return };
    for (key, old) in backup {
        if let Some(v) = old {
            map.insert(key.into(), v);
        } else {
            map.remove(key);
        }
    }
}
#[cfg(test)]
#[test]
fn presentation_overrides_do_not_modify_user_preferences() {
    let prefs = json!({"appSkin":"midnight","pattern":"waves","canvasBackground":"matrix","windowTransparency":{"all":45}});
    for (hidden, plain) in [(true, false), (false, true), (true, true), (false, false)] {
        let mut current = prefs.clone();
        let old = suspend(&mut current, hidden, plain);
        assert_eq!(
            current["appSkin"],
            if plain { "classic" } else { "midnight" }
        );
        assert_eq!(
            current["pattern"],
            if hidden {
                "none"
            } else if plain {
                "dots"
            } else {
                "waves"
            }
        );
        restore(&mut current, old);
        assert_eq!(current, prefs);
    }
}
#[cfg(test)]
#[test]
fn app_skin_overrides_canvas_only_for_nonclassic() {
    let mut prefs = crate::settings::defaults();
    prefs["canvasColor"] = json!("sand");
    for (k, v) in [
        ("midnight", 0x090c13),
        ("greenhouse", 0x0e1511),
        ("signal", 0x0f1216),
        ("atelier", 0x191816),
        ("classic", 0xb9ad96),
    ] {
        prefs["appSkin"] = json!(k);
        assert_eq!(surface(&prefs).0, crate::controls::rgb(v))
    }
}
fn accent(name: &str) -> Value {
    let [clock, launcher, browser, settings, media] = match name {
        "warm" => ["#f1d4a8", "#d99872", "#a9cad6", "#d99aa6", "#e7b77d"],
        "cool" => ["#c4dce2", "#8ab7c5", "#a9b9e3", "#c3a9d9", "#9fcac1"],
        "mono" => ["#d8dce1", "#89919e", "#aab2be", "#c3c7ce", "#afb5bd"],
        _ => return crate::settings::defaults()["homeAccentColors"].take(),
    };
    json!({"clock":clock,"launcher":launcher,"browser":browser,"settings":settings,"media":media})
}

// CanvasTTY keeps custom swatches even when a named preset is selected.
// Apply the preset only when drawing, including the clock preview and Duo.
pub(crate) fn accents_for<'a>(prefs: &'a Value, name: &str) -> &'a Value {
    static THEMES: std::sync::LazyLock<[Value; 4]> =
        std::sync::LazyLock::new(|| ["classic", "warm", "cool", "mono"].map(accent));
    match name {
        "custom" => &prefs["homeAccentColors"],
        "warm" => &THEMES[1],
        "cool" => &THEMES[2],
        "mono" => &THEMES[3],
        _ => &THEMES[0],
    }
}

pub(crate) fn home_accents(prefs: &Value) -> &Value {
    accents_for(
        prefs,
        prefs["homeAccentPreset"].as_str().unwrap_or_default(),
    )
}

pub(crate) fn home_ink(prefs: &Value, tile: &str, fill: Color32) -> Color32 {
    use crate::controls::rgb;
    match prefs["homeAccentPreset"].as_str() {
        Some("custom") => crate::home::readable(fill),
        Some("warm") => rgb(match tile {
            "browser" => 0x29343b,
            "settings" => 0x3d2c34,
            _ => 0x3d3028,
        }),
        Some("cool") => rgb(match tile {
            "browser" => 0x293044,
            "settings" => 0x342c3d,
            "media" => 0x263936,
            _ => 0x27363d,
        }),
        Some("mono") => rgb(0x2f333a),
        _ => rgb(0x30313d),
    }
}
pub fn theme(ctx: &Context, prefs: &Value) {
    let colors = crate::controls::palette(prefs);
    let mut v = Visuals::dark();
    // The reference rasterizes the declared font weights on both dark and light
    // backgrounds. The egui dark default doubles the coverage of thin stems.
    v.text_alpha_from_coverage = epaint::AlphaFromCoverage::Linear;
    v.window_fill = colors.base;
    v.panel_fill = colors.base;
    v.widgets.inactive.weak_bg_fill = colors.soft;
    v.widgets.inactive.bg_fill = colors.soft;
    v.widgets.inactive.bg_stroke = Stroke::new(1_f32, colors.fg.gamma_multiply(0.13));
    v.widgets.hovered.bg_fill = colors.soft.lerp_to_gamma(colors.accent, 0.12);
    v.widgets.hovered.weak_bg_fill = v.widgets.hovered.bg_fill;
    v.widgets.active.bg_fill = colors.soft.lerp_to_gamma(colors.accent, 0.25);
    v.widgets.active.weak_bg_fill = v.widgets.active.bg_fill;
    v.widgets.open.bg_fill = colors.soft;
    v.widgets.open.weak_bg_fill = colors.soft;
    for widget in [
        &mut v.widgets.active,
        &mut v.widgets.hovered,
        &mut v.widgets.open,
    ] {
        widget.bg_stroke = Stroke::new(1_f32, colors.accent);
    }
    for widget in [
        &mut v.widgets.inactive,
        &mut v.widgets.active,
        &mut v.widgets.hovered,
        &mut v.widgets.open,
        &mut v.widgets.noninteractive,
    ] {
        widget.corner_radius = CornerRadius::same(8);
        widget.fg_stroke.color = colors.fg;
        widget.expansion = 0.;
    }
    v.menu_corner_radius = CornerRadius::same(12);
    v.extreme_bg_color = colors.soft;
    v.faint_bg_color = colors.soft;
    v.text_edit_bg_color = Some(colors.soft.lerp_to_gamma(colors.fg, 0.018));
    v.weak_text_color = Some(colors.muted.lerp_to_gamma(colors.fg, 0.12));
    v.hyperlink_color = colors.accent;
    v.selection.stroke = Stroke::new(1_f32, colors.accent);
    v.selection.bg_fill = colors.accent.gamma_multiply(0.32);
    v.slider_trailing_fill = true;
    v.window_corner_radius = CornerRadius::same(17);
    ctx.set_theme(ThemePreference::Dark);
    ctx.set_visuals(v)
}
