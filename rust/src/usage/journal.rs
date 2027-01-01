//! Save observations and their cursors together, independently of the open report window.
use super::*;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Write,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

const FILE: &str = "usage-history.json";
const FORMAT: &str = "canvastty-usage-history";
pub(super) const KEEP: i64 = 30 * 86_400_000;
pub(super) const MAX_SIZE: u64 = 192 * 1024 * 1024;
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct State {
    version: u8,
    hermes: BTreeMap<String, hermes::Baseline>,
    #[serde(rename = "rustFiles")]
    files: HashMap<String, readers::Cursor>,
}

#[derive(Default)]
pub(crate) struct Journal {
    next: Option<Instant>,
    worker: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
}
impl Drop for Journal {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
impl Journal {
    pub(crate) fn poll(
        &mut self,
        ctx: &Context,
        now: Instant,
        samples: impl FnOnce() -> Vec<Sample>,
    ) {
        let next = self.next.get_or_insert(now + Duration::from_secs(5));
        if *next > now {
            ctx.request_repaint_after(*next - now);
            return;
        }
        if self.worker.as_ref().is_some_and(|w| !w.is_finished()) {
            ctx.request_repaint_after(Duration::from_secs(1));
            return;
        }
        *next = now + Duration::from_secs(60);
        ctx.request_repaint_after(Duration::from_secs(60));
        let stop = self.stop.clone();
        let samples = samples();
        self.worker = Some(std::thread::spawn(move || {
            if let (Some(base), Some(dest)) = (directories::BaseDirs::new(), crate::profile::data())
                && let Err(e) = record(
                    base.home_dir(),
                    &dest,
                    crate::settings::original_dir().as_deref(),
                    samples,
                    Local::now().timestamp_millis(),
                    &stop,
                )
            {
                eprintln!("Usage history: {e}");
            }
        }));
    }
}

pub(super) fn snapshot(dir: &Path) -> io::Result<Option<Snapshot>> {
    let path = dir.join(FILE);
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
        Ok(_) => {}
    }
    let file = crate::material_text::regular(&path).map_err(io::Error::other)?;
    History::decode_snapshot(file).map(Some)
}

fn record(
    home: &Path,
    dest: &Path,
    original: Option<&Path>,
    samples: Vec<Sample>,
    now: i64,
    stop: &AtomicBool,
) -> io::Result<()> {
    let mut data = match snapshot(dest)? {
        Some(v) => v,
        None => {
            let old = original.and_then(|dir| snapshot(dir).ok().flatten());
            old.unwrap_or_else(|| Snapshot {
                format: FORMAT.into(),
                version: 2,
                ..Default::default()
            })
        }
    };
    if !matches!(data.collector.version, 0 | 2) {
        return Err(io::Error::other("Unsupported usage collector format"));
    }
    data.collector.version = 2;
    let history = data.history.get_or_insert_with(History::default);
    if history.started_at <= 0 {
        history.started_at = now;
    }
    history.version = 1;
    history.at = now;
    history.files = 0;
    history.error = None;
    history.provider_status.clear();
    history.coverage.clear();
    let cutoff = now.saturating_sub(KEEP);
    history.samples.retain(|s| {
        s.at >= cutoff
            && s.at <= now + 60_000
            && s.percent.is_finite()
            && (0.0..=100.).contains(&s.percent)
    });
    let mut last = HashMap::<(String, String), i64>::new();
    for s in &history.samples {
        let at = last
            .entry((s.provider.clone(), s.window.clone()))
            .or_default();
        *at = (*at).max(s.at);
    }
    let mut samples = samples;
    samples.sort_by_key(|s| s.at);
    for sample in samples {
        let at = last
            .entry((sample.provider.clone(), sample.window.clone()))
            .or_default();
        if sample.at > *at
            && (cutoff..=now + 60_000).contains(&sample.at)
            && (0.0..=100.).contains(&sample.percent)
        {
            *at = sample.at;
            history.samples.push(sample);
        }
    }
    history
        .events
        .retain(|e| e.to >= cutoff && e.to <= now && e.from <= e.to && e.cached <= e.input);
    let mut lost = hermes::collect(history, home, &mut data.collector.hermes, now, stop);
    lost |= readers::collect_delta(history, home, &mut data.collector.files, now, stop);
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    history.events.sort_unstable_by_key(|row| row.to);
    if history.events.len() > 500_000 {
        history.events.drain(..history.events.len() - 500_000);
        lost = true;
    }
    history.health.retain(|v| v.at >= cutoff && v.at <= now);
    history.health.push(Health {
        at: now,
        complete: !lost && !history.partial,
        lost,
    });
    if history.health.len() > 50_000 {
        history.health.drain(..history.health.len() - 50_000);
    }
    save(dest, &data, cfg!(target_os = "macos"), stop)
}

fn save(dir: &Path, data: &Snapshot, mac: bool, stop: &AtomicBool) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(data)?;
    if bytes.len() as u64 > MAX_SIZE {
        return Err(io::Error::other("Usage history too large"));
    }
    if mac && bytes.len() >= 1024 * 1024 {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&bytes)?;
        bytes = serde_json::to_vec(
            &serde_json::json!({"format":FORMAT,"version":3,"encoding":"gzip-base64",
            "data":base64::engine::general_purpose::STANDARD.encode(encoder.finish()?)}),
        )?;
    }
    if bytes.len() as u64 > MAX_SIZE {
        return Err(io::Error::other("Usage history too large"));
    }
    fs::create_dir_all(dir)?;
    let path = dir.join(FILE);
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    if path.is_symlink() {
        return Err(io::Error::other("Invalid usage history path"));
    }
    tmp.persist(path)?;
    #[cfg(unix)]
    if let Ok(folder) = File::open(dir) {
        let _ = folder.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const NOW: i64 = 1_800_000_000_000;

    #[test]
    fn out_of_order_batch_keeps_both_observations() {
        let home = tempfile::tempdir().unwrap();
        let dest = home.path().join("native");
        let sample = |at| {
            Sample::new(
                "codex",
                "primary",
                Some("A".into()),
                at,
                Some(NOW + 600000),
                5.,
            )
        };
        let stop = AtomicBool::new(false);
        record(
            home.path(),
            &dest,
            None,
            vec![sample(NOW), sample(NOW - 5000), sample(NOW)],
            NOW,
            &stop,
        )
        .unwrap();
        let h = History::load(home.path(), &dest, &stop);
        assert_eq!(
            h.samples.iter().map(|s| s.at).collect::<Vec<_>>(),
            [NOW - 5000, NOW]
        );
    }
    #[test]
    fn journal_preserves_source_and_commits_events_cursors_and_bounded_health_together() {
        let home = tempfile::tempdir().unwrap();
        let original = home.path().join("original");
        let dest = home.path().join("native");
        fs::create_dir(&original).unwrap();
        let raw=json!({"format":FORMAT,"version":2,"history":{"version":1,"startedAt":NOW-KEEP-1,"collectedAt":NOW-KEEP-1,
            "events":[{"id":"old","provider":"codex","to":NOW-KEEP-1,"input":100}],
            "samples":[{"provider":"claude","scope":null,"windowId":"7d","at":NOW-10,"percent":2.0,"reset":null}]}}).to_string();
        fs::write(original.join(FILE), &raw).unwrap();
        let stop = AtomicBool::new(false);
        let sample = Sample::new(
            "codex",
            "codex:primary",
            Some("A".into()),
            NOW,
            Some(NOW + 600_000),
            5.,
        );
        for at in [NOW, NOW + 60_000] {
            record(
                home.path(),
                &dest,
                Some(&original),
                vec![sample.clone()],
                at,
                &stop,
            )
            .unwrap();
        }
        assert_eq!(fs::read_to_string(original.join(FILE)).unwrap(), raw);
        let history = History::load(home.path(), &dest, &stop);
        assert_eq!(history.samples.len(), 2);
        assert_eq!(history.health.len(), 2);
        assert!(history.health.iter().all(|v| v.complete && !v.lost));
        assert!(history.events.is_empty());
        let stored = fs::read(dest.join(FILE)).unwrap();
        stop.store(true, Ordering::Release);
        record(home.path(), &dest, None, vec![], NOW + 120_000, &stop).unwrap();
        assert_eq!(fs::read(dest.join(FILE)).unwrap(), stored);
        fs::write(dest.join(FILE), "invalid").unwrap();
        assert!(record(home.path(), &dest, None, vec![], NOW + 180_000, &stop).is_err());
        assert_eq!(fs::read_to_string(dest.join(FILE)).unwrap(), "invalid");
    }

    #[test]
    fn mac_envelope_roundtrips_compressed_data_and_ignores_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let current = Snapshot {
            format: FORMAT.into(),
            version: 2,
            history: Some(History {
                version: 1,
                coverage: vec!["a".repeat(1024 * 1024)],
                ..Default::default()
            }),
            ..Default::default()
        };
        let stop = AtomicBool::new(false);
        save(root.path(), &current, true, &stop).unwrap();
        let bytes = fs::read(root.path().join(FILE)).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap()["version"],
            3
        );
        let parsed = snapshot(root.path()).unwrap().unwrap();
        assert_eq!(parsed.history.unwrap().coverage[0].len(), 1024 * 1024);
        #[cfg(unix)]
        {
            let other = root.path().join("other");
            fs::create_dir(&other).unwrap();
            std::os::unix::fs::symlink(root.path().join(FILE), other.join(FILE)).unwrap();
            assert!(snapshot(&other).is_err());
            assert!(save(&other, &current, false, &stop).is_err());
            assert_eq!(fs::read(root.path().join(FILE)).unwrap(), bytes);
        }
    }

    #[test]
    fn jsonl_cursor_survives_restart_partial_records_and_archive_moves() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        let dest = home.join("native");
        let dir = home.join(".codex/sessions");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.jsonl");
        let now = Local::now().timestamp_millis();
        let event = |n| {
            json!({"type":"event_msg","timestamp":chrono::DateTime::from_timestamp_millis(now-1000+n).unwrap().to_rfc3339(),
            "payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":n,"output_tokens":n/2},
            "last_token_usage":{"input_tokens":1,"output_tokens":1}}}}).to_string()
        };
        let header = json!({"type":"session_meta","payload":{"id":"example","originator":"codex_cli_rs","cwd":"not-saved"}});
        fs::write(
            &path,
            format!(
                "{header}\n{}\n{}",
                "{\"type\":\"user\",\"content\":\"private-question\"}",
                &event(10)[..20]
            ),
        )
        .unwrap();
        let stop = AtomicBool::new(false);
        let poll = |n| record(home, &dest, None, vec![], now + n, &stop).unwrap();
        poll(0);
        let first = snapshot(&dest).unwrap().unwrap().history.unwrap();
        assert!(!first.health[0].complete);
        assert!(first.events.is_empty());
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(format!("{}\n{}", &event(10)[20..], event(20)).as_bytes())
            .unwrap();
        poll(1);
        let next = snapshot(&dest).unwrap().unwrap().history.unwrap();
        assert_eq!(next.events.len(), 2);
        assert_eq!(next.events[1].input, 10);
        assert!(next.health[1].complete);
        let archive = home.join(".codex/archived_sessions");
        fs::create_dir_all(&archive).unwrap();
        let moved = archive.join("test.jsonl");
        fs::rename(&path, &moved).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(&moved)
            .unwrap()
            .write_all(format!("\n{}\n", event(35)).as_bytes())
            .unwrap();
        poll(2);
        let after = snapshot(&dest).unwrap().unwrap();
        assert_eq!(after.collector.files.len(), 1);
        let history = after.history.unwrap();
        assert_eq!(history.events.len(), 3);
        assert_eq!(history.events[2].input, 15);
        assert_eq!(history.events[2].profile, "default");
        let text = fs::read_to_string(dest.join(FILE)).unwrap();
        assert!(!text.contains("private-question") && !text.contains("not-saved"));
    }

    #[test]
    fn claude_legacy_config_idle_flush_and_later_stream_update_keep_maxima() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        let dest = home.join("native");
        let dir = home.join(".config/claude/projects/a");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.jsonl");
        let now = Local::now().timestamp_millis();
        let stamp = chrono::DateTime::from_timestamp_millis(now - 100)
            .unwrap()
            .to_rfc3339();
        let stop = AtomicBool::new(false);
        for (i, (input, output)) in [(12, 1), (10, 5)].into_iter().enumerate() {
            let row = json!({"type":"assistant","timestamp":stamp,"sessionId":"test","message":{"id":"answer","content":"private","usage":{"input_tokens":input,"output_tokens":output}}});
            writeln!(
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&path)
                    .unwrap(),
                "{row}"
            )
            .unwrap();
            record(home, &dest, None, vec![], now + (i as i64) * 400_000, &stop).unwrap();
            if i == 0 {
                assert!(
                    snapshot(&dest)
                        .unwrap()
                        .unwrap()
                        .history
                        .unwrap()
                        .events
                        .is_empty()
                );
                record(home, &dest, None, vec![], now + 350_000, &stop).unwrap();
            }
        }
        let data = snapshot(&dest).unwrap().unwrap().history.unwrap();
        assert_eq!(data.events.len(), 1);
        assert_eq!((data.events[0].input, data.events[0].output), (12, 5));
        assert!(
            !fs::read_to_string(dest.join(FILE))
                .unwrap()
                .contains("private")
        );
    }
}
