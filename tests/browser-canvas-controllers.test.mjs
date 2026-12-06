import assert from "node:assert/strict";
import test from "node:test";
import { BrowserCanvasGestureController } from "../src/main/services/browser/BrowserCanvasGestureController.ts";
import { BrowserCanvasPointerRouter } from "../src/main/services/browser/BrowserCanvasPointerRouter.ts";

function wheelInput(overrides = {}) {
  return {
    deltaX: 2,
    deltaY: 8,
    deltaMode: 0,
    viewportWidth: 800,
    viewportHeight: 600,
    ctrlKey: false,
    metaKey: false,
    screenX: 240,
    screenY: 280,
    topFrame: true,
    clientX: 140,
    clientY: 160,
    ...overrides
  };
}

function gestureHarness(nativeRelay = false) {
  let now = 1_000;
  let focused = false;
  let captureMode = "off";
  let hudBounds = null;
  let overrides = { wheelActive: false, navigationActive: false };
  let viewport = {
    x: 100,
    y: 100,
    width: 800,
    height: 600,
    surface: "native",
    showAgentPresence: false
  };
  const trace = [];
  const contents = {
    isDestroyed: () => false,
    getZoomFactor: () => viewport.canvasScale ?? 1,
    capturePage: async () => { throw new Error("capture unavailable in unit test"); }
  };
  const sink = {
    preserve: () => {
      trace.push("sink:preserve");
      return true;
    },
    restore: () => {
      trace.push("sink:restore");
      return true;
    }
  };
  const tab = {
    id: "tab-1",
    documentRevision: 1,
    view: { webContents: contents, getBounds: () => viewport },
    canvasSinkViewport: sink
  };
  const owner = {
    isDestroyed: () => false,
    getContentBounds: () => ({ x: 100, y: 120, width: 1_200, height: 900 })
  };
  const controller = new BrowserCanvasGestureController({
    getOwner: () => owner,
    getViewport: () => viewport,
    getActiveTab: () => tab,
    getTab: (tabId) => tabId === tab.id ? tab : undefined,
    isVisible: () => true,
    isDisposed: () => false,
    getOverrideState: () => overrides,
    getCursorScreenPoint: () => ({ x: 140, y: 180 }),
    hudOwnsPoint: ({ x, y }) => hudBounds !== null
      && x >= hudBounds.x && x < hudBounds.x + hudBounds.width
      && y >= hudBounds.y && y < hudBounds.y + hudBounds.height,
    requestSurfaceSync: () => trace.push("surface:sync"),
    canRelayNativeWheel: () => nativeRelay,
    beforeSequenceEnd: () => trace.push("pointer:cancel"),
    shouldDeferIdleEnd: () => false,
    sendWheel: (payload) => trace.push(["wheel", payload]),
    sendFreezeFrame: (payload) => trace.push(["freeze", payload])
  }, { captureMode, now: () => now });

  return {
    controller,
    contents,
    trace,
    tab,
    setNow(value) { now = value; },
    setHudBounds(value) {
      hudBounds = value;
      controller.hudLayoutChanged();
    },
    setFocused(value) {
      focused = value;
      controller.setInputFocused(focused);
    },
    setCaptureMode(value) {
      captureMode = value;
      controller.setCaptureMode(captureMode);
    },
    setOverrides(value) { overrides = value; },
    setViewport(value) {
      const previous = viewport;
      viewport = { ...viewport, ...value };
      controller.viewportChanged(previous, viewport);
    }
  };
}

test("renderer wheel origins use native coordinates when the app is zoomed", () => {
  const harness = gestureHarness();
  // CSS (88, 88) is outside the native slot; at 125% it is DIP (110, 110), inside it.
  harness.controller.beginRendererSequence({ clientX: 88, clientY: 88 }, 1.25);
  assert.equal(harness.controller.surfaceDecision("tab-1", {
    x: 100, y: 100, width: 800, height: 600
  }, { width: 1200, height: 900 }).kind, "frozen");
  assert.equal(harness.controller.isFreezeActive, true);
  harness.controller.endSequence(false);
});

test("BrowserCanvasGestureController latches focus-aware page ownership until reset", () => {
  const harness = gestureHarness();
  harness.setFocused(true);
  harness.setCaptureMode("off");

  const first = harness.controller.decidePageWheel(harness.contents, wheelInput());
  assert.deepEqual(first, { generation: 1, owner: "page" });

  harness.setFocused(false);
  harness.setCaptureMode("always");
  harness.setNow(1_100);
  assert.deepEqual(
    harness.controller.decidePageWheel(harness.contents, wheelInput({ metaKey: true })),
    { generation: 1, owner: "page" }
  );

  harness.controller.endSequence(false);
  harness.setNow(1_400);
  const next = harness.controller.decidePageWheel(harness.contents, wheelInput({ metaKey: true }));
  assert.deepEqual(next, { generation: 2, owner: "canvas" });
  harness.controller.endSequence(false);
});

test("native continuation keeps the page source, relays momentum once and releases on a new gesture", async () => {
  const h = gestureHarness(true);
  const c = h.controller;
  const event = { x: 140, y: 160, deltaX: 3, deltaY: -6, ctrlKey: false, metaKey: true, phase: 0, momentumPhase: 4 };
  h.setViewport({ canvasScale: 0.75 });
  h.setFocused(true);
  assert.equal(c.decidePageWheel(h.contents, wheelInput()).owner, "page");
  assert.equal(c.relayNativeWheel(event), false);
  c.endSequence(false);
  h.setFocused(false);
  assert.equal(c.decidePageWheel(h.contents, wheelInput()).owner, "canvas");
  const decision = () => c.surfaceDecision("tab-1", { x: 100, y: 100, width: 800, height: 600 }, { width: 1200, height: 900 });
  assert.equal(decision().kind, "normal");
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(decision().kind, "frozen");
  assert.equal(c.activeNativeSink, null);
  assert.equal(c.pinnedSource.width, 800);
  h.setViewport({ canvasScale: 1.25, width: 1000 });
  assert.equal(c.relayNativeWheel(event), true);
  assert.deepEqual(h.trace.filter(entry => entry[0] === "wheel"), [["wheel", {
    tabId: "tab-1", clientX: 140, clientY: 160, deltaX: 4, deltaY: -8, ctrlKey: false, metaKey: true
  }]]);
  assert.equal(c.relayNativeWheel({ ...event, magnify: true, ctrlKey: true }), true);
  assert.equal(h.trace.at(-1)[1].deltaY, -6);
  assert.equal(c.relayNativeWheel({ ...event, phase: 1, momentumPhase: 0 }), false);
  assert.equal(c.pinnedSource, undefined);
  assert.equal(c.relayNativeWheel(event), false);
  c.endSequence(false);
});

test("BrowserCanvasGestureController owns freeze, sink, relay, and restoration order", () => {
  const harness = gestureHarness();
  harness.setFocused(false);

  const decision = harness.controller.decidePageWheel(harness.contents, wheelInput());
  assert.equal(decision.owner, "canvas");
  assert.equal(harness.controller.activeNativeSink?.tabId, "tab-1");
  assert.equal(
    harness.controller.surfaceDecision("tab-1", { x: 100, y: 100, width: 800, height: 600 }, { width: 1_200, height: 900 }).kind,
    "sink"
  );
  harness.setHudBounds({ x: 120, y: 140, width: 80, height: 70 });
  assert.equal(
    harness.controller.surfaceDecision("tab-1", { x: 100, y: 100, width: 800, height: 600 }, { width: 1_200, height: 900 }).kind,
    "sink",
    "later HUD overlap keeps the native page wheel sequence's sink"
  );

  harness.controller.handlePageWheel(harness.contents, { ...wheelInput(), generation: decision.generation });
  const relay = harness.trace.find((entry) => Array.isArray(entry) && entry[0] === "wheel");
  assert.deepEqual(relay?.[1], {
    tabId: "tab-1",
    clientX: 140,
    clientY: 160,
    deltaX: 2,
    deltaY: 8,
    ctrlKey: false,
    metaKey: false
  });

  harness.trace.length = 0;
  harness.controller.endSequence();
  assert.deepEqual(harness.trace.slice(0, 4).map((entry) => Array.isArray(entry) ? entry[0] : entry), [
    "pointer:cancel",
    "surface:sync",
    "sink:restore",
    "freeze"
  ]);
  assert.equal(harness.controller.activeNativeSink, null);
  assert.equal(harness.controller.isFreezeActive, false);
});

test("wheel over the native HUD refreshes the frozen page only when its anchor is exposed", async (t) => {
  const harness = gestureHarness();
  const { controller, trace } = harness;
  let captures = 0;
  t.after(() => controller.endSequence(false));
  let page = "cached";
  const frameUrl = (value) => `data:image/jpeg;base64,${Buffer.from(value).toString("base64")}`;
  harness.contents.capturePage = async () => {
    captures++;
    const bytes = Buffer.from(page);
    return { isEmpty: () => false, getSize: () => ({ width: 800, height: 600 }), toJPEG: () => bytes };
  };
  controller.refreshFrame();
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(trace.at(-1)[1].dataUrl, frameUrl("cached"));
  trace.length = 0;
  const hud = { x: 130, y: 160, width: 70, height: 60 };
  const browser = { x: 100, y: 100, width: 800, height: 600 };
  const owner = { width: 1_200, height: 900 };
  const anchor = { x: 150, y: 180 };

  harness.setHudBounds(hud);
  const decision = controller.decidePageWheel(harness.contents, wheelInput({
    screenX: 250, screenY: 300, clientX: 50, clientY: 80, ctrlKey: true
  }));
  assert.equal(decision.generation, 0, "a page wheel cannot acquire the HUD anchor");
  assert.equal(controller.activeNativeSink, null);
  controller.beginOwnerSequence(anchor);
  assert.equal(controller.surfaceDecision("tab-1", browser, owner).kind, "normal");
  assert.equal(captures, 1, "the covered anchor needs no new frame");
  assert.equal(trace.some((entry) => Array.isArray(entry) && entry[0] === "freeze"), false);
  trace.length = 0;

  page = "updated";
  harness.setHudBounds({ ...hud, x: 140 });
  assert.deepEqual(trace, [], "moving the panel without exposing the anchor keeps the page live");
  assert.equal(captures, 1);
  harness.setHudBounds(null);
  assert.deepEqual(trace, ["surface:sync"], "panel removal rechecks the anchor before another wheel event");
  assert.equal(controller.surfaceDecision("tab-1", browser, owner).kind, "frozen");
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(trace.at(-1)[1].dataUrl, frameUrl("updated"), "replace the cached frame during the gesture");
  assert.equal(trace.at(-1)[1].active, true);

  trace.length = 0;
  harness.setHudBounds(hud);
  assert.deepEqual(trace, []);
  assert.equal(controller.surfaceDecision("tab-1", browser, owner).kind, "frozen");
  assert.equal(captures, 2, "a latched freeze needs only one refresh");
  controller.endSequence(false);
  assert.equal(controller.surfaceDecision("tab-1", browser, owner).kind, "normal");
});

test("stationary wheel events extend the sequence without reapplying native layout", () => {
  const harness = gestureHarness();
  harness.controller.beginOwnerSequence({ x: 150, y: 200 });
  harness.setNow(1_100);
  harness.controller.beginOwnerSequence({ x: 150, y: 200 });
  assert.equal(harness.trace.filter((entry) => entry === "surface:sync").length, 1);

  harness.controller.beginOwnerSequence({ x: 151, y: 200 });
  assert.equal(harness.trace.filter((entry) => entry === "surface:sync").length, 2);
  harness.controller.endSequence(false);
});

test("BrowserCanvasGestureController preserves a canvas sequence across placeholder viewport state", () => {
  const harness = gestureHarness();
  const decision = harness.controller.decidePageWheel(harness.contents, wheelInput());
  assert.equal(decision.owner, "canvas");
  harness.setViewport({ surface: "placeholder" });
  harness.controller.handlePageWheel(harness.contents, { ...wheelInput(), generation: decision.generation });
  assert.ok(harness.trace.some((entry) => Array.isArray(entry) && entry[0] === "wheel"));
  harness.controller.endSequence(false);
});

function pointerHarness(pinnedSource) {
  const cursors = [];
  const ownerEvents = [];
  const browserEvents = [];
  const navigationEvents = [];
  let navigationOverrideActive = false;
  let nativeSink = null;
  let freezeActive = false;
  let frozenTabId = null;
  let viewport = { x: 200, y: 150, width: 600, height: 400, surface: "native", showAgentPresence: false };
  const contents = {
    isDestroyed: () => false,
    focus: () => undefined,
    sendInputEvent: (event) => browserEvents.push(event)
  };
  const tab = {
    id: "tab-1",
    view: { webContents: contents },
    canvasCursor: { set: (cursor) => cursors.push(cursor) }
  };
  const owner = {
    isDestroyed: () => false,
    getContentBounds: () => ({ x: 100, y: 100, width: 1_000, height: 800 }),
    webContents: { sendInputEvent: (event) => ownerEvents.push(event) }
  };
  const router = new BrowserCanvasPointerRouter({
    getOwner: () => owner,
    getViewport: () => viewport,
    getTab: (tabId) => tabId === tab.id ? tab : undefined,
    getTabs: () => [tab],
    getNativeWheelSink: () => nativeSink,
    getPinnedSource: () => pinnedSource,
    getFrozenTabId: () => frozenTabId,
    isFreezeActive: () => freezeActive,
    isNavigationOverrideActive: () => navigationOverrideActive,
    getCursorScreenPoint: () => ({ x: 340, y: 300 }),
    endWheelSequence: () => navigationEvents.push({ sequenceEnded: true }),
    sendNavigationPointer: (payload) => navigationEvents.push(payload)
  });
  return {
    router,
    tab,
    owner,
    cursors,
    ownerEvents,
    browserEvents,
    navigationEvents,
    setViewport(value) { viewport = { ...viewport, ...value }; },
    setNavigationOverrideActive(value) { navigationOverrideActive = value; },
    setNativeSink(value) { nativeSink = value; },
    setFreeze(value, tabId = "tab-1") {
      freezeActive = value;
      frozenTabId = value ? tabId : null;
    }
  };
}

function nativeEvent() {
  let prevented = false;
  return {
    event: { preventDefault: () => { prevented = true; } },
    prevented: () => prevented
  };
}

test("BrowserCanvasPointerRouter latches full-override drag and cursor across surfaces", () => {
  const harness = pointerHarness();
  harness.setNavigationOverrideActive(true);
  harness.router.setNavigationActive(true);
  assert.equal(harness.cursors.at(-1), "grab");

  const down = nativeEvent();
  assert.equal(harness.router.handleBrowserMouse(harness.tab, harness.owner, down.event, {
    type: "mouseDown",
    button: "left",
    x: 20,
    y: 30,
    modifiers: []
  }), true);
  assert.equal(down.prevented(), true);
  assert.equal(harness.cursors.at(-1), "grabbing");
  assert.equal(harness.navigationEvents.at(-1).type, "down");

  harness.setNavigationOverrideActive(false);
  harness.router.setNavigationActive(false);
  const move = nativeEvent();
  assert.equal(harness.router.handleOwnerMouse(move.event, {
    type: "mouseMove",
    x: 310,
    y: 260,
    modifiers: []
  }, harness.owner), true);
  assert.equal(move.prevented(), true);
  assert.equal(harness.navigationEvents.at(-1).type, "move");

  const up = nativeEvent();
  assert.equal(harness.router.handleOwnerMouse(up.event, {
    type: "mouseUp",
    button: "left",
    x: 315,
    y: 265,
    modifiers: []
  }, harness.owner), true);
  assert.equal(harness.navigationEvents.at(-1).type, "up");
  assert.equal(harness.cursors.at(-1), null);
});

test("clicks on a zoomed gesture preview use the original page coordinates", () => {
  const h = pointerHarness({ width: 300, height: 200 });
  h.setFreeze(true);
  for (const type of ["mouseDown", "mouseUp"]) {
    h.router.handleOwnerMouse(nativeEvent().event, {
      type, button: "left", x: 440, y: 310, clickCount: 1, modifiers: []
    }, h.owner);
  }
  assert.deepEqual(h.browserEvents.map(({ x, y }) => [x, y]), [[120, 80], [120, 80]]);
});

test("BrowserCanvasPointerRouter forwards ordinary frozen clicks without stealing full override", () => {
  const harness = pointerHarness();
  harness.setFreeze(true);
  const down = nativeEvent();
  assert.equal(harness.router.handleOwnerMouse(down.event, {
    type: "mouseDown",
    button: "left",
    x: 240,
    y: 200,
    clickCount: 1,
    modifiers: ["shift"]
  }, harness.owner), true);
  assert.equal(down.prevented(), true);
  assert.equal(harness.browserEvents.at(-1).type, "mouseDown");

  const up = nativeEvent();
  assert.equal(harness.router.handleOwnerMouse(up.event, {
    type: "mouseUp",
    button: "left",
    x: 245,
    y: 205,
    modifiers: ["shift"]
  }, harness.owner), true);
  assert.equal(harness.browserEvents.at(-1).type, "mouseUp");

  harness.setNavigationOverrideActive(true);
  harness.router.setNavigationActive(true);
  const overrideDown = nativeEvent();
  assert.equal(harness.router.handleOwnerMouse(overrideDown.event, {
    type: "mouseDown",
    button: "left",
    x: 250,
    y: 210,
    modifiers: []
  }, harness.owner), false);
  assert.equal(overrideDown.prevented(), false);
});

function snapshotHarness(t, nativeRelay = false) {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  let time = 0;
  t.mock.method(performance, "now", () => time);
  const { controller, contents, trace, setViewport } = gestureHarness(nativeRelay);
  t.after(() => controller.clear());
  const viewport = { x: 0, y: 0, width: 800, height: 600, canvasScale: 0.5, cardOcclusion: "partial" };
  setViewport(viewport);
  const region = { viewport, visible: viewport, covered: [], displayScale: 2 };
  const calls = { captures: 0, subscriptions: [], stops: 0, sizes: [], value: 1 };
  const image = (width, height) => ({
    isEmpty: () => false,
    getSize: () => ({ width, height }),
    resize: size => image(size.width, size.height),
    toBitmap: () => Buffer.alloc(width * height * 4, calls.value),
    toJPEG: () => {
      calls.sizes.push([width, height]);
      return Buffer.of(calls.value);
    }
  });
  contents.capturePage = async () => {
    calls.captures++;
    return image(2400, 1800);
  };
  contents.beginFrameSubscription = (dirty, callback) => {
    assert.equal(dirty, false);
    calls.subscriptions.push(callback);
  };
  contents.endFrameSubscription = () => calls.stops++;
  controller.setSnapshotRegion(region);
  async function advance(ms) {
    time += ms;
    t.mock.timers.tick(ms);
    await new Promise(resolve => setImmediate(resolve));
  }
  return { controller, contents, trace, region, calls, advance, setViewport };
}

test("an overlay without card overlap refreshes until overview or hide releases the paint subscription", async t => {
  const { controller, calls, advance, region, setViewport } = snapshotHarness(t);
  for (const surface of ["placeholder", "hidden"]) {
    setViewport({ surface: "snapshot", cardOcclusion: undefined });
    controller.setSnapshotRegion(region);
    await advance(1);
    await advance(400);
    const paint = calls.subscriptions.at(-1);
    const before = calls.captures;
    calls.value++;
    paint();
    await advance(1000);
    assert.ok(calls.captures > before);
    setViewport({ surface });
    const stopped = calls.captures;
    paint();
    controller.refreshFrame();
    await advance(2000);
    assert.equal(calls.captures, stopped);
    assert.equal(calls.stops, calls.subscriptions.length);
  }
});

test("idle snapshots wake on paint, respect the physical card size and return to polling during motion", async t => {
  const { controller, trace, region, calls, advance } = snapshotHarness(t);
  await advance(1);
  await advance(400);
  assert.deepEqual(calls.sizes[0], [1600, 1200], "canvas zoom is already included in the viewport");
  const paint = calls.subscriptions[0];
  calls.value++;
  paint();
  await advance(40);
  assert.equal(trace.at(-1)[1].dataUrl, "data:image/jpeg;base64,Ag==", "handoff includes the initial paint");
  const idleCount = calls.captures;
  await advance(2000);
  assert.equal(calls.captures, idleCount);
  paint();
  paint();
  await advance(40);
  assert.equal(calls.stops, 1);
  await advance(400);
  assert.ok(calls.captures > idleCount);
  controller.setSnapshotRegion({ ...region, displayScale: 1 });
  await advance(1);
  assert.deepEqual(calls.sizes.at(-1), [800, 600]);
});

test("static mode and full cover release subscriptions and ignore late paints", async t => {
  const { controller, calls, advance } = snapshotHarness(t);
  await advance(1);
  await advance(400);
  const stale = calls.subscriptions[0];
  stale();
  controller.setSnapshotFps(0);
  stale();
  await advance(2000);
  assert.equal(calls.captures, 2);
  assert.equal(calls.stops, 1);
  controller.setSnapshotFps(30);
  await advance(1);
  controller.setSnapshotRegion(null);
  await advance(2000);
  assert.equal(calls.stops, 2);
  assert.equal(calls.captures, 3);
});

test("a silent compositor falls back to periodic capture without repeatedly subscribing", async t => {
  const { calls, advance } = snapshotHarness(t);
  await advance(1);
  await advance(400);
  await advance(1300);
  calls.value++;
  await advance(1200);
  await advance(1200);
  assert.equal(calls.stops, 1);
  assert.equal(calls.subscriptions.length, 1);
  assert.ok(calls.captures >= 4);
});

test("slow recurring paints share the idle budget but the first change after silence wakes promptly", async t => {
  const { calls, advance } = snapshotHarness(t);
  await advance(1);
  await advance(400);
  const paint = calls.subscriptions[0];
  paint();
  await advance(40);
  const before = calls.captures;
  for (let i = 0; i < 12; i++) {
    await advance(350);
    paint();
  }
  assert.ok(calls.captures > before && calls.captures - before <= 5);
  await advance(2000);
  await advance(1100);
  const idle = calls.captures;
  paint();
  await advance(40);
  assert.equal(calls.captures, idle + 1);
});

test("identical compositor bursts back off until a changed snapshot restores the short idle delay", async t => {
  const { calls, advance } = snapshotHarness(t);
  await advance(1);
  await advance(400);
  const paint = calls.subscriptions[0];
  paint();
  paint();
  paint();
  await advance(1);
  await advance(400);
  assert.equal(calls.subscriptions.length, 1);
  calls.value++;
  await advance(1200);
  await advance(1200);
  assert.equal(calls.subscriptions.length, 2);
});

test("a native resize during capture queues the latest viewport exactly once", async t => {
  const { controller, contents, calls, trace, setViewport, advance } = snapshotHarness(t);
  controller.setSnapshotRegion(null);
  setViewport({ cardOcclusion: undefined });
  const capture = contents.capturePage;
  let release;
  contents.capturePage = () => new Promise(resolve => {
    release = () => resolve(capture());
    contents.capturePage = capture;
  });
  controller.ensureFrame();
  for (const width of [700, 600]) {
    setViewport({ width });
    controller.ensureFrame();
  }
  release();
  await advance(1);
  assert.equal(calls.captures, 2);
  assert.equal(trace.at(-1)[1].width, 600);
  assert.ok(trace.at(-1)[1].dataUrl);
});

test("fallback zoom keeps the original document frame until the native sink is released", async t => {
  const { controller, contents, trace, setViewport } = gestureHarness();
  t.after(() => controller.endSequence(false));
  let captures = 0;
  contents.capturePage = async () => {
    captures++;
    return { isEmpty: () => false, getSize: () => ({ width: 800, height: 600 }), toJPEG: () => Buffer.of(1) };
  };
  setViewport({ canvasScale: 1.25, frameViewportGeneration: 4 });
  controller.ensureFrame();
  await new Promise(resolve => setImmediate(resolve));
  const original = trace.at(-1)[1].dataUrl;
  assert.ok(original);
  controller.decidePageWheel(contents, wheelInput({ ctrlKey: true }));
  assert.equal(controller.surfaceDecision("tab-1", { x: 100, y: 100, width: 800, height: 600 },
    { width: 1200, height: 900 }).kind, "sink");
  for (const width of [600, 500]) {
    setViewport({ width, canvasScale: width / 640, frameViewportGeneration: width });
    const frame = trace.filter(entry => entry[0] === "freeze").at(-1)[1];
    assert.equal(frame.dataUrl, original);
    assert.equal(frame.pinnedSource, true);
    assert.equal(frame.frameViewportGeneration, 4);
  }
  assert.equal(captures, 1);
  controller.endSequence(false);
  assert.equal(trace.at(-1)[1].active, false);
  assert.equal(trace.at(-1)[1].pinnedSource, undefined);
});

test("pan, pinch and momentum stay on the canvas until a fresh scroll or idle expiry", () => {
  for (const end of ["scroll", "idle"]) {
    const h = gestureHarness(true);
    const c = h.controller;
    assert.equal(c.decidePageWheel(h.contents, wheelInput()).owner, "canvas");
    const pan = { x: 140, y: 160, deltaX: 4, deltaY: 0, ctrlKey: false, metaKey: false, phase: 4, momentumPhase: 0 };
    const pinch = { ...pan, magnify: true, ctrlKey: true, deltaX: 0, deltaY: -3 };
    assert.equal(c.relayNativeWheel(pan), true);
    h.setNow(1200);
    assert.equal(c.relayNativeWheel({ ...pinch, phase: 1, deltaY: 0 }), false);
    assert.equal(c.relayNativeWheel(pinch), true);
    h.setNow(1400);
    const momentum = { ...pan, phase: 0, momentumPhase: 1 };
    assert.equal(c.relayNativeWheel(momentum), true);
    if (end === "scroll") {
      assert.equal(c.relayNativeWheel({ ...pan, phase: 1 }), false);
      h.setFocused(true);
      assert.equal(c.decidePageWheel(h.contents, wheelInput()).owner, "page");
    } else {
      h.setNow(1700);
    }
    assert.equal(c.relayNativeWheel(momentum), false);
    assert.deepEqual(h.trace.filter(entry => entry[0] === "wheel").map(([, e]) => [e.deltaX, e.deltaY, e.ctrlKey]),
      [[4, 0, false], [0, -3, true], [4, 0, false]]);
    c.endSequence(false);
  }
});

test("continuous preview resize retains the image and spends one capture budget on the latest size", async t => {
  const { controller, trace, calls, region, advance, setViewport } = snapshotHarness(t);
  controller.setSnapshotFps(1);
  await advance(1);
  const original = trace.at(-1)[1].dataUrl;
  assert.ok(original);
  for (let i = 1; i <= 60; i++) {
    const viewport = { ...region.viewport, width: 800 + i, frameViewportGeneration: i };
    setViewport(viewport);
    controller.setSnapshotRegion({ ...region, viewport, visible: viewport });
    controller.refreshFrame();
    await advance(16);
  }
  assert.equal(calls.captures, 1);
  assert.equal(trace.at(-1)[1].dataUrl, original);
  assert.equal(trace.at(-1)[1].pinnedSource, true);
  await advance(40);
  assert.equal(calls.captures, 2);
  assert.equal(trace.at(-1)[1].width, 860);
  assert.equal(trace.at(-1)[1].frameViewportGeneration, 60);
  assert.equal(trace.at(-1)[1].pinnedSource, undefined);
});

test("leaving preview during a throttled resize releases the retained frame and timer", async t => {
  const { controller, trace, calls, advance, setViewport } = snapshotHarness(t);
  controller.setSnapshotFps(1);
  await advance(1);
  setViewport({ width: 640 });
  assert.equal(trace.at(-1)[1].pinnedSource, true);
  setViewport({ cardOcclusion: undefined });
  controller.setSnapshotRegion(null);
  assert.equal(trace.at(-1)[1].pinnedSource, undefined);
  assert.equal(trace.at(-1)[1].active, false);
  await advance(1500);
  assert.equal(calls.captures, 1);
});

test("a covered resize immediately after zoom keeps the gesture frame until replacement", async t => {
  const { controller, contents, trace, region, advance, setViewport } = snapshotHarness(t, true);
  controller.setSnapshotRegion(null);
  setViewport({ cardOcclusion: undefined });
  controller.ensureFrame();
  await advance(1);
  const original = trace.at(-1)[1].dataUrl;
  assert.ok(original);
  controller.decidePageWheel(contents, wheelInput({ ctrlKey: true }));
  await advance(1);
  assert.equal(controller.surfaceDecision("tab-1", region.visible, { width: 1200, height: 900 }).kind, "frozen");
  const resize = width => {
    const viewport = { ...region.viewport, width, frameViewportGeneration: width };
    setViewport(viewport);
    controller.setSnapshotRegion({ ...region, viewport, visible: viewport });
  };
  resize(700);
  controller.endSequence();
  resize(600);
  const retained = trace.at(-1)[1];
  assert.equal(retained.dataUrl, original);
  assert.equal(retained.width, 800);
  assert.equal(retained.pinnedSource, true);
  await advance(1000);
  assert.ok(trace.at(-1)[1].dataUrl);
  assert.equal(trace.at(-1)[1].width, 600);
  assert.equal(trace.at(-1)[1].pinnedSource, undefined);
});

for (const [state, viewport] of [
  ["the page is hidden", { surface: "hidden" }],
  ["the point is above the workspace", { clipBounds: { x: 0, y: 225, width: 1000, height: 575 } }]
]) {
  test(`frozen browser pointer relay leaves input with the canvas when ${state}`, () => {
    const harness = pointerHarness();
    harness.setFreeze(true);
    harness.setViewport(viewport);
    const down = nativeEvent();
    assert.equal(harness.router.handleOwnerMouse(down.event, {
      type: "mouseDown",
      button: "left",
      x: 240,
      y: 200,
      modifiers: []
    }, harness.owner), false);
    assert.equal(down.prevented(), false);
    assert.deepEqual(harness.browserEvents, []);
  });
}

test("a wheel sink forwards unrelated clicks to the canvas when the page is not live", () => {
  const harness = pointerHarness();
  harness.setFreeze(true);
  harness.setViewport({ surface: "placeholder" });
  harness.setNativeSink({ tabId: harness.tab.id, pointer: { x: 240, y: 200 } });
  const down = nativeEvent();
  assert.equal(harness.router.handleBrowserMouse(harness.tab, harness.owner, down.event, {
    type: "mouseDown",
    button: "left",
    x: 2,
    y: 2,
    modifiers: []
  }), true);
  assert.equal(down.prevented(), true);
  assert.deepEqual(harness.browserEvents, []);
  assert.deepEqual(harness.ownerEvents.map((event) => ({ type: event.type, x: event.x, y: event.y })), [
    { type: "mouseDown", x: 240, y: 200 }
  ]);
});

test("continuous zoom publishes successive completed source frames without exceeding the FPS cap", async t => {
  const { controller, contents, trace, region, advance, setViewport } = snapshotHarness(t);
  controller.setSnapshotFps(30);
  await advance(1);
  const original = trace.at(-1)[1].dataUrl;
  const capture = contents.capturePage;
  const requests = [];
  contents.capturePage = () => new Promise(resolve => requests.push(() => resolve(capture())));
  const zoom = (width, generation) => {
    const viewport = { ...region.viewport, width, canvasScale: width / 1600, frameViewportGeneration: generation };
    setViewport(viewport);
    controller.setSnapshotRegion({ ...region, viewport, visible: viewport });
  };
  const payload = () => trace.filter(entry => entry[0] === "freeze").at(-1)[1];
  zoom(820, 1);
  await advance(34);
  assert.equal(requests.length, 1);
  zoom(840, 2);
  await advance(16);
  assert.equal(requests.length, 1, "no concurrent captures");
  requests.shift()();
  await advance(1);
  assert.ok(payload().dataUrl);
  assert.equal(payload().width, 820);
  assert.equal(payload().frameViewportGeneration, 1);
  assert.equal(payload().pinnedSource, true);
  zoom(860, 3);
  await advance(16);
  assert.equal(requests.length, 0, "still inside the 30 FPS budget");
  await advance(2);
  assert.equal(requests.length, 1);
  zoom(880, 4);
  requests.shift()();
  await advance(1);
  assert.equal(payload().dataUrl, original);
  assert.equal(payload().width, 860);
  assert.equal(payload().frameViewportGeneration, 3);
  assert.equal(payload().pinnedSource, true);
  await advance(34);
  requests.shift()();
  await advance(1);
  assert.equal(payload().width, 880);
  assert.equal(payload().frameViewportGeneration, 4);
  assert.equal(payload().pinnedSource, undefined);
});

for (const sameDocument of [true, false]) {
  test(`the fallback sink ${sameDocument ? "finishes the in-flight source frame" : "rejects an in-flight frame from another document"}`, async t => {
    const { controller, contents, tab, trace, setViewport } = gestureHarness();
    t.after(() => controller.endSequence(false));
    let finish;
    let captures = 0;
    contents.capturePage = () => {
      captures++;
      return new Promise(resolve => { finish = resolve; });
    };
    setViewport({ frameViewportGeneration: 1 });
    controller.ensureFrame();
    controller.decidePageWheel(contents, wheelInput({ ctrlKey: true }));
    assert.equal(controller.surfaceDecision("tab-1", { x: 100, y: 100, width: 800, height: 600 },
      { width: 1200, height: 900 }).kind, "sink");
    setViewport({ width: 600, canvasScale: .75, frameViewportGeneration: 2 });
    controller.ensureFrame();
    if (!sameDocument) tab.documentRevision++;
    finish({ isEmpty: () => false, getSize: () => ({ width: 800, height: 600 }), toJPEG: () => Buffer.of(1) });
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(captures, 1, "the wheel receiver must never start another capture");
    const frame = trace.filter(entry => entry[0] === "freeze").at(-1)[1];
    assert.equal(frame.dataUrl, sameDocument ? "data:image/jpeg;base64,AQ==" : null);
    if (sameDocument) {
      assert.equal(frame.width, 800);
      assert.equal(frame.frameViewportGeneration, 1);
      assert.equal(frame.pinnedSource, true);
    }
  });
}

test("a discrete wheel tick follows normal dispatch without stealing trackpad momentum", t => {
  const h = gestureHarness(true);
  const c = h.controller;
  t.after(() => c.endSequence(false));
  c.decidePageWheel(h.contents, wheelInput());
  const wheel = { x: 140, y: 160, deltaX: 0, deltaY: 12, ctrlKey: false, metaKey: false, phase: 0, momentumPhase: 0 };
  assert.equal(c.relayNativeWheel(wheel), false);
  assert.equal(c.relayNativeWheel({ ...wheel, momentumPhase: 4 }), true);
  assert.equal(c.relayNativeWheel({ ...wheel, phase: 4 }), true);
  assert.equal(h.trace.filter(entry => entry[0] === "wheel").length, 2);
});
