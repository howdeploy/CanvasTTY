//! WebKitGTK is hosted by GTK on Wayland. Upload only damaged frames and
//! deliver input to the same WebKit widget instead of synthesizing DOM scripts.
use eframe::egui::{
    self, Context, Event, Id, ImeEvent, Key, LayerId, Modifiers, MouseWheelUnit, Order,
    PointerButton, Pos2, RawInput, Rect, TextureHandle, TextureOptions, pos2,
};
use gtk::{
    gdk::{self, EventType, ModifierType, keys},
    glib::translate::ToGlibPtr,
    prelude::*,
};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};
use wry::{WebViewBuilderExtUnix, WebViewExtUnix};

pub struct WebView {
    native: wry::WebView,
    surface: Option<Rc<Surface>>,
}

impl std::ops::Deref for WebView {
    type Target = wry::WebView;
    fn deref(&self) -> &Self::Target {
        &self.native
    }
}

struct Surface {
    parent: gtk::Window,
    widget: webkit2gtk::WebView,
    dirty: Rc<Cell<bool>>,
    texture: RefCell<Option<TextureHandle>>,
    rect: Cell<Rect>,
    focused: Cell<bool>,
    pointer: Cell<Option<Pos2>>,
    buttons: Cell<u32>,
}

thread_local! {
    // One frame only. Hidden or destroyed views must never see later keystrokes.
    static VISIBLE: RefCell<Vec<Weak<Surface>>> = const {RefCell::new(Vec::new())};
}

impl WebView {
    pub fn child(native: wry::WebView) -> Self {
        Self {
            native,
            surface: None,
        }
    }

    pub fn offscreen(builder: wry::WebViewBuilder<'_>) -> wry::Result<Self> {
        // WebKitGTK never starts media inside GtkOffscreenWindow. Give the view
        // a regular GtkWindow with no desktop role, before the first map.
        let parent = gtk::Window::new(gtk::WindowType::Toplevel);
        parent.set_decorated(false);
        parent.realize();
        let configured = parent.window().as_ref().is_some_and(private_surface);
        if !configured {
            unsafe {
                parent.destroy();
            }
            return Err(wry::Error::UnsupportedWindowHandle);
        }
        let native = match builder.build_gtk(&parent) {
            Ok(v) => v,
            Err(e) => {
                unsafe {
                    parent.destroy();
                }
                return Err(e);
            }
        };
        let widget = native.webview();
        let dirty = Rc::new(Cell::new(true));
        let changed = dirty.clone();
        widget.connect_draw(move |_, _| {
            changed.set(true);
            gtk::glib::Propagation::Proceed
        });
        let surface = Surface {
            parent,
            widget,
            dirty,
            texture: RefCell::default(),
            rect: Cell::new(Rect::NOTHING),
            focused: Cell::new(false),
            pointer: Cell::new(None),
            buttons: Cell::new(0),
        };
        Ok(Self {
            native,
            surface: Some(Rc::new(surface)),
        })
    }

    pub fn set_bounds(&self, bounds: wry::Rect) -> wry::Result<()> {
        let Some(s) = &self.surface else {
            // Wry resizes the X11 container while a hidden WebKit child retains its 208px allocation.
            let widget = self.native.webview();
            let size = bounds
                .size
                .to_logical::<i32>(widget.scale_factor().max(1) as f64);
            let (width, height) = (size.width.max(1), size.height.max(1));
            if widget.size_request() != (width, height) {
                widget.set_size_request(width, height);
            }
            self.native.set_bounds(bounds)?;
            if widget.is_visible() {
                widget.size_allocate(&gtk::Allocation::new(0, 0, width, height));
            }
            return Ok(());
        };
        let size = bounds
            .size
            .to_logical::<i32>(s.widget.scale_factor().max(1) as f64);
        let max = 8192 / s.widget.scale_factor().clamp(1, 4);
        let (w, h) = (size.width.clamp(1, max), size.height.clamp(1, max));
        if s.widget.size_request() != (w, h) {
            s.widget.set_size_request(w, h);
            s.parent.resize(w, h);
            if s.parent.is_visible() {
                s.allocate(w, h);
            }
            s.dirty.set(true);
        }
        Ok(())
    }
    pub fn set_visible(&self, visible: bool) -> wry::Result<()> {
        let Some(s) = &self.surface else {
            self.native.set_visible(visible)?;
            if visible {
                let widget = self.native.webview();
                let (width, height) = widget.size_request();
                if width > 0 && height > 0 {
                    widget.size_allocate(&gtk::Allocation::new(0, 0, width, height));
                }
            }
            return Ok(());
        };
        if visible {
            if !s.parent.is_visible() {
                s.parent.show_all();
                let (w, h) = s.widget.size_request();
                if w > 0 && h > 0 {
                    s.allocate(w, h);
                }
                s.dirty.set(true);
            }
        } else {
            s.focus(false);
            s.rect.set(Rect::NOTHING);
            s.parent.hide();
            s.texture.take();
        }
        Ok(())
    }
    pub fn focus(&self) -> wry::Result<()> {
        let Some(surface) = &self.surface else {
            return self.native.focus();
        };
        surface.focus(true);
        Ok(())
    }

    pub fn focus_parent(&self) -> wry::Result<()> {
        let Some(surface) = &self.surface else {
            return self.native.focus_parent();
        };
        surface.focus(false);
        Ok(())
    }

    pub fn paint(&self, ctx: &Context, rect: Rect) {
        let Some(s) = &self.surface else { return };
        if !s.parent.is_visible() || !rect.is_positive() {
            return;
        }
        s.rect.set(rect);
        VISIBLE.with_borrow_mut(|list| {
            if !list
                .iter()
                .any(|old| std::ptr::eq(old.as_ptr(), s.as_ref()))
            {
                list.push(Rc::downgrade(s));
            }
        });
        if s.pointer.get().is_some_and(|p| rect.contains(p))
            && let Some(cursor) = s.widget.window().and_then(|window| window.cursor())
        {
            use gdk::CursorType as T;
            let icon = match cursor.cursor_type() {
                T::Xterm => egui::CursorIcon::Text,
                T::Hand1 | T::Hand2 => egui::CursorIcon::PointingHand,
                T::Watch => egui::CursorIcon::Wait,
                T::Crosshair => egui::CursorIcon::Crosshair,
                _ => egui::CursorIcon::Default,
            };
            ctx.set_cursor_icon(icon);
        }
        let mut texture = s.texture.borrow_mut();
        if s.update(&mut texture, ctx).is_none() {
            s.dirty.set(true);
        }
        if let Some(image) = texture.as_ref() {
            let id = Id::new(("webkit", image.id()));
            ctx.layer_painter(LayerId::new(Order::Foreground, id))
                .image(
                    image.id(),
                    rect,
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    egui::Color32::WHITE,
                );
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // This private toplevel owns no app widgets and is never used after drop.
        unsafe { self.parent.destroy() }
    }
}

pub fn input(raw: &mut RawInput, prefs: &serde_json::Value) {
    let mut views = VISIBLE.take();
    if views.is_empty() {
        return;
    }
    let mut active = Vec::with_capacity(views.len());
    for view in views.drain(..).rev().filter_map(|weak| weak.upgrade()) {
        if view.rect.get().is_positive() {
            active.push(view);
        }
    }
    if !raw.focused {
        for s in &active {
            s.focus(false);
        }
        return;
    }
    let modifiers = raw.modifiers;
    let (nav, capture) = crate::navigation_input(prefs, modifiers);
    raw.events.retain(|ev| {
        if reserved(ev, nav, capture) {
            return true;
        }
        if let Event::PointerButton {
            pos, pressed: true, ..
        } = ev
        {
            let target = active.iter().position(|s| s.rect.get().contains(*pos));
            for (i, s) in active.iter().enumerate() {
                s.focus(target == Some(i));
            }
        }
        !active.iter().any(|s| s.route(ev, modifiers))
    });
}

fn reserved(ev: &Event, nav: bool, capture: bool) -> bool {
    match ev {
        Event::MouseWheel { .. } => nav || capture,
        Event::PointerButton { pressed: true, .. } => nav,
        Event::Key {
            key: Key::L | Key::Tab | Key::T | Key::W,
            modifiers,
            ..
        } => modifiers.ctrl && !modifiers.alt,
        _ => false,
    }
}

#[cfg(test)]
#[test]
fn canvas_combinations_and_tab_commands_reach_the_host() {
    let key = |key, modifiers| Event::Key {
        key,
        modifiers,
        pressed: true,
        physical_key: None,
        repeat: false,
    };
    for k in [Key::L, Key::Tab, Key::T, Key::W] {
        assert!(reserved(&key(k, Modifiers::CTRL), false, false));
        assert!(!reserved(&key(k, Modifiers::NONE), false, false));
    }
    assert!(!reserved(&key(Key::A, Modifiers::CTRL), false, false));
    let wheel = Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: egui::Vec2::Y,
        modifiers: Modifiers::NONE,
    };
    assert!(!reserved(&wheel, false, false));
    assert!(reserved(&wheel, true, false));
    assert!(reserved(&wheel, false, true));
}
fn state(m: Modifiers) -> u32 {
    let mut flags = ModifierType::empty();
    flags.set(ModifierType::CONTROL_MASK, m.ctrl);
    flags.set(ModifierType::SHIFT_MASK, m.shift);
    flags.set(ModifierType::MOD1_MASK, m.alt);
    flags.set(ModifierType::META_MASK, m.mac_cmd);
    flags.bits()
}

fn private_surface(window: &gdk::Window) -> bool {
    if window.type_().name() != "GdkWaylandWindow" {
        return false;
    }
    // X11-only builds of GDK do not export this Wayland entry point.
    unsafe {
        let symbol = libc::dlsym(
            libc::RTLD_DEFAULT,
            c"gdk_wayland_window_set_use_custom_surface".as_ptr(),
        );
        if symbol.is_null() {
            return false;
        }
        let custom: unsafe extern "C" fn(*mut gdk::ffi::GdkWindow) = std::mem::transmute(symbol);
        custom(window.to_glib_none().0);
    }
    true
}

impl Surface {
    // A role-less Wayland surface never receives a desktop configure for the
    // card. Resize the GDK backing window as well, or GTK can restore its
    // original height over the next frame and squash the page on the canvas.
    fn allocate(&self, width: i32, height: i32) {
        if let Some(win) = self.parent.window() {
            win.resize(width, height);
        }
        self.parent
            .size_allocate(&gtk::Allocation::new(0, 0, width, height));
    }

    fn update(&self, texture: &mut Option<TextureHandle>, ctx: &Context) -> Option<()> {
        use gtk::cairo::{Context as Pen, Format, ImageSurface, RectangleInt};
        let (w, h) = (
            self.widget.allocated_width(),
            self.widget.allocated_height(),
        );
        if w <= 0 || h <= 0 {
            return None;
        }
        let scale = self.widget.scale_factor().clamp(1, 4);
        let size = [(w * scale) as usize, (h * scale) as usize];
        #[cfg(feature = "visual-tests")]
        if std::env::var_os("CANVASTTY_QA_WAYLAND_SIZE").is_some()
            && texture.as_ref().is_none_or(|t| t.size() != size)
        {
            eprintln!(
                "WebKit Wayland requested={:?} allocated={w}x{h} parent={:?} scale={scale} viewport-scale={} rect={:?}",
                self.widget.size_request(),
                self.parent.size(),
                ctx.pixels_per_point(),
                self.rect.get()
            );
        }
        let damaged = self.widget.window()?.update_area();
        let full = self.dirty.replace(false) || texture.as_ref().is_none_or(|t| t.size() != size);
        let (x, y, width, height) = if full {
            (0, 0, w, h)
        } else {
            let Some(region) = damaged.filter(|r| !r.is_empty()) else {
                return Some(());
            };
            let area = RectangleInt::new(0, 0, 0, 0);
            region.extents(&area);
            let (x, y) = (area.x().clamp(0, w), area.y().clamp(0, h));
            let width = (area.x().saturating_add(area.width()).min(w) - x).max(0);
            let height = (area.y().saturating_add(area.height()).min(h) - y).max(0);
            if width == 0 || height == 0 {
                return Some(());
            }
            (x, y, width, height)
        };
        let frame = ImageSurface::create(Format::ARgb32, width * scale, height * scale).ok()?;
        frame.set_device_scale(scale as f64, scale as f64);
        {
            let pen = Pen::new(&frame).ok()?;
            pen.translate(-(x as f64), -(y as f64));
            self.widget.draw(&pen);
        }
        self.dirty.set(false);
        let image = crate::tab_preview::cairo_image(frame)?;
        match texture {
            Some(t) if full => t.set(image, TextureOptions::LINEAR),
            Some(t) => t.set_partial(
                [(x * scale) as usize, (y * scale) as usize],
                image,
                TextureOptions::LINEAR,
            ),
            None => {
                *texture = Some(ctx.load_texture("Wayland WebKit", image, TextureOptions::LINEAR))
            }
        }
        Some(())
    }

    fn focus(&self, value: bool) {
        if self.focused.replace(value) == value {
            return;
        }
        if value {
            self.widget.grab_focus();
        } else {
            self.buttons.set(0);
        }
        if let Some(win) = self.widget.window() {
            let mut event = gdk::Event::new(EventType::FocusChange)
                .downcast::<gdk::EventFocus>()
                .unwrap();
            event.as_mut().window = win.to_glib_full();
            event.as_mut().in_ = i16::from(value);
            self.widget.event(&event);
        }
    }

    fn key(&self, key: keys::Key, down: bool, m: Modifiers) {
        let Some(win) = self.widget.window() else {
            return;
        };
        let mut e = gdk::Event::new(if down {
            EventType::KeyPress
        } else {
            EventType::KeyRelease
        })
        .downcast::<gdk::EventKey>()
        .unwrap();
        let display = self.widget.display();
        if let Some(device) = display.default_seat().and_then(|s| s.keyboard()) {
            e.set_device(Some(&device));
        }
        let data = e.as_mut();
        // gdk_event_free releases the event's own reference to this GdkWindow.
        data.window = win.to_glib_full();
        data.state = state(m);
        data.keyval = *key;
        data.time = timestamp();
        if let Some(map) = gdk::Keymap::for_display(&display)
            && let Some(entry) = map.entries_for_keyval(*key).first()
        {
            data.hardware_keycode = entry.keycode() as u16;
            data.group = entry.group() as u8;
        }
        self.widget.event(&e);
    }

    fn route(&self, ev: &Event, mods: Modifiers) -> bool {
        let rect = self.rect.get();
        match ev {
            Event::PointerMoved(pos) => {
                self.pointer.set(Some(*pos));
                if !rect.contains(*pos) && self.buttons.get() == 0 {
                    return false;
                }
                self.pointer_event(EventType::MotionNotify, *pos, mods, 0, egui::Vec2::ZERO);
                return false;
            }
            Event::PointerGone => {
                self.pointer.set(None);
                return false;
            }
            Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            } => {
                self.pointer.set(Some(*pos));
                let number = match button {
                    PointerButton::Primary => 1,
                    PointerButton::Middle => 2,
                    PointerButton::Secondary => 3,
                    PointerButton::Extra1 => 8,
                    PointerButton::Extra2 => 9,
                };
                let mask = 1 << (number + 7);
                let buttons = self.buttons.get();
                if *pressed && !rect.contains(*pos) || !pressed && buttons & mask == 0 {
                    return false;
                }
                self.pointer_event(
                    if *pressed {
                        EventType::ButtonPress
                    } else {
                        EventType::ButtonRelease
                    },
                    *pos,
                    *modifiers,
                    number,
                    egui::Vec2::ZERO,
                );
                self.buttons.set(if *pressed {
                    buttons | mask
                } else {
                    buttons & !mask
                });
            }
            Event::MouseWheel {
                delta,
                unit,
                modifiers,
            } => {
                let Some(pos) = self.pointer.get().filter(|p| rect.contains(*p)) else {
                    return false;
                };
                let lines = match unit {
                    MouseWheelUnit::Point => *delta / 40.,
                    MouseWheelUnit::Line => *delta,
                    MouseWheelUnit::Page => *delta * rect.height() / 40.,
                };
                self.pointer_event(EventType::Scroll, pos, *modifiers, 0, -lines);
            }
            _ if !self.focused.get() => return false,
            Event::Key {
                key,
                pressed,
                modifiers,
                ..
            } => {
                if let Some(value) = special(*key, *modifiers) {
                    self.key(value, *pressed, *modifiers);
                }
            }
            Event::Text(text) | Event::Ime(ImeEvent::Commit(text)) => {
                for c in text.chars().filter(|c| !c.is_control()) {
                    let key = keys::Key::from_unicode(c);
                    self.key(key, true, mods);
                    self.key(key, false, mods);
                }
            }
            Event::Paste(text) => webkit2gtk::WebViewExt::execute_editing_command_with_argument(
                &self.widget,
                "InsertText",
                text,
            ),
            Event::Copy => webkit2gtk::WebViewExt::execute_editing_command(&self.widget, "Copy"),
            Event::Cut => webkit2gtk::WebViewExt::execute_editing_command(&self.widget, "Cut"),
            _ => return false,
        }
        true
    }

    fn pointer_event(
        &self,
        kind: EventType,
        pos: Pos2,
        mods: Modifiers,
        button: u32,
        scroll: egui::Vec2,
    ) {
        let Some(win) = self.widget.window() else {
            return;
        };
        let r = self.rect.get();
        let local = (pos - r.min) / r.size();
        let x = local.x as f64 * self.widget.allocated_width() as f64;
        let y = local.y as f64 * self.widget.allocated_height() as f64;
        let mut event = gdk::Event::new(kind);
        if let Some(device) = self
            .widget
            .display()
            .default_seat()
            .and_then(|s| s.pointer())
        {
            event.set_device(Some(&device));
        }
        let state = state(mods) | self.buttons.get();
        macro_rules! coords {
            ($e:ty) => {{
                let ev = event.downcast_mut::<$e>().unwrap().as_mut();
                ev.window = win.to_glib_full();
                ev.time = timestamp();
                ev.state = state;
                ev.x = x;
                ev.y = y;
                ev.x_root = x;
                ev.y_root = y;
                ev
            }};
        }
        match kind {
            EventType::Scroll => {
                let ev = coords!(gdk::EventScroll);
                ev.direction = gdk::ffi::GDK_SCROLL_SMOOTH;
                ev.delta_x = scroll.x as f64;
                ev.delta_y = scroll.y as f64;
            }
            EventType::MotionNotify => {
                coords!(gdk::EventMotion);
            }
            _ => coords!(gdk::EventButton).button = button,
        }
        self.widget.event(&event);
    }
}

fn timestamp() -> u32 {
    (gtk::glib::monotonic_time() / 1000) as u32
}

fn special(key: Key, m: Modifiers) -> Option<keys::Key> {
    use keys::constants as k;
    Some(match key {
        Key::Enter => k::Return,
        Key::Escape => k::Escape,
        Key::Tab if m.shift => k::ISO_Left_Tab,
        Key::Tab => k::Tab,
        Key::Backspace => k::BackSpace,
        Key::ArrowUp => k::Up,
        Key::ArrowDown => k::Down,
        Key::ArrowLeft => k::Left,
        Key::ArrowRight => k::Right,
        Key::Home => k::Home,
        Key::End => k::End,
        Key::Insert => k::Insert,
        Key::Delete => k::Delete,
        Key::PageUp => k::Page_Up,
        Key::PageDown => k::Page_Down,
        k if k
            .name()
            .strip_prefix('F')
            .is_some_and(|v| v.parse::<u8>().is_ok()) =>
        {
            keys::Key::from_name(k.name())
        }
        k if m.ctrl || m.alt => {
            keys::Key::from_unicode(k.name().chars().next()?.to_ascii_lowercase())
        }
        _ => return None, // Printable keys also arrive as composed Text.
    })
}

#[cfg(feature = "visual-tests")]
#[path = "checks.rs"]
mod checks;
#[cfg(feature = "visual-tests")]
pub use checks::Probe;
