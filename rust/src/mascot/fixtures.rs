//! Static test data only. No provider, profile, browser process or user artwork.
use super::{files::*, pipeline::Config, sprites::Build, *};
use image::{Rgba, RgbaImage};

fn frame(path: &Path, pixel: u8) {
    let img = RgbaImage::from_fn(64, 80, |x, y| {
        if x == 30 && y == 74 {
            Rgba([80, 100, 4, 4])
        } else if (16..48).contains(&x) && (12..65).contains(&y) {
            Rgba([pixel, 120, 240, 255])
        } else {
            Rgba([0; 4])
        }
    });
    img.save(path).unwrap()
}
fn fixture() -> (tempfile::TempDir, Config) {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("upload.png");
    frame(&source, 1);
    let root = projects::prepare(&source, &tmp.path().join("projects"), "Fixture").unwrap();
    let path = root.join("character.json");
    write(&path,br#"{"id":"fixture","name":"Fixture","frames_dir":"frames","plugin_dir":"plugin",
        "floor_frame":"stand","cols":2,"rows_per_sheet":1,"pad_bottom":0,"margin_x":40,
        "clips":{"idle":[["stand",0.45]],"wave":[["first",0.25],{"seq":[["peak",0.25]],"times":2}]},
        "deck":["wave"],"labels":{"wave":"Wave"},"required_phases":{"wave":[{"id":"raise","frames":["first"]},{"id":"peak","frames":["peak"]}]}}"#).unwrap();
    for (i, name) in ["stand", "first", "peak", "to-wave", "from-wave"]
        .iter()
        .enumerate()
    {
        frame(&root.join(format!("frames/{name}.png")), i as u8 + 1);
    }
    let cfg = Config::open(&path).unwrap();
    (tmp, cfg)
}

fn review_data(cfg: &Config) -> Value {
    pipeline::qa(cfg, None).unwrap();
    pipeline::qa(cfg, Some("Synthetic evidence in an isolated unit test.")).unwrap();
    sprites::build(cfg).unwrap();
    let build = Build::verify(cfg).unwrap();
    let mut annotations =
        json!({"limits":{"support_px":2,"landmark_px":100,"size_fraction":0.1},"frames":{}});
    for (name, source) in &build.sources {
        annotations["frames"][name] = json!({"source_sha256":source.sha256,
            "supports":[{"name":"feet","region":[16,50,48,70],"alpha_threshold":128,"grounded":true}],
            "landmarks":{"center":[32,35]},"sizes":{"width":32},"anatomy":"fixture","contact":"fixture","face":"fixture"});
    }
    report(&cfg.root.join("continuity.json"), &annotations).unwrap();
    let c = continuity::measure(cfg, &build).unwrap();
    let mut review = json!({"build_id":build.deck.build_id,"user_approved":true,"installation_approved":true,
        "phases":{"wave":{"raise":"fixture","peak":"fixture"}},"playback":{"wave":{"main_loops":2,"entrance":true,"exit":true,"note":"fixture"}},
        "continuity_manifest_sha256":c["manifest_sha256"],"continuity_report_sha256":digest(&cfg.root.join("continuity-report.json")).unwrap(),
        "continuity_decisions":{},"unresolved":[]});
    for check in [
        "source",
        "scale",
        "neighbors",
        "materials_contact",
        "effects",
        "main_loop",
        "boundaries",
        "browser",
    ] {
        review["checks"][check] = json!("synthetic");
        review["observations"][check] = json!({"mode":"observed_current_build","build_id":build.deck.build_id,"evidence":"synthetic"});
    }
    for (key, seq) in &cfg.clips {
        review["coverage"][key] =
            json!({"steps":(0..seq.len()).collect::<Vec<_>>(),"note":"fixture"});
    }
    report(&cfg.root.join("review.json"), &review).unwrap();
    review
}

#[test]
fn intake_and_orientation_preserve_both_originals() {
    let tmp = tempfile::tempdir().unwrap();
    let jpeg = tmp.path().join("source.jpeg");
    let img = image::RgbImage::from_fn(32, 48, |x, _| image::Rgb([x as u8 * 7, 0, 32]));
    let mut data = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut data)
        .encode_image(&img)
        .unwrap();
    // EXIF Orientation=6 in an otherwise unmodified synthetic JPEG.
    let exif=b"\xff\xe1\x00\x22Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
    data.splice(2..2, exif.iter().copied());
    write(&jpeg, &data).unwrap();
    let project = tmp.path().join("intake");
    let intake = files::prepare(&jpeg, &project).unwrap();
    assert_eq!(intake["dimensions"], json!([48, 32]));
    assert_eq!(intake["background_removal_required"], true);
    assert_eq!(
        fs::read(project.join("references/character.jpg")).unwrap(),
        data
    );
    assert_eq!(
        image::open(project.join("references/character.png"))
            .unwrap()
            .into_rgba8(),
        image::load_from_memory(&data)
            .unwrap()
            .rotate90()
            .into_rgba8()
    );
    assert!(files::prepare(&jpeg, &project).is_err());
    let fake = tmp.path().join("fake.jpg");
    write(&fake, b"not an image").unwrap();
    let dest = tmp.path().join("invalid");
    assert!(files::prepare(&fake, &dest).is_err());
    assert!(!dest.exists());
    let transparent = tmp.path().join("empty.png");
    RgbaImage::new(32, 32).save(&transparent).unwrap();
    assert!(source(&transparent).is_err());
    let png = tmp.path().join("input.png");
    frame(&png, 3);
    files::prepare(&png, &dest).unwrap();
    assert_eq!(
        digest(&png).unwrap(),
        digest(&dest.join("references/character.png")).unwrap()
    );
}

#[test]
fn qa_rejects_missing_empty_opaque_edge_wrong_size_and_changed_frames() {
    let (_tmp, c) = fixture();
    let target = c.frame("peak").unwrap();
    fs::remove_file(&target).unwrap();
    assert!(pipeline::qa(&c, None).unwrap_err().contains("peak"));
    assert_eq!(
        json_file(&c.frames.join("qa-report.json")).unwrap()["missing"],
        json!(["peak"])
    );
    RgbaImage::new(64, 80).save(&target).unwrap();
    assert!(pipeline::qa(&c, None).unwrap_err().contains("EMPTY"));
    RgbaImage::from_pixel(64, 32, Rgba([10; 4]))
        .save(&target)
        .unwrap();
    let error = pipeline::qa(&c, None).unwrap_err();
    for problem in ["SIZE", "EDGE", "BG"] {
        assert!(error.contains(problem))
    }
    let fixed = c.frames.join("peak-fixed.png");
    frame(&fixed, 3);
    let qa = pipeline::qa(&c, None).unwrap();
    assert_eq!(qa["frames"][2]["source"], "peak-fixed.png");
    assert_eq!(qa["frames"].as_array().unwrap().len(), 5);
    assert!(pipeline::qa(&c, Some("ok")).is_err());
    frame(&fixed, 4);
    assert!(pipeline::qa(&c, Some("Cannot approve a stale drawing.")).is_err());
}

#[test]
fn reserved_names_and_invalid_sequences_cannot_escape_or_expand_unboundedly() {
    let (_tmp, c) = fixture();
    let original = json_file(&c.path).unwrap();
    for (key, bad) in [
        ("id", json!("host")),
        ("frames_dir", json!("../frames")),
        ("plugin_dir", json!("/tmp")),
        ("plugin_dir", json!("frames")),
        ("clips", json!({"wave":[["../a",0.5]]})),
        ("clips", json!({"wave":[["first",0]]})),
        (
            "clips",
            json!({"wave":[{"seq":[["first",1]],"times":1000000}]}),
        ),
        (
            "clips",
            json!({"wave":[{"seq":[["first",1]],"times":true}]}),
        ),
        ("deck", json!(["unknown"])),
        ("ground_anchors", json!({"peak":2})),
        ("follow", json!({"wave":["unknown",0.5]})),
    ] {
        let mut v = original.clone();
        v[key] = bad;
        report(&c.path, &v).unwrap();
        assert!(Config::open(&c.path).is_err(), "{key}")
    }
}

#[test]
fn sprite_sheet_order_timing_alpha_and_export_round_trip() {
    let (tmp, c) = fixture();
    assert_eq!(c.names, ["stand", "first", "peak", "to-wave", "from-wave"]);
    let r = sprites::build(&c).unwrap();
    assert_eq!(
        r["clips"]["wave"],
        json!({"unique_drawings":2,"playback_steps":3,"seconds":0.75})
    );
    let b = Build::verify(&c).unwrap();
    assert_eq!(b.deck.clips["wave"], [(1, 0.25), (2, 0.25), (2, 0.25)]);
    assert_eq!(b.deck.sheets.len(), 3);
    assert_eq!(b.atlas(1).unwrap()[(30, 74)][3], 4);
    assert_eq!(b.atlas(1).unwrap()[(32, 64)], Rgba([3, 120, 240, 255]));
    assert_eq!(sprites::build(&c).unwrap()["build_id"], r["build_id"]);
    let zip = tmp.path().join("bundle.zip");
    sprites::export(&c.plugin.join("motion.json"), &zip).unwrap();
    assert!(sprites::export(&c.plugin.join("motion.json"), &zip).is_err());
    let p = sprites::import(&zip, tmp.path()).unwrap();
    assert_eq!(Deck::read(&p).unwrap().build_id, b.deck.build_id);
    assert_eq!(
        digest(&p.with_file_name("sprite-1.webp")).unwrap(),
        digest(&c.plugin.join("sprite-1.webp")).unwrap()
    );
    write(&c.plugin.join("unrelated.txt"), b"preserve").unwrap();
    assert!(sprites::build(&c).is_err());
    assert_eq!(
        fs::read(c.plugin.join("unrelated.txt")).unwrap(),
        b"preserve"
    );
}

#[test]
fn anchors_move_whole_drawing_and_require_boundary_decisions() {
    let (_tmp, c) = fixture();
    let mut v = json_file(&c.path).unwrap();
    v["ground_anchors"] = json!({"peak":69});
    v["floor_y"] = json!(64);
    v["cols"] = json!(100);
    v["rows_per_sheet"] = json!(100);
    report(&c.path, &v).unwrap();
    let c = Config::open(&c.path).unwrap();
    let mut review = review_data(&c);
    let report_data = json_file(&c.root.join("continuity-report.json")).unwrap();
    let support = &report_data["frames"]["peak"]["supports"]["feet"];
    assert_eq!(support["source_y"], 64);
    assert_eq!(support["built_y"], 59);
    let flags = report_data["flags"].as_array().unwrap();
    assert!(flags.iter().any(|f| f["kind"] == "support"));
    assert!(review::finalize(&c, false, false, true).is_err());
    for f in flags {
        review["continuity_decisions"][f["id"].as_str().unwrap()] = json!("synthetic fixture");
    }
    report(&c.root.join("review.json"), &review).unwrap();
    review::finalize(&c, false, false, true).unwrap();
    v["ground_anchors"] = json!({"peak":0});
    report(&c.path, &v).unwrap();
    assert!(sprites::build(&Config::open(&c.path).unwrap()).is_err());
    v["airborne"] = json!(["peak"]);
    report(&c.path, &v).unwrap();
    assert_eq!(
        sprites::build(&Config::open(&c.path).unwrap()).unwrap()["placement"]["frames"]["peak"]["shift_y"],
        0
    );
}

#[test]
fn build_review_and_install_approvals_are_independent() {
    let (_tmp, c) = fixture();
    let review = review_data(&c);
    let out = c.root.join("mascot-result.json");
    assert_eq!(
        review::finalize(&c, false, false, true).unwrap()["status"],
        "reviewed"
    );
    assert!(!out.exists());
    let no_install = review::finalize(&c, false, false, false).unwrap();
    assert!(projects::install(&c.root, &no_install).is_err());
    for (key, v) in [
        ("/build_id", json!("other")),
        ("/installation_approved", json!(false)),
        ("/user_approved", json!(false)),
        ("/phases/wave/peak", Value::Null),
        ("/coverage/wave/steps", json!([0, 1])),
        ("/playback/wave/main_loops", json!(1)),
        ("/playback/wave/exit", json!(false)),
        ("/observations/scale/build_id", json!("other")),
        ("/observations/browser/evidence", Value::Null),
        ("/unresolved", json!(["missing"])),
        ("/continuity_report_sha256", json!("other")),
    ] {
        let mut changed = review.clone();
        *changed.pointer_mut(key).unwrap() = v;
        report(&c.root.join("review.json"), &changed).unwrap();
        assert!(review::finalize(&c, false, true, false).is_err(), "{key}");
        assert_eq!(json_file(&out).unwrap(), no_install);
    }
    report(&c.root.join("review.json"), &review).unwrap();
    let final_result = review::finalize(&c, false, true, false).unwrap();
    assert_eq!(final_result["status"], "ready_for_host");
    assert_eq!(final_result["actions"], json!(["wave"]));
    let mut changed = final_result.clone();
    changed["pluginDirectory"] = json!(c.root);
    report(&out, &changed).unwrap();
    assert!(projects::install(&c.root, &changed).is_err());
    assert!(projects::install(&c.root, &final_result).is_err());
    report(&out, &final_result).unwrap();
    frame(&c.frame("peak").unwrap(), 64);
    assert!(projects::install(&c.root, &final_result).is_err());
}

#[test]
fn draft_carries_full_plan_deferred_phases_and_limitations() {
    let (_tmp, c) = fixture();
    let mut draft = review_data(&c);
    let plan_path = c.root.join("character-full-plan.json");
    let mut full = json_file(&c.path).unwrap();
    full["required_phases"]["wave"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"later"}));
    report(&plan_path, &full).unwrap();
    draft["full_plan_sha256"] = json!(digest(&plan_path).unwrap());
    report(&c.root.join("review.json"), &draft).unwrap();
    assert!(review::finalize(&c, false, true, true).is_err());
    draft["user_approved"] = json!(false);
    draft["draft_approved"] = json!(true);
    draft["deferred_phases"] = json!(["wave/later"]);
    draft["unresolved"] = json!(["browser"]);
    draft["observations"]["browser"]["mode"] = json!("unverified");
    draft["limitations"] = json!(["wave/later"]);
    let path = c.root.join("draft-review.json");
    report(&path, &draft).unwrap();
    assert!(review::finalize(&c, true, true, true).is_err());
    draft["limitations"] = json!(["wave/later", "browser"]);
    report(&path, &draft).unwrap();
    let r = review::finalize(&c, true, true, false).unwrap();
    assert_eq!(r["delivery"], "draft");
    assert_eq!(r["limitations"], draft["limitations"]);
    projects::install(&c.root, &r).unwrap();
    draft["user_approved"] = json!(true);
    report(&path, &draft).unwrap();
    assert!(review::finalize(&c, true, true, true).is_err());
}

#[test]
fn installation_retries_preserve_old_revision_and_card_geometry() {
    let (_tmp, c) = fixture();
    let mut list = Vec::new();
    review_data(&c);
    let request = review::finalize(&c, false, true, false).unwrap();
    let installed = projects::install(&c.root, &request).unwrap();
    projects::register(&mut list, &c.root, installed.clone(), &request).unwrap();
    let old = Deck::read(&installed).unwrap().build_id;
    list[0].xy = [31., 64.];
    list[0].height = 170.;
    assert_eq!(projects::record(&c.root).unwrap()["installedBuildId"], old);
    frame(&c.frame("peak").unwrap(), 27);
    assert!(projects::install(&c.root, &request).is_err());
    projects::failure(&c.root, "verification", "stale").unwrap();
    assert_eq!(projects::record(&c.root).unwrap()["status"], "ready");
    assert!(
        fs::read_to_string(c.root.join("installation-error.log"))
            .unwrap()
            .contains("stale")
    );
    review_data(&c);
    let request = review::finalize(&c, false, true, false).unwrap();
    let next = projects::install(&c.root, &request).unwrap();
    projects::register(&mut list, &c.root, next, &request).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].xy, [31., 64.]);
    assert_eq!(list[0].height, 170.);
    assert_ne!(Deck::read(&list[0].path).unwrap().build_id, old);
    assert_eq!(Deck::read(&installed).unwrap().build_id, old);
    assert!(projects::record(&c.root).unwrap()["error"].is_null());
}

#[test]
fn cli_parse_and_legacy_assignment_are_data_only() {
    let (tmp, c) = fixture();
    let run = |cmd: &str| command::run(&[cmd.into(), c.path.as_os_str().to_owned()]);
    assert!(run("unknown").is_err());
    run("qa").unwrap();
    run("build").unwrap();
    let p = c.plugin.join("frames.js");
    let raw = fs::read_to_string(c.plugin.join("motion.json")).unwrap();
    write(&p, format!("window.SPRITE = {raw};\n").as_bytes()).unwrap();
    assert_eq!(Deck::read(&p).unwrap().frame_names, c.names);
    for code in [
        format!("window.SPRITE = {raw}; other();"),
        format!("doWork({raw})"),
        format!("window.SPRITE = {raw}"),
    ] {
        write(&p, code.as_bytes()).unwrap();
        assert!(Deck::read(&p).is_err());
    }
    let prompt = projects::prompt(&tmp.path().join("executable"));
    assert!(prompt.contains("WORKFLOW.md") && prompt.contains("separate consent"));
    assert!(!prompt.contains("yolo") && !prompt.contains("bypass"));
}

#[cfg(unix)]
#[test]
fn never_follow_linked_sources_outputs_or_project_directories() {
    use std::os::unix::fs::symlink;
    let (tmp, c) = fixture();
    let outside = tmp.path().join("other");
    write(&outside, b"keep").unwrap();
    symlink(&outside, c.frames.join("qa-report.json")).unwrap();
    assert!(pipeline::qa(&c, None).is_err());
    symlink(&outside, c.root.join("installation-error.log")).unwrap();
    assert!(projects::failure(&c.root, "test", "test").is_err());
    symlink(tmp.path(), &c.plugin).unwrap();
    assert!(Config::open(&c.path).is_err());
    assert!(sprites::build(&c).is_err());
    symlink(c.frame("peak").unwrap(), c.frames.join("peak-fixed.png")).unwrap();
    assert!(c.frame("peak").is_err());
    assert_eq!(fs::read(&outside).unwrap(), b"keep");
}

#[test]
fn loopback_preview_serves_only_selected_drawings_and_checked_routes() {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    let (_tmp, c) = fixture();
    review_data(&c);
    let server = preview::Preview::start(&c.root).unwrap();
    let (host, key) = server
        .url
        .strip_prefix("http://")
        .unwrap()
        .split_once("/?session=")
        .unwrap();
    assert!(host.starts_with("127.0.0.1:") && key.len() == 64);
    let call = |method: &str, path: &str, key: &str, header: &str| {
        let mut stream = TcpStream::connect(host).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            stream,
            "{method} {path}?session={key} HTTP/1.0\r\nHost: {header}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        let end = bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let header = String::from_utf8_lossy(&bytes[..end]).into_owned();
        (header, bytes.split_off(end + 4))
    };
    let get = |path: &str| {
        let (h, data) = call("GET", path, key, host);
        assert!(h.contains(" 200 "), "{path} · {h}");
        assert!(
            h.contains("no-store") && h.contains("no-referrer") && h.contains("default-src 'none'")
        );
        data
    };
    let state: Value = serde_json::from_slice(&get("/state")).unwrap();
    assert_eq!(
        state["build"],
        json_file(&c.root.join("build-report.json")).unwrap()["build_id"]
    );
    assert_eq!(state["actions"][0]["label"], "Wave");
    assert_eq!(
        state["review"]["continuity"]["frames"]["peak"]["supports"]["feet"]["built_y"],
        64
    );
    let page = String::from_utf8(get("/")).unwrap();
    assert!(page.contains("Mascot workbench") && !page.contains("<script"));
    assert!(
        String::from_utf8(get("/play/1"))
            .unwrap()
            .contains("wave:in")
    );
    assert!(
        String::from_utf8(get("/inspect/1/3"))
            .unwrap()
            .contains("peak.png")
    );
    assert_eq!(
        get("/atlas/1"),
        fs::read(c.plugin.join("sprite-1.webp")).unwrap()
    );
    assert_eq!(
        get("/references/character.png"),
        fs::read(c.root.join("references/character.png")).unwrap()
    );
    for path in [
        "/character.json",
        "/plugin/",
        "/frames/../character.json",
        "/frames/%2e%2e/image.png",
        "/frames/qa-report.json",
        "/review.json",
        "/atlas/99",
        "/inspect/1/999",
        "/frames/missing.png",
    ] {
        assert!(call("GET", path, key, host).0.contains(" 404 "), "{path}")
    }
    assert!(call("GET", "/", "bad", host).0.contains(" 404 "));
    assert!(call("HEAD", "/state", key, host).0.contains(" 405 "));
    assert!(
        call("GET", "/state", key, "not-local.invalid")
            .0
            .contains(" 403 ")
    );
    assert!(
        call(
            "GET",
            "/state",
            key,
            &format!("{host}\r\nOrigin: https://foreign.invalid")
        )
        .0
        .contains(" 403 ")
    );
    assert!(
        call(
            "GET",
            "/state",
            key,
            &format!("{host}\r\nSec-Fetch-Site: cross-site")
        )
        .0
        .contains(" 403 ")
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(c.frame("stand").unwrap(), c.frames.join("link.png")).unwrap();
        assert!(
            call("GET", "/frames/link.png", key, host)
                .0
                .contains(" 404 ")
        );
    }
}
#[test]
#[ignore = "requires the original v2.2.2 mascot plugin template"]
fn original_player_export_is_loadable_and_refuses_a_modified_template() {
    let template = PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap())
        .join("mascot-pipeline/templates/plugin");
    let (tmp, cfg) = fixture();
    let args = |path: &Path| {
        [
            "build".into(),
            cfg.path.as_os_str().to_owned(),
            "--template".into(),
            path.as_os_str().to_owned(),
        ]
    };
    let result = command::run(&args(&template)).unwrap();
    let plugin = crate::manifest::check(&cfg.plugin).unwrap();
    assert_eq!(plugin["id"], "fixture");
    assert_eq!(plugin["permissions"], json!([]));
    let card = &plugin["contributions"][0];
    assert_eq!(card["title"], "Fixture");
    assert_eq!(card["entry"], "index.html");
    let deck = Deck::read(&cfg.plugin.join("frames.js")).unwrap();
    assert_eq!(deck.build_id, result["build_id"]);
    let restored = Build::verify(&cfg).unwrap().install(tmp.path()).unwrap();
    assert_eq!(Deck::read(&restored).unwrap().clips, deck.clips);
    assert!(!restored.with_file_name("player.js").exists());
    for file in ["index.html", "player.js", "canvastty.plugin.json"] {
        fs::copy(template.join(file), tmp.path().join(file)).unwrap();
    }
    fs::write(tmp.path().join("player.js"), "unexpected code").unwrap();
    assert!(command::run(&args(tmp.path())).is_err());
    assert_eq!(Build::verify(&cfg).unwrap().report, result);
}

#[test]
#[ignore = "requires original mascot fixtures"]
fn original_placement_regression() {
    let root = PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap())
        .join("mascot-pipeline/examples");
    let case = json_file(&root.join("placement-regression/case.json")).unwrap();
    let [cw, ch] = serde_json::from_value::<[u32; 2]>(case["cell"].clone()).unwrap();
    let cols = case["cols"].as_u64().unwrap() as u32;
    for (kind, file) in [
        ("aligned", "motion-library/set-c/atlas-0.webp"),
        ("unaligned", "placement-regression/unaligned.webp"),
    ] {
        let source = root.join(file);
        assert_eq!(digest(&source).unwrap(), case[format!("{kind}_sha256")]);
        let atlas = image::open(&source).unwrap().into_rgba8();
        let rows = case["regions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let i = r["index"].as_u64().unwrap() as u32;
                let cell =
                    image::imageops::crop_imm(&atlas, (i % cols) * cw, (i / cols) * ch, cw, ch)
                        .to_image();
                let region =
                    serde_json::from_value::<[u32; 4]>(r[format!("{kind}_region")].clone())
                        .unwrap();
                continuity::support(
                    &cell,
                    region,
                    case["alpha_threshold"].as_u64().unwrap() as u8,
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        let (min, max) = (*rows.iter().min().unwrap(), *rows.iter().max().unwrap());
        println!("{kind} · {min}–{max} px");
        if kind == "aligned" {
            assert!((max - min) as u64 <= case["aligned_max_range_px"].as_u64().unwrap());
        } else {
            assert!((max - min) as u64 >= case["unaligned_min_range_px"].as_u64().unwrap());
        }
    }
}

#[test]
fn changed_native_atlas_or_table_cannot_reuse_the_same_approval_id() {
    let (_tmp, c) = fixture();
    let mut build = sprites::build(&c).unwrap();
    let path = c.plugin.join("motion.json");
    let mut deck = json_file(&path).unwrap();
    deck["labels"]["wave"] = json!("Changed");
    report(&path, &deck).unwrap();
    build["files"]["motion.json"] = json!(digest(&path).unwrap());
    report(&c.root.join("build-report.json"), &build).unwrap();
    assert!(Build::verify(&c).is_err());
}

#[test]
fn original_static_package_imports_only_data_and_ignores_executable_files() {
    let (_tmp, c) = fixture();
    let mut build = sprites::build(&c).unwrap();
    let data = fs::read_to_string(c.plugin.join("motion.json")).unwrap();
    fs::remove_file(c.plugin.join("motion.json")).unwrap();
    write(
        &c.plugin.join("frames.js"),
        format!("window.SPRITE = {data};\n").as_bytes(),
    )
    .unwrap();
    for name in ["player.js", "index.html"] {
        write(&c.plugin.join(name), b"opaque test data").unwrap();
    }
    let mut manifest = json!({"id":"fixture","permissions":[],"contributions":[{"kind":"canvas-app","entry":"index.html"}]});
    for allowed in [true, false] {
        if !allowed {
            manifest["permissions"] = json!(["terminal"]);
        }
        report(&c.plugin.join("canvastty.plugin.json"), &manifest).unwrap();
        build["files"] = json!({});
        for entry in fs::read_dir(&c.plugin).unwrap() {
            let path = entry.unwrap().path();
            build["files"][path.file_name().unwrap().to_str().unwrap()] =
                json!(digest(&path).unwrap());
        }
        report(&c.root.join("build-report.json"), &build).unwrap();
        if allowed {
            let path = Build::verify(&c).unwrap().install(&c.root).unwrap();
            assert_eq!(Deck::read(&path).unwrap().frame_names, c.names);
            for name in [
                "frames.js",
                "player.js",
                "index.html",
                "canvastty.plugin.json",
            ] {
                assert!(!path.with_file_name(name).exists());
            }
        } else {
            assert!(Build::verify(&c).is_err());
        }
    }
}

#[test]
fn workbench_opens_private_project_without_a_session_or_an_automatic_install() {
    let (_tmp, c) = fixture();
    review_data(&c);
    let approval = review::finalize(&c, false, true, false).unwrap();
    let mut desk = workbench::Desk::default();
    desk.root = c.root.parent().unwrap().to_owned();
    let projects = projects::list(&desk.root);
    assert_eq!(projects.len(), 1);
    desk.open(projects[0].0.clone());
    let context = Context::default();
    let mut fonts = FontDefinitions::default();
    fonts.families.insert(
        FontFamily::Name("sans-bold".into()),
        fonts.families[&FontFamily::Proportional].clone(),
    );
    context.set_fonts(fonts);
    for l in 0..=1 {
        let output = context.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                assert!(desk.show(ui, l, Color32::BLUE).is_none());
            });
        });
        assert!(!output.shapes.is_empty());
        assert!(desk.open_tab.is_none());
        assert!(desk.message.is_empty());
        assert!(!desk.poll(&mut Vec::new()));
    }
    assert_eq!(projects::record(&c.root).unwrap()["status"], "creating");
    assert_eq!(
        json_file(&c.root.join("mascot-result.json")).unwrap(),
        approval
    );
}

// All input cells are the same static colour with a transparent gutter. The
// tests check only container structure, timing, sizes, and byte preservation.
fn color_fixture() -> (tempfile::TempDir, Config) {
    let tmp = tempfile::tempdir().unwrap();
    let frames = tmp.path().join("frames");
    fs::create_dir(&frames).unwrap();
    let flat = RgbaImage::from_fn(64, 80, |x, y| {
        Rgba([
            50,
            100,
            200,
            if (3..61).contains(&x) && (3..77).contains(&y) {
                180
            } else {
                0
            },
        ])
    });
    for name in ["hold", "a", "b", "to-demo", "from-demo"] {
        flat.save(frames.join(format!("{name}.png"))).unwrap();
    }
    let path = tmp.path().join("character.json");
    write(
        &path,
        br#"{"id":"color","name":"Color","frames_dir":"frames","plugin_dir":"plugin",
        "floor_frame":"hold","cols":2,"rows_per_sheet":1,"pad_bottom":0,"margin_x":40,
        "clips":{"idle":[["hold",0.45]],"demo":[["a",0.25],["b",0.25],["b",0.25]]},
        "deck":["demo"]}"#,
    )
    .unwrap();
    let c = Config::open(&path).unwrap();
    sprites::build(&c).unwrap();
    (tmp, c)
}
#[test]
fn webp_container_is_lossless_with_full_frame_replacement_and_exact_step_delays() {
    let (_tmp, c) = color_fixture();
    let result = command::run(&[
        "preview".into(),
        c.path.clone().into_os_string(),
        "--action".into(),
        "demo".into(),
        "--height".into(),
        "80".into(),
    ])
    .unwrap();
    let path = c.root.join("previews/demo.webp");
    let bytes = fs::read(&path).unwrap();
    let (mime, mut file) = preview::export_file(&c.root, "demo.webp").unwrap();
    assert_eq!(mime, "image/webp");
    let mut served = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut served).unwrap();
    assert_eq!(served, bytes);
    assert_eq!(
        preview::export_file(&c.root, "demo-sheet.png").unwrap().0,
        "image/png"
    );
    assert!(preview::export_file(&c.root, "../demo.webp").is_err());
    assert!(preview::export_file(&c.root, "hidden.webp").is_err());
    let mut header = image_webp::WebPDecoder::new(std::io::Cursor::new(&bytes)).unwrap();
    assert!(header.is_animated() && header.has_alpha() && !header.is_lossy());
    assert_eq!(header.dimensions(), (64, 80));
    assert_eq!(header.loop_count(), image_webp::LoopCount::Forever);
    assert_eq!(header.num_frames(), 10);
    assert_eq!(header.loop_duration(), 2760);
    assert_eq!(result["steps"], 10);
    assert_eq!(result["duration_ms"], 2760);
    assert_eq!(result["unique_drawings"], 4);
    let size = |data: &[u8]| u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
    assert_eq!(size(&bytes[4..]) + 8, bytes.len());
    let mut at = 44;
    let mut previous = None;
    for ms in [450, 180, 250, 250, 250, 250, 250, 250, 180, 450] {
        assert_eq!(&bytes[at..at + 4], b"ANMF");
        let len = size(&bytes[at + 4..]);
        assert!(len.is_multiple_of(2));
        assert_eq!(size(&bytes[at + 20..]) & 0xff_ffff, ms);
        assert_eq!(bytes[at + 23], 2);
        let packet = &bytes[at + 24..at + 8 + len];
        assert_eq!(&packet[..4], b"VP8L");
        assert_eq!(packet.len(), 8 + size(&packet[4..]).next_multiple_of(2));
        if let Some(old) = previous {
            assert_eq!(packet, old)
        }
        previous = Some(packet);
        at += 8 + len;
    }
    assert_eq!(at, bytes.len());
    assert_eq!(
        image::image_dimensions(c.root.join("previews/demo-sheet.png")).unwrap(),
        (6 * 64, 36 + 2 * (80 + 66))
    );
    let once = exports::preview(&c, "demo", 1, 80).unwrap();
    assert_eq!(once["duration_ms"], 2010);
    assert_eq!(once["steps"], 7);
    std::io::Seek::rewind(&mut file).unwrap();
    served.clear();
    std::io::Read::read_to_end(&mut file, &mut served).unwrap();
    assert_eq!(
        served, bytes,
        "a response already in flight must stay readable"
    );
    assert_ne!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn qa_and_motion_library_contacts_have_expected_dimensions_and_metadata() {
    let (_tmp, c) = color_fixture();
    pipeline::qa(&c, None).unwrap();
    assert_eq!(
        image::image_dimensions(c.frames.join("qa-sheet.png")).unwrap(),
        (50, 13)
    );
    let destination = c.root.join("reference");
    let run = || {
        command::run(&[
            "reference".into(),
            "--set".into(),
            c.plugin.clone().into_os_string(),
            "--action".into(),
            "demo".into(),
            "--output".into(),
            destination.clone().into_os_string(),
        ])
    };
    let result = run().unwrap();
    assert_eq!(result["steps"], 3);
    assert_eq!(result["unique_drawings"], 2);
    assert_eq!(
        json_file(&destination.join("timing.json")).unwrap(),
        json!([[1, 0.25], [2, 0.25], [2, 0.25]])
    );
    assert_eq!(
        image::image_dimensions(destination.join("sequence.jpg")).unwrap(),
        (192, 80)
    );
    assert_eq!(
        image::image_dimensions(destination.join("frame-001.png")).unwrap(),
        (64, 80)
    );
    assert_eq!(
        digest(&destination.join("frame-001.png")).unwrap(),
        digest(&destination.join("frame-002.png")).unwrap()
    );
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 4);
    assert!(run().is_err());
    let entry = exports::reference(
        &c.plugin.join("motion.json"),
        "demo:in",
        &c.root.join("entry"),
    )
    .unwrap();
    assert_eq!(entry["steps"], 1);
}

#[test]
fn export_refuses_unsafe_or_stale_builds_before_creating_outputs() {
    let (_tmp, c) = color_fixture();
    for (action, cycles, height) in [
        ("demo", 0, 80),
        ("demo", 1, 31),
        ("../demo", 1, 80),
        ("idle", 1, 80),
        ("demo:in", 1, 80),
        ("demo", usize::MAX, 80),
    ] {
        assert!(exports::preview(&c, action, cycles, height).is_err());
    }
    assert!(!c.root.join("previews").exists());
    let config = c.path.clone().into_os_string();
    assert!(
        command::run(&[
            "preview".into(),
            config,
            "--action".into(),
            "demo".into(),
            "--cycles".into(),
            "-1".into()
        ])
        .is_err()
    );
    write(&c.plugin.join("sprite-0.webp"), b"changed").unwrap();
    assert!(exports::preview(&c, "demo", 2, 80).is_err());
    assert!(!c.root.join("previews").exists());
}

#[cfg(unix)]
#[test]
fn no_export_follows_a_symlinked_preview_or_qa_path() {
    use std::os::unix::fs::symlink;
    let (_tmp, c) = color_fixture();
    let private = c.root.join("unrelated");
    write(&private, b"keep").unwrap();
    symlink(&private, c.frames.join("qa-sheet.png")).unwrap();
    assert!(pipeline::qa(&c, None).is_err());
    let dir = c.root.join("previews");
    fs::create_dir(&dir).unwrap();
    symlink(&private, dir.join("demo.webp")).unwrap();
    assert!(exports::preview(&c, "demo", 2, 80).is_err());
    assert_eq!(fs::read(private).unwrap(), b"keep");
    assert!(!dir.join("demo-sheet.png").exists());
}
