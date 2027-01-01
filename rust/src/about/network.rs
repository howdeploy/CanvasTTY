//! Opt-in diagnostics and manual GitHub release discovery for the Rust distribution.
use super::{Attachment, VERSION, build_report, journal::Snapshot, package, update::stable};
use serde_json::{Value, json};
use std::{io::Write, time::Duration};
use url::Url;

pub(super) const REPO: &str = match option_env!("CANVASTTY_RELEASE_REPOSITORY") {
    Some(repo) => repo,
    None => "Nezeronxer/canvastty-rs",
};
pub(super) struct Release {
    pub url: String,
    pub version: String,
    pub notes: String,
    pub download_size: Option<u64>,
}
fn release(data: &Value, previews: bool) -> Option<Release> {
    if data["draft"] == true || (!previews && data["prerelease"] == true) {
        return None;
    }
    let v = data["tag_name"].as_str()?.strip_prefix('v')?;
    if stable(v)? <= stable(VERSION)? {
        return None;
    }
    let notes = data["body"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(10_000)
        .collect();
    let repo = crate::market::repository(REPO).ok()?;
    let size = |name: &str| {
        let mut assets = data["assets"]
            .as_array()?
            .iter()
            .filter(|a| a["name"] == name);
        let n = assets.next()?["size"].as_u64()?;
        (assets.next().is_none() && n > 0).then_some(n)
    };
    let download_size =
        size(package()).filter(|_| !package().is_empty() && size("SHA256SUMS").is_some());
    Some(Release {
        url: format!("https://github.com/{repo}/releases/tag/v{v}"),
        version: v.into(),
        notes,
        download_size,
    })
}
fn newest(data: &Value, previews: bool) -> Result<Option<Release>, String> {
    if !previews {
        return data
            .is_object()
            .then(|| release(data, false))
            .ok_or_else(|| "Invalid release".to_string());
    }
    let entries = data.as_array().ok_or("Invalid release list")?;
    Ok(entries
        .iter()
        .filter_map(|v| release(v, true))
        .max_by_key(|r| stable(&r.version)))
}
pub(super) fn latest(previews: bool) -> Result<Option<Release>, String> {
    let path = if previews {
        "releases?per_page=30"
    } else {
        "releases/latest"
    };
    let repo = crate::market::repository(REPO)?;
    let request = crate::market::client()
        .get(format!("https://api.github.com/repos/{repo}/{path}"))
        .config()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .header("Accept", "application/vnd.github+json");
    let mut response = match request.call() {
        Ok(v) if v.status().is_success() => v,
        Err(ureq::Error::StatusCode(404)) => return Err("GitHub Releases · 404".into()),
        _ => return Err("GitHub Releases unavailable".into()),
    };
    let json = response
        .body_mut()
        .with_config()
        .limit(if previews {
            4 * 1024 * 1024
        } else {
            1024 * 1024
        })
        .read_to_vec()
        .map_err(|_| "Release response too large")?;
    newest(
        &serde_json::from_slice(&json).map_err(|_| "Invalid release")?,
        previews,
    )
}

fn endpoint(input: &str) -> Option<Url> {
    let u = Url::parse(input).ok()?;
    let local = cfg!(debug_assertions)
        && u.scheme() == "http"
        && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    ((u.scheme() == "https" || local)
        && u.host_str().is_some()
        && u.username().is_empty()
        && u.password().is_none()
        && u.query().is_none()
        && u.fragment().is_none())
    .then_some(u)
}
pub(super) fn destination() -> Option<Url> {
    let configured = std::env::var("CANVASTTY_DIAGNOSTICS_URL")
        .ok()
        .or_else(|| option_env!("CANVASTTY_DIAGNOSTICS_URL").map(str::to_owned))?;
    endpoint(&configured)
}
pub(super) use crate::ids::uuid;
fn envelope(
    description: &str,
    attachment: Option<&Attachment>,
    journal: Snapshot,
) -> Result<(String, Vec<u8>), String> {
    let mut data = build_report(description, attachment)?;
    let id = uuid()?;
    let time = chrono::Utc::now().to_rfc3339();
    let run = if journal.run.is_empty() {
        uuid()?
    } else {
        journal.run.clone()
    };
    let dropped = journal.dropped;
    let logs = journal.read();
    let mut value = json!({"formatVersion":1,"reportId":id,"createdAt":time,"runId":run,
        "description":data["description"],"context":{"appVersion":VERSION,"platform":data["os"],"architecture":data["arch"],"app":data["app"]},
        "storageFailed":logs.is_none(),"logs":logs.unwrap_or_default(),"dropped":dropped});
    if let Some(image) = data.get_mut("image") {
        value["attachment"] = image.take()
    }
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(&serde_json::to_vec(&value).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let body = gzip.finish().map_err(|e| e.to_string())?;
    if body.len() > 5 * 1024 * 1024 {
        return Err("diagnosticsTooLarge".into());
    }
    Ok((id, body))
}
fn receipt(id: &str, bytes: &[u8]) -> bool {
    bytes.len() <= 8192 && serde_json::from_slice::<Value>(bytes).is_ok_and(|v| v["reportId"] == id)
}
pub(super) fn send(
    url: &Url,
    description: &str,
    attachment: Option<&Attachment>,
    journal: Snapshot,
) -> Result<String, String> {
    if endpoint(url.as_str()).is_none() {
        return Err("Invalid collector URL".into());
    }
    let (id, body) = envelope(description, attachment, journal)?;
    let client = if url.scheme() == "https" {
        crate::market::client()
    } else {
        ureq::Agent::config_builder()
            .max_redirects(0)
            .proxy(None)
            .build()
            .new_agent()
    };
    let mut reply = client
        .post(url.as_str())
        .config()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .header("Content-Type", "application/json")
        .header("Content-Encoding", "gzip")
        .header("X-CanvasTTY-Report-Version", "1")
        .send(body.as_slice())
        .map_err(|error| {
            if matches!(error, ureq::Error::StatusCode(413)) {
                "diagnosticsTooLarge"
            } else {
                "diagnosticsFailed"
            }
        })?;
    if !reply.status().is_success() {
        return Err("The collector rejected this report".into());
    }
    let bytes = reply
        .body_mut()
        .with_config()
        .limit(8192)
        .read_to_vec()
        .map_err(|_| "Invalid collector response")?;
    if !receipt(&id, &bytes) {
        return Err("The collector did not acknowledge this report".into());
    }
    Ok(id)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn previews_are_explicit_and_never_include_drafts_or_unvalidated_tags() {
        let releases = json!([
            {"tag_name":"v99.10.0","prerelease":true},
            {"tag_name":"v99.9.9"},
            {"tag_name":"v999.0.0","draft":true},
            {"tag_name":"v999.0.0/elsewhere"}
        ]);
        assert_eq!(newest(&releases, true).unwrap().unwrap().version, "99.10.0");
        assert!(newest(&releases[0], false).unwrap().is_none());
        assert!(newest(&releases[0], true).is_err());
    }
    #[test]
    fn only_stable_releases_of_this_port_are_linked() {
        let release_url = release(
            &json!({"tag_name":"v99.0.0","html_url":"https://invalid.example"}),
            false,
        )
        .unwrap()
        .url;
        assert_eq!(
            release_url,
            format!("https://github.com/{REPO}/releases/tag/v99.0.0")
        );
        for data in [
            json!({"tag_name":"v99.0.0","draft":true}),
            json!({"tag_name":"v1.0.0-rc1"}),
            json!({"tag_name":"v0.0.1"}),
        ] {
            assert!(release(&data, false).is_none());
        }
    }
    #[test]
    fn reports_from_one_run_have_distinct_receipts_and_a_stable_event_history() {
        let dir = tempfile::tempdir().unwrap();
        let journal = super::super::journal::Journal::start(dir.path().join("logs"));
        journal.record(super::super::journal::Event::Ready);
        let report = || {
            let (_, body) = envelope("Repeated report", None, journal.snapshot()).unwrap();
            serde_json::from_reader::<_, Value>(flate2::read::GzDecoder::new(&body[..])).unwrap()
        };
        let first = report();
        let second = report();
        assert_ne!(first["reportId"], second["reportId"]);
        assert_eq!(first["runId"], second["runId"]);
        let history = second["logs"][0]["content"].as_str().unwrap();
        let start: Value = serde_json::from_str(history.lines().next().unwrap()).unwrap();
        assert_eq!(start["event"], "process.started");
        assert_eq!(start["runId"], second["runId"]);
        assert!(start["at"].is_string());
        assert!(history.contains("ready"));
        assert!(!history.contains("Repeated report"));
    }
    #[test]
    fn collector_contract_omits_sessions_and_rejects_unrelated_receipts() {
        use std::io::Read;
        for bad in [
            "http://example.com",
            "https://someone@example.com",
            "https://example.com/?code=A",
            "https://example.com/#a",
        ] {
            assert!(endpoint(bad).is_none())
        }
        let (id, data) = envelope(
            "Example api_key=fixture_confidential_value",
            None,
            Snapshot::default(),
        )
        .unwrap();
        let mut raw = String::new();
        flate2::read::GzDecoder::new(&data[..])
            .read_to_string(&mut raw)
            .unwrap();
        assert!(!raw.contains("fixture_confidential_value"));
        let report: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(report["formatVersion"], 1);
        assert!(report["logs"].is_array() && report.get("sessions").is_none());
        assert!(receipt(&id, raw.as_bytes()));
        assert!(!receipt(&id, br#"{"reportId":"other"}"#));
    }
    #[cfg(debug_assertions)]
    #[test]
    fn oversized_reports_get_a_distinct_localized_error_without_echoing_server_content() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = endpoint(&format!("http://{}/reports", server.server_addr())).unwrap();
        let worker = std::thread::spawn(move || {
            let r = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            r.respond(
                tiny_http::Response::from_string("untrusted server reply").with_status_code(413),
            )
            .unwrap();
        });
        let outcome = send(&url, "Synthetic issue", None, Snapshot::default());
        worker.join().unwrap();
        assert_eq!(outcome, Err("diagnosticsTooLarge".into()));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn isolated_collector_accepts_the_gzip_request() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = endpoint(&format!("http://{}/reports", server.server_addr())).unwrap();
        let worker = std::thread::spawn(move || {
            let mut r = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            assert_eq!(r.url(), "/reports");
            assert!(
                r.headers()
                    .iter()
                    .any(|h| h.field.equiv("Content-Encoding") && h.value == "gzip")
            );
            let report: Value =
                serde_json::from_reader(flate2::read::GzDecoder::new(r.as_reader())).unwrap();
            let id = report["reportId"].clone();
            r.respond(tiny_http::Response::from_string(
                json!({"reportId":id}).to_string(),
            ))
            .unwrap();
            id
        });
        let id = send(&url, "Synthetic issue", None, Snapshot::default()).unwrap();
        assert_eq!(worker.join().unwrap(), id);
    }
}
