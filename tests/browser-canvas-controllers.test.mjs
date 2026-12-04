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

function gestureHarness() {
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
  const tab = { id: "tab-1", view: { webContents: contents }, canvasSinkViewport: sink };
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
    return { toJPEG: () => bytes };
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

function pointerHarness() {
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
