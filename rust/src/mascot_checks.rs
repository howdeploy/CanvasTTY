use super::*;
use crate::{Canvas, desktop_checks::Flow};

fn drag(flow: &mut Flow, start: Pos2, end: Pos2) {
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    flow.pending.extend([
        vec![Event::PointerMoved(start)],
        vec![button(start, true)],
        vec![Event::PointerMoved(end)],
        vec![button(end, false)],
        vec![],
    ]);
}
pub fn run(flow: &mut Flow, app: &mut Canvas, ctx: &Context, dir: &Path) -> bool {
    if flow.stage == 0 {
        if ctx.cumulative_frame_nr() < 4 {
            return false;
        }
        let root = PathBuf::from(
            std::env::var_os("CANVASTTY_TEST_ASSETS").expect("Original assets required"),
        );
        let path = root.join("mascot-pipeline/examples/motion-library/set-c/motion.json");
        add(&mut app.w.mascots, path, "Fixture".into()).unwrap();
        let m = &mut app.w.mascots[0];
        m.paused = true;
        m.selected = "laptop".into();
        app.w.prefs["locale"] = serde_json::json!("ru");
        app.w.prefs["homeLayout"] = serde_json::json!([]);
        app.w.prefs["canvasBackground"] = serde_json::json!("none");
        app.w.pan = [206., -20.];
        app.w.zoom = 1.;
        app.home_active = false;
        app.jump = None;
        flow.stage = 1;
        return false;
    }
    let m = &mut app.w.mascots[0];
    let area = || {
        ctx.read_response(Id::new(("mascot", 0_usize)))
            .unwrap()
            .rect
    };
    assert!(m.player.error.is_empty(), "{}", m.player.error);
    match flow.stage {
        1 if m.player.shown == Some(1) => flow.capture(ctx, "initial"),
        2 => {
            assert_eq!(m.player.shown, Some(1));
            m.paused = false;
        }
        3 if m.player.shown == Some(2) => {
            m.paused = true;
            flow.capture(ctx, "moving")
        }
        4 => {
            let gear = ctx
                .read_response(Id::new(("mascot", 0_usize)).with("gear"))
                .unwrap();
            flow.click(gear.rect.center());
        }
        5 => {
            assert!(Popup::is_any_open(ctx), "Mascot gear did not open");
            flow.pending.extend((0..5).map(|_| Vec::new()));
        }
        6 => flow.capture(ctx, "actions"),
        7 => {
            let events = [true, false].map(|pressed| Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
            flow.pending.extend([events.into(), vec![]]);
        }
        8 => {
            assert!(!Popup::is_any_open(ctx));
            let center = area().center();
            drag(flow, center, center + vec2(45., 21.));
        }
        9 => {
            assert_eq!(m.xy, [105., 101.]);
            let corner = area().right_bottom() - Vec2::splat(2.);
            drag(flow, corner, corner + vec2(31., 60.));
        }
        10 => {
            assert_eq!(m.height, 300.);
            assert!((m.bounds().aspect_ratio() - 512. / 780.).abs() < 0.001);
            flow.capture(ctx, "resized");
        }
        11 => {
            let close = ctx
                .read_response(Id::new(("mascot", 0_usize)).with("close"))
                .unwrap();
            flow.click(close.rect.center());
        }
        12 => {
            assert!(m.hidden && m.player.texture.is_none());
            let restored: Mascot = serde_json::from_slice(&serde_json::to_vec(m).unwrap()).unwrap();
            assert_eq!(
                (restored.height, restored.xy, restored.hidden),
                (300., [105., 101.], true)
            );
            std::fs::write(dir.join("mascot.txt"),"set-c imported, paused, advanced, gear, escape, drag, aspect resize, hidden, state restored\n").unwrap();
            return true;
        }
        _ => return false,
    }
    eprintln!("Mascot step {} complete", flow.stage);
    flow.stage += 1;
    false
}
