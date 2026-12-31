//! Native child views except on Wayland, which cannot parent Wry's X11 child.
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(all(target_os = "linux", feature = "visual-tests"))]
pub use wayland::Probe;
#[cfg(target_os = "linux")]
pub use wayland::{WebView, input};
#[cfg(not(target_os = "linux"))]
pub use wry::WebView;

pub fn build<'a>(
    builder: wry::WebViewBuilder<'a>,
    frame: &'a impl wry::raw_window_handle::HasWindowHandle,
) -> Result<WebView, String> {
    #[cfg(target_os = "linux")]
    {
        use raw_window_handle::RawWindowHandle;
        if matches!(
            frame.window_handle().map_err(|e| e.to_string())?.as_raw(),
            RawWindowHandle::Wayland(_)
        ) {
            return WebView::offscreen(builder).map_err(|e| e.to_string());
        }
    }
    let web = builder.build_as_child(frame).map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    let web = WebView::child(web);
    Ok(web)
}

/// The Rust test harness can use a different OS thread even with --test-threads=1.
/// GTK has exactly one main thread per process, so each desktop fixture needs its own one.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn separate_gtk_test(path: &str) -> bool {
    let name = path.split_once("::").expect("qualified test").1;
    if std::env::var("CANVASTTY_GTK_FIXTURE").as_deref() == Ok(name) {
        // WebKit can block inside GTK before the event-loop timeout runs.
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(120));
            eprintln!("GTK fixture exceeded 120 seconds");
            std::process::exit(124);
        });
        return false;
    }
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            name,
            "--nocapture",
            "--color",
            "never",
        ])
        .env("CANVASTTY_GTK_FIXTURE", name)
        .env("GSETTINGS_BACKEND", "memory")
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success() && log.contains("1 passed"),
        "GTK fixture {name} did not pass: {log}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    true
}
