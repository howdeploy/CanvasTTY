import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { AgentChatHistoryItem } from "../../../shared/contracts.ts";
import { historyItem, runSqliteWorker, type HistoryAdapter, type HistoryRecords } from "./historyFiles.ts";

const ANTIGRAVITY_HISTORY_QUERY = `
  const columns = new Set(db.prepare('PRAGMA table_info(conversation_summaries)').all().map(row => row.name));
  if (columns.size === 0) throw new Error('missing table');
  const title = columns.has('title') && columns.has('preview')
    ? "COALESCE(NULLIF(trim(title), ''), NULLIF(trim(preview), ''))"
    : columns.has('title') ? 'title' : columns.has('preview') ? 'preview' : 'NULL';
  const workspaces = columns.has('workspace_uris')
    ? 'CASE WHEN length(workspace_uris) <= 16384 THEN workspace_uris ELSE NULL END'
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
    + workspaces + ' AS workspaceUris, ' + modified + ' AS lastModifiedTime, '
    + userInput + ' AS lastUserInputTime FROM conversation_summaries' + where;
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

function parseWorkspaceCwd(value: unknown): string | null {
  if (typeof value !== "string" || !value.trim()) return null;
  let uris: unknown;
  try { uris = JSON.parse(value); }
  catch { return null; }
  if (!Array.isArray(uris)) return null;
  for (const entry of uris) {
    if (typeof entry !== "string" || !entry.startsWith("file:")) continue;
    try { return fileURLToPath(entry); }
    catch { /* Try the next workspace URI if one is malformed or non-local. */ }
  }
  return null;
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
      const items: AgentChatHistoryItem[] = [];
      let skipped = 0;
      for (const row of rows) {
        const modified = parseTimestamp(row.lastModifiedTime);
        const lastActivityAt = Number.isFinite(modified) ? modified : parseTimestamp(row.lastUserInputTime);
        const item = historyItem("antigravity", {
          id: row.id,
          title: row.title,
          cwd: parseWorkspaceCwd(row.workspaceUris),
          lastActivityAt
        });
        if (item) items.push(item);
        else skipped += 1;
      }
      return { items, skipped };
    }
  };
}
