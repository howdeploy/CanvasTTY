use super::*;
use package::Plan;
use sha2::{Digest, Sha256};

fn specimen(path: &Path, id: &str, name: &str, body: &[u8], anchor: Anchor) -> Subject {
    fs::write(path.join(id), body).unwrap();
    Subject {
        version: Snapshot {
            card: 1,
            name: name.into(),
            location: Some(path.parent().unwrap().join(name)),
            id: id.into(),
            number: 4,
            size: body.len() as u64,
            hash: Some(Sha256::digest(body).into()),
        },
        anchor,
    }
}

fn fixture() -> (tempfile::TempDir, Request) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let dir = version_dir(&root.join("workspace.json")).unwrap();
    let item = Item {
        number: 7,
        body: "Change the title".into(),
        subject: specimen(
            &dir,
            &storage::id().unwrap(),
            "page.md",
            b"Header\r\nPrevious ```title```\r\nEnd",
            Anchor::Lines { start: 2, end: 2 },
        ),
        reference: None,
    };
    (
        tmp,
        Request {
            directory: dir.join("handoffs").join(storage::id().unwrap()),
            number: 31,
            target: (42, Instant::now()),
            provider: 1,
            items: vec![item],
            editable: Vec::new(),
            note: String::new(),
            results: Some(root.join("result space")),
            lang: 1,
        },
    )
}

#[test]
fn preview_uses_immutable_versions_and_writes_only_when_sent() {
    let (_tmp, mut req) = fixture();
    let snapshot = &req.items[0].subject.version;
    fs::write(
        snapshot.location.as_ref().unwrap(),
        "Unrelated later changes",
    )
    .unwrap();
    let mut second = req.items[0].clone();
    second.number = 9;
    second.body = "Check again".into();
    req.items.push(second);
    req.note = "Hello\u{1b}[201~\0\n👩‍💻".into();
    let folder = req.directory.clone();
    let plan = Plan::prepare(req).unwrap();
    assert!(!folder.parent().unwrap().exists());
    assert!(
        plan.full
            .starts_with("CanvasTTY · handoff #31 · remarks: 2\n")
    );
    assert!(plan.full.contains("Do not change the source files"));
    assert!(plan.full.contains("````\nPrevious ```title```\n````"));
    assert!(plan.full.contains("#7 · page.md, version 4 · line 2"));
    assert!(plan.full.contains("canvastty-report-31.json"));
    assert!(!plan.full.contains(['\0', '\r', '\x1b']));
    assert!(!plan.full.contains("Unrelated later"));
    assert_eq!(plan.filenames().collect::<Vec<_>>(), ["7-page-v4.md"]);
    plan.write(&BTreeSet::new()).unwrap();
    assert_eq!(
        fs::read_to_string(folder.join("handoff.md")).unwrap(),
        format!("{}\n", plan.full)
    );
    assert_eq!(
        fs::read(folder.join("7-page-v4.md")).unwrap(),
        b"Header\r\nPrevious ```title```\r\nEnd"
    );
    assert!(plan.write(&BTreeSet::new()).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(folder.join("handoff.md"))
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
    }
}

#[test]
fn image_packages_include_an_outline_and_padded_crop_without_editing_the_original() {
    let (_tmp, mut req) = fixture();
    let dir = req.directory.parent().unwrap().parent().unwrap();
    let image = image::RgbaImage::from_pixel(160, 100, image::Rgba([9, 10, 11, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let photo = specimen(
        dir,
        &storage::id().unwrap(),
        "image.png",
        png.get_ref(),
        Anchor::Region {
            x: 0.25,
            y: 0.2,
            width: 0.5,
            height: 0.4,
        },
    );
    let old = std::mem::replace(&mut req.items[0].subject, photo);
    req.items[0].reference = Some(old);
    req.editable = vec![req.items[0].subject.version.location.clone().unwrap()];
    let folder = req.directory.clone();
    let plan = Plan::prepare(req).unwrap();
    assert_eq!(
        plan.images,
        ["7-image-v4-marked.png", "7-image-v4-crop.png"]
    );
    assert!(
        plan.message
            .contains("area x 40–120, y 20–60 of 160×100 px")
    );
    assert!(
        plan.message
            .contains("Reference: page.md, version 4 · line 2")
    );
    assert!(plan.message.contains("You may change these working files"));
    assert!(!plan.message.contains("Do not change the source files"));
    plan.write(&BTreeSet::new()).unwrap();
    let marked = image::open(folder.join(&plan.images[0]))
        .unwrap()
        .into_rgba8();
    assert_eq!(marked.get_pixel(39, 20).0, [240, 42, 240, 255]);
    assert_eq!(marked.get_pixel(40, 20).0, [9, 10, 11, 255]);
    assert_eq!(
        image::image_dimensions(folder.join(&plan.images[1])).unwrap(),
        (112, 72)
    );
    assert_eq!(
        fs::read(folder.join("7-image-v4.png")).unwrap(),
        png.into_inner()
    );
}

#[test]
fn oversized_handoffs_use_the_full_markdown_instead_of_truncated_instructions() {
    let (_tmp, mut req) = fixture();
    req.lang = 0;
    req.provider = 3;
    req.items = (1..=9)
        .map(|number| Item {
            number,
            body: "🎯".repeat(990),
            ..req.items[0].clone()
        })
        .collect();
    let plan = Plan::prepare(req).unwrap();
    assert!(plan.full.encode_utf16().count() > MAX_TEXT);
    assert_eq!(plan.full.matches("🎯").count(), 9 * 990);
    assert!(plan.message.contains("handoff.md") && plan.message.contains("#31"));
    assert!(!plan.message.contains('🎯'));
    let long = text::excerpt(&"🚀".repeat(3000), 1, 1, 1).unwrap();
    assert_eq!(long.matches('🚀').count(), 2000);
    assert!(long.contains("excerpt cut"));
}

#[test]
fn package_limits_do_not_prune_active_modified_or_unrelated_directories() {
    let (_tmp, req) = fixture();
    let first = Plan::prepare(req.clone()).unwrap();
    first.write(&Default::default()).unwrap();
    let root = req.directory.parent().unwrap();
    let id = req
        .directory
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    for i in 0..49 {
        let foreign = root.join(format!("{i:032x}"));
        fs::create_dir(&foreign).unwrap();
        fs::write(foreign.join("keep"), "external").unwrap();
    }
    let next = Plan::prepare(Request {
        directory: root.join(storage::id().unwrap()),
        ..req.clone()
    })
    .unwrap();
    assert!(next.write(&[id].into()).is_err());
    let path = req.directory.join("7-page-v4.md");
    let original = fs::read(&path).unwrap();
    let different = vec![b'X'; original.len()];
    fs::write(&path, &different).unwrap();
    assert!(next.write(&Default::default()).is_err());
    assert_eq!(fs::read(&path).unwrap(), different);
    fs::write(&path, &original).unwrap();
    next.write(&Default::default()).unwrap();
    assert!(!req.directory.exists());
    assert_eq!(fs::read_dir(root).unwrap().count(), 50);
    assert_eq!(
        fs::read(root.join(format!("{:032x}", 0)).join("keep")).unwrap(),
        b"external"
    );
}

#[test]
fn changed_deleted_and_replaced_snapshots_are_never_passed_to_an_agent() {
    let (_tmp, req) = fixture();
    let folder = req.directory.clone();
    let file = folder
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(&req.items[0].subject.version.id);
    let plan = Plan::prepare(req.clone()).unwrap();
    let data = fs::read(&file).unwrap();
    fs::write(&file, vec![0; data.len()]).unwrap();
    assert!(plan.write(&Default::default()).is_err());
    assert!(!folder.exists());
    assert!(Plan::prepare(req.clone()).is_err());
    fs::remove_file(&file).unwrap();
    assert!(Plan::prepare(req.clone()).is_err());
    let other = folder
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("not-a-snapshot");
    fs::write(&other, &data).unwrap();
    fs::hard_link(&other, &file).unwrap();
    assert!(Plan::prepare(req.clone()).is_err());
    #[cfg(unix)]
    {
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&other, &file).unwrap();
        assert!(Plan::prepare(req).is_err());
    }
    assert_eq!(fs::read(other).unwrap(), data);
}

#[test]
#[cfg(unix)]
fn terminal_activity_without_a_provider_event_cannot_start_a_handoff_turn() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = Context::default();
    let mut app = Canvas::from_workspace(
        &ctx,
        Workspace::default(),
        dir.path().join("workspace-v2.json"),
        false,
        String::new(),
        false,
    );
    let id = app.w.add(NOTE, &ctx).unwrap();
    let c = &mut app.w.cards[0];
    c.kind = 1;
    let session = session::Session::start(
        &ctx,
        session::tty::Options {
            shell: Some(session::tty::Shell::new(
                "/bin/sh".into(),
                vec!["-c".into(), "printf 'ready'; read -r reply".into()],
            )),
            ..Default::default()
        },
        crate::screen::size(c.rect(), 14.),
        50,
    )
    .unwrap();
    let target = (id, session.started);
    c.session = Some(session);
    app.handoffs.turns.push(delivery::Turn {
        target,
        number: 7,
        folder: "test".to_owned(),
        status: Delivery::Submitted,
        at: Instant::now(),
    });
    app.poll_handoff_turns(&ctx);
    assert!(matches!(app.handoffs.turns[0].status, Delivery::Submitted));
}

#[test]
fn selection_rejects_empty_subsets_and_more_than_fifty() {
    assert_eq!(
        selected(&[], &BTreeSet::new()).unwrap_err(),
        "handoffBlockNoRemarks"
    );
    assert_eq!(
        selected(&[], &(1..=51).collect()).unwrap_err(),
        "handoffBlockTooMany"
    );
    assert_eq!(selected(&[], &[1].into()).unwrap_err(), UNAVAILABLE);
}

#[cfg(unix)]
#[test]
fn delivery_waits_for_the_agent_echo_and_does_not_send_an_unseen_paste() {
    use crate::session::{Session, tty};
    use std::thread::sleep;
    let ctx = Context::default();
    let mut w = Workspace::default();
    let mut cases = Vec::new();
    for visible in [false, true] {
        let (tmp, req) = fixture();
        let mut plan = Plan::prepare(req).unwrap();
        plan.write(&Default::default()).unwrap();
        let id = w.add(NOTE, &ctx).unwrap();
        let card = w.cards.iter_mut().find(|c| c.id == id).unwrap();
        card.kind = 1;
        let expected = format!("\x1b[200~{}\x1b[201~", plan.message);
        let script = format!(
            r#"
            stty raw -echo
            printf '\033[?2004h› '
            dd bs=1 count={} of=input 2>/dev/null
            printf '\r\n{}'
            dd bs=1 count=1 of=enter 2>/dev/null
        "#,
            expected.len(),
            if visible {
                "[Pasted text #1]"
            } else {
                "not shown"
            }
        );
        let s = Session::start(
            &ctx,
            tty::Options {
                working_directory: Some(tmp.path().to_owned()),
                shell: Some(tty::Shell::new("/bin/sh".into(), vec!["-c".into(), script])),
                ..Default::default()
            },
            crate::screen::size(card.rect(), 14.),
            128,
        )
        .unwrap();
        plan.request.target = (id, s.started);
        card.session = Some(s);
        cases.push((
            tmp,
            id,
            expected,
            delivery::Dispatch::start(plan, true),
            visible,
        ));
    }
    let until = Instant::now() + Duration::from_secs(15);
    for (tmp, id, expected, mut dispatch, visible) in cases {
        let c = w.cards.iter().find(|c| c.id == id).unwrap();
        let s = c.session.as_ref().unwrap();
        while !remarks::ready(c) || !s.visible_text(2000).contains('›') {
            assert!(!s.closed() && Instant::now() < until);
            sleep(Duration::from_millis(10));
        }
        let now = Instant::now();
        assert!(dispatch.step(&w.cards, now).unwrap().is_none());
        while !s
            .visible_text(2000)
            .contains(if visible { "[Pasted text" } else { "not shown" })
        {
            assert!(!s.closed() && Instant::now() < until);
            sleep(Duration::from_millis(10));
        }
        assert_eq!(
            fs::read(tmp.path().join("input")).unwrap(),
            expected.as_bytes()
        );
        let answer = dispatch
            .step(&w.cards, now + Duration::from_secs(7))
            .unwrap()
            .unwrap();
        if visible {
            assert!(matches!(answer.state, Delivery::Submitted));
        } else {
            assert!(matches!(answer.state, Delivery::Pasted));
            assert_eq!(answer.note.as_deref(), Some("handoffPastedNotSeen"));
            assert!(!s.closed());
            s.write("x".into());
        }
        while !s.closed() {
            assert!(Instant::now() < until);
            sleep(Duration::from_millis(10));
        }
        assert_eq!(
            fs::read(tmp.path().join("enter")).unwrap(),
            if visible { b"\r" } else { b"x" }
        );
    }
}

#[test]
fn a_reference_crop_is_not_sent_as_a_second_full_image() {
    let (_tmp, mut req) = fixture();
    let dir = req.directory.parent().unwrap().parent().unwrap();
    let img = image::RgbaImage::from_pixel(100, 100, image::Rgba([144, 32, 15, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let sample = specimen(
        dir,
        &storage::id().unwrap(),
        "near edge.png",
        png.get_ref(),
        Anchor::Point { x: 0., y: 0. },
    );
    req.provider = 2;
    req.items[0].reference = Some(sample);
    let plan = Plan::prepare(req.clone()).unwrap();
    assert_eq!(plan.images, ["7-ref-near-edge-v4-crop.png"]);
    assert!(
        plan.message
            .contains(req.directory.join(&plan.images[0]).to_str().unwrap())
    );
    plan.write(&Default::default()).unwrap();
    assert_eq!(
        image::image_dimensions(req.directory.join(&plan.images[0])).unwrap(),
        (25, 25)
    );
}

#[test]
#[cfg(unix)]
fn claude_waits_for_the_last_image_before_enter() {
    check_claude_images(false)
}
#[test]
#[cfg(unix)]
fn claude_image_timeout_never_submits_incomplete_handoff() {
    check_claude_images(true)
}
#[cfg(unix)]
fn check_claude_images(timeout: bool) {
    use crate::session::{Session, tty};
    use std::thread::sleep;
    let (tmp, mut req) = fixture();
    let mut w = Workspace::default();
    let ctx = Context::default();
    let id = w.add(NOTE, &ctx).unwrap();
    let c = &mut w.cards[0];
    c.kind = 2;
    req.provider = 2;
    let versions = req.directory.parent().unwrap().parent().unwrap();
    let img = image::RgbaImage::from_pixel(50, 50, image::Rgba([1, 2, 3, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    req.items[0].subject = specimen(
        versions,
        &storage::id().unwrap(),
        "design.png",
        png.get_ref(),
        Anchor::Point { x: 0.5, y: 0.5 },
    );
    let mut plan = Plan::prepare(req).unwrap();
    assert_eq!(plan.images.len(), 2);
    let script = format!(
        r#"
        stty raw -echo
        printf '\033[?2004h❯ '
        dd bs=1 count={} of=payload 2>/dev/null
        printf '\r\n[Pasted text #1] [Image #1]'
        while [ ! -e next ]; do sleep 0.02; done
        printf ' [Image #2]'
        dd bs=1 count=1 of=enter 2>/dev/null
    "#,
        plan.message.len() + 12
    );
    let s = Session::start(
        &ctx,
        tty::Options {
            working_directory: Some(tmp.path().to_owned()),
            shell: Some(tty::Shell::new("/bin/sh".into(), vec!["-c".into(), script])),
            ..Default::default()
        },
        crate::screen::size(c.rect(), 14.),
        100,
    )
    .unwrap();
    plan.request.target = (id, s.started);
    c.session = Some(s);
    let s = w.cards[0].session.as_ref().unwrap();
    let until = Instant::now() + Duration::from_secs(12);
    let wait = |target: &str| {
        while !s.visible_text(5000).contains(target) {
            assert!(!s.closed() && Instant::now() < until);
            sleep(Duration::from_millis(10));
        }
    };
    wait("❯");
    while !remarks::ready(&w.cards[0]) {
        assert!(Instant::now() < until);
        sleep(Duration::from_millis(10));
    }
    let mut delivery = delivery::Dispatch::start(plan, true);
    assert!(delivery.step(&w.cards, Instant::now()).unwrap().is_none());
    wait("Image #1");
    assert!(delivery.step(&w.cards, Instant::now()).unwrap().is_none());
    assert!(delivery.step(&w.cards, Instant::now()).unwrap().is_none());
    assert_eq!(delivery.attached, 1);
    if timeout {
        let outcome = delivery
            .step(&w.cards, Instant::now() + Duration::from_secs(9))
            .unwrap()
            .unwrap();
        assert_eq!(outcome.attached, 1);
        assert!(matches!(outcome.state, Delivery::Pasted));
        assert_eq!(outcome.note.as_deref(), Some("handoffImagesNotSeen"));
        // Unblock the fixture, and check which character actually arrived first.
        fs::write(tmp.path().join("next"), "").unwrap();
        wait("Image #2");
        s.write("x".into());
        while !s.closed() {
            assert!(Instant::now() < until);
            sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read(tmp.path().join("enter")).unwrap(), b"x");
        return;
    }
    fs::write(tmp.path().join("next"), "").unwrap();
    wait("Image #2");
    let outcome = delivery.step(&w.cards, Instant::now()).unwrap().unwrap();
    assert_eq!(outcome.attached, 2);
    assert!(matches!(outcome.state, Delivery::Submitted));
    while !s.closed() {
        assert!(Instant::now() < until);
        sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::read(tmp.path().join("enter")).unwrap(), b"\r");
}

#[test]
fn multiple_images_are_bounded_and_the_rest_can_still_be_opened_by_path() {
    let (_tmp, mut req) = fixture();
    let dir = req.directory.parent().unwrap().parent().unwrap();
    let img = image::RgbaImage::from_pixel(15, 16, image::Rgba([2, 3, 4, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    req.items[0].subject = specimen(
        dir,
        &storage::id().unwrap(),
        "shot.png",
        png.get_ref(),
        Anchor::Point { x: 1., y: 1. },
    );
    req.items = (1..=6)
        .map(|number| Item {
            number,
            ..req.items[0].clone()
        })
        .collect();
    req.provider = 4;
    let plan = Plan::prepare(req).unwrap();
    assert_eq!(plan.images.len(), 9);
    assert_eq!(plan.filenames().count(), 13);
    assert!(plan.full.contains("6-shot-v4-crop.png"));
    assert!(plan.message.contains("Images (open them)"));
}
