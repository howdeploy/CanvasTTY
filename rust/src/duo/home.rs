//! HOME in the separate guest viewport. The document cannot create local sessions.
use super::*;
use crate::{
    controls, home, launcher, skin,
    workspace::{APPS, FILES},
};

pub(super) fn appearance(from: &Value, to: &mut Value) {
    for (name, allowed) in [
        ("appearanceFont", &["default", "serif", "mono"][..]),
        ("homeClockFont", &["pixel", "mono", "serif", "sans"][..]),
        ("homeClockDesign", &["classic", "new"][..]),
        (
            "homeAccentPreset",
            &["classic", "warm", "cool", "mono", "custom"][..],
        ),
        ("mediaFit", &["contain", "cover"][..]),
    ] {
        if from[name].as_str().is_some_and(|v| allowed.contains(&v)) {
            to[name] = from[name].clone();
        }
    }
    for name in ["clock", "settings", "media", "browser", "launcher"] {
        if let Some(color) = from["homeAccentColors"][name].as_str()
            && color.len() == 7
            && color.starts_with('#')
            && color[1..].bytes().all(|v| v.is_ascii_hexdigit())
        {
            to["homeAccentColors"][name] = json!(color);
        }
    }
}
fn tiles(doc: &Value) -> impl Iterator<Item = (&str, Rect)> {
    doc["homeLayout"]
        .as_array()
        .into_iter()
        .flatten()
        .take(64)
        .filter_map(|v| {
            let name = v["widgetId"].as_str()?;
            if !matches!(
                name,
                "core.limits"
                    | "core.sessions"
                    | "core.clock"
                    | "core.media"
                    | "core.launcher"
                    | "core.settings"
            ) || !["row", "column"]
                .iter()
                .all(|k| v[k].as_u64().is_some_and(|n| n < 48))
                || !["columnSpan", "rowSpan"]
                    .iter()
                    .all(|k| v[k].as_u64().is_some_and(|n| (1..=48).contains(&n)))
            {
                return None;
            }
            Some((name, home::tile(v)))
        })
        .take(6)
}
pub(super) fn bounds(doc: &Value) -> Rect {
    tiles(doc).map(|(_, r)| r).fold(Rect::NOTHING, Rect::union)
}

pub(super) enum Action {
    Panel,
    Launch(usize),
    Session(String, Rect),
}

impl sharing::Share {
    pub(super) fn home(
        &mut self,
        ui: &mut Ui,
        doc: &Value,
        skin: &mut crate::Skin,
        origin: Pos2,
        z: f32,
        l: usize,
    ) -> Option<Action> {
        if self.terminals_only {
            return None;
        }
        let accent = crate::appearance::home_accents(doc);
        let paused = crate::skin::motion_paused(ui);
        let c = controls::palette(doc);
        let mut action = None;
        for (name, rect) in tiles(doc) {
            let r = Rect::from_min_size(origin + rect.min.to_vec2() * z, rect.size() * z);
            if !r.intersects(ui.clip_rect()) {
                continue;
            }
            let key = name.trim_start_matches("core.");
            let fallback = match key {
                "clock" => controls::rgb(0xd8e1c5),
                "media" | "settings" => controls::rgb(0xd5a2c9),
                "launcher" => controls::rgb(0xb8cf99),
                _ => c.base,
            };
            let fill = home::color(&accent[key], fallback);
            let fg = crate::appearance::home_ink(doc, key, fill);
            let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
            let radius = (z * if key == "settings" {
                12.
            } else if key == "launcher" {
                16.
            } else {
                20.
            })
            .round() as u8;
            ui.painter()
                .add(home::tile_shadow(doc, z).as_shape(r, radius));
            p.rect_filled(r, radius, fill);
            let slot = Id::new(("shared-home", name));
            let mut open = false;
            match key {
                "clock" => {
                    let art = self.gallery.home(&p, r, doc, 1, paused);
                    let color = if art { Color32::WHITE } else { fg };
                    if art {
                        p.rect_filled(r, radius, Color32::from_black_alpha(86));
                    }
                    let now = chrono::Local::now();
                    let size = (r.width() * 0.16).min(112. * z).min(r.height() * 0.74);
                    fonts::clock_style(
                        &p,
                        r.center() - vec2(0., 12. * z),
                        &now.format("%H:%M").to_string(),
                        size,
                        &doc["homeClockFont"],
                        color,
                    );
                    p.text(
                        r.center() + vec2(0., size * 0.46),
                        Align2::CENTER_CENTER,
                        now.format("%d.%m.%Y").to_string(),
                        fonts::home(doc, 14. * z),
                        color,
                    );
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
                "launcher" => {
                    let mut items = vec![(0, "terminal", launcher::label(0, l))];
                    items.extend(
                        self.providers
                            .iter()
                            .copied()
                            .filter(|i| crate::agents::KINDS.contains(i))
                            .take(13)
                            .map(|kind| (kind, "agent", launcher::label(kind, l))),
                    );
                    items.extend([
                        (41, "globe", ["Браузер", "Browser"][l]),
                        (FILES, "folder", ["Файлы", "Files"][l]),
                    ]);
                    // Route through the existing grant-aware picker. Never run a host CLI on the guest.
                    if let Some(kind) = home::launcher_strip(ui, skin, doc, r, z, items) {
                        action = Some(Action::Launch(kind));
                    }
                }
                "sessions" => {
                    if self.cards.is_empty() {
                        p.text(
                            r.center(),
                            Align2::CENTER_CENTER,
                            crate::settings::text("noActiveSessions", l),
                            FontId::proportional(14. * z),
                            c.muted,
                        );
                    }
                    for (i, card) in self.cards.iter().take(4).enumerate() {
                        let row = r.shrink(10. * z).translate(vec2(0., i as f32 * 58. * z));
                        if row.top() + 52. * z > r.bottom() {
                            break;
                        }
                        let row = row.with_max_y(row.top() + 52. * z);
                        let provider = card["provider"].as_str().unwrap_or("");
                        let kind = APPS
                            .iter()
                            .position(|s| s.eq_ignore_ascii_case(provider))
                            .unwrap_or(0);
                        p.rect_filled(row, (10. * z) as u8, c.soft);
                        if kind == 0 {
                            skin::glyph(
                                &p,
                                row.left_center() + vec2(25. * z, 0.),
                                "terminal",
                                27. * z,
                                c.fg,
                            )
                        } else {
                            skin.provider(&p, kind, row.left_center() + vec2(25. * z, 0.), 30. * z)
                        }
                        let title = card["title"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(provider);
                        p.with_clip_rect(row.intersect(p.clip_rect())).text(
                            row.left_center() + vec2(52. * z, 0.),
                            Align2::LEFT_CENTER,
                            title,
                            fonts::home(doc, 16. * z),
                            c.fg,
                        );
                        if ui.interact(row, slot.with(i), Sense::click()).clicked()
                            && let Some(area) = board::bounds(card)
                            && let Some(id) = card["id"].as_str()
                        {
                            action = Some(Action::Session(id.into(), area));
                        }
                    }
                }
                "media" => {
                    if !self.gallery.home(&p, r, doc, 0, paused)
                        && !self.avatar.draw(&p, r, &doc["mediaFit"], paused)
                    {
                        skin::glyph(&p, r.center(), "media", 45. * z, fg);
                    }
                    open = ui.interact(r, slot, Sense::click()).clicked();
                }
                "settings" => {
                    skin::glyph(&p, r.center(), "gear", 48. * z, fg);
                    open = ui.interact(r, slot, Sense::click()).clicked();
                }
                "limits" => {
                    p.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        [
                            "Лимиты аккаунтов не передаются",
                            "Account limits are private",
                        ][l],
                        FontId::proportional(14. * z),
                        c.muted,
                    );
                }
                _ => {}
            }
            if open {
                action = Some(Action::Panel);
            }
        }
        action
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_known_bounded_home_controls_and_appearance_are_projected() {
        let mut settings = crate::settings::defaults();
        let original = home::bounds(&settings);
        assert_eq!(bounds(&settings), original);
        settings["homeLayout"][0]["column"] = json!(-1);
        settings["homeLayout"][1]["rowSpan"] = json!(200);
        assert_eq!(tiles(&settings).count(), 4);
        settings["homeAccentColors"]["clock"] = json!("not a color");
        settings["homeAccentColors"]["private"] = json!("personal");
        settings["homeTime"] = json!({"timers":["personal"]});
        settings["appearanceFont"] = json!("serif");
        let mut published = json!({});
        appearance(&settings, &mut published);
        assert_eq!(published["appearanceFont"], "serif");
        assert!(published["homeAccentColors"]["clock"].is_null());
        assert!(!published.to_string().contains("personal"));
    }
}
