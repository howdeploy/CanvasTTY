# CanvasTTY Rust 0.10.8

[Русская версия](README.ru.md) · [Build guide](BUILD.md) · [Feature map](MAP.md) · [Mac Dock check](VM-CHECKS.md#qa-0106) · [0.10.5 test report](VM-CHECKS.md#qa-0105)

**0.10.8 prerelease.** This build fixes session recovery, terminal input on Windows and editing on the canvas. Bugs may remain.

Choose where terminal links open in **Settings → Controls → Open links**. Select CanvasTTY or the external browser for direct opening. With **Ask** selected, the gear in the link dialog takes you to that setting. A fresh clone includes the application, tests and prebuilt WebAssembly modules. Six static canvas wallpapers, Night Coast, previews and 29,240 CJK codepoints are built in and available offline.

This native Rust port follows [CanvasTTY v2.2.2](https://github.com/howdeploy/CanvasTTY/tree/v2.2.2). Arrange terminals, coding agents, browser tabs, notes, project folders and media on one canvas. The application has a separate workspace and can run alongside the original.

Ghostty mode uses the original libghostty-vt 1.0.2 WebAssembly library running in Wasmi. The Rust application handles the window, PTY, drawing and input. Alacritty provides selection, search, terminal replies and the xterm compatibility grid. See [terminal integration](rust/research/terminal.md).

## Try the desktop build

Unpack the archive for your platform. From `CanvasTTY-Rust`, run `./canvastty-rs --test-profile` on Linux or `canvastty-rs.exe --test-profile` on Windows. Keep `WebView2Loader.dll` next to the Windows executable. On macOS, run `open -n "CanvasTTY Rust.app" --args --test-profile`. The Mac app is signed locally and has not been notarized.

## Build from source

Use stable Rust with the 2024 edition. Windows requires the Windows SDK with Visual Studio C++ tools or MinGW with windres, WebView2 Runtime and the matching WebView2Loader.dll. macOS requires Apple command line tools, Metal and system WebKit. The full Linux build needs GTK 3, WebKitGTK 4.1, OpenGL and GStreamer. The 0.10.8 Linux builds tested on Debian 13 require glibc 2.39 or newer.

On Debian 12 the development packages can be installed with

```sh
sudo apt install build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev \
  libdbus-1-dev libxkbcommon-x11-dev libgstreamer1.0-dev \
  libgstreamer-plugins-base1.0-dev libgstreamer-plugins-bad1.0-dev
```

From the project root, run

```sh
cargo build --locked --release
cargo test --locked --workspace --no-fail-fast
cargo test --locked --examples
cargo run --locked --release -- --test-profile
```

The last command uses a separate versioned test profile that persists between launches. On first use, it reads the normal Rust workspace’s language, appearance, launcher choices and terminal link preference. If no readable native workspace exists, it reads those choices from CanvasTTY's settings.json. It does not copy commands, accounts, sessions, permissions or local assets. An interactive window checks the quotas of selected HOME providers. Pass `--test-profile --no-limit-reads` to skip those requests. The separate test workspace leaves usage history collection off. Terminals still run with your operating system account. Start without the flag for the normal Rust profile. Only one writer can hold a profile lock.

If Codex is temporarily unavailable, HOME can show the weekly percentage from a local session log. A yellow marker and a tooltip indicate the failed refresh. Plugins receive the `unavailable` status in this case.

**Starting a session.** The arrow turns into a progress indicator while a local agent session starts. A failed launch keeps your choices and displays the error next to the launch controls. A short notification confirms success.

**Bypass.** Selecting this mode in Codex always displays a risk notice. Codex can run commands without its sandbox or approval prompts. The notice states whether separate OS isolation still applies. The first arrow press asks for confirmation. The second remembers your consent for this CLI in this workspace and starts the session. Later launches take one press after selecting Bypass, even after a restart or a change between Agent and Orchestrator. Another CLI or a fresh workspace requires separate consent. Bypass cannot be a launch default. A failed launch does not clear confirmed consent.

**Terminal colors.** When a launcher sets `TERM=dumb` or `CODEX_CI=1`, CanvasTTY clears the inherited `NO_COLOR` flag for new sessions. In other environments it preserves the flag.

**Closing a terminal.** The close button, menu command and assigned shortcut close the terminal or agent card immediately and stop its processes. For a plugin-managed environment you can keep its data, remove it or cancel. The window confirmation setting applies to quitting CanvasTTY.

## Working with a canvas

Use **Send to agent…** on an open remark, a material or the empty canvas. Review the selected versions, references, editable files and optional results folder. Only Codex and Claude Code can receive an automatic Enter after a visible paste. For other CLIs, review the inserted message and submit it manually. The [handoff guide](rust/research/files.md#передача-агенту) explains storage limits and reports.

1. Choose **Terminal** on Home. Drag its title bar, resize from an edge and press **Home** to return to the launcher. Use **Ctrl+Shift+F** for terminal search, **Ctrl+D** to restart after exit and **F2** to rename.
2. Open **Settings → Agents** to discover installed CLIs. Choose a provider, directory and launch profile. For delegation, turn on agent control and select **Orchestrator** in a supported session. Authorize trusted provider hooks when prompted.
3. Drop a document onto the canvas to review versions and add remarks. Open **Files** to browse a project. Save a workspace preset and choose a session restore mode. Continuing a conversation requires the provider's own history.
4. Go to **Settings → Appearance → Terminal borders and themes**. Choose **Frames**, **Canvas** or **Terminal backgrounds**. Click a card with a download icon and size. Click it again to apply the theme. **Download all themes** installs 143 terminal backgrounds, six live themes and six frame sets from CanvasTTY 2.2.2 on GitHub. The full download is 115.6 MiB and takes about 139 MiB on disk. If you cancel or restart the app, click the button again to download the remaining themes.
5. Use **Ctrl+,** and **Ctrl+K** for settings and the command palette. On macOS use **⌘,** and **⌘K**.

Right-click the canvas to create a region. Name it, choose a color and press Enter to confirm or Escape to cancel. Drag the title to move the region and its enclosed cards. Drag a side or corner to resize it. Right-click a material header to pin a version. In Files, press Ctrl+P or ⌘P to select the search field. On empty canvas space, Ctrl+V or ⌘V pastes a local file list or image.

Clearing website data closes tabs and resets site permissions. Downloaded files and the [local browser command log](rust/research/browser.md#журнал-команд-браузера) remain on disk.

## Compatibility

The first normal launch can read compatible settings, folders, notes, presets, project history, terminal descriptors, tab URLs, wallpaper and material data from the reference app. Active grants, executable overrides, credentials and website permissions are excluded. Imported account routes are disabled until reviewed. Existing Rust preview files are preserved. The new `workspace-v2.json` has a 32 MiB cap and is replaced atomically. Saved browser URLs omit queries and fragments.

The application uses system WebViews and native terminal APIs. The six Rust WebAssembly modules ship with generated wasm-bindgen bindings. The WebViews also load HTML and CSS. External CLIs and third-party JavaScript plugin services require their respective runtimes. The desktop runs without Electron. Downloaded themes stay in the local profile. Older installations can still use a local `themes` directory.

See the [build and packaging guide](BUILD.md) for Windows loader placement, regenerating WebAssembly and offline previews, assembling portable distributions and running the native GUI checks. The [VM report](VM-CHECKS.md) distinguishes live runs from target checks.

## Contributors

[@Nezeronxer](https://github.com/Nezeronxer) · [Teo (@teo-nex)](https://github.com/teo-nex)

[MIT license](LICENSE) · [Assets](assets/README.md) · [Instrument Sans](assets/InstrumentSans-OFL.txt) · [Noto Sans SC](assets/NotoSansSC-OFL.txt) · [Lucide](assets/Lucide-LICENSE.txt)
