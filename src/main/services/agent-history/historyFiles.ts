import { createReadStream } from "node:fs";
import { open, readdir, stat } from "node:fs/promises";
import { join, posix, win32 } from "node:path";
import { Worker } from "node:worker_threads";
import { normalizeThreadId } from "../../../agent-runtime/runtime-protocol.mjs";
import type { AgentChatHistoryItem, AgentChatHistoryProviderId } from "../../../shared/contracts.ts";

export interface HistoryRecords {
  items: AgentChatHistoryItem[];
  skipped: number;
  aliases?: ReadonlyMap<string, string>;
}

export interface HistoryAdapter {
  read(signal: AbortSignal): Promise<HistoryRecords>;
}

export function unsupportedHistory(provider: string): HistoryAdapter {
  return { read: async (signal) => {
    signal.throwIfAborted();
    throw new Error(`Reading local ${provider} chat history is not supported yet. Use the CLI's session picker.`);
  } };
}

/** Read bounded complete records at the file edges, never materialize a full transcript. */
export async function readJsonMetadata(path: string, signal: AbortSignal): Promise<{ rows: Record<string, unknown>[]; modifiedAt: number }> {
  signal.throwIfAborted();
  const file = await open(path, "r");
  try {
    const info = await file.stat();
    const limit = 64 * 1024;
    const rows: Record<string, unknown>[] = [];
    for (const offset of info.size <= limit ? [0] : [0, Math.max(limit, info.size - limit)]) {
      signal.throwIfAborted();
      // Include the preceding byte so a complete line at the boundary is kept.
      const start = offset > 0 ? offset - 1 : offset;
      const buffer = Buffer.alloc(Math.min(limit + (offset > 0 ? 1 : 0), info.size - start));
      const { bytesRead } = await file.read(buffer, 0, buffer.length, start);
      const lines = buffer.subarray(0, bytesRead).toString("utf8").split("\n");
      if (offset > 0) lines.shift();
      if (start + bytesRead < info.size) lines.pop();
      for (const line of lines) {
        try { if (line.trim()) rows.push(record(JSON.parse(line))); }
        catch { /* Partial or malformed records do not hide other metadata. */ }
      }
    }
    return { rows, modifiedAt: info.mtimeMs };
  } finally { await file.close(); }
}

export function normalizeHistoryCwd(value: unknown, platform: NodeJS.Platform = process.platform): string | null {
  if (typeof value !== "string") return null;
  if (!value.trim() || value.length > 4096 || value.includes("\0")) return null;
  if (platform === "win32") {
    if (!win32.isAbsolute(value)) return null;
    if (/^[a-zA-Z]:[\\/]+$/.test(value)) return `${value.slice(0, 2)}\\`;
    if (/^[\\/]+$/.test(value)) return value[0]!;
    return value.replace(/[\\/]+$/, "");
  }
  if (!posix.isAbsolute(value)) return null;
  if (/^\/+$/.test(value)) return "/";
  return value.replace(/\/+$/, "");
}

export function historyItem(provider: AgentChatHistoryProviderId, value: Record<string, unknown>): AgentChatHistoryItem | null {
  const id = normalizeThreadId(provider, value.id);
  const timestamp = typeof value.lastActivityAt === "number" ? value.lastActivityAt : NaN;
  if (!id || !Number.isFinite(timestamp) || timestamp <= 0 || timestamp > 8.64e15) return null;
  const cwd = normalizeHistoryCwd(value.cwd);
  const title = typeof value.title === "string" ? value.title.replace(/[\u0000-\u001f\u007f]/g, " ").trim().slice(0, 256) : "";
  return { provider, id, title: title || `${provider} · ${id}`, cwd, lastActivityAt: timestamp };
}

export function record(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};
}

export function historyPromptTitle(value: unknown): string {
  if (typeof value === "string") return value.slice(0, 256);
  if (!Array.isArray(value)) return "";
  return value.map(record).filter((part) => typeof part.text === "string")
    .map((part) => String(part.text).slice(0, 256)).join(" ").slice(0, 256);
}

export function missing(error: unknown): boolean {
  return Boolean(error && typeof error === "object" && "code" in error && error.code === "ENOENT");
}

/** Never read the transcript after the first metadata line, or an unbounded summary file. */
export async function readJson(path: string, firstLine = false): Promise<unknown> {
  const file = await open(path, "r");
  try {
    const size = (await file.stat()).size;
    if (!firstLine && size > 512 * 1024) throw new Error("History summary is too large.");
    const buffer = Buffer.alloc(Math.min(size, firstLine ? 64 * 1024 : 512 * 1024));
    const { bytesRead } = await file.read(buffer, 0, buffer.length, 0);
    const text = buffer.subarray(0, bytesRead).toString("utf8");
    if (firstLine && size > bytesRead && !text.includes("\n")) throw new Error("History metadata is too large.");
    return JSON.parse(firstLine ? text.split("\n", 1)[0]! : text);
  } finally {
    await file.close();
  }
}

export async function* historyFiles(root: string, filename: (name: string) => boolean, signal: AbortSignal, depth = 0): AsyncGenerator<string> {
  signal.throwIfAborted();
  for (const entry of await readdir(root, { withFileTypes: true })) {
    signal.throwIfAborted();
    const path = join(root, entry.name);
    // No symlinks: histories cannot make a scan wander outside the provider store.
    if (entry.isDirectory() && depth < 6) yield* historyFiles(path, filename, signal, depth + 1);
    else if (entry.isFile() && filename(entry.name)) yield path;
  }
}

export async function readJsonLines(path: string, visit: (value: unknown) => void, signal: AbortSignal, accept: (line: string) => boolean = () => true): Promise<number> {
  const stream = createReadStream(path, { encoding: "utf8", signal });
  let skipped = 0;
  let pending = "";
  let oversized = false;
  const consume = (): void => {
    if (!pending.trim() || !accept(pending)) return;
    try { visit(JSON.parse(pending)); }
    catch { skipped += 1; }
  };
  try {
    for await (const chunk of stream) {
      signal.throwIfAborted();
      const parts = String(chunk).split("\n");
      for (let index = 0; index < parts.length; index++) {
        if (!oversized) {
          pending += parts[index];
          if (pending.length > 64 * 1024) { pending = ""; oversized = true; skipped += 1; }
        }
        if (index < parts.length - 1) {
          if (!oversized) consume();
          pending = "";
          oversized = false;
        }
      }
    }
    if (!oversized) consume();
  } finally {
    stream.destroy();
  }
  return skipped;
}

/** node:sqlite is built into Electron's Node runtime. Synchronous queries stay off the main/UI thread. */
export async function runSqliteWorker(
  path: string,
  queryBody: string,
  workerData: Record<string, unknown>,
  signal: AbortSignal
): Promise<Record<string, unknown>[]> {
  await stat(path); // A missing store is reported, never created by SQLite.
  signal.throwIfAborted();
  const script = `
    const { parentPort, workerData } = require('node:worker_threads');
    const { DatabaseSync } = require('node:sqlite');
    let db;
    try {
      db = new DatabaseSync(workerData.path, { readOnly: true });
      db.exec('PRAGMA query_only = ON; PRAGMA busy_timeout = 1000');
      const rows = (() => { ${queryBody} })();
      parentPort.postMessage({ rows });
    } catch { parentPort.postMessage({ error: true }); }
    finally { if (db) db.close(); }
  `;
  return new Promise<Record<string, unknown>[]>((resolve, reject) => {
    const worker = new Worker(script, { eval: true, workerData: { path, ...workerData } });
    const finish = (): void => {
      clearTimeout(timer);
      signal.removeEventListener("abort", abort);
      void worker.terminate();
    };
    const abort = (): void => { finish(); reject(new Error("History reading stopped.")); };
    const timer = setTimeout(() => { finish(); reject(new Error("History database read timed out.")); }, 15_000);
    signal.addEventListener("abort", abort, { once: true });
    worker.once("message", (value: { rows?: Record<string, unknown>[]; error?: boolean }) => {
      finish();
      if (value.rows) resolve(value.rows);
      else reject(new Error("History database could not be read. Check access and the provider store format."));
    });
    worker.once("error", () => { finish(); reject(new Error("SQLite history reader is unavailable in this runtime.")); });
    worker.once("exit", (code) => {
      if (code !== 0) { finish(); reject(new Error("History reader stopped.")); }
    });
  });
}

const SQLITE_HISTORY_QUERY = `
  const table = workerData.provider === 'codex' ? 'threads'
    : workerData.provider === 'hermes' ? 'sessions'
    : workerData.provider === 'minimax' ? 'local_runtime_sessions'
    : (db.prepare("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'session_v2'").get() ? 'session_v2' : 'session');
  const columns = new Set(db.prepare('PRAGMA table_info(' + table + ')').all().map(row => row.name));
  if (workerData.provider === 'minimax') {
    const field = key => columns.has('record_json')
      ? "CASE WHEN json_valid(record_json) THEN json_extract(record_json, '$." + key + "') END"
      : 'NULL';
    const fallback = columns.has('workspace_dir') ? 'workspace_dir' : 'NULL';
    const query = 'SELECT id, title, CASE'
      + " WHEN trim(ws) != '' THEN CASE WHEN length(ws) <= 4096 THEN ws END"
      + " WHEN trim(fb) != '' THEN CASE WHEN length(fb) <= 4096 THEN fb END"
      + ' END AS cwd, lastActivityAt FROM ('
      + 'SELECT session_id AS id, substr(' + field('title') + ', 1, 256) AS title, '
      + field('workspaceDir') + ' AS ws, ' + fallback + ' AS fb, updated_at_ms AS lastActivityAt '
      + 'FROM local_runtime_sessions '
      + 'WHERE ' + field('archived') + ' IS NOT 1 AND ' + field('agentName') + " IS NOT '__local_runtime_v2__'"
      + ')';
    return db.prepare(query).all();
  }
  const time = workerData.provider === 'codex'
    ? (columns.has('updated_at_ms') && !columns.has('updated_at') ? 'updated_at_ms'
      : columns.has('updated_at_ms') ? 'COALESCE(updated_at_ms, updated_at * 1000)' : 'updated_at * 1000')
    : workerData.provider === 'hermes'
      ? (columns.has('last_activity_at') && !columns.has('started_at') ? 'last_activity_at * 1000'
        : columns.has('last_activity_at') ? 'COALESCE(last_activity_at, started_at) * 1000' : 'started_at * 1000')
      : 'time_updated';
  const title = workerData.provider === 'codex' && columns.has('name')
    ? (columns.has('title') ? "COALESCE(NULLIF(name, ''), title)" : 'name')
    : columns.has('title') ? 'title' : 'NULL';
  const opencodeProjectCwd = workerData.provider === 'opencode' && columns.has('project_id')
    ? (() => {
        const projectColumns = new Set(db.prepare('PRAGMA table_info(project)').all().map(row => row.name));
        return projectColumns.has('id') && projectColumns.has('worktree')
          ? '(SELECT project.worktree FROM project WHERE project.id = ' + table + '.project_id LIMIT 1)'
          : null;
      })()
    : null;
  let cwd = columns.has('cwd') ? 'cwd' : 'NULL';
  if (workerData.provider === 'opencode') {
    const candidates = [columns.has('directory') && 'directory', columns.has('cwd') && 'cwd', opencodeProjectCwd].filter(Boolean);
    if (candidates.length === 1) cwd = candidates[0];
    else if (candidates.length > 1) {
      cwd = 'CASE ' + candidates.slice(0, -1).map(x => "WHEN trim(" + x + ") != '' THEN " + x).join(' ')
        + ' ELSE ' + candidates[candidates.length - 1] + ' END';
    }
  }
  const filters = [];
  if (workerData.provider === 'codex') {
    if (columns.has('source')) {
      filters.push("CASE WHEN json_valid(source) THEN json_extract(source, '$.subagent') END IS NULL");
    }
    if (columns.has('attached_thread_parent_id')) {
      filters.push("(attached_thread_parent_id IS NULL OR attached_thread_parent_id = '')");
    }
  }
  if (workerData.provider === 'hermes') {
    if (columns.has('parent_session_id')) filters.push("(parent_session_id IS NULL OR parent_session_id = '')");
    if (columns.has('hidden')) filters.push('COALESCE(hidden, 0) = 0');
    if (columns.has('source')) filters.push("COALESCE(source, '') NOT IN ('cron', 'tool', 'subagent')");
    if (columns.has('created_source')) filters.push("COALESCE(created_source, '') != 'subagent'");
    if (columns.has('message_count')) filters.push('(message_count IS NULL OR message_count > 0)');
  }
  if (workerData.provider === 'opencode') {
    if (columns.has('parent_id')) filters.push("(parent_id IS NULL OR parent_id = '')");
    if (columns.has('time_archived')) filters.push('time_archived IS NULL');
  }
  const where = filters.length > 0 ? ' WHERE ' + filters.join(' AND ') : '';
  if (workerData.provider === 'hermes' && columns.has('parent_session_id') && columns.has('end_reason')) {
    const hiddenExpr = columns.has('hidden') ? 'COALESCE(hidden, 0) AS hidden, ' : '0 AS hidden, ';
    const select = 'SELECT id, end_reason, ' + hiddenExpr + 'substr(' + title + ', 1, 256) AS title, '
      + 'CASE WHEN length(' + cwd + ') <= 4096 THEN ' + cwd + ' END AS cwd, '
      + time + ' AS lastActivityAt FROM sessions';
    const childFilters = ['parent_session_id = ?'];
    if (columns.has('source')) childFilters.push("COALESCE(source, '') NOT IN ('cron', 'tool', 'subagent')");
    if (columns.has('created_source')) childFilters.push("COALESCE(created_source, '') != 'subagent'");
    if (columns.has('model_config')) {
      childFilters.push("COALESCE(CASE WHEN json_valid(model_config) THEN json_extract(model_config, '$._delegate_from') END, '') = ''");
      childFilters.push("CASE WHEN json_valid(model_config) THEN json_extract(model_config, '$._branched_from') END IS NULL");
      childFilters.push("CASE WHEN json_valid(model_config) THEN json_extract(model_config, '$._reset_from') END IS NULL");
    }
    const order = ["(end_reason IS 'compression') DESC"];
    if (columns.has('ended_at')) order.push('(ended_at IS NULL) DESC');
    order.push(time + ' DESC');
    if (columns.has('started_at')) order.push('started_at DESC');
    order.push('id DESC');
    const child = db.prepare(select + ' WHERE ' + childFilters.join(' AND ') + ' ORDER BY ' + order.join(', ') + ' LIMIT 1');
    return db.prepare(select + where).all().map(root => {
      let tip = root;
      const seen = new Set([root.id]);
      while (tip.end_reason === 'compression' && seen.size < 1000) {
        const next = child.get(tip.id);
        if (!next || seen.has(next.id)) break;
        seen.add(next.id);
        if (typeof next.cwd !== 'string' || !next.cwd.trim()) next.cwd = tip.cwd;
        if (typeof next.title !== 'string' || !next.title.trim()) next.title = tip.title;
        tip = next;
      }
      const aliases = [...seen].filter(id => id !== tip.id);
      return aliases.length > 0 ? { ...tip, aliases } : tip;
    }).filter(tip => !tip.hidden);
  }
  const query = 'SELECT id, title, CASE WHEN length(cwd) <= 4096 THEN cwd ELSE NULL END AS cwd, lastActivityAt FROM ('
    + 'SELECT id, substr(' + title + ', 1, 256) AS title, ' + cwd + ' AS cwd, ' + time + ' AS lastActivityAt FROM ' + table + where
    + ')';
  return db.prepare(query).all();
`;

export async function sqliteHistory(path: string, provider: "codex" | "hermes" | "opencode" | "minimax", signal: AbortSignal): Promise<HistoryRecords> {
  const rows = await runSqliteWorker(path, SQLITE_HISTORY_QUERY, { provider }, signal);
  const items: AgentChatHistoryItem[] = [];
  const aliases = new Map<string, string>();
  for (const row of rows) {
    const item = historyItem(provider, row);
    if (!item) continue;
    items.push(item);
    if (Array.isArray(row.aliases)) {
      for (const rawAlias of row.aliases) {
        const alias = normalizeThreadId(provider, rawAlias);
        if (alias && alias !== item.id) aliases.set(alias, item.id);
      }
    }
  }
  return { items, skipped: rows.length - items.length, ...(aliases.size > 0 ? { aliases } : {}) };
}
