//! Waiting for an EGL swap on an occluded workspace can block the thread that
//! must answer the compositor. With nonblocking swaps, sample presentation
//! separately so invisible media does not keep a core busy.
use eframe::egui::{Context, Id};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::{Backend, ObjectId},
    protocol::{wl_callback, wl_surface::WlSurface},
};

const KEY: &str = "wayland-media-occlusion";
const GRACE: Duration = Duration::from_millis(240);
pub(super) fn hidden(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(Id::new(KEY)))
        .unwrap_or_default()
}

#[derive(Default)]
pub(super) struct Clock {
    watch: Option<Watch>,
    hidden: bool,
}
struct Watch {
    connection: Connection,
    queue: EventQueue<Presentation>,
    state: Presentation,
}
#[derive(Default)]
struct Presentation {
    pending: Option<Instant>,
}
impl Dispatch<wl_callback::WlCallback, ()> for Presentation {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.pending = None;
    }
}
impl Clock {
    pub(super) fn update(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let occluded = self.occluded(frame).unwrap_or(false);
        if self.hidden != occluded {
            self.hidden = occluded;
            ctx.data_mut(|d| d.insert_temp(Id::new(KEY), occluded));
        }
        if occluded {
            // A callback may wake winit without causing an egui repaint.
            ctx.request_repaint_after(GRACE);
        }
    }
    fn occluded(&mut self, frame: &eframe::Frame) -> Option<bool> {
        let RawWindowHandle::Wayland(window) = frame.window_handle().ok()?.as_raw() else {
            return None;
        };
        let RawDisplayHandle::Wayland(display) = frame.display_handle().ok()?.as_raw() else {
            return None;
        };
        let watch = self.watch.get_or_insert_with(|| {
            // SAFETY: winit owns the root display throughout the app and we
            // discard the guest connection in on_exit, before window teardown.
            // No ownership or callbacks are taken from winit's surface.
            let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
            let connection = Connection::from_backend(backend);
            let queue = connection.new_event_queue();
            Watch {
                connection,
                queue,
                state: Presentation::default(),
            }
        });
        // Only dispatch callbacks that were already read by the event loop.
        // A roundtrip or blocking dispatch here would recreate the original stall.
        watch.queue.dispatch_pending(&mut watch.state).ok()?;
        if let Some(pending) = watch.state.pending {
            return Some(pending.elapsed() >= GRACE);
        }
        // SAFETY: the Frame's window handle guarantees a live wl_surface for
        // this call. The borrowed proxy never leaves this function.
        let id =
            unsafe { ObjectId::from_ptr(WlSurface::interface(), window.surface.as_ptr().cast()) }
                .ok()?;
        let surface = WlSurface::from_id(&watch.connection, id).ok()?;
        surface.frame(&watch.queue.handle(), ());
        watch.state.pending = Some(Instant::now());
        Some(false)
    }
}
