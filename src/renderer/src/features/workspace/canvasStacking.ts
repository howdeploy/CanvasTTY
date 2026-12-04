import type { BrowserViewportBounds, CameraState, SessionBounds } from "../../../../shared/contracts";
import {
  browserViewportCovered,
  intersectBrowserViewportEdges,
  MAX_BROWSER_CARD_OCCLUSIONS,
  type BrowserViewportEdges
} from "../../../../shared/browserViewportCoverage.ts";

export function reconcileCanvasLayerOrder(
  current: string[],
  active: readonly string[]
): string[] {
  const activeSet = new Set(active);
  const next = current.filter((id, index) => activeSet.has(id) && current.indexOf(id) === index);
  for (const id of active) {
    if (!next.includes(id)) next.push(id);
  }
  return next.length === current.length && next.every((id, index) => id === current[index]) ? current : next;
}

/** The ids of `current` that are still live; `current` itself when none is gone (no state change). */
export function keepLiveIds(current: ReadonlySet<string>, live: ReadonlySet<string>): ReadonlySet<string> {
  for (const id of current) {
    if (!live.has(id)) return new Set([...current].filter((candidate) => live.has(candidate)));
  }
  return current;
}

/** Drops, in place, the entries of a per-id cache whose id is no longer live. */
export function pruneToLive(cache: Map<string, unknown>, live: ReadonlySet<string>): void {
  for (const id of cache.keys()) {
    if (!live.has(id)) cache.delete(id);
  }
}

/** The layout snap targets are taken from: fixed targets (home, regions), every window, and each card's window. */
export interface SnapLayout {
  fixed: readonly SessionBounds[];
  windows: readonly SessionBounds[];
  byLayer: ReadonlyMap<string, SessionBounds>;
}

/**
 * Per card a getter that stays the same function across renders and builds that card's snap targets (the fixed
 * targets and every other window) only when called: once, when the card's drag or resize starts. A render, a pan
 * or a neighbour's move builds no list and changes no card prop, so N cards cost nothing per render instead of N
 * lists of N. `read` returns the latest layout.
 */
export function snapTargetGetters(read: () => SnapLayout): {
  forLayer(layerId: string): () => SessionBounds[];
  prune(live: ReadonlySet<string>): void;
} {
  const getters = new Map<string, () => SessionBounds[]>();
  return {
    forLayer(layerId) {
      let getter = getters.get(layerId);
      if (!getter) {
        getter = () => {
          const { fixed, windows, byLayer } = read();
          const self = byLayer.get(layerId);
          return [...fixed, ...windows.filter((candidate) => candidate !== self)];
        };
        getters.set(layerId, getter);
      }
      return getter;
    },
    prune(live) {
      pruneToLive(getters, live);
    }
  };
}

export function bringCanvasLayerToFront(current: readonly string[], id: string): string[] {
  if (!current.includes(id) || current.at(-1) === id) return [...current];
  return [...current.filter((candidate) => candidate !== id), id];
}

export function canvasLayerZIndex(order: readonly string[], id: string): number {
  const index = order.indexOf(id);
  return index < 0 ? 1 : index + 1;
}

export function canvasLayersAbove(order: readonly string[], id: string): string[] {
  const index = order.indexOf(id);
  return index < 0 ? [] : order.slice(index + 1);
}

export function canvasCardOcclusions(
  viewport: BrowserViewportEdges,
  workspace: BrowserViewportEdges,
  higherCards: Iterable<BrowserViewportEdges>
): Pick<BrowserViewportBounds, "cardOcclusion" | "cardOcclusions"> {
  const visible = intersectBrowserViewportEdges(viewport, workspace);
  if (!visible) return {};
  const overlaps: BrowserViewportEdges[] = [];
  for (const card of higherCards) {
    const overlap = intersectBrowserViewportEdges(visible, card);
    if (overlap) overlaps.push(overlap);
    if (overlaps.length > MAX_BROWSER_CARD_OCCLUSIONS) return { cardOcclusion: "full" };
  }
  if (!overlaps.length) return {};
  return {
    cardOcclusion: browserViewportCovered(visible, overlaps) ? "full" : "partial",
    cardOcclusions: overlaps.map(({ left, top, right, bottom }) => ({
      x: left, y: top, width: right - left, height: bottom - top
    }))
  };
}

export function boundsOverlap(left: SessionBounds, right: SessionBounds): boolean {
  return left.position.x < right.position.x + right.size.width
    && left.position.x + left.size.width > right.position.x
    && left.position.y < right.position.y + right.size.height
    && left.position.y + left.size.height > right.position.y;
}

/**
 * Screen rectangle a world rectangle covers: the exact inverse of `canvasWorldRect`
 * (screen = world * zoom + camera). Needed because cards are world-anchored while the
 * HUD lives in screen space, and the two must be compared in one space.
 */
export function canvasScreenRect(bounds: SessionBounds, camera: CameraState): SessionBounds {
  return {
    position: {
      x: bounds.position.x * camera.zoom + camera.x,
      y: bounds.position.y * camera.zoom + camera.y
    },
    size: {
      width: bounds.size.width * camera.zoom,
      height: bounds.size.height * camera.zoom
    }
  };
}

/** Value equality, so a re-measure that changed nothing can keep the previous state object as-is. */
export function boundsEqual(left: SessionBounds, right: SessionBounds): boolean {
  return left.position.x === right.position.x
    && left.position.y === right.position.y
    && left.size.width === right.size.width
    && left.size.height === right.size.height;
}
