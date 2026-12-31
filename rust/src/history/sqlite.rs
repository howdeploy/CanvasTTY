//! Read-only metadata queries for provider-owned database schema variants.
use super::*;
use rusqlite::{Row, params};

pub(crate) fn cols(db: &Connection, table: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    if let Ok(mut st) = db.prepare(&format!("PRAGMA table_info({table})"))
        && let Ok(rows) = st.query_map([], |r| r.get::<_, String>(1))
    {
        out.extend(rows.flatten());
    }
    out
}

pub(super) fn read(path: &Path, kind: usize) -> rusqlite::Result<Vec<Record>> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(std::time::Duration::from_millis(1000))?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF")?;
    if kind == 15 {
        return super::antigravity::read(&db, path.parent().unwrap());
    }
    let table = match kind {
        1 => "threads",
        5 => "sessions",
        13 => "local_runtime_sessions",
        _ if !cols(&db, "session_v2").is_empty() => "session_v2",
        _ => "session",
    };
    let c = cols(&db, table);
    let column = |name: &'static str| if c.contains(name) { name } else { "NULL" };
    let id = if kind == 13 { "session_id" } else { "id" };
    let mut title = column("title").to_owned();
    let mut cwd = column("cwd").to_owned();
    let mut filters = vec!["1=1"];
    let time = match kind {
        1 => {
            if c.contains("name") {
                title = format!("COALESCE(NULLIF(name,''),{title})");
            }
            if c.contains("source") {
                filters.push("CASE WHEN json_valid(source) THEN json_extract(source,'$.subagent') END IS NULL");
            }
            if c.contains("attached_thread_parent_id") {
                filters.push("COALESCE(attached_thread_parent_id,'')=''");
            }
            format!(
                "COALESCE({},{}*1000)",
                column("updated_at_ms"),
                column("updated_at")
            )
        }
        3 => {
            let project = cols(&db, "project");
            let fallback = if c.contains("project_id")
                && project.contains("id")
                && project.contains("worktree")
            {
                format!(
                    "(SELECT project.worktree FROM project WHERE project.id={table}.project_id LIMIT 1)"
                )
            } else {
                "NULL".into()
            };
            let directory = column("directory");
            cwd = format!(
                "CASE WHEN trim({directory})<>'' THEN {directory} WHEN trim({cwd})<>'' THEN {cwd} ELSE {fallback} END"
            );
            if c.contains("parent_id") {
                filters.push("COALESCE(parent_id,'')=''");
            }
            if c.contains("time_archived") {
                filters.push("time_archived IS NULL");
            }
            "time_updated".into()
        }
        5 => {
            if c.contains("source") {
                filters.push("COALESCE(source,'') NOT IN ('cron','tool','subagent')");
            }
            if c.contains("created_source") {
                filters.push("COALESCE(created_source,'')<>'subagent'");
            }
            format!(
                "COALESCE({},{})*1000",
                column("last_activity_at"),
                column("started_at")
            )
        }
        13 => {
            let fallback = column("workspace_dir");
            if c.contains("record_json") {
                let field = |key: &str| {
                    format!(
                        "CASE WHEN json_valid(record_json) THEN json_extract(record_json,'$.{key}') END"
                    )
                };
                title = field("title");
                let work = field("workspaceDir");
                cwd = format!("CASE WHEN trim({work})<>'' THEN {work} ELSE {fallback} END");
                filters.push("CASE WHEN json_valid(record_json) THEN json_extract(record_json,'$.archived') END IS NOT 1");
                filters.push("CASE WHEN json_valid(record_json) THEN json_extract(record_json,'$.agentName') END IS NOT '__local_runtime_v2__'");
            } else {
                cwd = fallback.to_owned();
            }
            "updated_at_ms".into()
        }
        _ => return Ok(vec![]),
    };
    let compressed = kind == 5 && c.contains("end_reason") && c.contains("parent_session_id");
    let hidden = if kind == 5 { column("hidden") } else { "NULL" };
    let reason = if compressed { "end_reason" } else { "NULL" };
    let select = format!(
        "SELECT substr({id},1,129),substr({cwd},1,4097),substr({title},1,256),CAST({time} AS INTEGER),{reason},COALESCE({hidden},0) FROM {table} WHERE "
    );
    let mut continuation = if compressed {
        let mut child = filters.clone();
        child.push("parent_session_id=?1");
        if c.contains("model_config") {
            child.push("COALESCE(CASE WHEN json_valid(model_config) THEN json_extract(model_config,'$._delegate_from') END,'')=''");
            child.push("CASE WHEN json_valid(model_config) THEN json_extract(model_config,'$._branched_from') END IS NULL");
            child.push("CASE WHEN json_valid(model_config) THEN json_extract(model_config,'$._reset_from') END IS NULL");
        }
        let query = format!(
            "{select}{} ORDER BY (end_reason IS 'compression') DESC, ({} IS NULL) DESC, {time} DESC, {} DESC, id DESC LIMIT 1",
            child.join(" AND "),
            column("ended_at"),
            column("started_at")
        );
        Some(db.prepare(&query)?)
    } else {
        None
    };
    if kind == 5 {
        if c.contains("parent_session_id") {
            filters.push("COALESCE(parent_session_id,'')=''");
        }
        if c.contains("message_count") {
            filters.push("(message_count IS NULL OR message_count>0)");
        }
        if c.contains("hidden") {
            filters.push("COALESCE(hidden,0)=0");
        }
    }
    let query = format!(
        "{select}{} ORDER BY 4 DESC LIMIT {MAX_FILES}",
        filters.join(" AND ")
    );
    let mut stmt = db.prepare(&query)?;
    let parse = |r: &Row| -> rusqlite::Result<_> {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1).unwrap_or_default(),
            r.get::<_, String>(2).unwrap_or_default(),
            r.get::<_, i64>(3).unwrap_or(0),
            r.get::<_, String>(4).is_ok_and(|s| s == "compression"),
            r.get::<_, bool>(5)?,
        ))
    };
    let mut result = Vec::new();
    for mut row in stmt.query_map([], parse)?.flatten() {
        let mut aliases = Vec::new();
        while row.4 && aliases.len() < 999 {
            let Some(child) = continuation.as_mut() else {
                break;
            };
            let Ok(mut next) = child.query_row(params![row.0], parse) else {
                break;
            };
            if next.0 == row.0 || aliases.contains(&next.0) {
                break;
            }
            aliases.push(row.0);
            if next.1.trim().is_empty() {
                next.1 = row.1;
            }
            if next.2.trim().is_empty() {
                next.2 = row.2;
            }
            row = next;
        }
        if !row.5
            && let Some(mut item) = make(kind, &row.0, &Value::String(row.1), &row.2, row.3)
        {
            item.aliases = aliases;
            result.push(item);
        }
    }
    Ok(result)
}
