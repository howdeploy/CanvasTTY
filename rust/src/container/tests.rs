use super::*;

#[test]
fn import_keeps_the_pinned_instance_and_only_a_matching_empty_pi_marker() {
    use serde_json::json;
    let tmp = tempfile::tempdir().unwrap();
    let target = Target {
        kind: 8,
        id: "box".into(),
        name: "qa-pi".into(),
        engine: "podman".into(),
        workdir: "/project".into(),
        cwd: tmp.path().display().to_string(),
        ..Default::default()
    };
    let (project, identity) = agent::binding(&target, &target.name, &target.cwd);
    let id = "aaaaaaaa-aaaa-4bbb-8000-111111111111";
    let mut base = json!({"id":"pi-old","threadId":id,"provider":"pi","cwd":target.cwd,"profile":"normal","role":"agent",
        "environment":{"pluginId":"canvastty.container","kind":"box","ref":{
            "project":project,"identity":identity,"delegated":false,
            "emptyPiId":id,"instance":"sandbox-123"
        }}
    });
    let mut w = crate::Workspace {
        targets: vec![target.clone()],
        ..Default::default()
    };
    let add = |w: &mut crate::Workspace, base: &serde_json::Value| {
        w.import_records(std::slice::from_ref(base), false).unwrap()
    };
    assert_eq!(add(&mut w, &base).len(), 1);
    assert_eq!(w.cards[0].target.as_ref().unwrap().instance, "sandbox-123");
    assert!(w.targets[0].instance.is_empty());
    assert_eq!(w.cards[0].restart.empty_pi.as_deref(), Some(id));
    assert_eq!(add(&mut w, &base).len(), 1);
    assert_eq!(w.cards.len(), 1);
    let file = tmp.path().join("cards.json");
    w.prefs["sessionRestoreMode"] = json!("off");
    w.save(&file).unwrap();
    assert!(crate::Workspace::load(&file).unwrap().cards.is_empty());
    w.prefs["sessionRestoreMode"] = json!("continue");
    w.save(&file).unwrap();
    let loaded = crate::Workspace::load(&file).unwrap();
    assert_eq!(loaded.cards[0].restart.empty_pi.as_deref(), Some(id));
    assert_eq!(loaded.cards[0].thread.as_deref(), Some(id));
    w.cards.clear();
    base["environment"]["ref"]["emptyPiId"] = json!("bbbbbbbb-aaaa-4000-aabb-112233445566");
    assert_eq!(add(&mut w, &base).len(), 1);
    assert!(w.cards[0].restart.empty_pi.is_none());
    w.cards.clear();
    base["environment"]["ref"]["instance"] = json!("../bad");
    assert!(add(&mut w, &base).is_empty());
    assert!(w.cards.is_empty());
}

#[test]
fn linking_a_stopped_agent_preserves_the_card_and_pins_its_existing_instance() {
    let tmp = tempfile::tempdir().unwrap();
    let target = Target {
        kind: 8,
        id: "box1".into(),
        name: "qa-pi".into(),
        engine: "podman".into(),
        workdir: "/project".into(),
        cwd: tmp.path().display().to_string(),
        ..Default::default()
    };
    let mut w = crate::Workspace {
        directory: target.cwd.clone(),
        targets: vec![target.clone()],
        ..Default::default()
    };
    let card = w.add(NOTE, &eframe::egui::Context::default()).unwrap();
    let c = &mut w.cards[0];
    c.kind = 8;
    c.name = "kept".into();
    c.options.profile = "normal".into();
    c.dir = tmp.path().to_owned();
    let xy = c.xy;
    let thread = "aaaaaaaa-aaaa-4bbb-8000-111111111111";
    assert!(w.reconnect_target(card, &target, "../bad").is_err());
    assert!(w.cards[0].target.is_none());
    w.reconnect_target(card, &target, thread).unwrap();
    assert_eq!(
        (w.cards[0].id, w.cards[0].name.as_str(), w.cards[0].xy),
        (card, "kept", xy)
    );
    w.cards[0].target.as_mut().unwrap().instance = "original".into();
    let next = "bbbbbbbb-0000-4000-8000-222222222222";
    w.cards[0].restart.empty_pi = Some(thread.into());
    w.reconnect_target(card, &target, next).unwrap();
    assert_eq!(w.cards[0].target.as_ref().unwrap().instance, "original");
    assert_eq!(w.cards[0].thread.as_deref(), Some(next));
    assert!(w.cards[0].restart.empty_pi.is_none());
    let mut other = target.clone();
    other.id = "box2".into();
    w.targets.push(other.clone());
    assert!(w.reconnect_target(card, &other, thread).is_err());
    w.cards[0].restart.controller = true;
    assert!(!target.can_reconnect(&w.cards[0]));
    w.cards[0].restart.controller = false;
    w.cards[0].options.account = "different".into();
    assert!(!target.can_reconnect(&w.cards[0]));
    w.cards[0].options.account.clear();
    w.cards[0].options.profile = "yolo".into();
    assert!(w.reconnect_target(card, &target, thread).is_err());
    assert_eq!(w.cards[0].thread.as_deref(), Some(next));
    w.cards[0].preparing = Some(Box::new(crate::workspace::Starting::Container(
        runtime::Job::spawn(&eframe::egui::Context::default(), |_| Err("fixture".into())),
    )));
    assert!(other.thread_in_use(&w.cards, next));
    other.workdir = "/elsewhere".into();
    assert!(!other.thread_in_use(&w.cards, next));
}

#[cfg(all(unix, feature = "visual-tests"))]
#[test]
#[ignore = "requires CANVASTTY_TEST_PI in an isolated account with local loopback"]
fn actual_pi_in_a_container_shell_creates_resumes_and_forks_a_conversation() {
    use serde_json::json;
    use std::{fs, process::Command};
    let binary = std::path::PathBuf::from(std::env::var_os("CANVASTTY_TEST_PI").unwrap());
    assert!(binary.is_absolute() && binary.is_file());
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("agent home");
    let work = tmp.path().join("project 'тест'");
    fs::create_dir_all(home.join(".pi/agent")).unwrap();
    fs::create_dir(&work).unwrap();
    let url = crate::control::checks::fixture(&home, &work, false).unwrap();
    fs::write(home.join(".pi/agent/models.json"),json!({"providers":{"localcheck":{
        "baseUrl":url,"apiKey":"synthetic","api":"openai-completions",
        "models":[{"id":"fixture","name":"fixture","contextWindow":16384,"maxTokens":1024,"reasoning":false,"input":["text"]}]
    }}}).to_string()).unwrap();
    let target = Target {
        kind: 8,
        agent_home: home.display().to_string(),
        workdir: work.display().to_string(),
        pi_provider: "localcheck".into(),
        model: "fixture".into(),
        ..Default::default()
    };
    let run = |plan: &pi::Plan| {
        let mut args = target
            .command(&Default::default(), None, Some(plan))
            .unwrap();
        let i = args.iter().position(|s| s == "pi").unwrap();
        args[i] = binary.display().to_string();
        args.extend(["--offline", "--print", "CT_AGENT_MESSAGE"].map(str::to_owned));
        let output = Command::new(&args[0])
            .args(&args[1..])
            .env_clear()
            .env("HOME", tmp.path())
            .env("PATH", "/usr/bin:/bin")
            .env("SHELL", "/bin/bash")
            .env("LANG", "en_US.UTF-8")
            .env("TERM", "xterm-256color")
            .env("HTTP_PROXY", "http://127.0.0.1:9")
            .env("HTTPS_PROXY", "http://127.0.0.1:9")
            .env("NO_PROXY", "127.0.0.1,localhost")
            .current_dir(tmp.path())
            .output()
            .unwrap();
        // Pi reserves stdout for the answer in print mode. The container PTY carries both streams.
        let answer = String::from_utf8_lossy(&output.stdout);
        let body = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && answer.contains("CT_OC_RESULT"),
            "Pi did not complete its local turn: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let channel = plan.app.as_ref().unwrap();
        if plan.empty {
            assert!(
                body.contains(&format!(
                    "\x1b]7501;app={channel}:state=idle:session={}:empty=1\x07",
                    plan.id
                )),
                "Missing empty reservation: {body}"
            );
        }
        assert!(
            body.contains(&format!(
                "\x1b]7501;app={channel}:state=working:session={}:empty=",
                plan.id
            )),
            "No start event: {body}"
        );
        assert!(
            body.contains(&format!(
                "\x1b]7501;app={channel}:state=idle:session={}:empty=0\x07",
                plan.id
            )),
            "No saved session: {body}"
        );
    };
    let source = pi::Plan::new(None, None, false, true).unwrap();
    run(&source);
    run(&pi::Plan::new(Some(&source.id), None, false, true).unwrap());
    let fork = pi::Plan::new(Some(&source.id), None, true, true).unwrap();
    run(&fork);
    run(&pi::Plan::new(Some(&fork.id), None, false, true).unwrap());
    assert!(fs::read_dir(&work).unwrap().next().is_none());
}

#[test]
fn pi_starts_once_reopens_empty_sessions_and_forks_only_on_request() {
    let target = Target {
        kind: 8,
        name: "test-pi".into(),
        workdir: "/project demo".into(),
        agent_home: "/sandbox/agent name".into(),
        pi_provider: "test".into(),
        model: "fixture".into(),
        ..Default::default()
    };
    let new = pi::Plan::new(None, None, false, true).unwrap();
    assert!(crate::history::resume_args(8, &new.id).is_some());
    assert!(new.empty);
    let second = pi::Plan::new(None, None, false, true).unwrap();
    assert_ne!(second.id, new.id);
    assert_ne!(second.app, new.app);
    let args = target
        .command(&Default::default(), None, Some(&new))
        .unwrap();
    assert!(
        args.ends_with(
            &[
                "pi",
                "--provider",
                "test",
                "--model",
                "fixture",
                "--session-id",
                &new.id
            ]
            .map(str::to_owned)
        )
    );
    assert!(args.contains(&"/sandbox/agent name".into()));
    assert!(args.iter().all(|s| !s.contains("cd -- /project demo")));
    assert!(args.iter().any(|s| s.contains(new.app.as_ref().unwrap())));
    assert!(args.iter().map(|s| s.len() + 3).sum::<usize>() < 24576);
    let retry = pi::Plan::new(Some(&new.id), Some(&new.id), false, false).unwrap();
    assert!(retry.empty && retry.app.is_none());
    let old = pi::Plan::new(Some(&new.id), None, false, true).unwrap();
    assert!(!old.empty);
    assert_eq!(old.args(), ["--session", &new.id]);
    assert_eq!(retry.args(), ["--session-id", &new.id]);
    let copy = pi::Plan::new(Some(&new.id), None, true, true).unwrap();
    assert_ne!(copy.id, new.id);
    assert_eq!(copy.args(), ["--fork", &new.id, "--session-id", &copy.id]);
    assert!(!copy.empty);
    let restored = pi::Plan::new(Some(&copy.id), None, false, false).unwrap();
    assert_eq!(restored.args(), ["--session", &copy.id]);
    for (id, fork) in [(None, true), (Some(""), false), (Some("../wrong"), true)] {
        assert!(pi::Plan::new(id, None, fork, true).is_err());
    }
}
#[test]
fn argv() {
    let mut t = Target {
        name: "sandbox-2".into(),
        workdir: "/project a".into(),
        ..Default::default()
    };
    assert!(t.valid());
    assert_eq!(
        runtime::exec_args(
            &t,
            &t.name,
            t.command(&Default::default(), None, None).unwrap()
        ),
        [
            "sandbox",
            "exec",
            "--name",
            "sandbox-2",
            "--tty",
            "--workdir",
            "/project a",
            "--",
            "/bin/sh",
            "-l"
        ]
    );
    t.engine = "podman".into();
    t.kind = 1;
    assert_eq!(
        runtime::exec_args(
            &t,
            &t.name,
            t.command(&Default::default(), None, None).unwrap()
        ),
        [
            "exec",
            "-it",
            "--workdir",
            "/project a",
            "sandbox-2",
            "codex"
        ]
    );
    t.name = "--bad".into();
    assert!(!t.valid());
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a disposable isolated Podman root with ct-pi-qa, pi in offline RPC mode"]
fn two_podman_pi_cards_keep_separate_sessions_and_remove_temporary_modules() {
    use std::time::{Duration, Instant};
    let root = std::path::PathBuf::from(std::env::var_os("CANVASTTY_PODMAN_FIXTURE").unwrap());
    assert!(root.is_absolute() && root.join("podman/storage").is_dir());
    let project = tempfile::tempdir().unwrap();
    let target = Target {
        kind: 8,
        id: "test-pi".into(),
        name: "ct-pi-qa".into(),
        engine: "podman".into(),
        workdir: "/project demo".into(),
        cwd: project.path().display().to_string(),
        runtime_dir: root.display().to_string(),
        ..Default::default()
    };
    let mut w = crate::Workspace {
        directory: target.cwd.clone(),
        targets: vec![target.clone()],
        ..Default::default()
    };
    w.prefs["agentLifecycleHooksEnabled"] = true.into();
    w.prefs["baseProtectionEnabled"] = false.into();
    w.prefs["agentIsolation"] = "off".into();
    w.prefs["sessionRestoreMode"] = "continue".into();
    let ctx = eframe::egui::Context::default();
    for _ in 0..2 {
        w.add_target(8, &ctx, Some(target.clone()), Default::default())
            .unwrap();
    }
    let until = Instant::now() + Duration::from_secs(60);
    while w.cards.iter().any(|c| c.preparing.is_some()) {
        assert!(Instant::now() < until);
        w.poll_containers(&ctx);
        std::thread::sleep(Duration::from_millis(40));
    }
    let first = w.cards[0].thread.clone().unwrap();
    let second = w.cards[1].thread.clone().unwrap();
    assert_ne!(first, second);
    for c in &w.cards {
        let s = c.session.as_ref().unwrap_or_else(|| panic!("{}", c.error));
        while s.signals.phase().is_none() {
            assert!(
                !s.closed() && Instant::now() < until,
                "Pi startup: {}",
                s.visible_text(1024)
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(s.signals.take(), (c.thread.clone(), false, true));
        assert!(!c.target.as_ref().unwrap().instance.is_empty());
    }
    let a = w.cards[0].session.as_ref().unwrap();
    a.write("{\"id\":\"switch\",\"type\":\"new_session\"}\r".into());
    let switched = loop {
        if let (Some(id), _, empty) = a.signals.take() {
            assert!(empty);
            break id;
        }
        assert!(
            !a.closed() && Instant::now() < until,
            "Pi switch: {}",
            a.visible_text(1024)
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(switched != first && switched != second);
    assert!(
        w.cards[1]
            .session
            .as_ref()
            .unwrap()
            .signals
            .take()
            .0
            .is_none()
    );
    for c in &w.cards {
        let s = c.session.as_ref().unwrap();
        s.write("\u{4}".into());
        while !s.closed() {
            assert!(Instant::now() < until, "Pi exit: {}", s.visible_text(512));
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    assert!(std::fs::read_dir(project.path()).unwrap().next().is_none());
}

#[cfg(target_os = "linux")]
#[ignore = "requires the isolated Podman fixture described in CHECKS.md"]
#[test]
fn podman_terminal_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let mut w = crate::Workspace {
        directory: tmp.path().to_string_lossy().into_owned(),
        ..Default::default()
    };
    let target = Target {
        name: "ct-local-qa".into(),
        engine: "podman".into(),
        workdir: "/project demo".into(),
        ..Default::default()
    };
    let ctx = eframe::egui::Context::default();
    let inventory = runtime::inventory(&target, &std::sync::atomic::AtomicBool::default()).unwrap();
    assert!(
        inventory
            .containers
            .iter()
            .any(|(name, _)| name == "ct-local-qa")
    );
    w.add_target(0, &ctx, Some(target), Default::default())
        .unwrap();
    let start = std::time::Instant::now();
    while w.cards[0].preparing.is_some() {
        assert!(start.elapsed() < std::time::Duration::from_secs(120));
        std::thread::sleep(std::time::Duration::from_millis(50));
        w.poll_containers(&ctx);
    }
    assert!(
        w.cards[0]
            .target
            .as_ref()
            .is_some_and(|t| !t.instance.is_empty()),
        "{}",
        w.cards[0].error
    );
    let card = &w.cards[0];
    let s = card
        .session
        .as_ref()
        .unwrap_or_else(|| panic!("{}", card.error));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(80);
    s.write("printf '%s:%s\\n' \"$CT_PODMAN_MARKER\" \"$PWD\"\r".into());
    loop {
        let text = s.visible_text(2400);
        if text.contains("CONTAINER_MARKER_784:/project demo") {
            break;
        }
        assert!(
            !s.closed() && std::time::Instant::now() < deadline,
            "{text}"
        );
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
    s.write("exit\r".into());
    while !s.closed() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(80))
    }
    assert!(s.closed());
}

fn sample() -> serde_json::Value {
    serde_json::json!({"id":"dev-codex","provider":"codex","name":"sandbox.1","engine":"openshell","cwd":"/project one","gateway":"my-gateway","workspace":"dev","workdir":"/project one","runtimeDir":"/run/demo","agentHome":"/sandbox/agent one","model":"local-1","allowAgents":true,"startup":"/usr/bin/some-program"})
}
#[test]
fn regression_profile_json_is_a_draft_without_grants() {
    let mut value = sample();
    let t = Target::parse_clipboard(&value.to_string()).unwrap();
    assert!(!t.allow_agents && t.startup.is_empty());
    assert_eq!(t.suggested_id(), "sandbox-1-codex");
    assert_eq!(t.kind, 1);
    assert!(
        t.command(&Default::default(), None, None)
            .unwrap()
            .ends_with(
                &[
                    "canvastty",
                    "/sandbox/agent one",
                    "/project one",
                    "codex",
                    "--model",
                    "local-1"
                ]
                .map(str::to_owned)
            )
    );
    value["provider"] = serde_json::json!("not-an-agent");
    assert!(Target::parse_clipboard(&value.to_string()).is_none());
    for key in [
        "id",
        "cwd",
        "workdir",
        "agentHome",
        "runtimeDir",
        "gateway",
        "workspace",
        "name",
        "model",
        "startup",
    ] {
        let mut v = sample();
        v[key] = serde_json::json!("--invalid");
        assert!(Target::parse_clipboard(&v.to_string()).is_none(), "{key}");
    }
}
#[test]
fn regression_invalid_target_cannot_rebind_card() {
    let mut t = Target::parse_clipboard(&sample().to_string()).unwrap();
    let profiles = vec![t.clone()];
    t.instance = "ct-ab12".into();
    assert!(t.matches_profile(&profiles));
    t.runtime_dir = "/elsewhere".into();
    assert!(!t.matches_profile(&profiles));
    assert!(!t.matches_profile(&[]));
    let mut t = Target {
        engine: "podman".into(),
        name: "legacy".into(),
        ..Default::default()
    };
    assert!(t.valid());
    t.startup = "/program".into();
    assert!(!t.valid());
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires an isolated OpenShell fixture with the ct-secure-qa gateway and qa-rust workspace"]
fn openshell_inventory_and_terminal() {
    let runtime = std::env::var("CANVASTTY_OPENSHELL_FIXTURE").expect("dedicated test runtime");
    let root = std::path::Path::new(&runtime);
    assert!(root.is_absolute() && root.join("tls/ca.crt").is_file());
    let cwd = tempfile::tempdir().unwrap();
    let project = cwd.path().to_string_lossy().into_owned();
    let target = Target {
        id: "qa-tty".into(),
        gateway: "ct-secure-qa".into(),
        workspace: "qa-rust".into(),
        name: "ct-rust-qa".into(),
        runtime_dir: runtime,
        cwd: project.clone(),
        workdir: "/tmp".into(),
        ..Default::default()
    };
    let ctx = eframe::egui::Context::default();
    let inventory = runtime::inventory(&target, &std::sync::atomic::AtomicBool::default()).unwrap();
    assert!(inventory.gateways.iter().any(|v| v == &target.gateway));
    assert!(inventory.workspaces.iter().any(|v| v == &target.workspace));
    assert!(
        inventory
            .containers
            .iter()
            .any(|(name, _)| name == &target.name)
    );
    eprintln!("Gateway, workspace and sandbox discovered");
    let mut w = crate::Workspace {
        directory: project,
        targets: vec![target.clone()],
        ..Default::default()
    };
    w.add_target(0, &ctx, Some(target), Default::default())
        .unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(145);
    while w.cards[0].preparing.is_some() {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(70));
        w.poll_containers(&ctx);
    }
    let card = &w.cards[0];
    let shell = card
        .session
        .as_ref()
        .unwrap_or_else(|| panic!("OpenShell did not start: {}", card.error));
    assert!(!card.target.as_ref().unwrap().instance.is_empty());
    let start = std::time::Instant::now();
    while shell.visible_text(2400).trim().is_empty()
        && !shell.closed()
        && start.elapsed().as_secs() < 7
    {
        std::thread::sleep(std::time::Duration::from_millis(100))
    }
    shell.write("printf '%s:%s\\n' CT_OS_MARKER \"$PWD\"\r".into());
    while !shell.visible_text(2400).contains("CT_OS_MARKER:/tmp") {
        assert!(
            !shell.closed() && std::time::Instant::now() < until,
            "Marker not received from selected OpenShell sandbox"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    shell.write("exit\r".into());
    while !shell.closed() {
        assert!(
            std::time::Instant::now() < until,
            "Remote shell did not exit"
        );
        std::thread::sleep(std::time::Duration::from_millis(75))
    }
    eprintln!("Container PTY, cwd, output and exit passed");
}
