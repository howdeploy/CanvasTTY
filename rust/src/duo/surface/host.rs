//! Capture only a host-selected WebView. Never capture an application/screen or synthesize OS input.
use super::*;
use std::sync::mpsc::{self, Receiver};
const UNAVAILABLE: &str = "Duo page is unavailable";
const INTERVAL: Duration = Duration::from_millis(300);

#[derive(PartialEq)]
struct Page {
    alias: Option<String>,
    card: u64,
    tab: u64,
    revision: u64,
    address: String,
}
impl Page {
    fn selected(w: &Workspace, sites: &[String]) -> Option<Self> {
        let c = w.cards.iter().find(|c| c.kind == crate::BROWSER)?;
        let (tab, revision, address) = c.browser.duo_document()?;
        sites
            .contains(&crate::browser::public_url(&address))
            .then_some(Self {
                alias: c.browser.duo_alias(),
                card: c.id,
                tab,
                revision,
                address,
            })
    }
}

struct Permission {
    page: Page,
    id: String,
    until: Instant,
    input: bool,
    down: Option<[f64; 2]>,
    selected: Option<[f64; 2]>,
    last_frame: Option<Instant>,
    stamp: Option<String>,
}
impl Permission {
    fn current(&self, w: &Workspace, sites: &[String]) -> bool {
        Instant::now() < self.until && Page::selected(w, sites).as_ref() == Some(&self.page)
    }
    fn web<'a>(&self, w: &'a Workspace) -> Option<&'a wry::WebView> {
        w.cards
            .iter()
            .find(|c| c.id == self.page.card)?
            .browser
            .duo_web()
    }
    fn approve(page: Page) -> Option<Self> {
        let id = match &page.alias {
            Some(id) => id.clone(),
            None => crate::pairing::id(16).ok()?,
        };
        Some(Self {
            page,
            id,
            until: Instant::now() + Duration::from_secs(300),
            input: false,
            down: None,
            selected: None,
            last_frame: None,
            stamp: None,
        })
    }
    fn events(&mut self, args: &Value, manage: bool) -> Option<Value> {
        if !manage
            || !self.input
            || args[0] != self.id
            || args.as_array()?.len() != 2
            || self.stamp.is_none()
            || self
                .last_frame
                .is_none_or(|t| t.elapsed() > Duration::from_secs(4))
        {
            return None;
        }
        let list = args[1]
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 32)?;
        let mut down = self.down;
        let mut selected = self.selected;
        let mut events = Vec::new();
        // Project onto the protocol fields. Never pass arbitrary guest commands to the DOM.
        for event in list {
            if event
                .get("modifiers")
                .is_some_and(|v| v.as_array().is_none_or(|a| !a.is_empty()))
            {
                return None;
            }
            let kind = event["type"].as_str()?;
            let safe = match kind {
                "release" => {
                    down = None;
                    selected = None;
                    json!({"type":kind})
                }
                "text" => {
                    let [x, y] = selected?;
                    let text = event["text"].as_str().filter(|s| {
                        !s.is_empty()
                            && s.encode_utf16().count() <= 4096
                            && !s
                                .chars()
                                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
                    })?;
                    json!({"type":kind,"text":text,"x":x,"y":y})
                }
                "keyDown" | "keyUp" => {
                    let [x, y] = selected?;
                    let key = event["key"].as_str().filter(|k| KEYS.contains(k))?;
                    json!({"type":kind,"key":key,"x":x,"y":y})
                }
                "mouseWheel" | "mouseDown" | "mouseUp" | "mouseMove" => {
                    let fraction = |v: &Value| v.as_f64().filter(|f| (0.0..=1.0).contains(f));
                    let at = [fraction(&event["x"])?, fraction(&event["y"])?];
                    let mut op = json!({"type":kind,"x":at[0],"y":at[1]});
                    if kind == "mouseWheel" {
                        selected = None;
                        for name in ["deltaX", "deltaY"] {
                            op[name] = json!(event[name].as_f64().filter(|n| n.abs() <= 2000.)?);
                        }
                    } else {
                        if event.get("button").is_some_and(|v| v != "left")
                            || event
                                .get("buttons")
                                .is_some_and(|v| !matches!(v.as_u64(), Some(0 | 1)))
                            || event.get("clickCount").is_some_and(|v| v != 1)
                        {
                            return None;
                        }
                        if kind == "mouseDown" {
                            down = Some(at);
                            selected = None
                        }
                        if kind == "mouseUp" {
                            let from = down.take()?;
                            if (0..2).any(|i| (at[i] - from[i]).abs() > 0.025) {
                                return None;
                            }
                            selected = Some(at);
                        }
                    }
                    op
                }
                _ => return None,
            };
            events.push(safe);
        }
        self.down = down;
        self.selected = selected;
        Some(Value::Array(events))
    }
}

enum Phase {
    Inspect(Receiver<Option<String>>),
    Encode(Receiver<Option<String>>),
    Verify(Receiver<Option<String>>, String),
    Input(Receiver<Option<String>>),
}
struct Pending {
    req: lan::Request,
    base: Value,
    phase: Phase,
}
impl Pending {
    fn fail(self) {
        let _ = self.req.reply.try_send(Err(UNAVAILABLE.into()));
    }
    fn reply(mut self, result: Value) {
        self.base["result"] = json!({"value":result});
        let _ = self.req.reply.try_send(Ok(self.base));
    }
}

#[derive(Default)]
pub(in crate::duo) struct Host {
    permission: Option<Permission>,
    pending: Option<Pending>,
}
impl Host {
    pub(in crate::duo) fn revoke(&mut self) {
        self.permission = None;
        if let Some(pending) = self.pending.take() {
            pending.fail()
        }
    }
    pub(in crate::duo) fn revoke_input(&mut self) {
        if let Some(p) = &mut self.permission {
            p.input = false;
            p.down = None;
            p.selected = None;
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|p| matches!(p.phase, Phase::Input(_)))
        {
            self.pending.take().unwrap().fail()
        }
    }
    pub(in crate::duo) fn controls(
        &mut self,
        ui: &mut Ui,
        w: &Workspace,
        sites: &[String],
        manage: bool,
        l: usize,
        accent: Color32,
    ) {
        if let Some(p) = &mut self.permission {
            if !p.current(w, sites) {
                self.revoke();
                return;
            }
            let left = p.until.saturating_duration_since(Instant::now()).as_secs();
            ui.label(format!(
                "{} · {left} {}",
                ["Показ страницы", "Sharing page"][l],
                ["с", "s"][l]
            ));
            if manage
                && crate::controls::check(
                    ui,
                    &mut p.input,
                    [
                        "Разрешить гостю нажимать и вводить текст на странице",
                        "Allow guest clicks and typing on this page",
                    ][l],
                    accent,
                )
                && !p.input
            {
                self.revoke_input()
            }
            if ui
                .button(["Остановить показ страницы", "Stop sharing the page"][l])
                .clicked()
            {
                self.revoke()
            }
        } else if let Some(page) = Page::selected(w, sites) {
            ui.label(format!(
                "{} · {}",
                ["Активная вкладка", "Active tab"][l],
                crate::browser::public_url(&page.address)
            ));
            ui.weak(["Гость увидит содержимое этой страницы. Не показывайте личные данные. Переход или смена вкладки остановит показ.","The guest will see the contents of this page. Keep personal information private. Navigating or switching tabs stops sharing."][l]);
            if ui
                .button(
                    [
                        "Показывать страницу 5 минут",
                        "Share this page for 5 minutes",
                    ][l],
                )
                .clicked()
            {
                self.permission = Permission::approve(page);
            }
        }
    }
    pub(in crate::duo) fn decorate(&self, scope: &mut Value, w: &Workspace, sites: &[String]) {
        scope["duoFrameAvailable"] = json!(false);
        scope["duoInputAllowed"] = json!(false);
        if let Some(p) = self.permission.as_ref().filter(|p| p.current(w, sites))
            && let Some(tab) = scope["tabs"].as_array_mut().and_then(|a| {
                a.iter_mut().find(|v| {
                    v["url"] == crate::browser::public_url(&p.page.address)
                        && p.page.alias.as_ref().is_none_or(|id| v["id"] == *id)
                })
            })
        {
            tab["id"] = json!(p.id);
            scope["activeTabId"] = json!(p.id);
            scope["duoFrameAvailable"] = json!(true);
            scope["duoInputAllowed"] = json!(p.input);
        }
    }
    pub(in crate::duo) fn request(
        &mut self,
        w: &Workspace,
        sites: &[String],
        ctx: &Context,
        grant: Option<Instant>,
        req: lan::Request,
        base: Value,
    ) {
        let start = (|| {
            if self.pending.is_some() || Instant::now() >= req.until {
                return None;
            }
            let p = self.permission.as_mut().filter(|p| p.current(w, sites))?;
            let web = p.web(w)?;
            let args = &req.command["args"];
            match req.command["channel"].as_str()? {
                "browser-frame"
                    if args.as_array()?.is_empty()
                        && p.last_frame.is_none_or(|at| at.elapsed() >= INTERVAL) =>
                {
                    Some(Phase::Inspect(
                        crate::page::duo_page(
                            web,
                            ctx,
                            &p.page.address,
                            p.stamp.as_deref(),
                            &json!([]),
                            req.until.min(p.until),
                        )
                        .ok()?,
                    ))
                }
                "browser-input" => {
                    let until = grant?.min(req.until).min(p.until);
                    let events = p.events(args, Instant::now() < until)?;
                    Some(Phase::Input(
                        crate::page::duo_page(
                            web,
                            ctx,
                            &p.page.address,
                            p.stamp.as_deref(),
                            &events,
                            until,
                        )
                        .ok()?,
                    ))
                }
                _ => None,
            }
        })();
        if let Some(phase) = start {
            self.pending = Some(Pending { req, base, phase });
            ctx.request_repaint_after(Duration::from_millis(40));
        } else {
            let _ = req.reply.try_send(Err(UNAVAILABLE.into()));
        }
    }
    pub(in crate::duo) fn tick(
        &mut self,
        w: &Workspace,
        sites: &[String],
        ctx: &Context,
        manage: bool,
    ) {
        if !manage {
            self.revoke_input()
        }
        let Some(p) = &mut self.permission else {
            return;
        };
        if !p.current(w, sites) {
            self.revoke();
            return;
        }
        ctx.request_repaint_after(Duration::from_secs(1));
        let Some(mut pending) = self.pending.take() else {
            return;
        };
        let Some(web) = p.web(w).filter(|_| Instant::now() < pending.req.until) else {
            pending.fail();
            self.revoke();
            return;
        };
        let rx = match &pending.phase {
            Phase::Inspect(rx) | Phase::Encode(rx) | Phase::Verify(rx, _) | Phase::Input(rx) => rx,
        };
        let data = match rx.try_recv() {
            Ok(Some(value)) => value,
            Err(TryRecvError::Empty) => {
                self.pending = Some(pending);
                ctx.request_repaint_after(Duration::from_millis(40));
                return;
            }
            _ => {
                pending.fail();
                self.revoke();
                return;
            }
        };
        if !matches!(pending.phase, Phase::Encode(_))
            && p.stamp.as_ref().is_some_and(|expected| expected != &data)
        {
            pending.fail();
            self.revoke();
            return;
        }
        match &mut pending.phase {
            Phase::Input(_) => {
                if manage && p.input {
                    pending.reply(Value::Null)
                } else {
                    pending.fail()
                }
                return;
            }
            Phase::Inspect(_) => {
                p.stamp = Some(data);
                let (tx, rx) = mpsc::sync_channel(1);
                let repaint = ctx.clone();
                crate::tab_preview::take(web, move |frame| {
                    std::thread::spawn(move || {
                        let encoded = crate::page::screenshot(frame)
                            .ok()
                            .and_then(|v| v["image"].as_str().map(str::to_owned));
                        let _ = tx.try_send(encoded);
                        repaint.request_repaint();
                    });
                });
                pending.phase = Phase::Encode(rx);
            }
            Phase::Encode(_) => {
                let Ok(next) = crate::page::duo_page(
                    web,
                    ctx,
                    &p.page.address,
                    p.stamp.as_deref(),
                    &json!([]),
                    pending.req.until.min(p.until),
                ) else {
                    pending.fail();
                    self.revoke();
                    return;
                };
                pending.phase = Phase::Verify(next, data);
            }
            Phase::Verify(_, image) => {
                let result = json!({"tabId":p.id,"image":format!("{PREFIX}{image}")});
                p.last_frame = Some(Instant::now());
                pending.reply(result);
                return;
            }
        }
        self.pending = Some(pending);
        ctx.request_repaint_after(Duration::from_millis(40));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn grant() -> Permission {
        Permission::approve(Page {
            alias: None,
            card: 3,
            tab: 17,
            revision: 1,
            address: "https://example.invalid/".into(),
        })
        .unwrap()
    }
    #[test]
    fn input_requires_fresh_frame_target_authority_and_a_complete_valid_batch() {
        let mut p = grant();
        let id = p.id.clone();
        let click = json!([id,[{"type":"mouseDown","button":"left","x":0.2,"y":0.3},{"type":"mouseUp","x":0.2,"y":0.3}]]);
        assert!(p.events(&click, true).is_none());
        p.input = true;
        assert!(p.events(&click, true).is_none());
        p.last_frame = Some(Instant::now());
        p.stamp = Some("0420000000000001".into());
        assert!(p.events(&click, false).is_none());
        let text =
            json!([id,[{"type":"text","text":"hello","unrecognized":"must not cross the bridge"}]]);
        assert!(p.events(&text, true).is_none());
        assert!(p.events(&json!(["wrong", click[1]]), true).is_none());
        let mut invalid = click.clone();
        invalid[1][1]["x"] = json!(-1);
        assert!(p.events(&invalid, true).is_none());
        assert!(p.down.is_none());
        assert!(p.events(&json!([id, [click[1][1]]]), true).is_none());
        assert_eq!(p.events(&click, true).unwrap().as_array().unwrap().len(), 2);
        assert_eq!(
            p.events(&text, true).unwrap(),
            json!([{"type":"text","text":"hello","x":0.2,"y":0.3}])
        );
        for event in [
            json!({"type":"mouseMove","x":0.5,"y":1.5}),
            json!({"type":"mouseWheel","x":0.1,"y":0.4,"deltaX":2001,"deltaY":0}),
            json!({"type":"keyDown","key":"F12"}),
            json!({"type":"keyDown","key":"Enter","modifiers":["control"]}),
            json!({"type":"text","text":"😅".repeat(2049)}),
            json!({"type":"script"}),
        ] {
            assert!(p.events(&json!([id, [event]]), true).is_none())
        }
        assert!(
            p.events(&json!([id, vec![json!({"type":"release"}); 33]]), true)
                .is_none()
        );
        p.events(&json!([id,[{"type":"release"}]]), true).unwrap();
        assert!(p.events(&text, true).is_none());
        p.last_frame = Some(Instant::now() - Duration::from_secs(5));
        assert!(p.events(&click, true).is_none());
    }
    #[test]
    fn missing_or_replaced_webview_cancels_pending_frames_and_input() {
        let mut host = Host::default();
        let mut meta = json!({"tabs":[{"id":"site-0","url":"https://example.invalid"}]});
        let w = Workspace::default();
        let ctx = Context::default();
        let sites = vec!["https://example.invalid".into()];
        host.decorate(&mut meta, &w, &sites);
        assert_eq!(meta["duoFrameAvailable"], false);
        let (tx, rx) = mpsc::sync_channel(1);
        let request = || lan::Request {
            command: json!({"action":"resource","channel":"browser-frame","args":[]}),
            until: Instant::now() + Duration::from_secs(1),
            reply: tx.clone(),
        };
        host.request(&w, &sites, &ctx, None, request(), json!({}));
        assert!(rx.try_recv().unwrap().is_err());
        host.permission = Some(grant());
        let (_tx, marker) = mpsc::sync_channel(1);
        host.pending = Some(Pending {
            req: request(),
            base: Value::Null,
            phase: Phase::Verify(marker, "not-shared".into()),
        });
        host.tick(&w, &sites, &ctx, true);
        assert!(host.permission.is_none());
        assert!(rx.try_recv().unwrap().is_err());
        host.permission = Some(grant());
        host.permission.as_mut().unwrap().input = true;
        let (_tx, marker) = mpsc::sync_channel(1);
        host.pending = Some(Pending {
            req: request(),
            base: Value::Null,
            phase: Phase::Input(marker),
        });
        host.revoke_input();
        assert!(rx.try_recv().unwrap().is_err());
        assert!(!host.permission.unwrap().input)
    }
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires isolated WebKitGTK under Xvfb"]
    fn native_duo_page_accepts_only_the_approved_document() {
        if crate::embedded::separate_gtk_test(concat!(
            module_path!(),
            "::native_duo_page_accepts_only_the_approved_document"
        )) {
            return;
        }
        use gtk::prelude::*;
        use webkit2gtk::WebViewExt;
        use wry::{WebViewBuilder, WebViewBuilderExtUnix, WebViewExtUnix};
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr());
        std::thread::spawn(move || {
            while let Ok(Some(req)) = server.recv_timeout(Duration::from_secs(8)) {
                let page = match req.url() {
                    "/file" => "<input type=file>",
                    "/auth" => "<input type=password>",
                    "/frame" => "<iframe></iframe>",
                    "/sensitive" => "<textarea name=secret></textarea>",
                    "/username" => "<input name=login>",
                    "/two" => {
                        "<style>textarea{position:fixed;top:0;left:0;width:45%;height:100%}textarea+textarea{left:50%}</style><textarea></textarea><textarea></textarea>"
                    }
                    "/dialog" => "<dialog open>no</dialog>",
                    _ => {
                        "<style>textarea{position:fixed;inset:0;width:100%;height:100%;font-size:32px}</style><textarea></textarea>"
                    }
                };
                let _ = req.respond(tiny_http::Response::from_string(page).with_header(
                    tiny_http::Header::from_bytes("Content-Type", "text/html").unwrap(),
                ));
            }
        });
        gtk::init().unwrap();
        let ctx = Context::default();
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_decorated(false);
        window.set_default_size(600, 360);
        let web = WebViewBuilder::new()
            .with_incognito(true)
            .build_gtk(&window)
            .unwrap();
        window.show_all();
        let pump = |condition: &mut dyn FnMut() -> bool| {
            let start = Instant::now();
            while !condition() {
                assert!(start.elapsed() < Duration::from_secs(8), "WebKit timed out");
                for _ in 0..16 {
                    if !gtk::events_pending() {
                        break;
                    }
                    gtk::main_iteration_do(false);
                }
                std::thread::sleep(Duration::from_millis(8));
            }
        };
        let open = |suffix: &str| {
            let url = format!("{base}{suffix}");
            web.load_url(&url).unwrap();
            pump(&mut || !web.webview().is_loading() && web.url().ok().as_deref() == Some(&url));
            url
        };
        let run = |url: &str, stamp: Option<&str>, events: &Value, valid: bool| {
            let deadline = if valid {
                Instant::now() + Duration::from_secs(4)
            } else {
                Instant::now()
            };
            let rx = crate::page::duo_page(&web, &ctx, url, stamp, events, deadline).unwrap();
            let mut answer = None;
            pump(&mut || {
                answer = rx.try_recv().ok();
                answer.is_some()
            });
            answer.unwrap()
        };
        let safe = open("/text");
        let marker = run(&safe, None, &json!([]), true).expect("approved page");
        let type_text = json!([{"type":"mouseDown","x":0.5,"y":0.5},{"type":"mouseUp","x":0.5,"y":0.5},
            {"type":"text","text":"Duo 🐈","x":0.5,"y":0.5},{"type":"keyDown","key":"Backspace","x":0.5,"y":0.5},{"type":"text","text":"✓","x":0.5,"y":0.5}]);
        assert!(run(&safe, None, &type_text, true).is_none());
        assert!(run(&safe, Some(&marker), &type_text, false).is_none());
        assert_eq!(
            run(&safe, Some(&marker), &type_text, true),
            Some(marker.clone())
        );
        assert!(run(&format!("{base}/other"), Some(&marker), &type_text, true).is_none());
        let (tx, rx) = mpsc::sync_channel(1);
        crate::tab_preview::take(&web, move |image| {
            let _ = tx.try_send(image);
        });
        let mut image = None;
        pump(&mut || {
            image = rx.try_recv().ok();
            image.is_some()
        });
        let jpg = crate::page::screenshot(image.unwrap()).unwrap();
        let frame =
            json!({"tabId":"local","image":format!("{PREFIX}{}",jpg["image"].as_str().unwrap())});
        let decoded = decode(&frame, "local").unwrap();
        assert!(decoded.size[0] >= 300 && decoded.size[1] > 100);
        assert!(decoded.pixels.iter().filter(|p| p.r() < 100).count() > 100);
        let split = open("/two");
        let current = run(&split, None, &json!([]), true).unwrap();
        let focus =
            |x: f64| json!([{"type":"mouseDown","x":x,"y":0.5},{"type":"mouseUp","x":x,"y":0.5}]);
        let text = json!([{"type":"text","text":"ok","x":0.2,"y":0.5}]);
        assert!(run(&split, Some(&current), &focus(0.2), true).is_some());
        assert!(run(&split, Some(&current), &text, true).is_some());
        assert!(run(&split, Some(&current), &focus(0.7), true).is_some());
        assert!(run(&split, Some(&current), &text, true).is_none());
        for suffix in [
            "/file",
            "/auth",
            "/frame",
            "/sensitive",
            "/dialog",
            "/username",
        ] {
            let page = open(suffix);
            assert!(run(&page, None, &json!([]), true).is_none(), "{suffix}");
        }
        let same_address = open("/text");
        assert!(run(&same_address, Some(&marker), &type_text, true).is_none());
        assert_ne!(run(&same_address, None, &json!([]), true), Some(marker));

        // Exercise the actual authenticated host/guest link without resolving a domain.
        let address = "https://duo.invalid/fixture";
        web.webview().load_html("<style>textarea{position:fixed;inset:0;width:100%;height:100%;font-size:32px}</style><textarea></textarea>",Some(address));
        pump(&mut || !web.webview().is_loading() && web.url().ok().as_deref() == Some(address));
        let mut w = Workspace::default();
        w.add(crate::BROWSER, &ctx).unwrap();
        w.cards[0].browser.attach_duo_fixture(web);
        let mut visitor = Workspace::default();
        let (link, invite) = lan::host(&ctx, "127.0.0.1".parse().unwrap()).unwrap();
        let mut host = Duo {
            host: true,
            link: Some(link),
            ..Default::default()
        };
        let mut guest = Duo {
            link: Some(lan::join(&ctx, &invite).unwrap()),
            ..Default::default()
        };
        let mut exchange = |host: &mut Duo,
                            guest: &mut Duo,
                            w: &mut Workspace,
                            condition: fn(&Duo, &Duo) -> bool| {
            pump(&mut || {
                host.process(w, &ctx, &[]);
                guest.process(&mut visitor, &ctx, &[]);
                assert!(
                    host.live() && guest.live(),
                    "{} · {}",
                    host.message,
                    guest.message
                );
                condition(host, guest)
            });
        };
        exchange(&mut host, &mut guest, &mut w, |a, b| {
            a.connected && b.connected
        });
        assert!(!guest.approved && guest.share.surface.id.is_empty());
        host.approved = true;
        host.grant(true);
        host.share.resources.sites = vec!["https://duo.invalid".into()];
        exchange(&mut host, &mut guest, &mut w, |_, b| {
            b.allowed && !b.share.resources.guest.is_empty()
        });
        assert!(guest.share.surface.id.is_empty());
        let page = Page::selected(&w, &host.share.resources.sites).unwrap();
        host.share.resources.screen.permission = Permission::approve(page);
        exchange(&mut host, &mut guest, &mut w, |_, b| {
            !b.share.surface.id.is_empty()
        });
        assert!(!guest.share.surface.view && !guest.share.surface.can_input);
        guest.share.surface.view = true;
        guest.share.surface.poll(guest.link.as_ref().unwrap(), &ctx);
        exchange(&mut host, &mut guest, &mut w, |_, b| {
            b.share.surface.pending.is_none()
        });
        assert!(guest.share.surface.fresh.is_some());
        host.share
            .resources
            .screen
            .permission
            .as_mut()
            .unwrap()
            .input = true;
        exchange(&mut host, &mut guest, &mut w, |_, b| {
            b.share.surface.can_input
        });
        guest.share.surface.input = true;
        guest.share.surface.send(
            guest.link.as_ref().unwrap(),
            vec![
                json!({"type":"mouseDown","x":0.5,"y":0.5}),
                json!({"type":"mouseUp","x":0.5,"y":0.5}),
                json!({"type":"text","text":"test input"}),
            ],
            guest.grant,
        );
        exchange(&mut host, &mut guest, &mut w, |a, _| {
            a.share
                .resources
                .screen
                .permission
                .as_ref()
                .is_some_and(|p| p.selected.is_some())
                && a.share.resources.screen.pending.is_none()
        });
        host.grant(false);
        exchange(&mut host, &mut guest, &mut w, |_, b| !b.allowed);
        assert!(!guest.share.surface.input);
        let browser = &mut w.cards[0].browser;
        browser.restore(&["https://other.invalid/".into()]);
        browser.restore_active(Some(browser.tab_count() - 1));
        exchange(&mut host, &mut guest, &mut w, |a, b| {
            a.share.resources.screen.permission.is_none() && b.share.surface.id.is_empty()
        });
        assert!(!guest.share.surface.view && guest.share.surface.fresh.is_none());
    }
}
