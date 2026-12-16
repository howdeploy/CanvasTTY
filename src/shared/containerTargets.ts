import type { SessionEnvironmentChoice } from "./contracts.ts";
import { launchModelProblem } from "./launchModel.ts";
import { isProviderId, type ProviderId } from "./providerCatalog.ts";

/** The target itself stays in local settings. Cards and controllers refer to it by id. */
export interface ContainerTarget {
  id: string;
  engine: "openshell" | "podman";
  provider: ProviderId;
  name: string;
  cwd: string;
  workdir: string;
  gateway?: string;
  workspace?: string;
  runtimeDir?: string;
  agentHome?: string;
  piProvider?: string;
  model?: string;
  /** Explicitly trusted local executable, run without arguments if the gateway is down. */
  startup?: string;
  allowAgents?: boolean;
}

export const CONTAINER_ENVIRONMENT = "canvastty.container";

export function containerChoice(id: string): SessionEnvironmentChoice {
  return { pluginId: CONTAINER_ENVIRONMENT, kind: id };
}

export function isContainerEnvironment(choice: Pick<SessionEnvironmentChoice, "pluginId"> | null | undefined): boolean {
  return choice?.pluginId === CONTAINER_ENVIRONMENT;
}

const namePattern = /^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/;
const pathPattern = /^(?:\/|[a-zA-Z]:[\\/])[^\u0000-\u001f\u007f]{0,4095}$/u;

/** Validate the entire route. Dropping a malformed optional path could select the default store instead. */
export function normalizeContainerTarget(value: unknown): ContainerTarget | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const { id, engine, provider, name, cwd, workdir, gateway, workspace, runtimeDir, agentHome,
    piProvider, model, startup, allowAgents } = value as Partial<ContainerTarget>;
  if (typeof id !== "string" || !/^[a-z0-9][a-z0-9-]{0,31}$/.test(id)
    || (engine !== "openshell" && engine !== "podman") || !isProviderId(provider)
    || typeof name !== "string" || !namePattern.test(name)
    || typeof cwd !== "string" || !pathPattern.test(cwd)
    || typeof workdir !== "string" || !workdir.startsWith("/") || !pathPattern.test(workdir)) return null;
  if (engine === "openshell") {
    if (typeof gateway !== "string" || !namePattern.test(gateway)
      || typeof workspace !== "string" || !namePattern.test(workspace)) return null;
  } else if (gateway || workspace || startup) return null;
  for (const path of [runtimeDir, agentHome, startup]) {
    if (path !== undefined && path !== "" && (typeof path !== "string" || !pathPattern.test(path))) return null;
  }
  if (agentHome && !agentHome.startsWith("/")) return null;
  if (piProvider !== undefined && piProvider !== ""
    && (provider !== "pi" || typeof piProvider !== "string" || !namePattern.test(piProvider))) return null;
  if (model !== undefined && model !== "" && launchModelProblem(provider, model)) return null;
  return {
    id, engine, provider, name, cwd, workdir,
    ...(engine === "openshell" ? { gateway, workspace } : {}),
    ...(runtimeDir ? { runtimeDir } : {}),
    ...(agentHome ? { agentHome } : {}),
    ...(piProvider ? { piProvider } : {}),
    ...(model ? { model } : {}),
    ...(startup ? { startup } : {}),
    ...(allowAgents === true && provider !== "terminal" ? { allowAgents: true } : {})
  };
}

export function normalizeContainerTargets(value: unknown): ContainerTarget[] {
  if (!Array.isArray(value)) return [];
  const targets = new Map<string, ContainerTarget>();
  for (const item of value) {
    const target = normalizeContainerTarget(item);
    if (target && !targets.has(target.id)) targets.set(target.id, target);
  }
  return [...targets.values()];
}
