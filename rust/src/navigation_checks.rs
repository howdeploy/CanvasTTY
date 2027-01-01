//! Exercise in-place address changes. Only contacts public example sites when explicitly enabled.
use crate::*;
use serde_json::Value;
use std::path::Path;
pub struct Check {
    sites: [String; 3],
    start: Instant,
    phase: usize,
    previous_visible: bool,
    rows: Vec<Value>,
    title_seen: bool,
    first_visible: Option<Instant>,
    public: bool,
    frame_request: Option<std::sync::mpsc::Receiver<Option<ColorImage>>>,
    painted: Option<u128>,
    sampled: u128,
}
impl Check {
    pub fn new(
        app: &mut Canvas,
        ctx: &Context,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let public = std::env::var("CANVASTTY_QA_PUBLIC").as_deref() == Ok("example");
        let sites = if public {
            [
                "https://example.com/",
                "https://example.invalid/",
                "https://example.org/",
            ]
            .map(str::to_owned)
        } else {
            let server = tiny_http::Server::http("127.0.0.1:0")?;
            let origin = format!("http://{}", server.server_addr());
            let reset = std::net::TcpListener::bind("127.0.0.1:0")?;
            let broken = format!("http://{}/bad", reset.local_addr()?);
            std::thread::spawn(move || {
                if let Ok((stream, _)) = reset.accept() {
                    std::thread::sleep(Duration::from_secs(2));
                    drop(stream);
                }
            });
            std::thread::spawn(move || {
                while let Ok(Some(req)) = server.recv_timeout(Duration::from_secs(120)) {
                    if req.url() == "/redirect" {
                        let location =
                            tiny_http::Header::from_bytes("Location", "/second").unwrap();
                        let _ = req.respond(tiny_http::Response::empty(302).with_header(location));
                        continue;
                    }
                    let (name, fill) = if req.url() == "/first" {
                        ("First", "#c41733")
                    } else {
                        if req.url() == "/second" {
                            std::thread::sleep(Duration::from_millis(800));
                        }
                        ("Second", "#1786cc")
                    };
                    let _=req.respond(tiny_http::Response::from_string(format!("<title>{name}</title><body style='background:{fill};color:white'>{name}</body>")).with_header(tiny_http::Header::from_bytes("Content-Type","text/html; charset=utf-8").unwrap()));
                }
            });
            [
                format!("{origin}/first"),
                broken,
                format!("{origin}/second"),
            ]
        };
        app.jump = app.w.add(BROWSER, ctx);
        app.w.cards[0].browser.navigate(sites[0].clone());
        Ok(Self {
            sites,
            start: Instant::now(),
            phase: 0,
            previous_visible: false,
            rows: vec![],
            title_seen: false,
            first_visible: None,
            public,
            frame_request: None,
            painted: None,
            sampled: 0,
        })
    }
    pub fn frame(&mut self, app: &mut Canvas, ctx: &Context, dir: &Path) -> bool {
        let tab = &mut app.w.cards[0].browser;
        let now = Instant::now();
        let ms = self.start.elapsed().as_millis();
        let Some((requested, committed, engine, visible, loading, has_title)) =
            tab.qa_navigation_state()
        else {
            return false;
        };
        if has_title && !self.title_seen {
            self.title_seen = true;
            eprintln!("Phase {} title at {ms} ms", self.phase);
        }
        // Enter A, fail, enter B. Verify both directions, then each direction after a failure.
        const ROUTE: [usize; 11] = [0, 1, 2, 0, 2, 1, 2, 0, 1, 2, 2];
        let target = ROUTE[self.phase];
        let matched = committed == self.sites[target]
            && engine.as_deref() == Some(committed.as_str())
            && requested == committed;
        if !self.public && self.phase >= 3 && ms > 8000 && !matched {
            panic!(
                "History phase {}: failed={}, loading={loading}, visible={visible}, address_matches={}, engine_matches={}",
                self.phase,
                tab.qa_failed(),
                requested == self.sites[target],
                engine.as_deref() == Some(self.sites[target].as_str())
            );
        }
        if self.phase > 0 && requested == self.sites[target] && visible && !matched {
            self.previous_visible = true;
        }
        if self.rows.last().is_none_or(|row| {
            row["phase"] != self.phase
                || row["visible"] != visible
                || row["loading"] != loading
                || row["matched"] != matched
                || row["has_title"] != has_title
        }) {
            self.rows.push(json!({"phase":self.phase,"ms":ms,"visible":visible,"loading":loading,"matched":matched,"has_title":has_title,"old":self.previous_visible}));
            eprintln!(
                "Phase {} at {ms}ms: visible={visible} loading={loading} matched={matched} old={}",
                self.phase, self.previous_visible
            );
        }
        if target != 1
            && matched
            && let Some(web) = tab.qa_rendered_page()
        {
            #[cfg(target_os = "macos")]
            if ms / 5000 > self.sampled / 5000 {
                use wry::WebViewExtMacOS;
                let view = web.webview();
                // This probe runs on the WKWebView main thread, in synthetic profiles only.
                let state = unsafe { (view.isLoading(), view.estimatedProgress()) };
                eprintln!("WebKit at {ms}ms: {state:?}");
                self.sampled = ms;
            }
            if self.painted.is_none() {
                if let Some(response) = &self.frame_request {
                    match response.try_recv() {
                        Ok(Some(image)) => {
                            let center = image[(image.width() / 2, image.height() / 2)];
                            let drawn = if self.public {
                                image.pixels.iter().any(|p| p.r() > 220 && p.a() > 220)
                                    && image
                                        .pixels
                                        .iter()
                                        .filter(|p| p.r() < 100 && p.a() > 220)
                                        .count()
                                        > 80
                            } else if target == 0 {
                                center.r() > 155 && center.b() < 100
                            } else {
                                center.b() > 160 && center.r() < 90
                            };
                            if drawn {
                                self.painted = Some(ms);
                                let pixels = image
                                    .pixels
                                    .iter()
                                    .flat_map(|p| p.to_array())
                                    .collect::<Vec<_>>();
                                image::save_buffer(
                                    dir.join(format!("rendered-{}.png", self.phase)),
                                    &pixels,
                                    image.width() as u32,
                                    image.height() as u32,
                                    image::ColorType::Rgba8,
                                )
                                .unwrap();
                                self.rows.push(json!({"phase":self.phase,"painted_ms":ms,"loading":loading,"visible":visible,"matched":matched,"has_title":has_title}));
                                eprintln!(
                                    "Phase {} drawn pixels at {ms}ms, loading={loading}",
                                    self.phase
                                );
                            }
                            self.frame_request = None;
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                        _ => self.frame_request = None,
                    }
                } else {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.frame_request = Some(rx);
                    crate::tab_preview::take(web, move |snapshot| {
                        let _ = tx.send(snapshot);
                    });
                }
            }
        }
        let finished = if target == 1 {
            assert!(
                !visible,
                "A navigation error must not expose the previous page"
            );
            if self.public {
                // Reproduce the user's next Enter after 21s. DNS failure latency is not an acceptance threshold.
                let await_engine = std::env::var_os("CANVASTTY_QA_AWAIT_FAILURE").is_some();
                let advance = if await_engine {
                    tab.qa_failed() && !loading
                } else {
                    ms >= 21_000
                };
                if advance {
                    eprintln!(
                        "Failure status after {ms}ms: failed={} loading={loading}",
                        tab.qa_failed()
                    );
                }
                advance
            } else if ms >= 5500 {
                assert!(
                    tab.qa_failed() && !loading,
                    "The failed address is still shown as loading"
                );
                true
            } else {
                false
            }
        } else if matched && visible && self.painted.is_some() {
            // A user can navigate after first paint, even when a public site still has pending requests.
            let elapsed = now.duration_since(*self.first_visible.get_or_insert(now));
            (!loading && elapsed >= Duration::from_millis(550))
                || (self.public && elapsed >= Duration::from_secs(3))
        } else {
            false
        };
        if finished {
            self.phase += 1;
            if self.phase == ROUTE.len() || (self.public && self.phase == self.sites.len()) {
                let result = json!({"passed":!self.previous_visible,"os":std::env::consts::OS,"public":self.public,"recovered":true,"fully_loaded":!loading,"rows":self.rows});
                std::fs::write(
                    dir.join("navigation.json"),
                    serde_json::to_vec_pretty(&result).unwrap(),
                )
                .unwrap();
                assert!(
                    !self.previous_visible,
                    "Old page was visible under a different submitted URL"
                );
                return true;
            }
            self.start = now;
            self.painted = None;
            self.frame_request = None;
            self.sampled = 0;
            self.first_visible = None;
            self.title_seen = false;
            match self.phase {
                3 | 6 | 7 => {
                    tab.command("browser_back", &json!({})).unwrap();
                }
                4 | 9 => {
                    assert_eq!(
                        tab.command("browser_observe", &json!({})).unwrap()["canGoForward"],
                        true
                    );
                    tab.command("browser_forward", &json!({})).unwrap();
                }
                10 => tab.qa_enter(&self.sites[2].replace("/second", "/redirect")),
                _ => tab.qa_enter(&self.sites[ROUTE[self.phase]]),
            }
        }
        assert!(
            ms < 100_000,
            "Navigation phase {} did not settle",
            self.phase
        );
        ctx.request_repaint_after(Duration::from_millis(80));
        false
    }
}
