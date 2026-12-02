import type { ProjectHistoryEntry, SessionEnvironmentChoice } from "./contracts.ts";

/** Options distinguish accounts/hosts of the same environment kind without changing the launcher's choice. */
export function projectEnvironmentKey(environment?: SessionEnvironmentChoice | null): string {
  return JSON.stringify(environment ? [environment.pluginId, environment.kind,
    Object.entries(environment.options ?? {}).sort(([left], [right]) => left.localeCompare(right))] : null);
}

export function projectHistoryKey(project: Pick<ProjectHistoryEntry, "path" | "environment">): string {
  return JSON.stringify([project.path, projectEnvironmentKey(project.environment)]);
}

export function projectFolderName(path: string, platform: string): string {
  const separators = platform === "win32" ? /[\\/]/ : /\//;
  const parts = path.split(separators).filter(Boolean);
  return parts.at(-1) || path;
}
