/// Evaluate a CSS cubic-bezier timing curve, solving its x coordinate for `progress`.
pub fn bezier(progress: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    if progress <= 0.0 {
        return 0.0;
    }
    if progress >= 1.0 {
        return 1.0;
    }

    fn coord(t: f32, a: f32, b: f32) -> f32 {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let t = (lo + hi) * 0.5;
        if coord(t, x1, x2) < progress {
            lo = t;
        } else {
            hi = t;
        }
    }
    coord((lo + hi) * 0.5, y1, y2)
}

#[cfg(test)]
mod tests {
    use super::bezier;
    #[test]
    fn css_curves() {
        assert!((bezier(0.5, 0.25, 0.1, 0.25, 1.0) - 0.8024).abs() < 0.001);
        assert!(bezier(0.5, 0.3, 1.32, 0.45, 1.0) > 1.0);
        assert_eq!(bezier(-0.1, 0.25, 0.1, 0.25, 1.0), 0.0);
        assert_eq!(bezier(1.1, 0.25, 0.1, 0.25, 1.0), 1.0);
        assert!(bezier(0.001, 0.0, 0.0, 1.0, 1.0) < 0.002);
        assert!((bezier(0.5, 0.0, 0.0, 1.0, 1.0) - 0.5).abs() < 0.0001);
    }
}

use eframe::egui::{self, *};

pub fn reduced() -> bool {
    #[cfg(target_os = "macos")]
    {
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };
        let mut effects = 1i32;
        unsafe {
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut effects).cast(), 0) != 0
                && effects == 0
        }
    }
    #[cfg(all(target_os = "linux", feature = "linux-webkit"))]
    {
        use gtk::prelude::GtkSettingsExt;
        // The workspace opens before the first WebKit view initializes GTK.
        gtk::init().is_ok()
            && gtk::Settings::default().is_some_and(|s| !s.is_gtk_enable_animations())
    }
    #[cfg(not(any(
        windows,
        target_os = "macos",
        all(target_os = "linux", feature = "linux-webkit")
    )))]
    {
        false
    }
}
pub fn ease(t: f32) -> f32 {
    bezier(t, 0.25, 0.1, 0.25, 1.)
}
pub fn panel(t: f32) -> f32 {
    bezier(t, 0.2, 0.8, 0.2, 1.)
}
pub fn expand(t: f32) -> f32 {
    bezier(t, 0.22, 1., 0.36, 1.)
}
pub fn toggle(t: f32) -> f32 {
    bezier(t, 0.4, 0., 0.2, 1.)
}

/// Elapsed-time transitions. When reversed, start at the current presentation value.
#[derive(Clone, Copy, Default)]
pub struct Transition {
    from: f32,
    to: f32,
    at: f64,
    duration: f32,
}
impl Transition {
    pub(crate) fn at(&self, now: f64, curve: fn(f32) -> f32) -> f32 {
        if self.duration <= 0. || now >= self.at + self.duration as f64 {
            return self.to;
        }
        lerp(
            self.from..=self.to,
            curve(((now - self.at) as f32 / self.duration).clamp(0., 1.)),
        )
    }
    fn sample(&mut self, now: f64, to: f32, seconds: f32, curve: fn(f32) -> f32) -> f32 {
        if seconds == 0. {
            self.to = to;
            self.duration = 0.;
            return to;
        }
        let value = self.at(now, curve);
        if self.to != to {
            *self = Self {
                from: value,
                to,
                at: now,
                duration: seconds * (value - to).abs(),
            };
        }
        value
    }
    pub fn run(&mut self, ctx: &Context, on: bool, seconds: f32, curve: fn(f32) -> f32) -> f32 {
        let seconds = if ctx.style().animation_time == 0. {
            0.
        } else {
            seconds
        };
        let value = self.sample(ctx.input(|i| i.time), f32::from(on), seconds, curve);
        if value != self.to {
            ctx.request_repaint()
        }
        value
    }
}
pub fn hover(response: &Response, seconds: f32) -> f32 {
    state(
        &response.ctx,
        response.id.with("hover"),
        response.hovered() || response.has_focus(),
        seconds,
        ease,
    )
}
pub fn state(ctx: &Context, id: Id, on: bool, seconds: f32, curve: fn(f32) -> f32) -> f32 {
    delayed(ctx, id, on, seconds, 0., curve)
}
fn delayed(
    ctx: &Context,
    id: Id,
    on: bool,
    seconds: f32,
    delay: f64,
    curve: fn(f32) -> f32,
) -> f32 {
    let prior = ctx.data(|d| d.get_temp::<Transition>(id));
    let mut value = prior.unwrap_or(Transition {
        to: f32::from(on),
        ..Default::default()
    });
    let old = value.to;
    let result = value.run(ctx, on, seconds, curve);
    if old != value.to && on && value.duration > 0. {
        value.at += delay;
    }
    if old != value.to || prior.is_none() || prior.is_some_and(|v| v.duration != value.duration) {
        ctx.data_mut(|d| d.insert_temp(id, value));
    }
    result
}

pub fn disclosure(ctx: &Context, id: Id, on: bool) -> (f32, f32) {
    let size = state(
        ctx,
        id.with("height"),
        on,
        if on { 0.28 } else { 0.26 },
        expand,
    );
    let opacity = delayed(
        ctx,
        id.with("opacity"),
        on,
        if on { 0.22 } else { 0.20 },
        0.04,
        ease,
    );
    (size, opacity)
}
pub fn cycle(p: &Painter, center: Pos2, radius: f32, seconds: f64) -> f32 {
    let ctx = p.ctx();
    if ctx.style().animation_time == 0.
        || !p
            .clip_rect()
            .intersects(Rect::from_center_size(center, Vec2::splat(radius * 2.)))
        || ctx.input(|i| i.viewport().minimized == Some(true))
    {
        return 0.;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(16));
    ctx.input(|i| (i.time.rem_euclid(seconds) / seconds) as f32)
}

#[derive(Clone, Copy)]
struct Indicator {
    from: Rect,
    target: Rect,
    at: f64,
}
fn jelly(t: f32, vertical: bool) -> Vec2 {
    let (a, b) = if vertical {
        (vec2(0.95, 1.06), vec2(1.015, 0.985))
    } else {
        (vec2(1.06, 0.94), vec2(0.985, 1.02))
    };
    let (start, end, u) = if t < 0.38 {
        (Vec2::ONE, a, t / 0.38)
    } else if t < 0.72 {
        (a, b, (t - 0.38) / 0.34)
    } else {
        (b, Vec2::ONE, (t - 0.72) / 0.28)
    };
    start + (end - start) * bezier(u, 0., 0., 0.58, 1.)
}
impl Indicator {
    fn rect(&self, now: f64, vertical: bool) -> Rect {
        let t = (now - self.at) as f32;
        if t >= 0.3 {
            return self.target;
        }
        let p = bezier(t / 0.3, 0.3, 1.32, 0.45, 1.);
        let k = if vertical {
            ease(t / 0.22)
        } else {
            expand(t / 0.24)
        };
        let origin = self.from.min + (self.target.min - self.from.min) * p;
        let size = self.from.size() + (self.target.size() - self.from.size()) * k;
        Rect::from_center_size(origin + size * 0.5, size * jelly(t / 0.28, vertical))
    }
}

/// Use local coordinates so scrolling or dragging a panel never triggers a switch.
pub fn indicator(ctx: &Context, id: Id, target: Rect, vertical: bool) -> Rect {
    if ctx.style().animation_time == 0. {
        return target;
    }
    let now = ctx.input(|i| i.time);
    let saved = ctx.data(|d| d.get_temp::<Indicator>(id));
    let mut item = saved.unwrap_or(Indicator {
        from: target,
        target,
        at: now - 1.,
    });
    if saved.is_none() || item.target != target {
        if item.target != target {
            item = Indicator {
                from: item.rect(now, vertical),
                target,
                at: now,
            };
        }
        ctx.data_mut(|d| d.insert_temp(id, item));
    }
    if now - item.at < 0.3 {
        ctx.request_repaint();
    }
    item.rect(now, vertical)
}

pub fn transform(ctx: &Context, id: Id, phase: f32, initial_scale: f32, offset: f32) {
    let layer = LayerId::new(Order::Foreground, id);
    let t = if phase >= 1. {
        egui::emath::TSTransform::IDENTITY
    } else {
        let center = ctx
            .memory(|m| m.area_rect(id))
            .map_or(ctx.screen_rect().center(), |r| r.center());
        let scale = lerp(initial_scale..=1., phase);
        egui::emath::TSTransform::new(
            center.to_vec2() * (1. - scale) + vec2(0., offset * (1. - phase)),
            scale,
        )
    };
    ctx.set_transform_layer(layer, t);
}

#[test]
fn regression_reversible_panel_and_segments() {
    let mut a = Transition::default();
    assert_eq!(a.sample(0., 1., 0.2, ease), 0.);
    let half = a.sample(0.1, 1., 0.2, ease);
    assert!((half - 0.8024).abs() < 0.001);
    assert_eq!(a.sample(0.1, 0., 0.2, ease), half);
    assert_eq!(a.sample(0.3, 0., 0.2, ease), 0.);
    assert_eq!(a.sample(0.31, 1., 0., ease), 1.);
    let from = Rect::from_min_size(Pos2::ZERO, vec2(80., 25.));
    let target = from.translate(vec2(95., 0.));
    let item = Indicator {
        from,
        target,
        at: 0.,
    };
    assert_eq!(item.rect(0., false), from);
    assert_eq!(item.rect(0.3, false), target);
    assert!(item.rect(0.15, false).center().x > target.center().x);
    assert_eq!(jelly(0.38, true), vec2(0.95, 1.06));
    assert_eq!(jelly(0.72, false), vec2(0.985, 1.02));
}

#[test]
fn disclosure_timing_reversal_and_reduced_motion() {
    let ctx = Context::default();
    let mut result = (0., 0., 0.);
    let mut read = |time: f64, on: bool| {
        let _ = ctx.run(
            RawInput {
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400., 400.))),
                ..Default::default()
            },
            |ctx| {
                let (height, opacity) = disclosure(ctx, Id::new("test-section"), on);
                let phase = cycle(&ctx.debug_painter(), pos2(100., 100.), 9., 1.2);
                result = (height, opacity, phase);
            },
        );
        result
    };
    let start = read(0., false);
    assert_eq!(start, (0., 0., 0.));
    assert_eq!(read(0.05, true).0, 0.);
    let opening = read(0.08, true);
    assert!(opening.0 > 0. && opening.1 == 0.);
    let middle = read(0.15, true);
    assert!(middle.0 > opening.0 && middle.1 > 0. && middle.1 < 1.);
    let open = read(0.331, true);
    assert_eq!((open.0, open.1), (1., 1.));
    read(0.34, false);
    let closing = read(0.43, false);
    assert!(closing.0 < 1. && closing.0 > 0.);
    let reversed = read(0.43, true);
    assert_eq!(reversed, closing);
    let full = read(0.90, true);
    assert!((full.2 - 0.75).abs() < 0.0001);
    read(1., false);
    let fade = read(1.205, false);
    assert_eq!(fade.1, 0.);
    assert!(fade.0 > 0.);
    assert_eq!(read(1.261, false).0, 0.);
    ctx.style_mut(|style| style.animation_time = 0.);
    assert_eq!(read(1.5, true), (1., 1., 0.));
    assert_eq!(read(1.6, false), (0., 0., 0.));
}
