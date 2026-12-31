//! Selection, group dragging and per-region sort history are presentation state.
mod layout;

use crate::{
    Workspace, easing, placement, regions,
    settings::text,
    workspace::{BROWSER, FILES, NOTE},
};
use eframe::egui::*;
pub use layout::Mode;
use layout::{Bounds, Item};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

type Map = BTreeMap<u64, Rect>;
#[derive(Default)]
pub struct Selection {
    ids: BTreeSet<u64>,
    gesture: Option<Gesture>,
    history: BTreeMap<String, History>,
    outline: BTreeMap<u64, (Rect, Rect)>,
    started: f64,
}
#[derive(Default)]
struct History {
    mode: Option<Mode>,
    undo: BTreeMap<u64, (Rect, Rect)>,
}
struct Gesture {
    start: Pos2,
    current: Pos2,
    moving: bool,
    anchor: Option<u64>,
    members: Map,
}
fn bounds(r: Rect) -> Bounds {
    Bounds {
        x: r.left(),
        y: r.top(),
        w: r.width(),
        h: r.height(),
    }
}
pub(crate) fn layers(w: &Workspace) -> impl Iterator<Item = (u64, Rect)> + '_ {
    w.cards
        .iter()
        .map(|c| (c.id, c.rect()))
        .chain(
            w.mascots
                .iter()
                .filter(|m| !m.hidden)
                .map(|m| (m.layer(), m.bounds())),
        )
        .chain(crate::plugins::layers(&w.prefs))
}
pub(crate) fn store(w: &mut Workspace, next: &Map) {
    crate::plugins::store_positions(&mut w.prefs, next);
    for c in &mut w.cards {
        if let Some(r) = next.get(&c.id) {
            c.xy = r.min.into();
        }
    }
    for m in &mut w.mascots {
        if let Some(r) = next.get(&m.layer()) {
            m.xy = r.min.into();
        }
    }
}
fn zones(w: &Workspace) -> impl Iterator<Item = (usize, &serde_json::Value, Rect)> {
    w.prefs["canvasRegions"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .enumerate()
        .filter_map(|(i, r)| regions::rect(r).map(|rect| (i, r, rect)))
}
pub(crate) fn snap_move(r: Rect, targets: impl Iterator<Item = Rect>) -> Pos2 {
    let mut best = r.min;
    let mut distance = Vec2::splat(11.);
    for t in targets {
        for axis in 0..2 {
            let start = t.min[axis];
            let end = t.max[axis];
            let size = r.size()[axis];
            for value in [
                start,
                end - size,
                (start + end - size) * 0.5,
                end + 20.,
                start - size - 20.,
            ] {
                let d = (value - r.min[axis]).abs();
                if d < distance[axis] {
                    distance[axis] = d;
                    best[axis] = value
                }
            }
        }
    }
    for axis in 0..2 {
        if distance[axis] > 10. {
            best[axis] = layout::snapped(r.min[axis], true)
        }
    }
    best
}
fn targets<'a>(
    w: &'a Workspace,
    exclude: impl Fn(u64) -> bool + 'a,
) -> impl Iterator<Item = Rect> + 'a {
    std::iter::once(placement::grid(&w.prefs))
        .chain(zones(w).map(|(_, _, r)| r))
        .chain(layers(w).filter_map(move |(id, r)| (!exclude(id)).then_some(r)))
}
pub fn snap_card(w: &mut Workspace, id: u64) {
    if let Some(i) = w.cards.iter().position(|c| c.id == id) {
        let pos = snap_move(w.cards[i].rect(), targets(w, |key| key == id));
        w.cards[i].xy = pos.into()
    }
}

struct Scope {
    id: String,
    region: Option<Rect>,
    others: Vec<Rect>,
}
impl Scope {
    fn new(w: &Workspace, index: Option<usize>) -> Option<Self> {
        let (id, region) = if let Some(key) = index {
            let (_, v, r) = zones(w).find(|(i, _, _)| *i == key)?;
            (v["id"].as_str()?.to_owned(), Some(r))
        } else {
            (String::new(), None)
        };
        let others = zones(w)
            .filter_map(|(i, _, r)| (Some(i) != index).then_some(r))
            .collect();
        Some(Self { id, region, others })
    }
    fn exclusive(&self, r: Rect) -> bool {
        self.region
            .is_none_or(|z| z.contains_rect(r) && !self.others.iter().any(|a| a.contains_rect(r)))
    }
    fn members(&self, w: &Workspace, selected: &BTreeSet<u64>) -> BTreeSet<u64> {
        let mut ids = BTreeSet::new();
        for c in &w.cards {
            if !matches!(c.kind, NOTE | FILES) && self.exclusive(c.rect()) {
                ids.insert(c.id);
            }
        }
        for (id, rect) in crate::plugins::layers(&w.prefs) {
            if selected.contains(&id) && self.exclusive(rect) {
                ids.insert(id);
            }
        }
        for m in &w.mascots {
            if !m.hidden && selected.contains(&m.layer()) && self.exclusive(m.bounds()) {
                ids.insert(m.layer());
            }
        }
        let subset = ids.intersection(selected).copied().collect::<BTreeSet<_>>();
        if subset.len() >= 2 {
            return subset;
        }
        layers(w)
            .filter_map(|(id, r)| {
                (ids.contains(&id) && !self.others.iter().any(|z| z.contains_rect(r))).then_some(id)
            })
            .collect()
    }
    fn recover(&self, w: &Workspace, h: &History) -> Map {
        layers(w)
            .filter_map(|(id, r)| {
                let (old, placed) = *h.undo.get(&id)?;
                (r == placed && r != old && self.exclusive(r) && self.exclusive(old))
                    .then_some((id, old))
            })
            .collect()
    }
}
#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Arrange(Mode),
    Undo,
}
#[derive(Default)]
pub struct Menu {
    pub enabled: bool,
    pub selected: Option<Action>,
    pub undo: bool,
}
impl Selection {
    pub fn menu(&self, w: &Workspace, zone: Option<usize>) -> Menu {
        let Some(scope) = Scope::new(w, zone) else {
            return Menu::default();
        };
        let history = self.history.get(&scope.id);
        Menu {
            enabled: scope.members(w, &self.ids).len() >= 2,
            selected: history.and_then(|h| h.mode).map(Action::Arrange),
            undo: history.is_some_and(|h| !scope.recover(w, h).is_empty()),
        }
    }

    pub fn apply(
        &mut self,
        w: &mut Workspace,
        ctx: &Context,
        zone: Option<usize>,
        command: Action,
    ) -> Result<bool, String> {
        let l = usize::from(w.prefs["locale"] == "en");
        let Some(scope) = Scope::new(w, zone) else {
            return Ok(false);
        };
        self.history
            .retain(|id, _| id.is_empty() || zones(w).any(|(_, v, _)| v["id"] == *id));
        let h = self.history.entry(scope.id.clone()).or_default();
        let next = match command {
            Action::Undo => {
                let next = scope.recover(w, h);
                h.undo.clear();
                next
            }
            Action::Arrange(mode) => {
                let ids = scope.members(w, &self.ids);
                if ids.len() < 2 {
                    return Ok(false);
                }
                let mut items = Vec::with_capacity(ids.len());
                let mut avoid = vec![bounds(placement::grid(&w.prefs))];
                avoid.extend(scope.others.iter().copied().map(bounds));
                for (id, r) in layers(w) {
                    if !ids.contains(&id) {
                        avoid.push(bounds(r));
                        continue;
                    }
                    let card = w.cards.iter().find(|c| c.id == id && c.kind != BROWSER);
                    let state = card.map_or("", crate::card_summary::state);
                    items.push(Item {
                        id,
                        bounds: bounds(r),
                        status: state.into(),
                        started: card.map_or(0, |c| c.id as i64),
                        parent: card.and_then(|c| c.restart.parent),
                        project: card
                            .map_or_else(String::new, |c| c.dir.to_string_lossy().into_owned()),
                    });
                }
                let placed = layout::arrange(
                    &items,
                    mode,
                    &avoid,
                    w.prefs["snapToGrid"] == true,
                    scope.region.map(bounds),
                )
                .ok_or_else(|| text("canvasAutoSortRegionNoSpace", l).to_string())?;
                h.mode = Some(mode);
                let next: Map = placed
                    .into_iter()
                    .map(|(id, b)| (id, Rect::from_min_size(pos2(b.x, b.y), vec2(b.w, b.h))))
                    .collect();
                if layers(w).all(|(id, r)| next.get(&id).is_none_or(|after| *after == r)) {
                    return Ok(false);
                }
                if next
                    .values()
                    .any(|r| r.min.x.abs() > 1e7 || r.min.y.abs() > 1e7)
                {
                    return Err(text("canvasAutoSortFailed", l).into());
                }
                h.undo = layers(w)
                    .filter_map(|(id, r)| next.get(&id).map(|end| (id, (r, *end))))
                    .collect();
                next
            }
        };
        if next.is_empty() {
            return Ok(false);
        }
        self.started = ctx.input(|i| i.time);
        self.outline = layers(w)
            .filter_map(|(id, r)| next.get(&id).map(|end| (id, (r, *end))))
            .collect();
        store(w, &next);
        ctx.request_repaint();
        ctx.request_repaint_after(Duration::from_secs(4));
        Ok(true)
    }

    pub fn clear(&mut self) {
        self.ids.clear();
        self.gesture = None;
    }
    pub fn cancel(&mut self) {
        self.gesture = None;
    }
    pub fn busy(&self) -> bool {
        self.gesture.is_some()
    }
    pub fn has_selection(&self) -> bool {
        !self.ids.is_empty() || self.busy()
    }
    pub fn selected(&self, id: u64) -> bool {
        self.ids.contains(&id) || self.outline.contains_key(&id)
    }
    pub fn preview(&self, ctx: &Context, id: u64, rect: Rect) -> Rect {
        if let Some(g) = &self.gesture
            && g.moving
            && let Some(original) = g.members.get(&id)
        {
            return original.translate(g.current - g.start);
        }
        if let Some((from, to)) = self.outline.get(&id).filter(|(_, to)| *to == rect)
            && ctx.style().animation_time > 0.
        {
            let elapsed = (ctx.input(|i| i.time) - self.started) as f32;
            if elapsed < 0.24 {
                ctx.request_repaint();
                return from.translate((to.min - from.min) * easing::ease(elapsed / 0.24));
            }
        }
        rect
    }
    pub fn draw(&self, p: &Painter, tint: Color32) {
        if let Some(g) = &self.gesture
            && g.anchor.is_none()
        {
            p.rect(
                Rect::from_two_pos(g.start, g.current),
                6.,
                tint.gamma_multiply(0.12),
                (1., tint.gamma_multiply(0.78)),
                StrokeKind::Inside,
            );
        }
    }
    pub fn input(
        &mut self,
        ui: &Ui,
        w: &mut Workspace,
        canvas: &Response,
        nav: bool,
        view: Rect,
    ) -> bool {
        let (down, start, up, any, pos, mods, focus, now) = ui.input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.primary_pressed(),
                i.pointer.primary_released(),
                i.pointer.any_pressed(),
                if i.pointer.primary_released() {
                    crate::resize::release_pos(i, PointerButton::Primary)
                } else {
                    i.pointer.interact_pos()
                },
                i.modifiers,
                i.focused,
                i.time,
            )
        });
        if any || now - self.started >= 4. {
            self.outline.clear();
        }
        let Some(p) = pos.filter(|_| focus) else {
            self.cancel();
            return false;
        };
        let offset = view.min + Vec2::from(w.pan);
        let point = ((p - offset) / w.zoom).to_pos2();
        if start && !nav && view.contains(p) {
            if canvas.hovered() || canvas.is_pointer_button_down_on() {
                if mods.shift && !mods.alt && !mods.ctrl && !mods.mac_cmd {
                    self.gesture = Some(Gesture {
                        start: p,
                        current: p,
                        moving: false,
                        anchor: None,
                        members: Map::new(),
                    });
                } else {
                    self.clear()
                }
            } else if !mods.alt && self.ids.len() > 1 {
                let mut anchor = w
                    .mascots
                    .iter()
                    .rev()
                    .find(|m| !m.hidden && m.bounds().contains(point))
                    .map(|m| m.layer())
                    .or_else(|| {
                        crate::plugins::layers(&w.prefs)
                            .filter(|(_, r)| {
                                r.contains(point)
                                    && point.y < r.top() + 54.
                                    && point.x < r.right() - 51.
                            })
                            .map(|(id, _)| id)
                            .last()
                    });
                if anchor.is_none()
                    && let Some(card) = w.cards.iter().rev().find(|c| c.rect().contains(point))
                {
                    let rect = card.rect();
                    let controls = match card.kind {
                        BROWSER => 51.,
                        FILES => 82.,
                        _ => 160.,
                    };
                    let title = point.y < rect.top() + 54. && point.x < rect.right() - controls;
                    let surface = !matches!(card.kind, NOTE | FILES | BROWSER)
                        && point.y >= rect.top() + crate::workspace::HEADER;
                    if rect.shrink(6. / w.zoom).contains(point)
                        && (title || surface || w.zoom < 0.5)
                    {
                        anchor = Some(card.id);
                    }
                }
                if let Some(id) = anchor.filter(|id| self.ids.contains(id)) {
                    let members = layers(w)
                        .filter(|(key, _)| self.ids.contains(key))
                        .collect::<Map>();
                    if members.len() >= 2 {
                        self.gesture = Some(Gesture {
                            start: point,
                            current: point,
                            moving: false,
                            anchor: Some(id),
                            members,
                        });
                    }
                }
            }
        }
        let Some(mut g) = self.gesture.take() else {
            return false;
        };
        if !down && !up {
            return false;
        }
        let scale = if g.anchor.is_some() { w.zoom } else { 1. };
        g.current = if g.anchor.is_some() { point } else { p };
        let delta = g.current - g.start;
        g.moving |= delta.abs().max_elem() * scale > 3.;
        if !up {
            self.gesture = Some(g);
            return false;
        }
        if let Some(id) = g.anchor {
            if !g.moving {
                return false;
            }
            let anchor = g.members[&id];
            let shift = if w.prefs["snapToGrid"] == true {
                snap_move(
                    anchor.translate(delta),
                    targets(w, |key| g.members.contains_key(&key)),
                ) - anchor.min
            } else {
                delta
            };
            for rect in g.members.values_mut() {
                *rect = rect.translate(shift)
            }
            if g.members
                .values()
                .any(|r| r.min.x.abs() > 1e7 || r.min.y.abs() > 1e7)
            {
                return false;
            }
            store(w, &g.members);
            return shift != Vec2::ZERO;
        }
        let area = Rect::from_two_pos(((g.start - offset) / w.zoom).to_pos2(), point);
        self.ids = layers(w)
            .filter_map(|(id, r)| {
                (g.moving
                    && area.left() < r.right()
                    && area.right() > r.left()
                    && area.top() < r.bottom()
                    && area.bottom() > r.top())
                .then_some(id)
            })
            .collect();
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Workspace;
    fn scene() -> (Workspace, Context) {
        let mut w = Workspace::default();
        let ctx = Context::default();
        for (n, (x, y)) in [(2300., 300.), (2910., 0.), (2500., 110.), (3040., 240.)]
            .into_iter()
            .enumerate()
        {
            w.add(NOTE, &ctx).unwrap();
            let c = &mut w.cards[n];
            c.kind = if n == 3 { NOTE } else { 0 };
            c.xy = [x, y];
            c.wh = [300., 180.];
        }
        (w, ctx)
    }
    #[test]
    fn regression_auto_sort_protects_annotations_and_manual_moves() {
        let (mut w, ctx) = scene();
        let mut state = Selection::default();
        let before = layers(&w).collect::<Map>();
        assert!(
            state
                .apply(&mut w, &ctx, None, Action::Arrange(Mode::Grid))
                .unwrap()
        );
        let after = layers(&w).collect::<Map>();
        let excluded = w.cards[3].rect();
        assert_eq!(excluded, before[&w.cards[3].id]);
        assert!(w.cards[..3].iter().all(|c| !excluded.intersects(c.rect())));
        assert!(
            !state
                .apply(&mut w, &ctx, None, Action::Arrange(Mode::Grid))
                .unwrap()
        );
        let id = w.cards[1].id;
        w.cards[1].xy[0] += 90.;
        let moved = w.cards[1].rect();
        assert!(state.apply(&mut w, &ctx, None, Action::Undo).unwrap());
        for (k, r) in layers(&w) {
            assert_eq!(r, if k == id { moved } else { before[&k] });
        }
        assert_ne!(moved, after[&id]);
    }
    #[test]
    fn regression_regions_are_independent() {
        let (mut w, ctx) = scene();
        let mut state = Selection::default();
        w.prefs["canvasRegions"] = serde_json::json!([
            {"id":"main","position":{"x":2100,"y":-200},"size":{"width":1640,"height":1530}},
            {"id":"shared","position":{"x":2870,"y":-60},"size":{"width":560,"height":280}}
        ]);
        assert!(
            !state
                .apply(&mut w, &ctx, None, Action::Arrange(Mode::Grid))
                .unwrap()
        );
        let shared = w.cards[1].rect();
        assert!(
            state
                .apply(&mut w, &ctx, Some(0), Action::Arrange(Mode::Grid))
                .unwrap()
        );
        assert_eq!(shared, w.cards[1].rect());
        assert!(!state.apply(&mut w, &ctx, None, Action::Undo).unwrap());
        assert!(state.apply(&mut w, &ctx, Some(0), Action::Undo).unwrap());
    }
    #[test]
    fn regression_snap_prefers_edges_then_grid() {
        let target = Rect::from_min_size(pos2(100., 100.), vec2(203., 340.));
        let pos = snap_move(
            Rect::from_min_size(pos2(320., -55.), vec2(100., 120.)),
            [target].into_iter(),
        );
        assert_eq!(pos, pos2(323., -50.));
    }
}
