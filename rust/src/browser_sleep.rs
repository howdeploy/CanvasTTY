//! Hidden-tab reclamation. Browser history never crosses the native WebView boundary.
use eframe::egui::Context;
use std::time::{Duration, Instant};
use wry::WebView;

pub const FREEZE: Duration = Duration::from_secs(30);
pub const DISCARD: Duration = Duration::from_secs(600);
pub const LIVE_LIMIT: usize = 6;

#[cfg(target_os = "linux")]
type History = webkit2gtk::WebViewSessionState;
#[cfg(target_os = "macos")]
type History = objc2::rc::Retained<objc2::runtime::AnyObject>;

#[derive(Default)]
pub struct Idle {
    pub since: Option<Instant>,
    pub busy: std::cell::Cell<bool>,
    #[cfg(not(windows))]
    probe: Option<(Instant, u64, std::sync::mpsc::Receiver<bool>)>,
    #[cfg(not(windows))]
    history: Option<History>,
    #[cfg(windows)]
    reduced: bool,
    retry: Option<Instant>,
}

impl Idle {
    pub fn reserved(&self) -> bool {
        #[cfg(windows)]
        {
            self.reduced
        }
        #[cfg(not(windows))]
        {
            self.probe.is_some()
        }
    }

    pub fn active(&mut self, web: &WebView) {
        self.since = None;
        self.retry = None;
        #[cfg(not(windows))]
        {
            let _ = web;
            self.probe = None;
        }
        #[cfg(windows)]
        if self.reduced {
            reduce_memory(web, false);
            self.reduced = false;
        }
    }

    // A second navigation or a delayed reply must never authorize discarding a different document.
    pub fn reclaim(&mut self, ctx: &Context, web: &WebView, revision: u64, url: &str) -> bool {
        if self.retry.is_some_and(|when| when > Instant::now()) {
            return false;
        }
        #[cfg(windows)]
        {
            let _ = (ctx, revision, url);
            if !self.reduced {
                self.reduced = reduce_memory(web, true);
                self.retry = Some(Instant::now() + FREEZE);
            }
            // WebView2 has no public history restoration API. Preserve the suspended document.
            false
        }
        #[cfg(not(windows))]
        {
            if let Some((start, index, reply)) = &self.probe {
                let allowed = match reply.try_recv() {
                    Err(std::sync::mpsc::TryRecvError::Empty)
                        if start.elapsed() < Duration::from_secs(2) =>
                    {
                        return false;
                    }
                    Ok(true) => {
                        *index == revision
                            && start.elapsed() < Duration::from_secs(2)
                            && web.url().ok().as_deref() == Some(url)
                    }
                    _ => false,
                };
                self.probe = None;
                if allowed {
                    self.history = capture(web);
                    if self.history.is_some() {
                        self.since = None;
                        return true;
                    }
                }
            } else if web.url().ok().as_deref() == Some(url)
                && let Some(rx) = crate::page::idle_probe(web, ctx)
            {
                self.probe = Some((Instant::now(), revision, rx));
                ctx.request_repaint_after(Duration::from_secs(2));
                return false;
            }
            self.retry = Some(Instant::now() + FREEZE);
            ctx.request_repaint_after(FREEZE);
            false
        }
    }

    #[cfg(not(windows))]
    pub fn saved(&self) -> bool {
        self.history.is_some()
    }

    #[cfg(not(windows))]
    pub fn restore(&mut self, web: &WebView, expected: &str) -> bool {
        self.history
            .take()
            .is_some_and(|history| restore(web, history, expected))
    }
}

#[cfg(target_os = "linux")]
fn capture(web: &WebView) -> Option<History> {
    use webkit2gtk::WebViewExt;
    use wry::WebViewExtUnix;
    web.webview().session_state()
}

#[cfg(target_os = "linux")]
fn restore(web: &WebView, history: History, expected: &str) -> bool {
    use webkit2gtk::{BackForwardListExt, BackForwardListItemExt, WebViewExt};
    use wry::WebViewExtUnix;
    let view = web.webview();
    view.restore_session_state(&history);
    let Some(item) = view
        .back_forward_list()
        .and_then(|list| list.current_item())
    else {
        return false;
    };
    if item.uri().as_deref() != Some(expected) {
        return false;
    }
    view.go_to_back_forward_list_item(&item);
    true
}

#[cfg(target_os = "macos")]
fn capture(web: &WebView) -> Option<History> {
    use wry::WebViewExtMacOS;
    if objc2::available!(macos = 11.0) {
        // This retained state comes directly from WKWebView on the main thread.
        unsafe { web.webview().interactionState() }
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn restore(web: &WebView, history: History, _: &str) -> bool {
    use wry::WebViewExtMacOS;
    if objc2::available!(macos = 11.0) {
        // Only round-trip WKWebView's own opaque state within this process and profile.
        unsafe { web.webview().setInteractionState(Some(&history)) };
        true
    } else {
        false
    }
}

#[cfg(windows)]
fn reduce_memory(web: &WebView, reduce: bool) -> bool {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW as LOW,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL as NORMAL, ICoreWebView2_19,
    };
    use windows::core::Interface;
    use wry::WebViewExtWindows;
    // Accessed only on the UI apartment that owns the WebView.
    web.webview()
        .cast::<ICoreWebView2_19>()
        .is_ok_and(|view| unsafe {
            view.SetMemoryUsageTargetLevel(if reduce { LOW } else { NORMAL })
                .is_ok()
        })
}

#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore = "requires an isolated GTK display and WebKitGTK"]
fn native_restore_keeps_webkit_history_and_never_discards_forms() {
    if crate::embedded::separate_gtk_test(concat!(
        module_path!(),
        "::native_restore_keeps_webkit_history_and_never_discards_forms"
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
                "/form" => "<input type=password><textarea>not saved</textarea>",
                "/editor" => "<div contenteditable>Draft</div>",
                "/unload" => "<body onbeforeunload=''>Unsaved</body>",
                _ => "<article>Read only</article>",
            };
            let _ =
                req.respond(tiny_http::Response::from_string(page).with_header(
                    tiny_http::Header::from_bytes("Content-Type", "text/html").unwrap(),
                ));
        }
    });
    gtk::init().unwrap();
    let ctx = Context::default();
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
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let loaded = |w: &WebView, url: &str| {
        pump(&mut || !w.webview().is_loading() && w.url().ok().as_deref() == Some(url));
    };
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    let new = || {
        WebViewBuilder::new()
            .with_incognito(true)
            .build_gtk(&window)
            .unwrap()
    };
    let web = new();
    window.show_all();
    for suffix in ["/form", "/editor", "/unload"] {
        let url = format!("{base}{suffix}");
        web.load_url(&url).unwrap();
        loaded(&web, &url);
        let mut idle = Idle::default();
        assert!(!idle.reclaim(&ctx, &web, 0, &url));
        pump(&mut || {
            assert!(!idle.reclaim(&ctx, &web, 0, &url));
            idle.probe.is_none()
        });
        assert!(!idle.saved());
    }
    let first = format!("{base}/first");
    let second = format!("{base}/second");
    for url in [&first, &second] {
        web.load_url(url).unwrap();
        loaded(&web, url);
    }
    let mut idle = Idle::default();
    pump(&mut || idle.reclaim(&ctx, &web, 1, &second));
    assert!(idle.saved());
    drop(web);
    let restored = new();
    assert!(idle.restore(&restored, &second));
    loaded(&restored, &second);
    assert!(restored.can_go_back().unwrap());
    restored.go_back().unwrap();
    loaded(&restored, &first);
    assert!(restored.can_go_forward().unwrap());
    // Finish WebKit teardown on this GTK thread before the isolated test exits.
    drop(restored);
    window.close();
    pump(&mut || !window.is_visible());
    for _ in 0..64 {
        if !gtk::events_pending() {
            break;
        }
        gtk::main_iteration_do(false);
    }
}
