import assert from "node:assert/strict";
import test from "node:test";
import { browserServiceHarness, flushBrowser } from "./fixtures/browser-service-harness.mjs";

for (const platform of ["linux", "win32", "darwin"]) {
  test(`${platform} gives an off-canvas tab layout before its first viewport report`, async (t) => {
    const { BrowserService, FakeWindow, root, onCleanup } = await browserServiceHarness(t, { platform });
    const owner = new FakeWindow();
    const browser = new BrowserService(() => owner, { userDataPath: root, restoreTabs: false });
    onCleanup(() => browser.dispose());
    await browser.ready();
    const opened = await browser.newTab("https://fixture.test/");
    const tab = browser.tabs.get(opened.activeTabId);
    assert.ok(tab.view.getBounds().width > 0);
    assert.ok(tab.view.getBounds().height > 0);
    assert.equal(tab.visible, false, "layout does not reveal a hidden card");
  });
}

test("owner hide/minimize throttles the visible tab and restore/show makes it visible again", async (t) => {
  const { BrowserService, FakeWindow, root, onCleanup } = await browserServiceHarness(t);
  const owner = new FakeWindow();
  const browser = new BrowserService(() => owner, { userDataPath: root, restoreTabs: false });
  onCleanup(() => browser.dispose());
  await browser.ready();
  const opened = await browser.newTab("https://fixture.test/");
  const tab = browser.tabs.get(opened.activeTabId);
  browser.setViewport({ x: 0, y: 120, width: 900, height: 600, surface: "native", showAgentPresence: false });
  // Showing the surface updates page presence through automation; let its grace window finish.
  await flushBrowser();
  await new Promise((resolve) => setTimeout(resolve, 650));
  assert.equal(browser.busyAutomationTabs.size, 0);
  assert.equal(tab.visible, true);
  assert.equal(tab.view.webContents.throttled, false);

  for (const [hide, show] of [["hide", "show"], ["minimize", "restore"]]) {
    owner[hide]();
    await flushBrowser();
    assert.equal(tab.visible, false, hide);
    assert.equal(tab.view.webContents.throttled, true, hide);
    assert.equal(browser.lifecycle.entries.get(tab.id).visible, false, "the lifecycle sees a hidden tab");
    browser.setTabAutomationBusy(tab.id, true);
    assert.equal(tab.view.webContents.throttled, false, "automation may still drive a hidden page");
    browser.setTabAutomationBusy(tab.id, false);
    assert.equal(tab.view.webContents.throttled, true, "throttling resumes when automation stops");
    owner[show]();
    await flushBrowser();
    await new Promise((resolve) => setTimeout(resolve, 650));
    assert.equal(tab.visible, true, show);
    assert.equal(tab.view.webContents.throttled, false, show);
    assert.equal(browser.lifecycle.entries.get(tab.id).visible, true);
  }
});

for (const platform of ["linux", "win32"]) {
  test(`${platform} pauses native surfaces with its owner`, async (t) => {
    const { BrowserService, FakeWindow, root, onCleanup } = await browserServiceHarness(t, { platform });
    const owner = new FakeWindow();
    const browser = new BrowserService(() => owner, { userDataPath: root, restoreTabs: false });
    onCleanup(() => browser.dispose());
    const opened = await browser.newTab("https://fixture.test/");
    const tab = browser.tabs.get(opened.activeTabId);
    browser.setViewport({ x: 0, y: 120, width: 900, height: 600, surface: "native", showAgentPresence: false });
    await flushBrowser();
    await new Promise((resolve) => setTimeout(resolve, 650));
    owner.hide();
    owner.minimize();
    await flushBrowser();
    assert.equal(tab.visible, false);
    assert.equal(tab.view.webContents.throttled, true);
  });
}

test("disposing the browser removes its download callback from the persistent session", async (t) => {
  const { BrowserService, FakeWindow, root, browserSession } = await browserServiceHarness(t);
  const owner = new FakeWindow();
  const browser = new BrowserService(() => owner, { userDataPath: root, restoreTabs: false });
  t.after(() => browser.dispose());
  await browser.ready();
  assert.equal(browserSession.listenerCount("will-download"), 1);
  await browser.dispose();
  assert.equal(browserSession.listenerCount("will-download"), 0);
});

test("macOS shows a page below the top edge only while a trusted titlebar covers its overhang", async (t) => {
  const {
    BrowserService, FakeWindow, FakeContents, FakeContentsView, root, onCleanup,
    installBrowserCanvasHud, requestBrowserCanvasHudWindow, setBrowserCanvasHudLayout
  } = await browserServiceHarness(t, { platform: "darwin" });
  const owner = new FakeWindow();
  installBrowserCanvasHud(owner, {
    createView: (webContents) => new FakeContentsView({ webContents }),
    attachInput: () => undefined
  });
  const browser = new BrowserService(() => owner, { userDataPath: root, restoreTabs: false });
  onCleanup(() => browser.dispose());
  const { activeTabId } = await browser.newTab("https://fixture.test/");
  const tab = browser.tabs.get(activeTabId);
  const contents = tab.view.webContents;
  const viewport = { x: 116.25, y: -25.5, width: 640.5, height: 470.5, surface: "native",
    canvasScale: 0.85, clipBounds: { x: 0, y: 32.25, width: 1200, height: 767.75 } };
  const reportTitlebar = (width) => setBrowserCanvasHudLayout(owner, [
    { id: "titlebar", x: 0, y: 0, width, height: 32 }
  ], 1);
  const mountTitlebar = () => {
    const frameName = requestBrowserCanvasHudWindow(owner, "titlebar");
    assert.ok(frameName);
    const guest = new FakeContents();
    owner.webContents.windowOpenHandler({ url: "about:blank", frameName }).createWindow({ webContents: guest });
    return guest;
  };

  browser.setViewport({ ...viewport, y: 40 });
  assert.equal(tab.visible, true, "a page clear of the titlebar needs no native cover");
  browser.setViewport(viewport);
  assert.equal(tab.visible, false, "the logical workspace clip alone cannot cover macOS overhang");
  const titlebar = mountTitlebar();
  assert.equal(tab.visible, false, "an unmeasured native panel cannot expose the page");
  reportTitlebar(1100);
  assert.equal(tab.visible, true, "native coverage restores the same page without a fresh renderer viewport report");
  const clip = owner.contentView.children.find((view) => view.children.includes(tab.view));
  assert.equal(clip.bounds.y, 33);
  assert.deepEqual(tab.view.bounds, { x: 0, y: -59, width: 641, height: 471 });
  assert.equal(browser.duoInputTarget(150, 20), null, "native titlebar is never a shared surface");
  assert.deepEqual(browser.duoInputTarget(150, 40), { contents, offsetX: 116, offsetY: -26 });
  titlebar.focus();
  browser.focus();
  assert.equal(titlebar.isFocused(), true, "restoring the live page preserves focus on a titlebar action");
  owner.webContents.focus();
  browser.focus();
  assert.equal(contents.isFocused(), true, "the page can regain focus once the HUD releases it");

  owner.contentBounds.width = 1200;
  owner.emit("resize");
  const titlebarView = owner.contentView.children.find((view) => view.webContents === titlebar);
  assert.equal(titlebarView.bounds.width, 1200, "coverage follows the actual resized owner ahead of renderer layout");
  assert.equal(tab.visible, true);

  titlebar.emit("render-process-gone");
  assert.equal(tab.visible, false);
  assert.equal(contents.isFocused(), false);
  owner.minimize();
  owner.restore();
  assert.equal(tab.visible, false, "restoring the owner cannot bypass missing trusted coverage");
  mountTitlebar();
  reportTitlebar(1200);
  assert.equal(tab.visible, true);
  assert.equal(browser.tabs.get(activeTabId).view.webContents, contents);
  assert.deepEqual(tab.view.bounds, { x: 0, y: -59, width: 641, height: 471 });
  assert.equal(contents.loads.length, 1);
});

test("leaving macOS fullscreen closes an exposed wheel sink and retains sequence ownership until idle", async (t) => {
  const { BrowserService, FakeWindow, root, onCleanup } = await browserServiceHarness(t, { platform: "darwin" });
  const owner = new FakeWindow();
  owner.fullscreen = true;
  const browser = new BrowserService(() => owner, { userDataPath: root, restoreTabs: false });
  onCleanup(() => browser.dispose());
  const { activeTabId } = await browser.newTab("https://fixture.test/");
  const tab = browser.tabs.get(activeTabId);
  const contents = tab.view.webContents;
  const emulation = [];
  contents.enableDeviceEmulation = () => emulation.push("preserve");
  contents.disableDeviceEmulation = () => emulation.push("restore");
  const viewport = { x: 100, y: 0, width: 700, height: 500, surface: "native" };
  browser.setViewport(viewport);
  const clip = owner.contentView.children.find((view) => view.children.includes(tab.view));

  const decision = browser.decidePageWheel(contents, {
    deltaX: 0, deltaY: 8, deltaMode: 0, viewportWidth: 700, viewportHeight: 500,
    ctrlKey: false, metaKey: false, screenX: 160, screenY: 12, topFrame: true
  });
  assert.equal(decision.owner, "canvas");
  assert.deepEqual(clip.bounds, { x: 158, y: 10, width: 4, height: 4 });
  assert.equal(clip.visible, true);

  owner.fullscreen = false;
  owner.emit("leave-full-screen");
  assert.equal(clip.visible, false);
  assert.equal(tab.visible, false);
  assert.equal(browser.canvasGestures.activeNativeSink?.tabId, activeTabId);
  assert.deepEqual(emulation, ["preserve"]);

  browser.canvasGestures.endSequence();
  assert.deepEqual(emulation, ["preserve", "restore"]);
  assert.equal(clip.visible, false);
  browser.setViewport({ ...viewport, y: 40 });
  assert.equal(clip.visible, true);
  assert.equal(tab.view.webContents, contents);
  assert.deepEqual(tab.view.bounds, { x: 0, y: 0, width: 700, height: 500 });
});

test("macOS requires live Duo coverage for lower overhang and distrusts the old workspace after resize", async (t) => {
  const {
    BrowserService, FakeWindow, FakeContents, FakeContentsView, root, onCleanup,
    installBrowserCanvasHud, requestBrowserCanvasHudWindow, setBrowserCanvasHudLayout
  } = await browserServiceHarness(t, { platform: "darwin" });
  const owner = new FakeWindow();
  installBrowserCanvasHud(owner, {
    createView: (webContents) => new FakeContentsView({ webContents }),
    attachInput: () => undefined
  });
  const browser = new BrowserService(() => owner, { userDataPath: root, restoreTabs: false });
  onCleanup(() => browser.dispose());
  const { activeTabId } = await browser.newTab("https://fixture.test/");
  const tab = browser.tabs.get(activeTabId);
  const contents = tab.view.webContents;
  const viewport = { x: 100, y: 450, width: 700, height: 300, surface: "native",
    duoFooter: true, clipBounds: { x: 0, y: 32, width: 1100, height: 706 } };
  const mountFooter = () => {
    const frameName = requestBrowserCanvasHudWindow(owner, "duo-footer");
    assert.ok(frameName);
    const guest = new FakeContents();
    owner.webContents.windowOpenHandler({ url: "about:blank", frameName }).createWindow({ webContents: guest });
    return guest;
  };
  const reportFooter = (y) => setBrowserCanvasHudLayout(owner, [
    { id: "duo-footer", x: 0, y, width: 1100, height: owner.contentBounds.height - y }
  ], 1);

  browser.setViewport(viewport);
  assert.equal(tab.visible, false);
  const footer = mountFooter();
  reportFooter(744);
  assert.equal(tab.visible, false, "valid owner anchoring still leaves a gap before this workspace's lower edge");
  reportFooter(738);
  const clip = owner.contentView.children.find((view) => view.children.includes(tab.view));
  assert.equal(tab.visible, true);
  assert.deepEqual(clip.bounds, { x: 100, y: 450, width: 700, height: 288 });
  assert.deepEqual(tab.view.bounds, { x: 0, y: 0, width: 700, height: 300 });
  browser.focus();
  footer.emit("render-process-gone");
  assert.equal(tab.visible, false);
  assert.equal(contents.isFocused(), false);

  const higher = { ...viewport, y: 400 };
  browser.setViewport(higher);
  assert.equal(tab.visible, true, "a page inside the measured workspace would not touch the missing footer");
  owner.contentBounds.height = 750;
  owner.emit("resize");
  assert.equal(tab.visible, false, "the old 738-DIP edge cannot establish coverage in a shorter owner");
  mountFooter();
  reportFooter(688);
  assert.equal(tab.visible, true);
  assert.deepEqual(clip.bounds, { x: 100, y: 400, width: 700, height: 288 });
  assert.equal(tab.view.webContents, contents);
  assert.equal(contents.loads.length, 1);
});

test("background browser activation cannot focus an inactive CanvasTTY window", async (t) => {
  const { BrowserService, FakeWindow, root, onCleanup } = await browserServiceHarness(t);
  const owner = new FakeWindow();
  const browser = new BrowserService(() => owner, { userDataPath: root, restoreTabs: false });
  onCleanup(() => browser.dispose());
  const first = await browser.newTab("https://fixture.test/first");
  await browser.newTab("https://fixture.test/second");
  browser.setViewport({ x: 0, y: 40, width: 800, height: 600, surface: "native" });
  const contents = browser.tabs.get(first.activeTabId).view.webContents;

  owner.focused = false;
  await browser.selectTab(first.activeTabId);
  assert.equal(contents.isFocused(), false);

  owner.focused = true;
  await browser.selectTab(first.activeTabId);
  assert.equal(contents.isFocused(), true);
});

test("returning a lent surface leaves the active preview geometry intact", async t => {
  const { BrowserService, FakeWindow, root, onCleanup } = await browserServiceHarness(t);
  const owner = new FakeWindow();
  owner.getBackgroundColor = () => "#000000";
  const browser = new BrowserService(() => owner, { userDataPath: root, restoreTabs: false });
  onCleanup(() => browser.dispose());
  const { activeTabId: background } = await browser.newTab("https://fixture.test/background");
  await browser.newTab("https://fixture.test/front");
  browser.setViewport({ x: 20, y: 130, width: 800, height: 550, surface: "snapshot", showAgentPresence: false });
  const endLend = await browser.lendCaptureSurface(background);
  assert.equal(typeof endLend, "function");
  await browser.selectTab(background);
  const tab = browser.tabs.get(background);
  const clip = browser.clipView;
  assert.ok(clip.children.includes(tab.view));
  assert.equal(clip.getVisible(), false);
  assert.equal(tab.visible, false);
  const preview = { ...tab.view.getBounds() };
  assert.deepEqual(preview, { x: 0, y: 0, width: 800, height: 550 });
  endLend();
  assert.deepEqual(tab.view.getBounds(), preview);
  assert.equal(tab.view.getVisible(), false);
  assert.equal(owner.contentView.children.length, 1, "the loan cover is removed");
});
