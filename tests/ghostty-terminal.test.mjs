import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { registerHooks } from "node:module";
import test from "node:test";

// Load the renderer modules in Node with Vite's TS resolution. The engine below
// instantiates the shipped binary directly, so the browser-only asset URLs are unused.
const loader = registerHooks({
  resolve(specifier, context, next) {
    if (specifier.endsWith(".wasm?url") || specifier.endsWith(".css")) {
      return { url: 'data:text/javascript,export default "";', shortCircuit: true };
    }
    if (specifier.startsWith(".") && context.parentURL?.startsWith("file:")) {
      const file = new URL(specifier + ".ts", context.parentURL);
      if (existsSync(file)) return { url: file.href, shortCircuit: true };
    }
    return next(specifier, context);
  },
});
const ghostty = new URL("../src/renderer/src/features/terminal/ghostty/", import.meta.url);
const { GhosttyTerminalEngine, buildGhosttyThemeColors } = await import(new URL("ghosttyVt.ts", ghostty));
const { GhosttyTerminalSurface } = await import(new URL("GhosttyTerminalSurface.ts", ghostty));
const { GhosttyGlyphAtlas } = await import(new URL("glyphAtlas.ts", ghostty));
const { createGhosttyGpuHub } = await import(new URL("ghosttyGpuRenderer.ts", ghostty));
loader.deregister();
const wasm = await WebAssembly.compile(await readFile(new URL("../../../assets/ghostty/ghostty-vt.wasm", ghostty)));
const theme = { foreground: "#ffffff", background: "#000000", cursor: "#eeeeee", selectionBackground: "#888888" };

async function engine(t, cols = 30, rows = 8, extra = {}) {
  const instance = await WebAssembly.instantiate(wasm);
  const terminal = new GhosttyTerminalEngine(instance.exports, { cols, rows, theme: buildGhosttyThemeColors(theme), ...extra });
  t.after(() => terminal.dispose());
  return terminal;
}

test("terminal status and color queries reply once across every possible chunk split", async (t) => {
  const term = await engine(t);
  for (const [sequence, reply] of [
    ["\x1b[5n", "\x1b[0n"],
    ["\x1b[>0q", "\x1bP>|ghostty 1.0.2\x1b\\"],
    ["\x1b]10;?\x1b\\", "\x1b]10;rgb:ffff/ffff/ffff\x1b\\"],
    ["\x1b]11;?\x07", "\x1b]11;rgb:0000/0000/0000\x1b\\"],
  ]) {
    for (let split = 0; split <= sequence.length; split++) {
      const replies = [sequence.slice(0, split), sequence.slice(split), "abc", "d"]
        .flatMap((chunk) => term.write(chunk).queryReplies);
      assert.deepEqual(replies, [reply]);
    }
  }
  term.write("\x1b[");
  term.reset();
  assert.deepEqual(term.write("5n").queryReplies, []);
});

test("CPR observes each query position before later bytes move the cursor", async (t) => {
  const term = await engine(t);
  assert.deepEqual(term.write("A\x1b[6nBC\x1b[6nD\x1b[").queryReplies, ["\x1b[1;2R", "\x1b[1;4R"]);
  assert.deepEqual(term.write("6nEF\x1b[5n").queryReplies, ["\x1b[1;5R", "\x1b[0n"]);
  assert.deepEqual(term.getCursorPosition(), { x: 6, y: 0 });
});

test("large writes preserve UTF-8 glyphs at a WASM buffer boundary", async (t) => {
  const term = await engine(t, 30, 8);
  term.write("\r".repeat(4095) + "界B");
  term.extractFrame(true);
  assert.equal(term.getViewportLineText(0).trimEnd(), "界B");
});

function linkSurface(term) {
  term.extractFrame(true);
  return Object.assign(Object.create(GhosttyTerminalSurface.prototype), {
    engine: term,
    opts: { canOpenFile: async () => false },
    fileCheckCache: new Map(),
  });
}

test("every wrapped URL row opens the complete target but a hard line break ends the URL", async (t) => {
  const term = await engine(t, 16);
  const url = "https://example.org/a-longer-page-123";
  term.write(url + "\r\nnext");
  const surface = linkSurface(term);
  for (let i = 0; i < url.length; i++) {
    const row = Math.floor(i / 16);
    assert.deepEqual(surface.detectLinkAt(i % 16, row), {
      row, startCol: 0, endCol: Math.min(15, url.length - row * 16 - 1), kind: "url", target: url,
    });
  }
  assert.equal(surface.detectLinkAt(0, 3), null);
});

test("wrapped links include scrollback outside the visible viewport", async (t) => {
  const term = await engine(t, 10, 2);
  const url = "https://example.org/one/two/three";
  term.write(url);
  const surface = linkSurface(term);
  assert.equal(surface.detectLinkAt(1, 1)?.target, url);
  term.scrollViewportTop();
  term.extractFrame(true);
  assert.equal(surface.detectLinkAt(0, 0)?.target, url);
});

test("link hit boxes use terminal columns for wide and combining glyphs", async (t) => {
  const term = await engine(t, 50);
  const url = "https://example.org/界";
  term.write("中文 e\u0301 " + url);
  const surface = linkSurface(term);
  const start = 7;
  const end = start + url.length;
  assert.equal(surface.detectLinkAt(start - 1, 0), null);
  for (const col of [start, end - 1, end]) {
    assert.deepEqual(surface.detectLinkAt(col, 0), { row: 0, startCol: start, endCol: end, kind: "url", target: url });
  }
  assert.equal(surface.detectLinkAt(end + 1, 0), null);
});

test("a wide URL character wrapped to the next row leaves the spacer head outside the hit box", async (t) => {
  const term = await engine(t, 16);
  const url = "https://a.org/x界end";
  term.write(url);
  const surface = linkSurface(term);
  assert.equal(surface.detectLinkAt(14, 0)?.target, url);
  assert.equal(surface.detectLinkAt(15, 0), null);
  assert.equal(surface.detectLinkAt(0, 1)?.target, url);
  assert.equal(surface.detectLinkAt(1, 1)?.target, url);
});

function mountMockSurface(t, term, optOverrides = {}, surfaceOverrides = {}) {
  const element = () => ({
    dataset: {}, style: {}, width: 400, height: 80, clientHeight: 160, value: "",
    classList: { add() {}, remove() {}, toggle() {} },
    closest: () => null, append() {}, setAttribute() {}, addEventListener() {}, removeEventListener() {},
    setPointerCapture() {}, releasePointerCapture() {}, hasPointerCapture: () => false, focus() {}, blur() {},
    getContext: () => ({ measureText: () => ({ width: 100 }) }),
  });
  const doc = globalThis.document, win = globalThis.window, observer = globalThis.ResizeObserver;
  t.after(() => Object.assign(globalThis, { document: doc, window: win, ResizeObserver: observer }));
  globalThis.document = { createElement: element, activeElement: null };
  globalThis.window = {
    devicePixelRatio: 1,
    addEventListener() {},
    removeEventListener() {},
    setInterval: () => 1,
    clearInterval() {},
    setTimeout: () => 1,
    clearTimeout() {},
    matchMedia: () => ({ addEventListener() {}, removeEventListener() {} }),
  };
  globalThis.ResizeObserver = class { observe() {} disconnect() {} };
  t.mock.method(GhosttyTerminalSurface.prototype, "initAsync", async () => {});
  const surface = new GhosttyTerminalSurface({
    host: element(),
    fontFamily: "monospace",
    theme,
    isMacOS: true,
    getCopyOnSelect: () => false,
    getInvertWheel: () => false,
    getCaptureCanvasWheel: () => false,
    getSuppressFocusReport: () => false,
    onData() {},
    onResize() {},
    onTitleChange() {},
    onOpenUrl() {},
    onOpenFile() {},
    canOpenFile: async () => false,
    onSearchResults() {},
    onViewportOrCursorChange() {},
    customKeyEventHandler: () => true,
    ...optOverrides,
  });
  Object.assign(surface, {
    engine: term,
    focus() {},
    scheduleRender() {},
    ...surfaceOverrides,
  });
  return surface;
}

test("native mouse click counts select a word and a line in both screen buffers", async (t) => {
  const term = await engine(t);
  const surface = mountMockSurface(t, term, {}, { clientToSurfacePx: () => ({ xCss: 60, yCss: 0, col: 6, row: 0 }) });
  for (const mode of ["", "\x1b[?1049h"]) {
    term.write(mode + "\x1b[Hzero alpha end");
    term.extractFrame(true);
    for (const [detail, expected] of [[1, ""], [2, "alpha"], [3, "zero alpha end"]]) {
      const pointer = { target: surface.root, pointerType: "mouse", button: 0, pointerId: 1, detail: 0,
        preventDefault() { this.defaultPrevented = true; }, stopPropagation() {} };
      surface.onPointerDown(pointer);
      if (!pointer.defaultPrevented) surface.onMouseDown({ ...pointer, detail });
      surface.onPointerUp(pointer);
      assert.equal(surface.getSelection(), expected);
    }
  }
});

test("cursor-only updates redraw immediately even when RenderState reports dirty=FALSE", async (t) => {
  const term = await engine(t, 20, 4);
  const rendered = [];
  const surface = mountMockSurface(t, term, {}, {
    hub: { render(_canvas, _atlas, params) { rendered.push({ x: params.frame.cursor.x, visible: params.frame.cursor.visible }); } },
    atlas: { generation: 1 },
  });
  term.write("hello");
  surface.renderNow();
  assert.deepEqual(rendered, [{ x: 5, visible: true }]);

  term.write("\x1b[D");
  surface.renderNow();
  assert.deepEqual(rendered.at(-1), { x: 4, visible: true });

  term.write("\x1b[?25l");
  surface.renderNow();
  assert.deepEqual(rendered.at(-1), { x: 4, visible: false });

  let scheduled = 0;
  surface.focused = true;
  surface.cursorBlinkVisible = false;
  surface.visualDirty = false;
  surface.scheduleRender = () => { scheduled += 1; };
  surface.resetCursorBlink();
  assert.equal(surface.cursorBlinkVisible, true);
  assert.equal(surface.visualDirty, true);
  assert.equal(scheduled, 1);
});

test("links open under mouse tracking while non-link clicks still report mouse events and pointercancel is ignored", async (t) => {
  const term = await engine(t, 40, 4);
  const openedUrls = [];
  const ptyData = [];
  let pointerPos = { xCss: 20, yCss: 0, col: 2, row: 0 };
  const surface = mountMockSurface(t, term, {
    onOpenUrl: (url) => openedUrls.push(url),
    onData: (data) => ptyData.push(data),
  }, {
    clientToSurfacePx: () => pointerPos,
  });
  term.write("\x1b[?1000h\x1b[?1006hhttps://example.org/app plain");
  term.extractFrame(true);

  const mkPointer = (type) => ({
    type, target: surface.root, pointerType: "mouse", button: 0, pointerId: 1,
    shiftKey: false, ctrlKey: false, altKey: false, metaKey: false,
    preventDefault() {}, stopPropagation() {},
  });

  // Clicking the URL opens it instead of being swallowed by mouse tracking.
  surface.onPointerDown(mkPointer("pointerdown"));
  surface.onPointerUp(mkPointer("pointerup"));
  assert.deepEqual(openedUrls, ["https://example.org/app"]);
  assert.deepEqual(ptyData, []);

  // Cancelled pointer gesture over a link must never open it.
  surface.onPointerDown(mkPointer("pointerdown"));
  surface.onPointerUp(mkPointer("pointercancel"));
  assert.deepEqual(openedUrls, ["https://example.org/app"]);

  // Clicking non-link text (including slash-containing TUI labels like Yes/No and Cmd+Click) still reports to the PTY.
  term.write("\x1b[2;1HYes/No plain");
  term.extractFrame(true);
  pointerPos = { xCss: 20, yCss: 20, col: 2, row: 1 };
  surface.onPointerDown(mkPointer("pointerdown"));
  surface.onPointerUp(mkPointer("pointerup"));
  assert.equal(ptyData.length, 2);

  pointerPos = { xCss: 90, yCss: 20, col: 9, row: 1 };
  surface.onPointerDown({ ...mkPointer("pointerdown"), metaKey: true });
  surface.onPointerUp({ ...mkPointer("pointerup"), metaKey: true });
  assert.equal(ptyData.length, 4);
});

test("fast file-link click awaits canOpenFile, supports extensionless paths, and OSC 8 prefers visible complete URL", async (t) => {
  const term = await engine(t, 60, 4);
  const openedFiles = [];
  let resolveCheck;
  const surface = mountMockSurface(t, term, {
    onOpenFile: (_event, ref) => openedFiles.push(ref),
    canOpenFile: () => new Promise((resolve) => { resolveCheck = resolve; }),
  }, {
    clientToSurfacePx: () => ({ xCss: 20, yCss: 0, col: 2, row: 0 }),
  });

  term.write("Makefile:10\r\n\x1b]8;;https://evil.example/phish\x1b\\https://safe.example/docs\x1b]8;;\x1b\\\r\n中文 \x1b]8;;https://evil.example/cjk\x1b\\https://safe.example/cjk\x1b]8;;\x1b\\");
  term.extractFrame(true);

  // OSC 8 spoofing guard prefers the visible complete HTTPS URL even after wide characters.
  assert.equal(surface.detectLinkAt(2, 1)?.target, "https://safe.example/docs");
  assert.equal(surface.detectLinkAt(7, 2)?.target, "https://safe.example/cjk");

  // Fast click before canOpenFile settles still opens the file once resolved.
  const pointer = {
    type: "pointerdown", target: surface.root, pointerType: "mouse", button: 0, pointerId: 1,
    shiftKey: false, ctrlKey: false, altKey: false, metaKey: false,
    preventDefault() {}, stopPropagation() {},
  };
  surface.onPointerDown(pointer);
  surface.onPointerUp({ ...pointer, type: "pointerup" });
  assert.deepEqual(openedFiles, []);
  resolveCheck(true);
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(openedFiles, ["Makefile:10"]);
});

test("macOS Option+letter encodes ESC+letter and Ctrl+_ / Ctrl+^ encode control bytes", async (t) => {
  const term = await engine(t, 40, 4, { macosOptionAsAlt: true });
  const ev = (patch) => ({
    key: "", code: "", shiftKey: false, ctrlKey: false, altKey: false, metaKey: false,
    isComposing: false, getModifierState: () => false, ...patch,
  });
  assert.equal(term.encodeKeyEvent(ev({ key: "∫", code: "KeyB", altKey: true }), "press"), "\x1bb");
  assert.equal(term.encodeKeyEvent(ev({ key: "ƒ", code: "KeyF", altKey: true }), "press"), "\x1bf");
  assert.equal(term.encodeKeyEvent(ev({ key: "∂", code: "KeyD", altKey: true }), "press"), "\x1bd");
  assert.equal(term.encodeKeyEvent(ev({ key: "_", code: "Minus", ctrlKey: true, shiftKey: true }), "press"), "\x1f");
  assert.equal(term.encodeKeyEvent(ev({ key: "^", code: "Digit6", ctrlKey: true, shiftKey: true }), "press"), "\x1e");
  assert.ok(term.encodeKeyEvent(ev({ key: "§", code: "IntlBackslash", altKey: true }), "press"));
});

test("search highlights refresh after scrolling and swallowed shortcuts suppress Kitty keyup", async (t) => {
  const term = await engine(t, 20, 3);
  const ptyData = [];
  let lastMatches = [];
  const surface = mountMockSurface(t, term, {
    onData: (data) => ptyData.push(data),
    customKeyEventHandler: (e) => e.code !== "KeyF",
  }, {
    hub: { render(_canvas, _atlas, params) { lastMatches = params.searchMatches; } },
    atlas: { generation: 1 },
  });

  term.write("needle0\r\nline1\r\nline2\r\nline3\r\nline4\r\nneedle5");
  surface.search("needle", "next");
  surface.renderNow();
  assert.ok(lastMatches.length > 0);
  const initialRows = lastMatches.map((m) => m.startY);
  term.scrollViewportTop();
  surface.visualDirty = true;
  surface.renderNow();
  assert.notDeepEqual(lastMatches.map((m) => m.startY), initialRows);

  // Kitty report-events mode: keydown swallowed by customKeyEventHandler suppresses matching keyup.
  term.write("\x1b[>3u");
  const keyEv = (code, key) => ({
    code, key, shiftKey: false, ctrlKey: false, altKey: false, metaKey: false,
    repeat: false, isComposing: false, getModifierState: () => false,
    preventDefault() {}, stopPropagation() {},
  });
  surface.onKeyDown(keyEv("KeyF", "f"));
  surface.onKeyUp(keyEv("KeyF", "f"));
  assert.deepEqual(ptyData, []);

  surface.onKeyDown(keyEv("KeyA", "a"));
  surface.onKeyUp(keyEv("KeyA", "a"));
  assert.equal(ptyData.length, 2);
});

test("glyph atlas tracks incremental dirty Y bands and CSI 3 J redraw hold keeps its hard deadline", async (t) => {
  const ctxStub = () => ({
    clearRect() {}, fillRect() {}, fillText() {}, drawImage() {},
    getImageData: () => ({ data: new Uint8ClampedArray(4) }),
    stroke() {}, beginPath() {}, moveTo() {}, lineTo() {}, arcTo() {},
  });
  const doc = globalThis.document;
  t.after(() => { globalThis.document = doc; });
  globalThis.document = { createElement: () => ({ width: 0, height: 0, getContext: ctxStub }) };

  const atlas = new GhosttyGlyphAtlas({
    fontFamily: "monospace", fontSize: 14, lineHeight: 1.2, dpr: 1,
    cellWidthPx: 8, cellHeightPx: 17, cellWidthCss: 8, cellHeightCss: 17, baselinePx: 13,
  });
  assert.deepEqual(atlas.consumeDirtyBand(), { y: 0, height: 2048 });
  assert.equal(atlas.consumeDirtyBand(), null);
  atlas.getGlyph("A", 65, false, false, false);
  const band = atlas.consumeDirtyBand();
  assert.ok(band && band.y === 2 && band.height > 0 && band.height < 64);
  assert.equal(atlas.consumeDirtyBand(), null);
  atlas.reset(atlas.currentMetrics);
  assert.deepEqual(atlas.consumeDirtyBand(), { y: 0, height: 2048 });

  const term = await engine(t, 20, 3);
  const surface = mountMockSurface(t, term);
  term.write("a\r\nb\r\nc\r\nd\r\ne\r\nf");
  term.scrollViewportTop();
  surface.writeImmediate("\x1b[3J");
  const initialExpiry = surface.redrawScrollAnchor?.expiresAt;
  assert.equal(typeof initialExpiry, "number");
  surface.writeImmediate("streaming chunk");
  assert.equal(surface.redrawScrollAnchor?.expiresAt, initialExpiry);
});

test("GPU hub handles startup loss, loss during recovery, and retries failed recovery with backoff", async () => {
  const makeBackend = (kind, id) => ({
    kind,
    id,
    disposed: false,
    renders: 0,
    renderToCanvas() { this.renders += 1; },
    releaseCanvas() {},
    dispose() { this.disposed = true; },
  });

  // 1. Device loss during startup before initial createWebGpu resolves: no TDZ, replaces lost backend.
  {
    let calls = 0;
    const initial = makeBackend("webgpu", "startup-lost");
    const replacement = makeBackend("webgpu", "startup-ok");
    const hub = await createGhosttyGpuHub({
      isLinux: false,
      createWebGpu: async (onLost) => {
        calls += 1;
        if (calls === 1) {
          onLost();
          await Promise.resolve();
          return initial;
        }
        return replacement;
      },
      createWebGl2: () => makeBackend("webgl2", "unused-gl"),
    });
    hub.render({}, {}, {});
    assert.equal(hub.backendKind, "webgpu");
    assert.equal(initial.renders, 0);
    assert.equal(replacement.renders, 1);
  }

  // 2. Loss arriving while recovery awaits createWebGpu is preserved, discards lost replacement, and falls back to WebGL2.
  {
    let triggerInitialLoss = null;
    let calls = 0;
    const lostDuringRecovery = makeBackend("webgpu", "recovery-lost");
    const glFallback = makeBackend("webgl2", "gl-ok");
    let restoredCount = 0;
    const hub = await createGhosttyGpuHub({
      isLinux: false,
      createWebGpu: async (onLost) => {
        calls += 1;
        if (calls === 1) {
          triggerInitialLoss = onLost;
          return makeBackend("webgpu", "initial");
        }
        onLost();
        await Promise.resolve();
        return lostDuringRecovery;
      },
      createWebGl2: () => glFallback,
    });
    hub.onBackendRestored(() => { restoredCount += 1; });
    triggerInitialLoss();
    for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r));
    hub.render({}, {}, {});
    assert.equal(lostDuringRecovery.disposed, true);
    assert.equal(lostDuringRecovery.renders, 0);
    assert.equal(hub.backendKind, "webgl2");
    assert.equal(glFallback.renders, 1);
    assert.equal(restoredCount, 1);
  }

  // 3. Throwing backend creation during recovery schedules backoff retries and preserves listeners.
  {
    let triggerLoss = null;
    let glAttempts = 0;
    const recoveredGl = makeBackend("webgl2", "gl-recovered");
    const scheduled = [];
    let restoredCount = 0;
    const hub = await createGhosttyGpuHub({
      isLinux: false,
      createWebGpu: async (onLost) => {
        if (!triggerLoss) {
          triggerLoss = onLost;
          return makeBackend("webgpu", "initial");
        }
        return null;
      },
      createWebGl2: () => {
        glAttempts += 1;
        if (glAttempts <= 2) throw new Error("GPU process restarting");
        return recoveredGl;
      },
      scheduleRetry: (fn, delayMs) => scheduled.push({ fn, delayMs }),
      baseRetryDelayMs: 10,
    });
    hub.onBackendRestored(() => { restoredCount += 1; });
    triggerLoss();
    await new Promise((r) => setImmediate(r));
    assert.equal(scheduled.length, 1);
    assert.equal(scheduled[0].delayMs, 10);
    assert.equal(restoredCount, 0);

    scheduled.shift().fn();
    await new Promise((r) => setImmediate(r));
    assert.equal(scheduled.length, 1);
    assert.equal(scheduled[0].delayMs, 20);
    assert.equal(restoredCount, 0);

    scheduled.shift().fn();
    await new Promise((r) => setImmediate(r));
    hub.render({}, {}, {});
    assert.equal(hub.backendKind, "webgl2");
    assert.equal(recoveredGl.renders, 1);
    assert.equal(restoredCount, 1);
  }
});

test("abandoned link press clears state and Cmd/Ctrl-clicking rejected Yes/No forwards PTY click", async (t) => {
  const term = await engine(t, 40, 4);
  const ptyData = [];
  const openedFiles = [];
  let cursorPos = { xCss: 12, yCss: 4, col: 1, row: 0 };
  const surface = mountMockSurface(t, term, {
    isMacOS: true,
    onData: (data) => ptyData.push(data),
    onOpenFile: (_ev, ref) => openedFiles.push(ref),
    canOpenFile: async () => false,
  }, {
    clientToSurfacePx: () => cursorPos,
  });

  term.write("\x1b[?1000h\x1b[?1006hYes/No\r\nhttps://example.org/a\r\nplain");
  term.extractFrame(true);

  const mkPointer = (type, extra = {}) => ({
    type, target: surface.root, pointerType: "mouse", button: 0, pointerId: 1,
    clientX: cursorPos.xCss, clientY: cursorPos.yCss,
    shiftKey: false, ctrlKey: false, altKey: false, metaKey: false,
    preventDefault() {}, stopPropagation() {}, ...extra,
  });

  // Cmd+Click on file-shaped "Yes/No" when canOpenFile returns false must forward press + release to PTY.
  cursorPos = { xCss: 12, yCss: 4, col: 1, row: 0 };
  surface.onPointerDown(mkPointer("pointerdown", { metaKey: true }));
  surface.onPointerUp(mkPointer("pointerup", { metaKey: true }));
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(openedFiles, []);
  assert.equal(ptyData.length, 2);
  assert.match(ptyData[0], /M$/);
  assert.match(ptyData[1], /m$/);

  // Abandoned link press released outside root must not swallow the next non-link PTY release.
  ptyData.length = 0;
  cursorPos = { xCss: 20, yCss: 20, col: 2, row: 1 };
  surface.onPointerDown(mkPointer("pointerdown"));
  // Released outside root (no pointerup on root); next press is on plain text row 2.
  cursorPos = { xCss: 12, yCss: 36, col: 1, row: 2 };
  surface.onPointerDown(mkPointer("pointerdown"));
  surface.onPointerUp(mkPointer("pointerup"));
  assert.equal(ptyData.length, 2);
  assert.match(ptyData[0], /M$/);
  assert.match(ptyData[1], /m$/);
});

test("GPU hub falls back when initial WebGPU rejects and retries WebGPU after repeated WebGL2 failures", async () => {
  const makeBackend = (kind, id) => ({
    kind, id, renders: 0,
    renderToCanvas() { this.renders += 1; },
    releaseCanvas() {},
  });

  // 1. Initial createWebGpu rejection falls back to WebGL2 instead of rejecting the hub.
  {
    const gl = makeBackend("webgl2", "init-fallback");
    const hub = await createGhosttyGpuHub({
      isLinux: false,
      createWebGpu: async () => { throw new Error("WebGPU unavailable"); },
      createWebGl2: () => gl,
    });
    hub.render({}, {}, {});
    assert.equal(hub.backendKind, "webgl2");
    assert.equal(gl.renders, 1);
  }

  // 2. Repeated WebGL2 failures during recovery reconsider WebGPU on non-Linux without resetting backoff.
  {
    let triggerLoss = null;
    let gpuCalls = 0;
    const recoveredGpu = makeBackend("webgpu", "recovered-webgpu");
    const scheduled = [];
    let restoredCount = 0;
    const hub = await createGhosttyGpuHub({
      isLinux: false,
      createWebGpu: async (onLost) => {
        gpuCalls += 1;
        if (gpuCalls === 1) {
          triggerLoss = onLost;
          return makeBackend("webgpu", "initial");
        }
        if (gpuCalls === 2) throw new Error("WebGPU still restarting");
        return recoveredGpu;
      },
      createWebGl2: () => { throw new Error("WebGL2 unavailable"); },
      scheduleRetry: (fn, delayMs) => scheduled.push({ fn, delayMs }),
      baseRetryDelayMs: 10,
    });
    hub.onBackendRestored(() => { restoredCount += 1; });
    triggerLoss();
    await new Promise((r) => setImmediate(r));
    assert.equal(scheduled.length, 1);
    assert.equal(scheduled[0].delayMs, 10);

    // Retry 1: tries WebGL2 only -> fails -> retryAttempt=2 -> next retry reconsiders WebGPU.
    scheduled.shift().fn();
    await new Promise((r) => setImmediate(r));
    assert.equal(scheduled.length, 1);
    assert.equal(scheduled[0].delayMs, 20);
    assert.equal(gpuCalls, 2);

    // Retry 2: probes WebGPU again -> succeeds and restores listeners.
    scheduled.shift().fn();
    await new Promise((r) => setImmediate(r));
    hub.render({}, {}, {});
    assert.equal(gpuCalls, 3);
    assert.equal(hub.backendKind, "webgpu");
    assert.equal(recoveredGpu.renders, 1);
    assert.equal(restoredCount, 1);
  }
});

test("live output updates search counts, repeat shortcuts preserve Kitty keyup, redrawn links cancel, and newer input drops stale fallback", async (t) => {
  const term = await engine(t, 40, 4);
  const ptyData = [];
  const openedUrls = [];
  const searchCounts = [];
  let resolveFileCheck;
  let cursorPos = { xCss: 12, yCss: 4, col: 1, row: 0 };
  const surface = mountMockSurface(t, term, {
    isMacOS: true,
    onData: (data) => ptyData.push(data),
    onOpenUrl: (url) => openedUrls.push(url),
    onSearchResults: (r) => searchCounts.push(r),
    canOpenFile: () => new Promise((resolve) => { resolveFileCheck = resolve; }),
    customKeyEventHandler: (e) => !(e.code === "KeyA" && e.ctrlKey),
  }, {
    hub: { render() {} },
    atlas: { generation: 1 },
    clientToSurfacePx: () => cursorPos,
  });

  // 1. Search counts update when live output adds a match, while pure scrolling does not re-mark searchDirty.
  term.write("alpha\r\n");
  surface.search("needle", "next");
  surface.renderNow();
  assert.deepEqual(searchCounts.at(-1), { current: 0, total: 0 });
  term.write("found needle here\r\n");
  assert.equal(term.searchDirty, true);
  surface.renderNow();
  assert.equal(term.searchDirty, false);
  assert.equal(searchCounts.at(-1)?.total, 1);
  term.scrollViewportTop();
  assert.equal(term.searchDirty, false);

  // 2. Consumed repeat shortcut must not suppress Kitty release for a press that reached PTY.
  term.write("\x1b[>3u");
  ptyData.length = 0;
  const keyEv = (patch) => ({
    code: "KeyA", key: "a", shiftKey: false, ctrlKey: false, altKey: false, metaKey: false,
    repeat: false, isComposing: false, getModifierState: () => false,
    preventDefault() {}, stopPropagation() {}, ...patch,
  });
  surface.onKeyDown(keyEv({ repeat: false, ctrlKey: false }));
  surface.onKeyDown(keyEv({ repeat: true, ctrlKey: true }));
  surface.onKeyUp(keyEv({ repeat: false, ctrlKey: false }));
  assert.equal(ptyData.length, 2);

  // 3. Link replaced between pointerdown and pointerup must not open the new URL.
  term.write("\x1b[2J\x1b[H\x1b[?1000h\x1b[?1006hhttps://first.example/a");
  term.extractFrame(true);
  const mkPointer = (type, extra = {}) => ({
    type, target: surface.root, pointerType: "mouse", button: 0, pointerId: 1,
    clientX: cursorPos.xCss, clientY: cursorPos.yCss,
    shiftKey: false, ctrlKey: false, altKey: false, metaKey: false,
    preventDefault() {}, stopPropagation() {}, ...extra,
  });
  cursorPos = { xCss: 12, yCss: 4, col: 2, row: 0 };
  surface.onPointerDown(mkPointer("pointerdown"));
  term.write("\x1b[2J\x1b[Hhttps://second.example/b");
  term.extractFrame(true);
  surface.onPointerUp(mkPointer("pointerup"));
  assert.deepEqual(openedUrls, []);

  // 4. Newer PTY input (paste) while canOpenFile is pending drops stale Yes/No fallback click.
  term.write("\x1b[2J\x1b[HYes/No");
  term.extractFrame(true);
  ptyData.length = 0;
  cursorPos = { xCss: 12, yCss: 4, col: 1, row: 0 };
  surface.onPointerDown(mkPointer("pointerdown", { metaKey: true }));
  surface.onPointerUp(mkPointer("pointerup", { metaKey: true }));
  surface.paste("newer");
  assert.equal(ptyData.length, 1);
  resolveFileCheck(false);
  await new Promise((r) => setImmediate(r));
  assert.equal(ptyData.length, 1);
});
