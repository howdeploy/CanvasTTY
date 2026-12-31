//! Fixed by v2.2.2 SpeechSetup. Download only following the local user's button press.
use crate::transfer::{Progress, verify};
use eframe::egui::{self, Ui};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering, mpsc},
    time::Duration,
};

const BYTES: u64 = 751_094_240;
const HASH: &str = "b94545b313b3223fda7b2857a52681da813935c2127643d1e9ff0c23d988089c";
const URL: &str = "https://huggingface.co/handy-computer/nemotron-3.5-asr-streaming-0.6b-gguf/resolve/0221a878b3f4c3efd14e976702058fe998d41573/nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf";

fn download(p: &Progress) -> io::Result<PathBuf> {
    let dir = crate::profile::data()
        .ok_or(io::ErrorKind::NotFound)?
        .join("companion-models");
    fs::create_dir_all(&dir)?;
    if !fs::symlink_metadata(&dir)?.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = dir.join("nemotron-3.5-q8.gguf");
    if path.try_exists()? {
        let file = crate::material_text::regular(&path).map_err(io::Error::other)?;
        verify(file, io::sink(), BYTES, HASH, p)?;
        return Ok(path);
    }
    let client = crate::transfer::client(Duration::from_secs(1800), Duration::from_secs(40));
    let mut result = client
        .get(URL)
        .header("Accept-Encoding", "identity")
        .call()
        .map_err(io::Error::other)?;
    if !result.status().is_success() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    verify(result.body_mut().as_reader(), &mut temp, BYTES, HASH, p)?;
    temp.as_file().sync_all()?;
    if p.stop.load(Ordering::Acquire) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    temp.persist_noclobber(&path)?;
    Ok(path)
}
pub(super) struct Download {
    progress: Arc<Progress>,
    result: mpsc::Receiver<io::Result<PathBuf>>,
}
impl Drop for Download {
    fn drop(&mut self) {
        self.progress.stop.store(true, Ordering::Release);
    }
}
pub(super) fn widget(
    ui: &mut Ui,
    l: usize,
    job: &mut Option<Download>,
    exe: &str,
    model: &mut String,
    error: &mut bool,
) {
    if let Some(task) = job {
        match task.result.try_recv() {
            Ok(Ok(path)) => {
                *model = path.to_string_lossy().into_owned();
                *job = None;
                *error = false;
            }
            Err(mpsc::TryRecvError::Empty) => {
                let n = task.progress.received.load(Ordering::Acquire);
                ui.add(egui::ProgressBar::new(n as f32 / BYTES as f32).show_percentage());
                ui.ctx().request_repaint_after(Duration::from_millis(200));
                if ui
                    .button(["Отменить загрузку", "Cancel download"][l])
                    .clicked()
                {
                    *job = None;
                }
            }
            _ => {
                *job = None;
                *error = true;
            }
        }
    } else if Path::new(exe.trim())
        .file_stem()
        .is_some_and(|n| n == "canvastty-speech")
        && ui
            .button(
                [
                    "Загрузить Nemotron 3.5 с Hugging Face · 751 МБ",
                    "Download Nemotron 3.5 from Hugging Face · 751 MB",
                ][l],
            )
            .clicked()
    {
        let (tx, result) = mpsc::channel();
        let p = Arc::new(Progress::default());
        *job = Some(Download {
            progress: p.clone(),
            result,
        });
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let _ = tx.send(download(&p));
            ctx.request_repaint();
        });
    }
}
