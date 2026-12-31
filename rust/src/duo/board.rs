//! A guest gets a separate viewport. Remote rows never become local executable Cards.
use super::*;

/// Accept only a compiled-in wallpaper, even for documents sent by an older host.
pub(super) fn bundled(settings: &Value) -> Option<(&'static str, &'static [u8])> {
    let id = settings["canvasBackground"].as_str()?;
    crate::catalog::BUNDLED
        .iter()
        .find(|r| r.0 == id)
        .map(|r| (r.0, r.2))
}

pub(super) fn bounds(row: &Value) -> Option<Rect> {
    let finite = |name: &str, field: &str| {
        row[name][field]
            .as_f64()
            .filter(|n| n.abs() <= 1e6)
            .map(|x| x as f32)
    };
    let size = vec2(finite("size", "width")?, finite("size", "height")?);
    if size.min_elem() < 48. || size.max_elem() > 16000. {
        return None;
    }
    Some(Rect::from_min_size(
        pos2(finite("position", "x")?, finite("position", "y")?),
        size,
    ))
}
pub(super) struct Drag {
    key: &'static str,
    start: Value,
    bounds: Rect,
}
impl Drag {
    fn after(&self) -> Value {
        let mut next = self.start.clone();
        next["position"] = json!({"x":self.bounds.min.x,"y":self.bounds.min.y});
        next["size"] = json!({"width":self.bounds.width(),"height":self.bounds.height()});
        next
    }
}
fn manipulate(
    ui: &mut Ui,
    drag: &mut Option<Drag>,
    key: &'static str,
    row: &Value,
    area: Rect,
    header: Rect,
    z: f32,
) {
    let id = Id::new(("guest-move", key, row["id"].as_str()));
    let moved = ui
        .interact(header, id, Sense::drag())
        .on_hover_cursor(CursorIcon::Move);
    let Some(mut size) = bounds(row) else { return };
    if let Some(d) = drag
        .as_ref()
        .filter(|d| d.key == key && d.start["id"] == row["id"])
    {
        size = d.bounds
    }
    let (min, max) = match key {
        "stickyNotes" => (crate::notes::MIN, crate::notes::MAX),
        "terminal" => (vec2(420., 260.), vec2(1600., 1100.)),
        "fileCards" => (vec2(480., 360.), vec2(1600., 1200.)),
        "material" => (vec2(220., 150.), vec2(2400., 1800.)),
        _ => (vec2(360., 240.), vec2(16000., 12000.)),
    };
    let change = crate::resize::edges(ui, id.value(), area, size, z, min, max)
        .or_else(|| crate::resize::drag_delta(&moved).map(|delta| size.translate(delta / z)));
    if let Some(r) = change.filter(|v| *v != size) {
        let d = drag.get_or_insert_with(|| Drag {
            key,
            start: if key == "terminal" {
                json!({"id":row["id"]})
            } else {
                row.clone()
            },
            bounds: size,
        });
        if d.key == key && d.start["id"] == row["id"] {
            d.bounds = r
        }
    }
}
fn display_rect(row: &Value, key: &str, drag: &Option<Drag>) -> Option<Rect> {
    drag.as_ref()
        .filter(|d| d.key == key && d.start["id"] == row["id"])
        .map(|d| d.bounds)
        .or_else(|| bounds(row))
}

pub(super) fn text(
    p: &Painter,
    at: Pos2,
    v: &Value,
    font: FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<Galley> {
    let mut job = text::LayoutJob::simple(
        v.as_str().unwrap_or("").chars().take(16384).collect(),
        font,
        color,
        width.max(1.),
    );
    job.wrap.max_rows = 80;
    job.wrap.break_anywhere = true;
    let line = p.layout_job(job);
    p.galley(at, line.clone(), color);
    line
}
fn file_at(galley: &Galley, pos: Vec2) -> Option<&str> {
    if !galley.rect.contains(pos.to_pos2()) {
        return None;
    }
    let i = galley.cursor_from_pos(pos).index;
    let text = galley.text();
    let (offset, _) = text.char_indices().nth(i)?;
    let start = text[..offset].rfind('\n').map_or(0, |n| n + 1);
    let line = text[start..].split('\n').next()?;
    crate::session::links::shared_reference(line, offset - start)
}
impl Duo {
    pub fn shared(&self) -> bool {
        self.lan_link() && !self.host && self.approved && !self.share.personal
    }
    pub fn guest_canvas(
        &mut self,
        ui: &mut Ui,
        w: &Workspace,
        skin: &mut crate::Skin,
        blocked: bool,
    ) {
        let rect = ui.max_rect();
        let l = usize::from(w.prefs["locale"] == "en");
        if let Some(view) = &mut self.share.legacy_view
            && let Some(link) = &self.link
        {
            view.show(ui, link, self.allowed && self.connected, blocked, l);
            return;
        }
        let theme = if self.doc["palette"].is_string() {
            &self.doc
        } else {
            &w.prefs
        };
        let c = crate::controls::palette(theme);
        let edit = self.allowed && !self.share.terminals_only && !blocked;
        let page = self.share.surface.take_area();
        let manage = self.allowed && !blocked;
        if !manage || ui.input(|i| !i.focused || i.key_pressed(Key::Escape)) {
            self.share.drag = None;
        }
        let mut changes = None;
        let mut outgoing = None;
        let mut drop_on = None;
        let drop_pos = ui.input(|i| {
            if edit && !i.raw.dropped_files.is_empty() {
                i.pointer.latest_pos()
            } else {
                None
            }
        });
        let hud = Rect::from_center_size(rect.center_top() + vec2(0., 26.), vec2(240., 34.));
        let mut focused = false;
        let notes = self.doc["stickyNotes"]
            .as_array()
            .map_or(&[][..], |rows| &rows[..rows.len().min(128)]);
        let regions = self.doc["canvasRegions"]
            .as_array()
            .map_or(&[][..], |rows| &rows[..rows.len().min(32)]);
        let span = notes
            .iter()
            .chain(&self.share.cards)
            .chain(&self.share.resources.guest)
            .chain(regions)
            .filter_map(bounds)
            .fold(super::home::bounds(&self.doc), Rect::union);
        if self.share.origin.is_none() && span.is_positive() {
            self.share.zoom = ((rect.width() - 76.) / span.width())
                .min((rect.height() - 104.) / span.height())
                .clamp(0.2, 1.);
            self.share.origin = Some(rect.size() * 0.5 - span.center().to_vec2() * self.share.zoom);
        }
        let mut pan = self.share.origin.unwrap_or_default();
        let mut z = if self.share.zoom == 0. {
            1.
        } else {
            self.share.zoom.clamp(0.2, 1.35)
        };
        let canvas = ui.interact(
            rect,
            "guest-pan".into(),
            if blocked {
                Sense::hover()
            } else {
                Sense::click_and_drag()
            },
        );
        if !blocked {
            if let Some(delta) = crate::resize::drag_delta(&canvas) {
                pan += delta;
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing)
            } else if canvas.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
            if let Some(at) = ui
                .ctx()
                .pointer_hover_pos()
                .filter(|at| rect.contains(*at) && !page.is_some_and(|r| r.contains(*at)))
            {
                let factor = ui.input(|i| i.zoom_delta() * (i.smooth_scroll_delta.y * 0.002).exp());
                if factor.is_finite() && factor > 0. {
                    let new = (z * factor).clamp(0.2, 1.35);
                    let point = at - rect.min;
                    pan = point - (point - pan) * (new / z);
                    z = new;
                }
            }
            self.share.origin = Some(pan);
            self.share.zoom = z;
        }
        let origin = rect.min + pan;
        let place = |r: Rect| Rect::from_min_size(origin + r.min.to_vec2() * z, r.size() * z);
        let p = ui.painter().clone();
        if self.share.gallery.draw(
            &p,
            rect,
            &self.doc,
            blocked || crate::skin::motion_paused(ui),
        ) {
            self.share.background = None;
        } else if let Some((id, bytes)) = bundled(&self.doc) {
            if self.share.background.as_ref().is_none_or(|r| r.0 != id) {
                self.share.background = Some((id, crate::skin::Motion::new(bytes)));
            }
            let pause = blocked
                || self.doc["canvasBackgroundPaused"] == true
                || crate::skin::motion_paused(ui);
            let fit = if self.doc["canvasBackgroundFit"] == "contain" {
                "contain"
            } else {
                "cover"
            };
            p.rect_filled(rect, 0., crate::appearance::surface(&self.doc).0);
            if let Some((_, motion)) = &mut self.share.background {
                motion.custom(&p, rect, &json!({"fit":fit}), pause, 1., None);
            }
        } else {
            self.share.background = None;
            if self.doc.is_object() {
                crate::appearance::canvas(&p, rect, &self.doc);
            } else {
                p.rect_filled(rect, 0., c.rail);
            }
        }
        if let Some(action) = self.share.home(ui, &self.doc, skin, origin, z, l)
            && !blocked
        {
            match action {
                super::home::Action::Panel => {
                    self.share.from_home = None;
                    self.open = true;
                }
                super::home::Action::Launch(kind) => {
                    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                    let browsing = kind == 41
                        && edit
                        && self.link.as_ref().is_some_and(|link| {
                            self.share.navigation.open_from_home(link, self.grant)
                        });
                    #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
                    let browsing = false;
                    if !browsing {
                        self.share.from_home = Some(kind);
                        self.open = true;
                    }
                }
                super::home::Action::Session(id, area) => {
                    self.share.active = id;
                    let zoom = ((rect.width() - 72.) / area.width())
                        .min((rect.height() - 116.) / area.height())
                        .clamp(0.2, 1.);
                    self.share.zoom = zoom;
                    self.share.origin = Some(rect.size() * 0.5 - area.center().to_vec2() * zoom);
                }
            }
        }
        if edit {
            if canvas.secondary_clicked() {
                self.share.menu_at = canvas
                    .interact_pointer_pos()
                    .map(|pos| ((pos - origin) / z).to_pos2());
            }
            canvas.context_menu(|ui| {
                let Some(at) = self.share.menu_at else { return };
                let new_note = ui
                    .button(crate::settings::text("newStickyNote", l))
                    .clicked();
                let region = self.share.regions_allowed
                    && ui
                        .button(crate::settings::text("canvasMenuCreateRegion", l))
                        .clicked();
                if new_note || region {
                    if let Ok(id) = crate::pairing::id(16) {
                        let mut item =
                            json!({"id":format!("duo-{id}"),"position":{"x":at.x,"y":at.y}});
                        let key = if new_note {
                            item["size"] = json!({"width":300,"height":220});
                            item["text"] = json!("");
                            "stickyNotes"
                        } else {
                            item["size"] = json!({"width":880,"height":540});
                            item["title"] =
                                json!(crate::settings::text("canvasRegionDefaultName", l));
                            item["color"] = json!("#8EBFD8");
                            "canvasRegions"
                        };
                        changes = Some((key, Value::Null, item))
                    }
                    ui.close();
                }
            });
        }
        for area in regions {
            let Some(r) = display_rect(area, "canvasRegions", &self.share.drag)
                .map(place)
                .filter(|r| r.expand(30.).intersects(rect))
            else {
                continue;
            };
            let color = area["color"]
                .as_str()
                .and_then(|s| Color32::from_hex(s).ok())
                .unwrap_or(c.accent);
            p.rect_filled(r, 14., color.gamma_multiply(0.14));
            p.rect_stroke(r, 14., (1.5, color), StrokeKind::Inside);
            let header =
                Rect::from_min_size(r.left_top() - vec2(0., 28.), vec2(r.width().min(225.), 28.));
            p.rect_filled(header, 6., color);
            text(
                &p.with_clip_rect(header.intersect(rect)),
                header.min + vec2(9., 6.),
                &area["title"],
                fonts::strong(13.),
                crate::BASE,
                header.width() - 18.,
            );
            if edit && self.share.regions_allowed {
                manipulate(
                    ui,
                    &mut self.share.drag,
                    "canvasRegions",
                    area,
                    r,
                    header,
                    z,
                );
                let handle = ui.interact(
                    header,
                    Id::new(("duo-zone", area["id"].as_str())),
                    Sense::click(),
                );
                handle.context_menu(|ui| {
                    if ui
                        .button(crate::settings::text("deleteCanvasRegion", l))
                        .clicked()
                    {
                        changes = Some(("canvasRegions", area.clone(), Value::Null));
                        ui.close();
                    }
                });
            }
        }
        for row in &self.share.resources.guest {
            let key = match row["kind"].as_str() {
                Some("folder") => "fileCards",
                Some("image" | "text" | "material" | "media") => "material",
                _ => "",
            };
            let Some(area) = display_rect(row, key, &self.share.drag)
                .map(place)
                .filter(|r| r.intersects(rect))
            else {
                continue;
            };
            let (label, readable) = match row["kind"].as_str() {
                Some("folder") => (["Папка", "Folder"][l], true),
                Some("text") => (["Документ", "Document"][l], true),
                Some("image") => (["Изображение", "Image"][l], true),
                Some("media") => (["Медиафайл", "Media"][l], true),
                Some("browser") => (["Сайты браузера", "Browser sites"][l], false),
                Some("plugin") => (["Плагин", "Plugin"][l], false),
                _ => (["Материал", "Material"][l], false),
            };
            let pen = p.with_clip_rect(area.intersect(rect));
            pen.rect_filled(area, (14. * z) as u8, c.base);
            pen.rect_stroke(area, (14. * z) as u8, (1., c.muted), StrokeKind::Inside);
            let pad = 12. * z;
            pen.text(
                area.min + Vec2::splat(pad),
                Align2::LEFT_TOP,
                label,
                fonts::strong(16. * z),
                c.accent,
            );
            text(
                &pen,
                area.min + vec2(pad, 44. * z),
                &row["label"],
                fonts::strong(14. * z),
                c.fg,
                area.width() - 2. * pad,
            );
            let draggable = edit && self.share.resources.geometry && !key.is_empty();
            if row["kind"] == "browser"
                && !blocked
                && let Some(link) = &self.link
            {
                let view = area.shrink(pad).with_min_y(area.top() + 74. * z);
                let view = if edit {
                    self.share.navigation.show(ui, view, link, self.grant, l)
                } else {
                    view
                };
                self.share.surface.show(ui, view, link, edit, self.grant, l);
            }
            if row["kind"] == "plugin"
                && edit
                && let Some(link) = &self.link
            {
                let view = area.shrink(pad).with_min_y(area.top() + 74. * z);
                self.share.service.show(ui, view, link, row, self.grant, l);
            }
            let header = area.with_max_y(area.top() + 36. * z);
            if draggable {
                manipulate(ui, &mut self.share.drag, key, row, area, header, z);
            }
            if readable && !blocked {
                let hit = ui
                    .interact(
                        if draggable {
                            area.with_min_y(header.bottom())
                        } else {
                            area
                        },
                        Id::new(("duo-resource", row["kind"].as_str(), row["id"].as_str())),
                        Sense::click(),
                    )
                    .on_hover_text(["Открыть для чтения", "Open read-only"][l]);
                if hit.clicked()
                    && let Some(link) = &self.link
                {
                    self.open = true;
                    if let Err(e) = self.share.folders.guest.open_resource(link, row) {
                        self.message = e;
                    }
                }
            }
        }
        if !span.is_positive() {
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                [
                    "На общем холсте пока нет карточек",
                    "No cards on the shared canvas yet",
                ][l],
                fonts::strong(15.),
                c.muted,
            );
        }
        for (note, row) in notes
            .iter()
            .map(|v| (true, v))
            .chain(self.share.cards.iter().map(|v| (false, v)))
        {
            let bounds = if note {
                display_rect(row, "stickyNotes", &self.share.drag)
            } else {
                display_rect(row, "terminal", &self.share.drag)
            };
            let Some(r) = bounds.map(place).filter(|r| r.intersects(rect)) else {
                continue;
            };
            if drop_pos.is_some_and(|p| r.contains(p)) {
                drop_on = None;
            }
            let pad = (12. * z).max(3.);
            let pen = p.with_clip_rect(rect.intersect(r));
            if note {
                let header = r.with_max_y(r.top() + crate::notes::HEADER * z);
                let id = Id::new(("guest-note", row["id"].as_str()));
                let (content, closed) = crate::notes::surface(ui, r, header, z, id, theme, edit);
                if closed {
                    changes = Some(("stickyNotes", row.clone(), Value::Null))
                }
                if edit {
                    manipulate(
                        ui,
                        &mut self.share.drag,
                        "stickyNotes",
                        row,
                        r,
                        header.with_max_x(header.right() - 38. * z),
                        z,
                    )
                }
                if content.is_positive() {
                    let copy = pen.with_clip_rect(content.intersect(rect));
                    let value = row["text"].as_str().unwrap_or_default();
                    if value.is_empty() {
                        copy.text(
                            content.min,
                            Align2::LEFT_TOP,
                            crate::settings::text("stickyNotePlaceholder", l),
                            crate::notes::font(z),
                            crate::notes::colors(theme).1.gamma_multiply(0.63),
                        );
                    } else {
                        text(
                            &copy,
                            content.min,
                            &row["text"],
                            crate::notes::font(z),
                            crate::notes::colors(theme).1,
                            content.width(),
                        );
                    }
                }
            } else {
                pen.rect_filled(r, (14. * z) as u8, c.base);
                pen.rect_stroke(r, (14. * z) as u8, (1., c.muted), StrokeKind::Inside);
                let head = (42. * z).max(12.);
                let title = manage::caption(row, l);
                let title = title.as_str();
                let kind = crate::APPS
                    .iter()
                    .position(|name| {
                        row["provider"]
                            .as_str()
                            .is_some_and(|v| v.eq_ignore_ascii_case(name))
                    })
                    .filter(|i| crate::agents::KINDS.contains(i))
                    .unwrap_or(0);
                let can_change = manage && row["control"] == true;
                if can_change {
                    manipulate(
                        ui,
                        &mut self.share.drag,
                        "terminal",
                        row,
                        r,
                        r.with_max_y(r.top() + head),
                        z,
                    )
                }
                if z < 0.5 {
                    crate::card_summary::draw(
                        &pen,
                        skin,
                        (kind, row["status"].as_str().unwrap_or("idle")),
                        r,
                        z,
                        l,
                        title,
                    );
                } else {
                    let line = crate::card_summary::line(
                        &pen,
                        title,
                        fonts::strong(16. * z),
                        c.fg,
                        r.width() - 2. * pad,
                        0.,
                    );
                    pen.galley(r.min + Vec2::splat(pad), line, c.fg);
                    let content = r.min + vec2(pad, head);
                    let body = terminal::draw(
                        &pen,
                        content,
                        row,
                        fonts::code(14. * z),
                        c.fg,
                        r.width() - 2. * pad,
                    );
                    if can_change && row["running"] == true {
                        let terminal_id = row["id"].as_str().unwrap_or_default();
                        let area = r.with_min_y(r.top() + head);
                        let response = ui
                            .interact(
                                area,
                                Id::new(("duo-pty", terminal_id, self.grant)),
                                Sense::click(),
                            )
                            .on_hover_cursor(CursorIcon::Text);
                        if drop_pos.is_some_and(|p| !hud.contains(p) && area.contains(p))
                            && ui.rect_contains_pointer(area)
                        {
                            drop_on = Some(terminal_id.to_owned());
                        }
                        if edit
                            && response.hovered()
                            && ui.input(|i| i.modifiers.command)
                            && let Some(reference) = ui
                                .input(|i| i.pointer.hover_pos())
                                .and_then(|p| file_at(&body, p - content))
                        {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            if response.clicked() {
                                outgoing = Some(
                                    json!({"action":"file-open","cardId":terminal_id,"text":reference,"grant":self.grant}),
                                );
                                continue;
                            }
                        }
                        if response.clicked() {
                            response.request_focus();
                            self.share.composing.clear();
                            outgoing = Some(json!({"action":"focus","cardId":terminal_id}));
                        }
                        if response.has_focus() && ui.input(|i| i.focused) {
                            focused = true;
                            pen.rect_stroke(r, (14. * z) as u8, (2., c.accent), StrokeKind::Inside);
                            let mut value = String::new();
                            let mode = alacritty_terminal::term::TermMode::BRACKETED_PASTE;
                            ui.input(|i| {
                                crate::screen::keyboard_events(
                                    &i.events,
                                    mode,
                                    &mut self.share.composing,
                                    &mut value,
                                )
                            });
                            if !value.is_empty() {
                                if value.encode_utf16().count() > 4096 {
                                    self.message=["Слишком длинный ввод. За раз можно отправить до 4096 символов.","Input exceeds the 4096 character limit."][l].into();
                                    self.open = true;
                                } else {
                                    outgoing = Some(
                                        json!({"action":"input","cardId":terminal_id,"text":value,"grant":self.grant}),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            if !blocked
                && (note || z < 0.5 || row["control"] != true || row["running"] != true)
                && ui
                    .interact(
                        r,
                        Id::new(("duo-row", note, row["id"].as_str())),
                        Sense::click(),
                    )
                    .double_clicked()
            {
                if note && self.allowed {
                    self.draft = Some((
                        row.clone(),
                        row["text"].as_str().unwrap_or_default().to_owned(),
                    ))
                }
                self.open = true;
            }
        }
        if let Some(card) = drop_on {
            let paths = ui.input(|s| {
                s.raw
                    .dropped_files
                    .iter()
                    .take(9)
                    .filter_map(|f| f.path.clone())
                    .collect()
            });
            if let Err(message) = self.drop_files(ui.ctx(), card, paths) {
                self.message = message;
                self.open = true;
            }
        }
        if !blocked && let Some(transfer) = &self.dropping {
            transfer.progress(ui, rect, l);
        }
        if !focused {
            self.share.composing.clear()
        }
        if ui.input(|i| i.pointer.primary_released())
            && let Some(d) = self.share.drag.take()
        {
            let after = d.after();
            if d.key == "material" {
                outgoing = Some(
                    json!({"action":"resource","channel":"materials:set-bounds","args":[d.start["id"],
                    {"position":after["position"],"size":after["size"]}],"grant":self.grant}),
                );
            } else if d.key == "terminal" {
                outgoing = Some(
                    json!({"action":"bounds","cardId":d.start["id"],"bounds":{"position":after["position"],"size":after["size"]},"grant":self.grant}),
                );
                self.share.last_drag = None;
            } else {
                changes = Some((d.key, d.start, after))
            }
        } else if !ui.input(|i| i.pointer.primary_down()) {
            self.share.drag = None;
        } else if let Some(d) = &self.share.drag
            && d.key == "terminal"
            && self
                .share
                .last_drag
                .is_none_or(|v| v.elapsed() >= Duration::from_millis(80))
        {
            self.share.last_drag = Some(Instant::now());
            outgoing = Some(
                json!({"action":"drag","active":true,"cardId":d.start["id"],"x":d.bounds.left(),"y":d.bounds.top(),"grant":self.grant}),
            );
        }
        if let Some(message) = outgoing
            && let Some(link) = &self.link
            && let Err(e) = link.send(message)
        {
            self.message = e;
            self.open = true;
        }
        if let Some((key, before, after)) = changes
            && let Err(e) = self.submit_object(key, &before, &after)
        {
            self.message = e;
            self.open = true
        }
        if !blocked && !self.share.terminals_only {
            let area = super::home::bounds(&self.doc);
            if area.is_positive()
                && ui
                    .put(
                        Rect::from_min_size(rect.left_bottom() + vec2(16., -54.), vec2(76., 36.)),
                        Button::new("Home").fill(c.base),
                    )
                    .clicked()
            {
                self.share.zoom = ((rect.width() - 72.) / area.width())
                    .min((rect.height() - 116.) / area.height())
                    .clamp(0.2, 1.);
                self.share.origin =
                    Some(rect.size() * 0.5 - area.center().to_vec2() * self.share.zoom);
            }
        }
        if !blocked {
            if ui
                .put(
                    hud,
                    crate::controls::action(
                        ["Duo  ·  Общий холст", "Duo  ·  Shared canvas"][l],
                        c.accent,
                    ),
                )
                .clicked()
            {
                self.open = true
            }
            if self.open {
                return;
            }
            self.cursors_on_canvas(ui, w, origin, z);
        }
    }
}
#[test]
fn terminal_link_hit_testing_maps_unicode_and_wrapped_lines() {
    let ctx = Context::default();
    let source = "Данные\nfrom src/abc.rs:12:4\nhttp://example.invalid/file.txt";
    let _ = ctx.run(RawInput::default(), |ctx| {
        CentralPanel::default().show(ctx, |ui| {
            let layout = text(
                ui.painter(),
                Pos2::ZERO,
                &json!(source),
                FontId::monospace(14.),
                Color32::WHITE,
                108.,
            );
            let at = |needle: &str| {
                let index = source[..source.find(needle).unwrap()].chars().count();
                layout
                    .pos_from_cursor(text::CCursor::new(index))
                    .center()
                    .to_vec2()
            };
            assert_eq!(file_at(&layout, at("abc")), Some("src/abc.rs:12:4"));
            assert!(file_at(&layout, at("example")).is_none());
            assert!(file_at(&layout, vec2(-1., 10.)).is_none());
        });
    });
}

#[test]
fn guest_geometry_is_bounded() {
    let mut row = json!({"position":{"x":-11,"y":7},"size":{"width":300,"height":220}});
    assert_eq!(bounds(&row).unwrap().min, pos2(-11., 7.));
    row["size"]["width"] = json!(1e30);
    assert!(bounds(&row).is_none());
    row["size"]["width"] = json!(0);
    assert!(bounds(&row).is_none());
}

#[test]
fn guest_movement_resize_and_revoke_only_send_the_final_change() {
    use eframe::egui::Event;
    let (link, requests) = Link::recorder();
    let mut duo = Duo {
        connected: true,
        approved: true,
        link: Some(link),
        allowed: true,
        grant: 21,
        doc: json!({"stickyNotes":[{"id":"one","text":"shared","position":{"x":200,"y":180},"size":{"width":300,"height":220}}],
            "canvasRegions":[{"id":"region","title":"Area","color":"#778899","position":{"x":140,"y":125},"size":{"width":550,"height":355}}]}),
        ..Default::default()
    };
    duo.share.origin = Some(Vec2::ZERO);
    duo.share.zoom = 1.;
    duo.share.regions_allowed = true;
    let ctx = Context::default();
    let w = Workspace::default();
    fonts::apply(&ctx, &w.prefs);
    let mut skin = crate::Skin::new(&ctx);
    let mut time = 0.;
    let mut frame = |d: &mut Duo, events: Vec<Event>| {
        time += 0.05;
        let raw = RawInput {
            time: Some(time),
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 600.))),
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ctx, |ui| d.guest_canvas(ui, &w, &mut skin, false));
        });
    };
    let mut drag = |d: &mut Duo, from: Pos2, revoke: bool| {
        let end = from + vec2(57., 38.);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        frame(d, vec![]);
        frame(d, vec![Event::PointerMoved(from)]);
        frame(d, vec![button(from, true)]);
        frame(d, vec![Event::PointerMoved(end)]);
        assert!(d.share.drag.is_some());
        assert!(!requests.try_iter().any(|v| v["action"] == "document-edit"));
        if revoke {
            d.allowed = false
        }
        frame(d, vec![button(end, false)]);
        requests.try_iter().find(|v| v["action"] == "document-edit")
    };
    let moved = drag(&mut duo, pos2(314., 203.), false).unwrap();
    assert_eq!(moved["grant"], 21);
    assert_eq!(
        moved["ops"][0]["after"]["position"]["x"].as_f64(),
        Some(257.)
    );
    assert_eq!(moved["ops"][0]["fields"], json!(["position"]));
    let resized = drag(&mut duo, pos2(500., 400.), false).unwrap();
    assert_eq!(
        resized["ops"][0]["after"]["size"]["height"].as_f64(),
        Some(258.)
    );
    assert_eq!(resized["ops"][0]["fields"], json!(["size"]));
    let zone = drag(&mut duo, pos2(162., 113.), false).unwrap();
    assert_eq!(zone["ops"][0]["key"], "canvasRegions");
    assert!(drag(&mut duo, pos2(318., 203.), true).is_none());
    assert!(w.cards.is_empty());
}

#[test]
fn remote_terminal_takes_input_only_after_focus_and_with_live_control() {
    use eframe::egui::Event;
    let (link, requests) = Link::recorder();
    let mut d = Duo {
        connected: true,
        approved: true,
        allowed: true,
        grant: 3,
        link: Some(link),
        ..Default::default()
    };
    d.share.origin = Some(Vec2::ZERO);
    d.share.zoom = 1.;
    d.share.cards = vec![
        json!({"id":"guest-tty","provider":"codex","title":"Long title 你好","text":"fixture","control":true,"running":true,"position":{"x":70,"y":90},"size":{"width":620,"height":350}}),
    ];
    let ctx = Context::default();
    let w = Workspace::default();
    fonts::apply(&ctx, &w.prefs);
    let mut skin = crate::Skin::new(&ctx);
    let mut frame = |d: &mut Duo, events: Vec<Event>, blocked: bool| {
        let raw = RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(880., 570.))),
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ctx, |ui| d.guest_canvas(ui, &w, &mut skin, blocked));
        });
        requests.try_iter().collect::<Vec<_>>()
    };
    let pos = pos2(200., 207.);
    let press = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let typing = || vec![Event::Text("Привет 你好".into())];
    let input = |v: &Value| v["action"] == "input";
    assert!(!frame(&mut d, typing(), false).iter().any(input));
    frame(&mut d, vec![Event::PointerMoved(pos)], false);
    frame(&mut d, vec![press(pos, true)], false);
    assert!(
        frame(&mut d, vec![press(pos, false)], false)
            .iter()
            .any(|v| v["action"] == "focus")
    );
    let messages = frame(&mut d, typing(), false);
    let event = messages.iter().find(|v| input(v)).unwrap();
    assert_eq!(event["grant"], 3);
    assert_eq!(event["text"], "Привет 你好");
    assert!(!frame(&mut d, typing(), true).iter().any(input));
    d.accept_snapshot(json!({"manage":false,"grant":4,"partial":true}));
    assert!(!frame(&mut d, typing(), false).iter().any(input));
    assert!(w.cards.is_empty());
    d.allowed = true;
    d.share.cards[0]["control"] = json!(true);
    let from = pos2(300., 110.);
    let to = from + vec2(81., 45.);
    frame(&mut d, vec![Event::PointerMoved(from)], false);
    assert!(
        !frame(&mut d, vec![press(from, true)], false)
            .iter()
            .any(|v| v["action"] == "drag")
    );
    assert!(
        frame(&mut d, vec![Event::PointerMoved(to)], false)
            .iter()
            .any(|v| v["action"] == "drag")
    );
    let actions = frame(&mut d, vec![press(to, false)], false);
    let msg = actions.iter().find(|v| v["action"] == "bounds").unwrap();
    assert_eq!(msg["bounds"]["position"]["x"].as_f64(), Some(151.));
    assert_eq!(msg["grant"], 4);
    assert_eq!(msg["cardId"], "guest-tty");
}

#[test]
fn drop_only_goes_to_the_visible_controlled_terminal() {
    use eframe::egui::{DroppedFile, Event};
    let (link, _requests) = Link::recorder();
    let mut d = Duo {
        connected: true,
        approved: true,
        allowed: true,
        grant: 6,
        link: Some(link),
        ..Default::default()
    };
    d.share.origin = Some(Vec2::ZERO);
    d.share.zoom = 1.;
    let position = pos2(180., 174.);
    let row = json!({"id":"tty","running":true,"control":true,"size":{"width":640,"height":420},"position":{"x":60,"y":50}});
    d.share.cards = vec![row.clone()];
    let ctx = Context::default();
    let w = Workspace::default();
    fonts::apply(&ctx, &w.prefs);
    let mut skin = crate::Skin::new(&ctx);
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("explicit drop ' demo.txt");
    std::fs::write(&path, b"test").unwrap();
    let mut frame = |d: &mut Duo, pos: Pos2, drop: bool, blocked: bool| {
        let input = RawInput {
            events: vec![Event::PointerMoved(pos)],
            dropped_files: if drop {
                vec![DroppedFile {
                    path: Some(path.clone()),
                    ..Default::default()
                }]
            } else {
                vec![]
            },
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(920., 600.))),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ctx, |ui| d.guest_canvas(ui, &w, &mut skin, blocked));
        });
    };
    frame(&mut d, position, false, false);
    frame(&mut d, position, true, true);
    assert!(d.dropping.is_none());
    frame(&mut d, pos2(180., 68.), true, false);
    assert!(d.dropping.is_none());
    let mut overlay = row;
    overlay["id"] = json!("read-only");
    overlay["control"] = json!(false);
    d.share.cards.push(overlay);
    frame(&mut d, position, true, false);
    assert!(
        d.dropping.is_none(),
        "drop went through a read-only terminal"
    );
    d.share.cards.pop();
    frame(&mut d, position, true, false);
    assert!(d.dropping.is_some());
    d.accept_snapshot(json!({"partial":true,"manage":false,"grant":7}));
    d.poll_upload();
    assert!(d.dropping.is_none());
}

#[test]
fn bundled_canvas_wallpaper_requires_selection_and_never_opens_an_external_pack() {
    let mut w = Workspace::default();
    let mut host = Duo {
        host: true,
        approved: true,
        connected: true,
        ..Default::default()
    };
    w.prefs["canvasBackground"] = json!("sakura");
    w.prefs["canvasBackgroundPaused"] = json!(true);
    w.prefs["canvasBackgroundFit"] = json!("contain");
    let first = host.snapshot(&w, false).unwrap();
    assert!(first["document"]["settings"]["canvasBackground"].is_null());
    host.share.resources.background = Some("sakura");
    let shared = host.snapshot(&w, false).unwrap();
    assert_ne!(shared["documentVersion"], first["documentVersion"]);
    let settings = &shared["document"]["settings"];
    assert_eq!(settings["canvasBackground"], "sakura");
    assert_eq!(settings["canvasBackgroundPaused"], true);
    assert_eq!(settings["canvasBackgroundFit"], "contain");
    assert!(!bundled(settings).unwrap().1.is_empty());
    for item in [
        "rust-art:private",
        "wallpaper:private",
        "pixel:private",
        "file:///private",
        "../private",
    ] {
        w.prefs["canvasBackground"] = json!(item);
        assert!(bundled(&w.prefs).is_none());
        let value = host.snapshot(&w, false).unwrap();
        assert!(!value["document"].to_string().contains("private"));
        assert!(host.share.resources.background.is_none());
    }
    w.prefs["canvasBackground"] = json!("sakura");
    assert!(
        host.snapshot(&w, false).unwrap()["document"]["settings"]["canvasBackground"].is_null()
    );
}
