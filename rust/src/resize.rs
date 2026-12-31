use crate::{BROWSER, Card, FILES, NOTE};
use eframe::egui::*;

pub(crate) fn adjust(area: Rect, axis: Vec2, delta: Vec2, min: Vec2, max: Vec2) -> Rect {
    let size = (area.size() + axis * delta).clamp(min, max);
    let mut pos = area.min;
    if axis.x < 0. {
        pos.x = area.right() - size.x
    }
    if axis.y < 0. {
        pos.y = area.bottom() - size.y
    }
    Rect::from_min_size(pos, size)
}
pub fn handle(ui: &Ui, c: &mut Card, r: Rect, zoom: f32) -> bool {
    let (min, max) = match c.kind {
        FILES if c.material.is_none() => (vec2(480., 360.), vec2(1600., 1200.)),
        FILES => (vec2(220., 150.), vec2(2400., 1800.)),
        NOTE => (crate::notes::MIN, crate::notes::MAX),
        BROWSER => (vec2(360., 230.), vec2(2400., 1600.)),
        _ => (vec2(420., 260.), vec2(1600., 1100.)),
    };
    if let Some(updated) = edges(ui, c.id, r, c.rect(), zoom, min, max) {
        c.xy = updated.min.into();
        c.wh = updated.size().into();
        true
    } else {
        false
    }
}
pub(crate) fn release_pos(input: &InputState, button: PointerButton) -> Option<Pos2> {
    input.events.iter().find_map(|event| match event {
        Event::PointerButton {
            pos,
            button: released,
            pressed: false,
            ..
        } if *released == button => Some(*pos),
        _ => None,
    })
}

// egui reports zero drag_delta when the last movement and button-up share a frame.
pub(crate) fn drag_delta(response: &Response) -> Option<Vec2> {
    if response.dragged() {
        return Some(response.drag_delta());
    }
    if !response.drag_stopped() {
        return None;
    }
    let delta = response.ctx.input(|i| {
        let previous = i.pointer.latest_pos()? - i.pointer.delta();
        Some(release_pos(i, PointerButton::Primary)? - previous)
    })?;
    (delta != Vec2::ZERO).then_some(delta)
}

pub fn edges(
    ui: &Ui,
    id: u64,
    r: Rect,
    original: Rect,
    zoom: f32,
    min: Vec2,
    max: Vec2,
) -> Option<Rect> {
    let (drag, axis) = handle_drag(ui, id, r, 1.)?;
    drag_delta(&drag).map(|delta| adjust(original, axis, delta / zoom, min, max))
}

pub(crate) fn handle_drag(ui: &Ui, id: u64, r: Rect, scale: f32) -> Option<(Response, Vec2)> {
    for (i, (x, y, cursor)) in [
        (0, -1, CursorIcon::ResizeVertical),
        (0, 1, CursorIcon::ResizeVertical),
        (-1, 0, CursorIcon::ResizeHorizontal),
        (1, 0, CursorIcon::ResizeHorizontal),
        (-1, -1, CursorIcon::ResizeNwSe),
        (1, 1, CursorIcon::ResizeNwSe),
        (-1, 1, CursorIcon::ResizeNeSw),
        (1, -1, CursorIcon::ResizeNeSw),
    ]
    .into_iter()
    .enumerate()
    {
        let axis = vec2(x as f32, y as f32);
        let size = if x == 0 {
            vec2((r.width() - 14. * scale).max(0.), 8. * scale)
        } else if y == 0 {
            vec2(8. * scale, (r.height() - 14. * scale).max(0.))
        } else {
            Vec2::splat(15. * scale)
        };
        let target = Rect::from_center_size(r.center() + axis * r.size() * 0.5, size);
        let response = ui
            .interact(target, Id::new(("resize", id, i)), Sense::drag())
            .on_hover_cursor(cursor);
        if response.dragged() || response.drag_stopped() {
            return Some((response, axis));
        }
    }
    None
}

#[test]
fn clamping_preserves_the_opposite_edge() {
    let r = Rect::from_min_size(pos2(100., 170.), vec2(780., 520.));
    let min = vec2(480., 360.);
    let max = vec2(1600., 1200.);
    for x in [-1., 0., 1.] {
        for y in [-1., 0., 1.] {
            let result = adjust(r, vec2(x, y), vec2(2000., -2000.), min, max);
            assert!((480.0..=1600.).contains(&result.width()));
            assert!((360.0..=1200.).contains(&result.height()));
            if x < 0. {
                assert_eq!(result.right(), r.right())
            } else {
                assert_eq!(result.left(), r.left())
            }
            if y < 0. {
                assert_eq!(result.bottom(), r.bottom())
            } else {
                assert_eq!(result.top(), r.top())
            }
        }
    }
}
