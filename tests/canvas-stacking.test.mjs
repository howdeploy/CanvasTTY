import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { stripTypeScriptTypes } from "node:module";
import test from "node:test";
import {
  boundsEqual,
  boundsOverlap,
  bringCanvasLayerToFront,
  canvasCardOcclusions,
  canvasLayersAbove,
  canvasLayerZIndex,
  canvasScreenRect,
  keepLiveIds,
  pruneToLive,
  snapTargetGetters,
  reconcileCanvasLayerOrder
} from "../src/renderer/src/features/workspace/canvasStacking.ts";
import {
  CANVAS_GROUP_DRAG_POINTER_ATTR,
  boundsChanged,
  canvasWorldRect,
  isGroupDragCapture
} from "../src/renderer/src/features/workspace/canvasSelectionGesture.ts";
import { MAX_BROWSER_CARD_OCCLUSIONS } from "../src/shared/browserViewportCoverage.ts";
import { IPC } from "../src/shared/contracts.ts";
import { upsertSession } from "../src/renderer/src/lib/sessionReconciliation.ts";

const bounds = (x, y, width = 200, height = 120) => ({
  position: { x, y },
  size: { width, height }
});

test("an ordinary activation moves the selected canvas window to the front", () => {
  const initial = ["terminal:a", "browser", "note:n"];
  const raised = bringCanvasLayerToFront(initial, "terminal:a");
  assert.deepEqual(raised, ["browser", "note:n", "terminal:a"]);
  assert.equal(canvasLayerZIndex(raised, "terminal:a"), 3);
  assert.deepEqual(initial, ["terminal:a", "browser", "note:n"]);
});

test("layer reconciliation keeps user order and appends only new live windows", () => {
  assert.deepEqual(
    reconcileCanvasLayerOrder(["browser", "terminal:a", "stale", "terminal:a"], ["terminal:a", "browser", "note:n"]),
    ["browser", "terminal:a", "note:n"]
  );
});

test("an unchanged layer order reconciles to the same array", () => {
  const order = ["browser", "terminal:a", "note:n"];
  assert.equal(reconcileCanvasLayerOrder(order, ["note:n", "terminal:a", "browser"]), order);
  assert.notEqual(reconcileCanvasLayerOrder(order, ["terminal:a", "browser"]), order);
});

test("only higher cards intersecting the workspace-clipped browser page report coverage", () => {
  const workspace = { left: 0, top: 32, right: 800, bottom: 600 };
  const page = { left: 100, top: 0, right: 400, bottom: 300 };
  const cards = new Map([
    ["terminal:a", { left: 150, top: 30, right: 350, bottom: 40 }],
    ["note:n", { left: 410, top: 40, right: 580, bottom: 140 }]
  ]);
  const coverage = (order) => canvasCardOcclusions(page, workspace,
    canvasLayersAbove(order, "browser").map((id) => cards.get(id)));

  assert.deepEqual(coverage(["browser", "terminal:a", "note:n"]), {
    cardOcclusion: "partial", cardOcclusions: [{ x: 150, y: 32, width: 200, height: 8 }]
  });
  assert.deepEqual(coverage(["terminal:a", "browser", "note:n"]), {});
  cards.get("terminal:a").bottom = 32;
  assert.deepEqual(coverage(["browser", "terminal:a", "note:n"]), {});
});

test("overlapping cards cover the entire clipped page only when their union leaves no opening", () => {
  const page = { left: -12, top: 4, right: 420, bottom: 320 };
  const workspace = { left: 0, top: 31.25, right: 300, bottom: 280 };
  const cards = [
    { left: -3, top: 0, right: 151, bottom: 320 },
    { left: 149, top: 10, right: 420, bottom: 128.25 },
    { left: 149, top: 128.25, right: 325, bottom: 410 }
  ];
  assert.equal(canvasCardOcclusions(page, workspace, cards).cardOcclusion, "full");
  cards[2].top = 128.375;
  assert.deepEqual(canvasCardOcclusions(page, workspace, cards), {
    cardOcclusion: "partial",
    cardOcclusions: [
      { x: 0, y: 31.25, width: 151, height: 248.75 },
      { x: 149, y: 31.25, width: 151, height: 97 },
      { x: 149, y: 128.375, width: 151, height: 151.625 }
    ]
  });
});

test("geometry above the IPC rectangle limit falls back to a fully hidden page", () => {
  const page = { left: 0, top: 0, right: 300, bottom: 300 };
  const workspace = { left: 0, top: 32, right: 300, bottom: 300 };
  const card = { left: 12, top: 40, right: 100, bottom: 90 };
  const allowed = Array.from({ length: MAX_BROWSER_CARD_OCCLUSIONS }, () => card);
  assert.equal(canvasCardOcclusions(page, workspace, allowed).cardOcclusion, "partial");
  assert.deepEqual(canvasCardOcclusions(page, workspace, [...allowed, card]), { cardOcclusion: "full" });
});

test("the page is converted to screen space as the exact inverse of the marquee converter", () => {
  const camera = { x: 40, y: -30, zoom: 0.5 };
  const page = bounds(100, 50, 200, 120);
  assert.deepEqual(canvasScreenRect(page, camera), bounds(90, -5, 100, 60));
  assert.deepEqual(canvasWorldRect({ x: 90, y: -5 }, { x: 190, y: 55 }, camera), page);
});

test("an overlay hides the page only where its screen box actually overlaps", () => {
  const camera = { x: 0, y: 0, zoom: 2 };
  const page = canvasScreenRect(bounds(0, 0, 400, 300), camera);
  assert.equal(boundsOverlap(page, bounds(800, 600, 190, 122)), false);
  assert.equal(boundsOverlap(page, bounds(799, 599, 190, 122)), true);
});

test("a re-measure compares equal by value, so the observer cannot re-render itself", () => {
  assert.equal(boundsEqual(bounds(100, 50, 200, 120), bounds(100, 50, 200, 120)), true);
  assert.equal(boundsEqual(bounds(100, 50, 200, 120), bounds(100.5, 50, 200, 120)), false);
});

test("embedded plugin focus participates in ordinary click-to-front activation", async () => {
  const source = await readFile(new URL(
    "../src/renderer/src/features/plugins/PluginFrame.tsx",
    import.meta.url
  ), "utf8");
  assert.match(source, /<iframe[\s\S]*?onFocus=\{onFocus\}/);
});

test("per-session canvas state forgets closed sessions and keeps its identity while nothing closed", async () => {
  const live = new Set(["a", "b"]);
  const toggles = new Map([["a", () => "a"], ["gone", () => "gone"], ["b", () => "b"]]);
  const a = toggles.get("a");
  pruneToLive(toggles, live);
  assert.deepEqual([...toggles.keys()], ["a", "b"]);
  assert.equal(toggles.get("a"), a, "a live session keeps its callback");
  const master = new Set(["a", "gone"]);
  assert.deepEqual([...keepLiveIds(master, live)], ["a"]);
  const unchanged = new Set(["b"]);
  assert.equal(keepLiveIds(unchanged, live), unchanged, "no state change when nothing closed");
  const source = await readFile(new URL("../src/renderer/src/features/workspace/WorkspaceCanvas.tsx", import.meta.url), "utf8");
  assert.match(source, /pruneToLive\(fullscreenToggles\.current, liveSessionIds\)/u);
  assert.match(source, /setMasterPixelSkinSessionIds\(\(current\) => keepLiveIds\(current, liveSessionIds\)\)/u);
});

test("a local drag or resize interrupted by lost pointer capture commits moved bounds unless a group drag takes over", async () => {
  const read = (path) => readFile(new URL(`../src/renderer/src/features/${path}`, import.meta.url), "utf8");
  const card = await read("terminal/TerminalCard.tsx");
  const handler = (name) => {
    const start = card.indexOf(`const ${name} = `);
    return card.slice(start, card.indexOf("};", start) + 2);
  };
  for (const name of ["cancelDrag", "cancelResize"]) {
    const saved = bounds(10, 20);
    const moved = bounds(80, 90);
    const state = { current: { pointerId: 1, startBounds: saved } };
    const liveBounds = { current: moved };
    const applied = [];
    const committed = [];
    const cancel = new Function(
      "dragState", "resizeState", "deferredBounds", "liveBounds", "session", "applyLiveBounds", "stopDuoDragStream",
      "onBoundsChange", "boundsChanged", "isGroupDragCapture", "remoteDragRef",
      `${stripTypeScriptTypes(`${handler("finishGesture")}\n${handler(name)}`)} return ${name};`
    )(
      state, state, { current: null }, liveBounds, { id: "s1", ...saved }, value => applied.push(value), () => {},
      (id, next) => committed.push({ id, bounds: next }), boundsChanged, isGroupDragCapture, { current: undefined }
    );
    cancel({ pointerId: 2 });
    assert.deepEqual(committed, [], `${name}: another pointer cannot end the gesture`);
    cancel({ pointerId: 1 });
    assert.deepEqual(committed, [{ id: "s1", bounds: moved }], `${name}: commits moved bounds`);
    assert.deepEqual(applied, []);
    assert.equal(state.current, null);
    cancel();
    assert.deepEqual(committed, [{ id: "s1", bounds: moved }], `${name}: an ended gesture is untouched`);

    if (name === "cancelDrag") {
      state.current = { pointerId: 1, startBounds: saved };
      liveBounds.current = moved;
      cancel({
        pointerId: 1,
        currentTarget: {
          closest: (selector) => selector === `[${CANVAS_GROUP_DRAG_POINTER_ATTR}]`
            ? { getAttribute: (attr) => attr === CANVAS_GROUP_DRAG_POINTER_ATTR ? "1" : null }
            : null
        }
      });
      assert.deepEqual(applied, [saved], "cancelDrag: group-drag takeover restores startBounds");
      assert.equal(committed.length, 1, "cancelDrag: group-drag takeover does not commit separately");
    }
  }
  const region = await read("workspace/CanvasRegionCard.tsx");
  const cancelDrag = region.slice(region.indexOf("const cancelDrag = "), region.indexOf("};", region.indexOf("const cancelDrag = ")));
  assert.match(cancelDrag, /boundsChanged\(state\.startBounds, liveBounds\.current\)/u);
  assert.match(cancelDrag, /onBoundsChange\(region\.id, liveBounds\.current, "move"\)/u);
  assert.match(cancelDrag, /onMovePreview\(region\.id, null\)/u);
});

test("Duo bounds rejection rolls back only the matching optimistic move", async () => {
  const read = path => readFile(new URL(`../src/${path}`, import.meta.url), "utf8");
  const ipc = await read("main/ipc/registerIpc.ts");
  const app = await read("renderer/src/App.tsx");
  const session = { id: "a", revision: 1, ...bounds(10, 20) };
  let sessions = [{ ...session, buffer: "output" }];
  const pending = new Map();
  const replies = [];
  let handleBounds;
  new Function("ipcMain", "IPC", "isMainRenderer", "getMainWindow", "duo", "terminals",
    stripTypeScriptTypes(ipc.slice(ipc.indexOf("ipcMain.on(IPC.terminalBounds,"), ipc.indexOf("ipcMain.handle(IPC.terminalRename,")))
  )(
    { on(channel, handler) { assert.equal(channel, IPC.terminalBounds); handleBounds = handler; } },
    IPC, () => true, () => null,
    { isDraggedByPeer: (id, role) => id === session.id && role === "host" },
    { getMetadata: id => id === session.id ? session : undefined, setBounds: () => assert.fail("peer owns the drag") }
  );
  const terminal = {
    onSession: listener => listener,
    setBounds(id, value) {
      handleBounds({ reply(channel, payload) {
        assert.equal(channel, IPC.terminalSession);
        replies.push(structuredClone(payload));
      } }, id, value);
    }
  };
  const subscribe = app.slice(app.indexOf("const unsubscribeSession ="), app.indexOf("const unsubscribeGitRisk ="));
  const change = app.slice(app.indexOf("const changeSessionBounds ="), app.indexOf("const toggleSessionFullscreen ="));
  const { move, receive } = new Function(
    "window", "terminalApi", "useCallback", "pendingSessionBoundsRef", "setSessions", "boundsEqual", "upsertSession",
    `const active = true;
     ${stripTypeScriptTypes(subscribe + change)}
     return { move: changeSessionBounds, receive: unsubscribeSession };`
  )({ canvasTTY: { terminal } }, terminal, fn => fn, { current: pending }, update => { sessions = update(sessions); },
    boundsEqual, upsertSession);

  const first = bounds(80, 90);
  const second = bounds(140, 150);
  move(session.id, first);
  move(session.id, second);
  assert.deepEqual(replies, [{ session, rejectedBounds: first }, { session, rejectedBounds: second }]);
  receive(replies[0]);
  assert.deepEqual(pending.get(session.id)?.bounds, second);
  assert.deepEqual(sessions, [{ ...session, ...second, buffer: "output" }]);
  receive(replies[1]);
  assert.equal(pending.has(session.id), false);
  assert.deepEqual(sessions, [{ ...session, buffer: "output" }]);
});

test("Duo drag previews yield to session bounds regardless of commit order", async () => {
  const source = (await readFile(new URL("../src/renderer/src/features/terminal/TerminalCard.tsx", import.meta.url), "utf8")).replaceAll("\r\n", "\n");
  const start = source.indexOf("const remoteDragging = ");
  const effects = source.slice(start, source.indexOf("  useEffect(() => {\n    return () => {", start));
  const render = new Function(
    "session", "remoteDrag", "useEffect", "remoteDragMotion", "liveBounds", "card", "setPosition", "setSize",
    "requestAnimationFrame", "cancelAnimationFrame", "useLayoutEffect", "cancelDrag", "cancelResize",
    `const dragState = {}, resizeState = {}, deferredBounds = {}, fullscreen = false;
     ${stripTypeScriptTypes(effects)}`
  );
  const initial = bounds(10, 20);
  const preview = { x: 120, y: 150 };
  for (const order of ["before", "together", "after", "return"]) {
    const saved = order === "return" ? initial : bounds(90, 80, 320, 240);
    const live = { current: initial };
    const motion = { current: {} };
    const card = { current: { style: {} } };
    const state = { ...initial };
    const dependencies = [];
    const cancelled = [];
    let frame;
    function update(session, drag) {
      let index = 0;
      function useEffect(effect, deps) {
        const previous = dependencies[index];
        dependencies[index++] = deps;
        if (!previous || deps.some((value, i) => value !== previous[i])) effect();
      }
      render(session, drag, useEffect, motion, live, card,
        position => { state.position = position; }, size => { state.size = size; },
        tick => { frame = tick; return 1; }, () => { frame = null; },
        useEffect, () => cancelled.push("drag"), () => cancelled.push("resize"));
    }
    update(initial, preview);
    frame(performance.now() + 16);
    assert.match(card.current.style.transform, /^translate3d\(/u);
    if (order === "before") update(saved, preview);
    assert.deepEqual(live.current, initial);
    const atEnd = order === "after" ? initial : saved;
    update(atEnd, undefined);
    assert.equal(frame, null);
    assert.equal(card.current.style.transform, `translate(${atEnd.position.x}px, ${atEnd.position.y}px)`, order);
    if (order === "after") {
      assert.deepEqual(live.current, initial);
      assert.deepEqual(state, initial);
      update(saved, undefined);
    }
    assert.deepEqual(live.current, saved, order);
    assert.deepEqual(state, saved, order);
    assert.deepEqual(cancelled.sort(), ["drag", "resize"], order);
  }
});

test("snap targets are built only when a card's drag starts, from the layout of that moment", async () => {
  const home = bounds(0, 0, 1000, 1000);
  const a = bounds(10, 10);
  const b = bounds(300, 10);
  const c = bounds(600, 10);
  let reads = 0;
  let layout = { fixed: [home], windows: [a, b, c], byLayer: new Map([["a", a], ["b", b], ["c", c]]) };
  const getters = snapTargetGetters(() => { reads += 1; return layout; });

  // Rendering hands every card its getter: the same function each render, and no list is built.
  const forB = getters.forLayer("b");
  for (let render = 0; render < 5; render += 1) {
    assert.equal(getters.forLayer("a"), getters.forLayer("a"));
    assert.equal(getters.forLayer("b"), forB);
    getters.forLayer("c");
  }
  assert.equal(reads, 0, "no snap-target list is built while cards only render");

  // A drag of b starts: only b's list, every other window plus the fixed targets.
  assert.deepEqual(forB(), [home, a, c]);
  assert.equal(reads, 1);

  // A neighbour moved since: the next drag sees the new layout through the same getter.
  const movedA = bounds(20, 500);
  layout = { fixed: [home], windows: [movedA, b, c], byLayer: new Map([["a", movedA], ["b", b], ["c", c]]) };
  assert.deepEqual(forB(), [home, movedA, c]);

  getters.prune(new Set(["a", "c"]));
  assert.notEqual(getters.forLayer("b"), forB, "a removed card's getter is dropped");

  const source = await readFile(new URL("../src/renderer/src/features/workspace/WorkspaceCanvas.tsx", import.meta.url), "utf8");
  assert.doesNotMatch(source, /allWindowBounds\.filter\(/u, "no per-card filter in render");
  for (const card of ["terminal/TerminalCard", "plugins/PluginCanvasCard", "browser/BrowserCard", "notes/StickyNoteCard"]) {
    const text = await readFile(new URL(`../src/renderer/src/features/${card}.tsx`, import.meta.url), "utf8");
    const starts = card === "plugins/PluginCanvasCard" ? 3 : 2;
    assert.equal((text.match(/snapTargets: snapEnabled \? getSnapTargets\(\) : \[\]/gu) ?? []).length, starts,
      `${card} takes its targets only when header/mascot drag or resize starts`);
  }
});

test("ordinary overlays combine for full browser coverage without changing workspace geometry", () => {
  const workspace = { left: 10, top: 50, right: 810, bottom: 650 };
  const page = { left: 110, top: 150, right: 510, bottom: 450 };
  const left = { left: 110, top: 150, right: 210, bottom: 450 };
  const right = { left: 210, top: 150, right: 510, bottom: 450 };
  assert.deepEqual(canvasCardOcclusions(page, workspace, []), {});
  assert.equal(canvasCardOcclusions(page, workspace, [left]).cardOcclusion, "partial");
  assert.equal(canvasCardOcclusions(page, workspace, [left, right]).cardOcclusion, "full");
  assert.equal(canvasCardOcclusions(page, workspace, [left, { ...right, left: 310 }]).cardOcclusion, "partial");
});
