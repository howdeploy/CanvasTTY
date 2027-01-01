use eframe::egui::*;
use serde_json::Value;

pub fn grid(prefs: &Value) -> Rect {
    let g = &prefs["homeGridSize"];
    let cols = g["columns"].as_u64().unwrap_or(16).clamp(12, 48);
    let rows = g["rows"].as_u64().unwrap_or(12).clamp(8, 36);
    Rect::from_min_size(
        Pos2::ZERO,
        vec2((100 * cols - 18) as f32, (90 * rows - 18) as f32),
    )
}
pub fn home(grid: Rect, view: Vec2, scale: f32) -> (f32, [f32; 2]) {
    let available = ((view * scale - vec2(80., 72.)) / grid.size()).min_elem();
    let zoom = [
        1.,
        0.9,
        0.8,
        0.75,
        2. / 3.,
        0.5,
        0.4,
        1. / 3.,
        0.28,
        0.25,
        0.2,
    ]
    .into_iter()
    .find(|z| *z <= available)
    .unwrap_or(0.2);
    let delta = (view * scale - grid.size() * zoom) * 0.5;
    let pan = vec2(
        delta.x.round(),
        delta.y.round().max((43. * zoom + 8.).ceil()),
    );
    (zoom / scale, (pan / scale).into())
}
pub fn edge_pan(view: Rect, at: Pos2, scale: f32, prefs: &Value) -> Vec2 {
    if !view.contains(at) {
        return Vec2::ZERO;
    }
    let speed = match prefs["edgePanSpeed"].as_str() {
        Some("slow") => 450.,
        Some("fast") => 1400.,
        _ => 900.,
    } / scale;
    let axis = |pos: f32, size: f32| {
        let zone = (56. / scale).min(size * 0.5);
        if pos < zone {
            1. - pos / zone
        } else if pos > size - zone {
            (size - pos) / zone - 1.
        } else {
            0.
        }
    };
    let p = at - view.min;
    vec2(axis(p.x, view.width()), axis(p.y, view.height())) * speed
}

fn overlaps(a: Rect, b: Rect, gap: f32) -> bool {
    a.left() < b.right() + gap
        && a.right() + gap > b.left()
        && a.top() < b.bottom() + gap
        && a.bottom() + gap > b.top()
}
pub fn next(home: Rect, size: Vec2, occupied: &[Rect]) -> [f32; 2] {
    let anchor = home.right_top() + vec2(40., 0.);
    let step = size + Vec2::splat(24.);
    let at = |x: i32, y: i32| Rect::from_min_size(anchor + step * vec2(x as f32, y as f32), size);
    let free = |r: Rect| !overlaps(home, r, 0.) && occupied.iter().all(|o| !overlaps(*o, r, 24.));
    if free(at(0, 0)) {
        return anchor.into();
    }
    let mut sorted = Vec::with_capacity(3024);
    for y in -27..=27 {
        for x in -27..=27 {
            if (x, y) != (0, 0) {
                let d = at(x, y).center() - home.center();
                sorted.push((f64::from(d.x).hypot(f64::from(d.y)), y, x))
            }
        }
    }
    sorted.sort_unstable_by(|a, b| {
        if (a.0 - b.0).abs() > 0.001 {
            a.0.total_cmp(&b.0)
        } else {
            (a.1, a.2).cmp(&(b.1, b.2))
        }
    });
    for (_, y, x) in sorted.into_iter().take(1999) {
        let candidate = at(x, y);
        if free(candidate) {
            return candidate.min.into();
        }
    }
    [
        occupied.iter().fold(home.right(), |x, r| x.max(r.right())) + 40.,
        home.top(),
    ]
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edge_velocity_matches_viewport_pixels_at_all_scales() {
        let mut prefs = crate::settings::defaults();
        for scale in [0.85, 1., 1.25] {
            let view = Rect::from_min_size(pos2(10., 20.), vec2(400., 80.) / scale);
            for (setting, speed) in [("slow", 450.), ("normal", 900.), ("fast", 1400.)] {
                prefs["edgePanSpeed"] = setting.into();
                let pan = |p| edge_pan(view, p, scale, &prefs) * scale;
                assert!((pan(view.min) - Vec2::splat(speed)).length() < 0.001);
                assert!(
                    (pan(view.max - vec2(28., 20.) / scale) + Vec2::splat(speed * 0.5)).length()
                        < 0.001
                );
                assert_eq!(pan(view.center()), Vec2::ZERO);
                assert_eq!(pan(view.min - vec2(0., 1.)), Vec2::ZERO);
            }
        }
    }
    #[test]
    fn original_twelve_positions_and_gap_reuse() {
        let h = grid(&crate::settings::defaults());
        let size = vec2(700., 430.);
        let mut occupied = vec![];
        for p in [
            [1622, 0],
            [174, -454],
            [898, -454],
            [174, 1362],
            [898, 1362],
            [1622, 454],
            [174, -908],
            [-550, -454],
            [898, -908],
            [1622, 908],
            [1622, -454],
            [-550, 1362],
        ] {
            let expected = p.map(|v| v as f32);
            assert_eq!(next(h, size, &occupied), expected);
            occupied.push(Rect::from_min_size(expected.into(), size));
        }
        occupied.remove(1);
        assert_eq!(next(h, size, &occupied), [174., -454.]);
    }
    #[test]
    fn home_positions() {
        let h = grid(&crate::settings::defaults());
        assert_eq!(h.size(), vec2(1582., 1062.));
        assert_eq!(home(h, vec2(1440., 956.), 1.), (0.8, [87., 53.]));
        assert_eq!(home(h, vec2(720., 478.), 2.), (0.4, [43.5, 26.5]));
    }
}

/// Keep the title controls reachable when focusing a large card on a small screen.
pub fn focus(card: Rect, size: Vec2, preferred: f32, prefs: &Value) -> (f32, [f32; 2]) {
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let map = crate::home::overlay_rects(screen, prefs, false, 0, false).map;
    let mut bounds = screen.shrink(12.);
    let centered = Rect::from_center_size(screen.center(), card.size() * preferred);
    if centered.intersects(map) {
        if map.center().x > screen.center().x {
            bounds.max.x = map.left() - 9.;
        } else {
            bounds.min.x = map.right() + 9.;
        }
    }
    if centered.bottom() > size.y - 62. {
        bounds.max.y = size.y - 70.;
    }
    let zoom = (bounds.size() / card.size())
        .min_elem()
        .min(preferred)
        .clamp(0.2, 1.35);
    let half = card.size() * zoom * 0.5;
    let center = screen
        .center()
        .max(bounds.min + half)
        .min(bounds.max - half);
    (
        zoom,
        (center.to_vec2() - card.center().to_vec2() * zoom).into(),
    )
}

#[test]
fn focused_card_clears_minimap_and_dock() {
    let card = Rect::from_min_size(pos2(2700., -800.), vec2(780., 520.));
    let screen = vec2(800., 520.);
    for corner in ["top-right", "top-left", "bottom-right", "bottom-left"] {
        let prefs = serde_json::json!({"minimapPlacement":corner});
        let (z, pan) = focus(card, screen, 1., &prefs);
        let view = Rect::from_min_size(Pos2::ZERO, screen);
        let result = Rect::from_min_size(
            (card.min.to_vec2() * z + Vec2::from(pan)).to_pos2(),
            card.size() * z,
        );
        assert!(view.contains_rect(result));
        assert!(result.bottom() < screen.y - 60.);
        let map = crate::home::place(view, vec2(190., 122.), &prefs["minimapPlacement"]);
        assert!(!result.intersects(map))
    }
    assert_eq!(focus(card, vec2(1440., 968.), 1., &Value::Null).0, 1.);
}
