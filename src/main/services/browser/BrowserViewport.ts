import type {
  BrowserViewportBounds,
  BrowserViewportClipBounds,
  Size
} from "../../../shared/contracts.ts";
import { MAX_BROWSER_CARD_OCCLUSIONS } from "../../../shared/browserViewportCoverage.ts";

const MIN_BROWSER_PAGE_SCALE = 0.5;
const MAX_BROWSER_PAGE_SCALE = 3;

/** Renderer rectangles are CSS pixels; Electron View bounds are device-independent pixels. */
export function normalizeBrowserViewportBounds(value: unknown, rendererZoomFactor = 1): BrowserViewportBounds | null {
  if (!Number.isFinite(rendererZoomFactor) || rendererZoomFactor <= 0) return null;
  if (!value || typeof value !== "object") return null;
  const bounds = value as BrowserViewportBounds;
  if (![bounds.x, bounds.y, bounds.width, bounds.height].every(Number.isFinite)) return null;
  if (bounds.surface !== "native" && bounds.surface !== "snapshot"
    && bounds.surface !== "placeholder" && bounds.surface !== "hidden") {
    return null;
  }
  const clipBounds = normalizeClipBounds(bounds.clipBounds, rendererZoomFactor);
  if (bounds.clipBounds !== undefined && !clipBounds) return null;

  // Keep the native page size independent of its fractional position.
  const width = Math.ceil(Math.max(0, bounds.width) * rendererZoomFactor);
  const height = Math.ceil(Math.max(0, bounds.height) * rendererZoomFactor);
  const left = Math.floor(bounds.x * rendererZoomFactor);
  const top = Math.floor(bounds.y * rendererZoomFactor);
  const canvasScale = Number.isFinite(bounds.canvasScale)
    ? Math.min(MAX_BROWSER_PAGE_SCALE, Math.max(MIN_BROWSER_PAGE_SCALE, bounds.canvasScale!)) * rendererZoomFactor
    : rendererZoomFactor === 1 ? undefined : rendererZoomFactor;

  const cardOcclusions = normalizeCardOcclusions(bounds.cardOcclusions, rendererZoomFactor);
  const cardOcclusion = bounds.cardOcclusion === "full" || cardOcclusions === null
    ? "full" : bounds.cardOcclusion === "partial"
      ? cardOcclusions?.length ? "partial" : "full" : undefined;

  return {
    x: left,
    y: top,
    width,
    height,
    surface: bounds.surface,
    ...(clipBounds ? { clipBounds } : {}),
    ...(bounds.duoFooter === true ? { duoFooter: true } : {}),
    ...(canvasScale === undefined ? {} : { canvasScale }),
    showAgentPresence: bounds.showAgentPresence === true,
    ...(cardOcclusion ? { cardOcclusion } : {}),
    ...(cardOcclusion === "partial" && cardOcclusions ? { cardOcclusions } : {}),
    ...(Number.isSafeInteger(bounds.frameViewportGeneration)
      ? { frameViewportGeneration: bounds.frameViewportGeneration } : {})
  };
}

/** Two normalized viewports place the page exactly alike (the renderer reports sub-pixel moves that round the same). */
export function sameBrowserViewport(a: BrowserViewportBounds, b: BrowserViewportBounds): boolean {
  if (a.duoFooter !== b.duoFooter) return false;
  const clipA = a.clipBounds;
  const clipB = b.clipBounds;
  const sameClip = clipA === undefined || clipB === undefined
    ? clipA === clipB
    : clipA.x === clipB.x && clipA.y === clipB.y && clipA.width === clipB.width && clipA.height === clipB.height;
  return a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height && a.surface === b.surface
    && a.canvasScale === b.canvasScale && a.showAgentPresence === b.showAgentPresence && sameClip
    && a.cardOcclusion === b.cardOcclusion && a.frameViewportGeneration === b.frameViewportGeneration
    && sameCardOcclusions(a.cardOcclusions, b.cardOcclusions);
}

export function clipBrowserViewportBounds(
  bounds: BrowserViewportBounds,
  hostSize: Size
): BrowserViewportClipBounds | null {
  if (![hostSize.width, hostSize.height].every(Number.isFinite)) return null;
  const hostRight = Math.max(0, Math.floor(hostSize.width));
  const hostBottom = Math.max(0, Math.floor(hostSize.height));
  const clip = bounds.clipBounds;
  const left = Math.max(0, clip?.x ?? 0, bounds.x);
  const top = Math.max(0, clip?.y ?? 0, bounds.y);
  const right = Math.min(hostRight, clip ? clip.x + clip.width : hostRight, bounds.x + bounds.width);
  const bottom = Math.min(hostBottom, clip ? clip.y + clip.height : hostBottom, bounds.y + bounds.height);
  if (right <= left || bottom <= top) return null;
  return { x: left, y: top, width: right - left, height: bottom - top };
}

/** The titlebar spans the window, so trimming its lower edge leaves a rectangular canvas. */
export function clipBelowTitlebar(
  bounds: BrowserViewportClipBounds,
  titlebar: BrowserViewportClipBounds | null
): BrowserViewportClipBounds | null {
  if (!titlebar || bounds.y >= titlebar.y + titlebar.height) return bounds;
  const y = titlebar.y + titlebar.height;
  const height = bounds.y + bounds.height - y;
  return height > 0 ? { ...bounds, y, height } : null;
}

export function clipAboveDuoFooter(
  bounds: BrowserViewportClipBounds,
  footerTop: number | undefined
): BrowserViewportClipBounds | null {
  if (footerTop === undefined || bounds.y + bounds.height <= footerTop) return bounds;
  const height = footerTop - bounds.y;
  return height > 0 ? { ...bounds, height } : null;
}

/** Native pointer relays return to the renderer's CSS coordinate space, including the zoom anchor. */
export function browserCanvasEventToCss<T extends { clientX: number; clientY: number }>(event: T, rendererZoomFactor: number): T {
  return { ...event, clientX: event.clientX / rendererZoomFactor, clientY: event.clientY / rendererZoomFactor };
}

function normalizeClipBounds(value: unknown, rendererZoomFactor: number): BrowserViewportClipBounds | undefined | null {
  if (value === undefined) return undefined;
  if (!value || typeof value !== "object") return null;
  const bounds = value as BrowserViewportClipBounds;
  if (![bounds.x, bounds.y, bounds.width, bounds.height].every(Number.isFinite)) return null;

  const width = Math.max(0, bounds.width) * rendererZoomFactor;
  const height = Math.max(0, bounds.height) * rendererZoomFactor;
  const left = Math.ceil(bounds.x * rendererZoomFactor);
  const top = Math.ceil(bounds.y * rendererZoomFactor);
  const right = width === 0 ? left : Math.floor(bounds.x * rendererZoomFactor + width);
  const bottom = height === 0 ? top : Math.floor(bounds.y * rendererZoomFactor + height);
  return {
    x: left,
    y: top,
    width: Math.max(0, right - left),
    height: Math.max(0, bottom - top)
  };
}

function normalizeCardOcclusions(value: unknown, zoom: number): BrowserViewportClipBounds[] | undefined | null {
  if (value === undefined) return undefined;
  if (!Array.isArray(value) || value.length > MAX_BROWSER_CARD_OCCLUSIONS) return null;
  const rectangles: BrowserViewportClipBounds[] = [];
  for (const rect of value) {
    if (!rect || typeof rect !== "object") return null;
    const { x, y, width, height } = rect as BrowserViewportClipBounds;
    if (![x, y, width, height].every(Number.isFinite) || width <= 0 || height <= 0) return null;
    const left = Math.floor(x * zoom);
    const top = Math.floor(y * zoom);
    const right = Math.ceil((x + width) * zoom);
    const bottom = Math.ceil((y + height) * zoom);
    if (![left, top, right, bottom, right - left, bottom - top].every(Number.isSafeInteger)) return null;
    if (right > left && bottom > top) rectangles.push({ x: left, y: top, width: right - left, height: bottom - top });
  }
  return rectangles;
}

function sameCardOcclusions(a: readonly BrowserViewportClipBounds[] = [], b: readonly BrowserViewportClipBounds[] = []): boolean {
  return a.length === b.length && a.every((rect, i) =>
    rect.x === b[i].x && rect.y === b[i].y && rect.width === b[i].width && rect.height === b[i].height);
}
