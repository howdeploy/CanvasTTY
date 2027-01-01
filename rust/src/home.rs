use crate::{skin::glyph, *};
use chrono::Local;
use serde_json::Value;

#[path = "home_grid.rs"]
mod grid;
mod minimap;
pub(crate) use grid::Draft;
pub const HOME: u64 = u64::MAX;
pub(crate) fn tile_shadow(prefs: &Value, zoom: f32) -> epaint::Shadow {
    let (dy, blur, color) = if prefs["palette"] == "night" {
        (15., 34., Color32::from_black_alpha(77))
    } else {
        (10., 24., Color32::from_rgba_unmultiplied(25, 25, 35, 46))
    };
    epaint::Shadow {
        offset: [0, (dy * zoom).round() as i8],
        blur: (blur * zoom).round() as u8,
        spread: 0,
        color: controls::background(prefs, "widget", color),
    }
}

#[test]
fn tile_shadow_follows_zoom_palette_and_transparency() {
    let mut p = settings::defaults();
    assert_eq!(tile_shadow(&p, 0.5).blur, 12);
    p["palette"] = json!("night");
    assert_eq!(tile_shadow(&p, 2.).offset, [0, 30]);
    p["windowTransparency"] = json!({"widget": 100});
    assert_eq!(tile_shadow(&p, 1.).color.a(), 0);
}

pub(crate) fn tile(widget: &Value) -> Rect {
    let val = |k: &str| widget[k].as_i64().unwrap_or(1).clamp(-64, 64) as f32;
    Rect::from_min_size(
        pos2(100. * val("column"), 90. * val("row")),
        vec2(
            (100. * val("columnSpan") - 18.).max(20.),
            (90. * val("rowSpan") - 18.).max(20.),
        ),
    )
}
pub fn local_scroll(widget: &Value, point: Pos2, prefs: &Value) -> bool {
    let r = tile(widget);
    r.contains(point)
        && (widget["widgetId"] == "core.sessions"
            || widget["widgetId"] == "core.limits"
            || widget["widgetId"] == "core.clock"
                && point.x >= r.center().x
                && clock::has_panel(prefs))
}
pub fn bounds(prefs: &Value) -> Rect {
    prefs["homeLayout"]
        .as_array()
        .and_then(|a| a.iter().map(tile).reduce(Rect::union))
        .unwrap_or(Rect::from_min_size(Pos2::ZERO, vec2(1182., 702.)))
}
pub(crate) fn color(v: &Value, fallback: Color32) -> Color32 {
    v.as_str()
        .and_then(|s| Color32::from_hex(s).ok())
        .unwrap_or(fallback)
}

const INK: Color32 = Color32::from_rgb(48, 49, 61);
pub(crate) fn readable(color: Color32) -> Color32 {
    fn luminance(c: Color32) -> f32 {
        let linear = |value: u8| {
            let v = value as f32 / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        linear(c.r()) * 0.2126 + linear(c.g()) * 0.7152 + linear(c.b()) * 0.0722
    }
    if (luminance(color) + 0.05).powi(2) >= (luminance(INK) + 0.05) * 1.05 {
        INK
    } else {
        WHITE
    }
}
fn bright(c: Color32, k: f32) -> Color32 {
    let channel = |v: u8| ((v as f32 * k).round() as u8).min(c.a());
    Color32::from_rgba_premultiplied(channel(c.r()), channel(c.g()), channel(c.b()), c.a())
}
fn launcher_fill(preset: &str, color: Color32) -> Color32 {
    match preset {
        "custom" => color.lerp_to_gamma(WHITE, 0.38),
        "warm" => controls::rgb(0xf0c9b0),
        "cool" => controls::rgb(0xc2dce3),
        "mono" => controls::rgb(0xcbd0d6),
        _ => controls::rgb(0xd8e1c5),
    }
}
const WHITE: Color32 = Color32::WHITE;
pub(crate) fn pixel(prefs: &Value) -> f32 {
    (prefs["uiScale"].as_f64().unwrap_or(1.).clamp(0.85, 1.25) as f32).recip()
}
pub fn place(view: Rect, size: Vec2, placement: &Value) -> Rect {
    let s = placement.as_str().unwrap_or("top-right");
    let x = if s.ends_with("right") {
        view.right() - 18. - size.x
    } else {
        view.left() + 18.
    };
    let y = if s.starts_with("top") {
        view.top() + 18.
    } else {
        view.bottom() - 18. - size.y
    };
    Rect::from_min_size(pos2(x, y), size)
}
pub(crate) struct Panels {
    pub map: Rect,
    pub dock: Rect,
    pub hints: Rect,
    pub attention: Rect,
    pub history: Rect,
}
impl Panels {
    pub fn visible(&self) -> impl Iterator<Item = Rect> {
        [
            self.history,
            self.attention,
            self.map,
            self.dock,
            self.hints,
        ]
        .into_iter()
        .filter(Rect::is_positive)
    }
}
impl Canvas {
    pub(crate) fn panels(&self, view: Rect) -> Panels {
        overlay_rects(
            view,
            &self.w.prefs,
            self.hints,
            self.alerts.len(),
            self.history.open,
        )
    }
}

pub(crate) fn overlay_rects(
    view: Rect,
    prefs: &Value,
    expanded: bool,
    alerts: usize,
    history_open: bool,
) -> Panels {
    let px = pixel(prefs);
    let view = view.shrink(18. * (px - 1.));
    let available = (view.size() - Vec2::splat(36.)).max(Vec2::splat(1.));
    let gap = 10. * px;
    let mut map = vec2(190., 122.) * px;
    let dock = vec2(152., 44.) * px;
    let mut hints = shortcuts::hint_size(prefs, expanded);
    let mut attention = if alerts > 0 && prefs["attentionQueueVisible"] == true {
        vec2(320_f32.min(available.x), 69. + 30. * alerts.min(5) as f32)
    } else {
        Vec2::ZERO
    };
    let mut history = if prefs["agentChatHistoryVisible"] == true {
        vec2(
            360.,
            if history_open {
                (view.height() - 100.).clamp(160., 478.)
            } else {
                42.
            },
        )
    } else {
        Vec2::ZERO
    };
    let history_at = &prefs["agentChatHistoryPlacement"];
    let alerts_at = &prefs["attentionQueuePlacement"];
    let map_at = &prefs["minimapPlacement"];
    let dock_at = &prefs["canvasControlsPlacement"];
    let hints_at = &prefs["shortcutHintsPlacement"];
    let mut used = [0.; 4];
    let slot = |p: &Value| {
        let value = p.as_str().unwrap_or("top-right");
        usize::from(value.starts_with("bottom")) * 2 + usize::from(value.ends_with("right"))
    };
    // Leave room for the buttons and scroll the longer lists inside their panels.
    let side = |p: &Value| slot(p) % 2;
    let mut excess = [0_f32; 2];
    let mut widths = [0_f32; 2];
    for (p, size) in [
        (history_at, history),
        (alerts_at, attention),
        (map_at, map),
        (dock_at, dock),
        (hints_at, hints),
    ] {
        if size.y > 0. {
            excess[side(p)] += size.y + gap;
            widths[side(p)] = widths[side(p)].max(size.x);
        }
    }
    for height in &mut excess {
        *height = (*height - available.y - gap).max(0.);
    }
    for (p, size, min) in [
        (history_at, &mut history, 160.),
        (hints_at, &mut hints, 106.),
        (alerts_at, &mut attention, 70.),
    ] {
        let take = (size.y - min).max(0.).min(excess[side(p)]);
        size.y -= take;
        excess[side(p)] -= take;
    }
    let take = (history.y - 104.).max(0.).min(excess[side(history_at)]);
    history.y -= take;
    excess[side(history_at)] -= take;
    let left = excess[side(map_at)];
    if left > 0. {
        map *= (1. - left / map.y).max(0.5);
    }
    let opposite = widths[1 - side(history_at)];
    history.x = history.x.min((available.x - opposite - gap).max(160.));
    let mut insert = |corner: &Value, size: Vec2| {
        if size.y <= 0. {
            return Rect::NOTHING;
        }
        let k = slot(corner);
        let offset = used[k];
        used[k] += size.y + gap;
        place(view, size.min(available), corner)
            .translate(vec2(0., if k >= 2 { -offset } else { offset }))
    };
    Panels {
        history: insert(history_at, history),
        attention: insert(alerts_at, attention),
        map: insert(map_at, map),
        dock: insert(dock_at, dock),
        hints: insert(hints_at, hints),
    }
}
#[test]
fn chat_history_never_covers_controls_in_the_selected_corner() {
    let view = Rect::from_min_size(Pos2::ZERO, vec2(1366., 776.));
    let mut prefs = crate::settings::defaults();
    prefs["agentChatHistoryVisible"] = json!(true);
    prefs["showShortcutHints"] = json!(true);
    for k in [
        "minimapPlacement",
        "canvasControlsPlacement",
        "shortcutHintsPlacement",
    ] {
        prefs["agentChatHistoryPlacement"] = prefs[k].clone();
        for open in [true, false] {
            let panels = overlay_rects(view, &prefs, true, 0, open);
            for r in [panels.map, panels.dock, panels.hints] {
                assert!(!panels.history.intersects(r));
                assert!(view.contains_rect(r));
            }
        }
    }
}

#[test]
fn all_corner_placements_fit_expanded_panels_at_the_original_minimum_size() {
    let mut prefs = crate::settings::defaults();
    for key in [
        "agentChatHistoryVisible",
        "attentionQueueVisible",
        "showShortcutHints",
    ] {
        prefs[key] = json!(true);
    }
    let corners = ["top-left", "top-right", "bottom-left", "bottom-right"];
    for scale in [0.85, 1., 1.25] {
        prefs["uiScale"] = json!(scale);
        let view = Rect::from_min_size(Pos2::ZERO, vec2(920., 576.) / scale);
        for n in 0..4usize.pow(5) {
            let mut index = n;
            for placement in [
                "minimapPlacement",
                "shortcutHintsPlacement",
                "attentionQueuePlacement",
                "agentChatHistoryPlacement",
                "canvasControlsPlacement",
            ] {
                prefs[placement] = json!(corners[index % 4]);
                index /= 4;
            }
            let panels = overlay_rects(view, &prefs, true, 5, true);
            let visible: Vec<_> = panels.visible().collect();
            assert_eq!(visible.len(), 5);
            for (i, r) in visible.iter().enumerate() {
                assert!(
                    view.contains_rect(*r)
                        && visible[..i].iter().all(|other| !r.intersects(*other)),
                    "{scale} sample {n}: {visible:?}"
                );
            }
        }
    }
}

fn session_colors(status: &str, by_status: bool, colors: controls::Palette) -> (Color32, Color32) {
    if !by_status {
        return (colors.soft, colors.fg);
    }
    let dark = Color32::from_rgb(41, 42, 53);
    match status {
        "working" => (Color32::from_rgb(184, 207, 153), dark),
        "needs_approval" => (Color32::from_rgb(239, 208, 132), dark),
        _ => (Color32::from_rgb(98, 100, 113), WHITE),
    }
}
pub(crate) fn launcher_strip(
    ui: &mut Ui,
    skin: &mut Skin,
    prefs: &Value,
    r: Rect,
    z: f32,
    items: Vec<(usize, &str, &str)>,
) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    let colors = controls::palette(prefs);
    let accents = appearance::home_accents(prefs);
    let tile_color = color(&accents["launcher"], Color32::LIGHT_GRAY);
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
    let id = Id::new(("home", "core.launcher"));
    let bg = |c| controls::background(prefs, "widget", c);
    let mut launch = None;
    let inner = r.shrink(8.06 * z);
    let width = (inner.width() + 8.06 * z) / items.len() as f32;
    for (i, (kind, shape, label)) in items.into_iter().enumerate() {
        let button = Rect::from_min_size(
            inner.min + vec2(i as f32 * width, 0.),
            vec2(width - 8.06 * z, inner.height()),
        );
        let res = ui
            .interact(button, id.with(i), Sense::click())
            .on_hover_text(label);
        let res = res.on_hover_cursor(CursorIcon::PointingHand);
        let hover = easing::state(
            ui.ctx(),
            res.id.with("hover"),
            res.hovered(),
            0.15,
            easing::ease,
        );
        let fill = match kind {
            0 => colors.base.lerp_to_gamma(colors.soft, hover),
            FILES => controls::rgb(0xedc56a),
            41 => color(&accents["browser"], Color32::GRAY),
            _ => launcher_fill(
                prefs["homeAccentPreset"].as_str().unwrap_or_default(),
                tile_color,
            ),
        };
        let k = 1. + 0.05 * hover;
        p.rect_filled(button, (12. * z) as u8, bg(bright(fill, k)));
        let fg = bright(
            match kind {
                0 => WHITE,
                FILES => controls::rgb(0x382d1a),
                41 => appearance::home_ink(prefs, "browser", fill),
                _ => appearance::home_ink(prefs, "launcher", fill),
            },
            k,
        );
        let label_height = (11. * z)
            .max(10. / ui.ctx().zoom_factor())
            .min(button.height() * 0.25);
        let size = (if shape == "agent" { 46. } else { 42. } * z)
            .min(button.width() * 0.69)
            .min((button.height() - label_height) * 0.62);
        let center = button.center() - vec2(0., (label_height + 6. * z) * 0.5);
        let caption = p.layout_job(eframe::egui::text::LayoutJob {
            wrap: eframe::egui::text::TextWrapping {
                max_width: (button.width() - 4. * z).max(1.),
                max_rows: 1,
                break_anywhere: true,
                ..Default::default()
            },
            ..eframe::egui::text::LayoutJob::simple_singleline(
                label.into(),
                fonts::home(prefs, label_height),
                fg,
            )
        });
        let caption_at = button.center() + vec2(0., (31.5 * z).min(button.height() * 0.36))
            - caption.size() * 0.5;
        p.with_clip_rect(p.clip_rect().intersect(button))
            .galley(caption_at, caption, fg);
        res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
        match kind {
            _ if shape == "agent" => skin.provider(&p, kind, center, size),
            _ => glyph(&p, center, shape, size, fg),
        }
        if res.clicked() {
            launch = Some(kind)
        }
    }
    launch
}
impl Canvas {
    pub fn home(&mut self, ui: &mut Ui, offset: Pos2, z: f32, frame: &eframe::Frame) {
        let prefs = &self.w.prefs;
        let l = usize::from(prefs["locale"] == "en");
        let accents = appearance::home_accents(prefs);
        let colors = controls::palette(prefs);
        let bg = |c| controls::background(prefs, "widget", c);
        let Some(layout) = prefs["homeLayout"].as_array() else {
            return;
        };
        let mut launch = None;
        let mut clock_action = None;
        let mut clear_media = false;
        for item in layout {
            let b = tile(item);
            let r = Rect::from_min_size(offset + b.min.to_vec2() * z, b.size() * z);
            if !r.intersects(ui.clip_rect()) {
                continue;
            }
            let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
            let name = item["widgetId"].as_str().unwrap_or_default();
            let radius = match name {
                "core.launcher" => 16.,
                "core.settings" => 12.,
                _ => 20.,
            };
            let corner = (radius * z).round() as u8;
            let id = Id::new(("home", name));
            let tile_color = match name {
                "core.clock" => color(&accents["clock"], WHITE),
                "core.media" => color(&accents["media"], INK),
                "core.settings" => color(&accents["settings"], Color32::GRAY),
                "core.launcher" => color(&accents["launcher"], Color32::LIGHT_GRAY),
                _ => colors.base,
            };
            ui.painter().add(tile_shadow(prefs, z).as_shape(r, corner));
            p.rect_filled(r, corner, bg(tile_color));
            if name != "core.launcher" {
                p.rect_stroke(
                    r,
                    corner,
                    (z, bg(Color32::from_rgba_unmultiplied(31, 32, 42, 36))),
                    StrokeKind::Inside,
                );
            }
            let inside = r.shrink(13. * z);
            match name {
                "core.clock" => {
                    let mut ink = appearance::home_ink(prefs, "clock", tile_color);
                    if !self.panel.suspend
                        && !self.panel.plain
                        && let Some(art) = &mut self.art[2]
                    {
                        art.draw(
                            &p,
                            r,
                            crate::skin::motion_paused(ui),
                            prefs["homeClockBackgroundBrightness"]
                                .as_f64()
                                .unwrap_or(100.) as f32
                                / 100.,
                            Some((
                                frame,
                                &mut self.filter,
                                prefs["homeClockBackgroundContrast"]
                                    .as_f64()
                                    .unwrap_or(100.) as f32
                                    / 100.,
                            )),
                        );
                        p.rect_filled(
                            r,
                            corner,
                            Color32::from_black_alpha(
                                (art.recipe["dim"].as_f64().unwrap_or(0.35) * 255.) as u8,
                            ),
                        );
                        ink = WHITE;
                    }
                    clock_action = clock::Tile {
                        bounds: r,
                        zoom: z,
                        color: ink,
                        workspace: &self.w,
                        started: self.started,
                    }
                    .draw(ui);
                }
                "core.media" => {
                    let fg = appearance::home_ink(prefs, "media", tile_color);
                    if let Some(art) = &mut self.art[1] {
                        art.draw(&p, r, crate::skin::motion_paused(ui), 1., None)
                    } else if let Some(t) = &mut self.avatar {
                        t.custom(
                            &p,
                            r,
                            &json!({"fit":prefs["mediaFit"]}),
                            crate::skin::motion_paused(ui),
                            1.,
                            None,
                        );
                    } else {
                        glyph(&p, r.center() - vec2(0., 16. * z), "media", 45. * z, fg);
                        p.text(
                            r.center() + vec2(0., 28. * z),
                            Align2::CENTER_CENTER,
                            ["Добавить аватар", "Add avatar"][l],
                            fonts::home(prefs, 16. * z),
                            fg,
                        );
                    }
                    let media = ui
                        .interact(r, id, Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(
                            [
                                "Аватарка: GIF, WebP, PNG или JPEG",
                                "Avatar: GIF, WebP, PNG or JPEG",
                            ][l],
                        );
                    if media.clicked() {
                        self.panel.workshop = Some(1)
                    }
                    let amount = easing::state(
                        ui.ctx(),
                        id.with("media-hover"),
                        ui.rect_contains_pointer(r) || media.has_focus(),
                        0.15,
                        easing::ease,
                    );
                    if amount > 0. {
                        let mut overlay = p.clone();
                        overlay.multiply_opacity(amount);
                        let caption = Rect::from_center_size(
                            r.center_bottom() - vec2(0., 29. - 4. * (1. - amount)) * z,
                            vec2((r.width() - 24. * z).max(1.), 34. * z),
                        );
                        overlay.rect(
                            caption,
                            9. * z,
                            Color32::from_rgba_unmultiplied(21, 32, 42, 204),
                            (1., Color32::from_white_alpha(56)),
                            StrokeKind::Inside,
                        );
                        let label = ["Сменить · GIF / фото", "Change · GIF / photo"][l];
                        let galley = overlay.layout_no_wrap(
                            label.into(),
                            fonts::home(prefs, 12. * z),
                            WHITE,
                        );
                        let at = caption.center()
                            - vec2((galley.size().x - 23. * z) * 0.5, galley.size().y * 0.5);
                        glyph(
                            &overlay,
                            pos2(at.x - 15. * z, caption.center().y),
                            "media",
                            16. * z,
                            WHITE,
                        );
                        overlay.galley(at, galley, WHITE);
                        if self.art[1].is_some() || self.avatar.is_some() {
                            let btn = Rect::from_center_size(
                                r.right_top() + vec2(-32., 32. - 4. * (1. - amount)) * z,
                                Vec2::splat(40. * z),
                            );
                            let clear = ui
                                .interact(btn, id.with("clear"), Sense::click())
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(settings::text("removeMedia", l));
                            let hover = easing::state(
                                ui.ctx(),
                                id.with("clear-hover"),
                                clear.hovered(),
                                0.15,
                                easing::ease,
                            );
                            overlay.rect_filled(
                                btn,
                                11. * z,
                                Color32::from_rgba_unmultiplied(35, 36, 47, 219)
                                    .lerp_to_gamma(controls::rgb(0xd65959), hover),
                            );
                            glyph(&overlay, btn.center(), "trash-2", 18. * z, WHITE);
                            clear_media = clear.clicked();
                        }
                    }
                }
                "core.settings" => {
                    let resp = ui
                        .interact(r, id, Sense::click())
                        .on_hover_text(settings::text("settings", l))
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let hover = easing::state(
                        ui.ctx(),
                        id.with("hover"),
                        resp.hovered(),
                        0.15,
                        easing::ease,
                    );
                    if hover > 0. {
                        p.rect_filled(r, corner, bg(bright(tile_color, 1. + hover * 0.04)));
                    }
                    glyph(
                        &p,
                        r.center(),
                        "gear",
                        48. * z,
                        appearance::home_ink(prefs, "settings", tile_color),
                    );
                    if resp.clicked() {
                        self.panel.open = true
                    }
                }
                "core.launcher" => {
                    let mut items = vec![(0, "terminal", ["Терминал", "Terminal"][l])];
                    if let Some(agents) = prefs["homeLauncherProviders"].as_array() {
                        for agent in agents {
                            if let Some(i) = APPS.iter().position(|a| {
                                a.eq_ignore_ascii_case(agent.as_str().unwrap_or_default())
                            }) && agents::KINDS.contains(&i)
                                && agents::routes(prefs, &self.panel.detected, &self.w.targets, i).0
                            {
                                items.push((i, "agent", launcher::label(i, l)))
                            }
                        }
                    }
                    items.extend([
                        (40, "grid", "OpenShell"),
                        (41, "globe", ["Браузер", "Browser"][l]),
                        (FILES, "folder", ["Файлы", "Files"][l]),
                    ]);
                    launch = launcher_strip(ui, &mut self.skin, prefs, r, z, items);
                }
                "core.sessions" => {
                    if !self
                        .w
                        .cards
                        .iter()
                        .any(|c| !matches!(c.kind, NOTE | FILES | BROWSER))
                    {
                        p.rect_filled(inside, (12. * z) as u8, bg(colors.soft));
                        p.text(
                            inside.center(),
                            Align2::CENTER_CENTER,
                            crate::settings::text("noActiveSessions", l),
                            FontId::proportional(14. * z),
                            colors.muted,
                        );
                    }
                    let mut list = ui.new_child(
                        UiBuilder::new()
                            .id_salt(id)
                            .max_rect(inside)
                            .layout(Layout::top_down(Align::Min)),
                    );
                    list.set_clip_rect(inside.intersect(ui.clip_rect()));
                    list.spacing_mut().item_spacing.y = 9. * z;
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(&mut list, |ui| {
                            for c in self
                                .w
                                .cards
                                .iter()
                                .rev()
                                .filter(|c| !matches!(c.kind, NOTE | FILES | BROWSER))
                            {
                                let (row, resp) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 68. * z),
                                    Sense::click(),
                                );
                                if !ui.is_rect_visible(row) {
                                    continue;
                                }
                                let p = ui.painter().with_clip_rect(row.intersect(ui.clip_rect()));
                                let status = card_summary::state(c);
                                let (key, icon) = card_summary::status(status, c.kind);
                                let (mut fill, fg) = session_colors(
                                    status,
                                    prefs["sessionRowColorMode"] == "status",
                                    colors,
                                );
                                fill = fill.lerp_to_gamma(WHITE, 0.10 * easing::hover(&resp, 0.15));
                                p.rect_filled(row, (12. * z) as u8, bg(fill));
                                let at = row.left_center() + vec2(37. * z, 0.);
                                if c.kind == 0 {
                                    glyph(&p, at, "terminal", 27. * z, fg)
                                } else {
                                    self.skin.provider(&p, c.kind, at, 36. * z)
                                }
                                if icon == "loader-circle" {
                                    skin::spinner(
                                        &p,
                                        row.right_center() - vec2(28. * z, 0.),
                                        24. * z,
                                        fg,
                                        1.7,
                                    )
                                } else if !icon.is_empty() {
                                    glyph(
                                        &p,
                                        row.right_center() - vec2(28. * z, 0.),
                                        icon,
                                        24. * z,
                                        fg,
                                    )
                                }
                                let x = row.left_center() + vec2(73. * z, 0.);
                                let copy = p.with_clip_rect(
                                    p.clip_rect()
                                        .intersect(row.with_max_x(row.right() - 55. * z)),
                                );
                                copy.text(
                                    x - vec2(0., 9. * z),
                                    Align2::LEFT_CENTER,
                                    settings::text(key, l),
                                    fonts::home(prefs, 18. * z),
                                    fg,
                                );
                                copy.text(
                                    x + vec2(0., 12. * z),
                                    Align2::LEFT_CENTER,
                                    &c.name,
                                    fonts::home(prefs, 11. * z),
                                    fg.gamma_multiply(0.68),
                                );
                                if resp.clicked() {
                                    self.jump = Some(c.id);
                                }
                                if resp.hovered() {
                                    resp.on_hover_text(if c.error.is_empty() {
                                        &c.name
                                    } else {
                                        &c.error
                                    });
                                }
                            }
                        });
                }
                "core.limits" => {
                    if self.limits.show(ui, id, r, z, prefs, &mut self.skin) {
                        self.panel.destination("homeZoneAgentsAndLimits")
                    }
                }
                id if id.starts_with("plugin:") => {
                    if let Some((index, entry)) =
                        self.w.plugins.iter().enumerate().find_map(|(i, pack)| {
                            pack.widgets().find(|e| e.id == id).map(|e| (i, e))
                        })
                    {
                        if entry.enabled && self.home_draft.is_none() {
                            self.plugin_views.place(
                                Id::new(("home", id)).value(),
                                index,
                                entry.index,
                                inside,
                                ui.clip_rect(),
                                z,
                            );
                        }
                        p.text(
                            inside.center(),
                            Align2::CENTER_CENTER,
                            entry.title,
                            fonts::fit(ui.ctx(), entry.title, 18. * z, inside.width()),
                            if entry.enabled {
                                colors.fg
                            } else {
                                colors.muted
                            },
                        );
                        if entry.enabled
                            && ui
                                .interact(r, Id::new(("plugin-home", id)), Sense::click())
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                        {
                            self.panel.plugins.selected = Some((index, entry.index))
                        }
                    }
                }
                _ => {}
            }
        }
        if clear_media {
            self.art[1] = None;
            self.avatar = None;
            self.w.prefs["homeAvatarWallpaper"] = Value::Null;
            self.w.prefs["mediaPath"] = Value::Null;
            self.changed(ui.ctx());
        }
        if let Some(event) = clock_action {
            match event {
                clock::Action::Focus(id) => self.jump = Some(id),
                clock::Action::Edit => self.clock = true,
                clock::Action::Background => self.panel.workshop = Some(2),
                clock::Action::Clear => {
                    self.art[2] = None;
                    self.w.prefs["homeClockWallpaper"] = Value::Null;
                    self.changed(ui.ctx());
                }
                clock::Action::Timer(change) => {
                    if timers::change(
                        &mut self.w.prefs["homeTime"],
                        change,
                        Local::now().timestamp_millis(),
                    ) {
                        self.changed(ui.ctx())
                    }
                }
            }
        }
        if let Some(kind) = launch {
            if kind == 0 {
                self.jump = self.w.add(0, ui.ctx());
                self.focus = self.jump;
                self.changed(ui.ctx())
            } else {
                self.choose(kind)
            }
        }
    }
    pub fn overlays(&mut self, ui: &mut Ui, view: Rect, reserved: Rect) {
        let p = ui.painter().clone();
        let Panels {
            map,
            dock,
            hints: info,
            history,
            ..
        } = self.panels(view);
        if history.is_positive() && self.history.bar(ui, history, &self.w) {
            self.panel.destination("agentChatHistoryPlacement");
        }
        let backdrop = |rect: Rect, alpha| {
            let shadow = epaint::Shadow {
                offset: [0, 5],
                blur: 14,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(25, 25, 35, 36),
            };
            p.add(shadow.as_shape(rect, 12.));
            p.rect_filled(
                rect,
                12.,
                Color32::from_rgba_unmultiplied(40, 41, 52, alpha),
            );
        };
        backdrop(map, 235);
        self.minimap(ui, view, map);
        backdrop(dock, 240);
        let px = dock.width() / 152.;
        for (i, name) in ["home", "fit", "-", "+"].iter().enumerate() {
            let at = dock.left_center() + vec2(22. + 36. * i as f32, 0.) * px;
            let action = ui
                .interact(
                    Rect::from_center_size(at, Vec2::splat(36. * px)),
                    Id::new(("nav", i)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(if self.w.prefs["locale"] == "en" {
                    ["Home", "Fit all", "Zoom out", "Zoom in"][i]
                } else {
                    ["Домой", "Показать всё", "Отдалить", "Приблизить"][i]
                });
            let hover = easing::hover(&action, 0.15);
            p.rect_filled(
                action.rect,
                8.,
                Color32::from_white_alpha((33. * hover) as u8),
            );
            glyph(&p, at, name, 17. * px, WHITE);
            if action.clicked() {
                match i {
                    0 => self.jump = Some(HOME),
                    1 => self.jump = Some(0),
                    _ => self
                        .w
                        .zoom_at(view.size() * 0.5, if i == 2 { 0.82 } else { 1.22 }),
                }
                self.changed(ui.ctx())
            }
        }
        if info.is_positive() && !info.intersects(reserved) {
            backdrop(info, 230);
            if shortcuts::hints(ui, info, &self.w.prefs, &mut self.hints) {
                self.shortcut_reference = Some(Default::default());
            }
        } else {
            self.hints = false;
        }
    }
}

fn fits(layout: &[Value], skip: usize, r: Rect, area: Rect) -> bool {
    area.contains_rect(r)
        && layout
            .iter()
            .enumerate()
            .all(|(n, item)| n == skip || !tile(item).intersects(r))
}
/// Match placeHomeWidget: fewest new grid cells along either axis, then fewer rows, then reading order.
pub(crate) fn place_widget(
    layout: &[Value],
    mut item: Value,
    cols: u64,
    rows: u64,
) -> Option<(Value, u64, u64)> {
    let width = item["columnSpan"]
        .as_u64()
        .filter(|v| (1..=48).contains(v))?;
    let height = item["rowSpan"].as_u64().filter(|v| (1..=36).contains(v))?;
    if !(12..=48).contains(&cols) || !(8..=36).contains(&rows) {
        return None;
    }
    let mut used = [0u64; 36];
    for v in layout {
        let x = v["column"].as_u64()?;
        let y = v["row"].as_u64()?;
        let w = v["columnSpan"].as_u64()?;
        let h = v["rowSpan"].as_u64()?;
        if w == 0 || h == 0 || x.checked_add(w)? > cols || y.checked_add(h)? > rows {
            return None;
        }
        let mask = ((1u64 << w) - 1) << x;
        for line in &mut used[y as usize..(y + h) as usize] {
            *line |= mask;
        }
    }
    let span = (1u64 << width) - 1;
    let mut best = None;
    for y in 0..=36 - height {
        let occupied = used[y as usize..(y + height) as usize]
            .iter()
            .fold(0u64, |a, b| a | b);
        let Some(x) = (0..=48 - width).find(|x| occupied & (span << x) == 0) else {
            continue;
        };
        let right = (x + width).saturating_sub(cols);
        let bottom = (y + height).saturating_sub(rows);
        let score = (right + bottom, bottom, y, x);
        if best.is_none_or(|prior| score < prior) {
            best = Some(score);
        }
        if right + bottom == 0 {
            break;
        }
    }
    let (_, _, y, x) = best?;
    item["column"] = json!(x);
    item["row"] = json!(y);
    Some((item, cols.max(x + width), rows.max(y + height)))
}
pub fn swatches(
    ui: &mut Ui,
    prefs: &Value,
    l: usize,
    choices: &[&str],
    selected: Option<usize>,
) -> Option<usize> {
    let labels = if l == 0 {
        ["Классика", "Тёплая", "Холодная", "Моно", "Своя"]
    } else {
        ["Classic", "Warm", "Cool", "Mono", "Custom"]
    };
    let colors = controls::palette(prefs);
    let columns = if ui.available_width() < 342. { 3 } else { 5 };
    let mut next = None;
    for (row, presets) in choices.chunks(columns).enumerate() {
        ui.columns(columns, |uis| {
            for (n, (ui, key)) in uis.iter_mut().zip(presets).enumerate() {
                let i = row * columns + n;
                let chosen = Some(i) == selected;
                let (r, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 48.), Sense::click());
                resp.widget_info(|| {
                    WidgetInfo::selected(WidgetType::RadioButton, true, chosen, labels[i])
                });
                let p = ui.painter();
                p.rect_filled(r, 8., colors.soft);
                if chosen || resp.has_focus() || resp.hovered() {
                    p.rect_stroke(r, 8., (1.6, colors.accent), StrokeKind::Inside);
                }
                let values = appearance::accents_for(prefs, key);
                let strip = r.shrink(6.).with_max_y(r.top() + 24.);
                for (j, name) in ["launcher", "clock", "browser", "settings"]
                    .iter()
                    .enumerate()
                {
                    let x = strip.min + vec2(strip.width() / 4. * j as f32, 0.);
                    let rect = Rect::from_min_size(x, vec2(strip.width() / 4., strip.height()));
                    p.rect_filled(rect, 0., color(&values[name], colors.muted));
                }
                p.text(
                    r.center_bottom() - vec2(0., 12.),
                    Align2::CENTER_CENTER,
                    labels[i],
                    fonts::fit(ui.ctx(), labels[i], 10.7, r.width() - 4.),
                    colors.fg,
                );
                if !chosen && resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    next = Some(i)
                }
            }
        });
    }
    next
}
pub fn editor(
    ui: &mut Ui,
    prefs: &mut Value,
    l: usize,
    plugins: &[plugins::Pack],
    edit: &mut bool,
) -> bool {
    let mut changed = false;
    let text = |title: &'static str| settings::text(title, l);
    let c = controls::palette(prefs);
    ui.spacing_mut().item_spacing = vec2(9., 8.);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(text("homeComposition")).font(fonts::strong(13.5)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add(controls::action(text("editHome"), c.accent))
                .clicked()
            {
                *edit = true
            }
        });
    });
    ui.weak(text("homeCompositionDescription"));
    let mut cols = prefs["homeGridSize"]["columns"]
        .as_u64()
        .unwrap_or(16)
        .clamp(12, 48);
    let mut rows = prefs["homeGridSize"]["rows"]
        .as_u64()
        .unwrap_or(12)
        .clamp(8, 36);
    let Some(layout) = prefs["homeLayout"].as_array_mut() else {
        return false;
    };
    Frame::new()
        .fill(c.soft)
        .corner_radius(10.)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.weak(text("homeBoundary"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("{cols} × {rows}")).font(fonts::code(13.)));
                });
            });
        });
    let error_id = ui.id().with("grid-full");
    let mut full = ui.data(|d| d.get_temp::<bool>(error_id)).unwrap_or(false);
    let mut row = |item: &Value, title: &str, description: &str, can_add: bool| {
        let id = &item["widgetId"];
        let index = layout.iter().position(|w| w["widgetId"] == *id);
        let enabled = id != "core.settings" && (index.is_some() || can_add);
        Frame::new()
            .fill(c.soft)
            .corner_radius(10.)
            .inner_margin(11)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let available = ui.available_width();
                    let button_width = available.min(148.);
                    let mut toggle = false;
                    ui.vertical(|ui| {
                        ui.set_width((available - button_width - 10.).max(60.));
                        let label = ui.add(
                            Label::new(RichText::new(title).font(fonts::strong(13.)))
                                .wrap()
                                .sense(Sense::click()),
                        );
                        toggle |= enabled && label.clicked();
                        if !description.is_empty() {
                            ui.weak(description);
                        }
                    });
                    let action = if index.is_some() {
                        text("removeFromHome")
                    } else {
                        text("addToHome")
                    };
                    toggle |= ui
                        .add_enabled(
                            enabled,
                            Button::new(action)
                                .fill(c.base.gamma_multiply(0.36))
                                .min_size(vec2(button_width, 31.)),
                        )
                        .clicked();
                    if toggle {
                        full = false;
                        if let Some(i) = index {
                            layout.remove(i);
                            changed = true
                        } else if let Some((placement, width, height)) =
                            place_widget(layout, item.clone(), cols, rows)
                        {
                            cols = width;
                            rows = height;
                            layout.push(placement);
                            changed = true
                        } else {
                            full = true
                        }
                    }
                });
            });
    };
    static DEFAULT: std::sync::LazyLock<Value> = std::sync::LazyLock::new(settings::defaults);
    for (item, label) in DEFAULT["homeLayout"].as_array().unwrap().iter().zip([
        "modelLimits",
        "activeSessions",
        "clock",
        "personalMedia",
        "launcher",
        "settings",
    ]) {
        row(
            item,
            text(label),
            if label == "personalMedia" {
                text("personalMediaDescription")
            } else {
                ""
            },
            true,
        );
    }
    for plugin in plugins {
        for widget in plugin.widgets() {
            let size = widget.size;
            let item = json!({"widgetId":widget.id,"columnSpan":size[0],"rowSpan":size[1]});
            row(&item, widget.title, widget.plugin, widget.enabled)
        }
    }
    ui.data_mut(|d| d.insert_temp(error_id, full));
    if full {
        ui.colored_label(Color32::LIGHT_RED, text("homeLayoutFull"));
    }
    if changed {
        prefs["homeGridSize"] = json!({"columns":cols,"rows":rows});
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid() {
        let prefs = settings::defaults();
        let cells = prefs["homeLayout"].as_array().unwrap();
        let mut taken = cells.clone();
        let first = taken.remove(0);
        let (slot, cols, rows) = place_widget(&taken, first.clone(), 16, 12).unwrap();
        assert_eq!((slot, cols, rows), (first.clone(), 16, 12));
        assert!(place_widget(cells, first.clone(), 12, 8).is_none());
        let (_, cols, rows) = place_widget(cells, first.clone(), 12, 10).unwrap();
        assert_eq!((cols, rows), (12, 13));
        let all = json!({"column":0,"row":0,"columnSpan":48,"rowSpan":36});
        assert!(place_widget(&[all], first, 48, 36).is_none());
        for (i, r) in cells.iter().enumerate() {
            assert!(fits(cells, i, tile(r), bounds(&prefs)))
        }
    }
}

#[cfg(test)]
#[test]
fn row_palette_matches_the_status_mode() {
    let palette = controls::palette(&settings::defaults());
    for state in ["idle", "working", "needs_approval", "done", "failed"] {
        assert_eq!(
            session_colors(state, false, palette),
            (palette.soft, palette.fg)
        );
    }
    for (state, hex) in [
        ("idle", "#626471"),
        ("working", "#b8cf99"),
        ("needs_approval", "#efd084"),
    ] {
        assert_eq!(
            session_colors(state, true, palette).0,
            Color32::from_hex(hex).unwrap()
        );
    }
}
