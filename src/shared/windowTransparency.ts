export const CANVAS_WINDOW_TYPES = ["terminal", "widget", "browser", "files", "material", "note", "plugin"] as const;
export type CanvasWindowType = typeof CANVAS_WINDOW_TYPES[number];
export type WindowTransparency = Partial<Record<CanvasWindowType | "all", number>>;

/** Percent transparent. An explicit zero overrides a translucent global setting. */
export function normalizeWindowTransparency(value: unknown): WindowTransparency {
  const result: WindowTransparency = {};
  if (!value || typeof value !== "object" || Array.isArray(value)) return result;
  for (const key of ["all", ...CANVAS_WINDOW_TYPES] as const) {
    const percent = (value as Record<string, unknown>)[key];
    if (typeof percent === "number" && Number.isFinite(percent)) {
      result[key] = Math.min(100, Math.max(0, Math.round(percent)));
    }
  }
  return result;
}

export function transparencyFor(values: WindowTransparency | undefined, type: CanvasWindowType | "all"): number {
  return values?.[type] ?? values?.all ?? 0;
}
