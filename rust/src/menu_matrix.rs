use super::*;

fn key_event(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

#[test]
fn dragging_a_region_moves_only_originally_enclosed_cards_and_resizing_keeps_them_still() {
    let mut s = Scenario::new(1240., 820., 1.);
    for x in [2050., 2450.] {
        s.app.w.add(NOTE, &s.ctx).unwrap();
        let c = s.app.w.cards.last_mut().unwrap();
        c.xy = [x, 200.];
    }
    s.app.home_active = false;
    s.app.jump = None;
    s.app.w.zoom = 1.;
    s.app.w.pan = [-1860., 0.];
    s.app.w.prefs["snapToGrid"] = json!(false);
    s.app.w.prefs["canvasRegions"] = json!([{"id":"area","title":"Test area","color":"#9CC7DC",
        "position":{"x":2000,"y":100},"size":{"width":700,"height":490}}]);
    for _ in 0..5 {
        s.frame(vec![]);
    }
    s.app.w.prefs["pluginCanvas"] = json!([{"id":"demo","pluginId":"demo","contributionId":"app","title":"Demo","position":{"x":2020,"y":170},"size":{"width":200,"height":160}}]);
    let bounds = |s: &Scenario| regions::rect(&s.app.w.prefs["canvasRegions"][0]).unwrap();
    let drag = |s: &mut Scenario, at: Pos2, delta: Vec2| {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        s.frame(vec![Event::PointerMoved(at)]);
        s.frame(vec![button(at, true)]);
        s.frame(vec![Event::PointerMoved(at + delta * 0.75)]);
        s.frame(vec![
            Event::PointerMoved(at + delta),
            button(at + delta, false),
        ]);
        s.frame(vec![]);
    };
    let before = bounds(&s);
    let at = s.app.origin + before.min.to_vec2() + vec2(36., 31.);
    let delta = vec2(100., 50.);
    drag(&mut s, at, delta);
    let moved = bounds(&s);
    assert_eq!(moved, before.translate(delta));
    assert_eq!(s.app.w.cards[0].xy, [2150., 250.]);
    assert_eq!(s.app.w.cards[1].xy, [2450., 200.]);
    assert_eq!(
        plugins::layers(&s.app.w.prefs).next().unwrap().1.min,
        pos2(2120., 220.)
    );
    let nw = s.app.origin + moved.min.to_vec2();
    drag(&mut s, nw, vec2(30., 20.));
    assert_eq!(
        bounds(&s),
        Rect::from_min_max(moved.min + vec2(30., 20.), moved.max)
    );
    assert_eq!(s.app.w.cards[0].xy, [2150., 250.]);
    let at = s.app.origin + bounds(&s).min.to_vec2() + vec2(36., 31.);
    s.frame(vec![Event::PointerMoved(at)]);
    for pressed in [true, false] {
        s.frame(vec![Event::PointerButton {
            pos: at,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
    for _ in 0..4 {
        s.frame(vec![]);
    }
    assert_eq!(s.app.menus.zone.as_deref(), Some("area"));
    for key in [Key::ArrowUp, Key::Enter] {
        s.frame(vec![key_event(key, Modifiers::NONE)]);
        s.frame(vec![]);
    }
    assert_eq!(s.app.w.prefs["canvasRegions"], json!([]));
    assert_eq!(s.app.w.cards.len(), 2);
    assert_eq!(s.app.w.cards[0].xy, [2150., 250.]);
    assert_eq!(plugins::layers(&s.app.w.prefs).count(), 1);
}

#[test]
fn canvas_menu_arrows_follow_the_expanded_launcher_and_return_to_the_root() {
    for (keys, expected) in [
        (vec![Key::Enter, Key::ArrowDown], 0),
        (
            vec![
                Key::Space,
                Key::ArrowUp,
                Key::ArrowDown,
                Key::ArrowDown,
                Key::ArrowDown,
                Key::ArrowDown,
            ],
            BROWSER,
        ),
        (
            vec![Key::ArrowRight, Key::ArrowLeft, Key::ArrowDown],
            BROWSER,
        ),
    ] {
        let mut s = Scenario::new(1280., 720., 1.);
        s.app.w.prefs["canvasLauncherItems"] = json!(["terminal"]);
        let at = pos2(1250., 570.);
        let point = ((at - s.app.origin) / s.app.w.zoom).to_pos2();
        s.app.menu = Some(at);
        s.frame(vec![]);
        for k in keys {
            s.frame(vec![key_event(k, Modifiers::NONE)]);
            s.frame(vec![]);
        }
        // Inspect the command before the next stage starts a shell or opens a WebView.
        let _ = s.ctx.run(
            RawInput {
                events: vec![key_event(Key::Enter, Modifiers::NONE)],
                ..Default::default()
            },
            |ctx| s.app.launcher(ctx),
        );
        assert!(s.app.menu.is_none());
        assert_eq!(s.app.launch, Some(expected));
        assert_eq!(s.app.menus.drop_at, Some(point));
    }
}

#[test]
fn canvas_menu_skips_unavailable_tools_and_offers_undo_only_after_a_move() {
    let mut s = Scenario::new(1280., 720., 1.);
    s.app.w.prefs["locale"] = json!("en");
    let at = pos2(1100., 645.);
    let tools = |s: &mut Scenario| {
        s.app.menu = Some(at);
        s.app.menus = Default::default();
        s.frame(vec![]);
        for k in [Key::ArrowUp, Key::ArrowUp, Key::Enter] {
            s.frame(vec![key_event(k, Modifiers::NONE)]);
            s.frame(vec![]);
        }
        s.frame(vec![]);
    };
    let shown = |s: &Scenario, label: &str| s.painted.iter().any(|(name, _)| name == label);
    tools(&mut s);
    assert!(shown(&s, "needs at least 2 windows"));
    assert!(!shown(&s, "Undo auto-sort"));
    s.frame(vec![key_event(Key::ArrowDown, Modifiers::NONE)]);
    s.frame(vec![key_event(Key::Enter, Modifiers::NONE)]);
    assert!(s.app.panel.open);
    s.frame(vec![key_event(Key::Escape, Modifiers::NONE)]);
    for _ in 0..2 {
        s.app.w.add(NOTE, &s.ctx).unwrap();
        let card = s.app.w.cards.last_mut().unwrap();
        card.kind = 0;
        card.xy = [3200., 700.];
    }
    tools(&mut s);
    assert!(!shown(&s, "needs at least 2 windows"));
    s.frame(vec![key_event(Key::ArrowDown, Modifiers::NONE)]);
    s.frame(vec![key_event(Key::Enter, Modifiers::NONE)]);
    assert!(s.app.menu.is_none());
    assert_ne!(s.app.w.cards[0].xy, s.app.w.cards[1].xy);
    tools(&mut s);
    let undo = s
        .painted
        .iter()
        .find(|(name, _)| name == "Undo auto-sort")
        .unwrap()
        .1;
    s.click(undo.center());
    assert!(s.app.w.cards.iter().all(|c| c.xy == [3200., 700.]));
}

#[test]
fn menu_created_notes_receive_text_and_material_actions_preserve_the_source_file() {
    let mut s = Scenario::new(1280., 790., 1.);
    s.app.w.prefs["locale"] = json!("en");
    let at = pos2(440., 370.);
    s.app.menu = Some(at);
    for _ in 0..5 {
        s.frame(vec![]);
    }
    for _ in 0..3 {
        s.frame(vec![key_event(Key::ArrowDown, Modifiers::NONE)]);
        s.frame(vec![]);
    }
    s.frame(vec![key_event(Key::Enter, Modifiers::NONE)]);
    for _ in 0..6 {
        s.frame(vec![]);
    }
    assert_eq!(s.app.w.cards.len(), 1);
    assert_eq!(s.app.w.cards[0].kind, NOTE);
    s.frame(vec![Event::Text("Test note".into())]);
    assert_eq!(s.app.w.cards[0].note, "Test note");
    let note = s.app.w.cards[0].id;
    s.app.menu = Some(at);
    s.app.menus.card = Some(note);
    for _ in 0..3 {
        s.frame(vec![]);
    }
    assert!(s.painted.iter().any(|(t, _)| t == "Delete note"));
    s.app.menu = None;
    s.app.menus = Default::default();
    let file = s._dir.path().join("sample.txt");
    std::fs::write(&file, "version one").unwrap();
    s.app
        .add_materials(&s.ctx, vec![file.clone()], Some(pos2(790., 330.)));
    for _ in 0..8 {
        s.frame(vec![]);
    }
    s.app.menu = Some(pos2(790., 330.));
    s.app.menus.card = Some(s.app.w.cards.last().unwrap().id);
    for _ in 0..4 {
        s.frame(vec![]);
    }
    let label = settings::text("materialPinVersion", 1);
    let point = s
        .painted
        .iter()
        .rev()
        .find(|(t, _)| t == label)
        .unwrap()
        .1
        .center();
    s.click(point);
    assert!(s.app.menu.is_none());
    let saved =
        serde_json::to_value(s.app.w.cards.last().unwrap().material.as_ref().unwrap()).unwrap();
    assert_eq!(saved["versions"].as_array().unwrap().len(), 1);
    assert_eq!(std::fs::read_to_string(file).unwrap(), "version one");
}

#[test]
fn quick_open_selects_the_focused_file_search_and_replaces_the_previous_query() {
    let mut s = Scenario::new(1180., 780., 1.);
    let id = s.app.w.add(FILES, &s.ctx).unwrap();
    s.app.jump = Some(id);
    for _ in 0..10 {
        s.frame(vec![]);
    }
    s.app.focus = Some(id);
    for term in ["previous-qa", "Centauri"] {
        s.frame(vec![key_event(Key::P, Modifiers::COMMAND)]);
        s.frame(vec![Event::Text(term.into())]);
        s.frame(vec![]);
        assert!(s.painted.iter().any(|(v, _)| v == term), "{term}");
    }
    assert!(s.app.w.cards[0].material.is_none());
}

#[test]
fn palette_to_region_name_keeps_the_next_keystrokes_and_context_navigation() {
    let mut s = Scenario::new(1440., 900., 1.);
    s.app.w.prefs["locale"] = json!("en");
    shortcuts::preset(&mut s.app.w.prefs, "linux");
    s.frame(vec![key_event(Key::K, Modifiers::CTRL)]);
    for _ in 0..6 {
        s.frame(vec![]);
    }
    assert!(s.app.menus.palette);
    s.frame(vec![key_event(Key::Enter, Modifiers::NONE)]);
    for _ in 0..7 {
        s.frame(vec![]);
    }
    assert!(s.app.region_edit.is_some());
    s.frame(vec![Event::Text("New in palette".into())]);
    s.frame(vec![key_event(Key::Enter, Modifiers::NONE)]);
    for _ in 0..4 {
        s.frame(vec![]);
    }
    assert_eq!(s.app.w.prefs["canvasRegions"][0]["title"], "New in palette");
    assert!(s.app.region_edit.is_none());
    let center = s
        .ctx
        .screen_rect()
        .with_min_y(crate::titlebar::height(&s.ctx))
        .center();
    s.app.menu = Some(center);
    s.app.menus = Default::default();
    for _ in 0..5 {
        s.frame(vec![]);
    }
    assert!(s.painted.iter().any(|(v, _)| v == "Rename"));
    s.frame(vec![key_event(Key::R, Modifiers::NONE)]);
    for _ in 0..5 {
        s.frame(vec![]);
    }
    assert!(s.app.region_edit.is_some());
    s.frame(vec![Event::Text("Cancelled".into())]);
    s.frame(vec![key_event(Key::Escape, Modifiers::NONE)]);
    assert_eq!(s.app.w.prefs["canvasRegions"][0]["title"], "New in palette");
    s.app.menu = Some(pos2(20., 250.));
    s.app.menus = Default::default();
    for _ in 0..4 {
        s.frame(vec![]);
    }
    assert!(s.painted.iter().any(|(v, _)| v == "Launch agent"));
    assert!(s.painted.iter().any(|(v, _)| v == "Paste from clipboard"));
    assert!(s.painted.iter().any(|(v, _)| v == "Tools"));
    s.frame(vec![key_event(Key::ArrowRight, Modifiers::NONE)]);
    for _ in 0..3 {
        s.frame(vec![]);
    }
    assert!(s.painted.iter().any(|(v, _)| v == "Terminal"));
    assert!(s.painted.iter().any(|(v, _)| v == "Tools"));
    s.frame(vec![key_event(Key::Escape, Modifiers::NONE)]);
    assert!(s.app.menu.is_none());
}

#[test]
fn platform_presets_open_settings_from_simulated_shortcuts() {
    for (preset, modifiers) in [
        (
            "macos",
            Modifiers {
                mac_cmd: true,
                command: true,
                ..Default::default()
            },
        ),
        ("linux", Modifiers::CTRL),
        ("windows", Modifiers::CTRL),
    ] {
        let mut s = Scenario::new(1100., 800., 1.);
        shortcuts::preset(&mut s.app.w.prefs, preset);
        let event = key_event(Key::Comma, modifiers);
        assert_eq!(
            shortcuts::shortcut(
                s.app.w.prefs["shortcuts"].as_object().unwrap(),
                &event,
                None,
            ),
            Some("openSettings"),
            "{preset} preset"
        );
        s.frame(vec![event]);
        assert!(s.app.panel.open, "{preset} preset should open settings");
    }
}

#[test]
fn cyrillic_text_and_paste_are_delivered_as_egui_events() {
    let mut s = Scenario::new(1100., 800., 1.);
    let id = s.app.w.add(NOTE, &s.ctx).unwrap();
    s.app.jump = Some(id);
    for _ in 0..4 {
        s.frame(vec![]);
    }
    let c = &s.app.w.cards[0];
    let at = s.app.origin + Vec2::from(c.xy) * s.app.w.zoom;
    s.click(at + vec2(40., 85.));
    s.frame(vec![Event::Text("Привет, мир".into())]);
    s.frame(vec![Event::Paste(" тест вставки".into())]);
    assert_eq!(s.app.w.cards[0].note, "Привет, мир тест вставки");
    s.app.save_now();
    let w = Workspace::load(&s.app.path).unwrap();
    assert_eq!(w.cards[0].note, "Привет, мир тест вставки");
}

#[test]
fn escape_closes_settings_and_returns_to_the_canvas() {
    let mut s = Scenario::new(1100., 800., 1.);
    s.app.panel.open = true;
    s.frame(vec![key_event(Key::Escape, Modifiers::NONE)]);
    assert!(!s.app.panel.open);
    assert!(s.app.launch.is_none());
    assert!(s.app.w.cards.is_empty());
}

#[test]
fn launcher_roles_can_be_selected_without_starting_an_agent() {
    let mut s = Scenario::new(1100., 800., 1.);
    s.app.choose(1);
    for _ in 0..8 {
        s.frame(vec![]);
    }
    s.click(s.app.launch_form.roles[1].unwrap().center());
    assert!(s.app.options.orchestrator);
    s.click(s.app.launch_form.roles[0].unwrap().center());
    assert!(!s.app.options.orchestrator);
    s.frame(vec![key_event(Key::Escape, Modifiers::NONE)]);
    assert!(s.app.launch.is_none());
    assert!(s.app.w.cards.is_empty());
}

#[test]
fn four_step_wizard_saves_and_dismisses() {
    for (width, height) in [(1240., 900.), (800., 552.)] {
        let mut s = Scenario::new(width, height, 1.);
        s.app.panel.wizard = Some(0);
        for step in 0..4 {
            for _ in 0..12 {
                s.frame(vec![]);
            }
            assert_eq!(s.app.panel.wizard, Some(step));
            let next = s.ctx.read_response(Id::new("wizard-next")).unwrap().rect;
            assert!(next.bottom() < height && next.right() < width, "{next:?}");
            s.click(next.center());
        }
        assert_eq!(s.app.panel.wizard, None);
        assert_eq!(s.app.w.prefs["onboardingCompleted"], true);
        s.app.save_now();
        assert_eq!(
            Workspace::load(&s.app.path).unwrap().prefs["onboardingCompleted"],
            true
        );
    }
}

fn editable_card() -> Scenario {
    let mut s = Scenario::new(1100., 820., 1.);
    s.app.w.prefs["locale"] = json!("ru");
    let id = s.app.w.add(NOTE, &s.ctx).unwrap();
    let c = &mut s.app.w.cards[0];
    c.kind = 0;
    c.wh = [700., 430.];
    c.xy = [35., 60.];
    c.name = "Visible title".into();
    s.app.home_active = false;
    s.app.jump = None;
    s.app.focus = Some(id);
    s.app.w.pan = [130., 45.];
    s.app.w.zoom = 1.;
    for _ in 0..3 {
        s.frame(vec![])
    }
    s
}
fn key_press(s: &mut Scenario, k: Key) {
    s.frame(vec![key_event(k, Modifiers::NONE)]);
    s.frame(vec![Event::Key {
        key: k,
        physical_key: Some(k),
        pressed: false,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
}

#[test]
fn f2_seeds_visible_text_and_preserves_title_on_escape_or_empty_enter() {
    let mut s = editable_card();
    for (value, key) in [
        ("Отменить", Key::Escape),
        ("  ", Key::Enter),
        ("  Visible title ", Key::Enter),
        ("   Утро 你好   ", Key::Enter),
    ] {
        key_press(&mut s, Key::F2);
        assert!(s.app.card_menu.is_some());
        s.frame(vec![Event::Text(value.into())]);
        assert_eq!(s.app.w.cards[0].name, "Visible title");
        key_press(&mut s, key);
        assert!(s.app.card_menu.is_none());
        if value.contains("Утро") {
            assert_eq!(s.app.w.cards[0].name, "Утро 你好");
            assert!(s.app.w.cards[0].title_customized)
        } else {
            assert!(!s.app.w.cards[0].title_customized);
            assert_eq!(s.app.w.cards[0].name, "Visible title");
        }
    }
}
#[test]
fn options_open_from_header_and_padding_can_be_changed_without_renaming() {
    let mut s = editable_card();
    let at = s.app.origin + vec2(35. + 700. - 99., 60. + 27.);
    s.click(at);
    for _ in 0..3 {
        s.frame(vec![])
    }
    assert!(
        s.app.card_menu.is_some(),
        "options must stay open on the first click"
    );
    let select = s
        .painted
        .iter()
        .find(|(label, _)| label == "Свободный")
        .expect("spacious")
        .1
        .center();
    s.click(select);
    assert_eq!(s.app.w.prefs["terminalPadding"], "spacious");
    assert_eq!(s.app.w.cards[0].name, "Visible title");
    key_press(&mut s, Key::Escape);
    assert!(s.app.card_menu.is_none());
}
#[test]
fn detail_shortcut_only_changes_the_active_pixel_terminal() {
    let mut s = editable_card();
    let id = s.app.w.add(NOTE, &s.ctx).unwrap();
    s.app.w.cards[1].kind = 1;
    s.app.w.cards[1].name = "second".into();
    let global = s.app.w.prefs["terminalSkinDetail"].clone();
    key_press(&mut s, Key::F4);
    assert!(!s.app.w.cards[0].master_detail);
    s.app.w.prefs["terminalBorderSkin"] = json!("sakura");
    key_press(&mut s, Key::F4);
    assert!(s.app.w.cards[0].master_detail);
    assert!(
        !s.app
            .w
            .cards
            .iter()
            .find(|c| c.id == id)
            .unwrap()
            .master_detail
    );
    key_press(&mut s, Key::F4);
    assert!(s.app.w.cards.iter().all(|c| !c.master_detail));
    assert_eq!(s.app.w.prefs["terminalSkinDetail"], global);
}

#[test]
fn home_editor_moves_resizes_cancels_and_commits_without_changing_live_settings() {
    let mut s = Scenario::new(1440., 968., 1.);
    s.app.w.prefs["locale"] = json!("ru");
    let original = s.app.w.prefs["homeLayout"].clone();
    for save in [false, true] {
        s.app.start_home_editor();
        for _ in 0..5 {
            s.frame(vec![])
        }
        let launcher = s.tile("core.launcher");
        s.click(launcher.center());
        assert!(s.app.w.cards.is_empty());
        key_press(&mut s, Key::ArrowDown);
        key_press(&mut s, Key::ArrowDown);
        s.frame(vec![key_event(Key::ArrowRight, Modifiers::SHIFT)]);
        assert_eq!(s.app.w.prefs["homeLayout"], original);
        let button = s
            .painted
            .iter()
            .find(|(text, _)| {
                text == if save {
                    "Сохранить"
                } else {
                    "Отмена"
                }
            })
            .unwrap()
            .1
            .center();
        s.click(button);
        assert!(s.app.home_draft.is_none());
        if save {
            let layout = &s.app.w.prefs["homeLayout"];
            assert_eq!(layout[4]["row"], 10);
            assert_eq!(layout[4]["columnSpan"], 11);
            assert_eq!(
                Workspace::load(&s.app.path).unwrap().prefs["homeLayout"],
                *layout
            );
        } else {
            assert_eq!(s.app.w.prefs["homeLayout"], original)
        }
    }
}
#[test]
fn home_mouse_drag_beyond_boundary_blocks_save_until_reset() {
    let mut s = Scenario::new(1080., 784., 1.);
    s.app.w.prefs["locale"] = json!("ru");
    s.app.start_home_editor();
    for _ in 0..6 {
        s.frame(vec![])
    }
    let start = s.tile("core.settings").center();
    let end = start + vec2(0., 243.) * s.app.w.zoom;
    s.frame(vec![Event::PointerMoved(start)]);
    let pointer = |p, pressed| Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    s.frame(vec![pointer(start, true)]);
    s.frame(vec![Event::PointerMoved(end)]);
    s.frame(vec![pointer(end, false)]);
    for _ in 0..3 {
        s.frame(vec![])
    }
    assert!(
        s.painted
            .iter()
            .any(|(label, _)| label.contains("Верните все плитки"))
    );
    let find = |s: &Scenario, label: &str| {
        s.painted
            .iter()
            .find(|(v, _)| v == label)
            .unwrap()
            .1
            .center()
    };
    s.click(find(&s, "Сохранить"));
    assert!(s.app.home_draft.is_some());
    s.click(find(&s, "Сбросить раскладку"));
    for _ in 0..4 {
        s.frame(vec![])
    }
    assert!(
        !s.painted
            .iter()
            .any(|(label, _)| label.contains("Верните все плитки"))
    );
    s.click(find(&s, "Сохранить"));
    assert!(s.app.home_draft.is_none());
}

#[cfg(feature = "visual-tests")]
#[test]
fn search_fonts_and_close_only_the_topmost_control() {
    let mut s = Scenario::new(1440., 968., 1.);
    s.app.w.prefs["locale"] = json!("ru");
    s.app.panel.test_deep("interface");
    for _ in 0..7 {
        s.frame(vec![])
    }
    let at = |s: &Scenario, prefix: &str| {
        s.painted
            .iter()
            .find(|(label, _)| label.starts_with(prefix))
            .unwrap_or_else(|| panic!("missing {prefix}"))
            .1
            .center()
    };
    let trigger = at(&s, "По умолчанию (Instrument Sans)");
    assert!(at(&s, "Съешь ещё этих").y > trigger.y);
    let mono = at(&s, "По умолчанию (JetBrains Mono)");
    assert!(at(&s, "const tty").y > mono.y);
    let top = at(&s, "Сверху слева");
    let bottom = at(&s, "Снизу слева");
    assert!((top.x - bottom.x).abs() < 2. && bottom.y - top.y > 15.);
    s.click(trigger);
    assert!(Popup::is_id_open(
        &s.ctx,
        Id::new(("font-picker", "uiFont"))
    ));
    s.frame(vec![Event::Text("missingFONT12345".into())]);
    s.frame(vec![]);
    let _ = at(&s, "Шрифт не найден");
    s.frame(vec![key_event(Key::Escape, Modifiers::NONE)]);
    assert!(s.app.panel.open && !Popup::is_any_open(&s.ctx));
    s.frame(vec![]);
    s.click(trigger);
    assert!(Popup::is_any_open(&s.ctx));
    assert!(
        !s.painted
            .iter()
            .any(|(s, _)| s.contains("missingFONT12345"))
    );
    s.frame(vec![key_event(Key::Escape, Modifiers::NONE)]);
    s.frame(vec![]);
    s.app.w.prefs["uiFont"] = json!("Missing Example Font");
    s.frame(vec![]);
    s.frame(vec![]);
    let reset = at(&s, "Сбросить");
    s.click(reset);
    assert_eq!(s.app.w.prefs["uiFont"], "");
    assert!(s.app.panel.open);
}

#[test]
fn radial_keyboard_selection_is_activated_by_space_and_closes_on_outside_press() {
    let mut s = Scenario::new(1120., 860., 1.);
    s.app.w.prefs["radialLauncherItems"] = json!(["note", "terminal"]);
    s.app.menus = launcher::Menus::radial(Some(pos2(430., 310.)));
    s.frame(vec![key_event(Key::ArrowDown, Modifiers::NONE)]);
    s.frame(vec![key_event(Key::Space, Modifiers::NONE)]);
    assert_eq!(s.app.w.cards.len(), 1);
    assert_eq!(s.app.w.cards[0].kind, NOTE);
    assert!(s.app.menus.anchor.is_none());
    s.app.menus = launcher::Menus::radial(Some(pos2(430., 310.)));
    s.frame(vec![]);
    s.click(pos2(850., 670.));
    assert!(s.app.menus.anchor.is_none());
    assert_eq!(s.app.w.cards.len(), 1);
}

#[test]
fn region_from_home_avoids_tiles_and_other_regions_and_stays_visible() {
    for (width, height, scale) in [(1440., 900., 1.), (800., 600., 1.25), (1024., 740., 0.85)] {
        let mut s = Scenario::new(width, height, scale);
        let home = placement::grid(&s.app.w.prefs);
        let mut occupied = vec![home];
        for n in 0..3 {
            let point = s.app.origin + home.center().to_vec2() * s.app.w.zoom;
            s.app.add_region(point);
            for _ in 0..4 {
                s.frame(vec![]);
            }
            s.frame(vec![key_event(Key::Enter, Modifiers::NONE)]);
            for _ in 0..4 {
                s.frame(vec![]);
            }
            let r = regions::rect(&s.app.w.prefs["canvasRegions"][n]).unwrap();
            assert!(
                occupied.iter().all(|old| !r.intersects(*old)),
                "region {r:?} overlaps {occupied:?}"
            );
            let screen = Rect::from_min_size(
                s.app.origin + r.min.to_vec2() * s.app.w.zoom,
                r.size() * s.app.w.zoom,
            );
            assert!(
                s.ctx.screen_rect().expand(1.).contains_rect(screen),
                "{screen:?}"
            );
            occupied.push(r);
        }
    }
}

#[test]
fn region_without_cards_restores_the_camera_then_keeps_the_note_and_tabs() {
    let mut s = Scenario::new(1150., 740., 1.);
    s.app.w.prefs["canvasRegions"] = json!([{"id":"r","title":"Work","color":"#B8CF99","position":{"x":2000,"y":40},"size":{"width":960,"height":600}}]);
    s.app.w.prefs["persistCanvasRegions"] = json!(true);
    s.app.w.prefs["persistStickyNotes"] = json!(true);
    s.app.w.prefs["browserRestoreTabs"] = json!(true);
    s.app.home_active = false;
    s.app.w.pan = [-1450., 55.];
    s.app.w.zoom = 0.75;
    let path = s.app.path.clone();
    assert!(s.app.save_now());
    s.app = Canvas::from_workspace(
        &s.ctx,
        Workspace::load(&path).unwrap(),
        path.clone(),
        false,
        String::new(),
        false,
    );
    s.frame(vec![]);
    assert_eq!((s.app.w.pan, s.app.w.zoom), ([-1450., 55.], 0.75));
    s.size += vec2(40., 60.);
    s.frame(vec![]);
    assert_eq!(s.app.w.pan, [-1430., 85.]);
    s.app.w.add(NOTE, &s.ctx).unwrap();
    let note = &mut s.app.w.cards[0];
    note.xy = [2050., 160.];
    note.note = "Пример 你好\nsecond".into();
    s.app.w.add(BROWSER, &s.ctx).unwrap();
    let browser = &mut s.app.w.cards[1].browser;
    let urls = [
        "https://one.test/".into(),
        "https://two.test/".into(),
        "https://three.test/".into(),
    ];
    browser.restore(&urls);
    browser.restore_active(Some(1));
    assert!(s.app.save_now());
    let stored = Workspace::load(&path).unwrap();
    assert_eq!(stored.pan, s.app.w.pan);
    assert_eq!(
        stored.prefs["canvasRegions"],
        s.app.w.prefs["canvasRegions"]
    );
    assert_eq!(stored.cards[0].note, s.app.w.cards[0].note);
    assert_eq!(stored.cards[0].xy, [2050., 160.]);
    assert_eq!(stored.cards[1].browser.saved(), urls);
    assert_eq!(stored.cards[1].browser.saved_active(), Some(1));
}

#[test]
fn region_note_from_header_is_enclosed_and_avoids_existing_cards() {
    for (w, h, z) in [
        (960., 600., 1.),
        (960., 600., 0.5),
        (800., 490., 1.25),
        (360., 240., 2.),
    ] {
        let mut s = Scenario::new(1440., 900., 1.);
        s.app.home_active = false;
        s.app.jump = None;
        s.app.w.zoom = z;
        s.app.w.pan = [120. - 2000. * z, 0.];
        s.app.w.prefs["canvasRegions"] = json!([{"id":"r","title":"Region","color":"#B8CF99","position":{"x":2000,"y":40},"size":{"width":w,"height":h}}]);
        let region = regions::rect(&s.app.w.prefs["canvasRegions"][0]).unwrap();
        for n in 0..3 {
            for _ in 0..4 {
                s.frame(vec![]);
            }
            let at = s.app.origin + (region.min.to_vec2() + vec2(25., 25.)) * z;
            s.app.menu = Some(at);
            s.app.menus.zone = Some("r".into());
            for _ in 0..5 {
                s.frame(vec![]);
            }
            s.frame(vec![key_event(Key::ArrowDown, Modifiers::NONE)]);
            s.frame(vec![]);
            s.frame(vec![key_event(Key::Enter, Modifiers::NONE)]);
            for _ in 0..3 {
                s.frame(vec![]);
            }
            assert_eq!(s.app.w.cards.len(), n + 1);
            let note = s.app.w.cards[n].rect();
            assert!(region.contains_rect(note), "at {z}: {region:?} / {note:?}");
            assert!(note.top() >= region.top() + 50.);
            if w >= 800. && n < 2 {
                assert!(
                    s.app.w.cards[..n]
                        .iter()
                        .all(|c| !c.rect().intersects(note))
                );
            }
        }
    }
}

#[test]
fn inactive_browser_body_takes_focus_without_dragging_the_canvas() {
    let mut s = Scenario::new(1180., 780., 1.);
    s.app.home_active = false;
    s.app.jump = None;
    s.app.w.zoom = 1.;
    s.app.w.pan = [-1860., 0.];
    let id = s.app.w.add(BROWSER, &s.ctx).unwrap();
    let c = s.app.w.cards.last_mut().unwrap();
    c.xy = [2000., 64.];
    c.wh = [540., 432.];
    for _ in 0..6 {
        s.frame(vec![]);
    }
    let point = s.app.origin + s.app.w.cards.last().unwrap().rect().center().to_vec2();
    s.frame(vec![Event::PointerMoved(point)]);
    s.frame(vec![Event::PointerButton {
        pos: point,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    assert!(
        s.app.pan_drag.is_none(),
        "the canvas stole the browser press"
    );
    assert_eq!(s.app.focus, Some(id));
}

#[test]
fn palette_note_accepts_text_without_an_extra_click() {
    let mut s = Scenario::new(1440., 900., 1.);
    s.app.w.prefs["locale"] = json!("en");
    shortcuts::preset(&mut s.app.w.prefs, "linux");
    s.frame(vec![key_event(Key::K, Modifiers::CTRL)]);
    for _ in 0..5 {
        s.frame(vec![]);
    }
    s.frame(vec![Event::Text("note".into())]);
    s.frame(vec![]);
    s.frame(vec![key_event(Key::Enter, Modifiers::NONE)]);
    for _ in 0..8 {
        s.frame(vec![]);
    }
    assert_eq!(s.app.w.cards.len(), 1);
    assert_eq!(s.app.w.cards[0].kind, NOTE);
    s.frame(vec![Event::Text("Привет".into())]);
    s.frame(vec![key_event(Key::Enter, Modifiers::NONE)]);
    s.frame(vec![Event::Text("你好".into())]);
    assert_eq!(s.app.w.cards[0].note, "Привет\n你好");
}

#[test]
fn card_drag_and_resize_include_the_release_frame() {
    for zoom in [0.75, 1., 1.25] {
        for corner in [false, true] {
            let mut s = Scenario::new(1440., 900., 1.);
            s.app.home_active = false;
            s.app.jump = None;
            s.app.w.zoom = zoom;
            s.app.w.pan = [120. - 2000. * zoom, 0.];
            s.app.w.prefs["snapToGrid"] = json!(false);
            s.app.w.add(NOTE, &s.ctx).unwrap();
            let c = &mut s.app.w.cards[0];
            c.kind = 0;
            c.xy = [2000., 100.];
            c.wh = [700., 430.];
            for _ in 0..4 {
                s.frame(vec![]);
            }
            let r = s.app.w.cards[0].rect();
            let point = if corner {
                r.max - vec2(2., 2.)
            } else {
                r.min + vec2(140., 28.)
            };
            let from = s.app.origin + point.to_vec2() * zoom;
            let delta = vec2(80., 40.);
            let to = from + delta * zoom;
            let button = |pos, pressed| Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            };
            s.frame(vec![Event::PointerMoved(from)]);
            s.frame(vec![button(from, true)]);
            s.frame(vec![Event::PointerMoved(from + delta * zoom * 0.75)]);
            s.frame(vec![
                Event::PointerButton {
                    pos: from,
                    pressed: false,
                    button: PointerButton::Secondary,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerMoved(to),
                button(to, false),
                Event::PointerMoved(from),
            ]);
            s.frame(vec![]);
            let expected = if corner {
                Rect::from_min_max(r.min, r.max + delta)
            } else {
                r.translate(delta)
            };
            assert_eq!(
                s.app.w.cards[0].rect(),
                expected,
                "corner {corner}, zoom {zoom}"
            );
        }
    }
}

#[test]
fn canvas_pan_ends_at_button_release() {
    let mut s = Scenario::new(1440., 900., 1.);
    s.app.w.pan = [-2400., 0.];
    s.app.home_active = false;
    s.app.jump = None;
    for _ in 0..3 {
        s.frame(vec![]);
    }
    let start = pos2(510., 400.);
    let end = start + vec2(60., 30.);
    let click = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    s.frame(vec![Event::PointerMoved(start)]);
    s.frame(vec![click(start, true)]);
    s.frame(vec![Event::PointerMoved(start + vec2(40., 20.))]);
    s.frame(vec![
        Event::PointerMoved(end),
        click(end, false),
        Event::PointerMoved(start),
    ]);
    assert_eq!(s.app.w.pan, [-2340., 30.]);
    assert!(s.app.pan_drag.is_none());
}
