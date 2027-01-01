//! Win32 maps both winit hand states to IDC_SIZEALL. Use Chromium's two native resources.
use eframe::egui::{Context, CursorIcon, Id};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            HTCLIENT, LoadCursorW, PostMessageW, SetCursor, WM_NCDESTROY, WM_SETCURSOR,
        },
    },
};
use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};

unsafe extern "system" fn on_cursor(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    handle: usize,
) -> LRESULT {
    // Shared handles returned by LoadCursorW live for the lifetime of the application module.
    unsafe {
        if msg == WM_SETCURSOR && w == hwnd as usize && (l as u32 & 0xffff) == HTCLIENT {
            SetCursor(handle as _);
            #[cfg(feature = "visual-tests")]
            record(handle);
            return 1;
        }
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(on_cursor), id);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
fn handle(id: u16) -> usize {
    unsafe { LoadCursorW(GetModuleHandleW(std::ptr::null()), id as usize as _) as usize }
}
pub fn sync(ctx: &Context, frame: &eframe::Frame) {
    let desired = ctx.output(|o| match o.cursor_icon {
        CursorIcon::Grab => 101u16,
        CursorIcon::Grabbing => 102,
        _ => 0,
    });
    let key = Id::new("canvas-hand");
    if desired == ctx.data(|d| d.get_temp::<u16>(key)).unwrap_or_default() {
        return;
    }
    let Ok(view) = frame.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(info) = view.as_raw() else {
        return;
    };
    let hwnd = info.hwnd.get() as HWND;
    // The hook is scoped to this window's client area, never to WebView children or resize borders.
    unsafe {
        if desired == 0 {
            RemoveWindowSubclass(hwnd, Some(on_cursor), 1);
        } else {
            let cursor = handle(desired);
            if cursor == 0 || SetWindowSubclass(hwnd, Some(on_cursor), 1, cursor) == 0 {
                return;
            }
            // Process after winit applies its stock cursor, even with pointer capture during a drag.
            PostMessageW(hwnd, WM_SETCURSOR, hwnd as usize, HTCLIENT as isize);
        }
    }
    ctx.data_mut(|d| d.insert_temp(key, desired));
}
#[test]
fn regression_windows_hand_resources_are_distinct() {
    let open = handle(101);
    let closed = handle(102);
    assert_ne!(open, 0);
    assert_ne!(closed, 0);
    assert_ne!(open, closed);
}

#[cfg(feature = "visual-tests")]
static SEEN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
#[cfg(feature = "visual-tests")]
fn record(cursor: usize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursor;
    if unsafe { GetCursor() } as usize == cursor && cursor != 0 {
        let bit = if handle(101) == cursor {
            1
        } else if handle(102) == cursor {
            2
        } else {
            0
        };
        SEEN.fetch_or(bit, std::sync::atomic::Ordering::Relaxed);
    }
}
#[cfg(feature = "visual-tests")]
pub fn verify() {
    assert_eq!(
        SEEN.load(std::sync::atomic::Ordering::Relaxed),
        3,
        "Win32 did not apply both hand cursors"
    );
}
