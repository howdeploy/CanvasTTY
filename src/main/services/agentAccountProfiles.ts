import { homedir } from "node:os";
import { isAbsolute, join, normalize } from "node:path";
import type { AgentAccountProfile, AgentCliAvailability } from "../../shared/contracts.ts";
import { AGENT_ACCOUNT_HOME_VARIABLES } from "../../shared/agentAccountProfiles.ts";
import { createProviderCliRegistry, providerCliAvailability, type ProviderCliRegistry, type ProviderCliResolution } from "./providerCliRegistry.ts";
import { envKey } from "./LaunchPipeline.ts";

export function accountProfileHome(profile: AgentAccountProfile, home = homedir()): string {
  const path = profile.homePath.startsWith("~/") ? join(home, profile.homePath.slice(2)) : profile.homePath;
  if (!isAbsolute(path)) throw new Error("Account home must be an absolute path on this computer.");
  return normalize(path);
}

export function accountProfileEnvironment(profile: AgentAccountProfile): Record<string, string> {
  const key = AGENT_ACCOUNT_HOME_VARIABLES[profile.provider];
  if (!key) throw new Error("This agent does not support a separate account home.");
  const path = accountProfileHome(profile);
  // Claude's separate config also owns its credential store on macOS.
  return { [key]: path, ...(profile.provider === "claude" ? { CLAUDE_SECURESTORAGE_CONFIG_DIR: path } : {}) };
}

/** A named subscription uses its own login, rather than a key/endpoint inherited from the app's shell. */
export function accountProfileBaseEnvironment(
  profile: AgentAccountProfile,
  environment: Readonly<Record<string, string | undefined>> = process.env,
  platform: NodeJS.Platform = process.platform
): Record<string, string> {
  const result: Record<string, string> = Object.fromEntries(
    Object.entries(environment).filter((entry): entry is [string, string] => typeof entry[1] === "string")
  );
  const keys = new Set(accountProfileProtectedEnvironment(profile).map(key => envKey(key, platform)));
  for (const key of Object.keys(result)) if (keys.has(envKey(key, platform))) delete result[key];
  return { ...result, ...accountProfileEnvironment(profile) };
}

function accountProfileProtectedEnvironment(profile: AgentAccountProfile): string[] {
  return profile.provider === "codex"
    ? ["CODEX_HOME", "OPENAI_API_KEY", "CODEX_API_KEY", "OPENAI_BASE_URL"]
    : ["CLAUDE_CONFIG_DIR", "CLAUDE_SECURESTORAGE_CONFIG_DIR", "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_BASE_URL", "ANTHROPIC_CUSTOM_HEADERS",
      "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY"];
}

/** A plugin may add tools/settings, but must not change the account displayed on the card. */
export function assertAccountProfileContribution(
  profile: AgentAccountProfile,
  contribution: { args: readonly string[]; env: Readonly<Record<string, string>> },
  platform: NodeJS.Platform = process.platform
): void {
  const protectedKeys = new Set(accountProfileProtectedEnvironment(profile).map(key => envKey(key, platform)));
  const hasProtectedEnvironment = (env: object): boolean => Object.keys(env).some(key => protectedKeys.has(envKey(key, platform)));
  const refuse = (): never => { throw new Error("A plugin cannot replace the selected account profile's authentication or backend."); };
  if (hasProtectedEnvironment(contribution.env)) refuse();
  for (let i = 0; i < contribution.args.length; i++) {
    const arg = contribution.args[i];
    if (profile.provider === "codex") {
      if (arg.startsWith("-p") || arg === "--profile" || arg.startsWith("--profile=")) refuse();
      if (arg === "cloud" || ["--cloud", "--oss", "--local-provider", "--remote", "--remote-auth-token-env"].includes(arg.split("=", 1)[0])) refuse();
      const setting = arg === "-c" || arg === "--config" ? contribution.args[++i]
        : arg.startsWith("--config=") ? arg.slice(9) : arg.startsWith("-c") ? arg.slice(2) : undefined;
      if (setting) {
        const key = setting.slice(0, setting.indexOf("=")).trim();
        // Native-account contributions use ordinary unquoted root keys, so TOML escapes cannot hide an auth override.
        const root = /^([a-zA-Z_][a-zA-Z0-9_-]*)\s*(?:\.|$)/u.exec(key);
        if (!root || ["model_provider", "model_providers", "profile", "profiles", "chatgpt_base_url", "forced_login_method", "cli_auth_credentials_store"].includes(root[1])) refuse();
      }
    } else if (arg === "--settings" || arg.startsWith("--settings=")) {
      const setting = arg === "--settings" ? contribution.args[++i] : arg.slice(11);
      let config: unknown;
      try { config = JSON.parse(setting); } catch { refuse(); }
      if (!config || typeof config !== "object" || Array.isArray(config)) refuse();
      const record = config as Record<string, unknown>;
      if (record.apiKeyHelper !== undefined || record.forceLoginMethod !== undefined || record.forceLoginOrgUUID !== undefined
        || record.env && typeof record.env === "object" && hasProtectedEnvironment(record.env)) refuse();
    }
  }
}

/** Resolve a profile's explicit executable without silently falling back to another installation. */
export function accountProfileCli(registry: ProviderCliRegistry, profile: AgentAccountProfile): ProviderCliResolution {
  let cli = registry.get(profile.provider);
  if (profile.binaryPath) {
    const path = profile.binaryPath.startsWith("~/") ? join(homedir(), profile.binaryPath.slice(2)) : profile.binaryPath;
    if (!isAbsolute(path)) throw new Error("Account executable must be an absolute path.");
    cli = createProviderCliRegistry({ overrides: { [profile.provider]: path } }).get(profile.provider);
    if (cli.state === "available" && normalize(cli.executable) !== normalize(path)) {
      throw new Error("The account profile executable was not found or is not executable.");
    }
  }
  return cli.state === "available" ? { ...cli, environment: accountProfileBaseEnvironment(profile, cli.environment) } : cli;
}

export function accountProfileAvailability(registry: ProviderCliRegistry, profiles: readonly AgentAccountProfile[]): AgentCliAvailability {
  const availability = providerCliAvailability(registry);
  for (const profile of profiles) {
    if (!profile.launcherEnabled || availability[profile.provider]) continue;
    try { availability[profile.provider] = accountProfileCli(registry, profile).state === "available"; }
    catch { /* An invalid profile is reported when launched; it does not mark its CLI installed. */ }
  }
  return availability;
}
