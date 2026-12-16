import { accessSync, constants, realpathSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { posix, win32 } from "node:path";
import { windowsBatchShellCommand } from "../../agent-runtime/windows-batch.mjs";
import { connectedLaunchEnvironment } from "../../agent-runtime/launch-environment.mjs";
import type { AgentCliAvailability, AgentProviderId } from "../../shared/contracts.ts";

// A provider ID and the executable names it may install as are independent
// facts: MiniMax Code ships as `mcode`, Cursor as `agent`. Definitions keep
// that mapping declarative so new providers never grow resolution special
// cases.
export type ProviderCliKnownDirectoryRoot = "home" | "windows-local-appdata";

export interface ProviderCliKnownDirectory {
  root: ProviderCliKnownDirectoryRoot;
  segments: readonly string[];
}

export interface ProviderCliDefinition {
  id: AgentProviderId;
  commands: readonly string[];
  knownDirectories?: readonly ProviderCliKnownDirectory[];
}

function defineProviderCli(
  id: AgentProviderId,
  commands: readonly string[],
  knownDirectories?: readonly ProviderCliKnownDirectory[]
): ProviderCliDefinition {
  return Object.freeze({
    id,
    commands: Object.freeze([...commands]),
    ...(knownDirectories
      ? { knownDirectories: Object.freeze(knownDirectories.map((directory) => Object.freeze(directory))) }
      : {})
  });
}

const PROVIDER_CLI_DEFINITIONS: Readonly<Record<AgentProviderId, ProviderCliDefinition>> = Object.freeze({
  codex: defineProviderCli("codex", ["codex"], [
    { root: "windows-local-appdata", segments: ["Programs", "OpenAI", "Codex", "bin"] }
  ]),
  claude: defineProviderCli("claude", ["claude"]),
  qwen: defineProviderCli("qwen", ["qwen"]),
  kimi: defineProviderCli("kimi", ["kimi"], [{ root: "home", segments: [".kimi-code", "bin"] }]),
  opencode: defineProviderCli("opencode", ["opencode"], [{ root: "home", segments: [".opencode", "bin"] }]),
  hermes: defineProviderCli("hermes", ["hermes"]),
  grok: defineProviderCli("grok", ["grok"], [{ root: "home", segments: [".grok", "bin"] }]),
  omp: defineProviderCli("omp", ["omp"]),
  pi: defineProviderCli("pi", ["pi"]),
  // Prefer the unique spelling across PATH. Generic agent requires a verified
  // Cursor real path or an explicit user override; Grok also installs agent.
  cursor: defineProviderCli("cursor", ["cursor-agent", "agent"]),
  // MiniMax Code (@minimax-ai/code) installs its TUI as `mcode`.
  minimax: defineProviderCli("minimax", ["mcode"], [{ root: "home", segments: [".minimax-code", "bin"] }]),
  devin: defineProviderCli("devin", ["devin"]),
  // Google Antigravity CLI installs as `agy` (Gemini CLI's successor).
  antigravity: defineProviderCli("antigravity", ["agy"])
});

const PROVIDER_CLI_IDS: readonly AgentProviderId[] = Object.freeze(
  Object.keys(PROVIDER_CLI_DEFINITIONS) as AgentProviderId[]
);

export function providerCommandName(provider: AgentProviderId): string {
  return PROVIDER_CLI_DEFINITIONS[provider].commands[0]!;
}

export type ProviderCliLauncher = "native" | "batch";
export type ProviderCliRejectionReason = "missing" | "not-file" | "not-executable" | "unsupported-launcher" | "unverified-identity";

export interface ProviderCliCheck {
  path: string;
  result: "selected" | ProviderCliRejectionReason;
}

export interface AvailableProviderCli {
  state: "available";
  provider: AgentProviderId;
  executable: string;
  launcher: ProviderCliLauncher;
  commandPrompt?: string;
  environment: Readonly<Record<string, string>>;
  checked: readonly ProviderCliCheck[];
}

export interface UnavailableProviderCli {
  state: "unavailable";
  provider: AgentProviderId;
  reason: "cli-not-found";
  checked: readonly ProviderCliCheck[];
  diagnostic: string;
}

export type ProviderCliResolution = AvailableProviderCli | UnavailableProviderCli;

export interface ProviderCliRegistry {
  get(provider: AgentProviderId): ProviderCliResolution;
  snapshot(): Readonly<Record<AgentProviderId, ProviderCliResolution>>;
  refresh(): Readonly<Record<AgentProviderId, ProviderCliResolution>>;
  setOverrides(overrides: Partial<Record<AgentProviderId, string>>): Readonly<Record<AgentProviderId, ProviderCliResolution>>;
}

export function providerCliAvailability(registry: ProviderCliRegistry): AgentCliAvailability {
  return Object.fromEntries(PROVIDER_CLI_IDS.map((provider) => [
    provider,
    registry.get(provider).state === "available"
  ])) as AgentCliAvailability;
}

interface ProviderCliRegistryOptions {
  platform?: NodeJS.Platform;
  environment?: Readonly<NodeJS.ProcessEnv>;
  homeDirectory?: string;
  startupDirectory?: string;
  overrides?: Partial<Record<AgentProviderId, string>>;
  platformRoot?: string;
  definitions?: readonly ProviderCliDefinition[];
  inspectCandidate?: (path: string, platform: NodeJS.Platform) => ProviderCliRejectionReason | null;
  directoryExists?: (path: string) => boolean;
}

const WINDOWS_NATIVE_EXTENSIONS = [".exe", ".com"] as const;
const WINDOWS_BATCH_EXTENSIONS = [".cmd", ".bat"] as const;

export function createProviderCliRegistry(options: ProviderCliRegistryOptions = {}): ProviderCliRegistry {
  const platform = options.platform ?? process.platform;
  const environment = options.environment ?? process.env;
  const homeDirectory = options.homeDirectory ?? homedir();
  const startupDirectory = options.startupDirectory ?? process.cwd();
  const pathKey = environmentPathKey(environment);
  const inputDirectories = pathEntries(environment[pathKey], platform, startupDirectory);
  const platformDirectories = defaultPlatformDirectories(platform, options.platformRoot);
  const sharedDirectories = sharedUserDirectories(platform, environment, homeDirectory);
  const definitions = normalizeProviderCliDefinitions(options.definitions);
  let userOverrides: Partial<Record<AgentProviderId, string>> = {};
  const resolveAll = (): Readonly<Record<AgentProviderId, ProviderCliResolution>> => {
    // Every provider checks every search directory for its commands: about 500
    // candidate paths on a normal PATH, most of them in directories that do not
    // exist (per-provider install locations). Each directory is checked once per
    // resolution, and a candidate in a missing one is "missing" without its own
    // stat, the answer the stat would give.
    const knownDirectories = new Map<string, boolean>();
    const directoryExistsOnce = (directory: string): boolean => {
      let exists = knownDirectories.get(directory);
      if (exists === undefined) {
        exists = isDirectory(directory);
        knownDirectories.set(directory, exists);
      }
      return exists;
    };
    const directoryExists = options.directoryExists ?? directoryExistsOnce;
    const inspectCandidate = options.inspectCandidate ?? ((path: string, candidatePlatform: NodeJS.Platform) => (
      directoryExistsOnce((candidatePlatform === "win32" ? win32 : posix).dirname(path))
        ? inspectProviderCandidate(path, candidatePlatform)
        : "missing"
    ));
    const childDirectories = uniquePaths(
      [...inputDirectories, ...platformDirectories, ...sharedDirectories].filter(directoryExists),
      platform
    );
    const childPath = childDirectories.join(platform === "win32" ? ";" : ":");
    const mergedOverrides = { ...userOverrides, ...options.overrides };
    const resolutions = Object.fromEntries(definitions.map((definition) => {
      const providerDirectories = uniquePaths([
        ...inputDirectories,
        ...platformDirectories,
        ...knownProviderDirectories(definition, platform, environment, homeDirectory),
        ...sharedDirectories
      ], platform);
      return [definition.id, resolveProviderCli({
        provider: definition.id,
        commands: definition.commands,
        platform,
        environment,
        override: normalizeOverride(
          mergedOverrides[definition.id],
          platform,
          startupDirectory,
          homeDirectory,
          providerDirectories,
          inspectCandidate
        ),
        directories: providerDirectories,
        pathKey,
        childPath,
        inspectCandidate
      })];
    })) as Record<AgentProviderId, ProviderCliResolution>;
    for (const definition of definitions) Object.freeze(resolutions[definition.id]);
    return Object.freeze(resolutions);
  };
  let resolutions = resolveAll();
  return Object.freeze({
    get(provider: AgentProviderId): ProviderCliResolution {
      return resolutions[provider];
    },
    snapshot(): Readonly<Record<AgentProviderId, ProviderCliResolution>> {
      return resolutions;
    },
    refresh(): Readonly<Record<AgentProviderId, ProviderCliResolution>> {
      resolutions = resolveAll();
      return resolutions;
    },
    setOverrides(overrides: Partial<Record<AgentProviderId, string>>): Readonly<Record<AgentProviderId, ProviderCliResolution>> {
      userOverrides = { ...overrides };
      resolutions = resolveAll();
      return resolutions;
    }
  });
}

interface ResolveProviderCliInput {
  provider: AgentProviderId;
  commands: readonly string[];
  platform: NodeJS.Platform;
  environment: Readonly<NodeJS.ProcessEnv>;
  override?: string;
  directories: string[];
  pathKey: string;
  childPath: string;
  inspectCandidate: (path: string, platform: NodeJS.Platform) => ProviderCliRejectionReason | null;
}

function resolveProviderCli(input: ResolveProviderCliInput): ProviderCliResolution {
  const candidates = input.override
    ? [input.override, ...providerCandidates(input.commands, input.directories, input.platform, input.provider === "cursor")]
    : providerCandidates(input.commands, input.directories, input.platform, input.provider === "cursor");
  const checked: ProviderCliCheck[] = [];

  for (const candidate of uniquePaths(candidates, input.platform)) {
    const absoluteCandidate = candidate;
    const rejection = input.inspectCandidate(absoluteCandidate, input.platform);
    if (rejection) {
      checked.push({ path: absoluteCandidate, result: rejection });
      continue;
    }
    if (input.provider === "cursor" && /(?:^|[\\/])agent(?:\.(?:exe|com|cmd|bat))?$/iu.test(absoluteCandidate) && absoluteCandidate !== input.override && !verifiedCursorPath(absoluteCandidate)) {
      checked.push({ path: absoluteCandidate, result: "unverified-identity" });
      continue;
    }
    const launcher = launcherKind(absoluteCandidate, input.platform);
    if (!launcher) {
      checked.push({ path: absoluteCandidate, result: "unsupported-launcher" });
      continue;
    }
    const commandPrompt = launcher === "batch"
      ? resolveWindowsCommandPrompt(input.environment, input.inspectCandidate)
      : undefined;
    if (launcher === "batch" && !commandPrompt) {
      checked.push({ path: absoluteCandidate, result: "unsupported-launcher" });
      continue;
    }
    checked.push({ path: absoluteCandidate, result: "selected" });
    const environmentPath = childPathWithExecutable(input.childPath, absoluteCandidate, input.platform);
    return Object.freeze({
      state: "available",
      provider: input.provider,
      executable: absoluteCandidate,
      launcher,
      ...(commandPrompt ? { commandPrompt } : {}),
      environment: Object.freeze({ [input.pathKey]: environmentPath }),
      checked: freezeChecks(checked)
    });
  }

  const unavailable: UnavailableProviderCli = {
    state: "unavailable",
    provider: input.provider,
    reason: "cli-not-found",
    checked: freezeChecks(checked),
    diagnostic: providerCliDiagnostic(input.provider, checked)
  };
  return Object.freeze(unavailable);
}

function providerCliDiagnostic(provider: AgentProviderId, checked: readonly ProviderCliCheck[]): string {
  const paths = checked.length === 0
    ? "  (no candidate paths were available)"
    : checked.map((candidate) => `  - ${candidate.path}: ${candidate.result}`).join("\n");
  return [
    `${providerLabel(provider)} CLI was not found.`,
    "Install the CLI, then use Check again in Agents settings to refresh CanvasTTY.",
    "Checked paths:",
    paths
  ].join("\n");
}

export interface ProviderChildProcessLaunch {
  command: string;
  args: string[];
  environment: Readonly<Record<string, string>>;
  windowsVerbatimArguments?: boolean;
}

export function providerChildProcessLaunch(
  resolution: AvailableProviderCli,
  args: string[]
): ProviderChildProcessLaunch {
  const environment = connectedLaunchEnvironment(resolution.environment);
  if (resolution.launcher === "native") {
    return { command: resolution.executable, args, environment };
  }
  if (!resolution.commandPrompt) throw new Error("A Windows batch provider requires cmd.exe.");
  return {
    command: resolution.commandPrompt,
    args: ["/d", "/s", "/c", windowsBatchShellCommand(resolution.executable, args)],
    environment,
    windowsVerbatimArguments: true
  };
}

export function providerTerminalBatchCommandLine(executable: string, args: string[]): string {
  return `/d /s /c ${windowsBatchShellCommand(executable, args)}`;
}


function providerCandidates(commands: readonly string[], directories: string[], platform: NodeJS.Platform, commandFirst = false): string[] {
  const path = platform === "win32" ? win32 : posix;
  const extensions = platform === "win32"
    ? [...WINDOWS_NATIVE_EXTENSIONS, ...WINDOWS_BATCH_EXTENSIONS]
    : [""];
  const candidate = (directory: string, command: string): string[] => {
    if (platform === "win32" && launcherKind(command, platform) !== null) {
      return [path.join(directory, command)];
    }
    return extensions.map((extension) => path.join(directory, `${command}${extension}`));
  };
  return commandFirst ? commands.flatMap((command) => directories.flatMap((directory) => candidate(directory, command)))
    : directories.flatMap((directory) => commands.flatMap((command) => candidate(directory, command)));
}

function launcherKind(path: string, platform: NodeJS.Platform): ProviderCliLauncher | null {
  if (platform !== "win32") return "native";
  const extension = win32.extname(path).toLowerCase();
  if (WINDOWS_NATIVE_EXTENSIONS.includes(extension as (typeof WINDOWS_NATIVE_EXTENSIONS)[number])) return "native";
  if (WINDOWS_BATCH_EXTENSIONS.includes(extension as (typeof WINDOWS_BATCH_EXTENSIONS)[number])) return "batch";
  return null;
}

function inspectProviderCandidate(path: string, platform: NodeJS.Platform): ProviderCliRejectionReason | null {
  let stats;
  try {
    stats = statSync(path);
  } catch {
    return "missing";
  }
  if (!stats.isFile()) return "not-file";
  if (platform !== "win32") {
    try {
      accessSync(path, constants.X_OK);
    } catch {
      return "not-executable";
    }
  }
  return null;
}

function defaultPlatformDirectories(platform: NodeJS.Platform, platformRoot = "/"): string[] {
  if (platform === "darwin") {
    return [posix.join(platformRoot, "opt", "homebrew", "bin"), posix.join(platformRoot, "usr", "local", "bin")];
  }
  if (platform === "win32") return [];
  return [posix.join(platformRoot, "usr", "local", "bin"), posix.join(platformRoot, "usr", "bin"), posix.join(platformRoot, "bin")];
}

function knownProviderDirectories(
  definition: ProviderCliDefinition,
  platform: NodeJS.Platform,
  environment: Readonly<NodeJS.ProcessEnv>,
  homeDirectory: string
): string[] {
  const path = platform === "win32" ? win32 : posix;
  const directories: string[] = [];
  for (const known of definition.knownDirectories ?? []) {
    switch (known.root) {
      case "home":
        directories.push(path.join(homeDirectory, ...known.segments));
        break;
      case "windows-local-appdata": {
        if (platform !== "win32") break;
        const localAppData = environment.LOCALAPPDATA ?? path.join(homeDirectory, "AppData", "Local");
        directories.push(path.join(localAppData, ...known.segments));
        break;
      }
    }
  }
  return directories;
}

function normalizeProviderCliDefinitions(
  definitions: readonly ProviderCliDefinition[] | undefined
): readonly ProviderCliDefinition[] {
  if (!definitions) return PROVIDER_CLI_IDS.map((id) => PROVIDER_CLI_DEFINITIONS[id]);
  const seen = new Set<AgentProviderId>();
  for (const definition of definitions) {
    if (definition.commands.length === 0) {
      throw new Error(`Provider ${definition.id} must declare at least one CLI command.`);
    }
    if (seen.has(definition.id)) {
      throw new Error(`Provider ${definition.id} is declared more than once.`);
    }
    seen.add(definition.id);
  }
  return definitions;
}

function sharedUserDirectories(
  platform: NodeJS.Platform,
  environment: Readonly<NodeJS.ProcessEnv>,
  homeDirectory: string
): string[] {
  const path = platform === "win32" ? win32 : posix;
  const directories = [
    path.join(homeDirectory, ".local", "bin"),
    path.join(homeDirectory, ".npm-global", "bin"),
    path.join(homeDirectory, ".bun", "bin"),
    path.join(homeDirectory, ".cargo", "bin")
  ];
  if (platform === "win32") {
    const appData = environment.APPDATA ?? path.join(homeDirectory, "AppData", "Roaming");
    directories.push(path.join(appData, "npm"));
  }
  return directories;
}

function resolveWindowsCommandPrompt(
  environment: Readonly<NodeJS.ProcessEnv>,
  inspectCandidate: ResolveProviderCliInput["inspectCandidate"]
): string | null {
  return windowsCommandPromptPath(environment, (path) => inspectCandidate(path, "win32") === null);
}

/**
 * cmd.exe for batch providers and the terminal fallback: ComSpec, then
 * %SystemRoot%\System32\cmd.exe. PATH is never searched, so a cmd.exe in a
 * project folder or another PATH entry cannot stand in for it.
 */
export function windowsCommandPromptPath(
  environment: Readonly<NodeJS.ProcessEnv>,
  usable: (path: string) => boolean
): string | null {
  const configured = environment.ComSpec || environment.COMSPEC;
  if (configured && usable(configured)) return configured;
  const systemRoot = environment.SystemRoot || environment.WINDIR;
  if (!systemRoot) return null;
  const candidate = win32.join(systemRoot, "System32", "cmd.exe");
  return usable(candidate) ? candidate : null;
}

function pathEntries(value: string | undefined, platform: NodeJS.Platform, startupDirectory: string): string[] {
  if (!value) return [];
  const path = platform === "win32" ? win32 : posix;
  return value.split(platform === "win32" ? ";" : ":")
    .map((entry) => entry.trim().replace(/^"|"$/g, ""))
    .filter(Boolean)
    .map((entry) => path.isAbsolute(entry) ? path.normalize(entry) : path.resolve(startupDirectory, entry));
}

function normalizeOverride(
  override: string | undefined,
  platform: NodeJS.Platform,
  startupDirectory: string,
  homeDirectory: string,
  directories: readonly string[],
  inspectCandidate: (path: string, platform: NodeJS.Platform) => ProviderCliRejectionReason | null
): string | undefined {
  const trimmed = override?.trim();
  if (!trimmed) return undefined;
  const path = platform === "win32" ? win32 : posix;
  const expanded = trimmed === "~"
    ? homeDirectory
    : (trimmed.startsWith("~/") || (platform === "win32" && trimmed.startsWith("~\\")))
      ? path.join(homeDirectory, trimmed.slice(2))
      : trimmed;
  if (path.isAbsolute(expanded)) return path.normalize(expanded);
  if (!expanded.includes("/") && !expanded.includes("\\")) {
    for (const candidate of providerCandidates([expanded], [...directories], platform, false)) {
      if (inspectCandidate(candidate, platform) === null) return candidate;
    }
  }
  return path.resolve(startupDirectory, expanded);
}

function childPathWithExecutable(childPath: string, executable: string, platform: NodeJS.Platform): string {
  const path = platform === "win32" ? win32 : posix;
  const entries = childPath ? childPath.split(platform === "win32" ? ";" : ":") : [];
  return uniquePaths([...entries, path.dirname(executable)], platform).join(platform === "win32" ? ";" : ":");
}

function freezeChecks(checks: ProviderCliCheck[]): readonly ProviderCliCheck[] {
  checks.forEach(Object.freeze);
  return Object.freeze(checks);
}

function uniquePaths(paths: string[], platform: NodeJS.Platform): string[] {
  const path = platform === "win32" ? win32 : posix;
  const seen = new Set<string>();
  return paths.filter((entry) => {
    const normalized = platform === "win32" ? path.normalize(entry).toLowerCase() : path.normalize(entry);
    if (seen.has(normalized)) return false;
    seen.add(normalized);
    return true;
  });
}

function environmentPathKey(environment: Readonly<NodeJS.ProcessEnv>): string {
  return Object.keys(environment).find((key) => key.toLowerCase() === "path") ?? "PATH";
}

function isDirectory(path: string): boolean {
  try {
    return statSync(path).isDirectory();
  } catch {
    return false;
  }
}

function providerLabel(provider: AgentProviderId): string {
  if (provider === "opencode") return "OpenCode";
  if (provider === "qwen") return "Qwen Code";
  if (provider === "grok") return "Grok Build";
  if (provider === "omp") return "OMP";
  if (provider === "pi") return "Pi";
  return `${provider[0].toUpperCase()}${provider.slice(1)}`;
}

function verifiedCursorPath(path: string): boolean {
  try { return /(?:^|[\\/])(?:\.cursor|cursor-agent|cursor)(?:[\\/])/iu.test(realpathSync(path)); } catch { return false; }
}
