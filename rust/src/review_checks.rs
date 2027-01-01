//! Visual and input checks in a temporary workspace. All records are synthetic.
use crate::*;
use eframe::App;
use std::path::Path;
const SETTINGS: usize = 26;
const CASES: &[&str] = &[
    "account",
    "account-new",
    "home-agents",
    "quick",
    "modes",
    "secrets",
    "api-profiles",
    "api-edit",
    "frames-basic",
    "frames-basic-live",
    "frames",
    "frames-live",
    "frame-form",
    "terminal",
    "terminal-adjust",
    "terminal-presets",
    "canvas-controls",
    "canvas-packs",
    "interface",
    "homelayout",
    "home-widgets",
    "canvaslink",
    "even",
    "companion",
    "plugins",
    "about",
    "home-editor",
    "podman",
    "duo-beta",
    "duo-main",
    "pair-usb",
    "pair-vpn",
    "palette",
    "palette-one",
    "confirm",
    "usage",
    "note-cjk",
    "note-far",
    "files-far",
    "terminal-cjk",
    "window-options",
    "window-rename",
    "search",
    "limits-one",
    "limits-multiple",
    "limits-accounts",
    "limits-empty",
    "terminal-link",
    "handoff",
];
#[derive(Default)]
pub struct Review {
    view: usize,
    frame: u32,
    opened: Option<Instant>,
    waiting: bool,
}

impl Review {
    fn prepare(&mut self, app: &mut Canvas, ctx: &Context, name: &str) {
        self.opened = Some(Instant::now());
        app.w.prefs["locale"] = json!(
            if std::env::var("CANVASTTY_QA_LOCALE").as_deref() == Ok("en") {
                "en"
            } else {
                "ru"
            }
        );
        if self.view < SETTINGS {
            if name == "api-edit" {
                api_profiles::Editor::sample(&mut app.w.prefs);
            }
            if name == "canvas-packs" {
                app.w.prefs["canvasBackground"] =
                    json!("pixel:92020000-0000-4000-8000-000000000005");
            }
            if name.starts_with("terminal-") {
                app.w.prefs["terminalBackground"] = json!("night-coast");
                app.w.prefs["terminalBackgroundPauseOnOutput"] = json!(true);
            }
            app.w.prefs["expertSettingsEnabled"] = json!(!name.starts_with("frames-basic"));
            app.panel.test_deep(name);
            return;
        }
        app.panel.open = false;
        app.home_draft = None;
        app.card_menu = None;
        app.panel.containers = false;
        app.duo.open = false;
        app.companion.open = false;
        app.menus = Default::default();
        app.usage = false;
        app.close = None;
        app.link = None;
        app.link_shade = Default::default();
        app.focus = None;
        match name {
            "terminal-link" => {
                app.w.prefs["terminalLinkOpenMode"] = json!("ask");
                app.link = Some(session::links::Target::Url(format!(
                    "https://example.invalid/docs/{}#section",
                    "terminal-links/".repeat(6)
                )));
            }
            "handoff" => app.setup_handoff_check(ctx),
            "limits-one" | "limits-multiple" | "limits-accounts" | "limits-empty" => {
                app.w.cards.clear();
                app.home_active = false;
                app.panel.open = false;
                app.w.prefs["canvasBackground"] = json!("none");
                app.w.zoom = 1.;
                app.w.pan = [0., 0.];
                app.jump = Some(HOME);
                app.limits.sample(&mut app.w.prefs, name);
            }
            "home-editor" => app.start_home_editor(),
            "window-options" | "window-rename" => {
                let c = &app.w.cards[0];
                app.focus = Some(c.id);
                if name == "window-rename" {
                    app.card_menu = Some(card_menu::CardMenu::rename(c))
                } else {
                    card_menu::CardMenu::toggle(&mut app.card_menu, c.id)
                }
            }
            "pair-usb" => app.companion.open_route(companion::Route::Usb),
            "pair-vpn" => app.companion.open_route(companion::Route::Tailscale),
            "note-far" => {
                app.w.zoom = 0.2;
                app.w.pan = [207., 163.];
            }
            "files-far" => {
                let id = app.w.add(FILES, ctx).unwrap();
                let c = app.w.cards.last_mut().unwrap();
                c.wh = [780., 520.];
                c.xy = [850., 0.];
                c.dir = "Long project folder with a very long name 你好 · пример".into();
                app.focus = Some(id);
                app.jump = None;
            }
            "podman" => {
                app.choose(40);
                app.target.test_podman();
            }
            "duo-beta" | "duo-main" => {
                app.duo.open = true;
                app.w.prefs["duoBetaNoticeDismissed"] = json!(name == "duo-main")
            }
            "palette" => {
                crate::summary_checks::install(app, ctx);
                app.menus = launcher::Menus::search();
            }
            "palette-one" => {
                app.w.cards.truncate(1);
                app.w.cards[0].kind = 0;
                app.w.cards[0].name = "Motion fixture".into();
                app.w.prefs["canvasLauncherItems"] = json!(["terminal"]);
                app.menus = launcher::Menus::search();
            }
            "confirm" => {
                let card = &mut app.w.cards[0];
                card.options.environment =
                    Some(json!({"pluginId":"org.example.environment","label":"QA","ref":{}}));
                let id = card.id;
                app.request_card_close(ctx, id);
            }
            "usage" => {
                app.w.cards[0].options.environment = None;
                app.usage = true;
                app.usage_data = Some(Box::new(crate::usage::Panel::fixture(0)));
            }
            "note-cjk" => {
                app.w.cards.clear();
                app.home_active = false;
                let id = app.w.add(NOTE, ctx).unwrap();
                let c = &mut app.w.cards[0];
                c.wh = [540., 300.];
                c.name = "Заметка".into();
                c.xy = [0., 0.];
                c.note = "你好 · Первая строка\nLatin / Русский / 中文\n12345".into();
                app.focus = Some(id);
                app.jump = None;
                app.w.zoom = 1.;
                app.w.pan = [18., 14.];
            }
            "terminal-cjk" => {
                app.w.cards.clear();
                let id = app.w.add(NOTE, ctx).unwrap();
                let c = &mut app.w.cards[0];
                c.wh = [700., 430.];
                c.name = "Terminal".into();
                c.kind = 0;
                c.xy = [0., 0.];
                use session::tty;
                #[cfg(unix)]
                let shell = tty::Shell::new(
                    "/bin/sh".into(),
                    vec![
                        "-c".into(),
                        "printf '你好    中文    12345\\nCT-ONCE\\n'; exec /bin/sh".into(),
                    ],
                );
                #[cfg(windows)]
                let shell = tty::Shell::new(
                    "cmd.exe".into(),
                    vec![
                        "/D".into(),
                        "/Q".into(),
                        "/K".into(),
                        "chcp 65001 >nul & echo 你好    中文    12345 & echo CT-ONCE".into(),
                    ],
                );
                let size = screen::size(
                    workspace::body(c.rect(), workspace::HEADER, 1., &app.w.prefs),
                    app.w.font,
                );
                c.session = Some(
                    session::Session::start(
                        ctx,
                        tty::Options {
                            shell: Some(shell),
                            working_directory: Some(c.dir.clone()),
                            ..Default::default()
                        },
                        size,
                        200,
                    )
                    .unwrap(),
                );
                app.focus = Some(id);
                app.jump = None;
                app.w.zoom = 1.;
                app.w.pan = [28., 34.];
            }
            "search" => {
                app.focus = Some(app.w.cards[0].id);
                app.find = app.focus;
                app.search.test_query("CT-ONCE");
            }
            _ => unreachable!(),
        }
    }
    pub fn frame(
        &mut self,
        app: &mut Canvas,
        ctx: &Context,
        frame: &mut eframe::Frame,
        dir: &Path,
    ) {
        if self.view == 0 && self.frame == 0 && std::env::var_os("CANVASTTY_QA_LIMITS").is_some() {
            self.view = CASES.iter().position(|v| *v == "limits-one").unwrap();
        }
        if self.view == 0 && self.frame == 0 && std::env::var_os("CANVASTTY_QA_HANDOFF").is_some() {
            self.view = CASES.iter().position(|v| *v == "handoff").unwrap();
        }
        if self.view == 0
            && self.frame == 0
            && std::env::var_os("CANVASTTY_QA_THEME_FORM").is_some()
        {
            self.view = CASES.iter().position(|v| *v == "frames").unwrap();
        }
        if self.frame == 0
            && let Ok(filter) = std::env::var("CANVASTTY_QA_SETTINGS")
        {
            let wanted = |name: &str| filter.split(',').any(|v| v == name);
            assert!(
                filter.split(',').all(|v| CASES[..SETTINGS].contains(&v)),
                "Unknown settings screen in {filter}"
            );
            while self.view < SETTINGS && !wanted(CASES[self.view]) {
                self.view += 1;
            }
            if self.view == SETTINGS {
                self.view = CASES.len()
            }
        }
        let Some(&name) = CASES
            .get(self.view)
            .filter(|&&s| s != "terminal" || std::env::var_os("CANVASTTY_QA_THEME_FORM").is_none())
        else {
            app.approved = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        };
        if self.frame == 0 {
            self.prepare(app, ctx, name);
        }
        if self.view < SETTINGS && self.frame == 5 {
            app.panel.test_scroll(name);
        }
        if name == "handoff"
            && !app.material_prompting()
            && app
                .w
                .cards
                .iter()
                .any(|c| c.kind == 1 && control::state(c) == "idle")
        {
            app.send_all_remarks();
        }
        app.update(ctx, frame);
        self.frame += 1;
        let elapsed = self.opened.unwrap().elapsed();
        assert!(elapsed.as_secs() < 150, "Timed out at {name}");
        if self.waiting
            && let Some(image) = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    Event::Screenshot {
                        image, user_data, ..
                    } if user_data
                        .data
                        .as_ref()
                        .and_then(|d| d.downcast_ref::<usize>())
                        == Some(&self.view) =>
                    {
                        Some(image.clone())
                    }
                    _ => None,
                })
            })
        {
            let pixels = image
                .pixels
                .iter()
                .flat_map(|p| p.to_array())
                .collect::<Vec<_>>();
            image::save_buffer(
                dir.join(format!("{name}.png")),
                &pixels,
                image.width() as u32,
                image.height() as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            if name == "search" {
                app.w.cards[0]
                    .session
                    .as_ref()
                    .unwrap()
                    .write("exit\r".into());
            }
            eprintln!("Reviewed {name} in {} frames", self.frame);
            self.view += 1;
            self.frame = 0;
            self.waiting = false;
        } else if !self.waiting && self.frame >= 10 && elapsed >= Duration::from_millis(570) {
            let ready = match name {
                name if name.starts_with("frames") => app.panel.borders.review_ready(),
                "canvas-packs" => app.panel.backgrounds.previews_ready(),
                "handoff" => app.handoff_check_ready(),
                "terminal-cjk" => app.w.cards[0]
                    .session
                    .as_ref()
                    .is_some_and(|s| s.visible_text(2400).contains("CT-ONCE")),
                "search" => app.search.test_result() == (1, 1),
                _ => true,
            };
            if ready {
                if name.ends_with("-cjk") {
                    ctx.fonts(|f| {
                        assert!(
                            f.has_glyphs(&FontId::monospace(14.), "你好")
                                && f.has_glyphs(&FontId::proportional(14.), "你好")
                        )
                    });
                    if name == "terminal-cjk" {
                        let s = app.w.cards[0].session.as_ref().unwrap();
                        assert!(s.visible_text(2400).contains("你好"));
                    }
                    assert!(app.full.is_none());
                }
                self.waiting = true;
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::new(self.view)));
            }
        }
        ctx.request_repaint_after(Duration::from_millis(25));
    }
}
