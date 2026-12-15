import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";

import {
  DEFAULT_HERMES_PROFILE,
  hermesProfileHome,
  isValidHermesProfileName,
  listHermesProfiles
} from "../src/main/services/hermesProfiles.ts";

async function fixture(t) {
  const root = await mkdtemp(join(tmpdir(), "canvastty-hermes-profiles-"));
  t.after(() => rm(root, { recursive: true, force: true }));
  return root;
}

/** Creates a profile directory with an identity marker, the way `hermes profile create` leaves it. */
async function createProfile(root, name, options = {}) {
  const home = join(root, "profiles", name);
  await mkdir(home, { recursive: true });
  if (options.identity !== false) await writeFile(join(home, "config.yaml"), "model:\n  default: x\n");
  if (options.description) await writeFile(join(home, "profile.yaml"), `description: ${options.description}\n`);
  return home;
}

test("only names Hermes itself accepts are valid profile selectors", () => {
  for (const name of ["default", "yuta", "visor-coder", "sol", "a", "a1_b-c", "Default", "UPPER", "work.v2"]) {
    assert.equal(isValidHermesProfileName(name), true, name);
  }
  // Reserved names collide with the installation or common system binaries; Hermes rejects them,
  // so offering one would produce a launch that exits before the agent starts.
  for (const name of ["hermes", "test", "tmp", "root", "sudo", "-lead", ".hidden", "has space", "", null, 7]) {
    assert.equal(isValidHermesProfileName(name), false, String(name));
  }
});

test("default resolves to the root home and a live profile one level below", async (t) => {
  const root = await fixture(t);
  assert.equal(hermesProfileHome(root, "default"), root);
  assert.throws(() => hermesProfileHome(root, "yuta"), /Unknown Hermes profile/u);
  await createProfile(root, "yuta");
  assert.equal(hermesProfileHome(root, "yuta"), join(root, "profiles", "yuta"));
  // A rejected name must not silently become a path: this value becomes a CLI argument.
  assert.throws(() => hermesProfileHome(root, "../escape"), /Unknown Hermes profile/u);
});

test("the list leads with default and then the live named profiles in name order", async (t) => {
  const root = await fixture(t);
  await createProfile(root, "yuta", { description: "Suno-adjacent companion" });
  await createProfile(root, "visor-coder", { description: "DeepSeek SpiderSense implementation worker" });
  await createProfile(root, "sol");

  const profiles = listHermesProfiles(root);
  assert.deepEqual(profiles.map((profile) => profile.name), ["default", "sol", "visor-coder", "yuta"]);
  assert.equal(profiles[0].home, root);
  assert.equal(profiles[3].home, join(root, "profiles", "yuta"));
  assert.equal(profiles[3].description, "Suno-adjacent companion");
});

test("a directory without identity, a reserved name, and a tombstone are all skipped", async (t) => {
  const root = await fixture(t);
  await createProfile(root, "live");
  // No identity marker: `named_profile_is_live` is false, so `-p` on it would fail.
  await createProfile(root, "empty-shell", { identity: false });
  // Reserved: Hermes refuses the name outright.
  await createProfile(root, "sudo");
  // Tombstoned: the profile was deleted and Hermes marks it under profiles/.deleted.
  await createProfile(root, "gone");
  await mkdir(join(root, "profiles", ".deleted"), { recursive: true });
  await writeFile(join(root, "profiles", ".deleted", "gone"), "deleted\n");

  const names = listHermesProfiles(root).map((profile) => profile.name);
  assert.deepEqual(names, ["default", "live"]);
  for (const name of ["empty-shell", "sudo", "gone"]) {
    assert.throws(() => hermesProfileHome(root, name), /Unknown Hermes profile/u);
  }
});

test("a Hermes root with no profiles directory still offers default", async (t) => {
  const root = await fixture(t);
  const profiles = listHermesProfiles(root);
  assert.deepEqual(profiles.map((profile) => profile.name), [DEFAULT_HERMES_PROFILE]);
  assert.equal(profiles[0].home, root);
});

test("a multi-line or overlong profile description is reduced to one bounded display line", async (t) => {
  const root = await fixture(t);
  const home = await createProfile(root, "described", { identity: true });
  await writeFile(join(home, "profile.yaml"), `description: "  Quoted worker  "\nother: value\n`);
  assert.equal(listHermesProfiles(root)[1].description, "Quoted worker");

  const long = "x".repeat(400);
  await writeFile(join(home, "profile.yaml"), `description: ${long}\n`);
  const bounded = listHermesProfiles(root)[1].description;
  assert.equal(typeof bounded, "string");
  assert.ok(bounded.length <= 120, `description length ${bounded.length}`);
});

test("a profiles/default directory on disk does not duplicate the synthetic default entry", async (t) => {
  const root = await fixture(t);
  await createProfile(root, "default");
  await createProfile(root, "Work.Profile");

  const profiles = listHermesProfiles(root);
  assert.deepEqual(profiles.map((profile) => profile.name), ["default", "Work.Profile"]);
  assert.equal(profiles[0].home, root);
});

test("a dangling symlinked identity marker still counts as a live profile", async (t) => {
  const root = await fixture(t);
  const home = await createProfile(root, "cloned", { identity: false });
  await symlink(join(root, "nonexistent-target.yaml"), join(home, "config.yaml"));

  const names = listHermesProfiles(root).map((profile) => profile.name);
  assert.deepEqual(names, ["default", "cloned"]);
});
