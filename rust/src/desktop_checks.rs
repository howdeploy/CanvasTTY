//! Drive normal panel and terminal input through eframe in an isolated native window.
use crate::*;
use std::{collections::VecDeque, path::Path};
#[derive(Default)]
pub struct Flow {
    pub(crate) pending: VecDeque<Vec<Event>>,
    pub(crate) stage: u8,
    started: Option<Instant>,
    press_time: Option<f64>,
    drop_path: Option<PathBuf>,
    drop_sent: bool,
    pan: [f32; 2],
    waiting: Option<&'static str>,
    switched: Option<Instant>,
}
fn key(k: Key, modifiers: Modifiers) -> Vec<Event> {
    [true, false]
        .map(|pressed| Event::Key {
            key: k,
            physical_key: Some(k),
            pressed,
            repeat: false,
            modifiers,
        })
        .into()
}
fn typed(s: &str) -> Vec<Event> {
    let mut input = vec![Event::Text(s.into())];
    input.extend(key(Key::Enter, Modifiers::NONE));
    input
}
impl Flow {
    pub fn input(&mut self, raw: &mut RawInput) {
        raw.events.retain(|v| matches!(v, Event::Screenshot { .. }));
        let e = if self.waiting.is_none() {
            self.pending.pop_front().unwrap_or_default()
        } else {
            Vec::new()
        };
        if let Some(path) = self.drop_path.take() {
            raw.dropped_files.push(DroppedFile {
                path: Some(path),
                ..Default::default()
            })
        }
        raw.focused = true;
        raw.modifiers = e
            .iter()
            .find_map(|v| {
                if let Event::Key { modifiers, .. } = v {
                    Some(*modifiers)
                } else {
                    None
                }
            })
            .unwrap_or_default();
        for event in &e {
            if let Event::PointerButton { pressed, .. } = event {
                if *pressed {
                    self.press_time = raw.time;
                } else if let (Some(down), Some(up)) = (self.press_time.take(), raw.time) {
                    eprintln!(
                        "Native click at stage {} lasted {:.3} s between input frames",
                        self.stage,
                        up - down
                    );
                }
            }
        }
        raw.events.extend(e);
    }
    pub fn click(&mut self, pos: Pos2) {
        self.pending.push_back(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.pending.push_back(vec![Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            }]);
        }
        self.pending.push_back(vec![]);
    }
    pub(crate) fn capture(&mut self, ctx: &Context, label: &'static str) {
        self.waiting = Some(label);
        ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::new(label)));
    }
    fn keys(&mut self, events: Vec<Event>) {
        self.pending.extend([events, vec![], vec![]])
    }
    pub fn frame(&mut self, app: &mut Canvas, ctx: &Context, dir: &Path) -> bool {
        ctx.request_repaint_after(Duration::from_millis(50));
        assert!(
            self.started
                .get_or_insert_with(Instant::now)
                .elapsed()
                .as_secs()
                < 180,
            "Stage {} timed out",
            self.stage
        );
        if let Some(label) = self.waiting {
            let image = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    Event::Screenshot {
                        user_data, image, ..
                    } if user_data
                        .data
                        .as_ref()
                        .and_then(|v| v.downcast_ref::<&'static str>())
                        == Some(&label) =>
                    {
                        Some(image.clone())
                    }
                    _ => None,
                })
            });
            let Some(image) = image else { return false };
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
            self.waiting = None;
            // eframe captures the next frame. Keep xterm active until its image arrives.
            if label == "xterm" {
                assert_eq!(app.w.prefs["terminalEngine"], "xterm");
                app.w.prefs["terminalEngine"] = json!("ghostty");
                ctx.request_repaint();
                return false;
            }
        }
        if !self.pending.is_empty() {
            return false;
        }
        if std::env::args().nth(1).as_deref() == Some("--mascot-checks") {
            return crate::mascot::checks::run(self, app, ctx, dir);
        }
        let primary = if cfg!(target_os = "macos") {
            Modifiers {
                mac_cmd: true,
                command: true,
                ..Default::default()
            }
        } else {
            Modifiers::CTRL
        };
        let card = || app.w.cards.first().expect("Click did not open a terminal");
        let session = || {
            card()
                .session
                .as_ref()
                .unwrap_or_else(|| panic!("No PTY: {}", card().error))
        };
        match self.stage {
            0 => {
                if ctx.cumulative_frame_nr() < 4 {
                    return false;
                }
                let widget = app.w.prefs["homeLayout"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|w| w["widgetId"] == "core.launcher")
                    .unwrap();
                let r = home::tile(widget);
                let at = app.origin + (r.left_center().to_vec2() + vec2(64., 0.)) * app.w.zoom;
                assert!(ctx.screen_rect().contains(at));
                self.click(at);
            }
            1 | 10 => {
                assert_eq!(card().kind, 0);
                assert_eq!(app.focus, Some(card().id));
                assert!(!session().closed());
                if session().visible_text(1200).is_empty() {
                    return false;
                }
                if self.stage == 10 {
                    assert!(
                        session().visible_text(4000).contains("CT-DESKTOP"),
                        "Previous shell viewport was lost"
                    );
                    self.keys(typed(if cfg!(windows) {
                        "Write-Output ('CT-' + 'RESTARTED')"
                    } else {
                        "printf 'CT-%s\\n' RESTARTED"
                    }));
                } else {
                    self.keys(typed(if cfg!(windows) {
                        "Write-Output ('CT-' + 'DESKTOP')"
                    } else {
                        "printf 'CT-%s\\n' DESKTOP"
                    }));
                }
            }
            2 | 11 => {
                let text = session().visible_text(1800);
                assert!(!session().closed(), "{text}");
                if !text.contains(if self.stage == 11 {
                    "CT-RESTARTED"
                } else {
                    "CT-DESKTOP"
                }) {
                    return false;
                }
                assert_eq!(app.w.prefs["terminalEngine"], "ghostty");
                assert!(
                    session()
                        .events
                        .ghostty_painted
                        .load(std::sync::atomic::Ordering::Relaxed),
                    "The renderer fell back before the terminal screenshot"
                );
                self.capture(
                    ctx,
                    if self.stage == 2 {
                        "terminal"
                    } else {
                        "restarted"
                    },
                );
            }
            3 => {
                // Force both render paths on the same live PTY, with output
                // arriving while the compatibility renderer is selected.
                let running = session();
                let painted = running
                    .events
                    .ghostty_painted
                    .load(std::sync::atomic::Ordering::Relaxed);
                if self.switched.is_none() {
                    self.switched = Some(running.started);
                    app.w.prefs["terminalEngine"] = json!("xterm");
                    self.keys(typed(if cfg!(windows) {
                        "Write-Output ('CT-' + 'SWITCH')"
                    } else {
                        "printf 'CT-%s\\n' SWITCH"
                    }));
                    return false;
                }
                assert_eq!(self.switched, Some(running.started));
                assert!(!running.closed());
                let text = running.visible_text(4000);
                if app.w.prefs["terminalEngine"] == "xterm" {
                    assert!(!painted);
                    if !text.contains("CT-SWITCH") {
                        return false;
                    }
                    self.capture(ctx, "xterm");
                    return false;
                }
                assert!(
                    painted && text.contains("CT-SWITCH") && text.contains("CT-DESKTOP"),
                    "engine switch lost the live grid: {text}"
                );
                self.capture(ctx, "ghostty");
                self.keys(key(Key::F, Modifiers::CTRL | Modifiers::SHIFT));
            }
            4 => {
                assert_eq!(app.find, Some(card().id));
                self.keys(vec![Event::Text("CT-DESKTOP".into())]);
            }
            5 => {
                assert!(app.search.matched(), "Search did not receive the text");
                self.capture(ctx, "search");
                self.keys(key(Key::Escape, Modifiers::NONE));
            }
            6 => {
                assert!(app.find.is_none());
                self.keys(if cfg!(target_os = "macos") {
                    key(Key::F, primary)
                } else {
                    key(Key::F11, Modifiers::NONE)
                });
            }
            7 => {
                assert_eq!(app.full, Some(card().id));
                self.keys(key(Key::Escape, Modifiers::NONE));
            }
            8 => {
                assert!(app.full.is_none());
                self.keys(typed("exit"));
            }
            9 => {
                if !session().closed() {
                    return false;
                }
                self.keys(key(Key::D, Modifiers::CTRL));
            }
            12 => {
                if !self.drop_sent {
                    let path = app.path.parent().unwrap().join("drop CT_FILE_37.txt");
                    std::fs::write(&path, "fixture").unwrap();
                    let point = app.origin + card().rect().center().to_vec2() * app.w.zoom;
                    assert_eq!(app.drop_target(point).map(|v| v.id), Some(card().id));
                    self.pending.push_back(vec![Event::PointerMoved(point)]);
                    self.drop_path = Some(path);
                    self.drop_sent = true;
                    return false;
                }
                assert_eq!(app.w.cards.len(), 1);
                if !session()
                    .visible_text(4000)
                    .replace(['\r', '\n'], "")
                    .contains("CT_FILE_37.txt")
                {
                    return false;
                }
                self.capture(ctx, "file-drop");
                self.keys(key(Key::K, primary));
            }
            13 => {
                assert!(app.menus.palette);
                self.keys(vec![Event::Text("Terminal".into())]);
            }
            14 => {
                assert!(app.menus.has_query("Terminal"));
                self.capture(ctx, "palette");
                self.keys(key(Key::Escape, Modifiers::NONE));
            }
            15 => {
                assert!(!app.menus.palette);
                self.keys(key(Key::Comma, primary));
            }
            16 => {
                if !app.panel.open || !ctx.memory(|m| m.has_focus(Id::new("search-preferences"))) {
                    return false;
                }
                self.keys(vec![Event::Text("Шрифт".into())]);
            }
            17 => {
                assert!(app.panel.has_query("Шрифт"));
                self.capture(ctx, "preferences");
                self.keys(key(Key::Escape, Modifiers::NONE));
            }
            18 => {
                assert!(!app.panel.open);
                self.keys(key(Key::Home, Modifiers::NONE));
            }
            19 => {
                assert!(app.home_active);
                if self.started.unwrap().elapsed() < Duration::from_millis(380) {
                    return false;
                }
                self.click(ctx.read_response(Id::new("hints")).unwrap().rect.center());
            }
            20 => {
                assert!(app.hints);
                let Some(more) = ctx.read_response(Id::new("hints-more")) else {
                    return false;
                };
                self.capture(ctx, "shortcut-hints");
                self.click(more.rect.center());
            }
            21 => {
                let shade = app
                    .shortcut_reference
                    .as_ref()
                    .expect("Shortcut dialog did not open");
                if shade.opacity < 0.999 {
                    return false;
                }
                self.capture(ctx, "shortcut-reference");
                self.keys(key(Key::Escape, Modifiers::NONE));
            }
            22 => {
                assert!(app.shortcut_reference.is_none() && app.hints);
                self.click(ctx.read_response(Id::new("hints")).unwrap().rect.center());
            }
            23 => {
                assert!(!app.hints);
                self.pan = app.w.pan;
                ctx.memory_mut(|m| m.request_focus(Id::new("map")));
                self.pending.push_back(vec![]);
                self.keys(key(Key::ArrowRight, Modifiers::NONE));
            }
            24 => {
                assert_eq!(app.w.pan, [self.pan[0] - 72., self.pan[1]]);
                self.capture(ctx, "minimap");
                self.click(
                    ctx.read_response(Id::new(("nav", 0usize)))
                        .unwrap()
                        .rect
                        .center(),
                );
            }
            25 => {
                assert!(app.home_active);
                let pos = pos2(43., titlebar::height(ctx) + 96.);
                self.pending.push_back(vec![Event::PointerMoved(pos)]);
                for pressed in [true, false] {
                    self.pending.push_back(vec![Event::PointerButton {
                        pos,
                        pressed,
                        button: PointerButton::Secondary,
                        modifiers: Modifiers::NONE,
                    }]);
                }
                self.keys(vec![]);
            }
            26 => {
                assert!(app.menu.is_some());
                self.keys(key(Key::Enter, Modifiers::NONE));
                self.keys(key(Key::ArrowDown, Modifiers::NONE));
            }
            27 => {
                assert!(app.menu.is_some());
                let child = ctx
                    .memory(|m| m.area_rect(Id::new(("launch-submenu", false))))
                    .unwrap();
                assert!(ctx.screen_rect().expand(1.).contains_rect(child));
                self.capture(ctx, "canvas-menu");
                self.keys(key(Key::Escape, Modifiers::NONE));
            }
            28 => {
                assert!(app.menu.is_none());
                assert!(app.home_active);
                assert_eq!(app.w.cards.len(), 1);
                assert!(session().visible_text(1200).contains("CT-DESKTOP"));
                app.jump = Some(card().id);
            }
            29 => {
                let x = ctx
                    .read_response(Id::new(("card", card().id)).with(0usize))
                    .unwrap()
                    .rect;
                self.pending
                    .push_back(vec![Event::PointerMoved(x.right_center() - vec2(1., 0.))]);
            }
            30 => {
                assert!(!session().closed());
                assert_eq!(ctx.output(|o| o.cursor_icon), CursorIcon::PointingHand);
                if self.started.unwrap().elapsed() < Duration::from_millis(250) {
                    return false;
                }
                self.capture(ctx, "terminal-close");
                self.click(ctx.pointer_hover_pos().unwrap());
            }
            _ => {
                assert!(app.w.cards.is_empty() && app.close.is_none() && !app.quitting);
                std::fs::write(dir.join("workflow.json"),json!({
                    "passed":true,"version":env!("CARGO_PKG_VERSION"),"os":std::env::consts::OS,
                    "steps":self.stage+1,"terminal":true,"ghostty":"libghostty-vt 1.0.2","restart":true,"keyboard":true,"search":true,
                    "fullscreen":true,"engineSwitch":true,"fileDrop":true,"palette":true,"settings":true,"home":true,
                    "shortcutReference":true,"minimap":true,"canvasMenu":true,"terminalClose":true
                }).to_string()).unwrap();
                return true;
            }
        }
        eprintln!("Native window step {} passed", self.stage);
        self.stage += 1;
        self.started = Some(Instant::now());
        false
    }
}
