import assert from "node:assert/strict";
import test from "node:test";
import { mkdtemp, mkdir, writeFile, utimes, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { createHash } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { antigravityHistory } from "../src/main/services/agent-history/antigravityHistory.ts";
import { codexHistory } from "../src/main/services/agent-history/codexHistory.ts";
import { jsonlHistory } from "../src/main/services/agent-history/jsonlHistory.ts";
import { kimiHistory } from "../src/main/services/agent-history/kimiHistory.ts";
import { minimaxHistory } from "../src/main/services/agent-history/minimaxHistory.ts";
import { normalizeHistoryCwd, readJsonMetadata, sqliteHistory } from "../src/main/services/agent-history/historyFiles.ts";
import { resolveTerminalLaunch } from "../src/main/services/terminalLaunch.ts";

const id = "11111111-1111-4111-8111-111111111111";
const at = Date.UTC(2026, 8, 28, 12);
const signal = () => new AbortController().signal;
async function directory(t) {
  const root = await mkdtemp(join(tmpdir(), "canvastty-history-"));
  t.after(() => rm(root, { recursive: true, force: true }));
  return root;
}
async function jsonl(path, rows) {
  await writeFile(path, rows.map(row => JSON.stringify(row)).join("\n") + "\n");
  await utimes(path, at / 1000, at / 1000);
}
async function legacyConversation(home, cwd, sessionId, title = "") {
  await mkdir(home, { recursive: true });
  await writeFile(join(home, "kimi.json"), JSON.stringify({ work_dirs: [{ path: cwd }] }));
  const dir = join(home, "sessions", createHash("md5").update(cwd).digest("hex"), sessionId);
  await mkdir(dir, { recursive: true });
  await jsonl(join(dir, "context.jsonl"), [{ role: "user", content: title || "Legacy prompt" }]);
  if (title) await writeFile(join(dir, "state.json"), JSON.stringify({ custom_title: title }));
}
async function modernState(home, sessionId, fields = {}) {
  const dir = join(home, "sessions", "wd_project", sessionId);
  await mkdir(dir, { recursive: true });
  await writeFile(join(dir, "state.json"), JSON.stringify({
    id: sessionId, version: 2, cwd: fields.cwd, title: fields.title || "Modern title",
    createdAt: at - 1000, updatedAt: at, custom: {}, ...fields
  }));
}

test("Kimi retains legacy conversations when the modern sessions store is empty", async t => {
  const root = await directory(t);
  const legacy = join(root, "legacy");
  const modern = join(root, "modern");
  await legacyConversation(legacy, root, id, "Legacy title");
  await mkdir(join(modern, "sessions"), { recursive: true });
  const result = await kimiHistory(legacy, modern).read(signal());
  assert.deepEqual(result.items.map(item => item.id), [id]);
});

test("Kimi retains legacy conversations when modern records are excluded or invalid", async t => {
  const root = await directory(t);
  const legacy = join(root, "legacy");
  const modern = join(root, "modern");
  await legacyConversation(legacy, root, id, "Legacy title");
  await modernState(modern, `session_${id}`, { custom: { child_session_kind: "child" } });
  await modernState(modern, "session_22222222-2222-4222-8222-222222222222", { version: 1 });
  const result = await kimiHistory(legacy, modern).read(signal());
  assert.deepEqual(result.items.map(item => item.id), [id]);
});

test("Kimi prefers the native ID for migrated history and keeps distinct legacy chats with equal titles", async t => {
  const root = await directory(t);
  const legacy = join(root, "legacy");
  const modern = join(root, "modern");
  const otherId = "22222222-2222-4222-8222-222222222222";
  await legacyConversation(legacy, root, id, "Same title");
  await legacyConversation(legacy, root, otherId, "Same title");
  await modernState(modern, `session_${id}`, {
    title: "Migrated renamed title",
    custom: { imported_from_kimi_cli: true, kimi_cli_session_id: id }
  });
  const result = await kimiHistory(legacy, modern).read(signal());
  assert.deepEqual(result.items.map(item => item.id), [`session_${id}`, otherId]);
  assert.equal(result.items[0].title, "Migrated renamed title");
});

test("Kimi accepts the native ses ID emitted by the legacy migrator", async t => {
  const root = await directory(t);
  const modern = join(root, "modern");
  await modernState(modern, `ses_${id}`, { cwd: root, title: "Imported" });
  const result = await kimiHistory(join(root, "missing-legacy"), modern).read(signal());
  assert.deepEqual(result.items.map(item => item.id), [`ses_${id}`]);
});

test("OpenCode activity stays in milliseconds", async t => {
  const root = await directory(t);
  const path = join(root, "opencode.db");
  const db = new DatabaseSync(path);
  db.exec("CREATE TABLE session (id TEXT, title TEXT, directory TEXT, time_updated INTEGER)");
  db.prepare("INSERT INTO session VALUES (?, ?, ?, ?)").run("ses_abc123", "Project chat", root, at);
  db.close();
  const result = await sqliteHistory(path, "opencode", signal());
  assert.deepEqual(result.items, [{ provider: "opencode", id: "ses_abc123", title: "Project chat", cwd: root, lastActivityAt: at }]);
});

test("OpenCode v2 reads session_v2 and omits child and archived sessions", async t => {
  const root = await directory(t);
  const path = join(root, "opencode.db");
  const db = new DatabaseSync(path);
  db.exec("CREATE TABLE session_v2 (id TEXT, parent_id TEXT, title TEXT, directory TEXT, time_updated INTEGER, time_archived INTEGER)");
  const insert = db.prepare("INSERT INTO session_v2 VALUES (?, ?, ?, ?, ?, ?)");
  insert.run("ses_top123", null, "Top-level chat", root, at, null);
  insert.run("ses_child1", "ses_top123", "Subagent chat", root, at, null);
  insert.run("ses_arch01", null, "Archived chat", root, at, at);
  db.close();
  const result = await sqliteHistory(path, "opencode", signal());
  assert.deepEqual(result.items, [{ provider: "opencode", id: "ses_top123", title: "Top-level chat", cwd: root, lastActivityAt: at }]);
  assert.equal(result.skipped, 0);
});

test("Kimi Code reads current session metadata, omits child sessions and prefers it over migrated legacy copies", async t => {
  const root = await directory(t);
  const legacy = join(root, "legacy");
  const current = join(root, "current");
  const currentId = `session_${id}`;
  const session = join(current, "sessions", "wd_project", currentId);
  await mkdir(session, { recursive: true });
  await mkdir(legacy);
  await writeFile(join(legacy, "kimi.json"), JSON.stringify({ work_dirs: [{ path: root }] }));
  const migrated = join(legacy, "sessions", createHash("md5").update(root).digest("hex"), id);
  await mkdir(migrated, { recursive: true });
  await jsonl(join(migrated, "context.jsonl"), [{ role: "user", content: "Outdated legacy title" }]);
  await writeFile(join(session, "state.json"), JSON.stringify({
    id: currentId, version: 2, cwd: root, title: "Renamed current chat",
    createdAt: at - 1000, updatedAt: at, custom: {}, agents: { main: { type: "main" } }
  }));
  const childId = "session_22222222-2222-4222-8222-222222222222";
  const child = join(current, "sessions", "wd_project", childId);
  await mkdir(child, { recursive: true });
  await writeFile(join(child, "state.json"), JSON.stringify({
    id: childId, version: 2, cwd: root, updatedAt: at, custom: { child_session_kind: "child", parent_session_id: currentId }
  }));
  const result = await kimiHistory(legacy, current).read(signal());
  assert.deepEqual(result.items, [{ provider: "kimi", id: currentId, cwd: root, title: "Renamed current chat", lastActivityAt: at }]);
  const launch = resolveTerminalLaunch("kimi", "normal", [], {
    providerCli: { provider: "kimi", state: "available", executable: "/resolved/kimi", launcher: "native", environment: {} },
    resumePrevious: true, resumeThreadId: currentId
  });
  assert.deepEqual(launch.args, ["--session", currentId]);
});

test("Kimi Code derives an unnamed chat's title from its last user prompt in the main agent wire log", async t => {
  const root = await directory(t);
  const currentId = `session_${id}`;
  const session = join(root, "sessions", "wd_project", currentId);
  await mkdir(join(session, "agents", "main"), { recursive: true });
  await writeFile(join(session, "state.json"), JSON.stringify({
    id: currentId, version: 2, cwd: root, updatedAt: at, custom: {}
  }));
  await jsonl(join(session, "agents", "main", "wire.jsonl"), [
    { type: "profile.bind", systemPrompt: "x".repeat(80 * 1024) },
    { type: "turn.prompt", agentId: "main", origin: { kind: "user" }, input: [{ type: "text", text: "First question" }] },
    { type: "turn.prompt", agentId: "main", origin: { kind: "user" }, input: [{ type: "text", text: "Latest question" }] },
    { type: "turn.prompt", agentId: "main", origin: { kind: "system" }, input: [{ type: "text", text: "Internal reminder" }] }
  ]);
  const result = await kimiHistory(join(root, "legacy"), root).read(signal());
  assert.equal(result.items[0]?.title, "Latest question");
});

test("a complete metadata record exactly at the tail boundary is retained", async t => {
  const root = await directory(t);
  const path = join(root, "boundary.jsonl");
  const first = JSON.stringify({ sessionId: id, cwd: root }) + "\n";
  const tail = JSON.stringify({ type: "system", subtype: "custom_title", systemPayload: { customTitle: "Boundary title" } }) + "\n";
  await writeFile(path, first + " ".repeat(64 * 1024 - Buffer.byteLength(first) - 1) + "\n" + tail);
  const { rows } = await readJsonMetadata(path, signal());
  assert.equal(rows.find(row => row.subtype === "custom_title")?.systemPayload.customTitle, "Boundary title");
});

test("Claude and Pi keep a renamed title in the middle of a long conversation", async t => {
  const root = await directory(t);
  for (const provider of ["claude", "pi"]) {
    const dir = join(root, provider);
    await mkdir(dir);
    await jsonl(join(dir, `${id}.jsonl`), [
      provider === "claude" ? { sessionId: id, cwd: root, type: "user", message: { content: "Initial" } }
        : { type: "session", id, cwd: root },
      ...Array(200).fill({ type: "message", message: { role: "assistant", content: "x".repeat(1000) } }),
      provider === "claude" ? { type: "custom-title", customTitle: "Renamed" } : { type: "session_info", name: "Renamed" },
      ...Array(200).fill({ type: "message", message: { role: "assistant", content: "y".repeat(1000) } })
    ]);
    const result = await jsonlHistory(provider, dir).read(signal());
    assert.equal(result.items.length, 1);
    assert.equal(result.items[0].title, "Renamed");
    assert.equal(result.items[0].lastActivityAt, at);
    assert.deepEqual(Object.keys(result.items[0]).sort(), ["cwd", "id", "lastActivityAt", "provider", "title"]);
  }
});

test("Qwen custom titles and OMP mutable title headers produce resumable project entries", async t => {
  const root = await directory(t);
  for (const provider of ["qwen", "omp"]) {
    const dir = join(root, provider);
    await mkdir(dir);
    await jsonl(join(dir, `${id}.jsonl`), provider === "qwen" ? [
      { sessionId: id, cwd: root, type: "user", message: { parts: [{ text: "Initial" }] } },
      { type: "system", subtype: "custom_title", systemPayload: { customTitle: "Renamed" } }
    ] : [{ type: "title", title: "Renamed" }, { type: "session", id, cwd: root }]);
    const result = await jsonlHistory(provider, dir).read(signal());
    assert.equal(result.items[0].title, "Renamed");
    assert.equal(result.items[0].cwd, root);
  }
});

test("Kimi lists local workspaces with custom titles and excludes remote workspaces", async t => {
  const root = await directory(t);
  await writeFile(join(root, "kimi.json"), JSON.stringify({ work_dirs: [{ path: root, kaos: "local" }, { path: "/remote", kaos: "ssh" }] }));
  const dir = join(root, "sessions", createHash("md5").update(root).digest("hex"), id);
  await mkdir(dir, { recursive: true });
  await jsonl(join(dir, "context.jsonl"), [{ role: "user", content: "Initial" }]);
  await writeFile(join(dir, "state.json"), JSON.stringify({ custom_title: "Renamed" }));
  const result = await kimiHistory(root).read(signal());
  assert.deepEqual(result.items, [{ provider: "kimi", id, cwd: root, title: "Renamed", lastActivityAt: at }]);
  assert.deepEqual(await kimiHistory(root, join(root, "absent-current-store")).read(signal()), result);
});

test("MiniMax extracts only metadata from the confirmed runtime store", async t => {
  const root = await directory(t);
  await mkdir(join(root, "v2", "sqlite"), { recursive: true });
  const db = new DatabaseSync(join(root, "v2", "sqlite", "runtime-state.sqlite"));
  db.exec("CREATE TABLE local_runtime_sessions (session_id TEXT, record_json TEXT, updated_at_ms INTEGER)");
  db.prepare("INSERT INTO local_runtime_sessions VALUES (?, ?, ?)").run("local-session_123", JSON.stringify({ title: "Renamed", workspaceDir: root, messages: ["private transcript"] }), at);
  db.close();
  const result = await minimaxHistory(root).read(signal());
  assert.deepEqual(result.items, [{ provider: "minimax", id: "local-session_123", title: "Renamed", cwd: root, lastActivityAt: at }]);
});

test("Cursor sidecars exclude empty conversations and subagents, preserving exact resume", async t => {
  const root = await directory(t);
  const dir = join(root, "chats", "workspace-hash", id);
  await mkdir(dir, { recursive: true });
  await writeFile(join(dir, "store.db"), "fixture: metadata reader must not open transcript storage");
  await writeFile(join(dir, "meta.json"), JSON.stringify({ schemaVersion: 1, hasConversation: true, title: "Renamed", cwd: root, createdAtMs: at - 1000, updatedAtMs: at }));
  const { cursorHistory } = await import("../src/main/services/agent-history/cursorHistory.ts");
  assert.deepEqual((await cursorHistory(root).read(signal())).items, [{ provider: "cursor", id, title: "Renamed", cwd: root, lastActivityAt: at }]);
  const launch = resolveTerminalLaunch("cursor", "normal", [], {
    providerCli: { provider: "cursor", state: "available", executable: "/resolved/agent", launcher: "native", environment: {} },
    resumePrevious: true, resumeThreadId: id
  });
  assert.deepEqual(launch.args, ["--resume", id]);
  for (const extra of [{ isSubagent: true }, { hasConversation: false }]) {
    await writeFile(join(dir, "meta.json"), JSON.stringify({ schemaVersion: 1, hasConversation: true, ...extra, title: "Renamed", cwd: root, updatedAtMs: at }));
    assert.equal((await cursorHistory(root).read(signal())).items.length, 0);
  }
});

test("Antigravity reads conversation_summaries, decodes file URIs and Go timestamps, and filters non-CLI or child rows", async t => {
  const root = await directory(t);
  const cliHome = join(root, "antigravity-cli");
  await mkdir(cliHome, { recursive: true });
  const workspaceUris = JSON.stringify([pathToFileURL(root).href]);
  const secondId = "22222222-2222-4222-8222-222222222222";
  const db = new DatabaseSync(join(cliHome, "conversation_summaries.db"));
  db.exec(`CREATE TABLE conversation_summaries (
    conversation_id TEXT PRIMARY KEY, title TEXT, preview TEXT, step_count INTEGER,
    last_modified_time TEXT, last_user_input_time TEXT, workspace_uris TEXT,
    parent_conversation_id TEXT, nesting_depth INTEGER, app_data_dir TEXT
  )`);
  const insert = db.prepare("INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)");
  insert.run(id, "Titled chat", "First prompt", 5, "2026-09-28 12:00:00.000000+00:00", "2026-09-28 11:59:00+00:00", workspaceUris, "", 0, "antigravity-cli");
  insert.run(secondId, "", "Preview fallback", 2, "2026-09-28 16:00:00 +0400 +04", "0001-01-01 00:00:00+00:00", workspaceUris, "", 0, "");
  insert.run("33333333-3333-4333-8333-333333333333", "Subagent", "", 4, "2026-09-28 12:00:00+00:00", "2026-09-28 12:00:00+00:00", workspaceUris, id, 1, "antigravity-cli");
  insert.run("44444444-4444-4444-8444-444444444444", "", "", 0, "0001-01-01 00:00:00+00:00", "0001-01-01 00:00:00+00:00", workspaceUris, "", 0, "antigravity-cli");
  insert.run("55555555-5555-4555-8555-555555555555", "Desktop IDE", "", 3, "2026-09-28 12:00:00+00:00", "2026-09-28 12:00:00+00:00", workspaceUris, "", 0, "antigravity");
  db.close();
  const result = await antigravityHistory(cliHome).read(signal());
  assert.deepEqual(result.items, [
    { provider: "antigravity", id, title: "Titled chat", cwd: root, lastActivityAt: at },
    { provider: "antigravity", id: secondId, title: "Preview fallback", cwd: root, lastActivityAt: at }
  ]);
  assert.equal(result.skipped, 0);
  const launch = resolveTerminalLaunch("antigravity", "normal", [], {
    providerCli: { provider: "antigravity", state: "available", executable: "/resolved/agy", launcher: "native", environment: {} },
    resumePrevious: true, resumeThreadId: id
  });
  assert.deepEqual(launch.args, ["--resume", id]);
});

function protoVarint(n) {
  const out = [];
  while (n >= 0x80) { out.push((n & 0x7f) | 0x80); n >>>= 7; }
  out.push(n);
  return Buffer.from(out);
}
function protoBytes(field, payload) {
  const buf = Buffer.isBuffer(payload) ? payload : Buffer.from(payload, "utf8");
  return Buffer.concat([protoVarint((field << 3) | 2), protoVarint(buf.length), buf]);
}

test("normalizeHistoryCwd strips only native trailing separators and preserves whitespace and literal backslashes", () => {
  assert.equal(normalizeHistoryCwd("/tmp/project///", "darwin"), "/tmp/project");
  assert.equal(normalizeHistoryCwd("/tmp/project ", "linux"), "/tmp/project ");
  assert.equal(normalizeHistoryCwd("/tmp/project\\", "linux"), "/tmp/project\\");
  assert.equal(normalizeHistoryCwd("/", "linux"), "/");
  assert.equal(normalizeHistoryCwd("///", "linux"), "/");
  assert.equal(normalizeHistoryCwd("C:\\work\\app\\/", "win32"), "C:\\work\\app");
  assert.equal(normalizeHistoryCwd("C://", "win32"), "C:\\");
  assert.equal(normalizeHistoryCwd("  /tmp/project", "linux"), null);
  assert.equal(normalizeHistoryCwd("   ", "linux"), null);
  assert.equal(normalizeHistoryCwd("relative/path", "linux"), null);
  assert.equal(normalizeHistoryCwd("/tmp/bad\0path", "linux"), null);
  assert.equal(normalizeHistoryCwd(null, "linux"), null);
});

test("Codex SQLite and rollout readers skip subagents and handle schema variants", async t => {
  const root = await directory(t);
  const secondId = "22222222-2222-4222-8222-222222222222";
  const thirdId = "33333333-3333-4333-8333-333333333333";
  const dbPath = join(root, "state_1.sqlite");
  const db = new DatabaseSync(dbPath);
  db.exec("CREATE TABLE threads (id TEXT, name TEXT, cwd TEXT, updated_at_ms INTEGER, source TEXT, attached_thread_parent_id TEXT)");
  const insert = db.prepare("INSERT INTO threads VALUES (?, ?, ?, ?, ?, ?)");
  insert.run(id, "Main CLI", `${root}/`, at, "cli", "");
  insert.run(secondId, "Subagent", root, at, JSON.stringify({ subagent: "review" }), null);
  insert.run(thirdId, "Attached", root, at, "vscode", id);
  db.close();
  const sqlResult = await sqliteHistory(dbPath, "codex", signal());
  assert.deepEqual(sqlResult.items, [{ provider: "codex", id, title: "Main CLI", cwd: root, lastActivityAt: at }]);

  const rolloutHome = join(root, "rollout-home");
  await mkdir(join(rolloutHome, "sessions"), { recursive: true });
  await jsonl(join(rolloutHome, "sessions", "rollout-1.jsonl"), [
    { type: "session_meta", payload: { id, cwd: root, source: "{ \"subagent\": \"review\" }" } }
  ]);
  await jsonl(join(rolloutHome, "sessions", "rollout-2.jsonl"), [
    { type: "session_meta", payload: { id: secondId, cwd: root, source: { subagent: { thread_spawn: {} } } } }
  ]);
  await jsonl(join(rolloutHome, "sessions", "rollout-3.jsonl"), [
    { type: "session_meta", payload: { id: thirdId, cwd: `${root}/`, source: { subagent: null } } }
  ]);
  const rolloutResult = await codexHistory(rolloutHome).read(signal());
  assert.deepEqual(rolloutResult.items.map(item => ({ id: item.id, cwd: item.cwd })), [{ id: thirdId, cwd: root }]);
});

test("Hermes SQLite filters child, hidden, cron, and empty sessions and supports last_activity_at-only schemas", async t => {
  const root = await directory(t);
  const path = join(root, "state.db");
  const db = new DatabaseSync(path);
  db.exec(`CREATE TABLE sessions (
    id TEXT, title TEXT, cwd TEXT, last_activity_at INTEGER,
    parent_session_id TEXT, hidden INTEGER, source TEXT, message_count INTEGER
  )`);
  const insert = db.prepare("INSERT INTO sessions VALUES (?, ?, ?, ?, ?, ?, ?, ?)");
  const sec = Math.floor(at / 1000);
  const keepId = "20260928_120000_aaaaaa01";
  insert.run(keepId, "Keep", root, sec, "", 0, "cli", 3);
  insert.run("20260928_120000_aaaaaa02", "Child", root, sec, keepId, 0, "cli", 2);
  insert.run("20260928_120000_aaaaaa03", "Hidden", root, sec, null, 1, "cli", 2);
  insert.run("20260928_120000_aaaaaa04", "Cron", root, sec, null, 0, "cron", 2);
  insert.run("20260928_120000_aaaaaa05", "Empty", root, sec, null, 0, "cli", 0);
  db.close();
  const result = await sqliteHistory(path, "hermes", signal());
  assert.deepEqual(result.items, [{ provider: "hermes", id: keepId, title: "Keep", cwd: root, lastActivityAt: sec * 1000 }]);
});

test("Hermes follows compression chains to the current continuation while hiding delegated children", async t => {
  const root = await directory(t);
  const path = join(root, "state.db");
  const oldCwd = join(root, "old-dir");
  const tipCwd = join(root, "tip-dir");
  const db = new DatabaseSync(path);
  db.exec(`CREATE TABLE sessions (
    id TEXT, title TEXT, cwd TEXT, started_at INTEGER, last_activity_at INTEGER, ended_at INTEGER,
    end_reason TEXT, parent_session_id TEXT, hidden INTEGER, source TEXT, created_source TEXT,
    model_config TEXT, message_count INTEGER
  )`);
  const insert = db.prepare("INSERT INTO sessions VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)");
  const sec = Math.floor(at / 1000);
  const rootId = "20260928_120000_bbbbbb01";
  const tipId = "20260928_120500_bbbbbb02";
  const delegatedBySource = "20260928_120600_bbbbbb03";
  const delegatedByConfig = "20260928_120700_bbbbbb04";
  const hiddenRootId = "20260928_120800_bbbbbb05";
  const hiddenTipId = "20260928_120900_bbbbbb06";
  insert.run(rootId, "Compressed root title", oldCwd, sec, sec + 10, sec + 20, "compression", null, 0, "cli", "cli", "{}", 12);
  insert.run(tipId, "", tipCwd, sec + 21, sec + 300, null, null, rootId, 0, "cli", "cli", "{}", 4);
  insert.run(delegatedBySource, "Delegated tool", oldCwd, sec + 22, sec + 400, null, null, rootId, 0, "tool", "subagent", "{}", 3);
  insert.run(delegatedByConfig, "Delegated marker", oldCwd, sec + 23, sec + 500, null, null, rootId, 0, "cli", "cli", JSON.stringify({ _delegate_from: rootId }), 3);
  insert.run(hiddenRootId, "Hidden chain root", oldCwd, sec, sec + 10, sec + 20, "compression", null, 0, "cli", "cli", "{}", 5);
  insert.run(hiddenTipId, "Hidden tip", tipCwd, sec + 21, sec + 600, null, null, hiddenRootId, 1, "cli", "cli", "{}", 2);
  db.close();
  const result = await sqliteHistory(path, "hermes", signal());
  assert.deepEqual(result.items, [{
    provider: "hermes", id: tipId, title: "Compressed root title", cwd: tipCwd, lastActivityAt: (sec + 300) * 1000
  }]);
  assert.equal(result.aliases?.get(rootId), tipId);
  assert.equal(result.aliases?.has(hiddenRootId), false);
});

test("OpenCode prioritizes directory, then session cwd, then project.worktree and tolerates missing project rows", async t => {
  const root = await directory(t);
  const worktree = join(root, "repo");
  const subpkg = join(root, "repo", "packages", "api");

  const pathWithDir = join(root, "opencode-dir.db");
  const db1 = new DatabaseSync(pathWithDir);
  db1.exec("CREATE TABLE project (id TEXT, worktree TEXT, project_id TEXT)");
  db1.exec("CREATE TABLE session (id TEXT, title TEXT, directory TEXT, project_id TEXT, time_updated INTEGER)");
  db1.prepare("INSERT INTO project VALUES (?, ?, ?)").run("proj_1", `${worktree}/`, "unrelated");
  db1.prepare("INSERT INTO session VALUES (?, ?, ?, ?, ?)").run("ses_fallback", "Worktree chat", "   ", "proj_1", at);
  db1.close();
  const res1 = await sqliteHistory(pathWithDir, "opencode", signal());
  assert.deepEqual(res1.items, [{ provider: "opencode", id: "ses_fallback", title: "Worktree chat", cwd: worktree, lastActivityAt: at }]);

  const pathWithCwd = join(root, "opencode-cwd.db");
  const db2 = new DatabaseSync(pathWithCwd);
  db2.exec("CREATE TABLE project (id TEXT, worktree TEXT)");
  db2.exec("CREATE TABLE session (id TEXT, title TEXT, cwd TEXT, project_id TEXT, time_updated INTEGER)");
  db2.prepare("INSERT INTO project VALUES (?, ?)").run("proj_1", worktree);
  const insert2 = db2.prepare("INSERT INTO session VALUES (?, ?, ?, ?, ?)");
  insert2.run("ses_subpkg", "Subpackage cwd", subpkg, "proj_1", at);
  insert2.run("ses_missingproj", "Missing project row", subpkg, "proj_missing", at - 1);
  insert2.run("ses_blankcwd", "Blank cwd fallback", "  ", "proj_1", at - 2);
  db2.close();
  const res2 = await sqliteHistory(pathWithCwd, "opencode", signal());
  assert.deepEqual(new Map(res2.items.map(item => [item.id, item.cwd])), new Map([
    ["ses_subpkg", subpkg],
    ["ses_missingproj", subpkg],
    ["ses_blankcwd", worktree]
  ]));
});

test("distinct POSIX directories with trailing spaces or backslashes stay intact through history readers", async t => {
  if (process.platform === "win32") return;
  const root = await directory(t);
  const dirPlain = join(root, "app");
  const dirSpace = join(root, "app ");
  const dirBackslash = join(root, "app\\");

  const dbPath = join(root, "state.db");
  const db = new DatabaseSync(dbPath);
  db.exec("CREATE TABLE sessions (id TEXT, title TEXT, cwd TEXT, last_activity_at INTEGER, source TEXT, message_count INTEGER)");
  const insert = db.prepare("INSERT INTO sessions VALUES (?, ?, ?, ?, ?, ?)");
  const sec = Math.floor(at / 1000);
  const idPlain = "20260928_120000_cccccc01";
  const idSpace = "20260928_120000_cccccc02";
  const idBackslash = "20260928_120000_cccccc03";
  insert.run(idPlain, "Plain", dirPlain, sec, "cli", 1);
  insert.run(idSpace, "Space", dirSpace, sec + 1, "cli", 1);
  insert.run(idBackslash, "Backslash", dirBackslash, sec + 2, "cli", 1);
  db.close();
  assert.deepEqual(new Map((await sqliteHistory(dbPath, "hermes", signal())).items.map(item => [item.id, item.cwd])), new Map([
    [idPlain, dirPlain],
    [idSpace, dirSpace],
    [idBackslash, dirBackslash]
  ]));

  const ocDb = join(root, "opencode-space.db");
  const odb = new DatabaseSync(ocDb);
  odb.exec("CREATE TABLE project (id TEXT, worktree TEXT); CREATE TABLE session (id TEXT, title TEXT, directory TEXT, project_id TEXT, time_updated INTEGER);");
  odb.prepare("INSERT INTO project VALUES (?, ?)").run("p1", dirPlain);
  odb.prepare("INSERT INTO session VALUES (?, ?, ?, ?, ?)").run("ses_space", "Space dir", dirSpace, "p1", at);
  odb.close();
  assert.equal((await sqliteHistory(ocDb, "opencode", signal())).items[0]?.cwd, dirSpace);

  const mmRoot = join(root, "minimax-space");
  await mkdir(join(mmRoot, "v2", "sqlite"), { recursive: true });
  const mdb = new DatabaseSync(join(mmRoot, "v2", "sqlite", "runtime-state.sqlite"));
  mdb.exec("CREATE TABLE local_runtime_sessions (session_id TEXT, record_json TEXT, workspace_dir TEXT, updated_at_ms INTEGER)");
  mdb.prepare("INSERT INTO local_runtime_sessions VALUES (?, ?, ?, ?)").run("local-session_space", JSON.stringify({ title: "Space", workspaceDir: dirSpace }), dirPlain, at);
  mdb.close();
  assert.equal((await minimaxHistory(mmRoot).read(signal())).items[0]?.cwd, dirSpace);
});

test("MiniMax falls back to workspace_dir and filters archived and internal runtime sessions", async t => {
  const root = await directory(t);
  await mkdir(join(root, "v2", "sqlite"), { recursive: true });
  const db = new DatabaseSync(join(root, "v2", "sqlite", "runtime-state.sqlite"));
  db.exec("CREATE TABLE local_runtime_sessions (session_id TEXT, record_json TEXT, workspace_dir TEXT, updated_at_ms INTEGER)");
  const insert = db.prepare("INSERT INTO local_runtime_sessions VALUES (?, ?, ?, ?)");
  insert.run("local-session_keep", JSON.stringify({ title: "Fallback dir", workspaceDir: "  " }), `${root}/`, at);
  insert.run("local-session_arch", JSON.stringify({ title: "Archived", workspaceDir: root, archived: true }), root, at);
  insert.run("local-session_int", JSON.stringify({ title: "Internal", workspaceDir: root, agentName: "__local_runtime_v2__" }), root, at);
  db.close();
  const result = await minimaxHistory(root).read(signal());
  assert.deepEqual(result.items, [{ provider: "minimax", id: "local-session_keep", title: "Fallback dir", cwd: root, lastActivityAt: at }]);
});

test("Claude skips subagents transcripts even when root path is unnormalized", async t => {
  const root = await directory(t);
  const secondId = "22222222-2222-4222-8222-222222222222";
  await mkdir(join(root, "subagents"), { recursive: true });
  await jsonl(join(root, "subagents", "agent-1.jsonl"), [{ sessionId: id, cwd: root, type: "user", message: { content: "Sub" } }]);
  await jsonl(join(root, "main.jsonl"), [{ sessionId: secondId, cwd: root, type: "user", message: { content: "Main" } }]);
  const result = await jsonlHistory("claude", `${root}//`).read(signal());
  assert.deepEqual(result.items.map(item => item.id), [secondId]);
});

test("Antigravity selects specific workspace over shared project folders, ancestors, and non-git siblings", async t => {
  const root = await directory(t);
  const cliHome = join(root, "antigravity-cli");
  const sharedDir = join(root, "shared-docs");
  const appDir = join(root, "app");
  const gitSibling = join(root, "repo-git");
  const plainSibling = join(root, "repo-plain");
  await mkdir(join(root, "config", "projects"), { recursive: true });
  await mkdir(cliHome, { recursive: true });
  await writeFile(join(root, "config", "projects", "proj_1.json"), JSON.stringify({
    projectResources: { resources: [{ folderUri: pathToFileURL(sharedDir).href }] }
  }));

  const secondId = "22222222-2222-4222-8222-222222222222";
  const thirdId = "33333333-3333-4333-8333-333333333333";
  const deepRepo = join(root, "deep", "repo");
  const backslashSibling = join(root, "a\\b\\c");
  const rawGitSummary = protoBytes(9, Buffer.concat([
    protoBytes(1, pathToFileURL(gitSibling).href),
    protoBytes(2, pathToFileURL(gitSibling).href)
  ]));
  const db = new DatabaseSync(join(cliHome, "conversation_summaries.db"));
  db.exec(`CREATE TABLE conversation_summaries (
    conversation_id TEXT PRIMARY KEY, title TEXT, step_count INTEGER,
    last_modified_time INTEGER, workspace_uris TEXT, project_id TEXT,
    raw_summary BLOB, app_data_dir TEXT
  )`);
  const insert = db.prepare("INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?)");
  insert.run(id, "Shared + ancestor", 3, at, JSON.stringify([
    pathToFileURL(root).href, pathToFileURL(sharedDir).href, pathToFileURL(appDir).href
  ]), "proj_1", null, "antigravity-cli");
  insert.run(secondId, "Git sibling", 2, at, JSON.stringify([
    pathToFileURL(plainSibling).href, pathToFileURL(gitSibling).href
  ]), null, rawGitSummary, "antigravity-cli");
  if (process.platform !== "win32") {
    insert.run(thirdId, "Backslash sibling", 2, at, JSON.stringify([
      pathToFileURL(deepRepo).href, pathToFileURL(backslashSibling).href
    ]), null, null, "antigravity-cli");
  }
  db.close();
  const result = await antigravityHistory(cliHome).read(signal());
  const expected = new Map([
    [id, appDir],
    [secondId, gitSibling]
  ]);
  if (process.platform !== "win32") expected.set(thirdId, deepRepo);
  assert.deepEqual(new Map(result.items.map(item => [item.id, item.cwd])), expected);
});
