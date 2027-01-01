use eframe::egui::*;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
use wry::WebView;

pub fn limit(w: usize, h: usize) -> Option<[usize; 2]> {
    if w == 0 || h == 0 || w.max(h) > 16_384 {
        return None;
    }
    let scale = (768. / w as f32).min(512. / h as f32).min(1.);
    Some([
        ((w as f32 * scale).round() as usize).max(1),
        ((h as f32 * scale).round() as usize).max(1),
    ])
}
#[derive(Default)]
pub struct Preview {
    next: Option<Instant>,
    pending: Option<mpsc::Receiver<Option<ColorImage>>>,
    started: Option<Instant>,
    texture: Option<TextureHandle>,
    pub paused: bool,
}

impl Preview {
    pub fn capturing(&self) -> bool {
        self.pending.is_some()
    }
    pub fn paint(&self, ui: &Ui, rect: Rect) -> bool {
        let Some(texture) = &self.texture else {
            return false;
        };
        ui.painter().image(
            texture.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
        true
    }
    pub fn update(&mut self, ui: &Ui, web: &WebView, rect: Rect, fps: u64, stop: bool) {
        if fps == 0 || !rect.is_positive() {
            self.clear();
            return;
        }
        let now = Instant::now();
        if self.pending.is_some()
            && self
                .started
                .is_some_and(|v| v.elapsed() >= Duration::from_secs(5))
        {
            #[cfg(feature = "visual-tests")]
            eprintln!("Hidden page preview timed out");
            self.pending = None;
            self.next = None;
        }
        if let Some(receipt) = &self.pending {
            match receipt.try_recv() {
                Ok(Some(image)) => {
                    #[cfg(feature = "visual-tests")]
                    if std::env::args().nth(1).as_deref() == Some("--browser-checks") {
                        let [w, h] = image.size;
                        let c = image[(w / 2, h / 2)];
                        eprintln!("Preview {w}x{h}, center {c:?}");
                        #[cfg(target_os = "linux")]
                        assert!(
                            (w as f32 / h as f32 - rect.aspect_ratio()).abs() < 0.1,
                            "Preview {w}x{h} did not fill the viewport {rect:?}"
                        );
                        assert!(
                            c.r() > 158 && c.g() < 78 && c.b() < 95,
                            "Unexpected preview pixels"
                        );
                    }
                    if let Some(t) = &mut self.texture {
                        t.set(image, TextureOptions::LINEAR)
                    } else {
                        self.texture = Some(ui.ctx().load_texture(
                            "tab preview",
                            image,
                            TextureOptions::LINEAR,
                        ));
                    }
                    self.pending = None;
                    #[cfg(feature = "visual-tests")]
                    LOADED.store(true, std::sync::atomic::Ordering::Release);
                }
                Err(mpsc::TryRecvError::Empty) => (),
                _ => {
                    self.pending = None;
                    self.next = Some(now + Duration::from_secs(1));
                }
            }
        }
        if self.paint(ui, rect) && stop {
            return;
        }
        if self.pending.is_none() && self.next.is_none_or(|t| t <= now) {
            let (tx, rx) = mpsc::sync_channel(1);
            #[cfg(feature = "visual-tests")]
            eprintln!(
                "Starting page preview, pause={} suspended={}",
                stop, self.paused
            );
            self.started = Some(now);
            self.pending = Some(rx);
            self.next = Some(now + Duration::from_secs_f64(1. / fps.min(30) as f64));
            let ctx = ui.ctx().clone();
            take(web, move |image| {
                #[cfg(feature = "visual-tests")]
                eprintln!(
                    "Page preview returned {:?} after {:?}",
                    image.as_ref().map(|v| v.size),
                    now.elapsed()
                );
                let _ = tx.try_send(image);
                ctx.request_repaint();
            });
        }
        if self.pending.is_some() {
            ui.ctx().request_repaint_after(Duration::from_secs(5));
        } else if let Some(next) = self.next {
            ui.ctx()
                .request_repaint_after(next.saturating_duration_since(now))
        }
    }
    pub fn clear(&mut self) {
        self.pending = None;
        #[cfg(feature = "visual-tests")]
        if self.texture.is_some() {
            FREED.store(true, std::sync::atomic::Ordering::Release);
        }
        self.texture = None;
        self.next = None;
        self.started = None;
    }
    pub fn pause(&mut self, web: &WebView, value: bool) {
        if self.paused == value {
            return;
        }
        if value && self.texture.is_some() {
            self.pending = None;
            self.started = None;
            self.next = None;
        }
        suspended(web, value);
        self.paused = value;
    }
}
#[cfg(feature = "visual-tests")]
pub static FREED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(feature = "visual-tests")]
pub static LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "macos")]
fn suspended(web: &WebView, pause: bool) {
    use wry::WebViewExtMacOS;
    if objc2::available!(macos = 12.0) {
        // Wry creates and owns the WKWebView on the GUI thread.
        unsafe {
            web.webview()
                .setAllMediaPlaybackSuspended_completionHandler(pause, None)
        }
    }
}
#[cfg(target_os = "macos")]
pub(crate) fn take(web: &WebView, reply: impl FnOnce(Option<ColorImage>) + 'static) {
    use block2::RcBlock;
    use objc2_app_kit::NSImage;
    use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImage};
    use objc2_foundation::{NSError, NSNumber, NSPoint, NSRect, NSSize};
    use objc2_web_kit::WKSnapshotConfiguration;
    use wry::WebViewExtMacOS;
    fn convert(image: &NSImage) -> Option<ColorImage> {
        // The bitmap context borrows our RGBA vector only until it is dropped below.
        unsafe {
            let cg =
                image.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None)?;
            let [w, h] = limit(CGImage::width(Some(&cg)), CGImage::height(Some(&cg)))?;
            let rgb = CGColorSpace::new_device_rgb()?;
            let mut out = ColorImage::filled([w, h], Color32::TRANSPARENT);
            let bitmap = CGBitmapContextCreate(
                out.pixels.as_mut_ptr().cast(),
                w,
                h,
                8,
                w * 4,
                Some(&rgb),
                1,
            )?;
            CGContext::draw_image(
                Some(&bitmap),
                NSRect::new(NSPoint::ZERO, NSSize::new(w as f64, h as f64)),
                Some(&cg),
            );
            drop(bitmap);
            Some(out)
        }
    }
    let Some(mtm) = objc2::MainThreadMarker::new() else {
        reply(None);
        return;
    };
    let wk = web.webview();
    let reply = std::cell::RefCell::new(Some(reply));
    let done = RcBlock::new(move |image: *mut NSImage, _err: *mut NSError| {
        if let Some(cb) = reply.take() {
            // WebKit guarantees the optional image is valid during this callback.
            cb(unsafe { image.as_ref() }.and_then(convert));
        }
    });
    // Width is expressed in points, limit conversion also after backing-scale expansion.
    unsafe {
        let options = WKSnapshotConfiguration::new(mtm);
        let width = wk.bounds().size.width.clamp(1., 384.);
        options.setSnapshotWidth(Some(&NSNumber::new_f64(width)));
        options.setAfterScreenUpdates(false);
        wk.takeSnapshotWithConfiguration_completionHandler(Some(&options), &done);
    }
}

#[cfg(target_os = "linux")]
fn suspended(web: &WebView, pause: bool) {
    use webkit2gtk::WebViewExt;
    use wry::WebViewExtUnix;
    web.webview().set_is_muted(pause);
}
#[cfg(target_os = "linux")]
pub(crate) fn cairo_image(mut target: gtk::cairo::ImageSurface) -> Option<ColorImage> {
    let (w, h) = (target.width() as usize, target.height() as usize);
    let stride = target.stride() as usize;
    let bytes = target.data().ok()?;
    let mut image = ColorImage::filled([w, h], Color32::TRANSPARENT);
    for (row, data) in image
        .pixels
        .chunks_exact_mut(w)
        .zip(bytes.chunks_exact(stride))
    {
        for (pixel, b) in row.iter_mut().zip(data.as_chunks::<4>().0) {
            let [a, r, g, b] = u32::from_ne_bytes(*b).to_be_bytes();
            *pixel = Color32::from_rgba_premultiplied(r, g, b, a);
        }
    }
    Some(image)
}
#[cfg(target_os = "linux")]
pub(crate) fn take(web: &WebView, reply: impl FnOnce(Option<ColorImage>) + 'static) {
    use gtk::cairo::{Context, Format, ImageSurface, Surface};
    use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};
    use wry::WebViewExtUnix;
    fn convert(source: Surface) -> Option<ColorImage> {
        let source = ImageSurface::try_from(source).ok()?;
        let [w, h] = limit(source.width() as usize, source.height() as usize)?;
        let target = ImageSurface::create(Format::ARgb32, w as i32, h as i32).ok()?;
        {
            let pen = Context::new(&target).ok()?;
            pen.scale(
                w as f64 / f64::from(source.width()),
                h as f64 / f64::from(source.height()),
            );
            pen.set_source_surface(&source, 0., 0.).ok()?;
            pen.paint().ok()?;
        }
        cairo_image(target)
    }
    web.webview().snapshot(
        SnapshotRegion::Visible,
        SnapshotOptions::empty(),
        None::<&gtk::gio::Cancellable>,
        move |r| reply(r.ok().and_then(convert)),
    );
}

#[cfg(windows)]
fn suspended(web: &WebView, pause: bool) {
    use webview2_com::{
        Microsoft::Web::WebView2::Win32::ICoreWebView2_3, TrySuspendCompletedHandler,
    };
    use windows::core::Interface;
    use wry::WebViewExtWindows;
    if let Ok(view) = web.webview().cast::<ICoreWebView2_3>() {
        // Both COM calls use the current UI apartment. WebView2 owns the callback until completion.
        unsafe {
            if pause {
                let _ =
                    view.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
            } else {
                let _ = view.Resume();
            }
        }
    }
}
#[cfg(windows)]
pub(crate) fn take(web: &WebView, reply: impl FnOnce(Option<ColorImage>) + 'static) {
    use webview2_com::{
        CapturePreviewCompletedHandler,
        Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
    };
    use windows::Win32::System::Com::{
        IStream, STREAM_SEEK_END, STREAM_SEEK_SET, StructuredStorage::CreateStreamOnHGlobal,
    };
    use wry::WebViewExtWindows;
    fn read(stream: &IStream) -> Option<ColorImage> {
        let mut len = 0;
        // The stream is created here and the read is capped by the allocation below.
        let bytes = unsafe {
            stream.Seek(0, STREAM_SEEK_END, Some(&mut len)).ok()?;
            if len == 0 || len > 16 * 1024 * 1024 {
                return None;
            }
            stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
            let mut v = vec![0u8; len as usize];
            let mut n = 0;
            stream
                .Read(v.as_mut_ptr().cast(), v.len() as u32, Some(&mut n))
                .ok()
                .ok()?;
            v.truncate(n as usize);
            v
        };
        let img = image::load_from_memory(&bytes).ok()?;
        let [w, h] = limit(img.width() as usize, img.height() as usize)?;
        let pixels = img.thumbnail_exact(w as u32, h as u32).into_rgba8();
        Some(ColorImage::from_rgba_unmultiplied([w, h], &pixels))
    }
    // The cloned stream keeps the memory alive through the asynchronous callback.
    unsafe {
        let Ok(stream) = CreateStreamOnHGlobal(Default::default(), true) else {
            reply(None);
            return;
        };
        let saved = stream.clone();
        let done = CapturePreviewCompletedHandler::create(Box::new(move |result| {
            #[cfg(feature = "visual-tests")]
            if let Err(ref error) = result {
                eprintln!("CapturePreview callback {error}")
            }
            reply(result.ok().and_then(|_| read(&saved)));
            Ok(())
        }));
        let _issued = web.webview().CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
            &stream,
            &done,
        );
        #[cfg(feature = "visual-tests")]
        if let Err(e) = _issued {
            eprintln!("CapturePreview failed: {e}")
        };
    }
}

#[cfg(test)]
#[test]
fn preview_cost_is_bounded() {
    assert_eq!(limit(1280, 720), Some([768, 432]));
    assert_eq!(limit(2048, 4096), Some([256, 512]));
    assert_eq!(limit(0, 1), None);
}
