use super::*;

fn press(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    }
}
fn pointer(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn label(s: &Scenario, name: &str) -> Rect {
    s.painted
        .iter()
        .rev()
        .find(|(t, _)| t == name)
        .unwrap_or_else(|| panic!("missing {name}"))
        .1
}

#[test]
fn fixed_workspace_controls_keep_their_size_when_only_ui_scale_changes() {
    for scale in [0.85, 1., 1.25] {
        let s = Scenario::new(920., 620., scale);
        let view = s.ctx.screen_rect().with_min_y(titlebar::height(&s.ctx));
        let map = s.ctx.read_response(Id::new("map")).unwrap().rect;
        let dock = s.ctx.read_response(Id::new(("nav", 0usize))).unwrap().rect;
        assert!(
            (view.top() * scale - if cfg!(target_os = "macos") { 32. } else { 44. }).abs() < 0.1,
            "{view:?} {scale}"
        );
        assert!(
            (map.size() * scale - vec2(190., 122.)).length() < 0.1,
            "{map:?} {scale}"
        );
        assert!(((map.top() - view.top()) * scale - 18.).abs() < 0.1);
        assert!(((view.right() - map.right()) * scale - 18.).abs() < 0.1);
        assert!((dock.size() * scale - Vec2::splat(36.)).length() < 0.1);
        assert!(((dock.center().x - view.left()) * scale - 40.).abs() < 0.1);
        if !cfg!(target_os = "macos") {
            let close = s
                .ctx
                .read_response(Id::new(("window", 0usize)))
                .unwrap()
                .rect;
            assert!((close.width() * scale - 46.).abs() < 0.1);
        }
    }
}

#[test]
fn command_palette_stays_on_screen_and_returns_to_the_first_filtered_row() {
    for (width, height, scale) in [(1280., 720., 1.), (1440., 970., 1.), (800., 600., 1.25)] {
        let mut s = Scenario::new(width, height, scale);
        s.app.w.prefs["locale"] = json!("en");
        for i in 0..28 {
            s.app.w.add(NOTE, &s.ctx).unwrap();
            let c = s.app.w.cards.last_mut().unwrap();
            c.kind = 0;
            c.name = format!("Fixture {i:02}");
            c.xy = [3200., 400.];
        }
        s.app.menus = launcher::Menus::search();
        for _ in 0..8 {
            s.frame(vec![]);
        }
        let area = s.ctx.memory(|m| m.area_rect(Id::new("commands"))).unwrap();
        let screen = s.ctx.screen_rect();
        assert!(screen.expand(1.).contains_rect(area), "{area:?}");
        if width == 1280. {
            let workspace_top = titlebar::height(&s.ctx);
            assert!(
                (area.top() - workspace_top - 0.09 * height).abs() < 1.,
                "{area:?}"
            );
            assert!((area.bottom() - screen.bottom()).abs() < 1., "{area:?}");
        }
        s.frame(vec![press(Key::ArrowUp, Modifiers::NONE)]);
        for _ in 0..10 {
            s.frame(vec![]);
        }
        assert!(area.contains_rect(label(&s, "Settings")));
        s.frame(vec![Event::Text("fixture".into())]);
        for _ in 0..10 {
            s.frame(vec![]);
        }
        assert!(area.contains_rect(label(&s, "terminal · Fixture 00")));
        s.frame(vec![press(Key::Enter, Modifiers::NONE)]);
        s.frame(vec![]);
        assert_eq!(s.app.focus, Some(1));
        assert!(!s.app.menus.palette);
    }
}

#[test]
fn minimap_drag_is_relative_uses_the_initial_scale_and_ignores_clicks() {
    let mut s = Scenario::new(1280., 720., 1.);
    s.app.w.prefs["minimapInteractionMode"] = json!("drag");
    let p = s.ctx.read_response(Id::new("map")).unwrap().rect.center() + vec2(37., 23.);
    let original = Vec2::from(s.app.w.pan);
    let zoom = s.app.w.zoom;
    let size = s
        .ctx
        .screen_rect()
        .with_min_y(titlebar::height(&s.ctx))
        .size();
    let scene = s.app.all().union(Rect::from_min_size(
        (-original / zoom).to_pos2(),
        size / zoom,
    ));
    let units = (scene.size() / vec2(156., 88.)).max_elem() * zoom;
    s.click(p);
    assert_eq!(s.app.w.pan, [original.x, original.y]);
    s.frame(vec![pointer(p, true)]);
    s.frame(vec![Event::PointerMoved(p + vec2(3., -3.))]);
    assert_eq!(s.app.w.pan, [original.x, original.y]);
    for delta in [vec2(12., 12.), vec2(122., -65.), vec2(1., 0.)] {
        s.frame(vec![Event::PointerMoved(p + delta)]);
        assert_eq!(s.cursor, CursorIcon::Grabbing);
        assert!(
            (Vec2::from(s.app.w.pan) - original - delta * units).length() < 0.1,
            "pan {:?}, delta={delta:?}, units={units}",
            s.app.w.pan
        );
    }
    s.frame(vec![pointer(p + vec2(1., 0.), false)]);
    let after = s.app.w.pan;
    s.frame(vec![Event::PointerMoved(p)]);
    assert_eq!(s.app.w.pan, after);
    assert_eq!(s.app.w.zoom, zoom);
    assert!(!s.app.home_active);
}

#[test]
fn minimap_click_navigates_on_press_and_keyboard_moves_the_camera() {
    let mut s = Scenario::new(1280., 720., 1.);
    let id = Id::new("map");
    let p = s.ctx.read_response(id).unwrap().rect.center() - vec2(21., 0.);
    s.frame(vec![Event::PointerMoved(p)]);
    assert_eq!(s.cursor, CursorIcon::Crosshair);
    let old = s.app.w.pan;
    s.frame(vec![pointer(p, true)]);
    let after = s.app.w.pan;
    assert!(after[0] > old[0]);
    s.frame(vec![Event::PointerMoved(p + vec2(8., 0.))]);
    s.frame(vec![pointer(p + vec2(8., 0.), false)]);
    assert_eq!(s.app.w.pan, after);
    s.ctx.memory_mut(|m| m.request_focus(id));
    s.frame(vec![]);
    s.frame(vec![press(Key::ArrowRight, Modifiers::NONE)]);
    s.frame(vec![press(Key::ArrowUp, Modifiers::SHIFT)]);
    assert_eq!(s.app.w.pan, [after[0] - 72., after[1] + 180.]);
}

#[test]
fn shortcut_hint_opens_localized_reference_and_escape_returns_to_the_expanded_panel() {
    for (l, locale, width, height, scale) in [
        (0, "ru", 1280., 720., 1.),
        (1, "en", 1440., 940., 1.),
        (1, "en", 800., 600., 1.25),
    ] {
        let mut s = Scenario::new(width, height, scale);
        s.app.w.prefs["locale"] = json!(locale);
        s.app.w.prefs["showShortcutHints"] = json!(true);
        s.app.w.prefs["shortcuts"]["renameWindow"] = json!("Ctrl+F9");
        s.app.w.prefs["canvasWheelCaptureMode"] = json!("always");
        s.app.w.prefs["canvasNavigationOverride"] = json!(null);
        s.frame(vec![]);
        let collapsed = s.ctx.read_response(Id::new("hints")).unwrap().rect;
        s.click(collapsed.center());
        let t = |k| settings::text(k, l);
        let screen = s.ctx.screen_rect();
        let more = label(&s, t("viewAllShortcuts"));
        for item in ["Ctrl+F9", t("marqueeSelectionHint"), t("keyboardShortcuts")] {
            assert!(screen.contains_rect(label(&s, item)));
        }
        assert!(
            !s.painted
                .iter()
                .any(|(name, _)| name == t("canvasWheelOverrideHint"))
        );
        assert!(
            !s.painted
                .iter()
                .any(|(name, _)| name == t("canvasNavigationOverrideHint"))
        );
        assert!(screen.contains_rect(more));
        s.click(more.center());
        for _ in 0..9 {
            s.frame(vec![]);
        }
        assert!(s.app.modal());
        assert!(screen.contains_rect(label(&s, t("keyboardCanvas"))));
        assert!(screen.contains_rect(label(&s, t("keyboardNavigation"))));
        assert!(!s.painted.iter().any(|(name, _)| name == t("keyboardCodex")));
        if width > 900. {
            for name in [
                t("keyboardContexts"),
                t("keyboardTerminal"),
                t("disabled"),
                t("shortcutDismiss"),
                t("on"),
            ] {
                assert!(screen.contains_rect(label(&s, name)), "{name}");
            }
        }
        s.frame(vec![press(Key::Escape, Modifiers::NONE)]);
        for _ in 0..4 {
            s.frame(vec![]);
        }
        assert!(!s.app.modal());
        assert!(s.app.hints);
        s.click(s.ctx.read_response(Id::new("hints")).unwrap().rect.center());
        assert!(!s.app.hints);
    }
}

#[test]
fn moved_corner_controls_stack_in_all_four_corners_and_keep_their_hit_targets() {
    let mut s = Scenario::new(1280., 720., 1.);
    for corner in ["top-left", "top-right", "bottom-left", "bottom-right"] {
        for k in [
            "minimapPlacement",
            "canvasControlsPlacement",
            "shortcutHintsPlacement",
        ] {
            s.app.w.prefs[k] = json!(corner);
        }
        s.app.w.prefs["showShortcutHints"] = json!(true);
        for _ in 0..4 {
            s.frame(vec![]);
        }
        let map = s.ctx.read_response(Id::new("map")).unwrap().rect;
        let button = s.ctx.read_response(Id::new(("nav", 0usize))).unwrap().rect;
        let header = s.ctx.read_response(Id::new("hints")).unwrap().rect;
        assert!(
            !button.intersects(map) && !button.intersects(header) && !map.intersects(header),
            "{corner}: {map:?}, {button:?}, {header:?}"
        );
        s.click(header.center());
        let more = label(
            &s,
            settings::text(
                "viewAllShortcuts",
                usize::from(s.app.w.prefs["locale"] == "en"),
            ),
        );
        assert!(!map.intersects(more) && !button.intersects(more));
        assert!(s.ctx.screen_rect().contains_rect(more));
        let collapse = label(
            &s,
            settings::text(
                "keyboardShortcuts",
                usize::from(s.app.w.prefs["locale"] == "en"),
            ),
        );
        s.click(collapse.center());
        assert!(!s.app.hints, "{corner}: {collapse:?}");
    }
}

#[test]
fn reference_uses_the_active_codex_editor_and_the_current_preset() {
    let mut s = Scenario::new(1440., 970., 1.);
    s.app.w.prefs["locale"] = json!("en");
    let id = s.app.w.add(NOTE, &s.ctx).unwrap();
    s.app.w.cards[0].kind = 1;
    s.app.focus = Some(id);
    for (preset, caption, paste) in [
        ("linux", "Linux", "Ctrl+Shift+V"),
        ("windows", "Windows", "Ctrl+Shift+V"),
        (
            "macos",
            "macOS",
            if cfg!(target_os = "macos") {
                "Command+V"
            } else if cfg!(windows) {
                "Win+V"
            } else {
                "Super+V"
            },
        ),
    ] {
        shortcuts::preset(&mut s.app.w.prefs, preset);
        s.app.shortcut_reference = Some(Default::default());
        for _ in 0..10 {
            s.frame(vec![]);
        }
        let title = format!("{}: {caption}", settings::text("keyboardPreset", 1));
        for name in [
            title.as_str(),
            paste,
            settings::text("keyboardCodex", 1),
            settings::text("shortcutLineBreak", 1),
        ] {
            assert!(s.ctx.screen_rect().contains_rect(label(&s, name)), "{name}");
        }
        s.frame(vec![press(Key::Escape, Modifiers::NONE)]);
        s.frame(vec![]);
        assert!(!s.app.modal());
    }
}

#[test]
fn attention_queue_clears_a_restarted_failure_and_keeps_creation_order() {
    let mut s = Scenario::new(1050., 760., 1.);
    s.app.w.prefs["locale"] = json!("en");
    s.app.w.prefs["attentionQueueVisible"] = json!(true);
    s.app.w.prefs["attentionNotifications"] = json!(false);
    let mut ids = vec![];
    for n in 0..7 {
        ids.push(s.app.w.add(NOTE, &s.ctx).unwrap());
        let card = s.app.w.cards.last_mut().unwrap();
        card.kind = 0;
        card.name = format!("Failed card {n}");
        card.error = "Fixture failed".into();
        card.xy = [2500., 100.];
    }
    s.app.w.cards.reverse();
    for _ in 0..4 {
        s.frame(vec![]);
    }
    assert_eq!(s.app.alerts, ids);
    let area = s
        .app
        .panels(s.ctx.screen_rect().with_min_y(titlebar::height(&s.ctx)))
        .attention;
    let row = |value: &str| {
        s.painted
            .iter()
            .find(|(v, r)| v == value && area.contains(r.center()))
            .map(|(_, r)| r.center())
            .unwrap()
    };
    let _ = row("Failed");
    let point = row("Failed card 1");
    s.click(point);
    assert_eq!(s.app.focus, Some(ids[1]));
    assert_eq!(s.app.alerts, ids);
    s.app
        .w
        .cards
        .iter_mut()
        .find(|c| c.id == ids[6])
        .unwrap()
        .error
        .clear();
    s.frame(vec![]);
    assert_eq!(s.app.alerts, &ids[..6]);
    for card in &mut s.app.w.cards {
        card.error.clear();
    }
    s.frame(vec![]);
    assert!(s.app.alerts.is_empty());
}

#[test]
fn terminal_links_use_the_saved_destination_and_only_ask_on_request() {
    use eframe::egui::output::OutputCommand;
    let url = format!("https://example.invalid/{}#section", "a".repeat(360));
    let link = session::links::Target::Url(url.clone());
    for mode in ["external", "canvas"] {
        let mut s = Scenario::new(1100., 800., 1.);
        s.app.w.prefs["terminalLinkOpenMode"] = json!(mode);
        assert!(s.app.save_now());
        s.app.w = Workspace::load(&s.app.path).unwrap();
        s.app.link = Some(link.clone());
        let output = s.render(vec![]);
        assert!(s.app.link.is_none());
        assert_eq!(
            output
                .platform_output
                .commands
                .iter()
                .filter(|cmd| matches!(cmd,
                OutputCommand::OpenUrl(open) if open.url == url))
                .count(),
            usize::from(mode == "external")
        );
        assert_eq!(
            s.app.w.cards.iter().any(|c| c.kind == BROWSER),
            mode == "canvas"
        );
    }
    for (width, height, scale, locale, lang) in
        [(1100., 800., 1., "en", 1), (620., 420., 1.25, "ru", 0)]
    {
        let mut s = Scenario::new(width, height, scale);
        s.app.w.prefs["locale"] = json!(locale);
        s.app.w.prefs["terminalLinkOpenMode"] = json!("ask");
        s.app.link = Some(link.clone());
        for _ in 0..10 {
            s.frame(vec![]);
        }
        let rect = |key| label(&s, settings::text(key, lang));
        let area = s.ctx.memory(|m| m.area_rect(Id::new("open-link"))).unwrap();
        assert!(s.ctx.screen_rect().contains_rect(area), "{area:?}");
        let copy = rect("terminalLinkCopy");
        assert!(copy.top() > rect("terminalLinkExternal").bottom());
        for rect in [copy, rect("terminalLinkCanvas"), rect("terminalLinkTitle")] {
            assert!(s.ctx.screen_rect().contains_rect(rect));
        }
        let at = copy.center();
        s.frame(vec![Event::PointerMoved(at)]);
        s.frame(vec![pointer(at, true)]);
        let output = s.render(vec![pointer(at, false)]);
        assert!(
            output
                .platform_output
                .commands
                .iter()
                .any(|cmd| matches!(cmd,
            OutputCommand::CopyText(text) if text == &url))
        );
        assert!(s.app.link.is_none() && s.app.w.cards.is_empty());
        assert_eq!(s.app.w.prefs["terminalLinkOpenMode"], "ask");
    }
}

#[test]
fn terminal_link_settings_shortcut_changes_the_next_click() {
    let mut s = Scenario::new(1140., 800., 1.);
    s.app.w.prefs["locale"] = json!("en");
    s.app.w.prefs["terminalLinkOpenMode"] = json!("ask");
    let target = session::links::Target::Url("https://example.invalid/test".into());
    s.app.link = Some(target.clone());
    for _ in 0..10 {
        s.frame(vec![]);
    }
    let area = s.ctx.memory(|m| m.area_rect(Id::new("open-link"))).unwrap();
    s.click(area.right_top() + vec2(-88., 55.));
    assert!(s.app.panel.open && s.app.link.is_none());
    for _ in 0..18 {
        s.frame(vec![]);
    }
    let external = label(&s, settings::text("terminalLinkOpenExternal", 1));
    assert!(s.ctx.screen_rect().contains_rect(external));
    s.click(external.center());
    assert_eq!(s.app.w.prefs["terminalLinkOpenMode"], "external");
    s.frame(vec![press(Key::Escape, Modifiers::NONE)]);
    for _ in 0..10 {
        s.frame(vec![]);
    }
    assert!(!s.app.panel.open);
    s.app.link = Some(target);
    let output = s.render(vec![]);
    assert!(s.app.link.is_none());
    assert!(output.platform_output.commands.iter().any(|command| matches!(
        command, output::OutputCommand::OpenUrl(open) if open.url == "https://example.invalid/test"
    )));
}
