use super::*;

fn workspace() -> (tempfile::TempDir, Context, Canvas, Dialog) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let ctx = Context::default();
    let mut app = Canvas::from_workspace(
        &ctx,
        Workspace::default(),
        dir.join("workspace.json"),
        false,
        String::new(),
        false,
    );
    let paths = ["first.txt", "second.txt"].map(|name| {
        let path = dir.join(name);
        fs::write(&path, "text").unwrap();
        path
    });
    app.add_materials(&ctx, paths.to_vec(), None);
    for card in &mut app.w.cards {
        let material = card.material.as_mut().unwrap();
        material.rt.draft = "Please revise".into();
        material.add_remark(&app.path).unwrap();
    }
    app.w.reconcile_remark_numbers();
    let first = app.w.cards[0].id;
    let mut dialog = Dialog::open(&app, first, Selection::Card);
    let results = dir.join("results");
    fs::create_dir(&results).unwrap();
    dialog.requested = Some(Request {
        directory: dir.join("materials/handoffs").join(&dialog.id),
        number: dialog.number,
        target: (500, Instant::now()),
        provider: 1,
        items: selected(&app.w.cards, &dialog.numbers).unwrap(),
        editable: vec![],
        note: "".into(),
        results: Some(results),
        lang: 1,
    });
    (temp, ctx, app, dialog)
}

#[test]
fn copying_selected_remarks_needs_no_agent_or_staged_directory() {
    let (temp, ctx, mut app, mut dialog) = workspace();
    app.w.prefs["locale"] = json!("en");
    dialog.note = "  Check the first version  ".into();
    assert!(dialog.target.is_none());
    let mut run = |events| {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1180., 790.))),
            events,
            ..Default::default()
        };
        ctx.run(raw, |ctx| {
            assert!(dialog.show(&mut app, ctx));
        })
    };
    run(vec![]);
    run(vec![]);
    let at = crate::ui_tests::labels(&run(vec![]))
        .into_iter()
        .find(|(label, _)| label == "Copy")
        .unwrap()
        .1
        .center();
    run(vec![Event::PointerMoved(at)]);
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    run(vec![button(true)]);
    let output = run(vec![button(false)]);
    let body = output
        .platform_output
        .commands
        .iter()
        .find_map(|command| {
            if let OutputCommand::CopyText(text) = command {
                Some(text)
            } else {
                None
            }
        })
        .expect("Copy is possible before starting an agent");
    assert!(body.starts_with("Check the first version\n\n"));
    assert!(body.contains("first.txt") && body.contains("[v1] Please revise"));
    assert!(!body.contains("second.txt") && !body.contains("handoff.md"));
    assert!(!temp.path().join("materials/handoffs").exists());
    assert_eq!(app.w.last_handoff, 0);
    assert!(app.w.cards[0].material.as_ref().unwrap().remarks[0].needs_work());
}

#[test]
fn changing_draft_does_not_spawn_overlapping_preview_workers_or_show_stale_errors() {
    let (_temp, ctx, mut app, mut dialog) = workspace();
    let (tx, result) = mpsc::channel();
    dialog.work = Some(Work {
        operation: Operation::Preview,
        result,
    });
    dialog.preview(&app, &ctx, 1);
    assert!(
        dialog.work.is_some(),
        "old worker must finish before starting the next preview"
    );
    assert_eq!(dialog.error, "handoffNoAgents");
    tx.send(Err("stale".into())).unwrap();
    dialog.poll(&mut app, &ctx, 1);
    assert!(dialog.work.is_none());
    assert_eq!(dialog.error, "handoffNoAgents");
}

#[test]
fn report_applies_only_to_included_remarks_with_the_matching_delivery() {
    let (temp, ctx, mut app, dialog) = workspace();
    assert!(dialog.receipt(&mut app, &ctx, Delivery::Submitted));
    fs::write(
        temp.path().join("results/canvastty-report-1.json"),
        r#"{"fixed":[1,2,9000],"note":"Candidate saved."}"#,
    )
    .unwrap();
    app.process_material_actions(&ctx);
    let first = &app.w.cards[0].material.as_ref().unwrap().remarks[0];
    assert_eq!(first.status(), "remarkStatusReported");
    assert!(!first.done);
    assert_eq!(
        first.extra.as_ref().unwrap().report.as_deref(),
        Some("Candidate saved.")
    );
    assert_eq!(
        app.w.cards[1].material.as_ref().unwrap().remarks[0].status(),
        "remarkStatusOpen"
    );
    assert!(app.save_now());
    let saved = fs::read_to_string(&app.path).unwrap();
    assert!(saved.contains("Candidate saved."));
    assert!(!saved.contains("canvastty-report-1.json"));
}

#[test]
fn pasted_reopened_and_preexisting_reports_cannot_claim_completion() {
    for scenario in 0..3 {
        let (temp, ctx, mut app, dialog) = workspace();
        let report = temp.path().join("results/canvastty-report-1.json");
        let body = r#"{"fixed":[1],"note":"unexpected"}"#;
        if scenario == 2 {
            fs::write(&report, body).unwrap();
        }
        assert!(dialog.receipt(
            &mut app,
            &ctx,
            if scenario == 0 {
                Delivery::Pasted
            } else {
                Delivery::Submitted
            }
        ));
        if scenario == 1 {
            app.w.cards[0].material.as_mut().unwrap().remarks[0].resolve(false)
        }
        if scenario != 2 {
            fs::write(&report, body).unwrap();
        }
        app.process_material_actions(&ctx);
        let first = &app.w.cards[0].material.as_ref().unwrap().remarks[0];
        assert_ne!(first.status(), "remarkStatusReported");
        assert!(first.extra.as_ref().unwrap().report.is_none());
    }
}
