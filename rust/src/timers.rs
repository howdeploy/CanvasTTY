use eframe::egui;
use serde_json::{Value, json};

const MAX_TIMERS: usize = 8;
const MAX_DURATION_MS: i64 = 7 * 24 * 60 * 60 * 1000;

pub fn timers(value: &Value) -> &[Value] {
    value
        .get("timers")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

pub fn remaining(timer: &Value, now: i64) -> i64 {
    if timer.get("status").and_then(Value::as_str) == Some("running") {
        timer
            .get("endsAt")
            .and_then(Value::as_i64)
            .unwrap_or(now)
            .saturating_sub(now)
            .max(0)
    } else {
        timer
            .get("remainingMs")
            .and_then(Value::as_i64)
            .unwrap_or_else(|| timer.get("durationMs").and_then(Value::as_i64).unwrap_or(0))
            .max(0)
    }
}

pub fn format_timer(ms: i64) -> String {
    let seconds = ms.max(0).saturating_add(999) / 1000;
    let hours = seconds / 3600;
    let minutes = seconds % 3600 / 60;
    let secs = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

/// Move expired running timers to idle. Returning labels signals each completion exactly once.
pub fn complete(home_time: &mut Value, now: i64) -> Vec<String> {
    let Some(list) = home_time.get_mut("timers").and_then(Value::as_array_mut) else {
        return Vec::new();
    };
    let mut done = Vec::new();
    for timer in list {
        if timer.get("status").and_then(Value::as_str) != Some("running")
            || remaining(timer, now) > 0
        {
            continue;
        }
        let label = timer
            .get("label")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| timer.get("id").and_then(Value::as_str))
            .unwrap_or("Timer")
            .to_owned();
        let duration = timer
            .get("durationMs")
            .and_then(Value::as_i64)
            .unwrap_or(1000)
            .clamp(1000, MAX_DURATION_MS);
        timer["status"] = json!("idle");
        timer["remainingMs"] = json!(duration);
        timer["endsAt"] = Value::Null;
        done.push(label);
    }
    done
}

pub enum Change {
    Add(String, i64, bool),
    Toggle(usize),
    Reset(usize),
    Remove(usize),
}
pub fn change(config: &mut Value, action: Change, now: i64) -> bool {
    let Some(rows) = config["timers"].as_array_mut() else {
        return false;
    };
    match action {
        Change::Add(name, duration, run) => {
            if rows.len() >= MAX_TIMERS || !(1000..=MAX_DURATION_MS).contains(&duration) {
                return false;
            }
            let mut id = format!("timer-{now}");
            while rows.iter().any(|t| t["id"] == id) {
                id.push('_')
            }
            let mut timer = json!({"id":id,"label":name.trim().chars().take(48).collect::<String>(),
                "durationMs":duration,"remainingMs":duration,"endsAt":null,"status":"idle"});
            if run {
                timer["endsAt"] = json!(now.saturating_add(duration));
                timer["status"] = json!("running");
            }
            rows.push(timer);
            config["showTimers"] = json!(true);
            config["centerClock"] = json!(false);
            if config["rightPanel"] == "stats" {
                config["rightPanel"] = json!("both")
            }
        }
        Change::Remove(index) => {
            if index >= rows.len() {
                return false;
            }
            rows.remove(index);
        }
        Change::Toggle(index) | Change::Reset(index) => {
            let Some(timer) = rows.get_mut(index) else {
                return false;
            };
            let duration = timer["durationMs"].as_i64().unwrap_or(60000);
            let left = remaining(timer, now);
            let (state, time, end) = if matches!(action, Change::Reset(_)) {
                ("idle", duration, None)
            } else if timer["status"] == "running" {
                if left == 0 {
                    return false;
                } // complete() owns the pending notification.
                ("paused", left, None)
            } else {
                let time = if timer["status"] == "paused" && left > 0 {
                    left
                } else {
                    duration
                };
                ("running", time, Some(now.saturating_add(time)))
            };
            timer["status"] = json!(state);
            timer["remainingMs"] = json!(time);
            timer["endsAt"] = json!(end);
        }
    }
    true
}
#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Value {
        json!({"timers":[{"id":"tea","label":"Tea","durationMs":10000,"remainingMs":10000,"endsAt":11000,"status":"running"}]})
    }

    #[test]
    fn pause_resume_and_deadline_restore() {
        let mut timer = sample();
        assert!(change(&mut timer, Change::Toggle(0), 4000));
        assert_eq!(remaining(&timer["timers"][0], 9000), 7000);
        assert_eq!(timer["timers"][0]["status"], "paused");
        assert!(change(&mut timer, Change::Toggle(0), 13000));
        assert_eq!(timer["timers"][0]["endsAt"], 20000);
        assert_eq!(format_timer(remaining(&timer["timers"][0], 14000)), "0:06");
        assert!(change(&mut timer, Change::Reset(0), 15000));
        assert_eq!(timer["timers"][0]["remainingMs"], 10000);
        assert!(change(&mut timer, Change::Remove(0), 16000));
        assert!(!change(&mut timer, Change::Remove(0), 16000));
        for _ in 0..8 {
            assert!(change(
                &mut timer,
                Change::Add("timer".into(), 60000, true),
                20000
            ));
        }
        assert!(!change(
            &mut timer,
            Change::Add("timer".into(), 60000, true),
            20000
        ));
        normalize(&mut timer);
        assert_eq!(timers(&timer).len(), 8);
        assert_eq!(complete(&mut timer, 80000).len(), 8);
    }
    #[test]
    fn completion_is_once_and_format_rounds_up() {
        assert_eq!(format_timer(3_601_001), "1:00:02");
        assert_eq!(format_timer(1), "0:01");
        let mut timer = sample();
        assert!(!change(&mut timer, Change::Toggle(0), 11_000));
        assert_eq!(complete(&mut timer, 11_000), vec!["Tea"]);
        assert_eq!(timer["timers"][0]["status"], "idle");
        assert!(complete(&mut timer, 12_000).is_empty());
    }
}

fn valid_id(row: &Value) -> bool {
    row["id"].as_str().is_some_and(|id| {
        !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    })
}
pub fn normalize(config: &mut Value) {
    let read = |key: &str, limit: usize| {
        let mut ids = std::collections::HashSet::new();
        config[key]
            .as_array()
            .into_iter()
            .flatten()
            .take(limit)
            .filter(|v| valid_id(v))
            .filter_map(|v| {
                let mut item = v.clone();
                item["label"] = json!(
                    v["label"]
                        .as_str()
                        .unwrap_or("")
                        .trim()
                        .chars()
                        .take(48)
                        .collect::<String>()
                );
                if key == "timers" {
                    let ms = v["durationMs"]
                        .as_i64()
                        .filter(|m| (1000..=MAX_DURATION_MS).contains(m))?;
                    let is_running = v["status"] == "running"
                        && v["endsAt"]
                            .as_i64()
                            .is_some_and(|e| (1..=8640000000000000).contains(&e));
                    if !is_running {
                        item["endsAt"] = Value::Null;
                        if v["status"] != "paused" {
                            item["status"] = json!("idle")
                        }
                    }
                    item["remainingMs"] = json!(if item["status"] == "idle" {
                        ms
                    } else {
                        v["remainingMs"]
                            .as_f64()
                            .unwrap_or(ms as f64)
                            .round()
                            .clamp(0., ms as f64) as i64
                    });
                } else {
                    let zone = v["timeZone"].as_str()?;
                    if zone != "local" && zone.parse::<chrono_tz::Tz>().is_err() {
                        return None;
                    }
                }
                ids.insert(v["id"].as_str().unwrap()).then_some(item)
            })
            .collect::<Vec<_>>()
    };
    let mut clocks = read("clocks", 6);
    if clocks.is_empty() {
        clocks.push(json!({"id":"local","label":"","timeZone":"local"}))
    }
    let timers = read("timers", 8);
    let has_timers = !timers.is_empty();
    let mut valid = json!({"clocks":clocks,"timers":timers,"rightPanel":match config["rightPanel"].as_str(){Some("stats")=>"stats",Some("both")=>"both",_=>"timers"}});
    for (key, default) in [
        ("hour12", false),
        ("showSeconds", false),
        ("showDate", true),
        ("showTimers", has_timers),
        ("centerClock", !has_timers),
    ] {
        valid[key] = json!(config[key].as_bool().unwrap_or(default));
    }
    for key in [
        "pcUptime",
        "canvasUptime",
        "longestAgentSession",
        "activeAgents",
    ] {
        valid["stats"][key] = json!(config["stats"][key] != false);
    }
    *config = valid;
}
pub fn now_in(clock: &Value, now: chrono::DateTime<chrono::Local>) -> chrono::NaiveDateTime {
    clock["timeZone"]
        .as_str()
        .and_then(|s| s.parse::<chrono_tz::Tz>().ok())
        .map_or_else(
            || now.naive_local(),
            |tz| now.with_timezone(&tz).naive_local(),
        )
}
pub fn clocks(ui: &mut egui::Ui, config: &mut Value, l: usize) -> bool {
    let Some(list) = config["clocks"].as_array_mut() else {
        return false;
    };
    let mut remove = None;
    let mut first = None;
    let mut changed = false;

    let multiple = list.len() > 1;
    for (i, clock) in list.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            let free = (ui.available_width() - if i > 0 { 95. } else { 55. }).max(158.);
            let left = free * 0.45;
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(left);
                    ui.label(["Название часов", "Clock name"][l]);
                    let mut label = clock["label"].as_str().unwrap_or_default().to_owned();
                    if ui
                        .add_sized(
                            [left, 40.],
                            egui::TextEdit::singleline(&mut label)
                                .margin(egui::Margin::symmetric(10, 11))
                                .char_limit(48)
                                .hint_text(["Например, команда", "For example, team"][l]),
                        )
                        .changed()
                    {
                        clock["label"] = json!(label);
                        changed = true
                    }
                });
                let mut zone = clock["timeZone"].as_str().unwrap_or("local").to_owned();
                ui.vertical(|ui| {
                    ui.set_width(free - left);
                    ui.label(["Часовой пояс", "Time zone"][l]);
                    ui.spacing_mut().interact_size.y = 40.;
                    let key = ui.id().with("search");
                    egui::ComboBox::from_id_salt("zone")
                        .width(free - left)
                        .selected_text(&zone)
                        .show_ui(ui, |ui| {
                            let mut filter = ui
                                .data_mut(|d| d.get_temp::<String>(key))
                                .unwrap_or_default();
                            ui.add(
                                egui::TextEdit::singleline(&mut filter)
                                    .hint_text("Europe/Moscow")
                                    .char_limit(60),
                            );
                            let query = filter.trim().to_ascii_lowercase();
                            ui.spacing_mut().interact_size.y = 23.;
                            for name in std::iter::once("local")
                                .chain(chrono_tz::TZ_VARIANTS.iter().map(|v| v.name()))
                                .filter(|n| n.to_ascii_lowercase().contains(&query))
                            {
                                if ui.selectable_label(zone == name, name).clicked() {
                                    zone = name.into();
                                    filter.clear();
                                }
                            }
                            ui.data_mut(|d| d.insert_temp(key, filter));
                        });
                });
                if clock["timeZone"] != zone {
                    clock["timeZone"] = json!(zone);
                    changed = true
                }
                if i > 0
                    && ui
                        .add_sized([30., 36.], egui::Button::new("↑"))
                        .on_hover_text(["Сделать основными", "Make primary"][l])
                        .clicked()
                {
                    first = Some(i)
                }
                if ui
                    .add_enabled(
                        multiple,
                        egui::Button::new("×").min_size(egui::vec2(31., 36.)),
                    )
                    .clicked()
                {
                    remove = Some(i)
                }
            });
        });
    }
    if let Some(index) = first {
        list.swap(0, index);
        changed = true
    }
    if let Some(index) = remove
        && list.len() > 1
    {
        list.remove(index);
        changed = true
    }
    if list.len() < 6
        && ui
            .add_sized(
                [ui.available_width(), 36.],
                egui::Button::new(["+ Часовой пояс", "+ Time zone"][l]).corner_radius(8.),
            )
            .clicked()
    {
        list.push(json!({"id":format!("clock-{}",chrono::Utc::now().timestamp_micros()),"label":"","timeZone":"UTC"}));
        changed = true
    }
    changed
}
#[cfg(test)]
#[test]
fn sanitize_and_apply_zone() {
    let mut v = json!({"clocks":[{"id":"msk","timeZone":"Europe/Moscow"},{"id":"x","timeZone":"bad/zone"}],"timers":[{"id":"a","durationMs":1500,"remainingMs":2000,"endsAt":null,"status":"running"},{"id":"a","durationMs":4000},{"id":"b","durationMs":999}]});
    normalize(&mut v);
    assert_eq!(v["clocks"].as_array().unwrap().len(), 1);
    assert_eq!(v["timers"].as_array().unwrap().len(), 1);
    assert_eq!(v["timers"][0]["status"], "idle");
    assert_eq!(v["timers"][0]["remainingMs"], 1500);
    let t = chrono::DateTime::from_timestamp(1735689600, 0)
        .unwrap()
        .with_timezone(&chrono::Local);
    assert_eq!(
        now_in(&v["clocks"][0], t).format("%H:%M").to_string(),
        "03:00"
    );
    let copy = v.clone();
    normalize(&mut v);
    assert_eq!(v, copy)
}
