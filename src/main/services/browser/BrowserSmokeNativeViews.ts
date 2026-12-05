import type { BrowserWindow, Rectangle, View, WebContents } from "electron";

export function findBrowserSmokeNativeSurface(owner: BrowserWindow, contents: WebContents): {
  clip: View;
  pageBounds: Rectangle;
} | null {
  function findPath(view: View): View[] | null {
    if ("webContents" in view && view.webContents === contents) return [view];
    for (const child of view.children) {
      const path = findPath(child);
      if (path) return [view, ...path];
    }
    return null;
  }
  const path = findPath(owner.contentView)?.slice(1);
  if (!path?.length) return null;
  const page = path.at(-1);
  if (!page) return null;
  const pageBounds = page.getBounds();
  const origin = path.slice(0, -1).reduce<{ x: number; y: number }>((point, parent) => {
    const { x, y } = parent.getBounds();
    return { x: point.x + x, y: point.y + y };
  }, pageBounds);
  return { clip: path[0], pageBounds: { ...pageBounds, ...origin } };
}
