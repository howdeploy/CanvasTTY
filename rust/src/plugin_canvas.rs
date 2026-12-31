//! HOME and movable plugin surfaces use the same checked entry as the window viewer.
use super::*;
use std::collections::BTreeMap;

const MAX: Vec2 = vec2(1600., 1100.);
pub(super) fn size(v: &Value) -> Option<Vec2> {
    let s = vec2(v["width"].as_f64()? as f32, v["height"].as_f64()? as f32);
    (s.is_finite() && s.x > 0. && s.y > 0.).then(|| s.clamp(vec2(128., 140.), MAX))
}
fn layer(v: &Value) -> Option<(u64, Rect)> {
    let id = v["id"].as_str()?;
    if !(1..=80).contains(&id.len())
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return None;
    }
    if !manifest::valid_id(v["pluginId"].as_str()?, 80)
        || !manifest::valid_id(v["contributionId"].as_str()?, 64)
        || v["title"].as_str()?.trim().is_empty()
    {
        return None;
    }
    let p = &v["position"];
    let point = pos2(p["x"].as_f64()? as f32, p["y"].as_f64()? as f32);
    if !point.is_finite() || point.x.abs() > 1e7 || point.y.abs() > 1e7 {
        return None;
    }
    Some((
        Id::new(("plugin-canvas", id)).value(),
        Rect::from_min_size(point, size(&v["size"])?),
    ))
}
pub(crate) fn layers(prefs: &Value) -> impl Iterator<Item = (u64, Rect)> + '_ {
    prefs["pluginCanvas"]
        .as_array()
        .into_iter()
        .flatten()
        .take(64)
        .filter_map(layer)
}
fn store(row: &mut Value, r: Rect) {
    row["position"] = json!({"x":r.min.x,"y":r.min.y});
    row["size"] = json!({"width":r.width(),"height":r.height()});
}
pub(crate) fn store_positions(prefs: &mut Value, next: &BTreeMap<u64, Rect>) {
    if let Some(apps) = prefs["pluginCanvas"].as_array_mut() {
        for app in apps.iter_mut().take(64) {
            if let Some((id, _)) = layer(app)
                && let Some(r) = next.get(&id)
            {
                store(app, *r)
            }
        }
    }
}
fn add_widget(prefs: &mut Value, widget: HomeWidget<'_>) -> bool {
    let cols = prefs["homeGridSize"]["columns"].as_u64().unwrap_or(16);
    let rows = prefs["homeGridSize"]["rows"].as_u64().unwrap_or(12);
    let Some(layout) = prefs["homeLayout"].as_array_mut() else {
        return false;
    };
    if layout.iter().any(|v| v["widgetId"] == widget.id) {
        return true;
    }
    let item = json!({"widgetId":widget.id,"columnSpan":widget.size[0],"rowSpan":widget.size[1]});
    let Some((item, w, h)) = home::place_widget(layout, item, cols, rows) else {
        return false;
    };
    layout.push(item);
    prefs["homeGridSize"] = json!({"columns":w,"rows":h});
    true
}
fn add_card(prefs: &mut Value, pack: &Pack, entry: &Value, source: Option<u64>) -> Option<Rect> {
    let home = placement::grid(prefs);
    let rows = prefs["pluginCanvas"].as_array_mut()?;
    if let Some(r) = rows
        .iter()
        .find(|v| v["pluginId"] == pack.manifest["id"] && v["contributionId"] == entry["id"])
    {
        return Some(layer(r)?.1);
    }
    let index = rows.len();
    if index >= 64 {
        return None;
    }
    let mut uuid = [0; 16];
    getrandom::fill(&mut uuid).ok()?;
    let point = source
        .and_then(|src| rows.iter().filter_map(layer).find(|(id, _)| *id == src))
        .map(|(_, r)| r.right_top() + vec2(40., 0.))
        .unwrap_or_else(|| {
            pos2(
                home.width() + 160. + (index % 2) as f32 * 760.,
                (index / 2) as f32 * 500. + 20.,
            )
        });
    let rect = Rect::from_min_size(point, size(&entry["defaultSize"])?);
    let mut row = json!({"id":hex::encode(uuid),"pluginId":pack.manifest["id"],"contributionId":entry["id"],"title":entry["title"]});
    store(&mut row, rect);
    rows.push(row);
    Some(rect)
}
impl Canvas {
    fn focus_plugin(&mut self, ctx: &Context, rect: Rect) {
        self.full = None;
        self.jump = None;
        self.focus = None;
        self.home_active = false;
        (self.w.zoom, self.w.pan) =
            placement::focus(rect, self.last_size, 1. / ctx.zoom_factor(), &self.w.prefs);
        self.changed(ctx)
    }
    pub(super) fn open_plugin(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        index: usize,
        entry: usize,
        source: Option<u64>,
    ) -> Result<(), String> {
        let pack = self.w.plugins.get(index).ok_or("Нет плагина")?;
        if !pack.enabled {
            return Err("Плагин выключен".into());
        }
        let row = &pack.manifest["contributions"][entry];
        let l = usize::from(self.w.prefs["locale"] == "en");
        match row["kind"].as_str() {
            Some("home-widget") => {
                let w = pack
                    .widgets()
                    .find(|w| w.index == entry)
                    .ok_or("Нет виджета")?;
                if !add_widget(&mut self.w.prefs, w) {
                    return Err(settings::text("homeLayoutFull", l).into());
                }
                self.full = None;
                self.jump = Some(HOME);
                self.changed(ctx);
            }
            Some("canvas-app") => {
                let rect = add_card(&mut self.w.prefs, pack, row, source)
                    .ok_or(["Не удалось разместить карточку", "Cannot place card"][l])?;
                self.focus_plugin(ctx, rect);
            }
            Some("window") => self
                .preview
                .start(ctx, frame, &self.w, &self.path, index, entry)?,
            _ => return Err("Нет стартовой страницы".into()),
        }
        ctx.request_repaint();
        Ok(())
    }
    pub(crate) fn plugin_cards(&mut self, ui: &mut Ui, offset: Pos2, z: f32) -> bool {
        let colors = controls::palette(&self.w.prefs);
        let free = !self.modal() && !self.selection.busy() && self.pan_drag.is_none();
        let base_fill = controls::background(&self.w.prefs, "plugin", colors.base);
        let Some(rows) = self.w.prefs["pluginCanvas"].as_array_mut() else {
            return false;
        };
        let mut changed = false;
        let mut remove = None;
        let mut focus = None;
        for (i, v) in rows.iter_mut().take(64).enumerate() {
            let Some((id, bounds)) = layer(v) else {
                continue;
            };
            let Some((index, pack)) = self
                .w
                .plugins
                .iter()
                .enumerate()
                .find(|(_, p)| p.enabled && p.manifest["id"] == v["pluginId"])
            else {
                continue;
            };
            let Some((entry, row)) = pack.manifest["contributions"].as_array().and_then(|rows| {
                rows.iter()
                    .enumerate()
                    .find(|(_, r)| r["id"] == v["contributionId"] && r["kind"] == "canvas-app")
            }) else {
                continue;
            };
            let min = size(&row["minSize"]).unwrap_or(vec2(320., 220.));
            let bounds = Rect::from_min_size(bounds.min, bounds.size().max(min));
            let current = self.selection.preview(ui.ctx(), id, bounds);
            let rect = Rect::from_min_size(offset + current.min.to_vec2() * z, current.size() * z);
            if !ui.clip_rect().intersects(rect) {
                continue;
            }
            let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
            let top = rect.with_max_y(rect.top() + 54. * z);
            let body = rect.with_min_y(top.bottom());
            let radius = (17. * z).round() as u8;
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            let base_fill = self
                .plugin_views
                .loaded
                .get(&id)
                .and_then(|s| s.view.bridge.as_ref())
                .map_or(base_fill, |host| {
                    base_fill.gamma_multiply(host.background_alpha)
                });
            p.rect_filled(rect, radius, base_fill);
            p.rect_filled(
                top,
                CornerRadius {
                    nw: radius,
                    ne: radius,
                    ..Default::default()
                },
                colors.soft,
            );
            p.rect_stroke(
                rect,
                radius,
                if self.selection.selected(id) {
                    Stroke::new(3_f32, colors.accent)
                } else {
                    Stroke::new(1_f32, Color32::from_white_alpha(20))
                },
                StrokeKind::Inside,
            );
            let close = Rect::from_center_size(
                top.right_center() - vec2(25. * z, 0.),
                Vec2::splat(28. * z),
            );
            let title = v["title"].as_str().unwrap_or_default();
            let lines = |pos: Pos2, width: f32, ratio: f32, summary: bool| {
                let (a, b, gap) = if summary {
                    (34., 19., 17.)
                } else {
                    (13., 10., 8.)
                };
                for (s, font, color, y) in [
                    (title, fonts::strong(a * ratio), Color32::WHITE, -gap),
                    (
                        &pack.name,
                        FontId::proportional(b * ratio),
                        colors.muted,
                        gap,
                    ),
                ] {
                    let label = card_summary::line(&p, s, font, color, width, 0.);
                    let x = if summary { -label.size().x * 0.5 } else { 0. };
                    p.galley(
                        pos + vec2(x, y * ratio - label.size().y * 0.5),
                        label,
                        color,
                    );
                }
            };
            lines(
                top.left_center() + vec2(16. * z, 0.),
                (top.width() - 67. * z).max(1.),
                z,
                false,
            );
            let press = ui
                .interact(close, Id::new(("plugin-remove", id)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            p.rect_filled(
                close,
                5.,
                if press.hovered() {
                    Color32::from_rgb(207, 67, 74)
                } else {
                    Color32::from_white_alpha(15)
                },
            );
            skin::glyph(&p, close.center(), "close", 16. * z, colors.fg);
            if free && press.clicked() {
                remove = Some(i);
                continue;
            }
            let drag = ui
                .interact(
                    top.with_max_x(close.left()),
                    Id::new(("plugin-move", id)),
                    Sense::drag(),
                )
                .on_hover_cursor(CursorIcon::Move);
            if z < 0.5 {
                lines(
                    body.center(),
                    body.width() * 0.76,
                    0.5_f32.min(2.5 * z),
                    true,
                );
                if free
                    && ui
                        .interact(body, Id::new(("plugin-focus", id)), Sense::click())
                        .on_hover_cursor(CursorIcon::ZoomIn)
                        .clicked()
                {
                    focus = Some(bounds)
                }
            } else {
                self.plugin_views.place(
                    id,
                    index,
                    entry,
                    body.shrink2(vec2(5., 4.)),
                    ui.clip_rect(),
                    z,
                );
            }
            if free && let Some(delta) = resize::drag_delta(&drag) {
                store(v, bounds.translate(delta / z));
                changed = true
            }
            if free && let Some(r) = resize::edges(ui, id, rect, bounds, z, min, MAX) {
                store(v, r);
                changed = true
            }
        }
        if let Some(i) = remove {
            rows.remove(i);
            changed = true
        }
        if let Some(r) = focus {
            self.focus_plugin(ui.ctx(), r)
        }
        changed
    }
}

#[derive(Default)]
pub(crate) struct Surfaces {
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub(super) loaded: BTreeMap<u64, Slot>,
}
impl Surfaces {
    pub(crate) fn prompting(&self) -> bool {
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        return self.loaded.values().any(|s| s.view.prompting());
        #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
        false
    }
    pub(crate) fn place(
        &mut self,
        id: u64,
        index: usize,
        entry: usize,
        area: Rect,
        clip: Rect,
        z: f32,
    ) {
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        {
            let area = area.intersect(clip);
            if area.is_positive() {
                let slot = self.loaded.entry(id).or_default();
                slot.place = Some((index, entry, area, z));
            }
        }
        #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
        let _ = (id, index, entry, area, clip, z);
    }
}
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[derive(Default)]
pub(super) struct Slot {
    pub view: Preview,
    place: Option<(usize, usize, Rect, f32)>,
    error: Option<String>,
}
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
impl Canvas {
    pub(super) fn embedded_plugins(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let blocked = self.other_modal()
            || self.field_menu.active()
            || self.menu.is_some()
            || self.selection.busy()
            || self.pan_drag.is_some()
            || self.duo.shared()
            || self.full.is_some();
        let mut action = None;
        let mut asking = self
            .plugin_views
            .loaded
            .iter()
            .find(|(_, s)| s.view.prompting())
            .map(|(id, _)| *id);
        self.plugin_views.loaded.retain(|&id, slot| {
            let alive = slot.place.is_some()
                || layers(&self.w.prefs).any(|(key, _)| key == id)
                || self.w.prefs["homeLayout"].as_array().is_some_and(|a| {
                    a.iter().any(|v| {
                        v["widgetId"].as_str().is_some_and(|name| {
                            name.starts_with("plugin:") && Id::new(("home", name)).value() == id
                        })
                    })
                });
            if !alive {
                return false;
            }
            if slot
                .view
                .binding
                .as_ref()
                .is_some_and(|b| !b.matches(&self.w))
            {
                slot.view = Default::default();
                slot.error = None;
            }
            if let Some((index, entry, _, _)) = slot.place {
                if index >= self.w.plugins.len() || !self.w.plugins[index].enabled {
                    return false;
                }
                if !blocked
                    && !slot.view.active()
                    && slot.error.is_none()
                    && let Err(e) = slot
                        .view
                        .start(ctx, frame, &self.w, &self.path, index, entry)
                {
                    self.error = e.clone();
                    slot.error = Some(e);
                }
            } else if !slot.view.active() {
                return false;
            }
            if let Some(host) = slot.view.bridge.as_mut()
                && let Some(web) = slot.view.web.as_ref()
            {
                #[cfg(any(windows, target_os = "linux"))]
                if layers(&self.w.prefs).any(|(key, _)| key == id) {
                    host.desktop.bind(frame, id);
                }
                host.viewport = slot.place.map(|(_, _, rect, z)| (rect, z, self.origin));
                if let Some(act) = host.poll(
                    ctx,
                    &self.w,
                    web,
                    &self.limits,
                    blocked || asking.is_some_and(|k| k != id),
                ) {
                    action = Some((host.index, act, id));
                }
                if host.prompt.is_some() {
                    asking = Some(id)
                }
            }
            true
        });
        #[cfg(any(windows, target_os = "linux"))]
        let panels = self.panels(ctx.screen_rect().with_min_y(crate::titlebar::height(ctx)));
        for (&_id, slot) in &mut self.plugin_views.loaded {
            let target = slot
                .place
                .take()
                .filter(|_| !blocked && asking.is_none() && action.is_none());
            let area = target.map(|(_, _, r, z)| (r, z));
            slot.view.display(ctx, area);
            #[cfg(any(windows, target_os = "linux"))]
            if let Some(host) = slot.view.bridge.as_mut()
                && host.desktop.attached()
            {
                let mut clips = panels.visible().collect::<Vec<_>>();
                let z = self.w.zoom;
                let screen =
                    |r: Rect| Rect::from_min_size(self.origin + r.min.to_vec2() * z, r.size() * z);
                clips.extend(
                    layers(&self.w.prefs)
                        .skip_while(|(key, _)| *key != _id)
                        .skip(1)
                        .map(|(_, r)| screen(r)),
                );
                clips.extend(
                    self.w
                        .mascots
                        .iter()
                        .filter(|m| !m.hidden)
                        .map(|m| screen(m.bounds())),
                );
                host.desktop.display(ctx, area, &clips);
            }
        }
        if let Some((index, act, id)) = action {
            self.plugin_action(ctx, frame, index, act, Some(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pack() -> Pack {
        Pack {
            enabled: true,
            name: "Studio Kit".into(),
            root: PathBuf::new(),
            scripts: None,
            native: None,
            decision_approval: None,
            credential_api: false,
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            runtime: Default::default(),
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            subscribers: Default::default(),
            api: None,
            roots: Default::default(),
            libraries: Default::default(),
            selected_modules: Default::default(),
            approved_hooks: Default::default(),
            extended_api: false,
            session_api: false,
            repository: None,
            manifest: json!({"id":"qa.studio","version":"1","contributions":[
                {"kind":"home-widget","id":"sessions","title":"Sessions","defaultSize":{"columns":4,"rows":2}},
                {"kind":"canvas-app","id":"note","title":"Studio notes","defaultSize":{"width":680,"height":440}},
                {"kind":"canvas-app","id":"timer","title":"Timer","defaultSize":{"width":340,"height":480}}
            ]}),
        }
    }
    #[test]
    fn reopen_reuses_placement_and_related_card_starts_40_pixels_to_the_right() {
        let mut w = Workspace::default();
        let p = pack();
        let contributions = &p.manifest["contributions"];
        for _ in 0..2 {
            assert!(add_widget(&mut w.prefs, p.widgets().next().unwrap()));
        }
        assert_eq!(
            w.prefs["homeLayout"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v["widgetId"] == "plugin:qa.studio:sessions")
                .count(),
            1
        );
        let r = add_card(&mut w.prefs, &p, &contributions[1], None).unwrap();
        assert_eq!(r.width(), 680.);
        assert_eq!(r.left(), placement::grid(&w.prefs).right() + 160.);
        let id = layers(&w.prefs).next().unwrap().0;
        let moved = r.translate(vec2(27., 103.));
        store_positions(&mut w.prefs, &BTreeMap::from([(id, moved)]));
        w.plugins.push(p);
        let mut restored: Workspace =
            serde_json::from_value(serde_json::to_value(&w).unwrap()).unwrap();
        let p = &restored.plugins[0];
        let rows = &p.manifest["contributions"];
        assert_eq!(
            add_card(&mut restored.prefs, p, &rows[1], None),
            Some(moved)
        );
        let child = add_card(&mut restored.prefs, p, &rows[2], Some(id)).unwrap();
        assert_eq!(child.left_top(), moved.right_top() + vec2(40., 0.));
        assert_eq!(layers(&restored.prefs).count(), 2);
    }
    #[test]
    fn drag_resize_zoom_summary_and_close_on_the_canvas() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut w = Workspace::default();
        let p = pack();
        let mut r = add_card(&mut w.prefs, &p, &p.manifest["contributions"][1], None).unwrap();
        r = r.translate(pos2(50., 60.) - r.min);
        store(&mut w.prefs["pluginCanvas"][0], r);
        w.plugins.push(p);
        let mut app = Canvas::from_workspace(
            &ctx,
            w,
            dir.path().join("workspace.json"),
            true,
            String::new(),
            false,
        );
        app.last_size = vec2(1000., 760.);
        let frame = |app: &mut Canvas, events: Vec<Event>, zoom: f32| {
            let input = RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, app.last_size)),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    app.plugin_cards(ui, Pos2::ZERO, zoom);
                });
            });
        };
        let gesture = |app: &mut Canvas, from: Pos2, to: Pos2, z: f32| {
            let button = |pos, pressed| Event::PointerButton {
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
                pos,
                pressed,
            };
            frame(app, vec![], z);
            frame(app, vec![Event::PointerMoved(from)], z);
            frame(app, vec![button(from, true)], z);
            frame(app, vec![Event::PointerMoved(to)], z);
            frame(app, vec![button(to, false)], z);
        };
        let by = vec2(30., 40.);
        let top = r.center_top() + vec2(0., 23.);
        gesture(&mut app, top, top + by, 1.);
        let moved = layers(&app.w.prefs).next().unwrap().1;
        assert_eq!(moved, r.translate(by));
        gesture(
            &mut app,
            moved.right_bottom(),
            moved.right_bottom() + by,
            1.,
        );
        let resized = layers(&app.w.prefs).next().unwrap().1;
        assert_eq!(resized.size(), r.size() + by);
        app.w.zoom = 0.25;
        let center = resized.center() * 0.25;
        gesture(&mut app, center, center, 0.25);
        assert!(app.w.zoom > 0.5);
        let close = resized.right_top() + vec2(-25., 27.);
        gesture(&mut app, close, close, 1.);
        assert_eq!(layers(&app.w.prefs).count(), 0);
    }
}
