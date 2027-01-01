use crate::embedded::WebView;
use eframe::egui::{Context, Rect};
use std::fs::File;
use wry::WebViewBuilder;
#[cfg(any(target_os = "linux", test))]
#[path = "material_http.rs"]
mod local;
use std::{
    borrow::Cow,
    io::{Read, Seek, SeekFrom},
    sync::Mutex,
};
use wry::http::{Request, Response};

#[cfg(feature = "visual-tests")]
pub static MEDIA_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(feature = "visual-tests")]
pub static MEDIA_BYTES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
const SLICE: u64 = 2 * 1024 * 1024;
type Reply = Response<Cow<'static, [u8]>>;
const POLICY: &str = "default-src 'none'; media-src 'self'; style-src 'unsafe-inline'; frame-ancestors 'none'; form-action 'none'; base-uri 'none'";
fn page(mime: &str) -> String {
    let tag = if mime.starts_with("audio/") {
        "audio"
    } else {
        "video"
    };
    format!(
        r#"<!doctype html><meta name="viewport" content="width=device-width"><style>body{{background:#090a11;margin:0;display:flex;align-items:center;height:100vh}}audio,video{{width:100%;max-height:100%}}</style><{tag} src="content" controls preload="metadata" playsinline></{tag}>"#
    )
}
fn range(value: &str, size: u64) -> Option<(u64, u64)> {
    if size == 0 {
        return None;
    }
    let (a, b) = value.strip_prefix("bytes=")?.split_once('-')?;
    if a.is_empty() {
        let len = b.parse::<u64>().ok()?.min(size);
        return (len > 0).then_some((size - len, size - 1));
    }
    let from = a.parse::<u64>().ok()?;
    let to = if b.is_empty() {
        size - 1
    } else {
        b.parse::<u64>().ok()?.min(size - 1)
    };
    (from <= to).then_some((from, to))
}
pub(crate) fn serve(req: Request<Vec<u8>>, file: &Mutex<File>, mime: &str, size: u64) -> Reply {
    let error = |code| {
        Response::builder()
            .status(code)
            .header("Content-Range", format!("bytes */{size}"))
            .body(Cow::Owned(vec![]))
            .unwrap()
    };
    if !matches!(req.method().as_str(), "GET" | "HEAD") {
        return error(405);
    }
    #[cfg(feature = "visual-tests")]
    if std::env::var_os("CANVASTTY_MEDIA_FIXTURE").is_some() {
        eprintln!("player route {}", req.uri().path());
    }
    if req.uri().path() == "/" {
        let page = page(mime);
        return Response::builder()
            .header("Content-Type", "text/html; charset=utf-8")
            .header("Content-Security-Policy", POLICY)
            .body(Cow::Owned(page.into_bytes()))
            .unwrap();
    }
    if req.uri().path() != "/content" || req.uri().query().is_some() || size == 0 {
        return error(404);
    }
    let header = req.headers().get("Range");
    #[cfg(feature = "visual-tests")]
    if std::env::var_os("CANVASTTY_MEDIA_FIXTURE").is_some() {
        eprintln!("fixture {mime} {} {header:?}", req.method());
    }
    let (start, end) = if let Some(raw) = header {
        let Some(pair) = raw.to_str().ok().and_then(|s| range(s, size)) else {
            return error(416);
        };
        pair
    } else {
        (0, size - 1)
    };
    let head = req.method() == "HEAD";
    let last = if head {
        end
    } else {
        end.min(start.saturating_add(SLICE - 1))
    };
    let len = last - start + 1;
    let mut response = Response::builder()
        .header("Content-Type", mime)
        .header("Accept-Ranges", "bytes")
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .header("Content-Length", len);
    if header.is_some() || last != size - 1 {
        response = response
            .status(206)
            .header("Content-Range", format!("bytes {start}-{last}/{size}"));
    }
    let mut body = vec![];
    if !head {
        let Ok(mut f) = file.lock() else {
            return error(500);
        };
        if f.seek(SeekFrom::Start(start)).is_err() {
            return error(500);
        }
        body.resize(len as usize, 0);
        if f.read_exact(&mut body).is_err() {
            return error(409);
        }
    }
    #[cfg(feature = "visual-tests")]
    MEDIA_BYTES.fetch_add(body.len(), std::sync::atomic::Ordering::Relaxed);
    response.body(Cow::Owned(body)).unwrap()
}
pub fn open(
    frame: &eframe::Frame,
    file: File,
    mime: &'static str,
    size: u64,
) -> Result<WebView, String> {
    #[cfg(target_os = "linux")]
    crate::browser::init_gtk(frame)?;
    #[cfg(target_os = "linux")]
    let lease = local::Lease::new(file, mime, size)?;
    #[cfg(target_os = "linux")]
    let origin = lease.url();
    #[cfg(not(target_os = "linux"))]
    let origin = if cfg!(windows) {
        "http://ctmedia.localhost/"
    } else {
        "ctmedia://localhost/"
    };
    #[cfg(not(target_os = "linux"))]
    let file = Mutex::new(file);
    let builder = WebViewBuilder::new()
        .with_visible(false)
        .with_incognito(true);
    #[cfg(not(feature = "visual-tests"))]
    let builder = builder.with_javascript_disabled();
    #[cfg(feature = "visual-tests")]
    let builder = if std::env::var_os("CANVASTTY_MEDIA_FIXTURE").is_some() {
        builder.with_initialization_script(r#"window.addEventListener('DOMContentLoaded',()=>{
            const v=document.querySelector('video, audio');
            window.ipc.postMessage('ready mp4='+v.canPlayType('video/mp4')+' webm='+v.canPlayType('video/webm'));
            v.muted=true;
            for (const name of ['loadedmetadata','playing','waiting','pause','canplay']) v.addEventListener(name,()=>window.ipc.postMessage([name,document.visibilityState,v.networkState,v.readyState,v.paused].join(' ')));
            document.addEventListener('visibilitychange',()=>window.ipc.postMessage(document.visibilityState));
            v.addEventListener('error',()=>window.ipc.postMessage('error '+v.error?.code));
            v.addEventListener('timeupdate',()=>{if(v.currentTime>0 && v.readyState>=2) window.ipc.postMessage('frame')});
            v.play().catch(e=>window.ipc.postMessage(String(e)));
        });"#)
        .with_ipc_handler(|req|if req.body()=="frame"{MEDIA_READY.store(true,std::sync::atomic::Ordering::Release)}else{eprintln!("Test player {}",req.body())})
    } else {
        builder.with_javascript_disabled()
    };
    #[cfg(not(target_os = "linux"))]
    let builder = builder
        .with_custom_protocol("ctmedia".into(), move |_, req| {
            serve(req, &file, mime, size)
        })
        .with_navigation_handler(move |url| url == origin);
    #[cfg(target_os = "linux")]
    let builder = builder.with_navigation_handler(move |url| url == lease.url());
    let web = builder
        .with_permission_handler(|_| wry::PermissionResponse::Deny)
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_url(origin);
    let web = crate::embedded::build(web, frame)?;
    #[cfg(target_os = "linux")]
    {
        use webkit2gtk::{SettingsExt, WebViewExt};
        use wry::WebViewExtUnix;
        if let Some(settings) = WebViewExt::settings(&web.webview()) {
            settings.set_enable_media(true);
            settings.set_media_playback_allows_inline(true);
            #[cfg(feature = "visual-tests")]
            settings.set_media_playback_requires_user_gesture(false);
        }
    }
    Ok(web)
}
pub fn display(web: &WebView, ctx: &Context, r: Rect) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    crate::browser::pump_gtk(ctx);
    let scale = ctx.pixels_per_point();
    web.set_bounds(wry::Rect {
        position: wry::dpi::PhysicalPosition::new(
            (r.left() * scale) as i32,
            (r.top() * scale) as i32,
        )
        .into(),
        size: wry::dpi::PhysicalSize::new((r.width() * scale) as u32, (r.height() * scale) as u32)
            .into(),
    })
    .and_then(|()| web.set_visible(true))
    .map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    web.paint(ctx, r);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn serves_only_the_selected_handle_in_bounded_ranges() {
        use std::io::Write;
        let mut f = tempfile::tempfile().unwrap();
        f.write_all(b"0123456789").unwrap();
        let handle = Mutex::new(f);
        let build = |path: &str, method: &str, value: &str| {
            let req = Request::builder()
                .uri(path)
                .method(method)
                .header("range", value)
                .body(vec![])
                .unwrap();
            serve(req, &handle, "audio/ogg", 10)
        };
        let part = build("/content", "GET", "bytes=4-6");
        assert_eq!(part.status(), 206);
        assert_eq!(part.body().as_ref(), b"456");
        assert_eq!(build("/content", "GET", "bytes=-2").body().as_ref(), b"89");
        assert_eq!(build("/content", "GET", "bytes=9-").body().as_ref(), b"9");
        for bad in [
            "bytes=10-",
            "bytes=4-3",
            "bytes=1-4,6-7",
            "bytes=-0",
            "bytes=4-any",
        ] {
            assert_eq!(build("/content", "GET", bad).status(), 416);
        }
        assert_eq!(build("/another", "GET", "bytes=0-").status(), 404);
        assert_eq!(build("/content", "POST", "bytes=0-").status(), 405);
        assert!(build("/content", "HEAD", "bytes=0-").body().is_empty());
        let big = tempfile::tempfile().unwrap();
        big.set_len(1 << 30).unwrap();
        let req = Request::builder().uri("/content").body(vec![]).unwrap();
        let part = serve(req, &Mutex::new(big), "video/mp4", 1 << 30);
        assert_eq!(part.body().len(), SLICE as usize);
        assert_eq!(part.status(), 206);
    }
}
