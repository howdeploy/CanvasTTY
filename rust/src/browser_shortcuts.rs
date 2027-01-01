//! Native pages receive key events before the canvas. Only claim browser shortcuts.
use eframe::egui::Key;

#[cfg(target_os = "linux")]
pub fn bind(web: &wry::WebView, send: impl Fn(Key, bool) -> bool + 'static) {
    use gtk::{
        gdk::{ModifierType as M, keys::constants as key},
        glib::Propagation,
        prelude::*,
    };
    use wry::WebViewExtUnix;
    web.webview().connect_key_press_event(move |_, event| {
        let mask = event.state();
        if !mask.contains(M::CONTROL_MASK)
            || mask.intersects(M::MOD1_MASK | M::SUPER_MASK | M::META_MASK)
        {
            return Propagation::Proceed;
        }
        let shift = mask.contains(M::SHIFT_MASK);
        // Prefer the physical key on non-Latin layouts (DOM KeyboardEvent.code in CanvasTTY).
        let code = match event.hardware_keycode() {
            23 => Key::Tab,
            28 => Key::T,
            25 if !shift => Key::W,
            46 if !shift => Key::L,
            _ => match event.keyval().to_lower() {
                key::Tab | key::ISO_Left_Tab => Key::Tab,
                key::t => Key::T,
                key::w if !shift => Key::W,
                key::l if !shift => Key::L,
                _ => return Propagation::Proceed,
            },
        };
        if send(code, shift) {
            Propagation::Stop
        } else {
            Propagation::Proceed
        }
    });
}

#[cfg(windows)]
pub fn bind(web: &wry::WebView, send: impl Fn(Key, bool) -> bool + 'static) -> Result<(), String> {
    use webview2_com::{AcceleratorKeyPressedEventHandler, Microsoft::Web::WebView2::Win32::*};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, VK_CONTROL, VK_LWIN, VK_RWIN, VK_SHIFT,
    };
    use wry::WebViewExtWindows;
    // WebView2 owns the callback. Defer all tab changes until after the native event returns.
    unsafe {
        web.controller()
            .add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                    args.PhysicalKeyStatus(&mut status)?;
                    let held = |vk: u16| GetKeyState(i32::from(vk)) < 0;
                    if status.IsKeyReleased.as_bool()
                        || status.IsMenuKeyDown.as_bool()
                        || !held(VK_CONTROL)
                        || held(VK_LWIN)
                        || held(VK_RWIN)
                    {
                        return Ok(());
                    }
                    let shift = held(VK_SHIFT);
                    let key = match status.ScanCode {
                        0x0f => Key::Tab,
                        0x14 => Key::T,
                        0x11 if !shift => Key::W,
                        0x26 if !shift => Key::L,
                        _ => return Ok(()),
                    };
                    if status.WasKeyDown.as_bool() || send(key, shift) {
                        args.SetHandled(true)?;
                    }
                    Ok(())
                })),
                &mut 0,
            )
            .map_err(|e| e.to_string())
    }
}
