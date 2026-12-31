use super::css::{ATTENTION, BUTTON_FOCUS, BUTTON_HOVER, Fill, HOVER, Part, SELECTED, Tint};
use super::*;

const SAMPLE: &str = r#"
 /* Local author note */
 .terminal-card {
    border:3px solid transparent; border-radius:7px;
    background:linear-gradient(var(--terminal-background, #202430), var(--terminal-background, #202430)) padding-box,
        repeating-linear-gradient(135deg,#f90 0 1px,#fa7 1px 3px,#123 3px 6px) border-box;
    box-shadow:inset 0 1px #fff5,0 0 0 1px #332,0 14px 28px #000a;
 }
 .terminal-card .terminal-card__header {
    color: #fc8;
    background: repeating-linear-gradient(90deg,#fff0c514 0 1px,transparent 1px 11px) top left / 100% 2px no-repeat,
        repeating-linear-gradient(90deg,#d4ad6c 0 1px, transparent 1px 9px) bottom left / 100% 3px no-repeat,
        linear-gradient(180deg,#765 0,#242624 35%,#111 100%);
 }
 .terminal-card .terminal-card__surface {border-top:1px solid #abc;box-shadow:inset 0 1px #000;}
 .terminal-card .terminal-card__actions button {
    border:1px solid #444; border-radius:4px; color:gold;
    background:linear-gradient(145deg,#543 0,#332 42%,#111 100%);
 }
 .terminal-card .terminal-card__actions button:hover { color:teal; border-color:orange; }
 .terminal-card .terminal-card__actions button:focus-visible {outline:2px solid #ffe3a2; outline-offset:1px;}
 .terminal-card:is(:focus-within, .terminal-card--selected) {
    outline:2px solid #f3d28e;outline-offset:3px;box-shadow:0 0 0 1px #000,0 0 0 5px #abc;
 }
 .terminal-card.terminal-card--attention { border-color:red; }
 .terminal-card:hover { --a:rgb(20, 40, 50); color:var(--a); }
"#;
fn write(root: &Path, name: &str, css: &str) -> PathBuf {
    let folder = root.join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("manifest.json"),
        json!({
            "schemaVersion":1,"kind":"terminal-border","id":name,"name":"  Demo  "
        })
        .to_string(),
    )
    .unwrap();
    fs::write(folder.join("skin.css"), css).unwrap();
    folder
}

#[test]
fn custom_properties_follow_selector_state_inheritance_and_source_priority() {
    let source = "
      .terminal-card { --tone: #235; color:var(--tone); }
      .terminal-card:hover { --tone: #e80; }
      .terminal-card .terminal-card__header { --tone: #5aa; color:var(--tone); }
      .terminal-card .terminal-card__surface { border-color:var(--tone); }
      .terminal-card .terminal-card__actions button { color:var(--tone); }
      .terminal-card .terminal-card__actions button:focus-visible { --tone: #fff; }
    ";
    let (sheet, _) = css::parse(source, "ink").unwrap();
    let tint = |hex| Some(Tint::Fixed(rgb(hex)));
    assert_eq!(sheet.resolve(Part::Card, HOVER).color, tint(0xee8800));
    assert_eq!(sheet.resolve(Part::Card, 0).color, tint(0x223355));
    assert_eq!(sheet.resolve(Part::Header, HOVER).color, tint(0x55aaaa));
    assert_eq!(
        sheet.resolve(Part::Surface, 0).edges[0].color,
        tint(0x223355)
    );
    assert_eq!(
        sheet.resolve(Part::Surface, HOVER).edges[0].color,
        tint(0xee8800)
    );
    assert_eq!(sheet.resolve(Part::Button, 0).color, tint(0x55aaaa));
    assert_eq!(
        sheet.resolve(Part::Button, BUTTON_FOCUS).color,
        tint(0xffffff)
    );
}

#[test]
fn typed_variables_accept_forward_references_fallbacks_and_bounded_calc() {
    let source = "
      .terminal-card{border:calc(2 * var(--unit) + 1px) solid var(--Tint); --alias:var(--later); --unit:2px;
        --Tint:var(--missing,var(--alias)); --later:#543; --tint:#b35;
        box-shadow:0 calc(var(--unit) / 2) 8px var(--tint); opacity:calc(1 - .25);}
      .terminal-card.terminal-card--selected{--unit:4px;--later:#a10}
      .terminal-card:where(:focus-within,.terminal-card--selected){--unit:1px}
    ";
    let (sheet, _) = css::parse(source, "ink").unwrap();
    let base = sheet.resolve(Part::Card, 0);
    assert_eq!(base.edges[0].width, Some(5.));
    assert_eq!(base.edges[0].color, Some(Tint::Fixed(rgb(0x554433))));
    assert_eq!(base.shadows.as_ref().unwrap()[0].displacement, vec2(0., 1.));
    assert_eq!(
        base.shadows.as_ref().unwrap()[0].color,
        Tint::Fixed(rgb(0xbb3355))
    );
    assert_eq!(base.opacity, Some(0.75));
    let active = sheet.resolve(Part::Card, SELECTED);
    assert_eq!(active.edges[0].width, Some(9.));
    assert_eq!(active.edges[0].color, Some(Tint::Fixed(rgb(0xaa1100))));
    for body in [
        "--a:var(--a);color:var(--a)",
        "--a:var(--b);--b:var(--a);color:var(--b)",
        "--a:red; color:var(--a,url(evil))",
        "--x:var(--none,expression(test))",
        "border:calc(2px / 0) solid red",
        "border:calc(2px * 3px) solid red",
        "border:calc(12px * 10) solid red",
        "opacity:calc(1px + 0.1)",
    ] {
        assert!(
            css::parse(&format!(".terminal-card {{{body}}}"), "ink").is_err(),
            "{body}"
        );
    }
}

#[test]
fn surface_border_reserves_grid_space_at_zoom_and_in_fullscreen() {
    let (sheet, _) = css::parse(
        ".terminal-card .terminal-card__surface {
            border: 5px solid transparent;
            border-width: 2px 3px 4px 1px;
            border-image: linear-gradient(to right, red, blue) 1;
        }",
        "line",
    )
    .unwrap();
    let card = Rect::from_min_size(Pos2::ZERO, vec2(300., 200.));
    let frame = Frame::new(&sheet, 2., false, false, false);
    let header = frame.header_bounds(card.with_max_y(40.));
    assert_eq!(
        frame.content(card, header),
        Rect::from_min_max(pos2(4., 46.), pos2(292., 190.))
    );
    assert_eq!(
        frame.content(card, card.with_max_y(0.)),
        Rect::from_min_max(pos2(2., 4.), pos2(294., 192.))
    );
}

#[test]
fn border_lists_map_clockwise_and_outline_styles_draw_visible_geometry() {
    let (sheet, _) = css::parse(
        "
      .terminal-card {
        border-width: 2px 5px 3px;
        border-color: red cyan green;
        border-style: dashed solid dotted double;
        border-radius: 10px 3px 8px 1px;
        outline: 3px dotted gold;
      }
      .terminal-card:hover {border-bottom: none;}
      .terminal-card.terminal-card--selected { border: 3px double red; }
    ",
        "line",
    )
    .unwrap();
    let style = sheet.resolve(Part::Card, 0);
    assert_eq!(
        style.edges.map(|e| e.width),
        [Some(2.), Some(5.), Some(3.), Some(5.)]
    );
    assert_eq!(style.edges[3].color, Some(Tint::Fixed(rgb(0x00ffff))));
    let rect = Rect::from_min_size(pos2(12., 12.), vec2(256., 132.));
    let frame = Frame::new(&sheet, 1., false, false, false);
    let header = frame.header_bounds(rect.with_max_y(rect.top() + 28.));
    assert_eq!(header, Rect::from_min_max(pos2(17., 14.), pos2(263., 42.)));
    assert_eq!(frame.content(rect, header).bottom(), 141.);
    assert_eq!(
        Frame::new(&sheet, 1., false, true, false)
            .content(rect, header)
            .bottom(),
        144.
    );
    let ctx = Context::default();
    let result = ctx.run(RawInput::default(), |ctx| {
        frame.edge(&ctx.layer_painter(LayerId::background()), rect)
    });
    assert!(
        result
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, Shape::Circle(_)))
            .count()
            > 15
    );
    assert!(
        result
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, Shape::LineSegment { .. } | Shape::Path(_)))
            .count()
            > 10
    );
    for bad in [
        "border-width: 1px 2px 3px 4px 5px",
        "border-style:blink",
        "border-right-style:dashed solid",
        "border-radius:1px -2px",
    ] {
        assert!(
            css::parse(&format!(".terminal-card{{{bad}}}"), "line").is_err(),
            "{bad}"
        );
    }
}

#[test]
fn a_color_under_a_gradient_and_an_independent_image_border_survive_the_cascade() {
    let (sheet,_) = css::parse("
       .terminal-card { background-color:#010203; background-image: linear-gradient(to right, transparent, gold);
           border: 5px solid transparent; border-image:linear-gradient(to right,red,blue) 1; }
       .terminal-card:hover { background-image:none; border-image-source:none; }
    ","glass").unwrap();
    let area = Rect::from_min_size(pos2(10., 20.), vec2(240., 130.));
    let ctx = Context::default();
    for hover in [false, true] {
        let frame = Frame::new(&sheet, 1., false, hover, false);
        let out = ctx.run(RawInput::default(), |ctx| {
            let p = ctx.layer_painter(LayerId::background());
            frame.background(&p, area, area.with_max_y(50.), Color32::BLACK);
            frame.edge(&p, area);
        });
        let meshes = out
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, Shape::Mesh(_)))
            .collect::<Vec<_>>();
        let strips = meshes
            .iter()
            .filter(|s| !s.clip_rect.contains(area.center()))
            .count();
        assert_eq!(strips, if hover { 0 } else { 4 });
        assert!(
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape,Shape::Rect(r) if r.fill==rgb(0x010203)))
        );
    }
}

#[test]
fn ids_scopes_and_unsafe_inputs_fail_closed() {
    for s in [
        "custom:",
        "custom:-a",
        "custom:UPPER",
        "custom:a--b",
        "custom:a-",
        "custom:../x",
        "custom:other/dir",
        "custom:тема",
        "classic",
    ] {
        assert!(!valid(s));
    }
    assert!(valid("custom:a-b9"));
    assert!(valid(&format!("custom:{}", "a".repeat(48))));
    assert!(!valid(&format!("custom:{}", "a".repeat(49))));
    assert_eq!(fallback("custom:removed"), "classic");
    assert_eq!(fallback("cyber"), "cyber");
    for input in [
        "",
        "/* comment */",
        "/* .terminal-card {color:red;}",
        "body {color:red}",
        ".terminal-card + body { color:blue }",
        ".terminal-card || td { color:red }",
        ".terminal-card, :global(div){color:red}",
        ".terminal-card {color:red!important}",
        ".terminal-card > .terminal-card__surface {position:fixed}",
        ".terminal-card {background:url(https://example.invalid)}",
        ".terminal-card {background:u/**/rl(file:///tmp/logo)}",
        ".terminal-card {background:expression(alert(1))}",
        ".terminal-card {--x: u\\72l(x)}",
        ".terminal-card {--a: data:text/html,<script>}",
        ".terminal-card {--path: /tmp/file}",
        ".terminal-card {behavior:paint(bad)}",
        ".terminal-card {opacity:NaN}",
        ".terminal-card {outline-width:99999px}",
        ".terminal-card {background:linear-gradient(red,blue;}",
        ".terminal-card {background:repeating-linear-gradient(black 0 0,red 0 0)}",
        ".terminal-card {background:var(--a,url(x))}",
        ".terminal-card {color:red} @media screen {}",
        ".terminal-card {color:red; .terminal-card {color:blue;}}",
        ".terminal-card[data-custom-border-skin='custom:other'] {color: red;}",
        ".terminal-card {color:\0red}",
        ".terminal-card {}",
    ] {
        assert!(css::parse(input, "safe").is_err(), "accepted {input:?}");
    }
    let many = ".terminal-card {color: black}".repeat(257);
    assert!(css::parse(&many, "safe").is_err());
}

#[test]
fn radial_and_named_gradients_use_the_real_card_bounds_and_expand_missing_stops() {
    let styles = ".terminal-card {
        color: hsl(120 100% 50%);
        background:radial-gradient(circle at 25% 75%,red 0%,blue,white 60%,transparent),
            radial-gradient(ellipse closest-side at center,#ffe,#abc),
            linear-gradient(to top right,rgba(10,10,10,.2),hsla(240deg,100%,50%,50%));
    }";
    let (sheet, _) = css::parse(styles, "sample").unwrap();
    let card = sheet.resolve(Part::Card, 0);
    assert_eq!(card.color, Some(Tint::Fixed(Color32::GREEN)));
    let backgrounds = card.layers.unwrap();
    let Fill::Gradient(ref spot) = backgrounds[0].fill else {
        panic!()
    };
    assert_eq!(spot.sample(0.3), Color32::BLUE);
    assert_eq!(spot.sample(0.6), Color32::WHITE);
    let frame = Frame::new(&sheet, 1., false, false, false);
    let card = Rect::from_min_size(pos2(5., 5.), vec2(320., 160.));
    assert_eq!(
        frame.content(card, frame.header_bounds(card.with_max_y(card.top()))),
        card
    );
    assert_eq!(
        frame.content(card, frame.header_bounds(card.with_max_y(56.))),
        card.shrink(1.).with_min_y(57.)
    );
    let ctx = Context::default();
    let output = ctx.run(RawInput::default(), |ctx| {
        let p = ctx.layer_painter(LayerId::background());
        Frame::new(&sheet, 1., false, false, false)
            .preview(&p, Rect::from_min_size(pos2(5., 5.), vec2(320., 160.)));
    });
    assert!(
        output
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape, Shape::Mesh(_)))
            .count()
            >= 3
    );
    for bad in [
        "radial-gradient(square,black,red)",
        "radial-gradient(at 10% 23% 44%,red,blue)",
        "radial-gradient(circle at 50% 50%,url(x),red)",
        "linear-gradient(to left right,red,blue)",
        "hsl(nan 100% 50%)",
    ] {
        assert!(css::parse(&format!(".terminal-card {{ background:{bad} }}"), "sample").is_err());
    }
}

#[test]
fn foundry_style_resolves_states_gradient_bands_and_real_egui_meshes() {
    let (sheet, clean) = css::parse(SAMPLE, "sample").unwrap();
    assert!(!clean.contains("author note"));
    let root = sheet.resolve(Part::Card, 0);
    assert_eq!(root.radius, Some([7.; 4]));
    assert_eq!(root.edges[0].width, Some(3.));
    assert_eq!(root.shadows.unwrap().len(), 3);
    let backgrounds = root.layers.unwrap();
    assert!(matches!(backgrounds[0].fill, Fill::Solid(Tint::Terminal)));
    let Fill::Gradient(ref stripes) = backgrounds[1].fill else {
        panic!("missing stripes")
    };
    assert_eq!(stripes.period, Some(6.));
    assert_eq!(stripes.sample(0.05), rgb(0xff9900));
    assert_eq!(stripes.sample(0.3), rgb(0xffaa77));
    assert_eq!(stripes.sample(0.9), rgb(0x112233));
    assert_eq!(sheet.resolve(Part::Card, SELECTED).outline.width, Some(2.));
    assert_eq!(
        sheet.resolve(Part::Card, ATTENTION).edges[0].color,
        Some(Tint::Fixed(Color32::RED))
    );
    assert_eq!(
        sheet.resolve(Part::Card, HOVER).color,
        Some(Tint::Fixed(Color32::from_rgb(20, 40, 50)))
    );
    assert_eq!(sheet.resolve(Part::Header, 0).layers.unwrap().len(), 3);
    assert_eq!(sheet.resolve(Part::Surface, 0).edges[0].width, Some(1.));
    assert_eq!(
        sheet
            .resolve(Part::Button, BUTTON_FOCUS | BUTTON_HOVER)
            .outline
            .width,
        Some(2.)
    );
    let ctx = Context::default();
    let output = ctx.run(RawInput::default(), |ctx| {
        let p = ctx.layer_painter(LayerId::background());
        let frame = Frame::new(&sheet, 1., true, false, false);
        frame.preview(&p, Rect::from_min_size(pos2(15., 15.), vec2(180., 92.)));
        let normal = frame.button(
            &p,
            Rect::from_min_size(pos2(18., 25.), vec2(30., 30.)),
            false,
            false,
        );
        let hover = frame.button(
            &p,
            Rect::from_min_size(pos2(50., 25.), vec2(30., 30.)),
            true,
            true,
        );
        assert_eq!(normal, rgb(0xffd700));
        assert_eq!(hover, rgb(0x008080));
    });
    let shapes = ctx.tessellate(output.shapes, output.pixels_per_point);
    assert!(shapes.len() > 5);
    assert!(shapes.iter().all(|s| {
        match &s.primitive {
            epaint::Primitive::Mesh(mesh) => {
                mesh.is_valid()
                    && mesh
                        .vertices
                        .iter()
                        .all(|v| v.pos.is_finite() && v.uv.is_finite())
            }
            _ => false,
        }
    }));
}

#[test]
fn directory_precedence_last_good_and_positive_removal() {
    let tmp = tempfile::tempdir().unwrap();
    let native = tmp.path().join("native");
    let old = tmp.path().join("original");
    let base = write(&old, "demo", ".terminal-card{border-color:teal}");
    let entry = write(&native, "demo", SAMPLE);
    let roots = [old, native];
    let id = "custom:demo";
    let first = Index::default().scan(&roots);
    assert!(!first.failed);
    let good = first.share(id, true).unwrap();
    assert_eq!(good["name"], "Demo");
    assert!(!good["css"].as_str().unwrap().contains("author note"));
    let digest = Sha256::new()
        .chain_update("Demo\0")
        .chain_update(SAMPLE)
        .finalize();
    assert_eq!(good["revision"], hex::encode(&digest[..8]));
    assert!(first.share(id, false).unwrap().get("css").is_none());
    assert!(first.share("custom:../escape", true).is_none());
    assert!(!first.changed(&first.scan(&roots)));
    fs::write(entry.join("skin.css"), "body{color:red}").unwrap();
    let failed = first.scan(&roots);
    assert!(failed.changed(&first));
    assert!(failed.rows[id].error.is_some());
    assert!(Arc::ptr_eq(
        failed.rows[id].good.as_ref().unwrap(),
        first.rows[id].good.as_ref().unwrap()
    ));
    assert!(failed.share(id, true).is_none());
    fs::write(entry.join("skin.css"), ".terminal-card{border-color:plum}").unwrap();
    let new = failed.scan(&roots);
    assert_ne!(new.share(id, true).unwrap()["revision"], good["revision"]);
    fs::remove_dir_all(entry).unwrap();
    let restored = new.scan(&roots);
    assert!(
        restored.share(id, true).unwrap()["css"]
            .as_str()
            .unwrap()
            .contains("teal")
    );
    fs::remove_dir_all(base).unwrap();
    let removed = restored.scan(&roots);
    assert!(removed.rows.is_empty() && removed.share(id, true).is_none());
}

#[test]
fn bounded_files_strict_manifest_and_entry_limits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("skins");
    let large = write(&root, "large", "x");
    fs::write(large.join("skin.css"), vec![b' '; MAX_CSS + 1]).unwrap();
    for (slug,bad) in [("broken",b"{".to_vec()),("huge",vec![0;MANIFEST+1]),
        ("extra",br#"{"id":"extra","kind":"terminal-border","name":"One","schemaVersion":1,"path":"other"}"#.to_vec()),
        ("not-utf8",vec![0xff,0xfe]),("wrong",br#"{"id":"different","name":"Two","kind":"terminal-border","schemaVersion":1}"#.to_vec())]{
        let dir=write(&root,slug,SAMPLE);
        fs::write(dir.join("manifest.json"),bad).unwrap();
    }
    write(&root, "INVALID", SAMPLE);
    let index = Index::default().scan(std::slice::from_ref(&root));
    assert_eq!(index.rows.len(), 6);
    assert!(
        index
            .rows
            .values()
            .all(|s| s.good.is_none() && s.error.is_some())
    );
    for n in 0..101 {
        write(
            &root,
            &format!("demo-{n:03}"),
            ".terminal-card {color:gold}",
        );
    }
    let index = Index::default().scan(std::slice::from_ref(&root));
    // "broken" sorts before "demo-000". The original caps the sorted candidates,
    // including malformed manifests, before attempting to load any of them.
    assert_eq!(index.rows.values().filter(|v| v.good.is_some()).count(), 99);
    assert!(index.rows["custom:demo-099"].error.unwrap().contains("100"));
    fs::remove_dir_all(root.join("broken")).unwrap();
    let index = Index::default().scan(&[root]);
    assert_eq!(
        index.rows.values().filter(|v| v.good.is_some()).count(),
        100
    );
    assert!(index.rows["custom:demo-100"].error.unwrap().contains("100"));
}

#[cfg(unix)]
#[test]
fn no_symlinked_root_directory_or_files_and_no_multilinks() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("skins");
    let other = tmp.path().join("outside");
    let external = write(&other, "demo", SAMPLE);
    symlink(&other, &root).unwrap();
    let before = Index::default().scan(std::slice::from_ref(&root));
    assert!(before.failed && before.rows.is_empty());
    fs::remove_file(&root).unwrap();
    fs::create_dir(&root).unwrap();
    symlink(&external, root.join("linked")).unwrap();
    let inside = write(&root, "demo", SAMPLE);
    fs::remove_file(inside.join("skin.css")).unwrap();
    symlink(external.join("skin.css"), inside.join("skin.css")).unwrap();
    let index = Index::default().scan(std::slice::from_ref(&root));
    assert_eq!(index.rows.len(), 2);
    assert!(
        index
            .rows
            .values()
            .all(|s| s.good.is_none() && s.error.is_some())
    );
    fs::remove_file(inside.join("skin.css")).unwrap();
    fs::hard_link(external.join("skin.css"), inside.join("skin.css")).unwrap();
    assert!(index.scan(&[root]).share("custom:demo", true).is_none());
}

#[test]
fn registry_refresh_detects_a_replaced_directory_and_recovers_from_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("skins");
    write(&root, "demo", SAMPLE);
    let registry = Arc::new(Registry {
        roots: vec![root.clone()],
        state: Default::default(),
    });
    let id = "custom:demo";
    let first = registry.current(None);
    assert!(first.share(id, true).is_some());
    fs::rename(&root, tmp.path().join("old")).unwrap();
    fs::write(&root, b"unavailable").unwrap();
    let refresh = || {
        registry.state.lock().unwrap().last = None;
        let _ = registry.current(Some(&Context::default()));
        let until = Instant::now() + Duration::from_secs(4);
        loop {
            let state = registry.state.lock().unwrap();
            if !state.busy {
                return state.index.clone();
            }
            drop(state);
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let failed = refresh();
    assert!(failed.failed && failed.rows[id].good.is_some() && failed.share(id, true).is_none());
    fs::remove_file(&root).unwrap();
    write(&root, "replaced", ".terminal-card {border:1px solid red}");
    let recovered = refresh();
    assert!(!recovered.failed && !recovered.rows.contains_key(id));
    assert!(recovered.share("custom:replaced", true).is_some());
}

#[test]
fn public_library_lists_only_valid_rows_and_never_shares_paths_or_comments() {
    let root = crate::profile::data().unwrap().join("skins");
    assert!(
        root.starts_with(std::env::temp_dir()),
        "test must stay in an isolated profile"
    );
    let folder = write(
        &root,
        "checked",
        "/* /home/example/notes */.terminal-card { border-color: teal; }",
    );
    fs::write(
        folder.join("manifest.json"),
        json!({"schemaVersion":1,"kind":"terminal-border",
        "id":"checked","name":"/home/example/test"})
        .to_string(),
    )
    .unwrap();
    write(
        &root,
        "unsafe",
        ".terminal-card { background:url(https://example.invalid/a.png) }",
    );
    let metadata = list();
    assert_eq!(metadata.as_array().unwrap().len(), 1);
    assert_eq!(metadata[0]["id"], "custom:checked");
    assert_eq!(metadata[0]["name"], "checked");
    assert!(metadata[0].get("css").is_none());
    let reply = get("custom:checked").unwrap();
    assert!(!reply.to_string().contains("/home"));
    assert!(reply["css"].as_str().unwrap().contains("teal"));
    assert!(get("custom:unsafe").is_none());
    assert!(get("custom:../checked").is_none());
    let context = Context::default();
    let items = choices(&context, "custom:missing", 1);
    assert!(
        items
            .iter()
            .any(|item| item.id == "custom:checked" && item.enabled)
    );
    assert!(
        items
            .iter()
            .any(|item| item.id == "custom:unsafe" && !item.enabled)
    );
    assert!(items.iter().any(|item| item.id == "custom:missing"
        && item.status.contains("Unavailable")
        && !item.enabled));
}
