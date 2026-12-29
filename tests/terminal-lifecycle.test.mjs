import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import * as terminalShortcuts from "../src/renderer/src/features/terminal/terminalShortcuts.ts";
import { keyboardPresetShortcuts } from "../src/shared/contracts.ts";
import { matchesShortcut } from "../src/renderer/src/lib/shortcuts.ts";
import { transform } from "esbuild";

const terminalCardPath = new URL(
  "../src/renderer/src/features/terminal/TerminalCard.tsx",
  import.meta.url
);
const appStylesPath = new URL("../src/renderer/src/styles/app.css", import.meta.url);
const terminalManagerPath = new URL("../src/main/services/TerminalManager.ts", import.meta.url);
const contractsPath = new URL("../src/shared/contracts.ts", import.meta.url);

function extractTerminalKeyHandlerBody(source) {
  return source.match(/const handleTerminalKeyEvent = \([\s\S]*?\): boolean => \{([\s\S]*?)^    \};/m)?.[1];
}

function terminalKeyHandler(body, scope) {
  const baseTerminal = { hasSelection: () => false, isNormalBuffer: () => true, isMounted: () => true };
  const terminal = scope.terminal
    ? {
      ...baseTerminal,
      ...scope.terminal,
      isMounted: scope.terminal.isMounted ?? (() => (scope.terminalRef ? scope.terminalRef.current === scope.terminal : true))
    }
    : baseTerminal;
  const values = {
    ...terminalShortcuts, matchesShortcut,
    nativeEditorRef: { current: null },
    shortcutsRef: { current: keyboardPresetShortcuts("macos") },
    sessionExited: { current: false },
    terminalHost: { current: null },
    ...scope,
    terminal
  };
  values.terminalRuntime = scope.terminalRuntime ?? scope.window?.canvasTTY.terminal;
  return new Function(...Object.keys(values), `return (event) => {${body}}`)(...Object.values(values));
}

test("actual Codex handler preserves Enter modifiers before xterm can collapse them", async () => {
  const source = await readFile(terminalCardPath, "utf8");
  const body = extractTerminalKeyHandlerBody(source);
  assert.ok(body);
  const writes = [];
  const window = { canvasTTY: {
    window: { isMacOS: true },
    terminal: { input: (id, sequence) => writes.push([id, sequence]) }
  } };
  const handler = terminalKeyHandler(body, { window, session: { id: "draft", provider: "codex" } });
  for (const code of ["Enter", "NumpadEnter"]) {
    for (const [modifiers, sequence] of [
      [{}, "\r"], [{ shiftKey: true }, "\u001b[13;2u"], [{ metaKey: true }, "\u001b[13;9u"],
      [{ ctrlKey: true }, "\u001b[13;5u"], [{ altKey: true }, "\u001b[13;3u"],
      [{ metaKey: true, shiftKey: true }, "\u001b[13;10u"]
    ]) {
      let prevented = false;
      let stopped = false;
      const event = { type: "keydown", key: "Enter", code, ctrlKey: false, altKey: false,
        shiftKey: false, metaKey: false, ...modifiers,
        preventDefault() { prevented = true; }, stopPropagation() { stopped = true; } };
      assert.equal(handler(event), false, "xterm must not encode these keys as identical CR bytes");
      assert.deepEqual([prevented, stopped, writes.pop()], [true, true, ["draft", sequence]]);
    }
  }
  for (const modifiers of [{ type: "keyup" }, { isComposing: true }]) {
    assert.equal(handler({ type: "keydown", key: "Enter", code: "Enter", ctrlKey: false, altKey: false,
      shiftKey: false, metaKey: false, ...modifiers }), true);
  }
  assert.deepEqual(writes, []);
});

test("Command+A forwards Codex bytes without claiming stock draft selection and leaves other providers alone", async () => {
  const source = await readFile(terminalCardPath, "utf8");
  const body = extractTerminalKeyHandlerBody(source);
  assert.ok(body, "the terminal's actual keyboard handler must be located");
  const calls = [];
  const terminal = { clearSelection: () => calls.push("clear"), hasSelection: () => false };
  const window = { canvasTTY: {
    window: { isMacOS: true },
    terminal: { input: (id, sequence) => calls.push([id, sequence]) }
  } };
  const event = {
    type: "keydown", key: "ф", code: "KeyA", metaKey: true,
    ctrlKey: false, shiftKey: false, altKey: false,
    preventDefault: () => calls.push("prevent"),
    stopPropagation: () => calls.push("stop")
  };
  const codex = terminalKeyHandler(body, { window, session: { id: "codex-qa", provider: "codex" }, terminal });
  assert.equal(codex(event), false);
  assert.deepEqual(calls, ["prevent", "stop", "clear", ["codex-qa", "\u001b[97;9u"]]);
  calls.length = 0;
  for (const provider of ["terminal", "claude", "gemini"]) {
    const handler = terminalKeyHandler(body, { window, session: { id: provider, provider }, terminal });
    assert.equal(handler(event), true);
  }
  for (const change of [
    { type: "keyup" }, { ctrlKey: true }, { shiftKey: true }, { altKey: true },
    { key: "F2", code: "F2", metaKey: false },
    { key: "Home", code: "Home", metaKey: false }
  ]) assert.equal(codex({ ...event, ...change }), true);
  assert.deepEqual(calls, []);
});

test("the actual editor routing uses launch transports, preserves bundled keys and yields freed chords to search", async () => {
  const source = await readFile(terminalCardPath, "utf8");
  const body = extractTerminalKeyHandlerBody(source);
  assert.ok(body);
  const stock = {
    submit: "F5", submitAlternate: "Ctrl+Enter", submitSuper: "Meta+Enter", newline: "F6", selectAll: "",
    submitSequence: "\r", newlineSequence: "\u001b[13;2u"
  };
  const bundled = { submit: "F5", submitAlternate: "Ctrl+Enter", submitSuper: "Meta+Enter", newline: "F6", selectAll: "Meta+A" };
  const fixture = (editor) => {
    const calls = [];
    const shortcutsRef = { current: { ...keyboardPresetShortcuts("macos"), terminalSearch: "Ctrl+Enter" } };
    const handler = terminalKeyHandler(body, {
      nativeEditorRef: { current: editor }, shortcutsRef,
      window: { canvasTTY: { window: { isMacOS: true }, terminal: { input: (id, data) => calls.push([id, data]) } } },
      session: { id: "draft", provider: "codex" },
      terminal: { hasSelection: () => false, clearSelection: () => calls.push("clear") },
      searchOpenRef: { current: false }, setSearchOpen: (open) => calls.push(["search", open])
    });
    const event = (patch = {}) => ({
      type: "keydown", key: "Enter", code: "Enter", ctrlKey: false, shiftKey: false, metaKey: false, altKey: false,
      preventDefault: () => calls.push("prevent"), stopPropagation: () => calls.push("stop"), ...patch
    });
    return { calls, handler, event, shortcutsRef };
  };
  for (const [editor, rows] of [
    [stock, [[{ key: "F5", code: "F5" }, "\r"], [{ ctrlKey: true }, "\r"], [{ metaKey: true }, "\r"],
      [{ key: "F6", code: "F6" }, "\u001b[13;2u"]]],
    [bundled, [[{ key: "F5", code: "F5" }, "\u001b[15;1~"], [{ ctrlKey: true }, "\u001b[13;5u"],
      [{ metaKey: true }, "\u001b[13;9u"], [{ key: "F6", code: "F6" }, "\u001b[17;1~"]]]
  ]) {
    for (const [patch, sequence] of rows) {
      const f = fixture(editor);
      assert.equal(f.handler(f.event(patch)), false);
      assert.deepEqual(f.calls, ["prevent", "stop", ["draft", sequence]]);
    }
  }
  const live = fixture(stock);
  live.shortcutsRef.current = { ...live.shortcutsRef.current, codexSubmit: "F8" };
  live.handler(live.event({ key: "F5", code: "F5" }));
  assert.deepEqual(live.calls, ["prevent", "stop", ["draft", "\r"]], "settings cannot rewrite the launch snapshot");
  const freed = fixture({ ...stock, submitAlternate: "F7" });
  assert.equal(freed.handler(freed.event({ ctrlKey: true })), false);
  assert.deepEqual(freed.calls, ["prevent", "stop", ["search", true]], "freed Ctrl+Enter belongs to search, not the generic Enter fallback");
  const selection = fixture(bundled);
  selection.handler(selection.event({ key: "ф", code: "KeyA", metaKey: true }));
  assert.deepEqual(selection.calls, ["prevent", "stop", "clear", ["draft", "\u001b[97;9u"]]);
  for (const patch of [
    { key: "F5", code: "F5", type: "keyup" }, { key: "F5", code: "F5", isComposing: true },
    { key: "ф", code: "KeyA", metaKey: true, isComposing: true }, { ctrlKey: true, isComposing: true },
    { key: "F2", code: "F2" }
  ]) {
    const f = fixture({ ...stock, submitAlternate: "F7" });
    assert.equal(f.handler(f.event(patch)), true, "keyup, composition and unrelated keys remain with xterm/IME");
    assert.deepEqual(f.calls, []);
  }
});

test("clipboard replies cannot paste into a restarted or exited session while normal text and image paste stay intact", async () => {
  const source = await readFile(terminalCardPath, "utf8");
  const body = extractTerminalKeyHandlerBody(source);
  assert.ok(body, "exercise the terminal's actual keyboard handler");
  const event = {
    type: "keydown", key: "м", code: "KeyV", metaKey: true,
    ctrlKey: false, shiftKey: false, altKey: false,
    preventDefault() {}, stopPropagation() {}
  };
  const tick = () => new Promise((resolve) => setImmediate(resolve));
  const deferred = () => {
    let resolve;
    const promise = new Promise((done) => { resolve = done; });
    return { promise, resolve };
  };
  const fixture = (preset = "macos", provider = "codex") => {
    const image = deferred();
    const text = deferred();
    const calls = [];
    const reads = { image: 0, text: 0 };
    const terminal = { hasSelection: () => false, paste: (value) => calls.push(["text", value]) };
    const terminalRef = { current: terminal };
    const sessionExited = { current: false };
    const sessionStartedAt = { current: 1 };
    const window = { canvasTTY: {
      window: { isMacOS: preset === "macos", platform: preset === "windows" ? "win32" : "darwin" },
      clipboard: {
        hasImage: () => { reads.image++; return image.promise; },
        readText: () => { reads.text++; return text.promise; }
      },
      terminal: { input: (id, sequence) => calls.push([id, sequence]) }
    } };
    const handler = terminalKeyHandler(body, { window, session: { id: "same-card", provider }, terminal,
      shortcutsRef: { current: keyboardPresetShortcuts(preset) },
      terminalRef, sessionExited, sessionStartedAt });
    return { handler, image, text, calls, reads, terminalRef, sessionExited, sessionStartedAt };
  };
  const normalText = fixture();
  assert.equal(normalText.handler(event), false);
  normalText.image.resolve(false);
  await tick();
  normalText.text.resolve("ordinary clipboard text");
  await tick();
  assert.deepEqual(normalText.calls, [["text", "ordinary clipboard text"]]);
  const normalImage = fixture();
  assert.equal(normalImage.handler(event), false);
  normalImage.image.resolve(true);
  await tick();
  assert.deepEqual(normalImage.calls, [["same-card", "\u0016"]]);
  assert.equal(normalImage.reads.text, 0);

  const windowsPaste = { ...event, metaKey: false, ctrlKey: true };
  for (const shiftKey of [false, true]) {
    const screenshot = fixture("windows");
    assert.equal(screenshot.handler({ ...windowsPaste, shiftKey }), false);
    assert.equal(screenshot.reads.image, 1, "Windows paste checks the native image clipboard");
    screenshot.image.resolve(true);
    await tick();
    assert.deepEqual(screenshot.calls, [["same-card", "\u0016"]], "send the CLI image shortcut once, without bracketed paste");
    assert.equal(screenshot.reads.text, 0);
  }
  const windowsText = fixture("windows");
  windowsText.handler({ ...windowsPaste, shiftKey: true });
  windowsText.image.resolve(false);
  await tick();
  windowsText.text.resolve("multiline\nclipboard text");
  await tick();
  assert.deepEqual(windowsText.calls, [["text", "multiline\nclipboard text"]]);

  const literal = fixture("windows");
  literal.handler(windowsPaste);
  literal.image.resolve(false);
  await tick();
  assert.deepEqual(literal.calls, [["same-card", "\u0016"]]);
  assert.equal(literal.reads.text, 0, "unbound Ctrl+V keeps native CLI semantics without pasting clipboard text");
  const otherCli = fixture("windows", "terminal");
  assert.equal(otherCli.handler(windowsPaste), true);
  assert.deepEqual(otherCli.reads, { image: 0, text: 0 });
  for (const patch of [{ type: "keyup" }, { altKey: true }, { isComposing: true }]) {
    const ignored = fixture("windows");
    assert.equal(ignored.handler({ ...windowsPaste, ...patch }), true);
    assert.deepEqual(ignored.reads, { image: 0, text: 0 });
  }
  const staleWindows = fixture("windows");
  staleWindows.handler(windowsPaste);
  staleWindows.sessionStartedAt.current++;
  staleWindows.image.resolve(true);
  await tick();
  assert.deepEqual(staleWindows.calls, [], "Windows image reply cannot reach a restarted session");

  for (const imageValue of [false, true]) {
    const restarted = fixture();
    restarted.handler(event);
    restarted.sessionExited.current = true;
    restarted.sessionStartedAt.current = 2;
    restarted.sessionExited.current = false;
    restarted.image.resolve(imageValue);
    await tick();
    assert.deepEqual(restarted.calls, [], "first clipboard reply must not reach a later launch");
    assert.equal(restarted.reads.text, 0);
  }
  const restartedDuringText = fixture();
  restartedDuringText.handler(event);
  restartedDuringText.image.resolve(false);
  await tick();
  assert.equal(restartedDuringText.reads.text, 1);
  restartedDuringText.sessionExited.current = true;
  restartedDuringText.sessionStartedAt.current = 2;
  restartedDuringText.sessionExited.current = false;
  restartedDuringText.text.resolve("stale clipboard text");
  await tick();
  assert.deepEqual(restartedDuringText.calls, [], "second clipboard reply must not reach a later launch");

  for (const invalidate of [(run) => { run.sessionExited.current = true; }, (run) => { run.terminalRef.current = null; }]) {
    const run = fixture();
    run.handler(event);
    invalidate(run);
    run.image.resolve(true);
    await tick();
    assert.deepEqual(run.calls, [], "an exited or unmounted session rejects pending paste");
  }
  const alreadyExited = fixture();
  alreadyExited.sessionExited.current = true;
  assert.equal(alreadyExited.handler(event), false);
  assert.equal(alreadyExited.reads.image, 0);
  const nativeKeys = fixture();
  for (const change of [
    { metaKey: false, ctrlKey: true }, { altKey: true }, { shiftKey: true },
    { metaKey: false, key: "F2", code: "F2" }, { metaKey: false, key: "Home", code: "Home" }
  ]) assert.equal(nativeKeys.handler({ ...event, ...change }), true);
  assert.deepEqual(nativeKeys.reads, { image: 0, text: 0 });
  assert.deepEqual(nativeKeys.calls, []);
});

test("palette changes retheme the live xterm without recreating it", async () => {
  const source = await readFile(terminalCardPath, "utf8");
  const mountDependencies = effectDependenciesContaining(source, "new Terminal({");
  assert.equal(mountDependencies, "session.id, terminalEngine");
  const marker = source.indexOf("terminal.options.theme =");
  assert.notEqual(marker, -1);
  const start = source.lastIndexOf("  useEffect(() => {", marker);
  const end = source.indexOf("]);", marker);
  assert.ok(start >= 0 && end > marker);
  const effect = source.slice(start, end + 3);
  const dependencies = effectDependenciesContaining(source, "terminal.options.theme =").split(",").map((value) => value.trim());
  for (const dependency of ["palette", "pixelSkinTheme", "hasAsciiBackground", "transparentSurface"]) {
    assert.ok(dependencies.includes(dependency), `${dependency} must invalidate the theme effect`);
  }
  const theme = source.match(/^function terminalTheme\([\s\S]*?^\}/m)?.[0];
  assert.ok(theme);
  const { code } = await transform(`${theme}\n${effect}`, { loader: "ts", target: "esnext" });
  const renderEffect = new Function("useEffect", "terminalRef", "ghosttySurfaceRef", "palette", "pixelSkinTheme", "hasAsciiBackground",
    "backgroundReadability", "backgroundReadabilityStrength", "transparentSurface", code);
  const refreshes = [];
  const terminal = { options: {}, rows: 24, refresh: (...args) => refreshes.push(args) };
  const terminalRef = { current: terminal };
  const ghosttySurfaceRef = { current: null };
  // Execute the actual effect callback; mount identity is guarded separately above, not simulated here.
  for (const [palette, skin, ascii, background, cursor, transparent = false] of [
    ["night", null, false, "#171a24", "#b8cf99"],
    ["lilac", null, false, "#202430", "#bfc9ee"],
    ["night", "pixel:sakura", false, "#00000000", "#b8cf99"],
    ["night", null, true, "#00000000", "#b8cf99"],
    ["night", null, false, "#00000000", "#b8cf99", true]
  ]) {
    renderEffect((callback) => callback(), terminalRef, ghosttySurfaceRef, palette, skin, ascii, true, 0.7, transparent);
    assert.strictEqual(terminalRef.current, terminal);
    assert.deepEqual(terminal.options.theme, { background, foreground: "#f7f4ec", cursor, selectionBackground: "#7b789966" });
  }
  assert.deepEqual(refreshes, Array(5).fill([0, 23]));
  terminalRef.current = null;
  renderEffect((callback) => callback(), terminalRef, ghosttySurfaceRef, "night", null, false, false, 0);
  assert.equal(refreshes.length, 5, "an unmounted terminal must not refresh");
});

test("terminal copy shortcuts write the xterm selection without reaching the PTY", async () => {
  const source = await readFile(terminalCardPath, "utf8");

  assert.match(source, /terminal\.attachCustomKeyEventHandler/);
  assert.match(source, /window\.canvasTTY\.clipboard\.writeText\(terminal\.getSelection\(\)\)/);
  assert.match(source, /return false;/);
});

test("Command copy reaches a CLI-owned selection without sending Control-C", async () => {
  const source = await readFile(terminalCardPath, "utf8");
  assert.match(source, /shouldCopyTerminalSelection\(event, terminal\.hasSelection\(\) \|\| session\.provider === "codex", shortcutsRef\.current\)/);
  assert.match(source, /if \(terminal\.hasSelection\(\)\)[\s\S]*?writeText\(terminal\.getSelection\(\)\)[\s\S]*?else if \(session\.provider === "codex"\) terminalRuntime\.input\(session\.id,[\s\S]*?"\\u0003" : "\\u001b\[99;9u"\)/);
});

test("terminal paste reads the trusted clipboard bridge and uses xterm paste semantics", async () => {
  const source = await readFile(terminalCardPath, "utf8");

  assert.match(source, /window\.canvasTTY\.clipboard\.readText\(\)/);
  assert.match(source, /terminal\.paste\(text\)/);
  assert.match(source, /window\.canvasTTY\.clipboard\.hasImage\(\)/);
  assert.match(source, /terminalRuntime\.input\(session\.id, "\\u0016"\)/);
});

test("terminal mouse coordinates are adapted for a transformed canvas", async () => {
  const source = await readFile(terminalCardPath, "utf8");

  assert.match(source, /attachTerminalMouseCoordinateAdapter\(\s*screen/);
  assert.match(source, /captureCanvasWheelRef\.current/);
  assert.match(source, /data-canvas-zoom-surface="application"/);
});

test("logical focus moves keyboard input independently of terminal selection", async () => {
  const source = await readFile(terminalCardPath, "utf8");

  assert.match(source, /if \(focused && !renaming && !summaryMode\) \{\s*ghostty\?\.focus\(\);\s*terminal\?\.focus\(\);/);
  assert.match(source, /else if \(!focused\) \{\s*ghostty\?\.blur\(\);\s*terminal\?\.blur\(\);/);
  assert.match(source, /terminal-card--selected/);
});

test("terminal uses one block cursor instead of overlaying a bar on provider cursor cells", async () => {
  const source = await readFile(terminalCardPath, "utf8");

  assert.match(source, /cursorStyle: "block"/);
  assert.doesNotMatch(source, /cursorStyle: "bar"/);
});

test("Grok waits for the measured xterm grid before its first TUI draw", async () => {
  const [card, manager, contracts, styles] = await Promise.all([
    readFile(terminalCardPath, "utf8"),
    readFile(terminalManagerPath, "utf8"),
    readFile(contractsPath, "utf8"),
    readFile(appStylesPath, "utf8")
  ]);

  assert.match(contracts, /INITIAL_TERMINAL_COLS = 80/);
  assert.match(contracts, /INITIAL_TERMINAL_ROWS = 24/);
  assert.match(card, /new Terminal\(\{\s*cols: INITIAL_TERMINAL_COLS,\s*rows: INITIAL_TERMINAL_ROWS/);
  assert.match(card, /fitTerminalPreservingViewport[\s\S]*?reportGrid\(terminal\.cols, terminal\.rows\)/);
  assert.match(card, /terminal-card--\$\{session\.provider\}/);
  assert.match(card, /attachTerminalOutput\([\s\S]*?session\.id/);
  assert.match(manager, /this\.spawnPty\([\s\S]*?cols,\s*rows,\s*cwd/);
  assert.match(manager, /session\.cols = safeCols;\s*session\.rows = safeRows/);
  assert.match(manager, /request\.provider === "grok"[\s\S]*?awaitingInitialResize: awaitMeasuredGrid/);
  const initialResize = manager.match(/if \(session\.awaitingInitialResize\) \{([\s\S]*?)\n    \}/)?.[1];
  assert.ok(initialResize);
  assert.match(initialResize, /if \(session\.restoringLaunch && this\.hasRestoreHeadroom\)[\s\S]*?this\.drainRestoreQueue\(\);\s*return;/);
  assert.match(initialResize, /this\.launchAwaitingSession\(id, session\);\s*return;\s*$/);
  assert.match(manager, /session\.metadata\.cwd,\s*session\.cols,\s*session\.rows/);
  assert.match(manager, /session\.metadata\.provider === "grok"[\s\S]*?session\.awaitingInitialResize = true/);
  assert.match(styles, /\.terminal-card--grok \.terminal-card__surface \{ padding: 6px 8px 8px; \}/);
});

test("programmatic hover focus does not leak focus reports into the agent TUI", async () => {
  const source = await readFile(terminalCardPath, "utf8");

  assert.match(source, /focusChangeSource === "hover"/);
  assert.match(source, /suppressFocusReport\.current/);
  assert.match(source, /TERMINAL_FOCUS_IN/);
  assert.match(source, /TERMINAL_FOCUS_OUT/);
});

test("session metadata revisions advance before lifecycle events cross IPC", async () => {
  const source = await readFile(terminalManagerPath, "utf8");

  assert.match(source, /revision: 0/);
  // The revision must advance before the session event is emitted, with only the
  // emit-scoped bookkeeping in between; a bounded gap keeps a reordering that
  // moves the emit away from the bump failing here.
  assert.match(source, /metadata\.revision \+= 1;[\s\S]{0,120}?this\.emit\(IPC\.terminalSession/);
});

test("revoking lifecycle hooks makes live agent status unavailable until a restarted session gets a new parser", async () => {
  const source = await readFile(terminalManagerPath, "utf8");

  assert.match(source, /setLifecycleHooksEnabled\(enabled: boolean\): void/);
  assert.match(source, /this\.lifecycleHooksEnabled = next;\s*if \(next\) return;/);
  assert.match(source, /session\.lifecycle = null;/);
  assert.match(source, /session\.metadata\.provider === "terminal"/);
  assert.match(source, /session\.metadata\.status = "unavailable";\s*this\.emitSession\(session\.metadata\)/);
  assert.match(source, /if \(!this\.lifecycleHooksEnabled \|\| !session/);
  assert.match(source, /session\.lifecycle = this\.lifecycleHooksEnabled\s*\? createProviderLifecycleParser/);
});

test("only explicit turn-stop hooks set completed art and a new turn clears it", async () => {
  const [card, manager, main] = await Promise.all([
    readFile(terminalCardPath, "utf8"),
    readFile(terminalManagerPath, "utf8"),
    readFile(new URL("../src/main/index.ts", import.meta.url), "utf8")
  ]);
  assert.match(main, /state: signal\.state,\s*event: signal\.event/);
  assert.match(manager, /\["Stop", "StopFailure", "StopCancelled"\]\.includes\(signal\.event \?\? ""\)/);
  assert.match(manager, /nextStatus === "working" \? false : completed \|\| Boolean\(session\.metadata\.turnCompleted\)/);
  assert.match(card, /pixelSkinStateForSession\(session\.status, session\.turnCompleted\)/);
  assert.match(card, /artState=\{pixelArtState\}/);
});

test("terminal viewport keeps the palette background after row-sized fits", async () => {
  const [source, styles] = await Promise.all([
    readFile(terminalCardPath, "utf8"),
    readFile(appStylesPath, "utf8")
  ]);

  assert.match(source, /"--terminal-background": terminalBackground/);
  assert.match(styles, /\.terminal-card__surface \.xterm-viewport \{ background-color: var\(--terminal-background, #202430\); \}/);
});

test("terminal fits preserve the active scrollback viewport", async () => {
  const source = await readFile(terminalCardPath, "utf8");

  assert.match(source, /fitTerminalPreservingViewport\(terminal, \(\) => fitAddon\.fit\(\)\)/);
  assert.doesNotMatch(source, /const fit = \(\): void => \{\s*try \{\s*fitAddon\.fit\(\)/);
});

test("renaming is inline and does not join the xterm mount dependencies", async () => {
  const source = await readFile(terminalCardPath, "utf8");
  const mountDependencies = effectDependenciesContaining(source, "new Terminal({");

  assert.equal(mountDependencies, "session.id, terminalEngine");
  assert.match(source, /window\.canvasTTY\.terminal\.rename|onRename\(session\.id, title\)/);
  assert.match(source, /data-terminal-rename="true"/);
  // The rename field is seeded once from the visible title, never re-synced from a prop.
  assert.doesNotMatch(source, /defaultValue=\{session\.title\}/);
  assert.match(source, /input\.value = initial/);
  assert.match(source, /renameCommit\(/);
  assert.match(source, /autoFocus/);
  assert.match(source, /terminalRef\.current\?\.blur\(\)/);
  assert.doesNotMatch(source, /requestAnimationFrame\(\(\) => \{\s*renameInput/);
  assert.match(source, /visibleTerminalTitle\(\{ \.\.\.titleSource, cwdLabel: compactPath\(session\.cwd\) \}\)/);
});

test("late input and resize events are guarded after PTY exit", async () => {
  const source = await readFile(terminalManagerPath, "utf8");

  assert.match(source, /session\.metadata\.exitCode !== null/);
  assert.match(source, /tryPtyOperation\(\(\) => process\.write\(data\)\)/);
  assert.match(source, /tryPtyOperation\(\(\) => process\.resize\(safeCols, safeRows\)\)/);
});

test("an exited PTY can restart in place without recreating its xterm card", async () => {
  const [card, manager] = await Promise.all([
    readFile(terminalCardPath, "utf8"),
    readFile(terminalManagerPath, "utf8")
  ]);

  assert.match(manager, /restart\(id: string, options: RestartSessionOptions = \{\}\): SessionSnapshot/);
  assert.match(await readFile(contractsPath, "utf8"), /interface RestartSessionOptions \{\s*resume\?: boolean;/);
  assert.match(manager, /session\.metadata\.exitCode === null/);
  assert.match(manager, /session\.metadata\.status = initialSessionStatus\(session\.metadata\.provider\)/);
  assert.match(manager, /session\.metadata\.failureDetails = null/);
  assert.match(manager, /if \(launched\.process\) this\.bindProcess\(id, session, launched\.process\)/);
  assert.match(card, /shouldRestartExitedTerminal\(event, sessionExited\.current, shortcutsRef\.current\)/);
  assert.match(card, /onRestart\(session\.id, resume\)/);
});

test("failed PTYs preserve their final sanitized output as failure details", async () => {
  const source = await readFile(terminalManagerPath, "utf8");

  // Masked whole before and after stripping controls (a cut or escape inside a secret leaves no readable tail).
  assert.match(
    source,
    /terminalFailureDetails\(\s*this\.redactSecrets\(current\.bufferChunks\.slice\(current\.bufferStart\)\.join\(""\)\),\s*\(text\) => this\.redactSecrets\(text\)\s*\)/
  );
  assert.match(source, /const details = exitCode === 0\r?\n\s+\? null/);
});

function effectDependenciesContaining(source, marker) {
  const markerIndex = source.indexOf(marker);
  assert.notEqual(markerIndex, -1, `Could not find ${marker}`);

  const effectStart = source.lastIndexOf("useEffect(() => {", markerIndex);
  assert.notEqual(effectStart, -1, "Could not find the xterm mount effect");

  const dependencyStart = source.indexOf("}, [", markerIndex);
  const dependencyEnd = source.indexOf("]);", dependencyStart);
  assert.notEqual(dependencyStart, -1, "Could not find the xterm mount dependencies");
  assert.notEqual(dependencyEnd, -1, "Could not parse the xterm mount dependencies");

  return source.slice(dependencyStart + 4, dependencyEnd).trim();
}
