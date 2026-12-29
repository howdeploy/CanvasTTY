import type { PromptDeliveryReceipt } from "./promptDelivery.ts";
import type {
  AgentProviderId,
  CreateSessionRequest,
  LaunchProfileId,
  SessionMetadata,
  SessionSnapshot
} from "../../shared/contracts.ts";
import { realpathSync } from "node:fs";
import { isAbsolute, resolve } from "node:path";
import { PROVIDER_CAPABILITIES } from "../../shared/contracts.ts";
import { containerChoice } from "../../shared/containerTargets.ts";
import { findAgentSessionPosition, type AgentPlacementCanvas } from "../../shared/sessionPlacement.ts";
import { isLaunchProfile, LAUNCH_PROFILES, PROFILE_RANK, profileAvailable, profileCeiling, type LaunchProfile } from "../../shared/autoMode.ts";
import { isPathInside } from "../../agent-runtime/path-inside.mjs";
import type { TerminalManager } from "./TerminalManager.ts";
import { onDiskPath, otherSpellings } from "./onDiskPath.ts";
import { LaunchRefusal } from "./launchRefusal.ts";
import { terminalFailureDetails } from "./terminalFailureDetails.ts";
import { renderedTerminalText } from "./renderedTerminalText.ts";
import { RESULT_CAPTURE_PROVIDERS } from "./resultCapture.ts";

// Cards one parent may have in total, live or exited (the live limit is the person's setting).
const MAX_CHILDREN_PER_PARENT = 16;
/** Defaults of the person's limits (Settings → Agents). */
export const DEFAULT_DELEGATION_LIMITS: DelegationLimits = { maxDepth: 2, maxSubagents: 8 };

export interface DelegationLimits {
  /** Levels of subagents below a top-level orchestrator (its children are level 1). */
  maxDepth: number;
  /** Live subagents below one top-level orchestrator, all levels together. */
  maxSubagents: number;
}
const MAX_OBSERVE_CHARS = 8_192;
// An exited agent's reason is in its last screen lines (OpenCode: "Error: Unexpected server error" for an unknown model).
const MAX_EXIT_LINES = 20;
/**
 * How much of the scrollback (masked first) the plain-text output is rendered from: several full redraws of a
 * full-screen TUI, and many screens of a line-based CLI, while each call still masks a bounded window.
 */
const MAX_SCREEN_SOURCE_CHARS = 65_536;
/** How far before the window's start a control sequence it cuts may begin (an OSC title or hyperlink included). */
const SEQUENCE_LOOKBACK_CHARS = 4_096;

export interface SpawnAgentRequest {
  parentSessionId: string;
  provider: AgentProviderId;
  cwd: string;
  target?: string;
  profile?: LaunchProfileId;
  title?: string;
  /** Prompt written into the new agent's PTY once its launch has started (after its plugins prepared it). */
  initialPrompt?: string;
  /** Plugin launch options, checked by the launch exactly like the launcher's. */
  launchOptions?: CreateSessionRequest["launchOptions"];
  /** The CLI's --model and reasoning effort for this subagent (checked by the launch for its CLI). */
  model?: string;
  effort?: CreateSessionRequest["effort"];
}

export interface AgentObservation {
  sessionId: string;
  status: SessionSnapshot["status"];
  /** The screen's text as a terminal shows it (no control sequences), masked, capped to its last characters. */
  output: string;
  /** Once the process exited: its exit code and the last lines of its screen as plain text, masked. */
  exitCode?: number | null;
  exitLines?: string;
  delivery?: PromptDeliveryReceipt;
}

/** Why waitFor returned. "done"/"failed": the process exited (exit code 0 or not); "quiet": the provider reports no
 *  status and its screen stopped changing; "closed": its card is gone. */
export type AgentWaitReason = "idle" | "needs_approval" | "done" | "failed" | "quiet" | "closed" | "timeout";

export interface AgentWaitResult {
  delivery?: PromptDeliveryReceipt;
  sessionId: string;
  reason: AgentWaitReason;
  /** The session's status as the wait ended; absent once its card is gone. */
  status?: SessionSnapshot["status"];
  exitCode: number | null;
  waitedMs: number;
  /** The screen's text as a terminal shows it (no control sequences), masked, capped to its last characters. */
  output: string;
  /** Once the process exited: the last lines of its screen as plain text, masked (why it stopped, e.g. a bad model). */
  exitLines?: string;
  /** The final answer of the turn that ended (Codex, OpenCode subagents), masked. */
  answer?: AgentAnswer;
}

export interface AgentWaitTiming {
  /** How often a waiting call reads the session again. */
  checkMs: number;
  /**
   * How long the screen must stay the same before an idle status counts (a CLI may still be drawing its answer), and
   * the longest a needs_approval waits for its prompt to reach the screen.
   */
  settleMs: number;
  /** How long a session without status must show the same screen before it counts as "quiet". */
  quietMs: number;
}

export interface AgentControlOptions {
  placementCanvas?(): AgentPlacementCanvas;
  /** waitFor timing; tests shorten it. */
  waitTiming?: AgentWaitTiming;
  /** The person's delegation limits (Settings → Agents), read at every spawn. */
  limits?: () => DelegationLimits;
  /** CanvasTTY's isolation layer can contain an agent on this computer now (a "contained" auto needs it). */
  containment?: () => boolean;
  /** Headless terminal renderer; tests override it to exercise the fallback path. */
  renderScreen?: typeof renderedTerminalText;
}

/** The longest wait one call may ask for (wait_for_agent's timeoutSeconds maximum). */
export const MAX_AGENT_WAIT_MS = 600_000;
const AGENT_WAIT_TIMING: AgentWaitTiming = { checkMs: 500, settleMs: 1_000, quietMs: 10_000 };

export interface AgentResult {
  delivery?: PromptDeliveryReceipt;
  sessionId: string;
  state: "running" | "done" | "failed";
  /** The session's status (idle once its turn ended; state stays "running" while the CLI is open). */
  status: SessionSnapshot["status"];
  exitCode: number | null;
  /** The screen's text as a terminal shows it (no control sequences), masked, capped to its last characters. */
  output: string;
  /** Once the process exited: the last lines of its screen as plain text, masked. */
  exitLines?: string;
  /** The last turn's final answer as the agent reported it (Codex, OpenCode subagents), masked; absent otherwise. */
  answer?: AgentAnswer;
}

export interface AgentAnswer {
  text: string;
  /** Only the end of a longer answer was kept. */
  truncated: boolean;
}

/** The agent's launch did not start, so text meant for it was dropped (never queued for a later launch). */
export class PromptNotDeliveredError extends Error {
  readonly sessionId: string;

  constructor(sessionId: string, message: string) {
    super(message);
    this.name = "PromptNotDeliveredError";
    this.sessionId = sessionId;
  }
}

export class AgentControlService {
  private readonly terminals: TerminalManager;
  private readonly options: AgentControlOptions;
  /**
   * The approval request (TerminalManager.approvalRequest) wait_for_agent last returned needs_approval for, per
   * subagent. While the card still shows that same request, the next wait waits for the person's answer instead of
   * returning it again; a new request, even one with no status change in between, is returned at once.
   */
  private readonly reportedApprovals = new Map<string, number | undefined>();

  constructor(terminals: TerminalManager, options: AgentControlOptions = {}) {
    this.terminals = terminals;
    this.options = options;
  }

  /**
   * Creates the subagent card. With an initial prompt it resolves only once the prompt reached the agent's PTY
   * (after an asynchronous launch has started) and rejects with PromptNotDeliveredError when that launch did not
   * start; the card stays, so the caller can inspect or cancel it.
   */
  spawn(request: SpawnAgentRequest, signal?: AbortSignal): Promise<SessionMetadata> {
    if (!request || typeof request.parentSessionId !== "string") {
      throw new Error("A parent session id is required.");
    }
    const parent = this.requireSession(request.parentSessionId);
    const capabilities = PROVIDER_CAPABILITIES[request.provider];
    if (!capabilities) throw new Error("Unknown agent provider.");
    if (!capabilities.send) throw new Error(`${request.provider} cannot receive prompts.`);

    const children = this.children(parent.id);
    if (children.length >= MAX_CHILDREN_PER_PARENT) {
      throw new DelegationRefusal(`Session ${parent.id} already has ${MAX_CHILDREN_PER_PARENT} subagent cards; cancel_agent the finished ones first.`);
    }
    const lineage = this.lineage(parent.id);
    const root = lineage.at(-1)!;
    // What the request asks for first (its folder, its profile), then the person's limits.
    const cwd = subagentFolder(root.cwd, parent.cwd, request.cwd);
    if ("error" in cwd) throw new DelegationRefusal(cwd.error);
    const profile = subagentProfile(parent.profile, request.provider,
      request.profile ?? (request.target !== undefined ? "normal" : undefined), this.containment());
    if ("error" in profile) throw new DelegationRefusal(profile.error);
    const limits = this.limits();
    // The parent is at level lineage.length - 1 below its top-level agent; the new card one further down.
    if (lineage.length > limits.maxDepth) {
      throw new DelegationRefusal(`Subagents may nest at most ${limits.maxDepth} level${limits.maxDepth === 1 ? "" : "s"} deep below the agent the person started; this one would be level ${lineage.length}. The person sets this limit in Settings → Agents.`);
    }
    const live = this.descendants(root.id).filter((session) => session.exitCode === null).length;
    if (live >= limits.maxSubagents) {
      throw new DelegationRefusal(`This orchestration already runs ${live} live subagent${live === 1 ? "" : "s"}, its limit (Settings → Agents, set by the person). Wait for one to finish or cancel_agent one first.`);
    }
    // A call cancelled before its agent starts launches nothing.
    if (signal?.aborted) return Promise.reject(spawnCanceled());
    const created = this.terminals.create({
      provider: request.provider,
      cwd: cwd.cwd,
      profile: profile.profile,
      position: findAgentSessionPosition(this.terminals.listMetadata(), parent.id, this.options.placementCanvas?.()),
      ...(request.title !== undefined ? { title: request.title } : {}),
      role: "subagent",
      parentSessionId: parent.id,
      ...(request.target !== undefined ? { environment: containerChoice(request.target) } : {}),
      ...(request.launchOptions !== undefined ? { launchOptions: request.launchOptions } : {}),
      ...(request.model !== undefined ? { model: request.model } : {}),
      ...(request.effort !== undefined ? { effort: request.effort } : {})
    }, { ...(request.target === undefined && RESULT_CAPTURE_PROVIDERS.has(request.provider) ? { captureResult: true } : {}), origin: "subagent" });
    if (request.initialPrompt === undefined || request.initialPrompt.length === 0) return Promise.resolve(created);
    return this.deliver(created.id, request.initialPrompt, true, "prompt", signal)
      .then(() => this.terminals.getMetadata(created.id) ?? created, (error: unknown) => {
        // Cancelled while it started: nobody receives its id, so the card is closed instead of left running.
        if (!signal?.aborted) throw error;
        try { this.terminals.dispose(created.id); } catch { /* it already ended */ }
        throw spawnCanceled();
      });
  }

  /** The profile a subagent of this parent gets for this request (what spawn will use), or why it gets none. */
  profileFor(parentSessionId: string, provider: AgentProviderId, requested?: unknown): { profile: LaunchProfile; inherited: boolean } | { error: string } {
    return subagentProfile(this.requireSession(parentSessionId).profile, provider, requested, this.containment());
  }

  /** Reports partial pastes separately from submission and native acceptance. */
  send(sessionId: string, text: string, submit = true, signal?: AbortSignal): Promise<PromptDeliveryReceipt | undefined> {
    const session = this.requireSession(sessionId);
    if (session.provider === "terminal") throw new Error("Plain terminals are not agents.");
    const capabilities = PROVIDER_CAPABILITIES[session.provider as AgentProviderId];
    if (!capabilities.send) throw new Error(`${session.provider} cannot receive prompts.`);
    if (typeof text !== "string" || text.length === 0) throw new Error("Prompt text is required.");
    if (session.exitCode !== null) throw new Error("Agent session has already exited.");
    // The card shows a prompt only the person may answer (OpenCode's own shell prompt, for example): text typed into
    // it now, or the Enter after it, would answer that prompt on the person's behalf.
    if (session.status === "needs_approval") throw new DelegationRefusal(APPROVAL_REFUSAL);
    return this.deliver(sessionId, text, submit, "text", signal);
  }

  delivery(sessionId: string): PromptDeliveryReceipt | undefined {
    return this.terminals.lastPromptDelivery(sessionId);
  }

  status(sessionId: string): SessionMetadata {
    return this.requireSession(sessionId);
  }

  children(parentSessionId: string): SessionMetadata[] {
    this.requireSession(parentSessionId);
    return this.terminals.listMetadata()
      .filter((session) => session.parentSessionId === parentSessionId)
      .sort((a, b) => a.startedAt - b.startedAt);
  }

  /** The session, its parent, and so on up to the agent the person started (last). */
  lineage(sessionId: string): SessionMetadata[] {
    const byId = new Map(this.terminals.listMetadata().map((session) => [session.id, session]));
    const chain: SessionMetadata[] = [];
    for (let current = byId.get(sessionId); current && chain.length < 64; current = current.parentSessionId ? byId.get(current.parentSessionId) : undefined) {
      if (chain.includes(current)) break;
      chain.push(current);
    }
    if (chain.length === 0) throw new Error("Terminal session does not exist.");
    return chain;
  }

  /** Every card below this one, at any depth. */
  descendants(sessionId: string): SessionMetadata[] {
    const all = this.terminals.listMetadata();
    const found: SessionMetadata[] = [];
    const queue = [sessionId];
    const seen = new Set(queue);
    while (queue.length > 0) {
      const id = queue.shift()!;
      for (const session of all) {
        if (session.parentSessionId !== id || seen.has(session.id)) continue;
        seen.add(session.id);
        found.push(session);
        queue.push(session.id);
      }
    }
    return found;
  }

  private limits(): DelegationLimits {
    try {
      const limits = this.options.limits?.();
      if (limits && Number.isInteger(limits.maxDepth) && Number.isInteger(limits.maxSubagents)) return limits;
    } catch { /* the defaults */ }
    return DEFAULT_DELEGATION_LIMITS;
  }

  private containment(): boolean {
    try { return this.options.containment?.() === true; } catch { return false; }
  }

  /** True when sessionId is parentSessionId itself or any of its descendants. */
  isInSubtree(parentSessionId: string, sessionId: string): boolean {
    if (typeof parentSessionId !== "string" || typeof sessionId !== "string") return false;
    const snapshots = new Map(this.terminals.listMetadata().map((session) => [session.id, session]));
    let current: string | undefined = sessionId;
    const seen = new Set<string>();
    while (current !== undefined) {
      if (current === parentSessionId) return true;
      if (seen.has(current)) return false;
      seen.add(current);
      current = snapshots.get(current)?.parentSessionId;
    }
    return false;
  }

  async observe(sessionId: string, maxChars = MAX_OBSERVE_CHARS): Promise<AgentObservation> {
    const session = this.observableSession(sessionId);
    const buffer = this.terminals.readBuffer(sessionId).buffer;
    const exitLines = session.exitCode === null ? null : await this.screenExitLines(sessionId, buffer);
    const delivery = this.delivery(sessionId);
    return {
      sessionId: session.id,
      status: session.status,
      ...(delivery ? { delivery } : {}),
      output: await this.screenText(sessionId, buffer, maxChars),
      ...(session.exitCode === null ? {} : { exitCode: session.exitCode }),
      ...(exitLines ? { exitLines } : {})
    };
  }

  private observableSession(sessionId: string): SessionMetadata {
    const session = this.requireSession(sessionId);
    if (session.provider === "terminal") throw new Error("Plain terminals are not agents.");
    const capabilities = PROVIDER_CAPABILITIES[session.provider as AgentProviderId];
    if (!capabilities.observe) throw new Error(`${session.provider} cannot be observed.`);
    return session;
  }

  async result(sessionId: string): Promise<AgentResult> {
    const session = this.requireSession(sessionId);
    if (session.provider === "terminal") throw new Error("Plain terminals are not agents.");
    const capabilities = PROVIDER_CAPABILITIES[session.provider as AgentProviderId];
    const delivery = this.delivery(sessionId);
    if (capabilities.result === "none") {
      return { sessionId: session.id, state: "running", status: session.status, exitCode: session.exitCode, output: "",
        ...(delivery ? { delivery } : {}) };
    }
    const answer = this.answer(sessionId);
    const buffer = capabilities.result === "terminal"
      ? this.terminals.readBuffer(sessionId).buffer
      : "";
    const exitLines = session.exitCode === null ? null : await this.screenExitLines(sessionId, buffer);
    return {
      sessionId: session.id,
      state: session.exitCode === null
        ? "running"
        : session.exitCode === 0 ? "done" : "failed",
      status: session.status,
      exitCode: session.exitCode,
      ...(delivery ? { delivery } : {}),
      output: buffer ? await this.screenText(sessionId, buffer, MAX_OBSERVE_CHARS) : "",
      ...(exitLines ? { exitLines } : {}),
      ...(answer ? { answer } : {})
    };
  }

  /**
   * Waits until the agent is at rest (idle, needs_approval, exited, or quiet when it reports no status), its card
   * closed, or the timeout passed. Only reads metadata and the output offset while it waits; the tail is read and
   * masked once, as it returns. Rejects with an AbortError once `signal` aborts.
   */
  async waitFor(sessionId: string, request: { timeoutMs: number; signal?: AbortSignal }): Promise<AgentWaitResult> {
    const { signal } = request;
    signal?.throwIfAborted();
    const first = this.requireSession(sessionId);
    if (first.provider === "terminal") throw new Error("Plain terminals are not agents.");
    if (typeof request.timeoutMs !== "number" || !Number.isFinite(request.timeoutMs)) throw new Error("A wait timeout is required.");
    const timing = this.options.waitTiming ?? AGENT_WAIT_TIMING;
    const timeoutMs = Math.min(MAX_AGENT_WAIT_MS, Math.max(0, request.timeoutMs));
    const started = Date.now();
    const answer = async (session: SessionMetadata | null, reason: AgentWaitReason): Promise<AgentWaitResult> => {
      const waitedMs = Date.now() - started;
      if (reason === "needs_approval") this.reportedApprovals.set(sessionId, this.approvalRequest(sessionId));
      else if (session?.status !== "needs_approval") this.reportedApprovals.delete(sessionId);
      if (!session) return { sessionId, reason, exitCode: null, waitedMs, output: "" };
      let observation: AgentObservation | null = null;
      try { observation = await this.observe(sessionId); } catch { observation = null; }
      const answer = reason === "timeout" || reason === "needs_approval" ? null : this.answer(sessionId);
      return { sessionId, reason, status: session.status, exitCode: session.exitCode, waitedMs, output: observation?.output ?? "",
        ...(observation?.delivery ? { delivery: observation.delivery } : {}),
        ...(observation?.exitLines ? { exitLines: observation.exitLines } : {}), ...(answer ? { answer } : {}) };
    };
    let offset = this.outputOffset(sessionId);
    let changedAt = started;
    for (;;) {
      const session = this.terminals.getMetadata(sessionId);
      if (!session) return answer(null, "closed");
      const now = Date.now();
      const current = this.outputOffset(sessionId);
      const stillWriting = current !== offset;
      if (stillWriting) { offset = current; changedAt = now; }
      const quietFor = now - changedAt;
      if (session.exitCode !== null) return answer(session, session.exitCode === 0 ? "done" : "failed");
      // A request a wait already returned (the card shows no newer one) is the person's to answer: wait for it.
      const reported = this.reportedApprovals.has(sessionId) && this.reportedApprovals.get(sessionId) === this.approvalRequest(sessionId);
      if (session.status === "needs_approval" && !reported && this.approvalOnScreen(sessionId, current, stillWriting, now, timing)) {
        return answer(session, "needs_approval");
      }
      if (session.status !== "needs_approval") this.reportedApprovals.delete(sessionId);
      // After a prompt, an idle that no turn followed (the CLI's startup idle, or one reported before the turn began)
      // is not the answer: only an idle after a turn that started since that prompt is. A CLI that never reports its
      // turns still ends as "quiet" once its screen stops changing.
      const progress = this.turnProgress(sessionId);
      const awaitingTurn = progress !== null && progress.promptSent && !progress.turnStartedSincePrompt;
      if (!awaitingTurn && (session.status === "idle" || session.status === "done" || session.status === "failed") && quietFor >= timing.settleMs) {
        return answer(session, session.status);
      }
      if ((session.status === "unavailable" || awaitingTurn) && quietFor >= timing.quietMs) return answer(session, "quiet");
      const waited = now - started;
      if (waited >= timeoutMs) return answer(session, "timeout");
      await pause(Math.min(timing.checkMs, timeoutMs - waited), signal);
    }
  }

  cancel(sessionId: string): void {
    this.requireSession(sessionId);
    this.terminals.dispose(sessionId);
  }

  /** Ordered delivery bound to this launch, with partial writes and native evidence reported separately. */
  private async deliver(sessionId: string, text: string, submit: boolean, what: "prompt" | "text", signal?: AbortSignal): Promise<PromptDeliveryReceipt | undefined> {
    const delivery = await this.terminals.deliverPrompt(sessionId, text, submit, signal);
    if (!delivery.delivered) {
      throw new PromptNotDeliveredError(sessionId, `The ${what} for agent ${sessionId} was not delivered: ${delivery.reason}`);
    }
    return delivery.receipt;
  }

  /**
   * The last lines of the screen, rendered like `output` (a TUI that redraws only the cells that changed would
   * otherwise read as its redraws joined together) from the same window as `output` (a line drawn early and never
   * redrawn, such as the model's status line, is still on the screen), masked before it is cut and again after.
   */
  private async screenExitLines(sessionId: string, buffer: string): Promise<string | null> {
    const render = this.options.renderScreen ?? renderedTerminalText;
    const source = this.screenSource(buffer);
    let screen: string;
    try {
      screen = this.redactTail(await render(source, this.geometry(sessionId)), MAX_SCREEN_SOURCE_CHARS);
    } catch {
      screen = source;
    }
    const text = terminalFailureDetails(screen, (value) => this.redactTail(value, MAX_SCREEN_SOURCE_CHARS));
    if (!text) return null;
    return text.split("\n").slice(-MAX_EXIT_LINES).join("\n");
  }

  /**
   * The text the agent's terminal shows, as plain text: a TUI's redraws (cursor moves, erases, colors) rendered by a
   * headless terminal instead of returned as escape sequences. Masked twice: the scrollback before it is rendered
   * (a held value the TUI wrote whole is gone before any redraw can split it), and the rendered text before its
   * last `maxChars` are cut (a value the screen shows across wrapped rows or box sides). Should the rendering fail,
   * the masked raw tail is returned as before.
   */
  private async screenText(sessionId: string, buffer: string, maxChars: number): Promise<string> {
    const render = this.options.renderScreen ?? renderedTerminalText;
    const source = this.screenSource(buffer);
    try {
      return this.redactTail(await render(source, this.geometry(sessionId)), maxChars);
    } catch {
      return this.redactTail(buffer, maxChars);
    }
  }

  /**
   * The masked window the screen is rendered from: the last MAX_SCREEN_SOURCE_CHARS, masked with a little of what
   * precedes them so a control sequence the window's start cuts is included whole.
   */
  private screenSource(buffer: string): string {
    if (buffer.length <= MAX_SCREEN_SOURCE_CHARS) return this.redactTail(buffer, MAX_SCREEN_SOURCE_CHARS);
    const masked = this.redactTail(buffer, MAX_SCREEN_SOURCE_CHARS + SEQUENCE_LOOKBACK_CHARS);
    return masked.slice(windowStart(masked, Math.max(0, masked.length - MAX_SCREEN_SOURCE_CHARS)));
  }

  private geometry(sessionId: string): { cols: number; rows: number } | null {
    try { return typeof this.terminals.geometry === "function" ? this.terminals.geometry(sessionId) : null; } catch { return null; }
  }

  /** Plugin launch secrets never reach another agent through observed output: the tail as masking the whole text leaves it. */
  private redactTail(text: string, maxChars: number): string {
    if (typeof this.terminals.redactSecretsTail === "function") return this.terminals.redactSecretsTail(text, maxChars);
    return tail(typeof this.terminals.redactSecrets === "function" ? this.terminals.redactSecrets(text) : text, maxChars);
  }

  /**
   * Whether the current approval request's prompt can be read: the screen has changed since the request was counted
   * and did not change in the last check. A request signal can come before its prompt is drawn (OpenCode's
   * permission.asked); one whose prompt was drawn first, or never is, counts as shown once settleMs passed.
   */
  private approvalOnScreen(sessionId: string, current: number, stillWriting: boolean, now: number, timing: AgentWaitTiming): boolean {
    let prompt: { outputOffset: number; at: number } | null = null;
    try { prompt = typeof this.terminals.approvalPrompt === "function" ? this.terminals.approvalPrompt(sessionId) : null; } catch { prompt = null; }
    if (!prompt) return true;
    return (current > prompt.outputOffset && !stillWriting) || now - prompt.at >= timing.settleMs;
  }

  /** The card's current approval request (TerminalManager.approvalRequest); undefined when the manager has none. */
  private approvalRequest(sessionId: string): number | undefined {
    try { return typeof this.terminals.approvalRequest === "function" ? this.terminals.approvalRequest(sessionId) ?? undefined : undefined; }
    catch { return undefined; }
  }

  private turnProgress(sessionId: string): { promptSent: boolean; turnStartedSincePrompt: boolean } | null {
    try { return typeof this.terminals.turnProgress === "function" ? this.terminals.turnProgress(sessionId) : null; } catch { return null; }
  }

  private answer(sessionId: string): AgentAnswer | null {
    try {
      const answer = typeof this.terminals.answer === "function" ? this.terminals.answer(sessionId) : null;
      return answer ? { text: answer.text, truncated: answer.truncated } : null;
    } catch { return null; }
  }

  /** How much output the session produced so far; changes whenever its screen does. */
  private outputOffset(sessionId: string): number {
    try {
      if (typeof this.terminals.outputOffset === "function") return this.terminals.outputOffset(sessionId) ?? -1;
      return this.terminals.readBuffer(sessionId).outputOffset;
    } catch { return -1; }
  }

  /** A lookup by id: metadata only, so no other session's scrollback is copied. */
  private requireSession(sessionId: string): SessionMetadata {
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      throw new Error("A session id is required.");
    }
    const session = this.terminals.getMetadata(sessionId);
    if (!session) throw new Error("Terminal session does not exist.");
    return session;
  }
}

/** send_to_agent while the subagent's card waits for the person (needs_approval). */
export const APPROVAL_REFUSAL = "This subagent is waiting for the person to answer a prompt in its card (needs_approval); "
  + "only the person may answer it, so nothing was sent. Tell the person what it asks (wait_for_agent's output shows it), "
  + "then call wait_for_agent again: it waits for their answer.";

/** A delegation rule refused the request; the text says why, for the orchestrator to adapt instead of retrying. */
export class DelegationRefusal extends LaunchRefusal {
  constructor(message: string) {
    super(message);
    this.name = "DelegationRefusal";
  }
}

/**
 * The launch profile of a subagent: never above its orchestrator's PROFILE_RANK,
 * never YOLO. Asked for: that profile, when its CLI has it and it is not above the orchestrator's. Not asked for: the
 * orchestrator's, or the next lower one its CLI has, so a person who runs the orchestrator in auto is not asked about
 * every step of its subagents. `containment`: CanvasTTY's isolation layer runs here (a CLI without an auto mode of its
 * own gets auto only inside it).
 */
export function subagentProfile(
  parent: LaunchProfile,
  provider: AgentProviderId,
  requested?: unknown,
  containment = false
): { profile: LaunchProfile; inherited: boolean } | { error: string } {
  const ceiling = profileCeiling(parent);
  if (requested !== undefined) {
    if (requested === "yolo") {
      return { error: "YOLO (bypass) is never given to a subagent. Use profile auto or a lower one; the person alone launches agents in YOLO." };
    }
    if (!isLaunchProfile(requested)) return { error: `profile must be one of: ${LAUNCH_PROFILES.filter((profile) => profile !== "yolo").join(", ")}.` };
    if (PROFILE_RANK[requested] > PROFILE_RANK[ceiling]) {
      return { error: `This orchestrator runs in the ${parent} profile, so its subagents get at most ${ceiling}; ${requested} would give a subagent more than its orchestrator. Only the person can launch an agent with more.` };
    }
    if (!profileAvailable(provider, requested, containment)) {
      return { error: requested === "auto"
        ? `${provider} has no auto mode of its own, and CanvasTTY's agent isolation is not available here to contain it; use profile normal.`
        : `${provider} has no ${requested} mode; call list_providers for the profiles it takes.` };
    }
    return { profile: requested, inherited: false };
  }
  const order: LaunchProfile[] = [ceiling, "auto", "acceptEdits", "normal", "ask", "askCached", "dontAsk", "autonomous", "plan", "readOnly"];
  const profile = order.find((candidate) => PROFILE_RANK[candidate] <= PROFILE_RANK[ceiling] && profileAvailable(provider, candidate, containment));
  if (!profile) return { error: `${provider} has no available profile at or below ${ceiling}; choose another provider.` };
  return { profile, inherited: true };
}

/**
 * Where a subagent may work: its orchestrator's project folder (the folder the person chose for the agent it
 * descends from) or a folder inside it, compared as real paths in the spelling the disk uses (NFC and NFD name the
 * same folder on macOS). A relative folder is taken from the orchestrator's own folder.
 */
export function subagentFolder(projectRoot: string, parentCwd: string, requested: unknown): { cwd: string } | { error: string } {
  if (typeof requested !== "string" || requested.trim().length === 0) return { error: "cwd is required: a folder inside this project." };
  const wanted = onDiskPath(isAbsolute(requested) ? requested : resolve(parentCwd, requested));
  const real = (path: string): string | null => {
    for (const spelling of [path, ...otherSpellings(path)]) {
      try { return realpathSync.native(spelling); } catch { /* the next spelling */ }
    }
    return null;
  };
  const root = real(onDiskPath(projectRoot));
  const folder = real(wanted);
  if (!folder) return { error: `The folder ${requested} does not exist. A subagent works in this project's folder (${projectRoot}) or a folder inside it.` };
  if (!root || !(isPathInside(root, folder) || isPathInside(root.normalize("NFC"), folder.normalize("NFC")))) {
    return { error: `A subagent works only inside this project's folder (${projectRoot}); ${requested} is outside it. Only the person can start an agent in another folder.` };
  }
  return { cwd: folder };
}

/** Sleeps, or rejects with an AbortError as soon as `signal` aborts. */
function pause(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) { reject(abortError()); return; }
    const onAbort = (): void => { clearTimeout(timer); reject(abortError()); };
    const timer = setTimeout(() => { signal?.removeEventListener("abort", onAbort); resolve(); }, Math.max(0, ms));
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

function abortError(): Error {
  const error = new Error("The wait was canceled.");
  error.name = "AbortError";
  return error;
}

function tail(text: string, maxChars: number): string {
  if (text.length <= maxChars) return text;
  return text.slice(text.length - maxChars);
}

/**
 * Where a window cut at `cut` from the end of a terminal stream should start: at `cut`, unless an escape sequence
 * begun before it is still open there (its rest, such as `18;9H` or `m`, a terminal would print as text); then at
 * that sequence's escape, so the terminal reads it whole. Ordinary text at the cut is kept. Only the last escape
 * before the cut can still be open.
 */
function windowStart(text: string, cut: number): number {
  const escape = text.lastIndexOf("\u001b", cut - 1);
  if (escape < 0) return cut;
  return sequenceEnd(text, escape) > cut ? escape : cut;
}

/** The index just after the escape sequence starting at `start` (text.length when it is still unterminated). */
function sequenceEnd(text: string, start: number): number {
  const kind = text[start + 1];
  if (kind === undefined) return text.length;
  if (kind === "[") {
    for (let index = start + 2; index < text.length; index++) {
      const code = text.charCodeAt(index);
      if (code >= 0x40 && code <= 0x7e) return index + 1;
      if (code === 0x1b || code === 0x18 || code === 0x1a) return index;
    }
    return text.length;
  }
  if ("]PX^_".includes(kind)) {
    // OSC, DCS, SOS, PM, APC: a string ended by BEL (OSC) or ST (ESC \\).
    for (let index = start + 2; index < text.length; index++) {
      const code = text.charCodeAt(index);
      if (code === 0x07 && kind === "]") return index + 1;
      if (code === 0x1b) return text[index + 1] === "\\" ? index + 2 : index;
      if (code === 0x18 || code === 0x1a) return index;
    }
    return text.length;
  }
  // ESC, its intermediates (0x20-0x2f), then one final character.
  let index = start + 1;
  while (index < text.length && text.charCodeAt(index) >= 0x20 && text.charCodeAt(index) <= 0x2f) index++;
  return Math.min(index + 1, text.length);
}

function spawnCanceled(): Error {
  return new DOMException("The spawn was canceled before its agent started.", "AbortError");
}
