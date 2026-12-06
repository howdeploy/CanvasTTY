import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import test from "node:test";
import {
  browserCanvasDuoHudHasFocus,
  browserCanvasDuoHudOwnsInput,
  browserCanvasHudOverlaps,
  browserCanvasHudOwnsInput,
  focusBrowserCanvasHudPanel,
  getBrowserCanvasDuoFooterBounds,
  getBrowserCanvasHudPanels,
  getBrowserCanvasTitlebarState,
  installBrowserCanvasHud,
  observeBrowserCanvasHudBounds,
  requestBrowserCanvasHudWindow,
  setBrowserCanvasHudLayout,
  syncBrowserCanvasHud
} from "../src/main/services/browser/BrowserCanvasHud.ts";
import { restoreHudControlFocus } from "../src/renderer/src/features/workspace/browserHudInputWindows.ts";
import { IPC } from "../src/shared/contracts.ts";
import { BROWSER_CANVAS_HUD_PANEL_IDS } from "../src/shared/browserCanvasHud.ts";

class TestContents extends EventEmitter {
  destroyed = false;
  focused = false;
  zoom = 1;
  mainFrame = { isDestroyed: () => this.destroyed };
  events = [];

  setWindowOpenHandler(callback) { this.open = callback; }
  send(...args) { this.events.push(args); }
  getZoomFactor() { return this.zoom; }
  setZoomFactor(zoom) { this.zoom = zoom; }
  isDestroyed() { return this.destroyed; }
  isFocused() { return this.focused; }
  focus() { this.focused = true; }
  close() {
    this.destroyed = true;
    this.emit("destroyed");
  }
}

class TestView {
  visible = true;
  bounds = { x: 0, y: 0, width: 0, height: 0 };

  constructor(webContents) { this.webContents = webContents; }
  setBackgroundColor(color) { this.background = color; }
  setVisible(visible) { this.visible = visible; }
  getVisible() { return this.visible; }
  setBounds(bounds) { this.bounds = bounds; }
  getBounds() { return this.bounds; }
}

class TestWindow extends EventEmitter {
  size = { x: 120, y: 200, width: 900, height: 640 };
  fullscreen = false;
  visible = true;
  focused = true;
  webContents = new TestContents();
  contentView = {
    children: [],
    addChildView(view) {
      this.removeChildView(view);
      this.children.push(view);
    },
    removeChildView(view) {
      this.children = this.children.filter((child) => child !== view);
    }
  };

  getContentBounds() { return this.size; }
  isDestroyed() { return false; }
  isVisible() { return this.visible; }
  isFocused() { return this.focused; }
  isMinimized() { return false; }
  isFullScreen() { return this.fullscreen; }
}

function hudHarness() {
  const owner = new TestWindow();
  const attached = [];
  installBrowserCanvasHud(owner, {
    createView: (contents) => new TestView(contents),
    attachInput: (contents) => attached.push(contents)
  });
  const createPanel = (id) => {
    const frameName = requestBrowserCanvasHudWindow(owner, id);
    assert.ok(frameName);
    const open = owner.webContents.open({ url: "about:blank", frameName });
    const guest = new TestContents();
    assert.equal(open.createWindow({ webContents: guest }), guest);
    return owner.contentView.children.find((view) => view.webContents === guest);
  };
  return { owner, attached, createPanel };
}

test("trusted HUD adopts one about:blank guest per one-use owner capability", () => {
  const { owner, attached, createPanel } = hudHarness();
  const id = "shortcut-hints";
  const frameName = requestBrowserCanvasHudWindow(owner, id);
  assert.equal(owner.webContents.open({ url: "https://example.test/", frameName }).action, "deny");
  assert.equal(owner.webContents.open({ url: "about:blank", frameName: id }).action, "deny");
  assert.equal(requestBrowserCanvasHudWindow(owner, "remote-tab"), null);
  assert.equal(requestBrowserCanvasHudWindow(owner, {}), null);

  const panel = createPanel(id);
  assert.equal(panel.getVisible(), false, "unmeasured panels occupy no input area");
  assert.deepEqual(attached, [panel.webContents]);
  assert.equal(owner.webContents.open({ url: "about:blank", frameName }).action, "deny");
  assert.equal(panel.webContents.open({ url: "about:blank", frameName }).action, "deny");
  let blocked = 0;
  for (const event of ["will-frame-navigate", "will-redirect", "will-attach-webview"]) {
    panel.webContents.emit(event, { preventDefault: () => { blocked++; } });
  }
  assert.equal(blocked, 3);
});

test("visible HUD panel bounds and z-order change together over a live page", () => {
  const { owner, createPanel } = hudHarness();
  const hints = createPanel("shortcut-hints");
  const minimap = createPanel("minimap");
  const browser = new TestView(new TestContents());
  owner.contentView.addChildView(browser);
  const clip = { x: 125, y: 120, width: 280, height: 145 };
  syncBrowserCanvasHud(owner, clip);
  const hintBounds = { id: "shortcut-hints", x: 160, y: 80, width: 130, height: 20 };
  const mapBounds = { id: "minimap", x: 160, y: 111, width: 160, height: 100 };
  setBrowserCanvasHudLayout(owner, [hintBounds, mapBounds], 1.25);
  assert.deepEqual(hints.bounds, { x: 200, y: 100, width: 163, height: 25 });
  assert.deepEqual(minimap.bounds, { x: 200, y: 139, width: 200, height: 125 });
  assert.equal(hints.webContents.zoom, 1.25);
  assert.deepEqual(owner.contentView.children, [browser, hints, minimap]);
  assert.equal(browserCanvasHudOverlaps(owner), true);
  assert.equal(browserCanvasHudOwnsInput(owner, { x: 250, y: 130 }), false, "slot gap keeps its original native hit target");
  assert.equal(browserCanvasHudOwnsInput(owner, { x: 200, y: 124 }), true);
  assert.equal(browserCanvasHudOwnsInput(owner, { x: 363, y: 124 }), false);
  assert.equal(focusBrowserCanvasHudPanel(owner, "shortcut-hints"), true);
  assert.equal(hints.webContents.isFocused(), true);
  owner.focused = false;
  assert.equal(focusBrowserCanvasHudPanel(owner, null), false);
  owner.focused = true;

  setBrowserCanvasHudLayout(owner, [mapBounds, mapBounds], 1.25);
  assert.equal(hints.getVisible(), true, "an invalid layout leaves the last valid placement intact");
  setBrowserCanvasHudLayout(owner, [{ ...mapBounds, x: 700 }], 1.25);
  assert.equal(hints.getVisible(), false);
  assert.equal(owner.webContents.isFocused(), true);
  assert.deepEqual(minimap.bounds, { x: 875, y: 139, width: 200, height: 125 });
  assert.deepEqual(getBrowserCanvasHudPanels(owner), [{
    view: minimap, bounds: { x: 875, y: 139, width: 25, height: 125 }, offset: { x: 0, y: 0 }
  }]);
  assert.equal(browserCanvasHudOverlaps(owner), false);
  assert.equal(browserCanvasHudOwnsInput(owner, { x: 900, y: 139 }), false);
  assert.equal(focusBrowserCanvasHudPanel(owner, "shortcut-hints"), false);

  // The panel remains mounted when the page hides or the owner shrinks underneath it.
  syncBrowserCanvasHud(owner, null);
  assert.equal(minimap.getVisible(), true);
  owner.size.width = 820;
  owner.emit("resize");
  assert.equal(minimap.getVisible(), false);
  owner.size.width = 900;
  owner.emit("resize");
  assert.equal(minimap.getVisible(), true);
});

test("left and top clipping preserves the native page origin and reports the source crop", () => {
  const { owner, createPanel } = hudHarness();
  const controls = createPanel("controls");
  setBrowserCanvasHudLayout(owner, [{ id: "controls", x: -15, y: -5, width: 60, height: 35 }], 2);
  assert.deepEqual(controls.bounds, { x: -30, y: -10, width: 120, height: 70 });
  assert.deepEqual(getBrowserCanvasHudPanels(owner), [{
    view: controls, bounds: { x: 0, y: 0, width: 90, height: 60 }, offset: { x: 30, y: 10 }
  }]);
  assert.equal(browserCanvasHudOwnsInput(owner, { x: -1, y: 16 }), false);
  assert.equal(browserCanvasHudOwnsInput(owner, { x: 0, y: 0 }), true);
  owner.visible = false;
  assert.deepEqual(getBrowserCanvasHudPanels(owner), []);
  assert.equal(focusBrowserCanvasHudPanel(owner, "controls"), false);
});

test("HUD bounds observers see applied hit regions and skip unchanged layouts", () => {
  const { owner, createPanel } = hudHarness();
  createPanel("minimap");
  const bounds = { id: "minimap", x: 100, y: 100, width: 200, height: 140 };
  const anchor = { x: 120, y: 115 };
  const observed = [];
  const stop = observeBrowserCanvasHudBounds(owner, () => observed.push(browserCanvasHudOwnsInput(owner, anchor)));
  assert.ok(stop);

  setBrowserCanvasHudLayout(owner, [bounds], 1);
  syncBrowserCanvasHud(owner, { x: 20, y: 50, width: 500, height: 400 });
  setBrowserCanvasHudLayout(owner, [bounds], 1);
  assert.deepEqual(observed, [true]);

  setBrowserCanvasHudLayout(owner, [{ ...bounds, x: 200 }], 1);
  setBrowserCanvasHudLayout(owner, [bounds], 1);
  setBrowserCanvasHudLayout(owner, [], 1);
  assert.deepEqual(observed, [true, false, true, false]);

  stop();
  setBrowserCanvasHudLayout(owner, [bounds], 1);
  assert.deepEqual(observed, [true, false, true, false]);
});

test("trusted titlebar covers the owner width, remains topmost, and stays outside Duo", () => {
  const { owner, createPanel } = hudHarness();
  const titleHeight = process.platform === "darwin" ? 32 : 44;
  assert.deepEqual(getBrowserCanvasTitlebarState(owner), {
    bounds: { x: 0, y: 0, width: 900, height: titleHeight }, ready: false
  });
  const changes = [];
  const stop = observeBrowserCanvasHudBounds(owner, () => {
    changes.push({ state: getBrowserCanvasTitlebarState(owner), last: owner.contentView.children.at(-1) });
  });
  const titlebar = createPanel("titlebar");
  const mini = createPanel("minimap");
  const page = new TestView(new TestContents());
  owner.contentView.addChildView(page);
  owner.webContents.zoom = 1.1;
  setBrowserCanvasHudLayout(owner, [
    { id: "titlebar", x: 0, y: 0, width: 810, height: titleHeight },
    { id: "minimap", x: 700, y: 500, width: 100, height: 70 }
  ], 1.1);
  const expectedHeight = Math.ceil(titleHeight * 1.1);
  assert.deepEqual(titlebar.bounds, { x: 0, y: 0, width: 900, height: expectedHeight });
  assert.equal(titlebar.background, "#292a35");
  assert.deepEqual(owner.contentView.children, [page, mini, titlebar]);
  assert.deepEqual(getBrowserCanvasHudPanels(owner).map(({ view }) => view), [mini]);
  assert.deepEqual(changes.at(-1), {
    state: { bounds: { x: 0, y: 0, width: 900, height: expectedHeight }, ready: true }, last: titlebar
  });

  owner.size.width = 950;
  owner.emit("resize");
  assert.equal(titlebar.bounds.width, 950);
  assert.equal(changes.at(-1).state.bounds.width, 950);
  owner.fullscreen = true;
  owner.emit("enter-full-screen");
  assert.equal(titlebar.getVisible(), process.platform !== "darwin");
  assert.equal(getBrowserCanvasTitlebarState(owner) === null, process.platform === "darwin");
  owner.fullscreen = false;
  owner.emit("leave-full-screen");
  assert.equal(getBrowserCanvasTitlebarState(owner).ready, true);
  titlebar.webContents.emit("render-process-gone");
  assert.equal(changes.at(-1).state.ready, false);
  stop();
});

test("Duo footer and comments stack above canvas HUD and stay local", () => {
  const { owner, createPanel } = hudHarness();
  const comments = createPanel("duo-comments");
  const titlebar = createPanel("titlebar");
  const minimap = createPanel("minimap");
  const footer = createPanel("duo-footer");
  const page = new TestView(new TestContents());
  owner.contentView.addChildView(page);
  owner.webContents.zoom = 1.25;
  const layout = [
    { id: "duo-comments", x: 520, y: 380, width: 180, height: 80 },
    { id: "duo-footer", x: 0, y: 460.4, width: 719.6, height: 51.6 },
    { id: "minimap", x: 520, y: 460, width: 100, height: 45 },
    { id: "titlebar", x: 0, y: 0, width: 720, height: 40 }
  ];
  setBrowserCanvasHudLayout(owner, layout, 1.25);
  assert.deepEqual(owner.contentView.children, [page, minimap, footer, comments, titlebar]);
  assert.deepEqual(getBrowserCanvasDuoFooterBounds(owner), { x: 0, y: 575, width: 900, height: 65 });
  assert.deepEqual(getBrowserCanvasHudPanels(owner).map(({ view }) => view), [minimap]);
  assert.equal(browserCanvasDuoHudOwnsInput(owner, { x: 899, y: 639 }), true);
  assert.equal(browserCanvasDuoHudOwnsInput(owner, { x: 650, y: 475 }), true);
  assert.equal(browserCanvasDuoHudOwnsInput(owner, { x: 649, y: 475 }), false);
  comments.webContents.focus();
  assert.equal(browserCanvasDuoHudHasFocus(owner), true);

  const changes = [];
  const stop = observeBrowserCanvasHudBounds(owner, () => changes.push([getBrowserCanvasDuoFooterBounds(owner), footer.getVisible()]));
  owner.size.height = 620;
  owner.emit("resize");
  assert.deepEqual(changes[0], [null, true], "coverage loss is reported before removing the physical cover");
  assert.equal(footer.getVisible(), false);
  assert.equal(comments.getVisible(), false);
  assert.equal(browserCanvasDuoHudHasFocus(owner), false);
  const measured = layout.map(entry => entry.id === "duo-footer" ? { ...entry, y: 444, height: 52 } : entry);
  setBrowserCanvasHudLayout(owner, measured, 1.25);
  assert.deepEqual(getBrowserCanvasDuoFooterBounds(owner), { x: 0, y: 555, width: 900, height: 65 });
  owner.webContents.zoom = 1.4;
  assert.equal(getBrowserCanvasDuoFooterBounds(owner), null, "a previous zoom cannot establish current coverage");
  stop();
});

test("local controls and notices keep native bounds and stay outside Duo capture and input", () => {
  const { owner, createPanel } = hudHarness();
  const ids = ["git-risk", "duo-launch", "update-notice", "usage-trigger", "materials-error", "toast"];
  const views = ids.map(createPanel);
  const minimap = createPanel("minimap");
  const localLayout = ids.map((id, index) => ({ id, x: -8, y: 70 + index * 40, width: 80, height: 30 }));
  const sharedLayout = { id: "minimap", x: 155, y: 200, width: 120, height: 100 };
  setBrowserCanvasHudLayout(owner, [...localLayout].reverse().concat(sharedLayout), 1);

  assert.deepEqual(owner.contentView.children, [minimap, ...views]);
  assert.deepEqual(getBrowserCanvasHudPanels(owner).map(({ view }) => view), [minimap]);
  syncBrowserCanvasHud(owner, { x: 0, y: 70, width: 70, height: 230 });
  assert.equal(browserCanvasHudOverlaps(owner), false, "local HUD should not change the shared browser composition");
  for (const [index, { x, y, width, height }] of localLayout.entries()) {
    assert.equal(browserCanvasHudOwnsInput(owner, { x: 0, y }), true);
    assert.equal(browserCanvasDuoHudOwnsInput(owner, { x: 0, y }), true);
    assert.equal(browserCanvasDuoHudOwnsInput(owner, { x, y }), false);
    assert.equal(browserCanvasDuoHudOwnsInput(owner, { x: x + width, y }), false);
    assert.deepEqual(views[index].getBounds(), { x, y, width, height });
  }
  assert.equal(browserCanvasDuoHudOwnsInput(owner, { x: 155, y: 200 }), false);
  assert.equal(focusBrowserCanvasHudPanel(owner, "usage-trigger"), true);
  assert.equal(browserCanvasDuoHudHasFocus(owner), true);

  setBrowserCanvasHudLayout(owner, [sharedLayout], 1);
  assert.equal(browserCanvasDuoHudOwnsInput(owner, { x: 0, y: 70 }), false);
  assert.equal(browserCanvasDuoHudHasFocus(owner), false);
  assert.equal(focusBrowserCanvasHudPanel(owner, "usage-trigger"), false);
});

test("titlebar coverage is invalidated before hiding or detaching the native cover", () => {
  const { owner, createPanel } = hudHarness();
  const titlebar = createPanel("titlebar");
  const layout = [{ id: "titlebar", x: 0, y: 0, width: 900, height: 44 }];
  setBrowserCanvasHudLayout(owner, layout, 1);
  const invalidations = [];
  observeBrowserCanvasHudBounds(owner, () => {
    if (getBrowserCanvasTitlebarState(owner).ready) return;
    invalidations.push({ attached: owner.contentView.children.includes(titlebar), visible: titlebar.getVisible() });
  });

  setBrowserCanvasHudLayout(owner, [], 1);
  assert.deepEqual(invalidations, [{ attached: true, visible: true }]);
  assert.equal(titlebar.getVisible(), false);
  setBrowserCanvasHudLayout(owner, layout, 1);

  titlebar.webContents.emit("render-process-gone");
  assert.deepEqual(invalidations, [{ attached: true, visible: true }, { attached: true, visible: true }]);
  assert.equal(owner.contentView.children.includes(titlebar), false);
});

test("native panels can reconnect after a crashed or replaced renderer", () => {
  const { owner, createPanel } = hudHarness();
  for (const id of BROWSER_CANVAS_HUD_PANEL_IDS) createPanel(id);
  assert.equal(owner.contentView.children.length, BROWSER_CANVAS_HUD_PANEL_IDS.length);

  const [old] = owner.contentView.children;
  const newer = createPanel("minimap");
  assert.equal(old.webContents.isDestroyed(), true);
  assert.equal(newer.webContents.isDestroyed(), false);
  assert.equal(owner.contentView.children.length, BROWSER_CANVAS_HUD_PANEL_IDS.length);
  assert.deepEqual(owner.webContents.events, [], "superseding a panel does not invalidate its replacement");
  newer.webContents.emit("render-process-gone");
  assert.equal(newer.webContents.isDestroyed(), true);
  assert.equal(owner.contentView.children.length, BROWSER_CANVAS_HUD_PANEL_IDS.length - 1);
  assert.deepEqual(owner.webContents.events, [[IPC.browserHudPanelClosed, "minimap"]]);
  createPanel("minimap");
  const preCrash = [...owner.contentView.children];
  owner.webContents.emit("render-process-gone");
  assert.equal(owner.contentView.children.length, 0);
  assert.equal(preCrash.every((view) => view.webContents.isDestroyed()), true);

  const restored = createPanel("minimap");
  owner.webContents.emit("did-start-navigation", {}, "file:///index.html", true, true);
  assert.equal(restored.webContents.isDestroyed(), false, "in-document navigation preserves HUD");
  owner.webContents.emit("did-start-navigation", {}, "file:///index.html", false, true);
  assert.equal(restored.webContents.isDestroyed(), true);
  assert.equal(owner.contentView.children.length, 0);
});

test("a delayed HUD restore respects a newer control or native focus change", async () => {
  const destination = { activeElement: null, hasFocus: () => true };
  const target = {
    ownerDocument: destination, isConnected: true,
    focus() { destination.activeElement = this; }
  };
  const pending = restoreHudControlFocus(target, Promise.resolve(true));
  const newer = {};
  destination.activeElement = newer;
  await pending;
  assert.equal(destination.activeElement, newer);

  destination.activeElement = null;
  destination.hasFocus = () => false;
  await restoreHudControlFocus(target, Promise.resolve(true));
  assert.equal(destination.activeElement, null);

  destination.hasFocus = () => true;
  await restoreHudControlFocus(target, Promise.resolve(true));
  assert.equal(destination.activeElement, target);
});
