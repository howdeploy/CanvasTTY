use super::*;
use crate::skin::glyph;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const GROUPS: [(&str, [&str; 2]); 15] = [
    ("favorites", ["Избранное", "Favorites"]),
    ("deleted", ["Удалённые", "Deleted"]),
    ("all", ["Все", "All"]),
    ("scenes", ["Сцены", "Scenes"]),
    ("ui", ["Интерфейсы", "UI"]),
    ("data", ["Данные", "Data"]),
    ("type", ["Типографика", "Typography"]),
    ("shapes", ["Фигуры", "Shapes"]),
    ("space", ["Космос", "Space"]),
    ("physics", ["Физика", "Physics"]),
    ("nature", ["Природа", "Nature"]),
    ("creatures", ["Существа", "Creatures"]),
    ("objects", ["Предметы", "Objects"]),
    ("generative", ["Генеративная графика", "Generative"]),
    ("effects", ["Эффекты", "Effects"]),
];

#[derive(Default)]
pub(super) struct Gallery {
    posters: HashMap<&'static str, Option<Motion>>,
    hover: Option<(&'static str, Instant)>,
    playing: Option<Motion>,
    scroll: Option<Instant>,
    last_pos: Option<Pos2>,
}
fn belongs(piece: &catalog::Piece, group: &str, p: &Value) -> bool {
    let hidden = has(p, HIDDEN, &piece.id);
    match group {
        "deleted" => hidden,
        "favorites" => !hidden && has(p, STAR, &piece.id),
        "all" => !hidden,
        other => !hidden && piece.category == other,
    }
}
fn matches(piece: &catalog::Piece, query: &str) -> bool {
    query.is_empty()
        || piece.id.contains(query)
        || piece.name.to_lowercase().contains(query)
        || piece.ru.to_lowercase().contains(query)
        || piece.note.to_lowercase().contains(query)
}
fn icon(ui: &Ui, id: &str, r: Rect, symbol: &str, label: &str, accent: Color32) -> bool {
    let button = ui
        .interact(r, ui.id().with((id, symbol)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label);
    button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    ui.painter()
        .rect_filled(r, 6., Color32::from_black_alpha(213));
    ui.painter().rect_stroke(
        r,
        6.,
        (
            1.,
            if button.hovered() || button.has_focus() {
                accent
            } else {
                Color32::from_white_alpha(58)
            },
        ),
        StrokeKind::Inside,
    );
    glyph(ui.painter(), r.center(), symbol, 15., accent);
    button.clicked()
}
impl Editor {
    pub(crate) fn gallery(&mut self, ui: &mut Ui, p: &mut Value, l: usize) -> bool {
        let c = controls::palette(p);
        let active = self.scope.map_or(&*p, |id| for_card(p, id));
        let mut a = appearance(active);
        let current = a[BG].as_str().unwrap_or("none").to_owned();
        let paused = a["terminalBackgroundPaused"] == true || ui.ctx().style().animation_time == 0.;
        let mut changed = false;
        let mut replace = None;
        if self.category.is_empty() {
            self.category = catalog::terminals()
                .iter()
                .find(|e| e.id == current)
                .map_or("scenes", |e| e.category.as_str())
                .to_owned();
        }
        let groups = GROUPS.map(|(key, name)| {
            let count = catalog::terminals()
                .iter()
                .filter(|piece| belongs(piece, key, p))
                .count();
            (key, format!("{} · {count}", name[l]))
        });
        ui.strong(["Каталог фонов", "Background catalog"][l]);
        self.downloads.header(ui, l, c);
        ui.weak(["Выберите категорию. Наведите курсор на карточку для анимации, нажмите, чтобы выбрать фон.","Choose a category. Hover or focus a scene for animation, click to select."][l]);
        ui.horizontal_wrapped(|ui| {
            let width = ui.available_width();
            let split = if width < 355. { width } else { width * 0.44 };
            ComboBox::from_id_salt("gallery-group")
                .width(split)
                .selected_text(
                    groups
                        .iter()
                        .find(|(k, _)| *k == self.category)
                        .map_or("", |(_, s)| s.as_str()),
                )
                .show_ui(ui, |ui| {
                    for (tag, title) in groups {
                        ui.selectable_value(&mut self.category, tag.into(), title);
                    }
                });
            ui.add(
                controls::entry(
                    &mut self.search,
                    ["Поиск в категории", "Search this category"][l],
                )
                .char_limit(80)
                .desired_width(if width < 355. {
                    (width - 22.).max(60.)
                } else {
                    (width - split - 34.).max(60.)
                }),
            )
            .on_hover_text(["Поиск фона", "Search backgrounds"][l]);
        });
        ui.horizontal_wrapped(|ui| {
            if self.category == "deleted" {
                if ui.button(["Восстановить все", "Restore all"][l]).clicked() {
                    p[HIDDEN] = json!([]);
                    changed = true;
                }
            } else {
                if ui
                    .add(Button::new(["Без фона", "No background"][l]).selected(current == "none"))
                    .clicked()
                {
                    replace = Some("none")
                }
                if ui
                    .add_enabled(
                        has_any(p),
                        Button::new(["Отключить всем", "Disable for all"][l]),
                    )
                    .clicked()
                {
                    disable_all(p);
                    changed = true;
                }
            }
        });
        let q = self.search.trim().to_lowercase();
        let items = catalog::terminals()
            .iter()
            .filter(|e| belongs(e, &self.category, p) && matches(e, &q))
            .collect::<Vec<_>>();
        if items.is_empty() {
            ui.weak(["Здесь пока нет фонов", "No backgrounds here"][l]);
        }
        let g = &mut self.gallery;
        let top = ui.cursor().min;
        if g.last_pos
            .replace(top)
            .is_some_and(|v| v.distance(top) > 0.5)
        {
            g.scroll = Some(Instant::now())
        }
        let stopped = paused
            || g.scroll
                .is_some_and(|time| time.elapsed() < Duration::from_millis(150));
        if stopped && !paused {
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }
        let mut hover = false;
        let gap = 7.;
        let columns = (((ui.available_width() + gap) / (119.6 + gap)) as usize).clamp(1, 8);
        let width = (ui.available_width() - gap * (columns - 1) as f32) / columns as f32;
        let height = (width - 12.) * 0.5 + 66.;
        let mut visible = vec![];
        for row in items.chunks(columns) {
            let (line, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            if !ui.is_rect_visible(line) {
                continue;
            }
            for (n, item) in row.iter().enumerate() {
                let id = item.id.as_str();
                let tile = Rect::from_min_size(
                    line.min + vec2((width + gap) * n as f32, 0.),
                    vec2(width, height),
                );
                let image = tile.shrink(6.).with_max_y(tile.bottom() - 60.);
                let label = if l == 0 { &item.ru } else { &item.name };
                visible.push(id);
                let rect = ui.clip_rect().intersect(tile);
                let pen = ui.painter().with_clip_rect(rect);
                let response = ui.interact(tile, ui.id().with(id), Sense::click());
                let selected = id == current;
                let pointed = response.hovered() || response.has_focus();
                let hidden = self.category == "deleted";
                let available = id == "night-coast" || self.downloads.present(id);
                response.widget_info(|| {
                    WidgetInfo::selected(WidgetType::RadioButton, !hidden, selected, label)
                });
                pen.rect_filled(tile, 8., c.soft);
                if selected || pointed {
                    pen.rect_stroke(
                        tile,
                        8.,
                        (if selected { 2. } else { 1. }, c.accent),
                        StrokeKind::Inside,
                    );
                }
                pen.rect_filled(image, 6., controls::rgb(0x07090f));
                if pointed && !stopped && available {
                    hover = true;
                    if g.hover.is_none_or(|(name, _)| name != id) {
                        g.hover = Some((id, Instant::now()));
                        g.playing = None;
                    }
                    let elapsed = g.hover.unwrap().1.elapsed();
                    if elapsed < Duration::from_millis(200) {
                        ui.ctx()
                            .request_repaint_after(Duration::from_millis(200) - elapsed);
                    } else if g.playing.is_none() {
                        g.playing = if id == "night-coast" {
                            Some(Motion::new(include_bytes!("../assets/night-coast.webp")))
                        } else {
                            catalog::load(id, true).map(Motion::from_bytes)
                        };
                    }
                }
                let animation = if pointed && !stopped && available {
                    g.playing.as_mut()
                } else {
                    None
                };
                if let Some(scene) = animation {
                    scene.custom(&pen, image, &json!({"fit":"contain"}), false, 1., None)
                } else if let Some(poster) = g
                    .posters
                    .entry(id)
                    .or_insert_with(|| catalog::poster(id).map(Motion::from_bytes))
                    .as_mut()
                {
                    poster.custom(&pen, image, &json!({"fit":"contain"}), true, 1., None);
                } else {
                    pen.text(
                        image.center(),
                        Align2::CENTER_CENTER,
                        if available { "▶" } else { "…" },
                        fonts::code(11.),
                        c.muted,
                    );
                }
                let mut job = text::LayoutJob::simple(
                    label.clone(),
                    fonts::strong(11.),
                    if selected {
                        c.fg
                    } else {
                        c.muted.lerp_to_gamma(c.fg, 0.28)
                    },
                    (width - 12.).max(1.),
                );
                job.wrap.max_rows = 2;
                job.wrap.break_anywhere = false;
                let galley = pen.layout_job(job);
                pen.galley(image.left_bottom() + vec2(0., 6.), galley, c.fg);
                let mut handled = false;
                {
                    let control = Rect::from_min_size(image.min + vec2(3., 3.), Vec2::splat(24.));
                    if !hidden {
                        let star = control.translate(vec2(image.width() - 30., 0.));
                        if icon(
                            ui,
                            id,
                            star,
                            "star",
                            ["Избранное", "Favorite"][l],
                            if has(p, STAR, id) {
                                Color32::from_rgb(255, 209, 102)
                            } else {
                                c.fg
                            },
                        ) {
                            mark(p, STAR, id);
                            changed = true;
                            handled = true;
                        }
                    }
                    if (hidden || ui.rect_contains_pointer(tile) || response.has_focus())
                        && icon(
                            ui,
                            id,
                            control,
                            if hidden { "undo-2" } else { "trash-2" },
                            if hidden {
                                ["Вернуть", "Restore"][l]
                            } else {
                                ["Убрать", "Hide"][l]
                            },
                            c.fg,
                        )
                    {
                        mark(p, HIDDEN, id);
                        changed = true;
                        handled = true;
                        if !hidden && selected {
                            replace = Some("none")
                        }
                    }
                }
                if !hidden {
                    self.downloads.footer(&pen, tile, id, l, c);
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() && !handled {
                        if available {
                            replace = Some(id)
                        } else {
                            self.downloads.start(ui.ctx(), Some(id));
                        }
                    }
                }
            }
        }
        if !hover {
            g.hover = None;
            g.playing = None;
        }
        g.posters.retain(|id, _| visible.contains(id));
        if let Some(id) = replace {
            a[BG] = json!(id);
            save(p, self.scope, a);
            changed = true
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_scene_names_and_search_are_available_in_both_languages() {
        assert_eq!(catalog::terminals().len(), 144);
        assert!(catalog::terminals().iter().all(|v| !v.ru.is_empty()));
        let mut p = settings::defaults();
        let first = catalog::terminals()
            .iter()
            .find(|v| v.id == "alpine-dawn")
            .unwrap();
        assert!(
            matches(first, "рассвет")
                && matches(first, "mountain lake")
                && matches(first, "alpine-dawn")
        );
        assert!(belongs(first, "scenes", &p));
        mark(&mut p, STAR, &first.id);
        assert!(belongs(first, "favorites", &p));
        mark(&mut p, HIDDEN, &first.id);
        assert!(!belongs(first, "favorites", &p) && belongs(first, "deleted", &p));
    }
}
