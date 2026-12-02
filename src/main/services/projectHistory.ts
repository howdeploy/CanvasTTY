import { win32, posix } from "node:path";
import { createHash } from "node:crypto";
import type { ProjectHistoryEntry, SessionEnvironmentChoice } from "../../shared/contracts.ts";
import { projectEnvironmentKey, projectHistoryKey } from "../../shared/projectHistory.ts";

export function normalizeProjectHistory(value: unknown, platform: string): ProjectHistoryEntry[] {
  if (!Array.isArray(value)) return [];
  const entries = new Map<string, ProjectHistoryEntry>();
  for (const candidate of value) {
    if (!candidate || typeof candidate !== "object" || Array.isArray(candidate)) continue;
    const { path, environment, lastLaunchedAt, favorite } = candidate as Record<string, unknown>;
    if (typeof path !== "string" || path.length > 4096 || /[\u0000-\u001f\u007f]/.test(path)
      || typeof lastLaunchedAt !== "number" || !Number.isSafeInteger(lastLaunchedAt) || lastLaunchedAt <= 0
      || typeof favorite !== "boolean") continue;
    let choice: SessionEnvironmentChoice | undefined;
    if (environment !== undefined) {
      if (!environment || typeof environment !== "object" || Array.isArray(environment)) continue;
      const { pluginId, kind, options } = environment as Record<string, unknown>;
      if (typeof pluginId !== "string" || !pluginId || pluginId.length > 200 || typeof kind !== "string" || !kind || kind.length > 128
        || /[\u0000-\u001f\u007f]/.test(pluginId + kind)) continue;
      if (!options || typeof options !== "object" || Array.isArray(options)
        || Object.keys(options).length !== 1 || typeof (options as Record<string, unknown>).digest !== "string"
        || !/^[a-f0-9]{64}$/.test((options as { digest: string }).digest)) continue;
      choice = { pluginId, kind, options: { digest: (options as { digest: string }).digest } };
    }
    const paths = (platform === "win32" || platform === "windows") ? win32 : posix;
    if (!paths.isAbsolute(path)) continue;
    const normalized = paths.normalize(path);
    const localPath = normalized.length > paths.parse(normalized).root.length ? normalized.replace(platform === "win32" || platform === "windows" ? /[\\/]+$/ : /\/+$/, "") : normalized;
    const environmentPath = path.length > paths.parse(path).root.length
      ? path.replace(platform === "win32" || platform === "windows" ? /[\\/]+$/ : /\/+$/, "") : path;
    const entry: ProjectHistoryEntry = { path: choice ? environmentPath : localPath, ...(choice ? { environment: choice } : {}), lastLaunchedAt, favorite };
    const identityPath = !choice && (platform === "win32" || platform === "windows") ? entry.path.toLowerCase() : entry.path;
    const key = JSON.stringify([identityPath, projectEnvironmentKey(choice)]);
    const old = entries.get(key);
    if (!old || old.lastLaunchedAt < entry.lastLaunchedAt) entries.set(key, { ...entry, favorite: entry.favorite || Boolean(old?.favorite) });
    else if (entry.favorite) old.favorite = true;
  }
  return [...entries.values()].sort((left, right) => right.lastLaunchedAt - left.lastLaunchedAt);
}

export function projectHistoryEnvironment(environment?: SessionEnvironmentChoice | null): SessionEnvironmentChoice | undefined {
  if (!environment) return undefined;
  const digest = createHash("sha256").update(projectEnvironmentKey(environment)).digest("hex");
  return { pluginId: environment.pluginId, kind: environment.kind, options: { digest } };
}

export function recordProjectLaunch(history: ProjectHistoryEntry[], path: string, environment: SessionEnvironmentChoice | undefined, at: number, platform: string): ProjectHistoryEntry[] {
  const safeEnvironment = projectHistoryEnvironment(environment);
  const next = normalizeProjectHistory([{ path, ...(safeEnvironment ? { environment: safeEnvironment } : {}), lastLaunchedAt: at, favorite: false }], platform)[0];
  if (!next) return history;
  const identity = (entry: ProjectHistoryEntry): string => projectHistoryKey({ ...entry,
    path: !entry.environment && (platform === "win32" || platform === "windows") ? entry.path.toLowerCase() : entry.path });
  const old = history.find((entry) => identity(entry) === identity(next));
  if (old && old.lastLaunchedAt > next.lastLaunchedAt) return history;
  return normalizeProjectHistory([{ ...next, favorite: old?.favorite ?? false }, ...history.filter((entry) => identity(entry) !== identity(next))], platform);
}
