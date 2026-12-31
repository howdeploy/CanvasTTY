//! At most one frame in flight per visible asset, shared by all matching cards.
use super::pack;
use crate::{
    material_text::{read, regular},
    skin::Motion,
};
use eframe::egui::{Context, TextureHandle, TextureOptions};
use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

pub(crate) struct Stream {
    pub frame: u64,
    #[cfg(feature = "visual-tests")]
    pub uploads: u64,
    next: mpsc::SyncSender<()>,
    ready: mpsc::Receiver<crate::video::Frame>,
    waiting: bool,
    deadline: Option<Instant>,
    texture: Option<TextureHandle>,
    options: TextureOptions,
}

impl Stream {
    pub fn open(ctx: &Context, key: Arc<str>) -> Self {
        Self::start(ctx, key, None, TextureOptions::LINEAR)
    }
    pub fn movie(ctx: &Context, file: Arc<tempfile::TempPath>, options: TextureOptions) -> Self {
        Self::start(ctx, "".into(), Some(file), options)
    }
    fn start(
        ctx: &Context,
        key: Arc<str>,
        file: Option<Arc<tempfile::TempPath>>,
        options: TextureOptions,
    ) -> Self {
        let (next, requests) = mpsc::sync_channel(1);
        let (tx, ready) = mpsc::sync_channel(1);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let Some(path) = file
                .as_ref()
                .map(|p| p.to_path_buf())
                .or_else(|| pack::path(&key))
            else {
                return;
            };
            let deliver = |frame: crate::video::Frame| {
                let animated = frame.0 != u32::MAX;
                if tx.send(frame).is_err() {
                    return false;
                }
                ctx.request_repaint();
                animated && requests.recv().is_ok()
            };
            if crate::video::supported_path(&path) {
                while regular(&path).is_ok() {
                    let Ok(mut reader) = crate::video::Reader::open(&path) else {
                        break;
                    };
                    let mut seen = false;
                    while let Some(frame) = reader.next() {
                        seen = true;
                        if !deliver(frame) {
                            return;
                        }
                    }
                    if !seen {
                        break;
                    }
                }
                #[cfg(target_os = "macos")]
                if file.is_none() && crate::video::webm::is_webm(&path) {
                    crate::video::webm::fallback(&ctx, &key);
                }
            } else if let Ok(data) = regular(&path).and_then(|f| read(f, 20 * 1024 * 1024)) {
                let mut source = Motion::from_bytes(data.into());
                while let Some(mut frame) = source.next() {
                    if source.is_static() {
                        frame.0 = u32::MAX;
                    }
                    if !deliver(frame) {
                        return;
                    }
                }
            }
        });
        Self {
            frame: 0,
            #[cfg(feature = "visual-tests")]
            uploads: 0,
            next,
            ready,
            waiting: true,
            deadline: None,
            texture: None,
            options,
        }
    }
    pub fn update(&mut self, ctx: &Context, frame: u64, paused: bool) -> Option<TextureHandle> {
        self.frame = frame;
        let now = Instant::now();
        if self.waiting
            && (self.texture.is_none() || !paused && self.deadline.is_some_and(|at| now >= at))
            && let Ok((delay, origin, image)) = self.ready.try_recv()
        {
            self.waiting = false;
            #[cfg(feature = "visual-tests")]
            {
                self.uploads += 1;
            }
            let options = self.options;
            if let Some(t) = &mut self.texture {
                if origin == [0, 0] && image.size == t.size() {
                    t.set(image, options);
                } else if origin[0] + image.width() <= t.size()[0]
                    && origin[1] + image.height() <= t.size()[1]
                {
                    t.set_partial(origin, image, options);
                } else {
                    return self.texture.clone();
                }
            } else {
                self.texture = Some(ctx.load_texture("Terminal frame", image, options));
            }
            self.deadline =
                (delay != u32::MAX).then(|| now + Duration::from_millis(u64::from(delay.max(16))));
        }
        if !paused && let Some(due) = self.deadline {
            if !self.waiting {
                self.waiting = self.next.try_send(()).is_ok();
            }
            if due > now {
                ctx.request_repaint_after(due - now);
            }
        }
        self.texture.clone()
    }
}
