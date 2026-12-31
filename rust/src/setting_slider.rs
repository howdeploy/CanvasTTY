use super::Palette;
use eframe::egui::*;

/// Keep egui's keyboard, accessibility and pointer handling. Only this track
/// has the transparent checkerboard used by WindowTransparencySettings.
pub(super) fn alpha(ui: &mut Ui, value: &mut u64, c: Palette, label: &str) -> Response {
    let width = ui.available_width().max(1.);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 30.), Sense::hover());
    let badge = rect.with_min_x(rect.right() - (width * 0.34).min(55.));
    let track = rect.with_max_x((badge.left() - 10.).max(rect.left() + 1.));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(track)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.spacing_mut().slider_width = track.width();
    child.spacing_mut().interact_size.y = 22.;
    child.set_opacity(0.);
    let mut percent = *value;
    let response = child
        .add(
            Slider::new(&mut percent, 0..=100)
                .step_by(1.)
                .show_value(false),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    if response.is_pointer_button_down_on() {
        response.request_focus();
    }
    if response.changed() {
        *value = percent;
    }
    response.widget_info(|| WidgetInfo::slider(true, percent as f64, label));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let p = ui.painter();
    let bar = Rect::from_center_size(track.center(), vec2(track.width(), 9.));
    let light = c.base.lerp_to_gamma(c.fg, 0.24);
    p.rect_filled(bar, 5., c.base);
    let mut mesh = Mesh::default();
    for i in 0..(bar.width() / 4.5).ceil() as usize {
        let x = bar.left() + i as f32 * 4.5;
        let r = Rect::from_min_size(pos2(x, bar.top() + 4.5 * (i % 2) as f32), Vec2::splat(4.5))
            .intersect(bar);
        mesh.add_colored_rect(r, light);
    }
    let base = mesh.vertices.len() as u32;
    for (point, alpha) in [
        (bar.left_top(), 1.),
        (bar.right_top(), 0.),
        (bar.left_bottom(), 1.),
        (bar.right_bottom(), 0.),
    ] {
        mesh.colored_vertex(point, c.accent.gamma_multiply(alpha));
    }
    mesh.add_triangle(base, base + 1, base + 2);
    mesh.add_triangle(base + 2, base + 1, base + 3);
    p.add(mesh);
    let radius = 8.8;
    let center = pos2(
        lerp(track.x_range().shrink(radius), percent as f32 * 0.01),
        bar.center().y,
    );
    if response.is_pointer_button_down_on() {
        p.circle_filled(center, 13., c.accent.gamma_multiply(0.25));
    }
    if response.has_focus() {
        p.rect_stroke(track, 6., (1.5, c.accent), StrokeKind::Outside);
    }
    p.circle_filled(center, radius, c.base);
    p.circle_stroke(center, radius + 0.5, (1., c.accent));
    p.circle_filled(center, radius - 2.3, c.accent);
    p.rect_filled(badge, 7., c.secondary);
    p.text(
        badge.center(),
        Align2::CENTER_CENTER,
        format!("{percent}%"),
        crate::fonts::code(11.),
        c.contrast(),
    );
    response
}

pub fn slider(
    ui: &mut Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    step: f64,
    output: &str,
    c: Palette,
) -> Response {
    let width = ui.available_width().max(1.);
    let (rect, outer) = ui.allocate_exact_size(vec2(width, 34.), Sense::hover());
    let label_width = 60_f32.min(width * 0.42);
    let badge = Rect::from_center_size(
        rect.right_center() - vec2(label_width / 2., 0.),
        vec2(label_width, 31.),
    );
    let track = rect.with_max_x((badge.left() - 12.).max(rect.left() + 1.));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(track)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.spacing_mut().slider_width = track.width();
    child.spacing_mut().interact_size.y = 18.;
    child.visuals_mut().selection.bg_fill = c.accent;
    child.visuals_mut().extreme_bg_color = c.fg.gamma_multiply(0.18);
    child.visuals_mut().widgets.inactive.bg_fill = c.fg.gamma_multiply(0.18);
    let (lo, hi) = (*range.start(), *range.end());
    child.visuals_mut().widgets.hovered.bg_fill = c.accent.lerp_to_gamma(c.fg, 0.2);
    child.visuals_mut().widgets.active.bg_fill = c.accent;
    let mut draft = *value;
    let response = child.add(
        Slider::new(&mut draft, range)
            .clamping(SliderClamping::Edits)
            .step_by(step)
            .show_value(false)
            .trailing_fill(true)
            .handle_shape(eframe::egui::style::HandleShape::Circle),
    );
    if response.changed() {
        *value = draft;
    }
    let radius = response.rect.height() / 2.5;
    let travel = response.rect.x_range().shrink(radius);
    let amount = ((*value - lo) / (hi - lo).max(f64::EPSILON)).clamp(0., 1.) as f32;
    let center = pos2(lerp(travel, amount), response.rect.center().y);
    ui.painter().circle_filled(center, radius + 0.7, c.accent);
    ui.painter().rect_filled(badge, 8., c.secondary);
    ui.painter().text(
        badge.center(),
        Align2::CENTER_CENTER,
        output,
        crate::fonts::code(12.),
        crate::BASE,
    );
    response.union(outer)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transparency_track_responds_to_a_pointer_drag_and_keyboard() {
        let ctx = Context::default();
        let settings = crate::settings::defaults();
        crate::fonts::apply(&ctx, &settings);
        let mut pct = 10u64;
        let mut frame = |events: Vec<Event>| {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400., 100.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        alpha(
                            ui,
                            &mut pct,
                            crate::controls::palette(&settings),
                            "Terminal",
                        );
                    });
                },
            );
            pct
        };
        let start = pos2(43., 23.);
        let end = pos2(241., 23.);
        let click = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        frame(vec![]);
        frame(vec![Event::PointerMoved(start)]);
        frame(vec![click(start, true)]);
        frame(vec![Event::PointerMoved(end)]);
        let value = frame(vec![click(end, false)]);
        assert!((69..=78).contains(&value), "{value}");
        let right = |pressed| Event::Key {
            key: Key::ArrowRight,
            pressed,
            repeat: false,
            physical_key: None,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(frame(vec![right(true), right(false)]), value + 1);
    }
    #[test]
    fn keeps_value_and_fills_available_width() {
        let ctx = Context::default();
        let settings = crate::settings::defaults();
        crate::fonts::apply(&ctx, &settings);
        for width in [180., 220., 360., 560.] {
            let mut value = 0.37;
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 80.))),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        let available = ui.available_width();
                        let response = slider(
                            ui,
                            &mut value,
                            0.0..=1.,
                            0.1,
                            "37%",
                            crate::controls::palette(&settings),
                        );
                        assert!(!response.changed());
                        assert_eq!(response.rect.size(), vec2(available, 34.));
                    });
                },
            );
            assert_eq!(value, 0.37);
        }
    }
}
