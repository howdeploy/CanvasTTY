use crate::*;

// v2.2.2 shared/browserCanvasHud.ts. Native macOS fullscreen removes the traffic-light row.
fn bar_height(mac: bool, fullscreen: bool) -> f32 {
    match (mac, fullscreen) {
        (true, true) => 0.,
        (true, false) => 32.,
        _ => 44.,
    }
}
pub(crate) fn height(ctx: &Context) -> f32 {
    bar_height(
        cfg!(target_os = "macos"),
        ctx.input(|i| i.viewport().fullscreen == Some(true)),
    ) / ctx.zoom_factor()
}
#[test]
fn chrome_height_matches_owner_and_browser_hud() {
    assert_eq!(bar_height(true, true), 0.);
    assert_eq!(bar_height(true, false), 32.);
    for fullscreen in [true, false] {
        assert_eq!(bar_height(false, fullscreen), 44.);
    }
}

fn margin(rect: Rect, pos: Pos2) -> Option<(ResizeDirection, CursorIcon)> {
    use CursorIcon::{ResizeHorizontal, ResizeNeSw, ResizeNwSe, ResizeVertical};
    use ResizeDirection::*;
    if !rect.contains(pos) {
        return None;
    }
    let edge = |v: f32, min: f32, max: f32| {
        if v < min + 4. {
            -1
        } else if v > max - 4. {
            1
        } else {
            0
        }
    };
    Some(
        match (
            edge(pos.x, rect.left(), rect.right()),
            edge(pos.y, rect.top(), rect.bottom()),
        ) {
            (-1, -1) => (NorthWest, ResizeNwSe),
            (1, 1) => (SouthEast, ResizeNwSe),
            (-1, 1) => (SouthWest, ResizeNeSw),
            (1, -1) => (NorthEast, ResizeNeSw),
            (-1, 0) => (West, ResizeHorizontal),
            (1, 0) => (East, ResizeHorizontal),
            (0, -1) => (North, ResizeVertical),
            (0, 1) => (South, ResizeVertical),
            _ => return None,
        },
    )
}

fn fixed(v: &ViewportInfo) -> bool {
    v.maximized == Some(true) || v.fullscreen == Some(true)
}
pub fn drag_border(ctx: &Context, raw: &mut RawInput) {
    if cfg!(target_os = "macos") || fixed(raw.viewport()) {
        return;
    }
    let screen = raw.screen_rect.unwrap_or_else(|| ctx.screen_rect());
    raw.events.retain(|event| {
        if let Event::PointerButton {
            button: PointerButton::Primary,
            pressed: true,
            pos,
            ..
        } = event
            && let Some((edge, _)) = margin(screen, *pos)
        {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(edge));
            return false;
        }
        true
    })
}
pub fn cursor(ctx: &Context) {
    if !cfg!(target_os = "macos")
        && let Some((_, icon)) = ctx.input(|i| {
            if fixed(i.viewport()) || i.pointer.any_down() {
                return None;
            }
            margin(i.screen_rect(), i.pointer.hover_pos()?)
        })
    {
        ctx.set_cursor_icon(icon)
    }
}
fn toggle(ctx: &Context) {
    ctx.send_viewport_cmd(ViewportCommand::Maximized(
        !ctx.input(|i| i.viewport().maximized.unwrap_or(false)),
    ));
}
fn controls(ui: &mut Ui, bar: Rect, l: usize) -> bool {
    let px = ui.ctx().zoom_factor().recip();
    let mut close = false;
    let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
    for (i, (image, name)) in [
        ("close", ["Закрыть", "Close"][l]),
        (
            if maximized { "copy" } else { "square" },
            if maximized {
                ["Восстановить", "Restore"][l]
            } else {
                ["Развернуть", "Maximize"][l]
            },
        ),
        ("minus", ["Свернуть", "Minimize"][l]),
    ]
    .into_iter()
    .enumerate()
    {
        let r = Rect::from_min_size(
            bar.right_top() - vec2(46. * px * (i + 1) as f32, 0.),
            vec2(46. * px, bar.height()),
        );
        let response = ui.interact(r, Id::new(("window", i)), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
        let hover = crate::easing::hover(&response, 0.15);
        if hover > 0. {
            ui.painter().rect_filled(
                r,
                0.,
                if i == 0 {
                    Color32::from_rgb(216, 91, 97)
                } else {
                    Color32::from_white_alpha(26)
                }
                .gamma_multiply(hover),
            );
        }
        glyph(
            ui.painter(),
            r.center(),
            image,
            [18., 16., 17.][i] * px,
            Color32::from_white_alpha(194).lerp_to_gamma(WHITE, hover),
        );
        if response.on_hover_text(name).clicked() {
            match i {
                0 => close = true,
                1 => toggle(ui.ctx()),
                _ => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
            }
        }
    }
    close
}

impl Canvas {
    pub fn request_exit(&mut self, ctx: &Context, requested: bool) {
        if self.approved {
            return;
        }
        if self.w.prefs["confirmCloseWindow"] == true || self.dirty_materials() {
            self.quitting = true;
        } else if self.save_now() {
            self.approved = true;
            if !requested {
                ctx.send_viewport_cmd(ViewportCommand::Close)
            }
            return;
        }
        if requested {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose)
        }
    }
    pub fn title_bar(&mut self, ctx: &Context) {
        let mac = cfg!(target_os = "macos");
        // The native window chrome has fixed dimensions regardless of the interface scale.
        let px = ctx.zoom_factor().recip();
        let height = if self.openani.live() {
            bar_height(mac, false) * px
        } else {
            height(ctx)
        };
        if height == 0. {
            return;
        }
        let lang = usize::from(self.w.prefs["locale"] == "en");
        let palette = controls::palette(&self.w.prefs);
        TopBottomPanel::top("titlebar")
            .exact_height(height)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(appearance::surface(&self.w.prefs).1))
            .show(ctx, |ui| {
                let r = ui.max_rect();
                ui.painter().hline(
                    r.x_range(),
                    r.bottom() - 0.5,
                    (1., Color32::from_white_alpha(20)),
                );
                let space = if mac { 0. } else { 138. * px };
                if !mac && controls(ui, r, lang) {
                    self.request_exit(ctx, false)
                }
                let right = r.right() - space - 10. * px;
                let compact = right < 505. * px;
                let width = px
                    * if compact {
                        36.
                    } else if lang == 0 {
                        188.
                    } else {
                        142.
                    };
                let usage = Rect::from_center_size(
                    pos2(right - width * 0.5, r.center().y),
                    vec2(width, px * if mac { 26. } else { 32. }),
                );
                let duo = Rect::from_center_size(
                    usage.left_center() - vec2(40. * px, 0.),
                    vec2(60., if mac { 26. } else { 30. }) * px,
                );
                let bar = ui.interact(
                    r.with_max_x(duo.left() - 5. * px),
                    Id::new("bar"),
                    Sense::click_and_drag(),
                );
                if bar.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag)
                }
                if bar.double_clicked() {
                    toggle(ctx)
                }
                let at = r.left_center() + vec2(if mac { 88.5 } else { 26.5 }, 0.) * px;
                icon(
                    ui.painter(),
                    &self.skin.icon,
                    at,
                    px * if mac { 21. } else { 25. },
                );
                let brand = ui.painter().text(
                    at + vec2(if mac { 17.5 } else { 21.5 }, 0.) * px,
                    Align2::LEFT_CENTER,
                    "CanvasTTY",
                    fonts::strong(px * if mac { 12. } else { 13. }),
                    WHITE,
                );
                let version = Rect::from_center_size(
                    brand.right_center() + vec2(56., 0.) * px,
                    vec2(97., 18.) * px,
                );
                if version.right() < duo.left() - 6. * px {
                    ui.painter().rect_filled(
                        version,
                        5.,
                        Color32::from_rgba_unmultiplied(184, 207, 153, 23),
                    );
                    ui.painter().rect_stroke(
                        version,
                        5.,
                        (1., Color32::from_rgba_unmultiplied(184, 207, 153, 87)),
                        StrokeKind::Inside,
                    );
                    ui.painter().text(
                        version.center(),
                        Align2::CENTER_CENTER,
                        concat!("RELEASE v", env!("CARGO_PKG_VERSION")),
                        fonts::code(9. * px),
                        palette.accent,
                    );
                }
                if r.width() > 1000. * px && !self.openani.live() {
                    ui.painter().text(
                        version.right_center() + vec2(8. * px, 0.),
                        Align2::LEFT_CENTER,
                        [
                            "Пространственный рабочий стол агентов",
                            "Spatial desktop for agents",
                        ][lang],
                        FontId::proportional(11. * px),
                        Color32::from_white_alpha(110),
                    );
                }
                let label = ["История использования", "Usage history"][lang];
                let history = ui.put(
                    usage,
                    Button::new("").fill(palette.accent).corner_radius(10.),
                );
                history.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
                if !compact {
                    ui.painter().text(
                        usage.center() + vec2(10. * px, 0.),
                        Align2::CENTER_CENTER,
                        label,
                        fonts::fit(ctx, label, 12. * px, usage.width() - 37. * px),
                        BASE,
                    );
                }
                if history.on_hover_text(label).clicked() {
                    self.usage = true
                }
                if ui
                    .put(
                        duo,
                        Button::new(
                            RichText::new(if self.duo.live() {
                                "● Duo"
                            } else {
                                "    Duo"
                            })
                            .color(palette.fg)
                            .font(fonts::strong(12. * px)),
                        )
                        .fill(palette.soft)
                        .corner_radius(8.),
                    )
                    .clicked()
                {
                    self.duo.open = !self.duo.open
                }
                if !self.duo.live() {
                    glyph(
                        ui.painter(),
                        duo.left_center() + vec2(13. * px, 0.),
                        "app-window",
                        13. * px,
                        palette.fg,
                    )
                }
                glyph(
                    ui.painter(),
                    usage.left_center() + vec2(if compact { 18. } else { 16. }, 0.) * px,
                    "adjust",
                    15. * px,
                    BASE,
                );
            });
    }
}

#[test]
fn window_hit_test_includes_edges_but_not_the_canvas() {
    let r = Rect::from_min_size(Pos2::ZERO, vec2(800., 552.));
    for (p, dir) in [
        (r.left_top(), ResizeDirection::NorthWest),
        (r.right_bottom(), ResizeDirection::SouthEast),
        (r.right_center(), ResizeDirection::East),
        (r.center_bottom(), ResizeDirection::South),
    ] {
        assert_eq!(margin(r, p).unwrap().0, dir)
    }
    assert!(margin(r, r.center()).is_none());
    assert!(margin(r, pos2(-10., 40.)).is_none())
}
