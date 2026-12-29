import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { statSync } from "node:fs";
import { homedir } from "node:os";
import { isAbsolute, join } from "node:path";
import type { AgentAccountProfile, AgentProviderId } from "../../shared/contracts.ts";
import { MAX_LAUNCH_MODEL_LENGTH, reasoningEffortsFor, type ReasoningEffort } from "../../shared/launchModel.ts";
import { accountProfileHome } from "./agentAccountProfiles.ts";
import { readInspectedFile } from "./inspectedConfig.ts";
import { providerChildProcessLaunch, type ProviderChildProcessLaunch, type ProviderCliRegistry } from "./providerCliRegistry.ts";

// Codex already writes a local catalog. Only OpenCode needs a CLI call, run in the background.
const LISTING_COMMANDS: Partial<Record<AgentProviderId, string[]>> = { opencode: ["models"] };
const LISTING_TIMEOUT_MS = 5_000;
const LISTING_TTL_MS = 10 * 60_000;
const MAX_LISTING_BYTES = 512 * 1024;
const MAX_MODELS = 400;
const MAX_CODEX_CACHE_BYTES = 4 * 1024 * 1024;
/** `opencode models` prints one provider/model per line. */
const OPENCODE_MODEL = /^[A-Za-z0-9][\w.@-]*\/[\w.:@/+-]{1,160}$/u;

export interface ProviderModelListing {
  models: string[];
  checkedAt: number;
  effortsByModel?: Record<string, ReasoningEffort[]>;
  configuredModel?: string;
}

export interface ModelCheckContext {
  effort?: ReasoningEffort;
  account?: AgentAccountProfile;
}

/** Project only picker ids and known effort names. The cache also contains account data and full model prompts. */
function codexModels(text: string, modified: number): ProviderModelListing | null {
  let cache;
  try {
    cache = JSON.parse(text);
    assert(Array.isArray(cache?.models) && cache.models.length <= MAX_MODELS, "Invalid Codex model catalog");
  } catch { return null; }
  const models = new Set<string>();
  const effortsByModel: Record<string, ReasoningEffort[]> = Object.create(null);
  for (const entry of cache.models) {
    const id = entry?.slug;
    if (entry?.visibility !== "list" || typeof id !== "string" || id.length > MAX_LAUNCH_MODEL_LENGTH
      || !/^[a-zA-Z0-9][a-zA-Z0-9._:/@+-]*$/u.test(id)) continue;
    models.add(id);
    const levels = entry.supported_reasoning_levels;
    if (!Array.isArray(levels)) continue;
    const advertised = new Set(levels.map(level => level?.effort));
    const efforts = reasoningEffortsFor("codex").filter(level => advertised.has(level));
    if (!levels.length || efforts.length) effortsByModel[id] = efforts;
  }
  if (!models.size) return null;
  const fetched = typeof cache.fetched_at === "string" ? Date.parse(cache.fetched_at) : NaN;
  return { models: [...models], checkedAt: Number.isFinite(fetched) ? fetched : modified, effortsByModel };
}

export type ModelListingRunner = (launch: ProviderChildProcessLaunch, timeoutMs: number) => Promise<string>;

export class ProviderModelCatalog {
  private readonly registry: Pick<ProviderCliRegistry, "get">;
  private readonly run: ModelListingRunner;
  private readonly now: () => number;
  private readonly listings = new Map<AgentProviderId, ProviderModelListing>();
  private readonly running = new Map<AgentProviderId, Promise<void>>();
  private readonly codexHome: string;
  private codexCache?: { path: string; modified: number; size: number; listing: ProviderModelListing | null };
  private generation = 0;

  constructor(registry: Pick<ProviderCliRegistry, "get">, options: { run?: ModelListingRunner; now?: () => number; codexHome?: string } = {}) {
    this.registry = registry;
    this.run = options.run ?? runListing;
    this.now = options.now ?? Date.now;
    this.codexHome = options.codexHome ?? (process.env.CODEX_HOME || join(homedir(), ".codex"));
  }

  /** Clear cached and in-flight listings after the provider CLIs change. */
  providerClisRefreshed(): void {
    this.generation += 1;
    this.codexCache = undefined;
    this.listings.clear();
    this.running.clear();
  }

  /** Whether this provider's models can be listed at all. */
  lists(provider: AgentProviderId): boolean {
    return provider === "codex" || LISTING_COMMANDS[provider] !== undefined;
  }

  private codexListing(account?: AgentAccountProfile): ProviderModelListing | null {
    const home = account?.provider === "codex" && !account.executableOnly ? accountProfileHome(account) : this.codexHome;
    if (!isAbsolute(home)) return null;
    const config = readInspectedFile(join(home, "config.toml"));
    if (config.kind === "uninspectable") return null;
    // shortcut: top-level defaults only, defer to Codex for custom providers and profiles.
    const top = config.kind === "text" ? config.text.split(/^[ \t]*\[/mu, 1)[0] : "";
    if (/^[ \t]*(?:profile|model_catalog_json)[ \t]*=/mu.test(top)
      || /^[ \t]*model_provider[ \t]*=(?![ \t]*["']openai["'])/mu.test(top)) return null;
    const path = join(home, "models_cache.json");
    const info = statSync(path, { throwIfNoEntry: false });
    if (!info?.isFile() || info.size > MAX_CODEX_CACHE_BYTES) return null;
    if (this.codexCache?.path !== path || this.codexCache.modified !== info.mtimeMs || this.codexCache.size !== info.size) {
      const file = readInspectedFile(path, MAX_CODEX_CACHE_BYTES);
      if (file.kind !== "text") return null;
      this.codexCache = { path, modified: info.mtimeMs, size: info.size, listing: codexModels(file.text, info.mtimeMs) };
    }
    const listing = this.codexCache.listing;
    if (!listing) return null;
    const model = /^[ \t]*model[ \t]*=[ \t]*["']([^"'\r\n]+)["']/mu.exec(top)?.[1];
    return { ...structuredClone(listing), ...(model && listing.models.includes(model) ? { configuredModel: model } : {}) };
  }

  /** Read the local Codex cache or start an OpenCode refresh without waiting for its CLI. */
  peek(provider: AgentProviderId, account?: AgentAccountProfile): ProviderModelListing | null {
    if (provider === "codex") {
      try { return this.codexListing(account); } catch { return null; }
    }
    const listing = this.listings.get(provider) ?? null;
    if (this.lists(provider) && (!listing || this.now() - listing.checkedAt >= LISTING_TTL_MS)) void this.refresh(provider);
    return listing ? { models: [...listing.models], checkedAt: listing.checkedAt } : null;
  }

  /** Check a local model and effort. Only OpenCode needs to wait for a first listing when fresh is requested. */
  async unknownModel(provider: AgentProviderId, model: string | undefined, options: ModelCheckContext & { fresh?: boolean } = {}): Promise<string | null> {
    if (!this.lists(provider)) return null;
    if (options.fresh && LISTING_COMMANDS[provider] && !this.listings.has(provider)) await this.refresh(provider);
    return this.unknownModelCached(provider, model, options);
  }

  /** Check only known capabilities. Missing defaults stay with the CLI. */
  unknownModelCached(provider: AgentProviderId, model: string | undefined, context: ModelCheckContext = {}): string | null {
    const listing = this.peek(provider, context.account);
    const id = model ?? listing?.configuredModel;
    if (!listing || !id) return null;
    if (!listing.models.includes(id)) {
      const closest = closestModels(id, listing.models);
      return `${provider} does not list the model ${JSON.stringify(id)}`
        + (provider === "opencode" ? " (its CLI's own model list, `opencode models`), and would fail to start with it." : " in its local catalog.")
        + (closest.length > 0 ? ` Closest: ${closest.join(", ")}.` : "")
        + " Call list_providers for the models it lists.";
    }
    const allowed = listing.effortsByModel?.[id];
    if (context.effort && Array.isArray(allowed) && !allowed.includes(context.effort)) {
      return `${provider} model ${id} does not support effort ${context.effort}. `
        + (allowed.length ? `Supported efforts: ${allowed.join(", ")}.` : "Omit effort for this model.")
        + " Call list_providers for compatible models.";
    }
    return null;
  }

  /** Lists once at a time per provider; resolves when the listing ended (tests and a warm-up may await it). */
  refresh(provider: AgentProviderId): Promise<void> {
    const args = LISTING_COMMANDS[provider];
    if (!args) return Promise.resolve();
    const current = this.running.get(provider);
    if (current) return current;
    const generation = this.generation;
    const listing = (async () => {
      let resolution;
      try { resolution = this.registry.get(provider); } catch { return; }
      if (resolution.state !== "available") return;
      let output: string;
      try { output = await this.run(providerChildProcessLaunch(resolution, args), LISTING_TIMEOUT_MS); } catch { return; }
      if (this.generation !== generation) return;
      const models = [...new Set(output.split(/\r?\n/u).map((line) => line.trim()).filter((line) => OPENCODE_MODEL.test(line)))]
        .slice(0, MAX_MODELS);
      if (models.length > 0) this.listings.set(provider, { models, checkedAt: this.now() });
    })().finally(() => {
      if (this.running.get(provider) === listing) this.running.delete(provider);
    });
    this.running.set(provider, listing);
    return listing;
  }
}

function runListing(launch: ProviderChildProcessLaunch, timeoutMs: number): Promise<string> {
  return new Promise((resolve, reject) => {
    execFile(launch.command, launch.args, {
      env: { ...process.env, ...launch.environment },
      timeout: timeoutMs,
      maxBuffer: MAX_LISTING_BYTES,
      windowsHide: true,
      ...(launch.windowsVerbatimArguments ? { windowsVerbatimArguments: true } : {})
    }, (error, stdout) => (error ? reject(error) : resolve(String(stdout))));
  });
}

/** Up to five listed ids nearest to the asked one: the same provider prefix first, then shared words, then edit distance. */
export function closestModels(model: string, models: readonly string[], limit = 5): string[] {
  const wanted = model.toLowerCase();
  const slash = wanted.indexOf("/");
  const prefix = slash > 0 ? wanted.slice(0, slash + 1) : "";
  const name = slash > 0 ? wanted.slice(slash + 1) : wanted;
  // Keep dotted versions together so an inverted id like "astra-6.3" prefers the matching release.
  const words = name.match(/\d+(?:\.\d+)+|[a-z0-9]{2,}/gu) ?? [];
  const scored = models.map((candidate) => {
    const lower = candidate.toLowerCase();
    const candidateName = lower.includes("/") ? lower.slice(lower.indexOf("/") + 1) : lower;
    const samePrefix = prefix !== "" && lower.startsWith(prefix);
    const shared = words.filter((word) => candidateName.includes(word)).length;
    const contains = candidateName.includes(name) || name.includes(candidateName);
    return { candidate, samePrefix, shared, contains, distance: editDistance(name, candidateName) };
  });
  return scored
    .filter((entry) => entry.samePrefix || entry.shared > 0 || entry.contains)
    .sort((a, b) => Number(b.samePrefix) - Number(a.samePrefix) || Number(b.contains) - Number(a.contains)
      || b.shared - a.shared || a.distance - b.distance || a.candidate.localeCompare(b.candidate))
    .slice(0, limit)
    .map((entry) => entry.candidate);
}

function editDistance(a: string, b: string): number {
  const row = Array.from({ length: b.length + 1 }, (_value, index) => index);
  for (let i = 1; i <= a.length; i += 1) {
    let previous = row[0]!;
    row[0] = i;
    for (let j = 1; j <= b.length; j += 1) {
      const current = row[j]!;
      row[j] = Math.min(row[j]! + 1, row[j - 1]! + 1, previous + (a[i - 1] === b[j - 1] ? 0 : 1));
      previous = current;
    }
  }
  return row[b.length]!;
}
