use crate::{Card, controls, fonts, settings, skin};
use eframe::egui::*;
use serde_json::Value;

pub const MIN: Vec2 = vec2(180., 140.);
pub const MAX: Vec2 = vec2(1000., 800.);
pub const HEADER: f32 = 13. * 3.15;
pub(crate) const LIMIT: usize = 20_000;

// The reference uses a textarea. Its limit counts UTF-16 units, not bytes or Rust chars.
struct Note(String);
impl TextBuffer for Note {
    fn type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<Self>()
    }
    fn is_mutable(&self) -> bool {
        true
    }
    fn as_str(&self) -> &str {
        &self.0
    }
    fn delete_char_range(&mut self, range: std::ops::Range<usize>) {
        self.0.delete_char_range(range)
    }
    fn insert_text(&mut self, text: &str, at: usize) -> usize {
        let mut space = LIMIT.saturating_sub(self.0.encode_utf16().count());
        let end = text
            .char_indices()
            .find_map(|(i, ch)| {
                if ch.len_utf16() > space {
                    Some(i)
                } else {
                    space -= ch.len_utf16();
                    None
                }
            })
            .unwrap_or(text.len());
        self.0.insert_text(&text[..end], at)
    }
}
fn ink(p: &Value) -> Color32 {
    controls::rgb(match p["appSkin"].as_str() {
        Some("atelier") => 0x181512,
        Some("signal") => 0x0f1216,
        Some("greenhouse") => 0x08110b,
        Some("midnight") => 0x040810,
        _ => match p["palette"].as_str() {
            Some("lilac") => 0x362f3a,
            Some("night") => 0x252936,
            _ => 0x30313d,
        },
    })
}
pub fn paper(p: &Value) -> Color32 {
    controls::rgb(match p["palette"].as_str() {
        Some("lilac") => 0xf3d18c,
        Some("night") => 0xe8c36e,
        _ => 0xefd084,
    })
}
pub fn colors(p: &Value) -> (Color32, Color32) {
    let c = controls::palette(p);
    if matches!(
        p["appSkin"].as_str(),
        Some("midnight" | "signal" | "greenhouse" | "atelier")
    ) {
        (c.soft, c.fg)
    } else {
        (paper(p), ink(p))
    }
}
pub fn font(z: f32) -> FontId {
    FontId::new((13. * z).max(2.), FontFamily::Name("note".into()))
}
pub(crate) fn surface(
    ui: &mut Ui,
    rect: Rect,
    header: Rect,
    z: f32,
    id: Id,
    prefs: &Value,
    allow_close: bool,
) -> (Rect, bool) {
    let pal = controls::palette(prefs);
    let (bg, _) = colors(prefs);
    let yellow = paper(prefs);
    let black = ink(prefs);
    let fill = |v| controls::background(prefs, "note", v);
    let l = usize::from(prefs["locale"] == "en");
    let title = settings::text("stickyNote", l);
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let h = header.shrink(z);
    let radius = (14. * z).round() as u8;
    p.rect_filled(
        h,
        CornerRadius {
            nw: radius,
            ne: radius,
            ..Default::default()
        },
        fill(yellow.lerp_to_gamma(pal.secondary, 0.24)),
    );
    let left = h.left_center() + vec2(17.68 * z, 0.);
    skin::glyph(&p, left, "sticky-note", 12. * z, black);
    p.text(
        left + vec2(11.7 * z, 0.),
        Align2::LEFT_CENTER,
        title.to_uppercase(),
        fonts::code(10.4 * z),
        black,
    );
    let close_clicked = if allow_close {
        let close = Rect::from_center_size(
            h.right_center() - vec2(20.5 * z, 0.),
            Vec2::splat(27.95 * z),
        );
        let res = ui
            .interact(close, id.with("note-close"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(settings::text("close", l));
        res.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Button, true, settings::text("close", l))
        });
        let hover = crate::easing::state(
            ui.ctx(),
            res.id.with("hover"),
            res.hovered() || res.has_focus(),
            0.15,
            crate::easing::ease,
        );
        p.rect_filled(
            close,
            (7. * z).round() as u8,
            black
                .gamma_multiply(0.06)
                .lerp_to_gamma(controls::rgb(0xe3615e), hover),
        );
        skin::glyph(
            &p,
            close.center(),
            "close",
            16. * z,
            black
                .gamma_multiply(0.72)
                .lerp_to_gamma(Color32::WHITE, hover),
        );
        res.clicked()
    } else {
        false
    };
    let body = rect.shrink(z).with_min_y(header.bottom());
    let input_id = id.with("note");
    let focus = ui.memory(|m| m.has_focus(input_id));
    let border = if focus {
        pal.accent
    } else {
        pal.muted.gamma_multiply(0.25)
    };
    let rounded = CornerRadius {
        nw: (6. * z) as u8,
        ne: (6. * z) as u8,
        sw: radius,
        se: radius,
    };
    p.rect_filled(body, rounded, fill(bg));
    p.rect_stroke(body, rounded, (z, border), StrokeKind::Inside);
    p.rect_stroke(
        rect,
        radius,
        (z, yellow.lerp_to_gamma(pal.base, 0.38)),
        StrokeKind::Inside,
    );
    let pad = (13. * z).round().max(1.);
    let content = body.shrink(pad);
    (content, close_clicked)
}
pub(crate) fn request_edit(ctx: &Context, card: u64) {
    ctx.data_mut(|d| d.insert_temp(Id::new(("card", card)).with("edit-note"), true));
    ctx.request_repaint();
}

pub fn show(
    ui: &mut Ui,
    c: &mut Card,
    rect: Rect,
    header: Rect,
    z: f32,
    id: Id,
    prefs: &Value,
) -> (bool, bool) {
    let (content, closed) = surface(ui, rect, header, z, id, prefs, true);
    let input_id = id.with("note");
    let pal = controls::palette(prefs);
    let (_, fg) = colors(prefs);
    let l = usize::from(prefs["locale"] == "en");
    let mut editor = ui.new_child(
        UiBuilder::new()
            .max_rect(content)
            .id_salt(input_id)
            .layout(Layout::top_down(Align::Min)),
    );
    editor.set_clip_rect(content.intersect(ui.clip_rect()));
    editor.visuals_mut().selection.bg_fill = pal.accent.gamma_multiply(0.48);
    let mut note = Note(std::mem::take(&mut c.note));
    let changed = ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(&mut editor, |ui| {
            let mut layout = |ui: &Ui, buf: &dyn TextBuffer, width: f32| {
                let mut job =
                    text::LayoutJob::simple(buf.as_str().into(), font(z), fg, width.max(1.));
                job.sections[0].format.line_height = Some((19.5 * z).max(2.));
                ui.fonts(|f| f.layout_job(job))
            };
            let edit = ui.add(
                TextEdit::multiline(&mut note)
                    .id(input_id)
                    .frame(false)
                    .margin(0.)
                    .min_size(vec2(0., content.height()))
                    .desired_width(f32::INFINITY)
                    .font(font(z))
                    .text_color(fg)
                    .layouter(&mut layout)
                    .hint_text(
                        RichText::new(settings::text("stickyNotePlaceholder", l))
                            .font(font(z))
                            .color(fg.gamma_multiply(0.63)),
                    ),
            );
            // The closing palette still blocks the canvas when the editor first registers.
            if ui.data_mut(|d| d.remove_temp::<bool>(id.with("edit-note"))) == Some(true) {
                edit.request_focus();
                ui.ctx().request_repaint();
            }
            edit.changed()
        })
        .inner;
    c.note = note.0;
    if changed {
        c.note_checked = false
    }
    (changed, closed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sticky_note_limits_accept_complete_unicode_and_keep_imported_text() {
        let mut s = Note("a".repeat(LIMIT - 3));
        assert_eq!(s.insert_text("你😀好", 0), 2);
        assert_eq!(s.0.encode_utf16().count(), LIMIT);
        s.delete_char_range(0..1);
        assert_eq!(s.insert_text("😀", 0), 0);
        s.0.push_str("old");
        let prior = s.0.clone();
        assert_eq!(s.insert_text("X", 0), 0);
        assert_eq!(s.0, prior);
    }
    #[test]
    fn note_palette_respects_skinned_editor() {
        let p = serde_json::json!({"appSkin":"midnight","palette":"night"});
        assert_eq!(
            colors(&p),
            (controls::rgb(0x1d2b45), controls::rgb(0xf8fafc))
        );
        assert_eq!(paper(&p), controls::rgb(0xe8c36e));
        assert_eq!(colors(&Value::Null).0, paper(&Value::Null));
        assert_eq!(HEADER, 40.95);
    }
}
