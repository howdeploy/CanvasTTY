import type { BrowserCanvasFreezeFrameIdentity, BrowserViewportBounds, Point, Size } from "../../../shared/contracts.ts";

export const BROWSER_CANVAS_FREEZE_GUARD_DIP = 4;
export const BROWSER_CANVAS_NATIVE_WHEEL_SINK_SIZE_DIP = 4;
// Sole owner of the wheel idle boundary: BrowserCanvasWheel hands this value to the page
// preload in its ownership reply, and the preload keeps no copy of its own.
export const BROWSER_CANVAS_WHEEL_IDLE_MS = 250;
const BROWSER_CANVAS_FREEZE_MAX_BYTES = Math.floor(1.5 * 1024 * 1024);

export interface BrowserCanvasRectangle extends Point, Size {}

interface BrowserCanvasWheelSequenceState {
  active: boolean;
  collisionLatched: boolean;
  lastWheelAt: number;
  pointer: Point | null;
}

export interface BrowserCanvasFreezeCaptureToken {
  identity: BrowserCanvasFreezeFrameIdentity;
  generation: number;
}

interface BrowserCanvasFreezeFrame {
  identity: BrowserCanvasFreezeFrameIdentity;
  dataUrl: string;
}

export interface BrowserCanvasNativeWheelSink {
  tabId: string;
  pointer: Point;
  viewport: BrowserCanvasRectangle;
}

export interface BrowserCanvasNativeWheelSinkLayout {
  clip: BrowserCanvasRectangle;
  view: BrowserCanvasRectangle;
}

export interface BrowserCanvasFreezeImage {
  getSize(): Size;
  resize(options: { width: number; height: number; quality?: "good" }): BrowserCanvasFreezeImage;
  toJPEG(quality: number): Buffer;
}

export class BrowserCanvasWheelSequence {
  private state: BrowserCanvasWheelSequenceState = {
    active: false,
    collisionLatched: false,
    lastWheelAt: 0,
    pointer: null
  };

  begin(pointer: Point, now: number): { started: boolean; pointerChanged: boolean } {
    const started = !this.state.active;
    const previous = this.state.pointer;
    const pointerChanged = !previous || previous.x !== pointer.x || previous.y !== pointer.y;
    this.state = {
      active: true,
      collisionLatched: started ? false : this.state.collisionLatched,
      lastWheelAt: now,
      pointer: { ...pointer }
    };
    return { started, pointerChanged };
  }

  shouldFreeze(rectangle: BrowserCanvasRectangle | null, blocksCollision?: (point: Point) => boolean): boolean {
    if (!this.state.active) return false;
    if (this.state.collisionLatched) return true;
    if (!rectangle || !this.state.pointer) return false;
    if (!pointInsideExpandedRectangle(this.state.pointer, rectangle, BROWSER_CANVAS_FREEZE_GUARD_DIP)) {
      return false;
    }
    if (blocksCollision?.(this.state.pointer)) return false;
    this.state = { ...this.state, collisionLatched: true };
    return true;
  }

  expired(now: number): boolean {
    return this.state.active && now - this.state.lastWheelAt >= BROWSER_CANVAS_WHEEL_IDLE_MS;
  }

  end(): boolean {
    if (!this.state.active && !this.state.collisionLatched && this.state.pointer === null) return false;
    this.state = {
      ...this.state,
      active: false,
      collisionLatched: false,
      lastWheelAt: 0,
      pointer: null
    };
    return true;
  }
}

export class BrowserCanvasFreezeFrameStore {
  private captureGeneration = 0;
  private latestRequest: BrowserCanvasFreezeCaptureToken | null = null;
  private frame: BrowserCanvasFreezeFrame | null = null;

  beginCapture(identity: BrowserCanvasFreezeFrameIdentity): BrowserCanvasFreezeCaptureToken {
    const token = { identity, generation: ++this.captureGeneration };
    this.latestRequest = token;
    return token;
  }

  commitCapture(token: BrowserCanvasFreezeCaptureToken, identity: BrowserCanvasFreezeFrameIdentity, dataUrl: string): BrowserCanvasFreezeFrame | null {
    if (!this.isCurrent(token) || !sameFrameIdentity(token.identity, identity)) return null;
    this.latestRequest = null;
    this.frame = { identity, dataUrl };
    return this.frame;
  }

  failCapture(token: BrowserCanvasFreezeCaptureToken): void {
    if (this.isCurrent(token)) this.latestRequest = null;
  }

  frameFor(identity: BrowserCanvasFreezeFrameIdentity): string | null {
    return this.frame && sameFrameIdentity(this.frame.identity, identity) ? this.frame.dataUrl : null;
  }

  isCapturing(identity: BrowserCanvasFreezeFrameIdentity): boolean {
    return this.latestRequest !== null && sameFrameIdentity(this.latestRequest.identity, identity);
  }

  cancelCapture(): void {
    this.latestRequest = null;
  }

  clear(): void {
    this.cancelCapture();
    this.frame = null;
    this.captureGeneration += 1;
  }

  private isCurrent(token: BrowserCanvasFreezeCaptureToken): boolean {
    return this.latestRequest?.generation === token.generation;
  }
}

type FrameViewport = Pick<BrowserViewportBounds, "width" | "height" | "canvasScale" | "frameViewportGeneration">;

export function sameBrowserCanvasFrameViewport(a: FrameViewport, b: FrameViewport): boolean {
  return a.width === b.width && a.height === b.height
    && (a.canvasScale ?? 1) === (b.canvasScale ?? 1)
    && a.frameViewportGeneration === b.frameViewportGeneration;
}

function sameFrameIdentity(a: BrowserCanvasFreezeFrameIdentity, b: BrowserCanvasFreezeFrameIdentity): boolean {
  return a.tabId === b.tabId && a.documentRevision === b.documentRevision && sameBrowserCanvasFrameViewport(a, b);
}

export function browserVisibleRectangle(
  viewport: BrowserCanvasRectangle,
  content: Size
): BrowserCanvasRectangle | null {
  const left = Math.max(0, viewport.x);
  const top = Math.max(0, viewport.y);
  const right = Math.min(content.width, viewport.x + viewport.width);
  const bottom = Math.min(content.height, viewport.y + viewport.height);
  if (right <= left || bottom <= top) return null;
  return { x: left, y: top, width: right - left, height: bottom - top };
}

export function createBrowserCanvasNativeWheelSink(
  tabId: string,
  viewport: BrowserCanvasRectangle,
  pointer: Point
): BrowserCanvasNativeWheelSink | null {
  if (
    !tabId
    || !rectangleIsFinite(viewport)
    || viewport.width <= 0
    || viewport.height <= 0
    || !pointIsFinite(pointer)
    || !pointInsideRectangle(pointer, viewport)
  ) return null;
  return {
    tabId,
    pointer: { ...pointer },
    viewport: { ...viewport }
  };
}

export function browserCanvasNativeWheelSinkLayout(
  sink: BrowserCanvasNativeWheelSink,
  content: Size,
  workspace?: BrowserCanvasRectangle
): BrowserCanvasNativeWheelSinkLayout | null {
  if (!sizeIsFinite(content) || content.width <= 0 || content.height <= 0) return null;
  const left = Math.max(0, workspace?.x ?? 0);
  const top = Math.max(0, workspace?.y ?? 0);
  const right = Math.min(Math.floor(content.width), workspace ? workspace.x + workspace.width : content.width);
  const bottom = Math.min(Math.floor(content.height), workspace ? workspace.y + workspace.height : content.height);
  const contentWidth = right - left;
  const contentHeight = bottom - top;
  if (
    contentWidth <= 0
    || contentHeight <= 0
    || !pointInsideRectangle(sink.pointer, { x: left, y: top, width: contentWidth, height: contentHeight })
  ) return null;

  const width = Math.min(BROWSER_CANVAS_NATIVE_WHEEL_SINK_SIZE_DIP, contentWidth);
  const height = Math.min(BROWSER_CANVAS_NATIVE_WHEEL_SINK_SIZE_DIP, contentHeight);
  const x = Math.min(
    right - width,
    Math.max(left, Math.floor(sink.pointer.x) - Math.floor(width / 2))
  );
  const y = Math.min(
    bottom - height,
    Math.max(top, Math.floor(sink.pointer.y) - Math.floor(height / 2))
  );
  return {
    clip: { x, y, width, height },
    view: { x: 0, y: 0, width, height }
  };
}

export function encodeBrowserCanvasFreezeFrame(image: BrowserCanvasFreezeImage, target?: Size): string | null {
  let current = image;
  if (target) {
    const size = image.getSize();
    if (size.width > target.width || size.height > target.height) {
      current = image.resize({ ...target, quality: "good" });
    }
  }
  let bytes = current.toJPEG(70);
  for (let attempt = 0; bytes.byteLength > BROWSER_CANVAS_FREEZE_MAX_BYTES && attempt < 4; attempt += 1) {
    const size = current.getSize();
    const scale = Math.min(0.85, Math.sqrt(BROWSER_CANVAS_FREEZE_MAX_BYTES / bytes.byteLength) * 0.9);
    current = current.resize({
      width: Math.max(160, Math.floor(size.width * scale)),
      height: Math.max(100, Math.floor(size.height * scale)),
      quality: "good"
    });
    bytes = current.toJPEG([65, 50, 35, 25][attempt] ?? 25);
  }
  if (bytes.byteLength === 0 || bytes.byteLength > BROWSER_CANVAS_FREEZE_MAX_BYTES) return null;
  return `data:image/jpeg;base64,${bytes.toString("base64")}`;
}

function pointInsideExpandedRectangle(point: Point, rectangle: BrowserCanvasRectangle, guard: number): boolean {
  return point.x >= rectangle.x - guard
    && point.y >= rectangle.y - guard
    && point.x < rectangle.x + rectangle.width + guard
    && point.y < rectangle.y + rectangle.height + guard;
}

function pointInsideRectangle(point: Point, rectangle: BrowserCanvasRectangle): boolean {
  return point.x >= rectangle.x
    && point.y >= rectangle.y
    && point.x < rectangle.x + rectangle.width
    && point.y < rectangle.y + rectangle.height;
}

function pointIsFinite(point: Point): boolean {
  return Number.isFinite(point.x) && Number.isFinite(point.y);
}

function sizeIsFinite(size: Size): boolean {
  return Number.isFinite(size.width) && Number.isFinite(size.height);
}

function rectangleIsFinite(rectangle: BrowserCanvasRectangle): boolean {
  return pointIsFinite(rectangle) && sizeIsFinite(rectangle);
}
