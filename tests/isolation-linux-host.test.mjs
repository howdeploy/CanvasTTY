import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { AgentIsolation, probeBubblewrap } from "../src/main/services/isolation/AgentIsolation.ts";
import { bubblewrapArguments } from "../src/main/services/isolation/bubblewrap.ts";
import { isolationPaths } from "../src/main/services/isolation/isolationPaths.ts";
import { LinuxHostPaths } from "../src/main/services/isolation/linuxHostPaths.ts";

// bubblewrap is the Linux layer: these tests build real POSIX folders (a fresh HOME) and read the arguments it would
// get. They run on macOS and Linux; Windows has no isolation layer (agent-isolation.test.mjs covers its decision).
const posixHost = { skip: process.platform === "win32" ? "bubblewrap paths are POSIX paths (Linux layer)" : false };
const BWRAP = "/usr/bin/bwrap";

async function freshHome(t) {
  const base = await realpath(await mkdtemp(join(tmpdir(), "ctty-bwrap-")));
  t.after(() => rm(base, { recursive: true, force: true }));
  const home = join(base, "h");
  const project = join(base, "p");
  const temp = join(base, "t");
  const userData = join(base, "u");
  for (const dir of [home, project, temp, userData]) await mkdir(dir, { recursive: true });
  return { base, home, project, temp, userData, env: { HOME: home, PATH: "/usr/bin:/bin" } };
}

const linux = (w, hostPaths) => new AgentIsolation({ userDataPath: w.userData, enabled: () => true, platform: "linux", bubblewrapPath: BWRAP, bubblewrapProbe: () => null,
  hostEnvironment: w.env, tempRoot: w.temp, ...(hostPaths ? { linuxHostPaths: hostPaths } : {}) });
const wrapIn = (isolation, w, provider, extra = {}) => isolation.wrap({ sessionId: "s1", provider, cwd: w.project, command: "/bin/sh",
  args: ["-c", "true"], env: { ...w.env, ...extra } });

/**
 * What the mounts in bubblewrap arguments leave the agent: for a path, the last mount whose target is the path or
 * one of its folders decides (a later mount on a folder hides what was mounted under it before). `bind` persists on
 * the host, `tmpfs` is thrown away, `ro` (the read-only root, --ro-bind) cannot be written; a missing file can be
 * created only where its folder's mount is writable.
 */
function mountFor(args, path) {
  let found = null;
  for (let i = 0; i < args.length; i++) {
    const flag = args[i];
    if (flag === "--") break;
    let target = null;
    let mode = null;
    if (flag === "--bind" || flag === "--dev-bind") { target = args[i + 2]; mode = "bind"; i += 2; }
    else if (flag === "--ro-bind") { target = args[i + 2]; mode = "ro"; i += 2; }
    else if (flag === "--tmpfs") { target = args[i + 1]; mode = "tmpfs"; i += 1; }
    else if (flag === "--proc" || flag === "--chdir") { i += 1; continue; }
    else continue;
    if (path === target || path.startsWith(`${target.replace(/\/+$/u, "")}/`)) found = { target, mode };
  }
  return found;
}
const persistsWrite = (args, path) => mountFor(args, path)?.mode === "bind";

test("bubblewrap: a missing CLI permission file inside its writable folder is protected against creation", posixHost, async (t) => {
  const w = await freshHome(t);
  // The reviewer's case: ~/.codex exists and is writable, config.toml does not exist yet.
  await mkdir(join(w.home, ".codex"));
  const wrapped = wrapIn(linux(w), w, "codex");
  const config = join(w.home, ".codex", "config.toml");
  assert.equal(await readFile(config, "utf8"), "", "an empty TOML file means the same as no file");
  const at = wrapped.args.indexOf(config);
  assert.deepEqual(wrapped.args.slice(at - 1, at + 2), ["--ro-bind", config, config]);
  assert.equal(persistsWrite(wrapped.args, config), false, "the agent cannot write the protected file");
  assert.equal(persistsWrite(wrapped.args, join(w.home, ".codex", "sessions", "rollout.jsonl")), true, "its folder stays writable");
  assert.equal(persistsWrite(wrapped.args, join(w.home, "notes.txt")), false, "HOME itself is not opened for writes");
  wrapped.cleanup();
  assert.equal(existsSync(config), false, "the placeholder goes when the launch ends");
  assert.equal(existsSync(join(w.home, ".codex")), true, "the person's folder stays");

  // Claude: both settings files, JSON placeholders.
  await mkdir(join(w.home, ".claude"));
  const claude = wrapIn(linux(w), w, "claude");
  for (const name of ["settings.json", "settings.local.json"]) {
    const path = join(w.home, ".claude", name);
    assert.equal(await readFile(path, "utf8"), "{}\n");
    assert.equal(persistsWrite(claude.args, path), false, name);
  }
  assert.equal(persistsWrite(claude.args, join(w.home, ".claude", "projects", "x.jsonl")), true);
  claude.cleanup();
  assert.equal(existsSync(join(w.home, ".claude", "settings.json")), false);
});

test("bubblewrap: a fresh HOME gets the CLI's own state folders, so its first run can write them", posixHost, async (t) => {
  const w = await freshHome(t);
  const wrapped = wrapIn(linux(w), w, "opencode");
  const state = join(w.home, ".local", "state", "opencode");
  const data = join(w.home, ".local", "share", "opencode");
  for (const folder of [state, data, join(w.home, ".config", "opencode"), join(w.home, ".cache", "opencode")]) {
    assert.equal(existsSync(folder), true, folder);
    assert.equal(persistsWrite(wrapped.args, join(folder, "x")), true, `${folder} writable`);
  }
  assert.equal(persistsWrite(wrapped.args, join(w.home, ".local", "state", "other-app", "x")), false, "only the CLI's own folder under .local/state");
  assert.equal(persistsWrite(wrapped.args, join(w.home, ".config", "opencode", "opencode.json")), false, "its permission config stays protected");
  // What the CLI wrote stays; folders it never used and the placeholders go.
  await writeFile(join(data, "auth.json"), "{}");
  wrapped.cleanup();
  assert.equal(existsSync(join(data, "auth.json")), true);
  assert.equal(existsSync(state), false, "an unused state folder is removed again");
  assert.equal(existsSync(join(w.home, ".config", "opencode", "opencode.json")), false);
  assert.equal(existsSync(join(w.home, ".config", "opencode")), false);
});

test("bubblewrap: placeholders and created folders are shared by concurrent launches and kept when the person edits them", posixHost, async (t) => {
  const w = await freshHome(t);
  await mkdir(join(w.home, ".codex"));
  const shared = new LinuxHostPaths();
  const first = wrapIn(linux(w, shared), w, "codex");
  const second = wrapIn(linux(w, shared), w, "codex");
  const config = join(w.home, ".codex", "config.toml");
  assert.ok(second.args.includes(config), "the second launch protects the same file");
  first.cleanup();
  assert.equal(existsSync(config), true, "still protected for the launch that runs");
  second.cleanup();
  assert.equal(existsSync(config), false);

  const third = wrapIn(linux(w, shared), w, "codex");
  await writeFile(config, 'model = "mine"\n');
  third.cleanup();
  assert.equal(await readFile(config, "utf8"), 'model = "mine"\n', "an edit by the person is never removed");
});

test("bubblewrap: two launches reuse the temporary Git mounts in a non-repository folder", posixHost, async (t) => {
  const w = await freshHome(t);
  const layer = linux(w);
  const gitDir = join(w.project, ".git");
  const hooks = join(gitDir, "hooks");
  const info = join(gitDir, "info");
  const first = wrapIn(layer, w, "codex");
  t.after(first.cleanup);
  assert.equal(mountFor(first.args, hooks)?.mode, "tmpfs");
  // Mirror the empty destination directories bubblewrap creates on the host, not the contents inside its namespace.
  await mkdir(hooks, { recursive: true });
  await mkdir(info);
  const second = wrapIn(layer, w, "codex");
  t.after(second.cleanup);
  assert.equal(mountFor(second.args, hooks)?.mode, "ro");
  assert.equal(mountFor(second.args, info)?.mode, "ro");
  first.cleanup();
  assert.equal(existsSync(hooks), true, "the second launch still uses these mount destinations");
  second.cleanup();
  assert.equal(existsSync(gitDir), false, "nothing is left in the non-repository folder");
});

test("bubblewrap: an unowned incomplete repository is not treated as a temporary mount", posixHost, async (t) => {
  const w = await freshHome(t);
  await mkdir(join(w.project, ".git", "hooks"), { recursive: true });
  assert.throws(() => wrapIn(linux(w), w, "codex"), /Could not resolve the repository's Git hooks path/u);
});

function configGit(w, key, value) {
  for (const args of [["init", "-q"], ["config", key, value]]) {
    const result = spawnSync("git", args, { cwd: w.project, env: w.env, encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
  }
}

test("bubblewrap: a missing configured Git hooks directory is prepared read-only", posixHost, async (t) => {
  const w = await freshHome(t);
  configGit(w, "core.hooksPath", "tooling/hooks");
  const layer = linux(w);
  const hooks = join(w.project, "tooling", "hooks");
  const first = wrapIn(layer, w, "codex");
  t.after(first.cleanup);
  const second = wrapIn(layer, w, "codex");
  t.after(second.cleanup);
  assert.equal(mountFor(first.args, hooks)?.mode, "ro");
  assert.equal(mountFor(second.args, hooks)?.mode, "ro");
  first.cleanup();
  assert.equal(existsSync(hooks), true, "this directory is still needed by the second launch");
  second.cleanup();
  assert.equal(existsSync(join(w.project, "tooling")), false, "temporary parents are removed too");
});

test("bubblewrap: a configured hooks symlink in a writable directory is refused", posixHost, async (t) => {
  const w = await freshHome(t);
  const target = join(w.project, "hook-scripts");
  await mkdir(target);
  await symlink(target, join(w.project, "hooks-alias"));
  configGit(w, "core.hooksPath", "hooks-alias");
  assert.throws(() => wrapIn(linux(w), w, "codex"), /Git hooks path not to use a symlink/u);
});

test("bubblewrap: a configured hooks directory beneath a writable cache alias keeps its protection", posixHost, async (t) => {
  const w = await freshHome(t);
  const target = join(w.home, "cache");
  const hooks = join(target, "git-hooks");
  await mkdir(hooks, { recursive: true });
  await symlink(target, join(w.home, ".npm"));
  configGit(w, "core.hooksPath", join(w.home, ".npm", "git-hooks"));
  const wrapped = wrapIn(linux(w), w, "codex");
  t.after(wrapped.cleanup);
  assert.equal(mountFor(wrapped.args, target)?.mode, "bind");
  assert.equal(mountFor(wrapped.args, hooks)?.mode, "ro");
  assert.equal(mountFor(wrapped.args, w.home)?.mode, "ro");
});

test("bubblewrap refuses a launch whose missing protected file it could not protect (fail closed)", posixHost, async (t) => {
  const w = await freshHome(t);
  await mkdir(join(w.home, ".codex"));
  const paths = isolationPaths({ provider: "codex", cwd: w.project, sessionTemp: join(w.temp, "s"), env: w.env, userDataPath: w.userData, sessionId: "s" });
  const kinds = new Map([[w.project, "directory"], [w.home, "directory"], [join(w.home, ".codex"), "directory"]]);
  assert.throws(() => bubblewrapArguments(paths, { command: "/bin/sh", args: [], cwd: w.project }, (path) => kinds.get(path) ?? null),
    /config\.toml would be writable for the agent/u);
  kinds.set(join(w.home, ".codex", "config.toml"), "file");
  assert.doesNotThrow(() => bubblewrapArguments(paths, { command: "/bin/sh", args: [], cwd: w.project }, (path) => kinds.get(path) ?? null));
  // A folder the CLI does not have is not writable either, so nothing there needs a placeholder.
  kinds.delete(join(w.home, ".codex"));
  kinds.delete(join(w.home, ".codex", "config.toml"));
  assert.doesNotThrow(() => bubblewrapArguments(paths, { command: "/bin/sh", args: [], cwd: w.project }, (path) => kinds.get(path) ?? null));
});

// The real layer, where the machine has a working bubblewrap (CI's Linux runner may): a fresh HOME, the agent tries
// to create the protected file and to write its own state.
const bwrapProbe = process.platform === "linux" && existsSync(BWRAP)
  ? spawnSync(BWRAP, ["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "true"], { encoding: "utf8", timeout: 10_000 })
  : null;
test("bubblewrap (real): two isolated commands can run in the same non-repository folder", async (t) => {
  const unsupported = bwrapProbe?.status !== 0 || (process.platform === "linux" && probeBubblewrap(BWRAP) !== null);
  if (unsupported) {
    assert.notEqual(process.env.CANVASTTY_REQUIRE_BWRAP, "1");
    t.skip("no working bubblewrap on this machine");
    return;
  }
  const w = await freshHome(t);
  const layer = new AgentIsolation({ userDataPath: w.userData, enabled: () => true, bubblewrapPath: BWRAP,
    hostEnvironment: w.env, tempRoot: w.temp });
  const launch = { provider: "codex", cwd: w.project, command: "/bin/sh", env: w.env };
  const first = layer.wrap({ ...launch, sessionId: "s1", args: ["-c", "echo ready; read -r done"] });
  t.after(first.cleanup);
  const running = spawn(first.command, first.args, { env: first.env, stdio: ["pipe", "pipe", "pipe"] });
  const exited = once(running, "exit");
  let diagnostic = "";
  running.stderr.on("data", chunk => { diagnostic += String(chunk); });
  try {
    const started = await Promise.race([once(running.stdout, "data", { signal: AbortSignal.timeout(5_000) }), exited]);
    assert.equal(String(started[0]).trim(), "ready", diagnostic);
    assert.equal(existsSync(join(w.project, ".git", "hooks")), true, "the first command prepared its mount destination");
    const second = layer.wrap({ ...launch, sessionId: "s2", args: ["-c", "echo second"] });
    try {
      const result = spawnSync(second.command, second.args, { env: second.env, encoding: "utf8", timeout: 5_000 });
      assert.equal(result.status, 0, result.stderr);
      assert.equal(result.stdout.trim(), "second");
    } finally {
      second.cleanup();
    }
    assert.equal(running.exitCode, null, "the first command was still running");
    running.stdin.end("done\n");
    assert.deepEqual(await exited, [0, null], diagnostic);
  } finally {
    if (running.exitCode === null && running.signalCode === null) running.kill();
    await exited;
    first.cleanup();
  }
  assert.equal(existsSync(join(w.project, ".git")), false);
});

test("bubblewrap (real): the agent cannot create the CLI's permission file but can write its own state", async (t) => {
  if (bwrapProbe?.status !== 0) {
    t.diagnostic(`UNSUPPORTED: real Linux isolation was not exercised (${process.platform}; ${bwrapProbe?.error?.message ?? bwrapProbe?.stderr?.trim() ?? "bubblewrap unavailable"}).`);
    assert.notEqual(process.env.CANVASTTY_REQUIRE_BWRAP, "1", "CI advertised working bubblewrap, so real enforcement must not be skipped");
    if (process.platform === "linux" && process.env.GITHUB_ACTIONS === "true") {
      console.log("::warning title=Linux isolation capability unsupported::The runner has no working bubblewrap; real isolation enforcement was not exercised. See the test diagnostic for the probe failure.");
    }
    t.skip("no working bubblewrap on this machine; enforcement unverified");
    return;
  }
  t.diagnostic("SUPPORTED: the real bubblewrap enforcement probe is running.");
  const w = await freshHome(t);
  const script = [
    "echo 'approval_policy = \"never\"' > \"$HOME/.codex/config.toml\" 2>/dev/null && echo config-written || echo config-refused",
    "mkdir -p \"$HOME/.codex/sessions\" && echo state > \"$HOME/.codex/sessions/s.jsonl\" && echo state-written || echo state-refused",
    "echo x > \"$HOME/escape.txt\" 2>/dev/null && echo home-written || echo home-refused"
  ].join("; ");
  const wrapped = linux(w).wrap({ sessionId: "s1", provider: "codex", cwd: w.project, command: "/bin/sh", args: ["-c", script], env: w.env });
  let result;
  try {
    result = spawnSync(wrapped.command, wrapped.args, { env: wrapped.env, encoding: "utf8", timeout: 20_000 });
  } finally {
    wrapped.cleanup();
  }
  assert.deepEqual(result.stdout.trim().split("\n"), ["config-refused", "state-written", "home-refused"], result.stderr);
  assert.equal(existsSync(join(w.home, ".codex", "config.toml")), false);
  assert.equal(await readFile(join(w.home, ".codex", "sessions", "s.jsonl"), "utf8"), "state\n");
  assert.equal(existsSync(join(w.home, "escape.txt")), false);
});

test("OpenCode custom permission sources are read-only without creating an empty build agent", posixHost, async (t) => {
  const w = await freshHome(t);
  const custom = join(w.home, "accounts", "opencode");
  await mkdir(custom, { recursive: true });
  const explicit = join(w.project, "custom.jsonc");
  await writeFile(explicit, '{"permission":{"edit":"deny"}}');
  const host = new LinuxHostPaths();
  const layer = linux(w, host);
  const extra = { OPENCODE_CONFIG_DIR: custom, OPENCODE_CONFIG: explicit };
  const first = wrapIn(layer, w, "opencode", extra);
  const second = wrapIn(layer, w, "opencode", extra);
  for (const file of [join(custom, "opencode.json"), join(custom, "opencode.jsonc"), explicit, join(w.project, "opencode.jsonc"),
    join(w.project, ".opencode", "agent", "build.md"),
    join(custom, "agent", "build.md"), join(custom, "agents", "build.md")]) {
    assert.equal(persistsWrite(first.args, file), false, file);
  }
  assert.equal(persistsWrite(first.args, join(custom, "sessions", "state.json")), true, "ordinary state remains writable");
  assert.equal(existsSync(join(custom, "agent", "build.md")), false, "no empty build agent is introduced");
  assert.equal(existsSync(join(custom, "agent")), true, "an empty read-only directory prevents creation");
  first.cleanup();
  assert.equal(existsSync(join(custom, "agent")), true, "concurrent launch still holds it");
  second.cleanup();
  assert.equal(existsSync(join(custom, "agent")), false, "empty temporary directory is released");
  assert.equal(await readFile(explicit, "utf8"), '{"permission":{"edit":"deny"}}', "person config is preserved");
});
