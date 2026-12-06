// Back to front. These native views belong to the local window, outside Duo's shared canvas.
export const LOCAL_BROWSER_CANVAS_HUD_PANEL_IDS = [
  "git-risk",
  "duo-footer",
  "duo-comments",
  "duo-launch",
  "update-notice",
  "usage-trigger",
  "materials-error",
  "toast",
  "titlebar"
] as const;

export const BROWSER_CANVAS_HUD_PANEL_IDS = [
  "minimap",
  "controls",
  "shortcut-hints",
  "agent-chat-history",
  "attention-queue",
  "remark-reference",
  "attention-details",
  ...LOCAL_BROWSER_CANVAS_HUD_PANEL_IDS
] as const;

export type BrowserCanvasHudPanelId = typeof BROWSER_CANVAS_HUD_PANEL_IDS[number];

export function isDuoHudPanel(id: BrowserCanvasHudPanelId): boolean {
  return id === "duo-footer" || id === "duo-comments";
}

export function isLocalBrowserCanvasHudPanel(id: BrowserCanvasHudPanelId): boolean {
  return LOCAL_BROWSER_CANVAS_HUD_PANEL_IDS.some((candidate) => candidate === id);
}

/** CSS pixel height shared by the owner layout and the native titlebar. */
export function canvasTitlebarHeight(isMacOS: boolean, fullscreen = false): number {
  if (isMacOS && fullscreen) return 0;
  return isMacOS ? 32 : 44;
}
