# OpenCode, Pi and OMP hooks

The application builds the hook package in a private temporary directory for the lifetime of the card. It keeps OpenCode settings in the process environment. OpenCode 1 reads the server function. OpenCode 2 uses [the setup API](https://opencode.ai/docs/build/plugins/server) and a [standalone server](https://opencode.ai/docs/cli/) for each terminal using hooks. The helper checks the selected CLI version in the PTY. A private server receives only the current launch configuration. The package does not install anything in the project.

The implementation is Rust compiled to WebAssembly. OpenCode imports the generated ES module through a short package entry point. The CLI runtime provides the Node-compatible process API. The GUI does not run a Node process for ordinary terminals. The pre-tool check uses the same native guard as Codex, Claude and Qwen. Failure to get a guard response stops the checked action. One-time approvals require the separate, version-specific permission in CanvasTTY.

Build from the repository root, with the same WebAssembly target and wasm-bindgen 0.2.130 as [the DOM module](../dom/README.md).

```sh
cargo run --locked --example assets -- wasm hooks
cargo build --locked --bin canvastty-rs
CANVASTTY_TEST_APP="$PWD/target/debug/canvastty-rs" cargo test --locked --bin canvastty-rs -- --include-ignored guard::opencode
```

### Pi and OMP

With status hooks enabled, each launch gets a temporary `--extension` entry point. The extension forwards the root session ID and turn status through the local host. It ignores nested agents. Switching, branching and forking update the linked conversation. These clients do not provide the CanvasTTY pre-tool guard. A launch that requires this protection is refused.

The SDK checks above require Node.js. The following additional test uses [Pi 1.12.0](https://github.com/earendil-works/pi/releases/tag/v1.12.0) and [OMP 19.8.16](https://github.com/can1357/oh-my-pi/releases/tag/v19.8.16) directly. Run it in a disposable account with loopback available and absolute paths to the executables. The test creates temporary homes, configures a local chat server, starts both clients in RPC mode in turn, checks the current session, sends a message and opens another conversation. It requires no account key.

```sh
cargo build --locked --features visual-tests --bin canvastty-rs
export CANVASTTY_TEST_APP="$PWD/target/debug/canvastty-rs"
export CANVASTTY_TEST_PI=/path/to/pi CANVASTTY_TEST_OMP=/path/to/omp
cargo test --locked --features visual-tests --bin canvastty-rs -- --ignored --nocapture \
  --exact guard::opencode::session_tests::actual_pi_and_omp_bind_the_extension_to_their_rpc_session
```

On Windows, use the `.exe` paths and set each environment variable in the current shell. The expected result is one passing test with both clients reporting the switch.

### Pi in Podman or OpenShell

The `hooks` build also compiles `hooks/examples/container_pi.rs` with the SDK bindings shared in `hooks/src/pi.rs`. The generated `assets/hooks/pi.mjs` carries the compressed WebAssembly bytes. The container needs its usual Pi runtime, a POSIX shell and a writable temporary directory for the optional status channel. The shell removes the temporary file on normal exit. If it cannot create the file, the CLI still starts. Session changes made inside the CLI then cannot update the card automatically.

On a disposable Linux or macOS account, use the same `CANVASTTY_TEST_PI` as above. This test invokes the exact inner shell command and supplies a loopback model. It exercises a fresh session, a continuation, a fork and a continuation of that fork.

```sh
cargo test --locked --features visual-tests --bin canvastty-rs -- --ignored --exact \
  container::tests::actual_pi_in_a_container_shell_creates_resumes_and_forks_a_conversation
```

See the [container and profile checks](../rust/research/agents.md#pi-в-контейнере) for the independent Podman test.

### OpenCode

For the OpenCode 2 test use a fresh test home, compile tests/fixtures/opencode.rs as a separate program, set CANVASTTY_TEST_OPENCODE to the absolute path to a test CLI, and pass the absolute path to the fixture program after --opencode-checks in a visual-tests build. A loopback endpoint sends a single file-write request outside its temporary project but still within the temporary test root. The test checks the reason received by the model, the file's absence, the final answer, the session ID and the idle state. The TUI test in [the acceptance log](../VM-CHECKS.md) also checks a follow-up answer in an agent chain.

These checks cover recognized tool inputs. They depend on the external CLI loading hooks, and do not provide operating-system isolation.
