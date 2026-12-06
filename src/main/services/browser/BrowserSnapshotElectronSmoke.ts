import assert from "node:assert/strict";
import { setTimeout as delay } from "node:timers/promises";
import { app, BrowserWindow, WebContentsView, webContents, type WebContents } from "electron";
import { IPC, type AppSettings } from "../../../shared/contracts.ts";
import type { BrowserService } from "../BrowserService.ts";
import { getBrowserCanvasHudPanels } from "./BrowserCanvasHud.ts";

type Rect = { x: number; y: number; width: number; height: number };
type Pixel = [number, number, number];
const BASE: Pixel = [142, 55, 172];
const COLORS: Pixel[] = [[24, 152, 96], [196, 58, 38], [29, 108, 197], [188, 138, 34], [40, 153, 145]];
const NOTE_EDITOR = '[data-sticky-note-id="snapshot-smoke-note"] .sticky-note-card__editor';

export async function runBrowserSnapshotElectronSmoke(service: BrowserService, origin: string): Promise<void> {
  const parsedOrigin = new URL(origin);
  if (parsedOrigin.protocol !== "http:" || parsedOrigin.hostname !== "127.0.0.1") {
    throw new Error("Browser snapshot smoke fixture must be an HTTP loopback origin.");
  }
  const url = `${parsedOrigin.origin}/`;
  const owner = BrowserWindow.getAllWindows().find((window) => !window.getParentWindow());
  assert.ok(owner, "snapshot smoke needs the canvas owner");
  const render = <T>(script: string): Promise<T> => owner.webContents.executeJavaScript(script);
  const updateSettings = async (patch: Partial<AppSettings>): Promise<AppSettings> => {
    const settings = await render<AppSettings>(`window.canvasTTY.settings.update(${JSON.stringify(patch)})`);
    owner.webContents.send(IPC.settingsChanged, settings);
    return settings;
  };
  const bounds = (selector: string): Promise<Rect | null> => render(`
    document.querySelector(${JSON.stringify(selector)})?.getBoundingClientRect().toJSON() ?? null
  `);
  const click = async (selector: string): Promise<void> => {
    const box = await bounds(selector);
    assert.ok(box && box.width > 0 && box.height > 0, `${selector} must have a visible area`);
    const zoom = owner.webContents.getZoomFactor();
    const point = { x: Math.round((box.x + box.width / 2) * zoom), y: Math.round((box.y + box.height / 2) * zoom) };
    owner.webContents.sendInputEvent({ ...point, type: "mouseDown", button: "left", clickCount: 1 });
    owner.webContents.sendInputEvent({ ...point, type: "mouseUp", button: "left", clickCount: 1 });
  };
  owner.show();
  app.focus({ steal: true });
  owner.focus();
  await until("the isolated canvas window is focused", () => owner.isFocused());
  await until("the Browser launcher is ready", () => render("Boolean(document.querySelector('.launcher-button--browser'))"));
  await updateSettings({ browserOverlapSnapshotFps: 30, focusActivation: "off" });
  await service.open(url);
  await render("document.querySelector('.launcher-button--browser').click(); void 0");
  await until("the Browser card is centered on the canvas", async () => {
    const [viewport, workspace] = await Promise.all([bounds(".browser-card__viewport"), bounds(".workspace")]);
    return viewport && workspace && Math.abs((viewport.x + viewport.width / 2) - (workspace.x + workspace.width / 2)) < 15;
  });
  const page = await until("the loopback fixture has finished loading in a real page WebContents", () =>
    webContents.getAllWebContents().find((contents) =>
      contents.getURL() === url && !contents.isLoadingMainFrame()
    )
  );
  const surface = () => {
    for (const clip of owner.contentView.children) {
      const view = clip.children.find((child) => child instanceof WebContentsView && child.webContents === page);
      if (!view) continue;
      const pageBounds = view.getBounds();
      const clipBounds = clip.getBounds();
      return { clip, pageBounds: { ...pageBounds, x: pageBounds.x + clipBounds.x, y: pageBounds.y + clipBounds.y } };
    }
    return null;
  };
  await until("the fixture is initially live", () => surface()?.clip.getVisible());
  await page.executeJavaScript(`(() => {
    document.documentElement.style.background = ${JSON.stringify(`rgb(${BASE.join(",")})`)};
    document.documentElement.style.color = "white";
    document.body.style.cssText = "margin:0;min-height:2400px;font:18px system-ui";
    document.body.innerHTML = '<div style="position:fixed;top:24px;left:28px"><label>Message <input id="snapshot-message"></label></div>'
      + '<div id="snapshot-tiny" style="position:fixed;bottom:5px;right:5px;width:12px;height:12px"></div>';
    document.querySelector('#snapshot-message').value = "original field";
    window.scrollTo(0, 400);
    globalThis.snapshotKeys = 0;
    addEventListener('keydown', () => { globalThis.snapshotKeys++; });
  })()`);
  const pageState = () => page.executeJavaScript(`({
    value: document.querySelector('#snapshot-message').value, scrollY, keys: globalThis.snapshotKeys
  })`) as Promise<{ value: string; scrollY: number; keys: number }>;
  const originalGeometry = surface()?.pageBounds;
  assert.ok(originalGeometry);
  const focusPage = (label: string) => until(label, () => {
    // BrowserService only forwards focus while the test window owns keyboard input.
    if (!owner.isFocused()) {
      app.focus({ steal: true });
      owner.focus();
    }
    service.focus();
    return page.isFocused();
  });
  await focusPage("the page owns key focus before overlap");
  const sendProbeKey = (target: WebContents, typeCharacter = false): void => {
    target.sendInputEvent({ type: "keyDown", keyCode: "Q" });
    if (typeCharacter) target.sendInputEvent({ type: "char", keyCode: "Q" });
    target.sendInputEvent({ type: "keyUp", keyCode: "Q" });
  };
  const beforeProbe = await pageState();
  sendProbeKey(page);
  await until("live page receives the probe keydown", async () => (await pageState()).keys === beforeProbe.keys + 1);
  const originalPage = await pageState();
  assert.ok(originalPage.scrollY > 0, "fixture starts at a nonzero scroll offset");

  const pageCapture = page.capturePage;
  const captureTimes: number[] = [];
  page.capturePage = (...args) => {
    captureTimes.push(performance.now());
    return pageCapture.apply(page, args);
  };
  const pixel = (): Promise<Pixel | null> => render(`(() => {
    const image = document.querySelector('.browser-card__viewport img.browser-card__freeze-frame');
    if (!image?.complete || image.naturalWidth === 0 || getComputedStyle(image).pointerEvents !== 'none') return null;
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 1;
    const ctx = canvas.getContext('2d');
    ctx.drawImage(image, Math.floor(image.naturalWidth * .8), Math.floor(image.naturalHeight * .7), 1, 1, 0, 0, 1, 1);
    return Array.from(ctx.getImageData(0, 0, 1, 1).data).slice(0, 3);
  })()`);
  const expectColor = (rgb: Pixel): Promise<unknown> => until(`the visible snapshot shows rgb(${rgb})`, async () => {
    const sample = await pixel();
    return sample?.every((value, index) => Math.abs(value - rgb[index]) <= 28);
  });
  const paintPage = (rgb: Pixel): Promise<void> => page.executeJavaScript(
    `document.documentElement.style.backgroundColor = ${JSON.stringify(`rgb(${rgb.join(", ")})`)}; void 0`
  );
  const snapshotSource = (): Promise<string | null> => render(`(() => {
    const image = document.querySelector('[data-browser-page-presentation="snapshot"] img.browser-card__freeze-frame');
    return image?.complete && image.naturalWidth > 0 && image.currentSrc === image.src ? image.currentSrc : null;
  })()`);
  try {
    // Native HUD coverage is exercised by --hud. Use an ordinary canvas card
    // here so the real overlap observer controls snapshot activation.
    const anchor = await render<{ x: number; y: number; width: number; height: number }>(`(() => {
      const card = document.querySelector('.browser-card');
      const viewport = card.querySelector('.browser-card__viewport');
      const rect = viewport.getBoundingClientRect();
      const cardRect = card.getBoundingClientRect();
      const matrix = new DOMMatrix(getComputedStyle(card).transform);
      const scene = new DOMMatrix(getComputedStyle(card.closest('.workspace__scene')).transform);
      return { x: matrix.m41 + (rect.left - cardRect.left) / scene.a - 8,
        y: matrix.m42 + (rect.top - cardRect.top) / scene.d - 8,
        width: rect.width / scene.a, height: rect.height / scene.d };
    })()`);
    const cover = async (fraction: number) => {
      await updateSettings({ stickyNotes: [{ id: "snapshot-cover", text: "Cover",
        position: { x: anchor.x, y: anchor.y },
        size: { width: Math.round(anchor.width * fraction) + 8, height: Math.ceil(anchor.height) + 16 }
      }] });
    };
    await cover(0.25);
    await until("partial card coverage displays a preview", snapshotSource);
    assert.equal(surface()?.clip.getVisible(), false);
    await cover(0.9);
    await until("a narrow exposed strip retains its preview", snapshotSource);
    await paintPage(COLORS[0]);
    await expectColor(COLORS[0]);
    await updateSettings({ browserOverlapSnapshotFps: 1 });
    const beforeSlowPolling = captureTimes.length;
    await until("the partial preview polls at 1 FPS", () => captureTimes.length >= beforeSlowPolling + 2);
    assert.ok(captureTimes.at(-1)! - captureTimes.at(-2)! >= 950, "observe a full polling interval before covering the page");
    await cover(1.02);
    await until("the ordinary card covers the page", () => render("document.querySelector('.browser-card__viewport').dataset.browserPagePresentation === 'covered'"))
      .catch(async (error: unknown) => {
        throw new Error(`Full coverage geometry: ${JSON.stringify(await Promise.all([
          bounds(".browser-card__viewport"), bounds('[data-sticky-note-id="snapshot-cover"]')
        ]))}`, { cause: error });
      });
    const beforeCover = captureTimes.length;
    await paintPage(BASE);
    await delay(1250);
    assert.equal(captureTimes.length, beforeCover, "a fully covered page must stop capturing past the 1 FPS deadline");
    await updateSettings({ browserOverlapSnapshotFps: 30, stickyNotes: [] });
    await until("removing the cover restores the native page", () => surface()?.clip.getVisible());
    assert.deepEqual(await pageState(), originalPage);
    service.focus();
    const pointer = { clientX: originalGeometry.x + 40, clientY: originalGeometry.y + 40 };
    const origins = process.platform === "darwin" ? ["canvas", "page"] : ["canvas"];
    for (const origin of origins) {
      if (origin === "page") {
        const bounds = owner.getContentBounds();
        const decision = service.decidePageWheel(page, {
          screenX: bounds.x + pointer.clientX, screenY: bounds.y + pointer.clientY,
          viewportWidth: originalGeometry.width, viewportHeight: originalGeometry.height,
          deltaX: 0, deltaY: 5, deltaMode: 0, ctrlKey: true, metaKey: false
        });
        assert.equal(decision.owner, "canvas");
      }
      const hold = setInterval(() => service.beginRendererWheelSequence(pointer), 60);
      try {
        service.beginRendererWheelSequence(pointer);
        await until(origin + " gesture shows a snapshot", snapshotSource);
        assert.equal(surface()?.clip.getVisible(), false, "the native page must not paint over the preview");
        await paintPage(COLORS[0]);
        await expectColor(COLORS[0]);
        const width = await render<number>("document.querySelector('.browser-card__freeze-frame').naturalWidth");
        assert.ok(width >= originalGeometry.width, "gesture preview needs the full page, not the wheel receiver");
        await paintPage(BASE);
        await expectColor(BASE);
      } finally {
        clearInterval(hold);
      }
      await until("the native page returns after the gesture", () => surface()?.clip.getVisible());
    }

    await click(".browser-card__downloads");
    await until("downloads panel shows a snapshot", snapshotSource);
    await paintPage(COLORS[1]);
    await expectColor(COLORS[1]);
    await paintPage(BASE);
    await expectColor(BASE);
    await render("document.querySelector('.browser-card__downloads').click()");
    await until("closing downloads restores the page", () => surface()?.clip.getVisible());
    await focusPage("page focus is restored before overlap");

    const position = await render<{ x: number; y: number }>(`(() => {
      const card = document.querySelector('.browser-card');
      const matrix = new DOMMatrix(getComputedStyle(card).transform);
      return { x: matrix.m41 + 115, y: matrix.m42 + 180 };
    })()`);
    await updateSettings({ stickyNotes: [{ id: "snapshot-smoke-note", text: "Overlay: ", position, size: { width: 260, height: 160 } }] });
    await until("an ordinary card partially overlaps the browser", async () => {
      const [note, viewport] = await Promise.all([bounds(".sticky-note-card"), bounds(".browser-card__viewport")]);
      return note && viewport && note.x > viewport.x && note.y > viewport.y
        && note.x + note.width < viewport.x + viewport.width && note.y + note.height < viewport.y + viewport.height;
    });
    await until("the hidden native page releases focus", () => !surface()?.clip.getVisible() && !page.isFocused());
    await expectColor(BASE);

    const quietStarted = performance.now();
    let tint = false;
    while (performance.now() - quietStarted < 12700) {
      await page.executeJavaScript(`document.querySelector('#snapshot-tiny').style.background = '${tint ? "white" : "black"}'`);
      tint = !tint;
      await delay(350);
    }
    const quietSamples = captureTimes.filter((time) => time >= quietStarted + 10200).length;
    assert.ok(quietSamples >= 1 && quietSamples <= 4, `quiet overlap should slow near 1 FPS, got ${quietSamples} captures after settling`);

    // Exercise sustained, spatially varied motion while keeping the sampled pixel a solid color.
    await page.executeJavaScript(`
      document.body.insertAdjacentHTML("beforeend", '<div id="motion"></div>');
      const motion = document.querySelector("#motion");
      motion.style.cssText = "position:fixed;inset:0 30% 0 0;pointer-events:none;background:repeating-linear-gradient(90deg,#135 0,#fc7 60px,#135 120px)";
      motion.animate([{backgroundPositionX:"0px"},{backgroundPositionX:"120px"}],{duration:850,iterations:Infinity});
    `);
    const observations: number[] = [];
    for (const rgb of COLORS) {
      await paintPage(rgb);
      await expectColor(rgb);
      observations.push(performance.now());
    }
    const motionTailMs = observations[4] - observations[2];
    assert.ok(motionTailMs < 1600, `successive major paints should resume a faster cadence, took ${Math.round(motionTailMs)} ms`);

    const staticSettings = await updateSettings({ browserOverlapSnapshotFps: 0 });
    assert.equal(staticSettings.browserOverlapSnapshotFps, 0);
    const staticCaptureStart = captureTimes.length;
    const staticSource = await until("the retained 0 FPS snapshot is decoded", snapshotSource);
    for (const rgb of [...COLORS.slice(0, 3), BASE]) {
      await paintPage(rgb);
      await delay(600);
      assert.ok(await snapshotSource() === staticSource, "0 FPS must keep the same valid snapshot during page motion");
      assert.equal(surface()?.clip.getVisible(), false, "the browser became visible through the overlapping card at 0 FPS");
    }
    const staticCaptures = captureTimes.length - staticCaptureStart;
    assert.equal(staticCaptures, 0, "0 FPS must stop periodic captures during page motion");

    owner.webContents.focus();
    await click(NOTE_EDITOR);
    await until("the ordinary note receives editor focus", () => render(`document.activeElement?.matches(${JSON.stringify(NOTE_EDITOR)})`));
    sendProbeKey(owner.webContents, true);
    await until("the ordinary note receives the typed key", () => render(`document.querySelector(${JSON.stringify(NOTE_EDITOR)}).value.includes('Q')`));
    assert.equal((await pageState()).keys, originalPage.keys, "the hidden tab received the editor key");

    await click(".browser-card__header");
    await until("raising the browser restores its native page", async () => surface()?.clip.getVisible()
      && await render("document.querySelector('.browser-card__viewport').dataset.browserPagePresentation === 'live'"));
    assert.deepEqual(surface()?.pageBounds, originalGeometry, "restoring the page moves or resizes it");
    assert.deepEqual(await pageState(), originalPage, "restoring the page reset its form, scroll, or received input");
    assert.equal(await page.executeJavaScript("getComputedStyle(document.documentElement).backgroundColor"),
      `rgb(${BASE.join(", ")})`, "the live page lost the document changes made during static overlap");
    assert.equal(page.isDestroyed(), false);
    await updateSettings({ browserOverlapSnapshotFps: 30, stickyNotes: [] });
    const control = await until("the native zoom controls are loaded", async () => {
      for (const { view } of getBrowserCanvasHudPanels(owner)) {
        if (await view.webContents.executeJavaScript("document.documentElement.dataset.browserHudPanel === 'controls'")) {
          return view.webContents;
        }
      }
      return null;
    });
    const zoom = (direction: "in" | "out") => control.executeJavaScript(`
      document.querySelector('.canvas-controls button:has(.ui-icon--zoom-${direction})').click()
    `);
    for (let i = 0; i < 5; i++) {
      await zoom("out");
      await delay(180);
    }
    await until("zooming out shows the overview", () => render("Boolean(document.querySelector('.browser-card--summary'))"));
    const beforeOverview = captureTimes.length;
    await paintPage(COLORS[0]);
    await delay(1200);
    assert.equal(captureTimes.length, beforeOverview, "the title and URL overview must not capture the page");
    for (let i = 0; i < 5; i++) {
      await zoom("in");
      await delay(180);
    }
    await until("zooming back restores the native page", () => surface()?.clip.getVisible());
    console.log("CANVASTTY_BROWSER_SNAPSHOT_SMOKE_READY", JSON.stringify({
      quietSamples, motionTailMs: Math.round(motionTailMs), staticCaptures
    }));
  } finally {
    if (!page.isDestroyed()) page.capturePage = pageCapture;
  }
}

async function until<T>(label: string, predicate: () => T | Promise<T>): Promise<NonNullable<T>> {
  const deadline = Date.now() + 4500;
  do {
    const result = await predicate();
    if (result) return result;
    await delay(35);
  } while (Date.now() < deadline);
  throw new Error(`Snapshot smoke expected ${label}`);
}
