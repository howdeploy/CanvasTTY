use super::*;

fn button(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton {
        pos,
        pressed,
        modifiers,
        button: PointerButton::Primary,
    }
}
#[test]
fn regression_home_launcher_labels() {
    for (x, y, scale) in [
        (1440., 970., 1.),
        (920., 680., 1.25),
        (800., 550., 1.),
        (1200., 800., 0.85),
    ] {
        let mut s = Scenario::new(x, y, scale);
        s.app.w.prefs["locale"] = json!("ru");
        for preset in ["custom", "classic"] {
            s.app.w.prefs["homeAccentPreset"] = json!(preset);
            for _ in 0..3 {
                s.frame(vec![])
            }
            let dock = s.tile("core.launcher");
            let mut prev = dock.left();
            for name in ["Терминал", "Codex", "OpenShell", "Браузер", "Файлы"] {
                let r = s
                    .painted
                    .iter()
                    .find(|(text, r)| text == name && dock.contains(r.center()))
                    .unwrap_or_else(|| panic!("missing {name} at {x} {y} {scale} {preset}"))
                    .1;
                assert!(
                    dock.contains_rect(r) && r.left() >= prev && r.height() * scale >= 9.,
                    "{name} {r:?} {dock:?}"
                );
                prev = r.right();
            }
        }
    }
}
#[test]
fn regression_canvas_hand() {
    let mut s = Scenario::new(1050., 760., 1.);
    s.app.w.pan = [2000., 2000.];
    s.app.home_active = false;
    let p = pos2(300., 330.);
    let q = p + vec2(47., 31.);
    for _ in 0..3 {
        s.frame(vec![Event::PointerMoved(p)])
    }
    assert_eq!(s.cursor, CursorIcon::Grab);
    s.frame(vec![button(p, true, Modifiers::NONE)]);
    s.frame(vec![Event::PointerMoved(q)]);
    assert_eq!(s.cursor, CursorIcon::Grabbing);
    s.frame(vec![button(q, false, Modifiers::NONE)]);
    s.frame(vec![Event::PointerMoved(q)]);
    assert_eq!(s.cursor, CursorIcon::Grab);
    assert_eq!(s.app.w.pan, [2047., 2031.]);
}
#[test]
fn regression_files_initial_home() {
    let mut s = Scenario::new(1280., 800., 1.);
    s.app.choose(FILES);
    for _ in 0..5 {
        s.frame(vec![])
    }
    let c = &s.app.w.cards[0];
    assert_eq!(c.kind, FILES);
    assert!(!c.dir.as_os_str().is_empty(), "No start directory");
    assert_eq!(c.dir, directories::BaseDirs::new().unwrap().home_dir());
}
#[test]
fn regression_no_import_in_restore_control() {
    let mut s = Scenario::new(1440., 1000., 1.);
    s.app.w.prefs["locale"] = json!("ru");
    s.app.panel.open = true;
    for _ in 0..9 {
        s.frame(vec![])
    }
    assert!(
        s.painted
            .iter()
            .any(|(t, _)| t.contains("Сессии агентов после перезапуска"))
    );
    assert!(
        !s.painted
            .iter()
            .any(|(t, _)| t.contains("Импортировать раскладку CanvasTTY"))
    );
}
#[test]
fn regression_openshell_profiles_before_editor() {
    let mut s = Scenario::new(1220., 800., 1.);
    s.app.w.prefs["locale"] = json!("ru");
    s.app.choose(40);
    for _ in 0..6 {
        s.frame(vec![])
    }
    let has = |title: &str| s.painted.iter().any(|(t, _)| t.contains(title));
    assert!(
        has("Профиль") && has("Вставить JSON") && !has("Gateway"),
        "expected profile list, got {:?}",
        s.painted
            .iter()
            .map(|(t, _)| t.as_str())
            .take(26)
            .collect::<Vec<_>>()
    );
}

#[test]
fn regression_escape_closes_one_layer_and_does_not_reach_pty() {
    let mut s = Scenario::new(980., 720., 1.);
    let escape = Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    s.app.full = Some(1);
    s.app.find = Some(1);
    for step in 0..3 {
        let _ = s.ctx.run(
            RawInput {
                events: vec![escape.clone()],
                ..Default::default()
            },
            |ctx| {
                s.app.commands(ctx);
                assert_eq!(s.app.find, None);
                assert_eq!(s.app.full, (step == 0).then_some(1));
                assert_eq!(
                    ctx.input(|i| i.key_pressed(Key::Escape)),
                    step == 2,
                    "step {step}"
                );
            },
        );
        let _ = s.ctx.run(
            RawInput {
                events: vec![Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            },
            |_| {},
        );
    }
}

#[test]
fn regression_agent_limits_and_profile_actions_are_in_the_disclosures() {
    for (size, lang) in [(vec2(1440., 968.), "ru"), (vec2(850., 620.), "en")] {
        let mut s = Scenario::new(size.x, size.y, 1.);
        s.app.w.prefs["homeLayout"] = json!([]); // Clock digits must not match numeric limit options.
        s.app.w.prefs["locale"] = json!(lang);
        s.app.w.prefs["orchestrationMaxSubagents"] = json!(7);
        s.app.panel.test_launchers(0);
        for _ in 0..9 {
            s.frame(vec![])
        }
        let row = |s: &Scenario, text: &str| s.painted.iter().find(|(t, _)| t == text).map(|v| v.1);
        assert_eq!(
            s.painted
                .iter()
                .filter(|(t, _)| t == "OpenShell · Podman")
                .count(),
            1
        );
        let current = row(&s, "7").expect("custom limit");
        let next = s
            .painted
            .iter()
            .find(|(t, r)| t == "16" && (r.center().y - current.center().y).abs() < 1.)
            .expect("limit 16")
            .1;
        s.click(next.center());
        assert_eq!(s.app.w.prefs["orchestrationMaxSubagents"], 16);
        let profile = if lang == "ru" {
            "+ Профиль"
        } else {
            "+ Profile"
        };
        let paste = if lang == "ru" {
            "Вставить JSON"
        } else {
            "Paste JSON"
        };
        assert!(row(&s, profile).is_none());
        let at = row(&s, "OpenShell · Podman").unwrap().center();
        s.click(at);
        for _ in 0..5 {
            s.frame(vec![])
        }
        let first = row(&s, profile).expect("profile action");
        let second = row(&s, paste).expect("JSON action");
        assert!(first.height() >= 11. && !first.intersects(second));
        assert!(s.ctx.screen_rect().contains_rect(first));
        s.click(at);
        for _ in 0..5 {
            s.frame(vec![])
        }
        assert!(row(&s, profile).is_none());
    }
}
#[test]
fn regression_fullscreen_does_not_change_canvas_bounds() {
    let mut s = Scenario::new(1190., 780., 1.);
    let id = s.app.w.add(NOTE, &s.ctx).unwrap();
    s.app.w.cards[0].kind = 0;
    s.app.w.cards[0].xy = [-45., 29.];
    s.app.w.pan = [50., 72.];
    s.app.w.zoom = 0.82;
    s.app.focus = Some(id);
    s.app.home_active = false;
    s.app.jump = None;
    let original = s.app.w.cards[0].rect();
    for _ in 0..3 {
        s.frame(vec![]);
    }
    let start = (s.app.w.pan, s.app.w.zoom);
    for _ in 0..3 {
        s.app.full = Some(id);
        s.frame(vec![]);
        s.frame(vec![]);
        assert!(s.painted.iter().any(|(label, _)| label == "CanvasTTY"));
        s.click(pos2(1190. - 34., titlebar::height(&s.ctx) + 34.));
        assert!(s.app.full.is_none());
        assert_eq!(s.app.w.cards[0].rect(), original);
        assert_eq!((s.app.w.pan, s.app.w.zoom), start);
    }
}
#[test]
fn regression_profile_fields_and_button_bounds() {
    let mut s = Scenario::new(1440., 968., 1.);
    s.app.w.prefs["locale"] = json!("ru");
    s.app.choose(40);
    s.app.target.test_profile();
    for _ in 0..10 {
        s.frame(vec![]);
    }
    for label in [
        "Среда",
        "каталог runtime",
        "Gateway",
        "Workspace",
        "Sandbox",
        "Агент",
        "ID для запуска",
        "Папка проекта на хосте",
        "Папка проекта в контейнере",
        "HOME в контейнере с .bashrc",
        "Запуск сервисов",
        "Сохранить и запустить",
    ] {
        let rect = s
            .painted
            .iter()
            .find(|(v, _)| v.contains(label))
            .unwrap_or_else(|| panic!("missing {label}"))
            .1;
        assert!(s.ctx.screen_rect().contains_rect(rect), "{label} {rect:?}");
    }
    let cancel = s.painted.iter().find(|(v, _)| v == "Отмена").unwrap().1;
    s.click(cancel.center());
    for _ in 0..3 {
        s.frame(vec![]);
    }
    assert!(s.painted.iter().any(|(v, _)| v == "Вставить JSON"));
    assert!(s.app.w.targets.is_empty() && s.app.w.cards.is_empty());
}

#[test]
fn regression_shift_marquee_keeps_focus_and_drags_a_rigid_group() {
    let mut s = Scenario::new(1440., 968., 1.);
    s.app.w.pan = [-3000., 0.];
    s.app.w.zoom = 1.;
    s.app.w.prefs["snapToGrid"] = json!(false);
    s.app.home_active = false;
    for i in 0..3 {
        s.app.w.add(NOTE, &s.ctx).unwrap();
        let c = s.app.w.cards.last_mut().unwrap();
        c.xy = [3100. + i as f32 * 370., 150.];
        c.wh = [300., 210.];
        c.kind = 0;
    }
    let active = s.app.w.cards[2].id;
    s.app.focus = Some(active);
    s.app.jump = None;
    for _ in 0..3 {
        s.frame(vec![]);
    }
    let start = pos2(60., 130.);
    let end = pos2(600., 395.);
    s.frame(vec![Event::PointerMoved(start)]);
    s.frame(vec![button(start, true, Modifiers::SHIFT)]);
    s.frame(vec![Event::PointerMoved(end)]);
    s.frame(vec![
        button(end, false, Modifiers::SHIFT),
        Event::PointerMoved(start),
    ]);
    assert!(s.app.selection.selected(s.app.w.cards[0].id));
    assert!(s.app.selection.selected(s.app.w.cards[1].id));
    assert!(!s.app.selection.selected(active));
    assert_eq!(s.app.focus, Some(active));
    assert_eq!(s.app.w.pan, [-3000., 0.]);
    let mut coords = s
        .app
        .w
        .cards
        .iter()
        .map(|c| (c.id, c.rect()))
        .collect::<std::collections::BTreeMap<_, _>>();
    let p = pos2(137., 205.);
    let q = p + vec2(24., 38.);
    s.frame(vec![Event::PointerMoved(p)]);
    s.frame(vec![button(p, true, Modifiers::NONE)]);
    s.frame(vec![Event::PointerMoved(q)]);
    for c in &s.app.w.cards {
        assert_eq!(c.rect(), coords[&c.id]);
    }
    s.frame(vec![
        button(q, false, Modifiers::NONE),
        Event::PointerMoved(p),
    ]);
    for c in &s.app.w.cards {
        let old = coords.remove(&c.id).unwrap();
        assert_eq!(
            c.rect(),
            if c.id == active {
                old
            } else {
                old.translate(q - p)
            }
        );
    }
    s.click(start);
    assert!(!s.app.selection.has_selection());
}

#[test]
fn regression_summary_layout_threshold_and_status_for_different_scales() {
    for scale in [0.85, 1., 1.25] {
        let mut s = Scenario::new(1440., 968., scale);
        s.app.w.prefs["homeLayout"] = json!([]); // Isolate summary text from the Home session list.
        s.app.w.prefs["locale"] = json!("ru");
        s.app.home_active = false;
        s.app.jump = None;
        let id = s.app.w.add(NOTE, &s.ctx).unwrap();
        let title = "Codex · Моя папка с очень длинным названием проекта";
        let c = &mut s.app.w.cards[0];
        c.kind = 1;
        c.name = title.into();
        c.xy = [0., 0.];
        c.title_customized = true;
        let translation = settings::text("statusUnavailable", 0);
        for size in [[420., 260.], [700., 430.], [960., 640.]] {
            s.app.w.cards[0].wh = size;
            for z in [0.12, 0.2, 0.44, 0.499, 0.5, 0.501, 0.8] {
                s.app.w.zoom = z;
                s.app.w.pan = [83., 65.];
                for _ in 0..3 {
                    s.frame(vec![Event::PointerMoved(pos2(20., 170.))]);
                }
                let origin = pos2(83., 65. + titlebar::height(&s.ctx));
                let r = Rect::from_min_size(origin, Vec2::from(size) * z);
                let status = s
                    .painted
                    .iter()
                    .find(|(t, b)| t == translation && r.contains(b.center()))
                    .map(|v| v.1);
                assert_eq!(status.is_some(), z < 0.5, "{size:?} at {z} with UI {scale}");
                if let Some(line) = status {
                    let text = s
                        .painted
                        .iter()
                        .filter(|(name, b)| name == title && r.contains(b.center()))
                        .max_by(|a, b| a.1.height().total_cmp(&b.1.height()))
                        .expect("title not rendered")
                        .1;
                    assert!(
                        r.contains_rect(text) && r.contains_rect(line),
                        "{r:?} <- {text:?}, {line:?}"
                    );
                    assert!(
                        (text.left() - line.left()).abs() < 0.8
                            && text.bottom() <= line.top() + 1.0,
                        "{z} {text:?} {line:?}"
                    );
                    assert!(text.left() > r.left() + width_of_icon(z, size[0]));
                }
            }
        }
        s.app.w.cards[0].error = "closed".into();
        s.app.w.zoom = 0.2;
        s.app.w.prefs["focusActivation"] = json!("single");
        s.frame(vec![]);
        s.frame(vec![]);
        assert!(
            s.painted
                .iter()
                .any(|(t, _)| t == settings::text("statusFailed", 0))
        );
        s.click(pos2(160., 156.));
        assert_eq!(s.app.focus, Some(id));
        assert!(s.app.w.zoom > 0.5);
    }
    fn width_of_icon(z: f32, width: f32) -> f32 {
        20. * z.min(width / 1000.)
    }
}
#[test]
fn regression_zoom_limits_are_stable_and_retain_the_anchor() {
    let mut w = Workspace::default();
    let p = vec2(233., 113.);
    for (factor, limit) in [(0.02, 0.2), (90., 1.35)] {
        let before = (p - Vec2::from(w.pan)) / w.zoom;
        w.zoom_at(p, factor);
        assert_eq!(w.zoom, limit);
        let stable = w.pan;
        for _ in 0..24 {
            w.zoom_at(p, factor);
        }
        assert_eq!(w.pan, stable);
        assert!(((p - Vec2::from(w.pan)) / w.zoom - before).length() < 0.001);
    }
}

fn header_scene(kind: usize, scale: f32, zoom: f32) -> (Scenario, u64) {
    let mut s = Scenario::new(1280., 900., scale);
    s.app.home_active = false;
    s.app.jump = None;
    s.app.w.zoom = zoom;
    s.app.w.pan = [2000., 2000.];
    let id = s.app.w.add(NOTE, &s.ctx).unwrap();
    let card = &mut s.app.w.cards[0];
    card.kind = kind;
    card.xy = [-1900. / zoom, -1900. / zoom];
    card.wh = [560., 340.];
    for _ in 0..4 {
        s.frame(vec![]);
    }
    (s, id)
}

#[test]
fn terminal_header_owns_the_pointer_across_each_action() {
    for (scale, zoom) in [(1., 1.), (1.25, 0.75), (0.85, 1.3)] {
        let (mut s, id) = header_scene(0, scale, zoom);
        let key = Id::new(("card", id));
        for n in 0..3usize {
            let rect = s.ctx.read_response(key.with(n)).unwrap().rect;
            for pos in [
                rect.center(),
                rect.left_center() + vec2(0.5, 0.),
                rect.right_center() - vec2(0.5, 0.),
                rect.center_top() + vec2(0., 0.5),
                rect.center_bottom() - vec2(0., 0.5),
            ] {
                s.frame(vec![Event::PointerMoved(pos)]);
                assert_eq!(
                    s.cursor,
                    CursorIcon::PointingHand,
                    "action {n}, {pos:?} in {rect:?}, scale {scale}, zoom {zoom}"
                );
            }
        }
        let x = s.ctx.read_response(key.with(0usize)).unwrap().rect;
        let next = s.ctx.read_response(key.with(1usize)).unwrap().rect;
        let gap = x.left_center().lerp(next.right_center(), 0.5);
        s.frame(vec![Event::PointerMoved(gap)]);
        assert_eq!(
            s.cursor,
            CursorIcon::Move,
            "gap between close and maximize at {zoom}"
        );
        s.click(gap);
        assert!(s.app.w.cards.len() == 1 && s.app.full.is_none());
        let drag = s.ctx.read_response(key.with("drag")).unwrap().rect;
        s.frame(vec![Event::PointerMoved(drag.center())]);
        assert_eq!(s.cursor, CursorIcon::Move);
        s.frame(vec![Event::PointerMoved(pos2(35., 420.))]);
        assert_eq!(s.cursor, CursorIcon::Grab);
    }
}

#[test]
fn closing_a_terminal_matches_the_original_environment_policy() {
    for (kind, plugin, prompt) in [
        (0, None, false),
        (1, None, false),
        (0, Some("canvastty.container"), false),
        (1, Some("org.example.environment"), true),
    ] {
        let (mut s, id) = header_scene(kind, 1., 1.);
        s.app.w.prefs["confirmCloseWindow"] = json!(true);
        s.app.w.cards[0].options.environment =
            plugin.map(|name| json!({"pluginId":name,"ref":{"id":"demo"},"label":"QA"}));
        let x = s
            .ctx
            .read_response(Id::new(("card", id)).with(0usize))
            .unwrap()
            .rect;
        s.click(x.right_center() - vec2(1., 0.));
        assert_eq!(
            s.app.w.cards.len(),
            usize::from(prompt),
            "{kind}, {plugin:?}"
        );
        assert_eq!(s.app.close, prompt.then_some(id));
        assert!(!s.app.quitting);
        if prompt {
            for _ in 0..5 {
                s.frame(vec![]);
            }
            assert!(s.painted.iter().any(|(label, _)| label.contains("QA")));
            for labels in [
                ["Сохранить", "Keep"],
                ["Удалить", "Remove"],
                ["Отмена", "Cancel"],
            ] {
                assert!(
                    s.painted
                        .iter()
                        .any(|(label, _)| labels.contains(&label.as_str()))
                );
            }
            s.frame(vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
            assert!(s.app.close.is_none() && s.app.w.cards.len() == 1);
        }
    }
}

#[test]
fn orchestrator_notes_keep_their_css_size_weight_and_contrast() {
    for (l, scale) in [(0, 1.), (1, 0.85), (0, 1.25)] {
        let mut s = Scenario::new(1440., 1000., scale);
        s.app.w.prefs["appSkin"] = json!("midnight");
        s.app.w.prefs["locale"] = json!(["ru", "en"][l]);
        s.app.w.prefs["agentControlEnabled"] = json!(false);
        s.app.choose(1);
        s.app.options.orchestrator = true;
        s.app.options.profile = "yolo".into();
        for _ in 0..12 {
            s.frame(vec![]);
        }
        let output = s.render(vec![]);
        let format = |expected: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    Shape::Text(t) if t.galley.text() == expected => {
                        Some(&t.galley.job.sections[0].format)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {expected} at {scale}"))
        };
        for (key, color) in [
            (
                settings::text("orchestratorEndpointOff", l),
                controls::rgb(0x040810),
            ),
            (settings::text("enableAgentControl", l), Color32::WHITE),
            (crate::launch_dialog::CODEX_RISK[l], controls::rgb(0x512821)),
        ] {
            let f = format(key);
            assert_eq!(f.color, color, "{key}");
            assert_eq!(f.font_id.family, fonts::strong(12.).family, "{key}");
            assert!((f.font_id.size * scale - 12.).abs() < 0.05, "{key}");
        }
        let action = s
            .painted
            .iter()
            .find(|(t, _)| t == settings::text("enableAgentControl", l))
            .unwrap()
            .1;
        let edge = action.left_center() - vec2(8. / scale, 0.);
        s.frame(vec![Event::PointerMoved(edge)]);
        assert_eq!(s.cursor, CursorIcon::PointingHand);
        s.click(edge);
        assert_eq!(s.app.w.prefs["agentControlEnabled"], true);
        assert!(s.app.w.cards.is_empty() && s.app.launch == Some(1));
    }
}

#[test]
fn close_shortcut_preserves_other_cards_and_material_confirmation() {
    let (mut s, id) = header_scene(0, 1., 1.);
    s.app.w.prefs["shortcuts"]["closeWindow"] = json!("Ctrl+W");
    let path = s._dir.path().join("review.txt");
    std::fs::write(&path, "draft").unwrap();
    let material = s.app.w.add(FILES, &s.ctx).unwrap();
    s.app
        .w
        .cards
        .last_mut()
        .unwrap()
        .set_material(path.clone(), Some(&s.app.path));
    s.app.focus = Some(id);
    s.app.full = Some(id);
    let press = |pressed| Event::Key {
        key: Key::W,
        physical_key: Some(Key::W),
        pressed,
        repeat: false,
        modifiers: Modifiers::CTRL,
    };
    s.frame(vec![press(true), press(false)]);
    assert!(s.app.close.is_none() && s.app.full.is_none() && s.app.focus.is_none());
    assert_eq!(s.app.w.cards.len(), 1);
    assert_eq!(s.app.w.cards[0].id, material);
    s.app.focus = Some(material);
    s.frame(vec![press(true), press(false)]);
    assert_eq!(s.app.close, Some(material));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "draft");
}

#[cfg(unix)]
fn shell_scene(args: Vec<String>) -> Scenario {
    let mut s = Scenario::new(1440., 968., 1.);
    s.app.w.prefs["locale"] = json!("en");
    s.app.w.add(NOTE, &s.ctx).unwrap();
    let card = &mut s.app.w.cards[0];
    card.kind = 0;
    card.session = Some(
        session::Session::start(
            &s.ctx,
            session::tty::Options {
                shell: Some(session::tty::Shell::new("/bin/sh".into(), args)),
                working_directory: Some(s._dir.path().into()),
                env: [("PS1".to_string(), "CT_PROMPT> ".to_string())].into(),
                ..Default::default()
            },
            screen::size(Rect::from_min_size(Pos2::ZERO, s.size), 14.),
            1000,
        )
        .unwrap(),
    );
    s
}
#[cfg(unix)]
fn wait_for_terminal_text(s: &Scenario, token: &str, seconds: u64) {
    let start = Instant::now();
    let session = s.app.w.cards[0].session.as_ref().unwrap();
    while !session.visible_text(1200).contains(token) {
        assert!(
            !session.closed() && start.elapsed() < Duration::from_secs(seconds),
            "No {token}"
        );
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[cfg(unix)]
#[test]
fn terminal_wheel_reports_mouse_then_scrolls_history() {
    for engine in ["ghostty", "xterm"] {
        let mut s = shell_scene(vec!["-i".into()]);
        s.app.w.prefs["terminalEngine"] = json!(engine);
        s.app.w.prefs["invertTerminalWheel"] = json!(false);
        s.app.focus = Some(s.app.w.cards[0].id);
        s.app.full = s.app.focus;
        wait_for_terminal_text(&s, "CT_PROMPT>", 5);
        let at = pos2(300., 240.);
        s.frame(vec![Event::PointerMoved(at)]);
        s.app.w.cards[0].session.as_ref().unwrap().write(
            "seq 1 600; stty raw -echo; printf '\\033[?1000h\\033[?1006hREADY%s' now; dd bs=1 count=6 of=wheel 2>/dev/null; printf '\\033[?1000l\\033[?1006l'; stty sane\r".into(),
        );
        wait_for_terminal_text(&s, "READYnow", 5);
        let wheel = |unit, dy| Event::MouseWheel {
            unit,
            delta: vec2(0., dy),
            modifiers: Modifiers::NONE,
        };
        s.frame(vec![wheel(MouseWheelUnit::Line, 1.)]);
        wait_for_terminal_text(&s, "CT_PROMPT>", 5);
        assert_eq!(
            std::fs::read(s._dir.path().join("wheel")).unwrap(),
            b"\x1b[<64;"
        );
        let offset = |s: &Scenario| {
            s.app.w.cards[0]
                .session
                .as_ref()
                .unwrap()
                .term
                .lock()
                .grid()
                .display_offset()
        };
        assert_eq!(offset(&s), 0);
        s.frame(vec![wheel(MouseWheelUnit::Point, 120.)]);
        assert!(offset(&s) > 0);
        s.frame(vec![wheel(MouseWheelUnit::Point, -120.)]);
        assert_eq!(offset(&s), 0);
    }
}

#[cfg(unix)]
#[test]
fn terminal_selection_includes_the_release_coordinate_in_a_coalesced_frame() {
    for engine in ["ghostty", "xterm"] {
        // An interactive shell can redraw its prompt after the fullscreen resize.
        let mut s = shell_scene(vec![
            "-c".into(),
            "printf 'CT_PROMPT> '; read -r line".into(),
        ]);
        s.app.w.prefs["terminalEngine"] = json!(engine);
        s.app.w.prefs["terminalPadding"] = json!("none");
        s.app.w.prefs["terminalBorderSkin"] = json!("classic");
        s.app.focus = Some(s.app.w.cards[0].id);
        s.app.full = s.app.focus;
        for _ in 0..4 {
            s.frame(vec![]);
        }
        wait_for_terminal_text(&s, "CT_PROMPT>", 5);
        let from = pos2(1., titlebar::height(&s.ctx) + 8.);
        let to = from + vec2(112., 0.);
        s.frame(vec![Event::PointerMoved(from)]);
        s.frame(vec![button(from, true, Modifiers::NONE)]);
        s.frame(vec![Event::PointerMoved(from + vec2(24., 0.))]);
        s.frame(vec![
            Event::PointerMoved(to),
            button(to, false, Modifiers::NONE),
            Event::PointerMoved(from),
        ]);
        let selected = s.app.w.cards[0]
            .session
            .as_ref()
            .unwrap()
            .term
            .lock()
            .selection_to_string()
            .unwrap_or_default();
        assert_eq!(selected.trim_end(), "CT_PROMPT>", "{engine}");
    }
}

#[cfg(unix)]
#[test]
#[ignore = "real interactive PTY and a ten-second silent command"]
fn home_shell_sleep_keeps_the_open_label() {
    let mut s = shell_scene(vec!["-i".into()]);
    let mut seen = Vec::new();
    let mut observe = |s: &mut Scenario, stage: &str| {
        s.frame(vec![]);
        let row = &s.app.w.cards[0];
        let label = settings::text(
            card_summary::status(card_summary::state(row), row.kind).0,
            1,
        );
        assert!(
            s.painted.iter().any(|(t, _)| t == label),
            "HOME did not show {label}"
        );
        eprintln!("{stage} {label}");
        seen.push(label);
    };
    wait_for_terminal_text(&s, "CT_PROMPT>", 5);
    s.app.w.cards[0]
        .session
        .as_ref()
        .unwrap()
        .write("sleep 10".into());
    wait_for_terminal_text(&s, "sleep 10", 5);
    observe(&mut s, "before Enter");
    s.app.w.cards[0]
        .session
        .as_ref()
        .unwrap()
        .write("; printf 'CT_%s\\n' FINISHED\r".into());
    std::thread::sleep(Duration::from_millis(220));
    observe(&mut s, "after Enter");
    std::thread::sleep(Duration::from_secs(4));
    assert!(
        !s.app.w.cards[0]
            .session
            .as_ref()
            .unwrap()
            .visible_text(1200)
            .contains("CT_FINISHED")
    );
    observe(&mut s, "silent");
    wait_for_terminal_text(&s, "CT_FINISHED", 15);
    observe(&mut s, "returned");
    assert_eq!(seen, ["Open"; 4]);
}
