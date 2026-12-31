mod binary;
mod diagnostics;
pub(crate) mod journal;
use diagnostics::Attachment;
mod network;
pub(crate) mod update;
use crate::{
    controls::{self, Palette},
    fonts,
    settings::text,
    workshop,
};
use eframe::egui::*;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const FAQ: [(&str, [&str; 2]); 5] = [
    (
        "Status",
        [
            "Учитываются запуск и завершение процесса, активность терминала, его сигналы и запросы ACP. У разных CLI признаки ожидания ответа различаются.",
            "Process lifetime, terminal activity, notifications and ACP prompts determine status. Some CLIs have no structured events.",
        ],
    ),
    (
        "Data",
        [
            "Фильтр PreToolUse читает локальное описание операции и возвращает только запрет. История вывода терминала не включается в отчёт об ошибке.",
            "PreToolUse reads a local tool request and only returns denials. Diagnostic reports omit terminal history.",
        ],
    ),
    (
        "Disable",
        [
            "Изменения конфигурации применяются к новым запускам. Уже работающие процессы используют параметры своего запуска.",
            "New launches use the updated settings. Running processes retain their launch configuration.",
        ],
    ),
    (
        "ProviderTrust",
        [
            "Провайдер может потребовать отдельного подтверждения запуска вспомогательной программы. Проверьте путь и назначение перед подтверждением.",
            "A provider can ask you to verify a bridge. Check its path and purpose before confirming.",
        ],
    ),
    (
        "PluginHooks",
        [
            "Хуки расширений способны выполнять код с правами вашей учётной записи. В режиме локального просмотра они отключены.",
            "Plugin hooks can run code with your account permissions. Local preview keeps these hooks disabled.",
        ],
    ),
];

pub(crate) fn version(s: &str) -> Option<[u32; 3]> {
    let mut it = s.split('.');
    let mut v = [0; 3];
    for component in &mut v {
        let n = it.next()?;
        if n.is_empty() || n.len() > 9 || !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *component = n.parse().ok()?;
    }
    it.next().is_none().then_some(v)
}
fn package() -> &'static str {
    match (
        std::env::consts::OS,
        std::env::consts::ARCH,
        cfg!(feature = "linux-webkit"),
    ) {
        ("macos", "aarch64", _) => "CanvasTTY-Rust-macOS-arm64.zip",
        ("macos", "x86_64", _) => "CanvasTTY-Rust-macOS-x86_64.zip",
        ("windows", "aarch64", _) => "CanvasTTY-Rust-Windows-arm64.zip",
        ("windows", "x86_64", _) => "CanvasTTY-Rust-Windows-x64.zip",
        ("linux", "aarch64", true) => "CanvasTTY-Rust-Linux-aarch64.tar.gz",
        ("linux", "aarch64", false) => "CanvasTTY-Rust-Linux-aarch64-light.tar.gz",
        ("linux", "x86_64", true) => "CanvasTTY-Rust-Linux-x86_64.tar.gz",
        ("linux", "x86_64", false) => "CanvasTTY-Rust-Linux-x86_64-light.tar.gz",
        _ => "",
    }
}
fn select(base: &Path) -> Result<Option<PathBuf>, String> {
    use sha2::{Digest, Sha256};
    let mut best = update::stable(VERSION).unwrap();
    let mut result = None;
    let items = fs::read_dir(base).map_err(|e| e.to_string())?;
    for dir in items
        .flatten()
        .map(|e| e.path())
        .chain([base.to_path_buf()])
    {
        let Some(v) = dir
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(update::stable)
        else {
            continue;
        };
        let package = dir.join(package());
        if v <= best || !package.is_file() || dir.is_symlink() {
            continue;
        }
        best = v;
        result = Some(package);
    }
    if let Some(path) = result.as_ref() {
        let manifest = path.with_file_name("SHA256SUMS");
        let data =
            crate::material_text::read(crate::material_text::regular(&manifest)?, 64 * 1024)?;
        let digest = update::digest(&data, package())?;
        let mut file = crate::material_text::regular(path)?;
        if file.metadata().map_err(|e| e.to_string())?.len() > 256 * 1024 * 1024 {
            return Err("Слишком большой пакет".into());
        }
        let mut hash = Sha256::new();
        std::io::copy(
            &mut Read::by_ref(&mut file).take(256 * 1024 * 1024 + 1),
            &mut hash,
        )
        .map_err(|e| e.to_string())?;
        if hash.finalize()[..] != digest {
            return Err("Контрольная сумма не совпадает".into());
        }
    }
    Ok(result)
}
fn build_report(description: &str, attachment: Option<&Attachment>) -> Result<Value, String> {
    if !diagnostics::valid_description(description) {
        return Err("Описание должно содержать от 5 до 8 000 символов".into());
    }
    let mut report = json!({"app":"CanvasTTY Rust","version":VERSION,"os":std::env::consts::OS,"arch":std::env::consts::ARCH,
        "description":diagnostics::redact(description.trim())});
    if let Some(attachment) = attachment {
        report["image"] = attachment.payload();
    }
    Ok(report)
}
fn write_report(
    dest: &Path,
    description: &str,
    attachment: Option<&Attachment>,
) -> Result<(), String> {
    let report = build_report(description, attachment)?;
    let mut file = tempfile::NamedTempFile::new_in(dest.parent().ok_or("Неверный путь")?)
        .map_err(|e| e.to_string())?;
    serde_json::to_writer_pretty(&mut file, &report).map_err(|e| e.to_string())?;
    file.flush().map_err(|e| e.to_string())?;
    file.persist_noclobber(dest)
        .map_err(|e| e.error.to_string())?;
    Ok(())
}
fn action(ui: &mut Ui, title: &str, c: Palette) -> bool {
    ui.add(
        Button::new(
            RichText::new(title)
                .font(fonts::strong(11.5))
                .color(crate::BASE),
        )
        .fill(c.accent)
        .min_size(vec2(100., 28.))
        .corner_radius(7.),
    )
    .clicked()
}
type ReleaseCheck = std::sync::mpsc::Receiver<Result<Option<network::Release>, String>>;
#[derive(Default)]
pub struct About {
    pub(crate) journal: journal::Journal,
    diagnostics: diagnostics::Form,
    notice: String,
    found: Option<PathBuf>,
    remote: Option<ReleaseCheck>,
    checking_previews: bool,
    release: Option<network::Release>,
    downloading: Option<update::Download>,
    downloaded: Option<update::Package>,
    confirm: bool,
    pub restart_requested: bool,
    next_check: Option<std::time::Instant>,
    dismissed: Option<String>,
    check: Option<std::sync::mpsc::Receiver<Result<Option<update::Package>, String>>>,
}
impl About {
    pub(crate) fn check_online(&mut self, ctx: &Context) {
        self.check_channel(ctx, false)
    }
    fn check_channel(&mut self, ctx: &Context, previews: bool) {
        if self.remote.is_some() || self.downloading.is_some() || self.check.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.remote = Some(rx);
        self.checking_previews = previews;
        self.notice.clear();
        self.found = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(network::latest(previews));
            ctx.request_repaint();
        });
    }
    pub(crate) fn update_notice(
        &mut self,
        ctx: &Context,
        l: usize,
        elapsed: std::time::Duration,
        blocked: bool,
    ) -> bool {
        use std::time::{Duration, Instant};
        if !cfg!(any(debug_assertions, test, feature = "visual-tests"))
            && !*crate::profile::TESTING
            && self.downloading.is_none()
            && self.downloaded.is_none()
            && option_env!("CANVASTTY_RELEASE_REPOSITORY").is_some()
        {
            let next = self.next_check.get_or_insert_with(|| {
                Instant::now() + Duration::from_secs(30).saturating_sub(elapsed)
            });
            if Instant::now() >= *next {
                *next = Instant::now() + Duration::from_secs(3600);
                if self.check.is_none() {
                    self.check_online(ctx)
                }
            } else {
                ctx.request_repaint_after(next.saturating_duration_since(Instant::now()));
            }
        }
        if let Some(rx) = &self.remote
            && let Ok(reply) = rx.try_recv()
        {
            self.remote = None;
            self.release = None;
            self.confirm = false;
            self.downloaded = None;
            match reply {
                Ok(Some(release)) => self.release = Some(release),
                Ok(None) if self.checking_previews => self.notice = ["Среди последних 30 выпусков нет более новой версии.", "No newer version among the last 30 releases."][l].into(),
                Err(e) if e == "GitHub Releases · 404" => self.notice = ["GitHub не нашёл доступный выпуск. Для закрытого репозитория откройте GitHub в браузере с доступом и проверьте скачанный пакет локально.", "No release visible to GitHub API. For private repositories, sign in through your browser and check the downloaded package locally."][l].into(),
                Ok(None) => {
                    self.notice = [
                        "Новой стабильной версии Rust нет.",
                        "There is no newer stable Rust release.",
                    ][l]
                        .into()
                }
                Err(e) => self.notice = e,
            }
        }
        let Some(network::Release { url, .. }) = &self.release else {
            return false;
        };
        if blocked || self.dismissed.as_ref() == Some(url) {
            return false;
        }
        let mut open = false;
        Area::new("update-notice".into())
            .order(Order::Foreground)
            .anchor(
                Align2::RIGHT_TOP,
                vec2(-12., crate::titlebar::height(ctx) + 10.),
            )
            .show(ctx, |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let version = url.rsplit('/').next().unwrap_or_default();
                        if ui.button(format!("CanvasTTY Rust {version}")).clicked() {
                            open = true
                        }
                        ui.hyperlink_to(["Открыть выпуск", "View release"][l], url);
                        if ui
                            .small_button("×")
                            .on_hover_text(["Скрыть", "Dismiss"][l])
                            .clicked()
                        {
                            self.dismissed = Some(url.clone())
                        }
                    })
                })
            });
        open
    }
    pub(crate) fn check(&mut self, path: PathBuf, ctx: &Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.check = Some(rx);
        self.confirm = false;
        self.downloaded = None;
        self.found = None;
        self.notice.clear();
        let context = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(select(&path).and_then(|entry| entry.map(update::local).transpose()));
            context.request_repaint();
        });
    }
    pub fn prepare_restart(&mut self) -> bool {
        self.downloaded.take().is_some_and(update::Package::arm)
    }
    fn update_actions(&mut self, ui: &mut Ui, l: usize, c: Palette) {
        use std::sync::mpsc::TryRecvError;
        if let Some(job) = &self.downloading {
            match job.rx.try_recv() {
                Ok(Ok(package)) => {
                    let signed = package.signed();
                    self.found = Some(package.archive.clone());
                    self.notice=if signed {
                        ["Подпись и пакет проверены. Можно установить новую версию.","Signature and package verified. Ready to install."][l]
                    } else {
                        ["Сумма совпадает. В этой сборке нет ключа издателя. Установите пакет вручную после проверки источника.","Checksum matched. This build has no publisher key. Verify the source before manual installation."][l]
                    }.into();
                    self.downloaded = Some(package);
                    self.downloading = None;
                }
                Ok(Err(e)) => {
                    self.notice = e;
                    self.downloading = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.notice = ["Загрузка прервана", "Download interrupted"][l].into();
                    self.downloading = None;
                }
                Err(TryRecvError::Empty) => {
                    ui.add(ProgressBar::new(job.fraction()).show_percentage());
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(120));
                    if ui.small_button(["Отмена", "Cancel"][l]).clicked() {
                        self.downloading = None;
                        self.notice.clear();
                    }
                    return;
                }
            }
        }
        if self.check.is_some() || self.remote.is_some() {
            ui.spinner();
            return;
        }
        if let Some(r) = &self.release {
            ui.hyperlink_to(format!("CanvasTTY Rust v{} · GitHub", r.version), &r.url);
            if !r.notes.is_empty() {
                ui.label(&r.notes);
            }
            if let Some(size) = r.download_size
                && self.downloaded.is_none()
                && action(ui, ["Скачать обновление", "Download update"][l], c)
            {
                self.notice.clear();
                self.downloading = Some(update::Download::start(
                    r.version.clone(),
                    size,
                    ui.ctx().clone(),
                ));
                return;
            }
        }
        if self
            .downloaded
            .as_ref()
            .is_some_and(update::Package::signed)
        {
            if self.confirm {
                ui.label(["Открытые процессы терминалов завершатся. Новая версия установится отдельно, текущая останется на диске.","Terminal processes will stop. The new version will be installed separately and the current version will remain on disk."][l]);
                if ui.small_button(["Отмена", "Cancel"][l]).clicked() {
                    self.confirm = false;
                }
                if action(ui, ["Перезапустить", "Restart"][l], c) {
                    self.restart_requested = true;
                    self.confirm = false;
                }
            } else if action(
                ui,
                ["Установить и перезапустить", "Install and restart"][l],
                c,
            ) {
                self.confirm = true;
            }
            return;
        }
        if action(ui, ["Проверить обновления", "Check for updates"][l], c) {
            self.check_online(ui.ctx());
        }
        if ui
            .small_button(["Проверить и предрелизы", "Include prereleases"][l])
            .clicked()
        {
            self.check_channel(ui.ctx(), true);
        }
        if let Ok(repo) = crate::market::repository(network::REPO) {
            ui.hyperlink_to(
                ["Все выпуски на GitHub", "All releases on GitHub"][l],
                format!("https://github.com/{repo}/releases"),
            );
        }
        if ui
            .small_button(["Проверить локальный пакет", "Check local package"][l])
            .clicked()
            && let Some(dir) = workshop::folder()
        {
            self.release = None;
            self.check(dir, ui.ctx());
        }
    }
    pub fn show(&mut self, ui: &mut Ui, p: &Value, l: usize) {
        let c = controls::palette(p);
        let small = |ui: &mut Ui, s: &str| {
            ui.label(RichText::new(s).size(11.).color(c.muted));
        };
        let heading = |ui: &mut Ui, s: &str| {
            ui.label(RichText::new(s).font(fonts::strong(12.)).color(c.fg));
        };
        ui.add_space(4.);
        Frame::new()
            .fill(c.soft)
            .inner_margin(20)
            .corner_radius(17.)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add_space(11.);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("CanvasTTY").font(fonts::strong(28.)));
                    small(ui, &format!("Rust v{VERSION}"));
                });
                ui.add_space(6.);
                small(ui, text("aboutDescription", l));
                ui.add_space(11.);
            });
        ui.add_space(13.);
        Frame::new().fill(c.soft).inner_margin(16).corner_radius(13.).show(ui,|ui|{
            ui.set_width(ui.available_width());
            heading(ui,["Обновления CanvasTTY","CanvasTTY updates"][l]);
            small(ui,&format!("{} v{VERSION} · {} {}",["Текущая версия","Current version"][l],std::env::consts::OS,std::env::consts::ARCH));
            ui.add_space(6.);
            if let Some(rx)=&self.check&&let Ok(result)=rx.try_recv(){
                self.check=None;
                match result{
                    Ok(Some(result))=>{
                        if result.signed(){
                            self.notice=["Подпись и пакет проверены. Можно установить новую версию.","Signature and package verified. Ready to install."][l].into();
                            self.downloaded=Some(result);
                        }else{
                            self.notice=["Найден пакет с совпадающей контрольной суммой. Проверьте его источник перед установкой.","Matching package checksum. Verify the source before installation."][l].into();
                            self.found=Some(result.archive);
                        }
                    }
                    Ok(None)=>self.notice=["В выбранной папке нет более новой сборки Rust.","No newer Rust build in the selected folder."][l].into(),
                    Err(e)=>self.notice=e,
                }
            }
            self.update_actions(ui,l,c);
            if !self.notice.is_empty(){small(ui,&self.notice)}
            if let Some(file)=&self.found{
                ui.label(file.display().to_string());
                if ui.button(["Показать папку пакета","Reveal package folder"][l]).clicked()&&let Some(parent)=file.parent()&&let Ok(url)=url::Url::from_directory_path(parent){ui.ctx().open_url(OpenUrl::new_tab(url.to_string()))}
            }
        });
        ui.add_space(18.);
        self.diagnostics.show(ui, c, l, &self.journal);
        ui.add_space(14.);
        ui.separator();
        ui.add_space(8.);
        heading(ui, &text("aboutFaq", l).to_uppercase());
        ui.add_space(9.);
        faq(ui, c, l);
        small(
            ui,
            "howdeploy/CanvasTTY v2.2.2 · MIT · Instrument Sans · Lucide",
        );
    }
}

fn faq(ui: &mut Ui, c: crate::controls::Palette, l: usize) {
    for (key, answer) in FAQ {
        let label = format!("aboutFaq{key}Question");
        let question = text(&label, l);
        let id = ui.make_persistent_id(("faq", key));
        let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        let label = ui.painter().layout(
            question.into(),
            fonts::strong(13.),
            c.fg,
            (ui.available_width() - 54.).max(60.),
        );
        let (row, res) = ui.allocate_exact_size(
            vec2(ui.available_width(), (label.size().y + 23.).max(44.)),
            Sense::click(),
        );
        let res = res.on_hover_cursor(CursorIcon::PointingHand);
        if res.clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_temp(id, open));
        }
        res.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, open, question));
        let fill = if res.hovered() || res.has_focus() {
            c.soft.lerp_to_gamma(Color32::WHITE, 0.06)
        } else {
            c.soft
        };
        ui.painter().rect_filled(row, 10., fill);
        let center = row.right_center() - vec2(20., 0.);
        let pen = ui.painter();
        pen.line_segment(
            [center - vec2(6., 0.), center + vec2(6., 0.)],
            (1.6, c.accent),
        );
        let h = 6.
            * (1.
                - crate::easing::state(
                    ui.ctx(),
                    id.with("expanded"),
                    open,
                    0.18,
                    crate::easing::ease,
                ));
        if h > 0.1 {
            pen.line_segment(
                [center - vec2(0., h), center + vec2(0., h)],
                (1.6, c.accent),
            );
        }
        pen.galley(
            row.left_center() + vec2(14., -label.size().y * 0.5),
            label,
            c.fg,
        );
        if open {
            Frame::new()
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(answer[l]).size(12.).color(c.muted));
                });
        }
        ui.add_space(4.);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_newer_platform_release_integrity() {
        use sha2::{Digest, Sha256};
        let tmp = tempfile::tempdir().unwrap();
        let wrong = tmp.path().join("101.0.0");
        fs::create_dir(&wrong).unwrap();
        let cpu = std::env::consts::ARCH;
        let wrong_archive = match cpu {
            "aarch64" => "CanvasTTY-Rust-Linux-x86_64.tar.gz",
            _ => "CanvasTTY-Rust-Linux-aarch64.tar.gz",
        };
        fs::write(wrong.join(wrong_archive), b"Wrong platform").unwrap();
        if cfg!(target_os = "linux") {
            assert!(package().contains(cpu));
            assert_eq!(
                package().contains("-light"),
                !cfg!(feature = "linux-webkit")
            );
        }
        assert!(select(tmp.path()).unwrap().is_none());
        let release = tmp.path().join("100.0.0");
        fs::create_dir(&release).unwrap();
        assert_eq!(select(tmp.path()).unwrap(), None);
        let file = release.join(package());
        fs::write(&file, b"sample").unwrap();
        assert!(select(tmp.path()).is_err());
        fs::write(
            release.join("SHA256SUMS"),
            format!("{:x}  {}\n", Sha256::digest(b"sample"), package()),
        )
        .unwrap();
        assert_eq!(select(tmp.path()).unwrap(), Some(file.clone()));
        fs::write(file, b"changed").unwrap();
        assert!(select(tmp.path()).is_err());
    }
    #[test]
    fn report_attaches_only_the_png_chosen_for_preview_even_after_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("утро 你好.png");
        let save = |rgb| {
            image::RgbImage::from_pixel(80, 36, image::Rgb(rgb))
                .save(&path)
                .unwrap()
        };
        save([9, 33, 120]);
        let selected = Attachment::load(&path, &Context::default()).unwrap();
        let original = fs::read(&path).unwrap();
        save([221, 99, 18]);
        let data = build_report("Test selection", Some(&selected)).unwrap();
        use base64::Engine;
        let exported = base64::engine::general_purpose::STANDARD
            .decode(data["image"]["base64"].as_str().unwrap())
            .unwrap();
        assert!(
            original == exported,
            "the attachment changed after the file was replaced"
        );
        assert_eq!(data["image"]["mimeType"], "image/png");
        assert!(!data.to_string().contains("утро"));
    }

    #[test]
    fn exported_description_hides_invitations_and_credentials() {
        let invite = format!("canvasduo://{}", "x".repeat(160));
        let input =
            format!("Check the invitation {invite} AGAIN\napi_key=fixture_confidential_value");
        let report = build_report(&input, None).unwrap();
        let text = report["description"].as_str().unwrap();
        assert!(text.contains("Check the invitation") && text.contains("AGAIN"));
        assert!(!text.contains(&invite));
        assert!(!text.contains("fixture_confidential_value"));
        assert!(build_report(&"😊".repeat(4001), None).is_err());
    }

    #[test]
    fn export_is_local_minimal_and_non_destructive() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("diag.json");
        write_report(&path, "test report", None).unwrap();
        let data: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(data.as_object().unwrap().len(), 5);
        assert_eq!(data["description"], "test report");
        assert!(write_report(&path, "other report", None).is_err());
    }
}

#[test]
fn regression_faq_responds_on_first_click() {
    for part in ["text", "padding", "arrow"] {
        let ctx = Context::default();
        let p = crate::settings::defaults();
        crate::fonts::apply(&ctx, &p);
        let mut time = 0.;
        let mut draw = |events| {
            time += 0.1;
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 690.))),
                    events,
                    time: Some(time),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ctx, |ui| faq(ui, controls::palette(&p), 0));
                },
            );
            crate::ui_tests::labels(&output)
        };
        let key = text(&format!("aboutFaq{}Question", FAQ[0].0), 0).to_owned();
        for _ in 0..4 {
            draw(vec![]);
        }
        let r = draw(vec![])
            .into_iter()
            .find(|(s, _)| s == &key)
            .expect("FAQ label")
            .1;
        let pos = match part {
            "padding" => pos2(726., r.center().y),
            "arrow" => pos2(22., r.center().y),
            _ => r.center(),
        };
        draw(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            draw(vec![Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            }]);
        }
        for _ in 0..3 {
            draw(vec![]);
        }
        assert!(
            draw(vec![]).iter().any(|(v, _)| v.contains(FAQ[0].1[0])),
            "FAQ missed the {part} hit at {pos:?}"
        );
    }
}

#[test]
fn local_update_scans_past_unrelated_entries() {
    use sha2::{Digest, Sha256};
    let root = tempfile::tempdir().unwrap();
    for i in 0..1030 {
        fs::create_dir(root.path().join(format!("100.0.{i}"))).unwrap();
    }
    // Place the only valid package after the old iteration cap, in the actual filesystem order.
    let last = fs::read_dir(root.path())
        .unwrap()
        .last()
        .unwrap()
        .unwrap()
        .path();
    let archive = last.join(package());
    fs::write(&archive, b"version").unwrap();
    fs::write(
        last.join("SHA256SUMS"),
        format!("{:x}  {}\n", Sha256::digest(b"version"), package()),
    )
    .unwrap();
    assert_eq!(select(root.path()).unwrap(), Some(archive));
}
