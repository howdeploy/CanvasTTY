use super::{Monitor, Row, Window};
use crate::{
    card_summary,
    controls::{self, Palette},
    fonts, launcher,
    settings::text,
    skin::Skin,
};
use eframe::egui::*;
use serde_json::Value;
fn percent(value: f64, l: usize) -> String {
    let s = format!("{value:.1}");
    let s = s.strip_suffix(".0").unwrap_or(&s);
    if l == 0 {
        format!("{}%", s.replace('.', ","))
    } else {
        format!("{s}%")
    }
}
fn countdown(reset: i64, now: i64, l: usize) -> String {
    let minutes = reset.saturating_sub(now).saturating_add(59_999) / 60_000;
    if reset <= now {
        return ["Сброс", "Reset"][l].into();
    }
    if minutes < 1440 {
        return format!("{:02}:{:02}", minutes / 60, minutes % 60);
    }
    format!(
        "{}{} {:02}{}",
        minutes / 1440,
        ["д", "d"][l],
        minutes % 1440 / 60,
        ["ч", "h"][l]
    )
}
fn label(p: &Painter, r: Rect, name: &str, font: FontId, color: Color32) {
    if r.is_positive() {
        let galley = card_summary::line(p, name, font, color, r.width(), 0.);
        p.galley(
            r.left_center() - vec2(0., galley.size().y * 0.5),
            galley,
            color,
        )
    }
}
fn usage_labels(used: Option<f64>, l: usize) -> (String, String) {
    let Some(used) = used else {
        return ("—".into(), ["Нет данных", "No data"][l].into());
    };
    (
        percent(used, l),
        format!(
            "{} · {}",
            text("limitUsed", l),
            text("limitLeftPercent", l).replace("{percent}", &percent(100. - used, l))
        ),
    )
}

fn metric(
    p: &Painter,
    rect: Rect,
    window: &Window,
    c: Palette,
    now: i64,
    l: usize,
    z: f32,
) -> String {
    let (value, detail) = usage_labels(window.percent, l);
    let grouped = window.bucket.is_some();
    let narrow = rect.width() < 350. * z;
    let size = if grouped {
        12.
    } else if narrow || rect.height() < 43. * z {
        20.
    } else {
        27.
    };
    let reset = window
        .reset
        .filter(|&t| !grouped || t > now - 3_600_000)
        .map(|t| countdown(t, now, l))
        .unwrap_or_default();
    let center = rect.center().y;
    let h = rect.height().min(
        if grouped {
            24.
        } else if narrow {
            54.
        } else {
            40.
        } * z,
    );
    let top = center - h / 2.;
    let bar = h.min(if grouped || narrow { 4. } else { 6. } * z);
    let y = top + (h - bar) * 0.43;
    let reset_rect = p.text(
        pos2(rect.right(), y),
        Align2::RIGHT_CENTER,
        &reset,
        fonts::code(if grouped || narrow { 11. } else { 14. } * z),
        c.muted,
    );
    let content = rect.with_max_x(reset_rect.left() - 8. * z);
    let meta = if let Some(name) = &window.bucket {
        let share = p.text(
            pos2(content.right(), y),
            Align2::RIGHT_CENTER,
            &value,
            fonts::code(size * z),
            c.fg,
        );
        label(
            p,
            Rect::from_min_max(
                pos2(content.left(), top),
                pos2(share.left() - 6. * z, top + h - bar - 2. * z),
            ),
            name,
            fonts::strong(11. * z),
            c.muted,
        );
        format!("{name} · {value} · {reset}")
    } else {
        let two = narrow && h >= 42. * z;
        let value_y = if two { top + 12. * z } else { y };
        let share = p.text(
            pos2(rect.left(), value_y),
            Align2::LEFT_CENTER,
            &value,
            fonts::code(size * z),
            c.fg,
        );
        let area = if two {
            Rect::from_min_max(
                pos2(rect.left(), top + 24. * z),
                pos2(rect.right(), top + h - bar - 2. * z),
            )
        } else {
            Rect::from_min_max(
                pos2(share.right() + 8. * z, y - 7. * z),
                pos2(content.right(), y + 9. * z),
            )
        };
        label(
            p,
            area,
            &detail,
            fonts::code(if two { 10.5 } else { 12. } * z),
            c.muted,
        );
        format!("{value} {detail} · {reset}")
    };
    let track = Rect::from_min_size(pos2(rect.left(), top + h - bar), vec2(rect.width(), bar));
    p.rect_filled(
        track,
        (bar / 2.).round() as u8,
        Color32::from_white_alpha(31),
    );
    if let Some(used) = window.percent.filter(|v| *v > 0.) {
        p.rect_filled(
            track.with_max_x(track.left() + track.width() * used as f32 / 100.),
            (bar / 2.).round() as u8,
            Color32::from_white_alpha(199),
        );
    }
    meta
}

fn row_height(item: &Row, space: f32, z: f32, count: usize) -> f32 {
    let min = if count > 1 {
        count as f32 * 24. + 5.
    } else {
        43.
    } + if item.target.name.is_empty() { 0. } else { 18. };
    space.max(min * z)
}
pub(super) fn empty_label(prefs: &Value, l: usize) -> String {
    let Some(selected) = prefs["homeLimitProviders"]
        .as_array()
        .filter(|a| !a.is_empty())
    else {
        return text("noVisibleLimits", l).into();
    };
    let disabled = crate::accounts::read_profiles(prefs).iter().any(|p| {
        !p.limits_enabled && !p.executable_only && selected.iter().any(|id| id == &p.provider)
    });
    let reason = if disabled {
        [
            "Для выбранных профилей выключено чтение лимитов",
            "Limit reads are off for the selected profiles",
        ][l]
    } else {
        text("limitCliNotFound", l)
    };
    format!("{reason} · {}", text("limitsSettingsPath", l))
}
impl Monitor {
    pub fn show(
        &self,
        ui: &mut Ui,
        id: Id,
        rect: Rect,
        z: f32,
        prefs: &Value,
        skin: &mut Skin,
    ) -> bool {
        let now = chrono::Utc::now().timestamp_millis();
        let l = usize::from(prefs["locale"] == "en");
        let c = controls::palette(prefs);
        let enabled = |row: &&Row| {
            prefs["homeLimitProviders"].as_array().is_some_and(|a| {
                a.iter().any(|v| {
                    v.as_str()
                        .is_some_and(|v| crate::APPS[row.target.kind].eq_ignore_ascii_case(v))
                })
            })
        };
        let n = self.rows.iter().filter(enabled).count();
        let dense = n >= 4;
        let inner = rect.shrink(if dense { 10. } else { 13. } * z);
        if !inner.is_positive() {
            return false;
        }
        let background = controls::background(prefs, "widget", c.soft);
        if n == 0 {
            let p = ui.painter().with_clip_rect(inner.intersect(ui.clip_rect()));
            let msg = empty_label(prefs, l);
            let mut job = text::LayoutJob::simple(
                msg.clone(),
                FontId::proportional(16. * z),
                c.fg,
                (inner.width() - 6. * z).max(1.),
            );
            job.sections[0].format.underline = Stroke::new(z, c.fg);
            // Hinting rounds each glyph separately, so a width ratio alone can still wrap.
            let mut galley = p.layout_job(job.clone());
            for size in [15., 14., 13.5] {
                if galley.rows.len() <= 1 {
                    break;
                }
                let format = &mut job.sections[0].format;
                format.font_id.size = size * z;
                format.extra_letter_spacing = -0.3 * z;
                galley = p.layout_job(job.clone());
            }
            p.galley(inner.center() - galley.size() * 0.5, galley, c.fg);
            let res = ui
                .interact(inner, id, Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &msg));
            return res.clicked();
        }
        let mut list = ui.new_child(
            UiBuilder::new()
                .id_salt(id)
                .max_rect(inner)
                .layout(Layout::top_down(Align::Min)),
        );
        list.set_clip_rect(ui.clip_rect().intersect(inner));
        let gap = if dense { 6. } else { 9. } * z;
        list.spacing_mut().item_spacing.y = gap;
        let space = (inner.height() - gap * (n - 1) as f32) / n as f32;
        let mut settings = false;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(&mut list, |ui| {
                for row in self.rows.iter().filter(enabled) {
                    let preferred = Window::preferred(&row.data, now);
                    let groups = Window::groups(&row.data, now);
                    let height = row_height(row, space, z, groups.len());
                    let unavailable = preferred.is_none() && groups.len() < 2;
                    let clickable = unavailable && row.problem != Some("limitLoading");
                    let (r, response) = ui.allocate_exact_size(
                        vec2(ui.available_width(), height),
                        if clickable {
                            Sense::click()
                        } else {
                            Sense::hover()
                        },
                    );
                    if !ui.is_rect_visible(r) {
                        continue;
                    }
                    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                    p.rect_filled(r, (12. * z) as u8, background);
                    if !unavailable && row.problem.is_some() {
                        p.rect_filled(
                            r.with_max_x(r.left() + 3. * z),
                            1.,
                            Color32::from_rgb(239, 208, 132),
                        );
                    }
                    let narrow = inner.width() < 440. * z || height < 48. * z;
                    let offset = if narrow { 25. } else { 35. } * z;
                    skin.provider(
                        &p,
                        row.target.kind,
                        r.left_center() + vec2(offset, 0.),
                        if narrow { 24. } else { 36. } * z,
                    );
                    let mut content = r
                        .with_min_x(r.left() + offset * 2.)
                        .with_max_x(r.right() - 12. * z);
                    if !content.is_positive() {
                        continue;
                    }
                    let mut title = launcher::label(row.target.kind, l).to_owned();
                    if !row.target.name.is_empty() {
                        title.push_str(" · ");
                        title.push_str(&row.target.name);
                        label(
                            &p,
                            content.with_max_y(content.top() + 20. * z),
                            &row.target.name,
                            fonts::strong(12. * z),
                            c.muted,
                        );
                        content = content.with_min_y(content.top() + 18. * z)
                    }
                    if groups.len() > 1 {
                        let h = content.height() / groups.len() as f32;
                        for (i, w) in groups.iter().enumerate() {
                            let group = Rect::from_min_size(
                                content.min + vec2(0., h * i as f32),
                                vec2(content.width(), h),
                            );
                            title.push('\n');
                            title.push_str(&metric(&p, group, w, c, now, l, z));
                        }
                    } else if let Some(w) = preferred {
                        title.push_str(" · ");
                        title.push_str(&metric(&p, content, w, c, now, l, z));
                    }
                    if unavailable {
                        let reason = row.problem.unwrap_or_else(|| {
                            if row.data.iter().any(|w| w.main && w.percent.is_some()) {
                                "limitResetUnavailable"
                            } else {
                                "limitPercentageUnavailable"
                            }
                        });
                        let message = text(reason, l);
                        title.push_str(" · ");
                        title.push_str(message);
                        let (top, bottom) = if clickable {
                            (
                                content.with_max_y(content.center().y),
                                content.with_min_y(content.center().y),
                            )
                        } else {
                            (content, content)
                        };
                        label(
                            &p,
                            if clickable {
                                top.with_min_y(top.bottom() - 18. * z)
                            } else {
                                top
                            },
                            message,
                            fonts::strong(13. * z),
                            c.muted,
                        );
                        if clickable {
                            let link = bottom.with_max_y(bottom.top() + 16. * z);
                            let font = fonts::strong(if narrow { 9. } else { 10.5 } * z);
                            let ink = if response.hovered() || response.has_focus() {
                                c.fg
                            } else {
                                c.muted
                            };
                            let galley = card_summary::line(
                                &p,
                                text("limitsSettingsPath", l),
                                font,
                                ink,
                                link.width(),
                                0.,
                            );
                            let start = link.left_center() - vec2(0., galley.size().y / 2.);
                            p.hline(
                                start.x..=start.x + galley.size().x,
                                start.y + galley.size().y,
                                (z, ink),
                            );
                            p.galley(start, galley, ink);
                            settings |= response.clicked();
                            response.clone().on_hover_cursor(CursorIcon::PointingHand);
                        }
                    } else if let Some(key) = row.problem {
                        title.push_str(" · ");
                        title.push_str(text(key, l));
                    }
                    response.widget_info(|| {
                        WidgetInfo::labeled(
                            if clickable {
                                WidgetType::Button
                            } else {
                                WidgetType::Label
                            },
                            true,
                            &title,
                        )
                    });
                    response.on_hover_text(title);
                }
            });
        settings
    }
}

#[test]
fn reset_and_used_share_localize_like_home() {
    assert_eq!(percent(90., 0), "90%");
    assert_eq!(percent(21.3, 0), "21,3%");
    assert_eq!(percent(0.5, 1), "0.5%");
    assert_eq!(countdown(100, 100, 0), "Сброс");
    assert_eq!(countdown(100, 100, 1), "Reset");
    assert_eq!(countdown(101, 100, 1), "00:01");
    assert_eq!(countdown(3_600_001, 0, 1), "01:01");
    assert_eq!(countdown(86_400_000, 0, 0), "1д 00ч");
    assert_eq!(countdown(90_000_000, 0, 1), "1d 01h");
}

#[test]
fn missing_quota_is_distinct_from_unused_quota() {
    for l in [0, 1] {
        let (value, detail) = usage_labels(None, l);
        assert_eq!(value, "—");
        assert!(!detail.contains('%'));
        let (value, detail) = usage_labels(Some(0.), l);
        assert_eq!(value, "0%");
        assert!(detail.contains("100%"));
    }
}
