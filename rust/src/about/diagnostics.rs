//! The preview, export and upload all refer to the same selected bytes.
use super::*;
use std::sync::{Arc, mpsc};

pub(super) fn valid_description(s: &str) -> bool {
    s.trim().encode_utf16().count() >= 5 && s.encode_utf16().count() <= 8000
}

pub(super) fn redact(s: &str) -> String {
    let mut cleaned = crate::control::redact::masked_tail(s, s.len().saturating_mul(12));
    const DUO: &str = "canvasduo://";
    let lower = cleaned.to_ascii_lowercase();
    for (start, _) in lower.rmatch_indices(DUO) {
        let end = start + DUO.len();
        let n = lower.as_bytes()[end..]
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || b"_-".contains(c))
            .count();
        cleaned.replace_range(start..end + n, "<duo-invitation>");
    }
    if let Some(home) = directories::BaseDirs::new()
        && let Some(path) = home.home_dir().to_str().filter(|s| s.len() > 3)
    {
        cleaned = cleaned.replace(path, "<home>");
    }
    cleaned
}

#[derive(Clone)]
pub(super) struct Attachment {
    name: String,
    mime: &'static str,
    bytes: Arc<[u8]>,
    thumb: TextureHandle,
}
impl Attachment {
    pub(super) fn load(path: &Path, ctx: &Context) -> Result<Self, String> {
        let data =
            crate::material_text::read(crate::material_text::regular(path)?, 2 * 1024 * 1024)?;
        let mime = match image::guess_format(&data) {
            Ok(image::ImageFormat::Png) => "image/png",
            Ok(image::ImageFormat::Jpeg) => "image/jpeg",
            _ => return Err("diagnosticsImageFailed".into()),
        };
        let mut decoder = image::ImageReader::new(std::io::Cursor::new(&data))
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(64 * 1024 * 1024);
        limits.max_image_height = Some(4096);
        limits.max_image_width = Some(4096);
        decoder.limits(limits);
        use image::ImageDecoder;
        let mut decoder = decoder.into_decoder().map_err(|e| e.to_string())?;
        let orientation = decoder
            .orientation()
            .unwrap_or(image::metadata::Orientation::NoTransforms);
        let mut image = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
        image.apply_orientation(orientation);
        let image = image.thumbnail(720, 360).to_rgba8();
        let size = [image.width() as usize, image.height() as usize];
        let thumb = ctx.load_texture(
            "diagnostic-image",
            ColorImage::from_rgba_unmultiplied(size, &image),
            TextureOptions::LINEAR,
        );
        Ok(Self {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            mime,
            bytes: data.into(),
            thumb,
        })
    }
    pub(super) fn payload(&self) -> Value {
        use base64::{Engine, engine::general_purpose::STANDARD};
        json!({"mimeType":self.mime,"base64":STANDARD.encode(&self.bytes)})
    }
}

fn background<T: Send + 'static>(
    ctx: &Context,
    task: impl FnOnce() -> T + Send + 'static,
) -> mpsc::Receiver<T> {
    let (tx, rx) = mpsc::sync_channel(1);
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(task());
        ctx.request_repaint();
    });
    rx
}

fn poll<T>(slot: &mut Option<mpsc::Receiver<Result<T, String>>>) -> Option<Result<T, String>> {
    let result = match slot.as_ref()?.try_recv() {
        Ok(result) => result,
        Err(mpsc::TryRecvError::Empty) => return None,
        Err(mpsc::TryRecvError::Disconnected) => Err("diagnosticsFailed".into()),
    };
    *slot = None;
    Some(result)
}

#[derive(Default)]
pub(super) struct Form {
    description: String,
    attachment: Option<Attachment>,
    loading: Option<mpsc::Receiver<Result<Attachment, String>>>,
    submitting: Option<mpsc::Receiver<Result<String, String>>>,
    status: String,
}

impl Form {
    fn complete(&mut self, l: usize, journal: &journal::Journal) {
        if let Some(image) = poll(&mut self.loading) {
            if let Ok(replacement) = image {
                self.attachment = Some(replacement);
            } else {
                self.status = text("diagnosticsImageFailed", l).into();
            }
        }
        if let Some(response) = poll(&mut self.submitting) {
            journal.record(if response.is_ok() {
                journal::Event::Sent
            } else {
                journal::Event::Failed
            });
            self.status = match response {
                Ok(id) => {
                    self.description.clear();
                    self.attachment = None;
                    format!("{} {id}", text("diagnosticsSent", l))
                }
                Err(e) if e == "diagnosticsTooLarge" => text("diagnosticsTooLarge", l).into(),
                Err(_) => text("diagnosticsFailed", l).into(),
            };
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, c: Palette, l: usize, journal: &journal::Journal) {
        self.complete(l, journal);
        let destination = network::destination();
        let sending = self.submitting.is_some();
        let t = |key: &'static str| text(key, l);
        let heading =
            |ui: &mut Ui, s: &str| ui.label(RichText::new(s).font(fonts::strong(12.)).color(c.fg));
        let small = |ui: &mut Ui, s: &str| ui.label(RichText::new(s).size(11.).color(c.muted));
        heading(ui, t("diagnosticsTitle"));
        small(
            ui,
            [
                "В отчёт входят описание, версия, операционная система и выбранное изображение. При отправке на сервер также прикладывается журнал состояний приложения и сеансов без команд, путей и вывода терминала.",
                "Includes your description, version, operating system and optional image. Sending to a server also attaches the app and session status log. Commands, paths and terminal output are excluded.",
            ][l],
        );
        ui.add_space(7.);
        let label = heading(ui, t("diagnosticsProblem"));
        let edit = ui
            .add_enabled(
                !sending,
                TextEdit::multiline(&mut self.description)
                    .char_limit(8000)
                    .desired_width(f32::INFINITY)
                    .desired_rows(4)
                    .margin(10.)
                    .background_color(c.soft)
                    .hint_text(t("diagnosticsPlaceholder")),
            )
            .labelled_by(label.id);
        if edit.changed() {
            self.status.clear();
        }
        let enabled = !sending && self.loading.is_none();
        ui.horizontal_wrapped(|ui| {
            let select = if self.loading.is_some() {
                "diagnosticsImageLoading"
            } else if self.attachment.is_some() {
                "diagnosticsReplaceImage"
            } else {
                "diagnosticsAttachImage"
            };
            if ui
                .add_enabled_ui(enabled, |ui| action(ui, t(select), c))
                .inner
                && let Some(path) = workshop::pick_file("PNG · JPEG", &["jpg", "jpeg", "png"])
            {
                self.status.clear();
                let ctx = ui.ctx().clone();
                self.loading = Some(background(ui.ctx(), move || Attachment::load(&path, &ctx)));
            }
            let ready = self.loading.is_none() && !sending && valid_description(&self.description);
            let send = if sending {
                "diagnosticsSending"
            } else {
                "diagnosticsSend"
            };
            if ui
                .add_enabled_ui(ready && destination.is_some(), |ui| action(ui, t(send), c))
                .inner
                && let Some(url) = destination.as_ref().cloned()
            {
                self.status.clear();
                let description = self.description.clone();
                let attachment = self.attachment.clone();
                let snapshot = journal.snapshot();
                self.submitting = Some(background(ui.ctx(), move || {
                    network::send(&url, &description, attachment.as_ref(), snapshot)
                }));
            }
            let save = ["Сохранить на устройстве", "Save locally"][l];
            if ui
                .add_enabled_ui(ready && self.submitting.is_none(), |ui| action(ui, save, c))
                .inner
                && let Some(dir) = workshop::folder()
            {
                let dest = dir.join(format!(
                    "CanvasTTY-Rust-{}.json",
                    chrono::Local::now().format("%Y%m%d-%H%M%S")
                ));
                self.status = write_report(&dest, &self.description, self.attachment.as_ref())
                    .map_or_else(|e| e, |_| dest.display().to_string());
            }
        });
        small(ui, t("diagnosticsImageHelp"));
        if let Some(image) = &self.attachment {
            let (bounds, response) = ui.allocate_exact_size(
                vec2(ui.available_width().clamp(1., 360.), 180.),
                Sense::hover(),
            );
            ui.painter().rect(
                bounds,
                10.,
                c.soft,
                (1., c.fg.gamma_multiply(0.18)),
                StrokeKind::Inside,
            );
            let size = image.thumb.size_vec2();
            let fit = size * (bounds.shrink(3.).size() / size).min_elem().max(0.);
            Image::new(&image.thumb)
                .corner_radius(8.)
                .paint_at(ui, Rect::from_center_size(bounds.center(), fit));
            response.widget_info(|| {
                WidgetInfo::labeled(WidgetType::Image, true, t("diagnosticsImagePreview"))
            });
            crate::fonts::ensure(ui.ctx(), image.name.chars());
            small(ui, &image.name);
            if ui
                .add_enabled_ui(!sending, |ui| action(ui, t("diagnosticsRemoveImage"), c))
                .inner
            {
                self.attachment = None;
                self.status.clear();
            }
        }
        if let Some(host) = destination.as_ref().and_then(url::Url::host_str) {
            small(
                ui,
                &format!("{} {host}", ["Сервер отчётов", "Report server"][l]),
            );
        } else {
            small(
                ui,
                [
                    "Сервер отчётов не настроен. Можно сохранить копию на устройстве.",
                    "No report server configured. You can save a local copy.",
                ][l],
            );
        }
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejected_reports_keep_the_draft_and_an_acknowledgement_clears_it() {
        let mut form = Form {
            description: "A reproducible failure".into(),
            ..Default::default()
        };
        let (tx, rx) = mpsc::channel();
        form.submitting = Some(rx);
        drop(tx);
        form.complete(1, &journal::Journal::default());
        assert_eq!(form.status, text("diagnosticsFailed", 1));
        assert_eq!(form.description, "A reproducible failure");
        let (tx, rx) = mpsc::channel();
        form.submitting = Some(rx);
        tx.send(Ok("fixture-id".into())).unwrap();
        form.complete(1, &journal::Journal::default());
        assert!(form.description.is_empty() && form.submitting.is_none());
        assert!(form.status.contains("fixture-id"));
    }
    #[test]
    fn invalid_disabled_and_truncated_images_stay_out_of_the_report() {
        let ctx = Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("bad.jpg");
        for data in [
            &[][..],
            &b"GIF89a"[..],
            b"\xff\xd8\xff",
            b"\x89PNG\r\n\x1a\n",
        ] {
            fs::write(&path, data).unwrap();
            assert!(Attachment::load(&path, &ctx).is_err());
        }
        fs::File::create(&path)
            .unwrap()
            .set_len(2 * 1024 * 1024 + 1)
            .unwrap();
        assert!(Attachment::load(&path, &ctx).is_err());
        assert!(!valid_description("  你好  "));
        assert!(valid_description(&"🙂".repeat(4000)));
    }
}
