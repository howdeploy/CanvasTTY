//! Native WebView check against the unmodified Studio Kit shipped in v2.2.2.
use super::*;

// Only this known fixture can receive automated script and API consent.
const SHA: &str = "5371c74b7b674f7f67bc73816325044d7c55ff05b12e7ad6355b16a6ef8ec13d";
#[derive(Default)]
pub struct Check {
    pub events: crate::desktop_checks::Flow,
    step: u8,
    pending: Option<mpsc::Receiver<String>>,
    previous: String,
    buttons: Option<[Pos2; 2]>,
}
fn ready_web(view: &Preview) -> Option<&wry::WebView> {
    view.loaded
        .load(std::sync::atomic::Ordering::Acquire)
        .then_some(view.web.as_ref()?)
}
fn active(app: &Canvas, step: u8) -> Option<&Preview> {
    match step {
        7..=9 => Some(&app.preview),
        1..=2 => app
            .plugin_views
            .loaded
            .values()
            .map(|slot| &slot.view)
            .find(|v| v.label.ends_with("Session status")),
        _ => app
            .plugin_views
            .loaded
            .values()
            .map(|slot| &slot.view)
            .find(|v| v.label.ends_with("Studio notes")),
    }
}
impl Check {
    fn ready(&mut self, app: &Canvas, expected: &str) -> bool {
        let Some(web) = active(app, self.step).and_then(ready_web) else {
            return false;
        };
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return false,
                Ok(v) => self.previous = v,
                Err(_) => self.previous.clear(),
            }
            self.pending = None;
            if self.previous.contains(expected) {
                return true;
            }
        }
        let (tx, rx) = mpsc::sync_channel(1);
        web.evaluate_script_with_callback(
            r#"(()=>[document.title,typeof window.CanvasTTYPlugin,...["heading","value","detail","status","note"].map(id=>{const e=document.getElementById(id);return e?.value??e?.textContent??""})].join("|"))()"#,
            move |s|{let _=tx.try_send(s);}
        ).unwrap();
        self.pending = Some(rx);
        false
    }
    pub fn frame(&mut self, app: &mut Canvas, ctx: &Context, dir: &Path) -> bool {
        ctx.request_repaint_after(Duration::from_millis(35));
        if std::env::args().nth(1).as_deref() == Some("--service-checks") {
            return self.service(app, ctx, dir);
        }
        if std::env::args().nth(1).as_deref() == Some("--extension-checks") {
            return self.extensions(app, ctx, dir);
        }
        assert!(
            app.started.elapsed().as_secs() < if cfg!(target_os = "linux") { 300 } else { 150 },
            "Studio Kit step {}, last document {:?}, app error {:?}",
            self.step,
            self.previous,
            app.error
        );
        let step = self.step;
        if let Some(pos) = ctx.input(|i| i.pointer.interact_pos())
            && ctx.input(|i| i.pointer.any_pressed() || i.pointer.any_released())
        {
            ctx.input(|i| {
                eprintln!(
                    "step {step} pointer {pos:?} pressed={} released={} click={} frame_gap={:.3}s",
                    i.pointer.any_pressed(),
                    i.pointer.any_released(),
                    i.pointer.any_click(),
                    i.unstable_dt
                )
            });
        }
        match step {
            0 => {
                let assets = PathBuf::from(
                    std::env::var_os("CANVASTTY_TEST_ASSETS").expect("Upstream fixtures required"),
                );
                let root = assets.parent().unwrap().join("examples/plugins/studio-kit");
                let mut pack = package(root.display().to_string()).unwrap().pack;
                assert!(!pack.enabled && pack.scripts.is_none() && pack.api.is_none());
                assert_eq!(manifest::digest(&root).unwrap(), SHA);
                pack.enabled = true;
                pack.scripts = Some(SHA.into());
                app.w.prefs["locale"] = json!("ru");
                app.w.add(NOTE, ctx).unwrap();
                app.w.cards.last_mut().unwrap().kind = 1;
                app.w.add(NOTE, ctx).unwrap();
                app.w.plugins.push(pack);
                app.panel.plugins.selected = Some((0, 0));
            }
            1 if self.ready(app, "Сессии|—|This plugin permission was not granted") => {
                app.w.plugins[0].api = Some(SHA.into());
                app.panel.plugins.selected = Some((0, 0));
            }
            2 if self.ready(app, "Сессии|1|") => {
                app.panel.plugins.selected = Some((0, 1));
            }
            3 if self.ready(app, "Загружено|") => {
                active(app,step).unwrap().web.as_ref().unwrap().evaluate_script(r#"(()=>{const e=document.getElementById('note');e.value="Тест 你好";e.dispatchEvent(new Event("input"))})()"#).unwrap();
            }
            4 if self.ready(app, "Сохранено|Тест 你好") => {
                // Force a new web process. Re-selecting the contribution must reuse its existing placement.
                app.plugin_views = Default::default();
                app.panel.plugins.selected = Some((0, 1));
            }
            5 if self.ready(app, "Загружено|Тест 你好") => {
                assert_eq!(layers(&app.w.prefs).count(), 1);
                assert!(!app.preview.active());
                active(app, step)
                    .unwrap()
                    .web
                    .as_ref()
                    .unwrap()
                    .evaluate_script("document.getElementById('focus').click()")
                    .unwrap();
            }
            6 | 8 => {
                let Some(b) = active(app, step).and_then(|p| p.bridge.as_ref()) else {
                    return false;
                };
                let Some(pos) = b.buttons else { return false };
                if self.buttons.replace(pos) != Some(pos) {
                    return false;
                }
                match (&b.prompt, self.step) {
                    (Some((_, bridge::Action::Contribution(2))), 6) => self.events.click(pos[1]),
                    (Some((_, bridge::Action::Launch(1))), 8) => {
                        // Also exercise a short click that arrived between two slow display frames.
                        let pos = pos[0];
                        self.events
                            .pending
                            .push_back(vec![Event::PointerMoved(pos)]);
                        self.events.pending.push_back(
                            [true, false]
                                .map(|pressed| Event::PointerButton {
                                    pos,
                                    button: PointerButton::Primary,
                                    modifiers: Modifiers::NONE,
                                    pressed,
                                })
                                .into(),
                        );
                    }
                    _ => panic!("Wrong plugin action"),
                }
                self.buttons = None;
            }
            7 if self.ready(app, "Реальных сессий CanvasTTY: 1") => {
                active(app, step)
                    .unwrap()
                    .web
                    .as_ref()
                    .unwrap()
                    .evaluate_script("document.getElementById('codex').click()")
                    .unwrap();
            }
            9 if app
                .preview
                .bridge
                .as_ref()
                .is_some_and(|b| b.prompt.is_none()) =>
            {
                assert_eq!(app.w.cards.len(), 2);
                app.w.plugins[0].api = None;
                app.preview = Default::default();
            }
            10 if self.ready(app, "This plugin permission was not granted") => {
                assert_eq!(layers(&app.w.prefs).count(), 1);
                app.w.plugins[0].enabled = false;
            }
            11 if app.plugin_views.loaded.values().all(|s| !s.view.active()) => {
                std::fs::write(dir.join("plugin-check.txt"),"Studio Kit 1.0.0: default deny, session status, Unicode note, persistence, Focus, Codex denied, API revoked\n").unwrap();
                return true;
            }
            _ => return false,
        }
        self.step += 1;
        eprintln!("Studio Kit step {} complete", self.step);
        false
    }
}

impl Check {
    fn extensions(&mut self, app: &mut Canvas, ctx: &Context, dir: &Path) -> bool {
        assert!(
            app.started.elapsed() < Duration::from_secs(220),
            "Extensions stage {} stalled: {} / {}",
            self.step,
            self.previous,
            app.error
        );
        if self.step == 0 {
            let folder = std::env::var_os("CANVASTTY_TEST_PLUGINS")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap())
                        .parent()
                        .unwrap()
                        .join("examples/plugins")
                });
            let test = app.path.parent().unwrap().join("shared");
            std::fs::create_dir(&test).unwrap();
            std::fs::write(test.join("hello.txt"), "LOCAL · 你好").unwrap();
            std::fs::write(test.join("red.png"), include_bytes!("../assets/icon.png")).unwrap();
            std::fs::write(test.join(".env"), "REDACTED").unwrap();
            for (name, digest) in [
                (
                    "canvas-appearance",
                    "dbaec096df23e09eccb4a8d6fe9631d4c6b04da8f632f21f64dc043240809ebc",
                ),
                (
                    "file-explorer",
                    "b1f66d3a8a9423c0c5edb05e473d17225ce8592290ca1a73614a3ca47e84e7e5",
                ),
            ] {
                let location = folder.join(name);
                assert_eq!(manifest::digest(&location).unwrap(), digest);
                let mut pack = package(location.display().to_string()).unwrap().pack;
                pack.enabled = true;
                pack.scripts = Some(digest.into());
                pack.api = pack.scripts.clone();
                if name == "file-explorer" {
                    pack.roots.add(&test).unwrap();
                }
                app.w.plugins.push(pack);
            }
            app.panel.plugins.selected = Some((0, 0));
            self.step = 1;
            return false;
        }
        let index = usize::from(self.step > 2);
        let Some(view) = app
            .plugin_views
            .loaded
            .values()
            .map(|slot| &slot.view)
            .find(|v| v.bridge.as_ref().is_some_and(|b| b.index == index))
        else {
            return false;
        };
        let Some(web) = ready_web(view) else {
            return false;
        };
        if let Some(rx) = self.pending.as_ref() {
            let v = match rx.try_recv() {
                Ok(v) => v,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(_) => {
                    self.pending = None;
                    return false;
                }
            };
            self.pending = None;
            if v.contains("QA-PASS") {
                match self.step {
                    2 => {
                        assert!(
                            (view.bridge.as_ref().unwrap().background_alpha - 0.37).abs() < 0.001
                        );
                        app.panel.plugins.selected = Some((1, 0));
                    }
                    6 => {
                        app.w.prefs["locale"] = json!("en");
                        ctx.request_repaint();
                    }
                    9 => {
                        assert!(app.w.plugins[1].roots.empty());
                        std::fs::write(dir.join("extensions.txt"),"Canvas appearance and Canvas Files: authenticated RPC, alpha, read-only folder, text, image, locale, filtering and revoke passed\n").unwrap();
                        return true;
                    }
                    _ => (),
                }
                eprintln!("Extension check {} passed", self.step);
                self.previous.clear();
                self.step += 1;
            } else if self.previous != v {
                eprintln!("Extension step {} waiting: {v}", self.step);
                self.previous = v;
            }
            return false;
        }
        let expr = match self.step {
            1 => {
                "const e=q('#alpha');if(!e||e.disabled)return false;e.value=37;e.dispatchEvent(new Event('input'));return true"
            }
            2 => "return q('#value')?.value==='37%'",
            3 => "if(!q('.root-main'))return false;q('.root-main').click();return true",
            4 => {
                r#"if(document.querySelectorAll('.entry').length!==2)return false;q('[data-path="hello.txt"]').click();return true"#
            }
            5 => {
                r#"if(q('#preview pre')?.textContent!=='LOCAL · 你好')return false;q('[data-path="red.png"]').click();return true"#
            }
            6 => "return q('#preview img')?.naturalWidth>0",
            7 => {
                "let f=q('#search');if(!f||!f.placeholder.includes('Filter'))return false;f.value='HeLLo';f.dispatchEvent(new Event('input'));return true"
            }
            8 => {
                r#"if(document.querySelectorAll('.entry').length!==1||!q('[data-path="hello.txt"]'))return false;q('.root button:last-child').click();return true"#
            }
            _ => "return !q('.root-main')&&!q('.entry')",
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let probe = format!(
            r#"(()=>{{const q=s=>document.querySelector(s);try{{if((()=>{{{expr}}})())return "QA-PASS"}}catch(e){{return e.name}}return [document.title,typeof window.CanvasTTYPlugin,q('#status')?.textContent,q('#error')?.textContent,q('#search')?.placeholder,document.querySelectorAll('.entry').length,q('#preview img')?.naturalWidth].join('|')}})()"#
        );
        web.evaluate_script_with_callback(&probe, move |v| {
            let _ = tx.try_send(v);
        })
        .unwrap();
        self.pending = Some(rx);
        false
    }
}

impl Check {
    fn service(&mut self, app: &mut Canvas, ctx: &Context, dir: &Path) -> bool {
        const STAMP: &str = "2a45b3de652564ff01197fd0d744448e3efdbc2a7b9f5d00b6c3b4a27bc02e60";
        if self.step == 0 {
            let folder = std::env::var_os("CANVASTTY_TEST_PLUGINS")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap())
                        .parent()
                        .unwrap()
                        .join("examples/plugins")
                })
                .join("service-echo");
            assert_eq!(manifest::digest(&folder).unwrap(), STAMP);
            let mut pack = package(folder.display().to_string()).unwrap().pack;
            pack.enabled = true;
            pack.scripts = Some(STAMP.into());
            pack.api = pack.scripts.clone();
            app.w.plugins.push(pack);
            app.panel.plugins.selected = Some((0, 0));
            self.step = 1;
            return false;
        }
        assert!(
            app.started.elapsed() < Duration::from_secs(180),
            "Service check {} timed out: {} / {}",
            self.step,
            self.previous,
            app.error
        );
        let Some(web) = app
            .plugin_views
            .loaded
            .values()
            .find_map(|v| ready_web(&v.view))
        else {
            return false;
        };
        if let Some(rx) = self.pending.as_ref() {
            let v = match rx.try_recv() {
                Ok(value) => value,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(_) => panic!("Lost service page callback"),
            };
            self.pending = None;
            if v.contains("PASSED") {
                match self.step {
                    2 => {
                        app.w.plugins[0].native = Some(STAMP.into());
                        ctx.request_repaint();
                    }
                    6 => {
                        app.w.plugins[0].native = None;
                        ctx.request_repaint();
                    }
                    8 => {
                        let store = bridge::store_path(&app.w.plugins[0], &app.path);
                        assert_eq!(bridge::storage(&store, "count", None).unwrap(), 2);
                        std::fs::write(dir.join("service.txt"),"Service Echo: denied, trusted, two confirmed requests with events and a shared counter, revoked\n").unwrap();
                        return true;
                    }
                    _ => (),
                }
                eprintln!("Service step {} passed", self.step);
                self.step += 1;
                self.previous.clear();
            } else if self.previous != v {
                eprintln!("Service step {}: {v}", self.step);
                self.previous = v
            }
            return false;
        }
        let expr = match self.step {
            1 | 3 | 5 | 7 => {
                "const button=q('send');if(!button||document.readyState!=='complete')return false;q('text').value='Hello · 你好';button.click();return true"
            }
            2 | 8 => "return q('result').textContent.startsWith('Error:')",
            4 => {
                "return q('result').textContent==='Echo #1: Hello · 你好'&&document.body.dataset.lastEvent==='echo:echoed:1'"
            }
            _ => {
                "return q('result').textContent==='Echo #2: Hello · 你好'&&document.body.dataset.lastEvent==='echo:echoed:2'"
            }
        };
        let script = format!(
            r#"(()=>{{const q=id=>document.getElementById(id);try{{if((()=>{{{expr}}})())return 'PASSED';return [document.readyState,q('result')?.textContent,document.body.dataset.lastEvent].join('|')}}catch(e){{return e.name}}}})()"#
        );
        let (tx, rx) = mpsc::sync_channel(1);
        web.evaluate_script_with_callback(&script, move |v| {
            let _ = tx.try_send(v);
        })
        .unwrap();
        self.pending = Some(rx);
        false
    }
}
