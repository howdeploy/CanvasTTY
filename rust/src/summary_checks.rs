//! Renderer fixture shared by the 0.9 reproduction and current builds.
use crate::*;
use eframe::App;

const STOPS: [(&str, f32); 7] = [
    ("normal", 0.5),
    ("below", 0.499),
    ("step3", 0.8 * 0.82 * 0.82 * 0.82),
    ("step5", 0.8 * 0.82 * 0.82 * 0.82 * 0.82 * 0.82),
    ("step6", 0.8 * 0.82 * 0.82 * 0.82 * 0.82 * 0.82 * 0.82),
    ("minimum", 0.2),
    ("legacy", 0.12),
];

pub const FIXTURES: [(usize, &str, [f32; 2], [f32; 2]); 4] = [
    (
        1,
        "Codex · Моя папка с очень длинным названием проекта для проверки сокращения",
        [112., 105.],
        [700., 430.],
    ),
    (1, "Codex · Моя папка", [848., 105.], [420., 260.]),
    (
        2,
        "Claude · Internationalization / Пример очень длинного названия без разрывов",
        [112., 572.],
        [960., 360.],
    ),
    (1, "Codex", [1110., 575.], [420., 260.]),
];
pub fn install(app: &mut Canvas, ctx: &Context) {
    for (kind, title, xy, wh) in FIXTURES {
        app.w.add(NOTE, ctx).unwrap();
        let c = app.w.cards.last_mut().unwrap();
        c.kind = kind;
        c.name = title.into();
        c.xy = xy;
        c.wh = wh;
        c.dir = "/tmp/qa".into();
    }
    app.w.prefs["locale"] = json!("ru");
    app.home_active = false;
    app.jump = None;
    app.focus = None;
}
#[derive(Default)]
pub struct Capture {
    index: usize,
    frame: usize,
    rows: Vec<serde_json::Value>,
}
impl Capture {
    pub fn frame(
        &mut self,
        app: &mut Canvas,
        ctx: &Context,
        frame: &mut eframe::Frame,
        dir: &std::path::Path,
    ) {
        let Some(&(name, zoom)) = STOPS.get(self.index) else {
            std::fs::write(
                dir.join("summary.json"),
                serde_json::to_vec_pretty(&self.rows).unwrap(),
            )
            .unwrap();
            app.approved = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        };
        let center = ctx.screen_rect().center() + vec2(0., crate::titlebar::height(ctx) * 0.5);
        let origin = center - vec2(791.25, 531.25) * zoom;
        app.w.zoom = zoom;
        app.w.pan = (origin - Pos2::ZERO - vec2(0., 32.)).into();
        app.update(ctx, frame);
        assert!(
            !app.modal()
                && app.w.cards.len() == 4
                && app.w.cards.iter().all(|c| c.session.is_none())
        );
        self.frame += 1;
        if self.frame == 5 {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::new(self.index)))
        }
        if let Some(image) = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Screenshot {
                    image, user_data, ..
                } if user_data
                    .data
                    .as_ref()
                    .and_then(|d| d.downcast_ref::<usize>())
                    == Some(&self.index) =>
                {
                    Some(image.clone())
                }
                _ => None,
            })
        }) {
            assert_eq!(zoom, app.w.zoom);
            let pp = ctx.pixels_per_point();
            let bounds =
                Rect::from_center_size(center, vec2(1500., 900.) * zoom + Vec2::splat(26.))
                    .intersect(ctx.screen_rect());
            let start = (bounds.min.to_vec2() * pp).floor();
            let end = (bounds.max.to_vec2() * pp)
                .ceil()
                .min(vec2(image.width() as f32, image.height() as f32));
            let width = end.x as usize - start.x as usize;
            let height = end.y as usize - start.y as usize;
            let mut bytes = Vec::with_capacity(4 * width * height);
            for row in image
                .pixels
                .chunks_exact(image.width())
                .skip(start.y as usize)
                .take(height)
            {
                bytes.extend(
                    row[start.x as usize..][..width]
                        .iter()
                        .flat_map(|p| p.to_array()),
                );
            }
            image::save_buffer(
                dir.join(format!("{name}.png")),
                &bytes,
                width as u32,
                height as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            let cards: Vec<_> = app
                .w
                .cards
                .iter()
                .map(|c| {
                    let r = Rect::from_min_size(
                        origin + Vec2::from(c.xy) * zoom,
                        Vec2::from(c.wh) * zoom,
                    );
                    [r.left(), r.top(), r.width(), r.height()]
                })
                .collect();
            self.rows.push(json!({"version":env!("CARGO_PKG_VERSION"),"os":std::env::consts::OS,"name":name,"zoom":zoom,"cards":cards,"pixelsPerPoint":pp}));
            eprintln!("Rendered {name} {zoom} at {width}x{height}");
            self.index += 1;
            self.frame = 0;
        }
        assert!(self.frame < 80);
        ctx.request_repaint();
    }
}
