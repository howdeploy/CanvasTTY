import assert from "node:assert/strict";
import test from "node:test";
import { importWithFakeReact } from "./helpers/fake-react.mjs";
import {
  browserCanvasWidgetId,
  canvasWidgetFocusAfterClick,
  canvasWidgetInDirection,
  homeCanvasWidgetId,
  pluginCanvasWidgetId,
  terminalCanvasWidgetId
} from "../src/renderer/src/features/workspace/canvasWidgetFocus.ts";

test("canvas widget ids are stable across each focusable input surface", () => {
  assert.equal(terminalCanvasWidgetId("pty-1"), "terminal:pty-1");
  assert.equal(pluginCanvasWidgetId("canvas-1"), "plugin-canvas:canvas-1");
  assert.equal(homeCanvasWidgetId("core.sessions"), "home:core.sessions");
  assert.equal(browserCanvasWidgetId, "browser");
});

test("a files layer routes directional focus exactly like a note layer", () => {
  const candidates = [
    { id: "terminal:left", bounds: { position: { x: 0, y: 0 }, size: { width: 200, height: 100 } } },
    { id: "note:n", bounds: { position: { x: 400, y: 0 }, size: { width: 200, height: 100 } } },
    { id: "files:f", bounds: { position: { x: 800, y: 0 }, size: { width: 200, height: 100 } } }
  ];
  assert.equal(canvasWidgetInDirection(candidates, "terminal:left", "right", { x: 0, y: 0 }), "note:n");
  assert.equal(canvasWidgetInDirection(candidates, "note:n", "right", { x: 0, y: 0 }), "files:f");
  assert.equal(canvasWidgetInDirection(candidates, "files:f", "left", { x: 0, y: 0 }), "note:n");
});

test("only a click outside every widget clears logical input focus", () => {
  assert.equal(canvasWidgetFocusAfterClick("terminal:one", {
    isWidget: true,
    focusableWidgetId: "browser"
  }), "browser");
  assert.equal(canvasWidgetFocusAfterClick("terminal:one", {
    isWidget: true,
    focusableWidgetId: null
  }), "terminal:one");
  assert.equal(canvasWidgetFocusAfterClick("terminal:one", {
    isWidget: false,
    focusableWidgetId: null
  }), null);
});

const cards = [
  { id: "terminal:left", bounds: { position: { x: 0, y: 0 }, size: { width: 400, height: 300 } } },
  { id: "terminal:right", bounds: { position: { x: 900, y: 0 }, size: { width: 400, height: 300 } } },
  { id: "plugin-canvas:below", bounds: { position: { x: -900, y: 700 }, size: { width: 400, height: 300 } } },
  { id: browserCanvasWidgetId, bounds: { position: { x: 0, y: -900 }, size: { width: 400, height: 300 } } }
];

test("arrows pick the nearest widget in that direction across mixed card kinds", () => {
  assert.equal(canvasWidgetInDirection(cards, "terminal:left", "right", { x: 0, y: 0 }), "terminal:right");
  assert.equal(canvasWidgetInDirection(cards, "terminal:left", "down", { x: 0, y: 0 }), "plugin-canvas:below");
  assert.equal(canvasWidgetInDirection(cards, "terminal:left", "up", { x: 0, y: 0 }), browserCanvasWidgetId);
  assert.equal(canvasWidgetInDirection(cards, "terminal:right", "left", { x: 0, y: 0 }), "terminal:left");
});

test("a direction with nothing ahead keeps focus where it is", () => {
  assert.equal(canvasWidgetInDirection(cards, "terminal:right", "right", { x: 0, y: 0 }), null);
  assert.equal(canvasWidgetInDirection(cards, browserCanvasWidgetId, "up", { x: 0, y: 0 }), null);
});

test("without a current widget the viewport centre is the origin", () => {
  // Centre sits right of every card, so the closest one to the left is the nearest by distance.
  assert.equal(canvasWidgetInDirection(cards, null, "left", { x: 2_000, y: 150 }), "terminal:right");
  assert.equal(canvasWidgetInDirection([], null, "up", { x: 0, y: 0 }), null);
});

test("an unknown current id falls back to the origin instead of jumping backwards", () => {
  const origin = { x: 0, y: 0 };
  assert.equal(canvasWidgetInDirection(cards, "terminal:gone", "down", origin), "terminal:left");
  assert.equal(canvasWidgetInDirection(cards, "terminal:gone", "down", origin),
    canvasWidgetInDirection(cards, null, "down", origin));
});

test("canvas focus directions follow the configured keyboard bindings", async () => {
  const { readFile } = await import("node:fs/promises");
  const source = await readFile(new URL("../src/renderer/src/features/workspace/WorkspaceCanvas.tsx", import.meta.url), "utf8");
  assert.match(source, /CANVAS_FOCUS_ARROWS[^}]*focusUp: "up"/);
  assert.match(source, /matchesShortcut\(event, settings\.shortcuts\[action\]\)/);
  assert.doesNotMatch(source, /canvasFocusShortcut/);
});

test("useCanvasWidgetFocus updates stateRef synchronously before React re-renders and keeps newer focus on stale unmount cleanup", async (t) => {
  const hook = await importWithFakeReact("src/renderer/src/features/workspace/useCanvasWidgetFocus.ts", "useCanvasWidgetFocus");
  hook.__reset();

  class TestElement {
    constructor(dataset = {}, parent = null) {
      this.dataset = dataset;
      this.parent = parent;
    }

    closest(selector) {
      if (selector !== "[data-canvas-widget-id]") return null;
      for (let node = this; node; node = node.parent) {
        if ("canvasWidgetId" in node.dataset) return node;
      }
      return null;
    }
  }

  const previousElement = globalThis.Element;
  const previousWindow = globalThis.window;
  globalThis.Element = TestElement;
  globalThis.window = { setTimeout, clearTimeout };
  t.after(() => {
    hook.__unmount();
    if (previousElement === undefined) delete globalThis.Element;
    else globalThis.Element = previousElement;
    if (previousWindow === undefined) delete globalThis.window;
    else globalThis.window = previousWindow;
  });

  const terminalA = new TestElement({ canvasWidgetId: "terminal:a", canvasWidgetFocusable: "true" });
  const terminalB = new TestElement({ canvasWidgetId: "terminal:b", canvasWidgetFocusable: "true" });
  const background = new TestElement();
  let domWidgets = [terminalA, terminalB];
  const viewport = { current: { querySelectorAll: () => domWidgets } };
  const options = {
    viewport,
    settings: { hoverFocus: false, hoverFocusSpeed: "normal" },
    activeSessionId: null,
    browserSelected: false,
    widgetTreeVersion: "a,b"
  };
  const render = (patch, flush = true) => {
    if (patch) Object.assign(options, patch);
    if (flush) hook.__flush();
    return hook.__render(hook.useCanvasWidgetFocus, options);
  };

  let controller = render();
  assert.equal(controller.stateRef.current.id, null);

  controller.focus("terminal:a", "explicit");
  assert.equal(controller.stateRef.current.id, "terminal:a", "wheel routing sees explicit focus before React re-renders");

  controller.handleClick({ target: background });
  assert.equal(controller.stateRef.current.id, null, "background click clears stateRef synchronously");

  controller.handleClick({ target: terminalA });
  assert.equal(controller.stateRef.current.id, "terminal:a", "widget click updates stateRef synchronously");

  // Commit terminal:a, then unmount terminal:a while a newer synchronous focus targets terminal:b before flushing.
  controller = render();
  assert.equal(controller.state.id, "terminal:a");
  domWidgets = [terminalB];
  controller.focus("terminal:b", "explicit");
  controller = render({ widgetTreeVersion: "b" }, false);
  assert.equal(controller.stateRef.current.id, "terminal:b", "cleanup effect checks stateRef and does not wipe newer focus");
});
