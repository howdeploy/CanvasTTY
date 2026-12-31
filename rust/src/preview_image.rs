//! One isolated image decode for formats missing from the Rust image reader.
//! Treat SVG as an image, never as HTML. The returned PNG uses the normal canvas/annotation path.
#[cfg(not(target_os = "linux"))]
use crate::embedded;
use base64::{Engine, engine::general_purpose::STANDARD};
use bytes::Bytes;
use eframe::egui::Context;
use std::{
    borrow::Cow,
    sync::mpsc,
    time::{Duration, Instant},
};
use wry::{WebViewBuilder, http::Response};

#[cfg(target_os = "linux")]
#[path = "preview_avif.rs"]
mod avif;

const URL: &str = if cfg!(windows) {
    "http://ctpreview.localhost/"
} else {
    "ctpreview://localhost/"
};
const CSP: &str = "default-src 'none'; img-src data:; script-src 'wasm-unsafe-eval'; frame-ancestors 'none'; form-action 'none'; base-uri 'none'";
const LIMIT: usize = 48 * 1024 * 1024;

pub fn needed(mime: &str) -> bool {
    matches!(mime, "image/avif" | "image/svg+xml")
}
fn page(mime: &str, bytes: &[u8]) -> Result<String, String> {
    if !needed(mime) || bytes.is_empty() || bytes.len() > 32 * 1024 * 1024 {
        return Err("Unsupported image format or size".into());
    }
    Ok(format!(
        r#"<!doctype html><meta charset="utf-8"><img id="preview" src="data:{mime};base64,{}">"#,
        STANDARD.encode(bytes)
    ))
}

struct Running {
    _view: wry::WebView,
    #[cfg(target_os = "linux")]
    _container: gtk::Box,
    rx: mpsc::Receiver<String>,
    start: Instant,
}
pub struct Preview {
    #[cfg(target_os = "linux")]
    decoder: Option<avif::Decode>,
    page: Option<String>,
    active: Option<Running>,
}

impl Preview {
    pub fn new(mime: &str, bytes: &[u8]) -> Result<Box<Self>, String> {
        Ok(Box::new(Self {
            page: Some(page(mime, bytes)?),
            #[cfg(target_os = "linux")]
            decoder: (mime == "image/avif")
                .then(|| avif::Decode::start(bytes))
                .flatten(),
            active: None,
        }))
    }
    fn start(&mut self, frame: &eframe::Frame, ctx: &Context) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        crate::browser::init_gtk(frame)?;
        let html = self.page.take().ok_or("Missing preview")?;
        let boot = crate::page::bootstrap();
        let script = format!(
            r#"addEventListener('load',()=>{{try{{{boot}
        window.ipc.postMessage(wasm_bindgen.rasterize_preview() || '');
        }}catch(_){{window.ipc.postMessage('')}}}},{{once:true}});"#
        );
        let (tx, rx) = mpsc::sync_channel(1);
        let repaint = ctx.clone();
        let builder = WebViewBuilder::new()
            .with_visible(false)
            .with_focused(false)
            .with_incognito(true)
            .with_custom_protocol("ctpreview".into(), move |_, req| {
                if req.method() != "GET" || req.uri().path() != "/" || req.uri().query().is_some() {
                    return Response::builder()
                        .status(404)
                        .body(Cow::Owned(vec![]))
                        .unwrap();
                }
                Response::builder()
                    .header("Content-Type", "text/html; charset=utf-8")
                    .header("Content-Security-Policy", CSP)
                    .header("X-Content-Type-Options", "nosniff")
                    .header("Cache-Control", "no-store")
                    .body(Cow::Owned(html.as_bytes().to_vec()))
                    .unwrap()
            })
            .with_initialization_script(script)
            .with_ipc_handler(move |req| {
                let data = req.into_body();
                if tx
                    .try_send(if data.len() <= LIMIT {
                        data
                    } else {
                        String::new()
                    })
                    .is_ok()
                {
                    repaint.request_repaint();
                }
            })
            .with_navigation_handler(|url| url == URL)
            .with_permission_handler(|_| wry::PermissionResponse::Deny)
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_url(URL);
        #[cfg(not(target_os = "linux"))]
        let view = embedded::build(builder, frame)?;
        #[cfg(target_os = "linux")]
        let (view, container) = {
            // Still images decode without ever mapping Wry's X11 child over the canvas.
            use wry::WebViewBuilderExtUnix;
            let parent = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let view = builder.build_gtk(&parent).map_err(|e| e.to_string())?;
            #[cfg(feature = "visual-tests")]
            {
                use gtk::prelude::WidgetExt;
                use wry::WebViewExtUnix;
                assert!(!parent.is_realized() && !view.webview().is_mapped());
            }
            (view, parent)
        };
        self.active = Some(Running {
            _view: view,
            #[cfg(target_os = "linux")]
            _container: container,
            rx,
            start: Instant::now(),
        });
        Ok(())
    }
    pub fn poll(
        pending: &mut Option<Box<Self>>,
        frame: &eframe::Frame,
        ctx: &Context,
    ) -> Option<Result<Bytes, String>> {
        let preview = pending.as_mut()?;
        #[cfg(target_os = "linux")]
        if let Some(decoder) = &preview.decoder {
            match decoder.poll() {
                Ok(Some(png)) => {
                    *pending = None;
                    return Some(Ok(png));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(50));
                    return None;
                }
                // A missing codec or older CLI can still fall back to WebKit.
                _ => preview.decoder = None,
            }
        }
        if preview.active.is_none()
            && let Err(e) = preview.start(frame, ctx)
        {
            *pending = None;
            return Some(Err(e));
        }
        #[cfg(target_os = "linux")]
        crate::browser::pump_gtk(ctx);
        let running = preview.active.as_ref()?;
        let reply = match running.rx.try_recv() {
            Ok(png) => png,
            Err(mpsc::TryRecvError::Empty) if running.start.elapsed() < Duration::from_secs(15) => {
                ctx.request_repaint_after(Duration::from_millis(90));
                return None;
            }
            _ => String::new(),
        };
        *pending = None;
        Some(raster(&reply).ok_or_else(|| "Cannot display this image".into()))
    }
}
fn raster(data: &str) -> Option<Bytes> {
    let png = data.strip_prefix("data:image/png;base64,")?;
    if png.len() > LIMIT {
        return None;
    }
    checked_png(STANDARD.decode(png).ok()?)
}
fn checked_png(bytes: Vec<u8>) -> Option<Bytes> {
    let (w, h) =
        image::ImageReader::with_format(std::io::Cursor::new(&bytes), image::ImageFormat::Png)
            .into_dimensions()
            .ok()?;
    if w.min(h) == 0 || w.max(h) > 8192 || w.checked_mul(h)? > 8 * 1024 * 1024 {
        return None;
    }
    Some(bytes.into())
}

#[test]
fn the_source_is_only_an_inert_image_and_the_reply_must_be_a_png() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#;
    let html = page("image/svg+xml", svg).unwrap();
    assert!(html.contains("data:image/svg+xml;base64,"));
    assert!(!html.contains("<script") && !html.contains("<svg"));
    assert!(page("text/html", svg).is_err());
    assert!(raster(&format!("data:image/png;base64,{}", STANDARD.encode(svg))).is_none());
    assert!(raster("data:image/svg+xml;base64,PHN2Zy8+").is_none());
}
