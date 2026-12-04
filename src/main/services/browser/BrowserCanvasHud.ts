import { randomUUID } from "node:crypto";
import type { BrowserWindow, Rectangle, WebContents, WebContentsView } from "electron";
import {
  BROWSER_CANVAS_HUD_PANEL_IDS,
  LOCAL_BROWSER_CANVAS_HUD_PANEL_IDS,
  canvasTitlebarHeight,
  isDuoHudPanel,
  isLocalBrowserCanvasHudPanel,
  type BrowserCanvasHudPanelId
} from "../../../shared/browserCanvasHud.ts";
import { IPC, type Point, type Size } from "../../../shared/contracts.ts";

interface BrowserCanvasHudOptions {
  createView(contents: WebContents): WebContentsView;
  attachInput(contents: WebContents): void;
}

export interface BrowserCanvasHudSurface {
  readonly view: WebContentsView;
  readonly bounds: Readonly<Rectangle>;
  /** Position of the visible upper-left corner within the full native view, in owner DIPs. */
  readonly offset: Readonly<Point>;
}

export interface BrowserCanvasTitlebarState {
  readonly bounds: Readonly<Rectangle>;
  readonly ready: boolean;
}

const hudByOwner = new WeakMap<BrowserWindow, BrowserCanvasHud>();

export function installBrowserCanvasHud(owner: BrowserWindow, options: BrowserCanvasHudOptions): void {
  hudByOwner.set(owner, new BrowserCanvasHud(owner, options));
}

export function requestBrowserCanvasHudWindow(owner: BrowserWindow, panelId: unknown): string | null {
  return hudByOwner.get(owner)?.requestWindow(panelId) ?? null;
}

export function setBrowserCanvasHudLayout(owner: BrowserWindow, layout: unknown, zoom: number): void {
  hudByOwner.get(owner)?.setLayout(layout, zoom);
}

export function focusBrowserCanvasHudPanel(owner: BrowserWindow, panelId: unknown): boolean {
  return hudByOwner.get(owner)?.focus(panelId) ?? false;
}

export function syncBrowserCanvasHud(owner: BrowserWindow, clip: Rectangle | null): void {
  hudByOwner.get(owner)?.setBrowserClip(clip);
}

export function browserCanvasHudOverlaps(owner: BrowserWindow): boolean {
  return hudByOwner.get(owner)?.overlapsBrowser() ?? false;
}

export function browserCanvasHudOwnsInput(owner: BrowserWindow, point: Point): boolean {
  return hudByOwner.get(owner)?.ownsInput(point) ?? false;
}

export function observeBrowserCanvasHudBounds(owner: BrowserWindow, listener: () => void): (() => void) | null {
  return hudByOwner.get(owner)?.observeBounds(listener) ?? null;
}

export function getBrowserCanvasHudPanels(owner: BrowserWindow): readonly BrowserCanvasHudSurface[] {
  return hudByOwner.get(owner)?.visibleSurfaces() ?? [];
}

export function getBrowserCanvasDuoFooterBounds(owner: BrowserWindow, ownerSize?: Size): Readonly<Rectangle> | null {
  return hudByOwner.get(owner)?.duoFooterBounds(ownerSize) ?? null;
}

export function browserCanvasDuoHudOwnsInput(owner: BrowserWindow, point: Point): boolean {
  return hudByOwner.get(owner)?.ownsInput(point, true) ?? false;
}

export function browserCanvasHudHasFocus(owner: BrowserWindow): boolean {
  return hudByOwner.get(owner)?.hasFocus() ?? false;
}

export function browserCanvasDuoHudHasFocus(owner: BrowserWindow): boolean {
  return hudByOwner.get(owner)?.hasFocus(true) ?? false;
}

export function getBrowserCanvasTitlebarState(owner: BrowserWindow, ownerSize?: Size): BrowserCanvasTitlebarState | null {
  const hud = hudByOwner.get(owner);
  if (hud) return hud.titlebarState(ownerSize);
  const bounds = titlebarBounds(owner, ownerSize);
  return bounds && { bounds, ready: false };
}

function titlebarBounds(owner: BrowserWindow, ownerSize?: Size): Rectangle | null {
  const macOS = process.platform === "darwin";
  if (owner.isDestroyed()) return null;
  const cssHeight = canvasTitlebarHeight(macOS, macOS && owner.isFullScreen());
  if (!cssHeight) return null;
  const { width, height } = ownerSize ?? owner.getContentBounds();
  const zoom = owner.webContents.isDestroyed() ? 1 : owner.webContents.getZoomFactor();
  return { x: 0, y: 0, width, height: Math.min(height, Math.ceil(cssHeight * zoom)) };
}

function sameBounds(a: Readonly<Rectangle>, b: Readonly<Rectangle>): boolean {
  return a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height;
}

function sameTitlebarState(a: BrowserCanvasTitlebarState | null, b: BrowserCanvasTitlebarState | null): boolean {
  return a === b || (a !== null && b !== null && a.ready === b.ready && sameBounds(a.bounds, b.bounds));
}

function isPanelId(id: unknown): id is BrowserCanvasHudPanelId {
  return BROWSER_CANVAS_HUD_PANEL_IDS.some((candidate) => candidate === id);
}

function hudRectsOverlap(a: Rectangle, b: Rectangle): boolean {
  return a.x < b.x + b.width && b.x < a.x + a.width
    && a.y < b.y + b.height && b.y < a.y + a.height;
}

function normalizeHudLayout(value: unknown, zoom: number): Map<BrowserCanvasHudPanelId, Rectangle> | null {
  if (!Array.isArray(value) || value.length > BROWSER_CANVAS_HUD_PANEL_IDS.length
    || !Number.isFinite(zoom) || zoom <= 0) return null;
  const layout = new Map<BrowserCanvasHudPanelId, Rectangle>();
  for (const entry of value) {
    if (!entry || typeof entry !== "object") return null;
    const { id, x, y, width, height } = entry as Record<string, unknown>;
    if (!isPanelId(id) || layout.has(id)) return null;
    if (typeof x !== "number" || typeof y !== "number" || typeof width !== "number" || typeof height !== "number"
      || width <= 0 || height <= 0) return null;
    const left = Math.round(x * zoom);
    const top = id === "duo-footer" ? Math.floor(y * zoom) : Math.round(y * zoom);
    const right = Math.round((x + width) * zoom);
    const bottom = Math.round((y + height) * zoom);
    const nativeWidth = right - left;
    const nativeHeight = bottom - top;
    if (![left, top, right, bottom, nativeWidth, nativeHeight].every(
      (value) => Number.isInteger(value) && value >= -0x80000000 && value <= 0x7fffffff
    )) return null;
    layout.set(id, { x: left, y: top, width: nativeWidth, height: nativeHeight });
  }
  return layout;
}

function clipToOwner(bounds: Rectangle, size: Size): Rectangle | null {
  const x = Math.max(0, bounds.x);
  const y = Math.max(0, bounds.y);
  const right = Math.min(size.width, bounds.x + bounds.width);
  const bottom = Math.min(size.height, bounds.y + bounds.height);
  return right > x && bottom > y ? { x, y, width: right - x, height: bottom - y } : null;
}

function normalizeDuoFooter(layout: Rectangle | undefined, size: Size): Rectangle | null {
  if (!layout || layout.y < 0 || layout.y >= size.height || Math.abs(layout.x) > 1
    || Math.abs(layout.x + layout.width - size.width) > 1
    || Math.abs(layout.y + layout.height - size.height) > 1) return null;
  return { x: 0, y: layout.y, width: size.width, height: size.height - layout.y };
}

class BrowserCanvasHud {
  private readonly owner: BrowserWindow;
  private readonly panels = new Map<BrowserCanvasHudPanelId, WebContentsView>();
  private readonly pendingNames = new Map<BrowserCanvasHudPanelId, string>();
  private layout = new Map<BrowserCanvasHudPanelId, Rectangle>();
  private visiblePanels = new Map<BrowserCanvasHudPanelId, BrowserCanvasHudSurface>();
  private readonly boundsListeners = new Set<() => void>();
  private browserClip: Rectangle | null = null;
  private publishedTitlebar: BrowserCanvasTitlebarState | null = null;
  private zoom = 1;

  constructor(owner: BrowserWindow, options: BrowserCanvasHudOptions) {
    this.owner = owner;
    owner.webContents.setWindowOpenHandler(({ url, frameName }) => {
      if (url !== "about:blank") return { action: "deny" };
      const entry = [...this.pendingNames].find(([, name]) => name === frameName);
      if (!entry) return { action: "deny" };
      const [id] = entry;
      this.pendingNames.delete(id);
      return {
        action: "allow",
        overrideBrowserWindowOptions: { show: false },
        createWindow: (windowOptions) => {
          // Electron has already allocated the same-origin guest; adopting it preserves the opener's DOM access.
          const contents = (windowOptions as typeof windowOptions & { webContents?: WebContents }).webContents;
          if (!contents) throw new Error("Electron did not provide the HUD panel's WebContents.");
          this.mountPanel(id, contents, options);
          return contents;
        }
      };
    });
    owner.webContents.on("did-start-navigation", (_event, _url, isInPlace, isMainFrame) => {
      if (isMainFrame && !isInPlace) this.reset();
    });
    owner.webContents.on("render-process-gone", () => this.reset());
    const updateLayout = (): void => this.applyLayout();
    owner.on("resize", updateLayout);
    owner.on("enter-full-screen", updateLayout);
    owner.on("leave-full-screen", updateLayout);
    const updateVisibility = (): void => this.notifyBoundsChanged();
    owner.on("show", updateVisibility);
    owner.on("hide", updateVisibility);
    owner.on("restore", updateVisibility);
    owner.on("minimize", updateVisibility);
    owner.once("closed", () => this.reset());
  }

  requestWindow(panelId: unknown): string | null {
    if (!isPanelId(panelId)) return null;
    const pending = this.pendingNames.get(panelId);
    if (pending) return pending;
    const name = `canvastty-canvas-hud-${randomUUID()}`;
    this.pendingNames.set(panelId, name);
    return name;
  }

  setLayout(value: unknown, zoom: number): void {
    const layout = normalizeHudLayout(value, zoom);
    if (!layout) return;
    this.layout = layout;
    this.zoom = zoom;
    this.applyLayout();
  }

  focus(panelId: unknown): boolean {
    if (!this.isOwnerVisible() || !this.owner.isFocused()) return false;
    if (panelId !== null && !isPanelId(panelId)) return false;
    const contents = panelId === null ? this.owner.webContents : this.visiblePanels.get(panelId)?.view.webContents;
    if (!contents || contents.isDestroyed()) return false;
    contents.focus();
    return true;
  }

  setBrowserClip(clip: Rectangle | null): void {
    this.browserClip = clip;
    this.raiseVisiblePanels();
  }

  titlebarState(ownerSize?: Size): BrowserCanvasTitlebarState | null {
    const bounds = titlebarBounds(this.owner, ownerSize);
    if (!bounds) return null;
    const surface = this.visiblePanels.get("titlebar");
    const ready = surface !== undefined && sameBounds(surface.bounds, bounds)
      && this.isOwnerVisible() && surface.view.webContents?.isDestroyed() === false;
    return { bounds, ready };
  }

  overlapsBrowser(): boolean {
    const clip = this.browserClip;
    if (!clip || !this.isOwnerVisible()) return false;
    for (const [id, { bounds }] of this.visiblePanels) {
      if (!isLocalBrowserCanvasHudPanel(id) && hudRectsOverlap(clip, bounds)) return true;
    }
    return false;
  }

  ownsInput(point: Point, localOnly = false): boolean {
    if (!this.isOwnerVisible()) return false;
    for (const [id, { view, bounds }] of this.visiblePanels) {
      if (localOnly && !isLocalBrowserCanvasHudPanel(id)) continue;
      if (point.x >= bounds.x && point.x < bounds.x + bounds.width
        && point.y >= bounds.y && point.y < bounds.y + bounds.height
        && view.getVisible() && view.webContents?.isDestroyed() === false) return true;
    }
    return false;
  }

  observeBounds(listener: () => void): () => void {
    this.boundsListeners.add(listener);
    return () => { this.boundsListeners.delete(listener); };
  }

  visibleSurfaces(): readonly BrowserCanvasHudSurface[] {
    if (!this.isOwnerVisible()) return [];
    const surfaces: BrowserCanvasHudSurface[] = [];
    for (const [id, surface] of this.visiblePanels) {
      if (!isLocalBrowserCanvasHudPanel(id) && surface.view.getVisible() && surface.view.webContents?.isDestroyed() === false) {
        surfaces.push(surface);
      }
    }
    return surfaces;
  }

  duoFooterBounds(ownerSize?: Size): Readonly<Rectangle> | null {
    const surface = this.visiblePanels.get("duo-footer");
    if (!surface || !this.isOwnerVisible() || !surface.view.getVisible() || surface.view.webContents?.isDestroyed() !== false) return null;
    const bounds = this.measuredFooterBounds(ownerSize ?? this.owner.getContentBounds());
    return bounds && sameBounds(bounds, surface.bounds) ? surface.bounds : null;
  }

  hasFocus(localOnly = false): boolean {
    for (const [id, { view }] of this.visiblePanels) {
      if (localOnly && !isLocalBrowserCanvasHudPanel(id)) continue;
      if (view.webContents?.isDestroyed() === false && view.webContents.isFocused()) return true;
    }
    return false;
  }

  private measuredFooterBounds(ownerSize: Size): Rectangle | null {
    if (this.owner.webContents.isDestroyed() || this.owner.webContents.getZoomFactor() !== this.zoom) return null;
    return normalizeDuoFooter(this.layout.get("duo-footer"), ownerSize);
  }

  private isOwnerVisible(): boolean {
    return !this.owner.isDestroyed() && this.owner.isVisible() && !this.owner.isMinimized();
  }

  private mountPanel(id: BrowserCanvasHudPanelId, contents: WebContents, options: BrowserCanvasHudOptions): void {
    const previous = this.panels.get(id);
    if (previous) this.detachPanel(id, previous, true);
    this.layout.delete(id);
    const view = options.createView(contents);
    this.panels.set(id, view);
    view.setBackgroundColor(id === "titlebar" || id === "duo-footer" ? "#292a35" : "#00000000");
    view.setVisible(false);
    contents.setWindowOpenHandler(() => ({ action: "deny" }));
    contents.on("will-frame-navigate", (event) => event.preventDefault());
    contents.on("will-redirect", (event) => event.preventDefault());
    contents.on("will-attach-webview", (event) => event.preventDefault());
    contents.once("render-process-gone", () => this.panelClosed(id, view, true));
    contents.once("destroyed", () => this.panelClosed(id, view, false));
    options.attachInput(contents);
    this.owner.contentView.addChildView(view);
    this.raiseVisiblePanels();
  }

  private panelClosed(id: BrowserCanvasHudPanelId, view: WebContentsView, close: boolean): void {
    if (this.panels.get(id) !== view) return;
    this.detachPanel(id, view, close);
    if (this.owner.isDestroyed()) return;
    const contents = this.owner.webContents;
    if (!contents.isDestroyed() && contents.mainFrame?.isDestroyed() === false) {
      contents.send(IPC.browserHudPanelClosed, id);
    }
  }

  private detachPanel(id: BrowserCanvasHudPanelId, view: WebContentsView, close: boolean): void {
    if (this.panels.get(id) !== view) return;
    this.panels.delete(id);
    const removed = this.visiblePanels.delete(id);
    const removesEdgeCover = removed && (id === "titlebar" || id === "duo-footer");
    // BrowserService can hide an exposed AppKit page while the native strip still covers it.
    if (removesEdgeCover) this.notifyBoundsChanged(true);
    const contents = view.webContents;
    if (!this.owner.isDestroyed()) {
      if (contents?.isDestroyed() === false && contents.isFocused()) this.focus(null);
      this.owner.contentView.removeChildView(view);
    }
    if (close && contents?.isDestroyed() === false) contents.close({ waitForBeforeUnload: false });
    if (!removesEdgeCover) this.notifyBoundsChanged(removed);
  }

  private reset(): void {
    this.browserClip = null;
    this.layout.clear();
    this.pendingNames.clear();
    for (const [id, view] of this.panels) this.detachPanel(id, view, true);
    this.notifyBoundsChanged();
  }

  private applyLayout(): void {
    if (this.owner.isDestroyed()) return;
    const ownerSize = this.owner.getContentBounds();
    const footerBounds = this.measuredFooterBounds(ownerSize);
    const previous = this.visiblePanels;
    const previousFooter = previous.get("duo-footer");
    if (previousFooter && (!footerBounds || !sameBounds(footerBounds, previousFooter.bounds))) {
      previous.delete("duo-footer");
      this.notifyBoundsChanged(true, ownerSize);
    }
    this.visiblePanels = new Map();
    for (const [id, layout] of this.layout) {
      const view = this.panels.get(id);
      if (!view || view.webContents.isDestroyed()) continue;
      if (isDuoHudPanel(id) && !footerBounds) continue;
      let nativeBounds: Rectangle | null = layout;
      if (id === "titlebar") nativeBounds = titlebarBounds(this.owner, ownerSize);
      else if (id === "duo-footer") nativeBounds = footerBounds;
      const bounds = nativeBounds && clipToOwner(nativeBounds, ownerSize);
      if (!nativeBounds || !bounds) continue;
      // The window clips overhang. Preserve the document's full size and origin so anchored
      // controls do not move as the panel approaches an owner edge.
      const zoom = id === "titlebar" ? this.owner.webContents.getZoomFactor() : this.zoom;
      if (view.webContents.getZoomFactor() !== zoom) view.webContents.setZoomFactor(zoom);
      if (!sameBounds(view.getBounds(), nativeBounds)) view.setBounds(nativeBounds);
      if (!view.getVisible()) view.setVisible(true);
      this.visiblePanels.set(id, { view, bounds, offset: { x: bounds.x - nativeBounds.x, y: bounds.y - nativeBounds.y } });
    }
    if (!this.visiblePanels.has("titlebar") && previous.delete("titlebar")) {
      this.notifyBoundsChanged(true, ownerSize);
    }
    for (const [id, view] of this.panels) {
      if (this.visiblePanels.has(id) || view.webContents.isDestroyed() || !view.getVisible()) continue;
      if (view.webContents.isFocused()) this.focus(null);
      view.setVisible(false);
    }
    this.raiseVisiblePanels();
    const panelsChanged = previous.size !== this.visiblePanels.size || [...this.visiblePanels].some(([id, { bounds }]) => {
      const old = previous.get(id)?.bounds;
      return !old || !sameBounds(old, bounds);
    });
    this.notifyBoundsChanged(panelsChanged, ownerSize);
  }

  private notifyBoundsChanged(panelsChanged = false, ownerSize?: Size): void {
    const titlebar = this.titlebarState(ownerSize);
    const titlebarChanged = !sameTitlebarState(this.publishedTitlebar, titlebar);
    this.publishedTitlebar = titlebar;
    if (panelsChanged || titlebarChanged) {
      for (const listener of this.boundsListeners) listener();
    }
  }

  private raiseVisiblePanels(): void {
    if (this.visiblePanels.size === 0 || this.owner.isDestroyed()) return;
    const contentView = this.owner.contentView;
    const ordered: WebContentsView[] = [];
    for (const [id, { view }] of this.visiblePanels) {
      if (!isLocalBrowserCanvasHudPanel(id)) ordered.push(view);
    }
    for (const id of LOCAL_BROWSER_CANVAS_HUD_PANEL_IDS) {
      const surface = this.visiblePanels.get(id);
      if (surface) ordered.push(surface.view);
    }
    const children = contentView.children;
    const first = children.length - ordered.length;
    if (ordered.every((view, index) => children[first + index] === view)) return;
    for (const view of ordered) contentView.addChildView(view);
  }
}
