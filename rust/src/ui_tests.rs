use super::*;
use eframe::App;
struct Scenario {
    ctx: Context,
    app: Canvas,
    size: Vec2,
    time: f64,
    painted: Vec<(String, Rect)>,
    cursor: CursorIcon,
    _dir: tempfile::TempDir,
}
impl Scenario {
    fn new(width: f32, height: f32, scale: f32) -> Self {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        let mut w = Workspace::default();
        w.prefs["uiScale"] = json!(scale);
        w.prefs["expertSettingsEnabled"] = json!(true);
        w.prefs["homeLauncherProviders"] = json!(["codex"]);
        w.directory = dir.path().to_string_lossy().into_owned();
        let app = Canvas::from_workspace(&ctx, w, path, true, String::new(), false);
        let mut s = Self {
            ctx,
            app,
            size: vec2(width, height),
            time: 0.,
            painted: Vec::new(),
            cursor: CursorIcon::Default,
            _dir: dir,
        };
        for _ in 0..4 {
            s.frame(vec![]);
        }
        s
    }
    fn frame(&mut self, events: Vec<Event>) {
        self.render(events);
    }
    fn render(&mut self, events: Vec<Event>) -> FullOutput {
        self.time += 0.1;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                self.size / self.ctx.zoom_factor(),
            )),
            modifiers: events
                .iter()
                .find_map(|e| match e {
                    Event::PointerButton { modifiers, .. } | Event::Key { modifiers, .. } => {
                        Some(*modifiers)
                    }
                    _ => None,
                })
                .unwrap_or_default(),
            events,
            time: Some(self.time),
            ..Default::default()
        };
        let mut frame = eframe::Frame::_new_kittest();
        let output = self.ctx.run(input, |ctx| self.app.update(ctx, &mut frame));
        self.painted = labels(&output);
        self.cursor = output.platform_output.cursor_icon;
        output
    }
    fn click(&mut self, point: Pos2) {
        self.frame(vec![Event::PointerMoved(point)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos: point,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }])
        }
        self.frame(vec![]);
    }
    fn finish_launch(&mut self) {
        let deadline = Instant::now() + std::time::Duration::from_secs(6);
        while self.app.launch.is_some() && self.app.launch_form.error.is_empty() {
            assert!(Instant::now() < deadline, "session never reached a result");
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.frame(vec![]);
        }
    }
    fn tile(&self, name: &str) -> Rect {
        let place = self.app.w.prefs["homeLayout"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["widgetId"] == name)
            .unwrap();
        let rect = home::tile(place);
        Rect::from_min_size(
            self.app.origin + rect.min.to_vec2() * self.app.w.zoom,
            rect.size() * self.app.w.zoom,
        )
    }
}
#[cfg(feature = "visual-tests")]
#[test]
fn live_skin_dialog_has_reachable_actions_and_escape_preserves_the_panel_and_preferences() {
    for (w, h, l) in [(1440., 968., 0), (800., 600., 0), (960., 620., 1)] {
        let mut s = Scenario::new(w, h, 1.);
        s.app.w.prefs["locale"] = json!(["ru", "en"][l]);
        let before = s.app.w.prefs.clone();
        s.app.panel.test_deep("frame-form");
        for _ in 0..12 {
            s.frame(vec![]);
        }
        let find = |label: &str| {
            s.painted
                .iter()
                .find(|(name, _)| name == label)
                .unwrap_or_else(|| panic!("{label} missing at {w}"))
                .1
        };
        let zip = find(["Загрузить ZIP", "Add ZIP"][l]);
        let files = find(["Загрузить файлы", "Add files"][l]);
        assert!(
            (zip.center().y - files.center().y).abs() < 1.0,
            "{w}: {zip:?} {files:?}"
        );
        let create = find(["Создать тему", "Create theme"][l]);
        assert!(create.right() <= w && create.bottom() <= h && files.right() <= w);
        let counter = find("0/10");
        assert!(counter.right() < create.left());
        s.frame(vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            modifiers: Modifiers::NONE,
            repeat: false,
        }]);
        assert!(s.app.panel.open && s.app.panel.borders.creator.is_none());
        assert_eq!(s.app.w.prefs, before);
    }
}
#[test]
fn home_layout_and_controls_across_window_sizes() {
    for (width, height) in [(1440., 1000.), (1100., 800.), (920., 680.)] {
        for scale in [0.85, 1., 1.25] {
            let mut s = Scenario::new(width, height, scale);
            for id in [
                "core.clock",
                "core.media",
                "core.sessions",
                "core.limits",
                "core.launcher",
                "core.settings",
            ] {
                let tile = s.tile(id);
                assert!(
                    s.ctx.screen_rect().contains_rect(tile),
                    "{width} {height} scale={scale} {id} {tile:?}"
                );
            }
            s.click(s.tile("core.settings").center());
            assert!(s.app.panel.open, "{width} {height} scale={scale}");
            s.app.panel.open = false;
            s.frame(vec![]);
            s.frame(vec![]);
            s.click(s.tile("core.clock").center());
            assert!(s.app.clock);
        }
    }
}
#[test]
fn opening_settings_hides_the_existing_home_tooltip_under_a_stationary_pointer() {
    let mut s = Scenario::new(1440., 900., 1.);
    let avatar = s.tile("core.media").center();
    s.frame(vec![Event::PointerMoved(avatar)]);
    for _ in 0..12 {
        s.frame(vec![]);
    }
    let tip = |s: &Scenario| {
        s.painted
            .iter()
            .any(|(label, _)| label.contains("GIF, WebP"))
    };
    assert!(tip(&s));
    s.app.panel.open = true;
    for _ in 0..6 {
        s.frame(vec![]);
    }
    assert!(!tip(&s));
    s.app.panel.open = false;
    for _ in 0..12 {
        s.frame(vec![]);
    }
    assert!(tip(&s));
}
#[test]
fn links_and_shortcuts_have_one_target() {
    let mut s = Scenario::new(1100., 800., 1.);
    let key = Event::Key {
        key: Key::Comma,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: if cfg!(target_os = "macos") {
            Modifiers {
                mac_cmd: true,
                command: true,
                ..Default::default()
            }
        } else {
            Modifiers::CTRL
        },
    };
    s.frame(vec![key]);
    assert!(s.app.panel.open);
    s.app.panel.open = false;
    s.frame(vec![]);
    s.frame(vec![]);
    let launch = s.tile("core.launcher");
    s.click(launch.center() + vec2(-launch.width() / 5., 0.));
    assert_eq!(s.app.launch, Some(1));
    assert!(s.app.w.cards.is_empty());
}

#[test]
fn material_drop_restore_and_filtering() {
    let mut s = Scenario::new(1240., 880., 1.);
    let mut paths = vec![];
    for i in 0..5 {
        let p = s._dir.path().join(format!("fixture-{i}.txt"));
        std::fs::write(&p, "opaque-content-1234").unwrap();
        paths.push(p);
    }
    let pointer = pos2(140., 140.);
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, s.size)),
        events: vec![Event::PointerMoved(pointer)],
        dropped_files: paths
            .iter()
            .map(|path| DroppedFile {
                path: Some(path.clone()),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let mut frame = eframe::Frame::_new_kittest();
    let _ = s.ctx.run(raw, |ctx| s.app.update(ctx, &mut frame));
    let cards = &s.app.w.cards;
    assert_eq!(cards.len(), 5);
    assert!((cards[1].xy[0] - cards[0].xy[0] - 544.).abs() < 0.01);
    assert!((cards[4].xy[1] - cards[0].xy[1] - 424.).abs() < 0.01);
    assert!(
        cards
            .iter()
            .all(|c| c.session.is_none() && c.material.is_some())
    );
    s.app.save_now();
    assert!(s.app.error.is_empty());
    assert!(
        !std::fs::read_to_string(&s.app.path)
            .unwrap()
            .contains("opaque-content-1234")
    );
    let w = Workspace::load(&s.app.path).unwrap();
    assert_eq!(w.cards.len(), 5);
    s.app.add_materials(&s.ctx, paths, None);
    assert_eq!(s.app.w.cards.len(), 5);
    s.app.w.add(FILES, &s.ctx);
    s.app.w.prefs["persistMaterials"] = json!(false);
    s.app.save_now();
    let w = Workspace::load(&s.app.path).unwrap();
    assert_eq!(w.cards.len(), 1);
    assert!(w.cards[0].material.is_none());
}
#[test]
fn user_can_temporarily_hide_art_and_restore_the_theme() {
    let mut s = Scenario::new(1100., 800., 1.);
    s.app.w.prefs["appSkin"] = json!("midnight");
    s.app.w.prefs["pattern"] = json!("grid");
    let copy = s.app.w.prefs.clone();
    for key in [Key::F6, Key::F7, Key::F7, Key::F6] {
        let was = (s.app.panel.suspend, s.app.panel.plain);
        s.frame(vec![Event::Key {
            key,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::SHIFT,
            physical_key: None,
        }]);
        let next = (s.app.panel.suspend, s.app.panel.plain);
        assert_ne!(was, next);
        assert_eq!(s.app.w.prefs, copy);
        s.frame(vec![Event::Key {
            key,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::SHIFT,
            physical_key: None,
        }]);
    }
    assert!(!s.app.panel.suspend && !s.app.panel.plain);
}

#[test]
fn capture_cancel_conflict_and_invoke() {
    let mut s = Scenario::new(1120., 800., 1.);
    s.app.panel.destination("keyboardShortcuts");
    for _ in 0..7 {
        s.frame(vec![]);
    }
    let event = |key: Key| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    s.app.panel.keyboard.capture = Some("openSettings");
    s.frame(vec![event(Key::F4)]);
    assert_eq!(
        s.app.panel.keyboard.capture,
        Some("openSettings"),
        "conflict"
    );
    s.frame(vec![event(Key::Escape)]);
    assert!(
        s.app.panel.open && s.app.panel.keyboard.capture.is_none(),
        "cancel preserves panel"
    );
    s.app.panel.keyboard.capture = Some("openSettings");
    s.frame(vec![event(Key::F9)]);
    assert_eq!(s.app.w.prefs["shortcuts"]["openSettings"], "F9");
    assert_eq!(s.app.w.prefs["keyboardPreset"], "custom");
    s.app.panel.open = false;
    s.frame(vec![]);
    s.frame(vec![]);
    s.frame(vec![event(Key::F9)]);
    assert!(s.app.panel.open);
}

#[test]
fn home_presets_paint_their_own_colors_without_replacing_the_custom_swatches() {
    let mut s = Scenario::new(1260., 860., 1.);
    let custom = json!({"clock":"#231405","launcher":"#0F859F","browser":"#B84880","settings":"#AB90BA","media":"#F57126"});
    s.app.w.prefs["homeAccentColors"] = custom.clone();
    for (preset, clock, settings) in [
        ("custom", 0x231405, 0xab90ba),
        ("mono", 0xd8dce1, 0xc3c7ce),
        ("warm", 0xf1d4a8, 0xd99aa6),
        ("cool", 0xc4dce2, 0xc3a9d9),
        ("classic", 0xd8e1c5, 0xd5a2c9),
        ("custom", 0x231405, 0xab90ba),
    ] {
        s.app.w.prefs["homeAccentPreset"] = json!(preset);
        s.frame(vec![]);
        let output = s.ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, s.size)),
                ..Default::default()
            },
            |ctx| s.app.update(ctx, &mut eframe::Frame::_new_kittest()),
        );
        for (tile, rgb) in [("core.clock", clock), ("core.settings", settings)] {
            let at = s.tile(tile).center();
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|shape| matches!(&shape.shape, Shape::Rect(r)
                if r.rect.contains(at) && r.fill == controls::rgb(rgb))),
                "{tile} {preset}"
            );
        }
        assert_eq!(s.app.w.prefs["homeAccentColors"], custom);
    }
}
#[test]
fn quick_flick_uses_the_original_press_even_when_events_share_a_frame() {
    for (scale, drag) in [(1., 110.), (1.25, 24.), (0.85, 38.)] {
        let mut s = Scenario::new(1660., 900., scale);
        s.app.w.prefs["radialLauncherEnabled"] = json!(true);
        s.app.w.prefs["radialLauncherItems"] = json!(["note", "browser", "terminal", "settings"]);
        let at = pos2(1460., 410.) / scale;
        let target = at - vec2(0., drag);
        let mouse = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Secondary,
            modifiers: Modifiers::NONE,
        };
        s.frame(vec![Event::PointerMoved(at)]);
        let point = ((at - s.app.origin) / s.app.w.zoom).to_pos2();
        s.frame(vec![
            mouse(at, true),
            Event::PointerMoved(target),
            mouse(target, false),
        ]);
        for _ in 0..3 {
            s.frame(vec![]);
        }
        assert_eq!(s.app.w.cards.len(), 1, "scale={scale}");
        assert_eq!(s.app.w.cards[0].kind, NOTE);
        assert!(s.app.w.cards[0].rect().center().distance(point) < 0.01);
        assert!(s.app.menu.is_none() && s.app.menus.anchor.is_none());
    }
}

#[test]
fn radial_escape_does_not_reopen_the_context_menu_on_release() {
    let mut s = Scenario::new(1300., 850., 1.);
    s.app.w.prefs["radialLauncherEnabled"] = json!(true);
    let pos = pos2(1145., 349.);
    let click = |pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Secondary,
        modifiers: Modifiers::NONE,
    };
    s.frame(vec![Event::PointerMoved(pos)]);
    s.frame(vec![click(true)]);
    assert_eq!(s.app.menus.anchor, Some(pos));
    s.frame(vec![Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        modifiers: Modifiers::NONE,
        repeat: false,
    }]);
    s.frame(vec![click(false)]);
    s.frame(vec![]);
    assert!(s.app.menu.is_none() && s.app.menus.anchor.is_none());
    s.frame(vec![click(true)]);
    s.frame(vec![click(false)]);
    assert_eq!(s.app.menu, Some(pos));
}

#[test]
fn radial_release_launches_once_where_pressed() {
    let mut s = Scenario::new(1420., 920., 1.);
    s.app.w.prefs["radialLauncherEnabled"] = json!(true);
    s.app.w.prefs["radialLauncherItems"] = json!(["note", "settings", "browser"]);
    let start = pos2(1205., 457.);
    let end = start - vec2(0., 96.);
    let event = |at: Pos2, pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    s.frame(vec![Event::PointerMoved(start)]);
    s.frame(vec![event(start, true)]);
    assert_eq!(s.app.menus.anchor, Some(start));
    let position = (start - s.app.origin) / s.app.w.zoom;
    s.frame(vec![Event::PointerMoved(end)]);
    s.frame(vec![event(end, false)]);
    s.frame(vec![]);
    assert_eq!(s.app.w.cards.len(), 1);
    assert_eq!(s.app.w.cards[0].kind, NOTE);
    // WorkspaceCanvas activates stickyNoteAtPoint at the original press, not the release.
    let note = &s.app.w.cards[0];
    assert_eq!(note.wh, [300., 220.]);
    assert!(note.rect().center().distance(position.to_pos2()) < 0.001);
    assert!((Vec2::from(note.xy) - (position - vec2(150., 110.))).length() < 0.001);
    assert!(s.app.menu.is_none() && s.app.menus.anchor.is_none());
}
#[test]
fn fullscreen_search_close_dismisses_only_search_then_restore_exits_fullscreen() {
    let mut s = Scenario::new(1220., 820., 1.);
    let id = s.app.w.add(NOTE, &s.ctx).unwrap();
    let shell = if cfg!(windows) {
        session::tty::Shell::new("cmd.exe".into(), vec!["/D".into(), "/Q".into()])
    } else {
        session::tty::Shell::new("/bin/sh".into(), vec![])
    };
    let card = &mut s.app.w.cards[0];
    card.kind = 0;
    card.session = Some(
        session::Session::start(
            &s.ctx,
            session::tty::Options {
                shell: Some(shell),
                working_directory: Some(card.dir.clone()),
                ..Default::default()
            },
            screen::size(Rect::from_min_size(Pos2::ZERO, s.size), 14.),
            1000,
        )
        .unwrap(),
    );
    s.app.focus = Some(id);
    s.app.full = Some(id);
    s.app.find = Some(id);
    for _ in 0..3 {
        s.frame(vec![]);
    }
    let top = pos2(s.ctx.screen_rect().right(), titlebar::height(&s.ctx));
    assert_eq!(s.app.find, Some(id));
    s.click(top + vec2(-30., HEADER + 25.));
    assert_eq!(s.app.find, None, "close search below the restore control");
    assert_eq!(s.app.full, Some(id));
    s.click(top + vec2(-34., 34.));
    assert_eq!(s.app.full, None);
}

#[test]
fn palette_search_opens_matched_session() {
    let mut s = Scenario::new(1220., 820., 1.);
    let id = s.app.w.add(NOTE, &s.ctx).unwrap();
    s.app.w.cards[0].name = "Проверка палитры".into();
    s.app.menus = launcher::Menus::search();
    s.frame(vec![]);
    s.frame(vec![]);
    s.frame(vec![Event::Text("палитры".into())]);
    s.frame(vec![Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    s.frame(vec![]);
    assert!(!s.app.menus.palette);
    assert_eq!(s.app.focus, Some(id));
    assert_eq!(s.app.w.cards.len(), 1);
}

#[test]
fn canvas_menu_avoids_moved_panels_and_preserves_its_launch_point() {
    let mut s = Scenario::new(1280., 720., 1.);
    s.app.w.prefs["locale"] = json!("ru");
    let menu = Id::new(("launch-menu", false, false, 9usize));
    let panels = |s: &Scenario| {
        s.app
            .panels(s.ctx.screen_rect().with_min_y(titlebar::height(&s.ctx)))
            .visible()
            .collect::<Vec<_>>()
    };
    for (anchor, place) in [
        (pos2(200., 100.), "top-right"),
        (pos2(1258., 102.), "top-right"),
        (pos2(24., 91.), "top-left"),
        (pos2(1261., 650.), "top-right"),
    ] {
        s.app.w.prefs["minimapPlacement"] = json!(place);
        s.app.menu = Some(anchor);
        s.app.menus = Default::default();
        for _ in 0..5 {
            s.frame(vec![]);
        }
        let rect = s.ctx.memory(|m| m.area_rect(menu)).unwrap();
        assert_eq!(s.app.menu, Some(anchor));
        assert!(s.ctx.screen_rect().contains_rect(rect), "{rect:?}");
        if anchor.x == 200. {
            assert!(
                (rect.height() - 426.).abs() < 3. && rect.width() > 300.,
                "{rect:?}"
            );
            assert_eq!(rect.min, anchor);
            assert!(
                s.painted
                    .iter()
                    .any(|(text, _)| text == settings::text("materialsAddFiles", 0))
            );
        }
        for panel in panels(&s) {
            assert!(
                !rect.intersects(panel),
                "{anchor:?} menu {rect:?} covers {panel:?}"
            );
        }
    }
    let point = ((s.app.menu.unwrap() - s.app.origin) / s.app.w.zoom).to_pos2();
    let note = s
        .painted
        .iter()
        .rev()
        .find(|(name, _)| name == settings::text("newStickyNote", 0))
        .unwrap()
        .1;
    s.click(note.center());
    assert!(s.app.menu.is_none());
    assert_eq!(s.app.w.cards.len(), 1);
    assert!(s.app.w.cards[0].rect().center().distance(point) < 0.1);
}

#[test]
fn hidden_limits_link_fits_the_default_home_tile() {
    for (w, h, scale) in [
        (1280., 720., 1.),
        (920., 620., 1.25),
        (1366., 768., 0.85),
        (1440., 900., 1.),
    ] {
        let mut s = Scenario::new(w, h, scale);
        s.app.w.prefs["homeLimitProviders"] = json!([]);
        for (l, locale) in ["ru", "en"].iter().enumerate() {
            s.app.w.prefs["locale"] = json!(locale);
            s.frame(vec![]);
            let label = settings::text("noVisibleLimits", l);
            let r = s.painted.iter().find(|(text, _)| text == label).unwrap().1;
            let tile = s.tile("core.limits");
            let z = s.app.w.zoom;
            assert!(tile.contains_rect(r));
            assert!(
                r.height() < 24. * z,
                "{locale} {r:?} in {tile:?} z={z} natural={:?}",
                s.ctx.fonts(|f| f
                    .layout_no_wrap(
                        label.to_string(),
                        FontId::proportional(16. * z),
                        Color32::WHITE
                    )
                    .size())
            );
        }
    }
}

#[test]
fn hidden_limits_link_wraps_in_a_narrow_tile_and_still_opens_settings() {
    let mut s = Scenario::new(1280., 720., 1.);
    s.app.w.prefs["homeLimitProviders"] = json!([]);
    s.app.w.prefs["locale"] = json!("ru");
    let tile = s.app.w.prefs["homeLayout"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["widgetId"] == "core.limits")
        .unwrap();
    tile["columnSpan"] = json!(3);
    for _ in 0..3 {
        s.frame(vec![]);
    }
    let link = s
        .painted
        .iter()
        .find(|(text, _)| text == settings::text("noVisibleLimits", 0))
        .unwrap()
        .1;
    assert!(s.tile("core.limits").contains_rect(link));
    assert!(link.height() > 24. * s.app.w.zoom);
    s.click(link.center());
    assert!(s.app.panel.open);
}

#[test]
fn pi_copy_and_reconnect_are_mutually_exclusive_in_both_locales() {
    for (locale, copy, card) in [
        ("en", "Open a copy of the conversation", "New card"),
        ("ru", "Открыть копию диалога", "Новая карточка"),
    ] {
        let mut s = Scenario::new(1440., 1000., 1.);
        s.app.w.prefs["locale"] = json!(locale);
        let path = s._dir.path().to_owned();
        s.app.w.targets.push(serde_json::from_value(json!({"id":"box","name":"pi-test","engine":"podman","cwd":path,"workdir":"/project","kind":8})).unwrap());
        let id = s.app.w.add(NOTE, &s.ctx).unwrap();
        let stopped = s.app.w.cards.last_mut().unwrap();
        stopped.kind = 8;
        stopped.name = "Stopped".into();
        stopped.options.profile = "normal".into();
        stopped.dir = path.clone();
        s.app.choose(8);
        s.app.launch_form.dir = Some(path.display().to_string());
        s.app.launch_form.environment = Some(0);
        s.app.launch_form.resume = true;
        for _ in 0..6 {
            s.frame(vec![]);
        }
        assert!(!s.painted.iter().any(|(text, _)| text == copy));
        s.frame(vec![Event::Text(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
        )]);
        for _ in 0..3 {
            s.frame(vec![]);
        }
        let find = |s: &Scenario, label: &str| {
            s.painted
                .iter()
                .find(|(text, _)| text == label)
                .map(|(_, r)| r.center())
        };
        let button = find(&s, copy).unwrap_or_else(|| panic!("missing {copy}"));
        assert!(find(&s, card).is_some());
        s.click(button);
        assert!(find(&s, card).is_none());
        s.click(find(&s, copy).unwrap());
        assert!(find(&s, card).is_some());
        assert!(
            s.app
                .w
                .cards
                .iter()
                .any(|c| c.id == id && c.target.is_none() && c.preparing.is_none())
        );
    }
}

#[test]
fn launch_invalid_path_keeps_dialog_and_escape_keeps_previous_directory() {
    for size in [vec2(1440., 968.), vec2(900., 680.), vec2(620., 420.)] {
        let mut s = Scenario::new(size.x, size.y, 1.);
        let before = s.app.w.directory.clone();
        s.app.choose(1);
        for _ in 0..7 {
            s.frame(vec![])
        }
        if size.y >= 680. {
            assert!(
                s.app.launch_form.overflow < 1.5,
                "{size:?} clipped {} points",
                s.app.launch_form.overflow
            );
        }
        let button = s.app.launch_form.go.expect("submit control");
        assert!(
            button.left() >= 0. && button.right() <= size.x + 2.,
            "{size:?} {button:?}"
        );
        s.app.launch_form.dir = Some(s._dir.path().join("missing").display().to_string());
        s.click(button.center());
        assert_eq!(s.app.launch, Some(1));
        if size.x > 800. {
            assert!(!s.app.launch_form.error.is_empty());
        }
        s.frame(vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        assert!(s.app.launch.is_none());
        assert_eq!(s.app.w.directory, before);
        assert!(s.app.w.cards.is_empty());
    }
}

#[test]
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
fn agent_hooks_in_settings_show_disabled_extensions_and_confirm_a_specific_revision() {
    let mut s = Scenario::new(1480., 1040., 1.);
    s.app.w.prefs["locale"] = json!("en");
    let root = s._dir.path().join("demo");
    std::fs::create_dir(&root).unwrap();
    let info = json!({"apiVersion":2,"id":"org.local.events","name":"Status fixture","version":"1.0.0",
        "description":"Local events","permissions":[],"contributions":[],
        "hooks":[{"id":"status","entry":"status.mjs","title":"Log a status change","description":"Local test hook",
                    "events":["session-start","after-tool"],"providers":["qwen","opencode"]}]});
    std::fs::write(root.join("canvastty.plugin.json"), info.to_string()).unwrap();
    std::fs::write(root.join("status.mjs"), "\n").unwrap();
    let checked = crate::manifest::check(&root).unwrap();
    let installed = |enabled| {
        serde_json::from_value(json!({"name":"Status fixture","enabled":enabled,
        "root":root,"manifest":checked,"repository":"example/demo"}))
        .unwrap()
    };
    s.app.w.plugins.push(installed(false));
    s.app.panel.destination("kimiAcp");
    for _ in 0..9 {
        s.frame(vec![]);
    }
    let find =
        |s: &Scenario, text: &str| s.painted.iter().find(|(t, _)| t == text).map(|(_, r)| *r);
    let t = |key: &'static str| crate::settings::text(key, 1);
    assert!(find(&s, "Log a status change").is_some());
    assert!(find(&s, t("noOptionalPluginHooks")).is_none());
    assert!(find(&s, t("pluginHookDisabledPlugin")).is_some());
    assert!(
        s.painted
            .iter()
            .any(|(v, _)| v.contains("Qwen Code · OpenCode"))
    );
    assert!(
        s.painted
            .iter()
            .any(|(v, _)| v.contains(t("pluginHookEventAfterTool")))
    );
    let toggle = |s: &mut Scenario, enabled: bool| {
        for _ in 0..5 {
            s.frame(vec![]);
        }
        let title = find(s, "Log a status change").unwrap();
        let (_, button) = s
            .painted
            .iter()
            .filter(|(name, r)| {
                name == t(if enabled { "on" } else { "off" }) && r.left() > title.right()
            })
            .min_by_key(|(_, r)| (r.center().y - title.center().y).abs() as u32)
            .unwrap();
        s.click(button.center());
        for _ in 0..5 {
            s.frame(vec![]);
        }
    };
    toggle(&mut s, false);
    assert!(find(&s, t("pluginHookTrustAndEnable")).is_none());
    s.app.w.plugins[0] = installed(true);
    s.frame(vec![]);
    toggle(&mut s, false);
    assert!(!crate::plugins::hooks::active(&s.app.w.plugins, 7));
    assert!(find(&s, t("pluginHookReviewRepository")).is_some());
    s.click(find(&s, t("cancel")).unwrap().center());
    assert!(find(&s, t("pluginHookTrustAndEnable")).is_none());
    toggle(&mut s, false);
    std::fs::write(root.join("status.mjs"), "\n\n").unwrap();
    s.click(find(&s, t("pluginHookTrustAndEnable")).unwrap().center());
    assert!(!crate::plugins::hooks::active(&s.app.w.plugins, 7));
    assert!(find(&s, t("pluginHookChangeFailed")).is_some());
    toggle(&mut s, false);
    s.click(find(&s, t("pluginHookTrustAndEnable")).unwrap().center());
    assert!(crate::plugins::hooks::active(&s.app.w.plugins, 7));
    assert!(crate::plugins::hooks::active(&s.app.w.plugins, 3));
    assert!(!crate::plugins::hooks::active(&s.app.w.plugins, 1));
    toggle(&mut s, true);
    assert!(!crate::plugins::hooks::active(&s.app.w.plugins, 3));
}

#[test]
fn opening_files_twice_focuses_same_card() {
    let mut s = Scenario::new(1400., 960., 1.);
    for _ in 0..2 {
        s.app.choose(FILES);
        for _ in 0..3 {
            s.frame(vec![]);
        }
    }
    assert_eq!(s.app.w.cards.len(), 1);
    let c = &s.app.w.cards[0];
    assert_eq!(s.app.focus, Some(c.id));
    assert_eq!(c.wh, [780., 520.]);
    assert_eq!(c.dir, directories::BaseDirs::new().unwrap().home_dir());
}

#[path = "menu_matrix.rs"]
mod menu_matrix;
#[path = "overlay_tests.rs"]
mod overlay_tests;

#[test]
fn titlebar_controls_and_shutdown_respect_small_windows_and_unsaved_state() {
    let mut s = Scenario::new(800., 552., 1.);
    let right = s.size.x - if cfg!(target_os = "macos") { 10. } else { 148. };
    s.click(pos2(right - 64., 15.));
    assert!(s.app.usage);
    let mut s = Scenario::new(800., 552., 1.);
    s.click(pos2(right - 205., 15.));
    assert!(s.app.duo.open);
    let mut s = Scenario::new(800., 552., 1.);
    s.app.w.prefs["confirmCloseWindow"] = json!(true);
    if cfg!(target_os = "macos") {
        s.app.request_exit(&s.ctx, true)
    } else {
        s.click(pos2(776., 18.))
    }
    assert!(s.app.quitting && !s.app.approved);
    s.app.quitting = false;
    s.app.w.prefs["confirmCloseWindow"] = json!(false);
    s.app.path = s._dir.path().to_path_buf();
    s.app.request_exit(&s.ctx, false);
    assert!(!s.app.approved && !s.app.error.is_empty());
    s.app.path = s._dir.path().join("workspace.json");
    s.app.request_exit(&s.ctx, false);
    assert!(s.app.approved && s.app.error.is_empty() && s.app.path.is_file());
}

#[test]
fn sessions_scroll_locally_then_focus_the_selected_card() {
    let mut s = Scenario::new(1240., 880., 1.);
    s.app.w.prefs["useScrollWheelToZoom"] = json!(true);
    s.app.w.prefs["canvasWheelCaptureMode"] = json!("off");
    for _ in 0..12 {
        s.app.w.add(NOTE, &s.ctx);
        s.app.w.cards.last_mut().unwrap().kind = 1;
    }
    for _ in 0..3 {
        s.frame(vec![])
    }
    let zoom = s.app.w.zoom;
    let pan = s.app.w.pan;
    let p = s.tile("core.sessions").left_top() + vec2(92., 46.) * zoom;
    s.frame(vec![Event::PointerMoved(p)]);
    s.frame(vec![Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(0., -1300.),
        modifiers: Modifiers::NONE,
    }]);
    for _ in 0..18 {
        s.frame(vec![])
    }
    assert_eq!((s.app.w.zoom, s.app.w.pan), (zoom, pan));
    s.click(p);
    assert!(
        s.app.focus.is_some_and(|id| (1..=10).contains(&id)),
        "{:?}",
        s.app.focus
    );
}

pub(crate) fn labels(output: &FullOutput) -> Vec<(String, Rect)> {
    fn text(shape: &Shape, out: &mut Vec<(String, Rect)>) {
        match shape {
            Shape::Vec(children) => {
                for item in children {
                    text(item, out)
                }
            }
            Shape::Text(t) => out.push((
                t.galley.text().to_owned(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            _ => (),
        }
    }
    let mut out = vec![];
    for s in &output.shapes {
        text(&s.shape, &mut out)
    }
    out
}

#[path = "parity_tests.rs"]
mod parity;

#[test]
fn pending_autosave_survives_intermediate_repaints_without_a_clock() {
    let mut s = Scenario::new(1120., 820., 1.);
    s.app.w.prefs["homeLayout"] = json!([]);
    s.app.w.prefs["canvasBackground"] = json!("none");
    s.app.w.prefs["homeLimitProviders"] = json!([]);
    s.app.w.prefs["persistStickyNotes"] = json!(true);
    s.app.w.add(NOTE, &s.ctx).unwrap();
    s.app.w.cards[0].note = "last typed line".into();
    s.app.changed(&s.ctx);
    let deadline = s.app.save_at;
    s.app.w.cards[0].note.push_str(" 你好");
    s.app.changed(&s.ctx);
    assert_eq!(
        s.app.save_at, deadline,
        "continuous edits must not postpone a pending save"
    );
    s.ctx.request_repaint();
    for _ in 0..4 {
        s.frame(vec![])
    }
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, s.size)),
        time: Some(s.time + 0.06),
        ..Default::default()
    };
    let mut frame = eframe::Frame::_new_kittest();
    let out = s.ctx.run(input, |ctx| s.app.update(ctx, &mut frame));
    let delay = out.viewport_output[&ViewportId::ROOT].repaint_delay;
    assert!(
        s.app.save_at.is_none() || delay <= Duration::from_millis(680),
        "unsaved input went idle for {delay:?}"
    );
    s.app.error = "another notification".into();
    s.app.save_at = Some(Instant::now());
    s.frame(vec![]);
    assert_eq!(s.app.error, "another notification");
    assert_eq!(
        Workspace::load(&s.app.path).unwrap().cards[0].note,
        "last typed line 你好"
    );
}

#[test]
fn visible_pointer_only_seat_can_open_settings_without_a_keyboard() {
    let mut scene = Scenario::new(1280., 720., 1.);
    let pos = scene.tile("core.settings").center();
    let button = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for events in [
        vec![Event::PointerMoved(pos)],
        vec![button(true)],
        vec![],
        vec![button(false)],
        vec![],
    ] {
        scene.time += 0.09;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, scene.size)),
            time: Some(scene.time),
            focused: false,
            events,
            ..Default::default()
        };
        let _ = scene.ctx.run(input, |ctx| {
            scene.app.update(ctx, &mut eframe::Frame::_new_kittest())
        });
    }
    assert!(
        scene.app.panel.open,
        "the pointer release must reach the settings button"
    );
}

#[test]
fn local_orchestrator_shows_first_use_confirmation_and_never_autostarts() {
    let mut s = Scenario::new(1280., 880., 1.);
    s.app.w.prefs["agentControlEnabled"] = json!(true);
    s.app.w.prefs["locale"] = json!("en");
    let at = select_local_bypass(&mut s, 1, true);
    s.click(at);
    assert_eq!(s.app.launch, Some(1));
    assert!(s.app.w.cards.is_empty());
    assert!(
        s.app.launch_form.error.is_empty(),
        "{}",
        s.app.launch_form.error
    );
    assert!(
        s.painted
            .iter()
            .any(|(t, _)| t == settings::text("dangerousFirstUse", 1))
    );
    let mut preview = s.app.options.clone();
    assert!(preview.args(1).is_err());
    preview.confirmed = true;
    assert!(preview.args(1).is_err());
    preview.local_client = true;
    assert!(preview.args(1).is_ok());
    preview.lineage = Some(("parent".into(), 1));
    assert!(preview.args(1).is_err());
    preview.lineage = None;
    preview.initial = Some("task".into());
    assert!(preview.args(1).is_err());
    assert!(
        serde_json::from_value::<agents::Launch>(serde_json::to_value(&preview).unwrap())
            .unwrap()
            .args(1)
            .is_err()
    );
}

fn select_local_bypass(s: &mut Scenario, kind: usize, orchestrator: bool) -> Pos2 {
    s.app.choose(kind);
    for _ in 0..10 {
        s.frame(vec![]);
    }
    assert_ne!(s.app.options.profile, "yolo");
    if orchestrator {
        s.click(s.app.launch_form.roles[1].unwrap().center());
        for _ in 0..4 {
            s.frame(vec![]);
        }
    }
    let mode = crate::launch_dialog::mode("yolo", usize::from(s.app.w.prefs["locale"] == "en"));
    let pos = s
        .painted
        .iter()
        .rev()
        .find(|(t, _)| t == mode)
        .unwrap()
        .1
        .center();
    s.click(pos);
    for _ in 0..4 {
        s.frame(vec![]);
    }
    assert_eq!(s.app.options.profile, "yolo");
    assert_eq!(s.app.options.orchestrator, orchestrator);
    s.app.launch_form.go.unwrap().center()
}

#[test]
fn bypass_first_use_is_two_arrow_clicks_then_one_per_cli_across_roles_and_reload() {
    for (first_role, locale, scale) in [(true, "ru", 1.), (false, "en", 1.25)] {
        let mut s = Scenario::new(1360., 930., scale);
        let fixture = crate::test_provider::fixture(s._dir.path());
        let prefs = &mut s.app.w.prefs;
        prefs["locale"] = json!(locale);
        prefs["agentControlEnabled"] = json!(true);
        prefs["providerCliOverrides"] = json!({"codex":fixture,"claude":fixture});
        for name in ["codex", "claude"] {
            assert_eq!(
                crate::cli::provider_program(prefs, name, None).as_deref(),
                Some(fixture.as_path())
            );
        }
        let visible = |s: &Scenario, key: &str| {
            s.painted
                .iter()
                .any(|(t, _)| t == settings::text(key, usize::from(locale == "en")))
        };
        let at = select_local_bypass(&mut s, 1, first_role);
        assert!(visible(&s, "confirmLaunch"));
        s.click(at);
        assert!(s.app.w.cards.is_empty() && visible(&s, "dangerousFirstUse"));
        assert!(!crate::launch_dialog::acknowledged(&s.app.w.prefs, "codex"));
        assert!(s.app.launch_form.go.unwrap().contains(at));
        s.click(at);
        s.finish_launch();
        assert_eq!(s.app.w.cards.len(), 1, "{}", s.app.launch_form.error);
        assert!(s.app.launch.is_none());
        assert!(!s.app.w.cards[0].options.confirmed);
        assert!(s.app.save_now());
        s.app.w = Workspace::load(&s.app.path).unwrap();
        assert_eq!(
            s.app.w.prefs["acknowledgedDangerousProfiles"],
            json!(["codex"])
        );
        assert!(s.app.w.cards.is_empty(), "session restoration is off");
        for (n, role) in [!first_role, first_role].into_iter().enumerate() {
            let at = select_local_bypass(&mut s, 1, role);
            for key in ["dangerousFirstUse", "confirmLaunch"] {
                assert!(!visible(&s, key), "{key}, role={role}");
            }
            assert!(
                s.painted
                    .iter()
                    .any(|(label, _)| label.contains(if locale == "ru" {
                        "без песочницы Codex"
                    } else {
                        "without the Codex sandbox"
                    })),
                "Remembering consent must not hide the risk for role={role}"
            );
            s.click(at);
            s.finish_launch();
            assert_eq!(s.app.w.cards.len(), n + 1, "{}", s.app.launch_form.error);
            assert!(s.app.launch.is_none());
        }
        let at = select_local_bypass(&mut s, 2, false);
        s.click(at);
        assert!(visible(&s, "dangerousFirstUse"));
        assert_eq!(s.app.w.cards.len(), 2);
        assert!(!crate::launch_dialog::acknowledged(
            &s.app.w.prefs,
            "claude"
        ));
    }
}

#[test]
fn first_arrow_is_not_consent_and_an_explicit_confirmation_survives_launch_failure() {
    let mut s = Scenario::new(1200., 830., 1.);
    let at = select_local_bypass(&mut s, 1, false);
    s.click(at);
    s.frame(vec![Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        modifiers: Modifiers::NONE,
        repeat: false,
    }]);
    assert!(s.app.launch.is_none());
    assert!(!crate::launch_dialog::acknowledged(&s.app.w.prefs, "codex"));
    let at = select_local_bypass(&mut s, 1, false);
    s.app.options.account = "missing-account".into();
    s.click(at);
    assert!(s.app.launch_form.error.is_empty());
    assert!(!crate::launch_dialog::acknowledged(&s.app.w.prefs, "codex"));
    s.click(at);
    assert!(s.app.w.cards.is_empty());
    assert!(s.app.launch_form.error.contains("account"));
    assert!(!s.app.options.confirmed);
    assert!(s.app.save_at.is_some());
    assert!(s.app.save_now());
    let saved = Workspace::load(&s.app.path).unwrap();
    assert!(crate::launch_dialog::acknowledged(&saved.prefs, "codex"));
}

#[test]
fn launch_profile_labels_keep_whole_words_inside_the_buttons() {
    for (locale, l) in [("ru", 0), ("en", 1)] {
        for (width, scale) in [(1440., 1.), (930., 1.25), (620., 0.85)] {
            let mut s = Scenario::new(width, 900., scale);
            s.app.w.prefs["locale"] = json!(locale);
            s.app.w.prefs["agentIsolation"] = json!("on");
            for kind in [11, 14, 2, 1] {
                s.app.choose(kind);
                for _ in 0..6 {
                    s.frame(vec![])
                }
                for profile in agents::available_profiles(kind, crate::isolation::available()) {
                    let name = crate::launch_dialog::mode(profile, l);
                    let (_, r) = s.painted.iter().rev().find(|(t, _)| t == name).unwrap();
                    let lines = if name.contains(' ') { 2. } else { 1. };
                    assert!(
                        r.height() * scale <= 25. * lines,
                        "{name} {width} {scale} {r:?}"
                    );
                }
                let go = s.app.launch_form.go.unwrap();
                assert!(
                    go.left() >= 0. && go.right() * scale <= width + 2.,
                    "{go:?}"
                );
            }
        }
    }
}

#[test]
fn codex_dialog_keeps_css_pixel_bounds_at_all_interface_scales() {
    for scale in [0.85, 1., 1.05, 1.25] {
        let mut s = Scenario::new(1440., 970., scale);
        s.app.choose(1);
        for _ in 0..10 {
            s.frame(vec![]);
        }
        let role = s.app.launch_form.roles[1].unwrap();
        let other = s.app.launch_form.roles[0].unwrap();
        let submit = s.app.launch_form.go.unwrap();
        for (actual, expected) in [
            (role.height(), 48.),
            (role.width(), 397.5),
            (role.left() - other.right(), 9.),
            (submit.width(), 64.),
            (submit.height(), 70.),
            (submit.top() - role.bottom(), 13.),
        ] {
            assert!(
                (actual * scale - expected).abs() < 1.6,
                "{actual} x {scale}, want {expected}"
            );
        }
    }
}
#[test]
fn role_mode_and_launch_use_a_pointer_over_text_and_padding() {
    for (lang, width, scale) in [("ru", 1280., 1.05), ("en", 930., 1.)] {
        let mut s = Scenario::new(width, 880., scale);
        s.app.w.prefs["locale"] = json!(lang);
        s.app.w.prefs["agentControlEnabled"] = json!(true);
        s.app.choose(1);
        for _ in 0..10 {
            s.frame(vec![]);
        }
        let role = s.app.launch_form.roles[1].unwrap();
        let go = s.app.launch_form.go.unwrap();
        let profile = crate::launch_dialog::mode("normal", usize::from(lang == "en"));
        let text = s
            .painted
            .iter()
            .rev()
            .find(|(label, _)| label == profile)
            .unwrap()
            .1;
        for point in [
            role.center(),
            role.left_center() + vec2(6., 0.),
            text.center(),
            text.center() - vec2(0., 21.),
            go.center(),
        ] {
            s.frame(vec![Event::PointerMoved(point)]);
            assert_eq!(s.cursor, CursorIcon::PointingHand, "{lang} {point:?}");
        }
        s.click(role.left_center() + vec2(7., 0.));
        assert!(s.app.options.orchestrator);
        for _ in 0..5 {
            s.frame(vec![]);
        }
        let text = s
            .painted
            .iter()
            .rev()
            .find(|(label, _)| label == profile)
            .unwrap()
            .1;
        s.click(text.center());
        assert!(s.app.options.orchestrator);
        assert_eq!(s.app.options.profile, "normal");
        s.frame(vec![Event::PointerMoved(pos2(20., 110.))]);
        assert_ne!(s.cursor, CursorIcon::PointingHand);
    }
}

#[test]
fn desktop_home_click_survives_a_slow_frame_without_turning_a_drag_into_a_click() {
    for drag in [false, true] {
        let mut scene = Scenario::new(860., 590., 1.);
        let r = scene.tile("core.launcher");
        let pos = r.center() - vec2(r.width() / 5., 0.);
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        scene.frame(vec![Event::PointerMoved(pos)]);
        scene.frame(vec![button(true)]);
        if drag {
            scene.frame(vec![Event::PointerMoved(pos + vec2(35., 0.))]);
            scene.frame(vec![Event::PointerMoved(pos)]);
        }
        scene.time += 1.1;
        scene.frame(vec![button(false)]);
        scene.frame(vec![]);
        assert_eq!(scene.app.launch, (!drag).then_some(1));
        assert!(scene.app.w.cards.is_empty());
    }
}

#[test]
fn note_edit_menu_respects_focus_selection_and_undo() {
    for (locale, select, cut) in [
        ("ru", "Выбрать все", "Вырезать"),
        ("en", "Select All", "Cut"),
    ] {
        let mut s = Scenario::new(1100., 800., 1.);
        s.app.w.prefs["locale"] = json!(locale);
        let id = s.app.w.add(NOTE, &s.ctx).unwrap();
        s.app.jump = Some(id);
        s.app.w.cards[0].note = "Привет 你好".into();
        for _ in 0..4 {
            s.frame(vec![]);
        }
        let at = s.app.origin + Vec2::from(s.app.w.cards[0].xy) * s.app.w.zoom + vec2(80., 90.);
        let action = |s: &mut Scenario, label: &str| {
            s.frame(vec![Event::PointerMoved(at)]);
            for pressed in [true, false] {
                s.frame(vec![Event::PointerButton {
                    button: PointerButton::Secondary,
                    pos: at,
                    pressed,
                    modifiers: Modifiers::NONE,
                }]);
            }
            for _ in 0..3 {
                s.frame(vec![])
            }
            let pos = s
                .painted
                .iter()
                .find(|(v, _)| v == label)
                .unwrap_or_else(|| panic!("Menu item {label} missing"))
                .1
                .center();
            s.click(pos);
            s.frame(vec![]);
        };
        s.click(at);
        action(&mut s, select);
        s.frame(vec![Event::Text("Z".into())]);
        assert_eq!(s.app.w.cards[0].note, "Z");
        action(&mut s, select);
        action(&mut s, cut);
        assert_eq!(s.app.w.cards[0].note, "");
        s.frame(vec![Event::Key {
            key: Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }]);
        assert_eq!(s.app.w.cards[0].note, "Z");
        assert!(s.app.menu.is_none());
    }
}

#[test]
#[cfg(feature = "visual-tests")]
fn launcher_rows_edit_the_intended_saved_list_even_while_radial_is_off() {
    for l in ["ru", "en"] {
        let mut s = Scenario::new(1440., 968., 1.);
        s.app.w.prefs["locale"] = json!(l);
        s.app.w.prefs["radialLauncherEnabled"] = json!(false);
        s.app.w.prefs["radialLauncherItems"] =
            json!(["codex", "note", "terminal", "browser", "settings"]);
        let canvas = s.app.w.prefs["canvasLauncherItems"].clone();
        s.app.panel.test_deep("quick");
        for frame in 0..16 {
            if frame == 5 {
                s.app.panel.test_scroll("quick");
            }
            s.frame(vec![]);
        }
        // The same label can be visible on HOME behind the modal. Pick the topmost painted row.
        let pos = s
            .painted
            .iter()
            .rev()
            .find(|(label, r)| label == "Codex" && r.top() > 140. && r.bottom() < 930.)
            .expect("missing quick menu row")
            .1
            .center();
        s.click(pos);
        assert_eq!(
            s.app.w.prefs["radialLauncherItems"],
            json!(["note", "terminal", "browser", "settings"])
        );
        assert_eq!(s.app.w.prefs["canvasLauncherItems"], canvas);
        assert_eq!(s.app.w.prefs["radialLauncherEnabled"], false);
        s.click(pos);
        assert_eq!(
            s.app.w.prefs["radialLauncherItems"],
            json!(["note", "terminal", "browser", "settings", "codex"])
        );
        let quick = s.app.w.prefs["radialLauncherItems"].clone();
        s.app.panel.test_deep("home-agents");
        for frame in 0..16 {
            if frame == 5 {
                s.app.panel.test_scroll("home-agents");
            }
            s.frame(vec![]);
        }
        let x = s
            .painted
            .iter()
            .rev()
            .find(|(v, _)| {
                v == if l == "ru" {
                    "Запуск"
                } else {
                    "Launcher"
                }
            })
            .expect("launcher column")
            .1
            .center()
            .x;
        let y = s
            .painted
            .iter()
            .rev()
            .find(|(v, r)| v == "Codex" && r.top() > 140. && r.bottom() < 930.)
            .expect("home Codex")
            .1
            .center()
            .y;
        s.click(pos2(x, y));
        for k in ["homeLauncherProviders", "canvasLauncherItems"] {
            assert!(
                !s.app.w.prefs[k]
                    .as_array()
                    .unwrap()
                    .contains(&json!("codex")),
                "{k}"
            );
        }
        s.click(pos2(x, y));
        let path = s._dir.path().join("reopened.json");
        s.app.w.save(&path).unwrap();
        let saved = Workspace::load(&path).unwrap();
        for k in ["homeLauncherProviders", "canvasLauncherItems"] {
            assert_eq!(
                saved.prefs[k]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|v| *v == "codex")
                    .count(),
                1
            );
        }
        assert_eq!(saved.prefs["radialLauncherItems"], quick);
    }
}

#[test]
fn regions_are_centered_only_after_confirmation_and_escape_discards_the_draft() {
    let mut s = Scenario::new(1180., 776., 1.);
    s.app.home_active = false;
    s.app.w.pan = [-2400., 0.];
    s.frame(vec![]);
    let point = pos2(460., 286.);
    let center = ((point - s.app.origin) / s.app.w.zoom).to_pos2();
    let key = |key| Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    s.app.add_region(point);
    for _ in 0..4 {
        s.frame(vec![]);
    }
    assert_eq!(s.app.w.prefs["canvasRegions"], json!([]));
    s.frame(vec![key(Key::Escape)]);
    assert!(s.app.region_edit.is_none());
    s.app.add_region(point);
    for _ in 0..4 {
        s.frame(vec![]);
    }
    s.frame(vec![Event::Text("  QA area  ".into())]);
    s.frame(vec![key(Key::Enter)]);
    for _ in 0..3 {
        s.frame(vec![]);
    }
    let record = &s.app.w.prefs["canvasRegions"][0];
    assert_eq!(record["title"], "QA area");
    assert_eq!(record["color"], "#B8CF99");
    let r = regions::rect(record).unwrap();
    assert!(r.center().distance(center) < 0.1);
    assert_eq!(r.size(), vec2(960., 600.));
    assert!(s.app.region_edit.is_none());
}

#[test]
fn settings_at_double_scale_on_an_800_by_600_display_keep_search_and_the_switch_reachable() {
    let mut s = Scenario::new(400., 300., 1.);
    s.app.w.prefs["locale"] = json!("en");
    s.app.panel.open = true;
    for _ in 0..10 {
        s.frame(vec![]);
    }
    let first = s.app.panel.rows[0];
    assert!(first.left() >= 0. && first.width() <= 60., "{first:?}");
    s.frame(vec![Event::Text("terminal".into())]);
    for _ in 0..4 {
        s.frame(vec![]);
    }
    assert!(s.app.panel.rows.is_empty());
    s.frame(vec![Event::Key {
        key: Key::Enter,
        physical_key: Some(Key::Enter),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    for _ in 0..7 {
        s.frame(vec![]);
    }
    let heading = s
        .painted
        .iter()
        .rev()
        .find(|(t, _)| t == "Appearance")
        .unwrap()
        .1;
    assert!(
        heading.left() > first.right() && heading.right() < s.size.x,
        "{heading:?}"
    );
    let expert = &s.app.w.prefs["expertSettingsEnabled"];
    assert_eq!(expert, true);
    s.click(pos2(first.center().x, s.size.y - 47.));
    assert_eq!(s.app.w.prefs["expertSettingsEnabled"], false);
}

#[cfg(feature = "visual-tests")]
#[test]
fn switching_expanded_settings_reveals_the_heading_and_the_action() {
    for (width, height) in [(1440., 968.), (940., 628.), (800., 600.)] {
        let mut s = Scenario::new(width, height, 1.);
        s.app.w.prefs["locale"] = json!("ru");
        for (name, title) in [
            ("home-agents", "Агенты и лимиты в HOME"),
            ("quick", "Быстрый запуск"),
            ("account", "Профили запуска и пути к CLI"),
        ] {
            s.app.panel.test_deep(name);
            for step in 0..14 {
                if step == 5 {
                    s.app.panel.test_scroll(name);
                }
                s.frame(vec![])
            }
            let pos = |q: &str| {
                s.painted
                    .iter()
                    .rev()
                    .find(|(v, _)| v == q)
                    .unwrap_or_else(|| panic!("{name} at {width} missing {q}"))
                    .1
            };
            let heading = pos(title);
            let tabs = pos("Запуск и защита");
            assert!(
                heading.top() > tabs.bottom() && heading.bottom() < height - 32.,
                "{name} heading {heading:?}, tab {tabs:?}, {width}"
            );
            if name == "quick" {
                let codex = pos("Codex");
                assert!(codex.top() > heading.bottom() && codex.bottom() < height - 22.);
            }
        }
    }
}

#[test]
#[cfg(feature = "visual-tests")]
fn loaded_quota_profiles_have_cjk_without_typing_and_wheel_stays_in_widget() {
    let mut s = Scenario::new(1200., 820., 1.);
    s.app.limits.sample(&mut s.app.w.prefs, "limits-accounts");
    for _ in 0..6 {
        s.frame(vec![])
    }
    assert!(s.painted.iter().any(|(t, _)| t.contains("你好")));
    s.ctx.fonts(|fonts| {
        for ch in "你好".chars() {
            assert!(
                fonts.has_glyph(&fonts::strong(12.), ch),
                "missing {ch} in a saved profile"
            )
        }
    });
    let home = s.tile("core.limits");
    let zoom = s.app.w.zoom;
    let pan = s.app.w.pan;
    s.frame(vec![
        Event::PointerMoved(home.center()),
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., -50.),
            modifiers: Modifiers::NONE,
        },
    ]);
    assert_eq!(zoom, s.app.w.zoom);
    assert_eq!(pan, s.app.w.pan);
}

#[cfg(feature = "visual-tests")]
#[test]
fn profile_keyboard_path_reveals_offscreen_fields_and_enter_saves_once() {
    for (width, height, lang) in [(800., 600., "ru"), (920., 655., "en"), (1440., 968., "ru")] {
        let mut s = Scenario::new(width, height, 1.);
        s.app.w.prefs["locale"] = json!(lang);
        s.app.panel.test_deep("account");
        for _ in 0..15 {
            s.frame(vec![])
        }
        let add = s
            .painted
            .iter()
            .rev()
            .find(|(t, _)| t.starts_with("+ ") && (t.contains("профиль") || t.contains("profile")))
            .expect("add profile")
            .1;
        s.click(add.center());
        for _ in 0..6 {
            s.frame(vec![])
        }
        s.frame(vec![Event::Text("Sample · 你好".into())]);
        let key = |s: &mut Scenario, k| {
            for pressed in [true, false] {
                s.frame(vec![Event::Key {
                    key: k,
                    pressed,
                    physical_key: Some(k),
                    modifiers: Modifiers::NONE,
                    repeat: false,
                }]);
            }
            for _ in 0..5 {
                s.frame(vec![])
            }
        };
        key(&mut s, Key::Tab);
        key(&mut s, Key::Tab);
        let path = s._dir.path().to_string_lossy().to_string();
        s.frame(vec![Event::Text(path.clone())]);
        for _ in 0..5 {
            s.frame(vec![])
        }
        let field = s
            .painted
            .iter()
            .rev()
            .find(|(v, _)| v == &path)
            .unwrap_or_else(|| panic!("{width} missing focused home field"))
            .1;
        assert!(
            field.bottom() < height - 20. && field.top() > 130.,
            "{width}, {field:?}"
        );
        key(&mut s, Key::Enter);
        let profiles = accounts::read_profiles(&s.app.w.prefs);
        assert_eq!(profiles.len(), 1, "{width}");
        assert_eq!(profiles[0].name, "Sample · 你好");
        assert!(profiles[0].binary_path.is_empty());
        assert_eq!(profiles[0].home_path, path);
    }
}

#[test]
fn codex_risk_stays_next_to_the_arrow_for_saved_consent() {
    for (w, h, scale, l, isolated) in [
        (620., 540., 0.85, 0, false),
        (800., 600., 1.25, 1, true),
        (1440., 900., 1.1, 0, true),
        (1024., 740., 1., 1, false),
    ] {
        let mut s = Scenario::new(w, h, scale);
        s.app.w.prefs["locale"] = json!(["ru", "en"][l]);
        s.app.w.prefs["agentIsolation"] = json!(if isolated { "on" } else { "off" });
        s.app.w.prefs["acknowledgedDangerousProfiles"] = json!(["codex"]);
        s.app.w.prefs["agentControlEnabled"] = json!(true);
        let at = select_local_bypass(&mut s, 1, true);
        let isolated = isolated && crate::isolation::available();
        let prefix = if isolated {
            ["Изоляция ОС остаётся", "OS isolation stays on"]
        } else {
            ["Изоляция ОС выключена", "OS isolation is off"]
        };
        let details = s
            .painted
            .iter()
            .find(|(name, _)| name.starts_with(prefix[l]))
            .unwrap_or_else(|| panic!("missing OS isolation state for {w} x {h}"))
            .1;
        assert!(
            details.top() > at.y && (details.bottom() * scale) <= h,
            "{w}x{h} {scale}: {at:?} {details:?}"
        );
        assert!(s.app.w.cards.is_empty());
        assert!(
            !s.painted
                .iter()
                .any(|(t, _)| t == settings::text("dangerousFirstUse", l))
        );
    }
}

#[test]
fn launch_busy_animates_blocks_resubmit_and_returns_to_the_same_form_on_error() {
    let mut s = Scenario::new(1280., 880., 1.);
    s.app.choose(1);
    for _ in 0..10 {
        s.frame(vec![])
    }
    let at = s.app.launch_form.go.unwrap().center();
    let mut card = s
        .app
        .w
        .prepare_target(NOTE, &s.ctx, None, Default::default())
        .unwrap();
    card.kind = 1;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    card.preparing = Some(Box::new(Starting::Local(rx, 0)));
    s.app.launch_form.starting = Some(Box::new(card));
    let sample = |s: &mut Scenario| {
        let output = s.render(vec![]);
        output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Path(path)
                    if path.points.len() == 13 && path.points[0].distance(at) < 17. =>
                {
                    Some(path.points[0])
                }
                _ => None,
            })
            .expect("rotating launch indicator")
    };
    let a = sample(&mut s);
    let b = sample(&mut s);
    assert!(
        (a.distance(b) - 8.04).abs() < 0.75,
        "expected one eighth of a turn in 100 ms, {a:?} {b:?}"
    );
    s.ctx.style_mut(|style| style.animation_time = 0.);
    assert_eq!(sample(&mut s), sample(&mut s));
    s.click(at);
    assert!(s.app.launch_form.starting.is_some());
    assert!(s.app.w.cards.is_empty());
    tx.send(Err(std::io::Error::other("test launch error")))
        .ok()
        .unwrap();
    s.frame(vec![]);
    assert_eq!(s.app.launch, Some(1));
    assert!(s.app.launch_form.starting.is_none());
    assert_eq!(s.app.launch_form.error, "test launch error");
    assert!(s.app.w.cards.is_empty());
    for _ in 0..3 {
        s.frame(vec![])
    }
    let retry = s.app.launch_form.go.unwrap().center();
    s.frame(vec![Event::PointerMoved(retry)]);
    assert_eq!(s.cursor, CursorIcon::PointingHand);
    s.app.options.account = "missing-account".into();
    s.click(retry);
    assert!(s.app.launch_form.error.contains("account"));
    assert!(s.app.w.cards.is_empty());
}

#[test]
fn launch_small_window_keeps_warning_and_confirmation_visible_during_role_changes() {
    for (scale, l) in [(0.85, 0), (1., 1), (1.1, 0), (1.25, 1)] {
        let mut s = Scenario::new(620., 420., scale);
        s.app.w.prefs["locale"] = json!(["ru", "en"][l]);
        s.app.w.prefs["agentControlEnabled"] = json!(true);
        let point = select_local_bypass(&mut s, 1, true);
        let visible = |s: &mut Scenario, key: &str| {
            let output = s.render(vec![]);
            let r = output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    Shape::Text(t) if t.galley.text() == key => {
                        let r = t.galley.rect.translate(t.pos.to_vec2());
                        Some((r, item.clip_rect))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {key} {scale}"));
            assert!(
                r.1.expand(1.).contains_rect(r.0),
                "clipped {key} {scale} {r:?}"
            );
        };
        visible(&mut s, crate::launch_dialog::CODEX_RISK[l]);
        visible(&mut s, settings::text("confirmLaunch", l));
        assert!(s.ctx.screen_rect().contains(point));
        s.click(point);
        visible(&mut s, settings::text("dangerousFirstUse", l));
        assert!(s.app.launch_form.go.unwrap().contains(point));
        assert!(s.app.w.cards.is_empty());
        for role in [0, 1, 0] {
            let pos = s.app.launch_form.roles[role].unwrap().center();
            assert!(
                s.ctx.screen_rect().contains(pos),
                "offscreen role {scale} {pos:?}"
            );
            s.click(pos);
            assert_eq!(
                s.app.options.orchestrator,
                role == 1,
                "role {role} at {scale}"
            );
            assert!(s.app.w.cards.is_empty());
            assert!(!crate::launch_dialog::acknowledged(&s.app.w.prefs, "codex"));
            visible(&mut s, crate::launch_dialog::CODEX_RISK[l]);
            visible(&mut s, settings::text("confirmLaunch", l));
        }
        s.app.launch_form.error = "Test launch failed".into();
        for _ in 0..5 {
            s.frame(vec![])
        }
        visible(&mut s, "Test launch failed");
        visible(&mut s, crate::launch_dialog::CODEX_RISK[l]);
    }
}

#[test]
fn audit_manual_resume_after_relaunch() {
    let mut s = Scenario::new(1100., 760., 1.);
    let cli = crate::test_provider::fixture(s._dir.path());
    let thread = "aaaaaaaa-aaaa-4444-8000-111111111111";
    let prefs = &mut s.app.w.prefs;
    prefs["sessionRestoreMode"] = json!("continue");
    prefs["agentControlEnabled"] = false.into();
    prefs["agentLifecycleHooksEnabled"] = false.into();
    prefs["baseProtectionEnabled"] = false.into();
    prefs["browserAgentAccess"] = false.into();
    prefs["agentAccountProfiles"] = json!([{"provider":"codex","id":"qa","name":"Test",
        "homePath":s._dir.path(),"binaryPath":cli}]);
    let id = s.app.w.add(NOTE, &s.ctx).unwrap();
    let card = &mut s.app.w.cards[0];
    card.kind = 1;
    card.wh = [700., 430.];
    card.thread = Some(thread.into());
    card.options.account = "qa".into();
    card.options.profile = "yolo".into();
    assert!(s.app.save_now());
    s.app.w = Workspace::load(&s.app.path).unwrap();
    assert!(s.app.w.plan().is_empty());
    for cancel in [true, false] {
        s.app.restart_card(id, true, &s.ctx);
        for _ in 0..6 {
            s.frame(vec![]);
        }
        assert_eq!(s.app.launch, Some(1));
        assert_eq!(s.app.options.profile, "normal");
        assert_eq!(s.app.options.account, "qa");
        assert_eq!(s.app.options.orchestrator, !cancel);
        if cancel {
            s.frame(vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                modifiers: Modifiers::NONE,
                repeat: false,
            }]);
            assert!(s.app.launch.is_none());
            let card = &mut s.app.w.cards[0];
            assert_eq!(card.options.profile, "yolo");
            assert!(card.session.is_none());
            assert_eq!(card.thread.as_deref(), Some(thread));
            card.restart.controller = true;
            card.restart.running = true;
            s.app.reopen = s.app.w.plan();
            s.app.restore_next(&s.ctx);
            assert!(s.app.launch.is_none() && s.app.w.cards[0].session.is_none());
            assert_eq!(s.app.w.cards[0].options.profile, "normal");
        } else {
            s.click(s.app.launch_form.roles[0].unwrap().center());
            for _ in 0..5 {
                s.frame(vec![]);
            }
            s.click(s.app.launch_form.go.unwrap().center());
            s.finish_launch();
        }
    }
    assert!(s.app.launch.is_none());
    assert_eq!(s.app.w.cards.len(), 1);
    let card = &s.app.w.cards[0];
    assert_eq!(card.id, id);
    crate::session::tests::assert_resume(card, &format!("resume {thread}"));
    assert_eq!(card.options.account, "qa");
    assert_eq!(card.dir, s._dir.path());
    assert_eq!(card.options.profile, "normal");
    assert!(!card.options.confirmed && !card.restart.controller);
    assert_eq!(card.thread.as_deref(), Some(thread));
}

#[test]
fn restarting_a_removed_or_changed_card_never_creates_a_new_conversation() {
    let mut s = Scenario::new(880., 660., 1.);
    s.app.w.prefs["locale"] = json!("en");
    let id = s.app.w.add(NOTE, &s.ctx).unwrap();
    let card = &mut s.app.w.cards[0];
    card.kind = 1;
    card.options.profile = "yolo".into();
    card.options.account = "missing".into();
    card.thread = Some("aaaaaaaa-aaaa-4444-8000-111111111111".into());
    s.app.restart_card(id, true, &s.ctx);
    for _ in 0..6 {
        s.frame(vec![]);
    }
    s.app.w.cards[0].thread = Some("bbbbbbbb-bbbb-4444-8000-111111111111".into());
    for n in [1, 0] {
        s.app.w.cards.truncate(n);
        s.app.launch_form.error.clear();
        s.click(s.app.launch_form.go.unwrap().center());
        assert_eq!(s.app.launch_form.error, "Card changed. Open it again.");
        assert_eq!(s.app.w.cards.len(), n);
        assert!(
            s.app
                .w
                .cards
                .iter()
                .all(|c| c.session.is_none() && c.options.profile == "yolo")
        );
    }
}

#[test]
fn narrow_terminal_wraps_restart_errors_inside_the_card() {
    let mut s = Scenario::new(960., 680., 1.);
    s.app.w.prefs["locale"] = json!("ru");
    s.app.w.prefs["terminalBorderSkin"] = json!("classic");
    s.app.w.add(NOTE, &s.ctx).unwrap();
    let error = "В этой папке несколько сессий. Выберите диалог в истории.";
    let card = &mut s.app.w.cards[0];
    card.kind = 1;
    card.options.profile = "yolo".into();
    card.options.account = "missing".into();
    card.xy = [100., 100.];
    card.wh = [280., 220.];
    card.error = error.into();
    for zoom in [1., 0.75, 0.5] {
        s.app.w.zoom = zoom;
        s.app.w.pan = [100., 100.];
        s.frame(vec![]);
        let bounds = Rect::from_min_size(
            s.app.origin + vec2(100., 100.) * zoom,
            vec2(280., 220.) * zoom,
        );
        let label = s.painted.iter().find(|(t, _)| t == error).unwrap().1;
        assert!(bounds.contains_rect(label), "{zoom} {bounds:?} {label:?}");
        assert!(label.height() > 20., "{zoom} {label:?}");
        for (name, rect) in &s.painted {
            if matches!(name.as_str(), "Перезапустить" | "Продолжить") {
                assert!(bounds.contains_rect(*rect) && rect.bottom() < label.top());
            }
        }
        if zoom == 0.5 {
            s.click(pos2(bounds.center().x + 20., label.top() - 17.));
            assert_eq!(s.app.launch, Some(1));
            for _ in 0..5 {
                s.frame(vec![]);
            }
            assert!(s.painted.iter().any(|(t, _)| t == "Продолжить диалог"));
        }
    }
}

#[test]
fn queued_agent_shows_progress_until_restore_fails() {
    let mut s = Scenario::new(1100., 760., 1.);
    s.app.w.prefs["locale"] = json!("en");
    s.app.w.prefs["sessionRestoreMode"] = json!("continue");
    for _ in 0..2 {
        let id = s.app.w.add(NOTE, &s.ctx).unwrap();
        let card = s.app.w.cards.last_mut().unwrap();
        card.kind = 1;
        card.options.account = "missing".into();
        card.restart.running = true;
        s.app.full = Some(id);
    }
    s.app.reopen = s.app.w.plan();
    s.frame(vec![]);
    let has = |s: &Scenario, label: &str| s.painted.iter().any(|(t, _)| t == label);
    assert!(has(&s, "Preparing launch…"));
    assert!(!has(&s, "Restart") && !has(&s, "Continue"));
    s.frame(vec![]);
    assert!(has(&s, "Restart") && has(&s, "Continue"));
    assert!(!s.app.w.cards[1].error.is_empty());
}

#[test]
fn audit_directional_focus_never_targets_a_hidden_fullscreen_neighbor() {
    let mut s = Scenario::new(1220., 820., 1.);
    let left = s.app.w.add(NOTE, &s.ctx).unwrap();
    let right = s.app.w.add(NOTE, &s.ctx).unwrap();
    for (i, card) in s.app.w.cards.iter_mut().enumerate() {
        card.kind = 0;
        card.xy = [1000. * i as f32, 0.];
        card.wh = [800., 500.];
    }
    s.app.focus = Some(left);
    s.app.full = Some(left);
    s.frame(vec![Event::Key {
        key: Key::ArrowRight,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::ALT,
    }]);
    assert_eq!(s.app.focus, Some(right));
    assert!(s.app.full.is_none() || s.app.full == s.app.focus);
}

#[test]
fn audit_launcher_keeps_the_33rd_favorite_project_reachable() {
    let mut s = Scenario::new(1440., 1080., 1.);
    s.app.w.prefs["projectHistory"] = (1..=33)
        .map(|i| {
            let path = s._dir.path().join(format!("P{i:02}"));
            json!({"path": path, "favorite": true, "lastLaunchedAt": 34-i})
        })
        .collect();
    s.app.choose(1);
    for _ in 0..8 {
        s.frame(vec![]);
    }
    assert!(s.painted.iter().any(|(name, _)| name == "P32"));
    assert!(s.painted.iter().any(|(name, _)| name == "P33"));
}

#[test]
fn audit_edge_pan_over_empty_space_without_dragging() {
    let mut s = Scenario::new(1440., 720., 1.);
    s.app.w.prefs["edgePan"] = json!(true);
    let before = s.app.w.pan;
    s.frame(vec![Event::PointerMoved(pos2(1432., 360.))]);
    assert!(s.ctx.read_response(Id::new("pan")).unwrap().hovered());
    for _ in 0..25 {
        s.frame(vec![]);
    }
    assert!(s.app.w.pan[0] < before[0]);
}

#[test]
fn audit_new_palette_note_is_editable_from_fullscreen() {
    new_palette_note_is_editable_from_fullscreen(true);
}
#[test]
fn audit_new_palette_note_is_editable_from_fullscreen_control() {
    new_palette_note_is_editable_from_fullscreen(false);
}
#[cfg(test)]
fn new_palette_note_is_editable_from_fullscreen(fullscreen: bool) {
    let mut s = Scenario::new(1440., 900., 1.);
    s.app.w.prefs["locale"] = json!("en");
    let id = s.app.w.add(NOTE, &s.ctx).unwrap();
    s.app.w.cards[0].kind = 0;
    s.app.w.cards[0].name = "Terminal".into();
    if fullscreen {
        s.app.full = Some(id);
    }
    s.app.focus = Some(id);
    s.app.menus = launcher::Menus::search();
    for _ in 0..5 {
        s.frame(vec![]);
    }
    s.frame(vec![Event::Text("note".into())]);
    s.frame(vec![Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    for _ in 0..8 {
        s.frame(vec![]);
    }
    assert_eq!(s.app.w.cards.len(), 2);
    assert_eq!(s.app.w.cards[1].kind, NOTE);
    s.frame(vec![Event::Text("Ready".into())]);
    assert_eq!(s.app.w.cards[1].note, "Ready");
}

#[test]
fn audit_radial_choice_uses_release_before_next_pointer_move() {
    let mut s = Scenario::new(1420., 920., 1.);
    s.app.w.prefs["radialLauncherEnabled"] = json!(true);
    s.app.w.prefs["radialLauncherItems"] = json!(["note", "settings", "browser"]);
    let start = pos2(1205., 457.);
    let end = start - vec2(0., 96.);
    let mouse = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    s.frame(vec![Event::PointerMoved(start)]);
    s.frame(vec![mouse(start, true)]);
    assert_eq!(s.app.menus.anchor, Some(start));
    s.frame(vec![
        Event::PointerMoved(end),
        mouse(end, false),
        Event::PointerMoved(start),
    ]);
    assert_eq!(s.app.w.cards.first().map(|c| c.kind), Some(NOTE));
}

#[test]
fn audit_canvas_pan_includes_movement_in_the_press_frame() {
    let mut s = Scenario::new(1440., 900., 1.);
    let start = pos2(180., 450.);
    let end = start + vec2(35., 20.);
    let before = Vec2::from(s.app.w.pan);
    s.frame(vec![Event::PointerMoved(start)]);
    assert!(s.ctx.read_response(Id::new("pan")).unwrap().hovered());
    s.frame(vec![
        Event::PointerButton {
            pos: start,
            button: PointerButton::Middle,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
        Event::PointerMoved(end),
    ]);
    assert_eq!(Vec2::from(s.app.w.pan) - before, end - start);
}

#[test]
fn narrow_settings_keeps_the_expert_label_on_two_lines() {
    for locale in ["ru", "en"] {
        for scale in [1., 1.25] {
            let mut s = Scenario::new(620., 420., scale);
            s.app.w.prefs["locale"] = json!(locale);
            s.app.panel.open = true;
            for _ in 0..8 {
                s.frame(vec![]);
            }
            let title = settings::text("expertSettings", usize::from(locale == "en"));
            let line = s
                .painted
                .iter()
                .find(|(label, _)| label == title)
                .unwrap()
                .1;
            assert!(line.height() <= 32., "{locale} {scale} {line:?}");
            let first = s.app.panel.rows[0];
            s.click(pos2(first.right() - 26., line.center().y));
            assert_eq!(s.app.w.prefs["expertSettingsEnabled"], false);
        }
    }
}

#[test]
fn both_canvas_menus_show_the_configured_settings_key() {
    for palette in [true, false] {
        let mut s = Scenario::new(1440., 980., 1.);
        s.app.w.prefs["shortcuts"]["openSettings"] = json!("F9");
        if palette {
            s.app.menus = launcher::Menus::search();
        } else {
            s.app.menu = Some(pos2(240., 160.));
        }
        for _ in 0..7 {
            s.frame(vec![]);
        }
        assert!(
            s.painted.iter().any(|(text, _)| text == "F9"),
            "palette={palette}"
        );
        s.app.w.prefs["shortcuts"]["openSettings"] = json!("");
        s.frame(vec![]);
        assert!(
            !s.painted
                .iter()
                .any(|(text, _)| matches!(text.as_str(), "F9" | "⌘," | "Ctrl+,"))
        );
    }
}

#[cfg(feature = "visual-tests")]
#[test]
fn plugin_actions_do_not_split_words_on_narrow_panels() {
    for (locale, labels) in [
        (
            "ru",
            [
                "Проверить",
                "Искать",
                "Проверить обновления",
                "Открыть витрину",
            ],
        ),
        (
            "en",
            ["Inspect", "Search", "Check for updates", "Open showcase"],
        ),
    ] {
        for (width, scale) in [(1440., 1.), (620., 1.25)] {
            let mut s = Scenario::new(width, 1050., scale);
            s.app.w.prefs["locale"] = json!(locale);
            s.app.panel.test_section(7);
            for _ in 0..7 {
                s.frame(vec![]);
            }
            for label in labels {
                let bounds = s
                    .painted
                    .iter()
                    .find(|(t, _)| t == label)
                    .unwrap_or_else(|| panic!("{label} missing at {width} {scale}"))
                    .1;
                assert!(
                    bounds.height() < 22. && bounds.right() * scale < width,
                    "{width} {scale} {label} {bounds:?}"
                );
            }
        }
    }
}

#[test]
fn rename_edit_replaces_the_terminal_heading() {
    let mut s = Scenario::new(1280., 820., 1.);
    let id = s.app.w.add(NOTE, &s.ctx).unwrap();
    let card = &mut s.app.w.cards[0];
    card.kind = 0;
    card.name = "Previous title".into();
    card.title_customized = true;
    card.wh = [700., 420.];
    s.app.jump = Some(id);
    for _ in 0..5 {
        s.frame(vec![]);
    }
    let visible = |s: &Scenario| s.painted.iter().any(|(t, _)| t == "Previous title");
    assert!(visible(&s));
    s.app.card_menu = Some(card_menu::CardMenu::rename(&s.app.w.cards[0]));
    for _ in 0..3 {
        s.frame(vec![]);
    }
    s.frame(vec![Event::Text("New title".into())]);
    s.frame(vec![]);
    assert!(!visible(&s));
    assert!(s.painted.iter().any(|(t, _)| t == "New title"));
    s.frame(vec![Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    s.frame(vec![]);
    assert!(visible(&s));
}

#[test]
fn missing_agents_keep_install_actions_on_one_line() {
    let mut s = Scenario::new(1440., 960., 1.);
    s.app.w.prefs["locale"] = json!("ru");
    let scan = vec!["—".into(); APPS.len()];
    let out = s.ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, s.size)),
            ..Default::default()
        },
        |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                ui.spacing_mut().button_padding = vec2(11., 6.);
                agents::home_choices(ui, &mut s.app.w.prefs, 0, &scan, &[]);
            });
        },
    );
    let actions = labels(&out)
        .into_iter()
        .filter(|(text, _)| text == settings::text("install", 0))
        .collect::<Vec<_>>();
    assert!(!actions.is_empty() && actions.iter().all(|(_, r)| r.height() < 22.));
}

#[test]
fn onboarding_uses_the_active_home_binding() {
    for (locale, fallback) in [("ru", "домик"), ("en", "house")] {
        let mut s = Scenario::new(620., 800., 1.25);
        s.app.w.prefs["locale"] = json!(locale);
        s.app.panel.wizard = Some(3);
        for (key, expected) in [("Home", "Home"), ("Ctrl+F9", "Ctrl+F9"), ("", fallback)] {
            s.app.w.prefs["shortcuts"]["home"] = json!(key);
            for _ in 0..6 {
                s.frame(vec![]);
            }
            assert!(
                s.painted
                    .iter()
                    .any(|(text, r)| text.contains(expected) && r.right() <= s.size.x / 1.25),
                "{locale} {key}"
            );
            assert!(
                s.painted
                    .iter()
                    .all(|(text, _)| !text.contains(" H,") && !text.contains(" H anytime"))
            );
        }
    }
}

#[test]
fn shortcut_hints_label_unassigned_actions() {
    for (i, locale) in ["ru", "en"].iter().enumerate() {
        let mut s = Scenario::new(860., 590., 1.);
        s.app.w.prefs["locale"] = json!(locale);
        s.app.w.prefs["shortcuts"]["closeWindow"] = json!("");
        s.app.hints = true;
        s.frame(vec![]);
        assert!(
            s.painted
                .iter()
                .any(|(label, r)| label == settings::text("disabled", i) && r.height() >= 10.)
        );
    }
}
