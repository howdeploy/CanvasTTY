import { canvasCardOcclusions } from "../workspace/canvasStacking.ts";
import type { BrowserViewportEdges } from "../../../../shared/browserViewportCoverage.ts";
import type { BrowserViewportBounds, SessionBounds } from "../../../../shared/contracts";

export interface ScreenRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

const MIN_LIVE_WIDTH = 120;
const MIN_LIVE_HEIGHT = 90;
const MIN_LIVE_AREA_RATIO = 0.3;

function intersectRects(a: ScreenRect, b: ScreenRect): ScreenRect | null {
  const left = Math.max(a.x, b.x);
  const top = Math.max(a.y, b.y);
  const right = Math.min(a.x + a.width, b.x + b.width);
  const bottom = Math.min(a.y + a.height, b.y + b.height);
  if (right <= left || bottom <= top) return null;
  return { x: left, y: top, width: right - left, height: bottom - top };
}

function rectsOverlap(a: ScreenRect, b: ScreenRect): boolean {
  return a.x < b.x + b.width
    && a.x + a.width > b.x
    && a.y < b.y + b.height
    && a.y + a.height > b.y;
}

/**
 * Computes the largest single rectangular clip region of the native Browser
 * viewport that stays inside `baseClip` and does not overlap any HUD obstacle.
 * Returns the workspace clip when unobstructed and null when the remaining strip is unusable.
 */
export function clipBrowserAroundOverlays(
  viewport: ScreenRect,
  baseClip: ScreenRect,
  workspaceOrigin: { x: number; y: number },
  obstacles: readonly SessionBounds[]
): ScreenRect | null {
  let current = intersectRects(viewport, baseClip);
  if (!current) return null;
  const initial = current;
  const initialArea = current.width * current.height;
  if (initialArea <= 0) return null;

  for (const obstacle of obstacles) {
    if (obstacle.size.width <= 0 || obstacle.size.height <= 0) continue;
    const obs: ScreenRect = {
      x: workspaceOrigin.x + obstacle.position.x,
      y: workspaceOrigin.y + obstacle.position.y,
      width: obstacle.size.width,
      height: obstacle.size.height
    };
    if (!rectsOverlap(current, obs)) continue;

    const candidates: ScreenRect[] = [
      { x: current.x, y: current.y, width: current.width, height: obs.y - current.y },
      { x: current.x, y: obs.y + obs.height, width: current.width, height: current.y + current.height - (obs.y + obs.height) },
      { x: current.x, y: current.y, width: obs.x - current.x, height: current.height },
      { x: obs.x + obs.width, y: current.y, width: current.x + current.width - (obs.x + obs.width), height: current.height }
    ];

    let best: ScreenRect | null = null;
    let bestArea = 0;
    for (const candidate of candidates) {
      if (candidate.width <= 0 || candidate.height <= 0) continue;
      const area = candidate.width * candidate.height;
      if (area > bestArea) {
        best = candidate;
        bestArea = area;
      }
    }
    if (!best) return null;
    current = best;
  }

  // The native layer rounds clip edges inward. Leave the workspace clip intact
  // when no HUD intersects, so a fractional page keeps its full pixel bounds.
  if (current === initial) return baseClip;
  if (
    current.width < MIN_LIVE_WIDTH
    || current.height < MIN_LIVE_HEIGHT
    || current.width * current.height < initialArea * MIN_LIVE_AREA_RATIO
  ) {
    return null;
  }
  return current;
}

export function browserViewportLayout(
  page: BrowserViewportEdges & { width: number; height: number },
  workspace: BrowserViewportEdges & { width: number; height: number },
  cards: readonly BrowserViewportEdges[],
  overlays: readonly SessionBounds[],
  canClipNative: boolean
): Pick<BrowserViewportBounds, "clipBounds" | "cardOcclusion" | "cardOcclusions"> {
  const base = { x: workspace.left, y: workspace.top, width: workspace.width, height: workspace.height };
  if (!overlays.length) return { clipBounds: base, ...canvasCardOcclusions(page, workspace, cards) };

  // A HUD alone can leave an interactive native rectangle. A preview instead
  // needs the whole workspace and the union of cards and HUD to detect full cover.
  if (canClipNative && !canvasCardOcclusions(page, workspace, cards).cardOcclusion) {
    const clip = clipBrowserAroundOverlays(
      { x: page.left, y: page.top, width: page.width, height: page.height }, base, base, overlays
    );
    if (clip) return { clipBounds: clip };
  }
  const obstacles = overlays.map(({ position, size }) => {
    const left = base.x + position.x;
    const top = base.y + position.y;
    return { left, top, right: left + size.width, bottom: top + size.height };
  });
  return { clipBounds: base, ...canvasCardOcclusions(page, workspace, [...cards, ...obstacles]) };
}
