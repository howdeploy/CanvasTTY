#!/usr/bin/env node
import { randomBytes, randomUUID } from "node:crypto";
import { constants, existsSync, realpathSync } from "node:fs";
import { mkdir, open, readFile, realpath, rename, rm, writeFile } from "node:fs/promises";
import { createConnection } from "node:net";
import { homedir } from "node:os";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { setTimeout as delay } from "node:timers/promises";

const MAX_RESPONSE_BYTES = 256 * 1024;
const HEX_TOKEN = /^[a-f0-9]{64}$/;
// The shared prompt queue has a 60-second deadline; wait for its receipt before timing out the client.
const SEND_TIMEOUT_MS = 65_000;

export function defaultConnectionPath(environment = process.env, platform = process.platform) {
  if (environment.CANVASTTY_CONTROL_CONNECTION) return resolve(environment.CANVASTTY_CONTROL_CONNECTION);
  const config = platform === "darwin" ? join(homedir(), "Library", "Application Support")
    : platform === "win32" ? environment.APPDATA || join(homedir(), "AppData", "Roaming")
      : environment.XDG_CONFIG_HOME || join(homedir(), ".config");
  const releasePath = join(config, "canvastty", "agent-control", "connection.json");
  if (existsSync(releasePath)) return releasePath;
  const devPath = join(config, "CanvasTTY-Dev", "agent-control", "connection.json");
  if (existsSync(devPath)) return devPath;
  return releasePath;
}

async function privateFile(path, maximum = 16 * 1024) {
  const file = await open(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0));
  try {
    const stat = await file.stat();
    if (!stat.isFile() || stat.size > maximum) throw new Error("Invalid control credential file.");
    if (process.platform !== "win32" && ((stat.mode & 0o077) !== 0 || stat.uid !== process.getuid())) {
      throw new Error("Control credential files must be owned by this user and private (mode 0600).");
    }
    return await file.readFile("utf8");
  } finally { await file.close(); }
}

/**
 * "session" for an orchestrator session's own connection, "person" otherwise or when there is no connection file.
 * Any other failure to read it is thrown: guessing "person" would send an orchestrator's create as a YOLO launch,
 * which the endpoint refuses for a subagent.
 */
export async function connectionScope(connectionPath) {
  let text;
  try { text = await privateFile(connectionPath); }
  catch (error) {
    if (error?.code === "ENOENT") return "person";
    throw error;
  }
  try { return JSON.parse(text).scope === "session" ? "session" : "person"; }
  catch { return "person"; }
}

export async function controlRequest({ connectionPath, clientPath, autoRotateClient = false, method, params = {}, requestId = randomUUID(), timeoutMs = method === "send" ? SEND_TIMEOUT_MS : 8000 }) {
  let connection;
  try { connection = JSON.parse(await privateFile(connectionPath)); }
  catch (error) {
    if (error.code === "ENOENT") throw new Error("Agent control is unavailable. Enable agent orchestration in CanvasTTY Settings → Agents (or start it with --agent-control) and select its connection file.");
    throw error;
  }
  const connectionDir = await realpath(dirname(connectionPath)).catch(() => resolve(dirname(connectionPath)));
  const expectedTokenFile = join(connectionDir, `token-${connection.instanceId}`);
  const actualTokenFile = typeof connection.tokenFile === "string"
    ? await realpath(connection.tokenFile).catch(() => resolve(connection.tokenFile))
    : "";
  const tokenPathMatches = process.platform === "win32"
    ? actualTokenFile.toLowerCase() === expectedTokenFile.toLowerCase()
    : actualTokenFile === expectedTokenFile;
  if (connection.v !== 1 || connection.service !== "canvastty-agent-control"
      || typeof connection.instanceId !== "string" || !/^[a-f0-9]{32}$/.test(connection.instanceId)
      || typeof connection.endpoint !== "string"
      || (process.platform === "win32" ? !connection.endpoint.startsWith("\\\\.\\pipe\\") : !isAbsolute(connection.endpoint))
      || !tokenPathMatches) {
    throw new Error("Invalid local control descriptor.");
  }
  const token = (await privateFile(connection.tokenFile, 128)).trim();
  if (!HEX_TOKEN.test(token)) throw new Error("Invalid local control credential.");
  let controller;
  const createControllerFile = async (replaceExisting = false) => {
    const candidate = { v: 1, controller: randomBytes(32).toString("hex"), instanceId: connection.instanceId };
    await mkdir(dirname(clientPath), { recursive: true, mode: 0o700 });
    if (replaceExisting) {
      const tempPath = `${clientPath}.${randomBytes(8).toString("hex")}.tmp`;
      try {
        await writeFile(tempPath, JSON.stringify(candidate) + "\n", { flag: "wx", mode: 0o600 });
        await rename(tempPath, clientPath);
        return candidate;
      } catch (error) {
        await rm(tempPath, { force: true }).catch(() => undefined);
        throw error;
      }
    }
    try { await writeFile(clientPath, JSON.stringify(candidate) + "\n", { flag: "wx", mode: 0o600 }); }
    catch (writeError) { if (writeError.code !== "EEXIST") throw writeError; }
    // A concurrent creator may have opened the private file but not finished its first write.
    for (let attempt = 0; ; attempt++) {
      try { return JSON.parse(await privateFile(clientPath)); }
      catch (readError) {
        if (!(readError instanceof SyntaxError) || attempt >= 20) throw readError;
        await delay(10);
      }
    }
  };
  try { controller = JSON.parse(await privateFile(clientPath)); }
  catch (error) {
    if (error.code !== "ENOENT") throw error;
    controller = await createControllerFile(false);
  }
  if (controller.v !== 1 || !HEX_TOKEN.test(controller.controller)) throw new Error("Invalid controller identity.");
  if (controller.instanceId !== connection.instanceId) {
    if (autoRotateClient && connection.scope !== "session") {
      controller = await createControllerFile(true);
    } else {
      throw new Error("CanvasTTY restarted. Use a new --client-file; old session grants do not carry across app instances.");
    }
  }
  if (method === "create" && connection.scope !== "session" && connection.supportsPlacementSessionId === true) {
    const placementSessionId = process.env.CANVASTTY_RUNTIME_TERMINAL_SESSION_ID || process.env.CANVASTTY_TERMINAL_SESSION_ID;
    if (placementSessionId && /^[a-zA-Z0-9][a-zA-Z0-9._:-]{0,127}$/.test(placementSessionId)) {
      params = { placementSessionId, ...params };
    }
  }
  const payload = JSON.stringify({ v: 1, id: requestId, instanceId: connection.instanceId,
    token, controller: controller.controller, method, params }) + "\n";
  if (Buffer.byteLength(payload) > 128 * 1024) throw new Error("Control request is too large.");
  return await new Promise((resolveResult, reject) => {
    const socket = createConnection(connection.endpoint);
    let buffer = Buffer.alloc(0);
    let settled = false;
    const finish = (error, result) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      socket.destroy();
      if (error) reject(error); else resolveResult(result);
    };
    const timer = setTimeout(() => finish(new Error("Control request timed out; inspect status before retrying with the same request ID.")), timeoutMs);
    socket.on("connect", () => socket.write(payload));
    socket.on("error", (err) => {
      const detail = err?.code ? ` (${err.code})` : "";
      finish(new Error(`Cannot connect to the local CanvasTTY control endpoint${detail}: ${connection.endpoint}`));
    });
    socket.on("close", () => finish(new Error("Control connection closed without a response.")));
    socket.on("data", (chunk) => {
      buffer = Buffer.concat([buffer, chunk]);
      if (buffer.length > MAX_RESPONSE_BYTES) return finish(new Error("Control response exceeds its limit."));
      const newline = buffer.indexOf(10);
      if (newline < 0) return;
      try {
        const response = JSON.parse(buffer.subarray(0, newline).toString("utf8"));
        if (response.v !== 1 || (response.id !== requestId && response.ok !== false)) throw new Error("Mismatched control response.");
        if (!response.ok) {
          const error = new Error(response.error?.message || "Control request failed.");
          error.code = response.error?.code || "CONTROL_FAILED";
          return finish(error);
        }
        finish(null, response.result);
      } catch (error) { finish(error); }
    });
  });
}

export function parseArguments(argv) {
  const options = {};
  const positional = [];
  const flags = new Set(["--connection", "--client-file", "--request-id", "--thread", "--cwd", "--title", "--provider", "--profile", "--model", "--effort", "--prompt-file", "--text", "--after", "--choice", "--revision", "--archive", "--name", "--apertures", "--detail", "--package", "--target", "--sandbox"]);
  let afterDoubleDash = false;
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (afterDoubleDash) { positional.push(arg); continue; }
    if (arg === "--") { afterDoubleDash = true; continue; }
    if (arg === "--json") continue;
    if (arg === "--yolo") { options.yolo = true; continue; }
    if (arg === "--activate") { options.activate = true; continue; }
    if (arg === "--help" || arg === "-h") { options.help = true; continue; }
    if (arg.startsWith("--")) {
      const eq = arg.indexOf("=");
      const name = eq >= 0 ? arg.slice(0, eq) : arg;
      if (!flags.has(name)) throw new Error(`Unknown option: ${name}`);
      const key = name.slice(2);
      if (Object.hasOwn(options, key)) throw new Error(`Duplicate option: ${name}`);
      if (eq >= 0) {
        options[key] = arg.slice(eq + 1);
      } else {
        if (i + 1 === argv.length) throw new Error(`Missing value for option: ${name}`);
        options[key] = argv[++i];
      }
    } else positional.push(arg);
  }
  return { options, positional };
}

const HELP = `CanvasTTY native agent control (JSON output; no GUI automation)

Enable agent orchestration in CanvasTTY Settings → Agents first (or start it
with --agent-control). Each --client-file owns only the sessions it creates.
Keep the same private client file across related commands.

providers
  The agents CanvasTTY can create workers for: id (the --provider value), name,
  installed/available, signIn (ok, signed_out, expired or unknown). Run it first;
  do not search the filesystem for agent CLIs or their configuration.
open [--provider terminal|<id>] [--cwd <directory>] [--title <name>]
open --sandbox <name|auto> [--cwd <directory>] [--title <name>]
create --sandbox <name|auto> [--cwd <directory>] [--title <name>]
  Use the live OpenShell workspace from providers. No saved profile required.
open --provider codex --thread <conversation-id> [--cwd <directory>] [--title <name>]
  Open an interactive card for the person, defaulting to a shell in the current
  folder. No prompt, input control or orchestration. Uses the normal profile.
create --cwd <directory> [--provider <id>] [--title <name>] [--yolo | --profile auto|normal|ask|askCached|acceptEdits|dontAsk|autonomous|plan|readOnly]
       [--model <id>] [--effort <level>]
create --target <id> [--title <name>] [--model <id>] [--effort <level>]
  Use an approved OpenShell or Podman id from containerTargets. The profile supplies
  the provider and project folder. Any explicit values must match. Mode is normal.
  provider: an id from providers; codex (default), claude, qwen, kimi, opencode,
  hermes, grok, omp, pi, cursor, minimax, devin, antigravity.
  Use the exact --model id from providers (model.known) when available.
  OpenCode expects provider/model. Codex, Claude and Grok accept --effort.
  For Codex check model.effortsByModel[id]. Omit both flags for CLI defaults.
  Only Codex workers report a captured result and expose startup menus to
  choose/dismiss; the create response lists each worker's capabilities. From an
  Orchestrator session, choose, dismiss and send are refused (NEEDS_PERSON) while
  a worker waits at an approval or permission prompt: only the person answers it.
  There, choose/dismiss act only on hooks review (Continue without hooks or
  dismiss; trusting hooks is the person's) and model or update notices.
list
status <session-id>
screen <session-id>
send <session-id> --prompt-file <file>  (or --text <text>)
  With Claude MCP enabled, send waits for its channel; screen.composerReady is
  only about terminal input and does not gate channel delivery. Resolve Claude's
  channel confirmation in the card; send never confirms it for you.
result <session-id> [--after <result-revision>]
interrupt <session-id>
choose <session-id> --choice <number> --revision <observed-menu-revision>
dismiss <session-id> --revision <observed-screen-revision>
skin-list
wallpaper-list
wallpaper-install --package <file.ctwallpaper> [--target canvas|avatar|clock]
wallpaper-select <wallpaper:id> --target canvas|avatar|clock
skin-install --archive <theme.zip> [--name <name>] [--apertures <json-file>] [--activate] [--detail minimal|detailed]
skin-select <skin-id> [--detail minimal|detailed]

Global options: --connection <descriptor> --client-file <private-file>
                --request-id <id> --json

From the person's own terminal, create defaults to the YOLO profile (full access,
no approvals), which CanvasTTY allows only for CLIs the person acknowledged YOLO
for in its launcher. Inside an orchestrator session (its own connection), create
makes a subagent of that session: without --profile it gets the session's
profile, never more and never YOLO, in a folder inside the session's project, up
to the limits the person set; such a connection cannot change settings or themes.
--profile auto: the CLI's own auto mode inside CanvasTTY's outer layers.
No global provider configuration is modified. Scope tasks before sending them.
After a timeout, inspect status; retry identical input with the SAME request ID.
`;

export async function runCli(argv) {
  const { options, positional } = parseArguments(argv);
  if (options.help) return { help: HELP };
  const [method, sessionId] = positional;
  if (!["open", "create", "list", "providers", "status", "screen", "send", "result", "interrupt", "choose", "dismiss", "skin-list", "skin-install", "skin-select", "wallpaper-list", "wallpaper-install", "wallpaper-select"].includes(method)) throw new Error("Unknown command; see --help.");
  if (positional.length !== (["open", "create", "list", "providers", "skin-list", "skin-install", "wallpaper-list", "wallpaper-install"].includes(method) ? 1 : 2)) throw new Error("Unexpected or missing positional argument.");
  const allowed = new Set(["connection", "client-file", "request-id",
    ...(method === "open" ? ["cwd", "title", "provider", "thread", "sandbox"] : []),
    ...(method === "create" ? ["cwd", "title", "provider", "profile", "yolo", "model", "effort", "target", "sandbox"] : []),
    ...(method === "send" ? ["prompt-file", "text"] : []), ...(method === "result" ? ["after"] : []),
    ...(method === "choose" ? ["choice", "revision"] : []), ...(method === "dismiss" ? ["revision"] : [])]);
  if (method === "skin-install") ["archive", "name", "apertures", "activate", "detail"].forEach((key) => allowed.add(key));
  if (method === "wallpaper-install") ["package", "target"].forEach(key => allowed.add(key));
  if (method === "wallpaper-select") allowed.add("target");
  if (method === "skin-select") allowed.add("detail");
  const unknownOption = Object.keys(options).find((key) => !allowed.has(key));
  if (unknownOption) throw new Error(`Option --${unknownOption} does not apply to ${method}.`);
  let params = ["list", "providers", "skin-list", "skin-install", "wallpaper-list", "wallpaper-install"].includes(method) ? {} : { sessionId };
  if (options.sandbox !== undefined && (!/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/.test(options.sandbox)
    || options.target !== undefined || options.thread !== undefined || options.yolo
    || (options.profile !== undefined && options.profile !== "normal"))) throw new Error("Use --sandbox <name|auto> in normal mode without --target or --thread.");
  if (method === "open") {
    params = { ...(options.sandbox ? { sandbox: options.sandbox, ...(options.provider ? { provider: options.provider } : {}),
        ...(options.cwd ? { cwd: resolve(options.cwd) } : {}) } : { provider: options.provider ?? "terminal", cwd: resolve(options.cwd ?? ".") }),
      ...(options.thread === undefined ? {} : { thread: options.thread }),
      ...(options.title === undefined ? {} : { title: options.title }) };
  }
  if (method === "create") {
    if (!options.cwd && options.target === undefined && !options.sandbox) throw new Error("create requires --cwd.");
    if (options.sandbox) options.profile = "normal";
    if (options.target !== undefined) {
      if (!/^[a-z0-9][a-z0-9-]{0,31}$/.test(options.target)) throw new Error("Invalid container target id.");
      if (options.yolo || (options.profile !== undefined && options.profile !== "normal")) throw new Error("Container targets require --profile normal.");
      options.profile = "normal";
    }
    if (options.yolo && options.profile && options.profile !== "yolo") throw new Error("Conflicting launch profiles.");
    // An orchestrator's own connection makes subagents: no profile means the orchestrator's (never YOLO).
    const agentScope = !options.yolo && !options.profile
      && await connectionScope(resolve(options.connection || defaultConnectionPath())) === "session";
    params = { ...(options.provider || (options.target === undefined && !options.sandbox) ? { provider: options.provider || "codex" } : {}),
      ...(options.sandbox ? { sandbox: options.sandbox } : {}),
      ...(options.cwd ? { cwd: resolve(options.cwd) } : {}),
      ...(options.target !== undefined ? { target: options.target } : {}),
      ...(agentScope ? {} : { profile: options.yolo ? "yolo" : options.profile || "yolo" }),
      ...(options.title === undefined ? {} : { title: options.title }),
      ...(options.model === undefined ? {} : { model: options.model }),
      ...(options.effort === undefined ? {} : { effort: options.effort }) };
  }
  if (method === "send") {
    if ((options["prompt-file"] === undefined) === (options.text === undefined)) throw new Error("send requires exactly one of --prompt-file or --text.");
    params.text = options.text ?? await readFile(resolve(options["prompt-file"]), "utf8");
  }
  if (method === "result" && options.after !== undefined) {
    if (!/^\d+$/.test(options.after) || !Number.isSafeInteger(Number(options.after))) throw new Error("after must be a non-negative integer.");
    params.after = Number(options.after);
  }
  if (method === "choose") {
    if (!/^\d+$/.test(options.choice ?? "") || !options.revision) throw new Error("choose requires --choice and the observed --revision.");
    params.choice = Number(options.choice);
    params.revision = options.revision;
  }
  if (method === "dismiss") {
    if (!options.revision) throw new Error("dismiss requires the observed --revision.");
    params.revision = options.revision;
  }
  if (method === "skin-install") {
    if (!options.archive) throw new Error("skin-install requires --archive.");
    if (options.detail && !options.activate) throw new Error("--detail requires --activate.");
    const apertures = options.apertures ? JSON.parse(await readFile(resolve(options.apertures), "utf8")) : undefined;
    params = { archivePath: resolve(options.archive), ...(options.name ? { name: options.name } : {}),
      ...(apertures ? { apertures } : {}), ...(options.activate ? { activate: true } : {}),
      ...(options.detail ? { detail: options.detail } : {}) };
  }
  if (method === "wallpaper-install") {
    if (!options.package) throw new Error("wallpaper-install requires --package.");
    params = { packagePath: resolve(options.package), ...(options.target ? { target: options.target } : {}) };
  }
  if (method === "wallpaper-select") {
    if (!options.target) throw new Error("wallpaper-select requires --target.");
    params = { wallpaperId: sessionId, target: options.target };
  }
  if (method === "skin-select") {
    params = { skinId: sessionId, ...(options.detail ? { detail: options.detail } : {}) };
  }
  const connectionPath = resolve(options.connection || defaultConnectionPath());
  const autoRotateClient = !options["client-file"];
  const clientPath = resolve(options["client-file"] || join(dirname(connectionPath), "controller.json"));
  const requestId = options["request-id"] || randomUUID();
  try {
    const result = await controlRequest({ connectionPath, clientPath, autoRotateClient, method, params, requestId,
      ...(["skin-install", "wallpaper-install", "open", "create", "providers"].includes(method) ? { timeoutMs: 120_000 } : {}) });
    return { requestId, result };
  } catch (error) { error.requestId = requestId; throw error; }
}

function isDirectCliRun() {
  if (!process.argv[1]) return false;
  try {
    const entry = realpathSync(resolve(process.argv[1]));
    const self = realpathSync(fileURLToPath(import.meta.url));
    return process.platform === "win32" ? entry.toLowerCase() === self.toLowerCase() : entry === self;
  } catch {
    return resolve(process.argv[1]) === fileURLToPath(import.meta.url);
  }
}

if (isDirectCliRun()) {
  try {
    const result = await runCli(process.argv.slice(2));
    console.log(result.help || JSON.stringify(result, null, 2));
  } catch (error) {
    console.error(JSON.stringify({ error: { code: error.code || "CLI_ERROR", message: error.message,
      ...(error.requestId ? { requestId: error.requestId } : {}) } }));
    process.exitCode = 1;
  }
}
