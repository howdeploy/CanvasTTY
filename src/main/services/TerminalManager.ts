import { accountProfileCli, accountProfileBaseEnvironment, assertAccountProfileContribution } from "./agentAccountProfiles.ts";
import type { AgentAccountProfile } from "../../shared/contracts.ts";
import { randomUUID } from "node:crypto";
import { containerChoice, isContainerEnvironment } from "../../shared/containerTargets.ts";
import { ContainerRuntime, markEmptyPiSession } from "./ContainerRuntime.ts";
import { codexPromptSubmit } from "../../shared/codexKeyboard.ts";
import { DEFAULT_SESSION_SIZE } from "../../shared/sessionPlacement.ts";
import { ORCHESTRATION_ENV } from "./agent-browser/orchestration-protocol.ts";
import { connectedLaunchEnvironment } from "../../agent-runtime/launch-environment.mjs";
import { instrumentShellCodex, resumeShellCodex } from "./shellCodexLaunch.ts";
import type { HelperLaunch } from "./agentHelpers.ts";
import { realpathSync, statSync } from "node:fs";
import { constants as osConstants, homedir } from "node:os";
import { basename, dirname, join } from "node:path";
import { isPathInside } from "../../agent-runtime/path-inside.mjs";
import * as pty from "node-pty";
import type { IPty } from "node-pty";
import type {
  CreateSessionRequest,
  GitRiskReport,
  Point,
  ProviderId,
  RestartSessionOptions,
  SessionBounds,
  SessionEnvironmentChoice,
  SessionRole,
  SessionEvent,
  SessionMetadata,
  SessionRemovedEvent,
  SessionRestoreMode,
  SessionSnapshot,
  ShortcutBindings,
  TerminalBufferSnapshot,
  TerminalDataEvent
} from "../../shared/contracts.ts";
import {
  CANVAS_LAUNCHER_ITEMS,
  INITIAL_TERMINAL_COLS,
  INITIAL_TERMINAL_ROWS,
  IPC
} from "../../shared/contracts.ts";
import { DEFAULT_SHORTCUTS } from "../../shared/contracts.ts";
import type {
  AgentBrowserLaunchCoordinator,
  PreparedAgentBrowserPtyLaunch
} from "./agent-browser/AgentBrowserBridge.ts";
import { AGENT_BROWSER_ENV } from "./agent-browser/AgentBrowserBridge.ts";
import { ORCHESTRATION_TOOL_NAMES } from "../../agent-browser/orchestration-catalog.mjs";
import type { OrchestrationLaunchCoordinator, PreparedOrchestrationPtyLaunch } from "./agent-browser/OrchestrationBridge.ts";
import type {
  AgentRuntimeLaunchCoordinator,
  PreparedAgentRuntimePtyLaunch
} from "./agent-runtime/AgentRuntimeBridge.ts";
import {
  AGENT_RUNTIME_ENV,
  CAPTURE_ANSWER_ENV,
  CAPTURE_ANSWER_EXPIRES_AT_ENV,
  CAPTURE_RESULT_ENV,
  CODEX_STARTUP_FAILED_EXIT_CODE,
  normalizeThreadId
} from "../../agent-runtime/runtime-protocol.mjs";
import {
  CONTROL_CLI_ENV,
  CONTROL_CONNECTION_ENV,
  controlEnvironment,
  type ControlConnection
} from "./agent-control/controlCapabilities.ts";
import { codexTrustArguments, mergeOpenCodeLaunchEnvironment } from "./agent-runtime/ProviderRuntimeLaunch.ts";
import { accountHookHome } from "./accountHomes.ts";
import { openCodeProjectFolderEnvironment } from "./openCodeConfig.ts";
import { onDiskPath } from "./onDiskPath.ts";
import { processWorkingDirectory } from "./processWorkingDirectory.ts";
import { RESULT_CAPTURE_PROVIDERS } from "./resultCapture.ts";
import { launchEffortProblem, launchModelProblem, type ReasoningEffort } from "../../shared/launchModel.ts";
import type { ModelCheckContext } from "./providerModels.ts";
import { SecretRedactionRegistry } from "./safety/SecretRedaction.ts";
import type { DecisionSession } from "./DecisionHooks.ts";
import { tryPtyOperation } from "./ptySafety.ts";
import { SessionScreen, terminalScreenText } from "./materials/sessionScreen.ts";
import { TerminalReplayState } from "./terminalReplayState.ts";
import { codexPromptInput, codexTerminalComposerReady } from "./codexInput.ts";
import { claudeTerminalComposerReady, promptComposer, promptPasteObserved, type PromptDeliveryReceipt } from "./promptDelivery.ts";
import { kimiComposerReady } from "./kimiInput.ts";
import { OpenCodeStartupReadiness, waitsForOpenCodeStartup } from "./openCodeInput.ts";
import { terminalFailureDetails } from "./terminalFailureDetails.ts";
import { canResumeThreadById, resolveTerminalLaunch } from "./terminalLaunch.ts";
import { DEFAULT_HERMES_PROFILE, hermesProfileHome, isValidHermesProfileName } from "./hermesProfiles.ts";
import { isLaunchProfile, PROFILE_RANK, profileAvailable, profileCeiling, type LaunchProfile } from "../../shared/autoMode.ts";
import type { AgentIsolation, IsolationDecision } from "./isolation/AgentIsolation.ts";
import { controlGrantFolder } from "./isolation/AgentIsolation.ts";
import { auditRepositories, neutralizeRepositories, type GitRiskRepository } from "./isolation/gitAudit.ts";
import { LaunchRefusal } from "./launchRefusal.ts";
import { configuredMode } from "./configuredMode.ts";
import { envKey, RESERVED_ENV, type LaunchPipeline, type PreparedLaunch } from "./LaunchPipeline.ts";
import type { EnvironmentRegistry } from "./EnvironmentRegistry.ts";
import { agentEnvironment, shellEnvironment } from "./ambientProviderKeys.ts";
import {
  persistedTerminalSession,
  normalizeNestedCodex,
  type NestedCodexSession,
  type PersistedEnvironmentRef,
  type PersistedSessionExtras,
  type PersistedTerminalSession,
  type TerminalSessionStore
} from "./TerminalSessionStore.ts";
import { chooseResume, conversationFolder, planSessionRestore, restorableRecords, type ResumeRequest, type RestoreStep } from "./sessionRestorePlan.ts";
import type { ProviderCliRegistry, UnavailableProviderCli } from "./providerCliRegistry.ts";
import {
  createProviderLifecycleParser,
  initialSessionStatus,
  type ProviderLifecycleParser
} from "./providerLifecycle.ts";

const MAX_SCROLLBACK_CHARS = 240_000;
const OUTPUT_BATCH_MS = 16;
/**
 * A flood of PTY output (e.g. `cat` on a huge file) can emit many `data` events before the batch timer's
 * callback runs, since each event only needs the event loop, not the timer's turn. Without a cap, pendingOutput
 * grows unbounded for that whole burst. Once a session's queued output crosses this many UTF-16 code units, it
 * is flushed immediately instead of waiting for the timer.
 */
const MAX_PENDING_OUTPUT_CHARS = 1_048_576;
/** Bound the whole PTY -> IPC -> xterm parser queue, including hidden windows. */
export const MAX_UNPARSED_OUTPUT_CHARS = 1_048_576;
const RESUME_UNPARSED_OUTPUT_CHARS = 262_144;
/** How long repeated setBounds/rename/etc. calls are coalesced before the session store is rewritten once. */
const PERSISTENCE_DEBOUNCE_MS = 150;
const MIN_TERMINAL_SIZE = { width: 420, height: 260 };
const MAX_TERMINAL_SIZE = { width: 1_600, height: 1_100 };

interface ManagedSession {
  projectLaunch?: { path: string; environment?: SessionEnvironmentChoice };
  metadata: SessionMetadata;
  process: IPty | null;
  cols: number;
  rows: number;
  bufferChunks: string[];
  bufferStart: number;
  bufferLength: number;
  replayState?: TerminalReplayState;
  outputOffset: number;
  pendingOutput: string[];
  pendingOutputChars: number;
  /** The renderer confirms bytes only after xterm's asynchronous parser consumed them. */
  parsedOutputOffset?: number;
  outputPausedProcess?: IPty;
  rendererDetached?: boolean;
  agentBrowser: PreparedAgentBrowserPtyLaunch | null;
  agentRuntime: PreparedAgentRuntimePtyLaunch | null;
  agentOrchestration: PreparedOrchestrationPtyLaunch | null;
  lifecycle: ProviderLifecycleParser | null;
  awaitingInitialResize: boolean;
  resumeOnLaunch: ResumeRequest;
  /** The provider's own conversation id, once its hook reported it (or from the saved record). */
  threadId?: string;
  nestedInvocationId?: string;
  captureResult: boolean;
  /** Observed turn starts, including a submitted follow-up while the CLI stays working. */
  turnStarts?: number;
  /** turnStarts when the last submitted prompt was delivered; undefined while none was. */
  promptTurnMark?: number;
  /** The last turn's final answer its hook or plugin reported (captureResult only); cleared when a prompt is submitted or a turn starts. */
  answer?: { text: string; truncated: boolean; at: number };
  /**
   * Plugin options, environment ref (or, until the plugin has prepared it, the launcher's environment choice)
   * and owning plugin carried into the saved record.
   */
  extras: PersistedSessionExtras;
  /** Bumped per launch attempt, so a late plugin answer never starts a superseded launch. */
  launchToken: number;
  /** Removes the current run's plugin files; called when the process exits. */
  launchCleanup: (() => Promise<void>) | null;
  /** Deferred launches still need the restore policy when their turn comes. */
  restoringLaunch: boolean;
  /** The environment was prepared or resumed in this run of the app, so it can be wrapped now. */
  environmentReady: boolean;
  /** Bumped by every launch the person or the app asks for (create, restart, restore); input waits for one. */
  launchEpoch: number;
  /** An automation-owned paste-only draft may be extended in this launch; submit or person input clears it. */
  codexDraftEpoch?: number;
  /** Automated writes are ordered within the launch that received the request. */
  inputQueue?: Promise<InputDelivery>;
  /** Fresh output after a submitted write is required before reusing a gated composer; this is not an acceptance ack. */
  automatedSubmit?: { epoch: number; outputOffset: number };
  manualInputRevision?: number;
  cleanInputRevision?: number;
  workingInputRevision?: number;
  promptDelivery?: PromptDeliveryReceipt;
  incompletePrompt?: boolean;
  /** Output from an earlier launch or restored replay cannot prove this process is ready. */
  launchOutputOffset?: number;
  /** OpenCode's current launch showed its text cursor in its full-screen input view. */
  openCodeStartup?: OpenCodeStartupReadiness;
  /** Input waiting for this launch to start (deliverInput): woken whenever the launch moves on. */
  launchWaiters: Set<() => void>;
  /** Brought back from the saved sessions at startup (plugins see a "restored" event, not "created"). */
  restored?: boolean;
  /** What the CLI's own title last showed (Claude: spinner working, «✳» no turn running). */
  titleState?: "idle" | "working" | "needs_approval";
  /** How often the agent's lifecycle hooks reported; Claude's title defers to hooks once they have. */
  hookSignals?: number;
  /** Set after the person answered a hooked Claude prompt; see settleAnsweredPrompt. */
  answeredPromptTimer?: ReturnType<typeof setTimeout>;
  /**
   * Counts the approval requests the card has shown (see approvalRequest). Never reset, a relaunch included, so a
   * reader comparing it with an earlier value never mistakes a new request for one it already saw.
   */
  approvalRequests?: number;
  /**
   * The current approval request: whether a request hook (not only a title or an echo) has told it yet, and the
   * output offset and time it was counted at (see approvalPrompt).
   */
  approvalRequestState?: { hooked: boolean; outputOffset: number; at: number };
}

type EnvironmentService = Pick<EnvironmentRegistry,
  "available" | "unavailableReason" | "normalizeChoice" | "prepare" | "resume" | "wrap" | "release" | "describe">
  & Partial<Pick<EnvironmentRegistry, "keeps">>;
type LaunchOutcome = "launched" | "failed" | "superseded";
/** Why a launch did not start: the CLI is missing, or a launch rule refused it. */
interface LaunchFailure { diagnostic: string; exitCode?: number }
/**
 * Who asked for a card: the person (launcher, restore), a person-owned automation through the control endpoint, a
 * plugin service, or an orchestrator (a subagent). Only the person may start YOLO without a prior acknowledgement,
 * and never for a subagent.
 */
export type LaunchOrigin = "person" | "control" | "plugin" | "subagent";

interface PlannedSpawn {
  command: string;
  args: string[] | string;
  cwd: string;
  /** The full environment the PTY gets. */
  env: Record<string, string>;
  /** What CanvasTTY and launch contributors set for this launch (without the person's own environment). */
  launchEnvironment: Record<string, string>;
  agentBrowser: PreparedAgentBrowserPtyLaunch | null;
  agentRuntime: PreparedAgentRuntimePtyLaunch | null;
  agentOrchestration: PreparedOrchestrationPtyLaunch | null;
  cleanup(): void;
}
/** Quitting with saving off asks environments to stop compute, but never waits longer than this. */
const QUIT_RELEASE_TIMEOUT_MS = 3_000;
/**
 * Quitting waits this long for the PTYs it hung up to exit, then kills the rest and waits `PTY_KILL_WAIT_MS` more.
 * node-pty reports an exit through a native callback into JavaScript; one that arrives while Electron tears the
 * Node environment down cannot run there, and node-pty turns that into a C++ exception that aborts the app.
 */
export const PTY_EXIT_WAIT_MS = 2_000;
export const PTY_KILL_WAIT_MS = 1_000;
/** Longer than every plugin step of a launch together (prepare, resume, launch options, wrap). */
export const LAUNCH_INPUT_WAIT_MS = 60_000;
/** A menu's "Esc to cancel" hint sits in its last lines; output above them is not a menu. */
const DISMISS_HINT_LINES = 8;

/** `delivered` acknowledges a PTY write, not the CLI accepting or submitting it. */
export type InputDelivery = ({ delivered: true } | { delivered: false; reason: string }) & { receipt?: PromptDeliveryReceipt };

interface PromptInput {
  startedAt: number;
  text: string;
  submit: boolean;
  staged: boolean;
  beforeSubmit?: () => boolean | void;
  receipt: PromptDeliveryReceipt;
}

type LaunchContribution = Extract<PreparedLaunch, { ok: true }>;

export interface ProviderLifecycleSignal {
  kind: "lifecycle";
  state: "idle" | "working" | "needs_approval";
  event?: string;
  requestId?: string;
  threadId?: string;
}

/**
 * Why a snapshot reports a failing status, when that reason is not an ordinary
 * transition into failure: "restore" re-derived a persisted session's status
 * at launch, "user" is the outcome of a launch the user asked for in the UI.
 */
export type FailureOrigin = "restore" | "user";

type Emit = (
  channel: typeof IPC.terminalData | typeof IPC.terminalSession | typeof IPC.terminalRemoved | typeof IPC.terminalGitRisk,
  payload: TerminalDataEvent | SessionEvent | SessionRemovedEvent | GitRiskReport
) => void;

export class TerminalManager {
  private codexSessionLauncher?: HelperLaunch;
  private keyboardShortcuts: ShortcutBindings = { ...DEFAULT_SHORTCUTS };
  private readonly sessions = new Map<string, ManagedSession>();
  private lastLocalInputId?: string;
  private readonly emit: Emit;
  private readonly providerClis: ProviderCliRegistry;
  private readonly agentBrowser?: AgentBrowserLaunchCoordinator;
  private readonly agentRuntime?: AgentRuntimeLaunchCoordinator;
  private readonly spawnPty: typeof pty.spawn;
  private onProjectLaunch: ((path: string, environment?: SessionEnvironmentChoice) => void) | null = null;
  private personProjectLaunchAllowed: () => boolean = () => true;
  private readonly platform: NodeJS.Platform;
  // Renderer-reported card visibility, keyed by session and holding the
  // outputOffset at the moment it was hidden: the last offset the card saw.
  // Output keeps flowing through emit while hidden, addressed to the observers
  // only (see flushOutput), so the batch queue never holds renderer output.
  private readonly hiddenSinceOffset = new Map<string, number>();
  // Sessions with output waiting for the next batch, flushed together by one
  // timer: every session's batch leaves in the same task, so the renderer
  // transport can send them as one message (main/index.ts).
  private readonly queuedOutput = new Map<string, ManagedSession>();
  private outputTimer: ReturnType<typeof setTimeout> | null = null;
  private lifecycleHooksEnabled: boolean;
  private agentOrchestration: OrchestrationLaunchCoordinator | null = null;
  // Plugin tools a session of this role and agent gets in canvastty_agents (EP-6), read at launch.
  private pluginToolNames: (role: SessionRole, provider: ProviderId) => string[] = () => [];
  private launchPipeline: (Pick<LaunchPipeline, "normalizeOptions" | "unavailable" | "prepare" | "forgetSession"> & Partial<Pick<LaunchPipeline, "hasPolicy">>) | null = null;
  private sessionStore: TerminalSessionStore | null = null;
  private sessionRestoreMode: SessionRestoreMode = "off";
  private hasRestoreHeadroom?: () => boolean;
  private readonly restoreQueue = new Map<ManagedSession, SessionMetadata["restoreNote"]>();
  private restoreTimer?: ReturnType<typeof setTimeout>;
  private restoring?: { session: ManagedSession; since: number };
  // Without the registry a placed session can only come back stopped: it never runs locally.
  private environments: EnvironmentService | null = null;
  private containers = new ContainerRuntime(() => []);
  // Every text an agent reads from another card passes through it (EP-8).
  private redaction = new SecretRedactionRegistry();
  // Where each running card was actually started (an environment may move it) and its agent config folder.
  private readonly launchContexts = new Map<string, { cwd: string; configDir: string | null }>();
  private modelCheck: (provider: ProviderId, model: string | undefined, context: ModelCheckContext) => string | null = () => null;
  // Whether base protection is on (Settings → Agents); OpenCode's auto profile lets shell commands run without asking
  // only then. Unknown counts as off.
  private baseProtectionOn: () => boolean = () => false;
  // The model and effort of a card whose first launch runs before the card is registered (create, restore).
  private accountProfiles: () => readonly AgentAccountProfile[] = () => [];
  private restoredAccountProfiles: AgentAccountProfile[] = [];
  private readonly startingAccounts = new Map<string, AgentAccountProfile>();
  private readonly startingModels = new Map<string, LaunchModelChoice>();
  private readonly initialCodexInputs = new Map<string, { prompt: string; imagePath: string }>();
  private quitting = false;
  private readonly quitReleases: Promise<void>[] = [];
  // Every PTY started here whose exit has not been reported yet, closed cards included, with that exit.
  private readonly liveProcesses = new Map<IPty, Promise<void>>();
  /** Closed POSIX cards retain only their own PTY's bounded hang-up escalation until exit. */
  private readonly closedProcessTimers = new Map<IPty, ReturnType<typeof setTimeout>>();
  private suppressPersistence = false;
  // Coalesces rapid persistence requests (a drag fires setBounds many times a second) into one
  // normalize+stringify+atomic-write of the session store instead of one per call.
  private persistenceTimer: ReturnType<typeof setTimeout> | null = null;
  // The live agent-control descriptor, handed only to orchestrator-role sessions
  // spawned while it is set; null while the endpoint is off.
  private controlConnection: ControlConnection | null = null;
  // The operating-system isolation layer (null: none configured, e.g. in unit tests).
  private isolation: Pick<AgentIsolation, "decide" | "wrap" | "containment"> | null = null;
  // Removes a launch's isolation folder (profile, TMPDIR) once its process ended or the card closed.
  private readonly isolationCleanups = new Map<string, () => void>();
  /** Open git risk reports by id: the card it belongs to (none once closed) and what neutralize removes. */
  private readonly gitRisks = new Map<string, { sessionId: string | null; repositories: GitRiskRepository[] }>();
  /** When isolated launches started whose card did not exist yet (see wrapIsolated). */
  private readonly isolationStarts = new Map<string, number>();
  // Plugin owners of cards being created (before the card exists), so their first launch counts as delegated.
  private readonly startingOwners = new Map<string, string>();
  // What a card's first launch found in its CLI's own configuration, before the card exists.
  private readonly pendingConfiguredModes = new Map<string, { mode: string; source: string }>();
  // Whether the person acknowledged YOLO for a CLI (Settings: acknowledgedDangerousProfiles); unset allows it.
  private yoloAcknowledged: (provider: ProviderId) => boolean = () => true;
  // Set and cleared around a single synchronous session emit (see emitSession):
  // the main process reads it from its emit callback to tell a failure that is
  // merely re-derived state from one the user just caused.
  private emittingFailureOrigin: FailureOrigin | null = null;
  private hermesRootHome = join(homedir(), ".hermes");
  private readonly startingHermesProfiles = new Map<string, string>();

  constructor(
    emit: Emit,
    providerClis: ProviderCliRegistry,
    agentBrowser?: AgentBrowserLaunchCoordinator,
    agentRuntime?: AgentRuntimeLaunchCoordinator,
    lifecycleHooksEnabled = true,
    spawnPty: typeof pty.spawn = pty.spawn,
    platform: NodeJS.Platform = globalThis.process.platform
  ) {
    this.emit = emit;
    this.providerClis = providerClis;
    this.agentBrowser = agentBrowser;
    this.agentRuntime = agentRuntime;
    this.spawnPty = spawnPty;
    this.platform = platform;
    this.lifecycleHooksEnabled = lifecycleHooksEnabled;
  }

  configureProjectLaunch(listener: (path: string, environment?: SessionEnvironmentChoice) => void, allowed: () => boolean = () => true): void {
    this.onProjectLaunch = listener;
    this.personProjectLaunchAllowed = allowed;
  }

  /** The operating-system isolation layer around delegated and non-manual agents (isolation/AgentIsolation.ts). */
  configureIsolation(isolation: Pick<AgentIsolation, "decide" | "wrap" | "containment"> | null): void {
    this.isolation = isolation;
  }

  /** The layer can contain an agent here now (what a "contained" auto needs). */
  containment(): boolean {
    try { return this.isolation?.containment() === true; } catch { return false; }
  }

  /** Whether the person acknowledged YOLO for a CLI; read at every YOLO launch that is not the person's own click. */
  configureYoloAcknowledgement(acknowledged: (provider: ProviderId) => boolean): void {
    this.yoloAcknowledged = (provider) => { try { return acknowledged(provider) === true; } catch { return false; } };
  }

  configureOrchestration(coordinator: OrchestrationLaunchCoordinator | null): void {
    this.agentOrchestration = coordinator;
  }

  configureHermesHome(home: string): void {
    this.hermesRootHome = home;
  }

  private hermesHomeFor(provider: ProviderId, hermesProfile?: string): string | null {
    if (provider !== "hermes") return null;
    return hermesProfileHome(this.hermesRootHome, hermesProfile ?? DEFAULT_HERMES_PROFILE);
  }

  configureCodexSessionLauncher(launcher: HelperLaunch): void {
    this.codexSessionLauncher = launcher;
  }

  setKeyboardShortcuts(shortcuts: ShortcutBindings): void {
    this.keyboardShortcuts = { ...shortcuts };
  }

  /** Plugin agent tools: a session any of them applies to gets the canvastty_agents bridge. */
  configureAgentTools(names: ((role: SessionRole, provider: ProviderId) => string[]) | null): void {
    this.pluginToolNames = names ?? (() => []);
  }

  /** Plugin launch contributors; without them a session with launch options is never launched. */
  configureLaunchPipeline(pipeline: (Pick<LaunchPipeline, "normalizeOptions" | "unavailable" | "prepare" | "forgetSession"> & Partial<Pick<LaunchPipeline, "hasPolicy">>) | null): void {
    this.launchPipeline = pipeline;
  }

  /** Plugin session environments; without them a placed session is never launched. */
  configureEnvironments(registry: EnvironmentService | null): void {
    this.environments = registry;
  }

  configureContainers(runtime: ContainerRuntime): void {
    this.containers = runtime;
  }

  containerInventory(connection: unknown) {
    return this.containers.inventory(connection, terminalEnvironment());
  }

  /** The app-wide redaction registry (vault keys, plugin secrets); cards add their launch secrets to it. */
  configureRedaction(registry: SecretRedactionRegistry): void {
    this.redaction = registry;
  }

  /** Masks known secrets and key shapes in text another agent reads (observe, result, control screen, failures). */
  redactSecrets<T extends string | null>(text: T): T {
    return (text === null ? text : this.redaction.redact(text)) as T;
  }

  /** `redactSecrets(text)` cut to its last `maxChars` characters, masking only a window around that tail. */
  redactSecretsTail(text: string, maxChars: number): string {
    return this.redaction.redactTail(text, maxChars);
  }

  /** What decision hooks need to know about a running agent card; null for terminals and unknown ids. */
  decisionContext(id: string): DecisionSession | null {
    const session = this.sessions.get(id);
    if (!session || session.metadata.provider === "terminal") return null;
    const launched = this.launchContexts.get(id);
    return {
      provider: session.metadata.provider,
      role: session.metadata.role ?? "agent",
      cwd: launched?.cwd ?? session.metadata.cwd,
      configDirs: launched?.configDir ? [launched.configDir] : [],
      profile: session.metadata.profile
    };
  }

  /**
   * What plugins may know about a card (EP-4): its metadata, the folder it actually runs in (an environment may
   * move it) and its environment ref. No screen text.
   */
  pluginContext(id: string): {
    metadata: SessionMetadata; workingDirectory: string; environment: PersistedEnvironmentRef | null; restored: boolean; owner: string | null;
  } | null {
    const session = this.sessions.get(id);
    if (!session) return null;
    return {
      metadata: publicSessionMetadata(session),
      workingDirectory: this.launchContexts.get(id)?.cwd ?? session.metadata.cwd,
      environment: session.extras.environment ? structuredClone(session.extras.environment) : null,
      restored: session.restored === true,
      owner: session.extras.ownerPluginId ?? null
    };
  }

  /** Records the plugin that started a card (EP-4); saved with the card so control survives a restore. */
  setPluginOwner(id: string, pluginId: string): void {
    const session = this.sessions.get(id);
    if (!session || session.extras.ownerPluginId === pluginId) return;
    session.extras.ownerPluginId = pluginId;
    this.schedulePersistence();
  }

  /** Check the local catalog after the account for the new card is known. */
  configureModelCheck(check: TerminalManager["modelCheck"]): void {
    this.modelCheck = check;
  }

  configureBaseProtection(enabled: () => boolean): void {
    this.baseProtectionOn = () => { try { return enabled() === true; } catch { return false; } };
  }

  configureSessionPersistence(store: TerminalSessionStore, mode: SessionRestoreMode, hasRestoreHeadroom?: () => boolean): void {
    this.sessionStore = store;
    this.sessionRestoreMode = mode;
    this.hasRestoreHeadroom = hasRestoreHeadroom;
  }

  captureWorkspaceSessions(): PersistedTerminalSession[] {
    return [...this.sessions.values()].map(session => persistedTerminalSession(session.metadata, session.threadId, session.extras));
  }

  async restoreWorkspaceSessions(records: PersistedTerminalSession[], mode: "reopen" | "continue", publishLayout?: () => Promise<void>) {
    const existing = new Set(this.sessions.keys());
    // Do not resume environments, spawn duplicate processes or change a live card.
    const missing = records.filter(record => !existing.has(record.id));
    const opened = new Map<string, ManagedSession>();
    try {
      await this.restoreSessionRecords(missing.map(record => ({ ...record, restore: true })), mode, opened);
      await publishLayout?.();
    } catch (error) {
      // Only dispose cards created by this attempt, even if a card has since been replaced.
      for (const [id, session] of opened) {
        if (this.sessions.get(id) === session) this.dispose(id);
      }
      if (opened.size) await this.persistSessions().catch(() => undefined);
      throw error;
    }
    return records.map(record => {
      const session = this.sessions.get(record.id);
      return { id: record.id, title: record.title,
        state: existing.has(record.id) ? "existing" as const : session && session.metadata.exitCode === null ? "opened" as const : "stopped" as const,
        ...(session?.metadata.failureDetails ? { detail: session.metadata.failureDetails } : {}) };
    });
  }

  async restorePersistedSessions(): Promise<void> {
    const store = this.sessionStore;
    if (!store) return;
    const persisted = await store.load();
    if (this.sessionRestoreMode === "off") {
      if (persisted.length > 0) await store.clear();
      return;
    }

    await this.restoreSessionRecords(persisted, this.sessionRestoreMode);
  }

  private async restoreSessionRecords(persisted: PersistedTerminalSession[], mode: SessionRestoreMode, opened?: Map<string, ManagedSession>): Promise<void> {
    const batchProfiles = persisted.flatMap(record => record.accountProfile ? [structuredClone(record.accountProfile)] : []);
    this.restoredAccountProfiles.push(...batchProfiles);
    try {
      // Environments resume first, only for cards that come back at all; a card whose environment stopped comes
      // back stopped with the plugin's reason and never runs locally instead. A card that does not come back (not
      // restored, or a subagent whose parent is gone) leaves the saved state now: its environment is released.
      const resumed = new Map<string, { ok: true } | { ok: false; reason: string }>();
      const environments = this.environments;
      if (environments) {
        const restorable = new Set(restorableRecords(persisted, mode, (id) => this.sessions.has(id)).map((record) => record.id));
        await Promise.all(persisted.map(async (record) => {
          if (!record.environment || isContainerEnvironment(record.environment) || !environments.available(record.environment)) return;
          if (!restorable.has(record.id)) {
            if (!this.sessions.has(record.id)) await environments.release(record.environment, record.id, { keepData: true, reason: "closed" });
            return;
          }
          if (record.lastState !== "running") return;
          resumed.set(record.id, await environments.resume(record.environment, record.id));
        }));
      }
      // Then parents come first; a subagent whose owning session is gone restores
      // as nothing, since its parent's runtime state no longer exists.
      const steps = planSessionRestore(persisted, mode, {
        liveCards: [...this.sessions.values()].map(({ metadata, extras }) => ({
          id: metadata.id, provider: metadata.provider, cwd: metadata.cwd, environment: extras.environment
        })),
        isLiveSession: (id) => this.sessions.has(id),
        environmentAvailable: (environment, record) => resumed.get(record.id)?.ok ?? this.environmentUsable(environment),
        launchOptionsAvailable: (options) => this.unavailableLaunchPlugins(options).length === 0
      });
      for (const step of steps) this.restorePersistedSession(step, resumed.get(step.record.id), opened);
      this.drainRestoreQueue();
      await this.persistSessions();
    } finally {
      const owned = new Set(batchProfiles);
      this.restoredAccountProfiles = this.restoredAccountProfiles.filter(profile => !owned.has(profile));
    }
  }

  // Register every card before starting PTYs: a quit during slow startup must save the whole workspace.
  private drainRestoreQueue(): void {
    if (this.restoreTimer || this.quitting || !this.restoreQueue.size) return;
    const next = this.restoreQueue.keys().next().value;
    if (!next) return;
    const previous = this.restoring;
    const elapsed = previous ? Date.now() - previous.since : 0;
    // Not all CLIs implement status hooks. Give a silent CLI a bounded startup window.
    const busy = previous && previous.session.metadata.exitCode === null
      && (elapsed < 2000 || (previous.session.metadata.status === "unavailable"
        && elapsed < (previous.session.outputOffset > 0 ? 8000 : 45000)));
    const lowMemory = !busy && this.hasRestoreHeadroom && !this.hasRestoreHeadroom();
    if (lowMemory && next.metadata.restoreNote !== "memory-wait") {
      next.metadata.restoreNote = "memory-wait";
      this.emitSession(next.metadata);
    }
    if (!busy && !lowMemory) {
      const note = this.restoreQueue.get(next);
      this.restoreQueue.delete(next);
      this.restoring = { session: next, since: Date.now() };
      if (note) next.metadata.restoreNote = note;
      else delete next.metadata.restoreNote;
      this.launchAwaitingSession(next.metadata.id, next);
      if (!this.restoreQueue.size) return;
    }
    this.restoreTimer = setTimeout(() => {
      this.restoreTimer = undefined;
      this.drainRestoreQueue();
    }, lowMemory ? 2000 : 500);
    this.restoreTimer.unref?.();
  }

  async setSessionRestoreMode(mode: SessionRestoreMode): Promise<void> {
    if (this.sessionRestoreMode === mode) return;
    this.sessionRestoreMode = mode;
    if (mode === "off") await this.sessionStore?.clear();
    else await this.persistSessions();
  }

  /** The per-card "Don't restore this card" choice. */
  setRestore(id: string, restore: boolean): SessionMetadata {
    const session = this.sessions.get(id);
    if (!session) throw new Error("Terminal session does not exist.");
    if (typeof restore !== "boolean") throw new Error("Restore choice is invalid.");
    if (restore) delete session.metadata.skipRestore;
    else session.metadata.skipRestore = true;
    this.emitSession(session.metadata);
    this.schedulePersistence();
    return publicSessionMetadata(session);
  }

  async shutdown(): Promise<void> {
    this.quitting = true;
    clearTimeout(this.restoreTimer);
    this.restoreTimer = undefined;
    this.restoreQueue.clear();
    this.restoring = undefined;
    if (this.persistenceTimer !== null) {
      clearTimeout(this.persistenceTimer);
      this.persistenceTimer = null;
    }
    await this.persistSessions().catch((error) => {
      console.warn("CanvasTTY terminal window state could not be saved during shutdown.", error);
    });
    this.suppressPersistence = true;
    // Quitting keeps every environment for the next start; nothing is released as "closed".
    this.disposeAll();
    await Promise.allSettled(this.quitReleases.splice(0));
    if (this.sessionStore) await this.sessionStore.flush().catch(() => undefined);
  }

  async shutdownForUpdate(): Promise<() => Promise<void>> {
    const sessions = [...this.sessions.values()].map(session => persistedTerminalSession(session.metadata, session.threadId, session.extras));
    await this.shutdown();
    let restored = false;
    return async () => {
      if (restored) return;
      restored = true;
      this.suppressPersistence = false;
      this.quitting = false;
      // A cancelled update returns every open card, including cards excluded from restart persistence.
      await this.restoreSessionRecords(sessions.map(record => ({ ...record, restore: true })), "continue");
      for (const descriptor of sessions) {
        const session = this.sessions.get(descriptor.id);
        if (session && !descriptor.restore) {
          session.metadata.skipRestore = true;
          this.emitSession(session.metadata);
        }
      }
      await this.persistSessions();
    };
  }

  /**
   * Resolves once every PTY this manager started has exited, so the app never finishes quitting while a native
   * exit watcher is still pending. Called after `shutdown()` (which hung every card up): a process still running
   * after `exitWaitMs` is killed, and after `killWaitMs` more the wait gives up. Returns how many never exited.
   */
  async waitForProcessExits(exitWaitMs = PTY_EXIT_WAIT_MS, killWaitMs = PTY_KILL_WAIT_MS): Promise<number> {
    if (this.liveProcesses.size === 0) return 0;
    if (!await this.allProcessesExited(exitWaitMs)) {
      for (const process of this.liveProcesses.keys()) {
        try {
          // Windows PTYs take no signal.
          if (globalThis.process.platform === "win32") process.kill();
          else process.kill("SIGKILL");
        } catch {
          // Already gone.
        }
      }
      await this.allProcessesExited(killWaitMs);
    }
    return this.liveProcesses.size;
  }

  private allProcessesExited(timeoutMs: number): Promise<boolean> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timedOut = new Promise<false>((resolve) => { timer = setTimeout(() => resolve(false), timeoutMs); });
    const exited = Promise.all(this.liveProcesses.values()).then(() => true as const);
    return Promise.race([exited, timedOut]).finally(() => clearTimeout(timer));
  }

  /**
   * Every card's metadata, without its scrollback: at initial hydration every card subscribes and calls
   * readBuffer() for its own history anyway (attachTerminalOutput), so a full copy here would only be
   * serialized across IPC and thrown away unread. Use readBuffer(id) for a card's actual history.
   */
  list(): SessionSnapshot[] {
    return [...this.sessions.values()].map((session) => ({ ...structuredClone(session.metadata), buffer: "" }));
  }

  /**
   * Takes the failure origin of the session event being emitted right now, or
   * null for an ordinary snapshot. Only meaningful inside the emit callback:
   * the value is one-shot, so one failure can never be announced twice.
   */
  consumeFailureOrigin(): FailureOrigin | null {
    const origin = this.emittingFailureOrigin;
    this.emittingFailureOrigin = null;
    return origin;
  }

  listMetadata(): SessionMetadata[] {
    return [...this.sessions.values()].map(publicSessionMetadata);
  }

  /** One session's metadata by id, or null. Unlike list(), a lookup never copies any scrollback. */
  getMetadata(id: string): SessionMetadata | null {
    const session = this.sessions.get(id);
    return session ? publicSessionMetadata(session) : null;
  }

  /** Files resolves a live local shell at selection time without changing launch/restore metadata. */
  async getWorkingDirectory(id: string): Promise<string | undefined> {
    const session = this.sessions.get(id);
    if (!session) return undefined;
    const process = session.process;
    // Remote/environment wrappers and non-shell providers retain their launch-directory semantics.
    if (session.metadata.provider !== "terminal" || session.extras.environment || session.extras.environmentChoice
      || (this.platform !== "darwin" && this.platform !== "linux")
      || !process || session.metadata.exitCode !== null) return session.metadata.cwd;
    if (this.quitting) return undefined;
    const epoch = session.launchEpoch;
    const cwd = await processWorkingDirectory(process.pid, this.platform);
    if (this.quitting || this.sessions.get(id) !== session || session.process !== process
      || session.launchEpoch !== epoch || session.metadata.exitCode !== null) return undefined;
    return cwd;
  }

  geometry(id: string): { cols: number; rows: number } {
    const session = this.sessions.get(id);
    if (!session) throw new Error("Terminal session does not exist.");
    return { cols: session.cols, rows: session.rows };
  }

  /**
   * Whether a submitted prompt was delivered to the session (through deliverInput) and whether a turn has started since
   * then; null when the session does not exist.
   */
  turnProgress(id: string): { promptSent: boolean; turnStartedSincePrompt: boolean } | null {
    const session = this.sessions.get(id);
    if (!session) return null;
    const mark = session.promptTurnMark;
    return { promptSent: mark !== undefined, turnStartedSincePrompt: mark !== undefined && (session.turnStarts ?? 0) > mark };
  }

  /**
   * Identifies the approval request the card shows now: it advances each time the card turns needs_approval, and on
   * each further request hook while it stays needs_approval (a second PermissionRequest right after the person answered
   * the first moves neither the status nor the revision). A permission_prompt Notification while the card already
   * waits is the same prompt again and does not advance it, except for Grok, whose Notification is its only request
   * hook. The first request hook after a title (Qwen) or an echo turned the card needs_approval is that same request.
   * null when the session does not exist.
   */
  approvalRequest(id: string): number | null {
    const session = this.sessions.get(id);
    return session ? session.approvalRequests ?? 0 : null;
  }

  /**
   * The output offset and time at which the current approval request was counted, so a reader can tell whether the
   * prompt has reached the screen since; null when the session does not exist or has shown no request.
   */
  approvalPrompt(id: string): { outputOffset: number; at: number } | null {
    const state = this.sessions.get(id)?.approvalRequestState;
    return state ? { outputOffset: state.outputOffset, at: state.at } : null;
  }

  /** The session's output offset without copying its scrollback; null when it does not exist. */
  outputOffset(id: string): number | null {
    return this.sessions.get(id)?.outputOffset ?? null;
  }

  /** Credit comes from xterm's write callback, never from merely receiving an IPC batch. */
  acknowledgeOutput(id: string, outputOffset: number): void {
    if (!Number.isSafeInteger(outputOffset)) return;
    const session = this.sessions.get(id);
    if (!session || outputOffset < (session.parsedOutputOffset ?? 0) || outputOffset > session.outputOffset) return;
    session.parsedOutputOffset = outputOffset;
    const process = session.outputPausedProcess;
    if (!process || process !== session.process || !this.liveProcesses.has(process)
      || session.outputOffset - outputOffset > RESUME_UNPARSED_OUTPUT_CHARS) return;
    if (tryPtyOperation(() => process.resume())) session.outputPausedProcess = undefined;
  }

  readBuffer(id: string): TerminalBufferSnapshot {
    const session = this.sessions.get(id);
    if (!session) throw new Error("Terminal session does not exist.");
    return {
      buffer: session.bufferChunks.slice(session.bufferStart).join(""),
      outputOffset: session.outputOffset,
      ...(session.replayState ? { restorePrefix: session.replayState.prefix() } : {})
    };
  }

  /**
   * New agents receive role-scoped connections. Existing sessions are
   * not re-spawned, so their environment stays as it was at launch.
   */
  /** Includes every saved home before restore starts its first process. */
  accountProfilesForIsolation(): readonly AgentAccountProfile[] {
    return [...this.restoredAccountProfiles, ...this.startingAccounts.values(),
      ...[...this.sessions.values()].flatMap(session => session.metadata.accountProfile ? [session.metadata.accountProfile] : [])];
  }

  configureAccountProfiles(profiles: () => readonly AgentAccountProfile[]): void {
    this.accountProfiles = profiles;
  }

  setControlConnection(connection: ControlConnection | null): void {
    this.controlConnection = connection ? { ...connection } : null;
  }

  create(
    request: CreateSessionRequest,
    control: { captureResult?: boolean; answerCaptureGrantExpiresAt?: number; origin?: LaunchOrigin; ownerPluginId?: string } = {}
  ): SessionSnapshot {
    assertCreateRequest(request, this.containment());
    const origin: LaunchOrigin = request.role === "subagent" ? "subagent" : control.origin ?? "person";
    if (request.profile === "yolo" && request.provider !== "terminal") {
      // YOLO is the person's decision, made in the launcher for that CLI; nothing else starts it on their behalf.
      if (origin === "subagent") throw new LaunchRefusal("YOLO (bypass) is never given to a subagent.");
      if (!this.yoloAcknowledged(request.provider)) {
        throw new LaunchRefusal(`YOLO for ${request.provider} was not acknowledged by the person. They choose it once in CanvasTTY's launcher; ${origin === "plugin" ? "a plugin" : origin === "control" ? "the control endpoint" : "a launch"} cannot start it before that.`);
      }
    }
    // A typed path (an orchestrator's spawn_agent, the control CLI) may spell the folder in another Unicode form
    // than the disk does; the CLI would then see its own project as a foreign folder.
    request = { ...request, cwd: onDiskPath(request.cwd) };
    const container = isContainerEnvironment(request.environment);
    if (container && (origin === "plugin" || control.ownerPluginId || request.profile !== "normal"
      || request.role === "orchestrator" || request.launchOptions || request.environment?.options
      || request.initialPrompt !== undefined || request.initialImagePath !== undefined || request.hermesProfile)) {
      throw new LaunchRefusal("Container targets require a normal agent or terminal without host launch options.");
    }
    const threadId = request.resumeThreadId === undefined ? undefined : normalizeThreadId(request.provider, request.resumeThreadId);
    if (request.resumeThreadId !== undefined && (!threadId || !canResumeThreadById(request.provider)
      || (request.environment && (!container || origin !== "person")))) {
      throw new Error("Invalid conversation resume request.");
    }
    if (request.forkConversation !== undefined && (request.forkConversation !== true || !threadId
      || !container || request.provider !== "pi" || origin !== "person")) {
      throw new LaunchRefusal("A conversation copy needs a Pi target and the original session id.");
    }
    const resume: ResumeRequest = threadId ? { threadId, ...(request.forkConversation ? { fork: true } : {}) } : null;
    const modelChoice = launchModelChoice(request.provider, request.model, request.effort);
    if (control.captureResult && !RESULT_CAPTURE_PROVIDERS.has(request.provider)) {
      throw new Error("Result capture requires a Codex or OpenCode session.");
    }
    assertDirectory(request.cwd);
    if (request.initialPrompt !== undefined || request.initialImagePath !== undefined) {
      if (request.provider !== "codex" || request.resumeThreadId !== undefined
        || typeof request.initialPrompt !== "string" || !request.initialPrompt.trim()
        || request.initialPrompt.length > 20_000 || typeof request.initialImagePath !== "string") {
        throw new Error("A new Codex chat needs one initial prompt and image.");
      }
      const imagePath = realpathSync(request.initialImagePath);
      if (!isPathInside(realpathSync(request.cwd), imagePath) || !statSync(imagePath).isFile()) {
        throw new Error("Initial Codex image must be a file in the project folder.");
      }
      request = { ...request, initialImagePath: imagePath };
    }

    const role = request.role ?? "agent";
    if (request.parentSessionId !== undefined && !this.sessions.has(request.parentSessionId)) {
      throw new Error("Parent terminal session does not exist.");
    }

    let accountProfile: AgentAccountProfile | undefined;
    if (request.accountProfileId !== undefined) {
      if (typeof request.accountProfileId !== "string" || origin !== "person" || request.provider === "terminal" || request.environment) {
        throw new LaunchRefusal("Account profiles are selected by the person for local agent sessions only.");
      }
      const selected = this.accountProfiles().find((p) => p.id === request.accountProfileId && p.provider === request.provider && p.launcherEnabled);
      if (!selected) throw new LaunchRefusal("The selected account profile is missing or disabled. Choose a profile again.");
      accountProfile = structuredClone(selected);
    } else if (origin === "subagent" && request.parentSessionId) {
      const parent = this.sessions.get(request.parentSessionId)?.metadata.accountProfile;
      if (parent?.provider === request.provider) accountProfile = structuredClone(parent);
    }
    if (accountProfile && request.environment) {
      throw new LaunchRefusal("A local account profile cannot be combined with a plugin environment.");
    }
    const launchOptions = this.launchPipeline
      ? this.launchPipeline.normalizeOptions(request.provider, request.launchOptions, origin === "subagent" ? { delegated: true } : undefined)
      : request.launchOptions === undefined ? undefined : failWith("Plugin launch options are not available.");
    const localCatalog = !container && !(request.provider === "codex" && (request.environment || launchOptions));
    if (localCatalog && (modelChoice.model !== undefined || modelChoice.effort !== undefined)) {
      let problem: string | null = null;
      try { problem = this.modelCheck(request.provider, modelChoice.model, { effort: modelChoice.effort, account: accountProfile }); }
      catch { /* No listing available. The CLI can still resolve the request. */ }
      if (problem) throw new LaunchRefusal(problem);
    }
    const delegated = origin === "subagent" || control.ownerPluginId !== undefined;
    // The isolation layer decides before anything starts: a subagent without it runs in normal, a launch that
    // needs it and cannot have it is refused.
    const decision = this.decideIsolation(request.provider, request.profile, delegated, null);
    if (decision.refuse) throw new LaunchRefusal(decision.refuse);
    if (decision.profile !== request.profile) request = { ...request, profile: decision.profile };
    const bound = container
      ? this.containers.bind(request.environment!.kind, request.provider, request.cwd, origin !== "person")
      : undefined;
    if (bound && threadId && !request.forkConversation) this.checkContainerThread(request.provider, bound, threadId);
    const environmentChoice = bound ? containerChoice(bound.kind) : this.environments
      ? this.environments.normalizeChoice(request.provider, request.environment) ?? null
      : request.environment === undefined ? null : failWith("Plugin environments are not available.");

    const hermesProfile = request.provider === "hermes" ? request.hermesProfile : undefined;
    if (hermesProfile !== undefined && !isValidHermesProfileName(hermesProfile)) {
      throw new Error(`Unknown Hermes profile: ${String(hermesProfile)}`);
    }

    const id = randomUUID();
    const metadata: SessionMetadata = {
      id,
      revision: 0,
      provider: request.provider,
      ...(accountProfile ? { accountProfile } : {}),
      profile: request.profile,
      title: request.title?.trim() || defaultTitle(request.provider, request.cwd, hermesProfile),
      titleCustomized: Boolean(request.title?.trim()),
      cwd: request.cwd,
      position: request.position,
      size: DEFAULT_SESSION_SIZE,
      role,
      ...(request.parentSessionId !== undefined ? { parentSessionId: request.parentSessionId } : {}),
      status: initialSessionStatus(request.provider),
      startedAt: Date.now(),
      exitCode: null,
      failureDetails: null,
      ...modelChoice,
      ...(bound ? { environment: environmentBadge(bound) } : {}),
      ...(hermesProfile ? { hermesProfile } : {}),
      ...(decision.isolation ? { isolation: decision.isolation } : {})
    };
    const awaitMeasuredGrid = !bound && request.provider === "grok"
      && this.providerClis.get(request.provider).state === "available";
    // With launch options, an environment or a launch policy the plugins answer first; the card waits and launches when they do.
    const contributed = (Boolean(launchOptions) || Boolean(environmentChoice) || this.policyApplies(request.provider)) && !awaitMeasuredGrid;
    this.startingModels.set(id, modelChoice);
    if (hermesProfile) this.startingHermesProfiles.set(id, hermesProfile);
    if (accountProfile) this.startingAccounts.set(id, accountProfile);
    if (request.initialPrompt && request.initialImagePath) {
      this.initialCodexInputs.set(id, { prompt: request.initialPrompt, imagePath: request.initialImagePath });
    }
    if (control.ownerPluginId !== undefined) this.startingOwners.set(id, control.ownerPluginId);
    let launched: ReturnType<TerminalManager["spawnProcess"]>;
    try {
      launched = awaitMeasuredGrid || contributed
        ? { process: null, agentBrowser: null, agentRuntime: null, agentOrchestration: null, failure: null }
        : this.spawnProcess(id, request.provider, request.profile, request.cwd,
          INITIAL_TERMINAL_COLS, INITIAL_TERMINAL_ROWS, resume, control.captureResult, role,
          control.answerCaptureGrantExpiresAt, null, request.parentSessionId);
    } finally {
      this.startingModels.delete(id);
      this.startingHermesProfiles.delete(id);
      this.startingAccounts.delete(id);
      this.startingOwners.delete(id);
    }
    setEditorBindings(metadata, launched.nativeEditor);
    if (launched.failure) applyLaunchFailure(metadata, launched.failure);
    const configured = this.pendingConfiguredModes.get(id);
    this.pendingConfiguredModes.delete(id);
    if (configured) metadata.configuredMode = configured;

    const session: ManagedSession = {
      ...(origin === "person" && request.provider !== "terminal" && !request.resumeThreadId
        ? { projectLaunch: { path: request.cwd, ...(environmentChoice ? { environment: environmentChoice } : {}) } } : {}),
      metadata,
      process: launched.process,
      cols: INITIAL_TERMINAL_COLS,
      rows: INITIAL_TERMINAL_ROWS,
      bufferChunks: [],
      bufferStart: 0,
      bufferLength: 0,
      outputOffset: 0,
      pendingOutput: [],
      pendingOutputChars: 0,
      agentBrowser: launched.agentBrowser,
      agentRuntime: launched.agentRuntime,
      agentOrchestration: launched.agentOrchestration,
      lifecycle: this.lifecycleHooksEnabled
        ? createProviderLifecycleParser(request.provider, request.cwd)
        : null,
      awaitingInitialResize: awaitMeasuredGrid,
      resumeOnLaunch: resume,
      ...(threadId ? { threadId } : {}),
      captureResult: control.captureResult === true,
      extras: {
        ...(launchOptions ? { options: launchOptions } : {}),
        ...(bound ? { environment: bound } : environmentChoice ? { environmentChoice } : {}),
        ...(control.ownerPluginId !== undefined ? { ownerPluginId: control.ownerPluginId } : {})
      },
      launchToken: 0,
      launchCleanup: null,
      restoringLaunch: false,
      environmentReady: false,
      launchEpoch: 0,
      launchWaiters: new Set()
    };
    this.sessions.set(id, session);
    this.adoptIsolationStart(id, session);
    if (launched.process) this.bindProcess(id, session, launched.process);
    if (contributed) this.launchContributed(id, session, resume, null, control.answerCaptureGrantExpiresAt);
    const runtimeStatus = this.agentRuntime?.currentStatus(id);
    if (runtimeStatus) session.metadata.status = runtimeStatus;

    this.emitSession(metadata);
    this.schedulePersistence();
    return snapshot(session);
  }

  /** History belongs to this computer; a plugin environment's same id is a different conversation. */
  findLocalConversation(provider: ProviderId, threadId: string): SessionSnapshot | null {
    const matches = [...this.sessions.values()].filter((candidate) => candidate.metadata.provider === provider
      && candidate.threadId === threadId && !candidate.extras.environment && !candidate.extras.environmentChoice);
    const session = matches.find((candidate) => candidate.metadata.exitCode === null) ?? matches[0];
    return session ? snapshot(session) : null;
  }

  private checkContainerThread(provider: ProviderId, environment: PersistedEnvironmentRef, threadId: string): void {
    const folder = conversationFolder("", environment);
    for (const card of this.sessions.values()) {
      if (card.metadata.exitCode === null && card.metadata.provider === provider && card.threadId === threadId
        && conversationFolder(card.metadata.cwd, card.extras.environment) === folder) {
        throw new LaunchRefusal("This conversation is already open in another card.");
      }
    }
  }

  restart(id: string, options: RestartSessionOptions = {}): SessionSnapshot {
    const session = this.sessions.get(id);
    if (!session) throw new Error("Terminal session does not exist.");
    if (session.metadata.exitCode === null) throw new Error("Terminal session is still running.");
    if (options.container !== undefined) {
      const { provider, cwd, profile, role } = session.metadata;
      const previous = session.extras.environment;
      const threadId = normalizeThreadId(provider, options.container?.threadId);
      if (!options.resume || !threadId || !canResumeThreadById(provider) || typeof options.container.target !== "string"
        || role !== "agent" || profile !== "normal" || session.extras.ownerPluginId
        || (previous && (!isContainerEnvironment(previous) || previous.kind !== options.container.target))
        || session.extras.environmentChoice || session.extras.options || session.metadata.hermesProfile || session.metadata.accountProfile) {
        throw new LaunchRefusal("Choose a stopped agent card in the same project and a valid conversation id.");
      }
      const bound = previous ?? this.containers.bind(options.container.target, provider, cwd, false);
      this.checkContainerThread(provider, bound, threadId);
      if (threadId !== session.threadId) markEmptyPiSession(bound);
      session.extras.environment = bound;
      session.metadata.environment = environmentBadge(bound);
      session.threadId = threadId;
      this.schedulePersistence();
    }
    delete session.projectLaunch;
    const environment = session.extras.environment;
    if (!options.container && options.resume && session.threadId && environment && isContainerEnvironment(environment)) {
      this.checkContainerThread(session.metadata.provider, environment, session.threadId);
    }
    if (environment && !this.environmentUsable(environment)) {
      // Never run a placed session locally instead of where it belongs.
      throw new Error(`This card runs in ${environment.label} from plugin ${environment.pluginId}, which is not available. It was not started locally.`);
    }
    const pendingChoice = session.extras.environment ? undefined : session.extras.environmentChoice;
    if (pendingChoice && !this.environments?.available(pendingChoice)) {
      throw new Error(`${this.pendingEnvironmentReason(pendingChoice)} It was not started locally.`);
    }
    const missingPlugins = this.unavailableLaunchPlugins(session.extras.options);
    if (missingPlugins.length > 0) throw new Error(`Launch refused: ${missingLaunchPlugins(missingPlugins)}`);
    delete session.extras.heldState;
    delete session.metadata.restoreNote;
    // Input queued for the launch that ended never reaches this one.
    session.launchEpoch += 1;
    this.wakeLaunchWaiters(session);
    // What the ended process's hooks and title said is not about the new one: its title counts until its own hooks report.
    resetLaunchSignals(session);
    let resume: ResumeRequest = null;
    const shellResume = options.resume === true && session.metadata.provider === "terminal" ? session.extras.nestedCodex : undefined;
    delete session.nestedInvocationId;
    if (!shellResume) delete session.extras.nestedCodex;
    if (options.resume === true && session.metadata.provider !== "terminal") {
      const folder = conversationFolder(session.metadata.cwd, environment);
      const peers = [...this.sessions.values()].filter((candidate) => (
        candidate.metadata.provider === session.metadata.provider
        && conversationFolder(candidate.metadata.cwd, candidate.extras.environment) === folder
      )).length;
      const chosen = chooseResume(session.metadata.provider, session.threadId, peers);
      resume = chosen.resume;
      if (chosen.note) session.metadata.restoreNote = chosen.note;
    } else {
      // A plain restart is a new conversation, so the old id must not be resumed later.
      delete session.threadId;
    }

    if (session.metadata.provider === "grok" && !isContainerEnvironment(environment)) {
      session.agentBrowser?.cleanup();
      session.agentRuntime?.cleanup();
      session.agentOrchestration?.cleanup();
      session.process = null;
      session.agentBrowser = null;
      session.agentRuntime = null;
      session.lifecycle = this.lifecycleHooksEnabled
        ? createProviderLifecycleParser(session.metadata.provider, session.metadata.cwd)
        : null;
      session.awaitingInitialResize = true;
      session.resumeOnLaunch = resume;
      session.metadata.startedAt = Date.now();
      session.metadata.status = initialSessionStatus(session.metadata.provider);
      session.metadata.turnCompleted = false;
      session.metadata.exitCode = null;
      session.metadata.failureDetails = null;
      this.emitSession(session.metadata);
      this.schedulePersistence();
      return snapshot(session);
    }

    session.agentOrchestration?.cleanup();
    if (this.contributed(session)) {
      session.process = null;
      session.agentBrowser = null;
      session.agentRuntime = null;
      session.agentOrchestration = null;
      session.awaitingInitialResize = false;
      session.lifecycle = this.lifecycleHooksEnabled
        ? createProviderLifecycleParser(session.metadata.provider, session.metadata.cwd)
        : null;
      session.metadata.startedAt = Date.now();
      session.metadata.status = initialSessionStatus(session.metadata.provider);
      session.metadata.exitCode = null;
      session.metadata.failureDetails = null;
      this.emitSession(session.metadata);
      this.launchContributed(id, session, resume, "user");
      return snapshot(session);
    }
    const launched = this.spawnProcess(
      id,
      session.metadata.provider,
      session.metadata.profile,
      session.metadata.cwd,
      session.cols,
      session.rows,
      resume,
      session.captureResult,
      session.metadata.role,
      undefined,
      null,
      session.metadata.parentSessionId,
      shellResume
    );
    setEditorBindings(session.metadata, launched.nativeEditor);
    session.process = launched.process;
    session.agentBrowser = launched.agentBrowser;
    session.agentRuntime = launched.agentRuntime;
    session.agentOrchestration = launched.agentOrchestration;
    session.awaitingInitialResize = false;
    session.lifecycle = this.lifecycleHooksEnabled
      ? createProviderLifecycleParser(session.metadata.provider, session.metadata.cwd)
      : null;
    session.metadata.startedAt = Date.now();
    // A restart is a launch the user asked for, so its failure is news even
    // though the card already showed "failed" before they clicked.
    let failureOrigin: FailureOrigin | null = null;
    if (launched.failure) {
      applyLaunchFailure(session.metadata, launched.failure);
      failureOrigin = "user";
    } else {
      session.metadata.status = initialSessionStatus(session.metadata.provider);
      session.metadata.turnCompleted = false;
      session.metadata.exitCode = null;
      session.metadata.failureDetails = null;
      if (launched.process) this.bindProcess(id, session, launched.process);
      const runtimeStatus = this.agentRuntime?.currentStatus(id);
      if (runtimeStatus) session.metadata.status = runtimeStatus;
    }
    this.emitSession(session.metadata, failureOrigin);
    this.schedulePersistence();
    return snapshot(session);
  }

  input(id: string, data: string, protocolReply = false): void {
    const written = this.inputChecked(id, data, protocolReply ? "protocol" : "person");
    if (written && !protocolReply) this.lastLocalInputId = id;
  }

  /** Placement fallback for older control clients that send no terminal id. */
  get lastInputSessionId(): string | undefined {
    return this.lastLocalInputId;
  }

  /** The card's launch waits for its plugins (or its measured grid): nothing can be written to it yet. */
  launchPending(id: string): boolean {
    const session = this.sessions.get(id);
    return Boolean(session && session.metadata.exitCode === null && !session.process);
  }

  /** Startup only: this does not certify an empty OpenCode draft or provider acceptance. */
  startupReady(id: string): boolean {
    const session = this.sessions.get(id);
    return Boolean(session?.process && session.metadata.exitCode === null
      && (!waitsForOpenCodeStartup(session.metadata.provider) || session.openCodeStartup?.ready));
  }

  /** Channel delivery waits on the transport, independently of the terminal's composer. */
  hasPromptChannel(id: string): boolean {
    const runtime = this.sessions.get(id)?.agentRuntime;
    return Boolean(runtime?.claudeChannel || runtime?.grokAcp || runtime?.kimiAcp);
  }

  /**
   * MCP, native control and plugins share one per-launch queue. Codex/Claude/Kimi wait for an empty composer,
   * then acknowledge a paste before a separate submit. POSIX OpenCode retains its startup cursor gate.
   * Cancellation, manual input or a superseded launch stops further writes; a paste already written is reported
   * as partial and is never retried. The receipt distinguishes PTY writes from native acceptance evidence.
   */
  deliverPrompt(id: string, text: string, submit = true, signal?: AbortSignal,
    options: { waitMs?: number; bracketedPaste?: boolean; beforeSubmit?: () => boolean | void } = {}): Promise<InputDelivery> {
    const provider = this.sessions.get(id)?.metadata.provider;
    const staged = provider === "codex" || provider === "claude" || provider === "kimi";
    const prompt: PromptInput = { text, submit, staged, beforeSubmit: options.beforeSubmit, startedAt: Date.now(),
      receipt: { stage: "not-written", acceptance: "unconfirmed" } };
    const data = staged || options.bracketedPaste ? codexPromptInput(text, false) : text;
    return this.deliverInput(id, data, options.waitMs ?? LAUNCH_INPUT_WAIT_MS, signal, provider === "codex", prompt);
  }

  /**
   * Presses Esc in an idle agent card that shows a dismissible menu (such as Claude's usage-limit options), the guard
   * agent-control `dismiss` uses: never while a turn runs, an approval waits, input is queued, or the composer is ready.
   * Nor after the person typed since the last clean turn: their draft is not a menu. The hint must be in the last
   * lines of the screen, where menus put it, not in the agent's earlier output.
   */
  async dismissIdleMenu(id: string): Promise<{ dismissed: boolean; reason?: string }> {
    const session = this.sessions.get(id);
    if (!session || session.metadata.exitCode !== null || !session.process) return { dismissed: false, reason: "The session does not accept input." };
    const busy = (): boolean => session.metadata.status === "working" || session.metadata.status === "needs_approval";
    if (busy() || session.inputQueue) return { dismissed: false, reason: "The agent is busy; nothing was written." };
    const typed = (): boolean => (session.manualInputRevision ?? 0) !== (session.cleanInputRevision ?? 0);
    if (typed()) return { dismissed: false, reason: "The person typed into the card; nothing was written." };
    const provider = session.metadata.provider;
    // Without a composer check an "Esc to interrupt" footer of a running process would read as a menu.
    if (provider !== "claude" && provider !== "kimi" && provider !== "codex") {
      return { dismissed: false, reason: `Menus are not recognized in ${provider} cards; nothing was written.` };
    }
    const screen = new SessionScreen({ geometry: (target) => this.geometry(target), readBuffer: (target) => this.readBuffer(target) }, id);
    try {
      const state = await screen.inspect((terminal) => ({
        ready: provider === "claude" ? claudeTerminalComposerReady(terminal, this.claudeUnstyledComposerAllowed(id))
          : provider === "kimi" ? kimiComposerReady(terminal)
            : codexTerminalComposerReady(terminal, this.codexUnstyledComposerAllowed(id)),
        text: terminalScreenText(terminal)
      }));
      const footer = state?.text.split("\n").filter((line) => line.trim()).slice(-DISMISS_HINT_LINES).join("\n") ?? "";
      if (!state || state.ready || !/\besc(?:ape)?\s+to\s+(?:cancel|exit|go back)|Press[^\n]*(?:esc|escape)/iu.test(footer)) {
        return { dismissed: false, reason: "No dismissible idle menu is visible." };
      }
    } finally {
      screen.dispose();
    }
    // A prompt delivery may have started during the inspection: Esc between its paste and submit would break it.
    if (this.sessions.get(id) !== session || busy() || session.inputQueue || typed()) {
      return { dismissed: false, reason: "The card changed; nothing was written." };
    }
    return this.inputChecked(id, "\x1b", "automation") ? { dismissed: true } : { dismissed: false, reason: "The terminal no longer accepts input." };
  }

  lastPromptDelivery(id: string): PromptDeliveryReceipt | undefined {
    const receipt = this.sessions.get(id)?.promptDelivery;
    return receipt ? { ...receipt } : undefined;
  }

  codexUnstyledComposerAllowed(id: string): boolean {
    const session = this.sessions.get(id);
    return Boolean(session && session.metadata.status === "idle" && ["idle", "done"].includes(session.lifecycle?.programStatus ?? "")
      && (session.manualInputRevision ?? 0) === (session.cleanInputRevision ?? 0));
  }

  claudeUnstyledComposerAllowed(id: string): boolean {
    const session = this.sessions.get(id);
    return Boolean(session && session.metadata.provider === "claude" && session.metadata.status === "idle"
      && ((session.hookSignals ?? 0) > 0 || ["idle", "done"].includes(session.lifecycle?.programStatus ?? ""))
      && !session.incompletePrompt && (session.manualInputRevision ?? 0) === (session.cleanInputRevision ?? 0));
  }

  async deliverInput(id: string, data: string, waitMs = LAUNCH_INPUT_WAIT_MS, signal?: AbortSignal, waitForCodexComposer = false,
    prompt?: PromptInput): Promise<InputDelivery> {
    if (signal?.aborted) return { delivered: false, reason: "The delivery was cancelled." };
    const session = this.sessions.get(id);
    if (!session) return { delivered: false, reason: "The session does not exist." };
    if (waitMs <= 0 && session.inputQueue) return { delivered: false, reason: "The delivery queue is busy; immediate input was not written." };
    const epoch = session.launchEpoch;
    const deadline = Date.now() + waitMs;
    let queueTimer: ReturnType<typeof setTimeout> | undefined;
    let abort: (() => void) | undefined;
    let queueInterrupted: InputDelivery | undefined;
    const execute = (): Promise<InputDelivery> | InputDelivery => {
      clearTimeout(queueTimer);
      if (queueInterrupted) return queueInterrupted;
      if (this.sessions.get(id) !== session) return { delivered: false, reason: "The session was closed before delivery." };
      if (session.launchEpoch !== epoch) return { delivered: false, reason: "The session was restarted before delivery." };
      if (signal?.aborted) return { delivered: false, reason: "The delivery was cancelled." };
      const remaining = deadline - Date.now();
      if (waitMs > 0 && remaining <= 0) return { delivered: false, reason: "The input timed out while waiting in the delivery queue." };
      return this.deliverInputNow(id, data, waitMs <= 0 ? 0 : remaining, signal, waitForCodexComposer, prompt);
    };
    const queued = (session.inputQueue ?? Promise.resolve()).then(execute, execute);
    session.inputQueue = queued;
    const clearQueue = (): void => { if (session.inputQueue === queued) delete session.inputQueue; };
    void queued.then(clearQueue, clearQueue);
    const interrupted = new Promise<InputDelivery>((resolve) => {
      queueTimer = setTimeout(() => resolve(queueInterrupted = { delivered: false, reason: "The input timed out while waiting in the delivery queue." }), Math.max(0, waitMs));
      if (signal) {
        abort = () => {
          if (prompt && prompt.receipt.stage !== "not-written") {
            prompt.receipt.reason = "The delivery was cancelled after text was written; do not resend it blindly.";
            resolve(queueInterrupted = { delivered: true, receipt: { ...prompt.receipt } });
          } else resolve(queueInterrupted = { delivered: false, reason: "The delivery was cancelled." });
        };
        signal.addEventListener("abort", abort, { once: true });
      }
    });
    try {
      const result = await Promise.race([queued, interrupted]);
      if (prompt && !result.delivered) {
        prompt.receipt.reason = result.reason;
        result.receipt = { ...prompt.receipt };
      }
      if (prompt) console.info("CanvasTTY prompt delivery", { sessionId: id, provider: session.metadata.provider,
        ...prompt.receipt, elapsedMs: Date.now() - prompt.startedAt });
      return result;
    }
    finally {
      clearTimeout(queueTimer);
      if (abort) signal?.removeEventListener("abort", abort);
    }
  }

  private async deliverInputNow(id: string, data: string, waitMs: number, signal: AbortSignal | undefined, waitForCodexComposer: boolean,
    prompt?: PromptInput): Promise<InputDelivery> {
    const canceled: InputDelivery = { delivered: false, reason: "The delivery was cancelled." };
    if (signal?.aborted) return canceled;
    const session = this.sessions.get(id);
    if (!session) return { delivered: false, reason: "The session does not exist." };
    const epoch = session.launchEpoch;
    const deadline = Date.now() + waitMs;
    const gated = waitForCodexComposer || session.metadata.provider === "kimi" || Boolean(prompt && ["claude", "grok"].includes(session.metadata.provider));
    const promptChannel = () => prompt?.submit ? session.agentRuntime?.grokAcp ?? session.agentRuntime?.kimiAcp ?? session.agentRuntime?.claudeChannel : undefined;
    const usesChannel = (): boolean => Boolean(promptChannel());
    const channelLabel = session.metadata.provider === "grok" ? "Grok ACP" : session.metadata.provider === "kimi" ? "Kimi ACP" : "Claude Code MCP";
    const manualRevision = session.manualInputRevision ?? 0;
    const invalidated = (): string | null => signal?.aborted ? "The delivery was cancelled."
      : this.sessions.get(id) !== session || session.launchEpoch !== epoch || session.metadata.exitCode !== null
        ? "The session closed, exited or restarted during delivery."
        : !usesChannel() && (session.manualInputRevision ?? 0) !== manualRevision ? "Manual input interrupted delivery; nothing further was sent."
          : session.metadata.status === "needs_approval" ? "The agent is waiting for approval; nothing further was sent." : null;
    if (prompt && session.incompletePrompt) return { delivered: false,
      reason: "A previous prompt was pasted but not submitted. Inspect the card before sending another task." };
    let cachedOutput: TerminalBufferSnapshot | undefined;
    let cachedLaunchOutputOffset: number | undefined;
    const launchOutput = (): TerminalBufferSnapshot => {
      if (cachedOutput && cachedOutput.outputOffset === session.outputOffset
        && cachedLaunchOutputOffset === session.launchOutputOffset) return cachedOutput;
      const snapshot = this.readBuffer(id);
      const start = snapshot.outputOffset - snapshot.buffer.length;
      const skip = Math.max(0, (session.launchOutputOffset ?? 0) - start);
      cachedLaunchOutputOffset = session.launchOutputOffset;
      cachedOutput = { buffer: snapshot.buffer.slice(skip), outputOffset: snapshot.outputOffset,
        ...(!skip && snapshot.restorePrefix ? { restorePrefix: snapshot.restorePrefix } : {}) };
      return cachedOutput;
    };
    // Build the screen only after this launch has a PTY: a pending restart
    // still has its previous process's scrollback until bindProcess records the new offset.
    let screen: SessionScreen | null = null;
    let inputReady = !gated || session.codexDraftEpoch === epoch;
    try {
      const waiting = (): boolean => this.sessions.get(id) === session && session.launchEpoch === epoch
        && session.metadata.exitCode === null && (!this.startupReady(id) || !inputReady);
      while (waiting() && !signal?.aborted) {
        const interrupted = invalidated();
        if (interrupted) return { delivered: false, reason: interrupted };
        if (session.metadata.status === "needs_approval") return { delivered: false, reason: "The agent is waiting for an approval; automated prompt input was not written." };
        if (session.process && !inputReady) {
          if (usesChannel()) {
            try {
              inputReady = promptChannel()!.ready();
            } catch (error) {
              return { delivered: false, reason: error instanceof Error ? error.message : `The ${channelLabel} channel is unavailable.` };
            }
            if (inputReady) continue;
          } else if (session.metadata.provider === "grok") {
            inputReady = true;
            continue;
          } else {
            screen ??= new SessionScreen({ geometry: (id) => this.geometry(id), readBuffer: launchOutput }, id);
            const snapshot = launchOutput();
            screen.feed({ id, data: snapshot.buffer, outputOffset: snapshot.outputOffset });
            const fresh = session.automatedSubmit?.epoch !== epoch || snapshot.outputOffset > session.automatedSubmit.outputOffset;
            if (fresh && await screen.inspect((terminal) => session.metadata.provider === "kimi" ? kimiComposerReady(terminal)
              : session.metadata.provider === "claude" ? claudeTerminalComposerReady(terminal, this.claudeUnstyledComposerAllowed(id))
                : codexTerminalComposerReady(terminal, this.codexUnstyledComposerAllowed(id)))) {
              inputReady = true;
              continue;
            }
          }
        }
        const remaining = deadline - Date.now();
        if (remaining <= 0) {
          if (usesChannel()) return { delivered: false, reason: `${channelLabel} did not become ready before the delivery deadline. Check the card for connection, authentication or permission errors. No prompt was sent; inspect the card before retrying.` };
          if (session.process && !this.startupReady(id)) return { delivered: false, reason: "OpenCode did not show its verified startup input cursor before the delivery deadline; nothing was written. A CLI without that sequence is unsupported by this readiness check." };
          if (session.process && !inputReady) return { delivered: false, reason: `${session.metadata.provider} did not become ready for input within ${Math.round(waitMs / 1000)} s; no prompt was written.` };
          return { delivered: false, reason: `The session did not start within ${Math.round(waitMs / 1000)} s.` };
        }
        await new Promise<void>((resolve) => {
          const timer = setTimeout(wake, session.process && !inputReady ? Math.min(100, remaining) : remaining);
          function wake(): void {
            clearTimeout(timer);
            session!.launchWaiters.delete(wake);
            signal?.removeEventListener("abort", wake);
            resolve();
          }
          session.launchWaiters.add(wake);
          signal?.addEventListener("abort", wake, { once: true });
        });
      }
      if (signal?.aborted) return canceled;
      if (this.sessions.get(id) !== session) return { delivered: false, reason: "The session was closed before it started." };
      if (session.launchEpoch !== epoch) return { delivered: false, reason: "The session was restarted before it started." };
      if (session.metadata.exitCode !== null) {
        return { delivered: false, reason: session.metadata.failureDetails
          ? `The session did not start: ${this.redactSecrets(session.metadata.failureDetails)}`
          : "The session has already exited." };
      }
      if (session.metadata.status === "needs_approval") return { delivered: false, reason: "The agent is waiting for an approval; automated prompt input was not written." };
      if (waitMs > 0 && Date.now() >= deadline) return { delivered: false, reason: "The input timed out before the terminal became ready." };
      const interrupted = invalidated();
      if (interrupted) return { delivered: false, reason: interrupted };
      if (prompt) {
        session.promptDelivery = prompt.receipt;
        const finish = (reason?: string): InputDelivery => {
          if (reason) prompt.receipt.reason = reason;
          return prompt.receipt.stage === "not-written"
            ? { delivered: false, reason: reason ?? "No prompt was written.", receipt: { ...prompt.receipt } }
            : { delivered: true, receipt: { ...prompt.receipt } };
        };
        if (usesChannel()) {
          if (prompt.beforeSubmit?.() === false) return finish("The controller no longer owns this launch; nothing was submitted.");
          try {
            promptChannel()!.send(prompt.text);
          } catch (error) {
            return finish(error instanceof Error ? error.message : `The ${channelLabel} channel could not send the task.`);
          }
          prompt.receipt.stage = "submitted";
          prompt.receipt.reason = `The task was written to the ${channelLabel} channel; native acceptance remains unconfirmed. Do not resend it blindly.`;
          session.promptTurnMark = session.turnStarts ?? 0;
          clearSubmittedPromptAnswer(session);
          return finish();
        }
        const submitKey = session.metadata.provider === "codex"
          ? codexPromptSubmit("\r", session.metadata.nativeEditor?.submit, session.metadata.nativeEditor?.submitSequence) : "\r";
        if (prompt.submit && submitKey === null) return finish("The configured Codex submit shortcut cannot be encoded.");
        if (!prompt.staged) {
          if (prompt.submit && prompt.beforeSubmit?.() === false) return finish("The controller no longer owns this launch; nothing was submitted.");
          prompt.receipt.stage = prompt.submit ? "submitted" : "pasted";
          if (prompt.submit) session.promptTurnMark = session.turnStarts ?? 0;
          if (!this.inputChecked(id, data + (prompt.submit ? submitKey! : ""), "automation")) {
            prompt.receipt.stage = "not-written";
            return finish("The terminal no longer accepts input.");
          }
          if (prompt.submit) clearSubmittedPromptAnswer(session);
          return finish();
        }
        screen ??= new SessionScreen({ geometry: (id) => this.geometry(id), readBuffer: launchOutput }, id);
        const refresh = async (): Promise<string | null> => {
          const snapshot = launchOutput();
          screen!.feed({ id, data: snapshot.buffer, outputOffset: snapshot.outputOffset });
          return screen!.inspect((terminal) => promptComposer(terminal, session.metadata.provider, true)?.text ?? null);
        };
        const baseline = await refresh();
        const beforePaste = session.outputOffset;
        if (invalidated()) return finish(invalidated()!);
        if (!this.inputChecked(id, data, "automation")) return finish("The terminal no longer accepts input.");
        prompt.receipt.stage = "pasted";
        session.incompletePrompt = prompt.submit;
        if (!prompt.submit) {
          session.codexDraftEpoch = epoch;
          return finish();
        }
        const pasteDeadline = Math.min(deadline, Date.now() + 5_000);
        for (;;) {
          const reason = invalidated();
          if (reason) return finish(reason);
          const composer = await refresh();
          if (invalidated()) return finish(invalidated()!);
          if (session.outputOffset > beforePaste && composer !== null
            && promptPasteObserved(baseline ?? "", composer, prompt.text)) break;
          if (Date.now() >= pasteDeadline) return finish("Text was written but its paste was not observed; Enter was not sent. Inspect the card before retrying.");
          await new Promise<void>((resolve) => setTimeout(resolve, 25));
        }
        const reason = invalidated();
        if (reason) return finish(reason);
        if (Date.now() >= deadline) return finish("The delivery deadline expired after the paste; Enter was not sent.");
        session.promptTurnMark = session.turnStarts ?? 0;
        session.automatedSubmit = { epoch, outputOffset: session.outputOffset };
        if (prompt.beforeSubmit?.() === false) return finish("The controller no longer owns this launch; Enter was not sent.");
        prompt.receipt.stage = "submitted";
        if (!this.inputChecked(id, submitKey!, "automation")) {
          prompt.receipt.stage = "pasted";
          return finish("The paste was observed but the submit key could not be written.");
        }
        clearSubmittedPromptAnswer(session);
        session.incompletePrompt = false;
        const acceptanceDeadline = Math.min(deadline, Date.now() + 1_000);
        while (prompt.receipt.acceptance === "unconfirmed" && !invalidated() && Date.now() < acceptanceDeadline) {
          await new Promise<void>((resolve) => setTimeout(resolve, 25));
        }
        return finish(prompt.receipt.acceptance === "confirmed" ? undefined
          : "The submit key was written; native task acceptance remains unconfirmed. Do not retry Enter blindly.");
      }
      // A submitted prompt: the agent's next turn is the one that answers it (turnProgress).
      const mark = session.turnStarts ?? 0;
      const outputBeforeWrite = session.outputOffset;
      const input = session.metadata.provider === "codex"
        ? codexPromptSubmit(data, session.metadata.nativeEditor?.submit, session.metadata.nativeEditor?.submitSequence) : data;
      if (input === null) return { delivered: false, reason: "The configured Codex submit shortcut cannot be encoded." };
      if (!this.inputChecked(id, input, "automation")) return { delivered: false, reason: "The terminal no longer accepts input." };
      // A material handoff reserves its draft across its existing paste/observe/Enter calls.
      if (data.startsWith("\x1b[200~") && data.endsWith("\x1b[201~")) session.incompletePrompt = true;
      else if (data.endsWith("\r")) session.incompletePrompt = false;
      if (gated && !data.endsWith("\r")) session.codexDraftEpoch = epoch;
      else delete session.codexDraftEpoch;
      if (data.endsWith("\r")) {
        session.promptTurnMark = mark;
        clearSubmittedPromptAnswer(session);
        session.automatedSubmit = { epoch, outputOffset: outputBeforeWrite };
      }
      return { delivered: true };
    } finally {
      screen?.dispose();
    }
  }

  private wakeLaunchWaiters(session: ManagedSession): void {
    for (const wake of [...session.launchWaiters]) wake();
  }

  inputChecked(id: string, data: string, origin: "person" | "automation" | "protocol" = "person"): boolean {
    if (typeof data !== "string" || data.length === 0) return false;
    const session = this.sessions.get(id);
    if (!session || session.metadata.exitCode !== null || !session.process) return false;
    const process = session.process;
    const written = tryPtyOperation(() => process.write(data));
    if (written && origin !== "protocol") delete session.codexDraftEpoch;
    if (written && origin === "person") {
      session.manualInputRevision = (session.manualInputRevision ?? 0) + 1;
      session.incompletePrompt = false;
      this.wakeLaunchWaiters(session);
    }
    if (written && ANSWERS_PROMPT.test(data)) this.settleAnsweredPrompt(id, session);
    return written;
  }

  /**
   * A hooked Claude card waits at its permission prompt (needs_approval) and the person answered it. When they declined
   * (Esc, or "No"), Claude interrupts the turn and runs no Stop hook, and its «✳» title defers to the hooks, so the card
   * would stay needs_approval while Claude waits at its prompt line. If, a moment later, no hook moved the card on (an
   * allowed tool reports PostToolUse, a new prompt PermissionRequest) and the title still shows no turn running, the
   * turn ended: idle.
   */
  private settleAnsweredPrompt(id: string, session: ManagedSession): void {
    if (session.metadata.status !== "needs_approval" || !titleDefersToHooks(session, "idle")) return;
    if (session.answeredPromptTimer) clearTimeout(session.answeredPromptTimer);
    const hooksBefore = session.hookSignals ?? 0;
    session.answeredPromptTimer = setTimeout(() => {
      session.answeredPromptTimer = undefined;
      if (this.sessions.get(id) !== session || session.metadata.exitCode !== null) return;
      if (session.metadata.status !== "needs_approval" || session.titleState === "working") return;
      if ((session.hookSignals ?? 0) !== hooksBefore) return;
      this.applyProviderSignal(id, { kind: "lifecycle", state: "idle" }, "title");
    }, ANSWERED_PROMPT_SETTLE_MS);
    session.answeredPromptTimer.unref?.();
  }

  resize(id: string, cols: number, rows: number): void {
    if (!Number.isFinite(cols) || !Number.isFinite(rows)) return;
    const session = this.sessions.get(id);
    if (!session) return;
    const safeCols = Math.max(20, Math.min(400, Math.floor(cols)));
    const safeRows = Math.max(5, Math.min(200, Math.floor(rows)));
    session.cols = safeCols;
    session.rows = safeRows;
    if (this.quitting || this.restoreQueue.has(session)) return;
    if (session.awaitingInitialResize) {
      if (session.restoringLaunch && this.hasRestoreHeadroom) {
        this.restoreQueue.set(session, session.metadata.restoreNote);
        session.metadata.restoreNote = "queued";
        this.emitSession(session.metadata);
        this.drainRestoreQueue();
        return;
      }
      this.launchAwaitingSession(id, session);
      return;
    }
    if (session.metadata.exitCode !== null || !session.process) return;
    const process = session.process;
    tryPtyOperation(() => process.resize(safeCols, safeRows));
  }

  setBounds(id: string, bounds: SessionBounds): void {
    if (!isSessionBounds(bounds)) return;
    const session = this.sessions.get(id);
    if (!session) return;

    session.metadata.position = bounds.position;
    session.metadata.size = {
      width: clamp(bounds.size.width, MIN_TERMINAL_SIZE.width, MAX_TERMINAL_SIZE.width),
      height: clamp(bounds.size.height, MIN_TERMINAL_SIZE.height, MAX_TERMINAL_SIZE.height)
    };
    this.emitSession(session.metadata);
    this.scheduleBoundsPersistence();
  }

  rename(id: string, title: string): SessionMetadata {
    const session = this.sessions.get(id);
    if (!session) throw new Error("Terminal session does not exist.");
    if (typeof title !== "string") throw new Error("Window title is invalid.");

    const nextTitle = title.trim();
    if (nextTitle.length === 0) throw new Error("Window title cannot be empty.");
    session.metadata.title = nextTitle.slice(0, 80);
    session.metadata.titleCustomized = true;
    this.emitSession(session.metadata);
    this.schedulePersistence();
    return publicSessionMetadata(session);
  }

  /** `source` "hook" is the agent's own lifecycle hook (through the runtime gateway); "title" is its terminal title. */
  applyShellCodexSignal(id: string, signal: { event: string; invocationId?: string; cwd?: string; threadId?: string }): void {
    const session = this.sessions.get(id);
    if (!session || this.quitting || session.metadata.provider !== "terminal" || session.metadata.exitCode !== null
      || session.extras.environment || session.extras.environmentChoice || !normalizeThreadId("codex", signal.invocationId)) return;
    if (signal.event === "ShellCodexStart") {
      session.nestedInvocationId = signal.invocationId;
      delete session.extras.nestedCodex;
      this.schedulePersistence();
      return;
    }
    if (signal.invocationId !== session.nestedInvocationId) return;
    if (signal.event === "CodexThreadSaved" && session.extras.nestedCodex) return;
    if (signal.event === "SessionEnd" || signal.event === "ShellCodexEnd") {
      delete session.extras.nestedCodex;
      // Late hooks from this invocation cannot revive an ended Codex.
      delete session.nestedInvocationId;
      this.schedulePersistence();
      return;
    }
    const nested = normalizeNestedCodex({ threadId: signal.threadId, cwd: signal.cwd });
    if (nested) {
      session.extras.nestedCodex = nested;
      this.schedulePersistence();
    }
  }

  applyProviderSignal(id: string, signal: ProviderLifecycleSignal, source: "hook" | "title" | "program-status" = "hook"): void {
    const session = this.sessions.get(id);
    if (!this.lifecycleHooksEnabled || !session || session.metadata.status === "done" || session.metadata.status === "failed") return;
    const threadId = normalizeThreadId(session.metadata.provider, signal.threadId);
    if (signal.event === "CodexThreadSaved") {
      if (session.metadata.provider === "codex" && threadId && !session.threadId) {
        session.threadId = threadId;
        this.schedulePersistence();
        this.emitSession(session.metadata);
      }
      return;
    }
    if (source === "hook") session.hookSignals = (session.hookSignals ?? 0) + 1;
    const threadChanged = Boolean(threadId && threadId !== session.threadId);
    if (threadChanged) {
      session.threadId = threadId;
      this.schedulePersistence();
    }

    // In auto/danger profiles, PermissionRequest fires before the agent's own auto-mode classifier/bypass
    // decides; only an actual interactive prompt (Notification permission_prompt) should mark needs_approval.
    const nextStatus = signal.state === "needs_approval"
      && source === "hook"
      && signal.event === "PermissionRequest"
      && (session.metadata.profile === "auto" || session.metadata.profile === "yolo")
      ? "working"
      : signal.state;
    if (nextStatus === "needs_approval") {
      // A request hook names one request; a title or an echo Notification only says the card waits.
      const requestHook = source === "hook" && (signal.event !== "Notification" || session.metadata.provider === "grok");
      const pending = session.metadata.status === "needs_approval" ? session.approvalRequestState : undefined;
      if (!pending || (requestHook && pending.hooked)) {
        session.approvalRequests = (session.approvalRequests ?? 0) + 1;
        session.approvalRequestState = { hooked: requestHook, outputOffset: session.outputOffset, at: Date.now() };
      } else if (requestHook) {
        pending.hooked = true;
      }
    }
    const submittedTurn = source === "hook" && signal.event === "UserPromptSubmit"
      && session.promptDelivery?.stage === "submitted" && session.promptDelivery.acceptance === "unconfirmed";
    if (nextStatus === "working") {
      if (session.metadata.status !== "working" || submittedTurn) session.workingInputRevision = session.manualInputRevision ?? 0;
      if (session.promptDelivery?.stage === "submitted" && (source === "hook"
        ? signal.event === "UserPromptSubmit"
          || (signal.event === "PreInvocation" && session.metadata.status !== "working")
          || (signal.event === "AcpPromptAccepted" && Boolean(session.agentRuntime?.grokAcp ?? session.agentRuntime?.kimiAcp))
        : session.metadata.status !== "working")) {
        session.promptDelivery.acceptance = "confirmed";
        session.promptDelivery.evidence = source;
        delete session.promptDelivery.reason;
      }
    } else if (nextStatus === "idle" && session.workingInputRevision !== undefined) {
      if (session.workingInputRevision === (session.manualInputRevision ?? 0)) session.cleanInputRevision = session.workingInputRevision;
      delete session.workingInputRevision;
    }
    // A turn starts when the agent moves to working; wait_for_agent compares it with the last delivered prompt.
    if (nextStatus === "working" && (session.metadata.status !== "working" || submittedTurn)) session.turnStarts = (session.turnStarts ?? 0) + 1;
    // A new turn: the previous answer is no longer this turn's.
    if (nextStatus === "working") session.answer = undefined;
    const completed = nextStatus === "idle" && ["Stop", "StopFailure", "StopCancelled"].includes(signal.event ?? "");
    const nextTurnCompleted = nextStatus === "working" ? false : completed || Boolean(session.metadata.turnCompleted);
    if (!threadChanged && session.metadata.status === nextStatus && Boolean(session.metadata.turnCompleted) === nextTurnCompleted) return;
    session.metadata.status = nextStatus;
    session.metadata.turnCompleted = nextTurnCompleted;
    this.emitSession(session.metadata);
  }

  /**
   * Keeps the final answer a result-capturing session reported with its turn's end (the Codex Stop hook, the OpenCode
   * plugin's session.idle); read back masked by answer(). In memory only, never saved.
   */
  recordAnswer(id: string, result: { text: string; truncated: boolean }): void {
    const session = this.sessions.get(id);
    if (!session?.captureResult || typeof result?.text !== "string") return;
    session.answer = { text: result.text, truncated: result.truncated === true, at: Date.now() };
  }

  /** The last final answer (masked), or null when none was reported since the current turn started. */
  answer(id: string): { text: string; truncated: boolean; at: number } | null {
    const answer = this.sessions.get(id)?.answer;
    if (!answer) return null;
    return { ...answer, text: this.redactSecretsTail(answer.text, answer.text.length + 1) };
  }

  setLifecycleHooksEnabled(enabled: boolean): void {
    const next = Boolean(enabled);
    if (this.lifecycleHooksEnabled === next) return;
    this.lifecycleHooksEnabled = next;
    if (next) return;
    for (const session of this.sessions.values()) {
      session.lifecycle = null;
      if (
        session.metadata.provider === "terminal"
        || session.metadata.status === "done"
        || session.metadata.status === "failed"
        || session.metadata.status === "unavailable"
      ) continue;
      session.metadata.status = "unavailable";
      this.emitSession(session.metadata);
    }
  }

  /**
   * Reports whether the session's card renders live output. A hidden session
   * keeps appending to its scrollback and advancing outputOffset, so history
   * stays canonical, and keeps emitting terminalData for the in-process
   * observers; only the renderer's delivery of that stream is gated.
   */
  setVisible(id: string, visible: boolean, detached = false): void {
    if (typeof id !== "string" || typeof visible !== "boolean") return;
    const session = this.sessions.get(id);
    if (!session) return;
    session.rendererDetached = !visible && detached;
    // Leaving the local canvas removes the parser. Never wait for its credits or invent a parsed offset.
    const paused = session.outputPausedProcess;
    if (session.rendererDetached && paused && paused === session.process && this.liveProcesses.has(paused)
      && tryPtyOperation(() => paused.resume())) session.outputPausedProcess = undefined;
    const hiddenSince = this.hiddenSinceOffset.get(id);
    if (visible === (hiddenSince === undefined)) return;

    if (!visible) {
      // Visible -> hidden: flush the batch queued while the card was still
      // live instead of dropping it. It was produced while visible, so it goes
      // to every consumer; from here on flushOutput addresses the observers
      // only. Nothing is lost, and nothing is duplicated because the renderer
      // dedups by absolute offset.
      this.flushOutput(id, session);
      this.hiddenSinceOffset.set(id, session.outputOffset);
      return;
    }

    // Hidden -> visible: first hand the observers whatever is still batched
    // (still addressed to them alone, since the card has not seen it and the
    // replay below covers it), then replay the output produced since
    // hiddenSince, ending at the current outputOffset, to the renderer alone.
    // The card already wrote everything up to hiddenSince (the batch pending at
    // hide time was flushed to it), and it drops anything it already wrote (its
    // offset is absolute; features/terminal/terminalOutput.ts), so the missed
    // suffix arrives — once — without resending the history before it. The
    // observers get no replay: they already received every chunk.
    //
    // The stretch fits the ring: keepHiddenCardWhole hands a hidden card what
    // it missed before the ring could drop any of it, so this replay starts
    // exactly where the card stopped and its terminal state stays the
    // session's. Should a hole ever reach the renderer anyway, the consumer
    // derives it from the offsets and marks it instead of stitching it.
    this.flushOutput(id, session);
    this.hiddenSinceOffset.delete(id);
    if (hiddenSince === undefined || session.outputOffset === hiddenSince) return;
    const data = scrollbackTail(session, session.outputOffset - hiddenSince);
    if (data.length > 0) {
      this.emit(IPC.terminalData, { id, data, outputOffset: session.outputOffset, audience: "renderer" });
    }
  }

  /**
   * Closes a card. A card in a plugin environment releases it: `keepEnvironmentData` is the person's
   * answer to "Keep environment data?" (kept unless they said no). Quitting releases nothing.
   */
  dispose(id: string, options: { keepEnvironmentData?: boolean } = {}): void {
    const session = this.sessions.get(id);
    if (!session) return;
    // A subagent belongs to its parent: closing the parent closes its subagents first (deepest first), so none keeps
    // running without an owner. Quitting disposes every card anyway.
    if (!this.quitting) {
      for (const child of [...this.sessions.values()]) {
        if (child.metadata.role === "subagent" && child.metadata.parentSessionId === id) this.dispose(child.metadata.id);
      }
    }

    this.flushOutput(id, session);
    this.sessions.delete(id);
    this.restoreQueue.delete(session);
    if (this.restoring?.session === session) this.restoring = undefined;
    this.isolationStarts.delete(id);
    this.wakeLaunchWaiters(session);
    // Closed: an open report goes to the app; a pending audit runs and reports there.
    if (session.metadata.gitRisk) {
      const open = this.gitRisks.get(session.metadata.gitRisk.id);
      if (open) open.sessionId = null;
      this.emit(IPC.terminalGitRisk, { ...structuredClone(session.metadata.gitRisk), title: session.metadata.title });
    } else if (session.extras.gitAuditSince !== undefined && !this.quitting) {
      void this.auditGit(id, session);
    }
    this.hiddenSinceOffset.delete(id);
    this.launchContexts.delete(id);
    this.initialCodexInputs.delete(id);
    this.redaction.clear(`session:${id}`);
    this.releaseIsolation(id);
    session.launchToken += 1;
    void session.launchCleanup?.().catch(() => undefined);
    session.launchCleanup = null;
    if (session.extras.options) void this.launchPipeline?.forgetSession(id).catch(() => undefined);
    session.agentBrowser?.cleanup();
    session.agentRuntime?.cleanup();
    session.agentOrchestration?.cleanup();
    if (session.process) {
      try {
        session.process.kill();
      } catch (error) {
        console.warn(`PTY ${id} could not be killed cleanly.`, error);
      }
      // A card can close long before the app quits. A CLI may ignore SIGHUP,
      // so the quit-only wait cannot be its only escalation. Capture this PTY
      // object: another card (or a later launch) must never be signalled here.
      const process = session.process;
      if (this.platform !== "win32" && !this.quitting && this.liveProcesses.has(process)) {
        const timer = setTimeout(() => {
          this.closedProcessTimers.delete(process);
          if (this.liveProcesses.has(process)) tryPtyOperation(() => process.kill("SIGKILL"));
        }, PTY_EXIT_WAIT_MS);
        timer.unref();
        this.closedProcessTimers.set(process, timer);
      }
    }
    const environment = session.extras.environment;
    if (environment && !isContainerEnvironment(environment) && this.environments) {
      if (!this.quitting) {
        void this.environments.release(environment, id, { keepData: options.keepEnvironmentData !== false, reason: "closed" });
      } else if (this.sessionRestoreMode === "off") {
        // Nothing is saved, so the environment will not come back: stop its compute, keep its data.
        this.quitReleases.push(this.environments.release(environment, id, {
          keepData: true, reason: "quit", timeoutMs: QUIT_RELEASE_TIMEOUT_MS
        }));
      }
    }
    this.emit(IPC.terminalRemoved, { id });
    this.schedulePersistence();
  }

  disposeAll(): void {
    for (const id of [...this.sessions.keys()]) {
      this.dispose(id);
    }
  }

  private restorePersistedSession(step: RestoreStep, resumed?: { ok: true } | { ok: false; reason: string }, opened?: Map<string, ManagedSession>): void {
    let descriptor = step.record;
    if (this.sessions.has(descriptor.id)) return;
    // A saved subagent never comes back with more than its orchestrator may give (whatever its record says).
    if (descriptor.role === "subagent") {
      const parent = descriptor.parentSessionId ? this.sessions.get(descriptor.parentSessionId) : undefined;
      const ceiling = profileCeiling(parent?.metadata.profile ?? "auto");
      if (PROFILE_RANK[descriptor.profile] > PROFILE_RANK[ceiling]) descriptor = { ...descriptor, profile: ceiling };
    }
    const metadata: SessionMetadata = {
      id: descriptor.id,
      revision: 0,
      provider: descriptor.provider,
      ...(descriptor.accountProfile ? { accountProfile: structuredClone(descriptor.accountProfile) } : {}),
      profile: descriptor.profile,
      title: descriptor.title,
      titleCustomized: descriptor.titleCustomized,
      cwd: descriptor.cwd,
      position: descriptor.position,
      size: descriptor.size,
      role: descriptor.role,
      ...(descriptor.parentSessionId !== undefined ? { parentSessionId: descriptor.parentSessionId } : {}),
      status: initialSessionStatus(descriptor.provider),
      startedAt: Date.now(),
      exitCode: null,
      failureDetails: null,
      ...(step.note ? { restoreNote: step.note } : {}),
      ...(descriptor.environment ? { environment: environmentBadge(descriptor.environment) } : {}),
      ...(descriptor.model !== undefined ? { model: descriptor.model } : {}),
      ...(descriptor.effort !== undefined ? { effort: descriptor.effort } : {}),
      ...(descriptor.provider === "hermes" && descriptor.hermesProfile ? { hermesProfile: descriptor.hermesProfile } : {})
    };
    const extras: PersistedSessionExtras = {
      ...(step.shellResume || (step.launch === "stopped" && descriptor.nestedCodex)
        ? { nestedCodex: step.shellResume ?? descriptor.nestedCodex } : {}),
      ...(descriptor.options ? { options: descriptor.options } : {}),
      ...(descriptor.environment ? { environment: descriptor.environment } : {}),
      ...(descriptor.environmentChoice && !descriptor.environment ? { environmentChoice: descriptor.environmentChoice } : {}),
      ...(descriptor.ownerPluginId ? { ownerPluginId: descriptor.ownerPluginId } : {}),
      ...(descriptor.gitAuditSince !== undefined ? { gitAuditSince: descriptor.gitAuditSince } : {})
    };

    let process: IPty | null = null;
    let agentBrowser: PreparedAgentBrowserPtyLaunch | null = null;
    let agentRuntime: PreparedAgentRuntimePtyLaunch | null = null;
    let agentOrchestration: PreparedOrchestrationPtyLaunch | null = null;
    let directoryReady = step.launch !== "stopped";
    if (step.launch === "stopped") {
      // A finished card comes back as it ended; a placed card whose environment
      // is unavailable is held with its reason and keeps its saved state.
      if (step.note === "environment-unavailable" && descriptor.environment) {
        extras.heldState = descriptor.lastState;
        metadata.status = "failed";
        metadata.exitCode = descriptor.exitCode ?? 1;
        metadata.failureDetails = resumed && !resumed.ok
          ? `Environment stopped: ${resumed.reason}`
          : this.environments?.unavailableReason(descriptor.environment)
            ?? `Needs plugin ${descriptor.environment.pluginId} (${descriptor.environment.label}). It was not started locally.`;
      } else if (step.note === "environment-pending" && extras.environmentChoice) {
        // The app quit while the plugin prepared it: whatever it prepared then is unknown, so nothing runs
        // until the person restarts it, which prepares again with the saved options.
        extras.heldState = descriptor.lastState;
        metadata.status = "failed";
        metadata.exitCode = descriptor.exitCode ?? 1;
        const choice = extras.environmentChoice;
        metadata.failureDetails = this.environments?.available(choice)
          ? `Its environment (${choice.kind} from plugin ${choice.pluginId}) was being prepared when CanvasTTY closed. It was not started locally; Restart prepares it again.`
          : `${this.pendingEnvironmentReason(choice)} It was not started locally.`;
      } else if (step.note === "plugin-unavailable" && descriptor.options) {
        extras.heldState = descriptor.lastState;
        metadata.status = "failed";
        metadata.exitCode = descriptor.exitCode ?? 1;
        metadata.failureDetails = `Launch refused: ${missingLaunchPlugins(this.unavailableLaunchPlugins(descriptor.options))}`;
      } else {
        metadata.exitCode = descriptor.exitCode ?? (descriptor.lastState === "exited" ? 0 : 1);
        metadata.status = metadata.exitCode === 0 ? "done" : "failed";
        if (extras.environmentChoice && metadata.status === "failed") {
          metadata.failureDetails = "Its environment was not prepared, so it was not started locally; Restart prepares it again.";
        }
      }
    }
    if (directoryReady) {
      try {
        assertDirectory(descriptor.cwd);
      } catch (error) {
        directoryReady = false;
        metadata.status = "failed";
        metadata.exitCode = 1;
        metadata.failureDetails = error instanceof Error ? error.message : String(error);
      }
    }
    const resume: ResumeRequest = step.launch === "stopped" ? null : step.launch;
    const awaitMeasuredGrid = directoryReady
      && !isContainerEnvironment(extras.environment)
      && descriptor.provider === "grok"
      && this.providerClis.get(descriptor.provider).state === "available";

    const queued = directoryReady && !awaitMeasuredGrid && Boolean(this.hasRestoreHeadroom);
    const contributed = directoryReady && !awaitMeasuredGrid && !queued
      && (Boolean(extras.options) || Boolean(extras.environment) || this.policyApplies(descriptor.provider));
    if (directoryReady && !awaitMeasuredGrid && !contributed && !queued) {
      try {
        if (metadata.accountProfile) this.startingAccounts.set(descriptor.id, metadata.accountProfile);
        this.startingModels.set(descriptor.id, { ...(metadata.model !== undefined ? { model: metadata.model } : {}),
          ...(metadata.effort !== undefined ? { effort: metadata.effort } : {}) });
        if (metadata.hermesProfile) this.startingHermesProfiles.set(descriptor.id, metadata.hermesProfile);
        let launched: ReturnType<TerminalManager["spawnProcess"]>;
        try {
          launched = this.spawnProcess(
          descriptor.id,
          descriptor.provider,
          descriptor.profile,
          descriptor.cwd,
          INITIAL_TERMINAL_COLS,
          INITIAL_TERMINAL_ROWS,
          resume,
          false,
          descriptor.role,
          undefined,
          null,
          descriptor.parentSessionId,
          step.shellResume
          );
        } finally {
          this.startingModels.delete(descriptor.id);
          this.startingHermesProfiles.delete(descriptor.id);
          this.startingAccounts.delete(descriptor.id);
        }
        setEditorBindings(metadata, launched.nativeEditor);
        process = launched.process;
        agentBrowser = launched.agentBrowser;
        agentRuntime = launched.agentRuntime;
        agentOrchestration = launched.agentOrchestration;
        if (launched.failure) applyLaunchFailure(metadata, launched.failure);
      } catch (error) {
        metadata.status = "failed";
        metadata.exitCode = 1;
        metadata.failureDetails = error instanceof Error ? error.message : String(error);
      }
    }

    if ((descriptor.provider === "codex" || isContainerEnvironment(extras.environment)) && descriptor.lastState === "running"
      && step.launch !== "stopped" && metadata.status === "failed") extras.heldState = "running";

    // A card that started (or whose plugins are preparing its launch) comes back tied to
    // the conversation the plan chose (none for a fresh start); one that did not start
    // keeps its recorded id for Continue.
    const started = process !== null || awaitMeasuredGrid || contributed || queued;
    const threadId = started ? step.threadId : descriptor.threadId;
    const session: ManagedSession = {
      metadata,
      process,
      cols: INITIAL_TERMINAL_COLS,
      rows: INITIAL_TERMINAL_ROWS,
      bufferChunks: [],
      bufferStart: 0,
      bufferLength: 0,
      outputOffset: 0,
      pendingOutput: [],
      pendingOutputChars: 0,
      agentBrowser,
      agentRuntime,
      agentOrchestration,
      lifecycle: this.lifecycleHooksEnabled
        ? createProviderLifecycleParser(descriptor.provider, descriptor.cwd)
        : null,
      awaitingInitialResize: awaitMeasuredGrid || queued,
      resumeOnLaunch: awaitMeasuredGrid || queued ? resume : null,
      ...(threadId ? { threadId } : {}),
      captureResult: false,
      extras,
      launchToken: 0,
      launchCleanup: null,
      restoringLaunch: awaitMeasuredGrid || queued,
      environmentReady: resumed?.ok === true,
      restored: true,
      launchEpoch: 0,
      launchWaiters: new Set()
    };
    this.sessions.set(descriptor.id, session);
    if (queued) {
      this.restoreQueue.set(session, metadata.restoreNote);
      metadata.restoreNote = "queued";
    }
    opened?.set(descriptor.id, session);
    this.adoptIsolationStart(descriptor.id, session);
    if (process) this.bindProcess(descriptor.id, session, process);
    if (contributed) this.launchContributed(descriptor.id, session, resume, "restore", undefined, true);
    const runtimeStatus = this.agentRuntime?.currentStatus(descriptor.id);
    if (runtimeStatus) session.metadata.status = runtimeStatus;
    // Restoring re-derives a persisted session's status, so a failure here is
    // state this launch found (a folder that vanished between runs), not
    // something that happened under the user — announcing it every launch
    // would notify about the same silent state again and again.
    this.emitSession(metadata, metadata.status === "failed" ? "restore" : null);
    if (extras.gitAuditSince !== undefined) void this.auditGit(descriptor.id, session);
  }

  /**
   * Audits the repositories under a session's folder for what its isolated agent left that runs outside the layer
   * (gitAudit.ts). Findings go on the card, or to the app when the card is gone; nothing is changed without the
   * person (resolveGitRisk). A clean audit ends the pending one.
   */
  private async auditGit(id: string, session: ManagedSession): Promise<void> {
    const since = session.extras.gitAuditSince;
    if (since === undefined) return;
    let repositories: GitRiskRepository[];
    try {
      repositories = await auditRepositories(session.metadata.cwd, since);
    } catch (error) {
      console.warn("CanvasTTY could not check the repositories an isolated agent worked in.", error);
      return;
    }
    const live = this.sessions.get(id) === session;
    const running = live && session.metadata.exitCode === null && this.isolationCleanups.has(id);
    if (repositories.length === 0) {
      // Still running isolated (a relaunch): its own audit follows when it ends.
      if (!running && session.metadata.gitRisk === undefined) delete session.extras.gitAuditSince;
      if (live) this.schedulePersistence();
      return;
    }
    const previous = session.metadata.gitRisk;
    if (previous) this.gitRisks.delete(previous.id);
    const report: GitRiskReport = {
      id: randomUUID(),
      cwd: session.metadata.cwd,
      repositories: repositories.map((repository) => ({
        path: repository.worktree,
        items: repository.items.map((item) => item.kind === "config"
          ? { ...item, value: this.redactSecrets(item.value).slice(0, 160) }
          : item)
      }))
    };
    this.gitRisks.set(report.id, { sessionId: live ? id : null, repositories });
    if (live) {
      session.metadata.gitRisk = report;
      this.emitSession(session.metadata);
      this.schedulePersistence();
    } else {
      this.emit(IPC.terminalGitRisk, { ...report, title: session.metadata.title });
    }
  }

  private adoptIsolationStart(id: string, session: ManagedSession): void {
    const started = this.isolationStarts.get(id);
    if (started === undefined) return;
    this.isolationStarts.delete(id);
    session.extras.gitAuditSince ??= started;
    this.schedulePersistence();
  }

  /** The person's answer to a git risk report: neutralize removes what was found; keep leaves it. Both close it. */
  async resolveGitRisk(reportId: string, action: "neutralize" | "keep"): Promise<void> {
    const open = this.gitRisks.get(reportId);
    if (!open) throw new Error("This git warning is no longer open.");
    if (action === "neutralize") await neutralizeRepositories(open.repositories);
    this.gitRisks.delete(reportId);
    const session = open.sessionId ? this.sessions.get(open.sessionId) : undefined;
    if (!session || session.metadata.gitRisk?.id !== reportId) return;
    delete session.metadata.gitRisk;
    // A session still running isolated is audited from now on when it ends.
    if (this.isolationCleanups.has(session.metadata.id) && session.metadata.exitCode === null) session.extras.gitAuditSince = Date.now();
    else delete session.extras.gitAuditSince;
    this.emitSession(session.metadata);
    this.schedulePersistence();
  }

  private persistSessions(): Promise<void> {
    if (this.sessionRestoreMode === "off" || this.suppressPersistence || !this.sessionStore) {
      return Promise.resolve();
    }
    return this.sessionStore.replace(
      [...this.sessions.values()].map((session) => persistedTerminalSession(session.metadata, session.threadId, session.extras))
    );
  }

  private schedulePersistence(): void {
    void this.persistSessions().catch((error) => {
      console.warn("CanvasTTY terminal window state could not be saved.", error);
    });
  }

  /**
   * Same as `schedulePersistence`, but coalesced: a drag fires `setBounds` many times a second, and each one
   * used to normalize, stringify and atomically rewrite the whole session store. Rapid geometry updates are
   * batched into a single write instead, `PERSISTENCE_DEBOUNCE_MS` after the last of them.
   */
  private scheduleBoundsPersistence(): void {
    if (this.persistenceTimer !== null) return;
    this.persistenceTimer = setTimeout(() => {
      this.persistenceTimer = null;
      void this.persistSessions().catch((error) => {
        console.warn("CanvasTTY terminal window state could not be saved.", error);
      });
    }, PERSISTENCE_DEBOUNCE_MS);
    // A background timer must never be the reason the process (or a test) stays alive.
    this.persistenceTimer.unref?.();
  }

  private emitSession(metadata: SessionMetadata, failureOrigin: FailureOrigin | null = null): void {
    metadata.revision += 1;
    this.emittingFailureOrigin = failureOrigin;
    const session = this.sessions.get(metadata.id);
    this.emit(IPC.terminalSession, { session: session ? publicSessionMetadata(session) : structuredClone(metadata) });
    // The emit callback is the only legitimate reader and has already run.
    this.emittingFailureOrigin = null;
  }

  private launchAwaitingSession(id: string, session: ManagedSession): void {
    if (this.quitting || this.sessions.get(id) !== session || !session.awaitingInitialResize) return;
    session.awaitingInitialResize = false;
    const resume = session.resumeOnLaunch;
    session.resumeOnLaunch = null;
    const restoring = session.restoringLaunch;
    session.restoringLaunch = false;
    if (this.contributed(session)) {
      this.launchContributed(id, session, resume, restoring ? "restore" : null, undefined, restoring);
      return;
    }
    try {
      const launched = this.spawnProcess(
        id,
        session.metadata.provider,
        session.metadata.profile,
        session.metadata.cwd,
        session.cols,
        session.rows,
        resume,
        session.captureResult,
        session.metadata.role,
        undefined,
        null,
        session.metadata.parentSessionId,
        restoring ? session.extras.nestedCodex : undefined
      );
      setEditorBindings(session.metadata, launched.nativeEditor);
      session.process = launched.process;
      session.agentBrowser = launched.agentBrowser;
      session.agentRuntime = launched.agentRuntime;
      session.agentOrchestration = launched.agentOrchestration;
      if (launched.failure) {
        applyLaunchFailure(session.metadata, launched.failure);
      } else {
        session.metadata.status = initialSessionStatus(session.metadata.provider);
        session.metadata.exitCode = null;
        session.metadata.failureDetails = null;
        if (launched.process) this.bindProcess(id, session, launched.process);
        const runtimeStatus = this.agentRuntime?.currentStatus(id);
        if (runtimeStatus) session.metadata.status = runtimeStatus;
      }
    } catch (error) {
      session.process = null;
      session.agentBrowser = null;
      session.agentRuntime = null;
      session.metadata.status = "failed";
      session.metadata.exitCode = 1;
      session.metadata.failureDetails = error instanceof Error ? error.message : String(error);
    }
    if (restoring && session.metadata.status === "failed") {
      if (session.metadata.provider === "codex") session.extras.heldState = "running";
      this.schedulePersistence();
    }
    this.emitSession(session.metadata, restoring ? "restore" : null);
    this.wakeLaunchWaiters(session);
  }

  private spawnProcess(
    id: string,
    provider: ProviderId,
    profile: CreateSessionRequest["profile"],
    cwd: string,
    cols = INITIAL_TERMINAL_COLS,
    rows = INITIAL_TERMINAL_ROWS,
    resume: ResumeRequest = null,
    captureResult = false,
    role: SessionRole = "agent",
    answerCaptureGrantExpiresAt?: number,
    contribution: LaunchContribution | null = null,
    parentSessionId?: string,
    shellResume?: NestedCodexSession
  ): {
    process: IPty | null;
    nativeEditor?: SessionMetadata["nativeEditor"];
    agentBrowser: PreparedAgentBrowserPtyLaunch | null;
    agentRuntime: PreparedAgentRuntimePtyLaunch | null;
    agentOrchestration: PreparedOrchestrationPtyLaunch | null;
    failure: LaunchFailure | null;
  } {
    const none = { process: null, agentBrowser: null, agentRuntime: null, agentOrchestration: null };
    const decision = this.launchIsolation(id, provider, profile, role, null);
    if (decision.refuse) return { ...none, failure: { diagnostic: `Launch refused: ${decision.refuse}`, exitCode: 1 } };
    profile = decision.profile;
    const planned = this.planSpawn(id, provider, profile, cwd, resume, captureResult, role, answerCaptureGrantExpiresAt, contribution,
      this.personTrustedFolder(parentSessionId, cwd), false, decision.apply, shellResume);
    if ("failure" in planned) {
      return { ...none, failure: planned.failure };
    }
    this.noteConfiguredMode(id, provider, profile, planned.env, planned.cwd);
    let spawn: { command: string; args: string[] | string; env: Record<string, string> } = planned;
    if (decision.apply) {
      try {
        spawn = this.wrapIsolated(id, provider, profile, planned);
      } catch (error) {
        planned.cleanup();
        return { ...none, failure: { diagnostic: `Launch refused: ${error instanceof Error ? error.message : String(error)}`, exitCode: 1 } };
      }
    }
    try {
      const process = this.spawnPty(spawn.command, spawn.args, {
        name: "xterm-256color", cols, rows, cwd: planned.cwd, env: spawn.env
      });
      this.launchContexts.set(id, { cwd: planned.cwd, configDir: planned.env.CLAUDE_CONFIG_DIR ?? null });
      return {
        process,
        ...(planned.launchEnvironment.CANVASTTY_CODEX_KEYBOARD
          ? { nativeEditor: JSON.parse(planned.launchEnvironment.CANVASTTY_CODEX_KEYBOARD) as SessionMetadata["nativeEditor"] } : {}),
        agentBrowser: planned.agentBrowser,
        agentRuntime: planned.agentRuntime,
        agentOrchestration: planned.agentOrchestration,
        failure: null
      };
    } catch (error) {
      planned.cleanup();
      this.releaseIsolation(id);
      throw error;
    }
  }

  /** In the manual profile the CLI's own configuration decides: the card says when it skips approvals. */
  private noteConfiguredMode(id: string, provider: ProviderId, profile: LaunchProfile, env: Record<string, string>, cwd: string): void {
    const found = profile === "normal" && provider !== "terminal" ? configuredMode(provider, env, cwd) : null;
    const target = this.sessions.get(id)?.metadata;
    if (target) {
      if (found) target.configuredMode = found;
      else delete target.configuredMode;
    } else if (found) {
      this.pendingConfiguredModes.set(id, found);
    }
  }

  /** Delegated: a subagent, or a card a plugin started (not the person). */
  private isDelegated(id: string, role: SessionRole): boolean {
    return role === "subagent" || Boolean(this.sessions.get(id)?.extras.ownerPluginId ?? this.startingOwners.get(id));
  }

  private decideIsolation(provider: ProviderId, profile: LaunchProfile, delegated: boolean, environment: { isolated: boolean; label: string } | null): IsolationDecision {
    if (!this.isolation) return { apply: false, profile };
    return this.isolation.decide({ provider, profile, delegated, environment });
  }

  /**
   * The isolation decision for one launch (the setting may have changed since the card was made); the card shows it,
   * and a subagent whose layer is gone runs in normal from now on.
   */
  private launchIsolation(id: string, provider: ProviderId, profile: LaunchProfile, role: SessionRole,
    environment: { isolated: boolean; label: string } | null): IsolationDecision {
    const decision = this.decideIsolation(provider, profile, this.isDelegated(id, role), environment);
    const metadata = this.sessions.get(id)?.metadata;
    if (metadata && !decision.refuse) {
      if (decision.isolation) metadata.isolation = decision.isolation;
      else delete metadata.isolation;
      metadata.profile = decision.profile;
    }
    return decision;
  }

  /** Wraps a planned launch in the isolation layer (throws when the layer cannot start: the launch is refused). */
  private wrapIsolated(id: string, provider: ProviderId, profile: LaunchProfile, planned: { command: string; args: string[] | string; cwd: string; env: Record<string, string> }): { command: string; args: string[]; env: Record<string, string> } {
    if (!this.isolation) throw new LaunchRefusal("agent isolation is not configured; the agent was not started without it.");
    if (typeof planned.args === "string") throw new LaunchRefusal("a Windows batch launcher cannot run inside agent isolation.");
    const grant = controlGrantFolder(planned.env);
    const wrapped = this.isolation.wrap({
      sessionId: id,
      provider,
      cwd: planned.cwd,
      command: planned.command,
      args: planned.args,
      env: planned.env,
      profile,
      namedAccount: Boolean((this.startingAccounts.get(id) ?? this.sessions.get(id)?.metadata.accountProfile)?.homePath),
      ...(grant ? { grantedPrivate: [grant] } : {})
    });
    this.releaseIsolation(id);
    this.isolationCleanups.set(id, wrapped.cleanup);
    // Its repositories are audited once it ends (and on close or restore): from the earliest session not audited yet.
    // A first launch wraps before its card exists: adoptIsolationStart records it then.
    const session = this.sessions.get(id);
    if (session) {
      if (session.extras.gitAuditSince === undefined) {
        session.extras.gitAuditSince = Date.now();
        this.schedulePersistence();
      }
    } else if (!this.isolationStarts.has(id)) {
      this.isolationStarts.set(id, Date.now());
    }
    return { command: wrapped.command, args: wrapped.args, env: wrapped.env };
  }

  private releaseIsolation(id: string): void {
    const cleanup = this.isolationCleanups.get(id);
    if (!cleanup) return;
    this.isolationCleanups.delete(id);
    try { cleanup(); } catch { /* its folder is gone already */ }
  }

  /** Everything a launch needs short of the PTY, so an environment can wrap it first. */
  private planSpawn(
    id: string,
    provider: ProviderId,
    profile: CreateSessionRequest["profile"],
    cwd: string,
    resume: ResumeRequest,
    captureResult: boolean,
    role: SessionRole,
    answerCaptureGrantExpiresAt: number | undefined,
    contribution: LaunchContribution | null,
    trustedFolder?: string,
    environmentWrapped = false,
    isolated = false,
    shellResume?: NestedCodexSession
  ): PlannedSpawn | { failure: LaunchFailure } {
    const selectedAccount = this.startingAccounts.get(id) ?? this.sessions.get(id)?.metadata.accountProfile;
    if (selectedAccount && (selectedAccount.provider !== provider || environmentWrapped)) {
      throw new LaunchRefusal("A local account profile cannot be used with another provider or a remote environment.");
    }
    const providerCli = provider === "terminal" ? undefined
      : selectedAccount ? accountProfileCli(this.providerClis, selectedAccount) : this.providerClis.get(provider);
    if (providerCli?.state === "unavailable") return { failure: providerCli };
    // The person's environment: a plain shell the person starts keeps all of it but CanvasTTY's own credentials; their
    // own agent cards also lose admin keys; a delegated card (a subagent, or any card a plugin started, plain shell
    // included, since its owner drives it) gets only an allowlist (ambientProviderKeys.ts). Every launch builder below
    // reads this, never process.env; what a launch sets explicitly is added on top.
    const delegated = this.isDelegated(id, role);
    const inheritedEnvironment = {
      ...(provider === "terminal" && !delegated
        ? shellEnvironment(terminalEnvironment())
        : agentEnvironment(terminalEnvironment(), { delegated })),
    };
    const baseEnvironment = selectedAccount
      ? accountProfileBaseEnvironment(selectedAccount, inheritedEnvironment, this.platform)
      : inheritedEnvironment;
    // What decides whether Claude's lifecycle hooks may go over HTTP (ClaudeHttpHooks.ts): where and how it runs.
    const claudeHttp = provider === "claude" && providerCli?.state === "available" ? {
      executable: providerCli.executable,
      profile,
      environmentWrapped,
      env: { ...baseEnvironment, ...providerCli.environment, ...(contribution?.env ?? {}) },
      args: contribution?.args ?? [],
      cwd
    } : undefined;
    const shellCli = provider === "terminal" && !environmentWrapped ? this.providerClis.get("codex") : undefined;
    // Grok and Kimi read their hooks (Kimi also its MCP servers) from their home: the launch's own account home (inside
    // the data folder of the plugin that set it) gets CanvasTTY's temporary configuration there.
    const hookHome = accountHookHome(provider, contribution?.env);
    const accountHome = hookHome !== undefined && hookHome === contribution?.accountHome ? hookHome : undefined;
    const hermesProfile = this.sessions.get(id)?.metadata.hermesProfile ?? this.startingHermesProfiles.get(id);
    const hermesHomeDirectory = this.hermesHomeFor(provider, hermesProfile);
    const agentRuntime = provider === "terminal"
      ? shellCli?.state === "available" ? this.agentRuntime?.prepareShellLaunch?.({ terminalSessionId: id, cli: shellCli, environment: baseEnvironment }) ?? null : null
      : this.agentRuntime?.prepareLaunch({ terminalSessionId: id, provider, cwd, environment: baseEnvironment,
        ...(hermesHomeDirectory ? { hermesHomeDirectory } : {}),
        ...(captureResult ? { captureResult: true } : {}),
        ...(accountHome ? { accountHome } : {}),
        ...(claudeHttp ? { claudeHttp } : {}),
        ...(answerCaptureGrantExpiresAt === undefined ? {} : { answerCaptureGrantExpiresAt }) }) ?? null;
    let pluginTools: string[] = [];
    try {
      pluginTools = provider === "terminal" ? [] : this.pluginToolNames(role, provider);
    } catch {
      // Plugins never block a launch; the session simply gets no plugin tools.
    }
    const bridged = role === "orchestrator" || pluginTools.length > 0;
    const agentOrchestration = bridged && this.agentOrchestration?.isEnabled
      ? this.agentOrchestration.prepareLaunch({ terminalSessionId: id })
      : null;
    let agentBrowser: PreparedAgentBrowserPtyLaunch | null = null;
    const cleanup = (): void => {
      agentBrowser?.cleanup();
      agentRuntime?.cleanup();
      agentOrchestration?.cleanup();
    };
    try {
      // omp and pi take no browser bridge, exactly like grok: the adapter chain below
      // ends in the Kimi MCP configuration, which would hand them foreign launch flags.
      // cursor stays out too until its CLI grows a measured browser adapter,
      // and minimax until its MCP configuration is wired (plain PTY for now).
      // devin is cloud-session oriented and takes no browser adapter yet,
      // and antigravity keeps plain PTY integration for the same reason.
      agentBrowser = provider === "terminal" || provider === "grok" || provider === "omp" || provider === "pi" || provider === "cursor" || provider === "minimax" || provider === "devin" || provider === "antigravity"
        ? null
        : this.agentBrowser?.prepareLaunch({
          terminalSessionId: id,
          provider,
          ...(providerCli?.state === "available" ? { providerCli } : {}),
          cwd,
          ...(hermesHomeDirectory ? { hermesHomeDirectory } : {}),
          ...(agentRuntime?.claudeChannel ? { claudeChannel: agentRuntime.claudeChannel.helper } : {}),
          ...(accountHome ? { accountHome } : {}),
          environment: baseEnvironment,
          ...(bridged ? {
            includeOrchestration: true,
            orchestrationTools: [...(role === "orchestrator" ? ORCHESTRATION_TOOL_NAMES : []), ...pluginTools]
          } : {})
        }) ?? null;
      const browserEnvironment = agentBrowser?.environment ?? {};
      const runtimeEnvironment = agentRuntime?.environment ?? {};
      const orchestrationEnvironment = agentOrchestration?.environment ?? {};
      const providerEnvironment: Record<string, string> = {
        ...(provider === "opencode"
          ? mergeOpenCodeLaunchEnvironment(browserEnvironment, runtimeEnvironment)
          : { ...browserEnvironment, ...runtimeEnvironment }),
        ...orchestrationEnvironment,
        ...(provider === "terminal" ? {} : controlEnvironment(role, this.controlConnection, id))
      };
      // OpenCode: the project folder in its other Unicode spelling is still this folder, not an external one.
      if (provider === "opencode") Object.assign(providerEnvironment, openCodeProjectFolderEnvironment({ ...baseEnvironment, ...providerEnvironment }, cwd));
      const providerArgs = [...(agentRuntime?.args ?? []), ...(agentBrowser?.args ?? [])];
      // Stable terminal observations for the CLI controller; leave ordinary launches unchanged.
      if (captureResult && provider === "codex") providerArgs.push("-c", "tui.animations=false");
      // A Codex subagent in the person's folder is not asked to trust it again (this run only, never ~/.codex).
      if (provider === "codex" && trustedFolder) providerArgs.push(...codexTrustArguments([trustedFolder]));
      // Plugin arguments follow the core's own and precede the resume selection.
      if (contribution) providerArgs.push(...contribution.args);
      let launch = resolveTerminalLaunch(provider, profile, providerArgs, {
        codexSessionLauncher: this.codexSessionLauncher,
        ...(agentRuntime?.grokAcp ? { grokAcpHelper: agentRuntime.grokAcp.helper } : {}),
        ...(agentRuntime?.kimiAcp ? { kimiAcpHelper: agentRuntime.kimiAcp.helper } : {}),
        shortcuts: this.keyboardShortcuts,
        environment: { ...baseEnvironment, ...providerEnvironment },
        ...(providerCli ? { providerCli } : {}),
        resumePrevious: resume !== null,
        ...(resume && typeof resume === "object" ? { resumeThreadId: resume.threadId } : {}),
        ...(contribution?.thirdPartyModel ? { thirdPartyModel: true } : {}),
        ...(agentRuntime?.decisions === true && this.baseProtectionOn() && !environmentWrapped ? { shellGuarded: true } : {}),
        ...(isolated ? { isolated: true } : {}),
        cwd,
        ...(this.initialCodexInputs.get(id) ? {
          initialPrompt: this.initialCodexInputs.get(id)!.prompt,
          initialImagePath: this.initialCodexInputs.get(id)!.imagePath
        } : {}),
        ...(hermesProfile ? { hermesProfile } : {}),
        ...this.launchModelOf(id)
      });
      if (provider === "terminal" && agentRuntime?.shellCodexWrapper) {
        launch = instrumentShellCodex(launch, agentRuntime.shellCodexWrapper, baseEnvironment);
      }
      if (provider === "terminal" && shellResume) {
        if (!agentRuntime?.shellCodexWrapper) throw new Error("The saved Codex cannot resume because its shell observer is unavailable.");
        assertDirectory(shellResume.cwd);
        launch = resumeShellCodex(launch, agentRuntime.shellCodexWrapper, shellResume);
      }
      this.initialCodexInputs.delete(id);
      const session = this.sessions.get(id);
      if (session) setAutoDowngraded(session.metadata, profile === "auto" && contribution?.thirdPartyModel === true
        && profileAvailable(provider, "acceptEdits", false));
      // A plugin may add to the person's environment, never replace what the core sets for this launch.
      const contributedEnvironment = contribution?.env ?? {};
      if (selectedAccount && !selectedAccount.executableOnly && contribution) {
        assertAccountProfileContribution(selectedAccount, contribution, this.platform);
      }
      const coreNames = new Set([...Object.keys(providerEnvironment), ...Object.keys(launch.environment ?? {})].map((key) => envKey(key)));
      const collision = Object.keys(contributedEnvironment).find((key) => coreNames.has(envKey(key)));
      if (collision) {
        throw new Error(`Launch refused: ${contribution!.envSources[collision]} sets ${collision}, which CanvasTTY sets for this launch.`);
      }
      const launchEnvironment = { ...contributedEnvironment, ...providerEnvironment, ...launch.environment };
      return {
        command: launch.command,
        args: launch.args,
        cwd: shellResume?.cwd ?? cwd,
        // The app's own PWD names another folder; a CLI that reads PWD must see where it runs.
        env: connectedLaunchEnvironment({ ...baseEnvironment, ...launchEnvironment, PWD: shellResume?.cwd ?? cwd }),
        launchEnvironment,
        agentBrowser,
        agentRuntime,
        agentOrchestration,
        cleanup
      };
    } catch (error) {
      cleanup();
      throw error;
    }
  }

  /** The model and effort this card's launches ask the CLI for. */
  private launchModelOf(id: string): LaunchModelChoice {
    const starting = this.startingModels.get(id);
    if (starting) return starting;
    const metadata = this.sessions.get(id)?.metadata;
    return {
      ...(metadata?.model !== undefined ? { model: metadata.model } : {}),
      ...(metadata?.effort !== undefined ? { effort: metadata.effort } : {})
    };
  }

  /**
   * For a subagent: the folder the person chose for the top-level agent it descends from, when that agent runs on this
   * computer, and this subagent's folder is it or inside it. The subagent's own real folder then needs no trust answer
   * of the person again; unreadable counts as outside.
   */
  private personTrustedFolder(parentSessionId: string | undefined, cwd: string): string | undefined {
    let root: ManagedSession | undefined;
    for (let depth = 0, next = parentSessionId; next !== undefined && depth < 64; depth++) {
      root = this.sessions.get(next);
      if (!root) return undefined;
      next = root.metadata.parentSessionId;
    }
    if (!root || root.extras.environment) return undefined;
    try {
      const folder = realpathSync(cwd);
      return isPathInside(realpathSync(root.metadata.cwd), folder) ? folder : undefined;
    } catch {
      return undefined;
    }
  }

  private contributed(session: ManagedSession): boolean {
    return Boolean(session.extras.options) || Boolean(session.extras.environment) || Boolean(session.extras.environmentChoice)
      || this.policyApplies(session.metadata.provider);
  }

  /** A trusted plugin's launch policy applies to this agent: its launches wait for the policy's answer. */
  private policyApplies(provider: ProviderId): boolean {
    try { return this.launchPipeline?.hasPolicy?.(provider) === true; } catch { return false; }
  }

  private pendingEnvironmentReason(choice: SessionEnvironmentChoice): string {
    return `Needs plugin ${choice.pluginId} (${choice.kind}) to prepare its environment; it is disabled, removed, or its native code is not trusted.`;
  }

  private environmentUsable(environment: PersistedEnvironmentRef): boolean {
    // Built-in targets are checked asynchronously before every PTY launch, including a manual retry.
    return isContainerEnvironment(environment) || (this.environments?.available(environment) ?? false);
  }

  private unavailableLaunchPlugins(options: Record<string, unknown> | undefined): string[] {
    if (!options) return [];
    return this.launchPipeline ? this.launchPipeline.unavailable(options) : Object.keys(options).sort();
  }

  /**
   * Launches through plugins: the environment is prepared (or resumed), the chosen launch services
   * contribute, and the environment wraps the command. The card waits until they answer; a refusal,
   * timeout, error or conflict leaves it failed with the reason, and nothing runs locally instead.
   */
  private launchContributed(
    id: string,
    session: ManagedSession,
    resume: ResumeRequest,
    failureOrigin: FailureOrigin | null,
    answerCaptureGrantExpiresAt?: number,
    restoring = false
  ): void {
    const token = ++session.launchToken;
    const { metadata } = session;
    const environment = session.extras.environment;
    if (metadata.provider === "pi" && environment && isContainerEnvironment(environment)
      && (!resume || (resume !== "latest" && resume.fork))) {
      session.threadId = randomUUID();
      if (!resume) markEmptyPiSession(environment, session.threadId);
    }
    void this.runContributedLaunch(id, session, token, resume, restoring, answerCaptureGrantExpiresAt)
      .catch((error: unknown): LaunchOutcome => {
        metadata.failureDetails = this.redactSecrets(`Launch refused: ${error instanceof Error ? error.message : String(error)}`);
        return "failed";
      })
      .then((outcome) => {
        if (outcome === "superseded" || this.sessions.get(id) !== session || session.launchToken !== token) return;
        if (outcome === "failed" && restoring && (metadata.provider === "codex" || isContainerEnvironment(session.extras.environment))) {
          session.extras.heldState = "running";
        }
        if (outcome === "failed" && metadata.status !== "failed") {
          metadata.status = "failed";
          metadata.exitCode = 1;
        }
        this.emitSession(metadata, outcome === "failed" ? failureOrigin : null);
        this.schedulePersistence();
      })
      .finally(() => this.wakeLaunchWaiters(session));
  }

  private async runContributedLaunch(
    id: string,
    session: ManagedSession,
    token: number,
    resume: ResumeRequest,
    restoring: boolean,
    answerCaptureGrantExpiresAt: number | undefined
  ): Promise<LaunchOutcome> {
    const { metadata } = session;
    const live = (): boolean => this.sessions.get(id) === session && session.launchToken === token && !session.process;
    const refuse = (reason: string): LaunchOutcome => {
      // "Launch refused" leads, so the failure summary quotes the reason as the cause.
      metadata.failureDetails = this.redactSecrets(`Launch refused: ${reason}`);
      return "failed";
    };
    const environments = this.environments;

    // 1. Place a new session where the person chose. The choice stays saved with the card until the plugin has
    // prepared it, so a card whose preparation was cut short (quit, crash) or failed never restores locally.
    const choice = session.extras.environmentChoice;
    if (choice && !session.extras.environment) {
      if (isContainerEnvironment(choice)) return refuse("A saved container target needs its original binding.");
      if (!environments) return refuse("plugin environments are not available.");
      const placed = await environments.prepare({ sessionId: id, provider: metadata.provider, cwd: metadata.cwd, choice });
      if (!live()) {
        // An answer for a launch that no longer exists (the card was closed or restarted, or the app is quitting)
        // is never adopted or saved: nobody used it, so it is released at once and nothing is kept.
        if (placed.ok) void environments.release(placed.environment, id, { keepData: false, reason: "closed" });
        return "superseded";
      }
      if (!placed.ok) return refuse(placed.reason);
      delete session.extras.environmentChoice;
      session.environmentReady = true;
      session.extras.environment = placed.environment;
      metadata.environment = environmentBadge(placed.environment);
      if (placed.cwd && placed.cwd !== metadata.cwd) {
        metadata.cwd = placed.cwd;
        session.lifecycle = this.lifecycleHooksEnabled
          ? createProviderLifecycleParser(metadata.provider, metadata.cwd)
          : null;
      }
      this.schedulePersistence();
    }

    // 2. A saved environment resumes before its first launch in this run.
    const environment = session.extras.environment;
    const container = isContainerEnvironment(environment);
    if (environment && !container && !session.environmentReady) {
      if (!environments?.available(environment)) {
        return refuse(environments?.unavailableReason(environment) ?? `needs plugin ${environment.pluginId}; it was not started locally.`);
      }
      const resumed = await environments.resume(environment, id);
      if (!live()) return "superseded";
      if (!resumed.ok) return refuse(`environment stopped: ${resumed.reason}`);
      session.environmentReady = true;
    }

    // 3. Chosen launch contributors, and the launch policies that apply.
    let contribution: LaunchContribution | null = null;
    const trustedFolder = session.extras.environment ? undefined : this.personTrustedFolder(metadata.parentSessionId, metadata.cwd);
    if (session.extras.options || this.policyApplies(metadata.provider)) {
      const pipeline = this.launchPipeline;
      if (!pipeline) return refuse(missingLaunchPlugins(Object.keys(session.extras.options ?? {})));
      const placedIn = session.extras.environment;
      const prepared = await pipeline.prepare({
        sessionId: id,
        provider: metadata.provider,
        profile: metadata.profile,
        role: metadata.role,
        cwd: metadata.cwd,
        ...(metadata.parentSessionId !== undefined ? { parentSessionId: metadata.parentSessionId } : {}),
        restoring,
        resume: resume !== null,
        options: structuredClone(session.extras.options ?? {}) as Record<string, Record<string, boolean | string>>,
        environment: placedIn ? { pluginId: placedIn.pluginId, kind: placedIn.kind } : null,
        ...(trustedFolder ? { trustedFolder } : {})
      });
      if (!live()) {
        if (prepared.ok) void prepared.cleanup().catch(() => undefined);
        return "superseded";
      }
      if (!prepared.ok) return refuse(prepared.reason);
      contribution = prepared;
      this.addLaunchSecrets(session, prepared.secrets);
    }
    const dropContribution = (): void => {
      void contribution?.cleanup().catch(() => undefined);
    };

    // 4. What the environment keeps of CanvasTTY's protection, and the isolation layer for this launch.
    const keeps = container ? { isolated: true } : environment ? this.environments?.keeps?.(environment) ?? {} : {};
    if (environment && keeps.launch !== true && metadata.profile !== "normal") {
      dropContribution();
      return refuse(`${environment.label} does not pass the launch on unchanged (the plugin does not declare it), so the ${metadata.profile} profile's settings and CanvasTTY's hooks would not reach the agent there. Launch it in normal, or use an environment that keeps them.`);
    }
    const decision = this.launchIsolation(id, metadata.provider, metadata.profile, metadata.role,
      environment ? { isolated: keeps.isolated === true, label: environment.label } : null);
    if (decision.refuse) {
      dropContribution();
      return refuse(decision.refuse);
    }
    if (environment && keeps.launch !== true) {
      metadata.isolation = { ...(metadata.isolation ?? { state: "environment" }),
        reason: `${metadata.isolation?.reason ? `${metadata.isolation.reason} ` : ""}Base protection and CanvasTTY's hooks do not reach the agent in ${environment.label}.` };
    }

    // 5. The host spawns the PTY; an environment only rewrites what is spawned, and the isolation layer wraps that.
    let planned: PlannedSpawn | { failure: LaunchFailure };
    try {
      if (container && environment) {
        if (metadata.role === "orchestrator" || session.extras.ownerPluginId || session.extras.options
          || (contribution && (contribution.args.length || Object.keys(contribution.env).length))) {
          throw new LaunchRefusal("Host tools and launch contributions cannot be forwarded into a container.");
        }
        // The provider binary, its home and its hooks belong to the container. Only the transport runs here.
        const piApp = metadata.provider === "pi" && this.lifecycleHooksEnabled ? `canvastty-pi-${randomUUID()}` : undefined;
        const client = await this.containers.plan(environment, metadata, resume, session.threadId, terminalEnvironment(), piApp);
        if (!live()) {
          dropContribution();
          return "superseded";
        }
        if (piApp && this.lifecycleHooksEnabled) session.lifecycle = createProviderLifecycleParser(metadata.provider, metadata.cwd, piApp);
        planned = { ...client, launchEnvironment: {}, agentBrowser: null, agentRuntime: null, agentOrchestration: null, cleanup() {} };
      } else {
        planned = this.planSpawn(id, metadata.provider, decision.profile, metadata.cwd, resume,
          session.captureResult, metadata.role, answerCaptureGrantExpiresAt, contribution, trustedFolder, Boolean(environment), decision.apply);
      }
    } catch (error) {
      dropContribution();
      metadata.failureDetails = this.redactSecrets(error instanceof Error ? error.message : String(error));
      return "failed";
    }
    if ("failure" in planned) {
      dropContribution();
      applyLaunchFailure(metadata, planned.failure);
      return "failed";
    }
    const abandon = (): void => {
      planned.cleanup();
      dropContribution();
    };
    if (!container) this.noteConfiguredMode(id, metadata.provider, decision.profile, planned.env, planned.cwd);
    let spawn: { command: string; args: string[] | string; cwd: string; env: Record<string, string> } = planned;
    if (environment && !container && environments) {
      if (typeof planned.args === "string") {
        abandon();
        return refuse("this provider's Windows batch launcher cannot run in a plugin environment.");
      }
      const secretValues = new Set(contribution?.secrets ?? []);
      const secretEnvNames = Object.keys(contribution?.env ?? {}).filter((key) => secretValues.has(contribution!.env[key]!));
      // The environment sees the launch's own variables, never CanvasTTY's reserved ones or secret values.
      const visible = Object.fromEntries(Object.entries(planned.launchEnvironment)
        .filter(([key]) => !RESERVED_ENV.test(key) && !secretEnvNames.includes(key)));
      const wrapped = await environments.wrap(environment, {
        sessionId: id,
        provider: metadata.provider,
        launch: { command: planned.command, args: planned.args, env: visible, cwd: planned.cwd },
        secretEnvNames,
        takenEnv: new Set(Object.keys(planned.launchEnvironment)),
        path: launchSearchPath(planned.env)
      });
      if (!live()) {
        abandon();
        return "superseded";
      }
      if (!wrapped.ok) {
        abandon();
        return refuse(wrapped.reason);
      }
      this.addLaunchSecrets(session, wrapped.secrets);
      spawn = { command: wrapped.command, args: wrapped.args, cwd: wrapped.cwd,
        env: { ...planned.env, ...(wrapped.cwd !== planned.cwd ? { PWD: wrapped.cwd } : {}), ...wrapped.env } };
    }
    if (decision.apply) {
      try {
        spawn = { ...this.wrapIsolated(id, metadata.provider, decision.profile, spawn), cwd: spawn.cwd };
      } catch (error) {
        abandon();
        return refuse(error instanceof Error ? error.message : String(error));
      }
    }
    let process: IPty;
    try {
      process = this.spawnPty(spawn.command, spawn.args, {
        name: "xterm-256color", cols: session.cols, rows: session.rows, cwd: spawn.cwd, env: spawn.env
      });
    } catch (error) {
      abandon();
      this.releaseIsolation(id);
      metadata.failureDetails = this.redactSecrets(error instanceof Error ? error.message : String(error));
      return "failed";
    }
    session.process = process;
    setEditorBindings(metadata, planned.launchEnvironment.CANVASTTY_CODEX_KEYBOARD
      ? JSON.parse(planned.launchEnvironment.CANVASTTY_CODEX_KEYBOARD) : undefined);
    this.launchContexts.set(id, { cwd: spawn.cwd, configDir: spawn.env.CLAUDE_CONFIG_DIR ?? null });
    session.agentBrowser = planned.agentBrowser;
    session.agentRuntime = planned.agentRuntime;
    session.agentOrchestration = planned.agentOrchestration;
    session.launchCleanup = contribution?.cleanup ?? null;
    metadata.status = initialSessionStatus(metadata.provider);
    metadata.exitCode = null;
    metadata.failureDetails = null;
    this.bindProcess(id, session, process);
    const runtimeStatus = this.agentRuntime?.currentStatus(id);
    if (runtimeStatus) metadata.status = runtimeStatus;
    if (environment && !container) this.describeEnvironment(id, session, environment);
    return "launched";
  }

  private addLaunchSecrets(session: ManagedSession, secrets: readonly string[]): void {
    this.redaction.add(`session:${session.metadata.id}`, secrets);
  }

  /** Refreshes the card badge from the plugin (for example the worktree's current branch). */
  private describeEnvironment(id: string, session: ManagedSession, environment: PersistedEnvironmentRef): void {
    void this.environments?.describe(environment, id).then((described) => {
      if (!described || this.sessions.get(id) !== session || session.extras.environment !== environment) return;
      environment.label = described.label;
      session.metadata.environment = { ...environmentBadge(environment), ...(described.detail ? { detail: described.detail } : {}) };
      this.emitSession(session.metadata);
      this.schedulePersistence();
    }).catch(() => undefined);
  }

  private bindProcess(id: string, session: ManagedSession, process: IPty): void {
    const project = session.projectLaunch;
    delete session.projectLaunch;
    if (project) {
      try { if (this.personProjectLaunchAllowed()) this.onProjectLaunch?.(project.path, project.environment); }
      catch (error) { console.warn("CanvasTTY project history could not be recorded.", error); }
    }
    session.outputPausedProcess = undefined;
    session.launchOutputOffset = session.outputOffset;
    session.openCodeStartup = waitsForOpenCodeStartup(session.metadata.provider) ? new OpenCodeStartupReadiness() : undefined;
    session.agentBrowser?.retainUntilExit?.();
    process.onData((data) => {
      const current = this.sessions.get(id);
      if (!current || current !== session || current.process !== process) return;

      if (current.openCodeStartup && !current.openCodeStartup.ready && current.openCodeStartup.push(data)) this.wakeLaunchWaiters(current);
      const workingReports = current.lifecycle?.workingReports ?? 0;
      const lifecycleState = current.lifecycle?.push(data);
      const reply = current.lifecycle?.takeReply?.();
      if (reply) this.inputChecked(id, reply, "protocol");
      // A fast turn may report working and idle in the same PTY chunk.
      if (lifecycleState !== "working" && (current.lifecycle?.workingReports ?? 0) > workingReports
        && !titleDefersToHooks(current, "working")) {
        this.applyProviderSignal(id, { kind: "lifecycle", state: "working" }, "program-status");
      }
      if (lifecycleState) current.titleState = lifecycleState;
      if (lifecycleState && !titleDefersToHooks(current, lifecycleState)) {
        const environment = current.extras.environment;
        if (current.lifecycle?.threadId && environment && isContainerEnvironment(environment)
          && markEmptyPiSession(environment, current.lifecycle.emptySession ? current.lifecycle.threadId : undefined)) {
          this.schedulePersistence();
        }
        this.applyProviderSignal(id, { kind: "lifecycle", state: lifecycleState,
          ...(current.lifecycle?.threadId ? { threadId: current.lifecycle.threadId,
            ...(lifecycleState === "idle" && current.metadata.status === "working" ? { event: "Stop" } : {}) } : {}) },
          current.lifecycle?.programStatus ? "program-status" : "title");
      }
      if (current.launchWaiters.size) this.wakeLaunchWaiters(current);
      this.keepHiddenCardWhole(id, current, data);
      appendScrollback(current, data);
      this.keepHiddenCardWhole(id, current, null, data);
      this.queueOutput(id, current, data);
      if (!current.rendererDetached && !current.outputPausedProcess
        && current.outputOffset - (current.parsedOutputOffset ?? 0) >= MAX_UNPARSED_OUTPUT_CHARS) {
        if (tryPtyOperation(() => process.pause())) current.outputPausedProcess = process;
      }
    });

    let exited!: () => void;
    this.liveProcesses.set(process, new Promise<void>((resolve) => { exited = resolve; }));
    process.onExit(({ exitCode, signal }) => {
      this.liveProcesses.delete(process);
      clearTimeout(this.closedProcessTimers.get(process));
      this.closedProcessTimers.delete(process);
      if (session.outputPausedProcess === process) session.outputPausedProcess = undefined;
      exited();
      const current = this.sessions.get(id);
      if (!current || current !== session || current.process !== process) return;
      // node-pty calls this from a native callback that aborts the whole app when JavaScript throws in it.
      try {
        this.recordExit(id, current, exitCode, signal);
      } catch (error) {
        console.warn(`PTY ${id} exit could not be recorded.`, error);
      }
    });
  }

  private recordExit(id: string, current: ManagedSession, reportedExitCode: number, signal?: number): void {
    this.flushOutput(id, current);
    this.releaseIsolation(id);
    if (current.extras.gitAuditSince !== undefined) void this.auditGit(id, current);
    // node-pty reports a process killed by a signal as exitCode 0 plus the signal. That is a crash, not a clean finish:
    // record it the way a shell does, as 128+signal, so the card, wait_for_agent and the saved session all say failed.
    const killedBy = typeof signal === "number" && signal > 0 ? signal : 0;
    const exitCode = killedBy ? 128 + killedBy : reportedExitCode;
    // A failed restore bootstrap did not finish the saved conversation; retry it next time.
    const containerStartupFailed = isContainerEnvironment(current.extras.environment) && current.launchToken === 1
      && exitCode !== 0 && !current.lifecycle?.threadId;
    if (!killedBy && current.restored && (containerStartupFailed
      || (current.metadata.provider === "codex" && exitCode === CODEX_STARTUP_FAILED_EXIT_CODE))) {
      current.extras.heldState = "running";
    }
    current.metadata.exitCode = exitCode;
    current.metadata.status = exitCode === 0 ? "done" : "failed";
    const details = exitCode === 0
      ? null
      : terminalFailureDetails(
          this.redactSecrets(current.bufferChunks.slice(current.bufferStart).join("")),
          (text) => this.redactSecrets(text)
        );
    current.metadata.failureDetails = killedBy
      ? `${signalExitText(killedBy)}${details ? `\n${details}` : ""}`.slice(0, 8_000)
      : details;
    current.agentBrowser?.cleanup();
    current.agentBrowser = null;
    current.agentRuntime?.cleanup();
    current.agentRuntime = null;
    current.agentOrchestration?.cleanup();
    current.agentOrchestration = null;
    void current.launchCleanup?.().catch(() => undefined);
    current.launchCleanup = null;
    this.emitSession(current.metadata);
    this.wakeLaunchWaiters(current);
    // Recorded at the moment of exit, so a finished agent is never relaunched.
    this.schedulePersistence();
  }

  /**
   * A hidden card is not streamed, but its terminal must still see every byte: a replay that starts after the ring
   * dropped part of the hidden stretch cannot restore what that part did to the terminal (an alternate screen entered,
   * modes set, an escape sequence cut in half), and the card's parser would continue from a state the session never
   * had. So just before the ring would drop output this card has not received, the card gets the stretch it missed
   * as one renderer-only event, and the stretch starts again. The card parses it without painting (it is hidden), so
   * a quiet hidden card still costs nothing and a flooding one costs its parsing in ring-sized pieces, never a gap.
   * Called before the chunk joins the ring (`before`) and after it (`after`: a single chunk longer than the ring).
   */
  private keepHiddenCardWhole(id: string, session: ManagedSession, before: string | null, after?: string): void {
    if (session.rendererDetached) return;
    const since = this.hiddenSinceOffset.get(id);
    if (since === undefined) return;
    const missed = session.outputOffset - since;
    if (before !== null) {
      if (missed === 0 || missed + before.length <= MAX_SCROLLBACK_CHARS) return;
      this.emit(IPC.terminalData, { id, data: scrollbackTail(session, missed), outputOffset: session.outputOffset, audience: "renderer" });
      this.hiddenSinceOffset.set(id, session.outputOffset);
      return;
    }
    // The chunk alone outgrew the ring: it is the whole stretch (the part before it was handed over just now).
    if (after !== undefined && missed > MAX_SCROLLBACK_CHARS) {
      this.emit(IPC.terminalData, { id, data: after, outputOffset: session.outputOffset, audience: "renderer" });
      this.hiddenSinceOffset.set(id, session.outputOffset);
    }
  }

  private queueOutput(id: string, session: ManagedSession, data: string): void {
    session.pendingOutput.push(data);
    session.pendingOutputChars += data.length;
    // A flood (e.g. `cat` on a huge file) can push many chunks before the batch timer's callback gets a
    // turn; flush this session now instead of letting its buffer grow without bound.
    if (session.pendingOutputChars >= MAX_PENDING_OUTPUT_CHARS) {
      this.flushOutput(id, session);
      return;
    }
    this.queuedOutput.set(id, session);
    if (this.outputTimer !== null) return;
    // Keep a TUI's clear-and-redraw sequence in one renderer update whenever possible.
    this.outputTimer = setTimeout(() => this.flushQueuedOutput(), OUTPUT_BATCH_MS);
  }

  /** Flushes every session with queued output, in the order its output first arrived. */
  private flushQueuedOutput(): void {
    this.outputTimer = null;
    for (const [id, session] of [...this.queuedOutput]) this.flushOutput(id, session);
  }

  private flushOutput(id: string, session: ManagedSession): void {
    if (this.queuedOutput.get(id) === session) {
      this.queuedOutput.delete(id);
      if (this.queuedOutput.size === 0 && this.outputTimer !== null) {
        clearTimeout(this.outputTimer);
        this.outputTimer = null;
      }
    }
    if (session.pendingOutput.length === 0) return;

    const data = session.pendingOutput.join("");
    session.pendingOutput.length = 0;
    session.pendingOutputChars = 0;
    // While the card is hidden the batch is for the observers only: the
    // renderer catches up through the replay in setVisible.
    this.emit(IPC.terminalData, {
      id,
      data,
      outputOffset: session.outputOffset,
      ...(this.hiddenSinceOffset.has(id) ? { audience: "observers" as const } : {})
    });
  }
}

/** A manager event the main process forwards to its in-process observers. */
export function reachesObservers(payload: TerminalDataEvent | SessionEvent | SessionRemovedEvent | GitRiskReport): boolean {
  return !("audience" in payload) || payload.audience !== "renderer";
}

/** A manager event the main process forwards to the renderer. */
export function reachesRenderer(payload: TerminalDataEvent | SessionEvent | SessionRemovedEvent | GitRiskReport): boolean {
  return !("audience" in payload) || payload.audience !== "observers";
}

function environmentBadge(environment: PersistedEnvironmentRef): NonNullable<SessionMetadata["environment"]> {
  return { pluginId: environment.pluginId, kind: environment.kind, label: environment.label };
}

/**
 * Claude's title shows the same «✳» when its turn ended and while its permission prompt waits, and it can reach main
 * before or after the hook that tells them apart (Stop, PermissionRequest). Once Claude's hooks have reported for this
 * card they alone end a turn. After a confirmed end, a delayed spinner cannot start it again; the next prompt hook
 * starts the next turn. Without hooks (or a remote run without a bridge) the title's idle stands.
 */
/**
 * A submitted prompt starts a new task: wait_for_agent and get_agent_result answer it with the reply of a turn that
 * started after it, never with the one stored from the turn before. Called once the submit was written; a prompt that
 * was not submitted leaves the last answer in place.
 */
function clearSubmittedPromptAnswer(session: ManagedSession): void {
  delete session.answer;
}

function resetLaunchSignals(session: ManagedSession): void {
  // Nor is its conversation: its answer and turn counts would answer a wait for the new one.
  delete session.answer;
  delete session.turnStarts;
  delete session.promptTurnMark;
  delete session.hookSignals;
  delete session.titleState;
  delete session.openCodeStartup;
  delete session.manualInputRevision;
  delete session.cleanInputRevision;
  delete session.workingInputRevision;
  delete session.promptDelivery;
  delete session.incompletePrompt;
  delete session.codexDraftEpoch;
  delete session.automatedSubmit;
  if (session.answeredPromptTimer) clearTimeout(session.answeredPromptTimer);
  session.answeredPromptTimer = undefined;
}

function titleDefersToHooks(session: ManagedSession, state: "idle" | "working" | "needs_approval"): boolean {
  return session.metadata.provider === "claude" && session.hookSignals !== undefined
    && (state !== "working" || session.metadata.turnCompleted === true);
}

/** Keys that answer a prompt: Enter, a lone Esc, or a choice digit. */
const ANSWERS_PROMPT = /\r|^\u001b$|^[1-9]$/;
const ANSWERED_PROMPT_SETTLE_MS = 3_000;

/** "auto" ran as accept-edits because a launch contributor marked a third-party model; shown on the card. */
function setAutoDowngraded(metadata: SessionMetadata, downgraded: boolean): void {
  if (downgraded) metadata.autoDowngraded = true;
  else delete metadata.autoDowngraded;
}

function missingLaunchPlugins(pluginIds: readonly string[]): string {
  return `needs plugin ${pluginIds.join(", ")} for its launch options; it is disabled, removed, or its native code is not trusted.`;
}

function failWith(message: string): never {
  throw new Error(message);
}

function setEditorBindings(metadata: SessionMetadata, bindings: SessionMetadata["nativeEditor"]): void {
  if (bindings) metadata.nativeEditor = bindings;
  else delete metadata.nativeEditor;
}

function applyLaunchFailure(metadata: SessionMetadata, failure: LaunchFailure): void {
  metadata.status = "failed";
  metadata.exitCode = failure.exitCode ?? 127;
  metadata.failureDetails = failure.diagnostic;
}

/**
 * The launch's program search path. The environment is a plain copy of
 * process.env, which on Windows is case-insensitive but keeps the spelling it
 * was given ("Path"), so env.PATH alone finds nothing there.
 */
export function launchSearchPath(
  environment: Readonly<Record<string, string | undefined>>,
  platform: NodeJS.Platform = process.platform
): string | undefined {
  if (platform !== "win32") return environment.PATH;
  if (environment.PATH !== undefined) return environment.PATH;
  const key = Object.keys(environment).find((name) => name.toUpperCase() === "PATH");
  return key === undefined ? undefined : environment[key];
}

export function terminalEnvironment(
  source: Readonly<Record<string, string | undefined>> = process.env,
  platform: NodeJS.Platform = process.platform
): Record<string, string> {
  const reserved = new Set<string>([
    ...Object.values(AGENT_BROWSER_ENV),
    ...Object.values(AGENT_RUNTIME_ENV),
    ...Object.values(ORCHESTRATION_ENV),
    "CANVASTTY_SHELL_CODEX_INVOCATION",
    CAPTURE_RESULT_ENV,
    CAPTURE_ANSWER_ENV,
    CAPTURE_ANSWER_EXPIRES_AT_ENV,
    // An orchestrator that launches the app must not leak its own control grant.
    CONTROL_CONNECTION_ENV,
    CONTROL_CLI_ENV
  ]);
  const environment = Object.fromEntries(
    Object.entries(source).filter((entry): entry is [string, string] => (
      typeof entry[1] === "string"
      && !reserved.has(entry[0])
      && !entry[0].startsWith("CANVASTTY_PLUGIN_HOOK_")
      && !entry[0].startsWith("CANVASTTY_SHELL_CODEX_")
      && entry[0] !== "CANVASTTY_LIFECYCLE_HOOKS_ENABLED"
      && entry[0] !== "ELECTRON_RUN_AS_NODE"
    ))
  );
  if (
    platform !== "win32"
    && !environment.LANG?.trim()
    && !environment.LC_ALL?.trim()
    && !environment.LC_CTYPE?.trim()
  ) {
    delete environment.LC_ALL;
    delete environment.LC_CTYPE;
    environment.LANG = platform === "darwin" ? "en_US.UTF-8" : "C.UTF-8";
  }
  return connectedLaunchEnvironment({ ...environment, TERM: "xterm-256color", COLORTERM: "truecolor" }, platform);
}

function defaultTitle(provider: ProviderId, cwd: string, hermesProfile?: string | null): string {
  const project = basename(cwd) || cwd;
  if (provider === "terminal") return `Terminal · ${project}`;
  if (provider === "opencode") return `${project} · OpenCode`;
  if (provider === "hermes") {
    return hermesProfile && hermesProfile !== DEFAULT_HERMES_PROFILE
      ? `${project} · Hermes (${hermesProfile})`
      : `${project} · Hermes`;
  }
  if (provider === "qwen") return `${project} · Qwen Code`;
  if (provider === "grok") return `${project} · Grok Build`;
  if (provider === "omp") return `${project} · OMP`;
  if (provider === "pi") return `${project} · Pi`;
  return `${project} · ${provider[0].toUpperCase()}${provider.slice(1)}`;
}

function assertDirectory(cwd: string): void {
  try {
    if (!statSync(cwd).isDirectory()) throw new Error("Not a directory");
  } catch {
    throw new Error(`Project folder does not exist: ${cwd}`);
  }
}

const SESSION_PROVIDERS = new Set<ProviderId>(CANVAS_LAUNCHER_ITEMS);
const SESSION_ROLES = new Set<SessionRole>(["agent", "orchestrator", "subagent"]);

type LaunchModelChoice = { model?: string; effort?: ReasoningEffort };

/** The request's model and effort, checked for its CLI; a refusal names what that CLI takes. */
function launchModelChoice(provider: ProviderId, model: unknown, effort: unknown): LaunchModelChoice {
  if (model === undefined && effort === undefined) return {};
  if (provider === "terminal") throw new Error("A plain terminal has no model.");
  if (model !== undefined) {
    const problem = launchModelProblem(provider, model);
    if (problem) throw new Error(problem);
  }
  if (effort !== undefined) {
    const problem = launchEffortProblem(provider, effort);
    if (problem) throw new Error(problem);
  }
  return {
    ...(model !== undefined ? { model: model as string } : {}),
    ...(effort !== undefined ? { effort: effort as ReasoningEffort } : {})
  };
}

function assertCreateRequest(request: CreateSessionRequest, containment: boolean): void {
  if (!request || !SESSION_PROVIDERS.has(request.provider)) throw new Error("Unknown terminal provider.");
  if (!isLaunchProfile(request.profile)) throw new Error("Unknown launch profile.");
  if (!profileAvailable(request.provider, request.profile, containment) && !(request.provider === "terminal" && request.profile === "yolo")) {
    throw new LaunchRefusal(request.profile === "auto"
      ? `${request.provider} has no auto mode of its own, and CanvasTTY's agent isolation, which its auto needs, is not available here; use the normal profile.`
      : `${request.provider} has no ${request.profile} mode; use the normal profile.`);
  }
  if (request.role === "orchestrator" && request.provider === "terminal") throw new Error("A plain terminal cannot be an orchestrator.");
  if (typeof request.cwd !== "string" || request.cwd.length === 0) throw new Error("Project folder is required.");
  if (!isPoint(request.position)) throw new Error("Session position is invalid.");
  const role = request.role ?? "agent";
  if (!SESSION_ROLES.has(role)) throw new Error("Unknown session role.");
  if (role === "subagent" && typeof request.parentSessionId !== "string") {
    throw new Error("A subagent session requires a parent session.");
  }
  if (request.parentSessionId !== undefined && typeof request.parentSessionId !== "string") {
    throw new Error("Session parent id must be a string.");
  }
}

function isPoint(value: unknown): value is Point {
  return Boolean(
    value
    && typeof value === "object"
    && "x" in value
    && "y" in value
    && Number.isFinite(value.x)
    && Number.isFinite(value.y)
  );
}

function isSessionBounds(value: unknown): value is SessionBounds {
  if (!value || typeof value !== "object" || !("position" in value) || !("size" in value)) return false;
  const size = value.size;
  return isPoint(value.position)
    && Boolean(
      size
      && typeof size === "object"
      && "width" in size
      && "height" in size
      && Number.isFinite(size.width)
      && Number.isFinite(size.height)
    );
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

function publicSessionMetadata(session: ManagedSession): SessionMetadata {
  const metadata = structuredClone(session.metadata);
  if (session.threadId) metadata.threadId = session.threadId;
  else delete metadata.threadId;
  return metadata;
}

function snapshot(session: ManagedSession): SessionSnapshot {
  return {
    ...publicSessionMetadata(session),
    buffer: session.bufferChunks.slice(session.bufferStart).join("")
  };
}

/** The last `chars` characters of the scrollback (all of it when it holds fewer), joined from the end. */
function scrollbackTail(session: ManagedSession, chars: number): string {
  if (chars >= session.bufferLength) return session.bufferChunks.slice(session.bufferStart).join("");
  const parts: string[] = [];
  let needed = chars;
  for (let index = session.bufferChunks.length - 1; index >= session.bufferStart && needed > 0; index--) {
    const chunk = session.bufferChunks[index]!;
    parts.push(chunk.length <= needed ? chunk : chunk.slice(chunk.length - needed));
    needed -= chunk.length;
  }
  return parts.reverse().join("");
}

function appendScrollback(session: ManagedSession, data: string): void {
  session.outputOffset += data.length;
  session.bufferChunks.push(data);
  session.bufferLength += data.length;

  while (session.bufferLength > MAX_SCROLLBACK_CHARS) {
    const first = session.bufferChunks[session.bufferStart];
    if (first === undefined) {
      session.bufferChunks.length = 0;
      session.bufferStart = 0;
      session.bufferLength = 0;
      return;
    }
    const overflow = session.bufferLength - MAX_SCROLLBACK_CHARS;
    if (first.length <= overflow) {
      (session.replayState ??= new TerminalReplayState()).feed(first);
      // Release the dropped chunk now: the slot stays until the array is compacted, the text must not.
      session.bufferChunks[session.bufferStart] = "";
      session.bufferStart += 1;
      session.bufferLength -= first.length;
      continue;
    }
    (session.replayState ??= new TerminalReplayState()).feed(first.slice(0, overflow));
    session.bufferChunks[session.bufferStart] = first.slice(overflow);
    session.bufferLength -= overflow;
  }

  if (session.bufferStart > 256 && session.bufferStart * 2 >= session.bufferChunks.length) {
    session.bufferChunks = session.bufferChunks.slice(session.bufferStart);
    session.bufferStart = 0;
  }
}

/** "The process was killed by signal SIGKILL (9)." from node-pty's signal number. */
function signalExitText(signal: number): string {
  const name = Object.entries(osConstants.signals).find(([, value]) => value === signal)?.[0];
  return `The process was killed by signal ${name ? `${name} (${signal})` : signal}.`;
}
