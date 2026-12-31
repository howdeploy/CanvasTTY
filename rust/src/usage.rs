use chrono::{Days, Local};
use serde_json::Value;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};
// Read only the tail of recent local CLI logs. Never send log contents to a service.
pub fn weekly(home: &std::path::Path) -> Option<(u8, i64)> {
    let base = home.join("sessions");
    let now = Local::now();
    for day in 0..7 {
        let dir = base.join(
            now.date_naive()
                .checked_sub_days(Days::new(day))?
                .format("%Y/%m/%d")
                .to_string(),
        );
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<_> = entries
            .flatten()
            .filter(|e| {
                e.file_name().to_string_lossy().ends_with(".jsonl")
                    && e.file_type().is_ok_and(|t| t.is_file())
            })
            .collect();
        files.sort_by_cached_key(|f| {
            std::cmp::Reverse(f.metadata().and_then(|m| m.modified()).ok())
        });
        for file in files.into_iter().take(3) {
            let Ok(mut f) = File::open(file.path()) else {
                continue;
            };
            let Ok(meta) = f.metadata() else { continue };
            let start = meta.len().saturating_sub(2_097_152);
            let mut data = Vec::new();
            if f.seek(SeekFrom::Start(start)).is_err()
                || f.take(2097152).read_to_end(&mut data).is_err()
            {
                continue;
            }
            for line in data.rsplit(|&b| b == b'\n') {
                if line.len() > 65536 || !line.windows(13).any(|w| w == b"\"rate_limits\"") {
                    continue;
                }
                if let Ok(v) = serde_json::from_slice::<Value>(line)
                    && v["payload"]["type"] == "token_count"
                {
                    let rate = &v["payload"]["rate_limits"];
                    for slot in ["secondary", "primary"] {
                        let window = &rate[slot];
                        if window["window_minutes"] == 10080
                            && let Some(used) = window["used_percent"].as_f64()
                            && let Some(end) = window["resets_at"].as_i64()
                            && end > now.timestamp()
                        {
                            return Some((used.round().clamp(0., 100.) as u8, end));
                        }
                    }
                }
            }
        }
    }
    None
}

use base64::Engine;
use eframe::egui::*;
use serde::{Deserialize, Serialize};
use std::io;

#[derive(Deserialize, Serialize, Default)]
struct Snapshot {
    format: String,
    version: u8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    encoding: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    data: String,
    history: Option<History>,
    #[serde(default)]
    collector: journal::State,
}

mod hermes;
mod journal;
pub(crate) use journal::Journal;
mod interval;
mod panel;
mod readers;
mod report;
pub use panel::Panel;
#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct History {
    version: u8,
    coverage: Vec<String>,
    provider_status: Vec<String>,
    error: Option<String>,
    events: Vec<Usage>,
    samples: Vec<Sample>,
    health: Vec<Health>,
    #[serde(rename = "collectedAt")]
    at: i64,
    started_at: i64,
    #[serde(skip)]
    partial: bool,
    files: usize,
}
#[derive(Deserialize, Serialize, Default)]
#[serde(default)]
struct Usage {
    id: String,
    provider: String,
    app: String,
    session: String,
    profile: String,
    timing: String,
    from: i64,
    to: i64,
    input: u64,
    output: u64,
    cached: u64,
}
#[derive(Deserialize, Serialize, Clone)]
pub(crate) struct Sample {
    provider: String,
    scope: Option<String>,
    #[serde(rename = "windowId")]
    window: String,
    at: i64,
    reset: Option<i64>,
    percent: f64,
    #[serde(skip)]
    conflict: bool,
}
impl Sample {
    pub(crate) fn new(
        provider: &str,
        window: &str,
        scope: Option<String>,
        at: i64,
        reset: Option<i64>,
        percent: f64,
    ) -> Self {
        Self {
            provider: provider.into(),
            window: window.into(),
            scope,
            at,
            reset,
            percent,
            conflict: false,
        }
    }
}
#[derive(Deserialize, Serialize)]
struct Health {
    at: i64,
    complete: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    lost: bool,
}
impl History {
    fn load(
        home: &std::path::Path,
        dir: &std::path::Path,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Self {
        let mut h = match journal::snapshot(dir) {
            Ok(Some(v)) => v.history.unwrap_or_default(),
            Ok(None) => Self::default(),
            Err(_) => Self {
                partial: true,
                ..Default::default()
            },
        };
        if h.at == 0 && !*crate::profile::TESTING && !cfg!(test) {
            readers::collect(&mut h, home, Local::now().timestamp_millis(), stop);
        }
        h.partial |= h.health.last().is_some_and(|r| !r.complete) || h.error.is_some();
        h.events.sort_unstable_by_key(|e| e.to);
        h.health.sort_unstable_by_key(|s| s.at);
        h.samples
            .sort_by(|a, b| (&a.provider, &a.window, a.at).cmp(&(&b.provider, &b.window, b.at)));
        for i in 1..h.samples.len() {
            let (left, right) = h.samples.split_at_mut(i);
            let a = &mut left[i - 1];
            let b = &mut right[0];
            if a.at == b.at
                && a.provider == b.provider
                && a.window == b.window
                && (a.scope != b.scope || a.reset != b.reset || a.percent != b.percent)
            {
                a.conflict = true;
                b.conflict = true;
            }
        }
        h.samples
            .dedup_by(|a, b| a.at == b.at && a.provider == b.provider && a.window == b.window);
        h
    }
    fn decode_snapshot(source: impl Read) -> io::Result<Snapshot> {
        let mut data = vec![];
        source.take(journal::MAX_SIZE + 1).read_to_end(&mut data)?;
        if data.len() as u64 > journal::MAX_SIZE {
            return Err(io::Error::other("Usage history too large"));
        }
        let mut v: Snapshot = serde_json::from_slice(&data)?;
        if v.format != "canvastty-usage-history" {
            return Err(io::Error::other("Неизвестный формат"));
        }
        if v.version == 3 && v.encoding == "gzip-base64" {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(v.data)
                .map_err(io::Error::other)?;
            data.clear();
            flate2::read::GzDecoder::new(&bytes[..])
                .take(journal::MAX_SIZE + 1)
                .read_to_end(&mut data)?;
            if data.len() as u64 > journal::MAX_SIZE {
                return Err(io::Error::other("Usage history too large"));
            }
            v = serde_json::from_slice(&data)?;
        }
        if v.format != "canvastty-usage-history" || v.version != 2 {
            return Err(io::Error::other("Версия не поддерживается"));
        }
        if v.history.is_none() {
            return Err(io::Error::other("Нет истории"));
        }
        Ok(v)
    }
    #[cfg(test)]
    fn decode(source: impl Read) -> io::Result<Self> {
        Ok(Self::decode_snapshot(source)?.history.unwrap())
    }
    #[cfg(test)]
    fn totals(&self, start: i64) -> std::collections::BTreeMap<&str, [u64; 3]> {
        let mut totals = std::collections::BTreeMap::<&str, [u64; 3]>::new();
        for row in self.events.iter().filter(|e| e.to >= start) {
            let v = totals.entry(&row.provider).or_default();
            for (sum, x) in v.iter_mut().zip([row.input, row.output, row.cached]) {
                *sum = sum.saturating_add(x)
            }
        }
        totals
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshots() {
        use std::io::Write;
        let raw=br#"{"format":"canvastty-usage-history","version":2,"history":{"collectedAt":500,"events":[{"provider":"codex","to":200,"input":5,"output":6,"cached":4}]}}"#;
        let mut gzip = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
        gzip.write_all(raw).unwrap();
        let b = base64::engine::general_purpose::STANDARD.encode(gzip.finish().unwrap());
        let mac=serde_json::json!({"format":"canvastty-usage-history","version":3,"encoding":"gzip-base64","data":b}).to_string();
        for input in [&raw[..], mac.as_bytes()] {
            let h = History::decode(input).unwrap();
            assert_eq!(h.totals(100)["codex"], [5, 6, 4]);
            assert!(h.totals(210).is_empty())
        }
        assert!(History::decode(&b"{}"[..]).is_err())
    }
}
