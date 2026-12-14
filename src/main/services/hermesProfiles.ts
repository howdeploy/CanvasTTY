import { lstatSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import type { HermesProfileSummary } from "../../shared/contracts.ts";

/**
 * Hermes keeps named profiles under `<hermes root>/profiles/<name>/`, each an independent
 * home (own `config.yaml`, credentials, sessions, memory). CanvasTTY must speak that layout
 * rather than invent one: `-p/--profile` re-homes the child process before it reads anything.
 *
 * The rules below mirror Hermes' own `profiles.py`/`hermes_constants.py` so a profile the
 * list offers is one the CLI will accept, and a profile the CLI accepts is one the list
 * offers. Divergence here means either a launch that dies on an unknown profile or a live
 * profile the operator cannot pick.
 */
const PROFILE_NAME_PATTERN = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;

/** `hermes_constants._PROFILE_IDENTITY_MARKERS`: a directory is a profile only with one of these. */
const IDENTITY_MARKERS = [
  "config.yaml",
  ".env",
  "SOUL.md",
  "profile.yaml",
  "auth.json",
  "state.db"
] as const;

/** `profiles._RESERVED_NAMES` minus `default`, which is this module's alias for the root home. */
const RESERVED_NAMES = new Set(["hermes", "test", "tmp", "root", "sudo"]);

const DELETED_PROFILES_DIRECTORY = ".deleted";
const MAX_PROFILE_DESCRIPTION_LENGTH = 120;

export const DEFAULT_HERMES_PROFILE = "default";

/**
 * True when Hermes would accept the string as a profile selector. `default` is included: it is
 * the documented alias for the root home, not a real directory under `profiles/`.
 */
export function isValidHermesProfileName(value: unknown): value is string {
  if (typeof value !== "string" || value.length === 0) return false;
  if (value === DEFAULT_HERMES_PROFILE) return true;
  return PROFILE_NAME_PATTERN.test(value) && !RESERVED_NAMES.has(value);
}

/**
 * The home directory a profile selector resolves to. Mirrors `resolve_profile_env`: `default`
 * is the root itself, every other name is one level down.
 */
export function hermesProfileHome(rootDirectory: string, profileName: string): string {
  if (!isValidHermesProfileName(profileName)) {
    throw new Error(`Unknown Hermes profile: ${String(profileName)}`);
  }
  return profileName === DEFAULT_HERMES_PROFILE
    ? rootDirectory
    : join(rootDirectory, "profiles", profileName);
}

/**
 * Every Hermes profile an operator can actually launch into: `default` first, then live named
 * profiles in name order. A name that is tombstoned or has no identity is skipped rather than
 * offered, because `-p <name>` against it exits before the agent ever starts.
 */
export function listHermesProfiles(
  rootDirectory: string,
  options: { readDescription?: (profileHome: string) => string | null } = {}
): HermesProfileSummary[] {
  const profiles: HermesProfileSummary[] = [{
    name: DEFAULT_HERMES_PROFILE,
    home: rootDirectory,
    label: "default"
  }];
  const profilesDirectory = join(rootDirectory, "profiles");
  if (!isDirectory(profilesDirectory)) return profiles;

  const readDescription = options.readDescription ?? readProfileDescription;
  const tombstones = tombstonedProfileNames(rootDirectory);
  let entries: string[];
  try {
    entries = readdirSync(profilesDirectory).sort();
  } catch {
    return profiles;
  }
  for (const name of entries) {
    if (!isNamedProfileName(name) || tombstones.has(name)) continue;
    const home = join(profilesDirectory, name);
    if (!isDirectory(home) || !hasIdentity(home)) continue;
    const description = readDescription(home);
    profiles.push({
      name,
      home,
      label: name,
      ...(description ? { description } : {})
    });
  }
  return profiles;
}

/** Valid non-reserved named profile under `profiles/`. Excludes `default` (the root home alias). */
function isNamedProfileName(value: string): boolean {
  return value !== DEFAULT_HERMES_PROFILE && PROFILE_NAME_PATTERN.test(value) && !RESERVED_NAMES.has(value);
}

function tombstonedProfileNames(rootDirectory: string): Set<string> {
  const deletedDirectory = join(rootDirectory, "profiles", DELETED_PROFILES_DIRECTORY);
  if (!isDirectory(deletedDirectory)) return new Set();
  try {
    return new Set(readdirSync(deletedDirectory));
  } catch {
    return new Set();
  }
}

function hasIdentity(profileHome: string): boolean {
  return IDENTITY_MARKERS.some((marker) => {
    const candidate = join(profileHome, marker);
    // A dangling symlinked marker is still an identity claim, which matches
    // `hermes_constants.named_profile_has_identity` and keeps cloned profiles listable.
    try {
      const entry = lstatSync(candidate);
      return entry.isSymbolicLink() || entry.isFile();
    } catch {
      return false;
    }
  });
}

/**
 * `profile.yaml` carries the operator-authored description. Only a short single-line string is
 * read: the value is display text in a picker, never something that steers a launch.
 */
function readProfileDescription(profileHome: string): string | null {
  const path = join(profileHome, "profile.yaml");
  let raw: string;
  try {
    raw = readFileSync(path, "utf8");
  } catch {
    return null;
  }
  const match = /^description:[ \t]*(.*)$/mu.exec(raw);
  if (!match) return null;
  const value = match[1].trim().replace(/^["']|["']$/gu, "").trim();
  if (value.length === 0) return null;
  return value.slice(0, MAX_PROFILE_DESCRIPTION_LENGTH);
}

function isDirectory(path: string): boolean {
  try {
    return statSync(path).isDirectory();
  } catch {
    return false;
  }
}