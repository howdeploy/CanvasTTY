import { canonicalStringify } from "./tool-catalog.mjs";

export const ORCHESTRATION_MCP_SERVER_NAME = "canvastty_agents";
export const MAX_ORCHESTRATION_PAYLOAD_BYTES = 128 * 1024;

const string = (options = {}) => ({ type: "string", ...options });
const boolean = () => ({ type: "boolean" });
const integer = (options = {}) => ({ type: "integer", ...options });
const object = (properties, required = []) => ({
  type: "object",
  properties,
  required,
  additionalProperties: false
});

const sessionId = string({ minLength: 1, maxLength: 128 });
// Plugin launch options, `{ "<pluginId>": { "<field>": value } }`, as a plugin tool hands them out; the launch
// checks them against each plugin's declared fields exactly like the launcher's.
const MAX_LAUNCH_OPTIONS_BYTES = 16 * 1024;
const launchOptions = {
  type: "object",
  maxProperties: 16,
  additionalProperties: { type: "object" }
};
const prompt = string({ minLength: 1, maxLength: 65_536 });
/** Every provider id spawn_agent accepts, in launcher order: src/shared/providerCatalog.ts without "terminal"
 *  (a test keeps the two equal; this file ships as is and cannot import TypeScript). */
export const AGENT_PROVIDER_IDS = Object.freeze([
  "codex", "claude", "qwen", "kimi", "opencode", "hermes", "grok", "omp", "pi", "cursor", "minimax", "devin", "antigravity"
]);
/** wait_for_agent: the longest wait one call may ask for, and the wait without timeoutSeconds (some MCP clients
 *  end a tool call after 60 seconds). */
export const MAX_AGENT_WAIT_SECONDS = 600;
export const DEFAULT_AGENT_WAIT_SECONDS = 55;
/** The longest one wait_for_agent call waits for an orchestrator whose MCP client ends a tool call after about 60
 *  seconds (Codex's default tool_timeout_sec, OpenCode): every orchestrator but Claude Code, whose client waits far
 *  longer. The call then returns "timeout" with the subagent's output instead of failing in its client. */
export const CLIENT_SAFE_AGENT_WAIT_SECONDS = 50;
/** spawn_agent.effort: every level some CLI takes (src/shared/launchModel.ts REASONING_EFFORTS; a test keeps them equal). */
export const REASONING_EFFORT_IDS = Object.freeze(["minimal", "low", "medium", "high", "xhigh", "max", "ultra", "persistent"]);
const provider = string({ minLength: 1, maxLength: 32, enum: [...AGENT_PROVIDER_IDS] });

/** The refusal for a provider id CanvasTTY does not know; names list_providers. */
export function unknownProviderMessage(value) {
  const shown = typeof value === "string" ? JSON.stringify(value.slice(0, 32)) : "that value";
  return `Unknown provider ${shown}. Call list_providers to see which providers this CanvasTTY can launch; provider must be one of: ${AGENT_PROVIDER_IDS.join(", ")}.`;
}
const title = string({ minLength: 1, maxLength: 80 });

function tool(name, description, properties = {}, required = []) {
  return {
    name,
    description,
    inputSchema: object(properties, required)
  };
}

export const ORCHESTRATION_TOOL_DEFINITIONS = Object.freeze([
  tool(
    "list_providers",
    "List local providers and live OpenShell sandboxes. Call this first. openShell.sandboxes contains names and states, independent of saved containerTargets and local CLI installation. For OpenShell use spawn_agent with sandbox, not a local CLI. Providers report id, name, installed (local CLI), available, containerTargets (approved target ids), signIn, subagent and orchestrator support and plugin options. When available, model.known lists exact local model ids and model.effortsByModel lists supported reasoning levels for each id. Never search the filesystem, PATH or config folders for agent CLIs or their settings."
  ),
  tool(
    "spawn_agent",
    `Launch another provider's agent as a CanvasTTY subagent of this session and optionally deliver a first prompt. Returns the new session id. Pass sandbox with a live OpenShell name or auto to use workspace defaults without a saved profile. Use target alone for an approved container profile. For a local launch, cwd must be absolute and provider must be an id from list_providers (known ids: ${AGENT_PROVIDER_IDS.join(", ")}); call list_providers first to see which are installed and signed in. Give each subagent one self-contained part of the task. If the person names a model, pass it as model in the format list_providers gives for that provider (OpenCode: provider/model); effort sets the reasoning effort where that CLI has one (list_providers shows its efforts). An unsupported model or effort is refused with the reason. Container profiles use normal mode. A local subagent without an explicit profile inherits this session's profile, or a supported profile no higher than it; if none exists the launch is refused. The ceiling is plan/readOnly < normal/ask/askCached < acceptEdits/dontAsk < auto/autonomous; subagents never get YOLO. Only request profiles listed for that provider. normal retains CLI configuration; ask explicitly selects native approvals; askCached is OMP's approval cache; dontAsk refuses actions needing approval rather than bypassing them; readOnly is Cursor Ask; autonomous is Devin's own sandbox mode. auto uses supervised automation or, for CLIs without it, bypass only inside CanvasTTY isolation. CanvasTTY isolation and base protection apply when enabled in Settings. The answer says the profile it got. cwd must be this project's folder or a folder inside it. launchOptions passes plugin launch options exactly as a plugin tool gives them (for example the account a plugin picked), for plugins that allow an orchestrator to choose them. Refusals say why (a limit the person set, a folder outside the project, a profile above this session's): change the request instead of retrying it. Then call wait_for_agent and get_agent_result.`,
    {
      provider,
      cwd: string({ minLength: 1, maxLength: 4_096 }),
      target: string({ minLength: 1, maxLength: 32, description: "An approved OpenShell or Podman id from containerTargets. Supplies provider, cwd and normal mode. Explicit values must match." }),
      sandbox: string({ minLength: 1, maxLength: 128, description: "Live OpenShell sandbox name from list_providers or auto to select by project and readiness. No saved target needed. Omit provider and cwd to use workspace defaults. A launch may start the configured gateway and stopped sandbox. Never combine with target." }),
      prompt,
      title,
      profile: string({ enum: ["auto", "normal", "ask", "askCached", "acceptEdits", "dontAsk", "autonomous", "plan", "readOnly"] }),
      model: string({ minLength: 1, maxLength: 200, description: "Use the exact id in model.known from list_providers. Omit for the CLI default." }),
      effort: string({ enum: [...REASONING_EFFORT_IDS], description: "Check model.effortsByModel for the chosen id when available. Omit for the CLI default." }),
      launchOptions
    }
  ),
  tool(
    "send_to_agent",
    "Write a prompt into one of this session's subagents. sent: true confirms a PTY write. Inspect delivery.stage (pasted or submitted), delivery.acceptance (confirmed or unconfirmed), and delivery.reason; a partial paste must not be resent blindly. Codex, Claude and Kimi receive a separate submit key only after the paste appears in their input field. Use wait_for_agent and inspect its answer or screen to confirm progress; never retry Enter blindly. Plain terminal sessions are not agents. Refused while the subagent is needs_approval: that prompt is the person's to answer.",
    { sessionId, prompt, submit: boolean() },
    ["sessionId", "prompt"]
  ),
  tool(
    "observe_agent",
    "Read the status of one of this session's subagents and the end of its screen as masked plain text (once its process exited, also exitLines).",
    { sessionId, maxChars: integer({ minimum: 256, maximum: 8_192 }) },
    ["sessionId"]
  ),
  tool(
    "wait_for_agent",
    `Wait until one of this session's subagents stops working, instead of polling observe_agent or get_agent_result; nothing is sent to it while it waits. Returns reason "idle" (the turn that answers your latest prompt ended and it waits for input; an idle before that turn started does not count), "needs_approval" (its card shows a prompt only the person may answer, such as a shell command it wants to run, shown in output; never answer it yourself: tell the person what it asks, then call wait_for_agent again, which waits for their answer instead of returning the same prompt again), "done" or "failed" (its process exited), "quiet" (it reports no status or no turn start and its screen stopped changing, so judge from output), "closed" (its card was closed) or "timeout" after timeoutSeconds (default ${DEFAULT_AGENT_WAIT_SECONDS}, at most ${MAX_AGENT_WAIT_SECONDS}; unless this session is Claude Code, a call returns after at most ${CLIENT_SAFE_AGENT_WAIT_SECONDS} seconds, before its MCP client would end the call), with status, exitCode, waitedMs, the end of its screen as masked plain text as output, and answer (the final reply of the turn that ended, for Codex and OpenCode subagents); when the subagent's process exited (for example at once, on a model its CLI does not know), exitLines holds the last lines of its screen as plain text, which say why. A timeout means it is still running: read output as its progress and call wait_for_agent again. Then read get_agent_result.`,
    { sessionId, timeoutSeconds: integer({ minimum: 1, maximum: MAX_AGENT_WAIT_SECONDS }) },
    ["sessionId"]
  ),
  tool(
    "get_agent_result",
    "Get one of this session's subagents' result: answer (its last turn's final reply as the agent reported it, for Codex and OpenCode subagents; truncated:true when only the end was kept), status (idle once its turn ended), the exit state (running | done | failed; an interactive CLI stays running after a task) and the end of its screen as masked plain text as output (what the terminal shows, without control sequences). Prefer answer.",
    { sessionId },
    ["sessionId"]
  ),
  tool(
    "cancel_agent",
    "Dispose one of this session's subagents, terminating its process.",
    { sessionId }
  ),
  tool(
    "list_agents",
    "List this session's subagents with provider, status, and title."
  )
]);

export const ORCHESTRATION_TOOL_NAMES = Object.freeze(ORCHESTRATION_TOOL_DEFINITIONS.map((definition) => definition.name));
const ORCHESTRATION_TOOL_SET = new Set(ORCHESTRATION_TOOL_NAMES);

export function isApprovedOrchestrationTool(value) {
  return typeof value === "string" && ORCHESTRATION_TOOL_SET.has(value);
}

// Plugin tools (EP-6) are listed by the host per session as `<pluginId>__<name>`, with the plugin id's dots
// written as `_` (Anthropic and OpenAI tool names allow only [a-zA-Z0-9_-], at most 64 characters). Plugin ids
// never contain `_`, so the first `__` separates the two parts. The host checks the arguments against the schema.
export const MAX_PLUGIN_TOOL_NAME_LENGTH = 64;
const PLUGIN_TOOL_NAME = /^[a-z0-9](?:[a-z0-9_-]*[a-z0-9])?__[a-z][a-z0-9_]*$/;

export function isPluginOrchestrationTool(value) {
  return typeof value === "string" && value.length <= MAX_PLUGIN_TOOL_NAME_LENGTH
    && !ORCHESTRATION_TOOL_SET.has(value) && PLUGIN_TOOL_NAME.test(value);
}

// The browser catalog's canonical serializer, so bridge digests and payload
// checks behave identically on both bridges.
export { canonicalStringify };

export function validateOrchestrationArguments(toolName, args) {
  const definition = ORCHESTRATION_TOOL_DEFINITIONS.find((entry) => entry.name === toolName);
  if (!definition) return { ok: false, error: `Unsupported orchestration tool: ${toolName}.` };
  if (args === undefined || args === null || typeof args !== "object" || Array.isArray(args)) {
    return { ok: false, error: "Tool arguments must be an object." };
  }
  const schema = definition.inputSchema;
  if (toolName === "spawn_agent" && Object.hasOwn(args, "sandbox") && Object.hasOwn(args, "target")) {
    return { ok: false, error: "Choose either sandbox or target." };
  }
  const required = toolName === "spawn_agent" && !Object.hasOwn(args, "target") && !Object.hasOwn(args, "sandbox") ? ["provider", "cwd"] : schema.required;
  const errors = [];
  const value = {};
  for (const [key, property] of Object.entries(schema.properties)) {
    const present = Object.prototype.hasOwnProperty.call(args, key);
    if (!present) {
      if (required.includes(key)) errors.push(`Missing required argument: ${key}.`);
      continue;
    }
    const candidate = args[key];
    if (property.type === "string") {
      if (typeof candidate !== "string") {
        errors.push(`${key} must be a string.`);
        continue;
      }
      if (property.enum && !property.enum.includes(candidate)) {
        errors.push(key === "provider" ? unknownProviderMessage(candidate) : `${key} is not an accepted value.`);
        continue;
      }
      if (candidate.length < (property.minLength ?? 0)) errors.push(`${key} is too short.`);
      if (property.maxLength !== undefined && candidate.length > property.maxLength) errors.push(`${key} is too long.`);
      value[key] = candidate;
    } else if (property.type === "boolean") {
      if (typeof candidate !== "boolean") errors.push(`${key} must be a boolean.`);
      else value[key] = candidate;
    } else if (property === launchOptions) {
      const plain = (entry) => entry !== null && typeof entry === "object" && !Array.isArray(entry);
      if (!plain(candidate) || Object.keys(candidate).length > property.maxProperties
        || !Object.values(candidate).every((values) => plain(values)
          && Object.values(values).every((item) => typeof item === "string" || typeof item === "boolean"))) {
        errors.push(`${key} must map plugin ids to objects of text or true/false values.`);
      } else if (Buffer.byteLength(canonicalStringify(candidate), "utf8") > MAX_LAUNCH_OPTIONS_BYTES) {
        errors.push(`${key} is too large.`);
      } else value[key] = candidate;
    } else if (property.type === "integer") {
      if (!Number.isInteger(candidate)) errors.push(`${key} must be an integer.`);
      else if (property.minimum !== undefined && candidate < property.minimum) errors.push(`${key} is below the minimum.`);
      else if (property.maximum !== undefined && candidate > property.maximum) errors.push(`${key} is above the maximum.`);
      else value[key] = candidate;
    }
  }
  for (const key of Object.keys(args)) {
    if (!Object.prototype.hasOwnProperty.call(schema.properties, key)) {
      errors.push(`Unexpected argument: ${key}.`);
    }
  }
  if (errors.length > 0) return { ok: false, error: errors.join(" ") };
  return { ok: true, value };
}
