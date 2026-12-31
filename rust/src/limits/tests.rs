use super::*;
use serde_json::json;
const NOW: i64 = 1_800_000_000_000;

/// Optional live check. Never dump an account, response, percentage, token or
/// screenshot. Only use the installed client when its path was explicitly set.
#[test]
#[ignore = "requires CANVASTTY_LIVE_CODEX_LIMITS pointing to an authorized Codex CLI"]
fn selected_codex_subscription_reaches_the_home_tile() {
    let Some(cli) = std::env::var_os("CANVASTTY_LIVE_CODEX_LIMITS") else {
        eprintln!("Skipping live account check without explicit Codex CLI");
        return;
    };
    let cli = PathBuf::from(cli);
    assert!(cli.is_absolute() && cli.is_file());
    let mut prefs = crate::settings::defaults();
    prefs["homeLimitProviders"] = json!(["codex"]);
    let mut detected = vec!["—".into(); APPS.len()];
    detected[1] = cli.to_string_lossy().into_owned();
    let ctx = Context::default();
    crate::fonts::apply(&ctx, &prefs);
    let mut monitor = Monitor::default();
    let start = Instant::now();
    loop {
        monitor.tick(
            &ctx,
            &prefs,
            &detected,
            interactive_limits(true, true, false),
        );
        assert_eq!(monitor.rows.len(), 1);
        if monitor.batch.is_none() {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "quota refresh timeout"
        );
        std::thread::sleep(Duration::from_millis(60));
    }
    let row = &monitor.rows[0];
    assert_eq!(row.problem, None, "quota source reported an error");
    let now = chrono::Utc::now().timestamp_millis();
    assert!(
        Window::preferred(&row.data, now)
            .is_some_and(|w| w.observed && w.reset.is_some_and(|end| end > now)),
        "Expected a current quota from the selected CLI, not a session log"
    );
    use eframe::egui::{CentralPanel, Id, Pos2, RawInput, Rect, vec2};
    let mut skin = crate::Skin::new(&ctx);
    let output = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(920., 320.))),
            ..Default::default()
        },
        |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                let area = ui.available_rect_before_wrap();
                monitor.show(ui, Id::new("quota-report"), area, 1., &prefs, &mut skin);
            });
        },
    );
    let labels = crate::ui_tests::labels(&output);
    assert!(
        labels.iter().any(|(s, _)| s.contains('%')),
        "No percentage painted"
    );
    assert!(
        !labels
            .iter()
            .any(|(s, _)| s == crate::settings::text("noVisibleLimits", 0))
    );
}

#[test]
fn test_profile_is_a_storage_choice_not_a_quota_error() {
    for testing in [false, true] {
        assert!(super::interactive_limits(true, testing, false).enabled);
        assert!(!super::interactive_limits(false, testing, false).enabled);
        assert!(!super::interactive_limits(true, testing, true).enabled);
        assert_eq!(
            super::interactive_limits(true, testing, false).collect_history,
            !testing
        );
    }
}

#[test]
fn missing_executable_does_not_ask_to_select_an_already_selected_provider() {
    let mut prefs = crate::settings::defaults();
    prefs["homeLimitProviders"] = json!(["codex"]);
    let scan = vec!["—".into(); APPS.len()];
    assert!(plan(&prefs, &scan).is_empty());
    for l in 0..=1 {
        assert!(
            super::view::empty_label(&prefs, l)
                .contains(crate::settings::text("limitCliNotFound", l))
        );
        assert_ne!(
            super::view::empty_label(&prefs, l),
            crate::settings::text("noVisibleLimits", l)
        );
    }
    prefs["homeLimitProviders"] = json!([]);
    assert_eq!(
        super::view::empty_label(&prefs, 0),
        crate::settings::text("noVisibleLimits", 0)
    );
}

#[test]
fn disabled_and_enabled_reads_do_not_reuse_the_same_state() {
    let mut prefs = crate::settings::defaults();
    prefs["homeLimitProviders"] = json!(["codex"]);
    let mut scan = vec!["—".to_string(); APPS.len()];
    scan[1] = "codex".into();
    let mut monitor = Monitor::default();
    let now = Instant::now();
    monitor.sync(plan(&prefs, &scan), now, false);
    assert_eq!(monitor.rows[0].problem, Some("limitUnavailable"));
    monitor.sync(plan(&prefs, &scan), now, true);
    assert_eq!(monitor.rows[0].problem, Some("limitLoading"));
    monitor.rows[0].update(Ok(vec![Window::new(Some(300), Some(0.), Some(NOW))]), now);
    assert_eq!(monitor.rows[0].data[0].percent, Some(0.));
    monitor.sync(plan(&prefs, &scan), now, false);
    assert!(monitor.rows[0].data.is_empty());
    assert_eq!(monitor.rows[0].problem, Some("limitUnavailable"));
}

#[test]
fn choose_the_longest_live_default_window_and_keep_account_buckets_separate() {
    let values = json!({"rateLimits":{"limitId":"codex",
        "primary":{"usedPercent":115,"windowDurationMins":300,"resetsAt":1_900_000_000u64},
        "secondary":{"usedPercent":17.5,"windowDurationMins":10080,"resetsAt":1_810_000_000_001u64}},
        "rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":1.0}},"other":{"primary":{"usedPercent":27,"windowDurationMins":20000,"resetsAt":1_830_000_000u64}}}});
    let windows = windows::parse(1, &values).unwrap();
    assert_eq!(windows.len(), 3);
    assert_eq!(windows[0].reset, Some(1_900_000_000_000));
    let chosen = |time| Window::preferred(&windows, time).unwrap().percent;
    assert_eq!(chosen(NOW), Some(17.5));
    assert_eq!(chosen(1_820_000_000_000), Some(100.));
    assert_eq!(chosen(2_000_000_000_000), Some(17.5));
    assert_eq!(
        windows::parse(7, &json!({})).unwrap_err(),
        "limitUnsupported"
    );
    assert!(windows::parse(1, &json!({"rateLimits":{"secondary":{}}})).is_err());
}

#[test]
fn providers_normalize_real_units_without_inventing_a_reset() {
    let claude=windows::parse(2,&json!({"rate_limits":{"five_hour":{"used_percentage":"38.4","resets_at":"2030-01-01T00:00:00Z"},"seven_day":{"utilization":-4}}})).unwrap();
    assert_eq!(Window::preferred(&claude, NOW).unwrap().percent, Some(38.4));
    assert_eq!(claude[1].percent, Some(0.));
    assert_eq!(claude[0].reset, Some(1_893_456_000_000));
    assert!(windows::epoch(&json!(-8)).is_none() && windows::epoch(&json!("invalid")).is_none());
    let go=windows::parse(3,&json!({"usage":{"monthly":{"percent":87,"resetsAt":1_900_000_000u64},"weekly":{"percent":"29.5","resetsAt":1_912_000_000u64}}})).unwrap();
    assert_eq!(Window::preferred(&go, NOW).unwrap().percent, Some(29.5));
    let grok=windows::parse(6,&json!({"config":{"creditUsagePercent":53,"currentPeriod":{"start":1_900_000_000u64,"end":1_900_604_800u64}}})).unwrap();
    assert_eq!(grok[0].minutes, Some(10080));
    let kimi=windows::parse(4,&json!({"data":{"summary":{"window":{"duration":1,"unit":"week"},"limit":40,"used":30,"reset_at":"2030-05-02T03:00:00+03:00"},
        "limits":[{"window":{"duration":5,"timeUnit":"TIME_UNIT_HOUR"},"detail":{"limit":20,"remaining":7,"resetTime":1_900_000_000u64}}],
        "quota":{"usages":{"limit7d":{"usedRatio":0.125,"resetAt":1_920_000_000u64}}}}})).unwrap();
    assert_eq!(
        kimi.iter().map(|w| w.percent.unwrap()).collect::<Vec<_>>(),
        [75., 65., 12.5]
    );
    assert_eq!(kimi[1].minutes, Some(300));
    assert_eq!(
        windows::parse(4, &json!({"kind":"error","message":"login needed"})).unwrap_err(),
        "limitNotAuthenticated"
    );
    assert!(windows::parse(2, &json!({"five_hour":{"utilization":"NaN"}})).is_err());
    let agy=windows::antigravity("Quota:\n\x1b[32mGemini Models  Five hour limit remaining 87% 2030-01-01 17:20:00 UTC\x1b[0m\nGemini Models  Weekly 40.5% 2030-02-01T10:01:02Z\nClaude and GPT Models  Daily 14% 1970-01-01 00:00").unwrap();
    let groups = Window::groups(&agy, NOW);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].bucket.as_deref(), Some("Gemini"));
    assert_eq!(groups[0].percent, Some(40.5));
    assert_eq!(groups[1].bucket.as_deref(), Some("Claude / GPT"));
    assert_eq!(groups[1].reset, None);
    assert_eq!(agy[0].percent, Some(13.));
    assert!(agy[0].reset.is_some());
}
#[test]
fn a_changed_or_hidden_profile_discards_pending_results_and_disables_future_reads() {
    let mut prefs = crate::settings::defaults();
    prefs["homeLimitProviders"] = json!(["codex", "claude", "qwen"]);
    let mut scan = vec!["—".to_owned(); APPS.len()];
    scan[1] = "codex".into();
    scan[7] = "qwen".into();
    let fake = if cfg!(windows) { "C:\\qa" } else { "/qa" };
    prefs["agentAccountProfiles"] = json!([
        {"id":"off","name":"disabled","provider":"codex","homePath":fake,"limitsEnabled":false},
        {"id":"x","name":"one","provider":"codex","homePath":fake},
        {"id":"y","name":"two","provider":"claude","homePath":fake,"binaryPath":fake,"launcherEnabled":false}
    ]);
    let mut monitor = Monitor::default();
    let now = Instant::now();
    monitor.sync(plan(&prefs, &scan), now, true);
    assert_eq!(
        monitor
            .rows
            .iter()
            .map(|v| v.target.kind)
            .collect::<Vec<_>>(),
        [1, 2, 7]
    );
    assert_eq!(monitor.rows[0].target.profile.as_deref(), Some("x"));
    assert_eq!(monitor.rows[2].problem, Some("limitUnsupported"));
    let stop = Arc::new(jobs::Pool::default());
    let (tx, replies) = mpsc::channel();
    monitor.batch = Some(Batch {
        replies,
        cancel: stop.clone(),
    });
    let sample = Window::new(Some(10080), Some(49.), Some(NOW));
    let first = &mut monitor.rows[0];
    first.update(Ok(vec![sample]), now);
    first.update(Err("limitRateLimited"), now);
    assert_eq!(first.data.len(), 1);
    assert_eq!(first.retry_at - now, Duration::from_secs(300));
    first.update(Err("limitNotAuthenticated"), now);
    assert!(first.data.is_empty());
    prefs["agentAccountProfiles"][1]["limitsEnabled"] = json!(false);
    monitor.sync(plan(&prefs, &scan), now, true);
    assert!(stop.stopped());
    assert!(tx.send((0, Ok(vec![]))).is_err());
    assert_eq!(monitor.rows[0].target.kind, 2);
    prefs["homeLayout"] = json!([]);
    assert!(plan(&prefs, &scan).is_empty());
}

#[test]
#[ignore = "runs the disposable CLI fixture with real pipes and an isolated localhost endpoint"]
fn quota_helpers_finish_and_cancel_their_own_process_tree() {
    use std::{
        io::{BufRead, BufReader, Read},
        process::{Command, Stdio},
    };
    let temp = tempfile::tempdir().unwrap();
    let cli = crate::test_provider::fixture(temp.path());
    let pool = jobs::Pool::default();
    for kind in [1, 4, 15] {
        let scope = Scope {
            kind,
            profile: None,
            name: "fixture".into(),
            home: Some(temp.path().to_owned()),
            cli: cli.clone(),
        };
        let result = source::read(&scope, &pool).unwrap_or_else(|e| panic!("provider {kind}: {e}"));
        assert_eq!(result[0].percent, Some(35.));
    }
    let mut process = pool
        .start(
            Command::new(&cli)
                .arg("--hold")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped()),
        )
        .unwrap();
    let (_, out) = process.pipes();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut r = BufReader::new(out);
        let mut text = String::new();
        r.read_line(&mut text).unwrap();
        tx.send(text).unwrap();
        let mut tail = Vec::new();
        r.read_to_end(&mut tail).unwrap();
        tx.send("EOF".into()).unwrap();
    });
    let next = || {
        rx.recv_timeout(Duration::from_secs(8))
            .expect("child pipe still open")
    };
    assert_eq!(next().trim(), "ready");
    pool.stop();
    drop(process);
    assert_eq!(next(), "EOF");
    assert!(pool.start(&mut Command::new(cli)).is_err());
}

#[test]
fn plugin_snapshot_returns_only_cached_public_fields_and_accurate_stale_times() {
    let mut monitor = Monitor::default();
    let now = Instant::now();
    let target = Scope {
        kind: 1,
        profile: Some("profile-1".into()),
        name: "Studio".into(),
        home: Some(PathBuf::from("/private-profile")),
        cli: PathBuf::from("/private-binary"),
    };
    monitor.sync(
        vec![
            target.clone(),
            Scope {
                kind: 7,
                profile: None,
                ..target
            },
        ],
        now,
        true,
    );
    assert_eq!(
        monitor.plugin_snapshot()["snapshot"]["providers"][0]["reason"],
        "unsupported-protocol"
    );
    let raw = json!({"rateLimits":{"limitId":"co dex","limitName":"Basic\nPlan",
        "secondary":{"usedPercent":37,"windowDurationMins":10080,"resetsAt":NOW}},
        "accountScope":"private-scope","access_token":"private-token"});
    monitor.rows[0].update(windows::parse(1, &raw), now);
    monitor.rows[0].fetched_at = Some(NOW);
    let ready = monitor.plugin_snapshot();
    assert_eq!(ready["state"], "ready");
    let available = &ready["snapshot"]["providers"][0];
    assert_eq!(available["accountProfileId"], "profile-1");
    assert_eq!(available["accountProfileName"], "Studio");
    assert_eq!(available["state"], "available");
    assert_eq!(available["source"], "codex-app-server");
    assert_eq!(
        available["windows"][0],
        json!({
            "id":"codex:secondary","bucketId":"codex","slot":"secondary","isDefaultBucket":true,
            "label":"Basic Plan","usedPercent":37.0,"used":null,"limit":null,"windowMinutes":10080,"resetsAt":NOW
        })
    );
    assert!(!ready.to_string().contains("private-"));
    assert!(available.get("accountScope").is_none());
    monitor.rows[0].update(Err("limitRateLimited"), now);
    let stale = monitor.plugin_snapshot();
    let row = &stale["snapshot"]["providers"][0];
    assert_eq!(row["state"], "stale");
    assert_eq!(row["windows"], available["windows"]);
    assert_eq!(row["reason"], "rate-limited");
    assert_eq!(row["fetchedAt"], NOW);
    assert!(row["failedAt"].is_i64());
    monitor.rows[0].update(Err("limitSessionExpired"), now);
    let failed = monitor.plugin_snapshot();
    let row = &failed["snapshot"]["providers"][0];
    assert_eq!(row["state"], "unavailable");
    assert_eq!(row["reason"], "session-expired");
    assert!(row["checkedAt"].is_i64());
    assert!(row.get("windows").is_none());
    assert!(monitor.batch.is_none());
}
#[test]
fn plugin_window_ids_follow_individual_provider_contracts() {
    for (kind, raw, id, label) in [
        (
            2,
            json!({"five_hour":{"utilization":12}}),
            "claude:five_hour",
            "5h",
        ),
        (
            3,
            json!({"usage":{"monthly":{"percent":25}}}),
            "opencode-go:monthly",
            "monthly",
        ),
        (
            4,
            json!({"quota":{"usages":{"limit7d":{"usedRatio":0.75}}}}),
            "kimi:weekly",
            "7d",
        ),
        (
            6,
            json!({"currentPeriod":{"type":"weekly","start":NOW,"end":NOW+604800000}}),
            "grok:weekly",
            "1w",
        ),
    ] {
        let item = serde_json::to_value(&windows::parse(kind, &raw).unwrap()[0]).unwrap();
        assert_eq!(item["id"], id);
        assert_eq!(item["label"], label);
    }
    let kimi=windows::parse(4,&json!({"limits":[null,{"window":{"duration":5,"unit":"hour"},"detail":{"remaining":3,"limit":12}}]})).unwrap();
    assert_eq!(kimi[0].id, "kimi:rolling:300:1");
    assert_eq!(kimi[0].used, Some(9.0));
    assert_eq!(kimi[0].limit, Some(12.0));
    let agy = windows::antigravity("Gemini Models  Weekly 40%").unwrap();
    assert_eq!(agy[0].id, "antigravity:GeminiModels:7d");
    assert_eq!(agy[0].bucket_label.as_deref(), Some("Gemini Models"));
}

#[test]
fn usage_window_does_not_enable_a_hidden_cli_or_count_profiles_stale_and_replayed_observations() {
    let mut prefs = crate::settings::defaults();
    let mut detected = vec!["—".to_owned(); APPS.len()];
    detected[1] = "codex".into();
    prefs["homeLimitProviders"] = json!([]);
    let mut monitor = Monitor::default();
    monitor.poll(&Context::default(), &prefs, &detected, true, true);
    assert!(monitor.rows.is_empty());
    assert!(monitor.batch.is_none());
    let now = Instant::now();
    let scope = Scope {
        kind: 1,
        profile: None,
        name: String::new(),
        home: None,
        cli: PathBuf::new(),
    };
    monitor.sync(
        vec![
            scope.clone(),
            Scope {
                profile: Some("profile".into()),
                ..scope
            },
        ],
        now,
        true,
    );
    let raw = json!({"rateLimits":{"primary":{"usedPercent":13,"windowDurationMins":300,"resetsAt":NOW}}});
    for row in &mut monitor.rows {
        row.update(windows::parse(1, &raw), now);
    }
    monitor.rows[0].data[0].scope = Some("local-only".into());
    assert_eq!(Monitor::measurements(&monitor.rows).len(), 1);
    assert!(!monitor.plugin_snapshot().to_string().contains("local-only"));
    monitor.rows[0].update(Err("limitTimeout"), now);
    assert!(Monitor::measurements(&monitor.rows).is_empty());
    monitor.rows[0].update(
        Ok(vec![Window::new(Some(10080), Some(56.), Some(NOW))]),
        now,
    );
    assert!(Monitor::measurements(&monitor.rows).is_empty());
    assert_eq!(monitor.weekly(), Some((56, NOW / 1000)));
    assert!(monitor.rows[0].problem.is_some());
    let snapshot = monitor.plugin_snapshot();
    let replay = &snapshot["snapshot"]["providers"][0];
    assert_eq!(replay["state"], "unavailable");
    assert!(replay.get("fetchedAt").is_none());
    assert!(replay.get("windows").is_none());
}
