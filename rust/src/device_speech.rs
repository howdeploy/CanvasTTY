//! Device-local speech processing. The desktop approves the executable explicitly.
#[path = "device_speech/engine.rs"]
mod engine;
#[path = "device_speech/model.rs"]
mod model;
use super::{DENIED, Result, reply};
use crate::{limits::jobs::Pool, pairing};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use eframe::egui::*;
use engine::Engine;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    sync::{Arc, mpsc},
};
use zeroize::Zeroizing;

struct Receipt {
    id: String,
    hash: [u8; 32],
    result: Value,
}
pub(super) struct Job {
    pub session: String,
    pub id: String,
    hash: [u8; 32],
    rename: bool,
    runtime: Engine,
    data: Zeroizing<Vec<u8>>,
    stop: Arc<Pool>,
}
pub(super) enum Start {
    Answer(Value),
    Run(Box<Job>),
}
impl Job {
    pub fn run(&mut self) -> Result<String> {
        self.runtime
            .transcribe(std::mem::take(&mut self.data), &self.stop)
    }
}
fn pcm(body: &mut Value) -> Result<Zeroizing<Vec<u8>>> {
    let Value::String(data) = body["audio"].take() else {
        return Err("invalid-audio");
    };
    let data = Zeroizing::new(data);
    if data.len() > 1280000 {
        return Err("invalid-audio");
    }
    let bytes = Zeroizing::new(
        STANDARD
            .decode(data.as_bytes())
            .map_err(|_| "invalid-audio")?,
    );
    if !(6400..=960000).contains(&bytes.len()) || !bytes.len().is_multiple_of(2) {
        return Err("invalid-audio");
    }
    Ok(bytes)
}
#[derive(Default)]
pub(crate) struct Speech {
    executable: String,
    model: String,
    download: Option<model::Download>,
    engine: Option<Engine>,
    inspect: Option<(Arc<Pool>, mpsc::Receiver<Result<Engine>>)>,
    error: bool,
    active: Option<(String, Arc<Pool>)>,
    cancelled: VecDeque<String>,
    receipts: VecDeque<Receipt>,
}
impl Drop for Speech {
    fn drop(&mut self) {
        self.stop();
    }
}
impl Speech {
    #[cfg(test)]
    pub(super) fn fixture(&mut self, exe: &str) {
        self.engine = Some(Engine::inspect(exe, "synthetic", &Pool::default()).unwrap());
    }
    #[cfg(test)]
    pub(super) fn busy(&self) -> bool {
        self.active.is_some()
    }
    pub(super) fn stop_job(&mut self, job: &Job) {
        if self
            .active
            .as_ref()
            .is_some_and(|(_, pool)| Arc::ptr_eq(pool, &job.stop))
        {
            self.stop();
        }
    }
    pub fn label(&self) -> &str {
        self.engine.as_ref().map_or("", |e| e.label.as_str())
    }
    pub fn available(&self) -> bool {
        self.engine.is_some()
    }
    pub fn stop(&mut self) {
        self.download = None;
        if let Some((_, pool)) = self.active.take() {
            pool.stop();
        }
        if let Some((pool, _)) = self.inspect.take() {
            pool.stop();
        }
        self.receipts.clear();
        self.cancelled.clear();
    }
    pub fn cancel(&mut self, id: &str) {
        if !pairing::valid(id, 16) {
            return;
        }
        if let Some((active, pool)) = &self.active
            && active == id
        {
            pool.stop();
        }
        if !self.cancelled.iter().any(|old| old == id) {
            if self.cancelled.len() >= 256 {
                self.cancelled.pop_front();
            }
            self.cancelled.push_back(id.into());
        }
    }
    pub fn cancelled(&self, id: &str) -> bool {
        self.cancelled.iter().any(|old| old == id)
    }
    pub fn show(&mut self, ui: &mut Ui, l: usize) {
        if let Some((_, result)) = &self.inspect {
            match result.try_recv() {
                Ok(Ok(engine)) => {
                    self.engine = Some(engine);
                    self.inspect = None;
                    self.error = false;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                _ => {
                    self.error = true;
                    self.inspect = None;
                }
            }
        }
        ui.collapsing(["Локальное распознавание речи","Local speech recognition"][l],|ui|{
            if let Some(engine)=&self.engine {
                ui.label(&engine.label);
                if ui.button(["Отключить","Disable"][l]).clicked(){self.stop();self.engine=None;}
                return;
            }
            ui.weak(["Укажите локальный canvastty-speech и модель GGUF или установленный Handy и идентификатор его модели. При проверке будет запущена выбранная программа.","Choose a local canvastty-speech executable and GGUF file or an installed Handy executable and its model ID. Checking starts the chosen program."][l]);
            ui.add(TextEdit::singleline(&mut self.executable).hint_text(["Путь к программе","Executable path"][l]).char_limit(4096).desired_width(f32::INFINITY));
            if ui.button(["Выбрать программу","Choose executable"][l]).clicked()
                && let Some(file)=crate::workshop::pick_files(None).and_then(|mut v|v.pop()){
                self.executable=file.to_string_lossy().into_owned();
            }
            ui.add(TextEdit::singleline(&mut self.model).hint_text(["Путь к модели или ID","Model path or ID"][l]).char_limit(4096).desired_width(f32::INFINITY));
            if ui.button(["Выбрать файл GGUF","Select GGUF file"][l]).clicked()&&let Some(file)=crate::workshop::pick_file("GGUF",&["gguf"]){
                self.model=file.to_string_lossy().into_owned();
            }
            model::widget(ui,l,&mut self.download,&self.executable,&mut self.model,&mut self.error);
            if self.inspect.is_some() {
                ui.spinner();
                if ui.button(["Отмена","Cancel"][l]).clicked(){self.stop();}
            } else if ui.add_enabled(self.download.is_none() && !self.executable.trim().is_empty() && !self.model.trim().is_empty(),Button::new(["Проверить и включить","Check and enable"][l])).clicked() {
                self.error=false;
                let ctx=ui.ctx().clone();
                let (tx,rx)=mpsc::sync_channel(1);
                let pool=Arc::new(Pool::default());
                self.inspect=Some((pool.clone(),rx));
                let (path,model)=(self.executable.trim().to_owned(),self.model.trim().to_owned());
                std::thread::spawn(move||{
                    let _=tx.send(Engine::inspect(&path,&model,&pool));
                    ctx.request_repaint();
                });
            }
            if self.error {ui.colored_label(Color32::LIGHT_RED,["Проверьте программу и установленную модель.","Check the executable and installed model."][l]);}
        });
    }
    pub(super) fn begin(&mut self, b: &mut Value) -> Result<Start> {
        let id = b["requestId"]
            .as_str()
            .filter(|v| pairing::valid(v, 16))
            .ok_or(DENIED)?
            .to_owned();
        let session = b["sessionId"].as_str().ok_or(DENIED)?.to_owned();
        let rename = match b.get("purpose") {
            None => false,
            Some(v) if v == "input" => false,
            Some(v) if v == "rename" => true,
            _ => return Err("invalid-purpose"),
        };
        let data = pcm(b)?;
        let hash = Sha256::new()
            .chain_update(json!([session, rename]).to_string())
            .chain_update(&*data)
            .finalize()
            .into();
        if let Some(old) = self.receipts.iter().find(|old| old.id == id) {
            if old.hash != hash {
                return Err("request-conflict");
            }
            return Ok(Start::Answer(old.result.clone()));
        }
        if self.cancelled(&id) {
            return Ok(Start::Answer(reply(
                200,
                json!({"accepted":false,"cancelled":true}),
            )));
        }
        if self.active.is_some() {
            return Err("busy");
        }
        let runtime = self.engine.clone().ok_or("speech-unavailable")?;
        let stop = Arc::new(Pool::default());
        self.active = Some((id.clone(), stop.clone()));
        Ok(Start::Run(Box::new(Job {
            session,
            id,
            hash,
            rename,
            runtime,
            data,
            stop,
        })))
    }
    pub(super) fn finish(
        &mut self,
        job: Job,
        result: Result<String>,
        events: &mut VecDeque<Value>,
        menu: bool,
    ) -> Result<Value> {
        if self
            .active
            .as_ref()
            .is_none_or(|(_, s)| !Arc::ptr_eq(s, &job.stop))
        {
            return Err(DENIED);
        }
        self.active = None;
        let result = if job.stop.stopped() || self.cancelled(&job.id) {
            reply(200, json!({"accepted":false,"cancelled":true}))
        } else {
            let text = result?;
            if text.is_empty() {
                reply(200, json!({"accepted":false}))
            } else if job.rename
                && (text.chars().any(char::is_control) || text.encode_utf16().count() > 80)
            {
                return Err("invalid-title");
            } else if !job.rename && menu {
                return Err("menu-open");
            } else {
                if !job.rename {
                    if events.len() >= 8 {
                        return Err("busy");
                    }
                    events.push_back(
                        json!({"type":"voice","id":job.session,"text":text,"requestId":job.id}),
                    );
                }
                reply(200, json!({"accepted":true,"transcript":text}))
            }
        };
        if self.receipts.len() >= 128 {
            self.receipts.pop_front();
        }
        self.receipts.push_back(Receipt {
            id: job.id,
            hash: job.hash,
            result: result.clone(),
        });
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_bounded_whole_pcm_samples() {
        for len in [0, 6398, 6400, 6401, 959998, 960000, 960002] {
            let mut value = json!({"audio":STANDARD.encode(vec![1;len])});
            assert_eq!(
                pcm(&mut value).is_ok(),
                (6400..=960000).contains(&len) && len % 2 == 0
            );
            assert!(value["audio"].is_null());
        }
        assert!(pcm(&mut json!({"audio":"@@invalid"})).is_err());
    }
}
