import { basename, dirname, isAbsolute, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";
import type { AgentChatHistoryItem } from "../../../shared/contracts.ts";
import { historyPathIdentity } from "../../../shared/projectHistory.ts";
import { historyItem, normalizeHistoryCwd, readJson, record, runSqliteWorker, type HistoryAdapter, type HistoryRecords } from "./historyFiles.ts";

const utf8 = new TextDecoder();
const SAFE_PROJECT_ID = /^[A-Za-z0-9._-]+$/;

const ANTIGRAVITY_HISTORY_QUERY = `
  const columns = new Set(db.prepare('PRAGMA table_info(conversation_summaries)').all().map(row => row.name));
  if (columns.size === 0) throw new Error('missing table');
  const title = columns.has('title') && columns.has('preview')
    ? "COALESCE(NULLIF(trim(title), ''), NULLIF(trim(preview), ''))"
    : columns.has('title') ? 'title' : columns.has('preview') ? 'preview' : 'NULL';
  const workspaces = columns.has('workspace_uris')
    ? 'CASE WHEN length(workspace_uris) <= 16384 THEN workspace_uris ELSE NULL END'
    : 'NULL';
  const projectId = columns.has('project_id')
    ? 'CASE WHEN length(project_id) <= 128 THEN project_id ELSE NULL END'
    : 'NULL';
  const rawSummary = columns.has('raw_summary') && columns.has('workspace_uris')
    ? 'CASE WHEN json_valid(workspace_uris) THEN CASE WHEN json_array_length(workspace_uris) > 1 AND length(raw_summary) <= 65536 THEN raw_summary END END'
    : 'NULL';
  const modified = columns.has('last_modified_time') ? 'last_modified_time' : 'NULL';
  const userInput = columns.has('last_user_input_time') ? 'last_user_input_time' : 'NULL';
  const filters = [];
  const params = [];
  if (columns.has('parent_conversation_id')) filters.push("(parent_conversation_id IS NULL OR parent_conversation_id = '')");
  if (columns.has('nesting_depth')) filters.push('COALESCE(nesting_depth, 0) = 0');
  if (columns.has('step_count')) filters.push('step_count > 0');
  if (columns.has('app_data_dir')) {
    filters.push("(app_data_dir IS NULL OR app_data_dir = '' OR app_data_dir = ?)");
    params.push(workerData.appDataDir);
  }
  const where = filters.length > 0 ? ' WHERE ' + filters.join(' AND ') : '';
  const query = 'SELECT conversation_id AS id, substr(' + title + ', 1, 256) AS title, '
    + workspaces + ' AS workspaceUris, ' + projectId + ' AS projectId, ' + rawSummary + ' AS rawSummary, '
    + modified + ' AS lastModifiedTime, ' + userInput + ' AS lastUserInputTime FROM conversation_summaries' + where;
  return db.prepare(query).all(...params);
`;

function parseTimestamp(value: unknown): number {
  if (typeof value === "number") return Number.isFinite(value) && value > 0 ? value : NaN;
  if (typeof value !== "string") return NaN;
  const trimmed = value.trim();
  if (!trimmed) return NaN;
  const normalized = trimmed
    .replace(/ m=[+-]\d+(?:\.\d+)?$/, "")
    .replace(/^(\d{4}-\d{2}-\d{2}) (\d{2}:\d{2}:\d{2}(?:\.\d+)?)/, "$1T$2")
    .replace(/ ([+-]\d{2})(\d{2})(?: \S+)?$/, "$1:$2")
    .replace(/ UTC$/, "Z");
  const parsed = Date.parse(normalized);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : NaN;
}

function readVarint(bytes: Uint8Array, offset: number): [number, number] | null {
  let value = 0;
  let multiplier = 1;
  for (let i = 0; i < 10 && offset < bytes.length; i += 1) {
    const byte = bytes[offset++]!;
    if (i < 7) value += (byte & 0x7f) * multiplier;
    multiplier *= 128;
    if ((byte & 0x80) === 0) return [value, offset];
  }
  return null;
}

function eachProtoField(bytes: Uint8Array, visit: (field: number, value: Uint8Array) => void): void {
  let offset = 0;
  while (offset < bytes.length) {
    const tag = readVarint(bytes, offset);
    if (!tag) return;
    const [key, next] = tag;
    offset = next;
    const field = Math.floor(key / 8);
    const wire = key & 7;
    if (wire === 0) {
      const skipped = readVarint(bytes, offset);
      if (!skipped) return;
      offset = skipped[1];
    } else if (wire === 1) {
      offset += 8;
    } else if (wire === 2) {
      const len = readVarint(bytes, offset);
      if (!len) return;
      const [size, start] = len;
      if (start + size > bytes.length) return;
      visit(field, bytes.subarray(start, start + size));
      offset = start + size;
    } else if (wire === 5) {
      offset += 4;
    } else {
      return;
    }
  }
}

function toLocalWorkspacePath(uri: string): string | null {
  if (!uri.startsWith("file:")) return null;
  try {
    return normalizeHistoryCwd(fileURLToPath(uri));
  } catch {
    return null;
  }
}

function workspaceKey(path: string): string {
  return historyPathIdentity(path, false, process.platform);
}

function extractGitWorkspacePaths(rawSummary: unknown): Set<string> {
  const gitPaths = new Set<string>();
  if (!(rawSummary instanceof Uint8Array) || rawSummary.byteLength === 0) return gitPaths;
  eachProtoField(rawSummary, (field, value) => {
    if (field !== 9) return;
    let workspaceUri = "";
    let gitRootUri = "";
    eachProtoField(value, (subField, subValue) => {
      if (subField === 1) workspaceUri = utf8.decode(subValue);
      else if (subField === 2) gitRootUri = utf8.decode(subValue);
    });
    if (!gitRootUri.startsWith("file:")) return;
    const resolved = toLocalWorkspacePath(workspaceUri);
    if (resolved) gitPaths.add(workspaceKey(resolved));
  });
  return gitPaths;
}

function parseWorkspacePaths(value: unknown): string[] {
  if (typeof value !== "string" || !value.trim()) return [];
  let uris: unknown;
  try { uris = JSON.parse(value); }
  catch { return []; }
  if (!Array.isArray(uris)) return [];
  const paths: string[] = [];
  const seen = new Set<string>();
  for (const entry of uris) {
    if (typeof entry !== "string") continue;
    const resolved = toLocalWorkspacePath(entry);
    if (!resolved) continue;
    const key = workspaceKey(resolved);
    if (!seen.has(key)) {
      seen.add(key);
      paths.push(resolved);
    }
  }
  return paths;
}

function isStrictAncestor(parent: string, child: string): boolean {
  const rel = relative(parent, child);
  return rel.length > 0 && rel !== ".." && !rel.startsWith(`..${sep}`) && !isAbsolute(rel);
}

function pathDepth(value: string): number {
  return value.split(process.platform === "win32" ? /[/\\]/ : "/").filter(Boolean).length;
}

async function loadSharedProjectPaths(home: string, projectId: unknown): Promise<Set<string>> {
  const shared = new Set<string>();
  if (typeof projectId !== "string" || !SAFE_PROJECT_ID.test(projectId)) return shared;
  try {
    const config = record(await readJson(join(dirname(home), "config", "projects", `${projectId}.json`)));
    const resources = record(config.projectResources).resources;
    if (!Array.isArray(resources)) return shared;
    for (const entry of resources) {
      const uri = record(entry).folderUri;
      if (typeof uri !== "string") continue;
      const resolved = toLocalWorkspacePath(uri);
      if (resolved) shared.add(workspaceKey(resolved));
    }
  } catch { /* Shared project config is optional. */ }
  return shared;
}

function parseWorkspaceCwd(paths: string[], rawSummary?: unknown, sharedProjectPaths?: Set<string>): string | null {
  if (paths.length <= 1) return paths[0] ?? null;
  const specific = sharedProjectPaths && sharedProjectPaths.size > 0
    ? paths.filter((candidate) => !sharedProjectPaths.has(workspaceKey(candidate)))
    : [];
  const scoped = specific.length > 0 ? specific : paths;
  const leaves = scoped.filter((candidate) => !scoped.some((other) => isStrictAncestor(candidate, other)));
  const candidates = leaves.length > 0 ? leaves : scoped;
  if (candidates.length === 1) return candidates[0]!;
  const gitPaths = extractGitWorkspacePaths(rawSummary);
  const gitCandidates = gitPaths.size > 0 ? candidates.filter((candidate) => gitPaths.has(workspaceKey(candidate))) : [];
  const pool = gitCandidates.length > 0 ? gitCandidates : candidates;
  return pool.reduce((best, candidate) => pathDepth(candidate) > pathDepth(best) ? candidate : best);
}

export function antigravityHistory(home: string): HistoryAdapter {
  const appDataDir = basename(home);
  return {
    async read(signal): Promise<HistoryRecords> {
      const rows = await runSqliteWorker(
        join(home, "conversation_summaries.db"),
        ANTIGRAVITY_HISTORY_QUERY,
        { appDataDir },
        signal
      );
      const sharedProjects = new Map<string, Set<string>>();
      const items: AgentChatHistoryItem[] = [];
      let skipped = 0;
      for (const row of rows) {
        const modified = parseTimestamp(row.lastModifiedTime);
        const lastActivityAt = Number.isFinite(modified) ? modified : parseTimestamp(row.lastUserInputTime);
        const paths = parseWorkspacePaths(row.workspaceUris);
        let shared: Set<string> | undefined;
        if (paths.length > 1 && typeof row.projectId === "string") {
          shared = sharedProjects.get(row.projectId);
          if (!shared) {
            signal.throwIfAborted();
            shared = await loadSharedProjectPaths(home, row.projectId);
            sharedProjects.set(row.projectId, shared);
          }
        }
        const item = historyItem("antigravity", {
          id: row.id,
          title: row.title,
          cwd: parseWorkspaceCwd(paths, row.rawSummary, shared),
          lastActivityAt
        });
        if (item) items.push(item);
        else skipped += 1;
      }
      return { items, skipped };
    }
  };
}
