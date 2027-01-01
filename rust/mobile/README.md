# Web companion

The Rust desktop serves the bundled page on loopback only after the user starts pairing. The mobile client runs in the device browser. It uses RustCrypto SRP and the same LocalLink envelope as CanvasTTY 2.2.2. The page checks its exact origin and requires a secure browser context. Session selection stays on the desktop. An additional grant allows sending text and keys. Separate grants allow closing and creating sessions in a selected folder. Grant input only to someone you trust with shell access. Shared PTY output may contain secrets. Turn off sharing to revoke the connection and release the stream buffers.

The bundled CSS comes from the [v2.2.2 web companion](https://github.com/howdeploy/CanvasTTY/tree/v2.2.2/integrations/mobile) with small adjustments for the Rust terminal view. Rust sources live here and in `src/pairing/wire.rs`. WebAssembly bindings and transport assets are checked in so desktop users need only Cargo. From the repository root with a Rust toolchain and LLVM clang and llvm-ar on PATH, run

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.130
AR_wasm32_unknown_unknown=llvm-ar CC_wasm32_unknown_unknown=clang cargo run --locked --example assets -- mobile
cargo clippy --locked --target wasm32-unknown-unknown --manifest-path mobile/Cargo.toml --target-dir target/mobile -- -D warnings
cargo test --locked -- companion:: stream_pages
```

The diagnostic build with the visual-tests feature supports `--mobile-checks ABSOLUTE_NEW_OUTPUT_DIRECTORY`. Use a temporary user profile in a visible desktop session. It starts a loopback server on a random port, creates local shells in a temporary directory and exercises the mobile page through the native WebView. The test grants only its synthetic sessions. It must run in the foreground because the client pauses its polling in hidden tabs. The optional integration test `original_mobile_client` needs a sibling v2.2.2 source checkout with its dependencies, Node with TypeScript support and `CANVASTTY_TEST_ASSETS` pointing to its assets directory.
