//! Isolated real-window probe. Sample the rendered layers at a fixed clock, including reversals.
use crate::*;

#[derive(Default)]
pub struct Probe {
    step: u32,
    saved: usize,
    waiting: u8,
    rows: Vec<serde_json::Value>,
    panel_mid: bool,
    close_mid: bool,
    launch_mid: bool,
    session_result: Option<std::sync::mpsc::SyncSender<std::io::Result<session::Session>>>,
}
#[derive(Clone)]
struct Sample(&'static str);

#[cfg(target_os = "macos")]
fn check_application_icon(dir: &std::path::Path) {
    use objc2_app_kit::{NSApplication, NSBitmapImageRep};
    // NSRunningApplication.icon can still show the bundle artwork after a Dock override.
    let app = NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap());
    let icon = app.applicationIconImage().expect("application icon");
    let image = icon.TIFFRepresentation().unwrap();
    std::fs::write(dir.join("application-icon.tiff"), image.to_vec()).unwrap();
    let rep = NSBitmapImageRep::imageRepWithData(&image).unwrap();
    let width = rep.pixelsWide();
    assert_eq!(width, rep.pixelsHigh());
    // macOS may inset the artwork into a rounded system tile.
    let center = rep.colorAtX_y(width / 2, width / 2).unwrap();
    let green_frame = (width / 5..width * 2 / 5).any(|y| {
        let color = rep.colorAtX_y(width * 2 / 5, y).unwrap();
        color.greenComponent() > color.blueComponent()
            && color.greenComponent() - center.greenComponent() > 0.35
    });
    assert!(
        green_frame,
        "unexpected application icon after eframe startup"
    );
}

impl Probe {
    pub fn input(&self, raw: &mut RawInput) {
        raw.time = Some(10. + self.step as f64 / 40.);
        raw.focused = true;
        raw.modifiers = Modifiers::NONE;
        raw.events.retain(|e| matches!(e, Event::Screenshot { .. }));
        let pos = pos2(314., 280.)
            + if self.step >= 6 {
                vec2(28., 33.)
            } else {
                Vec2::ZERO
            };
        if self.step < 10 {
            raw.events.push(Event::PointerMoved(pos));
        }
        if matches!(self.step, 5 | 7) {
            raw.events.push(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: self.step == 5,
                modifiers: Modifiers::NONE,
            });
        }
        if matches!(self.step, 21 | 22) {
            raw.events.push(Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed: self.step == 21,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        }
    }
    pub fn before(&mut self, app: &mut Canvas, ctx: &Context) {
        // The second diagnostic window exercises the opposite setting without changing the OS.
        if self.step == 0
            && let Ok(value) = std::env::var("CANVASTTY_QA_REDUCED_MOTION")
        {
            ctx.style_mut(|style| {
                style.animation_time = if value == "1" {
                    0.
                } else {
                    Style::default().animation_time
                };
            });
        }
        #[cfg(target_os = "macos")]
        if std::env::var_os("CANVASTTY_TEST_NATIVE_CURSOR").is_some() && self.step < 10 {
            use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
            let app = NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap());
            if let Some(win) = app.keyWindow() {
                // A synthetic RawInput alone never initializes egui-winit's native pointer location.
                if self.step <= 3 {
                    ctx.send_viewport_cmd(ViewportCommand::CursorPosition(pos2(314., 280.)))
                }
                let point = win.mouseLocationOutsideOfEventStream();
                let e=NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                    NSEventType::MouseMoved,point,NSEventModifierFlags::empty(),ctx.input(|i|i.time),win.windowNumber(),None,self.step as isize,0,0.
                ).unwrap();
                win.postEvent_atStart(&e, false);
                eprintln!(
                    "AppKit pointer on frame {} at {}, {}",
                    self.step, point.x, point.y
                );
            }
        }
        match self.step {
            0..=2 => {
                app.home_active = false;
                app.jump = None;
                app.w.zoom = 1.;
                app.w.pan = [2400., 2400.];
            }
            9 => {
                assert_eq!(app.w.pan, [2428., 2433.]);
                let id = app.w.add(NOTE, ctx).unwrap();
                let c = app.w.cards.last_mut().unwrap();
                c.kind = 0;
                c.xy = [65., 130.];
                c.wh = [700., 430.];
                c.name = "Motion fixture".into();
                app.focus = Some(id);
                app.w.zoom = 0.8;
                app.w.pan = [87., 43.];
                app.jump = None;
            }
            12 => app.full = app.focus,
            30 => app.panel.open = true,
            46 => app.panel.open = false,
            60 => app.choose(40),
            75 => app.panel.containers = false,
            80 => {
                app.w.prefs["agentControlEnabled"] = json!(true);
                app.w.prefs["acknowledgedDangerousProfiles"] = json!(["codex"]);
                app.choose(1);
            }
            94 => app.options.orchestrator = true,
            102 => app.options.profile = "yolo".into(),
            111 => {
                // Hold the result without executing any command in the selected mode.
                let mut card = app
                    .w
                    .prepare_target(NOTE, ctx, None, Default::default())
                    .unwrap();
                card.kind = 1;
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                card.preparing = Some(Box::new(Starting::Local(rx, 0)));
                app.launch_form.starting = Some(Box::new(card));
                self.session_result = Some(tx);
            }
            123 => {
                self.session_result
                    .take()
                    .unwrap()
                    .send(Err(std::io::Error::other("Test launch failed")))
                    .ok()
                    .unwrap();
            }
            _ => {}
        }
    }
    pub fn frame(&mut self, app: &Canvas, ctx: &Context, dir: &std::path::Path) -> bool {
        let n = self.step;
        #[cfg(target_os = "macos")]
        if n == 11 && self.waiting == 0 {
            check_application_icon(dir);
        }
        let now = ctx.input(|i| i.time);
        let cursor = ctx.output(|o| o.cursor_icon);
        #[cfg(target_os = "macos")]
        if (3..=9).contains(&n) && std::env::var_os("CANVASTTY_TEST_NATIVE_CURSOR").is_some() {
            use objc2_app_kit::NSCursor;
            // Native output reflects the previous submitted frame.
            let current = NSCursor::currentCursor();
            let open = current == NSCursor::openHandCursor();
            let closed = current == NSCursor::closedHandCursor();
            eprintln!("AppKit cursor at {n}: open={open}, closed={closed}");
            if matches!(n, 5 | 9) {
                assert!(open && !closed, "Expected the native open hand at {n}");
            }
            if n == 7 {
                assert!(closed && !open, "Expected the native closed hand at {n}");
            }
        }
        if matches!(n, 4 | 8) {
            assert_eq!(cursor, CursorIcon::Grab, "hand at {n}");
        }
        if matches!(n, 5 | 6) {
            assert_eq!(cursor, CursorIcon::Grabbing, "grip at {n}");
        }
        let reduced = ctx.style().animation_time == 0.;
        let mut shadow = None;
        if (9..30).contains(&n) {
            let c = &app.w.cards[0];
            assert_eq!((c.xy, c.wh), ([65., 130.], [700., 430.]));
            assert_eq!(app.w.pan, [87., 43.]);
            assert_eq!(app.w.zoom, 0.8);
            assert_eq!(app.full.is_some(), (12..21).contains(&n));
            let id = Id::new(("card", c.id)).with("shadow");
            let value = ctx
                .data(|d| d.get_temp::<easing::Transition>(id))
                .unwrap()
                .at(now, easing::ease);
            if matches!(n, 15 | 24) {
                let expected = match (n, reduced) {
                    (15, true) => 0.,
                    (15, false) => 0.1976,
                    (_, true) => 1.,
                    (_, false) => 0.8024,
                };
                assert!((value - expected).abs() < 0.002, "shadow at {n}: {value}");
            }
            if n == 20 {
                assert_eq!(value, 0.)
            }
            if n == 29 {
                assert_eq!(value, 1.)
            }
            shadow = Some(value);
        }
        let layer = if n >= 80 {
            "launch"
        } else if n >= 60 {
            "container"
        } else {
            "preferences"
        };
        let transform = ctx
            .layer_transform_to_global(LayerId::new(Order::Foreground, Id::new(layer)))
            .unwrap_or_default();
        let alpha = if n >= 80 {
            app.launch_form.shade.opacity
        } else {
            app.shade.opacity
        };
        if n >= 80 && (0.0..1.0).contains(&alpha) && alpha > 0. {
            assert!(!reduced && (0.98..1.).contains(&transform.scaling));
            self.launch_mid = true;
        }
        if n >= 92 {
            assert_eq!(app.launch, Some(1));
            assert_eq!((alpha, transform.scaling), (1., 1.));
        }
        if n == 125 {
            assert_eq!(app.launch_form.error, "Test launch failed");
            assert!(app.launch_form.starting.is_none());
            assert_eq!(app.w.cards.len(), 1);
        }
        if reduced && matches!(n, 34 | 50) {
            assert_eq!(alpha, f32::from(n == 34));
            assert_eq!(transform.scaling, 1.);
        }
        let mut shot = match n {
            // Let the window manager map and resize the window before dragging.
            0 => Some("startup"),
            11 => Some("free"),
            15 => Some("in-75ms"),
            20 => Some("full"),
            24 => Some("out-75ms"),
            29 => Some("returned"),
            45 => Some("settings"),
            71 => Some("profiles"),
            85 => Some("launch-opening"),
            93 => Some("launch-ready"),
            110 => Some("launch-risk"),
            112 => Some("launch-busy"),
            120 => Some("launch-quarter-turn"),
            125 => Some("launch-error"),
            _ => None,
        };
        if !reduced && (30..46).contains(&n) && (alpha - 0.8024).abs() < 0.002 {
            self.panel_mid = true;
            assert!((0.985..1.).contains(&transform.scaling));
            shot = Some("settings-in-100ms");
        }
        if !reduced && n == 50 {
            assert!((alpha - 0.1976).abs() < 0.002, "closing opacity {alpha}");
            self.close_mid = true;
            shot = Some("settings-out-100ms");
        }
        if n == 45 {
            assert_eq!(alpha, 1.);
            assert_eq!(transform.scaling, 1.);
        }
        if n == 57 {
            assert_eq!(alpha, 0.);
            assert_eq!(transform.scaling, 1.);
        }
        // eframe may service a screenshot on the next paint. Hold this sample until the matching pixels arrive.
        if let Some(label) = shot
            && self.waiting == 0
        {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::new(Sample(label))));
            self.waiting = 1;
        }
        let shots = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|event| {
                    if let Event::Screenshot {
                        user_data, image, ..
                    } = event
                        && let Some(sample) = user_data.data.as_ref()?.downcast_ref::<Sample>()
                    {
                        Some((sample.0, image.clone()))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        });
        if self.waiting != 0 && shots.is_empty() {
            self.waiting += 1;
            assert!(self.waiting < 45, "No screenshot for step {n}");
            ctx.request_repaint();
            return false;
        }
        for (label, image) in shots {
            self.waiting = 0;
            assert_eq!(Some(label), shot);
            if n == 0 {
                continue;
            }
            let pixels = image
                .pixels
                .iter()
                .flat_map(|p| p.to_array())
                .collect::<Vec<_>>();
            image::save_buffer(
                dir.join(format!("{label}.png")),
                &pixels,
                image.width() as u32,
                image.height() as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            self.saved += 1;
        }
        self.rows.push(json!({"n":n,"time":now,"cursor":format!("{cursor:?}"),"full":app.full.is_some(),"shadow":shadow,"alpha":alpha,"layer":layer,"scale":transform.scaling}));
        if n >= 126 && self.saved >= if reduced { 13 } else { 15 } {
            assert!(reduced || self.panel_mid && self.close_mid && self.launch_mid);
            #[cfg(windows)]
            crate::windows_cursor::verify();
            let report = json!({"version":env!("CARGO_PKG_VERSION"),"os":std::env::consts::OS,"frames":self.rows,"reduced":reduced,"shots":self.saved});
            std::fs::write(dir.join("motion.json"), report.to_string()).unwrap();
            eprintln!(
                "Motion and cursor sequence passed: {} frames and {} captures",
                n + 1,
                self.saved
            );
            return true;
        }
        assert!(
            n < 156,
            "Motion probe stalled at {n}, {} screenshots",
            self.saved
        );
        self.step += 1;
        ctx.request_repaint();
        false
    }
}
