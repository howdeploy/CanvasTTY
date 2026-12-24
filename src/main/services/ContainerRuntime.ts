import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { realpathSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, dirname, isAbsolute, join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { promisify } from "node:util";
import {
  containerChoice, isContainerConnection, isContainerName, normalizeContainerTarget,
  type ContainerConnection, type ContainerInventory, type ContainerTarget
} from "../../shared/containerTargets.ts";
import type { ProviderId, SessionMetadata } from "../../shared/contracts.ts";
import { providerEffortArguments, providerModelArguments } from "../../shared/launchModel.ts";
import { resolveCommand } from "./EnvironmentRegistry.ts";
import { LaunchRefusal } from "./launchRefusal.ts";
import { providerCommandName } from "./providerCliRegistry.ts";
import type { ResumeRequest } from "./sessionRestorePlan.ts";
import type { PersistedEnvironmentRef } from "./TerminalSessionStore.ts";
import { resolveResumeArguments } from "./terminalLaunch.ts";
import { isPathInside } from "../../agent-runtime/path-inside.mjs";

type Client = { command: string; args: string[]; cwd: string; env: Record<string, string> };
const execute = promisify(execFile);

async function runClient(client: Client, args: string[], timeout = 8_000): Promise<string> {
  const { stdout } = await execute(client.command, [...client.args, ...args], {
    cwd: client.cwd, env: client.env, timeout, maxBuffer: 2 * 1024 * 1024, windowsHide: true
  });
  return stdout.trim();
}

function clientFor(target: ContainerConnection & { id?: string; cwd?: string }, source: Record<string, string>): Client {
  const env: Record<string, string> = {};
  // A plain copy of the Windows environment preserves spelling (often "Path") but loses case-insensitive lookup.
  const windowsEnv = process.platform === "win32"
    ? new Map(Object.entries(source).map(([name, value]) => [name.toUpperCase(), value]))
    : undefined;
  for (const key of ["HOME", "USER", "LOGNAME", "PATH", "LANG", "LC_ALL", "LC_CTYPE", "TERM", "COLORTERM",
    "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "DBUS_SESSION_BUS_ADDRESS",
    "SystemRoot", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"]) {
    const value = source[key] ?? windowsEnv?.get(key.toUpperCase());
    if (value) env[key] = value;
  }
  const search = [env.PATH, join(homedir(), ".local", "bin")].filter(Boolean).join(delimiter);
  const command = resolveCommand(target.engine, search);
  if (!command) throw new LaunchRefusal(`Install ${target.engine} on this computer to run ${target.id ?? "containers"}.`);
  const args: string[] = [];
  const root = target.runtimeDir;
  if (root) {
    env.XDG_CONFIG_HOME = join(root, "config");
    env.XDG_STATE_HOME = join(root, "state");
    env.XDG_DATA_HOME = join(root, "data");
  }
  if (target.engine === "openshell") {
    if (target.gateway) args.push("--gateway", target.gateway);
    if (target.workspace) args.push("--workspace", target.workspace);
    if (root) env.OPENSHELL_LOCAL_TLS_DIR = join(root, "tls");
  } else if (root) {
    env.TMPDIR = join(root, "tmp");
    args.push("--root", join(root, "podman", "storage"), "--runroot", join(root, "podman", "run"),
      "--tmpdir", join(root, "podman", "tmp"), "--network-config-dir", join(root, "podman", "networks"));
  }
  return { command, args, env, cwd: target.cwd ?? homedir() };
}

interface Binding {
  sandbox?: string;
  project: string;
  identity: string;
  delegated: boolean;
  instance?: string;
  emptyPiId?: string;
}

function route(target: ContainerTarget) {
  const { engine, provider, name, cwd, workdir, gateway, workspace, runtimeDir, agentHome } = target;
  const hash = (fields: unknown[]) => createHash("sha256").update(JSON.stringify(fields)).digest("hex");
  const project = hash([engine, name, workdir, gateway, workspace, runtimeDir, agentHome]);
  return { project, identity: hash([project, provider, cwd]) };
}

// Pi defers the first write until an assistant message exists. Only an empty dialog may be created on resume.
export function markEmptyPiSession(environment: PersistedEnvironmentRef, id?: string): boolean {
  const ref = environment.ref as Binding | null;
  if (!ref || typeof ref !== "object" || ref.emptyPiId === id) return false;
  if (id) ref.emptyPiId = id;
  else delete ref.emptyPiId;
  return true;
}

// Pi creates a different id on /new, /resume and /fork. The sandbox has neither the desktop
// extension path nor its socket. Report only status and a UUID, on this PTY's own OSC channel.
function withPiLifecycle(args: string[], app: string): string[] {
  const extension = `import { existsSync } from "node:fs";
  export default function(api) {
    for (const event of ["session_start", "session_switch", "session_branch", "session_fork", "agent_start", "agent_end"]) {
      api.on(event, (_, ctx) => {
        if (ctx.agent?.kind === "sub") return;
        const id = ctx.sessionManager.getSessionId();
        const state = event === "agent_start" ? "working" : "idle";
        const file = ctx.sessionManager.getSessionFile?.();
        const empty = file && !existsSync(file) ? "1" : "0";
        if (/^[0-9a-f-]{36}$/i.test(id)) process.stdout.write("\\x1b]7501;app=${app}:state=" + state + ":session=" + id + ":empty=" + empty + "\\x07");
      });
    }
  }`;
  // Keep the extension available for Pi's /reload. A read-only /tmp still permits a normal launch.
  return ["sh", "-c", [
    'extension=$1; shift',
    'dir=$(mktemp -d /tmp/canvastty-pi.XXXXXXXX) || exec "$@"',
    'trap \'rm -f -- "$dir/lifecycle.mjs"; rmdir -- "$dir"\' EXIT',
    'if printf "%s" "$extension" > "$dir/lifecycle.mjs"; then set -- "$@" --extension "$dir/lifecycle.mjs"; fi',
    '"$@"'
  ].join("\n"), "canvastty-pi", extension, ...args];
}

function agentCommand(target: ContainerTarget, card: SessionMetadata, resume: ResumeRequest, threadId?: string, piApp?: string): string[] {
  const provider = card.provider;
  const args = provider === "terminal" ? ["/bin/sh", "-l"] : [
    providerCommandName(provider),
    ...(target.piProvider ? ["--provider", target.piProvider] : []),
    ...providerModelArguments(provider, card.model ?? target.model),
    ...providerEffortArguments(provider, card.effort)
  ];
  if (provider === "pi" && (!resume || (resume !== "latest" && resume.fork))) {
    if (!threadId) throw new LaunchRefusal("A new Pi session needs an exact session id.");
    if (resume) args.push("--fork", resume.threadId);
    args.push("--session-id", threadId);
  } else if (provider !== "terminal" && resume) {
    if (provider === "pi" && resume === "latest") throw new LaunchRefusal("Choose a Pi session id to continue this card.");
    args.push(...resolveResumeArguments(provider, resume === "latest" ? undefined : resume.threadId));
  }
  const command = piApp ? withPiLifecycle(args, piApp) : args;
  if (!target.agentHome) return command;
  // Only the container's own shell reads its startup file. Paths and CLI arguments stay positional.
  return ["bash", "-c",
    'export HOME="$1"; shift; if [ -f "$HOME/.bashrc" ]; then . "$HOME/.bashrc" || exit 1; fi; cd -- "$1" && shift && exec "$@"',
    "canvastty", target.agentHome, target.workdir, ...command];
}

/** Targets refer to existing environments. Never create, replace, stop or delete a shared sandbox. */
export class ContainerRuntime {
  private readonly targets: () => readonly ContainerTarget[];
  private readonly run: typeof runClient;
  private readonly pending = new Map<string, Promise<string>>();
  private workspace?: ContainerTarget;
  private readonly discovered = new Map<string, ContainerTarget>();

  constructor(targets: () => readonly ContainerTarget[], run = runClient) {
    this.targets = targets;
    this.run = run;
  }

  // Only the host chooses a workspace, runtime directory and startup executable.
  // A controller can choose a sandbox in that workspace, never supply a command or credentials.
  authorizeOpenShell(value: unknown): void {
    if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("Invalid OpenShell workspace.");
    const workspace = normalizeContainerTarget({ ...value, id: "workspace", name: "workspace", engine: "openshell", allowAgents: true });
    if (!workspace?.allowAgents || !isAbsolute(workspace.cwd) || (workspace.runtimeDir && !isAbsolute(workspace.runtimeDir))
      || (workspace.startup && !isAbsolute(workspace.startup))) throw new Error("Invalid OpenShell workspace.");
    this.workspace = workspace;
    this.discovered.clear();
  }

  async agentInventory(source: Record<string, string>) {
    if (!this.workspace) return;
    const { gateway, workspace, runtimeDir, provider } = this.workspace;
    const inventory = await this.inventory({ engine: "openshell", gateway, workspace, runtimeDir }, source);
    return { gateway, workspace, provider, sandboxes: inventory.containers, problem: inventory.problem };
  }

  private workspaceProject(cwd: unknown, parentCwd?: string): ContainerTarget {
    const base = this.workspace;
    if (!base) throw new LaunchRefusal("No OpenShell workspace is authorized for agent discovery.");
    if (typeof cwd !== "string" || !isAbsolute(cwd)) throw new LaunchRefusal("OpenShell needs an absolute project folder.");
    try {
      const folder = realpathSync(cwd);
      if (isPathInside(realpathSync(base.cwd), folder) && (!parentCwd || isPathInside(realpathSync(parentCwd), folder))
        && statSync(folder).isDirectory()) return { ...base, cwd: folder };
    } catch { /* Do not expose host paths from filesystem errors. */ }
    throw new LaunchRefusal("OpenShell needs an existing folder inside the authorized workspace and requesting project.");
  }

  private liveTarget(project: ContainerTarget, name: string): ContainerTarget {
    if (!isContainerName(name)) throw new LaunchRefusal("Invalid OpenShell sandbox name.");
    const target = { ...project, name };
    target.id = "os-" + route(target).identity.slice(0, 28);
    if (this.targets().some(item => item.id === target.id)) throw new LaunchRefusal("OpenShell target id conflicts with a saved profile.");
    return target;
  }

  async resolveAgentSandbox(args: Record<string, unknown>, parentCwd: string | undefined, source: Record<string, string>,
    localAvailable: boolean): Promise<ContainerTarget | undefined> {
    const base = this.workspace;
    const implicit = base && args.provider === base.provider && !localAvailable && args.target === undefined
      && args.profile === undefined && args.thread === undefined && args.launchOptions === undefined;
    if (args.sandbox === undefined && !implicit) return;
    if (!base) throw new LaunchRefusal("No OpenShell workspace is authorized for agent discovery.");
    const requested = args.sandbox === undefined ? "auto" : args.sandbox;
    if (!isContainerName(requested) || args.target !== undefined || args.thread !== undefined || args.launchOptions !== undefined
      || (args.provider !== undefined && args.provider !== base.provider) || (args.profile !== undefined && args.profile !== "normal")) {
      throw new LaunchRefusal(`Use sandbox with ${base.provider} in normal mode, without a profile target, thread or host options.`);
    }
    const project = this.workspaceProject(args.cwd === undefined ? parentCwd ?? base.cwd : args.cwd, parentCwd);
    let inventory = await this.agentInventory(source);
    if (inventory?.problem === "unavailable" && base.startup) {
      await this.startWorkspace(source);
      inventory = await this.agentInventory(source);
    }
    if (inventory?.problem === "missing-client") throw new LaunchRefusal("The host OpenShell CLI is unavailable.");
    if (!inventory || inventory.problem) throw new LaunchRefusal(`Cannot list sandboxes on OpenShell gateway ${base.gateway}. Check the service and workspace access.`);
    const candidates = inventory.sandboxes.filter(item => /^(ready|stopped|starting|provisioning)$/i.test(item.state));
    const names = candidates.map(item => item.name);
    const matching = this.targets().filter(t => t.engine === "openshell" && t.runtimeDir === base.runtimeDir
      && t.gateway === base.gateway && t.workspace === base.workspace && t.provider === base.provider && names.includes(t.name)
      && isPathInside(t.cwd, project.cwd));
    const ready = candidates.filter(item => item.state.toLowerCase() === "ready");
    const preferred = `${base.gateway}-${base.provider}`;
    const name = requested !== "auto" ? requested : matching.length === 1 ? matching[0]!.name
      : ready.length === 1 ? ready[0]!.name : names.includes(preferred) ? preferred : names.length === 1 ? names[0] : undefined;
    if (!name || !names.includes(name)) throw new LaunchRefusal(`Choose an available OpenShell sandbox: ${names.join(", ") || "none"}.`);
    const target = this.liveTarget(project, name);
    this.discovered.set(target.id, target);
    return target;
  }

  private async startWorkspace(source: Record<string, string>): Promise<void> {
    const base = this.workspace;
    if (!base?.startup) return;
    const command = base.startup;
    await this.once("agent-gateway", async () => {
      const client = clientFor(base, source);
      try { await this.run({ ...client, command, args: [], cwd: dirname(command) }, ["--gateway-only"], 45_000); }
      catch { throw new LaunchRefusal(`Could not start OpenShell gateway ${base.gateway}.`); }
      return "";
    });
  }

  /** Discovery is read-only. Never pass CLI output, local endpoints or container labels to the renderer. */
  async inventory(connection: unknown, source: Record<string, string>): Promise<ContainerInventory> {
    if (!isContainerConnection(connection) || (connection.runtimeDir && !isAbsolute(connection.runtimeDir))) {
      throw new LaunchRefusal("Invalid container connection.");
    }
    const { engine, runtimeDir, gateway, workspace } = connection;
    const result: ContainerInventory = { gateways: [], workspaces: [], containers: [] };
    const add = (name: unknown, state: unknown) => {
      if (isContainerName(name)) result.containers.push({ name, state: isContainerName(state) ? state : "" });
    };
    let client: Client;
    try { client = clientFor({ engine, runtimeDir }, source); }
    catch { return { ...result, problem: "missing-client" }; }
    const deadline = Date.now() + 20_000;
    const read = async (args: string[]) => {
      const remaining = deadline - Date.now();
      if (remaining <= 0) throw new Error("Inventory timed out.");
      const rows: unknown = JSON.parse(await this.run(client, args, Math.min(8_000, remaining)));
      if (!Array.isArray(rows)) throw new Error("Invalid inventory.");
      return rows as Record<string, unknown>[];
    };
    try {
      if (engine === "podman") {
        for (const row of await read(["ps", "--all", "--format", "json"])) {
          add(Array.isArray(row.Names) ? row.Names[0] : row.Names, row.State);
        }
        return result;
      }
      const gateways = await read(["gateway", "list", "-o", "json"]);
      result.gateways = gateways.map(row => row.name).filter(isContainerName);
      const active = gateways.find(row => row.active === true)?.name;
      result.gateway = gateway ?? (isContainerName(active) ? active : result.gateways.length === 1 ? result.gateways[0] : undefined);
      if (!result.gateway) return result;
      client = { ...client, args: ["--gateway", result.gateway] };
      const list = async (resource: "workspace" | "sandbox") => {
        const rows = new Map<string, string>();
        for (let offset = 0; ; offset += 100) {
          const batch = await read([resource, "list", "-o", "json", "--limit", "100", "--offset", String(offset)]);
          const before = rows.size;
          for (const row of batch) {
            if (isContainerName(row.name) && (resource === "workspace" || row.workspace === result.workspace)) {
              rows.set(row.name, isContainerName(row.phase) ? row.phase : "");
            }
          }
          if (batch.length < 100 || before === rows.size) return rows;
        }
      };
      try { result.workspaces = [...(await list("workspace")).keys()]; }
      catch (error) {
        // A scoped account can list sandboxes in its own workspace without permission to enumerate workspaces.
        if (!workspace) throw error;
      }
      result.workspace = workspace ?? (result.workspaces.length === 1 ? result.workspaces[0] : undefined);
      if (!result.workspace) return result;
      client = { ...client, args: [...client.args, "--workspace", result.workspace] };
      for (const [name, state] of await list("sandbox")) result.containers.push({ name, state });
      return result;
    } catch {
      result.problem = "unavailable";
      return result;
    }
  }

  private target(id: string, provider: ProviderId, cwd: string, delegated: boolean): ContainerTarget {
    const target = normalizeContainerTarget(this.discovered.get(id) ?? this.targets().find(candidate => candidate.id === id));
    if (!target || target.provider !== provider || (delegated && !target.allowAgents)) {
      throw new LaunchRefusal(`Container target "${id}" is unavailable for ${provider}. Check Settings → Agents.`);
    }
    if (!isAbsolute(target.cwd) || (target.runtimeDir && !isAbsolute(target.runtimeDir))
      || (target.startup && !isAbsolute(target.startup)) || realpathSync(target.cwd) !== realpathSync(cwd)) {
      throw new LaunchRefusal(`The project folder does not match container target "${id}".`);
    }
    return target;
  }

  bind(id: string, provider: ProviderId, cwd: string, delegated: boolean): PersistedEnvironmentRef {
    const target = this.target(id, provider, cwd, delegated);
    return {
      ...containerChoice(id), label: `${target.engine === "openshell" ? "OpenShell" : "Podman"} · ${this.discovered.has(id) ? target.name : id}`,
      ref: { ...route(target), delegated, ...(this.discovered.has(id) ? { sandbox: target.name } : {}) }
    };
  }

  async plan(environment: PersistedEnvironmentRef, card: SessionMetadata, resume: ResumeRequest,
    threadId: string | undefined, source: Record<string, string>, piApp?: string): Promise<Client> {
    const ref = environment.ref as Binding | null;
    if (ref?.sandbox !== undefined) {
      const restored = this.liveTarget(this.workspaceProject(card.cwd), ref.sandbox);
      if (restored.id !== environment.kind || restored.provider !== card.provider || !ref.delegated) {
        throw new LaunchRefusal("OpenShell workspace changed. Select the sandbox again.");
      }
      this.discovered.set(restored.id, restored);
    }
    const resolveTarget = () => this.target(environment.kind, card.provider, card.cwd, card.role === "subagent" || ref?.delegated === true);
    const target = resolveTarget();
    const expected = route(target);
    if (!ref || ref.identity !== expected.identity || ref.project !== expected.project || typeof ref.delegated !== "boolean") {
      throw new LaunchRefusal(`Target "${target.id}" changed. Restore its original settings to continue this card.`);
    }
    const checkCurrent = () => {
      if (JSON.stringify(resolveTarget()) !== JSON.stringify(target)) {
        throw new LaunchRefusal(`Target "${target.id}" changed during startup. Check its settings and try again.`);
      }
    };
    const empty = card.provider === "pi" && threadId && ref.emptyPiId === threadId;
    const agent = agentCommand(target, card, empty ? null : resume, threadId, piApp);
    const client = clientFor(target, source);
    const stack = [target.engine, target.runtimeDir, target.gateway, target.workspace];
    if (ref.sandbox && target.startup) {
      try { await this.run(client, ["gateway", "info"]); }
      catch { checkCurrent(); await this.startWorkspace(source); }
    } else if (target.startup) {
      const startup = target.startup;
      await this.once(JSON.stringify([...stack, "gateway", startup]), async () => {
        try { await this.run(client, ["gateway", "info"]); }
        catch {
          checkCurrent();
          try { await this.run({ ...client, command: startup, args: [], cwd: dirname(startup) }, [], 45_000); }
          catch { throw new LaunchRefusal(`Cannot start the gateway for "${target.id}". Check its startup program.`); }
        }
        return "";
      });
    }
    const instance = await this.once(JSON.stringify([...stack, "ready", target.name, ref.instance]),
      () => this.ensureReady(client, target, checkCurrent, ref.instance));
    checkCurrent();
    environment.ref = { ...ref, instance };
    const args = target.engine === "openshell"
      ? ["sandbox", "exec", "--name", target.name, "--tty", "--workdir", target.workdir, "--"]
      : ["exec", "-it", "--workdir", target.workdir, instance];
    return { ...client, args: [...client.args, ...args, ...agent] };
  }

  private once(key: string, start: () => Promise<string>): Promise<string> {
    const running = this.pending.get(key);
    if (running) return running;
    const promise = start().finally(() => this.pending.delete(key));
    this.pending.set(key, promise);
    return promise;
  }

  private async ensureReady(client: Client, target: ContainerTarget, checkCurrent: () => void, expected?: string): Promise<string> {
    const { name, engine } = target;
    const openShell = engine === "openshell";
    let started = false;
    const deadline = Date.now() + 90_000;
    do {
      let id: string;
      let state: string;
      try {
        if (openShell) {
          const record = JSON.parse(await this.run(client, ["sandbox", "get", name, "-o", "json"]));
          if (record.name !== name || record.workspace !== target.workspace) throw new Error();
          id = record.id;
          state = record.phase.toLowerCase();
        } else {
          const output = await this.run(client, ["container", "inspect", "--format", "{{.ID}} {{.State.Status}}", name]);
          [id, state] = output.split(/\s+/);
        }
        if (typeof id !== "string" || !/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,127}$/.test(id) || !state) throw new Error();
      } catch {
        // Client errors may include credentials, full container environments or the sandbox policy.
        throw new LaunchRefusal(`Cannot inspect ${engine} "${name}". Check the saved target, its service and access.`);
      }
      if (expected && id !== expected) throw new LaunchRefusal(`${engine} "${name}" was replaced. This card still belongs to the original instance.`);
      expected = id;
      if (state === (openShell ? "ready" : "running")) return id;
      if (!started && (state === "stopped" || (!openShell && ["created", "configured", "exited"].includes(state)))) {
        checkCurrent();
        started = true;
        try { await this.run(client, openShell ? ["sandbox", "start", name] : ["start", id], 75_000); }
        catch { throw new LaunchRefusal(`Cannot start ${engine} "${name}". Its data was kept.`); }
      } else if (["provisioning", "starting", "stopping"].includes(state)) {
        await delay(500);
      } else throw new LaunchRefusal(`${engine} "${name}" is not ready. Check its state and try again.`);
    } while (Date.now() < deadline);
    throw new LaunchRefusal(`Timed out waiting for ${engine} "${name}".`);
  }
}
