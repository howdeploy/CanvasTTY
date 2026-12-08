/** The caller supplies its own card's setter; plugins never choose a target window. */
export function setPluginCanvasAppearance(
  params: Record<string, unknown>,
  canvasInstanceId: string | undefined,
  contributionKind: string,
  setBackgroundAlpha: ((alpha: number) => void) | undefined
): null {
  if (!canvasInstanceId || contributionKind !== "canvas-app" || !setBackgroundAlpha) {
    throw new Error("Canvas appearance is only available in a plugin's own canvas app.");
  }
  const alpha = params.backgroundAlpha;
  if (Object.keys(params).some((key) => key !== "backgroundAlpha")
    || typeof alpha !== "number" || !Number.isFinite(alpha) || alpha < 0 || alpha > 1) {
    throw new Error("Plugin backgroundAlpha must be a finite number between 0 and 1.");
  }
  setBackgroundAlpha(alpha);
  return null;
}
