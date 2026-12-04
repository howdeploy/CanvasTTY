import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const renderer = fileURLToPath(new URL("../scripts/render-homebrew-cask.mjs", import.meta.url));
const run = (...args) => spawnSync(process.execPath, [renderer, ...args], { encoding: "utf8" });

async function fixture(t) {
  const directory = await mkdtemp(join(tmpdir(), "ctty-homebrew-"));
  t.after(() => rm(directory, { recursive: true, force: true }));
  return directory;
}

test("renders deterministic casks for stable and hotfix DMGs", async (t) => {
  const directory = await fixture(t);
  for (const version of ["1.2.3", "1.2.3-hotfix.1"]) {
    const asset = `CanvasTTY-${version}-mac-arm64.dmg`;
    const path = join(directory, asset);
    await writeFile(path, "abc");
    const { stdout, stderr, status } = run(`v${version}`, path);
    assert.equal(status, 0, stderr);
    assert.ok(stdout.includes(`version "${version}"`));
    assert.ok(stdout.includes(`releases/download/v${version}/${asset}`));
    assert.ok(stdout.includes('sha256 "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"'));
    assert.ok(stdout.includes('depends_on macos: :monterey'));
    assert.ok(stdout.includes('depends_on arch: :arm64'));
    assert.ok(stdout.includes('auto_updates true'));
    assert.ok(stdout.includes('app "CanvasTTY.app"'));
    assert.equal(run(`v${version}`, path).stdout, stdout);
  }
});

test("rejects beta tags, mismatched names, empty files and non-files", async (t) => {
  const directory = await fixture(t);
  const expected = join(directory, "CanvasTTY-1.2.3-mac-arm64.dmg");
  assert.match(run("v1.2.3-beta2", expected).stderr, /Expected a stable release tag/u);
  assert.match(run("v1.2.3", join(directory, "other.dmg")).stderr, /Expected release asset/u);
  await writeFile(expected, "");
  assert.match(run("v1.2.3", expected).stderr, /Empty or invalid release asset/u);
  await rm(expected);
  await mkdir(expected);
  assert.match(run("v1.2.3", expected).stderr, /Empty or invalid release asset/u);
});
