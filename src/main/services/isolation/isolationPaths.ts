import { existsSync, realpathSync } from "node:fs";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import type { ProviderId } from "../../../shared/contracts.ts";
import { AGENT_PROVIDERS } from "../../../shared/contracts.ts";
import { otherSpellings } from "../onDiskPath.ts";
import { openCodeConfigPaths } from "../inspectedConfig.ts";

/**
 * The folders one isolated agent may write, the ones it may not read, and the sockets it may connect to. Pure: the
 * caller passes the home folder, the launch environment and CanvasTTY's own data folder, so a test (and a fake HOME)
 * decides every path.
 */
export interface IsolationPathInput {
  /** All configured native account homes; only this launch's effective home is readable. */
  accountHomes?: readonly string[];
  /** A named account must also hide this provider's default and ambient account homes. */
  namedAccount?: boolean;
  provider: ProviderId;
  /** The folder the agent works in (the project). */
  cwd: string;
  /** This launch's own temporary folder (TMPDIR inside the layer). */
  sessionTemp: string;
  /** The agent's launch environment (HOME, XDG_*, CODEX_HOME, CLAUDE_CONFIG_DIR, GROK_HOME, CanvasTTY's socket addresses). */
  env: Readonly<Record<string, string | undefined>>;
  /** Host environment captured before launch contributors; credentials there stay hidden if HOME moves. */
  hostEnvironment?: Readonly<Record<string, string | undefined>>;
  /** CanvasTTY's userData folder. */
  userDataPath: string;
  /** The session id, for its own plugin launch files and its own control grant. */
  sessionId: string;
  /** Folders under CanvasTTY's private data this launch was handed (its own control grant, its account home). */
  grantedPrivate?: readonly string[];
  /** Extra socket folders this launch may connect to (the control grant's endpoint folder). */
  socketFolders?: readonly string[];
  /** Plan: the project is readable only (the CLI's own folders stay writable). */
  readOnlyProject?: boolean;
}

export interface IsolationPaths {
  /** Writable folders (subpaths), every spelling. */
  writable: string[];
  /** Writable single files (with their `.lock` / `.tmp` / backup siblings). */
  writableFiles: string[];
  /** Folders that may be created (empty) on the way to a writable one: `~/.local/state` for `~/.local/state/opencode`. */
  creatableFolders: string[];
  /** Inside writable folders, still not writable: the repository's git config, the CLIs' own permission settings. */
  protectedWrites: string[];
  /** Permission-bearing agent directories; empty directories are neutral, unlike a fabricated build.md. */
  protectedDirectories?: string[];
  /** The project's git hook folders: only `*.sample` files may be written there (what `git init` creates). */
  gitHooks: string[];
  /**
   * The writable project folder (every spelling; none for a read-only project). No repository anywhere under it gets
   * hooks or `info/attributes` from the agent: they would run, or pick filters, outside the layer.
   */
  projectRoots: string[];
  /** Not readable at all: other agents' credentials, SSH/cloud keys, CanvasTTY's tokens and secret stores. */
  unreadable: string[];
  /** Readable again inside an unreadable folder: what this launch was handed. */
  readableAgain: string[];
  /** Folders whose Unix sockets the agent may connect to. */
  socketFolders: string[];
  /** Folders whose name starts with this prefix hold CanvasTTY's gateway sockets (token-authenticated). */
  socketPrefixes: string[];
}

/** Each provider's own state, configuration and cache folders, relative to HOME unless an env variable moves them. */
function providerFolders(provider: ProviderId, env: IsolationPathInput["env"], home: string): { folders: string[]; files: string[] } {
  const xdg = xdgFolders(env, home);
  const named = (name: string): string[] => [
    join(home, `.${name}`),
    join(xdg.config, name), join(xdg.data, name), join(xdg.state, name), join(xdg.cache, name),
    join(home, "Library", "Caches", name), join(home, "Library", "Application Support", name)
  ];
  switch (provider) {
    case "codex":
      return { folders: [env.CODEX_HOME && isAbsolute(env.CODEX_HOME) ? env.CODEX_HOME : join(home, ".codex"), ...named("codex")], files: [] };
    case "claude": {
      const config = env.CLAUDE_CONFIG_DIR && isAbsolute(env.CLAUDE_CONFIG_DIR) ? env.CLAUDE_CONFIG_DIR : join(home, ".claude");
      return {
        folders: [config, ...named("claude"), join(home, "Library", "Caches", "claude-cli-nodejs")],
        // Claude Code keeps its state next to HOME (and next to its config folder when CLAUDE_CONFIG_DIR moves it). On
        // macOS it keeps its sign-in in the login keychain, which the Security framework rewrites from inside the
        // process (a temporary `.sb-…` sibling renamed over it): refreshing the sign-in needs that one file writable.
        files: [join(home, ".claude.json"), join(config, ".claude.json"), join(home, "Library", "Keychains", "login.keychain-db")]
      };
    }
    case "grok":
      return { folders: [env.GROK_HOME && isAbsolute(env.GROK_HOME) ? env.GROK_HOME : join(home, ".grok"), ...named("grok")], files: [] };
    case "opencode":
      return { folders: named("opencode"), files: [] };
    case "hermes":
      return { folders: [env.HERMES_HOME && isAbsolute(env.HERMES_HOME) ? env.HERMES_HOME : join(home, ".hermes"), ...named("hermes")], files: [] };
    case "kimi": {
      // Kimi Code uses .kimi-code; the older CLI uses .kimi. Both remain this provider's private state.
      const moved = (name: string): string | null => { const value = env[name]; return value && isAbsolute(value) ? value : null; };
      return { folders: [moved("KIMI_CODE_HOME") ?? join(home, ".kimi-code"), moved("KIMI_SHARE_DIR") ?? join(home, ".kimi"),
        ...(moved("KIMI_HOME") ? [moved("KIMI_HOME")!] : []), ...named("kimi")], files: [] };
    }
    case "cursor":
      return { folders: [...named("cursor"), ...named("cursor-agent")], files: [] };
    case "antigravity":
      return { folders: [...named("antigravity"), join(home, ".gemini")], files: [] };
    case "terminal":
      return { folders: [], files: [] };
    default:
      return { folders: named(provider), files: [] };
  }
}

/** The variables that move a CLI's home away from where providerFolders looks. */
const HOME_VARIABLES: Partial<Record<ProviderId, readonly string[]>> = {
  codex: ["CODEX_HOME"],
  claude: ["CLAUDE_CONFIG_DIR"],
  grok: ["GROK_HOME"],
  hermes: ["HERMES_HOME"],
  kimi: ["KIMI_CODE_HOME", "KIMI_SHARE_DIR", "KIMI_HOME"],
  opencode: ["OPENCODE_CONFIG_DIR"],
  qwen: ["QWEN_HOME"]
};
/** A CLI's configuration file named by a variable (it may hold keys): unreadable to other CLIs, never writable to its own. */
const CONFIG_FILE_VARIABLES: Partial<Record<ProviderId, readonly string[]>> = { opencode: ["OPENCODE_CONFIG"] };

function movedProviderHomes(provider: ProviderId, env: IsolationPathInput["env"], variables = HOME_VARIABLES): string[] {
  return (variables[provider] ?? [])
    .map((name) => env[name])
    .filter((value): value is string => typeof value === "string" && isAbsolute(value));
}

function xdgFolders(env: IsolationPathInput["env"], home: string): { config: string; data: string; state: string; cache: string } {
  const pick = (value: string | undefined, fallback: string): string => value && isAbsolute(value) ? value : fallback;
  return {
    config: pick(env.XDG_CONFIG_HOME, join(home, ".config")),
    data: pick(env.XDG_DATA_HOME, join(home, ".local", "share")),
    state: pick(env.XDG_STATE_HOME, join(home, ".local", "state")),
    cache: pick(env.XDG_CACHE_HOME, join(home, ".cache"))
  };
}

/** Credentials and keys no agent reads inside the layer (other than its own CLI's folders, handled separately). */
function sensitiveHomeFolders(home: string, xdgConfig: string): string[] {
  return [
    ".ssh", ".aws", ".gnupg", ".azure", ".kube", ".docker", ".netrc", ".git-credentials", ".password-store",
    ".config/gh", ".config/gcloud", ".config/op", ".npmrc", ".pypirc", ".gem/credentials", ".cargo/credentials",
    ".cargo/credentials.toml", ".terraform.d/credentials.tfrc.json", ".vault-token"
  ].map((name) => join(home, name)).concat([join(xdgConfig, "gh"), join(xdgConfig, "gcloud")]);
}

/**
 * CanvasTTY's own private data under userData (the same list base protection refuses): tokens, connection records,
 * secret stores, account homes and prepared launch files. Its gateways' runtime folders stay readable: they hold
 * token-authenticated sockets and per-run hook settings the CLI must read.
 */
export function privateAppData(userDataPath: string): string[] {
  return ["agent-control", "provider-secrets.bin", "plugin-secrets", "account-homes", "github-oauth.json", "launch-runs"]
    .map((name) => join(userDataPath, name));
}

/** Every spelling of a path an agent or the kernel may use: as given, resolved through links, NFC and NFD. */
export function spellings(path: string): string[] {
  const found = new Set<string>();
  const add = (value: string): void => {
    if (!value || !isAbsolute(value)) return;
    found.add(value);
    for (const other of otherSpellings(value)) found.add(other);
  };
  add(resolve(path));
  add(realish(resolve(path)));
  return [...found];
}

/** realpath of the longest existing ancestor plus the rest, so /tmp and /var resolve to /private on macOS. */
function realish(path: string): string {
  const rest: string[] = [];
  let current = path;
  for (;;) {
    try {
      const real = realpathSync.native(current);
      return rest.length > 0 ? join(real, ...rest.reverse()) : real;
    } catch { /* go up */ }
    const parent = dirname(current);
    if (parent === current) return path;
    rest.push(current.slice(parent.length).replace(/^[\\/]+/u, ""));
    current = parent;
  }
}

export function isolationPaths(input: IsolationPathInput): IsolationPaths {
  const home = input.env.HOME && isAbsolute(input.env.HOME) ? input.env.HOME : "/nonexistent-home";
  const xdg = xdgFolders(input.env, home);
  const hostEnv = input.hostEnvironment ?? input.env;
  const hostHome = hostEnv.HOME && isAbsolute(hostEnv.HOME) ? hostEnv.HOME : home;
  const hostXdg = xdgFolders(hostEnv, hostHome);
  // One launch may name the same source in several phases. Canonicalize it once, without a stale cross-run cache.
  const spellingCache = new Map<string, string[]>();
  const pathSpellings = (path: string): string[] => {
    let found = spellingCache.get(path);
    if (!found) { found = spellings(path); spellingCache.set(path, found); }
    return found;
  };
  const all = (paths: readonly string[]): string[] => [...new Set(paths.flatMap(pathSpellings))];
  const own = providerFolders(input.provider, input.env, home);
  // A launch that moved its CLI home into CanvasTTY's account homes (an accounts plugin) or elsewhere: that folder is
  // its own state too. Only this CLI's own variables: another CLI's (inherited from the person's shell) is that CLI's.
  const movedHomes = input.provider === "opencode" && input.env.OPENCODE_CONFIG_DIR
    ? [resolve(input.cwd, input.env.OPENCODE_CONFIG_DIR)]
    : movedProviderHomes(input.provider, input.env);
  const effectiveHome = own.folders[0];
  const effectiveSpellings = effectiveHome ? pathSpellings(effectiveHome) : [];
  const defaultAccountHomes = !input.namedAccount ? []
    : input.provider === "codex" ? [join(home, ".codex"), join(hostHome, ".codex"), hostEnv.CODEX_HOME]
    : input.provider === "claude" ? [join(home, ".claude"), join(hostHome, ".claude"), hostEnv.CLAUDE_CONFIG_DIR, hostEnv.CLAUDE_SECURESTORAGE_CONFIG_DIR]
    : [];
  const otherAccountHomes = all([...(input.accountHomes ?? []), ...defaultAccountHomes].filter((folder): folder is string => typeof folder === "string" && isAbsolute(folder)
    && !pathSpellings(folder).some(path => effectiveSpellings.includes(path))));
  if (effectiveSpellings.some(path => otherAccountHomes.some(other => isWithin(path, other) || isWithin(other, path)))) {
    throw new Error("Configured account homes overlap; isolated accounts need separate directories.");
  }
  // Default provider folders must not re-grant a different configured account or its parent.
  const ownFolders = [...own.folders, ...movedHomes].filter(folder => !pathSpellings(folder).some(path =>
    otherAccountHomes.some(hidden => isWithin(hidden, path) || isWithin(path, hidden))));
  // Other CLIs' credentials where they are by default and where the launch environment moved them (their own home
  // variables, XDG_*): an exported GROK_HOME is where Grok's sign-in really is.
  const hides = (folder: string): boolean => [home, input.cwd].some((kept) => isWithin(kept, folder));
  const others = AGENT_PROVIDERS.filter((provider) => provider !== input.provider)
    .flatMap((provider) => {
      const defaults = providerFolders(provider, {}, home);
      const moved = providerFolders(provider, input.env, home);
      return [...defaults.folders, ...defaults.files, ...moved.folders, ...moved.files,
        ...movedProviderHomes(provider, input.env), ...movedProviderHomes(provider, input.env, CONFIG_FILE_VARIABLES)];
    })
    // A folder another CLI shares with this one (~/.cache/<name> never overlaps; .gemini could) stays this CLI's; a
    // variable pointing at HOME or above the project would hide them, so it is not followed.
    .filter((folder) => !ownFolders.includes(folder) && !hides(folder));
  const privateData = privateAppData(input.userDataPath);
  const grants = [...(input.grantedPrivate ?? []), join(input.userDataPath, "launch-runs", safeSegment(input.sessionId))];
  const project = input.cwd;
  const trustedOwn = providerFolders(input.provider, {}, hostHome);
  const trustedOthers = AGENT_PROVIDERS.filter((provider) => provider !== input.provider).flatMap((provider) => {
    const defaults = providerFolders(provider, {}, hostHome);
    const configured = providerFolders(provider, hostEnv, hostHome);
    return [...defaults.folders, ...defaults.files, ...configured.folders, ...configured.files,
      ...movedProviderHomes(provider, hostEnv), ...movedProviderHomes(provider, hostEnv, CONFIG_FILE_VARIABLES)];
  }).filter((path) => ![...trustedOwn.folders, ...trustedOwn.files].includes(path)
    && ![hostHome, input.cwd].some((kept) => isWithin(kept, path)));
  const sensitive = all([...sensitiveHomeFolders(home, xdg.config), ...sensitiveHomeFolders(hostHome, hostXdg.config), ...trustedOthers, ...otherAccountHomes]);
  if (pathSpellings(home).some((candidate) => sensitive.some((path) => isWithin(candidate, path)))) {
    throw new Error(`Launch HOME ${home} overlaps protected host credentials.`);
  }
  const privateSpellings = privateData.map((path) => ({ path, spellings: pathSpellings(path) }));
  const grantSpellings = all(grants);
  const accountRoot = join(input.userDataPath, "account-homes");
  const accountSpellings = pathSpellings(accountRoot);
  // Never re-allow a broad or aliased provider home over credentials. Account homes and this run's own
  // prepared files remain available, but only below their granted root; the root itself is never an account.
  for (const folder of ownFolders) {
    const candidates = pathSpellings(folder);
    const overlaps = (paths: readonly string[]): boolean => candidates.some((candidate) => paths.some((path) => isWithin(candidate, path) || isWithin(path, candidate)));
    if (overlaps(sensitive)) throw new Error(`CLI home ${folder} overlaps protected host credentials.`);
    for (const hidden of privateSpellings) {
      if (!overlaps(hidden.spellings)) continue;
      const withinGrant = candidates.every((candidate) => grantSpellings.some((grant) => isWithin(candidate, grant)));
      const ownAccount = hidden.path === accountRoot && candidates.every((candidate) => accountSpellings.some((base) => candidate !== base && isWithin(candidate, base)));
      if (!withinGrant && !ownAccount) throw new Error(`CLI home ${folder} overlaps protected CanvasTTY data.`);
    }
  }
  const configSources = input.provider === "opencode" ? openCodeConfigPaths(input.env, input.cwd) : { jsonFiles: [], agentDirectories: [] };
  const socketFolders = [
    ...Object.entries(input.env)
      .filter(([name, value]) => /^CANVASTTY_.*_ADDRESS$/u.test(name) && typeof value === "string" && isAbsolute(value))
      .map(([, value]) => dirname(value!)),
    ...(input.socketFolders ?? []),
    input.sessionTemp,
    join(input.userDataPath, "browser", "runtime"),
    join(input.userDataPath, "lifecycle", "runtime"),
    join(input.userDataPath, "orchestration", "runtime")
  ];
  return {
    writable: all([
      ...(input.readOnlyProject ? [] : [project]),
      input.sessionTemp,
      ...ownFolders,
      join(home, ".npm"), join(home, ".bun"), join(xdg.cache, "npm"), join(xdg.cache, "bun")
    ]),
    writableFiles: all(own.files),
    creatableFolders: all([...ownFolders, join(home, ".npm"), join(home, ".bun")].flatMap((folder) => ancestorsBelow(home, folder))),
    protectedWrites: all([
      // A repository that exists keeps its config (hooksPath, fsmonitor, filters run code when the person uses git
      // later, outside the layer); a new one may be created, which writes its config.
      ...(existsSync(join(project, ".git", "config")) ? [join(project, ".git", "config"), join(project, ".git", "config.lock")] : []),
      // These files hold the CLI's permission rules and hooks.
      ...(input.provider === "codex" || input.provider === "kimi" ? ownFolders.map((folder) => join(folder, "config.toml")) : []),
      ...(input.provider === "claude" ? ownFolders.flatMap((folder) => [join(folder, "settings.json"), join(folder, "settings.local.json")]) : []),
      ...configSources.jsonFiles
    ]),
    protectedDirectories: all(configSources.agentDirectories.flatMap((folder) => [join(folder, "agent"), join(folder, "agents")])),
    gitHooks: all([join(project, ".git", "hooks")]),
    projectRoots: input.readOnlyProject ? [] : all([project]),
    unreadable: all([...sensitive, ...others, ...privateData]),
    readableAgain: all([...grants, ...movedHomes.filter(folder => !pathSpellings(folder).some(path => otherAccountHomes.some(hidden => isWithin(hidden, path) || isWithin(path, hidden))))]),
    socketFolders: all(socketFolders),
    // The temporary folder a launch's own folder lives in (sessionTemp is <temp root>/ctty-iso-…/tmp), and /tmp: where
    // CanvasTTY's gateways put their sockets when the userData path is too long for one.
    socketPrefixes: all([dirname(dirname(realish(input.sessionTemp))), "/private/tmp", "/tmp"].map((folder) => join(folder, "ctty-")))
  };
}

/** `path` is `folder` or inside it, by the host's path rules (separators, a drive on Windows). */
function isWithin(path: string, folder: string): boolean {
  const rest = relative(folder, path);
  return rest === "" || (rest.split(sep)[0] !== ".." && !isAbsolute(rest));
}

/** The folders between `home` (exclusive) and `folder` (exclusive). */
function ancestorsBelow(home: string, folder: string): string[] {
  const found: string[] = [];
  for (let current = dirname(folder); current !== home && isWithin(current, home); current = dirname(current)) found.push(current);
  return found;
}

/** The launch pipeline's folder name for a session (LaunchPipeline.safeSegment). */
export function safeSegment(value: string): string {
  return value.replace(/[^A-Za-z0-9._-]/g, "_").replace(/^\.+/, "_").slice(0, 128) || "_";
}
