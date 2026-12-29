import { availableProfiles, type LaunchProfile } from "../../shared/autoMode.ts";
import type { AgentAccountProfile, AgentProviderId, LimitsSnapshot, PluginLaunchField, ProviderLimitsSnapshot } from "../../shared/contracts.ts";
import { AGENT_PROVIDERS, PROVIDER_CAPABILITIES } from "../../shared/contracts.ts";
import { PROVIDER_LABELS } from "../../shared/providerCatalog.ts";
import type { ContainerTarget } from "../../shared/containerTargets.ts";
import type { ContainerRuntime } from "./ContainerRuntime.ts";
import type { ModelCheckContext, ProviderModelListing } from "./providerModels.ts";
import { launchEffortProblem, launchModelHint, launchModelProblem, reasoningEffortsFor, supportsLaunchModel } from "../../shared/launchModel.ts";

/**
 * What an orchestrator can launch as a subagent, from what CanvasTTY already knows: the provider CLI registry
 * (resolved at startup and on a recheck), the last usage-limits read (never started from here), local model
 * catalogs (ProviderModelCatalog, no CLI waits), and the launch options trusted
 * plugins declared. The optional OpenShell workspace is queried separately by listAgentProviders.
 */

/** Sign-in as the last usage-limits read left it; "unknown" when it was never read for that provider. */
export type ProviderSignIn = "ok" | "signed_out" | "expired" | "unknown";

export interface ProviderDirectoryEntry {
  /** The exact value spawn_agent.provider takes. */
  id: AgentProviderId;
  name: string;
  /** The provider's CLI was found on this computer; null when CanvasTTY cannot tell. */
  installed: boolean | null;
  /** A local CLI, approved profile or live sandbox is available. The remote CLI is checked at launch. */
  available: boolean;
  /** Only ids explicitly enabled for agent launches. No paths or service configuration. */
  containerTargets?: string[];
  signIn: ProviderSignIn;
  /** When the sign-in state was read (ms since the epoch); absent with signIn "unknown". */
  signInCheckedAt?: number;
  /** It can run as a subagent: it takes prompts and its output can be read back. */
  subagent: boolean;
  /** Started with the Orchestrator role, it gets the canvastty_agents tools itself. */
  orchestrator: boolean;
  /** spawn_agent.model: whether this CLI takes one, its format, and the models its CLI listed when known. */
  model: { supported: boolean; format: string; known?: string[]; knownAt?: number; effortsByModel?: ProviderModelListing["effortsByModel"] };
  /** spawn_agent.effort levels this CLI takes; absent when it takes none. */
  efforts?: string[];
  /** The profiles a subagent of it can get here (spawn_agent.profile, never above the orchestrator's own). */
  profiles?: LaunchProfile[];
  /** Plugin launch options it accepts (spawn_agent.launchOptions), by plugin that lets an orchestrator choose them. */
  launchOptions?: Array<{ pluginId: string; plugin: string; fields: Array<{ key: string; kind: PluginLaunchField["kind"]; choices?: string[] }> }>;
}

export interface ProviderDirectory {
  providers: ProviderDirectoryEntry[];
  openShell?: Awaited<ReturnType<ContainerRuntime["agentInventory"]>>;
  /** Plugin tools that pick launch options (such as an account route) for spawn_agent.launchOptions. */
  launchOptionTools?: string[];
  note: string;
}

export interface ProviderDirectorySources {
  openShell?: {
    list(): ReturnType<ContainerRuntime["agentInventory"]>;
    resolve(args: Record<string, unknown>, cwd?: string): Promise<Pick<ContainerTarget, "id" | "provider" | "cwd"> | undefined>;
  };
  /** "available" / "unavailable" from the provider CLI registry; null when there is none. */
  cli(provider: AgentProviderId, account?: AgentAccountProfile): "available" | "unavailable" | null;
  containerTargets?(): readonly ContainerTarget[];
  /** The cached usage-limits snapshot, or null; must not start a read. */
  limits(account?: AgentAccountProfile): LimitsSnapshot | null;
  /** Why the local model or effort is unavailable. May wait for a first OpenCode listing. */
  checkModel?(provider: AgentProviderId, model: string | undefined, context: ModelCheckContext): Promise<string | null>;
  models?(provider: AgentProviderId, account?: AgentAccountProfile): ProviderModelListing | null;
  /** Launch options trusted plugins declared (PluginManager.launchContributors). */
  launchContributors?(): Array<{ pluginId: string; pluginName: string; launch: { appliesTo?: AgentProviderId[]; fields: PluginLaunchField[]; delegable?: boolean } }>;
  /** CanvasTTY's agent isolation can contain an agent here (a CLI without an auto of its own gets auto only inside it). */
  containment?(): boolean;
}

/** Both orchestration transports must validate the same pair before creating a card. */
export async function providerModelProblem(
  provider: AgentProviderId, { model, effort, target, launchOptions }: Record<string, unknown>,
  check: ProviderDirectorySources["checkModel"], account?: AgentAccountProfile
): Promise<string | null> {
  const problem = (model !== undefined ? launchModelProblem(provider, model) : null)
    ?? (effort !== undefined ? launchEffortProblem(provider, effort) : null);
  if (problem) return `${problem} Call list_providers for what ${provider} takes.`;
  if (!check || target !== undefined || (model === undefined && effort === undefined)) return null;
  // A plugin can route a Codex launch to a backend with a different model list.
  if (provider === "codex" && launchOptions !== undefined) return null;
  try {
    return await check(provider, model as string | undefined, { effort: effort as ModelCheckContext["effort"], account });
  } catch { return null; }
}

const NOTE = "Pass one of these ids as spawn_agent.provider; profiles lists the spawn_agent.profile values it takes here (never more than this session's own). Prefer available providers whose signIn is \"ok\"; "
  + "\"unknown\" only means CanvasTTY has not read it yet. If the person names a model, pass it as spawn_agent.model "
  + "in the provider's model.format (model.known lists what its CLI reported, when CanvasTTY has that list; otherwise pass the "
  + "model id the CLI accepts). Use the exact id. Check model.effortsByModel[id] before choosing an effort. "
  + "Omit model and effort to keep CLI defaults. Do not search the filesystem for agent CLIs or their configuration.";

/** A plugin tool whose name says it picks routes or accounts for a launch. */
const LAUNCH_OPTION_TOOL = /__(?:list_routes|pick_route|list_accounts|pick_account)$/;

export async function listAgentProviders(sources: ProviderDirectorySources, pluginTools: readonly string[] = [], account?: AgentAccountProfile): Promise<ProviderDirectory> {
  const directory = listProviderDirectory(sources, pluginTools, account);
  const workspace = await sources.openShell?.list();
  if (workspace) {
    directory.openShell = workspace;
    const entry = directory.providers.find(item => item.id === workspace.provider);
    if (entry?.subagent && workspace.sandboxes.some(item => /^(ready|stopped|starting|provisioning)$/i.test(item.state))) entry.available = true;
    directory.note = "OpenShell: pass sandbox by name or 'auto' without a saved target. Local installed/signIn do not describe the sandbox. "
      + (workspace.problem === "missing-client" ? "The host OpenShell CLI is missing. "
        : workspace.problem ? "Gateway unavailable. A sandbox launch can start a configured gateway. " : "") + directory.note;
  }
  return directory;
}

export function listProviderDirectory(sources: ProviderDirectorySources, pluginTools: readonly string[] = [], account?: AgentAccountProfile): ProviderDirectory {
  let limits: LimitsSnapshot | null = null;
  try { limits = sources.limits(account); } catch { limits = null; }
  const byProvider = new Map<string, ProviderLimitsSnapshot>((limits?.providers ?? []).map((entry) => [entry.provider, entry]));
  const targets = sources.containerTargets?.().filter(target => target.allowAgents) ?? [];
  let contributors: ReturnType<NonNullable<ProviderDirectorySources["launchContributors"]>> = [];
  try { contributors = (sources.launchContributors?.() ?? []).filter((contributor) => contributor.launch.delegable === true); } catch { contributors = []; }
  let containment = false;
  try { containment = sources.containment?.() === true; } catch { containment = false; }
  const providers = AGENT_PROVIDERS.map((id): ProviderDirectoryEntry => {
    const capabilities = PROVIDER_CAPABILITIES[id];
    let cli: "available" | "unavailable" | null;
    try { cli = sources.cli(id, account); } catch { cli = account?.provider === id ? "unavailable" : null; }
    const installed = cli === null ? null : cli === "available";
    const containerTargets = targets.filter(target => target.provider === id).map(target => target.id);
    const subagent = capabilities.send && capabilities.observe;
    const signIn = signInState(byProvider.get(id));
    const supported = supportsLaunchModel(id);
    let known: ProviderModelListing | null = null;
    if (supported && installed !== false) {
      try { known = sources.models?.(id, account) ?? null; } catch { known = null; }
    }
    const levels = known?.effortsByModel ? Object.values(known.effortsByModel) : [];
    const efforts = reasoningEffortsFor(id).filter(effort => !levels.length || levels.some(values => values.includes(effort)));
    const options = contributors
      .filter((contributor) => !contributor.launch.appliesTo || contributor.launch.appliesTo.includes(id))
      .map((contributor) => ({
        pluginId: contributor.pluginId,
        plugin: contributor.pluginName,
        fields: contributor.launch.fields.map((field) => ({
          key: field.key,
          kind: field.kind,
          ...(field.kind === "select" && field.options?.length && field.optionsFrom !== "service"
            ? { choices: field.options.map((option) => option.value) }
            : {})
        }))
      }))
      .filter((contributor) => contributor.fields.length > 0);
    return {
      id,
      name: PROVIDER_LABELS[id],
      installed,
      available: (installed !== false || containerTargets.length > 0) && subagent,
      ...(containerTargets.length ? { containerTargets } : {}),
      signIn: signIn.state,
      ...(signIn.checkedAt !== undefined ? { signInCheckedAt: signIn.checkedAt } : {}),
      subagent,
      orchestrator: capabilities.browser === "mcp",
      model: {
        supported,
        format: launchModelHint(id),
        ...(known && known.models.length > 0 ? { known: known.models, knownAt: known.checkedAt } : {}),
        ...(levels.length ? { effortsByModel: known?.effortsByModel } : {})
      },
      ...(efforts.length > 0 ? { efforts: [...efforts] } : {}),
      profiles: availableProfiles(id, containment).filter((profile) => profile !== "yolo"),
      ...(options.length > 0 ? { launchOptions: options } : {})
    };
  });
  const launchOptionTools = pluginTools.filter((name) => LAUNCH_OPTION_TOOL.test(name));
  return {
    providers,
    ...(launchOptionTools.length > 0 ? { launchOptionTools } : {}),
    note: (targets.length ? "For a container pass one of containerTargets as target, profile normal and the matching project cwd. installed, signIn and model.known describe local CLIs only. " : "") + (launchOptionTools.length > 0
      ? `${NOTE} To launch through a specific plugin account or route, call ${launchOptionTools.join(" or ")} and pass what it returns as spawn_agent.launchOptions.`
      : NOTE)
  };
}

function signInState(entry: ProviderLimitsSnapshot | undefined): { state: ProviderSignIn; checkedAt?: number } {
  if (!entry) return { state: "unknown" };
  if (entry.state === "available") return { state: "ok", checkedAt: entry.fetchedAt };
  const checkedAt = entry.state === "stale" ? entry.failedAt : entry.checkedAt;
  if (entry.reason === "not-authenticated") return { state: "signed_out", checkedAt };
  if (entry.reason === "session-expired") return { state: "expired", checkedAt };
  // A stale entry was read successfully before a later read failed for another reason (a timeout, the network).
  if (entry.state === "stale") return { state: "ok", checkedAt: entry.fetchedAt };
  return { state: "unknown" };
}
