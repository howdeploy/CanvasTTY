use super::*;
use serde_json::json;

const FIRST: &str = "11111111-1111-4111-8111-111111111111";
const SECOND: &str = "22222222-2222-4222-8222-222222222222";
const AT: i64 = 1_790_596_800_000;

fn put(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}
fn database(path: &Path) -> Connection {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    Connection::open(path).unwrap()
}

#[test]
fn qwen_merges_current_and_legacy_titles_at_tail_boundary() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let header = json!({"sessionId": FIRST, "cwd": home, "title":"tmp"});
    let custom = json!({"type":"system","subtype":"custom_title","systemPayload":{"customTitle":"Исправление 🌱"}});
    let current = home.join(".qwen/projects/work/chats/a.jsonl");
    let old = home.join(".qwen/tmp/work/chats/a.jsonl");
    put(&old, &header.to_string());
    fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1))
        .unwrap();
    put(
        &current,
        &format!("{header}\n{}\n{custom}\n", "x".repeat(600_000)),
    );
    let rows = read(home, 7).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "Исправление 🌱");
    assert_eq!(rows[0].cwd, home);
    assert_eq!(resume_args(7, &rows[0].id).unwrap()[0], "--resume");
}
#[test]
fn cursor_uses_only_valid_sidecars_and_never_opens_store() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let dir = home.join(".cursor/chats/project").join(FIRST);
    put(&dir.join("store.db"), "not a database");
    let mut meta = json!({"schemaVersion":1,"hasConversation":true,"title":"Renamed","cwd":home,"createdAtMs":1,"updatedAtMs":AT});
    put(&dir.join("meta.json"), &meta.to_string());
    let rows = read(home, 12).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].updated, AT);
    assert_eq!(rows[0].title, "Renamed");
    assert_eq!(rows[0].id, FIRST);
    for (field, value) in [
        ("isSubagent", json!(true)),
        ("hasConversation", json!(false)),
        ("schemaVersion", json!(2)),
    ] {
        let original = std::mem::replace(&mut meta[field], value);
        put(&dir.join("meta.json"), &meta.to_string());
        assert!(read(home, 12).unwrap().is_empty());
        meta[field] = original;
    }
}
#[test]
fn grok_reads_summary_timestamps_and_deduplicates_by_id() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    for (file, date, title) in [
        ("one", "2026-09-18T12:00:00Z", "old"),
        ("two", "2026-09-28T14:00:00+02:00", "last"),
    ] {
        put(
            &home.join(".grok/sessions").join(file).join("summary.json"),
            &json!({
                "info":{"id":FIRST,"cwd":home},"session_summary":title,"last_active_at":date
            })
            .to_string(),
        );
    }
    let rows = read(home, 6).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].updated, AT);
    assert_eq!(rows[0].title, "last");
}
#[test]
fn kimi_migrated_chat_prefers_native_id_and_ignores_subagents_and_remote_roots() {
    use md5::{Digest, Md5};
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let legacy = home.join(".kimi");
    let remote = home.join("remote");
    put(
        &legacy.join("kimi.json"),
        &json!({"work_dirs":[{"path":home},{"path":remote,"kaos":"ssh"}]}).to_string(),
    );
    let context = |dir: &Path, id: &str| {
        legacy
            .join("sessions")
            .join(format!("{:x}", Md5::digest(dir.to_str().unwrap())))
            .join(id)
            .join("context.jsonl")
    };
    put(
        &context(home, FIRST),
        r#"{"role":"user","content":"old title"}"#,
    );
    put(
        &context(home, SECOND),
        r#"{"role":"user","content":"legacy only"}"#,
    );
    put(
        &context(&remote, "33333333-3333-4333-8333-333333333333"),
        "",
    );
    let old = read(home, 4).unwrap();
    assert_eq!(old.len(), 2);
    let modern = home.join(".kimi-code/sessions/project");
    for (id, prefix, child) in [(FIRST, "ses_", false), (SECOND, "session_", true)] {
        let id = format!("{prefix}{id}");
        let dir = modern.join(&id);
        put(&dir.join("state.json"),&json!({"id":id,"version":2,"cwd":home,"updatedAt":AT,"custom":{"child_session_kind":if child {"child"} else {"main"}}}).to_string());
        put(
            &dir.join("agents/main/wire.jsonl"),
            &format!(
                "{}\n{}\n{}\n{}\n",
                "x".repeat(80000),
                json!({"type":"turn.prompt","origin":{"kind":"user"},"agentId":"main","input":"first"}),
                json!({"type":"turn.prompt","origin":{"kind":"user"},"agentId":"main","input":[{"text":"latest"}]}),
                json!({"type":"turn.prompt","origin":{"kind":"system"},"agentId":"main","input":"hidden"})
            ),
        );
    }
    let rows = read(home, 4).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .any(|r| r.id == format!("ses_{FIRST}") && r.title == "latest")
    );
    assert!(
        rows.iter()
            .any(|r| r.id == SECOND && r.title == "legacy only")
    );
}
#[test]
fn antigravity_decodes_workspace_uris_filters_summaries_and_parses_go_time() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let app = home.join(".gemini/antigravity-cli");
    let db = database(&app.join("conversation_summaries.db"));
    db.execute_batch("CREATE TABLE conversation_summaries (conversation_id TEXT,title TEXT,preview TEXT,step_count INTEGER,last_modified_time TEXT,last_user_input_time TEXT,workspace_uris TEXT,parent_conversation_id TEXT,nesting_depth INTEGER,app_data_dir TEXT,project_id TEXT,raw_summary BLOB)").unwrap();
    let work = home.join("проект с пробелами");
    let file_uri = |p: &Path| url::Url::from_file_path(p).unwrap().to_string();
    let uris = json!([file_uri(home), file_uri(&work), "https://example.org/"]).to_string();
    for (id, title, date, appname, depth, steps) in [
        (
            FIRST,
            "One",
            "2026-09-28 12:00:00.000000+00:00",
            "antigravity-cli",
            0,
            5,
        ),
        (SECOND, "", "2026-09-28 16:00:00 +0400 +04 m=+1.2", "", 0, 2),
        (
            "33333333-3333-4333-8333-333333333333",
            "excluded",
            "2026-09-28 12:00:00 UTC",
            "antigravity",
            0,
            2,
        ),
        (
            "44444444-4444-4444-8444-444444444444",
            "excluded",
            "2026-09-28 12:00:00 UTC",
            "",
            1,
            2,
        ),
        (
            "55555555-5555-4555-8555-555555555555",
            "excluded",
            "2026-09-28 12:00:00 UTC",
            "",
            0,
            0,
        ),
    ] {
        db.execute("INSERT INTO conversation_summaries VALUES (?1,?2,'Preview',?3,?4,NULL,?5,'',?6,?7,NULL,NULL)",(id,title,steps,date,&uris,depth,appname)).unwrap();
    }
    let rows = read(home, 15).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.cwd == work && r.updated == AT));
    assert!(rows.iter().any(|r| r.id == SECOND && r.title == "Preview"));
}
#[test]
fn claude_pi_and_omp_metadata_support_long_files_and_exclude_subagents() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    for (kind, relative) in [
        (2, ".claude/projects/p"),
        (8, ".pi/agent/sessions"),
        (11, ".omp/agent/sessions"),
    ] {
        let dir = home.join(relative);
        let header = if kind == 2 {
            json!({"sessionId":FIRST,"cwd":home})
        } else {
            json!({"type":"session","id":FIRST,"cwd":home,"title":"original"})
        };
        let title = if kind == 2 {
            json!({"type":"custom-title","customTitle":"renamed"})
        } else {
            json!({"type":"session_info","name":"renamed"})
        };
        let pad = "z".repeat(70000);
        put(
            &dir.join("a.jsonl"),
            &format!("{header}\n{pad}\n{title}\n{pad}\n"),
        );
        if kind == 2 {
            put(
                &dir.join("subagents/b.jsonl"),
                &json!({"sessionId":SECOND,"cwd":home}).to_string(),
            );
        }
        let rows = read(home, kind).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].title,
            if kind == 11 { "original" } else { "renamed" }
        );
    }
}
#[test]
fn minimax_legacy_store_uses_record_json_and_excludes_archived_and_internal_rows() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let db = database(&home.join(".minimax/v2/chats/local-runtime.sqlite"));
    db.execute_batch("CREATE TABLE local_runtime_sessions(session_id TEXT,workspace_dir TEXT,record_json TEXT,updated_at_ms INTEGER)").unwrap();
    for (id, meta) in [
        (
            "native",
            json!({"workspaceDir":home.join("project"),"title":"current"}),
        ),
        ("old", json!({"workspaceDir":"   ","title":"fallback"})),
        ("gone", json!({"archived":true})),
        ("internal", json!({"agentName":"__local_runtime_v2__"})),
    ] {
        db.execute(
            "INSERT INTO local_runtime_sessions VALUES (?1,?2,?3,?4)",
            (id, home.to_str(), meta.to_string(), AT),
        )
        .unwrap();
    }
    let rows = read(home, 13).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .any(|r| r.id == "native" && r.cwd == home.join("project"))
    );
    assert!(rows.iter().any(|r| r.id == "old" && r.cwd == home));
}
#[test]
fn opencode_prioritises_directory_then_cwd_then_project_worktree() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let db = database(&home.join(".local/share/opencode/opencode.db"));
    db.execute_batch("CREATE TABLE project(id TEXT,worktree TEXT);CREATE TABLE session_v2(id TEXT,cwd TEXT,directory TEXT,project_id TEXT,time_updated INTEGER,parent_id TEXT,time_archived INTEGER)").unwrap();
    db.execute("INSERT INTO project VALUES ('p',?1)", [home.to_str()])
        .unwrap();
    for (id, dir, cwd, parent, archived) in [
        (
            "ses_first",
            Some(home.join("a")),
            Some(home.join("b")),
            None,
            None,
        ),
        ("ses_next", None, Some(home.join("b")), None, None),
        ("ses_fallback", None, None, None, None),
        ("ses_child", None, None, Some("child"), None),
        ("ses_gone", None, None, None, Some(AT)),
    ] {
        db.execute(
            "INSERT INTO session_v2 VALUES (?1,?2,?3,'p',?4,?5,?6)",
            (
                id,
                cwd.as_deref().and_then(Path::to_str),
                dir.as_deref().and_then(Path::to_str),
                AT,
                parent,
                archived,
            ),
        )
        .unwrap();
    }
    let rows = read(home, 3).unwrap();
    assert_eq!(rows.len(), 3);
    assert!(
        rows.iter()
            .any(|r| r.id == "ses_first" && r.cwd == home.join("a"))
    );
    assert!(
        rows.iter()
            .any(|r| r.id == "ses_next" && r.cwd == home.join("b"))
    );
    assert!(rows.iter().any(|r| r.id == "ses_fallback" && r.cwd == home));
}
#[test]
fn hermes_follows_only_compression_continuations_and_skips_delegated_or_empty() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let db = database(&home.join(".hermes/state.db"));
    db.execute_batch("CREATE TABLE sessions(id TEXT,title TEXT,cwd TEXT,started_at INTEGER,last_activity_at INTEGER,ended_at INTEGER,end_reason TEXT,parent_session_id TEXT,hidden INTEGER,source TEXT,created_source TEXT,model_config TEXT,message_count INTEGER)").unwrap();
    let root = "20260928_120000_aaaaaa01";
    let tip = "20260928_120500_aaaaaa02";
    for (id, title, parent, reason, at, config, count) in [
        (
            root,
            "Inherited",
            None,
            Some("compression"),
            Some(1000),
            "{}",
            3,
        ),
        (tip, "", Some(root), None, None, "{}", 2),
        (
            "20260928_120600_aaaaaa03",
            "Delegated",
            Some(root),
            None,
            Some(2000),
            r#"{"_delegate_from":"root"}"#,
            3,
        ),
        (
            "20260928_120700_aaaaaa04",
            "Empty",
            None,
            None,
            Some(3000),
            "{}",
            0,
        ),
    ] {
        db.execute(
            "INSERT INTO sessions VALUES (?1,?2,?3,1234,?4,NULL,?5,?6,0,'cli','cli',?7,?8)",
            (id, title, home.to_str(), at, reason, parent, config, count),
        )
        .unwrap();
    }
    let rows = read(home, 5).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "Inherited");
    assert_eq!(rows[0].id, tip);
    assert_eq!(rows[0].updated, 1234000);
}
