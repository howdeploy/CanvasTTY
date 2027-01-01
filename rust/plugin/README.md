# Plugin WebView API

The JavaScript bindings under `assets/plugin` load a Rust WebAssembly module. The native Rust host checks each request against the installed package, its active digest, declared permissions and separate API grant. Browser and launcher requests still need confirmation. Per-plugin storage is capped at 64 KiB and keyed by source and plugin ID.

To regenerate the checked-in bindings with Rust and wasm-bindgen 0.2.130, run these commands from the repository root.

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.130
RUSTFLAGS="--remap-path-prefix=$HOME=/build" cargo build --locked --release --target wasm32-unknown-unknown --manifest-path plugin/Cargo.toml --target-dir target/plugin
wasm-bindgen --target no-modules --out-dir assets/plugin --out-name canvas --no-typescript --remove-name-section --remove-producers-section target/plugin/wasm32-unknown-unknown/release/canvastty_plugin.wasm
```

Run `cargo test --locked plugins::` to check storage, permissions, placement and gestures. A build with `--features visual-tests` also accepts `--plugin-checks /absolute/new-output-directory` on a desktop with WebView support. Set `CANVASTTY_TEST_ASSETS` to the absolute path of the upstream v2.2.2 assets directory. This test accepts only the unmodified `examples/plugins/studio-kit` example next to those assets. It uses a temporary workspace and checks denial, HOME state, note restoration, a related window, refusal to launch Codex and revocation. Keep test profiles separate from your normal desktop.
