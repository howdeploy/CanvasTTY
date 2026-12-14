import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { transformSync } from "esbuild";
import { constrainCanvasRegionBounds, snapCanvasRegionBounds } from "../src/renderer/src/features/workspace/canvasRegions.ts";
import {
  CANVAS_GROUP_DRAG_POINTER_ATTR,
  boundsChanged,
  canvasWorldRect,
  isGroupDragCapture
} from "../src/renderer/src/features/workspace/canvasSelectionGesture.ts";
import { FILE_CARD_MIN_SIZE, FILE_CARD_MAX_SIZE } from "../src/shared/contracts.ts";
import { normalizeFileCards } from "../src/main/services/SettingsStore.ts";
import { constrainResize, snapMove, snapResize } from "../src/renderer/src/features/workspace/snap.ts";

// Execute the production handlers, including pointer-id, cancellation and snapping paths.
async function terminalHandlers(isMacOS, zoom = 1, { snapEnabled = false, position = { x: 100, y: 200 }, connected = false } = {}) {
  const source = await readFile(new URL("../src/renderer/src/features/terminal/TerminalCard.tsx", import.meta.url), "utf8");
  const start = source.indexOf("  const startDrag =");
  const end = source.indexOf("  const activateSummary =", start);
  const code = transformSync(source.slice(start, end), { loader: "ts", target: "esnext" }).code;
  const initial = { position, size: { width: 800, height: 500 } };
  const liveBounds = { current: initial };
  const deferredBounds = { current: null };
  const commits = [];
  const duoDragStream = { current: { active: false } };
  const previews = [];
  const handlers = new Function("window", "dragState", "resizeState", "deferredBounds", "liveBounds", "session", "camera", "snapEnabled", "getSnapTargets", "snapMove", "constrainResize", "snapResize", "setPosition", "setSize", "onBoundsChange", "remoteDragRef", "duoWorkspace", "duoDragStream", "flushDuoDrag", "stopDuoDragStream", "boundsChanged", "isGroupDragCapture",
    code + ";return {startDrag, drag, endDrag, cancelDrag, startResize, resizeCard, endResize, cancelResize};")(
      { canvasTTY: { window: { isMacOS } } }, { current: null }, { current: null }, deferredBounds, liveBounds,
      { id: "own-test", ...initial }, { get: () => ({ zoom }) }, snapEnabled, () => [], snapMove, constrainResize, snapResize,
      () => {}, () => {}, (id, bounds) => commits.push({ id, bounds }),
      { current: undefined }, { get: () => ({ connected, reply: connected ? { state: { role: "host" } } : null }) },
      duoDragStream, () => previews.push(duoDragStream.current.latestPos), () => { duoDragStream.current.active = false; },
      boundsChanged, isGroupDragCapture);
  return { ...handlers, liveBounds, deferredBounds, duoDragStream, commits, initial, previews };
}
const event = (x, y, extra = {}) => ({
  pointerId: 1, button: 0, buttons: 1, clientX: x, clientY: y,
  target: { closest: () => null }, currentTarget: { setPointerCapture() {} },
  preventDefault() {}, stopPropagation() {}, ...extra
});
const groupDragEvent = (x, y, extra = {}) => {
  const pointerId = extra.pointerId ?? 1;
  return event(x, y, {
    ...extra,
    currentTarget: {
      setPointerCapture() {},
      closest: (selector) => selector === `[${CANVAS_GROUP_DRAG_POINTER_ATTR}]`
        ? { getAttribute: (name) => name === CANVAS_GROUP_DRAG_POINTER_ATTR ? String(pointerId) : null }
        : null
    }
  });
};

const offGrid = { snapEnabled: true, position: { x: 103, y: 207 } };

test("terminal clicks and movement along a resize edge preserve off-grid bounds", async () => {
  const h = await terminalHandlers(true, 1, offGrid);
  h.startDrag(event(10, 20));
  h.endDrag(event(10, 20, { buttons: 0 }));
  h.startResize(event(10, 20), "se");
  h.endResize(event(10, 20, { buttons: 0 }));
  h.startResize(event(10, 20), "e");
  h.endResize(event(10, 60, { buttons: 0 }));
  assert.deepEqual(h.liveBounds.current, h.initial);
  assert.deepEqual(h.commits, []);
});

test("an unmoved host press neither locks the Duo card nor overwrites a late guest move", async () => {
  const h = await terminalHandlers(true, 1, { ...offGrid, connected: true });
  const guest = { ...h.initial, position: { x: 241, y: 319 } };
  h.startDrag(event(10, 20));
  h.drag(event(10, 20));
  assert.equal(h.duoDragStream.current.active, false);
  assert.deepEqual(h.previews, []);
  h.deferredBounds.current = guest;
  h.endDrag(event(10, 20, { buttons: 0 }));
  assert.deepEqual(h.liveBounds.current, guest);
  assert.equal(h.deferredBounds.current, null);
  h.startDrag(event(10, 20));
  h.endDrag(event(10, 20, { buttons: 0 }));
  assert.deepEqual(h.previews, []);
  assert.deepEqual(h.commits, []);
});

test("returning to the press restores off-grid terminal bounds and Duo preview", async () => {
  const h = await terminalHandlers(true, 1, { ...offGrid, connected: true });
  h.startDrag(event(0, 0));
  h.drag(event(20, 20));
  h.drag(event(0, 0));
  assert.deepEqual(h.previews, [{ x: 120, y: 230 }, h.initial.position]);
  assert.deepEqual(h.liveBounds.current, h.initial);
  h.endDrag(event(0, 0, { buttons: 0 }));
  h.startResize(event(0, 0), "nw");
  h.resizeCard(event(20, 20));
  assert.notDeepEqual(h.liveBounds.current, h.initial);
  h.endResize(event(0, 0, { buttons: 0 }));
  assert.deepEqual(h.liveBounds.current, h.initial);
  assert.deepEqual(h.commits, []);
});

test("terminal snaps a fast release and commits the last snapped resize on capture loss", async () => {
  const h = await terminalHandlers(true, 1, offGrid);
  h.startDrag(event(0, 0));
  h.endDrag(event(20, 20, { buttons: 0 }));
  assert.deepEqual(h.commits[0].bounds.position, { x: 120, y: 230 });
  h.startResize(event(0, 0), "se");
  h.resizeCard(event(14, 26));
  h.cancelResize(event(0, 0, { type: "lostpointercapture", buttons: 0 }));
  assert.deepEqual(h.commits[1].bounds, { position: { x: 120, y: 230 }, size: { width: 810, height: 530 } });
});

test("terminal commits the release position even without a last pointermove", async () => {
  for (const zoom of [0.5, 1, 2]) {
    const h = await terminalHandlers(true, zoom);
    h.startDrag(event(10, 20));
    h.endDrag(event(110, 80, { buttons: 0 }));
    assert.deepEqual(h.commits, [{ id: "own-test", bounds: {
      position: { x: 100 + 100 / zoom, y: 200 + 60 / zoom }, size: h.initial.size
    } }]);
    h.cancelDrag();
    assert.deepEqual(h.liveBounds.current, h.commits[0].bounds, "lost capture after release cannot undo the commit");
  }
});

test("terminal ignores hover/other pointers, commits moved bounds on capture loss, and reverts on group-drag takeover", async () => {
  const h = await terminalHandlers(true);
  h.startDrag(event(0, 0));
  h.drag(event(400, 400, { buttons: 0 }));
  h.endDrag(event(400, 400, { buttons: 0, pointerId: 2 }));
  assert.deepEqual(h.liveBounds.current, h.initial);
  assert.deepEqual(h.commits, []);
  h.drag(event(100, 60));
  h.cancelDrag(event(0, 0, { type: "lostpointercapture", buttons: 0 }));
  h.endDrag(event(200, 100, { buttons: 0 }));
  assert.deepEqual(h.liveBounds.current, { position: { x: 200, y: 260 }, size: h.initial.size });
  assert.deepEqual(h.commits, [{ id: "own-test", bounds: { position: { x: 200, y: 260 }, size: h.initial.size } }]);

  const grouped = await terminalHandlers(true);
  grouped.startDrag(event(0, 0));
  grouped.drag(event(100, 60));
  grouped.cancelDrag(groupDragEvent(0, 0, { type: "lostpointercapture", buttons: 0 }));
  assert.deepEqual(grouped.liveBounds.current, grouped.initial);
  assert.deepEqual(grouped.commits, []);
});

test("release coordinates are authoritative on other platforms too", async () => {
  const h = await terminalHandlers(false);
  h.startDrag(event(0, 0));
  h.drag(event(50, 60));
  h.endDrag(event(100, 120, { buttons: 0 }));
  assert.deepEqual(h.commits[0].bounds.position, { x: 200, y: 320 });
});

test("pointercancel keeps moved bounds without applying synthetic release coordinates", async () => {
  const drag = await terminalHandlers(true);
  drag.startDrag(event(200, 300));
  drag.drag(event(400, 500));
  drag.endDrag(event(0, 0, { buttons: 0, type: "pointercancel" }));
  assert.deepEqual(drag.liveBounds.current, { position: { x: 300, y: 400 }, size: drag.initial.size });
  assert.deepEqual(drag.commits, [{ id: "own-test", bounds: { position: { x: 300, y: 400 }, size: drag.initial.size } }]);
  const resize = await terminalHandlers(true);
  resize.startResize(event(200, 300), "se");
  resize.endResize(event(0, 0, { buttons: 0, type: "pointercancel", pointerId: 2 }));
  assert.deepEqual(resize.commits, [], "another pointer cannot cancel the active resize");
  resize.endResize(event(0, 0, { buttons: 0, type: "pointercancel" }));
  assert.deepEqual(resize.liveBounds.current, resize.initial);
  assert.deepEqual(resize.commits, []);
});

async function regionHandlers(isMacOS, zoom = 1) {
  const source = await readFile(new URL("../src/renderer/src/features/workspace/CanvasRegionCard.tsx", import.meta.url), "utf8");
  const start = source.indexOf("  const initialBounds =");
  const end = source.indexOf("  return (", start);
  const code = transformSync(source.slice(start, end), { loader: "ts" }).code;
  const initial = { position: { x: 100, y: 200 }, size: { width: 800, height: 500 } };
  const commits = [];
  const h = new Function("window", "region", "camera", "snapEnabled", "snapTargets", "onBoundsChange", "onMovePreview", "useState", "useRef", "useEffect", "snapMove", "constrainCanvasRegionBounds", "snapCanvasRegionBounds", "boundsChanged",
    code + ";return { startDrag, drag, endDrag, cancelDrag, startResize, resize, endResize, cancelResize, liveBounds };")(
      { canvasTTY: { window: { isMacOS } } }, { id: "own-region", ...initial }, { get: () => ({ zoom }) }, false, [],
      (id, bounds, interaction) => commits.push({ id, bounds, interaction }), () => {},
      (value) => [value, () => {}], (current) => ({ current }), () => {},
      snapMove, constrainCanvasRegionBounds, snapCanvasRegionBounds, boundsChanged);
  return { ...h, initial, commits };
}

test("fast region resize uses release coordinates at every canvas zoom", async () => {
  for (const zoom of [0.5, 1, 2]) {
    const h = await regionHandlers(true, zoom);
    h.startResize(event(10, 20), "se");
    h.endResize(event(210, 120, { buttons: 0 }));
    assert.deepEqual(h.commits, [{ id: "own-region", interaction: "resize", bounds: {
      position: h.initial.position, size: { width: 800 + 200 / zoom, height: 500 + 100 / zoom }
    } }]);
    h.cancelResize(event(210, 120));
    assert.deepEqual(h.liveBounds.current, h.commits[0].bounds);
  }
});

test("region drag, capture loss and legacy platform resize remain distinct", async () => {
  const h = await regionHandlers(true);
  h.startDrag(event(0, 0));
  h.endDrag(event(100, 60, { buttons: 0 }));
  assert.deepEqual(h.commits[0].bounds.position, { x: 200, y: 260 });
  const interrupted = await regionHandlers(true);
  interrupted.startResize(event(0, 0), "se");
  interrupted.resize(event(150, 60));
  interrupted.cancelResize(event(0, 0, { type: "lostpointercapture", buttons: 0 }));
  interrupted.endResize(event(200, 100, { buttons: 0 }));
  assert.deepEqual(interrupted.liveBounds.current, { position: interrupted.initial.position, size: { width: 950, height: 560 } });
  assert.deepEqual(interrupted.commits, [{ id: "own-region", interaction: "resize", bounds: { position: interrupted.initial.position, size: { width: 950, height: 560 } } }]);
  const legacy = await regionHandlers(false);
  legacy.startResize(event(0, 0), "se");
  legacy.resize(event(50, 60));
  legacy.endResize(event(100, 120, { buttons: 0 }));
  assert.deepEqual(legacy.commits[0].bounds.size, { width: 900, height: 620 });
});

test("marquee includes a note reached only by the release event", async () => {
  const source = await readFile(new URL("../src/renderer/src/features/workspace/useCanvasPointerNavigation.ts", import.meta.url), "utf8");
  const start = source.indexOf("  const finishMarquee =");
  const end = source.indexOf("  const updateGroupDrag =", start);
  const code = transformSync(source.slice(start, end), { loader: "ts" }).code;
  for (const isMacOS of [false, true]) {
    const state = { current: { pointerId: 1, start: { x: 0, y: 0 }, current: { x: 200, y: 200 }, moved: true } };
    const selected = [];
    const update = (event) => { state.current.current = { x: event.clientX, y: event.clientY }; };
    const finish = new Function("window", "useCallback", "marqueeState", "viewport", "setMarquee", "suppressClick", "onMarqueeSelectionRef", "cameraRef", "canvasWorldRect", "updateMarquee",
      code + ";return finishMarquee;")(
        { canvasTTY: { window: { isMacOS } }, setTimeout() {} }, (fn) => fn, state,
        { current: null }, () => {}, { current: false }, { current: (rect) => selected.push(rect) },
        { current: { x: 0, y: 0, zoom: 1 } }, canvasWorldRect, update);
    finish(event(400, 400, { buttons: 0 }));
    const rect = selected[0];
    const note = { position: { x: 350, y: 350 }, size: { width: 40, height: 40 } };
    assert.equal(rect.position.x + rect.size.width >= note.position.x, true);
    assert.equal(state.current, null);
  }
});

async function fileHandlers(zoom = 1, snapEnabled = false, position = { x: 10, y: 15 }) {
  const source = await readFile(new URL("../src/renderer/src/features/files/FileBrowserCard.tsx", import.meta.url), "utf8");
  const handlers = source.slice(source.indexOf("  const applyBounds ="), source.indexOf("  const effectiveError ="));
  const constraints = source.slice(source.indexOf("function constrainFileBrowserResize("));
  const code = transformSync(handlers + constraints, { loader: "ts" }).code;
  const initial = { position, size: { width: 780, height: 520 } };
  const liveBounds = { current: initial };
  const commits = [];
  const env = {
    dragState: { current: null }, resizeState: { current: null }, deferredBounds: { current: null }, liveBounds, zoom, snapEnabled,
    snapMove, snapResize, FILE_CARD_MIN_SIZE, FILE_CARD_MAX_SIZE, getSnapTargets: () => [],
    setPosition() {}, setSize() {}, onChangeBounds: bounds => commits.push(bounds),
    boundsChanged, isGroupDragCapture
  };
  const build = new Function(...Object.keys(env), code + ";return {startDrag,drag,endDrag,cancelDrag,startResize,resize,endResize,cancelResize};");
  return { ...build(...Object.values(env)), initial, liveBounds, commits };
}

test("Files drag and resize use the release coordinates including the final unreported movement", async () => {
  for (const zoom of [0.5, 1, 2]) {
    const h = await fileHandlers(zoom);
    h.startDrag(event(0, 0));
    h.drag(event(10, 10));
    h.endDrag(event(100, 50, { type: "pointerup", buttons: 0 }));
    const position = { x: 10 + 100 / zoom, y: 15 + 50 / zoom };
    assert.deepEqual(h.commits, [{ position, size: h.initial.size }]);
    h.startResize(event(0, 0), "se");
    h.endResize(event(140, 80, { type: "pointerup", buttons: 0 }));
    assert.deepEqual(h.commits[1], { position, size: { width: 780 + 140 / zoom, height: 520 + 80 / zoom } });
  }
});

test("interrupted Files gestures commit moved bounds except on group-drag takeover", async () => {
  for (const drag of [true, false]) {
    for (const type of ["pointercancel", "lostpointercapture"]) {
      const h = await fileHandlers();
      if (drag) { h.startDrag(event(0, 0)); h.drag(event(40, 50)); }
      else { h.startResize(event(0, 0), "se"); h.resize(event(40, 50)); }
      const moved = h.liveBounds.current;
      assert.notDeepEqual(moved, h.initial);
      const cancel = type === "pointercancel" ? (drag ? h.endDrag : h.endResize) : (drag ? h.cancelDrag : h.cancelResize);
      cancel(event(0, 0, { type, buttons: 0, pointerId: 2 }));
      assert.deepEqual(h.commits, []);
      cancel(event(0, 0, { type, buttons: 0 }));
      assert.deepEqual(h.liveBounds.current, moved);
      assert.deepEqual(h.commits, [moved]);
    }
  }
  const grouped = await fileHandlers();
  grouped.startDrag(event(0, 0));
  grouped.drag(event(40, 50));
  grouped.cancelDrag(groupDragEvent(0, 0, { type: "lostpointercapture", buttons: 0 }));
  assert.deepEqual(grouped.liveBounds.current, grouped.initial);
  assert.deepEqual(grouped.commits, []);
});

test("Files minimum and maximum sizes survive settings normalization with or without snapping", async () => {
  for (const snapped of [true, false]) {
    for (const [delta, expected] of [[2000, { width: 1600, height: 1200 }], [-2000, { width: 480, height: 360 }]]) {
      const h = await fileHandlers(1, snapped, { x: 0, y: 0 });
      h.startResize(event(0, 0), "se");
      h.endResize(event(delta, delta, { type: "pointerup", buttons: 0 }));
      const bounds = h.commits[0];
      assert.deepEqual(bounds.size, expected);
      const card = { id: "files", root: { rootType: "folder" }, ...bounds };
      assert.deepEqual(normalizeFileCards([card])[0].size, expected);
    }
  }
});

test("clicking a Files card or resize handle preserves its existing off-grid bounds", async () => {
  const h = await fileHandlers(1, true);
  h.startDrag(event(0, 0));
  h.endDrag(event(0, 0, { type: "pointerup", buttons: 0 }));
  h.startResize(event(0, 0), "se");
  h.endResize(event(0, 0, { type: "pointerup", buttons: 0 }));
  assert.deepEqual(h.commits, [h.initial, h.initial]);
});
