//! Temporary, origin-scoped tabs for an explicitly approved Duo guest.
//! These tabs do not enter Browser.tabs, the host's closed-tab stack or workspace files.
use super::{Browser, MAX_TABS, duo_origin, navigation_url};
use crate::{browser_dialog::Dialogs, embedded};
use eframe::egui::*;
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::VecDeque,
    rc::Rc,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const DENIED: &str = "Duo navigation is unavailable";
const DEPTH: usize = 64;
static NEXT: AtomicU64 = AtomicU64::new(1 << 63);
struct Lease {
    origin: String,
    nonce: String,
    until: Instant,
    revoked: AtomicBool,
}
impl Lease {
    fn live(&self) -> bool {
        !self.revoked.load(Ordering::Acquire) && Instant::now() < self.until
    }
    fn address(&self, input: &str) -> Option<String> {
        let raw = input.trim();
        if raw.is_empty()
            || raw.len() > 2048
            || raw.contains('\\')
            || raw.chars().any(char::is_control)
        {
            return None;
        }
        let url = if raw.starts_with('/') && !raw.starts_with("//") {
            navigation_url(&format!("{}{raw}", self.origin))?
        } else if raw.contains("://") {
            navigation_url(raw)?
        } else {
            let (scheme, _) = self.origin.split_once("://")?;
            navigation_url(&format!("{scheme}://{raw}"))?
        };
        if duo_origin(&url).as_ref() != Some(&self.origin)
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return None;
        }
        Some(url.into())
    }
}
pub(crate) struct Permit {
    card: u64,
    lease: Arc<Lease>,
}
impl Permit {
    pub(crate) fn new(card: u64, origin: &str, until: Instant) -> Option<Self> {
        let url = navigation_url(origin)?;
        if url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || duo_origin(&url).as_deref() != Some(origin)
            || until <= Instant::now()
        {
            return None;
        }
        Some(Self {
            card,
            lease: Arc::new(Lease {
                origin: origin.into(),
                nonce: crate::pairing::id(16).ok()?,
                until: until.min(Instant::now() + Duration::from_secs(300)),
                revoked: AtomicBool::new(false),
            }),
        })
    }
    pub(crate) fn card(&self) -> u64 {
        self.card
    }
    pub(crate) fn live(&self) -> bool {
        self.lease.live()
    }
    pub(crate) fn origin(&self) -> &str {
        &self.lease.origin
    }
    pub(crate) fn matches(&self, request: &Value) -> bool {
        self.live()
            && request
                .get("duoNavigationId")
                .is_none_or(|v| v == &self.lease.nonce)
    }
    fn session(&self, window: &Session) -> bool {
        window.access.ptr_eq(&Arc::downgrade(&self.lease)) && self.live()
    }
    pub(crate) fn snapshot(&self, browser: &Browser) -> Option<Value> {
        if !self.live() {
            return None;
        }
        let session = browser.duo_window.as_ref().filter(|s| self.session(s));
        let tabs: Vec<_> = session
            .into_iter()
            .flat_map(|s| s.tabs.iter())
            .map(|t| t.summary(self.origin()))
            .collect();
        let active = session.and_then(|s| s.tabs.get(s.current));
        Some(json!({
            "tabs":tabs,"activeTabId":active.map(|t|t.alias.as_str()),"visible":session.is_some_and(|s|s.open),
            "agents":[],"downloads":[],"pendingDialog":null,
            "duoNavigation":{"origin":self.origin(),"id":self.lease.nonce},
            "duoFrameAvailable":false,"duoInputAllowed":false
        }))
    }
    pub(crate) fn apply(&self, browser: &mut Browser, command: &Value) -> Result<(), String> {
        if !self.matches(command) {
            return Err(DENIED.into());
        }
        let args = command["args"].as_array().ok_or(DENIED)?;
        let channel = command["channel"].as_str().ok_or(DENIED)?;
        let capacity = MAX_TABS.saturating_sub(browser.tab_count());
        if browser
            .duo_window
            .as_ref()
            .is_some_and(|s| !self.session(s))
        {
            browser.duo_window = None;
        }
        let window = browser.duo_window.get_or_insert_with(|| Session {
            access: Arc::downgrade(&self.lease),
            tabs: Vec::new(),
            current: 0,
            closed: VecDeque::new(),
            open: false,
            capacity,
        });
        window.capacity = capacity;
        window
            .apply(&self.lease, channel, args)
            .ok_or_else(|| DENIED.to_owned())
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.lease.revoked.store(true, Ordering::Release);
    }
}

struct View {
    dialogs: Dialogs,
    web: embedded::WebView,
    ready: Rc<Cell<bool>>,
    visible: bool,
    started: Instant,
}
impl View {
    fn mount(
        frame: &eframe::Frame,
        ctx: &Context,
        access: Weak<Lease>,
        address: &str,
    ) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        crate::browser::init_gtk(frame)?;
        let ready = Rc::new(Cell::new(false));
        let builder = Self::builder(ctx, access.clone(), address, ready.clone());
        let web = embedded::build(builder, frame)?;
        let view = Self::attach(web, ready, ctx)?;
        if !access
            .upgrade()
            .is_some_and(|lease| lease.live() && lease.address(address).as_deref() == Some(address))
        {
            return Err(DENIED.into());
        }
        view.web.load_url(address).map_err(|_| DENIED)?;
        Ok(view)
    }
    fn builder(
        ctx: &Context,
        access: Weak<Lease>,
        address: &str,
        loaded: Rc<Cell<bool>>,
    ) -> wry::WebViewBuilder<'static> {
        let target = address.to_owned();
        let success = target.clone();
        let repaint = ctx.clone();
        // Reserve the top-level document for the agreed URL. A redirect, link,
        // upload, download or popup cannot extend the navigation grant.
        wry::WebViewBuilder::new()
            .with_incognito(true)
            .with_visible(false)
            .with_devtools(false)
            .with_clipboard(false)
            .with_navigation_handler(move |url| {
                access
                    .upgrade()
                    .is_some_and(|lease| lease.live() && url == target)
            })
            .with_permission_handler(|_| wry::PermissionResponse::Deny)
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_on_page_load_handler(move |event, url| {
                loaded.set(matches!(event, wry::PageLoadEvent::Finished) && url == success);
                repaint.request_repaint();
            })
    }
    // The WebView must confirm an ephemeral store before the first navigation.
    // Some older WebView2 runtimes lack support for InPrivate controller options.
    fn attach(
        web: embedded::WebView,
        ready: Rc<Cell<bool>>,
        ctx: &Context,
    ) -> Result<Self, String> {
        #[cfg(windows)]
        {
            use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_13;
            use windows::core::Interface;
            use wry::WebViewExtWindows;
            let controller = web
                .webview()
                .cast::<ICoreWebView2_13>()
                .map_err(|_| DENIED)?;
            let mut private = windows::core::BOOL::default();
            // The controller is alive on its owning apartment and private is an out parameter.
            unsafe {
                controller
                    .Profile()
                    .and_then(|p| p.IsInPrivateModeEnabled(&mut private))
            }
            .map_err(|_| DENIED)?;
            if !private.as_bool() {
                return Err(DENIED.into());
            }
        }
        #[cfg(target_os = "macos")]
        {
            use wry::WebViewExtMacOS;
            // Wry owns this WKWebView on the main thread.
            if unsafe {
                web.webview()
                    .configuration()
                    .websiteDataStore()
                    .isPersistent()
            } {
                return Err(DENIED.into());
            }
        }
        #[cfg(target_os = "linux")]
        {
            use webkit2gtk::{AuthenticationRequestExt, FileChooserRequestExt, WebViewExt};
            use wry::WebViewExtUnix;
            if !web.webview().is_ephemeral() {
                return Err(DENIED.into());
            }
            web.webview().connect_run_file_chooser(|_, req| {
                req.cancel();
                true
            });
            web.webview().connect_authenticate(|_, req| {
                req.cancel();
                true
            });
        }
        let mut dialogs = Dialogs::default();
        dialogs.bind(&web, ctx)?;
        Ok(Self {
            web,
            dialogs,
            ready,
            visible: false,
            started: Instant::now(),
        })
    }
    fn hide(&mut self) {
        if self.visible {
            let _ = self.web.focus_parent();
            let _ = self.web.set_visible(false);
            self.visible = false;
        }
    }
    fn show(&mut self, ui: &mut Ui, rect: Rect) -> Result<(), String> {
        let scale = ui.ctx().pixels_per_point();
        let bounds = wry::Rect {
            position: wry::dpi::PhysicalPosition::new(
                (rect.left() * scale) as i32,
                (rect.top() * scale) as i32,
            )
            .into(),
            size: wry::dpi::PhysicalSize::new(
                (rect.width() * scale) as u32,
                (rect.height() * scale) as u32,
            )
            .into(),
        };
        self.web.set_bounds(bounds).map_err(|_| DENIED)?;
        if !self.visible {
            self.web.set_visible(true).map_err(|_| DENIED)?;
            self.visible = true;
        }
        #[cfg(target_os = "linux")]
        self.web.paint(ui.ctx(), rect);
        Ok(())
    }
}
struct Tab {
    id: u64,
    alias: String,
    history: VecDeque<String>,
    cursor: usize,
    revision: u64,
    view: Option<View>,
    failed: bool,
}
impl Tab {
    fn address(&self) -> &str {
        &self.history[self.cursor]
    }
    fn summary(&self, origin: &str) -> Value {
        let loaded = self.view.as_ref().is_some_and(|v| v.ready.get());
        let mut snapshot = json!({"id":self.alias,"url":origin,"title":origin,
            "canGoBack":self.cursor>0,"canGoForward":self.cursor+1<self.history.len(),
            "documentRevision":self.revision,"loading":!loaded&&!self.failed,
            "status":if self.failed{"error"}else if loaded{"ready"}else{"loading"},
            "favicon":null,"agents":[],"crashState":null});
        if self.view.is_none() && !self.failed {
            snapshot["lifecycle"] = json!("sleeping");
        }
        snapshot
    }
    fn hide(&mut self) {
        if let Some(view) = &mut self.view {
            view.hide()
        }
    }
    fn reset(&mut self) {
        self.hide();
        self.view = None;
        self.failed = false;
        self.revision = self.revision.saturating_add(1);
    }
    fn navigate(&mut self, url: String) {
        self.history.truncate(self.cursor + 1);
        if self.history.len() >= DEPTH {
            self.history.pop_front();
        }
        self.history.push_back(url);
        self.cursor = self.history.len() - 1;
        self.reset();
    }
    fn document(&self) -> Option<&View> {
        let view = self.view.as_ref()?;
        if self.failed
            || !view.ready.get()
            || view.dialogs.active()
            || view.web.url().ok().as_deref() != Some(self.address())
        {
            return None;
        }
        Some(view)
    }
}
pub(super) struct Session {
    access: Weak<Lease>,
    tabs: Vec<Tab>,
    current: usize,
    closed: VecDeque<String>,
    open: bool,
    capacity: usize,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.hide();
    }
}
impl Session {
    pub(super) fn live(&self) -> bool {
        self.access.upgrade().is_some_and(|p| p.live())
    }
    pub(super) fn active(&self) -> bool {
        self.live() && self.open
    }
    fn select(&mut self, n: usize) {
        if self.current != n {
            self.hide();
        }
        self.current = n;
    }
    fn add(&mut self, address: String) -> Option<()> {
        if self.tabs.len() >= self.capacity {
            return None;
        }
        let tab = Tab {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            alias: crate::pairing::id(16).ok()?,
            history: VecDeque::from([address]),
            cursor: 0,
            revision: 1,
            view: None,
            failed: false,
        };
        self.select(self.tabs.len());
        self.tabs.push(tab);
        self.open = true;
        Some(())
    }
    fn close_tab(&mut self, n: usize) {
        let mut tab = self.tabs.remove(n);
        tab.hide();
        if self.closed.len() >= MAX_TABS {
            self.closed.pop_front();
        }
        self.closed.push_back(tab.address().to_owned());
        self.current = if n == self.current {
            0
        } else if n < self.current {
            self.current - 1
        } else {
            self.current
        };
    }
    fn tab(&self, key: &Value) -> Option<usize> {
        let key = key.as_str()?;
        self.tabs.iter().position(|t| t.alias == key)
    }
    fn apply(&mut self, access: &Lease, channel: &str, args: &[Value]) -> Option<()> {
        if !access.live() {
            return None;
        }
        match (channel, args) {
            ("browser:open" | "browser:new-tab", [] | [_]) => {
                let value = match args.first() {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(access.address(v.as_str()?)?),
                };
                if channel == "browser:new-tab" || self.tabs.is_empty() {
                    self.add(value.unwrap_or_else(|| format!("{}/", access.origin)))?;
                } else if let Some(url) = value {
                    self.tabs.get_mut(self.current)?.navigate(url);
                }
                self.open = true;
            }
            ("browser:close", []) => {
                self.hide();
                self.open = false;
            }
            ("browser:close-all-tabs", []) => {
                self.hide();
                self.tabs.clear();
                self.current = 0;
            }
            ("browser:select-tab", [id]) => {
                self.select(self.tab(id)?);
                self.open = true;
            }
            ("browser:close-tab", [id]) => self.close_tab(self.tab(id)?),
            ("browser:navigate", [id, value]) => {
                let index = self.tab(id)?;
                let url = access.address(value.as_str()?)?;
                self.tabs[index].navigate(url);
            }
            ("browser:back" | "browser:forward" | "browser:reload", [id]) => {
                let index = self.tab(id)?;
                let tab = &mut self.tabs[index];
                match channel {
                    "browser:back" if tab.cursor > 0 => tab.cursor -= 1,
                    "browser:forward" if tab.cursor + 1 < tab.history.len() => tab.cursor += 1,
                    "browser:reload" => (),
                    _ => return Some(()),
                }
                tab.reset();
            }
            ("browser:tab-action", [action]) => match action.as_str()? {
                "new" => self.add(format!("{}/", access.origin))?,
                "reopen" => {
                    if let Some(address) = self.closed.back() {
                        self.add(address.clone())?;
                        self.closed.pop_back();
                    }
                }
                "next" | "previous" => {
                    let len = self.tabs.len();
                    if len > 1 {
                        self.select(
                            (self.current + if action == "next" { 1 } else { len - 1 }) % len,
                        );
                    }
                }
                "close" => {
                    if self.current < self.tabs.len() {
                        self.close_tab(self.current)
                    }
                }
                _ => return None,
            },
            _ => return None,
        }
        Some(())
    }
    pub(super) fn hide(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.current) {
            tab.hide();
        }
    }
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        frame: &eframe::Frame,
        visible: bool,
        l: usize,
        z: f32,
    ) {
        let Some(access) = self.access.upgrade().filter(|p| p.live()) else {
            self.hide();
            return;
        };
        let area = ui.max_rect().intersect(ui.clip_rect());
        let header = area.with_max_y(area.top() + 38. * z);
        let mut stop = false;
        ui.scope_builder(UiBuilder::new().max_rect(header), |ui| {
            ui.horizontal_centered(|ui| {
                ui.strong("Duo");
                if ui
                    .button(["Отозвать навигацию", "Revoke browsing"][l])
                    .clicked()
                {
                    stop = true
                }
                ui.add(Label::new(&access.origin).truncate());
            })
        });
        let rect = area.with_min_y(header.bottom());
        if stop {
            access.revoked.store(true, Ordering::Release);
            self.hide();
            ui.ctx().request_repaint();
            return;
        }
        if !visible || rect.width() <= 16. || rect.height() <= 16. {
            self.hide();
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.current) else {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                ["Все гостевые вкладки закрыты", "Guest tabs closed"][l],
                FontId::proportional(16.),
                ui.visuals().text_color(),
            );
            return;
        };
        if tab.view.is_none() && !tab.failed {
            match View::mount(frame, ui.ctx(), self.access.clone(), tab.address()) {
                Ok(v) => tab.view = Some(v),
                Err(_) => tab.failed = true,
            }
        }
        if let Some(view) = &mut tab.view {
            if view.dialogs.active() {
                let _ = view.dialogs.respond(false, None);
            }
            if !view.ready.get() && view.started.elapsed() > Duration::from_secs(60)
                || view.show(ui, rect).is_err()
            {
                view.hide();
                tab.failed = true;
                tab.view = None;
            }
        }
        if tab.failed {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                ["Страница недоступна", "Page unavailable"][l],
                FontId::proportional(16.),
                ui.visuals().text_color(),
            );
        }
        #[cfg(target_os = "linux")]
        crate::browser::pump_gtk(ui.ctx());
        ui.ctx().request_repaint_after(Duration::from_millis(125));
    }
}
impl Browser {
    pub(crate) fn duo_alias(&self) -> Option<String> {
        let window = self.duo_window.as_ref().filter(|w| w.active())?;
        Some(window.tabs.get(window.current)?.alias.clone())
    }
    pub(super) fn guest_document(&self) -> Option<(u64, u64, String)> {
        let window = self.duo_window.as_ref().filter(|w| w.active())?;
        let t = window.tabs.get(window.current)?;
        t.document()?;
        Some((t.id, t.revision, t.address().into()))
    }
    pub(crate) fn duo_web(&self) -> Option<&wry::WebView> {
        if let Some(window) = self.duo_window.as_ref().filter(|w| w.live()) {
            if !window.active() {
                return None;
            }
            let view = window.tabs.get(window.current)?.document()?;
            return view.visible.then_some(&view.web);
        }
        self.visible_web()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ORIGIN: &str = "https://duo.invalid";
    fn grant() -> Permit {
        Permit::new(4, ORIGIN, Instant::now() + Duration::from_secs(300)).unwrap()
    }
    fn request(channel: &str, args: Value) -> Value {
        json!({"action":"resource","channel":channel,"args":args})
    }
    fn apply(b: &mut Browser, p: &Permit, channel: &str, args: Value) -> Value {
        let command = request(channel, args);
        p.apply(b, &command).unwrap();
        let snapshot = p.snapshot(b).unwrap();
        for private in [
            "/owner",
            "/private",
            "unrelated.invalid",
            "/step",
            "/temp",
            "/closed",
            "login",
        ] {
            assert!(!snapshot.to_string().contains(private));
        }
        assert_eq!(snapshot["duoFrameAvailable"], false);
        assert_eq!(snapshot["duoInputAllowed"], false);
        snapshot
    }
    fn current(b: &Browser) -> &Tab {
        let s = b.duo_window.as_ref().unwrap();
        &s.tabs[s.current]
    }
    #[test]
    fn upstream_commands_use_only_guest_history_and_keep_the_owner_session_intact() {
        let mut b = Browser::default();
        b.restore(&[
            "https://duo.invalid/owner".into(),
            "https://unrelated.invalid/private".into(),
            "https://duo.invalid/closed".into(),
        ]);
        b.restore_active(Some(2));
        assert!(b.shortcut(Key::W, false));
        let original = b.saved();
        let selected = b.current_page().unwrap();
        let p = grant();
        assert_eq!(p.snapshot(&b).unwrap()["tabs"], json!([]));
        assert_eq!(
            apply(&mut b, &p, "browser:tab-action", json!(["reopen"]))["tabs"],
            json!([])
        );
        let first = apply(&mut b, &p, "browser:open", json!([null]));
        assert_eq!(first["tabs"][0]["status"], "loading");
        assert_eq!(first["tabs"][0]["lifecycle"], "sleeping");
        let a = first["activeTabId"].clone();
        assert!(crate::pairing::valid(a.as_str().unwrap(), 16));
        assert_eq!(current(&b).address(), format!("{ORIGIN}/"));
        let moved = apply(&mut b, &p, "browser:navigate", json!([a, "/step"]));
        assert_eq!(moved["tabs"][0]["canGoBack"], true);
        assert_eq!(current(&b).address(), format!("{ORIGIN}/step"));
        let back = apply(&mut b, &p, "browser:back", json!([a]));
        assert_eq!(back["tabs"][0]["canGoForward"], true);
        apply(&mut b, &p, "browser:forward", json!([a]));
        let old = current(&b).revision;
        let reload = apply(&mut b, &p, "browser:reload", json!([a]));
        assert_eq!(reload["tabs"][0]["documentRevision"], old + 1);
        let second = apply(
            &mut b,
            &p,
            "browser:new-tab",
            json!(["https://duo.invalid/temp"]),
        );
        let c = second["activeTabId"].clone();
        assert_ne!(a, c);
        assert_eq!(second["tabs"].as_array().unwrap().len(), 2);
        for (action, id) in [("next", &a), ("previous", &c)] {
            assert_eq!(
                apply(&mut b, &p, "browser:tab-action", json!([action]))["activeTabId"],
                *id
            );
        }
        assert_eq!(
            apply(&mut b, &p, "browser:select-tab", json!([a]))["activeTabId"],
            a
        );
        apply(&mut b, &p, "browser:close-tab", json!([c]));
        assert_eq!(current(&b).address(), format!("{ORIGIN}/step"));
        apply(&mut b, &p, "browser:tab-action", json!(["reopen"]));
        assert_eq!(current(&b).address(), format!("{ORIGIN}/temp"));
        assert_ne!(current(&b).alias, c.as_str().unwrap());
        apply(&mut b, &p, "browser:tab-action", json!(["new"]));
        apply(&mut b, &p, "browser:tab-action", json!(["close"]));
        assert_eq!(current(&b).alias, a.as_str().unwrap());
        let closed = apply(&mut b, &p, "browser:close", json!([]));
        assert_eq!(closed["visible"], false);
        assert_eq!(closed["tabs"].as_array().unwrap().len(), 2);
        let reopened = apply(&mut b, &p, "browser:open", json!(["/step2"]));
        assert_eq!(reopened["activeTabId"], a);
        assert_eq!(current(&b).address(), format!("{ORIGIN}/step2"));
        assert_eq!(
            apply(&mut b, &p, "browser:close-all-tabs", json!([]))["tabs"],
            json!([])
        );
        assert_eq!(original, b.saved());
        assert_eq!(selected, b.current_page().unwrap());
        drop(p);
        b.maintain(&Context::default(), &[], false);
        assert!(b.duo_window.is_none());
        assert!(b.shortcut(Key::T, true));
        assert_eq!(b.saved().last().unwrap(), "https://duo.invalid/closed");
    }
    #[test]
    fn only_the_approved_origin_valid_ids_and_session_are_accepted() {
        let until = Instant::now() + Duration::from_secs(100);
        for site in [
            "file:///tmp",
            "https://localhost",
            "https://printer.local",
            "https://127.0.0.1",
            "https://private.invalid:9000",
            "https://duo.invalid/extra",
            "https://duo.invalid?foo=bar",
        ] {
            assert!(Permit::new(4, site, until).is_none(), "{site}");
        }
        assert!(Permit::new(4, ORIGIN, Instant::now()).is_none());
        let p = grant();
        let mut b = Browser::default();
        b.restore(&["https://duo.invalid/owner".into()]);
        let host_id = b.current_page().unwrap().0.to_string();
        let state = apply(&mut b, &p, "browser:open", json!([]));
        let a = state["activeTabId"].clone();
        for raw in [
            "javascript:void(0)",
            "https://unrelated.invalid",
            "http://duo.invalid",
            "https://username@duo.invalid/",
            "/private?login=1",
            "/step#part",
            "//different.invalid",
            "file:///tmp/source",
            "https://127.0.0.1",
            "https://duo.invalid:8000/",
            "\u{0000}",
            "",
        ] {
            for (channel, args) in [
                ("browser:navigate", json!([a, raw])),
                ("browser:new-tab", json!([raw])),
            ] {
                assert!(p.apply(&mut b, &request(channel, args)).is_err(), "{raw}");
            }
        }
        for bad in [
            request("browser:close-tab", json!([host_id])),
            request("browser:navigate", json!([host_id, "/"])),
            request("browser:tab-action", json!(["duplicate"])),
            request("browser:execute", json!([])),
            request("browser:new-tab", json!(["/", "more"])),
            request("browser:select-tab", json!([123])),
            json!({"channel":"browser:close","args":[],"duoNavigationId":"old"}),
        ] {
            assert!(p.apply(&mut b, &bad).is_err());
            assert_eq!(state, p.snapshot(&b).unwrap());
        }
        p.lease.revoked.store(true, Ordering::Release);
        assert!(
            p.apply(&mut b, &request("browser:close", json!([])))
                .is_err()
        );
        assert!(p.snapshot(&b).is_none());
        let replacement = grant();
        assert_eq!(replacement.snapshot(&b).unwrap()["tabs"], json!([]));
        assert!(
            replacement
                .apply(&mut b, &request("browser:back", json!([a])))
                .is_err()
        );
        assert_eq!(b.saved(), ["https://duo.invalid/owner"]);
    }
    #[test]
    fn capacity_and_guest_history_are_bounded_and_new_navigation_discards_forward_entries() {
        let mut b = Browser::default();
        b.restore(&vec![format!("{ORIGIN}/owner"); MAX_TABS - 1]);
        let p = grant();
        let active = apply(&mut b, &p, "browser:open", json!([]))["activeTabId"].clone();
        assert!(
            p.apply(&mut b, &request("browser:new-tab", json!([])))
                .is_err()
        );
        for n in 0..DEPTH + 4 {
            apply(
                &mut b,
                &p,
                "browser:navigate",
                json!([active, format!("/step{n}")]),
            );
        }
        assert_eq!(current(&b).history.len(), DEPTH);
        apply(&mut b, &p, "browser:back", json!([active]));
        let state = apply(&mut b, &p, "browser:navigate", json!([active, "/temp"]));
        assert_eq!(state["tabs"][0]["canGoForward"], false);
        apply(&mut b, &p, "browser:forward", json!([active]));
        assert_eq!(current(&b).address(), format!("{ORIGIN}/temp"));
    }
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires an isolated GTK display and synthetic HTML"]
    fn native_guest_tabs_use_a_verified_ephemeral_webview() {
        if crate::embedded::separate_gtk_test(concat!(
            module_path!(),
            "::native_guest_tabs_use_a_verified_ephemeral_webview"
        )) {
            return;
        }
        use gtk::prelude::*;
        use webkit2gtk::WebViewExt;
        use wry::{WebViewBuilderExtUnix, WebViewExtUnix};
        gtk::init().unwrap();
        let context = Context::default();
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_decorated(false);
        window.set_default_size(580, 336);
        let p = grant();
        let mut b = Browser::default();
        let alias = apply(&mut b, &p, "browser:open", json!(["/step"]))["activeTabId"].clone();
        let address = current(&b).address().to_owned();
        let ready = Rc::new(Cell::new(false));
        let builder = View::builder(&context, Arc::downgrade(&p.lease), &address, ready.clone());
        let native = builder.build_gtk(&window).unwrap();
        let mut view =
            View::attach(crate::embedded::WebView::child(native), ready, &context).unwrap();
        assert!(view.web.webview().is_ephemeral());
        window.show_all();
        view.web.set_visible(true).unwrap();
        view.visible = true;
        view.web.webview().load_html(
            "<!doctype html><article>Local document</article>",
            Some(&address),
        );
        let deadline = Instant::now() + Duration::from_secs(8);
        while !view.ready.get() {
            assert!(Instant::now() < deadline, "WebKit did not load local page");
            for _ in 0..16 {
                if !gtk::events_pending() {
                    break;
                }
                gtk::main_iteration_do(false);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        b.duo_window.as_mut().unwrap().tabs[0].view = Some(view);
        assert_eq!(b.duo_alias().as_deref(), alias.as_str());
        assert_eq!(b.duo_document().unwrap().2, address);
        let state = p.snapshot(&b).unwrap();
        assert_eq!(state["tabs"][0]["status"], "ready");
        assert!(state["tabs"][0].get("lifecycle").is_none());
        assert!(b.duo_web().is_some());
        assert!(b.visible_web().is_none());
        assert!(b.saved().is_empty());
        // Check the native preview channel as well as the load notification.
        let (send, recv) = std::sync::mpsc::sync_channel(1);
        crate::tab_preview::take(b.duo_web().unwrap(), move |frame| {
            let _ = send.try_send(frame);
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if let Ok(image) = recv.try_recv() {
                assert!(image.is_some_and(|frame| frame.width() > 0 && frame.height() > 0));
                break;
            }
            assert!(Instant::now() < deadline, "WebKit preview timed out");
            gtk::main_iteration_do(false);
            std::thread::sleep(Duration::from_millis(8));
        }
        drop(p);
        b.maintain(&context, &[], false);
        assert!(b.duo_web().is_none() && b.duo_window.is_none());
        window.close();
        // Rust test workers exit immediately. Let GTK release the pending
        // page and rendering-process callbacks on their owning thread first.
        let until = Instant::now() + Duration::from_millis(400);
        while Instant::now() < until {
            gtk::main_iteration_do(false);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
