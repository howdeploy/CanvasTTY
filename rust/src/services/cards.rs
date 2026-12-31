//! Plain text badges, menu actions and results from approved service revisions.
use super::*;

pub(super) struct Badge {
    text: String,
    tooltip: String,
    tone: Color32,
}
fn trusted(pack: &Pack) -> bool {
    pack.enabled && pack.native.is_some() && pack.session_api && permission(pack, "cards:decorate")
}
fn line(text: &str) -> String {
    redact::masked_tail(
        text.split(char::is_control)
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
            .trim(),
        2000,
    )
}
fn tone(t: &str) -> Option<Color32> {
    Some(match t {
        "neutral" => Color32::from_rgb(207, 211, 224),
        "info" => Color32::from_rgb(141, 206, 238),
        "warn" => Color32::from_rgb(245, 204, 121),
        "error" => Color32::from_rgb(248, 145, 143),
        _ => return None,
    })
}
pub(super) fn set(pack: &Pack, w: &Workspace, args: &Value) -> Answer {
    if !trusted(pack) {
        return Err(REFUSED.into());
    }
    let id = args["sessionId"]
        .as_str()
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|id| w.cards.iter().any(|c| c.id == *id && border::terminal(c)))
        .ok_or("No such session")?;
    let badge = &args["badge"];
    if badge.is_null() {
        pack.runtime.badges.borrow_mut().remove(&id);
        return Ok(Value::Null);
    }
    let text = line(badge["text"].as_str().ok_or("Missing badge text")?);
    let tooltip = badge
        .get("tooltip")
        .map_or(Some(""), Value::as_str)
        .ok_or("Invalid tooltip")?;
    if !(1..=24).contains(&text.encode_utf16().count()) || tooltip.encode_utf16().count() > 200 {
        return Err("Invalid badge length".into());
    }
    let color = tone(
        badge
            .get("tone")
            .map_or(Some("neutral"), Value::as_str)
            .ok_or("Invalid tone")?,
    )
    .ok_or("Invalid badge tone")?;
    if !pack.runtime.badges.borrow().contains_key(&id)
        && w.plugins
            .iter()
            .filter(|p| trusted(p) && p.runtime.badges.borrow().contains_key(&id))
            .count()
            >= 4
    {
        return Err("The card already has four badges".into());
    }
    pack.runtime.badges.borrow_mut().insert(
        id,
        Badge {
            text,
            tooltip: line(tooltip),
            tone: color,
        },
    );
    Ok(Value::Null)
}
fn matches_filter(filter: &Value, card: &Card) -> bool {
    if let Some(kinds) = filter.get("environmentKinds")
        && !card
            .options
            .environment
            .as_ref()
            .is_some_and(|e| kinds.as_array().is_some_and(|a| a.contains(&e["kind"])))
    {
        return false;
    }
    let contains = |list: &str, word: &str| {
        filter
            .get(list)
            .is_none_or(|v| v.as_array().is_some_and(|a| a.iter().any(|n| n == word)))
    };
    contains("roles", card.role()) && contains("providers", &APPS[card.kind].to_ascii_lowercase())
}
pub(crate) fn badges(ui: &mut Ui, packs: &[Pack], id: u64, drag: &mut Rect, z: f32) {
    for pack in packs.iter().filter(|p| trusted(p)) {
        let badges = pack.runtime.badges.borrow();
        let Some(b) = badges.get(&id) else { continue };
        let width = (b.text.chars().count() as f32 * 7. + 14.).min(165.) * z;
        if drag.width() < width + 154. * z {
            continue;
        }
        let rect = Rect::from_center_size(
            drag.right_center() - vec2(width / 2., 0.),
            vec2(width, 19. * z),
        );
        ui.painter()
            .rect_filled(rect, 4., b.tone.gamma_multiply(0.21));
        let label = crate::card_summary::line(
            ui.painter(),
            &b.text,
            fonts::strong(10. * z),
            b.tone,
            width - 8. * z,
            0.,
        );
        ui.painter()
            .galley(rect.center() - label.size() * 0.5, label, b.tone);
        if !b.tooltip.is_empty() {
            ui.interact(
                rect,
                Id::new(("plugin-badge", id, &pack.name)),
                Sense::hover(),
            )
            .on_hover_text(&b.tooltip);
        }
        drag.max.x = rect.left() - 6. * z;
    }
}
pub(crate) fn menu(ui: &mut Ui, packs: &[Pack], card: &Card) {
    let mut plugins: Vec<_> = packs.iter().filter(|p| trusted(p)).collect();
    plugins.sort_by_key(|p| p.manifest["id"].as_str().unwrap_or_default());
    for p in plugins {
        for svc in p.manifest["services"].as_array().into_iter().flatten() {
            let Some(service) = svc["id"].as_str() else {
                continue;
            };
            if !p.runtime.running(service) {
                continue;
            }
            for action in svc["cardActions"].as_array().into_iter().flatten() {
                if !matches_filter(&action["when"], card) {
                    continue;
                }
                let text = action["title"].as_str().unwrap_or_default();
                if ui.button(text).on_hover_text(&p.name).clicked() {
                    let params = json!({"actionId":action["id"],"sessionId":card.id.to_string(),"session":sessions::summary(card)});
                    let ticket = p.runtime.request(
                        service,
                        "canvastty.cards.invoke",
                        &params,
                        Duration::from_secs(15),
                    );
                    p.runtime
                        .toasts
                        .borrow_mut()
                        .insert(card.id, Toast::Pending(ticket.map_err(str::to_owned)));
                    ui.close()
                }
            }
        }
    }
}
pub(super) enum Toast {
    Pending(Result<Ticket, String>),
    Shown(Instant, String, Color32),
}
pub(in crate::plugins) fn poll(ctx: &Context, pack: &Pack, w: &Workspace, origin: Pos2) {
    let mut notices = pack.runtime.toasts.borrow_mut();
    let mut badges = pack.runtime.badges.borrow_mut();
    if !trusted(pack) {
        notices.clear();
        badges.clear();
        return;
    }
    badges.retain(|id, _| w.cards.iter().any(|c| c.id == *id));
    notices.retain(|&id, notice| {
        let Some(c) = w.cards.iter().find(|c| c.id == id) else {
            return false;
        };
        if let Toast::Pending(ticket) = notice {
            let answer = match ticket {
                Err(err) => Err(err.clone()),
                Ok(rx) => match rx.try_recv() {
                    Ok(v) => v,
                    Err(mpsc::TryRecvError::Empty) => return true,
                    Err(_) => Err(INACTIVE.into()),
                },
            };
            let (text, color) = match answer {
                Ok(v) => (
                    line(v["message"].as_str().unwrap_or_default()),
                    tone(v["tone"].as_str().unwrap_or("neutral")).unwrap_or(WHITE),
                ),
                Err(e) => (line(&format!("{}: {e}", pack.name)), Color32::LIGHT_RED),
            };
            if text.is_empty() {
                return false;
            }
            *notice = Toast::Shown(Instant::now(), text, color);
        }
        if let Toast::Shown(time, text, color) = notice {
            let Some(left) = Duration::from_secs(5).checked_sub(time.elapsed()) else {
                return false;
            };
            ctx.request_repaint_after(left);
            let pos = origin + (Vec2::from(c.xy) + vec2(8., 60.)) * w.zoom;
            Area::new(Id::new(("card-action", id, &pack.name)))
                .order(Order::Foreground)
                .fixed_pos(pos)
                .movable(false)
                .show(ctx, |ui| {
                    Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_max_width(340.);
                        ui.colored_label(*color, text.as_str());
                    });
                });
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_trusted_version_can_badge_matching_terminal_cards() {
        let mut w = Workspace::default();
        let id = w.add(NOTE, &Context::default()).unwrap();
        let mut pack:Pack=serde_json::from_value(json!({"name":"Demo","root":std::env::temp_dir(),"enabled":true,"native":"version","manifest":{"permissions":["cards:decorate"]}})).unwrap();
        let badge = json!({"sessionId":id.to_string(),"badge":{"text":"one\ntwo","tone":"info","tooltip":"detail"}});
        assert!(set(&pack, &w, &badge).is_err());
        pack.session_api = true;
        assert!(set(&pack, &w, &badge).is_err());
        w.cards[0].kind = 1;
        set(&pack, &w, &badge).unwrap();
        assert_eq!(pack.runtime.badges.borrow()[&id].text, "one two");
        assert!(matches_filter(
            &json!({"roles":["agent"],"providers":["codex"]}),
            &w.cards[0]
        ));
        assert!(!matches_filter(&json!({"roles":["subagent"]}), &w.cards[0]));
        assert!(!matches_filter(
            &json!({"environmentKinds":["worktree"]}),
            &w.cards[0]
        ));
        set(&pack, &w, &json!({"sessionId":id.to_string(),"badge":null})).unwrap();
        assert!(pack.runtime.badges.borrow().is_empty());
    }
}
