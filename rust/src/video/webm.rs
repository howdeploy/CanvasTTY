//! macOS WebKit can play WebM even when AVAssetReader exposes no track.
use crate::{border::pack, material_media, material_text, tab_preview::Preview};
use eframe::egui::{Rect, Ui};
use std::{borrow::Cow, path::Path, sync::Mutex};
use wry::{WebView, WebViewBuilder};

const COVER: &str = "ctmotion://localhost/";
const CONTAIN: &str = "ctmotion://localhost/#fit";
fn mode(contain: bool) -> &'static str {
    if contain { CONTAIN } else { COVER }
}
pub fn fallback(ctx: &eframe::egui::Context, id: &str) {
    ctx.data_mut(|d| d.insert_temp(eframe::egui::Id::new(("webm-fallback", id)), true));
    ctx.request_repaint();
}
pub fn is_webm(path: &Path) -> bool {
    path.extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("webm"))
}
pub struct Background {
    id: String,
    contain: bool,
    view: WebView,
    preview: Preview,
    size: [u32; 2],
    #[cfg(feature = "visual-tests")]
    last: Option<std::time::Instant>,
}
impl Background {
    fn new(frame: &eframe::Frame, path: &Path, id: &str, contain: bool) -> Option<Self> {
        let file = material_text::regular(path).ok()?;
        let length = file.metadata().ok()?.len();
        if length == 0 || length > 80 * 1024 * 1024 {
            return None;
        }
        let file = Mutex::new(file);
        let page=br#"<!DOCTYPE html><style>html,body{margin:0;width:100%;height:100%;background:#10131b}video{width:100%;height:100%;object-fit:cover}video:target{object-fit:contain}</style><video id="fit" muted autoplay loop playsinline src="content"></video>"#;
        let view=WebViewBuilder::new()
            .with_visible(false).with_focused(false)
            .with_incognito(true).with_javascript_disabled()
            .with_autoplay(true)
            .with_custom_protocol("ctmotion".into(),move|_,request|{
                if request.uri().path()=="/" {
                    return wry::http::Response::builder()
                        .header("Content-Type","text/html; charset=utf-8")
                        .header("Content-Security-Policy","default-src 'none'; media-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'")
                        .body(Cow::Borrowed(page.as_slice())).unwrap()
                }
                material_media::serve(request,&file,"video/webm",length)
            })
            .with_permission_handler(|_|wry::PermissionResponse::Deny)
            .with_new_window_req_handler(|_,_|wry::NewWindowResponse::Deny)
            .with_download_started_handler(|_,_|false)
            .with_navigation_handler(|at|at==COVER||at==CONTAIN).with_url(mode(contain))
            .build_as_child(frame).ok()?;
        Some(Self {
            id: id.to_owned(),
            view,
            contain,
            preview: Preview::default(),
            size: [0, 0],
            #[cfg(feature = "visual-tests")]
            last: None,
        })
    }
}
pub fn draw(
    player: &mut Option<Background>,
    ui: &Ui,
    frame: &eframe::Frame,
    rect: Rect,
    prefs: &serde_json::Value,
    hidden: bool,
    paused: bool,
) -> bool {
    let id = prefs["canvasBackground"].as_str().unwrap_or_default();
    let contain = prefs["canvasBackgroundFit"] == "contain";
    if hidden
        || !id.starts_with("pixel:")
        || !ui.ctx().data(|d| {
            d.get_temp::<bool>(eframe::egui::Id::new(("webm-fallback", id)))
                .unwrap_or(false)
        })
    {
        *player = None;
        return false;
    }
    if player.as_ref().is_none_or(|p| p.id != id) {
        *player = pack::path(id)
            .filter(|path| is_webm(path))
            .and_then(|path| Background::new(frame, &path, id, contain));
    }
    let Some(p) = player.as_mut() else {
        return false;
    };
    if p.contain != contain && p.view.load_url(mode(contain)).is_ok() {
        p.contain = contain;
    }
    let scale = (768. / rect.width()).min(512. / rect.height()).min(1.);
    let size = [
        (rect.width() * scale).max(1.) as u32,
        (rect.height() * scale).max(1.) as u32,
    ];
    if size != p.size {
        let [w, h] = size;
        let bounds = wry::Rect {
            position: wry::dpi::PhysicalPosition::new(-(w as i32) - 32, 0).into(),
            size: wry::dpi::PhysicalSize::new(w, h).into(),
        };
        if p.view
            .set_bounds(bounds)
            .and_then(|_| p.view.set_visible(true))
            .is_err()
        {
            return false;
        }
        p.size = size;
    }
    let stop = paused || prefs["canvasBackgroundPaused"] == true;
    #[cfg(feature = "visual-tests")]
    if p.last.is_none_or(|time| time.elapsed().as_millis() > 750) && objc2::available!(macos = 12.0)
    {
        use wry::WebViewExtMacOS;
        p.last = Some(std::time::Instant::now());
        let done = block2::RcBlock::new(move |state: objc2_web_kit::WKMediaPlaybackState| {
            eprintln!("Media state {} paused={stop}", state.0)
        });
        unsafe {
            p.view
                .webview()
                .requestMediaPlaybackStateWithCompletionHandler(&done);
        }
    }
    p.preview.pause(&p.view, stop);
    p.preview.update(ui, &p.view, rect, 24, stop);
    true
}
