use crate::*;
use std::path::Path;
#[derive(Default)]
pub struct Check {
    previous: Vec<Color32>,
    changes: usize,
    paused: Option<(Instant, Option<u64>)>,
    focus: Option<bool>,
    closed: bool,
    waiting: bool,
}
fn uploads(app: &Canvas) -> Option<u64> {
    app.art[0]
        .as_ref()
        .and_then(|a| a.frame_count())
        .or_else(|| app.skin.wallpaper.frame_count())
}
impl Check {
    pub fn step(&mut self, app: &mut Canvas, ctx: &Context, dir: &Path) -> bool {
        let focused = ctx.input(|i| i.focused);
        if self.focus.replace(focused) != Some(focused) {
            eprintln!("Window focus {focused} after {} changes", self.changes);
        }
        if self.closed {
            assert!(uploads(app).is_none());
            #[cfg(target_os = "macos")]
            assert!(app.skin.webm.is_none());
            eprintln!("Video surface released");
            return true;
        }
        assert!(
            app.started.elapsed() < Duration::from_secs(140),
            "No motion after {} frames",
            self.changes
        );
        ctx.request_repaint_after(Duration::from_millis(38));
        if let Some(image) = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        }) {
            self.waiting = false;
            let pixels: Vec<_> = (1..32)
                .flat_map(|y| (1..56).map(move |x| (x, y)))
                .map(|(x, y)| image[(image.width() * x / 56, image.height() * y / 32)])
                .collect();
            let delta = pixels
                .iter()
                .zip(&self.previous)
                .filter(|(a, b)| a != b)
                .count();
            if self.paused.is_none() && delta > 15 && matches!(self.changes, 2 | 14) {
                let bytes = image
                    .pixels
                    .iter()
                    .flat_map(|p| p.to_array())
                    .collect::<Vec<_>>();
                image::save_buffer(
                    dir.join(format!("background-{}.png", self.changes)),
                    &bytes,
                    image.width() as u32,
                    image.height() as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
            self.previous = pixels;
            if let Some((start, count)) = self.paused {
                assert_eq!(count, uploads(app), "decoder updated during pause");
                assert!(delta < 8, "Pixels changed while paused: {delta}");
                if start.elapsed() > Duration::from_millis(650) {
                    self.paused = None;

                    app.w.prefs["canvasBackgroundPaused"] = json!(false);
                    app.w.prefs["canvasBackgroundFit"] = json!("contain");
                    eprintln!("Video paused, resuming in contain mode");
                }
            } else if app.w.prefs["canvasBackgroundPaused"] == true {
                let count = uploads(app);
                eprintln!("Paused frame baseline at {count:?}");
                self.paused = Some((Instant::now(), count));
            } else if delta > 15 {
                self.changes += 1;
                eprintln!(
                    "Change {} pixels={delta}, uploaded={:?}",
                    self.changes,
                    uploads(app)
                );
                if self.changes == 4 {
                    app.w.prefs["canvasBackgroundPaused"] = json!(true);
                    // Poll only after the next draw has applied the pause command.
                    ctx.request_repaint();
                    return false;
                }
                if self.changes == 32 {
                    app.w.prefs["canvasBackground"] = json!("none");
                    self.closed = true;
                    ctx.request_repaint();
                    return false;
                }
            }
        }
        if !self.waiting {
            self.waiting = true;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
        }
        false
    }
}
