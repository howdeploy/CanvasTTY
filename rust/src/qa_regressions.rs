use super::*;
use serde_json::Value;

fn clock_count(p: &Value) -> usize {
    p["homeLayout"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["widgetId"] == "core.clock")
        .count()
}
fn exercise_editor(layout: Option<[(u64, u64, u64, u64); 6]>) -> Value {
    let ctx = Context::default();
    let mut p = settings::defaults();
    fonts::apply(&ctx, &p);
    if let Some(layout) = layout {
        for (row, (x, y, w, h)) in p["homeLayout"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip(layout)
        {
            row["column"] = json!(x);
            row["row"] = json!(y);
            row["columnSpan"] = json!(w);
            row["rowSpan"] = json!(h);
        }
    }
    for turn in 0..4 {
        let mut run = |events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(930., 590.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        let _ = home::editor(ui, &mut p, 0, &[], &mut false);
                    });
                },
            )
        };
        let _ = run(vec![]);
        let output = run(vec![]);
        let at = ui_tests::labels(&output)
            .iter()
            .filter(|(t, _)| t == "Часы")
            .map(|v| v.1.center())
            .min_by(|a, b| a.y.total_cmp(&b.y))
            .expect("clock checkbox");
        run(vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            run(vec![Event::PointerButton {
                pos: at,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            }]);
        }
        run(vec![]);
        assert_eq!(
            clock_count(&p),
            turn % 2,
            "clock after toggle {} in {:?}",
            turn + 1,
            p["homeGridSize"]
        );
    }
    p
}
#[test]
fn user_qa_default_clock() {
    let p = exercise_editor(None);
    assert_eq!(p["homeGridSize"], json!({"columns":16,"rows":12}));
}

#[test]
fn user_qa_clock_returns_on_custom_grid() {
    let p = exercise_editor(Some([
        (0, 0, 7, 3),
        (7, 0, 5, 3),
        (0, 3, 9, 3),
        (9, 3, 3, 3),
        (0, 6, 10, 2),
        (10, 6, 2, 2),
    ]));
    assert_eq!(p["homeGridSize"], json!({"columns":16,"rows":13}));
    let items = p["homeLayout"].as_array().unwrap();
    let clock = items
        .iter()
        .find(|item| item["widgetId"] == "core.clock")
        .unwrap();
    assert_eq!(clock["column"], 0);
    assert_eq!(clock["row"], 8);
    for (i, item) in items.iter().enumerate() {
        assert!(crate::placement::grid(&p).contains_rect(home::tile(item)));
        assert!(
            items
                .iter()
                .skip(i + 1)
                .all(|other| !home::tile(other).intersects(home::tile(item)))
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layout.json");
    let w = Workspace {
        prefs: p,
        ..Default::default()
    };
    w.save(&path).unwrap();
    let restored = Workspace::load(&path).unwrap();
    assert_eq!(restored.prefs["homeLayout"], w.prefs["homeLayout"]);
    assert_eq!(restored.prefs["homeGridSize"], w.prefs["homeGridSize"]);
}
#[test]
fn user_qa_cjk_glyphs_in_terminal_and_notes() {
    let ctx = Context::default();
    fonts::apply(&ctx, &settings::defaults());
    let _ = ctx.run(RawInput::default(), |ctx| {
        fonts::ensure(ctx, "你好".chars())
    });
    let _ = ctx.run(RawInput::default(), |ctx| {
        ctx.fonts(|f| {
            for font in [
                FontId::monospace(14.),
                FontId::proportional(14.),
                fonts::code(14.),
                fonts::strong(14.),
                notes::font(1.),
            ] {
                assert!(
                    f.has_glyphs(&font, "你好"),
                    "{font:?} missing Chinese glyphs"
                );
            }
        });
    });
}
