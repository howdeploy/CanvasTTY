//! Profile-scoped browser storage. A hidden view can clear a profile even when
//! no browser has been opened in this run. Keep it alive until the OS replies.
use super::policy;
use crate::{BROWSER, Workspace, embedded};
use eframe::egui::Context;
use std::{
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};
use wry::{WebContext, WebViewBuilder};

#[cfg(feature = "visual-tests")]
pub(crate) static FIXTURE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn directory() -> Result<PathBuf, String> {
    #[cfg(feature = "visual-tests")]
    if let Some(path) = FIXTURE.get() {
        return Ok(path.clone());
    }
    crate::profile::data()
        .map(|p| p.join("Browser"))
        .ok_or_else(|| "Browser profile unavailable".to_owned())
}

pub(super) fn profile() -> Result<WebContext, String> {
    Ok(WebContext::new(Some(directory()?)))
}

pub(super) fn builder(
    context: &mut WebContext,
    _opener: bool,
) -> Result<WebViewBuilder<'_>, String> {
    let builder = WebViewBuilder::new_with_web_context(context);
    #[cfg(windows)]
    let builder = {
        use wry::WebViewBuilderExtWindows;
        match active_profile(&directory()?)? {
            None => builder,
            Some(name) => builder.with_profile_name(name),
        }
    };
    #[cfg(target_os = "macos")]
    if !_opener {
        use sha2::{Digest, Sha256};
        use wry::WebViewBuilderExtDarwin;
        let id = (*crate::profile::TESTING)
            .then(|| concat!("CanvasTTY Rust test ", env!("CARGO_PKG_VERSION")).to_owned());
        #[cfg(feature = "visual-tests")]
        let id = FIXTURE
            .get()
            .map(|path| path.to_string_lossy().into_owned())
            .or(id);
        if let Some(id) = id {
            return Ok(if objc2::available!(macos = 14.0) {
                builder.with_data_store_identifier(Sha256::digest(id)[..16].try_into().unwrap())
            } else {
                builder.with_incognito(true)
            });
        }
    }
    Ok(builder)
}

pub(crate) struct Clearing {
    _view: embedded::WebView,
    _context: Option<WebContext>,
    #[cfg(windows)]
    loading: Option<(std::rc::Rc<std::cell::Cell<bool>>, mpsc::Sender<bool>)>,
    done: mpsc::Receiver<bool>,
    started: Instant,
}

impl Clearing {
    pub(super) fn begin(
        frame: &eframe::Frame,
        profile: Option<&mut WebContext>,
    ) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        super::init_gtk(frame)?;
        let mut owned = None;
        let context = match profile {
            Some(v) => v,
            None => owned.insert(self::profile()?),
        };
        let hidden = builder(context, false)?
            .with_visible(false)
            .with_devtools(false)
            .with_html("<!doctype html>");
        #[cfg(windows)]
        let loaded = std::rc::Rc::new(std::cell::Cell::new(false));
        #[cfg(windows)]
        let hidden = {
            let ready = loaded.clone();
            hidden.with_on_page_load_handler(move |event, _| {
                if matches!(event, wry::PageLoadEvent::Finished) {
                    ready.set(true)
                }
            })
        };
        let web = embedded::build(hidden, frame).map_err(|e| e.to_string())?;
        let (tx, done) = mpsc::channel();
        #[cfg(not(windows))]
        clear(&web, tx)?;
        Ok(Self {
            _view: web,
            _context: owned,
            #[cfg(windows)]
            loading: Some((loaded, tx)),
            done,
            started: Instant::now(),
        })
    }

    pub(crate) fn poll(&mut self, ctx: &Context) -> Option<bool> {
        // A new WebView2 controller can report an empty store before its first navigation.
        #[cfg(windows)]
        if self.loading.as_ref().is_some_and(|(ready, _)| ready.get())
            && let Some((_, tx)) = self.loading.take()
            && clear(&self._view, tx).is_err()
        {
            return Some(false);
        }
        // The normal browser renderer stops pumping GTK when its last tab closes.
        #[cfg(target_os = "linux")]
        super::pump_gtk(ctx);
        match self.done.try_recv() {
            #[cfg(windows)]
            Ok(true) => Some(retire_profile(&self._view).is_ok()),
            Ok(ok) => Some(ok),
            Err(mpsc::TryRecvError::Empty) if self.started.elapsed() < Duration::from_secs(60) => {
                ctx.request_repaint_after(Duration::from_millis(40));
                None
            }
            Err(_) => Some(false),
        }
    }
}

#[cfg(any(windows, test))]
const ACTIVE_PROFILE: &str = ".canvastty-profile";

#[cfg(any(windows, test))]
fn active_profile(root: &std::path::Path) -> Result<Option<String>, String> {
    let file = root.join(ACTIVE_PROFILE);
    match std::fs::symlink_metadata(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
        Ok(_) => {}
    }
    let name = crate::profile::private::read_private(&file, 64).map_err(|e| e.to_string())?;
    if !name
        .strip_prefix("ct-")
        .is_some_and(|id| crate::pairing::valid(id, 16))
    {
        return Err("Invalid browser profile".into());
    }
    Ok(Some(name))
}

#[cfg(any(windows, test))]
fn next_profile(root: &std::path::Path, previous: Option<&str>) -> Result<(), String> {
    use crate::profile::private;
    private::private_dir(root).map_err(|e| e.to_string())?;
    if active_profile(root)?.as_deref() != previous {
        return Err("Browser profile changed".into());
    }
    let next = format!("ct-{}", crate::pairing::id(16).map_err(|e| e.to_string())?);
    private::save_private(&root.join(ACTIVE_PROFILE), &next, previous.is_some())
        .map_err(|e| e.to_string())
}

// A late write from a closing renderer must not reach a newly opened tab.
#[cfg(windows)]
fn retire_profile(web: &wry::WebView) -> Result<(), String> {
    use webview2_com::{
        Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_13, ICoreWebView2Environment10, ICoreWebView2Profile8,
        },
        take_pwstr,
    };
    use windows::core::{Interface, PWSTR};
    use wry::WebViewExtWindows;
    let root = directory()?;
    let previous = active_profile(&root)?;
    web.environment()
        .cast::<ICoreWebView2Environment10>()
        .map_err(|e| e.to_string())?;
    unsafe {
        let profile = web
            .webview()
            .cast::<ICoreWebView2_13>()
            .and_then(|v| v.Profile())
            .map_err(|e| e.to_string())?;
        let mut name = PWSTR::null();
        profile.ProfileName(&mut name).map_err(|e| e.to_string())?;
        let name = take_pwstr(name);
        if previous
            .as_ref()
            .is_some_and(|expected| !expected.eq_ignore_ascii_case(&name))
        {
            return Err("Unexpected WebView2 profile".into());
        }
        next_profile(&root, previous.as_deref())?;
        // WebView2 owns deletion. Only retire profiles created by CanvasTTY.
        if previous.is_some()
            && let Ok(old) = profile.cast::<ICoreWebView2Profile8>()
        {
            old.Delete().map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub(crate) fn start(
    w: &mut Workspace,
    ctx: &Context,
    frame: &eframe::Frame,
) -> Result<Clearing, String> {
    let browser = w
        .cards
        .iter()
        .chain(w.parked_browser.as_deref())
        .find(|c| c.kind == BROWSER);
    let task = match browser {
        Some(card) => card.browser.start_clear(frame)?,
        None => Clearing::begin(frame, None)?,
    };
    forget(w, ctx);
    Ok(task)
}

fn forget(w: &mut Workspace, ctx: &Context) {
    w.prefs["browserSitePermissions"] = serde_json::json!({});
    policy(&w.prefs);
    for card in w
        .cards
        .iter_mut()
        .chain(w.parked_browser.as_deref_mut())
        .filter(|c| c.kind == BROWSER)
    {
        card.browser.forget();
        card.urls.clear();
        card.active_tab = None;
    }
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<super::Log>(eframe::egui::Id::new(super::ACTIVITY))
            .retain(|r| !r.download)
    });
}

#[cfg(target_os = "linux")]
fn clear(web: &wry::WebView, tx: mpsc::Sender<bool>) -> Result<(), String> {
    use webkit2gtk::{WebContextExt, WebViewExt, WebsiteDataManagerExtManual, WebsiteDataTypes};
    use wry::WebViewExtUnix;
    let store = web
        .webview()
        .context()
        .and_then(|c| c.website_data_manager())
        .ok_or("WebKit storage unavailable")?;
    store.clear(
        WebsiteDataTypes::ALL,
        gtk::glib::TimeSpan::from_seconds(0),
        None::<&gtk::gio::Cancellable>,
        move |result| {
            let _ = tx.send(result.is_ok());
        },
    );
    Ok(())
}

#[cfg(windows)]
fn clear(web: &wry::WebView, tx: mpsc::Sender<bool>) -> Result<(), String> {
    use webview2_com::{
        ClearBrowsingDataCompletedHandler, GetCookiesCompletedHandler,
        Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_2, ICoreWebView2_13, ICoreWebView2Profile2,
        },
    };
    use windows::core::{Interface, PCWSTR};
    use wry::WebViewExtWindows;
    // Both the profile and callback belong to the UI apartment.
    let view = web
        .webview()
        .cast::<ICoreWebView2_13>()
        .map_err(|e| e.to_string())?;
    unsafe {
        let p = view
            .Profile()
            .and_then(|p| p.cast::<ICoreWebView2Profile2>())
            .map_err(|e| e.to_string())?;
        let cookies = view
            .cast::<ICoreWebView2_2>()
            .and_then(|v| v.CookieManager())
            .map_err(|e| e.to_string())?;
        #[cfg(feature = "visual-tests")]
        let pid = {
            let mut pid = 0;
            let _ = view.BrowserProcessId(&mut pid);
            pid
        };
        let probe = cookies.clone();
        let failed = tx.clone();
        let completed = ClearBrowsingDataCompletedHandler::create(Box::new(move |result| {
            if result.is_err() || cookies.DeleteAllCookies().is_err() {
                let _ = tx.send(false);
                return Ok(());
            }
            let checked = tx.clone();
            let verify = GetCookiesCompletedHandler::create(Box::new(move |result, list| {
                let mut remaining = 0;
                let empty = result.is_ok()
                    && list.is_some_and(|cookies| {
                        cookies.Count(&mut remaining).is_ok() && remaining == 0
                    });
                #[cfg(feature = "visual-tests")]
                eprintln!("WebView2 clearing pid={pid} after={remaining} ok={empty}");
                let _ = checked.send(empty);
                Ok(())
            }));
            if cookies.GetCookies(PCWSTR::null(), &verify).is_err() {
                let _ = tx.send(false);
            }
            Ok(())
        }));
        // Require the profile's cookie store to finish loading before clearing it.
        probe
            .GetCookies(
                PCWSTR::null(),
                &GetCookiesCompletedHandler::create(Box::new(move |result, list| {
                    let mut count = 0;
                    let ready =
                        result.is_ok() && list.is_some_and(|data| data.Count(&mut count).is_ok());
                    #[cfg(feature = "visual-tests")]
                    eprintln!("WebView2 clearing pid={pid} before={count} ready={ready}");
                    if !ready || p.ClearBrowsingDataAll(&completed).is_err() {
                        let _ = failed.send(false);
                    }
                    Ok(())
                })),
            )
            .map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "macos")]
fn clear(web: &wry::WebView, tx: mpsc::Sender<bool>) -> Result<(), String> {
    use wry::WebViewExtMacOS;
    let mtm = objc2::MainThreadMarker::new().ok_or("WebKit needs the UI thread")?;
    // Use this view's store, including a distinct store for --test-profile.
    unsafe {
        let store = web.webview().configuration().websiteDataStore();
        let types = objc2_web_kit::WKWebsiteDataStore::allWebsiteDataTypes(mtm);
        let date = objc2_foundation::NSDate::dateWithTimeIntervalSince1970(0.);
        let completed = block2::RcBlock::new(move || {
            let _ = tx.send(true);
        });
        store.removeDataOfTypes_modifiedSince_completionHandler(&types, &date, &completed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_explicit_clearing_selects_a_fresh_profile_and_never_falls_back_on_a_bad_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Browser");
        assert_eq!(active_profile(&root).unwrap(), None);
        assert!(!root.exists());
        next_profile(&root, None).unwrap();
        let first = active_profile(&root).unwrap().unwrap();
        assert_eq!(active_profile(&root).unwrap().as_ref(), Some(&first));
        assert!(next_profile(&root, None).is_err());
        next_profile(&root, Some(&first)).unwrap();
        assert_ne!(active_profile(&root).unwrap().unwrap(), first);
        std::fs::write(root.join(ACTIVE_PROFILE), "../unrelated").unwrap();
        assert!(active_profile(&root).is_err());
        assert!(next_profile(&root, None).is_err());
    }
    #[test]
    fn clearing_permissions_history_tabs_and_downloads_does_not_clear_other_settings() {
        let ctx = Context::default();
        let mut w = Workspace::default();
        w.prefs["browserSitePermissions"] = json!({"https://example.org":["camera"]});
        w.prefs["browserAgentAccess"] = json!(false);
        w.add(BROWSER, &ctx).unwrap();
        let c = w.cards.last_mut().unwrap();
        c.browser
            .command("browser_new_tab", &json!({"url":"https://example.org/"}))
            .unwrap();
        c.urls = c.browser.saved();
        c.active_tab = Some(0);
        super::super::record(&ctx, ["Test", "Test"], "file", true);
        super::super::record(&ctx, ["Test", "Test"], "other", false);
        forget(&mut w, &ctx);
        assert_eq!(w.prefs["browserSitePermissions"], json!({}));
        assert_eq!(w.prefs["browserAgentAccess"], false);
        let c = w.cards.last().unwrap();
        assert!(c.urls.is_empty() && c.active_tab.is_none() && c.browser.tab_count() == 0);
        assert!(super::super::recent(&ctx, 1, true).is_empty());
        assert_eq!(super::super::recent(&ctx, 1, false).len(), 1);
    }
}
