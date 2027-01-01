use crate::{
    limits::jobs::Pool,
    material_text::{identity, regular},
};
use serde_json::Value;
use std::{
    ffi::OsStr,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant, SystemTime},
};
use zeroize::Zeroizing;

const FAILED: &str = "speech-unavailable";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, PartialEq)]
pub(super) struct Program {
    path: PathBuf,
    generation: ([u64; 2], SystemTime, u64),
}
impl Program {
    fn inspect(path: &Path) -> Result<Self> {
        if !path.is_absolute() {
            return Err(FAILED);
        }
        let file = regular(path).map_err(|_| FAILED)?;
        let stat = file.metadata().map_err(|_| FAILED)?;
        Ok(Self {
            path: path.into(),
            generation: (
                identity(&file).map_err(|_| FAILED)?.0,
                stat.modified().map_err(|_| FAILED)?,
                stat.len(),
            ),
        })
    }
    fn unchanged(&self) -> bool {
        Self::inspect(&self.path).is_ok_and(|f| f == *self)
    }
}

#[derive(Clone)]
pub(super) struct Engine {
    program: Program,
    weights: Option<Program>,
    pub model: String,
    pub label: String,
}

fn run(
    program: &Program,
    args: &[&OsStr],
    audio: Zeroizing<Vec<u8>>,
    pool: &Pool,
    inspect: bool,
) -> Result<Value> {
    if !program.unchanged() || pool.stopped() {
        return Err(FAILED);
    }
    let mut command = Command::new(&program.path);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env_clear()
        .env("HF_HUB_OFFLINE", "1")
        .env("HF_HUB_DISABLE_TELEMETRY", "1");
    for key in [
        "PATH",
        "HOME",
        "USER",
        "SYSTEMROOT",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "LANG",
        "TMPDIR",
        "TEMP",
        "TMP",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
    ] {
        if let Some(v) = std::env::var_os(key) {
            command.env(key, v);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    let mut process = pool.start(&mut command).map_err(|_| FAILED)?;
    let (mut input, output) = process.pipes();
    let (send, receive) = mpsc::sync_channel(1);
    let max = if inspect { 262144 } else { 16000 };
    std::thread::spawn(move || {
        let mut buf = Zeroizing::new(Vec::new());
        if input.write_all(&audio).is_err() {
            return;
        }
        drop(input);
        drop(audio);
        if output.take(max + 1).read_to_end(&mut buf).is_ok() && buf.len() <= max as usize {
            let _ = send.send(buf);
        }
    });
    let until = Instant::now() + Duration::from_secs(if inspect { 5 } else { 60 });
    while !pool.stopped() && Instant::now() < until {
        match receive.recv_timeout(Duration::from_millis(25)) {
            Ok(bytes) => {
                while !pool.stopped() && Instant::now() < until {
                    if let Some(s) = process.finished().map_err(|_| FAILED)? {
                        if !s.success() {
                            return Err(FAILED);
                        }
                        return serde_json::from_slice(&bytes).map_err(|_| FAILED);
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                break;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(FAILED),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    Err("speech-cancelled")
}

impl Engine {
    pub fn inspect(executable: &str, model: &str, pool: &Pool) -> Result<Self> {
        if model.is_empty() || model.len() > 4096 || model.chars().any(char::is_control) {
            return Err(FAILED);
        }
        let program = Program::inspect(Path::new(executable))?;
        let bundled = program.path.file_stem() == Some(OsStr::new("canvastty-speech"));
        let (weights, label) = if bundled {
            let weights = Program::inspect(Path::new(model))?;
            let info = run(
                &program,
                &["--version".as_ref()],
                Default::default(),
                pool,
                true,
            )?;
            if info["engine"] != "transcribe.cpp" {
                return Err(FAILED);
            }
            (Some(weights), "Nemotron 3.5 · CanvasTTY".to_owned())
        } else {
            if model.starts_with('-') || model.len() > 200 {
                return Err(FAILED);
            }
            let info = run(
                &program,
                &["--list-models".as_ref(), "--json".as_ref()],
                Default::default(),
                pool,
                true,
            )?;
            let entry = info
                .as_array()
                .ok_or(FAILED)?
                .iter()
                .find(|v| v["id"] == model && v["is_downloaded"] == true)
                .ok_or(FAILED)?;
            (
                None,
                entry["name"]
                    .as_str()
                    .unwrap_or("Handy")
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(100)
                    .collect(),
            )
        };
        Ok(Self {
            program,
            weights,
            label,
            model: model.into(),
        })
    }
    pub fn transcribe(&self, audio: Zeroizing<Vec<u8>>, pool: &Pool) -> Result<String> {
        let result = if let Some(weights) = &self.weights {
            if !weights.unchanged() {
                return Err(FAILED);
            }
            let result = run(
                &self.program,
                &[weights.path.as_os_str()],
                audio,
                pool,
                false,
            )?;
            if result["model"] != self.model {
                return Err(FAILED);
            }
            result
        } else {
            if silent(&audio) {
                return Ok(String::new());
            }
            let mut file = tempfile::Builder::new()
                .suffix(".wav")
                .tempfile()
                .map_err(|_| FAILED)?;
            file.write_all(&wav_header(audio.len() as u32))
                .and_then(|_| file.write_all(&audio))
                .map_err(|_| FAILED)?;
            drop(audio);
            let path = file.into_temp_path();
            run(
                &self.program,
                &[
                    "--transcribe-file".as_ref(),
                    path.as_os_str(),
                    "--model".as_ref(),
                    self.model.as_ref(),
                    "--json".as_ref(),
                ],
                Default::default(),
                pool,
                false,
            )?
        };
        transcript(&result)
    }
}
fn transcript(result: &Value) -> Result<String> {
    let text = result["text"].as_str().ok_or(FAILED)?.replace("\r\n", "\n");
    if text.encode_utf16().count() > 4000
        || text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\n'))
    {
        return Err("invalid-transcript");
    }
    Ok(text.trim().to_owned())
}
fn silent(audio: &[u8]) -> bool {
    let energy: f64 = audio
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f64::from(i16::from_le_bytes([b[0], b[1]])).powi(2))
        .sum();
    energy < (audio.len() / 2) as f64 * (0.002_f64 * 32768.).powi(2)
}
fn wav_header(n: u32) -> [u8; 44] {
    let mut v =
        *b"RIFF....WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data....";
    v[4..8].copy_from_slice(&(n + 36).to_le_bytes());
    v[40..].copy_from_slice(&n.to_le_bytes());
    v
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn support_windows_line_endings_without_allowing_raw_carriage_returns() {
        assert_eq!(
            transcript(&json!({"text":"first\r\nsecond"})).unwrap(),
            "first\nsecond"
        );
        assert!(transcript(&json!({"text":"first\rsecond"})).is_err());
    }
    #[test]
    fn mono_pcm_boundaries_and_transcript_validation() {
        let b = wav_header(6400);
        assert_eq!(u32::from_le_bytes(b[24..28].try_into().unwrap()), 16000);
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 6436);
        assert_eq!(u32::from_le_bytes(b[40..].try_into().unwrap()), 6400);
        assert!(silent(&[0; 6400]));
        assert!(!silent(&[22; 6400]));
        assert_eq!(
            transcript(&json!({"text":"  Проверка  "})).unwrap(),
            "Проверка"
        );
        assert!(transcript(&json!({"text":"a\u{1b}[A"})).is_err());
        assert!(transcript(&json!({"text":"x".repeat(4001)})).is_err());
        assert!(Engine::inspect("relative/program", "default", &Pool::default()).is_err());
    }
}
