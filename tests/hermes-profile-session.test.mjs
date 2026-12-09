import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import test from "node:test";
import { TerminalManager } from "../src/main/services/TerminalManager.ts";
import { TerminalSessionStore } from "../src/main/services/TerminalSessionStore.ts";

const HERMES_ROOT = "/tmp/canvastty-hermes-root";

function availableRegistry() {
  return {
    get(provider) {
      return {
        state: "available",
        provider,
        executable: `/resolved/${provider}`,
        launcher: "native",
        environment: { PATH: "/resolved:/usr/bin" },
        checked: [{ path: `/resolved/${provider}`, result: "selected" }]
      };
    },
    snapshot() { return {}; }
  };
}

function fakeSpawner(calls) {
  return (command, args, options) => {
    const exitHandlers = [];
    const process = {
      pid: 30_000 + calls.length,
      write() {},
      resize() {},
      kill() {},
      pause() {},
      resume() {},
      onData() { return { dispose() {} }; },
      onExit(handler) { exitHandlers.push(handler); return { dispose() {} }; }
    };
    calls.push({ command, args, options });
    return process;
  };
}

function manager(calls) {
  const instance = new TerminalManager(
    () => undefined,
    availableRegistry(),
    undefined,
    undefined,
    true,
    fakeSpawner(calls)
  );
  instance.configureHermesHome(HERMES_ROOT);
  return instance;
}

test("the launched Hermes argv carries the selected profile", () => {
  const calls = [];
  const terminals = manager(calls);
  terminals.create({
    provider: "hermes",
    hermesProfile: "yuta",
    profile: "normal",
    cwd: tmpdir(),
    position: { x: 0, y: 0 }
  });
  assert.deepEqual(calls[0].args, ["-p", "yuta"]);
});

test("a Hermes session without a profile launches with no profile flag", () => {
  const calls = [];
  const terminals = manager(calls);
  terminals.create({
    provider: "hermes",
    profile: "normal",
    cwd: tmpdir(),
    position: { x: 0, y: 0 }
  });
  assert.deepEqual(calls[0].args, []);
});

test("the descriptor snapshots the profile and the title names it", () => {
  const calls = [];
  const terminals = manager(calls);
  const session = terminals.create({
    provider: "hermes",
    hermesProfile: "visor-coder",
    profile: "normal",
    cwd: process.cwd(),
    position: { x: 0, y: 0 }
  });
  assert.equal(session.provider, "hermes");
  assert.equal(session.hermesProfile, "visor-coder");
  assert.equal(session.title, `${basename(process.cwd())} · Hermes (visor-coder)`);
});

test("default does not decorate the title, because it adds no information", () => {
  const calls = [];
  const terminals = manager(calls);
  const session = terminals.create({
    provider: "hermes",
    hermesProfile: "default",
    profile: "normal",
    cwd: process.cwd(),
    position: { x: 0, y: 0 }
  });
  assert.equal(session.title, `${basename(process.cwd())} · Hermes`);
});

test("a malformed profile is refused before it can become a CLI argument", () => {
  const calls = [];
  const terminals = manager(calls);
  for (const hermesProfile of ["sudo", "has space", "-p", "../escape"]) {
    assert.throws(
      () => terminals.create({
        provider: "hermes",
        hermesProfile,
        profile: "normal",
        cwd: tmpdir(),
        position: { x: 0, y: 0 }
      }),
      /Unknown Hermes profile/u,
      hermesProfile
    );
  }
  assert.equal(calls.length, 0);
});

test("a profile set on a non-Hermes provider is ignored rather than re-homing another CLI", () => {
  const calls = [];
  const terminals = manager(calls);
  const session = terminals.create({
    // The renderer only sends this for Hermes, but the main process must not depend on that.
    provider: "codex",
    hermesProfile: "yuta",
    profile: "normal",
    cwd: tmpdir(),
    position: { x: 0, y: 0 }
  });
  assert.equal("hermesProfile" in session, false);
  assert.equal(calls[0].args.includes("-p"), false);
  assert.equal(calls[0].args.includes("yuta"), false);
});

test("restore relaunches the same profile and keeps it in the descriptor", async () => {
  const directory = await mkdtemp(join(tmpdir(), "canvastty-hermes-restore-"));
  try {
    const firstCalls = [];
    const first = manager(firstCalls);
    first.configureSessionPersistence(new TerminalSessionStore(directory), true);
    await first.restorePersistedSessions();
    first.create({
      provider: "hermes",
      hermesProfile: "yuta",
      profile: "normal",
      cwd: tmpdir(),
      position: { x: 12, y: 34 }
    });
    await first.shutdown();

    const restoredCalls = [];
    const restored = manager(restoredCalls);
    restored.configureSessionPersistence(new TerminalSessionStore(directory), true);
    await restored.restorePersistedSessions();

    const [session] = restored.list();
    assert.equal(session.provider, "hermes");
    assert.equal(session.hermesProfile, "yuta");
    // The restored window must come back in its own profile, not the default one.
    assert.deepEqual(restoredCalls[0].args, ["-p", "yuta", "sessions", "browse"]);
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
});