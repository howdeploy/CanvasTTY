import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, isAbsolute, join } from "node:path";
import type { ProviderId, SessionIsolation } from "../../../shared/contracts.ts";
import { autoKind, PROFILE_RANK, type LaunchProfile } from "../../../shared/autoMode.ts";
import { LaunchRefusal } from "../launchRefusal.ts";
import { isolationPaths, spellings } from "./isolationPaths.ts";
import { seatbeltProfile } from "./seatbelt.ts";
import { bubblewrapArguments, projectHooks } from "./bubblewrap.ts";
import { LinuxHostPaths } from "./linuxHostPaths.ts";

export const SANDBOX_EXEC = "/usr/bin/sandbox-exec";
/** The prefix of a launch's own folder (its profile and TMPDIR) in the temporary folder. */
export const ISOLATION_FOLDER_PREFIX = "ctty-iso-";
/** Tells the agent inside the layer what it may do (its value is ISOLATION_NOTE). */
export const ISOLATION_ENV = "CANVASTTY_ISOLATION";
/** Where the docs say how to let bubblewrap create its namespaces (Ubuntu 24.04 and later restrict them). */
export const BUBBLEWRAP_USERNS_DOCS = "docs/installing-and-security.md#linux-when-bubblewrap-cannot-start";
/** A failed bubblewrap check is repeated after this long, so allowing it takes effect without a restart. */
const BUBBLEWRAP_PROBE_RETRY_MS = 60_000;
export const ISOLATION_NOTE = "CanvasTTY agent isolation: files can be written only inside the project folder, $TMPDIR and this CLI's own folders; SSH/cloud keys, other agents' credentials and CanvasTTY's tokens cannot be read; other processes, apps and daemons are out of reach. \"Operation not permitted\" outside that is this rule: do the work inside the project, or tell the person what you need.";

export interface AgentIsolationOptions {
  /** User-configured CLI account homes, including accounts of the same provider. */
  accountHomes?: () => readonly string[];
  /** CanvasTTY's userData folder (its private data is never readable inside the layer). */
  userDataPath: string;
  /** The person's setting (Settings → Agents → Agent isolation). */
  enabled: () => boolean;
  /** Environment before plugin contributions; copied when the layer is constructed. */
  hostEnvironment?: Readonly<Record<string, string | undefined>>;
  platform?: NodeJS.Platform;
  /** Where each launch's own folder is made; the system temporary folder by default. */
  tempRoot?: string;
  sandboxExecPath?: string;
  /** bubblewrap's path on Linux; found on PATH when omitted, null when it is not installed. */
  bubblewrapPath?: string | null;
  exists?: (path: string) => boolean;
  /** Linux: the host folders and placeholders bubblewrap needs (shared across launches); tests pass their own. */
  linuxHostPaths?: LinuxHostPaths;
  /**
   * Linux: runs bubblewrap once with the namespaces a launch uses and returns null when it works, or what it said.
   * bubblewrap can be installed and still unable to create an unprivileged user namespace (Ubuntu 24.04's AppArmor
   * `kernel.apparmor_restrict_unprivileged_userns=1`). Tests pass their own.
   */
  bubblewrapProbe?: (bwrap: string) => string | null;
  now?: () => number;
}

export interface IsolationDecisionInput {
  provider: ProviderId;
  profile: LaunchProfile;
  /** Not launched by the person: a subagent, or an agent a plugin started. */
  delegated: boolean;
  /** A plugin environment runs this card; `isolated` when it does not run on this computer's files (container, remote). */
  environment?: { isolated: boolean; label: string } | null;
}

export interface IsolationDecision {
  /** Wrap the launch in the layer. */
  apply: boolean;
  /** What the card shows; absent when the layer does not concern this launch (a plain terminal, a manual agent). */
  isolation?: SessionIsolation;
  /** The profile to launch in: lowered to normal when a subagent's layer is missing. */
  profile: LaunchProfile;
  /** The launch must not start, and why. */
  refuse?: string;
}

export interface IsolationLaunch {
  /** Hide the same provider's default account as well as configured account homes. */
  namedAccount?: boolean;
  sessionId: string;
  provider: ProviderId;
  cwd: string;
  command: string;
  args: readonly string[];
  env: Record<string, string>;
  /** Folders under CanvasTTY's private data this launch was handed (its control grant, its account home). */
  grantedPrivate?: readonly string[];
  /** The launch profile: in plan the project is not writable. */
  profile?: LaunchProfile;
}

export interface WrappedLaunch {
  command: string;
  args: string[];
  env: Record<string, string>;
  /** Removes the launch's own folder (profile and temporary files); call when its process exited or was replaced. */
  cleanup(): void;
}

/**
 * CanvasTTY's operating-system isolation layer around an agent's whole process tree (the CLI, its tools, MCP servers
 * and hooks): macOS seatbelt through sandbox-exec, Linux bubblewrap. It applies to agents the person did not launch
 * directly (subagents, plugin-started agents) and to every launch in a profile other than normal (manual), unless
 * the person turned it off. It fails closed: when it cannot be set up, the launch is refused, never run without it.
 */
export class AgentIsolation {
  private readonly options: AgentIsolationOptions;
  private readonly platform: NodeJS.Platform;
  private readonly hostEnvironment: Readonly<Record<string, string | undefined>>;
  private bubblewrap: string | null | undefined;
  private readonly linuxHostPaths: LinuxHostPaths;
  /** Owned mount targets in non-repository folders, retained until the last launch using them exits. */
  private readonly linuxGitMounts = new Map<string, number>();
  /** The last bubblewrap check: a working one is kept, a failed one is repeated after BUBBLEWRAP_PROBE_RETRY_MS. */
  private bubblewrapCheck: { path: string; failure: string | null; at: number } | null = null;

  constructor(options: AgentIsolationOptions) {
    this.options = options;
    this.platform = options.platform ?? process.platform;
    this.hostEnvironment = { ...(options.hostEnvironment ?? process.env) };
    this.bubblewrap = options.bubblewrapPath;
    this.linuxHostPaths = options.linuxHostPaths ?? new LinuxHostPaths();
  }

  /** The layer this computer has, or why it has none. */
  availability(): { layer: "seatbelt" | "bubblewrap" } | { reason: string } {
    const exists = this.options.exists ?? existsSync;
    if (this.platform === "darwin") {
      return exists(this.options.sandboxExecPath ?? SANDBOX_EXEC)
        ? { layer: "seatbelt" }
        : { reason: "macOS sandbox-exec is missing on this computer." };
    }
    if (this.platform === "linux") {
      if (this.bubblewrap === undefined) this.bubblewrap = findOnPath("bwrap", exists);
      if (!this.bubblewrap) return { reason: "bubblewrap (bwrap) is not installed; install it to isolate agents on Linux." };
      const failure = this.bubblewrapFailure(this.bubblewrap);
      return failure === null
        ? { layer: "bubblewrap" }
        : { reason: `bubblewrap (bwrap) is installed but cannot create its sandbox here (${failure}); Ubuntu 24.04 and later block unprivileged user namespaces through AppArmor. ${BUBBLEWRAP_USERNS_DOCS} says how to allow it.` };
    }
    if (this.platform === "win32") return { reason: "CanvasTTY has no agent isolation layer on Windows yet." };
    return { reason: `CanvasTTY has no agent isolation layer on ${this.platform}.` };
  }

  /** The layer is on and can contain an agent here. */
  containment(): boolean {
    return this.enabled() && "layer" in this.availability();
  }

  decide(input: IsolationDecisionInput): IsolationDecision {
    const { provider, delegated } = input;
    let profile = input.profile;
    if (provider === "terminal") return { apply: false, profile };
    const wanted = delegated || profile !== "normal";
    if (!wanted) return { apply: false, profile };
    const containedAuto = profile === "auto" && autoKind(provider) === "contained";
    if (input.environment?.isolated) {
      return { apply: false, profile, isolation: { state: "environment", reason: `Runs in ${input.environment.label}; the isolation layer of this computer does not apply there.` } };
    }
    const lower = (state: SessionIsolation["state"], why: string): IsolationDecision => {
      if (containedAuto && !delegated) {
        return { apply: false, profile, refuse: `${provider} has no auto mode of its own; its auto runs only inside CanvasTTY's agent isolation, and ${why}` };
      }
      // Without a layer the person did not turn off, a subagent or plugin-started agent never runs more freely than
      // normal (asking). The person turning it off is their opt-in (on Windows the only way to auto subagents), except
      // for a contained auto, which is a bypass and exists only inside the layer.
      if (delegated && (containedAuto || (state === "unavailable" && PROFILE_RANK[profile] > PROFILE_RANK.normal))) {
        const from = profile;
        profile = "normal";
        return { apply: false, profile, isolation: { state, reason: `${why} It runs in normal (it asks) instead of ${from}.` } };
      }
      return { apply: false, profile, isolation: { state, reason: why } };
    };
    if (!this.enabled()) return lower("off", "agent isolation is off in Settings → Agents.");
    const available = this.availability();
    if ("reason" in available) return lower("unavailable", available.reason);
    return { apply: true, profile, isolation: { state: "on", layer: available.layer } };
  }

  /** Wraps one launch; throws a LaunchRefusal (fail closed) when the layer cannot be set up. */
  wrap(launch: IsolationLaunch): WrappedLaunch {
    const available = this.availability();
    if ("reason" in available) throw new LaunchRefusal(`agent isolation is not available: ${available.reason} The agent was not started without it.`);
    let folder: string | null = null;
    let releaseHostPaths: (() => void) | null = null;
    let gitMount: string | null = null;
    const cleanup = (): void => {
      releaseHostPaths?.();
      releaseHostPaths = null;
      if (folder) rmSync(folder, { recursive: true, force: true });
      folder = null;
      if (gitMount) this.releaseGitMount(gitMount);
      gitMount = null;
    };
    try {
      const root = realpathSync(this.options.tempRoot ?? tmpdir());
      folder = mkdtempSync(join(root, ISOLATION_FOLDER_PREFIX));
      chmodSync(folder, 0o700);
      const temp = join(folder, "tmp");
      mkdirSync(temp, { mode: 0o700 });
      const cwd = realpathSync(launch.cwd);
      const paths = isolationPaths({
        provider: launch.provider,
        cwd,
        sessionTemp: temp,
        env: launch.env,
        hostEnvironment: this.hostEnvironment,
        accountHomes: this.options.accountHomes?.() ?? [],
        namedAccount: launch.namedAccount,
        userDataPath: this.options.userDataPath,
        sessionId: launch.sessionId,
        ...(launch.grantedPrivate ? { grantedPrivate: launch.grantedPrivate } : {}),
        ...(launch.profile === "plan" || launch.profile === "readOnly" ? { readOnlyProject: true } : {})
      });
      const linux = available.layer === "bubblewrap";
      const hooksPath = repositoryHooks(cwd, this.hostEnvironment, linux ? this.linuxGitMounts : undefined);
      const effectiveHooks = hooksPath?.resolved;
      if (linux && hooksPath && hasWritableSymlink(hooksPath.specified, cwd, paths.writable)) {
        // A bind follows the symlink and protects the target, not the entry in the writable parent.
        throw new LaunchRefusal("Linux isolation requires the configured Git hooks path not to use a symlink in a writable directory.");
      }
      if (effectiveHooks && !paths.gitHooks.includes(effectiveHooks)) {
        const hookPaths = spellings(effectiveHooks);
        // Paths already outside every write grant need no extra bind mount.
        const writableHooks = hookPaths.filter(path => paths.writable.some(root => path === root || path.startsWith(root + "/")));
        if (writableHooks.length) {
          if (linux && hookPaths.some(path => paths.unreadable.some(hidden => path === hidden || path.startsWith(hidden + "/") || hidden.startsWith(path + "/")))) {
            throw new LaunchRefusal("The configured Git hooks directory overlaps protected host data.");
          }
          paths.protectedDirectories = [...(paths.protectedDirectories ?? []), ...writableHooks];
        }
      }
      // `git init` and `git clone` copy git's template, sample hooks included: an empty one writes no hooks.
      const gitTemplate = join(folder, "git-template");
      mkdirSync(gitTemplate, { mode: 0o500 });
      // An agent that meets "Operation not permitted" can read why here, instead of trying other ways around it.
      const env = { ...launch.env, TMPDIR: `${temp}/`, TMP: temp, TEMP: temp, GIT_TEMPLATE_DIR: gitTemplate, [ISOLATION_ENV]: ISOLATION_NOTE };
      if (available.layer === "seatbelt") {
        const profilePath = join(folder, "profile.sb");
        writeFileSync(profilePath, seatbeltProfile(paths), { mode: 0o600, flag: "wx" });
        return { command: this.options.sandboxExecPath ?? SANDBOX_EXEC, args: ["-f", profilePath, launch.command, ...launch.args], env, cleanup };
      }
      // bubblewrap mounts only what exists: the CLI's own missing folders are created and a missing protected file
      // gets a placeholder first (LinuxHostPaths), both undone by cleanup().
      releaseHostPaths = this.linuxHostPaths.prepare(paths);
      const kind = (path: string): "file" | "directory" | "socket" | null => {
        try { const stat = statSync(path); return stat.isDirectory() ? "directory" : stat.isFile() ? "file" : stat.isSocket() ? "socket" : null; } catch { return null; }
      };
      const args = bubblewrapArguments(paths, { command: launch.command, args: launch.args, cwd, ...(launch.env.XDG_RUNTIME_DIR ? { runtimeDir: launch.env.XDG_RUNTIME_DIR } : {}) }, kind, realpathSync);
      const hooks = projectHooks(cwd);
      const gitDir = dirname(hooks);
      const mounts = args.slice(0, args.indexOf("--"));
      const count = this.linuxGitMounts.get(gitDir);
      if (count !== undefined || (!existsSync(gitDir) && mounts.some((arg, i) => arg === "--tmpfs" && mounts[i + 1] === hooks))) {
        this.linuxGitMounts.set(gitDir, (count ?? 0) + 1);
        gitMount = gitDir;
      }
      return { command: this.bubblewrap!, args, env, cleanup };
    } catch (error) {
      cleanup();
      if (error instanceof LaunchRefusal) throw error;
      throw new LaunchRefusal(`agent isolation could not be set up: ${error instanceof Error ? error.message : String(error)} The agent was not started without it.`);
    }
  }

  private releaseGitMount(gitDir: string): void {
    const count = this.linuxGitMounts.get(gitDir);
    if (count === undefined) return;
    if (count > 1) this.linuxGitMounts.set(gitDir, count - 1);
    else {
      this.linuxGitMounts.delete(gitDir);
      removeMountPoint(gitDir);
    }
  }

  /** Null when bubblewrap can start here; cached, so a launch costs one check at most once a minute. */
  private bubblewrapFailure(bwrap: string): string | null {
    const now = (this.options.now ?? Date.now)();
    const last = this.bubblewrapCheck;
    if (last && last.path === bwrap && (last.failure === null || now - last.at < BUBBLEWRAP_PROBE_RETRY_MS)) return last.failure;
    let failure: string | null;
    try { failure = (this.options.bubblewrapProbe ?? probeBubblewrap)(bwrap); } catch (error) { failure = error instanceof Error ? error.message : String(error); }
    this.bubblewrapCheck = { path: bwrap, failure, at: now };
    return failure;
  }

  private enabled(): boolean {
    try { return this.options.enabled() !== false; } catch { return true; }
  }
}

/** Ask Git for the hooks path used by the host, including linked worktrees and relative core.hooksPath. */
function repositoryHooks(cwd: string, env: Readonly<Record<string, string | undefined>>, activeMounts?: ReadonlyMap<string, number>): { resolved: string; specified: string } | undefined {
  for (let parent = cwd; ; parent = dirname(parent)) {
    const gitDir = join(parent, ".git");
    // An empty directory has no Git metadata. With children, ignore only active mount destinations we own.
    if (lstatSync(gitDir, { throwIfNoEntry: false })
      && !(activeMounts && emptyGitMountPoint(gitDir, activeMounts.has(gitDir)))) break;
    if (parent === dirname(parent)) return undefined;
  }
  const readPath = (format: string[]): string => {
    const result = spawnSync("git", ["rev-parse", ...format, "--git-path", "hooks"], { cwd, env, encoding: "utf8", timeout: 3000 });
    const path = result.stdout?.replace(/\n$/u, "");
    if (result.status !== 0 || !path) throw new LaunchRefusal("Could not resolve the repository's Git hooks path for isolation.");
    return path;
  };
  const resolved = readPath(["--path-format=absolute"]);
  if (!isAbsolute(resolved)) throw new LaunchRefusal("Could not resolve the repository's Git hooks path for isolation.");
  // The absolute form dereferences symlinks. The default form preserves the configured spelling.
  return { resolved, specified: activeMounts ? readPath([]) : resolved };
}

/** A genuine Git directory, symlink, or nonempty mount target must never be mistaken for a placeholder. */
function emptyGitMountPoint(gitDir: string, allowMountDirectories: boolean): boolean {
  try {
    return lstatSync(gitDir).isDirectory() && readdirSync(gitDir, { withFileTypes: true }).every((entry) =>
      allowMountDirectories && (entry.name === "hooks" || entry.name === "info")
      && entry.isDirectory() && readdirSync(join(gitDir, entry.name)).length === 0);
  } catch { return false; }
}

function removeMountPoint(gitDir: string): void {
  if (!emptyGitMountPoint(gitDir, true)) return;
  try {
    for (const name of readdirSync(gitDir)) rmdirSync(join(gitDir, name));
    rmdirSync(gitDir);
  } catch { /* not empty, or already gone */ }
}

/** Check the entry without following it, even if a parent has a second spelling. */
function hasWritableSymlink(path: string, cwd: string, writable: readonly string[]): boolean {
  const absolute = isAbsolute(path) ? path : cwd + "/" + path;
  for (let current = absolute.replace(/\/+$/u, ""); current !== dirname(current); current = dirname(current)) {
    if (!lstatSync(current, { throwIfNoEntry: false })?.isSymbolicLink()) continue;
    for (const parent of spellings(dirname(current))) {
      // A write grant rooted at the symlink only covers its directory contents, not the name in this parent.
      if (writable.some(root => parent === root || parent.startsWith(root.replace(/\/+$/u, "") + "/"))) return true;
    }
  }
  return false;
}

/** Starts `true` under bubblewrap with the namespaces a launch gets: null when it runs, else bubblewrap's first line. */
export function probeBubblewrap(bwrap: string): string | null {
  const result = spawnSync(bwrap, ["--die-with-parent", "--unshare-pid", "--unshare-ipc", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "true"], {
    stdio: ["ignore", "ignore", "pipe"],
    encoding: "utf8",
    timeout: 5_000
  });
  if (result.status === 0) return null;
  const said = (result.stderr ?? "").split("\n").map((line) => line.trim()).find(Boolean);
  const detail = said ?? result.error?.message ?? (result.signal ? `stopped by ${result.signal}` : `exit code ${String(result.status)}`);
  return detail.length > 200 ? `${detail.slice(0, 199)}…` : detail;
}

function findOnPath(name: string, exists: (path: string) => boolean): string | null {
  for (const folder of (process.env.PATH ?? "").split(delimiter)) {
    if (!folder) continue;
    const candidate = join(folder, name);
    if (exists(candidate)) return candidate;
  }
  for (const folder of ["/usr/bin", "/usr/local/bin", "/bin"]) {
    const candidate = join(folder, name);
    if (exists(candidate)) return candidate;
  }
  return null;
}

/** The folder of a session's control grant, from the launch environment (it is readable inside the layer). */
export function controlGrantFolder(env: Readonly<Record<string, string | undefined>>): string | null {
  const connection = env.CANVASTTY_CONTROL_CONNECTION;
  return connection ? dirname(connection) : null;
}
