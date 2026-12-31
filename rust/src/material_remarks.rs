//! Local annotations are tied to snapshots, not to a mutable screen position.
use super::*;

pub(super) fn ready(card: &Card) -> bool {
    handoff::delivery::blocked(card).is_none()
}

pub(super) fn deliver(
    card: &Card,
    selected: (u64, Instant),
    message: &str,
    submit: bool,
) -> Result<(), String> {
    handoff::delivery::preflight(card, selected, submit)?;
    if message.is_empty() || message.encode_utf16().count() > 16_000 {
        return Err("handoffBlockTooLong".into());
    }
    // Enter is sent separately and only after the agent visibly acknowledged this paste.
    control::send_text(card, message, false)
}

fn anchor(rect: Rect, start: Pos2, end: Pos2) -> Option<([f32; 2], Option<[f32; 2]>)> {
    if !rect.is_positive() || !start.is_finite() || !end.is_finite() {
        return None;
    }
    let normalize =
        |point: Pos2| ((point - rect.min) / rect.size()).clamp(Vec2::ZERO, Vec2::splat(1.));
    let a = normalize(start);
    let b = normalize(end);
    let extent = (b - a).abs();
    if (end - start).abs().max_elem() < 6. || extent.min_elem() == 0. {
        return rect.contains(start).then_some((a.into(), None));
    }
    Some((a.min(b).into(), Some(extent.into())))
}

impl Material {
    pub fn header(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        id: Id,
        name: &str,
        (z, c, l): (f32, controls::Palette, usize),
    ) -> bool {
        self.rt.headed = true;
        let p = ui.painter();
        p.rect_filled(
            r,
            CornerRadius {
                nw: (14. * z) as u8,
                ne: (14. * z) as u8,
                ..Default::default()
            },
            c.soft,
        );
        let mut actions = vec![("close", "materialRemove"), ("ellipsis", "materialActions")];
        if self.rt.active {
            actions.push(("message-square-plus", "remarkAdd"));
            if self.rt.text.as_ref().is_some_and(|t| t.editable) {
                actions.push((
                    "pencil",
                    if self.rt.edit {
                        "materialTextDone"
                    } else {
                        "materialTextEdit"
                    },
                ));
            }
            if self.has_work() {
                actions.push(("send", "handoffSendToAgent"));
            }
        }
        let mut right = r.right() - 8. * z;
        let mut close = false;
        for (icon, key) in actions {
            let at = pos2(right - 14. * z, r.center().y);
            right -= 33. * z;
            let button = Rect::from_center_size(at, Vec2::splat(28. * z));
            let response = ui
                .interact(button, id.with(icon), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(settings::text(key, l));
            let active = match icon {
                "pencil" => self.rt.edit,
                "message-square-plus" => self.rt.marking,
                "ellipsis" => self.rt.details,
                _ => false,
            };
            let fill = if icon == "close" && response.hovered() {
                Color32::from_rgb(189, 64, 67)
            } else if active {
                c.accent
            } else {
                Color32::from_white_alpha(if response.hovered() { 39 } else { 15 })
            };
            p.rect_filled(button, 6. * z, fill);
            glyph(p, at, icon, 16. * z, if active { c.base } else { c.fg });
            if response.clicked() {
                match icon {
                    "close" => close = true,
                    "ellipsis" => self.rt.details = !self.rt.details,
                    "send" => self.request_handoff(),
                    "pencil" => {
                        self.rt.details = false;
                        self.rt.edit = !self.rt.edit;
                        self.rt.marking = false;
                        self.rt.display_diff = None;
                    }
                    _ => {
                        self.rt.edit = false;
                        self.rt.display_diff = None;
                        self.rt.marking = !self.rt.marking;
                        self.rt.details = !matches!(kind(&self.path), Kind::Image | Kind::Text);
                    }
                }
            }
        }
        if !self.versions.is_empty() && right > r.left() + 130. * z {
            let number = self.version_number(self.rt.viewing.unwrap_or(self.versions.len() - 1));
            p.text(
                pos2(right, r.center().y),
                Align2::RIGHT_CENTER,
                format!("v{number}"),
                fonts::code(11. * z),
                c.accent,
            );
            right -= 35. * z;
        }
        glyph(
            p,
            r.left_center() + vec2(20. * z, 0.),
            self.icon(),
            18. * z,
            c.fg,
        );
        let title = r.with_min_x(r.left() + 36. * z).with_max_x(right);
        if title.is_positive() {
            let p = p.with_clip_rect(p.clip_rect().intersect(title));
            p.text(
                title.left_center() - vec2(0., 8. * z),
                Align2::LEFT_CENTER,
                name,
                fonts::strong(13. * z),
                c.fg,
            );
            let label = if self.capture {
                ["Буфер обмена", "Clipboard"][l].into()
            } else {
                self.path
                    .parent()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            };
            let subtitle = format!(
                "{} · {label}",
                crate::files::preview::size_label(self.rt.size)
            );
            p.text(
                title.left_center() + vec2(0., 9. * z),
                Align2::LEFT_CENTER,
                subtitle,
                FontId::monospace(10. * z),
                c.muted,
            );
        }
        close
    }

    pub(super) fn image_anchors(&mut self, ui: &mut Ui, photo: Rect) {
        let response = ui.interact(
            photo,
            ui.id().with("material-anchor"),
            Sense::click_and_drag(),
        );
        for (i, rm) in self.remarks.iter().enumerate() {
            if (rm.version == self.rt.viewing
                || self.rt.viewing.is_none() && rm.version == self.rt.live_version)
                && let Some(pos) = rm.point
            {
                let at = photo.min + Vec2::from(pos) * photo.size();
                let tint = if rm.done { Color32::GRAY } else { ACCENT };
                if let Some(size) = rm.extent {
                    ui.painter().rect_stroke(
                        Rect::from_min_size(at, Vec2::from(size) * photo.size()),
                        2.,
                        (2., tint),
                        StrokeKind::Inside,
                    );
                }
                ui.painter().circle_filled(at, 10., tint);
                ui.painter().text(
                    at,
                    Align2::CENTER_CENTER,
                    rm.number(i),
                    fonts::strong(11.),
                    BASE,
                );
                if ui
                    .interact(
                        Rect::from_center_size(at, Vec2::splat(20.)),
                        ui.id().with(("mark", i)),
                        Sense::click(),
                    )
                    .on_hover_text(&rm.body)
                    .clicked()
                {
                    self.rt.details = true
                }
            }
        }
        if !self.rt.marking && self.rt.picker.is_none() {
            return;
        }
        if response.drag_started() {
            self.rt.drawing = ui.input(|i| i.pointer.press_origin());
        }
        if let Some(pos) = response.interact_pointer_pos() {
            let from = self.rt.drawing.unwrap_or(pos);
            if response.dragged() {
                ui.painter().rect_stroke(
                    Rect::from_two_pos(from, pos).intersect(photo),
                    2.,
                    (2., ACCENT),
                    StrokeKind::Inside,
                );
            }
            if (response.drag_stopped() || response.clicked())
                && let Some((point, extent)) = anchor(photo, from, pos)
            {
                if let Some(picker) = &mut self.rt.picker {
                    let [x, y] = point.map(f64::from);
                    picker.ready = Some(if let Some([width, height]) = extent {
                        annotations::Anchor::Region {
                            x,
                            y,
                            width: width.into(),
                            height: height.into(),
                        }
                    } else {
                        annotations::Anchor::Point { x, y }
                    });
                } else {
                    self.rt.point = Some(point);
                    self.rt.extent = extent;
                    self.rt.details = true;
                    self.rt.marking = false;
                }
            }
        }
        if response.drag_stopped() {
            self.rt.drawing = None;
        }
    }

    pub(super) fn add_remark(&mut self, profile: &Path) -> Result<(), String> {
        let value = self.rt.draft.trim();
        if value.is_empty()
            || value.encode_utf16().count() > 2000
            || self.rt.editing_remark.is_none() && self.remarks.len() >= 2000
        {
            return Err("Укажите текст замечания до 2000 знаков".into());
        }
        let body = value.to_owned();
        if let Some(i) = self.rt.editing_remark {
            let r = self.remarks.get_mut(i).ok_or("Замечание удалено")?;
            if !r.needs_work() {
                return Err("Сначала верните замечание на доработку".into());
            }
            if let Some(origin) = &mut r.guest {
                origin.detach();
            }
            r.body = body;
            r.done = false;
            r.sent = false;
        } else {
            let version = match self.rt.viewing {
                Some(v) => v,
                None => {
                    if self.rt.text.as_ref().is_some_and(Text::dirty) {
                        return Err("Сохраните правки перед созданием замечания".into());
                    }
                    self.remark_snapshot(profile)?;
                    let index = self.versions.len() - 1;
                    self.rt.live_version = Some(index);
                    index
                }
            };
            self.rt.new_remark = true;
            self.remarks.push(Remark {
                extra: None,
                guest: None,
                body,
                done: false,
                sent: false,
                version: Some(version),
                point: self.rt.point.take(),
                extent: self.rt.extent.take(),
                lines: self.rt.lines.take(),
            });
        }
        self.rt.draft.clear();
        self.rt.editing_remark = None;
        self.rt.status.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn anchors_clip_reverse_and_straight_drags() {
        let rect = Rect::from_min_size(pos2(40., 20.), vec2(100., 100.));
        assert_eq!(
            anchor(rect, pos2(90., 70.), pos2(90., 110.)),
            Some(([0.5, 0.5], None))
        );
        assert_eq!(
            anchor(rect, pos2(90., 70.), pos2(-10., -10.)),
            Some(([0., 0.], Some([0.5, 0.5])))
        );
        assert!(anchor(Rect::NOTHING, Pos2::ZERO, Pos2::ZERO).is_none());
    }
    #[test]
    #[cfg(unix)]
    fn handing_text_to_an_unobserved_agent_leaves_enter_to_the_user() {
        let ctx = Context::default();
        let mut w = Workspace::default();
        let id = w.add(NOTE, &ctx).unwrap();
        let card = &mut w.cards[0];
        card.kind = 3;
        card.session = Some(
            session::Session::start(
                &ctx,
                session::tty::Options {
                    shell: Some(session::tty::Shell::new(
                        "/bin/sh".into(),
                        vec![
                            "-c".into(),
                            "printf '\\033[?2004h› '; read -r text; printf '\\nSUBMITTED\\n'"
                                .into(),
                        ],
                    )),
                    ..Default::default()
                },
                crate::screen::size(card.rect(), 14.),
                50,
            )
            .unwrap(),
        );
        let s = card.session.as_ref().unwrap();
        let until = Instant::now() + Duration::from_secs(12);
        while !ready(card) || !s.visible_text(2000).contains('›') {
            assert!(!s.closed() && Instant::now() < until);
            std::thread::sleep(Duration::from_millis(20));
        }
        deliver(card, (id, s.started), "review-marker", true).unwrap();
        while !s.visible_text(2000).contains("review-marker") {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(80));
        assert!(!s.closed() && !s.visible_text(2000).contains("SUBMITTED"));
        s.write("\r".into());
        while !s.closed() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(s.visible_text(2000).contains("SUBMITTED"));
    }

    #[test]
    fn stale_or_closed_agent_never_receives_the_handoff() {
        let mut w = Workspace::default();
        let id = w.add(NOTE, &Context::default()).unwrap();
        let card = &mut w.cards[0];
        card.kind = 1;
        let old = Instant::now();
        assert!(deliver(card, (id, old), "test", true).is_err());
        let shell = if cfg!(windows) {
            session::tty::Shell::new(
                "cmd.exe".into(),
                vec!["/D".into(), "/C".into(), "exit 0".into()],
            )
        } else {
            session::tty::Shell::new("/bin/sh".into(), vec!["-c".into(), "exit 0".into()])
        };
        card.session = Some(
            session::Session::start(
                &Context::default(),
                session::tty::Options {
                    shell: Some(shell),
                    ..Default::default()
                },
                crate::screen::size(card.rect(), 14.),
                10,
            )
            .unwrap(),
        );
        let s = card.session.as_ref().unwrap();
        assert!(deliver(card, (id, old), "test", false).is_err());
        let until = Instant::now() + Duration::from_secs(5);
        while !s.closed() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(15))
        }
        assert!(s.closed());
        assert!(deliver(card, (id, s.started), "test", true).is_err());
        assert!(!s.wrote.load(std::sync::atomic::Ordering::Relaxed));
    }
}
