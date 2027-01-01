use super::*;
use serde_json::json;

const OWNER: &str = "12345678-1234-1234-1234-123456789012";
const VERSION: &str = "12345678-1234-1234-1234-123456789013";
const EARLY: &str = "12345678-1234-1234-1234-123456789014";
const OLD: &[u8] = b"\xef\xbb\xbforiginal\r\n";
const BODY: &str = "несохранённые правки\n東京";
const MARK: &str = "12345678-1234-1234-1234-123456789015";

struct Fixture {
    _temp: tempfile::TempDir,
    before: PathBuf,
    profile: PathBuf,
    source: PathBuf,
    materials: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let before = root.join("original");
        let profile = root.join("rust");
        let materials = before.join("materials");
        let source = root.join("отчёт.md");
        fs::create_dir_all(materials.join("versions")).unwrap();
        fs::create_dir(materials.join("drafts")).unwrap();
        fs::create_dir(&profile).unwrap();
        fs::write(&source, OLD).unwrap();
        Self {
            _temp: temp,
            before,
            profile,
            source,
            materials,
        }
    }

    fn state(&self, bytes: &[u8]) -> Value {
        let sha = hex::encode(Sha256::digest(bytes));
        fs::write(self.materials.join("versions").join(&sha), bytes).unwrap();
        json!({"version":1,"materials":[{
            "id":OWNER,"kind":"text","name":"отчёт.md","path":self.source,
            "mimeType":"text/markdown","createdAt":5000,"position":{"x":-301.25,"y":91},
            "size":{"width":520,"height":420},"identity":{"dev":"23","ino":"9007199254740993"},
            "versions":[{"id":VERSION,"number":4,"reason":"edit","sha256":sha,
                "mimeType":"text/markdown","byteSize":bytes.len(),"createdAt":12345}],
            "nextVersion":5,"origin":null,
            "options":{"initial":"never run this"},"plugin_owner":"not allowed"
        }],"remarks":[{
            "id":MARK,"number":1,"text":"L1","status":"sent","reference":null,
            "guest":{"label":"ignore"},"target":{"materialId":OWNER,"versionId":VERSION,
                "anchor":{"kind":"lines","start":1,"end":2}},
            "createdAt":12345,"updatedAt":12345
        }],"handoffs":[{"note":"never forward this"}]})
    }

    fn save(&self, v: &Value) {
        fs::write(
            self.materials.join("state.json"),
            serde_json::to_vec(v).unwrap(),
        )
        .unwrap()
    }

    fn draft(&self) -> PathBuf {
        let file = self.materials.join(format!("drafts/{OWNER}.json"));
        let v = json!({"baseHash":hex::encode(Sha256::digest(OLD)),"text":BODY,"updatedAt":12500});
        fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
        file
    }

    fn run(&self, w: &mut Workspace) -> io::Result<()> {
        inherit(w, &self.before, &self.profile)
    }

    fn count(&self) -> usize {
        self.profile
            .join("materials")
            .read_dir()
            .map(|e| e.count())
            .unwrap_or_default()
    }
}

#[test]
fn versions_remarks_and_private_draft_survive_restart_and_retries() {
    let f = Fixture::new();
    let mut state = f.state(OLD);
    let mut early = state["materials"][0]["versions"][0].clone();
    early["id"] = json!(EARLY);
    early["number"] = json!(2);
    early["reason"] = json!("pinned");
    state["materials"][0]["versions"]
        .as_array_mut()
        .unwrap()
        .push(early);
    f.save(&state);
    let draft = f.draft();
    let original_draft = fs::read(&draft).unwrap();
    let mut w = Workspace {
        last_id: 14,
        ..Default::default()
    };
    f.run(&mut w).unwrap();
    assert_eq!((w.cards.len(), w.last_id, f.count()), (1, 15, 3));
    let c = &w.cards[0];
    assert_eq!(
        (c.id, c.name.as_str(), c.xy, c.wh),
        (15, "отчёт.md", [-301.25, 91.], [520., 420.])
    );
    assert!(
        c.valid() && c.options.initial.is_none() && c.plugin_owner.is_none() && c.session.is_none()
    );
    let m = c.material.as_ref().unwrap();
    assert_eq!(m.path, f.source);
    assert_eq!(m.source_id, Some([23, 9_007_199_254_740_993]));
    assert_eq!((m.version_number(0), m.version_number(1)), (2, 4));
    assert!(!m.versions[0].automatic && m.versions[1].automatic);
    assert_eq!(m.versions[1].at, 12);
    assert_eq!(m.remarks.len(), 1);
    let r = &m.remarks[0];
    assert_eq!(
        (r.version, r.lines, r.sent, r.done),
        (Some(1), Some([1, 2]), true, false)
    );
    assert!(r.guest.is_none());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let root = f.profile.join("materials");
        assert_eq!(fs::metadata(&root).unwrap().permissions().mode() & 0o077, 0);
        for entry in fs::read_dir(&root).unwrap().flatten() {
            assert_eq!(entry.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
    }
    f.run(&mut w).unwrap();
    let index = f.profile.join("workspace-v2.json");
    w.save(&index).unwrap();
    let raw = fs::read_to_string(&index).unwrap();
    assert!(!raw.contains("never") && !raw.contains("несохранённые"));
    let mut restored = Workspace::load(&index).unwrap();
    f.run(&mut restored).unwrap();
    assert_eq!(
        (restored.cards.len(), restored.last_id, f.count()),
        (1, 15, 3)
    );
    let m = restored.cards[0].material.as_mut().unwrap();
    m.load(&index, Some(1)).unwrap();
    assert_eq!(m.rt.text.as_ref().unwrap().body, "original\n");
    m.load(&index, None).unwrap();
    assert_eq!(m.rt.text.as_ref().unwrap().body, BODY);
    assert!(m.dirty() && !m.rt.conflict);
    assert_eq!(m.rt.live_version, Some(1));
    // Simulate a crash after publication but before the workspace index was written.
    let mut retry = Workspace::default();
    f.run(&mut retry).unwrap();
    assert_eq!((retry.cards.len(), f.count()), (1, 3));
    assert_eq!(fs::read(&draft).unwrap(), original_draft);
    assert_eq!(fs::read(&f.source).unwrap(), OLD);
    assert_eq!(
        fs::read(f.materials.join("state.json")).unwrap(),
        serde_json::to_vec(&state).unwrap()
    );
}

#[test]
fn external_edits_and_missing_sources_keep_drafts_without_saving() {
    for missing in [false, true] {
        let f = Fixture::new();
        f.save(&f.state(OLD));
        f.draft();
        if missing {
            fs::remove_file(&f.source).unwrap()
        } else {
            fs::write(&f.source, b"different").unwrap()
        }
        let mut w = Workspace::default();
        f.run(&mut w).unwrap();
        let m = w.cards[0].material.as_mut().unwrap();
        m.open(&f.profile.join("workspace-v2.json"), None);
        if missing {
            assert_eq!(m.rt.recovered.as_deref(), Some(BODY));
            assert!(!f.source.exists());
        } else {
            assert_eq!(m.rt.text.as_ref().unwrap().body, BODY);
            assert!(m.rt.conflict);
            assert_eq!(fs::read(&f.source).unwrap(), b"different");
        }
    }
}

#[test]
fn capture_and_region_are_preserved_but_origin_and_commands_are_ignored() {
    use image::ImageEncoder;
    let f = Fixture::new();
    let mut png = vec![];
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&[1, 2, 3, 255], 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    let mut state = f.state(&png);
    let m = &mut state["materials"][0];
    m["path"] = Value::Null;
    m["name"] = json!("clipboard.png");
    m["kind"] = json!("image");
    m["mimeType"] = json!("image/png");
    m["origin"] = json!({"kind":"browser","url":"https://example.invalid/never"});
    m["versions"][0]["reason"] = json!("capture");
    m["versions"][0]["mimeType"] = json!("image/png");
    state["remarks"][0]["status"] = json!("accepted");
    state["remarks"][0]["target"]["anchor"] =
        json!({"kind":"region","x":0.25,"y":0.0,"width":0.75,"height":1.0});
    f.save(&state);
    let mut w = Workspace::default();
    f.run(&mut w).unwrap();
    f.run(&mut w).unwrap();
    assert_eq!((w.cards.len(), f.count()), (1, 2));
    let m = w.cards[0].material.as_ref().unwrap();
    assert!(m.capture && m.path.starts_with(f.profile.join("materials")));
    assert_eq!(fs::read(&m.path).unwrap(), png);
    assert_eq!(
        fs::read(f.profile.join("materials").join(&m.versions[0].id)).unwrap(),
        png
    );
    let r = &m.remarks[0];
    assert!(r.done && !r.sent && r.point == Some([0.25, 0.0]) && r.extent == Some([0.75, 1.0]));
    assert!(!serde_json::to_string(&w).unwrap().contains("never"));
}

#[test]
fn corrupted_blobs_and_conflicting_drafts_are_never_substituted() {
    let f = Fixture::new();
    let state = f.state(OLD);
    f.save(&state);
    f.draft();
    let old = f
        .materials
        .join("versions")
        .join(hex::encode(Sha256::digest(OLD)));
    fs::write(&old, vec![b'a'; OLD.len()]).unwrap();
    let target = f.profile.join("materials");
    fs::create_dir(&target).unwrap();
    let collision = target.join(storage::draft_name(&id(OWNER, "draft")));
    fs::write(&collision, b"current edit").unwrap();
    let mut w = Workspace::default();
    w.prefs["locale"] = json!("en");
    let err = f.run(&mut w).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidData);
    assert!(err.to_string().contains("(3)") && !err.to_string().contains("отчёт"));
    assert_eq!((w.cards.len(), f.count()), (1, 1));
    let m = w.cards[0].material.as_ref().unwrap();
    assert!(m.draft_id.is_none() && m.versions.is_empty() && m.remarks.is_empty());
    assert_eq!(fs::read(collision).unwrap(), b"current edit");
    assert_eq!(fs::read(old).unwrap(), vec![b'a'; OLD.len()]);
}

#[test]
fn workspace_imports_new_profiles_once_and_respects_persistence() {
    let f = Fixture::new();
    f.save(&f.state(OLD));
    let mut w = Workspace::default();
    w.inherit_profile(&f.before, None).unwrap();
    assert!(w.cards.is_empty());
    assert_eq!(f.count(), 0);
    let mut w = Workspace::default();
    w.prefs["persistMaterials"] = json!(false);
    w.inherit_profile(&f.before, Some(&f.profile)).unwrap();
    assert!(w.cards.is_empty());
    assert_eq!(f.count(), 0);
    let mut w = Workspace::default();
    w.inherit_profile(&f.before, Some(&f.profile)).unwrap();
    assert!(w.imported && w.cards.len() == 1);
    let original = f.materials.join("state.json");
    fs::write(&original, b"invalid").unwrap();
    w.inherit_profile(&f.before, Some(&f.profile)).unwrap();
    assert_eq!((w.cards.len(), f.count()), (1, 1));
    assert_eq!(fs::read(original).unwrap(), b"invalid");
}

#[test]
fn malformed_profiles_caps_and_overlapping_stores_are_rejected_before_publication() {
    let f = Fixture::new();
    let mut w = Workspace {
        last_id: 101,
        ..Default::default()
    };
    let state = f.state(OLD);
    for v in [
        json!({"version":2,"materials":[]}),
        json!({"version":1,"materials":vec![0;MAX_FILES+1]}),
        json!({"version":1,"materials":[],"remarks":vec![0;MAX_REMARKS+1]}),
        Value::Null,
    ] {
        f.save(&v);
        assert!(f.run(&mut w).is_err());
        assert_eq!((w.cards.len(), w.last_id, f.count()), (0, 101, 0));
    }
    File::create(f.materials.join("state.json"))
        .unwrap()
        .set_len(INDEX_LIMIT as u64 + 1)
        .unwrap();
    assert!(f.run(&mut w).is_err());
    f.save(&state);
    assert!(inherit(&mut w, &f.before, &f.before).is_err());
    assert!(inherit(&mut w, &f.before, &f.materials).is_err());
    assert_eq!((w.cards.len(), w.last_id, f.count()), (0, 101, 0));
    let mut store = Store::new(f.materials.clone(), &f.profile).unwrap();
    store.free = 1;
    assert!(
        store
            .stage("bounded", OLD, OLD.len() as u64, Sha256::digest(OLD).into())
            .is_err()
    );
    store.read_left = 0;
    assert!(store.original("state.json", INDEX_LIMIT as u64).is_err());
    assert_eq!(f.count(), 0);
}

#[test]
fn sources_are_local_and_metadata_never_supplies_blob_paths_or_commands() {
    let f = Fixture::new();
    let mut state = f.state(OLD);
    let mut w = Workspace::default();
    // Windows normalizes parent components when pushing onto a verbatim path.
    // Supply the raw value exactly as a JSON document would.
    let sep = std::path::MAIN_SEPARATOR;
    let traversal = format!("{}{sep}..{sep}another.md", f.source.display());
    assert!(
        Path::new(&traversal)
            .components()
            .any(|p| p == std::path::Component::ParentDir)
    );
    for (case, path) in [
        json!("../../file"),
        json!("https://example.invalid/file"),
        json!("//host/file"),
        json!(f.source.with_file_name(".env")),
        json!(f.source.with_file_name("bad\nfile")),
        json!(traversal),
        json!(f.materials.join("state.json")),
        json!(f.profile.join("workspace-v2.json")),
        Value::Null,
    ]
    .into_iter()
    .enumerate()
    {
        state["materials"][0]["path"] = path;
        f.save(&state);
        assert!(f.run(&mut w).is_err(), "invalid path case {case}");
        assert_eq!((w.cards.len(), f.count()), (0, 0));
    }
    state["materials"][0]["path"] = json!(f.source);
    state["materials"][0]["versions"][0]["sha256"] = json!("../".repeat(21) + "x");
    f.save(&state);
    assert!(f.run(&mut w).is_err());
    assert_eq!((w.cards.len(), f.count()), (1, 0));
    assert!(w.cards[0].material.as_ref().unwrap().versions.is_empty());
    assert_eq!(fs::read(f.source).unwrap(), OLD);
}

#[test]
fn broken_drafts_and_anchors_do_not_discard_an_intact_version() {
    let f = Fixture::new();
    let mut state = f.state(OLD);
    state["remarks"][0]["target"]["anchor"] =
        json!({"kind":"region","x":0.9,"y":0.0,"width":0.2,"height":1.0});
    f.save(&state);
    let draft = f.draft();
    fs::write(&draft, b"corrupt").unwrap();
    let mut w = Workspace::default();
    assert!(f.run(&mut w).is_err());
    let m = w.cards[0].material.as_ref().unwrap();
    assert!(m.draft_id.is_none() && m.remarks.is_empty());
    assert_eq!((m.versions.len(), f.count()), (1, 1));
    assert_eq!(fs::read(draft).unwrap(), b"corrupt");
    assert_eq!(identity(&json!({"dev":8,"ino":42})), Some([8, 42]));
    assert_eq!(
        identity(&json!({"dev":8,"ino":9_007_199_254_740_992_u64})),
        None
    );
}

#[cfg(unix)]
#[test]
fn links_cannot_redirect_indices_versions_drafts_sources_or_output() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let mut state = f.state(OLD);
    f.save(&state);
    let mut w = Workspace::default();
    let index = f.materials.join("state.json");
    let another = f.before.join("other.json");
    fs::rename(&index, &another).unwrap();
    symlink(&another, &index).unwrap();
    assert!(f.run(&mut w).is_err());
    fs::remove_file(&index).unwrap();
    fs::rename(&another, &index).unwrap();
    let dest = f.profile.join("materials");
    symlink(&f.materials, &dest).unwrap();
    assert!(f.run(&mut w).is_err());
    fs::remove_file(&dest).unwrap();
    let redirected = f.before.parent().unwrap().join("relocated.md");
    symlink(&f.source, &redirected).unwrap();
    state["materials"][0]["path"] = json!(redirected);
    f.save(&state);
    assert!(f.run(&mut w).is_err());
    assert_eq!((w.cards.len(), f.count()), (0, 0));
    state["materials"][0]["path"] = json!(f.source);
    f.save(&state);
    let old = f
        .materials
        .join("versions")
        .join(hex::encode(Sha256::digest(OLD)));
    fs::remove_file(&old).unwrap();
    fs::hard_link(&f.source, &old).unwrap();
    let drafts = f.materials.join("drafts");
    let draft = f.draft();
    let moved = f.before.join("relocated");
    fs::rename(&drafts, &moved).unwrap();
    symlink(&moved, &drafts).unwrap();
    assert!(f.run(&mut w).is_err());
    assert_eq!((w.cards.len(), f.count()), (1, 0));
    assert!(draft.exists() && old.exists());
    assert_eq!(fs::read(f.source).unwrap(), OLD);
}

#[test]
fn missing_local_references_restore_kinds_without_launching_players_or_shells() {
    let f = Fixture::new();
    let mut state = f.state(OLD);
    let records = [
        ("text", "note.md", Kind::Text),
        ("file", "note.bin", Kind::File),
        ("image", "art.jpg", Kind::Image),
        ("video", "clip.mp4", Kind::Video("video/mp4")),
        ("audio", "sample.ogg", Kind::Audio("audio/ogg")),
        ("pdf", "pages.pdf", Kind::Pdf),
    ];
    let mut cards = vec![];
    for (index, (kind, name, _)) in records.iter().enumerate() {
        let mut m = state["materials"][0].clone();
        m["id"] = json!(format!("aaaaaaaa-bbbb-cccc-dddd-{index:012}"));
        m["path"] = json!(f.source.with_file_name(name));
        m["name"] = json!(name);
        m["kind"] = json!(kind);
        m["mimeType"] = json!(mime(Path::new(name)));
        m["versions"] = json!([]);
        m["size"] = json!({"width":9000,"height":1});
        cards.push(m);
    }
    state["materials"] = json!(cards);
    state["remarks"] = json!([]);
    f.save(&state);
    let mut w = Workspace::default();
    f.run(&mut w).unwrap();
    assert_eq!((w.cards.len(), f.count()), (6, 0));
    for (card, (_, name, k)) in w.cards.iter().zip(records) {
        let m = card.material.as_ref().unwrap();
        assert_eq!(kind(&m.path), k);
        assert_eq!(card.wh, [2400., 150.]);
        assert_eq!(card.name, name);
        assert!(!m.path.exists() && m.rt.pending_open && !m.rt.active);
        assert!(card.session.is_none() && card.target.is_none() && card.options.initial.is_none());
    }
}

#[test]
fn imported_page_reference_and_latest_delivery_remain_private_and_readable() {
    let f = Fixture::new();
    let mut state = f.state(OLD);
    let mut pdf = f.state(b"%PDF-1.4\n%%EOF\n")["materials"][0].take();
    let other = "99999999-9999-9999-9999-999999999999";
    let job = "55555555-5555-5555-5555-555555555555";
    pdf["id"] = json!(other);
    pdf["path"] = json!(f.source.with_file_name("pages.pdf"));
    pdf["name"] = json!("pages.pdf");
    pdf["kind"] = json!("pdf");
    pdf["mimeType"] = json!("application/pdf");
    pdf["versions"][0]["mimeType"] = json!("application/pdf");
    state["materials"].as_array_mut().unwrap().push(pdf);
    let r = &mut state["remarks"][0];
    r["number"] = json!(734);
    r["status"] = json!("reported");
    r["handoffIds"] = json!([MARK, job]);
    r["reference"] =
        json!({"materialId":other,"versionId":VERSION,"anchor":{"kind":"page","page":4}});
    r["report"] = json!({"handoffId":job,"at":123,"note":"Проверьте строки"});
    state["handoffs"] = json!([{"id":job,"number":42,"provider":"codex","sessionId":"private-session",
        "resultsFolder":"never-import-results","delivery":{"state":"submitted","turnEndedAt":123}}]);
    f.save(&state);
    let mut w = Workspace::default();
    f.run(&mut w).unwrap();
    let index = f.profile.join("workspace-v2.json");
    w.save(&index).unwrap();
    let text = fs::read_to_string(&index).unwrap();
    assert!(!text.contains("private-session") && !text.contains("never-import-results"));
    let mut w = Workspace::load(&index).unwrap();
    let dest = w.cards[1].material.as_ref().unwrap();
    assert!(dest.versions[0].referenced);
    let source = w.cards[0].material.as_ref().unwrap();
    let r = &source.remarks[0];
    assert_eq!((r.number(0), r.status()), (734, "remarkStatusReported"));
    assert!(!source.handoff(1, None).contains("L1"));
    let d = r.extra.as_ref().unwrap();
    assert_eq!(d.report.as_deref(), Some("Проверьте строки"));
    let h = d.handoff.as_ref().unwrap();
    assert_eq!((h.number, h.provider.as_str()), (42, "Codex"));
    assert!(matches!(h.state, annotations::Delivery::Ended));
    let link = r.reference().unwrap();
    assert_eq!(link.name, "pages.pdf");
    assert!(link.label(1).contains("Remark on page 4"));
    assert_eq!(link.version, dest.versions[0].id);
    let source = w.cards[0].material.as_mut().unwrap();
    source.remarks[0].resolve(false);
    assert!(source.handoff(1, None).contains("pages.pdf"));
    let mut bad = state.clone();
    bad["remarks"][0]["reference"]["versionId"] = json!(MARK);
    f.save(&bad);
    let mut fresh = Workspace::default();
    f.run(&mut fresh).unwrap();
    assert!(
        fresh.cards[0].material.as_ref().unwrap().remarks[0]
            .reference()
            .is_none()
    );
    assert!(!fresh.cards[1].material.as_ref().unwrap().versions[0].referenced);
}

#[test]
fn mime_case_is_insensitive_and_rejected_cards_count_their_remarks() {
    assert!(valid_mime(&json!("Application/vnd.Example+JSON")));
    assert!(!valid_mime(&json!("text/a/b")));
    let f = Fixture::new();
    let mut state = f.state(OLD);
    state["materials"][0]["kind"] = json!("unknown");
    f.save(&state);
    let mut w = Workspace::default();
    let error = f.run(&mut w).unwrap_err();
    assert!(error.to_string().contains('2'), "{error}");
    assert!(w.cards.is_empty());
}
