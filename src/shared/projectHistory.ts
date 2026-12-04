import type { ProjectHistoryEntry, SessionEnvironmentChoice } from "./contracts.ts";

/** Options distinguish accounts/hosts of the same environment kind without changing the launcher's choice. */
export function projectEnvironmentKey(environment?: SessionEnvironmentChoice | null): string {
  return JSON.stringify(environment ? [environment.pluginId, environment.kind,
    Object.entries(environment.options ?? {}).sort(([left], [right]) => left.localeCompare(right))] : null);
}

export function historyPathIdentity(path: string, environment: boolean, platform: string): string {
  const windows = platform === "win32" || platform === "windows";
  if (environment) {
    const withoutDots = path.replace(windows ? /(?:[\\/]\.)+$/ : /(?:\/\.)+$/, "");
    return !withoutDots ? "/" : windows && /^[a-z]:$/i.test(withoutDots) ? `${withoutDots}\\` : withoutDots;
  }
  const separator = windows ? /[\\/]+/ : /\/+/;
  const prefix = windows ? (/^[\\/]{2}/.test(path) ? "\\\\" : /^[\\/]/.test(path) ? "\\" : "") : path.startsWith("/") ? "/" : "";
  const parts = path.split(separator).filter((part) => part && part !== ".");
  const identity = prefix + parts.join(windows ? "\\" : "/");
  if (windows && /^[a-z]:$/i.test(identity)) return `${identity.toLowerCase()}\\`;
  return windows ? identity.toLowerCase() : identity || "/";
}

export function projectHistoryKey(project: Pick<ProjectHistoryEntry, "path" | "environment">): string {
  return JSON.stringify([project.path, projectEnvironmentKey(project.environment)]);
}

export function projectFolderName(path: string, platform: string): string {
  const separators = platform === "win32" ? /[\\/]/ : /\//;
  const parts = path.split(separators).filter(Boolean);
  while (parts.at(-1) === ".") parts.pop();
  return parts.at(-1) || path;
}
