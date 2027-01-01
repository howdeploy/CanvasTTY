use crate::{Canvas, fonts};
use eframe::egui::*;
use serde_json::{Value, json};

pub(crate) fn rect(r: &Value) -> Option<Rect> {
    let number = |field: &str, k: &str| {
        r[field][k]
            .as_f64()
            .filter(|a| a.abs() <= 1e7)
            .map(|n| n as f32)
    };
    Some(Rect::from_min_size(
        pos2(number("position", "x")?, number("position", "y")?),
        vec2(
            number("size", "width")?.clamp(360., 16000.),
            number("size", "height")?.clamp(240., 12000.),
        ),
    ))
}
pub(crate) fn color(item: &Value) -> Color32 {
    item["color"]
        .as_str()
        .and_then(|c| Color32::from_hex(c).ok())
        .unwrap_or(crate::ACCENT)
}
pub fn bounds(p: &Value) -> Rect {
    p["canvasRegions"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .filter_map(rect)
        .fold(Rect::NOTHING, Rect::union)
}
const COLORS: [&str; 6] = [
    "#B8CF99", "#9CC7DC", "#D5A2C9", "#E2C58F", "#AEB5D8", "#D9A69A",
];
const DEFAULT_SIZE: Vec2 = vec2(960., 600.);
const MIN: Vec2 = vec2(360., 240.);
const MAX: Vec2 = vec2(16000., 12000.);

// X candidates are the requested coordinate and every boundary of an excluded interval.
// For each X, sweep the occupied Y intervals once to find the closest free position.
fn nearest(area: Rect, size: Vec2, center: Pos2, obstacles: &[Rect], gap: f32) -> Option<Pos2> {
    if size.x > area.width() || size.y > area.height() {
        return None;
    }
    let max = (area.max - size).max(area.min);
    let start = (center - size * 0.5).clamp(area.min, max);
    let mut blocks: Vec<_> = obstacles
        .iter()
        .map(|r| r.expand(gap))
        .filter(|r| r.intersects(area))
        .collect();
    blocks.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let mut best = None;
    let mut distance = f32::INFINITY;
    for x in
        std::iter::once(start.x).chain(blocks.iter().flat_map(|r| [r.left() - size.x, r.right()]))
    {
        if x < area.min.x || x > max.x || (x - start.x).powi(2) >= distance {
            continue;
        }
        let mut y = area.min.y;
        let mut consider = |low: f32, high: f32| {
            if low <= high {
                let pos = pos2(x, start.y.clamp(low, high));
                let d = pos.distance_sq(start);
                if d < distance {
                    best = Some(pos);
                    distance = d;
                }
            }
        };
        for r in &blocks {
            if x >= r.right() || x + size.x <= r.left() {
                continue;
            }
            consider(y, (r.top() - size.y).min(max.y));
            y = y.max(r.bottom());
            if y > max.y {
                break;
            }
        }
        consider(y, max.y);
    }
    best
}

pub(crate) fn note_in_region(
    region: Rect,
    point: Pos2,
    size: Vec2,
    occupied: &[Rect],
) -> (Pos2, Vec2) {
    let inner = Rect::from_min_max(region.min + vec2(16., 60.), region.max - Vec2::splat(16.));
    let size = size.min(inner.size());
    let body = region.with_min_y(inner.top());
    for (area, dim, gap) in [
        (inner, size, 12.),
        (inner, size, 0.),
        (inner, crate::notes::MIN, 0.),
        (body, crate::notes::MIN, 0.),
    ] {
        if let Some(pos) = nearest(area, dim, point, occupied, gap) {
            return (pos, dim);
        }
    }
    // A full region cannot grow or move existing cards without changing their membership.
    (
        (point - size * 0.5).clamp(inner.min, (inner.max - size).max(inner.min)),
        size,
    )
}

pub(crate) struct Editor {
    at: Pos2,
    center: Pos2,
    previous: Option<Value>,
    title: String,
    color: String,
    first: bool,
}

impl Editor {
    pub(crate) fn center_menu(&mut self, at: Pos2) {
        self.at = at - vec2(150., 120.);
    }
    fn edit(at: Pos2, item: &Value) -> Self {
        Self {
            at,
            center: Pos2::ZERO,
            previous: Some(item.clone()),
            title: item["title"].as_str().unwrap_or_default().to_owned(),
            color: item["color"].as_str().unwrap_or(COLORS[0]).to_owned(),
            first: true,
        }
    }
    fn valid(&self) -> bool {
        let title = self.title.trim();
        !title.is_empty()
            && title.encode_utf16().count() <= 80
            && !title.chars().any(char::is_control)
    }
    fn commit(&self, rows: &mut Vec<Value>) -> bool {
        if !self.valid() {
            return false;
        }
        let title = self.title.trim();
        if let Some(old) = &self.previous {
            let Some(row) = rows.iter_mut().find(|r| r["id"] == old["id"]) else {
                return false;
            };
            if row["title"] != old["title"] || row["color"] != old["color"] {
                return false;
            }
            row["title"] = json!(title);
            row["color"] = json!(self.color);
        } else {
            if rows.len() >= 32 {
                return false;
            }
            let point = self.center - DEFAULT_SIZE * 0.5;
            rows.push(json!({"title":title,"id":format!("region-{}",chrono::Utc::now().timestamp_micros()),"color":self.color,
                "position":{"x":point.x,"y":point.y},"size":{"width":DEFAULT_SIZE.x,"height":DEFAULT_SIZE.y}}));
        }
        true
    }
}

pub(crate) fn swatches(ui: &mut Ui, selected: &str, l: usize) -> Option<&'static str> {
    let mut chosen = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        for color in COLORS {
            let active = selected.eq_ignore_ascii_case(color);
            let (r, res) = ui.allocate_exact_size(Vec2::splat(20.), Sense::click());
            let label = format!("{} {color}", crate::settings::text("canvasRegionColor", l));
            res.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, active, &label));
            let res = res
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(label);
            ui.painter()
                .rect_filled(r, 6., Color32::from_hex(color).unwrap());
            if active || res.hovered() || res.has_focus() {
                ui.painter().rect_stroke(
                    r.expand(2.),
                    7.,
                    (
                        1.5,
                        if active {
                            Color32::WHITE
                        } else {
                            ui.visuals().text_color()
                        },
                    ),
                    StrokeKind::Outside,
                );
            }
            if res.clicked() {
                chosen = Some(color);
            }
        }
    });
    chosen
}

// Keep the untouched edge fixed while fitting the moving edge to a neighbour or the grid.
fn resized(start: Rect, axis: Vec2, delta: Vec2, targets: Option<&[Rect]>) -> Rect {
    let raw = crate::resize::adjust(start, axis, delta, MIN, MAX);
    let Some(targets) = targets else { return raw };
    let mut shift = Vec2::ZERO;
    for i in 0..2 {
        if axis[i] == 0. {
            continue;
        }
        let moving = if axis[i] < 0. { raw.min[i] } else { raw.max[i] };
        let near = targets
            .iter()
            .flat_map(|r| [r.min[i], r.max[i]])
            .min_by(|a, b| (a - moving).abs().total_cmp(&(b - moving).abs()))
            .filter(|n| (n - moving).abs() <= 10.);
        shift[i] = near.unwrap_or_else(|| (moving / 10. + 0.5).floor() * 10.) - moving;
    }
    crate::resize::adjust(raw, axis, shift, MIN, MAX)
}

#[derive(Clone)]
struct Gesture {
    origin: Pos2,
    start: Rect,
    members: Vec<(u64, Rect)>,
}
impl Canvas {
    pub fn add_region(&mut self, at: Pos2) {
        let l = usize::from(self.w.prefs["locale"] == "en");
        self.region_edit = Some(Editor {
            at,
            center: ((at - self.origin) / self.w.zoom).to_pos2(),
            previous: None,
            title: crate::settings::text("canvasRegionDefaultName", l).into(),
            color: COLORS[0].into(),
            first: true,
        });
    }
    pub(crate) fn edit_region(&mut self, at: Pos2, index: usize) {
        if let Some(row) = self.w.prefs["canvasRegions"].get(index) {
            self.region_edit = Some(Editor::edit(at, row));
        }
    }
    pub(crate) fn region_editor(&mut self, ctx: &Context) {
        let Some(draft) = &mut self.region_edit else {
            return;
        };
        let colors = crate::controls::palette(&self.w.prefs);
        let l = usize::from(self.w.prefs["locale"] == "en");
        let t = |k: &'static str| crate::settings::text(k, l);
        let creating = draft.previous.is_none();
        let mut cancel = false;
        let mut apply = false;
        let id = Id::new("region-editor");
        let modal = Modal::new(id)
            .area(
                Area::new(id)
                    .fixed_pos(draft.at)
                    .order(Order::Foreground)
                    .kind(UiKind::Modal)
                    .constrain(true),
            )
            .backdrop_color(Color32::TRANSPARENT)
            .frame(
                Frame::new()
                    .fill(colors.base)
                    .corner_radius(14.)
                    .inner_margin(Margin::symmetric(16, 10))
                    .shadow(crate::controls::popup_shadow(&self.w.prefs, 1.)),
            )
            .show(ctx, |ui| {
                ui.set_width(215.);
                ui.label(
                    RichText::new(
                        t(if creating {
                            "createCanvasRegion"
                        } else {
                            "editCanvasRegion"
                        })
                        .to_uppercase(),
                    )
                    .font(FontId::monospace(10.2))
                    .extra_letter_spacing(1.)
                    .color(colors.muted),
                );
                ui.add_space(2.);
                let field = id.with("name");
                let entry = ui.add_sized(
                    [215., 36.],
                    TextEdit::singleline(&mut draft.title)
                        .id(field)
                        .char_limit(80)
                        .margin(vec2(9., 8.))
                        .hint_text(t("canvasRegionName")),
                );
                if ui.is_visible() && std::mem::take(&mut draft.first) {
                    let mut state = text_edit::TextEditState::default();
                    state.cursor.set_char_range(Some(text::CCursorRange::two(
                        text::CCursor::new(0),
                        text::CCursor::new(draft.title.chars().count()),
                    )));
                    state.store(ctx, field);
                    entry.request_focus();
                    ctx.request_repaint();
                }
                if entry.has_focus() {
                    ui.painter().rect_stroke(
                        entry.rect,
                        8.,
                        (1.5, colors.accent),
                        StrokeKind::Outside,
                    );
                }
                let submit = entry.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.add_space(8.);
                if let Some(value) = swatches(ui, &draft.color, l) {
                    draft.color = value.into();
                }
                ui.add_space(9.);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().button_padding = vec2(11., 7.);
                    let save = Button::new(
                        RichText::new(t(if creating { "create" } else { "save" }))
                            .font(fonts::strong(12.))
                            .color(crate::BASE),
                    )
                    .fill(colors.accent)
                    .corner_radius(9.);
                    apply =
                        ui.add_enabled(draft.valid(), save).clicked() || (submit && draft.valid());
                    cancel = ui
                        .add(Button::new(t("cancel")).fill(colors.soft).corner_radius(9.))
                        .clicked();
                });
                if submit && !apply {
                    entry.request_focus();
                }
            });
        if cancel || modal.should_close() {
            self.region_edit = None;
        } else if apply {
            let mut reveal = None;
            if draft.previous.is_none() {
                let mut obstacles = vec![crate::placement::grid(&self.w.prefs)];
                obstacles.extend(
                    self.w.prefs["canvasRegions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(rect),
                );
                obstacles.extend(crate::sorting::layers(&self.w).map(|(_, r)| r));
                let space = Rect::from_min_max(pos2(-1e7, -1e7), pos2(1e7, 1e7));
                if let Some(pos) = nearest(space, DEFAULT_SIZE, draft.center, &obstacles, 24.) {
                    let area = Rect::from_min_size(pos, DEFAULT_SIZE);
                    if area.center().distance(draft.center) > 0.01 {
                        reveal = Some(area);
                    }
                    draft.center = area.center();
                }
            }
            if self.w.prefs["canvasRegions"]
                .as_array_mut()
                .is_some_and(|rows| draft.commit(rows))
            {
                if let Some(area) = reveal {
                    self.home_active = false;
                    (self.w.zoom, self.w.pan) =
                        crate::placement::focus(area, self.last_size, self.w.zoom, &self.w.prefs);
                }
                self.changed(ctx);
            } else {
                self.error = [
                    "Область изменилась или достигнут лимит 32 областей",
                    "The region changed or the limit of 32 regions was reached",
                ][l]
                    .into();
            }
            self.region_edit = None;
        }
    }
    pub fn regions(&mut self, ui: &mut Ui, offset: Pos2, z: f32) -> bool {
        self.origin = offset;
        let snap = self.w.prefs["snapToGrid"] == true;
        let grid = crate::placement::grid(&self.w.prefs);
        let mut changed = false;
        for i in 0..32 {
            let Some(rows) = self.w.prefs["canvasRegions"]
                .as_array()
                .filter(|rows| i < rows.len())
            else {
                break;
            };
            let item = &rows[i];
            let Some(r) = rect(item) else { continue };
            let screen = Rect::from_min_size(offset + r.min.to_vec2() * z, r.size() * z);
            if !screen.expand(12.).intersects(ui.clip_rect()) {
                continue;
            }
            let color = color(item);
            let ink = Color32::from_rgb(48, 49, 61);
            let line = color.lerp_to_gamma(ink, 0.28);
            let p = ui.painter();
            p.rect_filled(screen, 15. * z, color.gamma_multiply(0.27));
            p.rect_stroke(screen, 15. * z, (2. * z, line), StrokeKind::Inside);
            p.rect_stroke(
                screen.shrink(2. * z),
                13. * z,
                (z, Color32::from_white_alpha(41)),
                StrokeKind::Inside,
            );
            let title = item["title"].as_str().unwrap_or_default();
            let label = crate::card_summary::line(
                p,
                title,
                fonts::code(12. * z),
                ink,
                screen.width() - 56. * z,
                0.,
            );
            let header = Rect::from_min_size(
                screen.min + Vec2::splat(16. * z),
                vec2(label.size().x + 26. * z, 34. * z),
            );
            p.rect(
                header,
                9. * z,
                color.lerp_to_gamma(Color32::WHITE, 0.18),
                (z, line),
                StrokeKind::Inside,
            );
            p.galley(header.center() - label.size() * 0.5, label, ink);
            let id = Id::new(("region", item["id"].as_str(), i));
            let title = ui
                .interact(header, id, Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::Move);
            if title.secondary_clicked() {
                self.menu = title.interact_pointer_pos();
                self.menus = Default::default();
                self.menus.zone = item["id"].as_str().map(String::from);
            }
            if title.double_clicked() {
                self.region_edit = Some(Editor::edit(header.left_bottom(), item));
            }
            if self.pan_drag.is_some() {
                continue;
            }
            let resize = crate::resize::handle_drag(ui, id.value(), screen, z);
            let (handle, axis) = if let Some(edge) = resize {
                edge
            } else if title.dragged() || title.drag_stopped() {
                (title, Vec2::ZERO)
            } else {
                continue;
            };
            if handle.drag_started() {
                ui.data_mut(|d| d.remove::<Gesture>(id.with("start")));
            }
            let (origin, at) = ui.input(|input| {
                let at = if handle.drag_stopped() {
                    crate::resize::release_pos(input, PointerButton::Primary)
                } else {
                    input.pointer.interact_pos()
                };
                (input.pointer.press_origin(), at)
            });
            let Some(at) = at else { continue };
            let snapshot = ui.data_mut(|d| {
                d.get_temp_mut_or_insert_with(id.with("start"), || Gesture {
                    origin: origin.unwrap_or(at),
                    start: r,
                    members: self
                        .w
                        .cards
                        .iter()
                        .map(|c| (c.id, c.rect()))
                        .chain(crate::plugins::layers(&self.w.prefs))
                        .filter(|(_, bounds)| r.contains_rect(*bounds))
                        .collect(),
                })
                .clone()
            });
            let delta = (at - snapshot.origin) / z;
            let targets = snap.then(|| {
                std::iter::once(grid)
                    .chain(
                        rows.iter()
                            .enumerate()
                            .filter_map(|(other, row)| (other != i).then(|| rect(row)).flatten()),
                    )
                    .collect::<Vec<_>>()
            });
            let next = if axis == Vec2::ZERO {
                let raw = snapshot.start.translate(delta);
                let pos = targets.map_or(raw.min, |others| {
                    crate::sorting::snap_move(raw, others.into_iter())
                });
                let members = snapshot
                    .members
                    .iter()
                    .map(|(id, r)| (*id, r.translate(pos - snapshot.start.min)))
                    .collect();
                crate::sorting::store(&mut self.w, &members);
                Rect::from_min_size(pos, snapshot.start.size())
            } else {
                resized(snapshot.start, axis, delta, targets.as_deref())
            };
            if handle.drag_stopped() {
                ui.data_mut(|d| d.remove::<Gesture>(id.with("start")));
            }
            if next != r {
                let rows = &mut self.w.prefs["canvasRegions"];
                rows[i]["position"] = json!({"x":next.min.x,"y":next.min.y});
                rows[i]["size"] = json!({"width":next.width(),"height":next.height()});
                changed = true;
            }
        }
        changed
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packed_region_uses_the_last_available_slot_before_allowing_overlap() {
        let region = Rect::from_min_size(pos2(30., -42.), MIN);
        let occupied = Rect::from_min_size(region.min + vec2(0., 60.), vec2(180., 180.));
        let size = vec2(300., 220.);
        let (pos, dim) = note_in_region(region, region.min, size, &[occupied]);
        let placed = Rect::from_min_size(pos, dim);
        assert!(region.contains_rect(placed));
        assert_eq!(placed.left(), occupied.right());
        assert_eq!(placed.size(), crate::notes::MIN);
        let (pos, dim) = note_in_region(region, region.max, size, &[region]);
        let packed = Rect::from_min_size(pos, dim);
        assert!(region.contains_rect(packed));
        assert!(packed.top() >= region.top() + 60.);
    }

    #[test]
    fn resize_near_edges_clamps_and_keeps_the_opposite_corner() {
        let r = Rect::from_min_size(pos2(-400., -200.), DEFAULT_SIZE);
        let nearby = Rect::from_min_max(pos2(-381., -188.), pos2(500., 500.));
        let next = resized(r, vec2(-1., -1.), vec2(10., 15.), Some(&[nearby]));
        assert_eq!(next.right_bottom(), r.right_bottom());
        assert_eq!(next.min, nearby.min);
        for axis in [Vec2::X, Vec2::Y, Vec2::splat(1.), vec2(-1., 1.)] {
            let small = resized(r, axis, -axis * 20000., None);
            let big = resized(r, axis, axis * 20000., None);
            for i in 0..2 {
                if axis[i] == 0. {
                    assert_eq!(small.size()[i], r.size()[i]);
                } else {
                    assert_eq!(small.size()[i], MIN[i]);
                    assert_eq!(big.size()[i], MAX[i]);
                }
            }
        }
    }
    #[test]
    fn a_draft_does_not_overwrite_a_concurrent_rename_or_move() {
        let item = json!({"id":"old","title":"Title","color":COLORS[0],"position":{"x":1,"y":2}});
        let mut draft = Editor::edit(Pos2::ZERO, &item);
        let mut rows = vec![item];
        draft.title = "   ".into();
        assert!(!draft.commit(&mut rows));
        draft.title = "Local".into();
        rows[0]["position"]["x"] = json!(5);
        assert!(draft.commit(&mut rows));
        assert_eq!(rows[0]["position"]["x"], 5);
        rows[0]["title"] = json!("Other");
        assert!(!draft.commit(&mut rows));
        assert_eq!(rows[0]["title"], "Other");
    }
    #[test]
    fn normalizes_dimensions() {
        assert!(rect(&json!({"position":{"x":0}})).is_none());
        let r =
            rect(&json!({"position":{"x":-5,"y":2},"size":{"width":2,"height":45000}})).unwrap();
        assert_eq!(r.size(), vec2(360., 12000.));
    }
}
