//! Pi and OMP events from their CLI and from an isolated extension context.
use super::*;

#[test]
#[cfg(feature = "visual-tests")]
#[ignore = "requires Pi, OMP and the application in an isolated offline test account"]
fn actual_pi_and_omp_bind_the_extension_to_their_rpc_session() {
    use std::{
        io::Write,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let app = PathBuf::from(std::env::var_os("CANVASTTY_TEST_APP").unwrap());
    let ctx = eframe::egui::Context::default();
    for (provider, key) in [(8, "CANVASTTY_TEST_PI"), (11, "CANVASTTY_TEST_OMP")] {
        let cli = PathBuf::from(std::env::var_os(key).unwrap());
        assert!(cli.is_absolute() && cli.is_file() && app.is_absolute() && app.is_file());
        let mut env = HashMap::new();
        let watch = crate::lifecycle::Watch::new(&ctx, &mut env, provider, false).unwrap();
        let mut args = vec![
            "--mode".into(),
            "rpc".into(),
            "--no-session".into(),
            "--offline".into(),
            "--model".into(),
            "localcheck/fixture".into(),
        ];
        let _lease = session_extension(&app, &mut args, &mut env).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let url = crate::control::checks::fixture(tmp.path(), tmp.path(), false).unwrap();
        let models = if provider == 8 {
            ".pi/agent/models.json"
        } else {
            ".omp/agent/models.yml"
        };
        let models = tmp.path().join(models);
        fs::create_dir_all(models.parent().unwrap()).unwrap();
        fs::write(&models, json!({"providers":{"localcheck":{
            "baseUrl":url, "api":"openai-completions", "apiKey":"synthetic",
            "models":[{"id":"fixture", "name":"fixture", "contextWindow":16384, "maxTokens":1024,
                "reasoning":false, "input":["text"]}]
        }}}).to_string()).unwrap();
        let mut cmd = Command::new(cli);
        cmd.env_clear()
            .env("HTTPS_PROXY", "http://127.0.0.1:9")
            .env("HTTP_PROXY", "http://127.0.0.1:9")
            .env("NO_PROXY", "127.0.0.1,localhost");
        for name in [
            "PATH",
            "SystemRoot",
            "WINDIR",
            "COMSPEC",
            "PATHEXT",
            "SHELL",
            "TERM",
            "LANG",
        ] {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
        for name in [
            "HOME",
            "USERPROFILE",
            "TMP",
            "TMPDIR",
            "TEMP",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_CACHE_HOME",
            "XDG_STATE_HOME",
            "APPDATA",
            "LOCALAPPDATA",
        ] {
            cmd.env(name, tmp.path());
        }
        let out = tmp.path().join("state.jsonl");
        let mut run = cmd
            .current_dir(tmp.path())
            .args(args)
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(fs::File::create(&out).unwrap())
            .spawn()
            .unwrap();
        let signals = watch.signals();
        let mut check = || -> Option<()> {
            let mut rpc = |request: Value| -> Option<Value> {
                writeln!(run.stdin.as_mut()?, "{request}").ok()?;
                let start = Instant::now();
                while start.elapsed() < Duration::from_secs(25) && run.try_wait().ok()?.is_none() {
                    let data = fs::read_to_string(&out).unwrap_or_default();
                    let response = data
                        .lines()
                        .filter_map(|s| serde_json::from_str::<Value>(s).ok())
                        .find(|v| v["id"] == request["id"]);
                    if let Some(value) = response {
                        if value["success"] != true {
                            eprintln!("{key} rejected {}", request["type"]);
                            return None;
                        }
                        if request["type"] == "prompt"
                            && (!data.contains("CT_OC_RESULT")
                                || signals.reports() == 0
                                || signals.phase() != Some("idle"))
                        {
                            std::thread::sleep(Duration::from_millis(50));
                            continue;
                        }
                        return Some(value["data"].clone());
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                eprintln!("{key} did not complete {}", request["type"]);
                None
            };
            let first = rpc(json!({"type":"get_state","id":"first"}))?;
            let id = first["sessionId"].as_str()?;
            if signals.take().0.as_deref() != Some(id) || signals.phase() != Some("idle") {
                return None;
            }
            eprintln!("{key} reported the initial session");
            rpc(json!({"type":"prompt","message":"CT_AGENT_MESSAGE","id":"ask"}))?;
            if signals.take().0.as_deref() != Some(id) {
                return None;
            }
            eprintln!("{key} completed a local turn");
            rpc(json!({"type":"new_session","id":"new"}))?;
            let next = rpc(json!({"type":"get_state","id":"next"}))?;
            let new_id = next["sessionId"].as_str()?;
            (id != new_id
                && signals.take().0.as_deref() == Some(new_id)
                && signals.phase() == Some("idle"))
            .then_some(())
        };
        let result = check();
        drop(run.stdin.take());
        let _ = run.kill();
        let _ = run.wait();
        assert_eq!(
            result,
            Some(()),
            "{key} reported an unexpected session or phase"
        );
        eprintln!("{key} switched to the next session");
    }
}

#[test]
#[ignore = "requires Node.js and the built CANVASTTY_TEST_APP to drive the generated extension"]
fn pi_and_omp_follow_session_switches_and_ignore_nested_agents() {
    let app = PathBuf::from(std::env::var_os("CANVASTTY_TEST_APP").unwrap());
    assert!(app.is_absolute() && app.is_file());
    let node = crate::cli::launcher("node").unwrap();
    let ctx = eframe::egui::Context::default();
    let first = "11111111-1111-4111-8111-111111111111";
    let next = "22222222-2222-4222-8222-222222222222";
    for provider in [8, 11] {
        let mut env = HashMap::new();
        let watch = crate::lifecycle::Watch::new(&ctx, &mut env, provider, false).unwrap();
        let lease = session_extension(&app, &mut vec![], &mut env).unwrap();
        let signals = watch.signals();
        for (name, id, rank, phase) in [
            ("session_start", first, "main", "idle"),
            ("agent_start", first, "main", "working"),
            ("agent_end", next, "sub", "working"),
            ("agent_end", first, "main", "idle"),
            ("session_switch", next, "main", "idle"),
            ("session_branch", first, "main", "idle"),
            ("session_fork", next, "main", "idle"),
            ("session_start", first, "sub", "idle"),
        ] {
            // The SDK surface only. The generated module reports to the real host over IPC.
            let out=std::process::Command::new(&node)
                .current_dir(lease.path())
                .envs(&env)
                .env_remove(crate::shell_codex::INVOCATION)
                .env_remove("NODE_OPTIONS")
                .args(["--input-type=module","--eval",r#"
                    import activate from './index.mjs';
                    const handlers = new Map(), [name,id,kind] = process.argv.slice(1);
                    activate({on: (event,fn) => handlers.set(event,fn)});
                    await handlers.get(name)({type:name},{agent:{kind},sessionManager:{getSessionId:()=>id}});
                "#,name,id,rank])
                .output().unwrap();
            assert!(
                out.status.success(),
                "{name} {}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(signals.phase(), Some(phase), "{name} {rank}");
            assert_eq!(
                signals.take().0.as_deref(),
                (rank == "main").then_some(id),
                "{name}"
            );
        }
    }
}
