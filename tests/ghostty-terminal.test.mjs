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
loader.deregister();
const wasm = await WebAssembly.compile(await readFile(new URL("../../../assets/ghostty/ghostty-vt.wasm", ghostty)));
const theme = { foreground: "#ffffff", background: "#000000", cursor: "#eeeeee", selectionBackground: "#888888" };

async function engine(t, cols = 30, rows = 8) {
  const instance = await WebAssembly.instantiate(wasm);
  const terminal = new GhosttyTerminalEngine(instance.exports, { cols, rows, theme: buildGhosttyThemeColors(theme) });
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

test("native mouse click counts select a word and a line in both screen buffers", async (t) => {
  const term = await engine(t);
  const element = () => ({
    dataset: {}, style: {}, classList: { add() {}, remove() {}, toggle() {} },
    closest: () => null, append() {}, setAttribute() {}, addEventListener() {},
    setPointerCapture() {}, hasPointerCapture: () => false, focus() {},
    getContext: () => ({ measureText: () => ({ width: 100 }) }),
  });
  const doc = globalThis.document, win = globalThis.window, observer = globalThis.ResizeObserver;
  t.after(() => Object.assign(globalThis, { document: doc, window: win, ResizeObserver: observer }));
  globalThis.document = { createElement: element };
  globalThis.window = { devicePixelRatio: 1, addEventListener() {}, matchMedia: () => ({ addEventListener() {} }) };
  globalThis.ResizeObserver = class { observe() {} };
  t.mock.method(GhosttyTerminalSurface.prototype, "initAsync", async () => {});
  const surface = new GhosttyTerminalSurface({ host: element(), fontFamily: "monospace", theme, getCopyOnSelect: () => false });
  Object.assign(surface, { engine: term, focus() {}, scheduleRender() {}, clientToSurfacePx: () => ({ col: 6, row: 0 }) });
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
