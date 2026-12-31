use super::*;
use egui::{ColorImage, ViewportCommand};

// A flat WebKit color can be one quantization level off after the Cairo -> GL
// -> Wayland round trip. Check the whole 3x3 interior patch, not one edge pixel.
fn matches_patch(image: &ColorImage, center: Pos2, color: u32) -> bool {
    let [_, r, g, b] = color.to_be_bytes();
    let [x, y] = [center.x as usize, center.y as usize];
    if x == 0
        || y == 0
        || x >= image.width().saturating_sub(1)
        || y >= image.height().saturating_sub(1)
    {
        return false;
    }
    (y - 1..=y + 1).all(|row| {
        (x - 1..=x + 1).all(|col| {
            let p = image[(col, row)];
            p.a() == 255
                && p.r().abs_diff(r) <= 1
                && p.g().abs_diff(g) <= 1
                && p.b().abs_diff(b) <= 1
        })
    })
}

#[derive(Default)]
pub struct Probe {
    step: usize,
    pending: Vec<Event>,
    previous: Option<egui::Color32>,
}

impl Probe {
    pub const PAGE: &'static str = r#"<!doctype html><meta charset="utf-8"><style>body{margin:0;height:300vh;background:#c41733} input{width:100%;height:52px;background:white}</style>
<input id="field"><script>
const paint=color=>document.body.style.backgroundColor=color;
field.onfocus=()=>paint('#33cc62');
field.oninput=()=>paint(({a:'#1166dd','a你好':'#854cb4','a你好Rust':'#f19b28'})[field.value]||'#cc8888');
field.onkeydown=e=>{if(e.key==='Enter'&&field.value==='a你好Rust')paint('#48883d')};
document.onscroll=()=>{if(scrollY>0)paint('#229cac')};
</script>"#;

    pub fn input(&mut self, raw: &mut RawInput) {
        raw.focused = true;
        raw.events.append(&mut self.pending);
    }
    pub fn test(&mut self, ctx: &Context, dir: &std::path::Path) -> bool {
        const COLORS: [u32; 7] = [
            0xc41733, 0x33cc62, 0x1166dd, 0x854cb4, 0xf19b28, 0x48883d, 0x229cac,
        ];
        if self.step == COLORS.len() {
            return true;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(40));
        let Some(surface) = VISIBLE.with_borrow(|v| v.last()?.upgrade()) else {
            return false;
        };
        let rect = surface.rect.get();
        ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::UserData::new(self.step)));
        let center = rect.center() * ctx.pixels_per_point();
        let Some((sample, matched)) = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Screenshot {
                    image, user_data, ..
                } if user_data.data.as_ref()?.downcast_ref::<usize>() == Some(&self.step) => {
                    let (x, y) = (center.x as usize, center.y as usize);
                    (x < image.width() && y < image.height()).then(|| {
                        (
                            image[(x, y)],
                            matches_patch(image, center, COLORS[self.step]),
                        )
                    })
                }
                _ => None,
            })
        }) else {
            return false;
        };
        if self.previous != Some(sample) {
            eprintln!("Step {} sampled {sample:?}", self.step);
            self.previous = Some(sample);
        }
        if !matched {
            return false;
        }
        let requested = surface.widget.size_request();
        let widget_scale = surface.widget.scale_factor().max(1) as f32;
        let backing = egui::vec2(requested.0 as f32, requested.1 as f32) * widget_scale;
        let physical = rect.size() * ctx.pixels_per_point();
        assert!(
            (backing - physical).abs().max_elem() <= widget_scale,
            "Physical WebKit size {backing:?} differs from the visible viewport {physical:?}"
        );
        assert_eq!(
            surface.parent.size(),
            requested,
            "Wayland backing window changed size"
        );
        assert_eq!(
            (
                surface.widget.allocated_width(),
                surface.widget.allocated_height()
            ),
            requested,
            "Wayland viewport must match the browser card"
        );
        let modifiers = Modifiers::NONE;
        let pos = rect.center_top() + egui::vec2(0., 19.);
        self.pending = match self.step {
            0 => std::iter::once(Event::PointerMoved(pos))
                .chain([true, false].map(|pressed| Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers,
                }))
                .collect(),
            1 => vec![Event::Text("a".into())],
            2 => vec![Event::Ime(ImeEvent::Commit("你好".into()))],
            3 => vec![Event::Paste("Rust".into())],
            4 => [true, false]
                .map(|pressed| Event::Key {
                    key: Key::Enter,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                })
                .into(),
            5 => vec![
                Event::PointerMoved(rect.center()),
                Event::MouseWheel {
                    unit: MouseWheelUnit::Line,
                    delta: egui::vec2(0., -4.),
                    modifiers,
                },
            ],
            _ => vec![],
        };
        self.step += 1;
        if self.step == COLORS.len() {
            std::fs::write(dir.join("input.txt"),"Wayland GTK 7 pixel samples, click, text, IME commit, paste, Enter and scroll passed").unwrap();
            true
        } else {
            false
        }
    }
}

#[test]
fn wayland_probe_still_requires_the_right_opaque_patch() {
    let mut image = ColorImage::filled([5, 5], egui::Color32::from_rgb(195, 23, 50));
    let center = pos2(2., 2.);
    assert!(matches_patch(&image, center, 0xc41733));
    assert!(!matches_patch(&image, center, 0x33cc62));
    assert!(!matches_patch(&image, pos2(0., 0.), 0xc41733));
    assert!(!matches_patch(&image, pos2(20., 1.), 0xc41733));
    image[(1, 1)] = egui::Color32::from_rgb(194, 23, 50);
    assert!(!matches_patch(&image, center, 0xc41733));
    image[(1, 1)] = egui::Color32::from_rgba_premultiplied(195, 23, 50, 254);
    assert!(!matches_patch(&image, center, 0xc41733));
}

#[test]
#[ignore = "requires a dedicated Wayland compositor and WebKitGTK"]
fn private_wayland_viewport_tracks_resize_and_reopen() {
    if crate::embedded::separate_gtk_test(concat!(
        module_path!(),
        "::private_wayland_viewport_tracks_resize_and_reopen"
    )) {
        return;
    }
    use std::time::{Duration, Instant};
    assert_eq!(std::env::var("GDK_BACKEND").as_deref(), Ok("wayland"));
    assert!(std::env::var_os("DISPLAY").is_none());
    gtk::init().unwrap();
    let view = WebView::offscreen(
        wry::WebViewBuilder::new()
            .with_incognito(true)
            .with_visible(false)
            .with_html(
                "<!doctype html><body style='background:#c41733;height:1800px'>Local test</body>",
            ),
    )
    .unwrap();
    let surface = view.surface.as_ref().unwrap();
    let scale = surface.widget.scale_factor().max(1) as u32;
    for (w, h, reopen) in [
        (917, 473, false),
        (526, 237, false),
        (874, 443, true),
        (620, 302, true),
    ] {
        if reopen {
            view.set_visible(false).unwrap();
        }
        view.set_bounds(wry::Rect {
            position: wry::dpi::PhysicalPosition::new(10, 18).into(),
            size: wry::dpi::PhysicalSize::new(w * scale, h * scale).into(),
        })
        .unwrap();
        view.set_visible(true).unwrap();
        // A queued configure can undo an initially correct allocation.
        let until = Instant::now() + Duration::from_millis(330);
        while Instant::now() < until {
            for _ in 0..16 {
                if !gtk::events_pending() {
                    break;
                }
                gtk::main_iteration_do(false);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let expected = (w as i32, h as i32);
        let actual = (
            surface.widget.allocated_width(),
            surface.widget.allocated_height(),
        );
        eprintln!("scale={scale} reopen={reopen} expected={expected:?} actual={actual:?}");
        assert_eq!(actual, expected);
        assert_eq!(surface.parent.size(), expected);
    }
    view.set_visible(false).unwrap();
    assert!(!surface.rect.get().is_positive());
}
