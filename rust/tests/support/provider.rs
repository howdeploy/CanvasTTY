//! The same disposable child executable for native ACP and quota lifecycle tests.
pub fn fixture(dir: &std::path::Path) -> std::path::PathBuf {
    let path = std::env::var_os("CANVASTTY_TEST_PROVIDER")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            let path = dir.join(format!("provider{}", std::env::consts::EXE_SUFFIX));
            let mut cmd = std::process::Command::new("rustc");
            // Direct rustc invocations do not pick up Cargo's RUSTFLAGS. LLVM-MinGW
            // needs the compiler runtime supplied by the Windows GNU toolchain.
            #[cfg(all(windows, target_env = "gnu"))]
            cmd.arg("-Clink-self-contained=yes");
            assert!(
                cmd.args(["--edition=2024", "tests/fixtures/provider.rs", "-o"])
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );
            path
        });
    assert!(
        path.is_absolute() && path.is_file(),
        "Missing fixture {path:?}"
    );
    path
}
