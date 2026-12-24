import type { AgentAccountProfile, AgentProviderId } from "./contracts.ts";

/** Only CLIs with an existing, dedicated account/configuration home are offered. */
export const AGENT_ACCOUNT_HOME_VARIABLES: Partial<Record<AgentProviderId, string>> = Object.freeze({
  codex: "CODEX_HOME",
  claude: "CLAUDE_CONFIG_DIR"
});

export function normalizeAgentAccountProfiles(value: unknown): AgentAccountProfile[] {
  if (!Array.isArray(value)) return [];
  const seen = new Set<string>();
  const result: AgentAccountProfile[] = [];
  for (const candidate of value.slice(0, 64)) {
    if (!candidate || typeof candidate !== "object" || Array.isArray(candidate)) continue;
    const p = candidate as Record<string, unknown>;
    if (typeof p.id !== "string" || !/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,79}$/u.test(p.id) || seen.has(p.id)) continue;
    if (typeof p.provider !== "string" || !Object.hasOwn(AGENT_ACCOUNT_HOME_VARIABLES, p.provider)) continue;
    const name = typeof p.name === "string" ? p.name.trim() : "";
    const homePath = typeof p.homePath === "string" ? p.homePath.trim() : "";
    const binaryPath = typeof p.binaryPath === "string" ? p.binaryPath.trim() : "";
    if (!name || name.length > 80 || /[\u0000-\u001f\u007f]/u.test(name)) continue;
    const executableOnly = p.executableOnly === true;
    if (executableOnly ? (!binaryPath || p.homePath !== "") : !validHomePath(homePath)) continue;
    if (binaryPath && !validHomePath(binaryPath)) continue;
    seen.add(p.id);
    result.push({ id: p.id, name, provider: p.provider as AgentProviderId, homePath,
      ...(executableOnly ? { executableOnly: true } : {}),
      ...(binaryPath ? { binaryPath } : {}), launcherEnabled: p.launcherEnabled !== false, limitsEnabled: !executableOnly && p.limitsEnabled !== false });
  }
  return result;
}

export function validHomePath(path: string): boolean {
  return path.length > 0 && path.length <= 4096 && !/[\u0000-\u001f\u007f]/u.test(path)
    && (/^(?:\/|~\/|[a-zA-Z]:[\\/]|\\\\)/u.test(path));
}

/** A configured custom executable supplies only the account routes explicitly enabled by the person. */
export function hasConfiguredAccountCli(
  profiles: readonly AgentAccountProfile[] | undefined,
  provider: AgentProviderId,
  route: "launcher" | "limits"
): boolean {
  return (profiles ?? []).some(profile => profile.provider === provider && Boolean(profile.binaryPath)
    && (route === "launcher" ? profile.launcherEnabled : profile.limitsEnabled));
}
