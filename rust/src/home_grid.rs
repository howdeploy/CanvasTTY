//! HOME edits are isolated from autosave until the user chooses Done.
use super::*;

pub(crate) struct Draft {
    data: Value,
    drag: Option<Drag>,
    resize: Option<([i64; 2], Pos2, f32)>,
}
struct Drag {
    index: usize,
    axis: [i64; 2],
    item: Value,
    point: Pos2,
}
#[derive(PartialEq)]
enum Decision {
    Continue,
    Cancel,
    Save,
    Reset,
}

fn label(id: &str, l: usize) -> &str {
    match id {
        "core.limits" => ["Лимиты", "Limits"][l],
        "core.sessions" => ["Сессии", "Sessions"][l],
        "core.clock" => ["Часы и таймеры", "Clocks & timers"][l],
        "core.media" => ["Аватар", "Avatar"][l],
        "core.launcher" => ["Инструменты", "Tools"][l],
        "core.settings" => ["Настройки", "Settings"][l],
        name => name,
    }
}
fn direction(r: Rect, pt: Pos2, z: f32) -> [i64; 2] {
    let nearest = |d: f32, end: f32, gap: f32| {
        if d.min(end) <= gap * z {
            if d < end { -1 } else { 1 }
        } else {
            0
        }
    };
    let x = (pt.x - r.left(), r.right() - pt.x);
    let y = (pt.y - r.top(), r.bottom() - pt.y);
    let corner = x.0.min(x.1) <= 23. * z && y.0.min(y.1) <= 23. * z;
    let pad = if corner { 23. } else { 9. };
    [nearest(x.0, x.1, pad), nearest(y.0, y.1, pad)]
}
fn cursor(axis: [i64; 2]) -> CursorIcon {
    match axis {
        [0, 0] => CursorIcon::Move,
        [0, _] => CursorIcon::ResizeVertical,
        [_, 0] => CursorIcon::ResizeHorizontal,
        [x, y] if x == y => CursorIcon::ResizeNwSe,
        _ => CursorIcon::ResizeNeSw,
    }
}
fn delta(d: Vec2, z: f32) -> [i64; 2] {
    // Math.round in HomeZone resolves a negative half-step toward +infinity.
    let round = |v: f32| (v + 0.5).floor().clamp(-96., 96.) as i64;
    [round(d.x / (z * 100.)), round(d.y / (z * 90.))]
}
fn adjust(item: &Value, axis: [i64; 2], d: [i64; 2]) -> Option<Value> {
    let mut out = item.clone();
    for (n, (start, span)) in [("column", "columnSpan"), ("row", "rowSpan")]
        .into_iter()
        .enumerate()
    {
        let a = axis[n];
        let mut at = item[start].as_i64()?;
        let mut size = item[span].as_i64()?;
        if a < 0 || axis == [0, 0] {
            at = at.checked_add(d[n])?
        }
        size = size.checked_add(a * d[n])?;
        if !(1..=64).contains(&size) || !(-64..=64).contains(&at) {
            return None;
        }
        out[start] = json!(at);
        out[span] = json!(size);
    }
    Some(out)
}
fn outline(p: &Painter, r: Rect, color: Color32, z: f32) {
    let vertices = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    p.extend(Shape::dashed_line(
        &vertices,
        Stroke::new((2. * z).max(1.), color),
        (4. * z).max(2.),
        (3. * z).max(2.),
    ));
}
impl Draft {
    pub fn new(prefs: &Value) -> Self {
        Self {
            data: json!({"homeLayout":prefs["homeLayout"],"homeGridSize":prefs["homeGridSize"]}),
            drag: None,
            resize: None,
        }
    }
    fn swap(&mut self, prefs: &mut Value) {
        for key in ["homeLayout", "homeGridSize"] {
            std::mem::swap(&mut self.data[key], &mut prefs[key])
        }
    }
    pub(crate) fn valid(&self) -> bool {
        let grid = placement::grid(&self.data);
        self.data["homeLayout"].as_array().is_some_and(|items| {
            items.iter().any(|v| v["widgetId"] == "core.settings")
                && items.iter().enumerate().all(|(i, v)| {
                    adjust(v, [0, 0], [0, 0]).is_some() && fits(items, i, tile(v), grid)
                })
        })
    }
    fn background(&self, p: &Painter, origin: Pos2, z: f32, l: usize) {
        let r = Rect::from_min_size(origin, placement::grid(&self.data).size() * z);
        let cols = self.data["homeGridSize"]["columns"]
            .as_i64()
            .unwrap_or(16)
            .clamp(12, 48);
        let rows = self.data["homeGridSize"]["rows"]
            .as_i64()
            .unwrap_or(12)
            .clamp(8, 36);
        p.rect_filled(r, 0., Color32::from_white_alpha(15));
        let line = Stroke::new(z.max(0.5), Color32::from_white_alpha(50));
        for x in 0..cols {
            p.vline(r.left() + x as f32 * 100. * z, r.y_range(), line);
        }
        for y in 0..rows {
            p.hline(r.x_range(), r.top() + y as f32 * 90. * z, line);
        }
        outline(p, r.expand(10. * z), Color32::from_white_alpha(220), z);
        let px = p.ctx().zoom_factor().recip();
        let title = format!("{} · {cols} × {rows}", settings::text("homeBoundary", l));
        let font = fonts::code(11. * z.max(px));
        let mut text = p.layout_no_wrap(title, font.clone(), WHITE);
        let mut size = (vec2(174., 30.) * z).max(text.size() + vec2(12., 6.) * px);
        let bottom = r.top() - 19. * z;
        size.y = size
            .y
            .min((bottom - p.clip_rect().top()).max(text.size().y));
        let mut at = pos2(r.left() - 11. * z, bottom - size.y);
        if let Some(bar) = p.ctx().memory(|m| m.area_rect("home-editor-controls"))
            && bar.intersects(Rect::from_min_size(at, size))
        {
            let end = bar.left() - 4. * px;
            if end - size.x < p.clip_rect().left() {
                text = p.layout_no_wrap(format!("{cols} × {rows}"), font, WHITE);
                size.x = text.size().x + 12. * px;
            }
            at.x = (end - size.x).max(p.clip_rect().left());
        }
        let badge = Rect::from_min_size(at, size);
        p.rect_filled(badge, 9. * z, controls::rgb(0x282934));
        p.galley(badge.center() - text.size() * 0.5, text, WHITE);
    }
    fn handle(&self, origin: Pos2, z: f32) -> Rect {
        let corner = origin + (self.area().size() + Vec2::splat(3.)) * z;
        Rect::from_center_size(corner, Vec2::splat((42. * z).max(16.)))
    }
    fn widgets(
        &mut self,
        ui: &mut Ui,
        origin: Pos2,
        z: f32,
        l: usize,
        c: controls::Palette,
    ) -> bool {
        let grid = placement::grid(&self.data);
        let handle = self.handle(origin, z);
        let px = ui.ctx().zoom_factor().recip();
        let mut edit = None;
        let Some(items) = self.data["homeLayout"].as_array_mut() else {
            return false;
        };
        for (i, item) in items.iter().enumerate() {
            let w = tile(item);
            let area = Rect::from_min_size(origin + w.min.to_vec2() * z, w.size() * z);
            let id = item["widgetId"].as_str().unwrap_or("");
            let name = label(id, l);
            let action = ui.interact(
                area.expand(8. * z),
                ui.id().with(("edit-home-widget", id)),
                Sense::click_and_drag(),
            );
            action.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
            if let Some(point) = action.interact_pointer_pos()
                && action.drag_started()
            {
                let point = ui.input(|i| i.pointer.press_origin()).unwrap_or(point);
                self.drag = Some(Drag {
                    index: i,
                    axis: direction(area, point, z),
                    item: item.clone(),
                    point,
                });
                action.request_focus();
            }
            let moving = self.drag.as_ref().filter(|d| d.index == i);
            if action.hovered() || moving.is_some() {
                let axis = moving.map(|v| v.axis).unwrap_or_else(|| {
                    direction(
                        area,
                        ui.ctx().pointer_hover_pos().unwrap_or(area.center()),
                        z,
                    )
                });
                ui.ctx().set_cursor_icon(cursor(axis));
            }
            if action.clicked() {
                action.request_focus()
            }
            let mut candidate = None;
            let mut outside = false;
            if let Some(drag) = moving
                && let Some(point) = ui.input(|i| i.pointer.interact_pos())
            {
                candidate = adjust(&drag.item, drag.axis, delta(point - drag.point, z));
                outside = true;
            } else if action.has_focus() {
                ui.memory_mut(|m| {
                    m.set_focus_lock_filter(
                        action.id,
                        EventFilter {
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            ..Default::default()
                        },
                    )
                });
                let delta = ui.input_mut(|i| {
                    let shift = i.modifiers.shift;
                    let mods = if shift {
                        Modifiers::SHIFT
                    } else {
                        Modifiers::NONE
                    };
                    [
                        (Key::ArrowLeft, [-1, 0]),
                        (Key::ArrowRight, [1, 0]),
                        (Key::ArrowUp, [0, -1]),
                        (Key::ArrowDown, [0, 1]),
                    ]
                    .into_iter()
                    .find_map(|(k, d)| i.consume_key(mods, k).then_some((shift, d)))
                });
                if let Some((resize, d)) = delta {
                    candidate = adjust(item, if resize { [1, 1] } else { [0, 0] }, d)
                }
            }
            if let Some(next) = candidate
                && next != *item
                && fits(
                    items,
                    i,
                    tile(&next),
                    if outside { Rect::EVERYTHING } else { grid },
                )
            {
                edit = Some((i, next));
            }
            let pen = ui.painter();
            let invalid = !grid.contains_rect(w);
            outline(
                pen,
                area.expand(4. * z),
                if invalid {
                    Color32::LIGHT_RED
                } else {
                    Color32::from_white_alpha(184)
                },
                z,
            );
            pen.rect_filled(
                area,
                16. * z,
                Color32::from_rgba_unmultiplied(
                    21,
                    32,
                    42,
                    if action.hovered() { 170 } else { 144 },
                ),
            );
            if action.has_focus() {
                pen.rect_stroke(area, 16. * z, (2., c.accent), StrokeKind::Inside);
            }
            let width = (area.width() - 18. * z).max(1.);
            let size = (18. * z).max(12. * px).min(area.height() * 0.5);
            let font = fonts::fit(ui.ctx(), name, size, width);
            let text = card_summary::line(pen, name, font, WHITE, width, 0.);
            if text.elided {
                action.on_hover_text(name);
            }
            let badge = Rect::from_center_size(area.center(), text.size())
                .expand2(vec2(9., 4.) * z)
                .intersect(area.shrink(6. * z));
            let clipped = pen.with_clip_rect(area.intersect(ui.clip_rect()));
            clipped.rect_filled(badge, 6. * z, Color32::from_black_alpha(185));
            clipped.galley(area.center() - text.size() / 2., text, WHITE);
            for (corner, k) in [(area.min, 1.), (area.max, -1.)] {
                let p = corner + Vec2::splat(4. * z * k);
                let stroke = Stroke::new((4. * z).max(1.), WHITE);
                pen.line_segment([p, p + vec2(15. * z * k, 0.)], stroke);
                pen.line_segment([p, p + vec2(0., 15. * z * k)], stroke);
            }
        }
        if let Some((i, next)) = edit {
            items[i] = next;
            ui.ctx().request_repaint();
        }
        let edge = ui
            .interact(handle, ui.id().with("home-grid-corner"), Sense::drag())
            .on_hover_cursor(CursorIcon::ResizeNwSe)
            .on_hover_text(settings::text("resizeHomeBoundary", l));
        let pen = ui.painter();
        pen.rect_filled(handle, 6. * z, Color32::from_black_alpha(164));
        pen.line_segment([handle.right_top(), handle.max], (3. * z, WHITE));
        pen.line_segment([handle.left_bottom(), handle.max], (3. * z, WHITE));
        let g = &self.data["homeGridSize"];
        if edge.drag_started()
            && let Some(point) = ui.input(|i| i.pointer.press_origin())
        {
            self.resize = Some((
                [
                    g["columns"].as_i64().unwrap_or(16),
                    g["rows"].as_i64().unwrap_or(12),
                ],
                point,
                z,
            ))
        }
        let mut resized = false;
        if let Some((size, at, scale)) = self.resize
            && let Some(point) = ui.input(|i| i.pointer.interact_pos())
        {
            let d = delta(point - at, scale);
            let extents = bounds(&self.data);
            let cols = ((extents.right() + 18.) / 100.).ceil().clamp(12., 48.) as i64;
            let rows = ((extents.bottom() + 18.) / 90.).ceil().clamp(8., 36.) as i64;
            let mut new = g.clone();
            new["columns"] = json!((size[0] + d[0]).clamp(cols, 48));
            new["rows"] = json!((size[1] + d[1]).clamp(rows, 36));
            if new != *g {
                self.data["homeGridSize"] = new;
                resized = true;
            }
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.drag = None;
            self.resize = None;
        }
        resized
    }
    fn toolbar(&self, ctx: &Context, l: usize, c: controls::Palette) -> Decision {
        let valid = self.valid();
        let mut decision = Decision::Continue;
        Area::new("home-editor-controls".into())
            .anchor(Align2::CENTER_TOP, vec2(0., 50.))
            .order(Order::Foreground)
            .movable(false)
            .show(ctx, |ui| {
                Frame::popup(ui.style())
                    .fill(c.base)
                    .corner_radius(13.)
                    .inner_margin(Margin::symmetric(9, 6))
                    .show(ui, |ui| {
                        ui.set_max_width((ctx.screen_rect().width() - 48.).min(530.));
                        ui.spacing_mut().button_padding = vec2(11., 8.);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(settings::text("homeEditor", l))
                                    .font(fonts::strong(12.))
                                    .color(c.fg),
                            );
                            if ui.button(["Отмена", "Cancel"][l]).clicked() {
                                decision = Decision::Cancel
                            }
                            if ui.button(settings::text("resetHome", l)).clicked() {
                                decision = Decision::Reset
                            }
                            if ui
                                .add_enabled(
                                    valid,
                                    controls::action(settings::text("doneEditing", l), c.accent),
                                )
                                .clicked()
                            {
                                decision = Decision::Save
                            }
                        });
                        if !valid {
                            ui.colored_label(
                                Color32::LIGHT_RED,
                                settings::text("homeLayoutOutside", l),
                            );
                        }
                    });
            });
        decision
    }
}
impl Canvas {
    pub(crate) fn start_home_editor(&mut self) {
        self.panel.open = false;
        self.home_draft = Some(Draft::new(&self.w.prefs));
        self.focus = None;
        self.full = None;
        self.find = None;
        self.menu = None;
        self.menus = Default::default();
        self.jump = Some(HOME);
    }
    pub(crate) fn edit_home(&mut self, ui: &mut Ui, frame: &eframe::Frame, offset: Pos2, z: f32) {
        let Some(mut draft) = self.home_draft.take() else {
            return;
        };
        let view = ui.max_rect();
        let c = controls::palette(&self.w.prefs);
        let l = usize::from(self.w.prefs["locale"] == "en");
        for card in &mut self.w.cards {
            card.browser.hide();
            if let Some(m) = &mut card.material {
                m.hide()
            }
        }
        draft.background(ui.painter(), offset, z, l);
        draft.swap(&mut self.w.prefs);
        let mut tiles = ui.new_child(
            UiBuilder::new()
                .id_salt("home-editor-preview")
                .max_rect(view),
        );
        tiles.visuals_mut().disabled_alpha = 1.;
        tiles.disable();
        self.home(&mut tiles, offset, z, frame);
        draft.swap(&mut self.w.prefs);
        // The lower-right HOME boundary is also the default position of shortcut hints.
        self.overlays(ui, view, draft.handle(offset, z));
        let resized = draft.widgets(ui, offset, z, l, c);
        let action = draft.toolbar(ui.ctx(), l, c);
        if resized || action == Decision::Reset {
            self.jump = Some(HOME)
        }
        match action {
            Decision::Save if draft.valid() => {
                draft.swap(&mut self.w.prefs);
                if self.save_now() {
                    self.jump = Some(HOME);
                    return;
                }
                draft.swap(&mut self.w.prefs);
            }
            Decision::Cancel => {
                self.jump = Some(HOME);
                return;
            }
            Decision::Reset => draft = Draft::new(&settings::defaults()),
            _ => {}
        }
        self.home_draft = Some(draft)
    }
}
impl Draft {
    pub fn area(&self) -> Rect {
        placement::grid(&self.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overview_labels_stay_readable_and_clear_of_resize_handles() {
        let prefs = settings::defaults();
        let mut draft = Draft::new(&prefs);
        let ctx = Context::default();
        fonts::apply(&ctx, &prefs);
        let colors = controls::palette(&prefs);
        for (width, height, scale, l) in [
            (1024., 720., 1., 0),
            (920., 620., 1.25, 1),
            (800., 550., 0.85, 0),
        ] {
            ctx.set_zoom_factor(scale);
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(width, height) / scale);
            let view = screen.with_min_y(44. / scale);
            let (z, pan) = placement::home(draft.area(), view.size(), scale);
            let origin = view.min + Vec2::from(pan);
            let mut draw = || {
                ctx.run(
                    RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            draft.background(ui.painter(), origin, z, l);
                            draft.widgets(ui, origin, z, l, colors);
                            draft.toolbar(ctx, l, colors);
                        });
                    },
                )
            };
            draw();
            draw();
            let labels = crate::ui_tests::labels(&draw());
            let find = |name: &str| {
                labels
                    .iter()
                    .find(|(text, _)| text.ends_with(name))
                    .unwrap()
                    .1
            };
            let boundary = find("16 × 12");
            let toolbar = ctx.memory(|m| m.area_rect("home-editor-controls")).unwrap();
            assert!(
                boundary.height() * scale >= 11.
                    && boundary.bottom() < origin.y - 10. * z
                    && !boundary.intersects(toolbar),
                "{boundary:?} vs {toolbar:?}"
            );
            for item in prefs["homeLayout"].as_array().unwrap() {
                let name = label(item["widgetId"].as_str().unwrap(), l);
                let tile = tile(item);
                let area = Rect::from_min_size(origin + tile.min.to_vec2() * z, tile.size() * z);
                let text = find(name);
                assert!(
                    text.height() * scale >= 11. && area.shrink(6. * z).contains_rect(text),
                    "{name}: {text:?} in {area:?}"
                );
            }
        }
    }

    #[test]
    fn all_eight_handles_and_out_of_bounds_drafts() {
        let mut draft = Draft::new(&settings::defaults());
        assert!(draft.valid());
        let row = &draft.data["homeLayout"][2];
        for x in -1..=1 {
            for y in -1..=1 {
                let next = adjust(row, [x, y], [1, 1]).unwrap();
                let a = tile(row);
                let b = tile(&next);
                if x < 0 {
                    assert_eq!(a.right(), b.right())
                }
                if y < 0 {
                    assert_eq!(a.bottom(), b.bottom())
                }
                if [x, y] == [0, 0] {
                    assert_eq!(b.min - a.min, vec2(100., 90.))
                }
            }
        }
        assert_eq!(delta(vec2(-50., 45.), 1.), [0, 1]);
        draft.data["homeLayout"][0]["column"] = json!(-1);
        assert!(!draft.valid());
        draft.data["homeLayout"][0]["column"] = json!(1);
        assert!(!draft.valid());
    }
}
