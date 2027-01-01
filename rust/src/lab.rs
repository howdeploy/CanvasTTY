// Native renderer smoke tests. No production workspace, accounts or live sessions.
use crate::*;
use eframe::App;

const VIEWS: [&str; 36] = [
    "home",
    "general",
    "appearance",
    "controls",
    "keyboardShortcuts",
    "agents",
    "browser",
    "devices",
    "plugins",
    "mascots",
    "about",
    "launch",
    "favorites",
    "files",
    "palette",
    "wizard1",
    "wizard2",
    "wizard3",
    "wizard4",
    "clock-config",
    "clock-dashboard",
    "clock-all",
    "usage0",
    "usage1",
    "usage2",
    "usage3",
    "usage4",
    "profiles",
    "profile",
    "limits",
    "modes",
    "profiles-inline",
    "profile-inline",
    "centauri",
    "no-matches",
    "orchestrator-off",
];
const BORDERS: [&str; 19] = [
    "classic",
    "minimal",
    "glass",
    "cyber",
    "nord",
    "gradient",
    "cybercore",
    "titanium",
    "retro",
    "sakura",
    "sakura-full",
    "sakura-return",
    "sakura-working",
    "sakura-completed",
    "matrix",
    "forest-cabin",
    "gold-black",
    "cat",
    "gothic-eclipse",
];
pub struct Lab {
    #[cfg(windows)]
    serial_capture: bool,
    review: Option<crate::review_checks::Review>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    navigation: Option<crate::navigation_checks::Check>,
    summaries: Option<crate::summary_checks::Capture>,
    themes: Option<crate::catalog::Check>,
    borders: bool,
    motion: Option<crate::motion_checks::Probe>,
    flow: Option<crate::desktop_checks::Flow>,
    inner: Canvas,
    dir: PathBuf,
    profile: tempfile::TempDir,
    #[cfg(target_os = "macos")]
    system_menu: Option<crate::mac_menu::Check>,
    view: usize,
    opened: Instant,
    frame: u32,
    waiting: bool,
    media: bool,
    image_fixture: Option<PathBuf>,
    canvas_video: Option<crate::video::checks::Check>,
    swatch: Option<TextureHandle>,
    browser: bool,
    #[cfg(all(target_os = "linux", feature = "linux-webkit"))]
    wayland: Option<crate::embedded::Probe>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    page: Option<crate::page_checks::Check>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    plugin: Option<crate::plugins::checks::Check>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    mobile: Option<crate::companion::checks::Check>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    rtc: Option<crate::tablet::Loopback>,
}
// The normal canvas intentionally displays a summary below 50% zoom. Browser
// scenarios need a live WebView even on a tiny headless display.
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
fn prepare_browser_viewport(w: &mut Workspace, view: Vec2) -> bool {
    if w.zoom >= 0.5 || view.min_elem() <= 0. {
        return false;
    }
    let Some(card) = w.cards.iter().find(|card| card.kind == BROWSER) else {
        return false;
    };
    eprintln!(
        "Browser diagnostic zoomed the compact card from {:.3} to 0.5",
        w.zoom
    );
    w.zoom = 0.5;
    w.pan = (view * 0.5 - card.rect().center().to_vec2() * w.zoom).into();
    true
}

#[test]
fn compact_browser_fit_remains_compact_on_a_small_display() {
    let card = Rect::from_min_size(Pos2::ZERO, vec2(920., 620.));
    let screen = vec2(640., 360.);
    let canvas = screen - vec2(0., 44.);
    for view in [screen, canvas] {
        let (actual, _) = placement::focus(card, view, 0.92, &settings::defaults());
        assert!(
            (0.2..0.5).contains(&actual),
            "normal compact fit was {actual}"
        );
    }
}

#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[test]
fn browser_diagnostic_zooms_only_a_compact_browser() {
    let mut w = Workspace::default();
    let view = vec2(640., 316.);
    w.zoom = 0.38;
    assert!(!prepare_browser_viewport(&mut w, view));
    w.add(BROWSER, &Context::default()).unwrap();
    assert!(prepare_browser_viewport(&mut w, view));
    assert_eq!(w.zoom, 0.5);
    let center = Vec2::from(w.pan) + w.cards[0].rect().center().to_vec2() * w.zoom;
    assert!((center - view * 0.5).length() < 0.01);
    assert!(!prepare_browser_viewport(&mut w, view));
    w.zoom = 0.92;
    assert!(!prepare_browser_viewport(&mut w, view));
    assert_eq!(w.zoom, 0.92);
}

impl Lab {
    pub fn new(
        ctx: &Context,
        dir: PathBuf,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
        if matches!(
            std::env::args().nth(1).as_deref(),
            Some(
                "--plugin-checks"
                    | "--service-checks"
                    | "--extension-checks"
                    | "--page-checks"
                    | "--download-checks"
                    | "--mobile-checks"
                    | "--browser-checks"
                    | "--navigation-checks"
                    | "--cast-checks"
                    | "--media-checks"
            )
        ) {
            return Err("This check requires the full WebKit build".into());
        }
        if !dir.is_absolute() {
            return Err("Absolute capture directory required".into());
        }
        std::fs::create_dir(&dir)?;
        let profile = tempfile::tempdir()?;
        let themes = (std::env::args().nth(1).as_deref() == Some("--theme-checks"))
            .then(|| crate::catalog::Check::new(profile.path()));
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        crate::browser::storage::FIXTURE
            .set(profile.path().join("Browser"))
            .map_err(|_| "A browser test already owns this process")?;
        let mut w = Workspace {
            directory: profile.path().display().to_string(),
            ..Default::default()
        };
        w.prefs["palette"] = json!("night");
        w.prefs["appSkin"] = json!("midnight");
        w.prefs["expertSettingsEnabled"] = json!(true);
        w.prefs["homeLauncherProviders"] = json!(["codex"]);
        w.prefs["homeLimitProviders"] = json!([]);
        w.prefs["homeClockDesign"] = json!("classic");
        w.prefs["canvasBackgroundPaused"] = json!(true);
        w.prefs["confirmCloseWindow"] = json!(true);
        let mut inner = Canvas::from_workspace(
            ctx,
            w,
            profile.path().join("workspace.json"),
            true,
            String::new(),
            false,
        );
        let media = std::env::args().nth(1).as_deref() == Some("--media-checks");
        let mut image_fixture = None;
        let mut canvas_video = None;
        if media {
            let fixture = PathBuf::from(
                std::env::var_os("CANVASTTY_MEDIA_FIXTURE").ok_or("Media fixture required")?,
            );
            if !fixture.is_absolute() || !fixture.is_file() {
                return Err("Missing fixture".into());
            }
            if std::env::var_os("CANVASTTY_QA_CANVAS_MEDIA").is_some() {
                let dir = profile.path().to_owned();
                let installed = if std::env::var_os("CANVASTTY_QA_WORKSHOP_MEDIA").is_some() {
                    let source = wallpaper::Art::import(&fixture)?;
                    let package = dir.join("video.ctwallpaper");
                    source.export(&package)?;
                    let restored = wallpaper::Art::import(&package)?;
                    inner.art[0] = Some(workshop::Artwork::new(&restored));
                    format!("{}video", workshop::PREFIX)
                } else {
                    std::thread::spawn(move || border::pack::movie_fixture(&dir, &fixture))
                        .join()
                        .map_err(|_| "Video installation worker stopped")??
                };
                inner.w.prefs["canvasBackground"] = json!(installed);
                inner.w.prefs["canvasBackgroundPaused"] = json!(false);
                inner.w.prefs["homeLayout"] = json!([]);
                inner.w.pan = [-6000., -6000.];
                inner.home_active = false;
                inner.jump = None;
                canvas_video = Some(crate::video::checks::Check::default());
            } else {
                if crate::material::mime(&fixture).starts_with("image/") {
                    image_fixture = Some(fixture.clone());
                }
                inner.add_materials(ctx, vec![fixture], None);
                inner.w.cards[0]
                    .material
                    .as_mut()
                    .expect("media card")
                    .start_test_player();
            }
        }
        let download = std::env::args().nth(1).as_deref() == Some("--download-checks");
        let page_check = download || std::env::args().nth(1).as_deref() == Some("--page-checks");
        let browser = page_check || std::env::args().nth(1).as_deref() == Some("--browser-checks");
        #[cfg(all(target_os = "linux", feature = "linux-webkit"))]
        let wayland =
            (browser && !page_check && std::env::var_os("CANVASTTY_QA_WAYLAND_INPUT").is_some())
                .then(crate::embedded::Probe::default);
        if browser {
            let server = tiny_http::Server::http("127.0.0.1:0")?;
            let origin = format!("http://{}/test", server.server_addr());
            let page = "<!doctype html><body style='background:#c41733;color:white'>Local preview fixture</body>";
            #[cfg(all(target_os = "linux", feature = "linux-webkit"))]
            let page = if wayland.is_some() {
                crate::embedded::Probe::PAGE
            } else {
                page
            };
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            let page = if download {
                r#"<!doctype html><title>Download fixture</title><a download="fixture.txt" href="/fixture.txt">Download fixture</a>"#
            } else if page_check {
                crate::page_checks::PAGE
            } else {
                page
            };
            std::thread::spawn(move || {
                while let Ok(Some(request)) = server.recv_timeout(Duration::from_secs(210)) {
                    eprintln!("Local browser fixture requested");
                    if download && request.url() == "/fixture.txt" {
                        let _ = request.respond(
                            tiny_http::Response::from_string("CanvasTTY download fixture")
                                .with_header(
                                    tiny_http::Header::from_bytes(
                                        "Content-Type",
                                        "application/octet-stream",
                                    )
                                    .unwrap(),
                                )
                                .with_header(
                                    tiny_http::Header::from_bytes(
                                        "Content-Disposition",
                                        r#"attachment; filename="fixture.txt""#,
                                    )
                                    .unwrap(),
                                ),
                        );
                        continue;
                    }
                    let _ = request.respond(
                        tiny_http::Response::from_string(page).with_header(
                            tiny_http::Header::from_bytes(
                                "Content-Type",
                                "text/html; charset=utf-8",
                            )
                            .unwrap(),
                        ),
                    );
                }
            });
            inner.jump = inner.w.add(BROWSER, ctx);
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            inner.w.cards[0]
                .browser
                .qa_download_folder(profile.path().join("Downloads"));
            inner.w.cards[0].browser.navigate(origin);
        }
        let swatch = if std::env::args().nth(1).as_deref() == Some("--filter-checks") {
            Some(ctx.load_texture(
                "control",
                ColorImage::filled([8, 8], Color32::from_rgb(192, 64, 64)),
                TextureOptions::LINEAR,
            ))
        } else {
            None
        };
        let borders = std::env::args().nth(1).as_deref() == Some("--border-checks");
        if borders {
            let id = inner.w.add(NOTE, ctx).unwrap();
            let card = &mut inner.w.cards[0];
            card.kind = 0;
            card.wh = [960., 640.];
            card.xy = [110., 90.];
            card.name = "Motion fixture".into();
            inner.home_active = false;
            inner.jump = None;
            inner.w.zoom = 0.8;
            inner.w.pan = [87., 43.];
            inner.focus = Some(id);
            inner.w.prefs["terminalSkinDetail"] = json!("detailed");
        }
        let summaries = (std::env::args().nth(1).as_deref() == Some("--summary-checks"))
            .then(crate::summary_checks::Capture::default);
        if summaries.is_some() {
            crate::summary_checks::install(&mut inner, ctx);
        }
        Ok(Self {
            #[cfg(windows)]
            serial_capture: matches!(
                std::env::args().nth(1).as_deref(),
                Some("--visual-checks" | "--review-checks")
            ),
            review: (std::env::args().nth(1).as_deref() == Some("--review-checks"))
                .then(crate::review_checks::Review::default),
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            navigation: if std::env::args().nth(1).as_deref() == Some("--navigation-checks") {
                Some(crate::navigation_checks::Check::new(&mut inner, ctx)?)
            } else {
                None
            },
            summaries,
            themes,
            borders,
            motion: (std::env::args().nth(1).as_deref() == Some("--motion-checks"))
                .then(crate::motion_checks::Probe::default),
            flow: matches!(
                std::env::args().nth(1).as_deref(),
                Some("--workflow-checks" | "--mascot-checks")
            )
            .then(Default::default),
            swatch,
            browser,
            #[cfg(all(target_os = "linux", feature = "linux-webkit"))]
            wayland,
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            page: page_check.then(Default::default),
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            mobile: if std::env::args().nth(1).as_deref() == Some("--mobile-checks") {
                Some(crate::companion::checks::Check::new(&mut inner, ctx)?)
            } else {
                None
            },
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            plugin: matches!(
                std::env::args().nth(1).as_deref(),
                Some("--plugin-checks" | "--service-checks" | "--extension-checks")
            )
            .then(Default::default),
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            rtc: None,
            media,
            image_fixture,
            canvas_video,
            inner,
            dir,
            profile,
            #[cfg(target_os = "macos")]
            system_menu: (std::env::args().nth(1).as_deref() == Some("--menu-checks"))
                .then(Default::default),
            view: 0,
            opened: Instant::now(),
            frame: 0,
            waiting: false,
        })
    }
}
impl App for Lab {
    fn raw_input_hook(&mut self, _ctx: &Context, input: &mut RawInput) {
        // Input on a shared desktop is unrelated to a deterministic renderer capture.
        input
            .events
            .retain(|e| matches!(e, Event::Screenshot { .. }));
        input.modifiers = Modifiers::NONE;
        input.dropped_files.clear();
        input.hovered_files.clear();
        if let Some(probe) = &self.motion {
            probe.input(input);
        }
        if self.canvas_video.is_some() && std::env::var_os("CANVASTTY_QA_REAL_FOCUS").is_none()
            || self.borders && std::env::var_os("CANVASTTY_QA_LIVE").is_some()
        {
            input.focused = true;
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(plugin) = &mut self.plugin {
            plugin.events.input(input)
        }
        #[cfg(target_os = "macos")]
        if let Some(test) = &mut self.system_menu {
            self.inner.native_commands(_ctx, input);
            test.input(_ctx, input);
            if self.inner.approved {
                assert!(self.inner.path.is_file());
                std::fs::write(
                    self.dir.join("saved.txt"),
                    "Exit confirmed and profile saved\n",
                )
                .unwrap();
            }
        }
        if let Some(flow) = &mut self.flow {
            flow.input(input)
        }
        #[cfg(all(target_os = "linux", feature = "linux-webkit"))]
        {
            if let Some(probe) = &mut self.wayland {
                probe.input(input);
            }
            crate::embedded::input(input, &self.inner.w.prefs);
        }
    }
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        // Prevent repaint requests from outpacing DX12 readback during long capture runs.
        #[cfg(windows)]
        if self.serial_capture {
            frame
                .wgpu_render_state()
                .expect("Windows screenshot renderer")
                .device
                .poll(wgpu::PollType::Wait)
                .expect("Waiting for the previous screenshot frame");
        }
        if let Some(probe) = &mut self.themes {
            probe.frame(&mut self.inner, ctx, frame, &self.dir);
            return;
        }
        if let Some(review) = &mut self.review {
            review.frame(&mut self.inner, ctx, frame, &self.dir);
            return;
        }
        if let Some(probe) = &mut self.summaries {
            probe.frame(&mut self.inner, ctx, frame, &self.dir);
            return;
        }
        if std::env::args().nth(1).as_deref() == Some("--author-checks") {
            self.author_frame(ctx, frame);
            return;
        }
        if self.borders {
            self.border_frame(ctx, frame);
            return;
        }
        if self.view >= VIEWS.len() {
            self.inner.approved = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if let Some(p) = &mut self.motion {
            p.before(&mut self.inner, ctx);
        }
        self.inner.update(ctx, frame);
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if (self.browser || self.navigation.is_some())
            && prepare_browser_viewport(&mut self.inner.w, self.inner.last_size)
        {
            ctx.request_repaint();
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some(test) = &mut self.system_menu {
            test.frame(&mut self.inner, ctx, &self.dir);
            return;
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(test) = &mut self.mobile {
            if test.frame(&mut self.inner, ctx, &self.dir) {
                self.view = VIEWS.len();
                self.inner.approved = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(test) = &mut self.plugin {
            if test.frame(&mut self.inner, ctx, &self.dir) {
                self.view = VIEWS.len();
                self.inner.approved = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(test) = &mut self.navigation {
            if test.frame(&mut self.inner, ctx, &self.dir) {
                self.view = VIEWS.len();
                self.inner.approved = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        if let Some(p) = &mut self.motion {
            if p.frame(&self.inner, ctx, &self.dir) {
                self.inner.approved = true;
                self.view = VIEWS.len();
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        if self.view == 13
            && self.frame == 1
            && let Some(c) = self.inner.w.cards.iter_mut().find(|c| c.kind == FILES)
        {
            let dir = self.profile.path().join("Files");
            std::fs::create_dir_all(dir.join(".wine-501")).unwrap();
            std::fs::create_dir_all(dir.join("other")).unwrap();
            std::fs::write(dir.join("other/Centauri.md"), "Synthetic fixture").unwrap();
            c.dir = dir;
            c.files = Default::default();
        }
        if let Some(flow) = &mut self.flow {
            if flow.frame(&mut self.inner, ctx, &self.dir) {
                self.inner.approved = true;
                self.view = VIEWS.len();
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        if let Some(t) = &self.swatch {
            let pen = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("color-test")));
            let target = Rect::from_center_size(ctx.screen_rect().center(), Vec2::splat(80.));
            let mut corners = CornerRadius::ZERO;
            if self.frame < 40 {
                corners.sw = 24;
                corners.se = 24;
            }
            pen.rect_filled(target, 0., Color32::GREEN);
            self.inner.filter.image(
                frame,
                &pen,
                t.id(),
                (target, corners),
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                if self.frame >= 40 {
                    [1.5, 1., 1.]
                } else {
                    [0.8, 1.2, 0.]
                },
            );
            if self.frame == 4 || self.frame == 44 {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            }
            let d = (37. * ctx.pixels_per_point()).round() as usize;
            if let Some(color) = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    Event::Screenshot { image, .. } => {
                        let (x, y) = (image.width() / 2, image.height() / 2);
                        let center = image[(x, y)];
                        let bottom = if corners.sw == 0 {
                            center
                        } else {
                            Color32::GREEN
                        };
                        for column in [x - d, x + d] {
                            assert_eq!(image[(column, y - d)], center);
                            assert_eq!(image[(column, y + d)], bottom);
                        }
                        Some(center)
                    }
                    _ => None,
                })
            }) {
                let expected = ((0.2126 * 192. + 0.7874 * 64.) * 0.8 - 127.5) * 1.2 + 127.5;
                let rgb = if self.frame < 40 {
                    [expected; 3]
                } else {
                    [255., 96., 96.]
                };
                let message = format!("Color sample {color:?} expected {rgb:.2?}");
                eprintln!("{message}");
                for (v, want) in [color.r(), color.g(), color.b()].into_iter().zip(rgb) {
                    assert!((f64::from(v) - want).abs() <= 2.0)
                }
                if self.frame < 40 {
                    self.frame = 40;
                    ctx.request_repaint();
                    return;
                }
                std::fs::write(self.dir.join("filter-check.txt"), message).unwrap();
                self.inner.approved = true;
                self.view = VIEWS.len();
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            self.frame += 1;
            assert!(self.frame != 40 && self.frame < 80, "Screenshot timed out");
            ctx.request_repaint();
            return;
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if std::env::args().nth(1).as_deref() == Some("--cast-checks") {
            let probe = self
                .rtc
                .get_or_insert_with(|| crate::tablet::Loopback::new(frame, ctx, self.dir.clone()));
            ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("fixture-color")))
                .rect_filled(
                    Rect::from_center_size(ctx.screen_rect().center(), vec2(202., 152.)),
                    0.,
                    Color32::from_rgb(226, 23, 40),
                );
            if probe.check(ctx) {
                self.inner.approved = true;
                self.view = VIEWS.len();
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            assert!(
                self.inner.started.elapsed().as_secs() < 480,
                "RTC smoke timeout"
            );
            return;
        }
        if self.browser {
            #[cfg(all(target_os = "linux", feature = "linux-webkit"))]
            if let Some(probe) = &mut self.wayland {
                assert!(
                    self.inner.started.elapsed().as_secs() < 65,
                    "Wayland input timeout"
                );
                if probe.test(ctx, &self.dir) {
                    self.inner.approved = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                return;
            }
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            {
                use std::sync::atomic::Ordering::Acquire;
                if let Some(scenario) = &mut self.page {
                    if scenario.checking_storage() {
                        assert!(
                            self.inner.started.elapsed().as_secs() < 230,
                            "Storage check timed out"
                        );
                        if scenario.check_storage(&mut self.inner.w, ctx, frame) {
                            std::fs::write(
                                self.dir.join("page-check.txt"),
                                "24 operations including files, native dialogs and a stale reference rejection. Cookies, local storage and site permissions cleared with and without a mounted tab.",
                            ).unwrap();
                            self.inner.approved = true;
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                        }
                        ctx.request_repaint_after(Duration::from_millis(45));
                        return;
                    }
                    let b = &mut self.inner.w.cards[0].browser;
                    if std::env::args().nth(1).as_deref() == Some("--download-checks") {
                        assert!(
                            self.inner.started.elapsed().as_secs() < 260,
                            "Download timed out"
                        );
                        if scenario.download(b, ctx, &self.dir) {
                            self.inner.approved = true;
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                        }
                        ctx.request_repaint_after(Duration::from_millis(60));
                        return;
                    }
                    if crate::browser::DOM_READY.load(Acquire)
                        && (b.dialog().is_some() || b.visible_web().is_some())
                        && scenario.run(b, ctx, &self.dir)
                    {
                        scenario.begin_storage(b);
                    }
                    assert!(
                        self.inner.started.elapsed().as_secs() < 1250,
                        "Page checks timed out"
                    );
                    ctx.request_repaint_after(Duration::from_millis(90));
                    return;
                }
                if crate::tab_preview::FREED.load(Acquire) {
                    let tabs = self.inner.w.cards[0].browser.saved();
                    assert!(
                        tabs.len() == 1
                            && tabs[0].starts_with("http://127.0.0.1:")
                            && tabs[0].ends_with("/test")
                    );
                    std::fs::write(
                        self.dir.join("preview-check.txt"),
                        "rendered, copied and freed",
                    )
                    .unwrap();
                    self.inner.approved = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    return;
                }
                if crate::tab_preview::LOADED.load(Acquire) {
                    self.inner.focus = Some(self.inner.w.cards[0].id);
                } else if self.frame > 6
                    && crate::browser::DOM_READY.load(Acquire)
                    && !self.inner.w.cards[0].browser.saved().is_empty()
                {
                    if self.inner.focus.is_some() {
                        eprintln!("Tab lost focus at {:?}", self.inner.started.elapsed())
                    }
                    self.inner.focus = None;
                }
            }
            if self.frame.is_multiple_of(10) {
                eprintln!(
                    "Native browser frame {} elapsed {:?} ready={}",
                    self.frame,
                    self.inner.started.elapsed(),
                    crate::browser::DOM_READY.load(std::sync::atomic::Ordering::Acquire)
                );
            }
            assert!(
                self.inner.started.elapsed().as_secs() < 360,
                "Native site preview timed out"
            );
            self.frame += 1;
            ctx.request_repaint_after(Duration::from_millis(38));
            return;
        }
        if let Some(video) = &mut self.canvas_video {
            if video.step(&mut self.inner, ctx, &self.dir) {
                self.inner.approved = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        if let Some(source) = &self.image_fixture {
            assert!(
                self.inner.started.elapsed() < Duration::from_secs(45),
                "No complete preview at step {}",
                self.view
            );
            if let Some(image) = ctx.input(|i| {
                i.events.iter().find_map(|event| match event {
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
            }) {
                self.waiting = false;
                let green = image
                    .pixels
                    .iter()
                    .filter(|c| c.g() > 210 && c.r() < 36 && c.b() < 36)
                    .count();
                if green > 500 {
                    let name = ["material.png", "files.png"][self.view];
                    let pixels: Vec<_> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                    image::save_buffer(
                        self.dir.join(name),
                        &pixels,
                        image.width() as u32,
                        image.height() as u32,
                        image::ColorType::Rgba8,
                    )
                    .unwrap();
                    eprintln!("{name} · {green} green pixels");
                    if self.view == 1 {
                        self.inner.approved = true;
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                        return;
                    }
                    self.view = 1;
                    self.frame = 0;
                    let card = &mut self.inner.w.cards[0];
                    card.material
                        .as_ref()
                        .unwrap()
                        .verify_image_copy(&self.inner.path);
                    card.material = None;
                    card.wh = [820., 540.];
                    card.files.check_image(ctx, source);
                    self.inner.jump = Some(card.id);
                }
            }
            self.frame += 1;
            if !self.waiting && self.frame.is_multiple_of(4) {
                self.waiting = true;
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::new(self.view)));
            }
            ctx.request_repaint_after(Duration::from_millis(80));
            return;
        }
        if self.media {
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            {
                let bytes =
                    crate::material_media::MEDIA_BYTES.load(std::sync::atomic::Ordering::Relaxed);
                if bytes > 256
                    && crate::material_media::MEDIA_READY.load(std::sync::atomic::Ordering::Acquire)
                    && self.frame >= 3
                {
                    eprintln!("Playback position advanced, native player consumed {bytes} bytes");
                    std::fs::write(self.dir.join("media-reads.txt"), bytes.to_string()).unwrap();
                    self.inner.approved = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    return;
                }
            }
            assert!(
                self.inner.started.elapsed().as_secs() < 300,
                "No media requests from native view"
            );
            self.frame += 1;
            ctx.request_repaint_after(Duration::from_millis(40));
            return;
        }
        if self.waiting
            && let Some(Event::Screenshot { image, .. }) = ctx.input(|i| {
                i.events
                    .iter()
                    .find(|e| matches!(e, Event::Screenshot { user_data, .. } if user_data.data.as_ref().and_then(|v|v.downcast_ref::<usize>())==Some(&self.view)))
                    .cloned()
            })
        {
            let pixels: Vec<_> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            let name = VIEWS[self.view];
            image::save_buffer(
                self.dir.join(format!("{name}.png")),
                &pixels,
                image.width() as u32,
                image.height() as u32,
                image::ColorType::Rgba8,
            )
            .expect("write screenshot");
            assert!(self.inner.path.starts_with(self.profile.path()));
            if self.view < 13 {
                assert!(self.inner.w.cards.is_empty());
            }
            assert!(self.inner.w.cards.iter().all(|c| c.session.is_none()));
            eprintln!(
                "Rendered {name} at {}x{} in {} frames",
                image.width(), image.height(), self.frame
            );
            self.view += 1;
            self.frame = 0;
            self.opened = Instant::now();
            self.waiting = false;
            match self.view {
                1..=10 => self.inner.panel.test_section(self.view - 1),
                11 => {
                    self.inner.panel.open = false;
                    self.inner.w.directory = "/home/example/Canvas".into();
                    self.inner.w.prefs["projectHistory"] = json!([{"path":"/home/example/Canvas","lastLaunchedAt":100000,"favorite":true},{"path":"/home/example/Docs","lastLaunchedAt":1000,"favorite":false}]);
                    self.inner.choose(1);
                }
                12 => self.inner.launch_form.recent = true,
                13 => {
                    self.inner.launch_form = Default::default();
                    self.inner.choose(FILES);
                }
                14 => self.inner.menus = launcher::Menus::search(),
                15..=18=>{
                    self.inner.menus=Default::default();
                    if self.view==15{
                        self.inner.w.cards.clear();
                        self.inner.jump=Some(HOME);
                        self.inner.panel.detected=vec!["—".into();APPS.len()];
                    }
                    self.inner.panel.wizard=Some((self.view-15)as u8);
                }
                19=>{
                    self.inner.panel.wizard=None;
                    self.inner.clock=true;
                }
                20=>{
                    self.inner.clock=false;
                    let p=&mut self.inner.w.prefs;
                    p["homeClockDesign"]=json!("new");
                    p["homeTime"]=json!({"centerClock":false,"clocks":[{"id":"a","timeZone":"local","label":"Местное время"},{"id":"b","timeZone":"Asia/Tokyo","label":"Tokyo"}],"rightPanel":"both","showDate":true,"showSeconds":true,"showTimers":true,"timers":[{"id":"sample","label":"Фокус","durationMs":1500000,"status":"paused","remainingMs":432000,"endsAt":null}]});
                    timers::normalize(&mut p["homeTime"]);
                }
                21=>self.inner.clock=true,
                22..=26=>{
                    self.inner.clock=false;
                    self.inner.usage=true;
                    self.inner.usage_data=Some(Box::new(crate::usage::Panel::fixture(self.view-22)));
                }
                27=>{
                    self.inner.usage=false;self.inner.usage_data=None;
                    self.inner.choose(40);
                }
                28=>self.inner.target.test_profile(),
                29..=32=>{
                    self.inner.panel.containers=false;
                    self.inner.target=Default::default();
                    self.inner.panel.test_launchers(self.view-29);
                }
                33=>{
                    self.inner.panel.open=false;
                    let path=self.profile.path().join("Files");
                    self.inner.w.directory=path.display().to_string();
                    let id=self.inner.w.add(FILES,ctx).unwrap();
                    let c=self.inner.w.cards.last_mut().unwrap();
                    c.wh=[780.,520.];c.name="Файлы".into();
                    c.files.test_query(ctx,&path,"Centauri");
                    self.inner.jump=Some(id);
                }
                34=>{
                    let c=self.inner.w.cards.last_mut().unwrap();
                    c.files.test_query(ctx,&c.dir,"Centauri-Missing");
                }
                35=>{
                    self.inner.w.cards.clear();
                    self.inner.w.directory="/home/example/Canvas".into();
                    self.inner.w.prefs["agentControlEnabled"]=json!(false);
                    self.inner.choose(1);
                    self.inner.options.orchestrator=true;
                    self.inner.options.profile="yolo".into();
                }
                _ => (),
            }
        }
        self.frame += 1;
        assert!(self.frame < 240, "timeout waiting for renderer");
        if !self.waiting
            && (!matches!(self.view, 33 | 34)
                || self
                    .inner
                    .w
                    .cards
                    .last()
                    .is_some_and(|c| c.files.test_settled(self.view == 33)))
            && self.frame
                >= if matches!(self.view, 11 | 12 | 15..=18 | 35) {
                    10
                } else {
                    6
                }
            && self.opened.elapsed() >= Duration::from_millis(430)
        {
            self.waiting = true;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::new(self.view)));
        }
        ctx.request_repaint();
    }
}

impl Lab {
    fn border_frame(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        let live = std::env::var_os("CANVASTTY_QA_LIVE").is_some();
        let packs = if live {
            let items = crate::border::pack::all()
                .into_iter()
                .filter(|p| p.bundled)
                .collect::<Vec<_>>();
            assert_eq!(items.len(), 6, "Missing bundled live themes");
            items
        } else {
            vec![]
        };
        if self.view >= if live { packs.len() * 9 } else { BORDERS.len() } {
            self.inner.approved = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        let detail = if live && self.view % 9 < 3 {
            "minimal"
        } else {
            "detailed"
        };
        let live_name;
        let name = if live {
            live_name = format!(
                "live-{}-{}-{}",
                self.view / 9,
                ["minimal", "detailed", "master"][self.view % 9 / 3],
                ["idle", "working", "completed"][self.view % 3]
            );
            live_name.as_str()
        } else {
            BORDERS[self.view]
        };
        let skin = if live {
            &packs[self.view / 9].id
        } else if name.starts_with("sakura-") {
            "sakura"
        } else {
            name
        };
        let state: usize = match name {
            _ if live => self.view % 3,
            "sakura-working" => 1,
            "sakura-completed" => 2,
            _ => 0,
        };
        let full = name == "sakura-full" || live && self.view % 9 >= 6;
        self.inner.w.prefs["terminalSkinDetail"] = json!(detail);
        let id = self.inner.w.cards[0].id;
        self.inner.w.prefs["terminalBorderSkin"] = json!(skin);
        self.inner.full = full.then_some(id);
        ctx.data_mut(|d| d.insert_temp(Id::new("border-check-phase"), state));
        self.inner.update(ctx, frame);
        assert!(
            !self.inner.modal() && self.inner.menu.is_none() && self.inner.w.cards.len() == 1,
            "Unexpected overlay in {name}"
        );
        let ready = border::layout(skin, detail, full)
            .is_none_or(|l| self.inner.skin.frames.ready(id, &l, state));
        self.check_artwork(ctx, name, ready);
        assert_eq!(self.inner.w.cards[0].wh, [960., 640.]);
        assert_eq!(self.inner.w.cards[0].xy, [110., 90.]);
    }
    fn author_frame(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        if self.view >= 6 {
            self.inner.approved = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        let (name, skin) = self
            .inner
            .panel
            .borders
            .author
            .test_request(self.view, self.frame == 0);
        self.inner.update(ctx, frame);
        let ready = self.inner.w.prefs["terminalBorderSkin"] == skin
            && self.inner.art.iter().all(Option::is_some);
        self.check_artwork(ctx, name, ready);
    }
    fn check_artwork(&mut self, ctx: &Context, name: &str, ready: bool) {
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
                self.dir.join(format!("{name}.png")),
                &pixels,
                image.width() as u32,
                image.height() as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            eprintln!("Checked {name}");
            self.view += 1;
            self.waiting = false;
            self.opened = Instant::now();
            self.frame = 0;
            ctx.request_repaint();
            return;
        } else if !self.waiting
            && self.frame >= 4
            && ready
            && self.opened.elapsed() > Duration::from_millis(260)
        {
            self.waiting = true;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::new(self.view)));
        }
        self.frame += 1;
        assert!(
            self.opened.elapsed() < Duration::from_secs(90),
            "Cannot render {name}, check themes/frames"
        );
        ctx.request_repaint_after(Duration::from_millis(16));
    }
}
