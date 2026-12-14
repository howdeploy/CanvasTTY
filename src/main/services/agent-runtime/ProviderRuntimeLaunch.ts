import { createHash, randomUUID } from "node:crypto";
import {
  existsSync,
  readdirSync,
  rmSync,
  statSync,
  unlinkSync
} from "node:fs";
import { homedir } from "node:os";
import { dirname, isAbsolute, join, win32 } from "node:path";
import { pathToFileURL } from "node:url";
import { lazyRequire } from "../../lazyRequire.ts";
import { isOwnLifecycleHookText } from "../agentHelpers.ts";
import { ownedAccountHome } from "../accountHomes.ts";
import {
  atomicWrite,
  ensurePrivateDirectory,
  hashText,
  readOptional,
  restoreFromBackup,
  unlinkIfExists
} from "../configOverlay.ts";
import { DECISION_FAIL_CLOSED_ENV } from "../../../agent-runtime/runtime-protocol.mjs";
import type { PluginAgentHookEvent, ProviderId } from "../../../shared/contracts.ts";
import {
  AGENT_RUNTIME_ENV,
  CLAUDE_HTTP_HOOK,
  DECISION_BUDGET_ENV,
  OPENCODE_DECISIONS_ENV,
  permissionGateTimings
} from "../../../agent-runtime/runtime-protocol.mjs";

// YAML is only parsed for Hermes configs; it is loaded then, not with the app.
const yaml = lazyRequire<typeof import("yaml")>("yaml");
const FILE_MODE = 0o600;
const HOOK_TIMEOUT_SECONDS = 3;
const OPENCODE_CONFIG_CONTENT = "OPENCODE_CONFIG_CONTENT";
const QWEN_SYSTEM_SETTINGS = "QWEN_CODE_SYSTEM_SETTINGS_PATH";
const QWEN_HOOK_TIMEOUT_MILLISECONDS = 3_000;
const PLUGIN_HOOK_REGISTRY_ENV = "CANVASTTY_PLUGIN_HOOK_REGISTRY";
const PLUGIN_HOOK_RUNNER_COMMAND_ENV = "CANVASTTY_PLUGIN_HOOK_RUNNER_COMMAND";
const PLUGIN_HOOK_RUNNER_ENV = "CANVASTTY_PLUGIN_HOOK_RUNNER";
const PLUGIN_HOOK_SESSION_ENV = "CANVASTTY_PLUGIN_HOOK_SESSION";
const PLUGIN_HOOK_TERMINAL_SESSION_ENV = "CANVASTTY_PLUGIN_HOOK_TERMINAL_SESSION_ID";
const LIFECYCLE_HOOKS_ENV = "CANVASTTY_LIFECYCLE_HOOKS_ENABLED";
const KIMI_MARKER_START = "# >>> CanvasTTY lifecycle hooks >>>";
const KIMI_MARKER_END = "# <<< CanvasTTY lifecycle hooks <<<";

type AgentProvider = Exclude<ProviderId, "terminal">;
type RuntimeState = "idle" | "working" | "needs_approval";

interface HookMapping {
  event: string;
  state: RuntimeState;
  matcher?: string;
}

interface ProviderHookCommand {
  event: string;
  command: string;
  matcher?: string;
  timeout: number;
  /** Claude Code only: POST the hook input to this URL instead of running `command`. */
  url?: string;
}

export interface RuntimePluginHookRegistration {
  key: string;
  events: PluginAgentHookEvent[];
}

export interface RuntimePluginHookSource {
  runner: RuntimeHookHelperLaunch;
  registryPath: string;
  list(provider: AgentProvider): readonly RuntimePluginHookRegistration[];
}

export interface RuntimeHookHelperLaunch {
  command: string;
  args: string[];
  env?: Record<string, string>;
}

export interface ProviderRuntimeLaunchOptions {
  helper: RuntimeHookHelperLaunch;
  runtimeDirectory: string;
  openCodePluginPath: string;
  kimiHomeDirectory?: string;
  hermesHomeDirectory?: string;
  grokHomeDirectory?: string;
  antigravityConfigDirectory?: string;
  qwenSystemSettingsPath?: string;
  environment?: Readonly<Record<string, string | undefined>>;
  platform?: NodeJS.Platform;
  pluginHooks?: RuntimePluginHookSource;
  /** The decision hook (permission-gate.mjs); without it decision hooks are never installed. */
  permissionGate?: RuntimeHookHelperLaunch;
  /**
   * `<userData>/plugin-data`: the only place an account home (a CLI home a launch contributor started the launch with)
   * may be for the Grok/Kimi lifecycle overlays to be written into it. Without it no account home gets them.
   */
  accountHomesRoot?: string;
}

export interface PreparedProviderRuntimeLaunch {
  args: string[];
  environment: Record<string, string>;
  releaseConfiguration(): void;
}

const KIMI_JOURNAL = ".canvastty-runtime-kimi.json";
const RUNTIME_BACKUPS = ".canvastty-runtime-backups";
const GROK_HOOKS_FILE = "canvastty-runtime-hooks.json";
const ANTIGRAVITY_PLUGIN_NAME = "canvastty-runtime";

const HOOK_PROVIDERS: ReadonlySet<string> = new Set(["claude", "codex", "qwen", "opencode", "kimi", "hermes", "grok", "omp", "pi", "antigravity"]);

export class ProviderRuntimeLaunchAdapters {
  private readonly options: ProviderRuntimeLaunchOptions;
  private readonly environment: Readonly<Record<string, string | undefined>>;
  private readonly platform: NodeJS.Platform;
  private readonly kimiHomeDirectory: string;
  private readonly hermesHomeDirectory: string;
  private readonly grokHomeDirectory: string;
  private readonly antigravityConfigDirectory: string;
  private readonly qwenSystemSettingsPath: string | null;
  private kimiOverlay: KimiRuntimeHooks | null = null;
  private kimiOverlaySignature: string | null = null;
  private kimiUsers = 0;
  private readonly hermesOverlays = new Map<string, { overlay: HermesRuntimeHooks; signature: string; users: number }>();
  private readonly unrecoveredHermesHomes = new Map<string, Error>();
  private grokOverlay: GrokRuntimeHooks | null = null;
  private grokOverlaySignature: string | null = null;
  private grokUsers = 0;
  private antigravityOverlay: AntigravityRuntimeHooks | null = null;
  private antigravityOverlaySignature: string | null = null;
  private antigravityUsers = 0;
  /** Grok/Kimi overlays in account homes, by provider and home; each is removed when its last launch ends. */
  private readonly accountOverlays = new Map<string, { overlay: { cleanup(): void } | null; signature: string | null; users: number }>();

  constructor(options: ProviderRuntimeLaunchOptions) {
    validateHelper(options.helper);
    if (!isAbsolute(options.runtimeDirectory)) {
      throw new Error("Agent runtime directory must be absolute.");
    }
    if (!isAbsolute(options.openCodePluginPath)) {
      throw new Error("OpenCode lifecycle plugin path must be absolute.");
    }
    if (options.accountHomesRoot !== undefined && !isAbsolute(options.accountHomesRoot)) {
      throw new Error("Account homes root must be absolute.");
    }
    if (options.permissionGate) {
      validateHelper(options.permissionGate);
      // Either Electron running one absolute script, or the native helper's permission-gate subcommand.
      const gate = options.permissionGate;
      const native = isAbsolute(gate.command) && gate.args.length === 1 && gate.args[0] === "permission-gate";
      if (!native && (gate.args.length !== 1 || !isAbsolute(gate.args[0]!))) {
        throw new Error("Permission gate must reference one absolute script path.");
      }
    }
    if (options.pluginHooks) {
      validateHelper(options.pluginHooks.runner);
      if (!isAbsolute(options.pluginHooks.registryPath)) {
        throw new Error("Plugin hook registry path must be absolute.");
      }
      if (options.pluginHooks.runner.args.length !== 1 || !isAbsolute(options.pluginHooks.runner.args[0])) {
        throw new Error("Plugin hook runner must reference one absolute script path.");
      }
    }
    this.options = options;
    this.environment = options.environment ?? process.env;
    this.platform = options.platform ?? process.platform;
    this.kimiHomeDirectory = absoluteHome(
      options.kimiHomeDirectory ?? this.environment.KIMI_CODE_HOME ?? join(homedir(), ".kimi-code"),
      "KIMI_CODE_HOME"
    );
    this.hermesHomeDirectory = absoluteHome(
      options.hermesHomeDirectory ?? this.environment.HERMES_HOME ?? join(homedir(), ".hermes"),
      "HERMES_HOME"
    );
    this.grokHomeDirectory = absoluteHome(
      options.grokHomeDirectory ?? join(homedir(), ".grok"),
      "Grok home"
    );
    this.antigravityConfigDirectory = absoluteHome(
      options.antigravityConfigDirectory ?? join(homedir(), ".gemini", "config"),
      "Antigravity config"
    );
    this.qwenSystemSettingsPath = resolveQwenSystemSettingsPath(
      options.qwenSystemSettingsPath ?? this.environment[QWEN_SYSTEM_SETTINGS],
      this.environment,
      this.platform
    );
  }

  /**
   * `decisions` adds the decision hook: PreToolUse for Claude Code, Codex and Qwen Code, the CanvasTTY plugin's
   * guard for OpenCode. Without it the arguments are exactly what they were before decision hooks existed.
   * `decisionBudgetMs` (a decision service's `decide.timeoutMs`) lengthens the hook's deadlines to fit it.
   * `claudeHttpHookBase` (Claude Code only) sends its lifecycle events, except SessionStart, as HTTP hooks to the
   * gateway's loopback listener instead of running the helper; the decision hook stays a command.
   * `accountHome` (Grok and Kimi only, see accountHomes.ts): the CLI home a launch contributor started this launch
   * with. When it is an account home inside `accountHomesRoot`, the Grok/Kimi overlay goes there instead of into the
   * default home, since that is the only home the CLI reads. Claude Code, Codex, Qwen Code and OpenCode take their hooks
   * from the launch's arguments or environment, so they work in any home already.
   */
  prepare(
    provider: AgentProvider,
    terminalSessionId: string,
    coreHooksEnabled = true,
    decisions = false,
    decisionBudgetMs?: number,
    claudeHttpHookBase?: string,
    accountHome?: string,
    /** The card's own (already filtered) environment; the launch reads the person's OpenCode inline config from it. */
    environment: Readonly<Record<string, string | undefined>> = this.environment,
    hermesHomeDirectory: string | null = null
  ): PreparedProviderRuntimeLaunch {
    const pluginRegistrations = this.options.pluginHooks?.list(provider) ?? [];
    const gate = decisions && this.decisionsSupported(provider);
    const pluginCommands = [
      ...this.pluginHookCommands(provider, pluginRegistrations),
      ...(gate && provider !== "opencode" ? decisionHookCommands(provider as DecisionHookProvider, this.options.permissionGate!, this.platform, decisionBudgetMs) : [])
    ];
    const openCodeDecisions = gate && provider === "opencode";
    // Only providers with a hook adapter get lifecycle configuration. Cursor,
    // MiniMax, Devin and Antigravity must never reach Grok's shared hook overlay.
    const hasHooks = HOOK_PROVIDERS.has(provider)
      && (coreHooksEnabled || pluginCommands.length > 0 || (provider === "opencode" && (pluginRegistrations.length > 0 || openCodeDecisions)));
    const hookEnvironment = hasHooks
      ? {
        ...(pluginRegistrations.length > 0 ? {
          [PLUGIN_HOOK_TERMINAL_SESSION_ENV]: terminalSessionId
        } : {})
      }
      : {};
    if (!hasHooks) {
      this.clearSharedOverlay(provider, hermesHomeDirectory ?? this.hermesHomeDirectory);
      return prepared([], hookEnvironment);
    }
    if (provider === "claude") {
      return prepared(claudeHookArgs(this.options.helper, this.platform, coreHooksEnabled, pluginCommands, claudeHttpHookBase), hookEnvironment);
    }
    if (provider === "codex") {
      return prepared(codexHookArgs(this.options.helper, this.platform, coreHooksEnabled, pluginCommands), hookEnvironment);
    }
    if (provider === "qwen") {
      const path = createQwenHookSettings({
        helper: this.options.helper,
        platform: this.platform,
        runtimeDirectory: this.options.runtimeDirectory,
        terminalSessionId,
        baseSettingsPath: this.qwenSystemSettingsPath,
        coreHooksEnabled,
        pluginCommands
      });
      return prepared([], { ...hookEnvironment, [QWEN_SYSTEM_SETTINGS]: path }, () => unlinkIfExists(path));
    }
    if (provider === "opencode") {
      const pluginEnvironment = this.openCodePluginEnvironment(
        pluginRegistrations,
        coreHooksEnabled
      );
      return prepared([], {
        ...hookEnvironment,
        ...pluginEnvironment,
        ...(openCodeDecisions ? { [OPENCODE_DECISIONS_ENV]: "1", ...budgetEnvironment(decisionBudgetMs) } : {}),
        [OPENCODE_CONFIG_CONTENT]: openCodeLifecycleConfig(
          environment[OPENCODE_CONFIG_CONTENT],
          this.options.openCodePluginPath
        )
      });
    }
    if (provider === "omp" || provider === "pi") {
      return prepared(coreHooksEnabled
        ? ["--extension", join(dirname(this.options.openCodePluginPath), "omp-extension.mjs")]
        : [], hookEnvironment);
    }
    if (provider === "kimi" || provider === "grok") {
      const ownHome = this.ownAccountHome(provider, accountHome);
      if (ownHome) return prepared([], hookEnvironment, this.acquireAccountHome(provider, ownHome, coreHooksEnabled, pluginCommands));
    }
    if (provider === "kimi") {
      return prepared([], hookEnvironment, this.acquireKimi(coreHooksEnabled, pluginCommands));
    }
    if (provider === "hermes") {
      return prepared([], hookEnvironment, this.acquireHermes(hermesHomeDirectory ?? this.hermesHomeDirectory, coreHooksEnabled, pluginCommands));
    }
    if (provider === "grok") return prepared([], hookEnvironment, this.acquireGrok(coreHooksEnabled, pluginCommands));
    if (provider === "antigravity") return prepared([], hookEnvironment, this.acquireAntigravity(coreHooksEnabled, pluginCommands));
    return prepared([], hookEnvironment);
  }

  recoverConfigurations(hermesProfileHomes: readonly string[] = []): void {
    recoverQwenHookSettings(this.options.runtimeDirectory);
    KimiRuntimeHooks.recover(this.kimiHomeDirectory);
    HermesRuntimeHooks.recover(this.hermesHomeDirectory);
    for (const home of new Set(hermesProfileHomes)) {
      if (home === this.hermesHomeDirectory) continue;
      try {
        HermesRuntimeHooks.recover(home);
        this.unrecoveredHermesHomes.delete(home);
      } catch (error) {
        this.unrecoveredHermesHomes.set(home, error instanceof Error ? error : new Error(String(error)));
      }
    }
    GrokRuntimeHooks.recover(this.grokHomeDirectory);
    AntigravityRuntimeHooks.recover(this.antigravityConfigDirectory);
  }

  private clearSharedOverlay(provider: AgentProvider, hermesHome = this.hermesHomeDirectory): void {
    if (provider === "kimi" && this.kimiOverlay) {
      this.kimiOverlay.cleanup();
      this.kimiOverlay = null;
      this.kimiOverlaySignature = null;
    } else if (provider === "hermes") {
      const entry = this.hermesOverlays.get(hermesHome);
      if (entry) {
        entry.overlay.cleanup();
        this.hermesOverlays.delete(hermesHome);
      }
    } else if (provider === "grok" && this.grokOverlay) {
      this.grokOverlay.cleanup();
      this.grokOverlay = null;
      this.grokOverlaySignature = null;
    } else if (provider === "antigravity" && this.antigravityOverlay) {
      this.antigravityOverlay.cleanup();
      this.antigravityOverlay = null;
      this.antigravityOverlaySignature = null;
    }
  }

  private acquireKimi(coreHooksEnabled: boolean, pluginCommands: readonly ProviderHookCommand[]): () => void {
    const signature = overlaySignature(coreHooksEnabled, pluginCommands);
    if (!this.kimiOverlay || this.kimiOverlaySignature !== signature) {
      this.kimiOverlay?.cleanup();
      this.kimiOverlay = null;
      this.kimiOverlaySignature = null;
      this.kimiOverlay = KimiRuntimeHooks.begin(
        this.kimiHomeDirectory,
        this.options.helper,
        this.platform,
        coreHooksEnabled,
        pluginCommands
      );
      this.kimiOverlaySignature = signature;
    }
    this.kimiUsers += 1;
    return once(() => {
      this.kimiUsers -= 1;
      if (this.kimiUsers !== 0) return;
      const overlay = this.kimiOverlay;
      this.kimiOverlay = null;
      this.kimiOverlaySignature = null;
      overlay?.cleanup();
    });
  }

  private acquireHermes(home: string, coreHooksEnabled: boolean, pluginCommands: readonly ProviderHookCommand[]): () => void {
    if (this.unrecoveredHermesHomes.has(home)) {
      try {
        HermesRuntimeHooks.recover(home);
        this.unrecoveredHermesHomes.delete(home);
      } catch (error) {
        const failure = error instanceof Error ? error : new Error(String(error));
        this.unrecoveredHermesHomes.set(home, failure);
        throw failure;
      }
    }
    const signature = overlaySignature(coreHooksEnabled, pluginCommands);
    let entry = this.hermesOverlays.get(home);
    if (!entry || entry.signature !== signature) {
      const previousUsers = entry?.users ?? 0;
      this.hermesOverlays.delete(home);
      entry?.overlay.cleanup();
      entry = {
        overlay: HermesRuntimeHooks.begin(
          home,
          this.options.helper,
          this.platform,
          coreHooksEnabled,
          pluginCommands
        ),
        signature,
        users: previousUsers
      };
      this.hermesOverlays.set(home, entry);
    }
    entry.users += 1;
    return once(() => {
      entry.users -= 1;
      if (entry.users !== 0) return;
      if (this.hermesOverlays.get(home) !== entry) return;
      this.hermesOverlays.delete(home);
      entry.overlay.cleanup();
    });
  }

  private acquireGrok(coreHooksEnabled: boolean, pluginCommands: readonly ProviderHookCommand[]): () => void {
    const signature = overlaySignature(coreHooksEnabled, pluginCommands);
    if (!this.grokOverlay || this.grokOverlaySignature !== signature) {
      this.grokOverlay?.cleanup();
      this.grokOverlay = null;
      this.grokOverlaySignature = null;
      this.grokOverlay = GrokRuntimeHooks.begin(
        this.grokHomeDirectory,
        this.options.helper,
        this.platform,
        coreHooksEnabled,
        pluginCommands
      );
      this.grokOverlaySignature = signature;
    }
    this.grokUsers += 1;
    return once(() => {
      this.grokUsers -= 1;
      if (this.grokUsers !== 0) return;
      const overlay = this.grokOverlay;
      this.grokOverlay = null;
      this.grokOverlaySignature = null;
      overlay?.cleanup();
    });
  }

  private acquireAntigravity(coreHooksEnabled: boolean, pluginCommands: readonly ProviderHookCommand[]): () => void {
    const signature = overlaySignature(coreHooksEnabled, pluginCommands);
    if (!this.antigravityOverlay || this.antigravityOverlaySignature !== signature) {
      this.antigravityOverlay?.cleanup();
      this.antigravityOverlay = null;
      this.antigravityOverlaySignature = null;
      this.antigravityOverlay = AntigravityRuntimeHooks.begin(
        this.antigravityConfigDirectory,
        this.options.helper,
        this.platform,
        coreHooksEnabled,
        pluginCommands
      );
      this.antigravityOverlaySignature = signature;
    }
    this.antigravityUsers += 1;
    return once(() => {
      this.antigravityUsers -= 1;
      if (this.antigravityUsers !== 0) return;
      const overlay = this.antigravityOverlay;
      this.antigravityOverlay = null;
      this.antigravityOverlaySignature = null;
      overlay?.cleanup();
    });
  }

  /** The account home this Grok/Kimi launch's overlay goes into (accountHomes.ts), or null for the default home. */
  private ownAccountHome(provider: "kimi" | "grok", candidate: string | undefined): string | null {
    return ownedAccountHome({
      root: this.options.accountHomesRoot,
      candidate,
      defaultHome: provider === "kimi" ? this.kimiHomeDirectory : this.grokHomeDirectory,
      written: provider === "kimi" ? ["config.toml", KIMI_JOURNAL, RUNTIME_BACKUPS] : ["hooks", join("hooks", GROK_HOOKS_FILE)],
      label: provider === "kimi" ? "Kimi" : "Grok"
    });
  }

  private acquireAccountHome(
    provider: "kimi" | "grok",
    home: string,
    coreHooksEnabled: boolean,
    pluginCommands: readonly ProviderHookCommand[]
  ): () => void {
    const key = `${provider}\0${home}`;
    const signature = overlaySignature(coreHooksEnabled, pluginCommands);
    let entry = this.accountOverlays.get(key);
    if (!entry) {
      entry = { overlay: null, signature: null, users: 0 };
      this.accountOverlays.set(key, entry);
    }
    // A changed hook set replaces the overlay but keeps the home's leases: launches prepared before the change still
    // hold this home, so the overlay stays until the last of them, old or new, is released (as for the default home).
    if (!entry.overlay || entry.signature !== signature) {
      const previous = entry.overlay;
      entry.overlay = null;
      entry.signature = null;
      previous?.cleanup();
      try {
        entry.overlay = provider === "kimi"
          ? KimiRuntimeHooks.begin(home, this.options.helper, this.platform, coreHooksEnabled, pluginCommands)
          : GrokRuntimeHooks.begin(home, this.options.helper, this.platform, coreHooksEnabled, pluginCommands);
      } catch (error) {
        if (entry.users === 0) this.accountOverlays.delete(key);
        throw error;
      }
      entry.signature = signature;
    }
    const owned = entry;
    owned.users += 1;
    return once(() => {
      owned.users -= 1;
      if (owned.users !== 0) return;
      if (this.accountOverlays.get(key) === owned) this.accountOverlays.delete(key);
      const overlay = owned.overlay;
      owned.overlay = null;
      owned.signature = null;
      overlay?.cleanup();
    });
  }

  /** Whether this provider can take the decision hook: Claude Code, Codex, Qwen Code (PreToolUse) and OpenCode. */
  decisionsSupported(provider: AgentProvider): boolean {
    return Boolean(this.options.permissionGate) && (provider === "opencode" || Object.hasOwn(DECISION_TOOL_MATCHERS, provider));
  }

  private pluginHookCommands(
    provider: AgentProvider,
    registrations: readonly RuntimePluginHookRegistration[]
  ): ProviderHookCommand[] {
    const source = this.options.pluginHooks;
    if (!source || provider === "opencode") return [];
    return registrations.flatMap((registration) => registration.events.flatMap((event) => (
      (PLUGIN_HOOK_TRIGGERS[provider][event] ?? []).map((trigger) => ({
        event: trigger.event,
        ...(trigger.matcher ? { matcher: trigger.matcher } : {}),
        command: pluginHookCommand(
          source.runner,
          source.registryPath,
          registration.key,
          provider,
          event,
          trigger.event,
          this.platform
        ),
        timeout: provider === "qwen" ? QWEN_HOOK_TIMEOUT_MILLISECONDS : HOOK_TIMEOUT_SECONDS
      }))
    )));
  }

  private openCodePluginEnvironment(
    registrations: readonly RuntimePluginHookRegistration[],
    coreHooksEnabled: boolean
  ): Record<string, string> {
    const source = this.options.pluginHooks;
    return {
      [LIFECYCLE_HOOKS_ENV]: coreHooksEnabled ? "1" : "0",
      ...(source && registrations.length > 0 ? {
        [PLUGIN_HOOK_REGISTRY_ENV]: source.registryPath,
        [PLUGIN_HOOK_RUNNER_COMMAND_ENV]: source.runner.command,
        [PLUGIN_HOOK_RUNNER_ENV]: source.runner.args[0] ?? "",
        [PLUGIN_HOOK_SESSION_ENV]: JSON.stringify(registrations)
      } : {})
    };
  }
}

const CLAUDE_HOOKS: readonly HookMapping[] = [
  { event: "SessionStart", state: "idle" },
  { event: "UserPromptSubmit", state: "working" },
  { event: "PermissionRequest", state: "needs_approval" },
  { event: "PostToolUse", state: "working" },
  { event: "PostToolUseFailure", state: "working" },
  { event: "Stop", state: "idle" },
  { event: "StopFailure", state: "idle" },
  { event: "SessionEnd", state: "idle" },
  { event: "Notification", matcher: "permission_prompt", state: "needs_approval" }
];

const CODEX_HOOKS: readonly HookMapping[] = [
  { event: "SessionStart", state: "idle" },
  { event: "UserPromptSubmit", state: "working" },
  { event: "PermissionRequest", state: "needs_approval" },
  { event: "PostToolUse", state: "working" },
  { event: "Stop", state: "idle" },
  { event: "SessionEnd", state: "idle" }
];

const QWEN_HOOKS: readonly HookMapping[] = [
  { event: "SessionStart", state: "idle" },
  { event: "UserPromptSubmit", state: "working" },
  { event: "PermissionRequest", state: "needs_approval" },
  { event: "PostToolUse", state: "working" },
  { event: "Stop", state: "idle" },
  { event: "StopFailure", state: "idle" },
  { event: "SessionEnd", state: "idle" },
  { event: "Notification", matcher: "permission_prompt", state: "needs_approval" },
  { event: "Notification", matcher: "idle_prompt", state: "idle" }
];

const KIMI_HOOKS: readonly HookMapping[] = [
  { event: "SessionStart", state: "idle" },
  { event: "TurnStarted", state: "working" },
  { event: "PermissionRequest", state: "needs_approval" },
  { event: "PermissionResult", state: "working" },
  { event: "Stop", state: "idle" },
  { event: "StopFailure", state: "idle" },
  { event: "Interrupt", state: "idle" },
  { event: "SessionEnd", state: "idle" }
];

const HERMES_HOOKS: readonly HookMapping[] = [
  { event: "on_session_start", state: "idle" },
  { event: "pre_llm_call", state: "working" },
  { event: "pre_approval_request", state: "needs_approval" },
  { event: "post_approval_response", state: "working" },
  { event: "on_session_end", state: "idle" }
];

const GROK_HOOKS: readonly HookMapping[] = [
  { event: "SessionStart", state: "idle" },
  { event: "UserPromptSubmit", state: "working" },
  { event: "PostToolUse", state: "working" },
  { event: "Stop", state: "idle" },
  { event: "StopFailure", state: "idle" },
  { event: "StopCancelled", state: "idle" },
  { event: "SessionEnd", state: "idle" },
  { event: "Notification", matcher: "permission_prompt", state: "needs_approval" },
  { event: "Notification", matcher: "idle_prompt", state: "idle" }
];

// Antigravity fires SessionStart only after the first prompt (never at CLI startup), where an idle hook races with
// OSC 7501 working; startup idle and blocked come from OSC 7501, while PreInvocation/Stop report turns and threadId.
const ANTIGRAVITY_HOOKS: readonly HookMapping[] = [
  { event: "PreInvocation", state: "working" },
  { event: "Stop", state: "idle" }
];

interface PluginHookTrigger {
  event: string;
  matcher?: string;
}

const PLUGIN_HOOK_TRIGGERS: Record<AgentProvider, Partial<Record<PluginAgentHookEvent, readonly PluginHookTrigger[]>>> = {
  claude: {
    "session-start": [{ event: "SessionStart" }],
    "prompt-submit": [{ event: "UserPromptSubmit" }],
    "permission-request": [{ event: "PermissionRequest" }],
    "after-tool": [{ event: "PostToolUse" }],
    stop: [{ event: "Stop" }, { event: "StopFailure" }],
    "session-end": [{ event: "SessionEnd" }]
  },
  codex: {
    "session-start": [{ event: "SessionStart" }],
    "prompt-submit": [{ event: "UserPromptSubmit" }],
    "permission-request": [{ event: "PermissionRequest" }],
    "after-tool": [{ event: "PostToolUse" }],
    stop: [{ event: "Stop" }],
    "session-end": [{ event: "SessionEnd" }]
  },
  qwen: {
    "session-start": [{ event: "SessionStart" }],
    "prompt-submit": [{ event: "UserPromptSubmit" }],
    "permission-request": [{ event: "PermissionRequest" }],
    "after-tool": [{ event: "PostToolUse" }],
    stop: [{ event: "Stop" }, { event: "StopFailure" }],
    "session-end": [{ event: "SessionEnd" }]
  },
  kimi: {
    "session-start": [{ event: "SessionStart" }],
    "prompt-submit": [{ event: "UserPromptSubmit" }],
    "permission-request": [{ event: "PermissionRequest" }],
    "permission-result": [{ event: "PermissionResult" }],
    "after-tool": [{ event: "PostToolUse" }],
    stop: [{ event: "Stop" }, { event: "StopFailure" }, { event: "Interrupt" }],
    "session-end": [{ event: "SessionEnd" }]
  },
  hermes: {
    "session-start": [{ event: "on_session_start" }],
    "prompt-submit": [{ event: "pre_llm_call" }],
    "permission-request": [{ event: "pre_approval_request" }],
    "permission-result": [{ event: "post_approval_response" }],
    "after-tool": [{ event: "post_tool_call" }],
    stop: [{ event: "on_session_end" }],
    "session-end": [{ event: "on_session_finalize" }]
  },
  grok: {
    "session-start": [{ event: "SessionStart" }],
    "prompt-submit": [{ event: "UserPromptSubmit" }],
    "permission-request": [{ event: "Notification", matcher: "permission_prompt" }],
    "after-tool": [{ event: "PostToolUse" }],
    stop: [{ event: "Stop" }, { event: "StopFailure" }, { event: "StopCancelled" }],
    "session-end": [{ event: "SessionEnd" }]
  },
  opencode: {},
  // omp and pi expose no lifecycle hooks, so no plugin events map onto them.
  omp: {},
  pi: {},
  // The Cursor CLI has no measured CanvasTTY hook events yet.
  cursor: {},
  // MiniMax Code has plugin hooks, but CanvasTTY does not write its
  // settings.json yet; plain PTY integration only.
  minimax: {},
  // The Devin CLI hook surface is not measured yet.
  devin: {},
  antigravity: {
    "session-start": [{ event: "SessionStart" }],
    "prompt-submit": [{ event: "PreInvocation" }],
    "after-tool": [{ event: "PostToolUse" }],
    stop: [{ event: "Stop" }]
  }
};

type DecisionHookProvider = "claude" | "codex" | "qwen";

/**
 * Tools the decision hook looks at: shells and file writes. Claude and Codex match exact names separated by `|`;
 * Qwen matches a regular expression on its tool ids.
 */
const DECISION_TOOL_MATCHERS: Readonly<Record<DecisionHookProvider, string>> = {
  claude: "Bash|Write|Edit|MultiEdit|NotebookEdit",
  codex: "Bash|apply_patch|Edit|Write",
  qwen: "^(run_shell_command|write_file|edit|replace)$"
};

function decisionHookCommands(
  provider: DecisionHookProvider,
  gate: RuntimeHookHelperLaunch,
  platform: NodeJS.Platform,
  decisionBudgetMs?: number
): ProviderHookCommand[] {
  validateHelper(gate);
  const { hookSeconds } = permissionGateTimings(decisionBudgetMs);
  return [{
    event: "PreToolUse",
    matcher: DECISION_TOOL_MATCHERS[provider],
    // The hook is installed only when something decides for this session, so it always fails closed.
    command: commandWithEnvironment(
      [gate.command, ...gate.args, "pretool"],
      { ...(gate.env ?? {}), ...budgetEnvironment(decisionBudgetMs), [DECISION_FAIL_CLOSED_ENV]: "1" },
      platform,
      provider === "codex" ? "powershell" : "cmd"
    ),
    // Qwen hook timeouts are milliseconds; Claude's and Codex's are seconds.
    timeout: provider === "qwen" ? hookSeconds * 1_000 : hookSeconds
  }];
}

/** The helper learns a longer decision budget from its environment; the default budget adds nothing. */
function budgetEnvironment(decisionBudgetMs: number | undefined): Record<string, string> {
  const { budgetMs } = permissionGateTimings(decisionBudgetMs);
  return decisionBudgetMs === undefined || budgetMs === permissionGateTimings().budgetMs ? {} : { [DECISION_BUDGET_ENV]: String(budgetMs) };
}

export function claudeLifecycleArgs(
  helper: RuntimeHookHelperLaunch,
  platform: NodeJS.Platform = process.platform
): string[] {
  return claudeHookArgs(helper, platform, true, []);
}

function claudeHookArgs(
  helper: RuntimeHookHelperLaunch,
  platform: NodeJS.Platform,
  coreHooksEnabled: boolean,
  pluginCommands: readonly ProviderHookCommand[],
  httpHookBase?: string
): string[] {
  validateHelper(helper);
  const base = httpHookBase === undefined ? null : claudeHttpHookBase(httpHookBase);
  return ["--settings", JSON.stringify({
    ...(coreHooksEnabled ? { showStatusInTerminalTab: true } : {}),
    hooks: groupProviderHookCommands([
      ...(coreHooksEnabled ? lifecycleCommands(CLAUDE_HOOKS, helper, platform).map((command, index) => (
        base && CLAUDE_HOOKS[index]!.event !== "SessionStart"
          ? { ...command, url: `${base}${CLAUDE_HTTP_HOOK.pathPrefix}${CLAUDE_HOOKS[index]!.state}/${CLAUDE_HOOKS[index]!.event}` }
          : command
      )) : []),
      ...pluginCommands
    ])
  })];
}

/** Only this machine's loopback listener: `http://127.0.0.1:<port>`. */
function claudeHttpHookBase(value: string): string {
  const match = /^http:\/\/127\.0\.0\.1:(\d{1,5})$/u.exec(value);
  const port = match ? Number(match[1]) : 0;
  if (!match || port < 1 || port > 65_535) throw new Error("Claude HTTP hook base must be a loopback URL with a port.");
  return value;
}

/**
 * Claude Code (2.1.281) interpolates header values only from the variables its hook lists in `allowedEnvVars`, and
 * takes them from the session's environment: the capability reaches the gateway without ever being written into the
 * `--settings` argument, which any local user can read in the process list.
 */
function claudeHttpHook(url: string, timeout: number): Record<string, unknown> {
  return {
    type: "http",
    url,
    timeout,
    headers: {
      [CLAUDE_HTTP_HOOK.sessionHeader]: `\${${AGENT_RUNTIME_ENV.terminalSessionId}}`,
      [CLAUDE_HTTP_HOOK.capabilityHeader]: `\${${AGENT_RUNTIME_ENV.capabilityToken}}`
    },
    allowedEnvVars: [AGENT_RUNTIME_ENV.terminalSessionId, AGENT_RUNTIME_ENV.capabilityToken]
  };
}

export function codexLifecycleArgs(
  helper: RuntimeHookHelperLaunch,
  platform: NodeJS.Platform = process.platform
): string[] {
  return codexHookArgs(helper, platform, true, []);
}

function codexHookArgs(
  helper: RuntimeHookHelperLaunch,
  platform: NodeJS.Platform,
  coreHooksEnabled: boolean,
  pluginCommands: readonly ProviderHookCommand[]
): string[] {
  validateHelper(helper);
  const grouped = groupProviderHookMappings([
    ...(coreHooksEnabled ? lifecycleCommands(CODEX_HOOKS, helper, platform, HOOK_TIMEOUT_SECONDS, "powershell") : []),
    ...pluginCommands
  ]);
  const events = Object.entries(grouped).flatMap(([event, mappings]) => {
    const entries = mappings.map((mapping) => {
      const matcher = mapping.matcher ? `matcher=${tomlString(mapping.matcher)},` : "";
      const hook = `type="command",command=${tomlString(mapping.command)},timeout=${mapping.timeout}`;
      return `{${matcher}hooks=[{${hook}}]}`;
    }).join(",");
    return ["-c", `hooks.${event}=[${entries}]`];
  });
  return events.length ? [...events, ...codexHookTrustArgs(grouped)] : events;
}

/** Where Codex files the hooks it reads from `-c` overrides (0.156: "Hooks need review" names this source). */
const CODEX_SESSION_FLAGS_SOURCE = "/<session-flags>/config.toml";

/**
 * Codex (0.156) stops a new session at "Hooks need review" until each hook is trusted, and an unattended subagent then
 * waits for the person. Codex keys a hook's trust by `<source>:<event>:<group>:<handler>` and stores `trusted_hash`, the
 * SHA-256 of the handler's normalized JSON. CanvasTTY states that trust for the hooks it adds itself (its lifecycle
 * helper, the decision gate and the runner of plugin hooks the person trusted in CanvasTTY), only for this run, in the
 * same `-c` layer. A project's or the person's own hooks have other sources, so they, or a changed hook, still ask the
 * person. Nothing is written to CODEX_HOME.
 */
function codexHookTrustArgs(grouped: Record<string, ProviderHookCommand[]>): string[] {
  const entries = Object.entries(grouped).flatMap(([event, mappings]) => mappings.map((mapping, group) => {
    const name = event.replace(/(?<=[a-z0-9])([A-Z])/gu, "_$1").toLowerCase();
    return `${tomlString(`${CODEX_SESSION_FLAGS_SOURCE}:${name}:${group}:0`)}={trusted_hash=${tomlString(codexHookTrustedHash(name, mapping))}}`;
  }));
  return ["-c", `hooks.state={${entries.join(",")}}`];
}

/** Codex's trusted_hash: sorted-key compact JSON of the event, the handler (as Codex fills it in) and the matcher. */
export function codexHookTrustedHash(eventName: string, mapping: Pick<ProviderHookCommand, "command" | "timeout" | "matcher">): string {
  const identity = {
    event_name: eventName,
    hooks: [{ async: false, command: mapping.command, timeout: mapping.timeout, type: "command" }],
    ...(mapping.matcher ? { matcher: mapping.matcher } : {})
  };
  return `sha256:${createHash("sha256").update(JSON.stringify(identity)).digest("hex")}`;
}

/**
 * Codex asks "Trust this folder?" once per folder. `-c projects={"<dir>"={trust_level="trusted"}}` answers it for exactly
 * these folders and this run (codex 0.156.1: it keeps config.toml's trusted folders and writes nothing; the dotted
 * `projects."<dir>".trust_level` override does not skip the question).
 */
export function codexTrustArguments(folders: readonly string[]): string[] {
  const unique = [...new Set(folders.filter((folder) => isAbsolute(folder)))];
  if (unique.length === 0) return [];
  return ["-c", `projects={${unique.map((folder) => `${tomlString(folder)}={trust_level="trusted"}`).join(",")}}`];
}

export function createQwenHookSettings(options: {
  helper: RuntimeHookHelperLaunch;
  platform?: NodeJS.Platform;
  runtimeDirectory: string;
  terminalSessionId: string;
  baseSettingsPath?: string | null;
  coreHooksEnabled?: boolean;
  pluginCommands?: readonly ProviderHookCommand[];
}): string {
  validateHelper(options.helper);
  ensurePrivateDirectory(options.runtimeDirectory);
  const path = join(options.runtimeDirectory, `qwen-hooks-${safeId(options.terminalSessionId)}.json`);
  const base = readQwenSettings(options.baseSettingsPath ?? null);
  const lifecycleHooks = groupProviderHookCommands([
    ...(options.coreHooksEnabled === false ? [] : lifecycleCommands(
      QWEN_HOOKS,
      options.helper,
      options.platform ?? process.platform,
      QWEN_HOOK_TIMEOUT_MILLISECONDS
    )),
    ...(options.pluginCommands ?? [])
  ]);
  const document = {
    ...base,
    hooks: mergeHookConfiguration(base.hooks, lifecycleHooks)
  };
  atomicWrite(path, `${JSON.stringify(document, null, 2)}\n`);
  return path;
}

function recoverQwenHookSettings(runtimeDirectory: string): void {
  if (!existsSync(runtimeDirectory)) return;
  for (const name of readdirSync(runtimeDirectory)) {
    if (/^qwen-hooks-[a-f0-9]{24}\.json$/u.test(name)) unlinkIfExists(join(runtimeDirectory, name));
  }
}

export function openCodeLifecycleConfig(raw: string | undefined, pluginPath: string): string {
  const config = parseJsonObject(raw, OPENCODE_CONFIG_CONTENT);
  const pluginUrl = pathToFileURL(pluginPath).href;
  const current = config.plugin;
  let plugins: string[];
  if (current === undefined) plugins = [];
  else if (Array.isArray(current) && current.every((value) => typeof value === "string")) {
    plugins = [...current];
  } else {
    throw new Error("OpenCode inline config field plugin must be an array of strings.");
  }
  if (!plugins.includes(pluginUrl)) plugins.push(pluginUrl);
  return JSON.stringify({ ...config, plugin: plugins });
}

export function mergeOpenCodeLaunchEnvironment(
  browser: Readonly<Record<string, string>>,
  runtime: Readonly<Record<string, string>>
): Record<string, string> {
  const browserRaw = browser[OPENCODE_CONFIG_CONTENT];
  const runtimeRaw = runtime[OPENCODE_CONFIG_CONTENT];
  if (!browserRaw || !runtimeRaw) return { ...browser, ...runtime };
  const browserConfig = parseJsonObject(browserRaw, OPENCODE_CONFIG_CONTENT);
  const runtimeConfig = parseJsonObject(runtimeRaw, OPENCODE_CONFIG_CONTENT);
  return {
    ...browser,
    ...runtime,
    [OPENCODE_CONFIG_CONTENT]: JSON.stringify({
      ...browserConfig,
      ...runtimeConfig,
      ...(browserConfig.mcp ? { mcp: browserConfig.mcp } : {}),
      ...(browserConfig.permission ? { permission: browserConfig.permission } : {})
    })
  };
}

class KimiRuntimeHooks {
  private cleaned = false;
  private readonly path: string;
  private readonly journalPath: string;
  private readonly journal: TextOverlayJournal;

  private constructor(path: string, journalPath: string, journal: TextOverlayJournal) {
    this.path = path;
    this.journalPath = journalPath;
    this.journal = journal;
  }

  static begin(
    home: string,
    helper: RuntimeHookHelperLaunch,
    platform: NodeJS.Platform,
    coreHooksEnabled: boolean,
    pluginCommands: readonly ProviderHookCommand[]
  ): KimiRuntimeHooks {
    ensurePrivateDirectory(home);
    const path = join(home, "config.toml");
    const journalPath = join(home, KIMI_JOURNAL);
    this.recover(home);
    const original = readOptional(path);
    const block = kimiHookBlock(helper, platform, coreHooksEnabled, pluginCommands);
    if (original?.includes(KIMI_MARKER_START)) {
      throw new Error("Kimi already contains an unowned CanvasTTY lifecycle hook block.");
    }
    const mutated = `${original ?? ""}${original && !original.endsWith("\n") ? "\n" : ""}${block}`;
    const journal = createTextJournal(home, "kimi", original, mutated, { block });
    atomicWrite(journalPath, `${JSON.stringify(journal)}\n`);
    atomicWrite(path, mutated, modeOf(path));
    return new KimiRuntimeHooks(path, journalPath, journal);
  }

  static recover(home: string): void {
    const journalPath = join(home, KIMI_JOURNAL);
    const journal = readJournal(journalPath);
    if (!journal) return;
    const path = join(home, "config.toml");
    cleanupTextOverlay(path, journal, String(journal.extra.block ?? ""));
    removeJournal(journalPath, journal);
  }

  cleanup(): void {
    if (this.cleaned) return;
    cleanupTextOverlay(this.path, this.journal, String(this.journal.extra.block ?? ""));
    removeJournal(this.journalPath, this.journal);
    this.cleaned = true;
  }
}

export class HermesRuntimeHooks {
  private cleaned = false;
  private readonly path: string;
  private readonly journalPath: string;
  private readonly journal: TextOverlayJournal;

  private constructor(path: string, journalPath: string, journal: TextOverlayJournal) {
    this.path = path;
    this.journalPath = journalPath;
    this.journal = journal;
  }

  static begin(
    home: string,
    helper: RuntimeHookHelperLaunch,
    platform: NodeJS.Platform,
    coreHooksEnabled: boolean,
    pluginCommands: readonly ProviderHookCommand[]
  ): HermesRuntimeHooks {
    ensurePrivateDirectory(home);
    const path = join(home, "config.yaml");
    const journalPath = join(home, ".canvastty-runtime-hermes.json");
    this.recover(home);
    const original = readOptional(path);
    const commands = groupCommandsByEvent([
      ...(coreHooksEnabled ? lifecycleCommands(HERMES_HOOKS, helper, platform) : []),
      ...pluginCommands
    ]);
    const mutated = mutateHermesHooks(original ?? "", commands, false);
    const journal = createTextJournal(home, "hermes", original, mutated, { commands });
    atomicWrite(journalPath, `${JSON.stringify(journal)}\n`);
    atomicWrite(path, mutated, modeOf(path));
    return new HermesRuntimeHooks(path, journalPath, journal);
  }

  static recover(home: string): void {
    const journalPath = join(home, ".canvastty-runtime-hermes.json");
    const journal = readJournal(journalPath);
    if (!journal) return;
    cleanupHermes(join(home, "config.yaml"), journal);
    removeJournal(journalPath, journal);
  }

  cleanup(): void {
    if (this.cleaned) return;
    cleanupHermes(this.path, this.journal);
    removeJournal(this.journalPath, this.journal);
    this.cleaned = true;
  }
}

class GrokRuntimeHooks {
  private cleaned = false;
  private readonly path: string;
  private readonly expected: string;

  private constructor(path: string, expected: string) {
    this.path = path;
    this.expected = expected;
  }

  static begin(
    home: string,
    helper: RuntimeHookHelperLaunch,
    platform: NodeJS.Platform,
    coreHooksEnabled: boolean,
    pluginCommands: readonly ProviderHookCommand[]
  ): GrokRuntimeHooks {
    const hooksDirectory = join(home, "hooks");
    ensurePrivateDirectory(hooksDirectory);
    const path = join(hooksDirectory, GROK_HOOKS_FILE);
    this.recover(home);
    if (existsSync(path)) throw new Error("Grok CanvasTTY lifecycle hook path is already occupied.");
    const expected = `${JSON.stringify({
      hooks: groupProviderHookCommands([
        ...(coreHooksEnabled ? lifecycleCommands(GROK_HOOKS, helper, platform) : []),
        ...pluginCommands
      ])
    }, null, 2)}\n`;
    atomicWrite(path, expected);
    return new GrokRuntimeHooks(path, expected);
  }

  static recover(home: string): void {
    const path = join(home, "hooks", GROK_HOOKS_FILE);
    const current = readOptional(path);
    if (current === null) return;
    if (
      (!isOwnLifecycleHookText(current) && !current.includes("plugin-hook-runner.mjs"))
      || !current.includes('"hooks"')
    ) {
      throw new Error("Grok CanvasTTY lifecycle hook path is occupied by an unowned file.");
    }
    unlinkSync(path);
  }

  cleanup(): void {
    if (this.cleaned) return;
    const current = readOptional(this.path);
    if (current === this.expected) unlinkSync(this.path);
    else if (current !== null) {
      console.warn("CanvasTTY did not remove Grok lifecycle hooks because the owned file changed.");
    }
    this.cleaned = true;
  }
}

const ANTIGRAVITY_GROUPED_EVENTS = new Set(["PreToolUse", "PostToolUse"]);

class AntigravityRuntimeHooks {
  private cleaned = false;
  private readonly pluginDir: string;
  private readonly manifestPath: string;
  private readonly hooksPath: string;
  private readonly expectedManifest: string;
  private readonly expectedHooks: string;

  private constructor(
    pluginDir: string,
    manifestPath: string,
    hooksPath: string,
    expectedManifest: string,
    expectedHooks: string
  ) {
    this.pluginDir = pluginDir;
    this.manifestPath = manifestPath;
    this.hooksPath = hooksPath;
    this.expectedManifest = expectedManifest;
    this.expectedHooks = expectedHooks;
  }

  static begin(
    configDirectory: string,
    helper: RuntimeHookHelperLaunch,
    platform: NodeJS.Platform,
    coreHooksEnabled: boolean,
    pluginCommands: readonly ProviderHookCommand[]
  ): AntigravityRuntimeHooks {
    const pluginDir = join(configDirectory, "plugins", ANTIGRAVITY_PLUGIN_NAME);
    const manifestPath = join(pluginDir, "plugin.json");
    const hooksPath = join(pluginDir, "hooks.json");
    this.recover(configDirectory);
    if (existsSync(hooksPath)) throw new Error("Antigravity CanvasTTY lifecycle hook path is already occupied.");
    ensurePrivateDirectory(pluginDir);

    const commands: ProviderHookCommand[] = [
      ...(coreHooksEnabled ? lifecycleCommands(ANTIGRAVITY_HOOKS, helper, platform) : []),
      ...pluginCommands
    ];
    const events: Record<string, unknown[]> = {};
    for (const command of commands) {
      const list = events[command.event] ?? [];
      if (ANTIGRAVITY_GROUPED_EVENTS.has(command.event)) {
        list.push({
          matcher: command.matcher ?? "*",
          hooks: [{ type: "command", command: command.command, timeout: command.timeout }]
        });
      } else {
        list.push({ type: "command", command: command.command, timeout: command.timeout });
      }
      events[command.event] = list;
    }

    const expectedManifest = `${JSON.stringify({ name: ANTIGRAVITY_PLUGIN_NAME }, null, 2)}\n`;
    const expectedHooks = `${JSON.stringify({ [ANTIGRAVITY_PLUGIN_NAME]: events }, null, 2)}\n`;
    atomicWrite(manifestPath, expectedManifest);
    atomicWrite(hooksPath, expectedHooks);
    return new AntigravityRuntimeHooks(pluginDir, manifestPath, hooksPath, expectedManifest, expectedHooks);
  }

  static recover(configDirectory: string): void {
    const pluginDir = join(configDirectory, "plugins", ANTIGRAVITY_PLUGIN_NAME);
    const hooksPath = join(pluginDir, "hooks.json");
    const current = readOptional(hooksPath);
    if (current === null) return;
    if (
      (!isOwnLifecycleHookText(current) && !current.includes("plugin-hook-runner.mjs"))
      || !current.includes(`"${ANTIGRAVITY_PLUGIN_NAME}"`)
    ) {
      throw new Error("Antigravity CanvasTTY lifecycle hook path is occupied by an unowned file.");
    }
    rmSync(pluginDir, { recursive: true, force: true });
  }

  cleanup(): void {
    if (this.cleaned) return;
    const currentHooks = readOptional(this.hooksPath);
    const currentManifest = readOptional(this.manifestPath);
    if (currentHooks === this.expectedHooks && (currentManifest === this.expectedManifest || currentManifest === null)) {
      rmSync(this.pluginDir, { recursive: true, force: true });
    } else if (currentHooks !== null) {
      console.warn("CanvasTTY did not remove Antigravity lifecycle hooks because the owned file changed.");
    }
    this.cleaned = true;
  }
}

interface TextOverlayJournal {
  version: 1;
  provider: "kimi" | "hermes";
  originalHash: string | null;
  mutatedHash: string;
  backupPath: string;
  extra: Record<string, unknown>;
}

function createTextJournal(
  home: string,
  provider: "kimi" | "hermes",
  original: string | null,
  mutated: string,
  extra: Record<string, unknown>
): TextOverlayJournal {
  const backupDirectory = join(home, RUNTIME_BACKUPS);
  ensurePrivateDirectory(backupDirectory);
  const backupPath = join(backupDirectory, `${provider}-${randomUUID()}.bak`);
  if (original !== null) atomicWrite(backupPath, original, modeOf(join(home, provider === "kimi" ? "config.toml" : "config.yaml")));
  return {
    version: 1,
    provider,
    originalHash: original === null ? null : hashText(original),
    mutatedHash: hashText(mutated),
    backupPath,
    extra
  };
}

function cleanupTextOverlay(path: string, journal: TextOverlayJournal, block: string): void {
  const current = readOptional(path);
  if (current === null) return;
  if (hashText(current) === journal.mutatedHash) {
    restoreFromBackup(path, journal.originalHash, journal.backupPath, "CanvasTTY lifecycle backup is missing or invalid.");
    return;
  }
  if (block && current.includes(block)) {
    atomicWrite(path, current.replace(block, ""), modeOf(path));
    return;
  }
  if (current.includes(KIMI_MARKER_START) || current.includes(KIMI_MARKER_END)) {
    throw new Error("CanvasTTY Kimi lifecycle hook ownership changed before cleanup.");
  }
}

function cleanupHermes(path: string, journal: TextOverlayJournal): void {
  const current = readOptional(path);
  if (current === null) return;
  if (hashText(current) === journal.mutatedHash) {
    restoreFromBackup(path, journal.originalHash, journal.backupPath, "CanvasTTY lifecycle backup is missing or invalid.");
    return;
  }
  const commands = journal.extra.commands;
  if (!isRecord(commands)) throw new Error("Hermes lifecycle recovery journal is invalid.");
  atomicWrite(path, mutateHermesHooks(current, commands as Record<string, string[]>, true), modeOf(path));
}

function mutateHermesHooks(raw: string, commands: Record<string, string[]>, remove: boolean): string {
  const { parseDocument } = yaml();
  let document = parseDocument(raw, { strict: true, uniqueKeys: true });
  if (document.errors.length > 0) throw new Error("Hermes YAML lifecycle configuration is invalid.");
  let value = document.toJS({ maxAliasCount: 100 }) as unknown;
  if (value === null || value === undefined) {
    value = {};
    document = parseDocument("{}\n", { strict: true, uniqueKeys: true });
  }
  if (!isRecord(value)) throw new Error("Hermes YAML lifecycle configuration must be an object.");
  const hooksValue = value.hooks;
  if (hooksValue !== undefined && !isRecord(hooksValue)) {
    throw new Error("Hermes YAML hooks field must be an object.");
  }
  for (const [event, eventCommands] of Object.entries(commands)) {
    const current = hooksValue && isRecord(hooksValue) ? hooksValue[event] : undefined;
    if (current !== undefined && !Array.isArray(current)) {
      throw new Error(`Hermes hook ${event} must be an array.`);
    }
    const entries = Array.isArray(current) ? [...current] : [];
    const owned = (entry: unknown) => isRecord(entry)
      && typeof entry.command === "string"
      && eventCommands.includes(entry.command)
      && entry.timeout === HOOK_TIMEOUT_SECONDS;
    const related = (entry: unknown) => isRecord(entry)
      && typeof entry.command === "string"
      && isOwnLifecycleHookText(entry.command)
      && entry.command.includes(event);
    if (remove && entries.some((entry) => related(entry) && !owned(entry))) {
      throw new Error(`CanvasTTY Hermes lifecycle hook ownership changed for ${event}.`);
    }
    const next = remove
      ? entries.filter((entry) => !owned(entry))
      : [...entries, ...eventCommands.filter((command) => !entries.some((entry) => (
        isRecord(entry) && entry.command === command && entry.timeout === HOOK_TIMEOUT_SECONDS
      ))).map((command) => ({ command, timeout: HOOK_TIMEOUT_SECONDS }))];
    if (next.length > 0) document.setIn(["hooks", event], next);
    else if (document.has("hooks") && document.hasIn(["hooks", event])) document.deleteIn(["hooks", event]);
  }
  const nextValue = document.toJS({ maxAliasCount: 100 }) as unknown;
  if (isRecord(nextValue) && isRecord(nextValue.hooks) && Object.keys(nextValue.hooks).length === 0) {
    if (document.has("hooks")) document.delete("hooks");
  }
  return document.toString({ lineWidth: 0 });
}

function kimiHookBlock(
  helper: RuntimeHookHelperLaunch,
  platform: NodeJS.Platform,
  coreHooksEnabled: boolean,
  pluginCommands: readonly ProviderHookCommand[]
): string {
  const hooks = [
    ...(coreHooksEnabled ? lifecycleCommands(KIMI_HOOKS, helper, platform) : []),
    ...pluginCommands
  ].map((mapping) => [
    "[[hooks]]",
    `event = ${tomlString(mapping.event)}`,
    `command = ${tomlString(mapping.command)}`,
    `timeout = ${mapping.timeout}`
  ].join("\n")).join("\n\n");
  return `${KIMI_MARKER_START}\n${hooks}\n${KIMI_MARKER_END}\n`;
}

function lifecycleCommands(
  mappings: readonly HookMapping[],
  helper: RuntimeHookHelperLaunch,
  platform: NodeJS.Platform,
  timeout = HOOK_TIMEOUT_SECONDS,
  windowsShell: "cmd" | "powershell" = "cmd"
): ProviderHookCommand[] {
  return mappings.map((mapping) => ({
    event: mapping.event,
    ...(mapping.matcher ? { matcher: mapping.matcher } : {}),
    command: hookCommand(helper, mapping, platform, windowsShell),
    timeout
  }));
}

function groupProviderHookCommands(commands: readonly ProviderHookCommand[]): Record<string, unknown[]> {
  const mappings = groupProviderHookMappings(commands);
  const grouped: Record<string, unknown[]> = {};
  for (const [event, entries] of Object.entries(mappings)) {
    grouped[event] = entries.map((mapping) => ({
      ...(mapping.matcher ? { matcher: mapping.matcher } : {}),
      hooks: [mapping.url ? claudeHttpHook(mapping.url, mapping.timeout) : {
        type: "command",
        command: mapping.command,
        timeout: mapping.timeout
      }]
    }));
  }
  return grouped;
}

function groupProviderHookMappings(
  commands: readonly ProviderHookCommand[]
): Record<string, ProviderHookCommand[]> {
  const grouped: Record<string, ProviderHookCommand[]> = {};
  const seen = new Set<string>();
  for (const mapping of commands) {
    const identity = `${mapping.event}\0${mapping.matcher ?? ""}\0${mapping.url ?? mapping.command}\0${mapping.timeout}`;
    if (seen.has(identity)) continue;
    seen.add(identity);
    (grouped[mapping.event] ??= []).push(mapping);
  }
  return grouped;
}

function groupCommandsByEvent(commands: readonly ProviderHookCommand[]): Record<string, string[]> {
  const grouped: Record<string, string[]> = {};
  for (const command of commands) (grouped[command.event] ??= []).push(command.command);
  return grouped;
}

function overlaySignature(
  coreHooksEnabled: boolean,
  pluginCommands: readonly ProviderHookCommand[]
): string {
  return JSON.stringify([coreHooksEnabled, pluginCommands]);
}

function hookCommand(
  helper: RuntimeHookHelperLaunch,
  mapping: HookMapping,
  platform: NodeJS.Platform,
  windowsShell: "cmd" | "powershell" = "cmd"
): string {
  const args = [helper.command, ...helper.args, mapping.state, mapping.event];
  return commandWithEnvironment(args, helper.env ?? {}, platform, windowsShell);
}

function pluginHookCommand(
  runner: RuntimeHookHelperLaunch,
  registryPath: string,
  key: string,
  provider: AgentProvider,
  event: PluginAgentHookEvent,
  providerEvent: string,
  platform: NodeJS.Platform
): string {
  const args = [
    runner.command,
    ...runner.args,
    registryPath,
    key,
    provider,
    event,
    providerEvent
  ];
  return commandWithEnvironment(args, runner.env ?? {}, platform, provider === "codex" ? "powershell" : "cmd");
}

function commandWithEnvironment(
  args: string[],
  environment: Readonly<Record<string, string>>,
  platform: NodeJS.Platform,
  windowsShell: "cmd" | "powershell" = "cmd"
): string {
  const entries = Object.entries(environment);
  if (platform === "win32") {
    if (windowsShell === "powershell") {
      const prefix = entries.map(([key, value]) => `$env:${key}=${powershellQuote(value)}`).join("; ");
      const command = `& ${args.map(powershellQuote).join(" ")}; exit $LASTEXITCODE`;
      return `${prefix ? `${prefix}; ` : ""}${command}`;
    }
    const prefix = entries.map(([key, value]) => (
      `set "${key}=${value.replaceAll("%", "%%").replaceAll('"', '\\"')}"`
    )).join(" && ");
    return `${prefix ? `${prefix} && ` : ""}${windowsCommand(args)}`;
  }
  const prefix = entries.map(([key, value]) => `${key}=${shellQuote(value)}`).join(" ");
  const command = args.map(shellQuote).join(" ");
  return prefix ? `${prefix} ${command}` : command;
}

function shellQuote(value: string): string {
  return `'${value.replaceAll("'", `'"'"'`)}'`;
}

function powershellQuote(value: string): string {
  return `'${value.replaceAll("'", "''")}'`;
}

function windowsCommand(args: string[]): string {
  return args.map((value) => `"${value.replaceAll("%", "%%").replaceAll('"', '\\"')}"`).join(" ");
}

function tomlString(value: string): string {
  return JSON.stringify(value);
}

function prepared(
  args: string[],
  environment: Record<string, string>,
  cleanup: () => void = () => undefined
): PreparedProviderRuntimeLaunch {
  return { args, environment, releaseConfiguration: once(cleanup) };
}

function once(action: () => void): () => void {
  let called = false;
  return () => {
    if (called) return;
    called = true;
    action();
  };
}

function validateHelper(helper: RuntimeHookHelperLaunch): void {
  if (!helper || typeof helper.command !== "string" || helper.command.length === 0) {
    throw new Error("Agent runtime hook helper command is invalid.");
  }
  if (!Array.isArray(helper.args) || helper.args.some((arg) => typeof arg !== "string")) {
    throw new Error("Agent runtime hook helper arguments are invalid.");
  }
  if (helper.env && Object.keys(helper.env).some((key) => key !== "ELECTRON_RUN_AS_NODE")) {
    throw new Error("Agent runtime hook helper environment is not allow-listed.");
  }
}

function absoluteHome(path: string, name: string): string {
  if (!isAbsolute(path)) throw new Error(`${name} must be an absolute path.`);
  return path;
}

function modeOf(path: string): number {
  try {
    return statSync(path).mode & 0o777;
  } catch {
    return FILE_MODE;
  }
}

function safeId(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex").slice(0, 24);
}

function readJournal(path: string): TextOverlayJournal | null {
  const raw = readOptional(path);
  if (raw === null) return null;
  const value: unknown = JSON.parse(raw);
  if (
    !isRecord(value)
    || value.version !== 1
    || (value.provider !== "kimi" && value.provider !== "hermes")
    || (value.originalHash !== null && typeof value.originalHash !== "string")
    || typeof value.mutatedHash !== "string"
    || typeof value.backupPath !== "string"
    || !isRecord(value.extra)
  ) throw new Error("CanvasTTY lifecycle recovery journal is invalid.");
  return value as unknown as TextOverlayJournal;
}

function removeJournal(path: string, journal: TextOverlayJournal): void {
  unlinkIfExists(path);
  unlinkIfExists(journal.backupPath);
  try {
    const backupDirectory = dirname(journal.backupPath);
    if (existsSync(backupDirectory) && readFileNames(backupDirectory).length === 0) rmSync(backupDirectory);
  } catch {
    // A concurrently active overlay may still own the shared backup directory.
  }
}

function readFileNames(path: string): string[] {
  return readdirSync(path);
}

function parseJsonObject(raw: string | undefined, name: string): Record<string, unknown> {
  if (!raw || raw.trim().length === 0) return {};
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    throw new Error(`${name} must contain valid JSON before CanvasTTY can extend it.`);
  }
  if (!isRecord(value)) throw new Error(`${name} must contain a JSON object.`);
  return value;
}

function resolveQwenSystemSettingsPath(
  configured: string | undefined,
  environment: Readonly<Record<string, string | undefined>>,
  platform: NodeJS.Platform
): string | null {
  const explicit = configured?.trim();
  if (explicit) {
    if (!isAbsolute(explicit)) throw new Error(`${QWEN_SYSTEM_SETTINGS} must be an absolute path.`);
    return explicit;
  }
  const defaultPath = platform === "win32"
    ? win32.join(environment.ProgramData?.trim() || "C:\\ProgramData", "qwen-code", "settings.json")
    : platform === "darwin"
      ? "/Library/Application Support/QwenCode/settings.json"
      : "/etc/qwen-code/settings.json";
  return existsSync(defaultPath) ? defaultPath : null;
}

function readQwenSettings(path: string | null): Record<string, unknown> {
  if (!path) return {};
  const raw = readOptional(path);
  if (raw === null) {
    throw new Error(`Qwen system settings file does not exist: ${path}`);
  }
  return parseJsonObject(raw, "Qwen system settings file");
}

function mergeHookConfiguration(
  current: unknown,
  lifecycle: Record<string, unknown[]>
): Record<string, unknown[]> {
  if (current !== undefined && !isRecord(current)) {
    throw new Error("Qwen system settings hooks field must be an object.");
  }
  const result: Record<string, unknown[]> = {};
  if (isRecord(current)) {
    for (const [event, entries] of Object.entries(current)) {
      if (!Array.isArray(entries)) {
        throw new Error(`Qwen system settings hook ${event} must be an array.`);
      }
      result[event] = [...entries];
    }
  }
  for (const [event, entries] of Object.entries(lifecycle)) {
    result[event] = [...(result[event] ?? []), ...entries];
  }
  return result;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === "object" && !Array.isArray(value));
}
