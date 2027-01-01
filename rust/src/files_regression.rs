use super::*;

struct View {
    ctx: Context,
    files: Files,
    dir: PathBuf,
    root: PathBuf,
    _tmp: tempfile::TempDir,
    labels: Vec<(String, Rect)>,
    time: f64,
}
fn button(p: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos: p,
        pressed,
        modifiers: Modifiers::NONE,
        button: PointerButton::Primary,
    }
}
fn enter() -> Event {
    Event::Key {
        key: Key::Enter,
        pressed: true,
        modifiers: Modifiers::NONE,
        repeat: false,
        physical_key: Some(Key::Enter),
    }
}
impl View {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        fs::create_dir(dir.join(".wine-501")).unwrap();
        fs::create_dir(dir.join("other")).unwrap();
        fs::write(dir.join("other/Centauri.md"), "fixture").unwrap();
        Self::enter_query(tmp, dir, false)
    }
    fn enter_query(tmp: tempfile::TempDir, dir: PathBuf, immediate: bool) -> Self {
        let ctx = Context::default();
        crate::fonts::apply(&ctx, &crate::settings::defaults());
        let mut s = Self {
            ctx,
            files: Files::default(),
            root: dir.clone(),
            dir,
            _tmp: tmp,
            labels: vec![],
            time: 0.,
        };
        for _ in 0..3 {
            s.frame(vec![])
        }
        s.settle();
        let index = s
            .files
            .entries
            .iter()
            .position(|entry| entry.name == ".wine-501")
            .expect("preselected .wine-501 directory");
        if immediate {
            s.files.active = index;
            s.files.selected = Some(s.files.entries[index].path.clone());
        } else {
            assert_eq!(index, 0)
        }
        let pos = s
            .labels
            .iter()
            .find(|(v, _)| v.contains("Поиск файлов"))
            .expect("search field")
            .1
            .center();
        s.frame(vec![Event::PointerMoved(pos)]);
        s.frame(vec![button(pos, true)]);
        s.frame(vec![button(pos, false)]);
        let mut input = vec![Event::Text("Centauri".into())];
        if immediate {
            input.push(enter())
        }
        s.frame(input);
        assert_eq!(
            s.files.filter, "Centauri",
            "text must reach the search input"
        );
        s
    }
    fn frame(&mut self, events: Vec<Event>) {
        self.time += 0.04;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 584.))),
            events,
            time: Some(self.time),
            ..Default::default()
        };
        let palette = crate::controls::palette(&crate::settings::defaults());
        let out = self.ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                self.files.show(ui, &mut self.root, 1., palette, 0);
            });
        });
        self.labels = crate::ui_tests::labels(&out);
    }
    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while self.files.task.is_some() || self.files.when.is_some() {
            assert!(Instant::now() < deadline, "file worker stalled");
            std::thread::sleep(Duration::from_millis(10));
            self.frame(vec![]);
        }
    }
}
#[test]
fn regression_enter_while_centauri_is_pending() {
    let mut s = View::new();
    s.frame(vec![enter()]);
    assert_eq!(
        s.files.directory.as_deref(),
        Some(s.dir.as_path()),
        "Enter opened a pre-search folder"
    );
    assert_eq!(s.files.filter, "Centauri");
    s.settle();
    assert_eq!(
        s.files.results.as_ref().unwrap()[0].path,
        s.dir.join("other/Centauri.md")
    );
}
#[test]
fn regression_pending_list_does_not_show_stale_directory() {
    let s = View::new();
    assert!(!s.labels.iter().any(|(t, _)| t == ".wine-501"));
}
#[test]
fn regression_quick_open_finds_nested_file() {
    let mut s = View::new();
    s.settle();
    assert_eq!(s.files.results.as_ref().unwrap().len(), 1);
    assert_eq!(
        s.files.results.as_ref().unwrap()[0].path,
        s.dir.join("other/Centauri.md")
    );
}

#[test]
fn regression_enter_after_results_keeps_search_focused_and_replaces_query() {
    let mut s = View::new();
    s.settle();
    s.frame(vec![enter()]);
    s.frame(vec![Event::Text("_outdated".into())]);
    assert_eq!(s.files.filter, "Centauri_outdated");
    assert!(s.files.selected.is_none());
    s.files.when = Some(Instant::now());
    s.frame(vec![]);
    s.frame(vec![Event::Text("x".into())]);
    s.settle();
    assert_eq!(s.files.filter, "Centauri_outdatedx");
    assert!(s.files.results.as_ref().unwrap().is_empty());
    assert_eq!(s.files.directory.as_ref(), Some(&s.dir));
    assert!(
        s.labels
            .iter()
            .any(|(text, _)| text.contains("совпад") || text.contains("найден"))
    );
}

#[test]
fn regression_navigate_cancels_pending_query_and_unavailable_place_preserves_root() {
    let mut s = View::new();
    let target = s.dir.join("other");
    assert!(s.files.navigate(&target, &s.ctx, false, 0));
    assert!(s.files.filter.is_empty());
    assert!(s.files.when.is_none());
    s.settle();
    assert_eq!(s.files.entries.len(), 1);
    assert_eq!(s.files.entries[0].path, target.join("Centauri.md"));
    assert!(!s.files.navigate(&target.join("gone"), &s.ctx, true, 1));
    assert_eq!(s.files.root.as_ref(), Some(&s.dir));
    assert_eq!(s.files.directory.as_ref(), Some(&target));
    assert_eq!(s.files.status, "Folder unavailable");
}

#[test]
fn regression_clear_search_returns_listing() {
    let mut s = View::new();
    s.settle();
    s.frame(vec![
        Event::Key {
            key: Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        },
        Event::Text("    ".into()),
    ]);
    s.settle();
    assert!(s.files.filter.trim().is_empty());
    assert!(s.files.results.is_none());
    assert!(s.labels.iter().any(|(t, _)| t == ".wine-501"));
}

#[test]
fn regression_centauri_text_and_enter_can_arrive_in_one_frame() {
    let tmp = tempfile::tempdir().unwrap();
    // An optional pre-created external fixture can model /tmp -> /private/tmp in a disposable VM.
    let root = if let Some(external) = std::env::var_os("CANVASTTY_TEST_FILE_ROOT") {
        let dir = PathBuf::from(external).canonicalize().unwrap();
        assert_eq!(
            fs::read(dir.join("other/Centauri.md")).unwrap(),
            b"CanvasTTY fixture"
        );
        dir
    } else {
        let dir = tmp.path().canonicalize().unwrap();
        fs::create_dir(dir.join(".wine-501")).unwrap();
        fs::create_dir(dir.join("other")).unwrap();
        fs::write(dir.join("other/Centauri.md"), "CanvasTTY fixture").unwrap();
        dir
    };
    let mut view = View::enter_query(tmp, root.clone(), true);
    assert_eq!(view.files.directory.as_ref(), Some(&root));
    assert!(!view.labels.iter().any(|(s, _)| s == ".wine-501"));
    view.settle();
    assert!(
        view.files
            .results
            .as_ref()
            .unwrap()
            .iter()
            .any(|r| r.path == root.join("other/Centauri.md"))
    );
    view.frame(vec![enter()]);
    assert_eq!(view.files.filter, "Centauri");
    assert_eq!(view.files.directory.as_ref(), Some(&root));
    view.frame(vec![Event::Text("X".into())]);
    assert_eq!(view.files.filter, "CentauriX");
}
