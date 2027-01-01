use super::*;
use crate::{controls, fonts, skin};

impl Panel {
    pub(super) fn font_picker(
        &mut self,
        ui: &mut Ui,
        prefs: &mut Value,
        key: &str,
        l: usize,
        c: controls::Palette,
    ) -> bool {
        let mono = key == "monoFont";
        let default = format!(
            "{} ({})",
            text("fontDefault", l),
            if mono {
                "JetBrains Mono"
            } else {
                "Instrument Sans"
            }
        );
        let value = prefs[key].as_str().unwrap_or_default();
        let label = if value.is_empty() {
            default.as_str()
        } else {
            value
        };
        let font = if mono {
            fonts::code(11.5)
        } else {
            fonts::strong(11.5)
        };
        let id = Id::new(("font-picker", key));
        let mut selected = None;
        let trigger = ui
            .horizontal(|ui| {
                let width =
                    (ui.available_width() - if value.is_empty() { 0. } else { 85. }).max(88.);
                let (rect, res) = ui.allocate_exact_size(vec2(width, 32.), Sense::click());
                let res = res.on_hover_cursor(CursorIcon::PointingHand);
                res.widget_info(|| WidgetInfo::labeled(WidgetType::ComboBox, true, text(key, l)));
                let p = ui.painter();
                p.rect_filled(rect, 8., c.soft);
                if res.hovered() || res.has_focus() {
                    p.rect_stroke(rect, 8., (1., c.accent), StrokeKind::Inside);
                }
                let title = crate::card_summary::line(p, label, font, c.fg, width - 39., 0.);
                p.galley(
                    rect.left_center() + vec2(11., -title.size().y * 0.5),
                    title,
                    c.fg,
                );
                skin::glyph(
                    p,
                    rect.right_center() - vec2(14., 0.),
                    "chevron-down",
                    13.,
                    c.muted,
                );
                if !value.is_empty()
                    && ui
                        .add_sized(
                            [76., 32.],
                            Button::new(
                                RichText::new(["Сбросить", "Reset"][l]).font(fonts::strong(11.5)),
                            )
                            .fill(c.soft)
                            .corner_radius(8.),
                        )
                        .clicked()
                {
                    selected = Some(String::new());
                }
                res
            })
            .inner;
        let popup = Popup::menu(&trigger)
            .id(id)
            .width(trigger.rect.width())
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        popup
            .frame(
                Frame::new()
                    .fill(c.base)
                    .corner_radius(9.)
                    .inner_margin(6)
                    .stroke((1., c.muted.gamma_multiply(0.38))),
            )
            .show(|ui| {
                if self.fonts.is_empty() {
                    self.fonts = fonts::names()
                }
                ui.set_width((trigger.rect.width() - 12.).max(105.));
                let query_id = id.with("filter");
                let mut query = ui
                    .data_mut(|data| data.remove_temp::<String>(query_id))
                    .unwrap_or_default();
                if trigger.clicked() {
                    query.clear()
                }
                let input = ui.add(
                    controls::entry(&mut query, ["Поиск шрифта…", "Search fonts…"][l])
                        .desired_width(ui.available_width())
                        .char_limit(128),
                );
                if trigger.clicked() {
                    input.request_focus()
                }
                let filter = query.trim().to_lowercase();
                ui.data_mut(|data| data.insert_temp(query_id, query));
                let missing = !value.is_empty() && !self.fonts.iter().any(|s| s == value);
                let names = std::iter::once(("", default.as_str()))
                    .chain(missing.then_some((value, value)))
                    .chain(self.fonts.iter().map(|s| (s.as_str(), s.as_str())))
                    .filter(|(_, label)| {
                        filter.is_empty() || label.to_lowercase().contains(&filter)
                    })
                    .collect::<Vec<_>>();
                if names.is_empty() {
                    ui.weak(["Шрифт не найден", "No fonts found"][l]);
                }
                let row = 29.;
                let gap = ui.spacing().item_spacing.y;
                let height = (ui.ctx().screen_rect().height() * 0.36).clamp(92., 272.);
                let mut scroll = ScrollArea::vertical()
                    .max_height(height)
                    .auto_shrink([false, true]);
                if trigger.clicked() || input.changed() {
                    let offset = if trigger.clicked() {
                        names
                            .iter()
                            .position(|(n, _)| *n == value)
                            .unwrap_or_default() as f32
                            * (row + gap)
                            - height * 0.5
                    } else {
                        0.
                    };
                    scroll = scroll.vertical_scroll_offset(offset.max(0.));
                }
                scroll.show_rows(ui, row, names.len(), |ui, range| {
                    for &(name, title) in &names[range] {
                        if ui
                            .add_sized(
                                [ui.available_width(), row],
                                Button::selectable(
                                    value == name,
                                    RichText::new(title).font(fonts::strong(11.5)),
                                )
                                .truncate()
                                .corner_radius(6.),
                            )
                            .clicked()
                        {
                            selected = Some(name.to_string());
                            ui.close();
                        }
                    }
                });
            });
        let (example, font) = if mono {
            (
                "const tty = 0x1F4 -> [\"JetBrains\", '0O1lI'] // 12:34",
                FontId::monospace(10.5),
            )
        } else {
            (
                [
                    "Съешь ещё этих мягких французских булок · CanvasTTY 1234567890",
                    "The quick brown fox jumps over the lazy dog · CanvasTTY 1234567890",
                ][l],
                FontId::proportional(11.),
            )
        };
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 27.), Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, 7., c.soft);
        let sample = crate::card_summary::line(p, example, font, c.fg, r.width() - 18., 0.);
        p.galley(
            r.left_center() + vec2(9., -sample.size().y * 0.5),
            sample,
            c.fg,
        );
        if let Some(name) = selected
            && value != name
        {
            prefs[key] = json!(name);
            self.font_changed = true;
            return true;
        }
        false
    }
}
