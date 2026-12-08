import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { normalizeAgentAccountProfiles } from "../src/shared/agentAccountProfiles.ts";
import { accountProfileCli } from "../src/main/services/agentAccountProfiles.ts";
import { TerminalManager } from "../src/main/services/TerminalManager.ts";
import { TerminalSessionStore } from "../src/main/services/TerminalSessionStore.ts";
import { selectHomeModel } from "../src/renderer/src/features/home/homeModel.ts";
import { availableRegistry, fakeSpawner } from "./helpers/terminal.mjs";

const profile = (id, provider = "codex") => ({ id, name: `Account ${id}`, provider,
  homePath: join(tmpdir(), `canvastty-account-${id}`), launcherEnabled: true, limitsEnabled: true });
const request = (accountProfileId, provider = "codex") => ({ provider, profile: "normal", cwd: process.cwd(),
  position: { x: 0, y: 0 }, ...(accountProfileId ? { accountProfileId } : {}) });
function manager(profiles, calls, directory) {
  const m = new TerminalManager(() => {}, availableRegistry(), undefined, undefined, true, fakeSpawner(calls));
  m.configureAccountProfiles(() => profiles);
  if (directory) m.configureSessionPersistence(new TerminalSessionStore(directory), "continue");
  return m;
}

test("account settings accept named native homes and reject malformed, duplicate or unsupported profiles", () => {
  const a = profile("a");
  assert.deepEqual(normalizeAgentAccountProfiles([a, { ...a, name: "Duplicate" }, { ...a, id: "bad", homePath: "relative" },
    { ...a, id: "bad2", provider: "opencode" }, { ...a, id: "bad3", name: "\n" }]), [a]);
  assert.equal(normalizeAgentAccountProfiles([{ ...a, homePath: "~/account" }])[0].homePath, "~/account");
});

test("simultaneous Codex profiles use distinct homes without changing the app environment", async () => {
  const profiles = [profile("a"), profile("b")], calls = [];
  const original = process.env.CODEX_HOME;
  const m = manager(profiles, calls);
  try {
    const a = m.create(request("a")), b = m.create(request("b"));
    assert.equal(a.accountProfile.name, "Account a");
    assert.equal(b.accountProfile.id, "b");
    assert.deepEqual(calls.map(c => c.options.env.CODEX_HOME), profiles.map(p => p.homePath));
    assert.equal(process.env.CODEX_HOME, original);
    profiles[0].name = "Renamed";
    profiles[0].homePath = join(tmpdir(), "different-account");
    calls[0].process.emitExit(0);
    m.restart(a.id);
    assert.equal(calls.at(-1).options.env.CODEX_HOME, a.accountProfile.homePath);
    assert.equal(m.list().find(s => s.id === a.id).accountProfile.name, "Account a");
  } finally { await m.shutdown(); }
});

test("Claude profiles supply both their config and credential home", async () => {
  const p = profile("claude", "claude"), calls = [], m = manager([p], calls);
  try {
    m.create(request(p.id, "claude"));
    assert.equal(calls[0].options.env.CLAUDE_CONFIG_DIR, p.homePath);
    assert.equal(calls[0].options.env.CLAUDE_SECURESTORAGE_CONFIG_DIR, p.homePath);
  } finally { await m.shutdown(); }
});

test("missing, disabled and wrong-provider accounts are refused without a default-account launch", async () => {
  const calls = [], m = manager([profile("a"), { ...profile("off"), launcherEnabled: false }], calls);
  try {
    for (const [id, provider] of [["missing", "codex"], ["off", "codex"], ["a", "claude"]]) {
      assert.throws(() => m.create(request(id, provider)), /missing or disabled/);
    }
    assert.equal(calls.length, 0);
  } finally { await m.shutdown(); }
});

test("subagents inherit their parent's account and cannot select another account", async () => {
  const profiles = [profile("a"), profile("b")], calls = [], m = manager(profiles, calls);
  try {
    const parent = m.create(request("a"));
    const child = m.create({ ...request(), role: "subagent", parentSessionId: parent.id });
    assert.equal(child.accountProfile.id, "a");
    assert.equal(calls.at(-1).options.env.CODEX_HOME, profiles[0].homePath);
    assert.throws(() => m.create({ ...request("b"), role: "subagent", parentSessionId: parent.id }), /selected by the person/);
  } finally { await m.shutdown(); }
});

test("restore retains account homes even after the profile is removed from settings", async () => {
  const directory = await mkdtemp(join(tmpdir(), "canvastty-account-restore-"));
  try {
    const profiles = [profile("a"), profile("b")], initial = manager(profiles, [], directory);
    await initial.restorePersistedSessions();
    initial.create(request("a")); initial.create(request("b"));
    await initial.shutdown();
    const saved = await new TerminalSessionStore(directory).load();
    assert.deepEqual(saved.map(s => s.accountProfile.id), ["a", "b"]);
    const calls = [], restored = manager([], calls, directory), isolationHomesAtSpawn = [];
    calls.push = (...items) => {
      isolationHomesAtSpawn.push(restored.accountProfilesForIsolation().map(p => p.homePath));
      return Array.prototype.push.apply(calls, items);
    };
    try {
      await restored.restorePersistedSessions();
      assert.deepEqual(calls.map(c => c.options.env.CODEX_HOME), profiles.map(p => p.homePath));
      assert.ok(isolationHomesAtSpawn.every(homes => profiles.every(p => homes.includes(p.homePath))));
    } finally { await restored.shutdown(); }
  } finally { await rm(directory, { recursive: true, force: true }); }
});

test("an invalid explicit account executable cannot fall back to a different Codex", () => {
  assert.throws(() => accountProfileCli(availableRegistry(), { ...profile("a"), binaryPath: "relative-codex" }), /absolute/);
});

test("Home shows separate account rows, including a failed account, and hides disabled quotas", () => {
  const profiles = [profile("a"), profile("b"), { ...profile("off"), limitsEnabled: false }], now = Date.now();
  const windows = [{ id: "codex:secondary", bucketId: "codex", slot: "secondary", isDefaultBucket: true,
    label: null, usedPercent: 20, used: null, limit: null, windowMinutes: 10080, resetsAt: now + 100000 }];
  const snapshot = { fetchedAt: now, providers: [
    { provider: "codex", accountProfileId: "a", accountProfileName: "Account a", state: "available", source: "codex-app-server", fetchedAt: now, windows },
    { provider: "codex", accountProfileId: "b", accountProfileName: "Account b", state: "unavailable", source: "codex-app-server", checkedAt: now, reason: "not-authenticated" }
  ] };
  const rows = selectHomeModel([], snapshot, "ready", now, ["codex"], profiles).limitRows;
  assert.deepEqual(rows.map(r => [r.accountProfileId, r.accountProfileName, r.state]), [["a", "Account a", "available"], ["b", "Account b", "unavailable"]]);
  assert.equal(rows[0].window.usedPercent, 20);
  assert.equal(rows[1].window, null);
});

test("restore inventories belong to their batch and are released independently, including failure", async () => {
  const directory = await mkdtemp(join(tmpdir(), 'account-restore-batches-'));
  let initial, restored;
  try {
    initial = manager([profile('a'), profile('b')], [], directory);
    await initial.restorePersistedSessions();
    initial.create(request('a')); initial.create(request('b')); await initial.shutdown();
    const records = await new TerminalSessionStore(directory).load();
    restored = manager([], [], directory);
    const finishes = [Promise.withResolvers(), Promise.withResolvers()]; let writes = 0;
    const persist = restored.persistSessions.bind(restored);
    restored.persistSessions = async () => { const index = writes++; if (finishes[index]) await finishes[index].promise; };
    const first = restored.restoreSessionRecords([records[0]], 'continue');
    const second = restored.restoreSessionRecords([records[1]], 'continue');
    for (const card of restored.list()) restored.dispose(card.id);
    assert.deepEqual(new Set(restored.accountProfilesForIsolation().map(p => p.id)), new Set(['a', 'b']));
    finishes[0].resolve(); await first;
    assert.deepEqual(restored.accountProfilesForIsolation().map(p => p.id), ['b']);
    finishes[1].reject(new Error('fixture persistence failure'));
    await assert.rejects(second, /fixture persistence failure/);
    assert.deepEqual(restored.accountProfilesForIsolation(), []);
    restored.persistSessions = persist;
  } finally { await initial?.shutdown(); await restored?.shutdown(); await rm(directory, { recursive: true, force: true }); }
});
