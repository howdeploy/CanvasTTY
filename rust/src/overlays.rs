use crate::*;
use std::sync::atomic::Ordering;

#[derive(Default)]
pub struct Shade {
    pending: Option<u64>,
    background: Option<TextureHandle>,
    fade: easing::Transition,
    slide: easing::Transition,
    pub opacity: f32,
}
struct Snapshot(&'static str);
impl Shade {
    pub fn settings(&mut self, ctx: &Context, open: bool) -> bool {
        self.apply(ctx, open, "preferences", true)
    }
    pub fn dialog(&mut self, ctx: &Context, name: &'static str) -> bool {
        self.apply(ctx, true, name, false)
    }
    fn apply(&mut self, ctx: &Context, open: bool, name: &'static str, settings: bool) -> bool {
        if !open && self.pending.is_none() {
            return false;
        }
        if open && self.background.is_none() {
            let frame = ctx.cumulative_frame_nr();
            if self.pending.is_none() {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::new(Snapshot(name))));
                self.pending = Some(frame);
                ctx.request_repaint();
                return false;
            }
            let image = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    Event::Screenshot {
                        user_data, image, ..
                    } if user_data.data.as_ref().is_some_and(|d| {
                        d.downcast_ref::<Snapshot>().is_some_and(|s| s.0 == name)
                    }) =>
                    {
                        Some(image.clone())
                    }
                    _ => None,
                })
            });
            if let Some(image) = image {
                let step = (ctx.pixels_per_point() * 14.).round().max(1.) as usize;
                self.background = Some(ctx.load_texture(
                    "settings backdrop",
                    reduce(&image, step),
                    TextureOptions::LINEAR,
                ));
            } else if frame.saturating_sub(self.pending.unwrap()) < 3 {
                ctx.request_repaint();
                return false;
            }
        }
        let fade = self
            .fade
            .run(ctx, open, if settings { 0.20 } else { 0.16 }, easing::ease);
        let slide = if name == "usage-history" {
            1.
        } else {
            self.slide
                .run(ctx, open, if settings { 0.22 } else { 0.20 }, easing::panel)
        };
        self.opacity = if settings { fade } else { slide * fade };
        if !open && fade == 0. {
            easing::transform(ctx, Id::new(name), 1., 1., 0.);
            *self = Self::default();
            return false;
        }
        easing::transform(
            ctx,
            Id::new(name),
            slide,
            if settings { 0.985 } else { 0.98 },
            if settings { 10.4 } else { 10. },
        );
        let clip = if name == "shortcut-reference" {
            ctx.screen_rect()
        } else {
            ctx.screen_rect().with_min_y(crate::titlebar::height(ctx))
        };
        if let Some(t) = &self.background {
            let pen = ctx
                .layer_painter(LayerId::background())
                .with_clip_rect(clip);
            // Four half-texel GPU samples smooth the block boundaries at a 10pt radius.
            for (offset, alpha) in samples(t.size_vec2(), fade) {
                pen.image(
                    t.id(),
                    ctx.screen_rect(),
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)).translate(offset),
                    WHITE.gamma_multiply(alpha),
                );
            }
        }
        ctx.layer_painter(LayerId::background()).rect_filled(
            clip,
            0.,
            Color32::from_rgba_unmultiplied(29, 30, 39, 143).gamma_multiply(fade),
        );
        true
    }
}
fn samples(size: Vec2, fade: f32) -> [(Vec2, f32); 4] {
    let d = vec2(0.5, 0.5) / size;
    // Source-over attenuates earlier passes. Each sample contributes fade / 4.
    [
        (-d, fade / (4. - 3. * fade)),
        (vec2(d.x, -d.y), fade / (4. - 2. * fade)),
        (vec2(-d.x, d.y), fade / (4. - fade)),
        (d, fade / 4.),
    ]
}

fn reduce(image: &ColorImage, step: usize) -> ColorImage {
    let [w, h] = image.size;
    let [cols, rows] = image.size.map(|n| n.div_ceil(step));
    let mut out = Vec::with_capacity(cols * rows);
    for y in 0..rows {
        for x in 0..cols {
            let mut sum = [0u32; 3];
            let mut count = 0u32;
            for j in (y * h / rows..(y + 1) * h / rows).step_by(3) {
                for i in (x * w / cols..(x + 1) * w / cols).step_by(3) {
                    let c = image.pixels[j * w + i];
                    sum[0] += u32::from(c.r());
                    sum[1] += u32::from(c.g());
                    sum[2] += u32::from(c.b());
                    count += 1
                }
            }
            let [r, g, b] = sum.map(|n| (n / count) as u8);
            out.push(Color32::from_rgb(r, g, b))
        }
    }
    ColorImage::new([cols, rows], out)
}

impl Canvas {
    pub fn attention(&mut self, ctx: &Context) {
        self.notifications.update(
            ctx,
            &self.w.cards,
            &self.panel.about.journal,
            !self.quitting && self.w.prefs["attentionNotifications"] == true,
            usize::from(self.w.prefs["locale"] == "en"),
        );
        let mut first = false;
        let mut alerts = Vec::new();
        let mut save = false;
        for c in &mut self.w.cards {
            save |= c.sync_session();
            let signalled = c
                .session
                .as_ref()
                .is_some_and(|s| s.events.attention.swap(false, Ordering::AcqRel));
            if border::terminal(c) && matches!(card_summary::state(c), "needs_approval" | "failed")
            {
                first |= signalled && !self.alerts.contains(&c.id);
                alerts.push(c.id);
            }
        }
        // A raised card changes the stacking order, not the order of this list.
        alerts.sort_unstable();
        self.alerts = alerts;
        if save {
            self.changed(ctx);
        }
        if first && self.w.prefs["attentionNotifications"] == true && !ctx.input(|i| i.focused) {
            ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(
                UserAttentionType::Informational,
            ));
        }
        if self.w.prefs["attentionQueueVisible"] != true || self.alerts.is_empty() || self.modal() {
            return;
        }
        let view = ctx.screen_rect().with_min_y(titlebar::height(ctx));
        let bounds = self.panels(view).attention;
        let l = usize::from(self.w.prefs["locale"] == "en");
        let text = |key| settings::text(key, l);
        Area::new("attention".into())
            .order(Order::Foreground)
            .fixed_pos(bounds.min)
            .show(ctx, |ui| {
                Frame::popup(ui.style())
                    .inner_margin(Margin::symmetric(11, 9))
                    .corner_radius(12.)
                    .fill(Color32::from_rgba_unmultiplied(40, 41, 52, 230))
                    .show(ui, |ui| {
                        ui.set_width((bounds.width() - 22.).max(1.));
                        ui.spacing_mut().item_spacing.y = 4.;
                        ui.label(
                            RichText::new(text("needsAttention").to_uppercase())
                                .font(fonts::strong(11.))
                                .color(Color32::from_white_alpha(174)),
                        )
                        .on_hover_text(text("needsAttentionHint"));
                        if bounds.height() >= 95. {
                            ui.label(
                                RichText::new(text("needsAttentionCaption"))
                                    .size(10.)
                                    .color(Color32::from_white_alpha(157)),
                            );
                        }
                        ScrollArea::vertical()
                            .max_height((bounds.bottom() - ui.cursor().top() - 9.).max(26.))
                            .show(ui, |ui| {
                                for id in &self.alerts {
                                    if let Some(card) = self.w.cards.iter().find(|c| c.id == *id)
                                        && attention_row(ui, card, l)
                                    {
                                        self.jump = Some(*id);
                                        self.full = None;
                                    }
                                }
                            });
                    });
            });
    }
}
fn attention_row(ui: &mut Ui, c: &Card, l: usize) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 26.), Sense::click());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let (key, _) = card_summary::status(card_summary::state(c), c.kind);
    let status = settings::text(key, l);
    let title = card_summary::title(c);
    response.widget_info(|| {
        WidgetInfo::labeled(WidgetType::Button, true, format!("{title} · {status}"))
    });
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    if response.hovered() || response.has_focus() {
        painter.rect_filled(rect, 7., Color32::from_white_alpha(30));
    }
    let tag = painter.text(
        rect.right_center() - vec2(6., 0.),
        Align2::RIGHT_CENTER,
        status,
        fonts::strong(12.),
        WHITE,
    );
    let width = (tag.left() - rect.left() - 13.).max(1.);
    let label = card_summary::line(&painter, &title, fonts::strong(12.), WHITE, width, 0.);
    painter.galley(
        rect.left_center() + vec2(6., -label.size().y * 0.5),
        label,
        WHITE,
    );
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.label(title.as_ref());
            if !c.error.is_empty() {
                ui.label(&c.error);
            } else if let Some(code) = c
                .session
                .as_ref()
                .and_then(|s| s.events.status.get()?.code())
            {
                ui.label(format!(
                    "{}{code}",
                    settings::text("failureSummaryExitCode", l)
                ));
            }
        })
        .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dialog_blur_has_no_offset_or_extra_darkening_during_transition() {
        for fade in [0., 0.12, 0.5, 0.88, 1.] {
            let mut left = 1.;
            let mut shift = Vec2::ZERO;
            for (offset, alpha) in samples(vec2(103., 65.), fade).into_iter().rev() {
                assert!((left * alpha - fade / 4.).abs() < 1e-6);
                shift += offset * (left * alpha);
                left *= 1. - alpha;
            }
            assert!(shift.length() < 1e-6 && (1. - left - fade).abs() < 1e-6);
        }
    }
    #[test]
    fn reduced_texture_preserves_edges() {
        let before = ColorImage::filled([37, 31], Color32::LIGHT_BLUE);
        let after = reduce(&before, 12);
        assert_eq!(after.size, [4, 3]);
        assert!(after.pixels.iter().all(|v| *v == Color32::LIGHT_BLUE))
    }
}
