//! v2.2.2 media:read is the single Home image, not an arbitrary host pathname.
use super::*;
use crate::files::shared::DENIED;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
pub(super) const CHANNEL: &str = "media:read";
const LIMIT: usize = 24 * 1024 * 1024 - 4096;

fn image_type(path: &Path) -> Option<(&'static str, &'static str, image::ImageFormat)> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "png" | "apng" => ("png", "image/png", image::ImageFormat::Png),
            "jpg" | "jpeg" => ("jpg", "image/jpeg", image::ImageFormat::Jpeg),
            "webp" => ("webp", "image/webp", image::ImageFormat::WebP),
            "gif" => ("gif", "image/gif", image::ImageFormat::Gif),
            _ => return None,
        },
    )
}
fn source(w: &Workspace) -> Option<&Path> {
    let path = w.prefs["mediaPath"]
        .as_str()
        .filter(|s| s.len() <= 4096 && !s.chars().any(char::is_control))?;
    let path = Path::new(path);
    (path.is_absolute() && image_type(path).is_some()).then_some(path)
}
#[derive(PartialEq)]
struct Identity {
    key: [u64; 2],
    size: u64,
    modified: std::time::SystemTime,
}
fn verified(path: &Path) -> Option<(File, Identity)> {
    let parent = path.parent()?.canonicalize().ok()?;
    let relative = path.file_name()?.to_str()?;
    let (_, file) = crate::files::shared::verified(&parent, relative).ok()?;
    let (key, single) = crate::material_text::identity(&file).ok()?;
    let meta = file.metadata().ok()?;
    if !single || !(1..=LIMIT as u64).contains(&meta.len()) {
        return None;
    }
    Some((
        file,
        Identity {
            key,
            size: meta.len(),
            modified: meta.modified().ok()?,
        },
    ))
}
struct Image {
    source: PathBuf,
    alias: String,
    identity: Identity,
    revoked: Arc<AtomicBool>,
}
impl Drop for Image {
    fn drop(&mut self) {
        self.revoked.store(true, Ordering::Release)
    }
}
#[derive(Default)]
pub(super) struct Host {
    image: Option<Image>,
    failed: bool,
    last: Option<Instant>,
}
impl Host {
    fn allow(&mut self, w: &Workspace) -> Option<()> {
        let path = source(w)?;
        let (_, identity) = verified(path)?;
        let alias = format!(
            "/Duo/{}.{}",
            crate::pairing::id(16).ok()?,
            image_type(path)?.0
        );
        self.image = Some(Image {
            source: path.to_owned(),
            identity,
            alias,
            revoked: Arc::default(),
        });
        self.last = None;
        Some(())
    }
    fn open(&self, w: &Workspace) -> Option<File> {
        let image = self.image.as_ref()?;
        if source(w) != Some(image.source.as_path()) {
            return None;
        }
        let (file, identity) = verified(&image.source)?;
        (identity == image.identity).then_some(file)
    }
    pub(super) fn snapshot(&mut self, w: &Workspace) -> Value {
        if self.open(w).is_none() {
            self.image = None;
        }
        self.image
            .as_ref()
            .map_or(Value::Null, |image| json!(image.alias))
    }
    pub(super) fn controls(&mut self, ui: &mut Ui, w: &Workspace, accent: Color32, l: usize) {
        let Some(path) = source(w) else {
            self.image = None;
            return;
        };
        let mut on = self
            .image
            .as_ref()
            .is_some_and(|image| image.source == path);
        if !on {
            self.image = None
        }
        let label = format!(
            "{} · {}",
            [
                "Показать гостю изображение с главного экрана",
                "Share the Home image with the guest"
            ][l],
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        if crate::controls::check(ui, &mut on, &label, accent) {
            self.image = None;
            self.failed = on && self.allow(w).is_none();
        }
        if self.failed {
            ui.weak(
                [
                    "Нужен обычный файл изображения меньше 24 МБ",
                    "Choose a regular image file below 24 MB",
                ][l],
            );
        }
    }
    pub(super) fn request(
        &mut self,
        w: &Workspace,
        chunks: resources::Chunks,
        req: lan::Request,
        mut base: Value,
    ) {
        let deny = || {
            let _ = req.reply.try_send(Err(DENIED.into()));
        };
        let args = &req.command["args"];
        let Some(image) = self
            .image
            .as_ref()
            .filter(|i| args.as_array().is_some_and(|a| a.len() == 1) && args[0] == i.alias)
        else {
            return deny();
        };
        if self
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_millis(750))
        {
            return deny();
        }
        let Some(file) = self.open(w) else {
            self.image = None;
            return deny();
        };
        let Some((_, mime, kind)) = image_type(&image.source) else {
            return deny();
        };
        let revoked = image.revoked.clone();
        self.last = Some(Instant::now());
        std::thread::spawn(move || {
            let result = (|| -> Result<Value, String> {
                let bytes = crate::material::image_bytes(file, LIMIT).map_err(|_| DENIED)?;
                if image::guess_format(&bytes).ok() != Some(kind) {
                    return Err(DENIED.into());
                }
                let value = json!(format!("data:{mime};base64,{}", STANDARD.encode(bytes)));
                base["result"] = chunks.begin(value, revoked.clone())?;
                if Instant::now() >= req.until || revoked.load(Ordering::Acquire) {
                    return Err(DENIED.into());
                }
                Ok(base)
            })();
            let _ = req.reply.try_send(result);
        });
    }
}
#[derive(Default)]
pub(super) struct Guest {
    path: String,
    image: Option<crate::skin::Motion>,
    waiting: bool,
    failed: bool,
}
impl Guest {
    pub(super) fn draw(&mut self, p: &Painter, area: Rect, fit: &Value, paused: bool) -> bool {
        if let Some(image) = &mut self.image {
            image.custom(p, area, &json!({"fit":fit}), paused, 1., None);
            true
        } else {
            false
        }
    }
    pub(super) fn receive(&mut self, doc: &Value) {
        let path = doc["settings"]["mediaPath"]
            .as_str()
            .filter(|p| {
                p.len() <= 4096
                    && !p.chars().any(char::is_control)
                    && image_type(Path::new(p)).is_some()
            })
            .unwrap_or_default();
        if path != self.path {
            *self = Self {
                path: path.to_owned(),
                ..Default::default()
            };
        }
    }
    pub(super) fn reply(&mut self, data: &Value) {
        if !std::mem::take(&mut self.waiting) {
            return;
        }
        self.image = (|| {
            let (_, mime, kind) = image_type(Path::new(&self.path))?;
            let encoded = data
                .as_str()?
                .strip_prefix(&format!("data:{mime};base64,"))?;
            if encoded.len() > LIMIT.div_ceil(3) * 4 {
                return None;
            }
            let bytes = STANDARD.decode(encoded).ok()?;
            if image::guess_format(&bytes).ok() != Some(kind) {
                return None;
            }
            let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(&bytes), kind)
                .into_dimensions()
                .ok()?;
            if w == 0 || h == 0 || w.max(h) > 8192 || u64::from(w) * u64::from(h) > 8 * 1024 * 1024
            {
                return None;
            }
            Some(crate::skin::Motion::from_bytes(bytes.into()))
        })();
        self.failed = self.image.is_none();
    }
    pub(super) fn show(&mut self, ui: &mut Ui, link: &Link, l: usize) {
        if self.path.is_empty() {
            return;
        }
        if let Some(image) = &mut self.image {
            let (area, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 180.), Sense::hover());
            if ui.is_rect_visible(area) {
                image.custom(
                    ui.painter(),
                    area,
                    &json!({"fit":"contain"}),
                    false,
                    1.,
                    None,
                );
            }
            if ui.button(["Скрыть изображение", "Hide image"][l]).clicked() {
                self.image = None
            }
        } else if self.waiting {
            ui.spinner();
        } else if ui
            .button(["Изображение главного экрана хоста", "View host Home image"][l])
            .clicked()
        {
            self.waiting = link
                .send(json!({"action":"resource","channel":CHANNEL,"args":[self.path]}))
                .is_ok();
            self.failed = !self.waiting;
        }
        if self.failed {
            ui.weak(["Изображение недоступно", "Image unavailable"][l]);
        }
    }
}
#[test]
fn home_image_uses_an_opaque_alias_and_requires_the_exact_approved_file() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("local.png");
    let b = dir.path().join("other.png");
    image::RgbImage::new(3, 2).save(&a).unwrap();
    image::RgbImage::new(1, 1).save(&b).unwrap();
    let mut host = Host::default();
    let mut w = Workspace::default();
    w.prefs["mediaPath"] = json!(a);
    assert_eq!(host.snapshot(&w), Value::Null);
    host.allow(&w).unwrap();
    let alias = host.snapshot(&w);
    assert!(!alias.as_str().unwrap().contains("local"));
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let request = |path: &Value| lan::Request {
        command: json!({"action":"resource","channel":CHANNEL,"args":[path]}),
        reply: tx.clone(),
        until: Instant::now() + Duration::from_secs(3),
    };
    host.request(&w, Default::default(), request(&json!(a)), json!({}));
    assert!(rx.try_recv().unwrap().is_err());
    host.request(&w, Default::default(), request(&alias), json!({}));
    let value = rx.recv_timeout(Duration::from_secs(3)).unwrap().unwrap();
    let mut guest = Guest::default();
    guest.receive(&json!({"settings":{"mediaPath":alias}}));
    guest.waiting = true;
    guest.reply(&value["result"]["value"]);
    assert!(guest.image.is_some());
    guest.receive(&json!({"settings":{}}));
    assert!(guest.image.is_none());
    w.prefs["mediaPath"] = json!(b);
    assert!(host.snapshot(&w).is_null());
    host.request(&w, Default::default(), request(&alias), json!({}));
    assert!(rx.try_recv().unwrap().is_err());
    host.allow(&w).unwrap();
    let saved = dir.path().join("old.png");
    std::fs::rename(&b, &saved).unwrap();
    std::fs::copy(&a, &b).unwrap();
    assert!(host.snapshot(&w).is_null());
    let restricted = dir.path().join("private.png");
    std::fs::copy(&a, &restricted).unwrap();
    w.prefs["mediaPath"] = json!(restricted);
    assert!(host.allow(&w).is_none());
}

#[test]
fn loopback_home_picture_replaced_after_approval_is_hidden_immediately() {
    let mut room = fixture::Room::connect();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("home.png");
    image::RgbImage::new(2, 3).save(&path).unwrap();
    room.w.prefs["mediaPath"] = json!(path);
    room.host.approved = true;
    room.wait(|r| r.guest.approved);
    assert!(room.guest.share.avatar.path.is_empty());
    room.host.share.resources.avatar.allow(&room.w).unwrap();
    room.wait(|r| !r.guest.share.avatar.path.is_empty());
    let ticket = room.guest.share.avatar.path.clone();
    assert!(ticket.starts_with("/Duo/") && !ticket.contains("home"));
    room.guest.share.avatar.waiting = true;
    room.guest
        .send(json!({"action":"resource","channel":CHANNEL,"args":[ticket]}));
    room.wait(|r| r.guest.share.avatar.image.is_some());
    room.w.prefs["mediaPath"] = Value::Null;
    room.wait(|r| r.guest.share.avatar.path.is_empty() && r.guest.share.avatar.image.is_none());
}
