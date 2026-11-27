import type { BrowserViewportClipBounds } from "./contracts.ts";

export const MAX_BROWSER_CARD_OCCLUSIONS = 256;

export interface BrowserViewportEdges {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export function browserViewportEdges({ x, y, width, height }: BrowserViewportClipBounds): BrowserViewportEdges {
  return { left: x, top: y, right: x + width, bottom: y + height };
}

export function intersectBrowserViewportEdges(a: BrowserViewportEdges, b: BrowserViewportEdges): BrowserViewportEdges | null {
  const left = Math.max(a.left, b.left);
  const right = Math.min(a.right, b.right);
  const top = Math.max(a.top, b.top);
  const bottom = Math.min(a.bottom, b.bottom);
  return right > left && bottom > top ? { left, right, top, bottom } : null;
}

export function browserViewportCovered(page: BrowserViewportEdges, occlusions: readonly BrowserViewportEdges[]): boolean {
  if (page.right <= page.left || page.bottom <= page.top || !occlusions.length) return false;
  const rows = new Set([page.top, page.bottom]);
  const overlaps: BrowserViewportEdges[] = [];
  for (const occlusion of occlusions) {
    const overlap = intersectBrowserViewportEdges(page, occlusion);
    if (!overlap) continue;
    rows.add(overlap.top);
    rows.add(overlap.bottom);
    overlaps.push(overlap);
  }
  const edges = [...rows].sort((a, b) => a - b);
  overlaps.sort((a, b) => a.left - b.left);
  // Between adjacent card edges, coverage depends only on the merged horizontal intervals.
  for (let index = 1; index < edges.length; index++) {
    let right = page.left;
    for (const card of overlaps) {
      if (card.top > edges[index - 1] || card.bottom < edges[index]) continue;
      if (card.left > right) break;
      right = Math.max(right, card.right);
      if (right >= page.right) break;
    }
    if (right < page.right) return false;
  }
  return true;
}
