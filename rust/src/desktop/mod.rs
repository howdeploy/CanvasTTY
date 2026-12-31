//! One native view per live canvas contribution. Only the Rust host knows window handles.
mod grants;
mod lease;
pub(crate) use lease::run_host;
#[cfg(target_os = "linux")]
#[path = "x11.rs"]
mod platform;
#[cfg(target_os = "linux")]
pub(crate) use platform::picker_focus;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;

use eframe::egui::{Context, Rect};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashSet,
    time::{Duration, Instant},
};
use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};

struct Candidate {
    handle: usize,
    pid: u32,
    title: String,
    process: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Bounds {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}
type Result<T> = std::result::Result<T, &'static str>;
const UNAVAILABLE: &str = "The selected window is no longer available";
const INVALID: &str = "Invalid native viewport inset";
const DENIED: &str = "Desktop embedding requires a live canvas app with desktop:embed permission";

// All eframe callbacks run on the UI thread, including teardown on plugin revocation.
thread_local! {
    static ACTIVE: RefCell<HashSet<usize>> = RefCell::default();
}
struct Attached {
    handle: usize,
    window: lease::Lease,
}
impl Drop for Attached {
    fn drop(&mut self) {
        let _ = ACTIVE.try_with(|a| a.borrow_mut().remove(&self.handle));
    }
}

#[derive(Default)]
pub(super) struct Desktop {
    parent: usize,
    owner: String,
    grants: grants::Grants,
    attached: Option<Attached>,
    inset: f32,
}

fn inset(args: &Value, max: f64) -> Result<f32> {
    args["insetTop"]
        .as_f64()
        .filter(|v| (40.0..=max).contains(v))
        .map(|v| v as f32)
        .ok_or(INVALID)
}
fn viewport(rect: Rect, zoom: f32, scale: f32, inset: f32) -> Option<Bounds> {
    let gutter = if cfg!(target_os = "linux") {
        16. * zoom
    } else {
        0.
    };
    let values = [
        rect.left() + gutter,
        rect.top() + inset * zoom,
        rect.width() - 2. * gutter,
        rect.height() - inset * zoom - gutter,
    ]
    .map(|v| (v * scale).round());
    let [x, y, w, h] = values;
    if !values.iter().all(|v| (0.0..=32767.).contains(v)) || w < 2. || h < 2. || zoom <= 0. {
        return None;
    }
    Some(Bounds {
        x: x as i32,
        y: y as i32,
        width: w as u32,
        height: h as u32,
    })
}
impl Desktop {
    pub(super) fn bind(&mut self, frame: &eframe::Frame, id: u64) {
        let parent = match frame.window_handle().map(|v| v.as_raw()) {
            #[cfg(windows)]
            Ok(RawWindowHandle::Win32(w)) => w.hwnd.get() as usize,
            #[cfg(target_os = "linux")]
            Ok(RawWindowHandle::Xlib(w)) => w.window as usize,
            #[cfg(target_os = "linux")]
            Ok(RawWindowHandle::Xcb(w)) => w.window.get() as usize,
            _ => 0,
        };
        if self.parent != parent {
            *self = Self {
                parent,
                owner: id.to_string(),
                ..Default::default()
            };
        }
    }
    pub(super) fn attached(&self) -> bool {
        self.attached.is_some()
    }
    pub(super) fn display(
        &mut self,
        ctx: &Context,
        target: Option<(Rect, f32)>,
        occluded: &[Rect],
    ) {
        let Some(attachment) = &mut self.attached else {
            return;
        };
        let bounds =
            target.and_then(|(rect, z)| viewport(rect, z, ctx.pixels_per_point(), self.inset));
        let bounds = bounds.filter(|_| !ctx.input(|i| i.viewport().minimized == Some(true)));
        let mut clips = Vec::new();
        if let Some(b) = bounds {
            let scale = ctx.pixels_per_point();
            let area = Rect::from_min_size(
                eframe::egui::pos2(b.x as f32, b.y as f32),
                eframe::egui::vec2(b.width as f32, b.height as f32),
            );
            for rect in occluded {
                let clip = area.intersect(Rect::from_min_max(rect.min * scale, rect.max * scale));
                if clip.is_positive() {
                    clips.push(Bounds {
                        x: clip.left().floor() as i32 - b.x,
                        y: clip.top().floor() as i32 - b.y,
                        width: (clip.right().ceil() - clip.left().floor()) as u32,
                        height: (clip.bottom().ceil() - clip.top().floor()) as u32,
                    })
                }
            }
        }
        if !attachment.window.update(bounds, clips) {
            self.attached = None;
        } else {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
    pub(super) fn request(&mut self, method: &str, args: &Value, enabled: bool) -> Result<Value> {
        if method == "desktopWindows.detach" {
            self.attached = None;
            self.grants.clear(&self.owner);
            return Ok(Value::Null);
        }
        if !enabled || self.owner.is_empty() {
            return Err(DENIED);
        }
        let now = Instant::now();
        match method {
            "desktopWindows.list" => {
                self.grants.clear(&self.owner);
                let mut items = Vec::new();
                for c in platform::list(self.parent)?.into_iter().take(200) {
                    if ACTIVE.with(|a| a.borrow().contains(&c.handle)) {
                        continue;
                    }
                    let id =
                        crate::control::bridge::nonce().map_err(|_| "Window token unavailable")?;
                    self.grants
                        .issue(&self.owner, id.clone(), c.handle, c.pid, now);
                    items.push(json!({"id":id,"title":c.title,"process":c.process}));
                }
                Ok(Value::Array(items))
            }
            "desktopWindows.status" => Ok(json!({"attached":self.attached.is_some()})),
            "desktopWindows.attach" => {
                if self.attached.is_some() {
                    return Err("This card already has an embedded window");
                }
                let offset = inset(args, 300.)?;
                let token = args["windowId"]
                    .as_str()
                    .filter(|v| v.len() <= 80)
                    .ok_or(UNAVAILABLE)?;
                let (handle, pid) = self
                    .grants
                    .take(&self.owner, token, now)
                    .ok_or("Window selection expired. Refresh the list.")?;
                if ACTIVE.with(|a| a.borrow().len() >= 8 || a.borrow().contains(&handle)) {
                    return Err("Window already embedded or eight-window limit reached");
                }
                let window = lease::Lease::attach(self.parent, handle, pid)?;
                ACTIVE.with(|a| a.borrow_mut().insert(handle));
                self.attached = Some(Attached { window, handle });
                self.inset = offset;
                Ok(Value::Null)
            }
            #[cfg(target_os = "linux")]
            "desktopWindows.layout" => {
                self.inset = inset(args, 4096.)?;
                Ok(Value::Null)
            }
            _ => Err("Unknown desktop window method"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2};
    #[test]
    fn reject_missing_permission_invalid_insets_and_foreign_ids() {
        let mut state = Desktop {
            owner: "card-a".into(),
            ..Default::default()
        };
        assert_eq!(
            state.request("desktopWindows.list", &Value::Null, false),
            Err(DENIED)
        );
        for bad in [json!(true), json!("60"), json!(39), json!(301)] {
            assert_eq!(
                state.request(
                    "desktopWindows.attach",
                    &json!({"windowId":"abc","insetTop":bad}),
                    true
                ),
                Err(INVALID)
            );
        }
        assert!(
            state
                .request(
                    "desktopWindows.attach",
                    &json!({"windowId":"abc","insetTop":64}),
                    true
                )
                .is_err()
        );
        assert_eq!(
            state.request("desktopWindows.detach", &Value::Null, false),
            Ok(Value::Null)
        );
    }
    #[test]
    fn geometry_scales_and_rejects_collapsed_or_unbounded_areas() {
        let rect = Rect::from_min_size(pos2(40., 55.), vec2(700., 300.));
        assert_eq!(viewport(rect, 0.5, 2., 64.).unwrap().y, 174);
        for r in [Rect::NOTHING, Rect::EVERYTHING, Rect::ZERO] {
            assert_eq!(viewport(r, 1., 1., 64.), None);
        }
        assert_eq!(viewport(rect, 1., 1., 300.), None);
    }
}
