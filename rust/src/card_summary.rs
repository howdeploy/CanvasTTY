//! The terminal details shown below 50% zoom. Layout matches TerminalCard and cameraStore.
use crate::{
    Card, control, fonts, settings,
    skin::{Skin, glyph},
};
use eframe::egui::*;
use std::sync::Arc;

#[path = "summary_geometry.rs"]
mod geometry;

pub fn state(card: &Card) -> &'static str {
    // PTY activity is a delivery heuristic. It cannot identify an agent turn.
    if let Some(session) = &card.session
        && !session.closed()
    {
        return if card.kind == 0 {
            "idle"
        } else {
            session.signals.phase().unwrap_or("unavailable")
        };
    }
    match control::state(card) {
        "exited"
            if card
                .session
                .as_ref()
                .and_then(|s| s.events.status.get())
                .is_some_and(std::process::ExitStatus::success) =>
        {
            "done"
        }
        "exited" => "failed",
        "failed" if card.error.is_empty() => "unavailable",
        "starting" => "working",
        other => other,
    }
}
pub fn status(status: &str, kind: usize) -> (&'static str, &'static str) {
    match status {
        "working" => ("statusWorking", "loader-circle"),
        "needs_approval" => ("statusNeedsApproval", "circle-alert"),
        "done" => ("statusDone", "check"),
        "failed" => ("statusFailed", "circle-alert"),
        "unavailable" => ("statusUnavailable", ""),
        _ if kind == 0 => ("statusOpen", ""),
        _ => ("statusIdle", ""),
    }
}
pub fn title(card: &Card) -> std::borrow::Cow<'_, str> {
    if !card.title_customized
        && let Some(session) = &card.session
    {
        let reported = session.events.title.lock().unwrap();
        if !reported.trim().is_empty() {
            return std::borrow::Cow::Owned(reported.clone());
        }
    }
    std::borrow::Cow::Borrowed(&card.name)
}
pub(crate) fn line(
    p: &Painter,
    label: &str,
    font: FontId,
    color: Color32,
    width: f32,
    spacing: f32,
) -> Arc<Galley> {
    if !label.is_ascii() {
        crate::fonts::ensure(p.ctx(), label.chars());
    }
    let mut job = text::LayoutJob::simple_singleline(label.into(), font, color);
    job.wrap = text::TextWrapping::truncate_at_width(width.max(0.));
    job.sections[0].format.extra_letter_spacing = spacing;
    p.layout_job(job)
}
pub fn heading(p: &Painter, area: Rect, label: &str, z: f32) {
    if !area.is_positive() {
        return;
    }
    let t = line(
        p,
        label,
        fonts::code(14. * z),
        Color32::WHITE,
        area.width(),
        0.,
    );
    let start = area.left_center() - vec2(0., t.size().y * 0.5);
    p.with_clip_rect(area.intersect(p.clip_rect()))
        .galley(start, t, Color32::WHITE);
}

pub fn draw(
    p: &Painter,
    skin: &mut Skin,
    (kind, state): (usize, &str),
    area: Rect,
    z: f32,
    locale: usize,
    name: &str,
) {
    if !area.is_positive() {
        return;
    }
    let Some((scale, width)) = geometry::metrics(area.width() / z, area.height() / z, z) else {
        return;
    };
    // The icon, gap and text share one scale. Center only the group, never the untruncated string.
    let p = p.with_clip_rect(area.intersect(p.clip_rect()));
    let status = settings::text(status(state, kind).0, locale);
    let muted = Color32::from_white_alpha(148);
    let top = line(
        &p,
        name,
        fonts::strong(32. * scale),
        Color32::WHITE,
        width,
        -0.8 * scale,
    );
    let bottom = line(&p, status, fonts::strong(19. * scale), muted, width, 0.);
    let copy = top.size().x.max(bottom.size().x).min(width);
    let x = area.center().x - (copy + 76. * scale) * 0.5;
    let icon = pos2(x + 29. * scale, area.center().y);
    if kind == 0 {
        glyph(&p, icon, "terminal", 46. * scale, Color32::WHITE)
    } else {
        let multiplier = match kind {
            1 => 1.32,
            5 => 1.24,
            _ => 1.,
        };
        skin.provider(&p, kind, icon, 46. * scale * multiplier);
    }
    let x = x + 76. * scale;
    let half_gap = 3. * scale;
    let top_y = area.center().y - (19. * 1.1 * 0.5 * scale + half_gap);
    let bottom_y = area.center().y + (32. * 1.08 * 0.5 * scale + half_gap);
    p.galley(pos2(x, top_y - top.size().y * 0.5), top, Color32::WHITE);
    p.galley(pos2(x, bottom_y - bottom.size().y * 0.5), bottom, muted);
}

pub fn other(
    p: &Painter,
    card: &mut Card,
    area: Rect,
    z: f32,
    l: usize,
    c: crate::controls::Palette,
) {
    if !area.is_positive() {
        return;
    }
    let pen = p.with_clip_rect(area.intersect(p.clip_rect()));
    let material = card.material.is_some();
    let (icon, title, detail) = if let Some(m) = &mut card.material {
        m.hide();
        if m.draw_thumbnail(&pen, area) {
            return;
        }
        let label = m
            .path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| card.name.clone());
        (None, label, m.summary_kind(l).to_owned())
    } else if card.kind == crate::BROWSER {
        (
            Some("globe"),
            card.browser.title(l),
            card.browser.summary_url(l),
        )
    } else {
        let (name, location) = card.files.summary(&card.dir, l);
        (Some("folder-open"), name, location)
    };
    let scale = (2.5 * z)
        .min(0.5)
        .min(area.height() / if material { 67. } else { 120. });
    let width = (area.width() - 48. * z).max(1.) * if material { 0.76 } else { 1. };
    let first = line(
        &pen,
        &title,
        fonts::strong(if material { 34. } else { 31. } * scale),
        c.fg,
        width,
        -0.775 * scale,
    );
    let second = line(
        &pen,
        &detail,
        FontId::proportional(if material { 19. } else { 16. } * scale),
        c.muted,
        width,
        0.,
    );
    let gap = if material { 7. } else { 9. } * scale;
    let picture = if icon.is_some() {
        34. * scale + gap
    } else {
        0.
    };
    let mut at = area.center() - vec2(0., (picture + first.size().y + second.size().y + gap) / 2.);
    if let Some(symbol) = icon {
        glyph(&pen, at + vec2(0., 17. * scale), symbol, 34. * scale, c.fg);
        at.y += picture;
    }
    for (g, color) in [(first, c.fg), (second, c.muted)] {
        let size = g.size();
        pen.galley(at - vec2(size.x * 0.5, 0.), g, color);
        at.y += size.y + gap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regression_anchor_original_scale_and_body_copy_width() {
        let (k, w) = geometry::metrics(700., 376., 0.2).unwrap();
        assert!((k - 0.4232).abs() < 0.0001);
        assert!((w - 95.65).abs() < 0.015);
        let start = 584.15 + 70. - (w + 76. * k) / 2. + 76. * k;
        assert!((start - 622.407).abs() < 0.01);
        assert!((geometry::metrics(420., 206., 0.2).unwrap().0 - 0.2426).abs() < 0.0001);
    }
    #[test]
    fn regression_header_status_and_caption_drawn_from_the_left() {
        let ctx = Context::default();
        crate::fonts::apply(&ctx, &crate::settings::defaults());
        for (w, h) in [(700., 376.), (420., 206.), (960., 306.), (280., 106.)] {
            for z in [0.12, 0.2, 0.24, 0.3, 0.4, 0.4999] {
                let (scale, width) = geometry::metrics(w, h, z).unwrap();
                let _ = ctx.run(RawInput::default(), |ctx| {
                    let p = ctx.layer_painter(LayerId::background());
                    for text in [
                        "Codex · Моя папка с очень длинным названием проекта",
                        "Claude · RepositoryNameWithoutAnyBreaks".repeat(8).as_str(),
                    ] {
                        let g = line(
                            &p,
                            text,
                            fonts::strong(32. * scale),
                            Color32::WHITE,
                            width,
                            -0.8 * scale,
                        );
                        let visible: String = g.rows[0].glyphs.iter().map(|g| g.chr).collect();
                        assert_eq!(g.rows.len(), 1);
                        assert!(
                            visible.starts_with(if text.starts_with("Codex") {
                                "Codex"
                            } else {
                                "Claude"
                            }),
                            "{z} {w} {visible}"
                        );
                        if g.elided {
                            assert!(visible.ends_with('…'), "{visible}")
                        }
                        assert!(g.size().x <= width + 1.0, "{} > {width}", g.size().x);
                    }
                });
            }
        }
        assert_eq!(status("idle", 0).0, "statusOpen");
        assert_eq!(status("idle", 1).0, "statusIdle");
        assert_eq!(status("needs_approval", 1).0, "statusNeedsApproval");
    }
}
