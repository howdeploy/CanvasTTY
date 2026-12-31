# CanvasLink

Модуль на Rust вызывает WebRTC и WebGL2 через web-sys. Если WebView не предоставляет WebGL2, готовые пиксели окна передаются через ImageData. При масштабировании используется системный ImageBitmap. В обычном режиме приложения модуль не запускается. Для соединения с планшетом CanvasTTY открывает отдельное системное окно WebView без навигации и доступа к камере, микрофону и загрузкам.

Для стандартной сборки достаточно файлов в `assets/rtc`. После изменения `rtc/src/lib.rs` выполните из корня проекта команды ниже. В проверенной сборке использованы Rust 1.96.1 и wasm-bindgen-cli 0.2.130.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked --bin wasm-bindgen
RUSTFLAGS="--remap-path-prefix=$HOME=/build" cargo build --release --target wasm32-unknown-unknown --manifest-path rtc/Cargo.toml --locked --target-dir target/rtc
wasm-bindgen --target no-modules --out-dir assets/rtc --out-name canvas --no-typescript --remove-name-section --remove-producers-section target/rtc/wasm32-unknown-unknown/release/canvastty_rtc.wasm
```

`canvas_bg.wasm` содержит скомпилированный код, `canvas.js` создан wasm-bindgen. Локальный тест с цветовой меткой и проверкой обратного ввода запускается в сборке `visual-tests` с аргументом `--cast-checks` и абсолютным путём к новому каталогу. Наличие аппаратного кодировщика определяется браузером.
