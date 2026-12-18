import assert from "node:assert/strict";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { app, BrowserWindow, WebContentsView, webContents } from "electron";
import { IPC, type AppSettings, type SessionMetadata } from "../../../shared/contracts.ts";
import type { BrowserService } from "../BrowserService.ts";
import { createBrowserHudSmokeInput } from "./BrowserHudSmokeInput.ts";
import { findBrowserSmokeNativeSurface } from "./BrowserSmokeNativeViews.ts";

type Point = { x: number; y: number };
type Rect = Point & { width: number; height: number };
const HUD_PANELS = ["minimap", "controls", "shortcut-hints"] as const;
type HudPanel = (typeof HUD_PANELS)[number] | "titlebar" | "agent-chat-history" | "attention-queue" | "remark-reference";
type Geometry = { workspace: Rect; viewport: Rect; panels: Partial<Record<HudPanel, Rect>> };
type Page = {
  scrollY: number;
  scrollBarWidth: number;
  clicks: number;
};

export async function runBrowserHudElectronSmoke(
  service: BrowserService,
  url: string,
  inputModule?: string
): Promise<void> {
  const window = BrowserWindow.getAllWindows().find((candidate) => candidate.getParentWindow() === null);
  assert.ok(window, "HUD smoke needs the real owner window");
  const input = createBrowserHudSmokeInput(window, inputModule);
  const render = <T>(script: string): Promise<T> => window.webContents.executeJavaScript(script);
  const updateSettings = async (patch: Partial<AppSettings>): Promise<void> => {
    const settings = await render<AppSettings>(`window.canvasTTY.settings.update(${JSON.stringify(patch)})`);
    window.webContents.send(IPC.settingsChanged, settings);
  };
  const frame = (): Promise<void> => render("new Promise(requestAnimationFrame)");
  const click = async (point: Point): Promise<void> => {
    await focusWindow();
    await input.route([{ type: "down", point }, { type: "up", point }]);
    await frame();
  };
  const key = async (key: "a" | "Enter" | "Escape" | "Tab"): Promise<void> => {
    await focusWindow();
    await input.route([{ type: "key", key }]);
  };
  const wheelCanvas = (delta: Point, zoom = false, anchor?: Point): Promise<void> => render(`
    (() => {
      const workspace = document.querySelector(".workspace");
      const bounds = workspace.getBoundingClientRect();
      workspace.dispatchEvent(new WheelEvent("wheel", {
        clientX: ${anchor?.x ?? "bounds.x + bounds.width / 2"}, clientY: ${anchor?.y ?? "bounds.y + bounds.height / 2"},
        deltaX: ${delta.x}, deltaY: ${delta.y}, ctrlKey: ${zoom}, cancelable: true, bubbles: true
      }));
    })()
  `);

  const focusWindow = async (): Promise<void> => {
    if (window.isFocused()) return;
    window.show();
    app.focus({ steal: true });
    window.focus();
    await until("the test owner is focused", async () => window.isFocused());
  };
  const failures: unknown[] = [];
  const step = async (name: string, run: () => Promise<void>): Promise<void> => {
    console.log(`CANVASTTY_BROWSER_HUD_SMOKE_STEP ${name}`);
    await run().catch((error) => {
      console.error(`CANVASTTY_BROWSER_HUD_SMOKE_FAILED ${name}`, error);
      failures.push(new Error(name, { cause: error }));
    });
  };
  const findPanel = async (id: HudPanel): Promise<WebContentsView | undefined> => {
    for (const view of window.contentView.children) {
      if (!(view instanceof WebContentsView) || !view.getVisible() || view.webContents.getURL() !== "about:blank") continue;
      if (await view.webContents.executeJavaScript(`
        document.documentElement.dataset.browserHudPanel === ${JSON.stringify(id)}
      `)) return view;
    }
    return undefined;
  };
  const panel = async (id: HudPanel): Promise<WebContentsView> => {
    let found: WebContentsView | undefined;
    await until(`${id} is a visible native HUD View`, async () => (found = await findPanel(id)) !== undefined);
    assert.ok(found);
    return found;
  };
  const panelPoint = async (view: WebContentsView, selector: string): Promise<Point> => {
    const target = view.webContents;
    const rect: Rect | null = await target.executeJavaScript(`
      document.querySelector(${JSON.stringify(selector)})?.getBoundingClientRect().toJSON() ?? null
    `);
    assert.ok(rect && rect.width > 0 && rect.height > 0, `missing visible target ${selector}`);
    const origin = view.getBounds();
    const zoom = window.webContents.getZoomFactor();
    const scale = target.getZoomFactor() / zoom;
    return { x: origin.x / zoom + center(rect).x * scale, y: origin.y / zoom + center(rect).y * scale };
  };
  const useTitlebarAction = async (trigger: string, dialog: string, ready = dialog): Promise<void> => {
    const view = await panel("titlebar");
    await until("the titlebar viewport reflects the owner zoom", async () => {
      const zoom = window.webContents.getZoomFactor();
      const width = await view.webContents.executeJavaScript("window.innerWidth");
      return view.webContents.getZoomFactor() === zoom && Math.abs(width * zoom - view.getBounds().width) <= 1;
    });
    await until(`${trigger} is styled in the native titlebar`, () => view.webContents.executeJavaScript(`(() => {
      const button = document.querySelector(${JSON.stringify(trigger)});
      const actions = button?.closest(".titlebar__actions");
      if (!actions) return false;
      const style = getComputedStyle(button);
      return getComputedStyle(actions).display === "flex" && style.display === "flex" && style.position === "static";
    })()`));
    await click(await panelPoint(view, trigger));
    if (trigger === ".duo-launch") {
      await until("the Duo beta notice owns keyboard focus", () => render(`
        document.hasFocus() && document.querySelector(".duo-beta-alert[role=alertdialog]")?.contains(document.activeElement)
      `));
      const confirm = await render<Rect>(`
        document.querySelector(".duo-beta-alert .duo-action--primary").getBoundingClientRect().toJSON()
      `);
      await click(center(confirm));
    }
    await until(`${trigger} opens and focuses the owner dialog`, () => render(`
      document.hasFocus() && document.querySelector(${JSON.stringify(ready)})
        && document.querySelector(${JSON.stringify(dialog)})?.contains(document.activeElement)
    `));
    await key("Escape");
    await until(`${trigger} receives focus back after native Escape`, async () => {
      if (await render(`Boolean(document.querySelector(${JSON.stringify(dialog)}))`)) return false;
      return view.webContents.executeJavaScript(`document.hasFocus() && document.activeElement?.matches(${JSON.stringify(trigger)})`);
    });
  };
  await focusWindow();
  await until("the Browser launcher is ready", () =>
    render("Boolean(document.querySelector('.launcher-button--browser'))"));
  window.webContents.setZoomFactor(1.2 ** -0.5);
  // Openbox reserves Alt + left drag for moving the entire window.
  const panKey = process.platform === "linux" ? "Control" : "Alt";
  await updateSettings({
    confirmCloseWindow: true,
    expertSettingsEnabled: false,
    onboardingCompleted: true,
    showShortcutHints: true,
    shortcutHintsPlacement: "bottom-right",
    minimapPlacement: "bottom-right",
    minimapInteractionMode: "drag",
    canvasControlsPlacement: "bottom-right",
    agentChatHistoryVisible: false,
    canvasWheelCaptureMode: "off",
    canvasNavigationOverride: panKey === "Control" ? "Ctrl" : panKey,
    edgePan: false,
    useScrollWheelToZoom: false,
    focusActivation: "off"
  });
  await step("titlebar actions with no browser surface", async () => {
    assert.equal(await render("Boolean(document.querySelector('.browser-card'))"), false);
    await useTitlebarAction(".usage-history-trigger", ".usage-history[role=dialog]", ".usage-history__close");
    // Electron can restore the previous slot before the native focus request resolves.
    await render(`window.addEventListener("focus", () => {
      if (!document.querySelector(".duo-panel, .duo-beta-alert")) {
        document.querySelector('[data-browser-hud-slot="titlebar"]').focus({ preventScroll: true });
      }
    }, { once: true })`);
    await useTitlebarAction(".duo-launch", ".duo-panel[role=dialog]");
  });
  await service.open(url);
  await render("document.querySelector('.launcher-button--browser').click()");
  const geometry = (): Promise<Geometry> => render(`(() => {
    const rect = (selector) => document.querySelector(selector)?.getBoundingClientRect().toJSON() ?? null;
    return {
      workspace: rect(".workspace"),
      viewport: rect(".browser-card__viewport"),
      panels: Object.fromEntries(Array.from(document.querySelectorAll("[data-browser-hud-slot]"), (element) =>
        [element.dataset.browserHudSlot, element.getBoundingClientRect().toJSON()]))
    };
  })()`);
  await until("real BrowserCard is laid out", async () => {
    const { viewport, workspace, panels } = await geometry();
    return viewport?.width > 0 && HUD_PANELS.every((id) => panels[id]?.width)
      && Math.abs(center(viewport).x - center(workspace).x) < 2;
  });
  await until("the loopback fixture loads", async () => {
    const candidate = webContents.getAllWebContents().find((item) => item.getURL() === url);
    return candidate && await candidate.executeJavaScript("Boolean(window.hudSmoke)");
  });
  const contents = webContents.getAllWebContents().find((candidate) => candidate.getURL() === url);
  assert.ok(contents, "HUD smoke fixture has a real page WebContents");
  assert.deepEqual(await contents.executeJavaScript("window.hudSmoke.dragRegions"), {
    element: "none", pseudo: "none", shadow: "none"
  }, "the remote preload suppresses author drag regions before the fixture's first script");
  const scroll = async (y: number): Promise<void> => {
    await contents.executeJavaScript(`
      globalThis.hudSmokePositioned = Math.abs(scrollY - ${y}) < 1;
      if (!globalThis.hudSmokePositioned) {
        document.addEventListener("scrollend", () => { globalThis.hudSmokePositioned = true; }, { once: true });
        window.scrollTo(0, ${y});
      }
    `);
    await until("the page reaches its wheel probe position", () =>
      contents.executeJavaScript(`globalThis.hudSmokePositioned && Math.abs(scrollY - ${y}) < 1`));
  };
  const page = (): Promise<Page> => contents.executeJavaScript(`(() => {
    return { clicks: window.hudSmoke.clicks, scrollY,
      scrollBarWidth: innerWidth - document.documentElement.clientWidth };
  })()`);
  const surface = () => findBrowserSmokeNativeSurface(window, contents);
  const live = (): boolean => {
    const clip = surface()?.clip;
    return clip?.getVisible() === true && clip.getBounds().width > 20 && clip.getBounds().height > 20;
  };
  const alignPanels = async (): Promise<Geometry> => {
    const initial = await geometry();
    const rects = HUD_PANELS.flatMap((id) => initial.panels[id] ?? []);
    assert.ok(rects.length > 0);
    const right = Math.max(...rects.map((rect) => rect.x + rect.width)) + 8;
    const bottom = Math.max(...rects.map((rect) => rect.y + rect.height)) + 8;
    await wheelCanvas({
      x: initial.viewport.x + initial.viewport.width - right,
      y: initial.viewport.y + initial.viewport.height - bottom
    });
    let current = initial;
    await until("the live page overlaps all visible HUD panels", async () => {
      current = await geometry();
      return HUD_PANELS.every((id) => {
        const rect = current.panels[id];
        return rect && contains(current.viewport, center(rect));
      }) && live();
    });
    return current;
  };

  await step("fractional zoom and workspace top edge", async () => {
    const beforeZoom = await geometry();
    await wheelCanvas({ x: 0, y: 48 }, true);
    await until("fractional canvas zoom changes the BrowserCard", async () =>
      (await geometry()).viewport.width < beforeZoom.viewport.width - 2).catch(async (cause) => {
      throw new Error("Canvas zoom fixture did not settle: " + JSON.stringify({
        before: beforeZoom.viewport, after: (await geometry()).viewport
      }), { cause });
    });
    const beforePan = await geometry();
    await until("Browser is live before the top-edge pan", async () => live());
    const beforeClipPageBounds = surface()?.pageBounds;
    assert.ok(beforeClipPageBounds);
    const panDistance = beforePan.workspace.y - beforePan.viewport.y - 28;
    const pageBeforeClip = await page();
    assert.ok(pageBeforeClip.scrollBarWidth >= 12, "fixture has an explicit scrollbar");
    const anchor = {
      x: (beforePan.workspace.x + beforePan.viewport.x) / 2,
      y: beforePan.viewport.y + 100
    };
    assert.ok(contains(beforePan.workspace, anchor)
      && contains(beforePan.workspace, { ...anchor, y: anchor.y + panDistance }),
    "native pan starts and ends in the workspace beside the page");
    try {
      await input.route([
        { type: "keyDown", key: panKey },
        { type: "down", point: anchor },
        { type: "move", point: { ...anchor, y: anchor.y + panDistance / 2 } },
        { type: "move", point: { ...anchor, y: anchor.y + panDistance } },
        { type: "up", point: { ...anchor, y: anchor.y + panDistance } },
        { type: "keyUp", key: panKey }
      ]);
      await until("pan partially clips the real BrowserCard at the workspace top", async () => {
        const { viewport, workspace } = await geometry();
        return live() && viewport.y < workspace.y && viewport.y + viewport.height > workspace.y;
      }).catch(async (cause) => {
        throw new Error("Top-edge pan fixture did not settle: " + JSON.stringify({
          start: beforePan, panDistance, after: await geometry(), live: live()
        }), { cause });
      });
      const clipped = await geometry();
      const zoom = window.webContents.getZoomFactor();
      const observed = surface();
      assert.ok(observed);
      const titlebar = await panel("titlebar");
      const order = window.contentView.children;
      assert.ok(order.indexOf(titlebar) > order.indexOf(observed.clip), "the rendered titlebar stacks above the native browser");
      const nativeClipBounds = observed.clip.getBounds();
      const nativePageBounds = observed.pageBounds;
      assert.ok(Math.abs(nativeClipBounds.y - clipped.workspace.y * zoom) <= 1, "clip misses the workspace top");
      assert.equal(nativePageBounds.y, Math.floor(clipped.viewport.y * zoom));
      assert.equal(nativePageBounds.height, beforeClipPageBounds.height, "top clipping changed the native page height");
      assert.equal(nativePageBounds.width, beforeClipPageBounds.width, "top clipping changed the native page width");
      const right = Math.min(clipped.viewport.x + clipped.viewport.width, clipped.workspace.x + clipped.workspace.width);
      const scrollbarX = right - 9;
      const below = { x: scrollbarX, y: clipped.workspace.y + 28 };
      const above = { x: scrollbarX, y: clipped.workspace.y - 8 };
      const pageX = clipped.viewport.x + clipped.viewport.width / 2;
      const beforeClipClick = await page();
      if (input.hit) {
        const scrollbarTarget = input.hit(below);
        assert.ok(scrollbarTarget && input.hit(above) !== scrollbarTarget,
          "native scrollbar hit target extends past the workspace top");
        const pageTarget = input.hit({ x: pageX, y: below.y });
        assert.ok(pageTarget && input.hit({ x: pageX, y: above.y }) !== pageTarget,
          "the native page still receives hits over the titlebar");
      }
      await click({ x: pageX, y: above.y });
      assert.equal((await page()).clicks, beforeClipClick.clicks, "a titlebar click reached the page");
      await click({ x: pageX, y: below.y });
      await until("the live page directly below the top edge receives input", async () =>
        (await page()).clicks > beforeClipClick.clicks);
      assert.equal((await page()).scrollBarWidth, pageBeforeClip.scrollBarWidth, "clipping changed the page viewport");

      const actionPoints = await Promise.all([".usage-history-trigger", ".duo-launch"].map((selector) =>
        panelPoint(titlebar, selector)));
      const paneRight = Math.min(clipped.workspace.x + clipped.workspace.width, Math.max(...actionPoints.map((p) => p.x)) + 12);
      await wheelCanvas({ x: clipped.viewport.x + clipped.viewport.width - paneRight, y: 0 });
      await until("the clipped live page extends beneath both titlebar actions", async () => {
        const { viewport } = await geometry();
        return live() && actionPoints.every((point) => contains(viewport, point));
      });
      await useTitlebarAction(".usage-history-trigger", ".usage-history[role=dialog]", ".usage-history__close");
      await useTitlebarAction(".duo-launch", ".duo-panel[role=dialog]");
      await until("closing a titlebar dialog restores the live clipped web page", async () => live());
      assert.equal((await page()).clicks, beforeClipClick.clicks + 1, "titlebar action was also delivered to the page");
    } finally {
      if (panKey !== "Alt") await updateSettings({ canvasNavigationOverride: "Alt" });
      const { viewport } = await geometry();
      await wheelCanvas({ x: viewport.x - beforePan.viewport.x, y: viewport.y - beforePan.viewport.y });
    }
    await until("the page returns to the same geometry after pan", async () => {
      const { viewport } = await geometry();
      return live() && Math.abs(viewport.y - beforePan.viewport.y) < 2 && Math.abs(viewport.x - beforePan.viewport.x) < 2;
    });
  });

  await step("titlebar moves the native window", async () => {
    await focusWindow();
    const titlebar = await panel("titlebar");
    const start = await panelPoint(titlebar, ".titlebar__drag");
    const [originX, originY] = window.getPosition();
    try {
      await input.route([
        { type: "down", point: start },
        { type: "move", point: { x: start.x + 16, y: start.y + 10 } },
        { type: "move", point: { x: start.x + 32, y: start.y + 20 } },
        { type: "up", point: { x: start.x + 32, y: start.y + 20 } }
      ]);
      await until("the titlebar drag changes native window position", async () => {
        const [x, y] = window.getPosition();
        return Math.hypot(x - originX, y - originY) >= 12;
      });
    } finally {
      window.setPosition(originX, originY);
    }
  });

  if (process.platform !== "darwin") await step("native titlebar window controls", async () => {
    const titlebar = await panel("titlebar");
    const maximize = '.titlebar__controls button[aria-label="Maximize"]';
    const minimize = '.titlebar__controls button[aria-label="Minimize"]';
    for (const dismiss of ["Escape", "Cancel"]) {
      await click(await panelPoint(titlebar, ".titlebar__close"));
      await until("the close confirmation owns keyboard focus above the HUD", async () => !titlebar.getVisible() && await render(`
        document.hasFocus() && document.querySelector("dialog.close-confirm-backdrop[open]")?.contains(document.activeElement)
      `));
      if (dismiss === "Escape") await key("Escape");
      else {
        const cancel = await render<Rect>(`
          document.querySelector(".close-confirm-dialog .terminal-link-dialog__actions button").getBoundingClientRect().toJSON()
        `);
        await click(center(cancel));
      }
      await until(`${dismiss} dismisses the confirmation and returns focus to Close`, async () =>
        !await render("Boolean(document.querySelector('.close-confirm-dialog'))")
        && await titlebar.webContents.executeJavaScript("document.hasFocus() && document.activeElement.matches('.titlebar__close')"));
    }
    await click(await panelPoint(titlebar, maximize));
    try {
      await until("the titlebar button maximizes the native window", async () => window.isMaximized());
      await click(await panelPoint(titlebar, maximize));
      await until("the titlebar button restores the native window", async () => !window.isMaximized());
      const point = await panelPoint(titlebar, minimize);
      await input.route([{ type: "down", point }, { type: "up", point }]);
      await until("the titlebar button minimizes the native window", async () => window.isMinimized());
    } finally {
      if (window.isMinimized()) window.restore();
      if (window.isMaximized()) window.unmaximize();
      await focusWindow();
    }
  });

  await step("native HUD layers, panel bounds and page routing", async () => {
    await focusWindow();
    const { viewport, panels } = await alignPanels();
    const views = await Promise.all(HUD_PANELS.map(panel));
    const pageView = surface();
    assert.ok(pageView);
    const order = window.contentView.children;
    assert.ok(views.every((view) => order.indexOf(view) > order.indexOf(pageView.clip)), "native HUD did not stack over the page");
    assert.equal(window.getChildWindows().length, 0, "native HUD created an auxiliary BrowserWindow");

    const hints = views[HUD_PANELS.indexOf("shortcut-hints")];
    const hintPoint = await panelPoint(hints, "details.shortcut-hints > summary");
    const hintHeight = hints.getBounds().height;
    assert.ok(contains(viewport, hintPoint), "shortcut control must overlap the live page");
    await until("shortcut HUD visibly paints its native surface", async () => {
      const image = await hints.webContents.capturePage(undefined, { stayAwake: true, stayHidden: true });
      const { width, height } = image.getSize();
      const pixel = image.crop({ x: Math.floor(width / 2), y: Math.floor(height / 2), width: 1, height: 1 }).toBitmap();
      return pixel[3] > 0;
    });
    const beforeHintClick = await page();
    await click(hintPoint);
    await until("a native click opens the real shortcut HUD", () =>
      hints.webContents.executeJavaScript("document.querySelector('details.shortcut-hints').open"));
    await until("expanded shortcut content receives a taller native rectangle", async () =>
      hints.getBounds().height > hintHeight + 20);
    assert.equal((await page()).clicks, beforeHintClick.clicks, "HUD click leaked to the web page");
    assert.ok(live(), "expanded shortcut HUD hid the page");
    await click(await panelPoint(hints, "details.shortcut-hints > summary"));
    await until("shortcut HUD closes via a second native click", () =>
      hints.webContents.executeJavaScript("!document.querySelector('details.shortcut-hints').open"));

    const collapsed = panels["shortcut-hints"];
    assert.ok(collapsed);
    await until("the native shortcut view and owner slot return to their collapsed size", async () => {
      const slot = (await geometry()).panels["shortcut-hints"];
      return hints.getBounds().height === hintHeight && slot?.height === collapsed.height && slot.width === collapsed.width;
    });

    const settled = await alignPanels();
    const shortcuts = settled.panels["shortcut-hints"];
    assert.ok(shortcuts);
    const padding = { x: center(shortcuts).x, y: shortcuts.y + 2 };
    await click(padding);
    assert.equal((await page()).clicks, beforeHintClick.clicks, "blank HUD padding allowed a click through the panel");
    const rects = HUD_PANELS.flatMap((id) => settled.panels[id] ?? []).sort((a, b) => a.y - b.y);
    const top = rects[0];
    const next = rects[1];
    assert.ok(top && next && next.y > top.y + top.height + 2, "HUD needs a visible gap between two panels");
    const gap = {
      x: (Math.max(top.x, next.x) + Math.min(top.x + top.width, next.x + next.width)) / 2,
      y: (top.y + top.height + next.y) / 2
    };
    const exposed = { x: settled.viewport.x + settled.viewport.width / 3, y: gap.y };
    assert.ok(contains(settled.viewport, gap) && contains(settled.viewport, exposed), "gap and adjacent area must overlie the page");
    if (input.hit) {
      assert.equal(input.hit(gap), input.hit(exposed), "the native gap has a different hit target from the exposed page");
      assert.notEqual(input.hit(padding), input.hit(exposed), "HUD padding did not own its native input rectangle");
    }

    const expectPageClick = async (point: Point, name: string): Promise<void> => {
      const count = (await page()).clicks;
      await click(point);
      await until(name, async () => (await page()).clicks > count);
    };
    await expectPageClick(gap, "a native click between HUD panels reaches the page");
    await expectPageClick(exposed, "a native click adjacent to HUD reaches the page");
    await contents.executeJavaScript(`
      globalThis.hudSmokeWheels = 0;
      globalThis.hudSmokeScrolls = 0;
      document.addEventListener("scroll", () => { globalThis.hudSmokeScrolls++; }, { passive: true });
      globalThis.hudSmokeSettled = 0;
      document.addEventListener("wheel", () => {
        const wheel = ++globalThis.hudSmokeWheels;
        document.addEventListener("scrollend", () => { globalThis.hudSmokeSettled = wheel; }, { once: true });
      }, { capture: true, passive: true });
    `);
    const expectPageScroll = async (point: Point, name: string): Promise<void> => {
      await scroll(450);
      const baseline = (await page()).scrollY;
      assert.ok(Math.abs(baseline - 450) < 1, "wheel probe starts away from the scroll boundaries");
      const wheels = await contents.executeJavaScript("globalThis.hudSmokeWheels");
      await focusWindow();
      await input.route([{ type: "wheel", point, value: -120 }]);
      await until(name, async () => Math.abs((await page()).scrollY - baseline) > 5);
      await until("the page wheel finishes scrolling before the next probe", async () =>
        await contents.executeJavaScript("globalThis.hudSmokeSettled") > wheels);
    };
    await expectPageScroll(exposed, "a native wheel event next to HUD scrolls the live page");
    await expectPageScroll(gap, "a native wheel event in the HUD gap scrolls the live page");
    await hints.webContents.executeJavaScript(`
      globalThis.hudSmokeWheel = 0;
      document.addEventListener("wheel", () => { globalThis.hudSmokeWheel++; }, { capture: true });
    `);
    await scroll(450);
    const wheelState = () => contents.executeJavaScript(`({
      wheels: globalThis.hudSmokeWheels, scrolls: globalThis.hudSmokeScrolls, scrollY
    })`);
    const beforeHudWheel = await wheelState();
    await input.route([{ type: "wheel", point: hintPoint, value: -120 }]);
    await until("HUD receives its own native wheel", () => hints.webContents.executeJavaScript("globalThis.hudSmokeWheel > 0"));
    // HUD and page events run in separate renderers. Count transient scrolls as well as late wheels.
    await delay(250);
    assert.deepEqual(await wheelState(), beforeHudWheel, "wheel over HUD reached or scrolled the underlying page");

    await updateSettings({ shortcutHintsPlacement: "top-right" });
    await until("shortcut panel and native input move to the same new location", async () => {
      const rect = (await geometry()).panels["shortcut-hints"];
      return rect && !contains(rect, hintPoint)
        && Math.abs(hints.getBounds().y - rect.y * window.webContents.getZoomFactor()) < 1
        && (!input.hit || input.hit(hintPoint) === input.hit(exposed));
    });
    await expectPageClick(hintPoint, "moving HUD releases the former page point");
    await updateSettings({ shortcutHintsPlacement: "bottom-right" });
    await until("shortcut HUD returns before it is hidden", async () => {
      const rect = (await geometry()).panels["shortcut-hints"];
      return rect && contains(rect, hintPoint) && hints.getVisible()
        && (!input.hit || input.hit(hintPoint) !== input.hit(exposed));
    });
    await updateSettings({ showShortcutHints: false });
    await until("hidden shortcut HUD releases its native input rectangle", async () =>
      !hints.getVisible() && !(await geometry()).panels["shortcut-hints"]
      && (!input.hit || input.hit(hintPoint) === input.hit(exposed)));
    await expectPageClick(hintPoint, "hiding HUD restores the former page point");
    await updateSettings({ showShortcutHints: true });

    const restoredHints = await panel("shortcut-hints");
    await alignPanels();
    const beforeReserved = await geometry();
    const controlWheelPoint = await panelPoint(restoredHints, "details.shortcut-hints > summary");
    await focusWindow();
    await input.route([
      { type: "keyDown", key: "Control" },
      { type: "wheel", point: controlWheelPoint, value: -120 },
      { type: "keyUp", key: "Control" }
    ]);
    await until("reserved native wheel over HUD zooms the canvas", async () =>
      Math.abs((await geometry()).viewport.width - beforeReserved.viewport.width) > 2);
  });

  await step("dynamic agent history HUD follows placement and visibility", async () => {
    await updateSettings({ agentChatHistoryVisible: true, agentChatHistoryPlacement: "top-left" });
    const history = await panel("agent-chat-history");
    await until("history HUD paints real content", () =>
      history.webContents.executeJavaScript("Boolean(document.querySelector('.agent-chat-history'))"));
    const top = history.getBounds();
    await updateSettings({ agentChatHistoryPlacement: "bottom-left" });
    await until("the same history surface moves to bottom left", async () => history.getBounds().y > top.y + 100);
    await updateSettings({ agentChatHistoryVisible: false });
    await until("hiding history withdraws its native surface", async () => !history.getVisible()
      && !(await geometry()).panels["agent-chat-history"]);
  });

  await step("native HUD button and keyboard focus", async () => {
    await focusWindow();
    await alignPanels();
    const controls = await panel("controls");
    window.webContents.focus();
    const tabbable = `Array.from(document.querySelectorAll(
        'button:not([disabled]), a[href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), summary, [tabindex]'
      )).filter((element) => element.tabIndex >= 0 && !element.closest('[inert]')
        && element.getClientRects().length > 0 && getComputedStyle(element).visibility === "visible")`;
    const entryId = await render<HudPanel | null>(`(() => {
      const tabbable = ${tabbable};
      const panelIds = ${JSON.stringify(HUD_PANELS)};
      const index = tabbable.findIndex((item, i) => i > 0 && panelIds.includes(item.dataset.browserHudSlot)
        && !tabbable[i - 1].dataset.browserHudSlot);
      if (index < 1) return null;
      globalThis.hudSmokePrecedingControl = tabbable[index - 1];
      tabbable[index - 1].focus({ preventScroll: true });
      return document.activeElement === tabbable[index - 1] ? tabbable[index].dataset.browserHudSlot : null;
    })()`);
    assert.ok(entryId, "HUD needs an owner tab stop after a focusable owner control");
    const entry = await panel(entryId);
    await key("Tab");
    await until("native Tab enters HUD from the owner focus order", () => entry.webContents.executeJavaScript(
      "document.hasFocus() && document.activeElement !== document.body"
    ));
    await input.route([{ type: "keyDown", key: "Shift" }, { type: "key", key: "Tab" }, { type: "keyUp", key: "Shift" }]);
    await until("native Shift+Tab exits HUD back to the preceding owner control", () =>
      render("document.hasFocus() && document.activeElement === globalThis.hudSmokePrecedingControl"));

    const zoomOut = ".canvas-controls > button:nth-child(3)";
    const zoomIn = ".canvas-controls > button:nth-child(4)";
    const before = await geometry();
    await click(await panelPoint(controls, zoomOut));
    await until("native HUD zoom-out button changes canvas zoom", async () =>
      (await geometry()).viewport.width < before.viewport.width - 2);
    await until("clicked HUD button owns native key focus", () =>
      controls.webContents.executeJavaScript(`document.hasFocus() && document.activeElement.matches("${zoomOut}")`));
    await key("Tab");
    await until("native Tab reaches the next HUD control", () =>
      controls.webContents.executeJavaScript(`document.hasFocus() && document.activeElement.matches("${zoomIn}")`));
    const smaller = await geometry();
    await key("Enter");
    await until("native Enter activates the focused HUD button", async () =>
      (await geometry()).viewport.width > smaller.viewport.width + 2);

    await until("zooming retains keyboard focus on the HUD button", () =>
      controls.webContents.executeJavaScript(`document.hasFocus() && document.activeElement.matches("${zoomIn}")`));
    const nextPanel = await render<HudPanel | null>(`(() => {
      const stops = ${tabbable};
      const index = stops.findIndex((element) => element.dataset.browserHudSlot === "controls");
      if (index < 0) throw new Error("Missing controls tab stop");
      const next = stops[(index + 1) % stops.length];
      globalThis.hudSmokeNextControl = next;
      return next.dataset.browserHudSlot ?? null;
    })()`);
    const destination = nextPanel ? (await panel(nextPanel)).webContents : window.webContents;
    await key("Tab");
    await until("native Tab from the last control reaches the next tab stop", () =>
      destination.executeJavaScript(nextPanel
        ? `document.hasFocus() && document.activeElement === (${tabbable})[0]`
        : "document.hasFocus() && document.activeElement === globalThis.hudSmokeNextControl"));
  });

  await step("native minimap drag crosses its View boundary", async () => {
    await focusWindow();
    const initial = await alignPanels();
    const minimap = await panel("minimap");
    const start = await panelPoint(minimap, ".canvas-minimap__surface");
    const rect = initial.panels.minimap;
    assert.ok(rect);
    const end = { x: rect.x - 35, y: start.y };
    assert.ok(contains(initial.viewport, end), "map drag should end over the page outside the HUD");
    await minimap.webContents.executeJavaScript(`(() => {
      const map = document.querySelector(".canvas-minimap");
      const drag = globalThis.hudSmokeDrag = { down: false, outsideMove: false, outsideUp: false, moves: [] };
      map.addEventListener("pointerdown", () => { drag.down = true; });
      map.addEventListener("pointermove", (event) => {
        const captured = map.hasPointerCapture(event.pointerId);
        drag.moves.push({ x: event.clientX, buttons: event.buttons, captured });
        if (event.buttons && event.clientX < 0 && captured) drag.outsideMove = true;
      });
      map.addEventListener("pointerup", (event) => { drag.outsideUp = event.clientX < 0; });
    })()`);
    const before = await page();
    await focusWindow();
    await input.route([
      { type: "down", point: start },
      { type: "move", point: { x: rect.x + 5, y: start.y } },
      { type: "move", point: end },
      { type: "up", point: end }
    ]);
    await until("captured physical drag and release reach the minimap outside its bounds", () =>
      minimap.webContents.executeJavaScript(`(() => {
        const { down, outsideMove, outsideUp } = globalThis.hudSmokeDrag;
        return down && outsideMove && outsideUp;
      })()`)).catch(async (cause) => {
      const state = await minimap.webContents.executeJavaScript("globalThis.hudSmokeDrag");
      throw new Error("Minimap drag native events: " + JSON.stringify({ state, ownerKey: window.isFocused() }), { cause });
    });
    assert.ok(Math.abs((await geometry()).viewport.x - initial.viewport.x) > 10, "minimap drag did not navigate the canvas");
    assert.equal((await page()).clicks, before.clicks, "minimap drag clicked the exposed page");
    await alignPanels();
  });

  await step("remark editor stays above overlapping HUD panels", async () => {
    await alignPanels();
    const hints = await panel("shortcut-hints");
    await click(await panelPoint(hints, "details.shortcut-hints > summary"));
    await until("expanded shortcuts", async () => hints.getBounds().height > 65);
    // Place the material just beyond the page so only its popover covers the page.
    const file = join(app.getAppPath(), "README.md");
    const id = await render<string>(`(async () => {
      const scene = document.querySelector(".workspace__scene").getBoundingClientRect();
      const area = document.querySelector(".workspace").getBoundingClientRect();
      const result = await window.canvasTTY.materials.addPaths([${JSON.stringify(file)}], {
        x: (area.right - 2 - scene.x) / scene.width,
        y: (area.bottom - 32 - scene.y) / scene.height
      });
      return result.added[0];
    })()`);
    assert.ok(id, "fixture material was added");
    try {
      const trigger = JSON.stringify(`[data-material-id="${id}"] .material-card__actions button[aria-pressed]`);
      await until("material supports remarks", () => render(`Boolean(document.querySelector(${trigger}))`));
      await render(`document.querySelector(${trigger}).click()`);
      await until("whole material action", () => render("Boolean(document.querySelector('.material-remark-hint button'))"));
      await render("document.querySelector('.material-remark-hint button').click()");
      const editor = ".material-remark-editor textarea";
      await until("remark editor opens", () => render(`Boolean(document.querySelector("${editor}"))`));
      const field = await render<Rect>(`document.querySelector("${editor}").getBoundingClientRect().toJSON()`);
      const shortcuts = (await geometry()).panels["shortcut-hints"];
      assert.ok(shortcuts);
      const point = { x: center(shortcuts).x, y: center(field).y };
      assert.ok(contains(field, point) && contains(shortcuts, point), "textarea overlaps shortcuts");
      await until("overlapping shortcuts move behind the editor and the page shows a snapshot", async () =>
        !hints.getVisible() && !live() && await render(`
          Boolean(document.querySelector(".shortcut-hints[open]")) &&
          document.querySelector(".browser-card__freeze-frame")?.naturalWidth > 0
        `));
      await updateSettings({ shortcutHintsPlacement: "top-left" });
      await until("shortcuts outside the remark return to their native panel", async () =>
        hints.getVisible() && await hints.webContents.executeJavaScript("document.querySelector('.shortcut-hints')?.open"));
      await updateSettings({ shortcutHintsPlacement: "bottom-right" });
      await until("moving shortcuts back yields to the editor again", async () => !hints.getVisible());
      await render(`document.querySelector("${editor}").blur()`);
      await click(point);
      await key("a");
      await until("typing reaches the overlapping textarea", () => render(`
        document.activeElement === document.querySelector("${editor}") && document.activeElement.value.length === 1
      `));
      await key("Escape");
      await until("closing the editor restores the native shortcuts and live page", async () =>
        hints.getVisible() && live() && await hints.webContents.executeJavaScript("document.querySelector('.shortcut-hints')?.open"));
    } finally {
      await render(`window.canvasTTY.materials.remove(${JSON.stringify(id)})`);
    }
  });

  await step("explicit widget selection transfers native keyboard focus out of the HUD", async () => {
    await updateSettings({ attentionQueueVisible: true, attentionQueuePlacement: "top-left", hoverFocus: false });
    const browser = await render<AppSettings["browserCanvas"]>("window.canvasTTY.settings.get().then(s => s.browserCanvas)");
    assert.ok(browser);
    // Render a real terminal card with a pending approval without launching a shell or agent.
    const session: SessionMetadata = {
      id: "hud-focus", revision: 1, provider: "terminal", profile: "normal", title: "HUD focus",
      titleCustomized: false, cwd: app.getPath("userData"), role: "agent", status: "needs_approval",
      startedAt: Date.now(), exitCode: null, failureDetails: null,
      position: { x: browser.position.x - 930, y: browser.position.y }, size: { width: 840, height: 600 }
    };
    window.webContents.ipc.handle(IPC.terminalReadBuffer, (_event, id) => {
      assert.equal(id, session.id);
      return { buffer: "", outputOffset: 0 };
    });
    try {
      window.webContents.send(IPC.terminalSession, { session });
      const queue = await panel("attention-queue");
      for (const terminalEngine of ["ghostty", "xterm"] as const) {
        await updateSettings({ terminalEngine });
        const field = terminalEngine === "ghostty" ? ".ghostty-terminal__ime" : ".xterm-helper-textarea";
        const selector = JSON.stringify(`[data-session-id="${session.id}"] ${field}`);
        await until(`${terminalEngine} mounts in the test card`, () => render(`Boolean(document.querySelector(${selector}))`));
        for (const action of ["selecting", "reselecting"]) {
          await click(await panelPoint(queue, ".attention-queue__item"));
          await until(`${action} an attention item focuses ${terminalEngine}`, () =>
            render(`document.hasFocus() && document.activeElement?.matches(${selector})`));
        }
        await render(`
          globalThis.hudTerminalKey = false;
          document.addEventListener("keydown", event => {
            globalThis.hudTerminalKey = event.target.matches(${selector});
            event.preventDefault();
            event.stopImmediatePropagation();
          }, { capture: true, once: true })
        `);
        await key("a");
        await until(`the next native key reaches ${terminalEngine}`, () => render("globalThis.hudTerminalKey"));
      }
      const controls = (await panel("controls")).webContents;
      controls.focus();
      await controls.executeJavaScript("document.querySelector('.canvas-controls button').focus()");
      await until("directional navigation starts in the HUD", () =>
        controls.executeJavaScript("document.hasFocus() && document.activeElement.matches('button')"));
      controls.sendInputEvent({ type: "keyDown", keyCode: "Right", modifiers: ["alt"] });
      controls.sendInputEvent({ type: "keyUp", keyCode: "Right", modifiers: ["alt"] });
      await until("directional navigation focuses the live browser", async () => live() && contents.isFocused());
      await contents.executeJavaScript("document.addEventListener('keydown', () => { globalThis.hudPageKey = true; }, { once: true })");
      await key("a");
      await until("the next native key reaches the browser", () => contents.executeJavaScript("globalThis.hudPageKey"));
    } finally {
      window.webContents.send(IPC.terminalRemoved, { id: session.id });
      window.webContents.ipc.removeHandler(IPC.terminalReadBuffer);
    }
  });

  if (failures.length) throw new AggregateError(failures, "Browser HUD smoke failed");
  console.log("CANVASTTY_BROWSER_HUD_SMOKE_READY");
}

function center(rect: Rect): Point {
  return { x: rect.x + rect.width / 2, y: rect.y + rect.height / 2 };
}

function contains(rect: Rect, point: Point): boolean {
  return point.x > rect.x && point.y > rect.y && point.x < rect.x + rect.width && point.y < rect.y + rect.height;
}

async function until(expectation: string, check: () => Promise<unknown>): Promise<void> {
  let timer: NodeJS.Timeout | undefined;
  const deadline = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`HUD smoke expected: ${expectation}`)), 5_000);
  });
  try {
    while (!await Promise.race([check(), deadline])) {
      await Promise.race([delay(40), deadline]);
    }
  } finally {
    clearTimeout(timer);
  }
}
