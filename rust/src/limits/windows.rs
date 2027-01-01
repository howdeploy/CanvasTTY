//! Provider window normalization and HOME selection, with UTC milliseconds at the boundary.
use super::{PROTOCOL, ReadResult, Window};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use serde_json::Value;
const WEEK: u32 = 10_080;

pub(super) fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|v| v.is_finite())
}
pub(super) fn epoch(v: &Value) -> Option<i64> {
    if let Some(s) = v.as_str() {
        return DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|d| d.timestamp_millis())
            .filter(|n| *n > 0);
    }
    let t = v.as_f64()?;
    let ms = if t < 1e12 { t * 1000. } else { t };
    (ms > 0. && ms < 9_007_199_254_740_992.).then_some(ms as i64)
}
fn span(v: &Value) -> Option<u32> {
    let n = number(&v["duration"])?;
    let unit = v["timeUnit"]
        .as_str()
        .or_else(|| v["unit"].as_str())?
        .to_ascii_lowercase();
    let scale = match unit.trim_start_matches("time_unit_") {
        "minute" => 1,
        "hour" => 60,
        "day" => 1440,
        "week" => WEEK,
        _ => return None,
    };
    let minutes = n * scale as f64;
    (minutes >= 1. && minutes <= u32::MAX as f64).then_some(minutes as u32)
}
fn clean_id(raw: &str) -> Option<String> {
    let id: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c))
        .take(80)
        .collect();
    (!id.is_empty()).then_some(id)
}
fn duration(m: u32) -> String {
    for (unit, divisor) in [("w", WEEK), ("d", 1440), ("h", 60)] {
        if m.is_multiple_of(divisor) {
            return format!("{}{unit}", m / divisor);
        }
    }
    format!("{m}m")
}
impl Window {
    pub(super) fn new(minutes: Option<u32>, percent: Option<f64>, reset: Option<i64>) -> Self {
        Self {
            observed: false,
            scope: None,
            id: "codex:secondary".into(),
            bucket_id: "codex".into(),
            bucket_label: None,
            label: None,
            slot: "secondary",
            used: None,
            limit: None,
            minutes: minutes.filter(|m| *m > 0),
            percent: percent.filter(|v| v.is_finite()).map(|v| v.clamp(0., 100.)),
            reset,
            bucket: None,
            main: true,
        }
    }
    fn named(mut self, bucket: &str, key: &str, slot: &'static str, label: Option<String>) -> Self {
        self.id = format!("{bucket}:{key}");
        self.observed = true;
        self.bucket_id = bucket.into();
        self.slot = slot;
        self.label = label;
        self
    }
    fn kimi(v: &Value, m: u32, key: &str, slot: &'static str, label: String) -> Self {
        let limit = number(&v["limit"]).filter(|n| *n > 0.);
        let used = number(&v["used"]).or_else(|| Some((limit? - number(&v["remaining"])?).max(0.)));
        let mut window = Self::new(
            Some(m),
            used.zip(limit).map(|(n, d)| 100. * n / d),
            epoch(&v["resetTime"]).or_else(|| epoch(&v["reset_at"])),
        )
        .named("kimi", key, slot, Some(label));
        window.limit = limit;
        window.used = used;
        window
    }
    pub(super) fn preferred(windows: &[Self], now: i64) -> Option<&Self> {
        windows
            .iter()
            .filter(|w| w.main && w.percent.is_some() && w.minutes.is_some() && w.reset.is_some())
            .max_by_key(|w| {
                (
                    w.reset.is_some_and(|r| r > now),
                    w.minutes,
                    std::cmp::Reverse(w.reset),
                )
            })
    }
    pub(super) fn groups(windows: &[Self], now: i64) -> Vec<&Self> {
        let mut result: Vec<&Self> = Vec::new();
        for w in windows
            .iter()
            .filter(|w| w.bucket.is_some() && w.percent.is_some())
        {
            let weight = |a: &Self| (a.minutes, a.reset.is_some_and(|r| r > now));
            if let Some(old) = result.iter_mut().find(|a| a.bucket == w.bucket) {
                if weight(w) > weight(old) {
                    *old = w
                }
            } else {
                result.push(w)
            }
        }
        result
    }
}
pub(super) fn parse(kind: usize, raw: &Value) -> ReadResult {
    if !raw.is_object() {
        return Err(PROTOCOL);
    }
    let mut windows = vec![];
    let mut push = |window: Window| {
        if windows.len() < 12
            && (window.percent.is_some()
                || window.reset.is_some()
                || window.used.is_some()
                || window.limit.is_some())
        {
            windows.push(window)
        }
    };
    match kind {
        1 => {
            let mut ids = std::collections::HashSet::new();
            let other = raw["rateLimitsByLimitId"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.iter().map(|(k, v)| (k.as_str(), v, false)));
            for (key, obj, main) in
                std::iter::once(("codex", &raw["rateLimits"], true)).chain(other)
            {
                if windows.len() >= 12 {
                    break;
                }
                let Some(bucket) = obj["limitId"]
                    .as_str()
                    .and_then(clean_id)
                    .or_else(|| clean_id(key))
                else {
                    continue;
                };
                if !obj.is_object() || ids.contains(&bucket) {
                    continue;
                }
                let label = obj["limitName"]
                    .as_str()
                    .map(|s| {
                        s.chars()
                            .map(|c| if c.is_control() { ' ' } else { c })
                            .collect::<String>()
                            .trim()
                            .chars()
                            .take(80)
                            .collect::<String>()
                    })
                    .filter(|s| !s.is_empty());
                for slot in ["primary", "secondary"] {
                    let v = &obj[slot];
                    let mut w = Window::new(
                        v["windowDurationMins"]
                            .as_u64()
                            .and_then(|n| n.try_into().ok()),
                        v["usedPercent"].as_f64(),
                        epoch(&v["resetsAt"]),
                    )
                    .named(&bucket, slot, slot, label.clone());
                    w.main = main
                        || (bucket == "codex"
                            && !windows
                                .iter()
                                .any(|row| row.main && row.bucket_id != bucket));
                    if windows.len() < 12
                        && (w.percent.is_some() || w.reset.is_some() || w.minutes.is_some())
                    {
                        ids.insert(bucket.clone());
                        windows.push(w)
                    }
                }
            }
        }
        2 => {
            let data = raw
                .get("rate_limits")
                .filter(|v| v.is_object())
                .unwrap_or(raw);
            for (key, m) in [("five_hour", 300), ("seven_day", WEEK)] {
                let v = &data[key];
                push(
                    Window::new(
                        Some(m),
                        number(&v["used_percentage"]).or_else(|| number(&v["utilization"])),
                        epoch(&v["resets_at"]),
                    )
                    .named(
                        "claude",
                        key,
                        if m == 300 { "primary" } else { "secondary" },
                        Some(if m == 300 { "5h" } else { "7d" }.into()),
                    ),
                );
            }
        }
        3 => {
            for (key, m) in [
                ("rolling", Some(300)),
                ("weekly", Some(WEEK)),
                ("monthly", None),
            ] {
                let v = &raw["usage"][key];
                let label = match key {
                    "rolling" => "5h",
                    "weekly" => "7d",
                    _ => "monthly",
                };
                push(
                    Window::new(m, number(&v["percent"]), epoch(&v["resetsAt"])).named(
                        "opencode-go",
                        key,
                        if key == "rolling" {
                            "primary"
                        } else {
                            "secondary"
                        },
                        Some(label.into()),
                    ),
                );
            }
        }
        4 => {
            let data = raw.get("data").filter(|v| v.is_object()).unwrap_or(raw);
            if data["kind"] == "error" {
                let msg = data["message"]
                    .as_str()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                return Err(if msg.contains("auth") || msg.contains("login") {
                    "limitNotAuthenticated"
                } else if msg.contains("timed out") {
                    "limitTimeout"
                } else {
                    PROTOCOL
                });
            }
            let summary = &data["summary"];
            if let Some(m) = span(&summary["window"]) {
                let key = if m >= WEEK {
                    "weekly".into()
                } else {
                    format!("managed:{m}")
                };
                push(Window::kimi(
                    summary,
                    m,
                    &key,
                    if m >= WEEK { "secondary" } else { "primary" },
                    duration(m),
                ));
            }
            let weekly = &data["usage"];
            push(Window::kimi(
                weekly,
                WEEK,
                "weekly",
                "secondary",
                "7d".into(),
            ));
            for (i, row) in data["limits"]
                .as_array()
                .into_iter()
                .flatten()
                .take(256)
                .enumerate()
            {
                if let Some(m) = span(&row["window"]) {
                    let v = row.get("detail").filter(|d| d.is_object()).unwrap_or(row);
                    push(Window::kimi(
                        v,
                        m,
                        &format!("rolling:{m}:{i}"),
                        "primary",
                        duration(m),
                    ));
                }
            }
            for (key, m) in [
                ("limit5h", Some(300)),
                ("limit7d", Some(WEEK)),
                ("monthTotal", None),
            ] {
                let v = &data["quota"]["usages"][key];
                let (id, slot, label) = match key {
                    "limit5h" => ("managed:300", "primary", "5h"),
                    "limit7d" => ("weekly", "secondary", "7d"),
                    _ => ("monthly", "secondary", "monthly"),
                };
                push(
                    Window::new(
                        m,
                        number(&v["usedRatio"]).map(|r| r * 100.),
                        epoch(&v["resetAt"]),
                    )
                    .named("kimi", id, slot, Some(label.into())),
                );
            }
        }
        6 => {
            let c = raw.get("config").filter(|v| v.is_object()).unwrap_or(raw);
            let period = &c["currentPeriod"];
            let end = epoch(&period["end"]).or_else(|| epoch(&c["billingPeriodEnd"]));
            let start = epoch(&period["start"]).or_else(|| epoch(&c["billingPeriodStart"]));
            let m = end
                .zip(start)
                .map(|(e, s)| ((e - s) as f64 / 60_000.).round() as u32)
                .filter(|m| *m > 0);
            let period = period["type"]
                .as_str()
                .unwrap_or("period")
                .to_ascii_lowercase();
            let key = if m == Some(WEEK) || period.contains("week") {
                "weekly".into()
            } else {
                clean_id(&period).unwrap_or_else(|| "period".into())
            };
            push(Window::new(m, number(&c["creditUsagePercent"]), end).named(
                "grok",
                &key,
                "secondary",
                m.map(duration),
            ));
        }
        _ => return Err("limitUnsupported"),
    }
    if windows.is_empty() {
        Err(PROTOCOL)
    } else {
        Ok(windows)
    }
}
fn local_time(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() || s.starts_with("1970-01-01") {
        return None;
    }
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.timestamp_millis());
    }
    ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"]
        .into_iter()
        .zip([19, 16])
        .find_map(|(fmt, n)| {
            let value = NaiveDateTime::parse_from_str(s.get(..n)?, fmt).ok()?;
            Local
                .from_local_datetime(&value)
                .earliest()
                .map(|d| d.timestamp_millis())
        })
}
pub(super) fn antigravity(raw: &str) -> ReadResult {
    let mut rows = Vec::new();
    for line in raw.lines().filter(|l| l.len() < 4096) {
        let mut escape = false;
        let text: String = line
            .chars()
            .filter(|c| {
                if *c == '\x1b' {
                    escape = true
                }
                if escape {
                    if c.is_ascii_alphabetic() {
                        escape = false
                    }
                    false
                } else {
                    !c.is_control() || *c == '\t'
                }
            })
            .collect();
        let Some((left, right)) = text.trim().split_once('%') else {
            continue;
        };
        let Some((label, value)) = left.rsplit_once(char::is_whitespace) else {
            continue;
        };
        let Ok(percent) = value.parse::<f64>() else {
            continue;
        };
        if !percent.is_finite() {
            continue;
        }
        let lower = label.to_ascii_lowercase();
        let pos = [
            "five hour",
            "weekly",
            "daily",
            "5h",
            "5 h",
            "7d",
            "7 d",
            "24h",
            "24 h",
            "  ",
            "\t",
        ]
        .iter()
        .filter_map(|k| lower.find(k))
        .min();
        let Some(at) = pos else { continue };
        let bucket = label[..at].trim();
        if bucket.is_empty() {
            continue;
        }
        let period = lower[at..].split_whitespace().collect::<String>();
        let minutes = if period.contains("5h") || period.contains("fivehour") {
            Some(300)
        } else if period.contains("week") || period.contains("7d") {
            Some(WEEK)
        } else if period.contains("day") || period.contains("daily") || period.contains("24h") {
            Some(1440)
        } else {
            None
        };
        let (short, slot) = match minutes {
            Some(300) => ("5h", "primary"),
            Some(1440) => ("24h", "primary"),
            Some(WEEK) => ("7d", "secondary"),
            _ => (label[at..].trim(), "secondary"),
        };
        let bucket_id = clean_id(bucket).unwrap_or_else(|| "antigravity".into());
        let key = clean_id(short).unwrap_or_else(|| rows.len().to_string());
        let mut window = Window::new(
            minutes,
            Some(if period.contains("remaining") {
                100. - percent
            } else {
                percent
            }),
            local_time(right),
        )
        .named(
            &format!("antigravity:{bucket_id}"),
            &key,
            slot,
            Some(short.chars().take(80).collect()),
        );
        window.bucket_label = Some(bucket.chars().take(80).collect());
        let clean = match bucket.to_ascii_lowercase().as_str() {
            "gemini models" | "gemini model" => "Gemini",
            "claude and gpt models" | "claude and gpt model" => "Claude / GPT",
            _ => bucket
                .strip_suffix(" Models")
                .or_else(|| bucket.strip_suffix(" Model"))
                .unwrap_or(bucket),
        };
        window.bucket = Some(clean.chars().take(80).collect());
        rows.push(window);
        if rows.len() == 12 {
            break;
        }
    }
    if rows.is_empty() {
        return Err(PROTOCOL);
    }
    let bucket = rows
        .iter()
        .find(|w| w.reset.is_some())
        .unwrap_or(&rows[0])
        .bucket_id
        .clone();
    for w in &mut rows {
        w.main = w.bucket_id == bucket
    }
    Ok(rows)
}

#[cfg(test)]
#[test]
fn empty_main_object_does_not_mask_the_codex_bucket() {
    let v = serde_json::json!({"rateLimits":{},"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":35,"windowDurationMins":300,"resetsAt":1700000000}}}});
    let rows = parse(1, &v).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].percent, Some(35.));
    assert!(rows[0].main);
}
