//! Coordinates and colors follow DuoCursorMark and canvasDuo.css.
use super::*;

const DESIGNS: [(&str, [&str; 2], u32); 10] = [
    ("blob", ["Блоб", "Blob"], 0xc4b5fd),
    ("circle", ["Круг", "Circle"], 0xb8d888),
    ("triangle", ["Треугольник", "Triangle"], 0xf7bc83),
    ("square", ["Квадрат", "Square"], 0x97c5f9),
    ("diamond", ["Ромб", "Diamond"], 0xf4a3c9),
    ("capsule", ["Капсула", "Capsule"], 0x9ddfca),
    ("cloud", ["Облако", "Cloud"], 0xc9d6e9),
    ("star", ["Звезда", "Star"], 0xf5d36d),
    ("hexagon", ["Шестиугольник", "Hexagon"], 0xb1a3ea),
    ("heart", ["Сердце", "Heart"], 0xf49297),
];
pub fn nickname(raw: &str) -> String {
    let s=raw.chars().filter(|c|!c.is_control()&&!matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')).collect::<String>();
    let s = s.trim();
    if s.encode_utf16().count() <= 24 {
        s.into()
    } else {
        String::new()
    }
}
fn design(value: &Value, guest: bool) -> usize {
    DESIGNS
        .iter()
        .position(|d| value == d.0)
        .unwrap_or(usize::from(guest))
}
fn polygon(p: &Painter, rect: Rect, points: &[(u8, u8)], color: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.center(), color);
    for &(x, y) in points {
        mesh.colored_vertex(rect.lerp_inside(vec2(x as f32, y as f32) / 100.), color)
    }
    for i in 0..points.len() as u32 {
        mesh.add_triangle(0, i + 1, (i + 1) % points.len() as u32 + 1)
    }
    p.add(mesh);
}
fn mark(p: &Painter, at: Pos2, z: f32, i: usize, name: Option<&str>) {
    let ink = crate::controls::rgb(0x211f2b);
    let color = crate::controls::rgb(DESIGNS[i].2);
    let head = Rect::from_min_size(
        at + vec2(12., 10.) * z,
        vec2(if matches!(i, 1 | 3) { 17. } else { 23. }, 17.) * z,
    );
    let arrow = Rect::from_min_size(at, vec2(17., 22.) * z);
    let points: &[(u8, u8)] = match i {
        2 => &[(50, 0), (100, 100), (0, 100)],
        4 => &[(50, 0), (100, 50), (50, 100), (0, 50)],
        6 => &[
            (0, 69),
            (8, 43),
            (24, 40),
            (27, 19),
            (39, 7),
            (56, 8),
            (68, 27),
            (83, 25),
            (97, 45),
            (100, 72),
            (91, 91),
            (77, 100),
            (20, 100),
            (6, 89),
        ],
        7 => &[
            (50, 0),
            (65, 33),
            (100, 38),
            (75, 63),
            (80, 100),
            (50, 81),
            (20, 100),
            (25, 63),
            (0, 38),
            (35, 33),
        ],
        8 => &[(25, 0), (75, 0), (100, 50), (75, 100), (25, 100), (0, 50)],
        9 => &[
            (50, 20),
            (65, 4),
            (80, 4),
            (95, 17),
            (100, 35),
            (92, 57),
            (50, 100),
            (8, 57),
            (0, 35),
            (5, 17),
            (20, 4),
            (35, 4),
        ],
        _ => &[],
    };
    for (inset, fill) in [(0., ink), (1.5 * z, color)] {
        let r = head.shrink(inset);
        if !points.is_empty() {
            polygon(p, r, points, fill)
        } else if matches!(i, 0 | 1) {
            p.add(epaint::EllipseShape::filled(
                r.center(),
                r.size() / 2.,
                fill,
            ));
        } else {
            p.rect_filled(r, if i == 3 { 3. * z } else { 9. * z }, fill);
        }
    }
    for delta in [-2.75, 2.75] {
        let y = match i {
            2 => 5.,
            9 => 9.,
            _ => 7.,
        };
        p.add(epaint::EllipseShape::filled(
            head.center_bottom() + vec2(delta, -y) * z,
            vec2(1.25, 2.) * z,
            ink,
        ));
    }
    for (inset, fill) in [
        (0., ink),
        (1.5 * z, color.lerp_to_gamma(Color32::WHITE, 0.27)),
    ] {
        polygon(
            p,
            arrow.shrink(inset),
            &[(0, 0), (100, 68), (47, 73), (9, 100)],
            fill,
        );
    }
    if let Some(name) = name {
        let text = p.layout_no_wrap(name.into(), fonts::strong(10.), ink);
        let r = Rect::from_min_size(at + vec2(12., 29.) * z, text.size() + vec2(10., 4.));
        p.rect_filled(r, 4., color);
        p.galley(r.min + vec2(5., 2.), text, ink);
    }
}
pub fn choices(
    ui: &mut Ui,
    prefs: &mut Value,
    l: usize,
    c: crate::controls::Palette,
    guest: bool,
) -> bool {
    let selected = design(&prefs["duoCursorDesign"], guest);
    let cols = if ui.available_width() >= 520. {
        5
    } else if ui.available_width() >= 320. {
        3
    } else {
        2
    };
    let mut changed = false;
    for (row, chunk) in DESIGNS.chunks(cols).enumerate() {
        ui.columns(cols, |columns| {
            for (n, (ui, (key, names, _))) in columns.iter_mut().zip(chunk).enumerate() {
                let i = row * cols + n;
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 66.), Sense::click());
                response.widget_info(|| {
                    WidgetInfo::selected(WidgetType::RadioButton, true, i == selected, names[l])
                });
                let p = ui.painter();
                let focus = response.has_focus() || response.hovered() || i == selected;
                p.rect_filled(
                    rect,
                    8.,
                    if selected == i {
                        c.base.lerp_to_gamma(c.accent, 0.15)
                    } else {
                        c.base
                    },
                );
                p.rect_stroke(
                    rect,
                    8.,
                    (
                        1.,
                        if focus {
                            c.accent
                        } else {
                            c.muted.gamma_multiply(0.22)
                        },
                    ),
                    StrokeKind::Inside,
                );
                mark(p, rect.center_top() + vec2(-22., 5.), 1.3, i, None);
                p.text(
                    rect.center_bottom() - vec2(0., 13.),
                    Align2::CENTER_CENTER,
                    names[l],
                    fonts::strong(11.5),
                    c.fg,
                );
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked()
                    && prefs["duoCursorDesign"] != *key
                {
                    prefs["duoCursorDesign"] = json!(key);
                    changed = true;
                }
            }
        });
    }
    changed
}

#[derive(Default)]
pub(super) struct Presence {
    pub peer_name: String,
    peer: Option<(usize, Vec2, Instant)>,
    local: Option<(Value, Instant)>,
}
impl Presence {
    pub fn receive(&mut self, v: &Value) {
        self.peer_name = nickname(v["nickname"].as_str().unwrap_or_default());
        if v["cardId"] == "canvas"
            && let (Some(x), Some(y)) = (v["x"].as_f64(), v["y"].as_f64())
            && x.abs() <= 1e6
            && y.abs() <= 1e6
        {
            self.peer = Some((
                design(&v["design"], v["author"] != "host"),
                vec2(x as f32, y as f32),
                Instant::now(),
            ));
        }
    }
    pub fn observe(&mut self, v: &Value) {
        if let Some(name) = v["participants"]["host"].as_str() {
            self.peer_name = nickname(name)
        }
        if let Some(p) = v["cursors"]
            .as_array()
            .and_then(|list| list.iter().find(|p| p["author"] == "host"))
        {
            self.receive(p);
        }
    }
    pub fn participants(&self, prefs: &Value) -> Value {
        json!({"host":nickname(prefs["duoCursorNickname"].as_str().unwrap_or_default()),"guest":self.peer_name})
    }
    pub fn cursors(&self) -> Value {
        let mut rows = vec![];
        if let Some((p, at)) = &self.local
            && at.elapsed() < Duration::from_secs(5)
        {
            let mut row = p.clone();
            row["at"] = json!(lan::now() - at.elapsed().as_millis() as i64);
            rows.push(row);
        }
        json!(rows)
    }
}
impl Duo {
    pub fn cursors_on_canvas(&mut self, ui: &Ui, w: &Workspace, offset: Pos2, z: f32) {
        if !self.approved
            || !self.lan_link() && !self.setup.demo
            || self.share.personal
            || self.share.terminals_only
        {
            return;
        }
        let screen = ui.max_rect();
        let p = ui
            .ctx()
            .layer_painter(LayerId::new(Order::Foreground, "duo-cursors".into()))
            .with_clip_rect(screen);
        if self.host
            && self.can_edit()
            && let Some((drag, at)) = &self.share.drag_preview
            && at.elapsed() < Duration::from_secs(2)
            && let Some(c) = w.cards.iter().find(|c| {
                drag["cardId"]
                    .as_str()
                    .and_then(|id| id.parse::<u64>().ok())
                    == Some(c.id)
                    && self.share.selected.iter().any(|a| a.matches(c) && a.input)
            })
            && let (Some(x), Some(y)) = (drag["x"].as_f64(), drag["y"].as_f64())
        {
            let ghost =
                Rect::from_min_size(offset + vec2(x as f32, y as f32) * z, Vec2::from(c.wh) * z);
            let color = crate::controls::palette(&w.prefs).accent;
            p.rect_filled(ghost, 10., color.gamma_multiply(0.12));
            p.rect_stroke(ghost, 10., (2., color), StrokeKind::Inside);
            ui.ctx()
                .request_repaint_after(Duration::from_secs(2).saturating_sub(at.elapsed()));
        }
        let style = design(&w.prefs["duoCursorDesign"], !self.host);
        let l = usize::from(w.prefs["locale"] == "en");
        if self.setup.demo {
            let t = ui.input(|i| i.time) as f32;
            let motion = vec2((t * 0.87).sin() * 0.26, (t * 0.65).cos() * 0.21);
            let point = screen.center() + motion * screen.size();
            let other = if self.host {
                ["Гость", "Guest"][l]
            } else {
                ["Хост", "Host"][l]
            };
            mark(&p, point, 1., usize::from(style == 0), Some(other));
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        } else if let Some((id, xy, time)) = self.presence.peer
            && time.elapsed() < Duration::from_secs(5)
        {
            let point = offset + xy * z;
            let name = &self.presence.peer_name;
            let other = if name.is_empty() {
                if self.host {
                    ["Гость", "Guest"][l]
                } else {
                    ["Хост", "Host"][l]
                }
            } else {
                name
            };
            mark(
                &p,
                point,
                1.,
                if style == id {
                    usize::from(id == 0)
                } else {
                    id
                },
                Some(other),
            );
            ui.ctx()
                .request_repaint_after(Duration::from_secs(5).saturating_sub(time.elapsed()));
        }
        if let Some(point) = ui
            .ctx()
            .pointer_hover_pos()
            .filter(|pos| screen.contains(*pos))
        {
            let xy = (point - offset) / z;
            let current = ui.ctx().output(|o| o.cursor_icon);
            if matches!(
                current,
                CursorIcon::Default
                    | CursorIcon::PointingHand
                    | CursorIcon::Grab
                    | CursorIcon::Grabbing
            ) {
                ui.ctx().set_cursor_icon(CursorIcon::None);
                mark(&p, point, 1., style, None);
            }
            if !self.setup.demo {
                let value = json!({"action":"cursor","cardId":"canvas","author":if self.host{"host"}else{"guest"},"design":DESIGNS[style].0,"nickname":nickname(w.prefs["duoCursorNickname"].as_str().unwrap_or_default()),"x":xy.x,"y":xy.y});
                let delay = Duration::from_millis(75);
                if self.presence.local.as_ref().is_none_or(|(last, at)| {
                    (*last != value && at.elapsed() >= delay)
                        || at.elapsed() > Duration::from_secs(3)
                }) {
                    if !self.host
                        && let Some(link) = &self.link
                    {
                        let _ = link.send(value.clone());
                    }
                    self.presence.local = Some((value, Instant::now()));
                } else if let Some((last, at)) = &self.presence.local
                    && *last != value
                {
                    ui.ctx()
                        .request_repaint_after(delay.saturating_sub(at.elapsed()));
                }
            }
        }
    }
}

#[test]
fn cursor_has_ten_shapes_and_bounded_plain_labels() {
    assert_eq!(DESIGNS.len(), 10);
    assert_eq!(nickname("  О\u{202e}ля\n"), "Оля");
    assert_eq!(nickname(&"x".repeat(25)), "");
    assert_eq!(nickname(&"😀".repeat(13)), "");
    assert_eq!(design(&Value::Null, true), 1);
    let mut p = Presence::default();
    p.receive(&json!({"cardId":"canvas","x":1e9,"y":12,"nickname":"Test"}));
    assert!(p.peer.is_none());
}
