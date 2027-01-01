use std::path::PathBuf;

pub fn app() -> PathBuf {
    // A copied test executable keeps the build host's CARGO_BIN_EXE path.
    let path = std::env::var_os("CANVASTTY_TEST_APP")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_canvastty-rs")));
    assert!(
        path.is_absolute() && path.is_file(),
        "Missing test app {path:?}"
    );
    path
}
