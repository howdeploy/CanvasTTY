import { execFile, spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { createServer } from "node:net";
import { homedir, userInfo } from "node:os";
import { join, resolve } from "node:path";
import type {
  AgentAccountProfile,
  LimitProviderId,
  LimitSource,
  LimitUnavailableReason,
  LimitWindow,
  LimitsSnapshot,
  ProviderLimitsSnapshot
} from "../../shared/contracts";
import {
  providerChildProcessLaunch,
  type AvailableProviderCli,
  type ProviderCliRegistry
} from "./providerCliRegistry.ts";
import { accountProfileBaseEnvironment, accountProfileCli } from "./agentAccountProfiles.ts";
import { NdjsonLineReader } from "../../agent-runtime/ndjson.mjs";
import { codexRateLimitsNetworkUrl, codexSystemProxyEnvironment, type ResolveSystemProxy } from "./codexSystemProxy.ts";

const CACHE_TTL_MS = 60_000;
const REQUEST_TIMEOUT_MS = 15_000;
const ANTIGRAVITY_TIMEOUT_MS = 25_000;
const RATE_LIMIT_BACKOFF_MS = 5 * 60_000;
// `codex app-server` holds ~120 MB while it runs and `kimi web` holds ~390 MB.
// Both are started lazily on demand and stopped after a short idle window so they
// do not stay resident between periodic limit refreshes.
const CODEX_IDLE_MS = 45_000;
const KIMI_IDLE_MS = 15_000;
const MAX_LINE_BYTES = 1_048_576;
const MAX_BUFFER_BYTES = MAX_LINE_BYTES * 2;
const MAX_WINDOWS = 12;
const CLAUDE_USAGE_URL = "https://api.anthropic.com/api/oauth/usage";
const CLAUDE_KEYCHAIN_SERVICE = "Claude Code-credentials";
const OPENCODE_GO_USAGE_URL = "https://opencode.ai/zen/go/v1/usage";
const GROK_BILLING_URL = "https://cli-chat-proxy.grok.com/v1/billing?format=credits";
const LIMIT_PROVIDERS: readonly LimitProviderId[] = ["codex", "claude", "qwen", "kimi", "opencode", "grok", "antigravity"];

interface CacheEntry<T = LimitsSnapshot> {
  cachedAt: number;
  value: T;
}

export interface LimitsServiceOptions {
  /** Named native accounts; each has its own CLI environment and quota cache. */
  accountProfiles?: () => readonly AgentAccountProfile[];
  codexIdleMs?: number;
  /** Optional Chromium proxy resolver for Windows' limits-only Codex subprocess. */
  resolveCodexProxy?: ResolveSystemProxy;
  /** Environment used to locate CODEX_HOME; defaults to the one the Codex app-server inherits. */
  environment?: Readonly<Record<string, string | undefined>>;
  homeDirectory?: string;
  cacheTtlMs?: number;
  claude?: Omit<ClaudeUsageReadOptions, "onScope">;
}

interface JsonRpcResponse {
  id?: unknown;
  result?: unknown;
  error?: unknown;
}

interface RawLimitBucket {
  snapshot: Record<string, unknown>;
  isDefaultBucket: boolean;
}

interface PendingRequest {
  method: string;
  resolve(value: unknown): void;
  reject(error: LimitsAdapterError): void;
  timer: NodeJS.Timeout;
}

interface GrokCredential {
  token: string;
  authMode: number;
  expiresAt: number;
  sessionExpired: boolean;
}

async function codexConfigurationFingerprint(home: string): Promise<string | null> {
  return readFile(join(home, "config.toml"))
    .then(contents => createHash("sha256").update(contents).digest("hex")).catch(() => null);
}

export class LimitsService {
  private codex: CodexAppServerClient;
  private kimi: KimiWebUsageClient;
  private readonly providerClis: ProviderCliRegistry;
  private readonly clientVersion: string;
  private readonly cacheTtlMs: number;
  private readonly codexHome: string;
  private readonly claudeOptions: Omit<ClaudeUsageReadOptions, "onScope">;
  private readonly options: LimitsServiceOptions;
  private readonly environment: Readonly<Record<string, string | undefined>>;
  private accountProfiles: readonly AgentAccountProfile[] = [];
  private accountProfilesFingerprint = "";
  private accountProfilesRevision = 0;
  private readonly accountServices = new Map<string, { fingerprint: string; service: LimitsService }>();
  // Limit account probes to two at a time; children stop their Codex process immediately after a read.
  private readonly accountReadLanes: Promise<unknown>[] = [Promise.resolve(), Promise.resolve()];
  private nextAccountReadLane = 0;
  private cache: CacheEntry | null = null;
  private inFlight: Promise<LimitsSnapshot> | null = null;
  private readonly providerCache = new Map<LimitProviderId, CacheEntry<ProviderLimitsSnapshot>>();
  private readonly providerLoads = new Map<LimitProviderId, Promise<ProviderLimitsSnapshot>>();
  // undefined until the first Codex read; null when that read found no account.
  private lastCodexScope: string | null | undefined = undefined;
  private lastCodexConfiguration: string | null | undefined = undefined;
  private lastGoodCodex: Extract<ProviderLimitsSnapshot, { state: "available" }> | null = null;
  private lastGoodClaude: Extract<ProviderLimitsSnapshot, { state: "available" }> | null = null;
  private claudeBackoff: { scope: string; retryAt: number } | null = null;
  private lastGoodKimi: Extract<ProviderLimitsSnapshot, { state: "available" }> | null = null;
  private lastGoodOpenCode: Extract<ProviderLimitsSnapshot, { state: "available" }> | null = null;
  private lastGoodGrok: Extract<ProviderLimitsSnapshot, { state: "available" }> | null = null;
  private lastGoodAntigravity: Extract<ProviderLimitsSnapshot, { state: "available" }> | null = null;
  private disposed = false;

  private readonly codexIdleMs: number;
  private readonly resolveCodexProxy?: ResolveSystemProxy;

  constructor(providerClis: ProviderCliRegistry, clientVersion = "unknown", options: LimitsServiceOptions = {}) {
    this.providerClis = providerClis;
    this.clientVersion = clientVersion;
    this.codexIdleMs = options.codexIdleMs ?? CODEX_IDLE_MS;
    this.resolveCodexProxy = options.resolveCodexProxy;
    this.cacheTtlMs = options.cacheTtlMs ?? CACHE_TTL_MS;
    const environment = options.environment ?? process.env;
    this.codexHome = environment.CODEX_HOME || join(options.homeDirectory ?? homedir(), ".codex");
    this.claudeOptions = options.claude ?? {};
    this.options = options;
    this.environment = environment;
    this.codex = new CodexAppServerClient(availableCli(providerClis, "codex"), clientVersion, this.codexIdleMs, this.resolveCodexProxy, environment);
    this.kimi = new KimiWebUsageClient(availableCli(providerClis, "kimi"));
  }

  async get(): Promise<LimitsSnapshot> {
    this.syncAccountProfiles();
    const revision = this.accountProfilesRevision;
    const now = Date.now();
    if (this.cache && now - this.cache.cachedAt < this.cacheTtlMs) {
      return structuredClone(this.cache.value);
    }

    if (!this.inFlight) {
      const request = this.refresh().finally(() => {
        if (this.inFlight === request) this.inFlight = null;
      });
      this.inFlight = request;
    }

    const snapshot = await this.inFlight;
    this.syncAccountProfiles();
    return revision === this.accountProfilesRevision ? structuredClone(snapshot) : this.get();
  }

  /**
   * The last snapshot a read produced, however old, without starting one: no process, file or network access.
   * Null before the first read finished (or after the provider CLIs changed).
   */
  peek(): LimitsSnapshot | null {
    this.syncAccountProfiles();
    return this.cache ? structuredClone(this.cache.value) : null;
  }

  /**
   * Reads the requested providers' selected named accounts, or their default account
   * when no named profiles exist. Other providers are never started.
   */
  async getProviders(providers: readonly LimitProviderId[]): Promise<LimitsSnapshot> {
    this.syncAccountProfiles();
    const revision = this.accountProfilesRevision;
    if (providers.length === 0) {
      return { fetchedAt: Date.now(), providers: [] };
    }
    if (this.options.accountProfiles) {
      const values = await this.readConfiguredProviders(providers, Date.now());
      this.syncAccountProfiles();
      return revision === this.accountProfilesRevision
        ? structuredClone({ fetchedAt: Date.now(), providers: values }) : this.getProviders(providers);
    }
    return this.getDefaultProviders(providers);
  }

  /** Cached quotas for the account a session would delegate with; never starts a read. */
  peekForAccount(profile?: AgentAccountProfile): LimitsSnapshot | null {
    this.syncAccountProfiles();
    const providers = [...this.providerCache.values()].map(entry => structuredClone(entry.value));
    if (profile) {
      const entry = this.accountServices.get(profile.id);
      const cached = entry?.fingerprint === accountConnectionIdentity(profile) ? entry.service.providerCache.get(profile.provider as LimitProviderId) : undefined;
      const index = providers.findIndex(value => value.provider === profile.provider);
      if (index >= 0) providers.splice(index, 1);
      if (cached) providers.push({ ...structuredClone(cached.value), accountProfileId: profile.id, accountProfileName: profile.name });
    }
    return providers.length ? { fetchedAt: Date.now(), providers } : null;
  }

  /**
   * Legacy consumers without an account-selection contract keep their original native
   * defaults. A named profile must never silently become their first account.
   */
  async getDefaultProviders(providers: readonly LimitProviderId[]): Promise<LimitsSnapshot> {
    const checkedAt = Date.now();
    const values = await Promise.all(providers.map(provider => this.loadShared(provider, checkedAt)));
    return structuredClone({ fetchedAt: Date.now(), providers: values });
  }

  getDefault(): Promise<LimitsSnapshot> {
    return this.getDefaultProviders(LIMIT_PROVIDERS);
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.codex.dispose();
    this.kimi.dispose();
    this.clearAccountServices();
  }

  async providerClisRefreshed(): Promise<void> {
    await this.inFlight?.catch(() => undefined);
    await Promise.allSettled([...this.providerLoads.values()]);
    if (this.disposed) return;
    this.clearAccountServices();
    this.accountProfilesRevision += 1;
    this.codex.dispose();
    this.kimi.dispose();
    this.codex = new CodexAppServerClient(availableCli(this.providerClis, "codex"), this.clientVersion, this.codexIdleMs, this.resolveCodexProxy, this.environment);
    this.kimi = new KimiWebUsageClient(availableCli(this.providerClis, "kimi"));
    this.cache = null;
    this.providerCache.clear();
    this.lastCodexScope = undefined;
    this.lastCodexConfiguration = undefined;
    this.lastGoodCodex = null;
    this.lastGoodClaude = null;
    this.lastGoodKimi = null;
    this.lastGoodOpenCode = null;
    this.lastGoodGrok = null;
    this.lastGoodAntigravity = null;
  }

  private async refresh(): Promise<LimitsSnapshot> {
    const revision = this.accountProfilesRevision;
    const checkedAt = Date.now();
    const providers = await this.readConfiguredProviders(LIMIT_PROVIDERS, checkedAt);
    const value: LimitsSnapshot = {
      fetchedAt: Date.now(),
      providers
    };

    if (!this.disposed && revision === this.accountProfilesRevision) this.cache = { cachedAt: Date.now(), value };
    return value;
  }

  private clearAccountServices(): void {
    for (const { service } of this.accountServices.values()) service.dispose();
    this.accountServices.clear();
  }

  /** A settings-only operation: peek never touches credentials or starts a process. */
  private syncAccountProfiles(): void {
    if (!this.options.accountProfiles) return;
    const profiles = this.options.accountProfiles();
    const fingerprint = JSON.stringify(profiles);
    if (fingerprint === this.accountProfilesFingerprint) return;
    this.accountProfilesFingerprint = fingerprint;
    this.accountProfiles = structuredClone(profiles);
    this.accountProfilesRevision += 1;
    this.cache = null;
    this.inFlight = null;
    for (const [id, entry] of this.accountServices) {
      const profile = profiles.find(candidate => candidate.id === id && candidate.limitsEnabled);
      if (!profile || accountConnectionIdentity(profile) !== entry.fingerprint) {
        entry.service.dispose();
        this.accountServices.delete(id);
      }
    }
  }

  private async readConfiguredProviders(providers: readonly LimitProviderId[], checkedAt: number): Promise<ProviderLimitsSnapshot[]> {
    const groups = await Promise.all(providers.map(async provider => {
      const profiles = this.accountProfiles.filter(profile => profile.provider === provider);
      if (profiles.length === 0) return [await this.loadShared(provider, checkedAt)];
      return Promise.all(profiles.filter(profile => profile.limitsEnabled).map(profile => this.readAccountProfile(profile, provider, checkedAt)));
    }));
    return groups.flat();
  }

  private readAccountProfile(profile: AgentAccountProfile, provider: LimitProviderId, checkedAt: number): Promise<ProviderLimitsSnapshot> {
    const lane = this.nextAccountReadLane++ % this.accountReadLanes.length;
    const reading = this.accountReadLanes[lane].then(async (): Promise<ProviderLimitsSnapshot> => {
      const identity = { accountProfileId: profile.id, accountProfileName: profile.name };
      const source: LimitSource = provider === "codex" ? "codex-app-server" : "claude-usage-api";
      if (this.disposed) return { ...unavailable(provider, source, "protocol-error", checkedAt), ...identity };
      // A queued request may have been removed while another account was being read.
      this.syncAccountProfiles();
      if (!this.accountProfiles.some(candidate => candidate.id === profile.id && JSON.stringify(candidate) === JSON.stringify(profile))) {
        return { ...unavailable(provider, source, "protocol-error", checkedAt), ...identity };
      }
      try {
        let entry = this.accountServices.get(profile.id);
        if (!entry) {
          const cli = accountProfileCli(this.providerClis, profile);
          const registry = { ...this.providerClis, get: (id: Parameters<ProviderCliRegistry["get"]>[0]) => id === profile.provider ? cli : this.providerClis.get(id) };
          const environment = accountProfileBaseEnvironment(profile, this.environment);
          const service = new LimitsService(registry, this.clientVersion, {
            ...this.options, accountProfiles: undefined, environment, codexIdleMs: 0,
            claude: { ...this.options.claude, environment,
              ...(profile.provider === "claude" ? { configRoot: environment.CLAUDE_CONFIG_DIR } : {}) }
          });
          entry = { fingerprint: accountConnectionIdentity(profile), service };
          this.accountServices.set(profile.id, entry);
        }
        const snapshot = (await entry.service.getProviders([provider])).providers[0];
        return { ...snapshot, ...identity };
      } catch {
        return { ...unavailable(provider, source, "protocol-error", checkedAt), ...identity };
      }
    });
    this.accountReadLanes[lane] = reading.catch(() => undefined);
    return reading;
  }

  /** One request per provider at a time, reused while younger than the cache interval. */
  private loadShared(provider: LimitProviderId, checkedAt: number): Promise<ProviderLimitsSnapshot> {
    const cached = this.providerCache.get(provider);
    if (cached && Date.now() - cached.cachedAt < this.cacheTtlMs) return Promise.resolve(cached.value);
    let load = this.providerLoads.get(provider);
    if (!load) {
      load = this.loadProvider(provider, checkedAt).then((value) => {
        this.providerCache.set(provider, { cachedAt: Date.now(), value });
        return value;
      }).finally(() => {
        this.providerLoads.delete(provider);
      });
      this.providerLoads.set(provider, load);
    }
    return load;
  }

  private loadProvider(provider: LimitProviderId, checkedAt: number): Promise<ProviderLimitsSnapshot> {
    switch (provider) {
      case "codex": return this.loadCodex(checkedAt);
      case "claude": return this.loadClaude(checkedAt);
      case "qwen": return this.loadQwen(checkedAt);
      case "kimi": return this.loadKimi(checkedAt);
      case "opencode": return this.loadOpenCode(checkedAt);
      case "grok": return this.loadGrok(checkedAt);
      case "antigravity": return this.loadAntigravity(checkedAt);
    }
  }

  private async loadCodex(checkedAt: number): Promise<ProviderLimitsSnapshot> {
    if (this.providerClis.get("codex").state === "unavailable") {
      return unavailable("codex", "codex-app-server", "cli-not-found", checkedAt);
    }
    if (this.disposed) {
      return unavailable("codex", "codex-app-server", "protocol-error", checkedAt);
    }

    let requestScope: string | null | undefined;
    let requestConfiguration: string | null | undefined;
    try {
      // The account is bound around the request: a login change before, during or since
      // the previous read cannot be attributed, so that observation stays account-unknown.
      const before = await readCodexAccountScope(this.codexHome);
      requestScope = before;
      const accountChanged = this.lastCodexScope !== undefined && before !== this.lastCodexScope;
      this.lastCodexScope = before;
      // The app-server captures the provider/profile configuration at startup too.
      // Keep only a fingerprint: configuration can contain private provider settings.
      const configuration = await codexConfigurationFingerprint(this.codexHome);
      requestConfiguration = configuration;
      const configurationChanged = this.lastCodexConfiguration !== undefined && configuration !== this.lastCodexConfiguration;
      this.lastCodexConfiguration = configuration;
      if (accountChanged || configurationChanged) this.codex.restart();
      if (accountChanged || configurationChanged) this.lastGoodCodex = null;
      const raw = await this.codex.readRateLimits();
      const after = await readCodexAccountScope(this.codexHome);
      if (configuration !== await codexConfigurationFingerprint(this.codexHome)) {
        this.lastGoodCodex = null;
        throw new LimitsAdapterError("protocol-error");
      }
      const windows = normalizeCodexLimits(raw);
      if (windows.length === 0) throw new LimitsAdapterError("not-authenticated");

      const available: Extract<ProviderLimitsSnapshot, { state: "available" }> = {
        provider: "codex",
        state: "available",
        source: "codex-app-server",
        fetchedAt: Date.now(),
        windows,
        accountScope: !accountChanged && before !== null && before === after ? before : null
      };
      // A response spanning a login change is unscoped and cannot seed the stale cache.
      this.lastGoodCodex = before === after ? available : null;
      return available;
    } catch (error) {
      if ((requestScope !== undefined && requestScope !== await readCodexAccountScope(this.codexHome))
        || (requestConfiguration !== undefined && requestConfiguration !== await codexConfigurationFingerprint(this.codexHome))) {
        this.lastGoodCodex = null;
        return unavailable("codex", "codex-app-server", "protocol-error", checkedAt);
      }
      const reason = adapterReason(error);
      console.warn(`CanvasTTY codex limits read failed (${reason}):`, error instanceof Error ? error.message : String(error));
      // API-backed profiles cannot retain subscription quotas from an earlier configuration.
      if (reason === "api-profile") this.lastGoodCodex = null;
      if (this.lastGoodCodex) {
        return {
          ...this.lastGoodCodex,
          state: "stale",
          failedAt: Date.now(),
          reason
        };
      }
      return unavailable("codex", "codex-app-server", reason, checkedAt);
    }
  }

  private async loadClaude(checkedAt: number): Promise<ProviderLimitsSnapshot> {
    if (this.providerClis.get("claude").state === "unavailable") {
      return unavailable("claude", "claude-usage-api", "cli-not-found", checkedAt);
    }
    let accountScope: string | null = null;
    try {
      const raw = await readClaudeUsage(this.clientVersion, {
        ...this.claudeOptions,
        onScope: (scope) => {
          accountScope = scope;
          if (this.lastGoodClaude?.accountScope !== scope) this.lastGoodClaude = null;
          if (this.claudeBackoff?.scope !== scope) this.claudeBackoff = null;
          if (this.claudeBackoff?.scope === scope && this.claudeBackoff.retryAt > Date.now()) {
            throw new LimitsAdapterError("rate-limited", this.claudeBackoff.retryAt);
          }
        }
      });
      if (!await this.claudeScopeMatches(accountScope)) {
        return unavailable("claude", "claude-usage-api", "protocol-error", checkedAt);
      }
      const windows = normalizeClaudeLimits(raw);
      if (windows.length === 0) throw new LimitsAdapterError("protocol-error");

      const available: Extract<ProviderLimitsSnapshot, { state: "available" }> = {
        provider: "claude",
        state: "available",
        source: "claude-usage-api",
        fetchedAt: Date.now(),
        windows,
        accountScope
      };
      this.claudeBackoff = null;
      this.lastGoodClaude = available;
      return available;
    } catch (error) {
      if (accountScope !== null && !await this.claudeScopeMatches(accountScope)) {
        return unavailable("claude", "claude-usage-api", "protocol-error", checkedAt);
      }
      const reason = adapterReason(error);
      // Stale data is valid only for a still-known credential and a transient failure.
      // Missing/changed credentials or an auth rejection invalidate its prior quota.
      if (accountScope === null || this.lastGoodClaude?.accountScope !== accountScope
        || reason === "not-authenticated" || reason === "session-expired") this.lastGoodClaude = null;
      if (reason === "rate-limited" && accountScope) {
        this.claudeBackoff = { scope: accountScope,
          retryAt: error instanceof LimitsAdapterError && error.retryAt !== undefined
            ? error.retryAt : Date.now() + RATE_LIMIT_BACKOFF_MS };
      }
      if (this.lastGoodClaude) {
        return {
          ...this.lastGoodClaude,
          state: "stale",
          failedAt: Date.now(),
          reason
        };
      }
      return unavailable("claude", "claude-usage-api", reason, checkedAt);
    }
  }

  /** Bind a completed request to the same local credential that authorized it. */
  private async claudeScopeMatches(scope: string | null): Promise<boolean> {
    const currentScope = await readClaudeAccessToken(this.claudeOptions)
      .then(token => accountScopeFingerprint("claude", token), () => null);
    if (scope !== null && scope === currentScope) return true;
    this.lastGoodClaude = null;
    this.claudeBackoff = null;
    return false;
  }

  private async loadKimi(checkedAt: number): Promise<ProviderLimitsSnapshot> {
    if (this.providerClis.get("kimi").state === "unavailable") {
      return unavailable("kimi", "kimi-usage-api", "cli-not-found", checkedAt);
    }
    try {
      const raw = await this.kimi.readUsage();
      const windows = normalizeKimiLimits(raw);
      if (windows.length === 0) throw new LimitsAdapterError("protocol-error");

      const available: Extract<ProviderLimitsSnapshot, { state: "available" }> = {
        provider: "kimi",
        state: "available",
        source: "kimi-usage-api",
        fetchedAt: Date.now(),
        windows
      };
      this.lastGoodKimi = available;
      return available;
    } catch (error) {
      const reason = adapterReason(error);
      if (this.lastGoodKimi) {
        return {
          ...this.lastGoodKimi,
          state: "stale",
          failedAt: Date.now(),
          reason
        };
      }
      return unavailable("kimi", "kimi-usage-api", reason, checkedAt);
    }
  }

  private async loadQwen(checkedAt: number): Promise<ProviderLimitsSnapshot> {
    if (this.providerClis.get("qwen").state === "unavailable") {
      return unavailable("qwen", "qwen-cli", "cli-not-found", checkedAt);
    }
    // Qwen Code can use Alibaba Coding Plan, arbitrary OpenAI-compatible APIs,
    // or local models. Its CLI exposes no provider-neutral read-only quota
    // protocol, so CanvasTTY must not synthesize one usage value for all of them.
    return unavailable("qwen", "qwen-cli", "unsupported-protocol", checkedAt);
  }

  private async loadOpenCode(checkedAt: number): Promise<ProviderLimitsSnapshot> {
    if (this.providerClis.get("opencode").state === "unavailable") {
      return unavailable("opencode", "opencode-go-usage-api", "cli-not-found", checkedAt);
    }
    try {
      const raw = await readOpenCodeGoUsage(this.clientVersion);
      const windows = normalizeOpenCodeGoLimits(raw);
      if (windows.length === 0) throw new LimitsAdapterError("protocol-error");

      const available: Extract<ProviderLimitsSnapshot, { state: "available" }> = {
        provider: "opencode",
        state: "available",
        source: "opencode-go-usage-api",
        fetchedAt: Date.now(),
        windows
      };
      this.lastGoodOpenCode = available;
      return available;
    } catch (error) {
      const reason = adapterReason(error);
      if (this.lastGoodOpenCode) {
        return {
          ...this.lastGoodOpenCode,
          state: "stale",
          failedAt: Date.now(),
          reason
        };
      }
      return unavailable("opencode", "opencode-go-usage-api", reason, checkedAt);
    }
  }

  private async loadGrok(checkedAt: number): Promise<ProviderLimitsSnapshot> {
    if (this.providerClis.get("grok").state === "unavailable") {
      return unavailable("grok", "grok-billing-api", "cli-not-found", checkedAt);
    }
    try {
      const raw = await readGrokUsage(this.clientVersion);
      const windows = normalizeGrokLimits(raw);
      if (windows.length === 0) throw new LimitsAdapterError("protocol-error");

      const available: Extract<ProviderLimitsSnapshot, { state: "available" }> = {
        provider: "grok",
        state: "available",
        source: "grok-billing-api",
        fetchedAt: Date.now(),
        windows
      };
      this.lastGoodGrok = available;
      return available;
    } catch (error) {
      const reason = adapterReason(error);
      if (this.lastGoodGrok) {
        return {
          ...this.lastGoodGrok,
          state: "stale",
          failedAt: Date.now(),
          reason
        };
      }
      return unavailable("grok", "grok-billing-api", reason, checkedAt);
    }
  }

  private async loadAntigravity(checkedAt: number): Promise<ProviderLimitsSnapshot> {
    const cli = availableCli(this.providerClis, "antigravity");
    if (!cli) {
      return unavailable("antigravity", "antigravity-cli", "cli-not-found", checkedAt);
    }
    if (this.disposed) {
      return unavailable("antigravity", "antigravity-cli", "protocol-error", checkedAt);
    }
    try {
      const output = await readAntigravityUsage(cli);
      const windows = normalizeAntigravityLimits(output);
      if (windows.length === 0) {
        const snippet = output.replace(/\s+/g, " ").trim().slice(0, 240);
        throw new LimitsAdapterError("protocol-error", undefined, `empty/unparsed output (${cli.executable}): ${snippet || "<empty>"}`);
      }

      const available: Extract<ProviderLimitsSnapshot, { state: "available" }> = {
        provider: "antigravity",
        state: "available",
        source: "antigravity-cli",
        fetchedAt: Date.now(),
        windows
      };
      this.lastGoodAntigravity = available;
      return available;
    } catch (error) {
      const reason = adapterReason(error);
      console.warn(`CanvasTTY antigravity limits read failed (${reason}):`, error instanceof Error ? error.message : String(error));
      if (this.lastGoodAntigravity) {
        return {
          ...this.lastGoodAntigravity,
          state: "stale",
          failedAt: Date.now(),
          reason
        };
      }
      return unavailable("antigravity", "antigravity-cli", reason, checkedAt);
    }
  }
}

export interface ClaudeUsageReadOptions {
  configRoot?: string;
  environment?: Readonly<Record<string, string | undefined>>;
  platform?: NodeJS.Platform;
  homeDirectory?: string;
  account?: string;
  keychainRequest?: (service: string, account: string) => Promise<string>;
  request?: (
    url: string,
    accessToken: string,
    additionalHeaders: Record<string, string>
  ) => Promise<unknown>;
  /**
   * Receives a one-way fingerprint of the OAuth credential used for this request, never
   * the credential. A token refresh starts a new epoch: it separates credentials
   * conservatively but is not a permanent account identity.
   */
  onScope?: (scope: string) => void;
}

export async function readClaudeUsage(
  clientVersion: string,
  options: ClaudeUsageReadOptions = {}
): Promise<unknown> {
  const accessToken = await readClaudeAccessToken(options);
  options.onScope?.(accountScopeFingerprint("claude", accessToken));

  return (options.request ?? fetchUsageJson)(CLAUDE_USAGE_URL, accessToken, {
    "anthropic-beta": "oauth-2025-04-20",
    "user-agent": `canvastty/${clientVersion}`
  });
}

async function readClaudeAccessToken(options: ClaudeUsageReadOptions): Promise<string> {
  const environment = options.environment ?? process.env;
  const defaultConfigRoot = join(options.homeDirectory ?? homedir(), ".claude");
  const configRoot = (options.configRoot ?? environment.CLAUDE_CONFIG_DIR) || defaultConfigRoot;
  const credentials = await readClaudeCredentials(configRoot, defaultConfigRoot, environment, options);
  const oauth = isRecord(credentials.claudeAiOauth) ? credentials.claudeAiOauth : null;
  const accessToken = cleanSecret(oauth?.accessToken);
  // Missing credentials describe only this runtime user; they do not prove anything about the user's plan.
  if (!accessToken) throw new LimitsAdapterError("not-authenticated");
  return accessToken;
}

async function readClaudeCredentials(
  configRoot: string,
  defaultConfigRoot: string,
  environment: Readonly<Record<string, string | undefined>>,
  options: ClaudeUsageReadOptions
): Promise<Record<string, unknown>> {
  if ((options.platform ?? process.platform) !== "darwin") {
    return readCredentialFile(join(configRoot, ".credentials.json"), "not-authenticated");
  }

  const secureStorageRoot = Object.hasOwn(environment, "CLAUDE_SECURESTORAGE_CONFIG_DIR")
    ? environment.CLAUDE_SECURESTORAGE_CONFIG_DIR || defaultConfigRoot
    : configRoot;
  const service = secureStorageRoot === defaultConfigRoot
    ? CLAUDE_KEYCHAIN_SERVICE
    : `${CLAUDE_KEYCHAIN_SERVICE}-${createHash("sha256")
        .update(secureStorageRoot.normalize("NFC"))
        .digest("hex")
        .slice(0, 8)}`;
  const account = options.account ?? userInfo().username;
  const keychainRequest = options.keychainRequest ?? readMacOSClaudeCredentials;

  try {
    const parsed: unknown = JSON.parse(await keychainRequest(service, account));
    if (!isRecord(parsed)) throw new LimitsAdapterError("protocol-error");
    return parsed;
  } catch (error) {
    if (error instanceof LimitsAdapterError) throw error;
    throw new LimitsAdapterError(keychainErrorReason(error));
  }
}

function keychainErrorReason(error: unknown): LimitUnavailableReason {
  if (!isRecord(error)) return "protocol-error";
  if (error.killed === true || error.code === "ETIMEDOUT") return "timeout";
  if (error.code === 44 || error.code === "44") return "not-authenticated";
  return "protocol-error";
}

function readMacOSClaudeCredentials(service: string, account: string): Promise<string> {
  return new Promise((resolve, reject) => {
    execFile(
      "/usr/bin/security",
      ["find-generic-password", "-s", service, "-a", account, "-w"],
      { encoding: "utf8", maxBuffer: MAX_LINE_BYTES, timeout: REQUEST_TIMEOUT_MS },
      (error, stdout) => {
        if (error) reject(error);
        else resolve(stdout);
      }
    );
  });
}

async function readOpenCodeGoUsage(clientVersion: string): Promise<unknown> {
  const credentials = await readFirstCredentialFile(openCodeAuthPaths(), "subscription-required");
  const go = isRecord(credentials["opencode-go"]) ? credentials["opencode-go"] : null;
  const accessToken = cleanSecret(go?.key);
  if (!accessToken) throw new LimitsAdapterError("subscription-required");

  return fetchUsageJson(OPENCODE_GO_USAGE_URL, accessToken, {
    "user-agent": `canvastty/${clientVersion}`
  });
}

async function readGrokUsage(clientVersion: string): Promise<unknown> {
  const configRoot = process.env.GROK_HOME || join(homedir(), ".grok");
  const credentials = await readCredentialFile(join(configRoot, "auth.json"), "not-authenticated");
  const credential = selectGrokCredential(credentials);
  if (!credential) throw new LimitsAdapterError("not-authenticated");
  if (credential.sessionExpired) throw new LimitsAdapterError("session-expired");

  return fetchUsageJson(GROK_BILLING_URL, credential.token, {
    "x-xai-token-auth": "xai-grok-cli",
    "user-agent": `canvastty/${clientVersion}`
  });
}

function openCodeAuthPaths(): string[] {
  const paths: string[] = [];
  if (process.env.XDG_DATA_HOME) {
    paths.push(join(process.env.XDG_DATA_HOME, "opencode", "auth.json"));
  }
  if (process.platform === "darwin") {
    paths.push(join(homedir(), "Library", "Application Support", "opencode", "auth.json"));
  } else if (process.platform === "win32" && process.env.LOCALAPPDATA) {
    paths.push(join(process.env.LOCALAPPDATA, "opencode", "auth.json"));
  }
  paths.push(join(homedir(), ".local", "share", "opencode", "auth.json"));
  return [...new Set(paths)];
}

async function readFirstCredentialFile(
  paths: readonly string[],
  missingReason: LimitUnavailableReason
): Promise<Record<string, unknown>> {
  for (const path of paths) {
    try {
      const raw = await readFile(path, "utf8");
      const parsed: unknown = JSON.parse(raw);
      if (!isRecord(parsed)) throw new LimitsAdapterError("protocol-error");
      return parsed;
    } catch (error) {
      if (error instanceof LimitsAdapterError) throw error;
      const code = isRecord(error) && typeof error.code === "string" ? error.code : null;
      if (code === "ENOENT" || code === "EACCES") continue;
      throw new LimitsAdapterError("protocol-error");
    }
  }
  throw new LimitsAdapterError(missingReason);
}

function selectGrokCredential(credentials: Record<string, unknown>): GrokCredential | null {
  const candidates = Object.values(credentials)
    .filter(isRecord)
    .map((credential) => ({
      token: cleanSecret(credential.key),
      authMode: credential.auth_mode === "oidc" ? 1 : 0,
      expiresAt: numericValue(credential.expires_at) ?? 0,
      sessionExpired: cleanSecret(credential.refresh_token) !== null && hasExpired(credential.expires_at)
    }))
    .filter((candidate): candidate is GrokCredential => candidate.token !== null)
    .sort((left, right) => right.authMode - left.authMode || right.expiresAt - left.expiresAt);
  return candidates[0] ?? null;
}

/**
 * Stable Codex account scope: a one-way fingerprint of tokens.account_id from the local
 * login. API-key-only, keyring-stored, missing or unreadable auth is an unknown account.
 */
export async function readCodexAccountScope(codexHome: string): Promise<string | null> {
  try {
    const auth = await readCredentialFile(join(codexHome, "auth.json"), "not-authenticated");
    const tokens = isRecord(auth.tokens) ? auth.tokens : null;
    const accountId = cleanSecret(tokens?.account_id);
    return accountId ? accountScopeFingerprint("codex", accountId) : null;
  } catch {
    return null;
  }
}

function accountScopeFingerprint(provider: "codex" | "claude", value: string): string {
  return createHash("sha256")
    .update(`canvastty-usage-scope/v1/${provider}\0`)
    .update(value)
    .digest("hex")
    .slice(0, 24);
}

/** Account scope is for local usage history only; plugins and paired devices never see it. */
export function withoutAccountScope(snapshot: LimitsSnapshot): LimitsSnapshot {
  return {
    ...snapshot,
    providers: snapshot.providers.map((provider) => {
      if (provider.state === "unavailable") return { ...provider };
      const { accountScope: _omitted, ...rest } = provider;
      return rest;
    })
  };
}

async function readCredentialFile(path: string, missingReason: LimitUnavailableReason): Promise<Record<string, unknown>> {
  try {
    const raw = await readFile(path, "utf8");
    const parsed: unknown = JSON.parse(raw);
    if (!isRecord(parsed)) throw new LimitsAdapterError("protocol-error");
    return parsed;
  } catch (error) {
    if (error instanceof LimitsAdapterError) throw error;
    const code = isRecord(error) && typeof error.code === "string" ? error.code : null;
    if (code === "ENOENT" || code === "EACCES") throw new LimitsAdapterError(missingReason);
    throw new LimitsAdapterError("protocol-error");
  }
}

async function fetchUsageJson(
  url: string,
  accessToken: string,
  additionalHeaders: Record<string, string> = {}
): Promise<unknown> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), REQUEST_TIMEOUT_MS);
  timer.unref();

  try {
    const response = await fetch(url, {
      method: "GET",
      headers: {
        accept: "application/json",
        authorization: `Bearer ${accessToken}`,
        ...additionalHeaders
      },
      signal: controller.signal
    });
    if (response.status === 401 || response.status === 403) {
      throw new LimitsAdapterError("not-authenticated");
    }
    if (response.status === 429) {
      const now = Date.now();
      const header = response.headers.get("retry-after");
      const seconds = header === null ? NaN : Number(header);
      const retryAt = Number.isFinite(seconds) ? now + seconds * 1_000 : Date.parse(header ?? "");
      // Some usage responses say Retry-After: 0; avoid immediately repeating the throttled request.
      throw new LimitsAdapterError("rate-limited", retryAt > now ? retryAt : now + RATE_LIMIT_BACKOFF_MS);
    }
    if (!response.ok) throw new LimitsAdapterError("protocol-error");

    const body = await response.text();
    if (Buffer.byteLength(body) > MAX_BUFFER_BYTES) throw new LimitsAdapterError("protocol-error");
    return JSON.parse(body) as unknown;
  } catch (error) {
    if (error instanceof LimitsAdapterError) throw error;
    if (controller.signal.aborted) throw new LimitsAdapterError("timeout");
    throw new LimitsAdapterError("protocol-error");
  } finally {
    clearTimeout(timer);
  }
}

function cleanSecret(value: unknown): string | null {
  return typeof value === "string" && value.trim().length > 0 ? value.trim() : null;
}

function availableCli(
  registry: ProviderCliRegistry,
  provider: LimitProviderId
): AvailableProviderCli | null {
  const resolution = registry.get(provider);
  return resolution.state === "available" ? resolution : null;
}

class KimiWebUsageClient {
  private readonly cli: AvailableProviderCli | null;
  private readonly idleMs: number;
  private child: ChildProcessWithoutNullStreams | null = null;
  private ready: Promise<void> | null = null;
  private baseUrl: string | null = null;
  private token: string | null = null;
  private buffer = "";
  private disposed = false;
  private inFlight = 0;
  private idleTimer: NodeJS.Timeout | null = null;

  constructor(cli: AvailableProviderCli | null, idleMs = KIMI_IDLE_MS) {
    this.cli = cli;
    this.idleMs = idleMs;
  }

  async readUsage(): Promise<unknown> {
    this.clearIdleTimer();
    this.inFlight += 1;
    try {
      await this.ensureConnected();
      if (!this.baseUrl || !this.token) throw new LimitsAdapterError("protocol-error");
      try {
        return await fetchUsageJson(`${this.baseUrl}/api/v1/oauth/usage`, this.token);
      } catch (error) {
        this.resetConnection();
        throw error;
      }
    } finally {
      this.inFlight = Math.max(0, this.inFlight - 1);
      this.scheduleIdleStop();
    }
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.clearIdleTimer();
    this.stopChild();
  }

  private scheduleIdleStop(): void {
    this.clearIdleTimer();
    if (this.disposed || !this.child || this.inFlight > 0) return;
    this.idleTimer = setTimeout(() => {
      this.idleTimer = null;
      if (this.inFlight === 0) this.resetConnection();
    }, this.idleMs);
    this.idleTimer.unref();
  }

  private clearIdleTimer(): void {
    if (this.idleTimer) clearTimeout(this.idleTimer);
    this.idleTimer = null;
  }

  private ensureConnected(): Promise<void> {
    if (this.disposed) return Promise.reject(new LimitsAdapterError("protocol-error"));
    if (this.ready) return this.ready;
    this.ready = this.startChild().catch((error: unknown) => {
      this.resetConnection();
      throw error;
    });
    return this.ready;
  }

  private async startChild(): Promise<void> {
    if (!this.cli) throw new LimitsAdapterError("cli-not-found");
    const port = await reserveLoopbackPort();
    // dispose() during the await found no child to stop; starting one now would
    // leave `kimi web` (a local server with a token in its URL) running.
    if (this.disposed) throw new LimitsAdapterError("protocol-error");
    const launch = providerChildProcessLaunch(
      this.cli,
      ["web", "--no-open", "--port", String(port), "--log-level", "silent"]
    );
    let child: ChildProcessWithoutNullStreams;
    try {
      child = spawn(launch.command, launch.args, {
        shell: false,
        env: { ...process.env, ...launch.environment },
        stdio: ["pipe", "pipe", "pipe"],
        ...(launch.windowsVerbatimArguments ? { windowsVerbatimArguments: true } : {})
      });
    } catch {
      throw new LimitsAdapterError("cli-not-found");
    }

    this.child = child;
    this.buffer = "";
    child.stdout.setEncoding("utf8");
    child.stderr.resume();

    await new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => {
        cleanup();
        reject(new LimitsAdapterError("timeout"));
      }, REQUEST_TIMEOUT_MS);
      timer.unref();

      const cleanup = (): void => {
        clearTimeout(timer);
        child.stdout.off("data", onData);
        child.off("error", onError);
        child.off("close", onClose);
      };
      const fail = (reason: LimitUnavailableReason): void => {
        cleanup();
        reject(new LimitsAdapterError(reason));
      };
      const onError = (error: NodeJS.ErrnoException): void => fail(error.code === "ENOENT" ? "cli-not-found" : "protocol-error");
      const onClose = (): void => fail("protocol-error");
      const onData = (chunk: string): void => {
        this.buffer += chunk;
        if (Buffer.byteLength(this.buffer) > MAX_BUFFER_BYTES) {
          fail("protocol-error");
          return;
        }
        const match = this.buffer.match(/Local:\s+(http:\/\/127\.0\.0\.1:\d+)\/#token=([A-Za-z0-9_-]+)/);
        if (!match) return;
        this.baseUrl = match[1];
        this.token = match[2];
        this.buffer = "";
        cleanup();
        resolve();
      };

      child.stdout.on("data", onData);
      child.once("error", onError);
      child.once("close", onClose);
    });

    child.once("error", () => this.resetConnection());
    child.once("close", () => this.resetConnection());
  }

  private resetConnection(): void {
    this.clearIdleTimer();
    this.ready = null;
    this.baseUrl = null;
    this.token = null;
    this.stopChild();
  }

  private stopChild(): void {
    const child = this.child;
    this.child = null;
    this.buffer = "";
    if (!child) return;
    child.removeAllListeners();
    child.stdout.removeAllListeners();
    child.stderr.removeAllListeners();
    try {
      child.stdin.end();
      child.kill();
    } catch {
      // The local provider process may already be gone.
    }
  }
}

function reserveLoopbackPort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.unref();
    server.once("error", () => reject(new LimitsAdapterError("protocol-error")));
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      if (!address || typeof address === "string") {
        server.close();
        reject(new LimitsAdapterError("protocol-error"));
        return;
      }
      const { port } = address;
      server.close((error) => {
        if (error) reject(new LimitsAdapterError("protocol-error"));
        else resolve(port);
      });
    });
  });
}

class CodexAppServerClient {
  private child: ChildProcessWithoutNullStreams | null = null;
  private ready: Promise<void> | null = null;
  private pending = new Map<number, PendingRequest>();
  private nextId = 1;
  private disposed = false;
  private idleTimer: NodeJS.Timeout | null = null;
  private readonly cli: AvailableProviderCli | null;
  private readonly clientVersion: string;
  private readonly idleMs: number;
  private readonly resolveProxy?: ResolveSystemProxy;
  private readonly baseEnvironment: Readonly<Record<string, string | undefined>>;
  private proxyEnvironment: Record<string, string> = {};

  constructor(cli: AvailableProviderCli | null, clientVersion: string, idleMs: number, resolveProxy?: ResolveSystemProxy,
    baseEnvironment: Readonly<Record<string, string | undefined>> = process.env) {
    this.cli = cli;
    this.clientVersion = clientVersion;
    this.idleMs = idleMs;
    this.resolveProxy = resolveProxy;
    this.baseEnvironment = baseEnvironment;
  }

  async readRateLimits(): Promise<unknown> {
    this.clearIdleTimer();
    try {
      try {
        return await this.readAccountRateLimits();
      } catch (error) {
        if (!(error instanceof CodexNetworkError) || !this.resolveProxy || this.disposed) throw error;
        // Resolve the URL the CLI actually failed to reach, including custom backends.
        // A working direct connection and explicitly configured CLI proxies stay intact.
        const environment = await codexSystemProxyEnvironment(
          error.url, this.resolveProxy, { ...this.baseEnvironment, ...this.cli?.environment }
        ).catch(() => ({}));
        if (Object.keys(environment).length === 0 || this.disposed) throw error;
        this.resetConnection();
        this.proxyEnvironment = environment;
        // One retry only; re-check auth in the replacement process before reading quotas.
        return await this.readAccountRateLimits();
      }
    } finally {
      this.scheduleIdleStop();
    }
  }

  private async readAccountRateLimits(): Promise<unknown> {
    await this.ensureConnected();
    const auth = await this.request("account/read", { refreshToken: false });
    if (!isRecord(auth) || typeof auth.requiresOpenaiAuth !== "boolean"
      || !(auth.account === null || isRecord(auth.account) && typeof auth.account.type === "string")) {
      throw new LimitsAdapterError("protocol-error");
    }
    if (!auth.requiresOpenaiAuth || isRecord(auth.account) && auth.account.type === "apiKey") {
      throw new LimitsAdapterError("api-profile");
    }
    if (auth.account === null) throw new LimitsAdapterError("not-authenticated");
    return await this.request("account/rateLimits/read");
  }

  /** Drops the current app-server so the next read starts one with the current login. */
  restart(): void {
    if (this.disposed) return;
    this.proxyEnvironment = {};
    this.resetConnection();
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.clearIdleTimer();
    this.rejectPending("protocol-error");
    this.stopChild();
  }

  /** Stops the app-server once no read came for `idleMs`; the next read starts it again. */
  private scheduleIdleStop(): void {
    this.clearIdleTimer();
    if (this.disposed || !this.child || this.pending.size > 0) return;
    this.idleTimer = setTimeout(() => {
      this.idleTimer = null;
      if (this.pending.size === 0) this.resetConnection();
    }, this.idleMs);
    this.idleTimer.unref();
  }

  private clearIdleTimer(): void {
    if (this.idleTimer) clearTimeout(this.idleTimer);
    this.idleTimer = null;
  }

  private ensureConnected(): Promise<void> {
    if (this.disposed) return Promise.reject(new LimitsAdapterError("protocol-error"));
    if (this.ready) return this.ready;

    this.startChild();
    this.ready = this.request("initialize", {
      clientInfo: { name: "canvastty", version: this.clientVersion }
    }).then(() => {
      this.notify("initialized", {});
    }).catch((error: unknown) => {
      this.resetConnection();
      throw error;
    });
    return this.ready;
  }

  private startChild(): void {
    if (!this.cli) throw new LimitsAdapterError("cli-not-found");
    const launch = providerChildProcessLaunch(
      this.cli,
      ["app-server", "--listen", "stdio://"]
    );
    let child: ChildProcessWithoutNullStreams;
    try {
      child = spawn(launch.command, launch.args, {
        shell: false,
        env: { ...this.baseEnvironment, ...launch.environment, ...this.proxyEnvironment },
        stdio: ["pipe", "pipe", "pipe"],
        ...(launch.windowsVerbatimArguments ? { windowsVerbatimArguments: true } : {})
      });
    } catch {
      throw new LimitsAdapterError("cli-not-found");
    }

    this.child = child;
    const lines = new NdjsonLineReader({ maxLineBytes: MAX_LINE_BYTES });
    child.stdout.on("data", (chunk: Buffer) => this.consume(child, lines, chunk));
    child.stdin.on("error", () => this.connectionFailed("protocol-error", child));
    child.stderr.resume();
    child.once("error", (error: NodeJS.ErrnoException) => {
      this.connectionFailed(error.code === "ENOENT" ? "cli-not-found" : "protocol-error", child);
    });
    child.once("close", () => this.connectionFailed("protocol-error", child));
  }

  private request(method: string, params?: unknown): Promise<unknown> {
    const child = this.child;
    if (!child || !child.stdin.writable || this.disposed) {
      return Promise.reject(new LimitsAdapterError("protocol-error"));
    }

    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new LimitsAdapterError("timeout"));
        this.resetConnection();
      }, REQUEST_TIMEOUT_MS);
      timer.unref();
      this.pending.set(id, { method, resolve, reject, timer });

      if (!this.write({ id, method, ...(params === undefined ? {} : { params }) })) {
        clearTimeout(timer);
        this.pending.delete(id);
        reject(new LimitsAdapterError("protocol-error"));
        this.resetConnection();
      }
    });
  }

  private notify(method: string, params: unknown): void {
    if (!this.write({ method, params })) {
      throw new LimitsAdapterError("protocol-error");
    }
  }

  private write(message: object): boolean {
    const child = this.child;
    if (!child || !child.stdin.writable || this.disposed) return false;
    const line = `${JSON.stringify(message)}\n`;
    if (Buffer.byteLength(line) > MAX_LINE_BYTES) return false;
    try {
      child.stdin.write(line);
      return true;
    } catch {
      return false;
    }
  }

  private consume(child: ChildProcessWithoutNullStreams, lines: NdjsonLineReader, chunk: Buffer): void {
    if (this.disposed || child !== this.child) return;
    let complete: Buffer[];
    try {
      complete = lines.push(chunk);
    } catch {
      this.connectionFailed("protocol-error", child);
      return;
    }
    for (const raw of complete) {
      if (child !== this.child) return;
      const line = raw.toString("utf8").trim();
      if (line) this.consumeLine(line);
    }
  }

  private consumeLine(line: string): void {
    let message: JsonRpcResponse;
    try {
      message = JSON.parse(line) as JsonRpcResponse;
    } catch {
      this.connectionFailed("protocol-error", this.child);
      return;
    }

    if (typeof message.id !== "number") return;
    const pending = this.pending.get(message.id);
    if (!pending) return;
    clearTimeout(pending.timer);
    this.pending.delete(message.id);

    if (message.error !== undefined) {
      const url = pending.method === "account/rateLimits/read" ? codexRateLimitsNetworkUrl(message.error) : null;
      pending.reject(url ? new CodexNetworkError(url) : new LimitsAdapterError("protocol-error"));
      return;
    }
    pending.resolve(message.result);
  }

  private connectionFailed(reason: LimitUnavailableReason, child: ChildProcessWithoutNullStreams | null): void {
    if (child && child !== this.child) return;
    this.rejectPending(reason);
    this.resetConnection();
  }

  private rejectPending(reason: LimitUnavailableReason): void {
    for (const pending of this.pending.values()) {
      clearTimeout(pending.timer);
      pending.reject(new LimitsAdapterError(reason));
    }
    this.pending.clear();
  }

  private resetConnection(): void {
    this.ready = null;
    this.rejectPending("protocol-error");
    this.stopChild();
  }

  private stopChild(): void {
    const child = this.child;
    this.child = null;
    if (!child) return;

    child.removeAllListeners("error");
    child.removeAllListeners("close");
    child.stdout.removeAllListeners("data");
    try {
      child.stdin.end();
      child.kill();
    } catch {
      // The process may already be gone.
    }

    if (child.exitCode === null && child.signalCode === null) {
      const hardKillTimer = setTimeout(() => {
        try {
          if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
        } catch {
          // Best-effort hardening during shutdown.
        }
      }, 500);
      hardKillTimer.unref();
    }
  }
}

class LimitsAdapterError extends Error {
  readonly reason: LimitUnavailableReason;
  readonly retryAt?: number;

  constructor(reason: LimitUnavailableReason, retryAt?: number, detail?: string) {
    super(detail ? `${reason}: ${detail}` : reason);
    this.reason = reason;
    this.retryAt = retryAt;
  }
}

class CodexNetworkError extends LimitsAdapterError {
  readonly url: string;

  constructor(url: string) {
    super("protocol-error");
    this.url = url;
  }
}

function adapterReason(error: unknown): LimitUnavailableReason {
  return error instanceof LimitsAdapterError ? error.reason : "protocol-error";
}

function unavailable(
  provider: LimitProviderId,
  source: LimitSource,
  reason: LimitUnavailableReason,
  checkedAt: number
): ProviderLimitsSnapshot {
  return { provider, state: "unavailable", source, checkedAt, reason };
}

export function normalizeOpenCodeGoLimits(raw: unknown): LimitWindow[] {
  if (!isRecord(raw) || !isRecord(raw.usage)) throw new LimitsAdapterError("protocol-error");
  const usage = raw.usage;
  const definitions: Array<{
    key: "rolling" | "weekly" | "monthly";
    slot: "primary" | "secondary";
    label: string;
    windowMinutes: number | null;
  }> = [
    { key: "rolling", slot: "primary", label: "5h", windowMinutes: 300 },
    { key: "weekly", slot: "secondary", label: "7d", windowMinutes: 10_080 },
    { key: "monthly", slot: "secondary", label: "monthly", windowMinutes: null }
  ];

  return definitions.flatMap(({ key, slot, label, windowMinutes }) => {
    const candidate = usage[key];
    if (!isRecord(candidate)) return [];
    const usedPercent = numericValue(candidate.percent);
    const resetsAt = epochMilliseconds(candidate.resetsAt);
    if (usedPercent === null && resetsAt === null) return [];
    return [{
      id: `opencode-go:${key}`,
      bucketId: "opencode-go",
      slot,
      isDefaultBucket: true,
      label,
      usedPercent: usedPercent === null ? null : clampPercent(usedPercent),
      used: null,
      limit: null,
      windowMinutes,
      resetsAt
    }];
  });
}

export function normalizeGrokLimits(raw: unknown): LimitWindow[] {
  if (!isRecord(raw)) throw new LimitsAdapterError("protocol-error");
  const config = isRecord(raw.config) ? raw.config : raw;
  const period = isRecord(config.currentPeriod) ? config.currentPeriod : {};
  const usedPercent = numericValue(config.creditUsagePercent);
  const startsAt = epochMilliseconds(period.start ?? config.billingPeriodStart);
  const resetsAt = epochMilliseconds(period.end ?? config.billingPeriodEnd);
  if (usedPercent === null && resetsAt === null) return [];

  const rawWindowMinutes = startsAt !== null && resetsAt !== null
    ? Math.round((resetsAt - startsAt) / 60_000)
    : null;
  const windowMinutes = rawWindowMinutes !== null && rawWindowMinutes > 0 ? rawWindowMinutes : null;
  const periodType = typeof period.type === "string" ? period.type.toLowerCase() : "period";
  const isWeekly = periodType.includes("week") || windowMinutes === 10_080;

  return [{
    id: isWeekly ? "grok:weekly" : `grok:${cleanId(periodType) ?? "period"}`,
    bucketId: "grok",
    slot: "secondary",
    isDefaultBucket: true,
    label: windowMinutes === null ? null : formatWindowLabel(windowMinutes),
    usedPercent: usedPercent === null ? null : clampPercent(usedPercent),
    used: null,
    limit: null,
    windowMinutes,
    resetsAt
  }];
}

function readAntigravityUsage(cli: AvailableProviderCli): Promise<string> {
  return new Promise((resolve, reject) => {
    const launch = providerChildProcessLaunch(cli, ["-p", "/usage", "--print-timeout", "25s"]);
    let child;
    try {
      child = spawn(launch.command, launch.args, {
        shell: false,
        env: { ...process.env, ...launch.environment },
        stdio: ["ignore", "pipe", "pipe"],
        windowsHide: true,
        ...(launch.windowsVerbatimArguments ? { windowsVerbatimArguments: true } : {})
      });
    } catch {
      reject(new LimitsAdapterError("cli-not-found"));
      return;
    }

    let stdout = "";
    let stderr = "";
    let settled = false;
    const finish = (fn: () => void): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      fn();
    };

    const timer = setTimeout(() => {
      finish(() => {
        try { child.kill("SIGTERM"); } catch { /* ignore */ }
        reject(new LimitsAdapterError("timeout"));
      });
    }, ANTIGRAVITY_TIMEOUT_MS);

    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", (chunk: string) => {
      if (stdout.length < MAX_LINE_BYTES) stdout += chunk;
    });
    child.stderr.on("data", (chunk: string) => {
      if (stderr.length < MAX_LINE_BYTES) stderr += chunk;
    });
    child.on("error", () => {
      finish(() => reject(new LimitsAdapterError("cli-not-found")));
    });
    child.on("close", (code) => {
      finish(() => {
        const combined = `${stdout}\n${stderr}`;
        if (code !== 0) {
          if (/not\s+(?:logged|signed)\s+in|unauthenticated|login\s+required|auth/i.test(combined)) {
            reject(new LimitsAdapterError("not-authenticated"));
            return;
          }
          if (/rate\s*limit|too\s+many\s+requests|429/i.test(combined)) {
            reject(new LimitsAdapterError("rate-limited"));
            return;
          }
          const snippet = (stderr || stdout).replace(/\s+/g, " ").trim().slice(0, 240);
          reject(new LimitsAdapterError("protocol-error", undefined, `exit ${String(code)} (${launch.command}): ${snippet || "<no output>"}`));
          return;
        }
        resolve(stdout);
      });
    });
  });
}

function parseAntigravityResetTimestamp(raw: string | undefined): number | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed || trimmed.startsWith("1970-01-01")) return null;
  const match = /^(\d{4})-(\d{2})-(\d{2})\s+(\d{2}):(\d{2})(?::(\d{2}))?/u.exec(trimmed);
  if (!match) {
    const parsed = Date.parse(trimmed);
    return Number.isFinite(parsed) && parsed > 86_400_000 ? parsed : null;
  }
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const hour = Number(match[4]);
  const minute = Number(match[5]);
  const second = match[6] ? Number(match[6]) : 0;
  const timestamp = new Date(year, month - 1, day, hour, minute, second).getTime();
  return Number.isFinite(timestamp) && timestamp > 86_400_000 ? timestamp : null;
}

export function normalizeAntigravityLimits(rawText: string): LimitWindow[] {
  const cleaned = rawText.replace(/\x1b\[[0-9;]*[A-Za-z]/g, "");
  const rows: Array<{
    bucketId: string;
    bucketLabel: string;
    slot: "primary" | "secondary";
    label: string;
    usedPercent: number;
    windowMinutes: number | null;
    resetsAt: number | null;
  }> = [];

  for (const rawLine of cleaned.split(/\r?\n/u)) {
    const line = rawLine.trim();
    if (!line || /^quota:?$/i.test(line)) continue;
    const match = /^(.+?)(?:\t|\s{2,}|\s+(?=(?:five\s*hour|weekly|daily|5\s*h|7\s*d|24\s*h)\b))(.+?)\s+(\d+(?:\.\d+)?)%(?:\s+(\d{4}-\d{2}-\d{2}[T\s]\d{2}:\d{2}(?::\d{2})?(?:\.\d+)?(?:Z|[+-]\d{2}:?\d{2}|\s+\S+)?))?\s*$/iu.exec(line);
    if (!match) continue;
    const bucketLabel = match[1].trim();
    const windowLabel = match[2].trim();
    const percentValue = Number(match[3]);
    if (!Number.isFinite(percentValue)) continue;

    const isRemaining = /remaining/i.test(windowLabel);
    const usedPercent = clampPercent(isRemaining ? 100 - percentValue : percentValue);
    const resetsAt = parseAntigravityResetTimestamp(match[4]);

    let windowMinutes: number | null = null;
    let slot: "primary" | "secondary" = "secondary";
    let shortWindow = windowLabel.replace(/\s*limit\s*remaining$/i, "").trim();
    if (/five\s*hour|5\s*h/i.test(windowLabel)) {
      windowMinutes = 300;
      slot = "primary";
      shortWindow = "5h";
    } else if (/weekly|week|7\s*d/i.test(windowLabel)) {
      windowMinutes = 10_080;
      slot = "secondary";
      shortWindow = "7d";
    } else if (/daily|day|24\s*h/i.test(windowLabel)) {
      windowMinutes = 1_440;
      slot = "primary";
      shortWindow = "24h";
    }

    const bucketId = cleanId(bucketLabel) ?? "antigravity";
    rows.push({
      bucketId,
      bucketLabel,
      slot,
      label: shortWindow,
      usedPercent,
      windowMinutes,
      resetsAt
    });
  }

  if (rows.length === 0) return [];
  const defaultBucketId = rows.find((row) => row.resetsAt !== null)?.bucketId ?? rows[0]!.bucketId;

  return rows.slice(0, MAX_WINDOWS).map((row, index) => ({
    id: `antigravity:${row.bucketId}:${cleanId(row.label) ?? index}`,
    bucketId: `antigravity:${row.bucketId}`,
    bucketLabel: row.bucketLabel,
    slot: row.slot,
    isDefaultBucket: row.bucketId === defaultBucketId,
    label: row.label,
    usedPercent: row.usedPercent,
    used: null,
    limit: null,
    windowMinutes: row.windowMinutes,
    resetsAt: row.resetsAt
  }));
}

export function normalizeClaudeLimits(raw: unknown): LimitWindow[] {
  if (!isRecord(raw)) throw new LimitsAdapterError("protocol-error");
  const source = isRecord(raw.rate_limits) ? raw.rate_limits : raw;
  const definitions: Array<{
    key: string;
    slot: "primary" | "secondary";
    label: string;
    windowMinutes: number;
  }> = [
    { key: "five_hour", slot: "primary", label: "5h", windowMinutes: 300 },
    { key: "seven_day", slot: "secondary", label: "7d", windowMinutes: 10_080 }
  ];

  return definitions.flatMap(({ key, slot, label, windowMinutes }) => {
    const candidate = source[key];
    if (!isRecord(candidate)) return [];
    const usedPercent = numericValue(candidate.used_percentage) ?? numericValue(candidate.utilization);
    const resetsAt = epochMilliseconds(candidate.resets_at);
    if (usedPercent === null && resetsAt === null) return [];
    return [{
      id: `claude:${key}`,
      bucketId: "claude",
      slot,
      isDefaultBucket: true,
      label,
      usedPercent: usedPercent === null ? null : clampPercent(usedPercent),
      used: null,
      limit: null,
      windowMinutes,
      resetsAt
    }];
  });

}

export function normalizeKimiLimits(raw: unknown): LimitWindow[] {
  if (!isRecord(raw)) throw new LimitsAdapterError("protocol-error");
  const payload = isRecord(raw.data) ? raw.data : raw;
  if (payload.kind === "error") {
    const message = typeof payload.message === "string" ? payload.message.toLowerCase() : "";
    throw new LimitsAdapterError(
      message.includes("auth") || message.includes("login")
        ? "not-authenticated"
        : message.includes("timed out")
          ? "timeout"
          : "protocol-error"
    );
  }
  const windows: LimitWindow[] = [];
  const managedSummary = payload.summary;
  if (isRecord(managedSummary) && isRecord(managedSummary.window)) {
    const windowMinutes = durationToMinutes(
      positiveNumericValue(managedSummary.window.duration),
      managedSummary.window.unit
    );
    const limit = positiveNumericValue(managedSummary.limit);
    const used = numericValue(managedSummary.used);
    const resetsAt = epochMilliseconds(managedSummary.reset_at);
    if (windowMinutes !== null && (limit !== null || used !== null || resetsAt !== null)) {
      windows.push({
        id: windowMinutes >= 10_080 ? "kimi:weekly" : `kimi:managed:${windowMinutes}`,
        bucketId: "kimi",
        slot: windowMinutes >= 10_080 ? "secondary" : "primary",
        isDefaultBucket: true,
        label: formatWindowLabel(windowMinutes),
        usedPercent: usagePercent(used, limit),
        used,
        limit,
        windowMinutes,
        resetsAt
      });
    }
  }

  const weekly = payload.usage;
  if (isRecord(weekly)) {
    const limit = positiveNumericValue(weekly.limit);
    const used = numericValue(weekly.used);
    const resetsAt = epochMilliseconds(weekly.resetTime);
    if (limit !== null || used !== null || resetsAt !== null) {
      windows.push({
        id: "kimi:weekly",
        bucketId: "kimi",
        slot: "secondary",
        isDefaultBucket: true,
        label: "7d",
        usedPercent: usagePercent(used, limit),
        used,
        limit,
        windowMinutes: 10_080,
        resetsAt
      });
    }
  }

  if (Array.isArray(payload.limits)) {
    for (const [index, candidate] of payload.limits.entries()) {
      if (!isRecord(candidate) || !isRecord(candidate.window)) continue;
      const duration = positiveNumericValue(candidate.window.duration);
      const windowMinutes = durationToMinutes(duration, candidate.window.timeUnit ?? candidate.window.unit);
      const detail = isRecord(candidate.detail) ? candidate.detail : candidate;
      const limit = positiveNumericValue(detail.limit);
      const remaining = numericValue(detail.remaining);
      const explicitUsed = numericValue(detail.used);
      const used = explicitUsed ?? (limit !== null && remaining !== null ? Math.max(0, limit - remaining) : null);
      const resetsAt = epochMilliseconds(detail.resetTime ?? detail.reset_at);
      if (windowMinutes === null || (limit === null && used === null && resetsAt === null)) continue;
      windows.push({
        id: `kimi:rolling:${windowMinutes}:${index}`,
        bucketId: "kimi",
        slot: "primary",
        isDefaultBucket: true,
        label: formatWindowLabel(windowMinutes),
        usedPercent: usagePercent(used, limit),
        used,
        limit,
        windowMinutes,
        resetsAt
      });
      if (windows.length >= MAX_WINDOWS) break;
    }
  }

  const managedUsages = isRecord(payload.quota) && isRecord(payload.quota.usages) ? payload.quota.usages : null;
  if (managedUsages) {
    const definitions: Array<{
      key: "limit5h" | "limit7d" | "monthTotal";
      id: string;
      slot: "primary" | "secondary";
      label: string;
      windowMinutes: number | null;
    }> = [
      { key: "limit5h", id: "kimi:managed:300", slot: "primary", label: "5h", windowMinutes: 300 },
      { key: "limit7d", id: "kimi:weekly", slot: "secondary", label: "7d", windowMinutes: 10_080 },
      { key: "monthTotal", id: "kimi:monthly", slot: "secondary", label: "monthly", windowMinutes: null }
    ];
    for (const { key, id, slot, label, windowMinutes } of definitions) {
      const candidate = managedUsages[key];
      if (!isRecord(candidate)) continue;
      const usedRatio = numericValue(candidate.usedRatio);
      const resetsAt = epochMilliseconds(candidate.resetAt);
      if (usedRatio === null && resetsAt === null) continue;
      windows.push({
        id,
        bucketId: "kimi",
        slot,
        isDefaultBucket: true,
        label,
        usedPercent: usedRatio === null ? null : clampPercent(usedRatio * 100),
        used: null,
        limit: null,
        windowMinutes,
        resetsAt
      });
    }
  }

  return windows.slice(0, MAX_WINDOWS);
}

export function normalizeCodexLimits(raw: unknown): LimitWindow[] {
  if (!isRecord(raw)) throw new LimitsAdapterError("protocol-error");
  const hasRateLimits = Object.prototype.hasOwnProperty.call(raw, "rateLimits");
  const hasRateLimitsMap = Object.prototype.hasOwnProperty.call(raw, "rateLimitsByLimitId");
  if (!hasRateLimits && !hasRateLimitsMap) throw new LimitsAdapterError("protocol-error");

  const snapshots = new Map<string, RawLimitBucket>();
  addSnapshot(snapshots, raw.rateLimits, "codex", true);
  if (isRecord(raw.rateLimitsByLimitId)) {
    for (const [key, value] of Object.entries(raw.rateLimitsByLimitId)) {
      addSnapshot(snapshots, value, key, false);
    }
  }

  const windows: LimitWindow[] = [];
  for (const [limitId, bucket] of snapshots) {
    const { snapshot, isDefaultBucket } = bucket;
    const label = cleanLabel(snapshot.limitName);
    const primary = normalizeWindow(snapshot.primary, limitId, "primary", label, isDefaultBucket);
    const secondary = normalizeWindow(snapshot.secondary, limitId, "secondary", label, isDefaultBucket);
    if (primary) windows.push(primary);
    if (secondary) windows.push(secondary);
    if (windows.length >= MAX_WINDOWS) break;
  }
  return windows.slice(0, MAX_WINDOWS);
}

function addSnapshot(
  snapshots: Map<string, RawLimitBucket>,
  candidate: unknown,
  fallbackId: string,
  isDefaultBucket: boolean
): void {
  if (!isRecord(candidate)) return;
  const id = cleanId(candidate.limitId) ?? cleanId(fallbackId);
  if (!id || snapshots.has(id)) return;
  snapshots.set(id, { snapshot: candidate, isDefaultBucket });
}

function normalizeWindow(
  raw: unknown,
  bucketId: string,
  slot: "primary" | "secondary",
  label: string | null,
  isDefaultBucket: boolean
): LimitWindow | null {
  if (!isRecord(raw)) return null;
  const usedPercent = finiteNumber(raw.usedPercent);
  const windowMinutes = positiveNumber(raw.windowDurationMins);
  const resetsAt = epochMilliseconds(raw.resetsAt);
  if (usedPercent === null && windowMinutes === null && resetsAt === null) return null;

  return {
    id: `${bucketId}:${slot}`,
    bucketId,
    slot,
    isDefaultBucket,
    label,
    usedPercent: usedPercent === null ? null : Math.min(100, Math.max(0, usedPercent)),
    used: null,
    limit: null,
    windowMinutes,
    resetsAt
  };
}

function cleanId(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const cleaned = value.replace(/[^a-zA-Z0-9._-]/g, "").slice(0, 80);
  return cleaned || null;
}

function cleanLabel(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const cleaned = value.replace(/[\u0000-\u001f\u007f]/g, " ").trim().slice(0, 80);
  return cleaned || null;
}

function finiteNumber(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function numericValue(value: unknown): number | null {
  if (typeof value === "number") return Number.isFinite(value) ? value : null;
  if (typeof value !== "string" || value.trim() === "") return null;
  const parsed = Number(value);
  return Number.isFinite(parsed) ? parsed : null;
}

function positiveNumericValue(value: unknown): number | null {
  const number = numericValue(value);
  return number !== null && number > 0 ? number : null;
}

function positiveNumber(value: unknown): number | null {
  const number = finiteNumber(value);
  return number !== null && number > 0 ? number : null;
}

function epochMilliseconds(value: unknown): number | null {
  if (typeof value === "string") {
    const parsed = Date.parse(value);
    return Number.isFinite(parsed) && parsed > 0 ? parsed : null;
  }
  const number = finiteNumber(value);
  if (number === null || number <= 0) return null;
  const milliseconds = number < 1_000_000_000_000 ? number * 1_000 : number;
  return Number.isSafeInteger(Math.trunc(milliseconds)) ? Math.trunc(milliseconds) : null;
}

function hasExpired(value: unknown): boolean {
  const expiresAt = epochMilliseconds(value);
  return expiresAt !== null && expiresAt <= Date.now();
}

function clampPercent(value: number): number {
  return Math.min(100, Math.max(0, value));
}

function usagePercent(used: number | null, limit: number | null): number | null {
  if (used === null || limit === null || limit <= 0) return null;
  return clampPercent((used / limit) * 100);
}

function durationToMinutes(duration: number | null, unit: unknown): number | null {
  if (duration === null || typeof unit !== "string") return null;
  const normalizedUnit = unit.toLowerCase();
  const multiplier = unit === "TIME_UNIT_MINUTE" || normalizedUnit === "minute"
    ? 1
    : unit === "TIME_UNIT_HOUR" || normalizedUnit === "hour"
      ? 60
      : unit === "TIME_UNIT_DAY" || normalizedUnit === "day"
        ? 1_440
        : unit === "TIME_UNIT_WEEK" || normalizedUnit === "week"
          ? 10_080
          : null;
  return multiplier === null ? null : duration * multiplier;
}

function formatWindowLabel(windowMinutes: number): string {
  if (windowMinutes % 10_080 === 0) return `${windowMinutes / 10_080}w`;
  if (windowMinutes % 1_440 === 0) return `${windowMinutes / 1_440}d`;
  if (windowMinutes % 60 === 0) return `${windowMinutes / 60}h`;
  return `${windowMinutes}m`;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === "object" && !Array.isArray(value));
}

/** Display and visibility edits do not change the credential connection or retry state. */
function accountConnectionIdentity(profile: AgentAccountProfile): string {
  const normalized = (path: string): string => resolve(path.startsWith("~/") ? join(homedir(), path.slice(2)) : path);
  return JSON.stringify([profile.provider, normalized(profile.homePath), profile.binaryPath ? normalized(profile.binaryPath) : null]);
}
