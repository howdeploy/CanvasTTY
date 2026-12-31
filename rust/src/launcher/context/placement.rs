//! Placement in logical workspace coordinates, independent of the requested canvas point.
use eframe::egui::*;

const GAP: f32 = 7.8;
pub(super) const CHILD_WIDTH: f32 = 247.;

pub(super) fn root(at: Pos2, size: Vec2, area: Rect, panels: &[Rect], inset: f32) -> Rect {
    let pos = pos2(
        at.x.clamp(
            area.left() + inset,
            (area.right() - size.x - inset).max(area.left() + inset),
        ),
        at.y.clamp(
            area.top() + inset,
            (area.bottom() - size.y - inset).max(area.top() + inset),
        ),
    );
    let start = Rect::from_min_size(pos.min(area.max - size).max(area.min), size);
    let hit = |r: Rect| {
        panels.iter().find(|p| {
            r.left() < p.right()
                && r.right() > p.left()
                && r.top() < p.bottom() + GAP
                && r.bottom() > p.top() - GAP
        })
    };
    let safe = area.shrink(11.7);
    let mut above = start;
    for _ in 0..panels.len() {
        let Some(panel) = hit(above) else {
            return above;
        };
        let next = panel.top() - GAP - size.y;
        if next < safe.top() {
            break;
        }
        above = Rect::from_min_size(pos2(above.left(), next), size);
    }
    if hit(above).is_none() {
        return above;
    }
    let mut side = start;
    let mut tried = vec![start.left()];
    for _ in 0..=panels.len() {
        let Some(panel) = hit(side) else { return side };
        let next = [panel.left() - GAP - size.x, panel.right() + GAP]
            .into_iter()
            .filter(|x| *x >= safe.left() && x + size.x <= safe.right() && !tried.contains(x))
            .min_by(|a, b| {
                (a - start.left())
                    .abs()
                    .total_cmp(&(b - start.left()).abs())
            });
        let Some(x) = next else {
            break;
        };
        tried.push(x);
        side = Rect::from_min_size(pos2(x, start.top()), size);
    }
    start
}

pub(super) fn opens_left(row: Rect, area: Rect) -> bool {
    let required = CHILD_WIDTH + 7.15;
    let right = area.right() - row.right();
    let left = row.left() - area.left();
    right < required && (left >= required || left > right)
}

pub(super) fn child(
    row: Rect,
    height: f32,
    area: Rect,
    panels: &[Rect],
    tools: bool,
) -> (Rect, bool) {
    let size = vec2(CHILD_WIDTH.min(area.width()), height.min(area.height()));
    let place = |left: bool, up: bool| {
        let x = if left {
            row.left() - 7.15 - size.x
        } else {
            row.right() + 7.15
        };
        let y = if up {
            row.bottom() + 5.85 - size.y
        } else {
            row.top() - 5.85
        };
        Rect::from_min_size(pos2(x, y), size)
    };
    let first = opens_left(row, area);
    let up = tools && place(first, false).bottom() > area.bottom();
    for left in [first, !first] {
        for above in [up, !up] {
            if !tools && above {
                continue;
            }
            let rect = place(left, above);
            if area.contains_rect(rect) && !panels.iter().any(|p| p.expand(GAP).intersects(rect)) {
                return (rect, left);
            }
        }
    }
    let rect = place(first, up);
    (
        Rect::from_min_size(
            rect.min.clamp(area.min, (area.max - size).max(area.min)),
            size,
        ),
        first,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_short_menu_uses_its_measured_height() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(1024., 768.));
        let at = pos2(360., 540.);
        assert_eq!(root(at, vec2(220., 120.), area, &[], 10.).min, at);
    }
    #[test]
    fn a_tall_menu_goes_beside_the_panel_when_the_minimap_blocks_the_space_above() {
        let area = Rect::from_min_max(pos2(0., 44.), pos2(1440., 900.));
        let minimap = Rect::from_min_size(pos2(1232., 62.), vec2(190., 122.));
        let hints = Rect::from_min_size(pos2(1100., 615.), vec2(320., 267.));
        let size = vec2(310., 480.);
        let at = pos2(1055., 365.);
        let moved = root(at, size, area, &[minimap, hints], 12.);
        assert!((moved.right() - 1092.2).abs() < 0.1);
        assert_eq!(moved.top(), at.y);
        assert_eq!(root(at, size, area, &[], 12.).min, at);
        let all = Rect::from_min_max(pos2(20., 615.), hints.max);
        assert_eq!(root(at, size, area, &[minimap, all], 12.).min, at);
    }
    #[test]
    fn tools_can_flip_up_and_left_and_submenus_fit_small_windows() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(1152., 720.));
        let anchor = Rect::from_min_max(pos2(578., 578.), pos2(811., 616.));
        let hints = Rect::from_min_max(pos2(828., 492.), pos2(1138., 706.));
        let (normal, left) = child(anchor, 210., area, &[], true);
        assert!(!left && normal.top() < anchor.top());
        let (clear, left) = child(anchor, 210., area, &[hints], true);
        assert!(left && clear.top() < anchor.top() && !hints.intersects(clear));
        assert!(opens_left(
            Rect::from_min_size(pos2(897., 31.), vec2(244., 38.)),
            area
        ));
        let small = Rect::from_min_size(Pos2::ZERO, vec2(296., 258.));
        let (limited, _) = child(
            Rect::from_min_size(pos2(24., 35.), vec2(244., 38.)),
            380.,
            small,
            &[],
            false,
        );
        assert!(small.contains_rect(limited));
    }
}
