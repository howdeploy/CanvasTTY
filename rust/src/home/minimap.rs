use super::*;
use emath::GuiRounding;

#[derive(Clone, Copy)]
struct Drag {
    origin: Pos2,
    pan: Vec2,
    factor: f32,
    moved: bool,
}

impl Canvas {
    pub(super) fn minimap(&mut self, ui: &mut Ui, view: Rect, map: Rect) {
        let id = Id::new("map");
        let res = ui.interact(map, id, Sense::click_and_drag());
        let l = usize::from(self.w.prefs["locale"] == "en");
        res.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Button, true, settings::text("minimap", l))
        });
        let active = res.has_focus() || res.hovered();
        let p = ui.painter();
        if active {
            p.rect_filled(map, 12., Color32::from_black_alpha(9));
        }
        p.rect_stroke(
            map,
            12.,
            (1., Color32::from_white_alpha(if active { 82 } else { 31 })),
            StrokeKind::Inside,
        );
        if res.has_focus() {
            p.rect_stroke(
                map,
                12.,
                (2., controls::palette(&self.w.prefs).accent),
                StrokeKind::Outside,
            );
        }
        let scale = map.width() / 190.;
        let surface = map.shrink(9. * scale);
        p.rect_filled(surface, 7., Color32::from_white_alpha(9));
        let p = p.with_clip_rect(p.clip_rect().intersect(surface));
        let zoom = self.w.zoom;
        let pan = Vec2::from(self.w.pan);
        let viewport = Rect::from_min_size((-pan / zoom).to_pos2(), view.size() / zoom);
        let all = self.all().union(viewport);
        let ratio = ((surface.size() - Vec2::splat(16. * scale)) / all.size()).min_elem();
        let project = |r: Rect| {
            Rect::from_center_size(
                map.center() + (r.center() - all.center()) * ratio,
                r.size() * ratio,
            )
            .round_to_pixels(p.pixels_per_point())
        };
        let draw = |r: Rect, fill: Color32, line: Color32| {
            let r = project(r);
            if r.is_positive() {
                p.rect(r, 2., fill, (1., line), StrokeKind::Inside);
            }
            r
        };
        for region in self.w.prefs["canvasRegions"]
            .as_array()
            .into_iter()
            .flatten()
            .take(32)
        {
            if let Some(r) = regions::rect(region) {
                let color = regions::color(region);
                draw(
                    r,
                    color.gamma_multiply(0.25),
                    color.lerp_to_gamma(WHITE, 0.28),
                );
            }
        }
        let home = controls::rgb(0xb8cf99);
        draw(
            placement::grid(&self.w.prefs),
            home.gamma_multiply(0.17),
            home.gamma_multiply(0.82),
        );
        for card in &self.w.cards {
            let color = if card.material.is_some() {
                controls::palette(&self.w.prefs).accent
            } else {
                match card.kind {
                    NOTE => controls::rgb(0xf0c667),
                    BROWSER => Color32::from_rgba_unmultiplied(156, 199, 220, 240),
                    _ => Color32::from_rgba_unmultiplied(248, 247, 241, 209),
                }
            };
            let r = draw(card.rect(), color.gamma_multiply(0.25), color);
            let icon = (r.size().min_elem() - 4. * scale).min(16. * scale);
            if icon >= 8. * scale && card.material.is_none() {
                match card.kind {
                    0 => glyph(&p, r.center(), "terminal", icon, WHITE),
                    NOTE | BROWSER | FILES => {}
                    _ => self.skin.provider(&p, card.kind, r.center(), icon),
                }
            }
        }
        let plugin = Color32::from_rgba_unmultiplied(213, 162, 201, 230);
        for (_, r) in plugins::layers(&self.w.prefs) {
            draw(r, plugin.gamma_multiply(0.25), plugin);
        }
        let r = project(viewport);
        p.rect_stroke(
            r,
            3.,
            (1., Color32::from_rgba_unmultiplied(31, 32, 42, 133)),
            StrokeKind::Outside,
        );
        p.rect(
            r,
            3.,
            Color32::from_white_alpha(11),
            (2., WHITE),
            StrokeKind::Inside,
        );

        let drag = self.w.prefs["minimapInteractionMode"] == "drag";
        let down =
            res.is_pointer_button_down_on() && ui.input(|i| i.focused && i.pointer.primary_down());
        let mut next = pan;
        if drag && down {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        } else if res.hovered() {
            ui.ctx().set_cursor_icon(if drag {
                CursorIcon::Grab
            } else {
                CursorIcon::Crosshair
            });
        }
        if down
            && let Some(pos) = res.interact_pointer_pos()
            && !self.modal()
            && self.menu.is_none()
        {
            let first = ui.input(|i| i.pointer.button_pressed(PointerButton::Primary));
            if first && drag {
                // Freeze the projection until release, even if the viewport expands the world.
                ui.data_mut(|d| {
                    d.insert_temp(
                        id,
                        Drag {
                            origin: pos,
                            pan,
                            factor: zoom / ratio,
                            moved: false,
                        },
                    )
                });
            } else if first {
                let target = all.center() + (surface.clamp(pos) - map.center()) / ratio;
                next = view.size() * 0.5 - target.to_vec2() * zoom;
            } else if drag && let Some(mut start) = ui.data(|d| d.get_temp::<Drag>(id)) {
                let delta = pos - start.origin;
                if start.moved || delta.abs().max_elem() > 3. {
                    if !start.moved {
                        start.moved = true;
                        ui.data_mut(|d| d.insert_temp(id, start));
                    }
                    next = start.pan + delta * start.factor;
                }
            }
        } else {
            ui.data_mut(|d| d.remove::<Drag>(id));
        }
        if res.has_focus() && self.menu.is_none() && !self.modal() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                )
            });
            ui.input_mut(|i| {
                let step = if i.modifiers.shift { 180. } else { 72. };
                for (key, direction) in [
                    (Key::ArrowLeft, Vec2::RIGHT),
                    (Key::ArrowRight, Vec2::LEFT),
                    (Key::ArrowUp, Vec2::DOWN),
                    (Key::ArrowDown, Vec2::UP),
                ] {
                    if i.consume_key(i.modifiers, key) {
                        next += direction * step;
                    }
                }
            });
        }
        if next != pan && next.is_finite() {
            self.home_active = false;
            self.w.pan = next.into();
            self.changed(ui.ctx());
        }
    }
}
