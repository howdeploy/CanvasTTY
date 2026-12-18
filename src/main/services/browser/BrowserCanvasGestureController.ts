import type { BrowserWindow, WebContents, WebContentsView } from "electron";
import type {
  BrowserCanvasFreezeFrameEvent,
  BrowserCanvasFreezeFrameIdentity,
  BrowserOverlapSnapshotFps,
  BrowserCanvasWheelEvent,
  BrowserViewportBounds,
  CanvasWheelCaptureMode,
  Point,
  Size
} from "../../../shared/contracts.ts";
import {
  BROWSER_CANVAS_WHEEL_IDLE_MS,
  BrowserCanvasFreezeFrameStore,
  BrowserCanvasWheelSequence,
  browserCanvasNativeWheelSinkLayout,
  createBrowserCanvasNativeWheelSink,
  encodeBrowserCanvasFreezeFrame,
  sameBrowserCanvasFrameViewport,
  type BrowserCanvasNativeWheelSink,
  type BrowserCanvasNativeWheelSinkLayout,
  type BrowserCanvasRectangle
} from "./BrowserCanvasFreeze.ts";
import { sampleSnapshot, SnapshotCadence, type SnapshotRegion } from "./BrowserSnapshotMotion.ts";
import type { NativeWheelEvent } from "./BrowserHistoryGestureMonitor.ts";
import type { BrowserCanvasSinkViewportController } from "./BrowserCanvasSinkViewport.ts";
import {
  BrowserPageWheelSequence,
  browserPageWheelClientPoint,
  browserWheelOwner,
  clampDelta,
  toCanvasPageWheelInput,
  type BrowserWheelDecision
} from "./BrowserCanvasWheel.ts";

const SNAPSHOT_BURST_MS = 220;
const SNAPSHOT_IDLE_MS = 350;
const MAX_WATCH_RETRY_MS = 8000;
const SUBSCRIPTION_START_TIMEOUT_MS = 1200;

interface SnapshotWatch {
  contents: WebContents;
  pending?: "immediate" | "paced";
  lastPaint?: number;
  wake?: NodeJS.Immediate;
  timeout?: NodeJS.Timeout;
}

export interface BrowserCanvasGestureTab {
  id: string;
  documentRevision: number;
  loading: boolean;
  view: WebContentsView;
  canvasSinkViewport: BrowserCanvasSinkViewportController;
}

export interface BrowserCanvasGestureHost {
  getOwner(): BrowserWindow | null;
  getViewport(): BrowserViewportBounds;
  getActiveTab(): BrowserCanvasGestureTab | null;
  getTab(tabId: string): BrowserCanvasGestureTab | undefined;
  isVisible(): boolean;
  isDisposed(): boolean;
  getOverrideState(): { wheelActive: boolean; navigationActive: boolean };
  getCursorScreenPoint(): Point;
  hudOwnsPoint(point: Point): boolean;
  requestSurfaceSync(): void;
  canRelayNativeWheel?(): boolean;
  beforeSequenceEnd(): void;
  shouldDeferIdleEnd(): boolean;
  sendWheel(payload: BrowserCanvasWheelEvent): void;
  sendFreezeFrame(payload: BrowserCanvasFreezeFrameEvent): void;
}

export type BrowserCanvasSurfaceDecision =
  | { kind: "normal" }
  | { kind: "frozen" }
  | { kind: "sink"; layout: BrowserCanvasNativeWheelSinkLayout };

export class BrowserCanvasGestureController {
  private readonly host: BrowserCanvasGestureHost;
  private readonly now: () => number;
  private readonly pageSequence = new BrowserPageWheelSequence();
  private readonly ownerSequence = new BrowserCanvasWheelSequence();
  private readonly frameStore = new BrowserCanvasFreezeFrameStore();
  private captureMode: CanvasWheelCaptureMode;
  private inputFocused = false;
  private historySwipeGeneration = 0;
  private historySwipeBlockedUntil = 0;
  private browserWheelPoint: { tabId: string; point: Point; observedAt: number } | null = null;
  private sequenceTimer: NodeJS.Timeout | null = null;
  private capturePromise: Promise<void> | null = null;
  private captureQueued = false;
  private captureAfterSequence = false;
  private snapshotRegion: SnapshotRegion | null = null;
  private snapshotTimer?: NodeJS.Timeout;
  private snapshotCadence: SnapshotCadence | null = null;
  private snapshotFps: BrowserOverlapSnapshotFps;
  private lastSnapshotStart = -Infinity;
  private watchAfter = -Infinity;
  private watchRetryMs = SNAPSHOT_IDLE_MS;
  private snapshotWatch?: SnapshotWatch;
  private watchUnavailable = false;
  private freezeActive = false;
  private freezeTabId: string | null = null;
  private freezeEventGeneration = 0;
  // Keep the source page stable while the canvas scales its preview. Resizing a
  // hidden Chromium view can leave its compositor at the previous dimensions.
  private relay: { tabId: string; source: BrowserViewportBounds; awaitingFrame: boolean } | null = null;
  private nativeSink: (BrowserCanvasNativeWheelSink & { source: BrowserViewportBounds }) | null = null;
  private resizeSource?: BrowserViewportBounds;
  private captureOnFreeze = false;
  private hudCollisionAnchor: Point | null = null;

  constructor(
    host: BrowserCanvasGestureHost,
    options: { captureMode: CanvasWheelCaptureMode; snapshotFps?: BrowserOverlapSnapshotFps; now?: () => number }
  ) {
    this.host = host;
    this.captureMode = options.captureMode;
    this.snapshotFps = options.snapshotFps ?? 30;
    this.now = options.now ?? Date.now;
  }

  get pinnedSource(): BrowserViewportBounds | undefined {
    return this.relay?.source;
  }

  get activeNativeSink(): BrowserCanvasNativeWheelSink | null {
    return this.nativeSink;
  }

  get frozenTabId(): string | null {
    return this.freezeTabId;
  }

  get isFreezeActive(): boolean {
    return this.freezeActive;
  }

  setInputFocused(focused: boolean): void {
    this.inputFocused = focused;
  }

  setCaptureMode(mode: CanvasWheelCaptureMode): void {
    this.captureMode = mode;
  }

  decidePageWheel(sender: WebContents, input: unknown): BrowserWheelDecision {
    const failClosed = { generation: 0, owner: "canvas" } satisfies BrowserWheelDecision;
    const wheel = toCanvasPageWheelInput(input);
    const viewport = this.host.getViewport();
    const tab = this.host.getActiveTab();
    if (!wheel || !this.host.isVisible() || viewport.surface !== "native" || viewport.cardOcclusion || !tab) return failClosed;
    if (tab.view.webContents !== sender || sender.isDestroyed()) return failClosed;
    const owner = this.host.getOwner();
    if (!owner || owner.isDestroyed()) return failClosed;
    const point = this.wheelClientPoint(tab.id, owner, input);
    if (!this.nativeSink && !this.relay && this.host.hudOwnsPoint(point)) return failClosed;
    const overrides = this.host.getOverrideState();
    const decision = this.pageSequence.decide(browserWheelOwner({
      surface: viewport.surface,
      focused: this.inputFocused,
      captureMode: this.captureMode,
      wheelOverrideActive: overrides.wheelActive,
      canvasOverrideActive: overrides.navigationActive,
      ctrlKey: wheel.ctrlKey,
      metaKey: wheel.metaKey
    }), this.now());
    if (decision.owner === "canvas") {
      this.beginOwnerSequence(point, true);
    }
    return decision;
  }

  get canStartHistorySwipe(): boolean {
    return this.now() >= this.historySwipeBlockedUntil;
  }

  handlePageWheel(sender: WebContents, input: unknown): void {
    const viewport = this.host.getViewport();
    const tab = this.host.getActiveTab();
    if (!this.host.isVisible() || viewport.surface === "hidden" || !tab) return;
    if (tab.view.webContents !== sender || sender.isDestroyed()) return;
    const wheel = toCanvasPageWheelInput(input);
    if (!wheel) return;
    if (!this.canStartHistorySwipe) this.historySwipeBlockedUntil = this.now() + BROWSER_CANVAS_WHEEL_IDLE_MS;
    const generation = pageWheelGeneration(input);
    const owner = generation === null ? null : this.pageSequence.touch(generation, this.now());
    if (owner === null || owner === "page") return;
    const ownerWindow = this.host.getOwner();
    if (!ownerWindow || ownerWindow.isDestroyed()) return;
    const clientPoint = this.wheelClientPoint(tab.id, ownerWindow, input);
    this.beginOwnerSequence(clientPoint);
    this.host.sendWheel({
      tabId: tab.id,
      clientX: clientPoint.x,
      clientY: clientPoint.y,
      ...wheel
    });
  }

  // AppKit keeps momentum addressed to the original page after it is hidden.
  // Consume only the continuation of a sequence already assigned to the canvas.
  relayNativeWheel(event: NativeWheelEvent): boolean {
    if (!this.relay || (!event.magnify && event.phase === 0 && event.momentumPhase === 0)) return false;
    // A new physical scroll must go through ownership arbitration again. Momentum
    // has its own phase and continues the existing gesture.
    if (!event.magnify && (event.phase & (1 | 16))) {
      this.endSequence();
      return false;
    }
    if (this.ownerSequence.expired(this.now())
      || this.host.isDisposed() || !this.host.isVisible() || this.host.getViewport().surface === "hidden"
      || this.host.getActiveTab()?.id !== this.relay.tabId) return false;
    const { x, y, deltaX, deltaY } = event;
    if (![x, y, deltaX, deltaY].every(Number.isFinite) || (!deltaX && !deltaY)) return false;
    const { tabId, source } = this.relay;
    const scale = event.magnify ? 1 : source.canvasScale ?? 1;
    this.beginOwnerSequence({ x, y });
    this.host.sendWheel({
      tabId, clientX: x, clientY: y,
      deltaX: clampDelta(deltaX / scale),
      deltaY: clampDelta(deltaY / scale),
      ctrlKey: event.ctrlKey, metaKey: event.metaKey
    });
    return true;
  }

  resetPageWheelOwnership(): void { this.pageSequence.reset(); }

  consumeHistorySwipe(sender: WebContents, input: unknown, nativeGesture = false): "back" | "forward" | null {
    if (!input || typeof input !== "object" || Array.isArray(input)) return null;
    const values = input as Record<string, unknown>;
    if (values.historySwipe !== "back" && values.historySwipe !== "forward") return null;
    if (!toCanvasPageWheelInput(input)) return null;
    const tab = this.host.getActiveTab();
    const owner = this.host.getOwner();
    const generation = pageWheelGeneration(input);
    if (this.host.isDisposed() || !this.host.isVisible() || !this.inputFocused
      || this.host.getViewport().surface !== "native" || !tab || tab.view.webContents !== sender
      || sender.isDestroyed() || !owner || owner.isDestroyed() || !owner.isFocused()
      || generation === null || (!nativeGesture && (!this.canStartHistorySwipe || generation === this.historySwipeGeneration))) return null;
    const overrides = this.host.getOverrideState();
    if (overrides.wheelActive || overrides.navigationActive || this.captureMode === "always") return null;
    // The HUD fade may outlive wheel idle; the generation still rejects a newer gesture.
    if (!nativeGesture && this.pageSequence.touch(generation, this.now(), BROWSER_CANVAS_WHEEL_IDLE_MS * 2) !== "page") return null;
    this.historySwipeGeneration = generation;
    this.historySwipeBlockedUntil = this.now() + BROWSER_CANVAS_WHEEL_IDLE_MS;
    return values.historySwipe;
  }

  beginRendererSequence(input: unknown, rendererZoomFactor = 1): void {
    if (!Number.isFinite(rendererZoomFactor) || rendererZoomFactor <= 0) return;
    if (!input || typeof input !== "object" || Array.isArray(input)) return;
    const values = input as Record<string, unknown>;
    if (!Number.isFinite(values.clientX) || !Number.isFinite(values.clientY)) return;
    const owner = this.host.getOwner();
    if (!owner || owner.isDestroyed()) return;
    const content = owner.getContentBounds();
    const clientX = (values.clientX as number) * rendererZoomFactor;
    const clientY = (values.clientY as number) * rendererZoomFactor;
    if (clientX < 0 || clientY < 0 || clientX >= content.width || clientY >= content.height) return;
    this.beginOwnerSequence({ x: clientX, y: clientY });
  }

  observeBrowserWheel(tabId: string, mouse: Electron.MouseInputEvent): void {
    if (mouse.type !== "mouseWheel") return;
    const viewport = this.host.getViewport();
    const sink = this.nativeSink?.tabId === tabId ? this.nativeSink : null;
    this.browserWheelPoint = {
      tabId,
      point: sink ? { ...sink.pointer } : { x: viewport.x + mouse.x, y: viewport.y + mouse.y },
      observedAt: this.now()
    };
  }

  beginOwnerSequence(point: Point, preserveNativeTarget = false): void {
    const viewport = this.host.getViewport();
    const tab = this.host.getActiveTab();
    if (!this.host.isVisible() || viewport.surface === "hidden" || !tab) return;
    if (!Number.isFinite(point.x) || !Number.isFinite(point.y)) return;
    const transition = this.ownerSequence.begin(point, this.now());
    this.scheduleEnd();
    if (transition.started) {
      this.relay = preserveNativeTarget && this.host.canRelayNativeWheel?.()
        ? { tabId: tab.id, source: viewport, awaitingFrame: false } : null;
      const proposedSink = preserveNativeTarget && !this.relay
        ? createBrowserCanvasNativeWheelSink(tab.id, viewport, point)
        : null;
      const sinkTab = proposedSink ? this.host.getTab(proposedSink.tabId) : undefined;
      this.nativeSink = proposedSink && sinkTab?.canvasSinkViewport.preserve(proposedSink.viewport)
        ? { ...proposedSink, source: viewport }
        : null;
      this.captureOnFreeze = this.host.hudOwnsPoint(point);
      if (!this.captureOnFreeze) {
        this.refreshFrame();
        // Keep the native page on screen until the first capture settles. Otherwise
        // activating the preview cancels that capture and briefly shows an empty card.
        if (this.relay) this.relay.awaitingFrame = Boolean(this.capturePromise);
      }
    }
    // Viewport reports already recheck collision as the card moves under a stationary pointer.
    if (transition.started || transition.pointerChanged) this.host.requestSurfaceSync();
  }

  endSequence(sync = true): void {
    if (this.sequenceTimer) {
      clearTimeout(this.sequenceTimer);
      this.sequenceTimer = null;
    }
    this.host.beforeSequenceEnd();
    const frozenTabId = this.freezeTabId;
    const wasFrozen = this.freezeActive;
    const nativeSinkTabId = this.nativeSink?.tabId ?? null;
    this.hudCollisionAnchor = null;
    this.captureOnFreeze = false;
    this.ownerSequence.end();
    this.pageSequence.reset();
    const previousSource = this.relay?.source ?? this.nativeSink?.source;
    this.nativeSink = null;
    const resized = previousSource && !sameBrowserCanvasFrameViewport(previousSource, this.host.getViewport());
    if (resized) {
      this.frameStore.cancelCapture();
      this.resetSnapshotCadence();
      this.captureAfterSequence = true;
    }
    this.relay = null;
    if (sync && !this.host.isDisposed()) this.host.requestSurfaceSync();
    if (nativeSinkTabId) this.host.getTab(nativeSinkTabId)?.canvasSinkViewport.restore();
    if (wasFrozen && frozenTabId && this.freezeTabId === frozenTabId) {
      this.freezeActive = false;
      this.freezeTabId = null;
      // If a panel still covers the page, keep the last gesture frame on screen
      // until the resized compositor supplies its replacement.
      if (resized && this.snapshotRegion) this.resizeSource = previousSource;
      this.sendFreezeFrame(frozenTabId);
    }
    if (this.captureAfterSequence) {
      this.captureAfterSequence = false;
      if (sync && !this.host.isDisposed() && this.host.getViewport().surface === "native") this.refreshFrame();
    }
  }

  invalidateCapture(): void {
    this.resizeSource = undefined;
    this.frameStore.clear();
    this.resetSnapshotCadence();
    this.sendFreezeFrame();
  }

  clear(): void {
    this.setSnapshotRegion(null);
    this.frameStore.clear();
  }

  setSnapshotFps(fps: BrowserOverlapSnapshotFps): void {
    if (this.snapshotFps === fps) return;
    this.snapshotFps = fps;
    this.frameStore.cancelCapture();
    this.resetSnapshotCadence();
  }

  setSnapshotRegion(region: SnapshotRegion | null): void {
    const changed = Boolean(this.snapshotRegion) !== Boolean(region)
      || this.snapshotRegion?.displayScale !== region?.displayScale;
    this.snapshotRegion = region;
    if (!region && this.resizeSource) {
      this.resizeSource = undefined;
      this.sendFreezeFrame();
    }
    if (changed) {
      this.frameStore.cancelCapture();
      this.resetSnapshotCadence();
    }
  }

  private resetSnapshotCadence(lastStart = -Infinity): void {
    this.stopWatching();
    this.watchUnavailable = false;
    this.watchAfter = -Infinity;
    this.watchRetryMs = SNAPSHOT_IDLE_MS;
    clearTimeout(this.snapshotTimer);
    this.snapshotTimer = undefined;
    this.snapshotCadence = this.snapshotRegion && this.snapshotFps ? new SnapshotCadence(this.snapshotFps) : null;
    this.lastSnapshotStart = lastStart;
    this.scheduleSnapshot();
  }

  mediaStarted(): void {
    this.resumePolling();
  }

  private resumePolling(): void {
    if (!this.snapshotCadence) return;
    this.stopWatching();
    this.snapshotCadence.probe();
    clearTimeout(this.snapshotTimer);
    this.snapshotTimer = undefined;
    this.scheduleSnapshot();
  }

  private stopWatching(): void {
    const watch = this.snapshotWatch;
    if (!watch) return;
    this.snapshotWatch = undefined;
    clearTimeout(watch.timeout);
    clearImmediate(watch.wake);
    if (!watch.contents.isDestroyed()) watch.contents.endFrameSubscription();
  }

  private watchForChanges(contents: WebContents): void {
    if (this.watchUnavailable || this.snapshotWatch) return;
    const watch: SnapshotWatch = { contents };
    this.snapshotWatch = watch;
    const fallback = (): void => {
      if (this.snapshotWatch !== watch) return;
      this.watchUnavailable = true;
      this.stopWatching();
      this.scheduleSnapshot();
    };
    // Some hidden compositor surfaces accept a subscription but never supply a frame.
    watch.timeout = setTimeout(fallback, SUBSCRIPTION_START_TIMEOUT_MS);
    try {
      contents.beginFrameSubscription(false, () => {
        if (this.snapshotWatch !== watch || watch.wake) return;
        clearTimeout(watch.timeout);
        const now = performance.now();
        const gap = now - (watch.lastPaint ?? -Infinity);
        if (gap < SNAPSHOT_BURST_MS) {
          // Electron owns the subscriber until this callback returns.
          watch.wake = setImmediate(() => {
            if (this.snapshotWatch !== watch) return;
            // A canvas can repaint identical pixels continuously. Space out
            // retries until an actual image change restores the normal idle delay.
            this.watchRetryMs = Math.min(MAX_WATCH_RETRY_MS, this.watchRetryMs * 2);
            this.watchAfter = performance.now() + this.watchRetryMs;
            this.resumePolling();
          });
          return;
        }
        // Wake promptly after a pause, but keep slow recurring paints (e.g. a
        // blinking caret) on the same adaptive budget as polled frames.
        watch.pending = gap >= 1000 ? "immediate" : "paced";
        // Verify the initial compositor frame without counting it as page motion.
        watch.lastPaint = watch.lastPaint === undefined ? -Infinity : now;
        this.scheduleSnapshot();
      });
    } catch {
      clearTimeout(watch.timeout);
      this.snapshotWatch = undefined;
      this.watchUnavailable = true;
    }
  }

  private scheduleSnapshot(): void {
    const watch = this.snapshotWatch;
    if (watch && !watch.pending) return;
    if (!this.snapshotRegion || this.snapshotTimer || this.capturePromise || this.host.isDisposed()) return;
    if (!this.snapshotCadence || !this.snapshotFps) return;
    const interval = watch?.pending === "immediate" ? 1000 / this.snapshotFps : this.snapshotCadence.intervalMs;
    const delay = Math.max(0, interval - (performance.now() - this.lastSnapshotStart));
    this.snapshotTimer = setTimeout(() => {
      this.snapshotTimer = undefined;
      this.captureSnapshot(true);
      this.scheduleSnapshot();
    }, Math.max(1, Math.ceil(delay)));
  }

  viewportChanged(previous: BrowserViewportBounds, next: BrowserViewportBounds): void {
    if (next.surface !== "native" && next.surface !== "snapshot") {
      this.setSnapshotRegion(null);
      this.frameStore.cancelCapture();
    }
    if (next.surface === "hidden") {
      this.inputFocused = false;
      this.endSequence(false);
    }
    const priorSource = this.resizeSource;
    if (!this.relay && !this.nativeSink && !sameBrowserCanvasFrameViewport(previous, next)) {
      if (!this.snapshotRegion) {
        this.invalidateCapture();
        return;
      }
      // Keep the last image visible while the next capture waits for its FPS budget.
      // Only send it once during a continuous resize.
      if (!this.snapshotCadence) this.frameStore.cancelCapture();
      this.resetSnapshotCadence(this.lastSnapshotStart);
      const source = priorSource ?? previous;
      this.resizeSource = sameBrowserCanvasFrameViewport(source, next) ? undefined : source;
    }
    if (priorSource !== this.resizeSource || previous.cardOcclusion !== next.cardOcclusion) {
      this.sendFreezeFrame();
    }
  }

  surfaceDecision(
    tabId: string,
    visibleRectangle: BrowserCanvasRectangle | null,
    ownerSize: Size
  ): BrowserCanvasSurfaceDecision {
    this.hudCollisionAnchor = null;
    if (!this.ownerSequence.shouldFreeze(visibleRectangle, this.hudBlocksCollision)) return { kind: "normal" };
    if (this.relay?.awaitingFrame) return { kind: "normal" };
    this.activateFreezeFrame(tabId);
    const layout = this.nativeSink?.tabId === tabId
      ? browserCanvasNativeWheelSinkLayout(this.nativeSink, ownerSize, this.host.getViewport().clipBounds)
      : null;
    return layout ? { kind: "sink", layout } : { kind: "frozen" };
  }

  ensureFrame(): void {
    const tab = this.host.getActiveTab();
    if (!tab) return;
    const identity = frameIdentity(tab, this.relay?.source ?? this.host.getViewport());
    // A resize can invalidate an in-flight capture. Queue its replacement unless
    // the current capture already targets this viewport.
    if (!this.frameStore.frameFor(identity) && !this.frameStore.isCapturing(identity)) this.refreshFrame();
  }

  refreshFrame(): void {
    if (this.freezeActive && !this.snapshotRegion) {
      this.captureAfterSequence = true;
      return;
    }
    if (this.snapshotCadence) {
      this.scheduleSnapshot();
      return;
    }
    const tab = this.host.getActiveTab();
    const viewport = this.host.getViewport();
    const hasStaticFrame = this.snapshotRegion && tab
      && this.frameStore.frameFor(frameIdentity(tab, this.relay?.source ?? viewport));
    if (!hasStaticFrame) this.captureSnapshot(false);
  }

  private captureSnapshot(periodic: boolean): void {
    const viewport = this.host.getViewport();
    const tab = this.host.getActiveTab();
    const cadence = periodic ? this.snapshotCadence : null;
    if (periodic) this.lastSnapshotStart = performance.now();
    if (this.host.isDisposed() || !this.host.isVisible()
      || (viewport.surface !== "native" && viewport.surface !== "snapshot")
      || !tab || tab.loading || viewport.cardOcclusion === "full" || this.nativeSink
      || (!this.snapshotRegion && (viewport.surface === "snapshot" || viewport.cardOcclusion || this.freezeActive))
      || (periodic && !cadence)) return;
    const contents = tab.view.webContents;
    if (contents.isDestroyed() || viewport.width <= 0 || viewport.height <= 0) return;
    if (this.capturePromise) {
      if (!periodic) this.captureQueued = true;
      return;
    }
    const bounds = tab.view.getBounds();
    const source = this.relay?.source ?? viewport;
    const identity = frameIdentity(tab, source);
    if (bounds.width !== identity.width || bounds.height !== identity.height
      || Math.abs(contents.getZoomFactor() - identity.canvasScale) > 0.001) return;
    const watch = this.snapshotWatch;
    if (watch) watch.pending = undefined;
    const token = this.frameStore.beginCapture(identity);
    const capture = (async (): Promise<void> => {
      let committed = false;
      try {
        const image = await contents.capturePage({ x: 0, y: 0, width: bounds.width, height: bounds.height }, {
          // A periodic snapshot must not mark the covered page visible on every capture.
          stayHidden: true,
          stayAwake: !cadence
        });
        const next = this.host.getViewport();
        if (this.host.isDisposed() || !this.host.isVisible() || this.host.getActiveTab() !== tab
          || (next.surface !== "native" && next.surface !== "snapshot") || next.cardOcclusion === "full"
          || tab.loading || tab.documentRevision !== identity.documentRevision
          || contents.isDestroyed() || image.isEmpty()) return;
        const currentSource = this.relay?.source ?? this.nativeSink?.source ?? next;
        const sameGeometry = sameBrowserCanvasFrameViewport(source, currentSource);
        // A periodic capture can finish between viewport reports. Publish it
        // with its source geometry while the next capture targets the new size.
        if (!sameGeometry && (!cadence || !this.snapshotCadence || !this.snapshotRegion)) return;
        if (!this.frameStore.isCapturing(identity)) return;
        if (sameGeometry && cadence && cadence === this.snapshotCadence && this.snapshotRegion) {
          const sample = sampleSnapshot(image, this.snapshotRegion);
          if (sample) cadence.observe(sample, performance.now());
        }
        // The renderer reports the transformed card bounds. They already include
        // canvas zoom, and BrowserViewport converts the owner zoom to screen DIPs.
        const scale = this.snapshotRegion?.displayScale;
        const dataUrl = encodeBrowserCanvasFreezeFrame(image, scale ? {
          width: Math.ceil((sameGeometry ? next.width : source.width) * scale),
          height: Math.ceil((sameGeometry ? next.height : source.height) * scale)
        } : undefined);
        const previous = this.frameStore.frameFor(identity);
        if (!dataUrl || !this.frameStore.commitCapture(token, identity, dataUrl)) return;
        committed = true;
        const wasPinned = this.resizeSource !== undefined;
        this.resizeSource = sameGeometry ? undefined : source;
        if (previous !== dataUrl || wasPinned !== (this.resizeSource !== undefined)) {
          this.watchRetryMs = SNAPSHOT_IDLE_MS;
          this.watchAfter = performance.now() + SNAPSHOT_IDLE_MS;
          this.sendFreezeFrame(tab.id);
        } else if (cadence && performance.now() >= this.watchAfter) {
          this.watchForChanges(contents);
        }
      } catch {
        // Hidden compositor surfaces can be unavailable between layout and capture.
      } finally {
        if (!committed && watch && this.snapshotWatch === watch) this.stopWatching();
        this.frameStore.failCapture(token);
      }
    })();
    this.capturePromise = capture;
    void capture.finally(() => {
      if (this.capturePromise === capture) this.capturePromise = null;
      if (this.relay?.awaitingFrame) {
        this.relay.awaitingFrame = false;
        if (!this.host.isDisposed()) this.host.requestSurfaceSync();
      }
      if (this.captureQueued) {
        this.captureQueued = false;
        this.refreshFrame();
      }
      this.scheduleSnapshot();
    });
  }

  private scheduleEnd(): void {
    if (this.sequenceTimer) clearTimeout(this.sequenceTimer);
    this.sequenceTimer = setTimeout(() => {
      this.sequenceTimer = null;
      if (!this.ownerSequence.expired(this.now())) {
        this.scheduleEnd();
        return;
      }
      this.endIdleSequence();
    }, BROWSER_CANVAS_WHEEL_IDLE_MS);
  }

  hudLayoutChanged(): void {
    const anchor = this.hudCollisionAnchor;
    if (!anchor || this.ownerSequence.expired(this.now()) || this.host.hudOwnsPoint(anchor)) return;
    this.hudCollisionAnchor = null;
    this.host.requestSurfaceSync();
  }

  private readonly hudBlocksCollision = (point: Point): boolean => {
    if (this.nativeSink || !this.host.hudOwnsPoint(point)) return false;
    this.hudCollisionAnchor = point;
    return true;
  };

  private endIdleSequence(): void {
    if (this.host.shouldDeferIdleEnd()) {
      this.scheduleEnd();
      return;
    }
    this.endSequence();
  }

  private activateFreezeFrame(tabId: string): void {
    if (this.freezeActive && this.freezeTabId === tabId) return;
    // A gesture that started on the HUD skipped its initial capture. Refresh before hiding the page.
    if (this.captureOnFreeze) {
      this.captureOnFreeze = false;
      this.refreshFrame();
    } else if (!this.nativeSink) {
      this.frameStore.cancelCapture();
    }
    this.freezeActive = true;
    this.freezeTabId = tabId;
    this.sendFreezeFrame(tabId);
  }

  private sendFreezeFrame(tabId?: string): void {
    const tab = this.host.getActiveTab();
    if (!tab || (tabId && tab.id !== tabId)) return;
    const viewport = this.host.getViewport();
    const pinned = this.relay?.source ?? this.nativeSink?.source ?? this.resizeSource;
    const identity = frameIdentity(tab, pinned ?? viewport);
    this.host.sendFreezeFrame({
      ...identity,
      ...(pinned ? { pinnedSource: true } : {}),
      generation: ++this.freezeEventGeneration,
      active: (this.freezeActive && this.freezeTabId === tab.id) || viewport.cardOcclusion === "partial",
      dataUrl: this.frameStore.frameFor(identity)
    });
  }

  private wheelClientPoint(tabId: string, owner: BrowserWindow, input: unknown): Point {
    const contentBounds = owner.getContentBounds();
    const eventPoint = browserPageWheelClientPoint(input, {
      ownerScreenBounds: contentBounds,
      viewport: this.host.getViewport()
    });
    if (eventPoint) return eventPoint;
    const nativePoint = this.browserWheelPoint;
    if (nativePoint?.tabId === tabId && this.now() - nativePoint.observedAt < BROWSER_CANVAS_WHEEL_IDLE_MS) {
      return { ...nativePoint.point };
    }
    const pointer = this.host.getCursorScreenPoint();
    return { x: pointer.x - contentBounds.x, y: pointer.y - contentBounds.y };
  }
}

function frameIdentity(tab: BrowserCanvasGestureTab, viewport: BrowserViewportBounds): BrowserCanvasFreezeFrameIdentity {
  return {
    tabId: tab.id,
    documentRevision: tab.documentRevision,
    width: viewport.width,
    height: viewport.height,
    canvasScale: viewport.canvasScale ?? 1,
    ...(viewport.frameViewportGeneration === undefined ? {} : { frameViewportGeneration: viewport.frameViewportGeneration })
  };
}

function pageWheelGeneration(value: unknown): number | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const generation = (value as Record<string, unknown>).generation;
  return Number.isInteger(generation) && (generation as number) > 0 ? generation as number : null;
}
