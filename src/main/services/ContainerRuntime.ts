import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { realpathSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, dirname, isAbsolute, join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { promisify } from "node:util";
import { containerChoice, normalizeContainerTarget, type ContainerTarget } from "../../shared/containerTargets.ts";
import type { ProviderId, SessionMetadata } from "../../shared/contracts.ts";
import { providerEffortArguments, providerModelArguments } from "../../shared/launchModel.ts";
import { resolveCommand } from "./EnvironmentRegistry.ts";
import { LaunchRefusal } from "./launchRefusal.ts";
import { providerCommandName } from "./providerCliRegistry.ts";
import type { ResumeRequest } from "./sessionRestorePlan.ts";
import type { PersistedEnvironmentRef } from "./TerminalSessionStore.ts";
import { resolveResumeArguments } from "./terminalLaunch.ts";

type Client = { command: string; args: string[]; cwd: string; env: Record<string, string> };
const execute = promisify(execFile);

async function runClient(client: Client, args: string[], timeout = 8_000): Promise<string> {
  const { stdout } = await execute(client.command, [...client.args, ...args], {
    cwd: client.cwd, env: client.env, timeout, maxBuffer: 2 * 1024 * 1024, windowsHide: true
  });
  return stdout.trim();
}

function clientFor(target: ContainerTarget, source: Record<string, string>): Client {
  const env: Record<string, string> = {};
  for (const key of ["HOME", "USER", "LOGNAME", "PATH", "LANG", "LC_ALL", "LC_CTYPE", "TERM", "COLORTERM",
    "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "DBUS_SESSION_BUS_ADDRESS",
    "SystemRoot", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"]) {
    if (source[key]) env[key] = source[key];
  }
  const search = [env.PATH, join(homedir(), ".local", "bin")].filter(Boolean).join(delimiter);
  const command = resolveCommand(target.engine, search);
  if (!command) throw new LaunchRefusal(`Install ${target.engine} on this computer to run ${target.id}.`);
  const args: string[] = [];
  const root = target.runtimeDir;
  if (root) {
    env.XDG_CONFIG_HOME = join(root, "config");
    env.XDG_STATE_HOME = join(root, "state");
    env.XDG_DATA_HOME = join(root, "data");
  }
  if (target.engine === "openshell") {
    args.push("--gateway", target.gateway!, "--workspace", target.workspace!);
    if (root) env.OPENSHELL_LOCAL_TLS_DIR = join(root, "tls");
  } else if (root) {
    env.TMPDIR = join(root, "tmp");
    args.push("--root", join(root, "podman", "storage"), "--runroot", join(root, "podman", "run"),
      "--tmpdir", join(root, "podman", "tmp"), "--network-config-dir", join(root, "podman", "networks"));
  }
  return { command, args, env, cwd: target.cwd };
}

interface Binding {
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

  constructor(targets: () => readonly ContainerTarget[], run = runClient) {
    this.targets = targets;
    this.run = run;
  }

  private target(id: string, provider: ProviderId, cwd: string, delegated: boolean): ContainerTarget {
    const target = normalizeContainerTarget(this.targets().find(candidate => candidate.id === id));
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
      ...containerChoice(id), label: `${target.engine === "openshell" ? "OpenShell" : "Podman"} · ${id}`,
      ref: { ...route(target), delegated }
    };
  }

  async plan(environment: PersistedEnvironmentRef, card: SessionMetadata, resume: ResumeRequest,
    threadId: string | undefined, source: Record<string, string>, piApp?: string): Promise<Client> {
    const ref = environment.ref as Binding | null;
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
    if (target.startup) {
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
