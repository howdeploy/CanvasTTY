use super::{
    install,
    library::{self, INDEX, Theme},
};
use crate::{border, controls, fonts, skin, transfer::Progress};
use bytes::Bytes;
use eframe::egui::*;
use std::{
    collections::HashMap,
    io,
    sync::{Arc, atomic::Ordering, mpsc},
    time::Duration,
};

type Reply = mpsc::SyncSender<io::Result<Bytes>>;
enum Event {
    Current(&'static str),
    Image(Vec<u8>, Reply),
    Installed(&'static str, u64),
    Finished(io::Result<()>),
}
struct Job {
    progress: Arc<Progress>,
    events: mpsc::Receiver<Event>,
    current: &'static str,
    total: u64,
    all: bool,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    preview: Option<Box<crate::preview_image::Preview>>,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    reply: Option<Reply>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.progress.stop.store(true, Ordering::Release);
    }
}
impl Job {
    fn start(items: Vec<&'static Theme>, ctx: Context, all: bool) -> Self {
        let progress = Arc::new(Progress::default());
        let (tx, events) = mpsc::channel();
        let current = items[0].id.as_str();
        let total = items.iter().map(|t| t.bytes()).sum();
        let p = progress.clone();
        std::thread::spawn(move || {
            let send = |event| {
                tx.send(event).map_err(|_| io::ErrorKind::Interrupted)?;
                ctx.request_repaint();
                io::Result::Ok(())
            };
            let run = || {
                let base = library::base().ok_or(io::ErrorKind::NotFound)?;
                let client = install::client();
                for item in items {
                    send(Event::Current(&item.id))?;
                    let size = install::install(
                        &base,
                        item,
                        &p,
                        |name, file, n, hash, p| install::fetch(&client, name, file, n, hash, p),
                        |data| {
                            let (reply, rx) = mpsc::sync_channel(1);
                            send(Event::Image(data, reply))?;
                            rx.recv_timeout(Duration::from_secs(30))
                                .map_err(|_| io::ErrorKind::TimedOut)?
                        },
                    )?;
                    if item.id.starts_with("pixel:") {
                        border::pack::refresh_builtin(&item.id)
                            .map_err(|_| io::ErrorKind::InvalidData)?;
                    }
                    send(Event::Installed(&item.id, size))?;
                }
                Ok(())
            };
            let _ = send(Event::Finished(run()));
        });
        Self {
            progress,
            events,
            current,
            total,
            all,
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            preview: None,
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            reply: None,
        }
    }
}

#[derive(Default)]
pub(crate) struct Downloads {
    sizes: Option<HashMap<&'static str, u64>>,
    job: Option<Box<Job>>,
    failure: Option<(&'static str, io::ErrorKind, bool)>,
    last_frame: u64,
}

fn title(id: &str, l: usize) -> &str {
    if let Some(skin) = id.strip_prefix("frame:")
        && let Some(w) = super::BUNDLED.iter().find(|w| w.0 == skin)
    {
        return crate::settings::text(w.1, l);
    }
    let list = super::items(!id.starts_with("pixel:"));
    list.iter().find(|t| t.id == id).map_or(id, |t| {
        if l == 0 && !t.ru.is_empty() {
            &t.ru
        } else {
            &t.name
        }
    })
}
fn size(bytes: u64, l: usize) -> String {
    if bytes < 1024 {
        return format!("{} {}", bytes, ["Б", "B"][l]);
    }
    let (unit, div) = if bytes < 1024 * 1024 {
        (["КиБ", "KiB"][l], 1024.)
    } else {
        (["МиБ", "MiB"][l], 1048576.)
    };
    let number = format!("{:.1}", bytes as f64 / div);
    format!(
        "{} {}",
        if l == 0 {
            number.replace('.', ",")
        } else {
            number
        },
        unit
    )
}

impl Downloads {
    fn scan(&mut self) {
        self.sizes.get_or_insert_with(|| {
            let base = library::base();
            INDEX
                .iter()
                .filter_map(|t| Some((t.id.as_str(), t.installed(base.as_deref())?)))
                .collect()
        });
    }
    pub fn present(&self, id: &str) -> bool {
        self.sizes.as_ref().is_some_and(|s| s.contains_key(id))
    }
    fn missing(&self, id: Option<&str>) -> impl Iterator<Item = &'static Theme> {
        INDEX
            .iter()
            .filter(move |t| id.is_none_or(|key| key == t.id) && !self.present(&t.id))
    }
    pub fn start(&mut self, ctx: &Context, id: Option<&str>) {
        if self.job.is_some() {
            return;
        }
        self.sizes = None;
        self.scan();
        let items: Vec<_> = self.missing(id).collect();
        if !items.is_empty() {
            self.failure = None;
            self.job = Some(Box::new(Job::start(items, ctx.clone(), id.is_none())));
        }
    }
    pub fn tick(&mut self, ctx: &Context, frame: &eframe::Frame) -> bool {
        let Some(job) = self.job.as_mut() else {
            return false;
        };
        let mut changed = false;
        loop {
            match job.events.try_recv() {
                Ok(Event::Current(id)) => job.current = id,
                Ok(Event::Image(data, reply)) => {
                    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                    match crate::preview_image::Preview::new("image/avif", &data) {
                        Ok(preview) => {
                            job.preview = Some(preview);
                            job.reply = Some(reply);
                        }
                        Err(e) => {
                            let _ = reply.send(Err(io::Error::other(e)));
                        }
                    }
                    #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
                    {
                        let _ = (data, frame, ctx);
                        let _ = reply.send(Err(io::ErrorKind::Unsupported.into()));
                    }
                }
                Ok(Event::Installed(id, bytes)) => {
                    self.sizes.as_mut().unwrap().insert(id, bytes);
                    changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                result => {
                    self.failure = match result {
                        Ok(Event::Finished(Ok(()))) => None,
                        Ok(Event::Finished(Err(err))) => Some((job.current, err.kind(), job.all)),
                        _ => Some((job.current, io::ErrorKind::BrokenPipe, job.all)),
                    };
                    self.job = None;
                    return changed;
                }
            }
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(result) = crate::preview_image::Preview::poll(&mut job.preview, frame, ctx)
            && let Some(reply) = job.reply.take()
        {
            let _ = reply.send(result.map_err(io::Error::other));
        }
        changed
    }
    pub fn header(&mut self, ui: &mut Ui, l: usize, c: controls::Palette) {
        let frame = ui.ctx().cumulative_frame_nr();
        if self.job.is_none() && frame.saturating_sub(self.last_frame) > 1 {
            self.sizes = None;
        }
        self.last_frame = frame;
        self.scan();
        let sizes = self.sizes.as_ref().unwrap();
        let total = INDEX.iter().map(Theme::bytes).sum::<u64>();
        let left = self.missing(None).map(Theme::bytes).sum::<u64>();
        let stored = sizes.values().sum::<u64>();
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!(
                "{} {}/{}",
                ["Темы", "Themes"][l],
                sizes.len(),
                INDEX.len()
            ));
            ui.label(format!(
                "{} · {}",
                ["Общий вес", "Total download"][l],
                size(total, l)
            ));
            ui.weak(format!(
                "{} · {}",
                ["На диске", "On disk"][l],
                size(stored, l)
            ));
        });
        if let Some(job) = &self.job {
            let received = job.progress.received.load(Ordering::Acquire).min(job.total);
            let progress = received as f32 / job.total as f32;
            ui.add(ProgressBar::new(progress).text(format!(
                "{} · {} / {}",
                title(job.current, l),
                size(received, l),
                size(job.total, l)
            )));
            ui.ctx().request_repaint_after(Duration::from_millis(120));
            if ui
                .button(["Отменить загрузку", "Cancel download"][l])
                .clicked()
            {
                self.job = None;
                self.sizes = None;
                self.scan();
            }
        } else {
            if let Some((id, kind, all)) = self.failure {
                let message = match kind {
                    io::ErrorKind::Unsupported => [
                        "Для рамок нужен WebKit с AVIF.",
                        "Frames require WebKit with AVIF.",
                    ],
                    io::ErrorKind::InvalidData => {
                        ["Проверка темы не прошла.", "Theme verification failed."]
                    }
                    io::ErrorKind::AlreadyExists => {
                        ["Папка темы уже занята.", "Theme folder already exists."]
                    }
                    _ => [
                        "Не удалось скачать или сохранить тему.",
                        "Could not download or save theme.",
                    ],
                };
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!("{} · {}", title(id, l), message[l]),
                );
                if ui.button(["Повторить", "Retry"][l]).clicked() {
                    self.start(ui.ctx(), (!all).then_some(id));
                }
            }
            if left > 0 {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(controls::action(
                            ["Скачать все темы", "Download all themes"][l],
                            c.accent,
                        ))
                        .clicked()
                    {
                        self.start(ui.ctx(), None);
                    }
                    ui.label(format!(
                        "{} · {}",
                        ["Осталось", "Remaining"][l],
                        size(left, l)
                    ));
                });
            } else {
                ui.weak(["Все темы установлены", "All themes installed"][l]);
            }
        }
    }
    pub fn footer(&self, p: &Painter, r: Rect, id: &str, l: usize, c: controls::Palette) {
        let t = library::entry(id);
        let installed = t.is_none() || self.present(id);
        let active = self.job.as_ref().is_some_and(|job| job.current == id);
        let (icon, text) = if active {
            ("loader-circle", ["Загрузка", "Loading"][l])
        } else if !installed {
            ("download", ["Скачать", "Download"][l])
        } else if t.is_some() {
            ("check", ["На диске", "On disk"][l])
        } else {
            ("check", ["Встроено", "Built in"][l])
        };
        let bytes = self
            .sizes
            .as_ref()
            .and_then(|s| s.get(id).copied())
            .or_else(|| t.map(Theme::bytes))
            .or_else(|| {
                super::BUNDLED
                    .iter()
                    .find(|w| Some(w.0) == id.strip_prefix("canvas:"))
                    .map(|w| w.2.len() as u64)
            })
            .or_else(|| {
                (id == "night-coast")
                    .then_some(include_bytes!("../../assets/night-coast.webp").len() as u64)
            });
        let Some(n) = bytes else { return };
        let label = size(n, l);
        let color = if installed { c.muted } else { c.accent };
        let mut msg = format!("{text} · {label}");
        let font = fonts::strong(11.);
        if p.layout_no_wrap(msg.clone(), font.clone(), color).size().x > r.width() - 30. {
            msg = label;
        }
        let left = r.left_bottom() + vec2(9., -13.);
        skin::glyph(p, left + vec2(5., 0.), icon, 11., color);
        p.text(left + vec2(14., 0.), Align2::LEFT_CENTER, msg, font, color);
    }
}

#[cfg(feature = "visual-tests")]
pub(crate) struct Check {
    step: usize,
    frames: usize,
    start: std::time::Instant,
}
#[cfg(feature = "visual-tests")]
impl Check {
    pub fn new(profile: &std::path::Path) -> Self {
        library::FIXTURE.set(profile.join("theme-library")).unwrap();
        Self {
            step: 0,
            frames: 0,
            start: std::time::Instant::now(),
        }
    }
    pub fn frame(
        &mut self,
        app: &mut crate::Canvas,
        ctx: &Context,
        frame: &eframe::Frame,
        dir: &std::path::Path,
    ) {
        assert!(self.start.elapsed().as_secs() < 1200);
        let b = &mut app.panel.backgrounds;
        let p = &mut app.w.prefs;
        let d = &mut b.downloads;
        d.tick(ctx, frame);
        assert!(d.failure.is_none(), "Download failed {:?}", d.failure);
        let screenshots = ["canvas", "terminal", "frames", "one", "all"];
        if self.step == 3 && d.job.is_none() {
            assert!(d.present("alpine-dawn"));
            assert!(!d.present("analog-clock"));
            assert!(super::load("alpine-dawn", true).is_some());
        }
        if self.step == 4 && d.job.is_none() {
            *d = Downloads::default();
            d.scan();
            assert_eq!(d.missing(None).count(), 0);
            assert_eq!(
                crate::wallpaper::author::catalogue()
                    .as_array()
                    .unwrap()
                    .len(),
                6
            );
            d.start(ctx, None);
            assert!(d.job.is_none());
        }
        CentralPanel::default().show(ctx, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                ui.set_width(550.);
                match self.step {
                    0 | 4 => {
                        b.canvas(ui, p, 0, &mut None);
                    }
                    2 => {
                        app.panel.borders.choices(ui, p, 1, &mut b.downloads);
                    }
                    _ => {
                        b.gallery(ui, p, 0);
                    }
                }
            });
        });
        if let Some(job) = &b.downloads.job {
            ctx.request_repaint_after(Duration::from_millis(200));
            if job.progress.stop.load(Ordering::Acquire) {
                panic!("download cancelled");
            }
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(30));
        if matches!(self.step, 0 | 4) && !b.previews_ready() {
            return;
        }
        self.frames += 1;
        if self.frames == 26 {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::new(self.step)));
        }
        if let Some(image) = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                eframe::egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        }) {
            let name = screenshots[self.step];
            let pixels = image
                .pixels
                .iter()
                .flat_map(|p| p.to_array())
                .collect::<Vec<_>>();
            image::save_buffer(
                dir.join(format!("{name}.png")),
                &pixels,
                image.width() as u32,
                image.height() as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            self.step += 1;
            self.frames = 0;
            match self.step {
                3 => b.downloads.start(ctx, Some("alpine-dawn")),
                4 => b.downloads.start(ctx, None),
                5 => {
                    let total = b.downloads.sizes.as_ref().unwrap().values().sum::<u64>();
                    std::fs::write(
                        dir.join("installed.txt"),
                        format!("155 / 155 · {total} bytes"),
                    )
                    .unwrap();
                    app.approved = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                _ => {}
            }
        }
    }
}
