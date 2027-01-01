use eframe::egui::*;
use url::Url;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[path = "browser_duo.rs"]
pub(crate) mod duo;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[path = "browser_engine.rs"]
pub(crate) mod engine;
#[cfg(any(windows, all(target_os = "linux", feature = "linux-webkit")))]
#[path = "browser_shortcuts.rs"]
mod shortcuts;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[path = "browser_sleep.rs"]
mod sleep;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
#[path = "browser_storage.rs"]
pub(crate) mod storage;

#[cfg(any(windows, test))]
#[path = "browser_history.rs"]
mod history;
const MAX_TABS: usize = 24;
#[cfg(any(test, not(target_os = "linux"), feature = "linux-webkit"))]
const DEFAULT_URL: &str = "https://duckduckgo.com/";
#[cfg(feature = "visual-tests")]
pub static DOM_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn address(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 2048 || value.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(value)
        .or_else(|_| Url::parse(&format!("https://{value}")))
        .ok()?;
    permitted(url).map(Into::into)
}

fn navigation_url(value: &str) -> Option<Url> {
    if value.len() > 2048 || value.chars().any(char::is_control) {
        return None;
    }
    permitted(Url::parse(value).ok()?)
}

#[cfg(any(windows, target_os = "macos", test))]
pub(crate) fn same_permission_origin(page: &str, requester: &str) -> bool {
    navigation_url(page)
        .zip(navigation_url(requester))
        .is_some_and(|(page, request)| page.origin() == request.origin())
}

fn permitted(url: Url) -> Option<Url> {
    (matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.password().is_none()
        && url.username().is_empty()
        && url.as_str().len() <= 2048)
        .then_some(url)
}
pub(crate) fn restorable(value: &str) -> Option<String> {
    let mut url = navigation_url(value)?;
    url.set_query(None);
    url.set_fragment(None);
    Some(url.into())
}

fn legacy_tabs(dir: &std::path::Path) -> (Vec<String>, Option<usize>) {
    use std::io::Read;
    let mut urls = Vec::new();
    let mut active = None;
    let Some(source) = std::fs::File::open(dir.join("browser-state.json"))
        .ok()
        .and_then(|file| serde_json::from_reader::<_, Value>(file.take(512 * 1024)).ok())
        .filter(|state| state["version"] == 1)
    else {
        return (urls, active);
    };
    let mut ids = std::collections::HashSet::new();
    for tab in source["tabs"]
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_TABS)
    {
        let Some(id) = tab["id"].as_str() else {
            continue;
        };
        let Some(url) = tab["url"].as_str().and_then(restorable) else {
            continue;
        };
        if !(1..=128).contains(&id.len())
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || !ids.insert(id)
        {
            continue;
        }
        if source["activeTabId"] == id {
            active = Some(urls.len());
        }
        urls.push(url);
    }
    (urls, active)
}

pub fn inherit(w: &mut crate::workspace::Workspace, dir: &std::path::Path, bounds: &Value) {
    use crate::workspace::BROWSER;
    if w.prefs["browserRestoreTabs"] == false
        || w.parked_browser.is_some()
        || w.cards.iter().any(|c| c.kind == BROWSER)
    {
        return;
    }
    let (urls, active) = legacy_tabs(dir);
    import_tabs(w, bounds, urls, active);
}
pub(crate) fn import_tabs(
    w: &mut crate::workspace::Workspace,
    bounds: &Value,
    urls: Vec<String>,
    active: Option<usize>,
) {
    use crate::workspace::BROWSER;
    let urls = urls
        .iter()
        .filter_map(|s| restorable(s))
        .take(MAX_TABS)
        .collect::<Vec<_>>();
    let pos = &bounds["position"];
    let size = &bounds["size"];
    let geometry = (
        pos["x"].as_f64(),
        pos["y"].as_f64(),
        size["width"].as_f64(),
        size["height"].as_f64(),
    );
    if urls.is_empty() && !matches!(geometry, (Some(_), Some(_), Some(_), Some(_))) {
        return;
    }
    let Some(id) = w.add(BROWSER, &Context::default()) else {
        return;
    };
    let card = w.cards.last_mut().unwrap();
    card.urls = urls;
    card.active_tab = active;
    card.browser.restore(&card.urls);
    card.browser.restore_active(active);
    if let (Some(x), Some(y), Some(width), Some(height)) = geometry {
        card.xy = [x, y].map(|n| n.clamp(-1e6, 1e6) as f32);
        card.wh = [
            width.clamp(560., 1600.) as f32,
            height.clamp(380., 1100.) as f32,
        ];
    } else {
        w.hide_browser(id);
    }
}

#[cfg(any(test, not(target_os = "linux"), feature = "linux-webkit"))]
fn human_address(value: &str) -> Option<String> {
    let input = value.trim();
    if input.len() > 2048 || input.chars().any(char::is_control) {
        return None;
    }
    if input.is_empty() {
        return Some(DEFAULT_URL.into());
    }
    if input.contains("://") {
        return address(input);
    }
    if !input.contains(char::is_whitespace) {
        let host = input.split(['/', '?', '#']).next()?;
        if host.contains('@') {
            return None;
        }
        if let Ok(url) = Url::parse(&format!("http://{input}")) {
            let local = matches!(
                url.host_str(),
                Some("localhost" | "localhost." | "127.0.0.1" | "[::1]")
            );
            if local {
                return address(url.as_str());
            }
            if host.contains('.') {
                return address(&format!("https://{input}"));
            }
        }
        if host.contains(':') {
            return None;
        }
    }
    let mut search = Url::parse(DEFAULT_URL).ok()?;
    search.query_pairs_mut().append_pair("q", input);
    address(search.as_str())
}

#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod native {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };
    use wry::raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
    use wry::{NewWindowResponse, PermissionKind as Kind, PermissionResponse, WebContext};
    static PAUSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    static FPS: AtomicU32 = AtomicU32::new(30);
    use std::sync::{Arc, LazyLock, RwLock};
    static GRANTS: LazyLock<RwLock<std::collections::BTreeMap<String, u16>>> =
        LazyLock::new(Default::default);
    const SUPPORTED: &[(Kind, &str)] = &[
        (Kind::Camera, "camera"),
        (Kind::Microphone, "microphone"),
        #[cfg(not(target_os = "macos"))]
        (Kind::Geolocation, "geolocation"),
        #[cfg(not(target_os = "macos"))]
        (Kind::Notifications, "notifications"),
        #[cfg(windows)]
        (Kind::ClipboardRead, "clipboard-read"),
        #[cfg(target_os = "linux")]
        (Kind::PointerLock, "pointerLock"),
        #[cfg(windows)]
        (Kind::Midi, "midiSysex"),
        #[cfg(windows)]
        (Kind::WindowManagement, "window-management"),
    ];
    pub fn supports(k: &str) -> bool {
        SUPPORTED.iter().any(|v| v.1 == k)
    }
    fn mask(grants: &Value) -> u16 {
        SUPPORTED
            .iter()
            .enumerate()
            .fold(0, |bits, (i, (_, name))| {
                if grants
                    .as_array()
                    .is_some_and(|a| a.iter().any(|s| s == *name))
                {
                    bits | (1 << i)
                } else {
                    bits
                }
            })
    }
    pub fn policy(prefs: &serde_json::Value) {
        PAUSE.store(prefs["browserPauseHiddenTabs"] != false, Ordering::Relaxed);
        FPS.store(
            prefs["browserOverlapSnapshotFps"]
                .as_u64()
                .unwrap_or(30)
                .min(30) as u32,
            Ordering::Relaxed,
        );
        if let Ok(mut rules) = GRANTS.write() {
            rules.clear();
            if let Some(origins) = prefs["browserSitePermissions"].as_object() {
                for (origin, grants) in origins.iter().take(256) {
                    if public_url(origin) == *origin && !origin.is_empty() && mask(grants) != 0 {
                        rules.insert(origin.clone(), mask(grants));
                    }
                }
            }
        }
    }
    fn permission(k: Kind, origin: &str) -> PermissionResponse {
        let Some(i) = SUPPORTED.iter().position(|v| v.0 == k) else {
            return PermissionResponse::Deny;
        };
        // Wry may omit the requesting frame's origin. Defer to the engine, never silently approve.
        if GRANTS
            .read()
            .is_ok_and(|rules| rules.get(origin).is_some_and(|mask| mask & (1 << i) != 0))
        {
            PermissionResponse::Default
        } else {
            PermissionResponse::Deny
        }
    }

    static NEXT_TAB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    #[derive(Default)]
    struct Tab {
        id: u64,
        engine: Option<engine::Tab>,
        fallback: bool,
        revision: u64,
        dialogs: crate::browser_dialog::Dialogs,
        web: Option<crate::embedded::WebView>,
        address: String,
        requested: Option<String>,
        #[cfg(windows)]
        history: super::history::History,
        queued: bool,
        visible: bool,
        // The same logical rect needs new physical bounds after a monitor-scale change.
        bounds: Option<(Rect, f32)>,
        preview: crate::tab_preview::Preview,
        next: std::rc::Rc<std::cell::RefCell<Option<(String, bool)>>>,
        loading: bool,
        pending: Option<std::time::Instant>,
        idle: sleep::Idle,
        #[cfg(target_os = "macos")]
        media_idle: std::rc::Rc<std::cell::Cell<bool>>,
        failed: std::rc::Rc<std::cell::Cell<bool>>,
        title: std::rc::Rc<std::cell::RefCell<String>>,
        foreground: Arc<std::sync::atomic::AtomicBool>,
        last: String,
    }
    type PopupQueue = Rc<RefCell<VecDeque<(u64, Tab, bool)>>>;
    type KeyQueue = Rc<RefCell<VecDeque<(Key, bool)>>>;
    struct Host {
        window: RawWindowHandle,
        profile: RefCell<WebContext>,
        popups: PopupQueue,
        count: Cell<usize>,
        transfers: Rc<RefCell<crate::downloads::Book>>,
        #[cfg(any(target_os = "linux", windows))]
        shortcuts: KeyQueue,
    }
    impl HasWindowHandle for Host {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            // The root frame owns this child host. Popup callbacks borrow it on the UI thread through a Weak handle.
            unsafe { Ok(WindowHandle::borrow_raw(self.window)) }
        }
    }
    #[derive(Default)]
    pub struct Browser {
        pub(super) duo_window: Option<duo::Session>,
        tabs: Vec<Tab>,
        engines: engine::Policy,
        background: std::collections::HashMap<String, u64>,
        release: Vec<(crate::plugins::browser_provider::Provider, u64)>,
        current: usize,
        context: Option<Rc<Host>>,
        error: String,
        initialized: bool,
        shortcuts: KeyQueue,
        popups: PopupQueue,
        close_all: bool,
        downloads_panel: bool,
        pub(crate) dialog_result: Option<(u64, u64, String, bool)>,
        pub(super) transfers: Option<std::rc::Rc<std::cell::RefCell<crate::downloads::Book>>>,
        closed: VecDeque<String>,
        focus_address: bool,
    }
    impl Tab {
        fn fresh() -> Self {
            Self {
                id: NEXT_TAB.fetch_add(1, Ordering::Relaxed),
                ..Self::default()
            }
        }
        fn request(&mut self, url: String) {
            #[cfg(windows)]
            self.history.cancel();
            self.queue_address(url);
        }
        fn queue_address(&mut self, url: String) {
            if self.web.is_none() {
                self.idle = sleep::Idle::default();
            }
            self.revision = self.revision.saturating_add(1);
            self.address.clone_from(&url);
            self.requested = Some(url);
            self.failed.set(false);
            self.queued = true;
        }
        fn can_return(&self) -> bool {
            self.failed.get() && !self.last.is_empty()
        }
        fn can_navigate(&self, back: bool) -> bool {
            if back && self.can_return() {
                return true;
            }
            #[cfg(windows)]
            if let Some(can) = self.history.available(back) {
                return can;
            }
            self.web.as_ref().is_some_and(|web| {
                if back {
                    web.can_go_back()
                } else {
                    web.can_go_forward()
                }
                .unwrap_or(false)
            })
        }
        fn history(&mut self, back: bool) -> Result<(), String> {
            // A failed provisional URL is outside the committed history on WebKit.
            if back && self.can_return() {
                self.request(self.last.clone());
                return Ok(());
            }
            #[cfg(windows)]
            if let Some(available) = self.history.available(back) {
                if available && let Some(url) = self.history.begin(back) {
                    self.queue_address(url);
                }
                return Ok(());
            }
            let web = self.web.as_ref().ok_or("Сначала откройте страницу")?;
            #[cfg(windows)]
            self.history.begin(back);
            let recovering = self.failed.get();
            if recovering
                && !(if back {
                    web.can_go_back()
                } else {
                    web.can_go_forward()
                })
                .unwrap_or(false)
            {
                return Ok(());
            }
            if back {
                web.go_back()
            } else {
                web.go_forward()
            }
            .map_err(|e| e.to_string())?;
            if recovering {
                self.start();
            }
            self.revision = self.revision.saturating_add(1);
            Ok(())
        }
        fn start(&mut self) {
            self.queued = false;
            self.loading = true;
            self.pending = Some(std::time::Instant::now());
            self.foreground.store(false, Ordering::Release);
            self.failed.set(false);
            self.title.borrow_mut().clear();
            self.next.borrow_mut().take();
            self.preview.clear();
        }
        fn receive_navigation(&mut self, ctx: &Context) -> bool {
            let mut changed = false;
            if self.dialogs.take_stayed() {
                self.address.clone_from(&self.last);
                #[cfg(windows)]
                self.history.cancel();
                self.requested = None;
                self.queued = false;
                self.pending = None;
                self.loading = false;
                self.failed.set(false);
                self.next.borrow_mut().take();
                return true;
            }
            let event = self.next.borrow_mut().take();
            if let Some((url, loaded)) = event
                && navigation_url(&url).is_some()
                && !self.queued
                && !self.failed.get()
            {
                // A redirect can finish at the prior URL. Only an early notification
                // from the old page is stale while the new request is pending.
                let stale = !loaded
                    && self.pending.is_some()
                    && self.url() != self.last
                    && url == self.last;
                if !stale {
                    self.revision = self.revision.saturating_add(1);
                    self.loading = !loaded;
                    // On WebKit for macOS Wry reports Started at didCommitNavigation.
                    // At that point the previous document is gone, even if subresources are still loading.
                    if loaded || cfg!(target_os = "macos") {
                        if !ctx.memory(|m| m.has_focus(Id::new(("browser-address", self.id)))) {
                            self.address.clone_from(&url);
                        }
                        self.pending = None;
                        #[cfg(windows)]
                        self.history.commit(&url, self.requested.as_deref());
                        self.last.clone_from(&url);
                        self.requested = None;
                    }
                    if loaded {
                        record(ctx, ["Переход", "Navigation"], &public_url(&url), false);
                        changed = true;
                    }
                }
            }
            if let Some(started) = self.pending {
                #[cfg(target_os = "macos")]
                if started.elapsed() > std::time::Duration::from_millis(400)
                    && let Some(web) = &self.web
                {
                    use wry::WebViewExtMacOS;
                    // A failed provisional WKNavigation has no didFinishNavigation event.
                    if !unsafe { web.webview().isLoading() } {
                        self.failed.set(true);
                    }
                }
                if started.elapsed() >= std::time::Duration::from_secs(90) {
                    self.failed.set(true);
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            if self.failed.get() {
                #[cfg(windows)]
                self.history.failed();
                self.pending = None;
                self.loading = false;
                self.foreground.store(false, Ordering::Release);
            }
            changed
        }
        fn covered(&self) -> bool {
            ((self.queued || self.pending.is_some()) && !self.last.is_empty()) || self.failed.get()
        }
        fn url(&self) -> &str {
            self.requested.as_deref().unwrap_or(&self.last)
        }
        fn lifecycle(&self) -> Option<&'static str> {
            if self.engine.is_some() || self.queued || self.loading || self.failed.get() {
                None
            } else if self.web.is_none() && !self.last.is_empty() {
                Some("sleeping")
            } else if self.preview.paused {
                Some("paused")
            } else {
                None
            }
        }
        fn pause_allowed(
            &self,
            transfers: Option<&std::rc::Rc<std::cell::RefCell<crate::downloads::Book>>>,
        ) -> bool {
            PAUSE.load(Ordering::Relaxed)
                && !self.loading
                && !self.queued
                && !self.failed.get()
                && !self.dialogs.active()
                && !transfers.is_some_and(|book| book.borrow().downloading(self.id))
                && self.web.as_ref().is_some_and(|web| {
                    #[cfg(target_os = "linux")]
                    {
                        use webkit2gtk::WebViewExt;
                        use wry::WebViewExtUnix;
                        !web.webview().is_playing_audio()
                    }
                    #[cfg(windows)]
                    {
                        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_8;
                        use windows::core::Interface;
                        use wry::WebViewExtWindows;
                        let mut playing = windows::core::BOOL::default();
                        // The controller and the queried interface belong to this UI apartment.
                        web.webview()
                            .cast::<ICoreWebView2_8>()
                            .is_ok_and(|view| unsafe {
                                view.IsDocumentPlayingAudio(&mut playing).is_ok()
                                    && !playing.as_bool()
                            })
                    }
                    #[cfg(target_os = "macos")]
                    {
                        let _ = web;
                        self.media_idle.get()
                    }
                })
        }
        #[cfg(target_os = "macos")]
        fn check_media(&self, web: &wry::WebView, ctx: &Context) {
            use objc2_web_kit::WKMediaPlaybackState;
            use wry::WebViewExtMacOS;
            if objc2::available!(macos = 12.0) {
                let state = self.media_idle.clone();
                let repaint = ctx.clone();
                state.set(false);
                let done = block2::RcBlock::new(move |playback: WKMediaPlaybackState| {
                    state.set(playback != WKMediaPlaybackState::Playing);
                    repaint.request_repaint();
                });
                // WKWebView runs on the main thread and copies the completion block.
                unsafe {
                    web.webview()
                        .requestMediaPlaybackStateWithCompletionHandler(&done)
                };
            }
        }
        fn title(&self, l: usize) -> String {
            let label = self.title.borrow();
            if !self.covered() && !label.is_empty() {
                return label.clone();
            }
            Url::parse(&self.address)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_else(|| crate::settings::text("newTab", l).to_owned())
        }
        fn metadata(&self, active: bool) -> Value {
            let loading = self.loading || self.queued;
            let status = if self.failed.get() {
                "error"
            } else if loading {
                "loading"
            } else {
                "ready"
            };
            let id = self.id.to_string();
            let mut value = json!({
                "id":id,"tabId":id,"url":public_url(self.url()),"active":active,
                "revision":self.revision,"documentRevision":self.revision,"loaded":self.web.is_some(),
                "loading":loading,"status":status,
                "canGoBack":self.can_navigate(true),
                "canGoForward":self.can_navigate(false)
            });
            if let Some(state) = self.lifecycle() {
                value["lifecycle"] = json!(state);
            }
            if let Some(engine) = &self.engine {
                value["engine"] = json!(engine.provider.engine);
                value["loaded"] = json!(engine.ready);
            }
            value
        }
    }
    impl Browser {
        pub fn title(&self, l: usize) -> String {
            if self.duo_window.as_ref().is_some_and(duo::Session::active) {
                return "Duo".into();
            }
            self.tabs
                .get(self.current)
                .map(|t| t.title(l))
                .unwrap_or_else(|| crate::settings::text("newTab", l).to_owned())
        }
        fn close_tab(&mut self, index: usize) {
            let tab = self.tabs.remove(index);
            tab.foreground.store(false, Ordering::Release);
            self.background.retain(|_, id| *id != tab.id);
            if let Some(engine) = &tab.engine {
                self.release.push((engine.provider.clone(), tab.id));
            }
            self.initialized = true;
            if index == self.current
                && tab.visible
                && let Some(web) = &tab.web
            {
                let _ = web.focus_parent();
            }
            if let Some(url) = navigation_url(tab.url()) {
                if self.closed.len() >= MAX_TABS {
                    self.closed.pop_front();
                }
                self.closed.push_back(url.into());
            }
            if index == self.current {
                self.current = self
                    .tabs
                    .iter()
                    .position(|t| t.engine.is_none())
                    .unwrap_or(self.tabs.len());
            } else if index < self.current {
                self.current -= 1;
            }
        }
        fn discard_tabs(&mut self) {
            self.initialized = true;
            self.background.clear();
            self.release.extend(
                self.tabs
                    .iter()
                    .filter_map(|t| Some((t.engine.as_ref()?.provider.clone(), t.id))),
            );
            for tab in &self.tabs {
                tab.foreground.store(false, Ordering::Release);
            }
            self.tabs.clear();
            self.closed.clear();
            self.shortcuts.borrow_mut().clear();
            self.current = 0;
            self.close_all = false;
            self.downloads_panel = false;
            self.popups.borrow_mut().clear();
            self.error.clear();
        }
        pub fn summary_url(&self, l: usize) -> String {
            if self.duo_window.as_ref().is_some_and(duo::Session::active) {
                return "Duo".into();
            }
            let Some(t) = self.tabs.get(self.current) else {
                return crate::settings::text("newTab", l).into();
            };
            restorable(t.url()).unwrap_or_else(|| crate::settings::text("newTab", l).into())
        }
        pub fn dialog(&self) -> Option<Value> {
            let tab = self.tabs.get(self.current)?;
            let mut value = tab.dialogs.summary()?;
            value["tabId"] = json!(tab.id.to_string());
            Some(value)
        }
        pub fn current_page(&self) -> Result<(u64, u64), String> {
            let t = self.tabs.get(self.current).ok_or("Нет активной вкладки")?;
            Ok((t.id, t.revision))
        }
        pub(crate) fn duo_document(&self) -> Option<(u64, u64, String)> {
            if self.duo_window.as_ref().is_some_and(duo::Session::live) {
                return self.guest_document();
            }
            let tab = self.tabs.get(self.current)?;
            let url = navigation_url(&tab.last)?;
            if tab.engine.is_some()
                || tab.fallback
                || tab.queued
                || tab.loading
                || tab.pending.is_some()
                || tab.failed.get()
                || tab.next.borrow().is_some()
                || tab.dialogs.active()
                || url.query().is_some()
                || url.fragment().is_some()
                || duo_origin(&url).is_none()
                || tab.web.as_ref()?.url().ok().as_deref() != Some(tab.last.as_str())
            {
                return None;
            }
            Some((tab.id, tab.revision, tab.last.clone()))
        }
        #[cfg(all(test, target_os = "linux"))]
        pub(crate) fn attach_duo_fixture(&mut self, web: wry::WebView) {
            let address = web.url().unwrap();
            let mut tab = Tab::fresh();
            tab.address = address.clone();
            tab.last = address;
            tab.visible = true;
            tab.foreground.store(true, Ordering::Release);
            tab.web = Some(crate::embedded::WebView::child(web));
            self.current = self.tabs.len();
            self.tabs.push(tab);
        }
        pub fn has_tab(&self, id: u64) -> bool {
            self.tabs.iter().any(|tab| tab.id == id)
        }
        pub(crate) fn touch(&self, id: u64) {
            if let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) {
                tab.idle.busy.set(true);
            }
        }
        pub fn visible_web(&self) -> Option<&wry::WebView> {
            let t = self.tabs.get(self.current)?;
            if !t.visible
                || t.queued
                || !t.foreground.load(Ordering::Acquire)
                || t.loading
                || t.failed.get()
                || t.pending.is_some()
                || t.next.borrow().is_some()
            {
                return None;
            }
            let web = t.web.as_ref()?;
            let origin = public_url(&web.url().ok()?);
            (!origin.is_empty() && origin == public_url(&t.last)).then_some(web)
        }
        #[cfg(feature = "visual-tests")]
        pub fn qa_failed(&self) -> bool {
            self.tabs.get(self.current).is_some_and(|t| t.failed.get())
        }
        #[cfg(feature = "visual-tests")]
        pub fn qa_rendered_page(&self) -> Option<&wry::WebView> {
            let t = self.tabs.get(self.current)?;
            (t.visible && t.foreground.load(Ordering::Acquire)).then_some(t.web.as_ref()?)
        }
        #[cfg(feature = "visual-tests")]
        pub fn qa_enter(&mut self, raw: &str) {
            let t = &mut self.tabs[self.current];
            t.request(human_address(raw).unwrap());
        }
        #[cfg(feature = "visual-tests")]
        #[allow(clippy::type_complexity)]
        pub fn qa_navigation_state(
            &self,
        ) -> Option<(String, String, Option<String>, bool, bool, bool)> {
            let t = self.tabs.get(self.current)?;
            Some((
                t.address.clone(),
                t.last.clone(),
                t.web.as_ref()?.url().ok(),
                t.visible && t.foreground.load(Ordering::Acquire),
                t.loading,
                !t.title.borrow().is_empty(),
            ))
        }
        pub fn current_origin(&self) -> String {
            self.tabs
                .get(self.current)
                .map(|t| public_url(&t.last))
                .unwrap_or_default()
        }
        pub fn agent_target(&self, args: &Value) -> Option<(u64, u64)> {
            let id = args.get("tabId")?.as_str()?.parse::<u64>().ok()?;
            self.tabs
                .iter()
                .find(|t| t.id == id && t.engine.is_some())
                .map(|t| (t.id, t.revision))
        }
        pub fn engine_tab(&self, id: u64) -> Option<(&engine::Tab, u64)> {
            let t = self.tabs.iter().find(|t| t.id == id)?;
            Some((t.engine.as_ref()?, t.revision))
        }
        pub fn retry_read(&mut self, id: u64, origin: &str) -> bool {
            let Some(i) = self.tabs.iter().position(|t| {
                t.id == id && t.fallback && !origin.is_empty() && public_url(t.url()) == origin
            }) else {
                return false;
            };
            self.current = i;
            self.tabs[i].fallback = false;
            true
        }
        pub(crate) fn audit_target(&self, args: &Value) -> Option<(u64, u64, String)> {
            let tab = match args.get("tabId") {
                Some(id) => {
                    let id = id.as_str()?.parse::<u64>().ok()?;
                    self.tabs.iter().find(|t| t.id == id)?
                }
                None => self.tabs.get(self.current)?,
            };
            Some((tab.id, tab.revision, public_url(tab.url())))
        }
        pub fn target_origin(&self, args: &Value) -> String {
            if let Some(id) = args
                .get("tabId")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<u64>().ok())
            {
                return self
                    .tabs
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| public_url(t.url()))
                    .unwrap_or_default();
            }
            self.current_origin()
        }
        pub fn download_wait(&self, id: u64) -> crate::downloads::Wait {
            self.transfers.as_ref().map_or_else(
                || crate::downloads::Book::default().wait(id),
                |t| t.borrow().wait(id),
            )
        }
        pub fn download_result(&self, wait: &crate::downloads::Wait) -> Option<Value> {
            self.transfers.as_ref()?.borrow().result(wait)
        }
        pub fn show_downloads(&self, ui: &mut Ui, l: usize, limit: usize) -> bool {
            let Some(rows) = self.transfers.as_ref() else {
                return false;
            };
            let (present, save) = rows.borrow().show(ui, l, limit);
            if let Some((src, name)) = save
                && let Some(dest) = crate::workshop::download(&name)
            {
                if crate::downloads::copy_new(&src, &dest).is_err() {
                    record(
                        ui.ctx(),
                        ["Копия загрузки не сохранена", "Download copy failed"],
                        "",
                        true,
                    );
                    ui.data_mut(|d| d.insert_temp(Id::new("download-copy-error"), true));
                } else {
                    ui.data_mut(|d| d.remove::<bool>(Id::new("download-copy-error")));
                }
            }
            if ui.data(|d| d.get_temp::<bool>(Id::new("download-copy-error"))) == Some(true) {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    [
                        "Копия не сохранена. Выберите новое имя файла.",
                        "Copy failed. Choose a new filename.",
                    ][l],
                );
            }
            present
        }
        #[cfg(feature = "visual-tests")]
        pub fn qa_download_folder(&mut self, root: std::path::PathBuf) {
            self.transfers
                .get_or_insert_with(Default::default)
                .borrow_mut()
                .sandbox = Some(root);
        }
        pub fn agent_args(&self, owner: &str, args: &mut Value) {
            if args.is_object() && args.get("tabId").is_none() {
                if let Some(id) = args["ref"]
                    .get("tabId")
                    .or_else(|| args["targetRef"].get("tabId"))
                {
                    args["tabId"] = id.clone();
                } else if let Some(id) = self.background.get(owner) {
                    args["tabId"] = json!(id.to_string());
                }
            }
        }
        pub fn agent_command(
            &mut self,
            ctx: &Context,
            packs: &[crate::plugins::Pack],
            owner: &str,
            tool: &str,
            args: &Value,
        ) -> Result<Value, String> {
            if tool == "browser_activate_tab" {
                self.background.remove(owner);
            }
            if tool != "browser_new_tab" || self.tabs.len() >= MAX_TABS {
                return self.command(tool, args);
            }
            let requested = match args.get("engine") {
                Some(value) => value
                    .as_str()
                    .filter(|s| crate::manifest::browser::engine_id(s))
                    .ok_or("Invalid browser engine id")?,
                None => "auto",
            };
            let url = match args.get("url") {
                Some(value) => value
                    .as_str()
                    .and_then(navigation_url)
                    .ok_or("Invalid URL")?
                    .to_string(),
                None => DEFAULT_URL.to_owned(),
            };
            if let Some(provider) = self.engines.select(packs, requested, &url) {
                let mut tab = Tab::fresh();
                if let Ok(engine) = engine::Tab::open(ctx, &provider, packs, tab.id, url.clone()) {
                    self.background.insert(owner.to_owned(), tab.id);
                    tab.engine = Some(engine);
                    tab.loading = true;
                    tab.address.clone_from(&url);
                    tab.last = url;
                    let result = tab.metadata(false);
                    if self.current >= self.tabs.len() {
                        self.current = self.tabs.len() + 1;
                    }
                    self.tabs.push(tab);
                    self.initialized = true;
                    return Ok(result);
                }
                self.engines.unavailable(&provider);
            }
            let mut result = self.command(tool, args)?;
            self.background.remove(owner);
            if !matches!(requested, "auto" | "chromium") {
                result["notice"] = json!(format!(
                    "Browser engine {requested} unavailable. Opened the tab in the native browser."
                ));
            }
            Ok(result)
        }
        pub fn command(&mut self, tool: &str, args: &Value) -> Result<Value, String> {
            if tool == "browser_list_tabs" {
                return Ok(
                    json!({"tabs":self.tabs.iter().enumerate().map(|(i,t)|t.metadata(i==self.current)).collect::<Vec<_>>(),
                        "activeTabId":self.tabs.get(self.current).map(|t| t.id.to_string()),
                        "visible":self.tabs.iter().any(|t|t.visible)}),
                );
            }
            if tool == "browser_new_tab" {
                if self.tabs.len() >= MAX_TABS {
                    return Err("Не более 24 вкладок".into());
                }
                let url = match args.get("url") {
                    None => DEFAULT_URL.to_owned(),
                    Some(value) => value
                        .as_str()
                        .and_then(navigation_url)
                        .ok_or("Некорректный адрес")?
                        .into(),
                };
                self.open_tab(url);
                return Ok(self.tabs[self.current].metadata(true));
            }
            let index = if let Some(v) = args.get("tabId") {
                let id = v
                    .as_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or("Нет такой вкладки")?;
                self.tabs
                    .iter()
                    .position(|t| t.id == id)
                    .ok_or("Вкладка закрыта")?
            } else {
                self.current
            };
            let tab = self.tabs.get_mut(index).ok_or("Нет активной вкладки")?;
            if let Some(rev) = args.get("expectedRevision")
                && rev.as_u64() != Some(tab.revision)
            {
                return Err("STALE_REF".into());
            }
            if let Some(engine) = &tab.engine {
                let job = match tool {
                    "browser_navigate" => {
                        let url = args["url"]
                            .as_str()
                            .and_then(navigation_url)
                            .ok_or("Invalid URL")?
                            .to_string();
                        if self.engines.remembered(&url) {
                            engine.reveal.set(true);
                        }
                        Some(engine::Job::Navigate(url))
                    }
                    "browser_back" => Some(engine::Job::History(-1)),
                    "browser_forward" => Some(engine::Job::History(1)),
                    "browser_reload" => Some(engine::Job::Reload),
                    _ => None,
                };
                if let Some(job) = job {
                    if let engine::Job::Navigate(url) = &job {
                        tab.last.clone_from(url);
                        tab.address.clone_from(url);
                    }
                    if !engine.reveal.get() {
                        engine.send(job)?;
                    }
                    tab.revision = tab.revision.saturating_add(1);
                    tab.loading = true;
                    return Ok(tab.metadata(false));
                }
            }
            match tool {
                "browser_handle_dialog" => {
                    if index != self.current {
                        return Err("Activate the requested tab first".into());
                    }
                    let accept = args["accept"].as_bool().ok_or("Missing dialog decision")?;
                    let text = args
                        .get("promptText")
                        .map(|v| v.as_str().ok_or("Invalid dialog text"))
                        .transpose()?;
                    tab.dialogs.respond(accept, text)?;
                    return Ok(json!({"handled":true,"accepted":accept}));
                }
                "browser_close_tab" => {
                    self.close_tab(index);
                    return Ok(json!({"closed":true}));
                }
                "browser_activate_tab" => self.current = index,
                "browser_observe" => return Ok(tab.metadata(index == self.current)),
                "browser_navigate" => {
                    let url = args["url"]
                        .as_str()
                        .and_then(navigation_url)
                        .ok_or("Требуется HTTP(S) без логина и пароля")?
                        .into();
                    self.current = index;
                    tab.request(url);
                }
                "browser_reload" if tab.web.is_none() || tab.failed.get() => {
                    self.current = index;
                    tab.request(tab.url().to_owned());
                }
                "browser_back" | "browser_forward" => {
                    tab.history(tool == "browser_back")?;
                    self.current = index;
                }
                "browser_reload" => {
                    tab.web
                        .as_ref()
                        .ok_or("Сначала откройте страницу")?
                        .reload()
                        .map_err(|e| e.to_string())?;
                    tab.revision = tab.revision.saturating_add(1);
                    self.current = index;
                }
                _ => return Err("Недоступный инструмент".into()),
            }
            Ok(tab.metadata(index == self.current))
        }
        pub fn navigate(&mut self, url: String) {
            if let Some(tab) = self.tabs.get_mut(self.current) {
                tab.request(url);
            } else {
                self.open_tab(url);
            }
        }
        fn open_tab(&mut self, url: String) {
            if self.tabs.len() >= MAX_TABS {
                self.error = "Слишком много вкладок".into();
                return;
            }
            self.current = self.tabs.len();
            let mut tab = Tab::fresh();
            tab.request(url);
            self.tabs.push(tab);
        }
        fn adopt_popups(&mut self) -> bool {
            let Some(id) = self.tabs.get(self.current).map(|t| t.id) else {
                self.popups.borrow_mut().clear();
                return false;
            };
            let count = self.tabs.len();
            for (sender, child, background) in self.popups.take() {
                if sender == id && self.tabs.len() < MAX_TABS {
                    if background {
                        // GTK may map a newly created child before Wry has attached its X11 container.
                        if let Some(web) = &child.web {
                            let _ = web.set_visible(false);
                        }
                    } else {
                        self.current = self.tabs.len();
                    }
                    self.tabs.push(child);
                }
            }
            count != self.tabs.len()
        }
        pub fn restore(&mut self, urls: &[String]) {
            self.tabs.extend(
                urls.iter()
                    .take(MAX_TABS.saturating_sub(self.tabs.len()))
                    .filter_map(|s| restorable(s))
                    .map(|url| Tab {
                        address: url.clone(),
                        last: url,
                        ..Tab::fresh()
                    }),
            );
        }
        pub fn tab_count(&self) -> usize {
            self.tabs.len()
        }
        pub fn saved(&self) -> Vec<String> {
            self.tabs
                .iter()
                .filter(|t| t.engine.is_none())
                .filter_map(|t| restorable(t.url()))
                .collect()
        }
        pub fn saved_active(&self) -> Option<usize> {
            restorable(self.tabs.get(self.current)?.url())?;
            Some(
                self.tabs[..self.current]
                    .iter()
                    .filter(|t| t.engine.is_none() && restorable(t.url()).is_some())
                    .count(),
            )
        }
        pub fn select_restored_url(&mut self, url: &str) {
            if let Some(i) = self.tabs.iter().position(|tab| {
                tab.engine.is_none() && restorable(tab.url()).as_deref() == Some(url)
            }) {
                self.current = i;
            }
        }
        pub fn restore_active(&mut self, index: Option<usize>) {
            self.current = index.filter(|i| *i < self.tabs.len()).unwrap_or(0);
        }
        pub(super) fn start_clear(
            &self,
            frame: &eframe::Frame,
        ) -> Result<storage::Clearing, String> {
            let mut profile = self.context.as_ref().map(|host| host.profile.borrow_mut());
            storage::Clearing::begin(frame, profile.as_deref_mut())
        }
        pub(super) fn forget(&mut self) {
            self.discard_tabs();
            if let Some(t) = &self.transfers {
                t.borrow_mut().forget_finished();
            }
        }
        pub fn hide(&mut self) {
            if let Some(window) = &mut self.duo_window {
                window.hide();
            }
            self.hide_personal();
        }
        fn hide_personal(&mut self) {
            self.shortcuts.borrow_mut().clear();
            self.popups.borrow_mut().clear();
            for tab in &mut self.tabs {
                tab.foreground.store(false, Ordering::Release);
                if tab.visible
                    && let Some(web) = &tab.web
                {
                    let _ = web.set_visible(false);
                    tab.preview.clear();
                    tab.visible = false
                }
            }
        }
        fn maintain_engines(
            &mut self,
            ctx: &Context,
            packs: &[crate::plugins::Pack],
            access: bool,
        ) -> bool {
            for (provider, id) in self.release.drain(..) {
                provider.close(packs, id);
            }
            let mut changed = false;
            let count = self.tabs.len();
            for (i, tab) in self.tabs.iter_mut().enumerate() {
                let Some(engine) = &mut tab.engine else {
                    continue;
                };
                let trusted = access && engine.provider.live(packs);
                let mut lost = false;
                while let Some(event) = engine.poll() {
                    match event {
                        engine::Update::Ready => {
                            engine.ready = true;
                            tab.loading = false;
                        }
                        engine::Update::Loaded => tab.loading = false,
                        engine::Update::Url(url) => {
                            // Never import an arbitrary redirect from a service into a personal WebView.
                            if public_url(&tab.last) != public_url(&url) {
                                lost = true;
                                break;
                            }
                            if tab.last != url {
                                tab.last.clone_from(&url);
                                tab.address = url;
                                tab.revision = tab.revision.saturating_add(1);
                            }
                        }
                        engine::Update::Failed => {
                            lost = true;
                            break;
                        }
                    }
                }
                if trusted && !lost && !engine.reveal.get() && self.current != i {
                    continue;
                }
                if lost && trusted {
                    if engine.ready {
                        self.engines.remember(&tab.last)
                    } else {
                        self.engines.unavailable(&engine.provider)
                    }
                }
                if trusted && (engine.reveal.get() || self.current >= count && lost) {
                    self.current = i;
                }
                engine.provider.close(packs, tab.id);
                tab.engine = None;
                tab.fallback = trusted && lost;
                tab.loading = false;
                tab.revision = tab.revision.saturating_add(1);
                // Keep the actor's default tab until close/activation, including after a service failure.
                changed = true;
                ctx.request_repaint();
            }
            changed
        }
        pub(crate) fn maintain(
            &mut self,
            ctx: &Context,
            packs: &[crate::plugins::Pack],
            access: bool,
        ) -> bool {
            use std::time::Instant;
            if self
                .duo_window
                .as_ref()
                .is_some_and(|window| !window.live())
            {
                self.duo_window = None;
            }
            let mut changed = self.maintain_engines(ctx, packs, access);
            let mut hidden = Vec::new();
            let now = Instant::now();
            let enabled = PAUSE.load(Ordering::Relaxed);
            for (i, tab) in self.tabs.iter_mut().enumerate() {
                if !tab.visible && tab.next.borrow().is_some() {
                    changed |= tab.receive_navigation(ctx);
                }
                let Some(web) = &tab.web else { continue };
                let busy = tab.idle.busy.replace(false);
                if tab.visible || !enabled || busy || tab.loading || tab.queued {
                    tab.idle.active(web);
                    tab.preview.pause(web, false);
                    if busy && !tab.visible && enabled {
                        tab.idle.since = Some(now);
                        ctx.request_repaint_after(sleep::FREEZE);
                    }
                    continue;
                }
                #[cfg(target_os = "macos")]
                if tab.idle.since.is_none() {
                    tab.check_media(web, ctx);
                }
                let since = *tab.idle.since.get_or_insert(now);
                hidden.push((since, i));
            }
            let mut excess = hidden.len().saturating_sub(sleep::LIVE_LIMIT);
            hidden.sort_unstable();
            for (since, i) in hidden {
                let tab = &mut self.tabs[i];
                let age = now.saturating_duration_since(since);
                if age < sleep::FREEZE {
                    ctx.request_repaint_after(sleep::FREEZE - age);
                    continue;
                }
                let Some(web) = &tab.web else { continue };
                if tab.preview.capturing() {
                    ctx.request_repaint_after(std::time::Duration::from_millis(80));
                    continue;
                }
                if !tab.pause_allowed(self.transfers.as_ref()) {
                    tab.idle.active(web);
                    tab.preview.pause(web, false);
                    ctx.request_repaint_after(sleep::FREEZE);
                    continue;
                }
                tab.preview.pause(web, true);
                if age < sleep::DISCARD && excess == 0 {
                    ctx.request_repaint_after(sleep::DISCARD - age);
                    continue;
                }
                if tab.idle.reclaim(ctx, web, tab.revision, &tab.last) {
                    // Late callbacks from the old WebView must not affect the replacement.
                    tab.web = None;
                    tab.bounds = None;
                    tab.foreground = Default::default();
                    tab.failed = Default::default();
                    tab.next = Default::default();
                    tab.dialogs = Default::default();
                    let title = tab.title.borrow().clone();
                    tab.title = std::rc::Rc::new(std::cell::RefCell::new(title));
                    tab.revision = tab.revision.saturating_add(1);
                    tab.preview.paused = false;
                    excess = excess.saturating_sub(1);
                    changed = true;
                } else if tab.idle.reserved() {
                    // Count in-flight checks against pressure so a seventh page never evicts all seven.
                    excess = excess.saturating_sub(1);
                }
            }
            changed
        }
        fn open(&mut self, frame: &eframe::Frame, ctx: &Context) -> Result<(), String> {
            let count = self.tabs.len();
            let tab = &mut self.tabs[self.current];
            let url = navigation_url(tab.url())
                .ok_or("Разрешены только HTTP и HTTPS без логина и пароля")?
                .to_string();
            if let Some(web) = &tab.web {
                return web.load_url(&url).map_err(|e| e.to_string());
            }
            #[cfg(target_os = "linux")]
            crate::browser::init_gtk(frame)?;
            let window = frame.window_handle().map_err(|e| e.to_string())?.as_raw();
            if self.context.is_none() {
                self.context = Some(Rc::new(Host {
                    window,
                    profile: RefCell::new(storage::profile()?),
                    popups: self.popups.clone(),
                    count: Cell::new(count),
                    transfers: self.transfers.get_or_insert_with(Default::default).clone(),
                    #[cfg(any(target_os = "linux", windows))]
                    shortcuts: self.shortcuts.clone(),
                }));
            }
            let host = self.context.as_ref().unwrap();
            host.count.set(count);
            Self::mount(tab, host, ctx, url, None)
        }
        fn mount(
            tab: &mut Tab,
            host: &Rc<Host>,
            ctx: &Context,
            url: String,
            opener: Option<wry::NewWindowOpener>,
        ) -> Result<(), String> {
            let mut profile = host
                .profile
                .try_borrow_mut()
                .map_err(|_| "Browser is opening another tab")?;
            let repaint = ctx.clone();
            let next = tab.next.clone();
            let title = tab.title.clone();
            let paint_title = ctx.clone();
            let foreground = tab.foreground.clone();
            let source_visible = tab.foreground.clone();
            let popup_host = Rc::downgrade(host);
            #[cfg(target_os = "linux")]
            let popup_background = Rc::new(Cell::new(false));
            #[cfg(target_os = "linux")]
            let background = popup_background.clone();
            let popup_ctx = ctx.clone();
            let tab_id = tab.id;
            let starting = host.transfers.clone();
            let complete = starting.clone();
            let [started_ctx, finished_ctx] = [ctx.clone(), ctx.clone()];
            let current = Arc::new(RwLock::new(String::new()));
            let origin = current.clone();
            let web = storage::builder(&mut profile, opener.is_some())?;
            #[cfg(not(windows))]
            let restore = tab.idle.saved();
            #[cfg(windows)]
            let restore = false;
            let web = if let Some(source) = opener {
                #[cfg(target_os = "linux")]
                {
                    use wry::WebViewBuilderExtUnix;
                    web.with_related_view(source.webview)
                }
                #[cfg(windows)]
                {
                    use wry::WebViewBuilderExtWindows;
                    web.with_environment(source.environment)
                }
                #[cfg(target_os = "macos")]
                {
                    use wry::WebViewBuilderExtMacos;
                    web.with_webview_configuration(source.target_configuration)
                }
            } else if restore {
                web
            } else {
                web.with_url(&url)
            };
            let web = web
                .with_visible(false)
                .with_devtools(false)
                .with_clipboard(false)
                .with_background_throttling(if PAUSE.load(Ordering::Relaxed) {
                    wry::BackgroundThrottlingPolicy::Suspend
                } else {
                    wry::BackgroundThrottlingPolicy::Disabled
                })
                .with_document_title_changed_handler(move |name| {
                    *title.borrow_mut() = name
                        .chars()
                        .filter(|ch| !ch.is_control())
                        .take(160)
                        .collect();
                    paint_title.request_repaint();
                })
                .with_permission_handler(move |kind| {
                    if !foreground.load(Ordering::Acquire) {
                        return PermissionResponse::Deny;
                    }
                    origin
                        .read()
                        .map_or(PermissionResponse::Deny, |s| permission(kind, &s))
                })
                .with_navigation_handler(|s| {
                    address(&s).is_some() && (s.starts_with("https://") || s.starts_with("http://"))
                })
                .with_new_window_req_handler(move |url, features| {
                    let Some(host) = popup_host.upgrade() else {
                        return NewWindowResponse::Deny;
                    };
                    if !source_visible.load(Ordering::Acquire)
                        || host.count.get() + host.popups.borrow().len() >= MAX_TABS
                    {
                        return NewWindowResponse::Deny;
                    }
                    let Some(url) = navigation_url(&url) else {
                        return NewWindowResponse::Deny;
                    };
                    let mut child = Tab::fresh();
                    child.request(url.to_string());
                    child.start();
                    // The engine performs the navigation, including POST and opener semantics, exactly once.
                    if Self::mount(
                        &mut child,
                        &host,
                        &popup_ctx,
                        url.into(),
                        Some(features.opener),
                    )
                    .is_err()
                    {
                        return NewWindowResponse::Deny;
                    }
                    #[cfg(target_os = "macos")]
                    use wry::WebViewExtMacOS;
                    #[cfg(target_os = "linux")]
                    use wry::WebViewExtUnix;
                    #[cfg(windows)]
                    use wry::WebViewExtWindows;
                    let webview = child.web.as_ref().unwrap().webview();
                    #[cfg(target_os = "macos")]
                    let webview = objc2::rc::Retained::into_super(webview);
                    #[cfg(target_os = "linux")]
                    let background = background.take();
                    #[cfg(windows)]
                    let background = {
                        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
                            GetKeyState, VK_CONTROL, VK_MBUTTON, VK_SHIFT,
                        };
                        // Read modifiers on this WebView's UI thread only.
                        unsafe {
                            (GetKeyState(VK_CONTROL.into()) < 0
                                || GetKeyState(VK_MBUTTON.into()) < 0)
                                && GetKeyState(VK_SHIFT.into()) >= 0
                        }
                    };
                    #[cfg(target_os = "macos")]
                    let background = {
                        use objc2_app_kit::{NSEvent, NSEventModifierFlags as Flags};
                        let modifiers = NSEvent::modifierFlags_class();
                        (modifiers.contains(Flags::Command)
                            || NSEvent::pressedMouseButtons() & 4 != 0)
                            && !modifiers.contains(Flags::Shift)
                    };
                    host.popups
                        .borrow_mut()
                        .push_back((tab_id, child, background));
                    popup_ctx.request_repaint();
                    NewWindowResponse::Create { webview }
                })
                .with_download_started_handler(move |url, dest| {
                    let Some(path) = starting.borrow_mut().start(tab_id, &url, dest) else {
                        record(
                            &started_ctx,
                            ["Загрузка отменена", "Download cancelled"],
                            "",
                            true,
                        );
                        return false;
                    };
                    *dest = path;
                    started_ctx.request_repaint();
                    record(
                        &started_ctx,
                        ["Начата загрузка", "Download started"],
                        "",
                        true,
                    );
                    true
                })
                .with_download_completed_handler(move |url, path, ok| {
                    if let Some(saved) =
                        complete
                            .borrow_mut()
                            .finish(tab_id, &url, path.as_deref(), ok)
                    {
                        record(
                            &finished_ctx,
                            if saved {
                                ["Загрузка завершена", "Download complete"]
                            } else {
                                ["Ошибка загрузки", "Download failed"]
                            },
                            "",
                            true,
                        );
                        finished_ctx.request_repaint();
                    }
                })
                .with_on_page_load_handler(move |event, url| {
                    if let Ok(mut state) = current.write() {
                        *state = if matches!(event, wry::PageLoadEvent::Finished) {
                            public_url(&url)
                        } else {
                            String::new()
                        };
                    }
                    #[cfg(feature = "visual-tests")]
                    if matches!(event, wry::PageLoadEvent::Finished) {
                        DOM_READY.store(true, Ordering::Release);
                    }
                    *next.borrow_mut() = Some((url, matches!(event, wry::PageLoadEvent::Finished)));
                    repaint.request_repaint()
                });
            let web = crate::embedded::build(web, host.as_ref())?;
            drop(profile);
            #[cfg(any(target_os = "linux", windows))]
            {
                let keys = host.shortcuts.clone();
                let ctx = ctx.clone();
                let active = tab.foreground.clone();
                let send = move |key, shift| {
                    if !active.load(Ordering::Acquire) {
                        return false;
                    }
                    let mut pending = keys.borrow_mut();
                    if pending.len() < MAX_TABS {
                        pending.push_back((key, shift));
                        ctx.request_repaint();
                    }
                    true
                };
                #[cfg(target_os = "linux")]
                shortcuts::bind(&web, send);
                #[cfg(windows)]
                shortcuts::bind(&web, send)?;
            }
            #[cfg(target_os = "linux")]
            {
                use gtk::{gdk::ModifierType as M, prelude::Cast};
                use webkit2gtk::{
                    NavigationPolicyDecision, NavigationPolicyDecisionExt, PolicyDecisionType,
                    WebViewExt,
                };
                use wry::WebViewExtUnix;
                web.webview()
                    .connect_decide_policy(move |_, decision, kind| {
                        if kind == PolicyDecisionType::NewWindowAction {
                            popup_background.set(
                                decision
                                    .downcast_ref::<NavigationPolicyDecision>()
                                    .and_then(|p| p.navigation_action())
                                    .is_some_and(|action| {
                                        let mask = M::from_bits_truncate(action.modifiers());
                                        (action.mouse_button() == 2
                                            || mask.contains(M::CONTROL_MASK))
                                            && !mask.contains(M::SHIFT_MASK)
                                    }),
                            );
                        }
                        false
                    });
                let failed = tab.failed.clone();
                let repaint = ctx.clone();
                web.webview().connect_load_failed(move |_, _, _, error| {
                    // Cancellation is normal when the user navigates again.
                    if !error.matches(webkit2gtk::NetworkError::Cancelled) {
                        failed.set(true);
                        repaint.request_repaint();
                        // Canvas draws the error. A second GTK error document enters Back history.
                        return true;
                    }
                    false
                });
            }
            #[cfg(windows)]
            {
                use webview2_com::{
                    Microsoft::Web::WebView2::Win32::COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
                    NavigationCompletedEventHandler,
                };
                use wry::WebViewExtWindows;
                let failed = tab.failed.clone();
                let repaint = ctx.clone();
                let navigation = tab.next.clone();
                // The controller owns the callback. It holds no references to the WebView.
                unsafe {
                    web.webview()
                        .add_NavigationCompleted(
                            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                                if let Some(args) = args {
                                    let mut success = windows::core::BOOL::default();
                                    args.IsSuccess(&mut success)?;
                                    if !success.as_bool() {
                                        // Wry also signals Finished for cancelled WebView2 navigations.
                                        navigation.borrow_mut().take();
                                        let mut error = Default::default();
                                        args.WebErrorStatus(&mut error)?;
                                        if error != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED
                                        {
                                            failed.set(true);
                                            repaint.request_repaint();
                                        }
                                    }
                                }
                                Ok(())
                            })),
                            &mut 0,
                        )
                        .map_err(|e| e.to_string())?;
                }
            }
            tab.dialogs.bind(&web, ctx)?;
            #[cfg(not(windows))]
            if restore && !tab.idle.restore(&web, &url) {
                web.load_url(&url).map_err(|e| e.to_string())?;
            }
            tab.web = Some(web);
            Ok(())
        }

        pub(crate) fn shortcut(&mut self, key: Key, shift: bool) -> bool {
            if self.duo_window.as_ref().is_some_and(duo::Session::active) {
                return false;
            }
            let count = self.tabs.len();
            match key {
                Key::T if count < MAX_TABS => {
                    if shift {
                        let Some(url) = self.closed.pop_back() else {
                            return false;
                        };
                        self.open_tab(url);
                    } else {
                        self.open_tab(DEFAULT_URL.into());
                        self.focus_address = true;
                    }
                }
                Key::W if self.current < count && !shift => self.close_tab(self.current),
                Key::Tab if count > 1 => {
                    self.current = (self.current + if shift { count - 1 } else { 1 }) % count;
                }
                Key::L if self.current < count && !shift => {
                    if let Some(web) = &self.tabs[self.current].web {
                        let _ = web.focus_parent();
                    }
                    self.focus_address = true;
                    return false;
                }
                _ => return false,
            }
            true
        }
        fn toolbar(&mut self, ui: &mut Ui, l: usize, z: f32, active: bool) -> bool {
            use crate::{fonts, settings::text, skin::glyph};
            let mut changed = self.adopt_popups();
            for tab in &mut self.tabs {
                changed |= tab.receive_navigation(ui.ctx());
            }
            if !self.initialized && active && self.tabs.is_empty() {
                self.navigate(DEFAULT_URL.into());
                changed = true;
            }
            self.initialized |= !self.tabs.is_empty();
            let mut close = None;
            let first = self.current;
            let mut keys = self.shortcuts.take();
            if active {
                ui.input_mut(|i| {
                    i.events.retain(|e| {
                        let Event::Key {
                            key,
                            physical_key,
                            pressed: true,
                            modifiers: m,
                            repeat,
                        } = e
                        else {
                            return true;
                        };
                        let key = physical_key.unwrap_or(*key);
                        let primary = if cfg!(target_os = "macos") {
                            m.mac_cmd && !m.ctrl
                        } else {
                            m.ctrl && !m.mac_cmd
                        };
                        if m.alt
                            || !match key {
                                Key::Tab => m.ctrl && !m.mac_cmd,
                                Key::W | Key::L => primary && !m.shift,
                                Key::T => primary,
                                _ => false,
                            }
                        {
                            return true;
                        }
                        if !repeat {
                            keys.push_back((key, m.shift));
                        }
                        false
                    })
                });
                for (key, shift) in keys {
                    changed |= self.shortcut(key, shift);
                }
            }
            let z = z.clamp(0.56, 1.4);
            let (bar, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 86. * z), Sense::hover());
            let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(bar));
            p.rect_filled(bar, 0., Color32::from_rgb(39, 41, 52));
            let top = bar.with_max_y(bar.top() + 42. * z);
            let all = Rect::from_center_size(
                top.right_center() - vec2(48. * z, 0.),
                vec2(80. * z, 30. * z),
            );
            let plus = Rect::from_center_size(
                top.right_center() - vec2(109. * z, 0.),
                Vec2::splat(30. * z),
            );
            let strip =
                Rect::from_min_max(top.min + vec2(9., 6.) * z, top.max - vec2(130. * z, 0.));
            let count = self.tabs.len();
            let width =
                ((strip.width() + 3. * z) / count.max(1) as f32 - 3. * z).clamp(104. * z, 190. * z);
            let scroll = (self.current as f32 * (width + 3. * z) + width - strip.width()).max(0.);
            let prev = ui.data(|d| d.get_temp::<usize>(ui.id().with("active-tab")));
            let mut tabs = ui.new_child(
                UiBuilder::new()
                    .max_rect(strip)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            tabs.set_clip_rect(p.clip_rect().intersect(strip));
            tabs.spacing_mut().item_spacing.x = 3. * z;
            let mut area = ScrollArea::horizontal()
                .id_salt("web-tabs")
                .auto_shrink([false, false])
                .scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden);
            if prev != Some(self.current) {
                area = area.horizontal_scroll_offset(scroll)
            }
            let selected = self.current;
            let uid = ui.id().with("active-tab");
            ui.data_mut(|d| d.insert_temp(uid, selected));
            area.show(&mut tabs, |ui| {
                for (i, t) in self.tabs.iter().enumerate() {
                    let (r, _) = ui.allocate_exact_size(vec2(width, 36. * z), Sense::hover());
                    if !ui.is_rect_visible(r) {
                        continue;
                    }
                    let p = p.with_clip_rect(r.intersect(ui.clip_rect()));
                    let x = r.with_min_x(r.right() - 25. * z);
                    let name = t.title(l);
                    let tab = ui
                        .interact(r.with_max_x(x.left()), ui.id().with(t.id), Sense::click())
                        .on_hover_text(&name);
                    if tab.clicked() {
                        self.current = i
                    }
                    if tab.middle_clicked() {
                        close = Some(i)
                    }
                    let active = i == self.current;
                    let fg = Color32::from_white_alpha(if active { 255 } else { 153 });
                    let corners = CornerRadius {
                        nw: (9. * z) as u8,
                        ne: (9. * z) as u8,
                        ..Default::default()
                    };
                    p.rect_filled(
                        r,
                        corners,
                        Color32::from_white_alpha(if active {
                            33
                        } else if tab.hovered() {
                            20
                        } else {
                            6
                        }),
                    );
                    let at = r.left_center() + vec2(16. * z, 0.);
                    if t.loading {
                        crate::skin::spinner(&p, at, 14. * z, fg, 1.0)
                    } else {
                        glyph(&p, at, "globe", 14. * z, fg)
                    }
                    let mut name_end = x.left() - 2. * z;
                    if let Some(state) = t.lifecycle() {
                        let label = text(
                            if state == "paused" {
                                "browserTabPaused"
                            } else {
                                "browserTabSleeping"
                            },
                            l,
                        );
                        let size = p.text(
                            pos2(name_end, r.center().y),
                            Align2::RIGHT_CENTER,
                            label,
                            FontId::proportional(9. * z),
                            fg.gamma_multiply(0.8),
                        );
                        name_end = size.left() - 4. * z;
                    }
                    p.with_clip_rect(p.clip_rect().intersect(r.with_max_x(name_end)))
                        .text(
                            r.left_center() + vec2(29. * z, 0.),
                            Align2::LEFT_CENTER,
                            name,
                            fonts::strong(11. * z),
                            fg,
                        );
                    let res = ui
                        .interact(x, ui.id().with(("close", t.id)), Sense::click())
                        .on_hover_text(text("closeTab", l));
                    if res.hovered() {
                        p.rect_filled(x, 3., Color32::from_white_alpha(22));
                    }
                    glyph(&p, x.center(), "close", 14. * z, fg);
                    if res.clicked() {
                        close = Some(i)
                    }
                }
            });
            let (running, total) = self
                .transfers
                .as_ref()
                .map(|t| t.borrow().counts())
                .unwrap_or_default();
            let downloading = running > 0;
            let action = |r: Rect, icon: &str, title: &str, enabled: bool| {
                let res = ui
                    .interact(
                        r,
                        ui.id().with(("web-control", icon)),
                        if enabled {
                            Sense::click()
                        } else {
                            Sense::hover()
                        },
                    )
                    .on_hover_text(title);
                if res.hovered() && enabled {
                    p.rect_filled(r, (8. * z) as u8, Color32::from_white_alpha(28));
                }
                let color = Color32::from_white_alpha(if enabled { 212 } else { 72 });
                if icon == "close-all" {
                    p.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        title,
                        fonts::strong(11. * z),
                        color,
                    );
                } else if icon == "loader-circle" {
                    crate::skin::spinner(&p, r.center(), 17. * z, color, 1.2)
                } else if icon == "download" && downloading {
                    let phase = crate::easing::cycle(&p, r.center(), 10. * z, 2.4);
                    let amount =
                        crate::easing::bezier(1. - (2. * phase - 1.).abs(), 0.42, 0., 0.58, 1.);
                    glyph(
                        &p,
                        r.center() + vec2(0., 4. * z * amount),
                        icon,
                        17. * z,
                        color,
                    )
                } else {
                    glyph(&p, r.center(), icon, 17. * z, color)
                }
                res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, title));
                enabled && res.clicked()
            };
            let add = action(plus, "plus", text("newTab", l), count < MAX_TABS);
            if action(all, "close-all", text("closeAllTabsShort", l), count > 0) {
                self.close_all = true;
            }
            let y = bar.bottom() - 22. * z;
            let button = |n: f32| {
                Rect::from_center_size(
                    pos2(bar.left() + (24. + 36. * n) * z, y),
                    Vec2::splat(32. * z),
                )
            };
            let downloads =
                Rect::from_center_size(pos2(bar.right() - 24. * z, y), Vec2::splat(32. * z));
            if action(downloads, "download", text("browserDownloads", l), true) {
                self.downloads_panel = true
            }
            if total > 0 {
                let label = if downloading { running } else { total };
                let center = downloads.right_top() + vec2(-4., 5.) * z;
                p.circle_filled(center, 9. * z, crate::ACCENT);
                p.text(
                    center,
                    Align2::CENTER_CENTER,
                    label.to_string(),
                    fonts::strong(9. * z),
                    Color32::BLACK,
                );
            }
            if add {
                return self.shortcut(Key::T, false);
            }
            let Some(t) = self.tabs.get_mut(self.current) else {
                action(button(0.), "arrow-left", text("back", l), false);
                action(button(1.), "arrow-right", text("forward", l), false);
                action(button(2.), "rotate-cw", text("reload", l), false);
                let center = ui.available_rect_before_wrap().center();
                ui.painter().text(
                    center - vec2(0., 20. * z),
                    Align2::CENTER_CENTER,
                    text("browserNoTabs", l),
                    fonts::strong(14. * z),
                    ui.visuals().text_color(),
                );
                if ui
                    .put(
                        Rect::from_center_size(center + vec2(0., 18. * z), vec2(154., 30.) * z),
                        Button::new(text("newTab", l)),
                    )
                    .clicked()
                {
                    return self.shortcut(Key::T, false);
                }
                return changed;
            };
            let address_box = Rect::from_min_max(
                pos2(button(2.).right() + 4. * z, y - 16. * z),
                pos2(downloads.left() - 4. * z, y + 16. * z),
            );
            if t.web.is_some() {
                let forward = t.can_navigate(false);
                if action(
                    button(0.),
                    "arrow-left",
                    text("back", l),
                    t.can_navigate(true),
                ) {
                    let _ = t.history(true);
                }
                if action(button(1.), "arrow-right", text("forward", l), forward) {
                    let _ = t.history(false);
                }
                if action(
                    button(2.),
                    if t.loading {
                        "loader-circle"
                    } else {
                        "rotate-cw"
                    },
                    text("reload", l),
                    true,
                ) {
                    if t.failed.get() {
                        t.request(t.url().to_owned());
                    } else if let Some(web) = &t.web {
                        let _ = web.reload();
                    }
                }
            } else {
                action(button(0.), "arrow-left", text("back", l), false);
                action(button(1.), "arrow-right", text("forward", l), false);
                action(button(2.), "rotate-cw", text("reload", l), false);
            }
            if address_box.width() > 18. {
                p.rect_filled(address_box, (9. * z) as u8, Color32::from_white_alpha(17));
                let field = ui.put(
                    address_box.shrink2(vec2(10., 4.) * z),
                    TextEdit::singleline(&mut t.address)
                        .id(Id::new(("browser-address", t.id)))
                        .frame(false)
                        .font(FontId::proportional(13. * z))
                        .text_color(Color32::WHITE)
                        .hint_text(text("browserAddress", l))
                        .char_limit(2048),
                );
                if self.focus_address && active {
                    field.request_focus();
                    if let Some(mut state) = TextEdit::load_state(ui.ctx(), field.id) {
                        state.cursor.set_char_range(Some(text::CCursorRange::two(
                            text::CCursor::new(0),
                            text::CCursor::new(t.address.chars().count()),
                        )));
                        state.store(ui.ctx(), field.id);
                    }
                    self.focus_address = false;
                }
                p.rect_stroke(
                    address_box,
                    (9. * z) as u8,
                    (
                        1.,
                        if field.has_focus() {
                            crate::ACCENT
                        } else {
                            Color32::from_white_alpha(23)
                        },
                    ),
                    StrokeKind::Inside,
                );
                if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    if let Some(url) = human_address(&t.address) {
                        t.request(url);
                    } else {
                        self.error = ["Проверьте адрес", "Check the address"][l].into()
                    }
                }
            }
            if let Some(index) = close {
                self.close_tab(index);
                changed = true
            }
            changed || first != self.current
        }
        pub fn show(
            &mut self,
            ui: &mut Ui,
            frame: &eframe::Frame,
            visible: bool,
            l: usize,
            z: f32,
        ) -> bool {
            if self.duo_window.as_ref().is_some_and(duo::Session::active) {
                self.hide_personal();
                if let Some(window) = &mut self.duo_window {
                    window.show(ui, frame, visible, l, z);
                }
                return false;
            }
            let mut changed = self.toolbar(ui, l, z, visible);
            if self.close_all || self.downloads_panel {
                let modal = Modal::new(ui.id().with("browser-popup")).show(ui.ctx(), |ui| {
                    ui.set_width((ui.ctx().screen_rect().width() - 60.).clamp(180., 440.));
                    if self.close_all {
                        ui.heading(crate::settings::text("closeAllTabs", l));
                        ui.horizontal(|ui| {
                            if ui.button(["Отмена", "Cancel"][l]).clicked() {
                                self.close_all = false;
                            }
                            if ui
                                .button(crate::settings::text("closeAllTabsShort", l))
                                .clicked()
                            {
                                self.discard_tabs();
                                changed = true;
                            }
                        });
                    } else {
                        ui.heading(crate::settings::text("browserDownloads", l));
                        ScrollArea::vertical().max_height(230.).show(ui, |ui| {
                            if !self.show_downloads(ui, l, 6) {
                                ui.weak(crate::settings::text("browserNoDownloads", l));
                            }
                        });
                        if ui.button(["Закрыть", "Close"][l]).clicked() {
                            self.downloads_panel = false
                        }
                    }
                });
                if modal.should_close() {
                    self.close_all = false;
                    self.downloads_panel = false
                }
            }
            let visible = visible && !self.close_all && !self.downloads_panel;
            if self.tabs.get(self.current).is_some_and(|t| {
                t.engine.is_none()
                    && (t.queued
                        || (visible
                            && t.web.is_none()
                            && !t.last.is_empty()
                            && !t.loading
                            && !t.failed.get()))
            }) {
                self.tabs[self.current].start();
                changed = true;
                self.error = self.open(frame, ui.ctx()).err().unwrap_or_default();
                if !self.error.is_empty() {
                    let t = &mut self.tabs[self.current];
                    t.pending = None;
                    t.loading = false;
                    t.failed.set(true);
                }
                #[cfg(feature = "visual-tests")]
                if !self.error.is_empty() {
                    eprintln!("Browser error {}", self.error);
                }
            }
            if !self.error.is_empty() {
                ui.colored_label(Color32::LIGHT_RED, &self.error);
            }
            let rect = ui.available_rect_before_wrap().intersect(ui.clip_rect());
            for (i, t) in self.tabs.iter_mut().enumerate() {
                let Some(web) = &t.web else {
                    if i == self.current && !visible && rect.is_positive() {
                        t.preview.paint(ui, rect);
                    }
                    continue;
                };
                let dialog = t.dialogs.active();
                if visible && self.current == i && dialog {
                    let origin = public_url(&t.last);
                    if let Some(ok) = t.dialogs.show(ui.ctx(), t.id, &origin, l) {
                        self.dialog_result = Some((t.id, t.revision, origin, ok));
                    }
                }
                let covered = t.covered();
                if i == self.current && covered && rect.is_positive() {
                    let p = ui.painter().with_clip_rect(rect);
                    p.rect_filled(rect, 0., Color32::WHITE);
                    if t.failed.get() {
                        p.text(
                            rect.center() - vec2(0., 18.),
                            Align2::CENTER_CENTER,
                            ["Не удалось открыть страницу", "Could not load the page"][l],
                            crate::fonts::strong(14. * z),
                            Color32::from_gray(45),
                        );
                        if visible
                            && ui
                                .put(
                                    Rect::from_center_size(
                                        rect.center() + vec2(0., 18.),
                                        vec2(155., 30.),
                                    ),
                                    Button::new(["Повторить", "Retry"][l]),
                                )
                                .clicked()
                        {
                            t.revision = t.revision.saturating_add(1);
                            t.queued = true;
                        }
                    } else {
                        ui.put(
                            Rect::from_center_size(rect.center(), Vec2::splat(22. * z)),
                            Spinner::new().color(crate::ACCENT),
                        );
                    }
                }
                let show = !covered
                    && !dialog
                    && visible
                    && self.current == i
                    && rect.width() > 16.
                    && rect.height() > 16.;
                let pause = !show && t.preview.paused && PAUSE.load(Ordering::Relaxed);
                if self.current == i && !show && !dialog && !covered {
                    let stop = pause
                        || t.idle
                            .since
                            .is_some_and(|since| since.elapsed() >= sleep::FREEZE);
                    t.preview
                        .update(ui, web, rect, u64::from(FPS.load(Ordering::Relaxed)), stop);
                } else {
                    t.preview.clear();
                }
                let was_active = t.foreground.swap(show, Ordering::AcqRel);
                // WebView2 can discard pending CapturePreview callbacks on SW_HIDE.
                // Keep the child outside the client rect until it has returned its frame.
                let parking = cfg!(windows)
                    && !show
                    && t.preview.capturing()
                    && self.current == i
                    && !covered
                    && !dialog;
                if parking && was_active {
                    let _ = web.focus_parent();
                }
                let rect = if parking {
                    Rect::from_min_size(pos2(-rect.width() - 4., -rect.height() - 4.), rect.size())
                } else {
                    rect
                };
                let scale = ui.ctx().pixels_per_point();
                let layout = (rect, scale);
                if (show || parking || visible && self.current == i && t.pending.is_some())
                    && t.bounds != Some(layout)
                {
                    let bounds = wry::Rect {
                        position: wry::dpi::PhysicalPosition::new(
                            (rect.min.x * scale) as i32,
                            (rect.min.y * scale) as i32,
                        )
                        .into(),
                        size: wry::dpi::PhysicalSize::new(
                            (rect.width() * scale) as u32,
                            (rect.height() * scale) as u32,
                        )
                        .into(),
                    };
                    if web.set_bounds(bounds).is_ok() {
                        t.bounds = Some(layout)
                    }
                }
                let present = (show || parking) && t.bounds == Some(layout);
                if present != t.visible && web.set_visible(present).is_ok() {
                    t.visible = present
                }
                if present
                    && show
                    && !was_active
                    && !self.focus_address
                    && !ui.memory(|m| m.has_focus(Id::new(("browser-address", t.id))))
                {
                    let _ = web.focus();
                }
                #[cfg(target_os = "linux")]
                if present {
                    web.paint(ui.ctx(), rect);
                }
                t.preview.pause(web, pause && !t.preview.capturing());
            }
            if let Some(host) = &self.context {
                host.count.set(self.tabs.len());
                #[cfg(target_os = "linux")]
                pump_gtk(ui.ctx());
            }
            changed
        }
    }

    #[test]
    fn failed_address_can_return_even_without_a_native_history_entry() {
        let mut browser = Browser::default();
        let old = "https://first.test/a";
        browser.restore(&[old.into()]);
        let tab = &mut browser.tabs[0];
        tab.request("https://broken.test/".into());
        assert!(tab.covered());
        tab.start();
        tab.failed.set(true);
        tab.receive_navigation(&Context::default());
        assert_eq!(tab.metadata(true)["canGoBack"], true);
        let meta = browser.command("browser_back", &json!({})).unwrap();
        assert_eq!(meta["loading"], true);
        let tab = &mut browser.tabs[0];
        assert!(!tab.failed.get() && tab.covered());
        assert_eq!(tab.address, old);
        tab.start();
        *tab.next.borrow_mut() = Some((old.into(), true));
        assert!(tab.receive_navigation(&Context::default()));
        assert!(!tab.covered());
    }
    #[test]
    fn queued_navigation_follows_its_tab_and_never_persists_edit_text() {
        let mut browser = Browser::default();
        browser.restore(&[
            "https://first.test/a".into(),
            "https://second.test/b".into(),
        ]);
        let previous = browser.current_page().unwrap();
        browser.navigate("https://new.test/c?ticket=private".into());
        assert_eq!(
            browser
                .command("browser_reload", &json!({"expectedRevision":previous.1}))
                .unwrap_err(),
            "STALE_REF"
        );
        assert_eq!(browser.tabs.len(), 2);
        assert!(browser.shortcut(Key::Tab, false));
        assert!(browser.tabs[0].queued);
        assert!(!browser.tabs[1].queued);
        browser.tabs[0].address = "https://unsent.test/path".into();
        assert_eq!(
            browser.saved(),
            ["https://new.test/c", "https://second.test/b"]
        );
        let state = browser.command("browser_list_tabs", &json!({})).unwrap();
        assert_eq!(state["activeTabId"], state["tabs"][1]["id"]);
        assert_eq!(state["tabs"][1]["lifecycle"], "sleeping");
        assert_eq!(state["tabs"][0]["url"], "https://new.test");
        assert!(!state.to_string().contains("private"));
        assert!(
            browser
                .command("browser_new_tab", &json!({"url":"example.test"}))
                .is_err()
        );
        assert!(
            browser
                .command("browser_new_tab", &json!({"url":null}))
                .is_err()
        );
        let background = &mut browser.tabs[0];
        background.start();
        *background.next.borrow_mut() = Some(("https://final.test/redirect".into(), true));
        assert!(background.receive_navigation(&Context::default()));
        assert_eq!(background.url(), "https://final.test/redirect");
        assert!(!background.loading);
        assert_eq!(browser.current, 1);
    }

    #[test]
    fn download_wait_survives_tab_switch_and_stays_bound_to_its_source() {
        let mut b = Browser::default();
        b.restore(&["https://one.test/".into(), "https://two.test/".into()]);
        let temp = tempfile::tempdir().unwrap();
        let id = b.current_page().unwrap().0;
        let book = b.transfers.get_or_insert_with(Default::default).clone();
        book.borrow_mut().sandbox = Some(temp.path().into());
        let url = "https://one.test/download";
        let file = book
            .borrow_mut()
            .start(id, url, std::path::Path::new("test.txt"))
            .unwrap();
        let args = json!({});
        let mut task = crate::page::Task::new(&b, "browser_download_wait", &args).unwrap();
        b.shortcut(Key::Tab, false);
        std::fs::write(&file, b"fixture").unwrap();
        book.borrow_mut().finish(id, url, Some(&file), true);
        let result = task
            .poll(&b, &Context::default(), "browser_download_wait", &args)
            .unwrap()
            .unwrap();
        assert_eq!(result["tabId"], id.to_string());
        assert_eq!(result["receivedBytes"], 7);
    }

    #[test]
    fn tab_shortcuts_cycle_reopen_and_leave_an_empty_card() {
        let mut b = Browser::default();
        b.restore(&[
            "https://a.test/".into(),
            "https://b.test/".into(),
            "https://c.test/".into(),
        ]);
        assert!(b.shortcut(Key::Tab, true));
        assert_eq!(b.current, 2);
        assert!(b.shortcut(Key::W, false));
        assert_eq!(b.current, 0);
        assert!(b.shortcut(Key::T, true));
        assert_eq!(b.current, 2);
        assert_eq!(b.summary_url(1), "https://c.test/");
        assert!(!b.shortcut(Key::W, true));
        assert!(b.shortcut(Key::T, false));
        assert_eq!(b.summary_url(1), DEFAULT_URL);
        b.discard_tabs();
        let ctx = Context::default();
        crate::fonts::apply(&ctx, &crate::settings::defaults());
        let _ = ctx.run(Default::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                b.toolbar(ui, 1, 1., true);
            });
        });
        assert!(b.tabs.is_empty());
        assert!(!b.shortcut(Key::Tab, true));
        assert!(!b.shortcut(Key::W, false));
        assert!(b.shortcut(Key::T, false));
    }

    #[test]
    fn popped_tabs_are_scoped_and_bounded() {
        let mut b = Browser::default();
        b.navigate("https://a.test/".to_owned());
        let (id, _) = b.current_page().unwrap();
        b.popups
            .borrow_mut()
            .push_back((id + 1, Tab::fresh(), false));
        assert!(!b.adopt_popups());
        b.popups.borrow_mut().push_back((id, Tab::fresh(), true));
        assert!(b.adopt_popups());
        assert_eq!(b.current, 0);
        b.popups
            .borrow_mut()
            .extend((0..MAX_TABS).map(|_| (id, Tab::fresh(), false)));
        assert!(b.adopt_popups());
        assert_eq!(b.tab_count(), MAX_TABS);
        assert!(!b.shortcut(Key::T, false));
        assert!(b.command("browser_new_tab", &json!({})).is_err());
    }

    #[test]
    fn successful_redirect_to_previous_url_unmasks_page() {
        let mut b = Browser::default();
        let home = "https://example.test/home";
        b.restore(&[home.into()]);
        b.navigate("https://example.test/redirect".into());
        let tab = &mut b.tabs[0];
        tab.start();
        *tab.next.borrow_mut() = Some((home.into(), false));
        assert!(!tab.receive_navigation(&Context::default()));
        assert!(tab.covered() && tab.loading);
        *tab.next.borrow_mut() = Some((home.into(), true));
        tab.receive_navigation(&Context::default());
        assert!(!tab.covered() && !tab.loading);
        assert_eq!(tab.url(), home);
    }

    #[test]
    fn redirect_after_hiding_browser_survives_restart() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        let mut w = crate::Workspace::default();
        let id = w.add(crate::BROWSER, &ctx).unwrap();
        let b = &mut w.cards[0].browser;
        b.navigate("https://example.test/redirect".into());
        b.tabs[0].start();
        w.hide_browser(id);
        let b = &mut w.parked_browser.as_mut().unwrap().browser;
        let final_url = "https://example.test/final";
        *b.tabs[0].next.borrow_mut() = Some((final_url.into(), true));
        assert!(b.maintain(&ctx, &[], false));
        assert_eq!(b.saved(), [final_url]);
        let mut app =
            crate::Canvas::from_workspace(&ctx, w, path.clone(), true, String::new(), false);
        assert!(app.save_now());
        let saved = crate::Workspace::load(&path).unwrap();
        assert_eq!(saved.parked_browser.unwrap().browser.saved(), [final_url]);
    }
}
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
pub use native::{Browser, policy, supports};
#[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
pub fn policy(_: &serde_json::Value) {}
#[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
pub fn supports(_: &str) -> bool {
    false
}
#[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
#[derive(Default)]
pub struct Browser(Vec<String>, Option<usize>);
#[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
impl Browser {
    pub(crate) fn audit_target(&self, _: &Value) -> Option<(u64, u64, String)> {
        None
    }
    pub fn navigate(&mut self, _: String) {}
    pub fn restore(&mut self, urls: &[String]) {
        self.0.extend(
            urls.iter()
                .take(MAX_TABS.saturating_sub(self.0.len()))
                .filter_map(|s| restorable(s)),
        )
    }
    pub fn tab_count(&self) -> usize {
        self.0.len()
    }
    pub fn saved(&self) -> Vec<String> {
        self.0.clone()
    }
    pub fn saved_active(&self) -> Option<usize> {
        self.1
    }
    pub fn select_restored_url(&mut self, url: &str) {
        if let Some(i) = self.0.iter().position(|candidate| candidate == url) {
            self.1 = Some(i);
        }
    }
    pub fn restore_active(&mut self, index: Option<usize>) {
        self.1 = index.filter(|i| *i < self.0.len());
    }
    pub fn show_downloads(&self, _: &mut Ui, _: usize, _: usize) -> bool {
        false
    }
    pub fn hide(&mut self) {}
    pub fn summary_url(&self, l: usize) -> String {
        crate::settings::text("newTab", l).into()
    }
    pub fn title(&self, l: usize) -> String {
        crate::settings::text("browser", l).into()
    }
    pub fn show(&mut self, ui: &mut Ui, _: &eframe::Frame, _: bool, l: usize, _: f32) -> bool {
        ui.label(
            [
                "Для браузера соберите с linux-webkit",
                "Build with linux-webkit to use the browser",
            ][l],
        );
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn navigation() {
        for s in [
            "file:///tmp/x",
            "javascript:alert(1)",
            "data:text/html,test",
            "https://a:b@localhost/",
            "ftp://example.com",
            "",
        ] {
            assert!(address(s).is_none())
        }
        assert_eq!(
            address("example.org").as_deref(),
            Some("https://example.org/")
        )
    }
    #[test]
    fn permission_origins_must_be_valid_and_match_including_port() {
        let page = "https://example.org/doc";
        assert!(same_permission_origin(
            page,
            "https://EXAMPLE.ORG:443/frame"
        ));
        for requester in [
            "https://example.org:444/",
            "http://example.org/",
            "https://a.example.org",
            "https://user:pass@example.org/",
            "file:///local",
            "",
        ] {
            assert!(!same_permission_origin(page, requester));
        }
        assert!(!same_permission_origin("", ""));
    }
}

use serde_json::Value;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
use serde_json::json;
use std::collections::VecDeque;
const ACTIVITY: &str = "browser-activity";
type Log = VecDeque<LogEntry>;
#[derive(Clone)]
struct LogEntry {
    time: String,
    label: [&'static str; 2],
    detail: String,
    download: bool,
}

// Keep the human UI log private. A new bridge on the same terminal is a different actor.
#[derive(Default)]
pub(crate) struct AgentActivity {
    sequence: u64,
    events: VecDeque<(String, Value)>,
}

impl AgentActivity {
    pub fn record(&mut self, owner: &str, mut row: Value) -> u64 {
        self.sequence += 1;
        row["sequence"] = serde_json::json!(self.sequence);
        row["agentId"] = row
            .as_object_mut()
            .unwrap()
            .remove("actorId")
            .unwrap_or_default();
        self.events.push_back((owner.to_owned(), row));
        if self.events.len() > 1000 {
            self.events.pop_front();
        }
        self.sequence
    }
    pub fn page(&self, owner: &str, args: &Value) -> Result<Value, String> {
        let mut cursor = args["cursor"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let limit = match args.get("limit") {
            Some(v) => v
                .as_u64()
                .filter(|n| (1..=1000).contains(n))
                .ok_or("Invalid activity limit")?,
            None => 1000,
        };
        let mut events = Vec::new();
        let mut bytes = 0;
        for (actor, event) in &self.events {
            let seq = event["sequence"].as_u64().unwrap();
            if seq <= cursor {
                continue;
            }
            if actor == owner {
                // Leave room for the envelope on the 128 KiB control channel.
                bytes += event.to_string().len() + 1;
                if bytes > 112 * 1024 {
                    break;
                }
                events.push(event);
            }
            cursor = seq;
            if events.len() == limit as usize {
                break;
            }
        }
        Ok(serde_json::json!({"events":events,"nextCursor":cursor.to_string()}))
    }
}

#[test]
fn activity_is_private_and_paginates_past_other_agents() {
    let mut log = AgentActivity::default();
    let mut record = |owner, operation: &str, ok: bool| {
        log.record(
            owner,
            serde_json::json!({"actorId":"agent-1","operation":operation,"ok":ok}),
        );
    };
    record("first-bridge", "browser_new_tab", true);
    record("second-bridge", "browser_close_tab", true);
    record("first-bridge", "browser_click", false);
    record("third-bridge", "browser_reload", true);
    let page = log
        .page("first-bridge", &serde_json::json!({"limit":1}))
        .unwrap();
    assert_eq!(page["nextCursor"], "1");
    assert_eq!(page["events"][0]["operation"], "browser_new_tab");
    let next = log
        .page(
            "first-bridge",
            &serde_json::json!({"cursor":page["nextCursor"]}),
        )
        .unwrap();
    assert_eq!(next["nextCursor"], "4");
    assert_eq!(next["events"].as_array().unwrap().len(), 1);
    assert_eq!(next["events"][0]["operation"], "browser_click");
    assert_eq!(next["events"][0]["ok"], false);
    assert!(!next.to_string().contains("bridge"));
    assert!(
        log.page("second-bridge", &serde_json::json!({"limit":0}))
            .is_err()
    );
}
#[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
pub const TOOLS: [&str; 0] = [];
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
pub const TOOLS: [&str; 23] = [
    "browser_list_tabs",
    "browser_new_tab",
    "browser_close_tab",
    "browser_activate_tab",
    "browser_navigate",
    "browser_back",
    "browser_forward",
    "browser_reload",
    "browser_observe",
    "browser_read_page",
    "browser_screenshot",
    "browser_click",
    "browser_hover",
    "browser_type",
    "browser_select",
    "browser_press",
    "browser_scroll",
    "browser_drag",
    "browser_wait_for",
    "browser_download_wait",
    "browser_upload",
    "browser_handle_dialog",
    "browser_get_activity",
];
pub fn record(ctx: &Context, label: [&'static str; 2], detail: &str, download: bool) {
    ctx.data_mut(|data| {
        let rows = data.get_temp_mut_or_default::<Log>(Id::new(ACTIVITY));
        rows.push_front(LogEntry {
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            label,
            detail: detail.chars().take(80).collect(),
            download,
        });
        rows.truncate(1000);
    });
}
pub fn recent(ctx: &Context, l: usize, downloads: bool) -> Vec<String> {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Log>(Id::new(ACTIVITY))
            .iter()
            .filter(|entry| !downloads || entry.download)
            .take(if downloads { 6 } else { 10 })
            .map(|entry| {
                let mut line = format!("{} · {}", entry.time, entry.label[l]);
                if !entry.detail.is_empty() {
                    line.push_str(" · ");
                    line.push_str(&entry.detail);
                }
                line
            })
            .collect()
    })
}
#[test]
fn activity_follows_current_locale_and_never_leaks_into_another_context() {
    let first = Context::default();
    let second = Context::default();
    record(
        &first,
        ["Переход", "Navigation"],
        "https://example.invalid",
        false,
    );
    record(
        &first,
        ["Загрузка завершена", "Download complete"],
        "",
        true,
    );
    assert!(recent(&second, 1, false).is_empty());
    let en = recent(&first, 1, false);
    assert!(en[0].ends_with("Download complete"));
    assert!(en[1].ends_with("Navigation · https://example.invalid"));
    assert!(recent(&first, 0, true)[0].ends_with("Загрузка завершена"));
    assert_eq!(recent(&first, 0, true).len(), 1);
}
pub fn public_url(raw: &str) -> String {
    Url::parse(raw)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_default()
}
fn duo_origin(url: &Url) -> Option<String> {
    let url::Host::Domain(host) = url.host()? else {
        return None;
    };
    let name = host.trim_end_matches('.');
    if !name.contains('.')
        || url.port().is_some()
        || name.split('.').any(str::is_empty)
        || [
            ".local",
            ".localhost",
            ".internal",
            ".lan",
            ".home",
            ".home.arpa",
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
    {
        return None;
    }
    Some(url.origin().ascii_serialization())
}
impl Browser {
    /// Browser metadata is limited to public origins. A page preview requires a separate grant.
    pub(crate) fn duo_sites(&self) -> Vec<String> {
        let mut sites = std::collections::BTreeSet::new();
        for raw in self.saved() {
            if let Some(origin) = navigation_url(&raw).as_ref().and_then(duo_origin) {
                sites.insert(origin);
            }
        }
        sites.into_iter().collect()
    }
}
#[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
impl Browser {
    pub fn command(&mut self, _: &str, _: &Value) -> Result<Value, String> {
        Err("Браузер не входит в эту сборку".into())
    }
}

#[cfg(all(test, any(not(target_os = "linux"), feature = "linux-webkit")))]
#[test]
fn browser_does_not_reuse_tab_ids_or_export_private_urls() {
    let mut b = Browser::default();
    b.restore(&["https://example.org/path?q=private#frag".into()]);
    let tabs = b.command("browser_list_tabs", &json!({})).unwrap();
    assert!(!tabs.to_string().contains("private"));
    assert!(!tabs.to_string().contains("path"));
    assert_eq!(b.saved(), ["https://example.org/path"]);
    let id = &tabs["tabs"][0]["tabId"];
    assert_eq!(
        b.command(
            "browser_navigate",
            &json!({"tabId":id,"expectedRevision":999,"url":"https://example.org/"})
        )
        .unwrap_err(),
        "STALE_REF"
    );
    assert!(
        b.command(
            "browser_navigate",
            &json!({"tabId":id,"url":"file:///tmp/data"})
        )
        .is_err()
    );
    b.command("browser_close_tab", &json!({"tabId":id}))
        .unwrap();
    let new = b.command("browser_new_tab", &json!({})).unwrap();
    assert_ne!(new["tabId"], *id);
    assert!(
        b.command("browser_close_tab", &json!({"tabId":id}))
            .is_err()
    );
}

#[cfg(all(target_os = "linux", feature = "linux-webkit"))]
pub fn pump_gtk(ctx: &Context) {
    for _ in 0..16 {
        if !gtk::events_pending() {
            break;
        }
        gtk::main_iteration_do(false);
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(20));
}

#[cfg(all(target_os = "linux", feature = "linux-webkit"))]
pub fn init_gtk(frame: &eframe::Frame) -> Result<(), String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = frame.window_handle().map_err(|e| e.to_string())?;
    if !matches!(
        handle.as_raw(),
        RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_) | RawWindowHandle::Wayland(_)
    ) {
        return Err("Встроенный браузер требует X11 или Wayland".into());
    }
    gtk::init().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn permission_key(k: &str) -> Option<&'static str> {
    Some(match k {
        "browserCamera" => "camera",
        "browserMicrophone" => "microphone",
        "browserGeolocation" => "geolocation",
        "browserNotifications" => "notifications",
        "browserKeyboardLock" => "keyboardLock",
        "browserFullscreen" => "fullscreen",
        "browserSpeakerSelection" => "speaker-selection",
        "browserPointerLock" => "pointerLock",
        "browserClipboardRead" => "clipboard-read",
        "browserClipboardWrite" => "clipboard-sanitized-write",
        "browserIdleDetection" => "idle-detection",
        "browserWindowManagement" => "window-management",
        "browserMediaKeySystem" => "mediaKeySystem",
        "browserMidi" => "midi",
        "browserMidiSysex" => "midiSysex",
        _ => return None,
    })
}
pub fn select_site(ui: &mut Ui, site: &mut String, cards: &[crate::Card], prefs: &Value, l: usize) {
    let mut sites = std::collections::BTreeSet::new();
    for c in cards.iter().filter(|c| c.kind == crate::BROWSER) {
        for url in c.browser.saved() {
            let origin = public_url(&url);
            if !origin.is_empty() {
                sites.insert(origin);
            }
        }
    }
    if let Some(grants) = prefs["browserSitePermissions"].as_object() {
        sites.extend(
            grants
                .keys()
                .filter(|s| !s.is_empty() && public_url(s) == **s)
                .cloned(),
        );
    }
    if !sites.contains(site) {
        *site = sites.first().cloned().unwrap_or_default()
    }
    if sites.is_empty() {
        ui.weak(
            [
                "Откройте сайт в браузере холста",
                "Open a website in the canvas browser",
            ][l],
        );
        return;
    }
    ComboBox::from_id_salt("permissions-site")
        .selected_text(site.as_str())
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for origin in sites {
                ui.selectable_value(site, origin.clone(), origin);
            }
        });
    ui.small(["После включения сайт сможет запросить доступ у системного браузера. Уже выданное разрешение может действовать до перезагрузки страницы.","When enabled the browser can ask for permission. Existing grants may apply until reload."][l]);
}
pub fn toggle_site(ui: &mut Ui, site: &str, p: &mut Value, key: &str, l: usize) -> bool {
    let saved = p["browserSitePermissions"][site]
        .as_array()
        .is_some_and(|a| a.iter().any(|s| s == key));
    if !supports(key) {
        // A profile may have grants from a different WebView. Allow revocation
        // on this OS without creating permissions that this engine can't enforce.
        let engine = if cfg!(windows) {
            "WebView2"
        } else if cfg!(target_os = "macos") {
            "WKWebView"
        } else {
            "WebKitGTK"
        };
        ui.weak(format!(
            "{engine} · {}",
            ["Нет управления из приложения", "No in-app control"][l]
        ));
        return saved
            && ui
                .small_button(["Отозвать сохранённое разрешение", "Remove saved grant"][l])
                .clicked()
            && set_grant(p, site, key, false);
    }
    let mut flags = serde_json::json!({"on":saved});
    if ui
        .add_enabled_ui(!site.is_empty(), |ui| {
            crate::appearance::switch(ui, &mut flags, "on")
        })
        .inner
    {
        return set_grant(p, site, key, flags["on"] == true);
    }
    false
}
fn set_grant(p: &mut Value, site: &str, key: &str, on: bool) -> bool {
    if site.is_empty() || public_url(site) != site || (on && !supports(key)) {
        return false;
    }
    if !p["browserSitePermissions"].is_object() {
        p["browserSitePermissions"] = serde_json::json!({});
    }
    let rules = p["browserSitePermissions"].as_object_mut().unwrap();
    if !rules.contains_key(site) && rules.len() >= 256 {
        return false;
    }
    let values = rules.entry(site).or_insert_with(|| serde_json::json!([]));
    if !values.is_array() {
        *values = serde_json::json!([])
    }
    let grants = values.as_array_mut().unwrap();
    grants.retain(|v| v != key);
    if on {
        grants.push(Value::String(key.to_owned()));
    }
    if grants.is_empty() {
        rules.remove(site);
    }
    true
}
#[cfg(all(test, any(not(target_os = "linux"), feature = "linux-webkit")))]
#[test]
fn grants_remain_scoped_to_an_origin() {
    let mut p = crate::settings::defaults();
    let site = "https://example.org";
    assert!(!set_grant(&mut p, "file:///tmp/docs", "camera", true));
    assert!(!set_grant(&mut p, "https://example.org/x", "camera", true));
    assert!(set_grant(&mut p, site, "camera", true));
    assert!(set_grant(&mut p, site, "camera", true));
    assert_eq!(p["browserSitePermissions"][site], json!(["camera"]));
    assert!(p["browserSitePermissions"]["https://example.org:8888"].is_null());
    assert!(set_grant(&mut p, site, "camera", false));
    assert!(p["browserSitePermissions"][site].is_null());
    p["browserSitePermissions"][site] = json!(["camera", "keyboardLock"]);
    assert!(!set_grant(&mut p, site, "keyboardLock", true));
    assert!(set_grant(&mut p, site, "keyboardLock", false));
    assert_eq!(p["browserSitePermissions"][site], json!(["camera"]));
}

#[test]
fn human_navigation_supports_local_ports_and_queries_without_interpreting_script_urls() {
    assert_eq!(
        human_address("localhost:3000/ui").unwrap(),
        "http://localhost:3000/ui"
    );
    assert_eq!(human_address("[::1]:8080").unwrap(), "http://[::1]:8080/");
    assert_eq!(
        human_address("example.org:9090").unwrap(),
        "https://example.org:9090/"
    );
    let search = Url::parse(&human_address("два слова").unwrap()).unwrap();
    assert_eq!(search.query_pairs().next().unwrap().1, "два слова");
    for address in [
        "https://access:pass@example.org",
        "file:///local",
        "javascript:alert(1)",
    ] {
        assert!(human_address(address).is_none());
    }
}

#[cfg(all(test, any(not(target_os = "linux"), feature = "linux-webkit")))]
#[test]
fn hidden_browser_keeps_live_tabs_and_respects_persistence() {
    use crate::workspace::{BROWSER, Workspace};
    let ctx = Context::default();
    let mut w = Workspace::default();
    w.prefs["browserRestoreTabs"] = json!(true);
    let id = w.add(BROWSER, &ctx).unwrap();
    let b = &mut w.cards[0].browser;
    b.restore(&[
        "https://example.org/first?secret=ignored".into(),
        "https://example.org/second".into(),
    ]);
    let first = b.current_page().unwrap();
    let other = b.command("browser_list_tabs", &json!({})).unwrap()["tabs"][1]["tabId"].clone();
    b.command("browser_activate_tab", &json!({"tabId":other}))
        .unwrap();
    let second = b.current_page().unwrap();
    w.hide_browser(id);
    assert!(w.cards.is_empty());
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("workspace.json");
    w.save(&path).unwrap();
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("secret=ignored")
    );
    let mut copy = Workspace::load(&path).unwrap();
    assert!(copy.cards.is_empty());
    assert_eq!(copy.add(BROWSER, &ctx), Some(id));
    assert_eq!(copy.cards[0].browser.tab_count(), 2);
    assert_eq!(
        copy.cards[0].browser.summary_url(1),
        "https://example.org/second"
    );
    assert_eq!(w.add(BROWSER, &ctx), Some(id));
    assert_eq!(w.add(BROWSER, &ctx), Some(id));
    assert_eq!(w.cards.len(), 1);
    assert_eq!(w.cards[0].browser.current_page(), Ok(second));
    w.cards[0]
        .browser
        .command("browser_close_tab", &json!({"tabId":first.0.to_string()}))
        .unwrap();
    assert_eq!(w.cards[0].browser.current_page(), Ok(second));
    w.hide_browser(id);
    w.prefs["browserRestoreTabs"] = json!(false);
    w.save(&path).unwrap();
    assert!(Workspace::load(&path).unwrap().parked_browser.is_none());
}

#[cfg(all(test, any(not(target_os = "linux"), feature = "linux-webkit")))]
#[test]
fn original_tabs_retain_order_active_selection_and_bounds_without_secrets() {
    use crate::workspace::{BROWSER, Workspace};
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path().join("browser-state.json");
    let state = json!({
        "version":1, "activeTabId":"second", "tabs":[
            {"id":"first","url":"https://example.org/one?token=hidden"},
            {"id":"first","url":"https://example.org/duplicate"},
            {"id":"second","url":"file:///tmp/hidden"},
            {"id":"second","url":"https://example.org/two#hidden"},
            {"id":"third","url":"https://user:hidden@example.org/"},
            {"id":"bad id","url":"https://example.org/bad"},
            {"id":"relative","url":"relative/path"}
        ]
    })
    .to_string();
    std::fs::write(&store, &state).unwrap();
    let settings = temp.path().join("settings.json");
    std::fs::write(
        &settings,
        json!({"browserCanvas":{
            "position":{"x":-25,"y":300},"size":{"width":420,"height":1200}
        }})
        .to_string(),
    )
    .unwrap();
    let mut w = Workspace::default();
    w.inherit_layout(temp.path()).unwrap();
    w.inherit_layout(temp.path()).unwrap();
    assert_eq!(w.cards.len(), 1);
    let card = &w.cards[0];
    assert_eq!(card.kind, BROWSER);
    assert_eq!(card.xy, [-25., 300.]);
    assert_eq!(card.wh, [560., 1100.]);
    assert_eq!(
        card.browser.saved(),
        ["https://example.org/one", "https://example.org/two"]
    );
    assert_eq!(card.browser.summary_url(1), "https://example.org/two");
    assert!(!serde_json::to_string(&w).unwrap().contains("hidden"));
    assert_eq!(std::fs::read_to_string(store).unwrap(), state);
    let mut disabled = Workspace::default();
    disabled.prefs["browserRestoreTabs"] = json!(false);
    disabled.inherit_layout(temp.path()).unwrap();
    assert!(disabled.cards.is_empty() && disabled.parked_browser.is_none());
    std::fs::write(settings, "{}").unwrap();
    let mut hidden = Workspace::default();
    hidden.inherit_layout(temp.path()).unwrap();
    assert!(hidden.cards.is_empty());
    assert_eq!(
        hidden.parked_browser.unwrap().browser.summary_url(1),
        "https://example.org/two"
    );
}
