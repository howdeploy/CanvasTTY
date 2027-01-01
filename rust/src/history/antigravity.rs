//! Antigravity CLI stores project summaries with optional nested protobuf workspace hints.
use super::*;
use rusqlite::types::ValueRef;

fn varint(input: &mut &[u8]) -> Option<u64> {
    let mut n = 0;
    for shift in (0..64).step_by(7) {
        let byte = input.split_off_first()?;
        if shift == 63 && *byte > 1 {
            return None;
        }
        n |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(n);
        }
    }
    None
}
fn fields(mut input: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    std::iter::from_fn(move || {
        loop {
            let key = varint(&mut input)?;
            match key & 7 {
                0 => {
                    varint(&mut input)?;
                }
                1 => {
                    input = input.get(8..)?;
                }
                2 => {
                    let len = usize::try_from(varint(&mut input)?).ok()?;
                    return Some((key >> 3, input.split_off(..len)?));
                }
                5 => {
                    input = input.get(4..)?;
                }
                _ => return None,
            }
        }
    })
}

fn file_path(value: &str) -> Option<PathBuf> {
    let uri = url::Url::parse(value).ok()?;
    if uri.scheme() != "file" || uri.path().to_ascii_lowercase().contains("%2f") {
        return None;
    }
    let path = uri.to_file_path().ok()?;
    let path = absolute_cwd(&Value::String(path.to_str()?.to_owned()));
    (!path.as_os_str().is_empty()).then_some(path)
}

fn project_dirs(root: &Path, project: &str) -> HashSet<String> {
    let mut shared = HashSet::new();
    if project.is_empty()
        || project.len() > 128
        || !project
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return shared;
    }
    let Some(parent) = root.parent() else {
        return shared;
    };
    let file = parent
        .join("config/projects")
        .join(format!("{project}.json"));
    if within_no_symlink(parent, &file)
        && let Some(config) = metadata::summary(&file)
    {
        for entry in config["projectResources"]["resources"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(path) = entry["folderUri"].as_str().and_then(file_path) {
                shared.insert(project_key(&path));
            }
        }
    }
    shared
}

fn workspace(uris: &str, summary: &[u8], shared: &HashSet<String>) -> Option<PathBuf> {
    let items: Value = serde_json::from_str(uris).ok()?;
    let mut keys = HashSet::new();
    let mut paths = items
        .as_array()?
        .iter()
        .filter_map(|v| file_path(v.as_str()?))
        .filter(|path| keys.insert(project_key(path)))
        .collect::<Vec<_>>();
    if paths.len() == 1 {
        return paths.pop();
    }
    if paths.iter().any(|p| !shared.contains(&project_key(p))) {
        paths.retain(|p| !shared.contains(&project_key(p)));
    }
    let mut git = HashSet::new();
    for (_, workspace) in fields(summary).filter(|(field, _)| *field == 9) {
        let mut uri = None;
        let mut tracked = false;
        for (tag, text) in fields(workspace) {
            match tag {
                1 => uri = std::str::from_utf8(text).ok().and_then(file_path),
                2 => tracked = text.starts_with(b"file:"),
                _ => (),
            }
        }
        if tracked && let Some(path) = uri {
            git.insert(project_key(&path));
        }
    }
    let mut parents = HashSet::new();
    for path in &paths {
        parents.extend(path.ancestors().skip(1).map(project_key));
    }
    paths
        .into_iter()
        .rev()
        .filter(|p| !parents.contains(&project_key(p)))
        .max_by_key(|p| (git.contains(&project_key(p)), p.components().count()))
}
fn time(value: ValueRef<'_>) -> Option<i64> {
    match value {
        ValueRef::Integer(n) if n > 0 => Some(n),
        ValueRef::Real(n) if n > 0.0 => Some(n as i64),
        ValueRef::Text(s) => datetime(std::str::from_utf8(s).ok()?),
        _ => None,
    }
}

pub(super) fn read(db: &Connection, root: &Path) -> rusqlite::Result<Vec<Record>> {
    let c = sqlite::cols(db, "conversation_summaries");
    let column = |field: &'static str| if c.contains(field) { field } else { "NULL" };
    let preview = column("preview");
    let title = column("title");
    let uris = column("workspace_uris");
    let project = column("project_id");
    let raw = column("raw_summary");
    let modified = column("last_modified_time");
    let last_input = column("last_user_input_time");
    let app = column("app_data_dir");
    let parent = column("parent_conversation_id");
    let depth = column("nesting_depth");
    let steps = if c.contains("step_count") {
        "step_count"
    } else {
        "1"
    };
    let sql=format!("SELECT substr(conversation_id,1,129),substr(COALESCE(NULLIF(trim({title}),''),trim({preview})),1,256),
        CASE WHEN length({uris})<=16384 THEN {uris} END,
        CASE WHEN length({project})<=128 THEN {project} END,
        CASE WHEN length({raw})<=65536 THEN {raw} END,
        {modified},{last_input} FROM conversation_summaries
        WHERE (COALESCE({app},'')='' OR {app}=?1) AND COALESCE({parent},'')='' AND COALESCE({depth},0)=0 AND {steps}>0
        ORDER BY COALESCE({modified},{last_input}) DESC LIMIT {MAX_FILES}");
    let mut statement = db.prepare(&sql)?;
    let mut rows = statement.query([root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()])?;
    let mut projects = std::collections::HashMap::new();
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let Some(updated) = time(row.get_ref(5)?).or_else(|| time(row.get_ref(6).ok()?)) else {
            continue;
        };
        let Ok(id) = row.get::<_, String>(0) else {
            continue;
        };
        let title = row.get::<_, String>(1).unwrap_or_default();
        let uris = row.get_ref(2)?.as_str().unwrap_or_default();
        let project = row.get_ref(3)?.as_str().unwrap_or_default();
        let summary = row.get_ref(4)?.as_blob().unwrap_or_default();
        let shared = projects
            .entry(project.to_owned())
            .or_insert_with(|| project_dirs(root, project));
        let cwd = workspace(uris, summary, shared);
        if let Some(record) = make(15, &id, &serde_json::json!(cwd), &title, updated) {
            out.push(record);
        }
    }
    Ok(out)
}

#[cfg(test)]
#[test]
fn project_workspace_prefers_specific_git_checkout_and_handles_truncated_hints() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let app = home.join("antigravity-cli");
    // Windows canonical paths use the verbatim prefix. file: URLs round-trip as ordinary drive paths.
    let home = url::Url::from_file_path(home)
        .unwrap()
        .to_file_path()
        .unwrap();
    let shared = home.join("shared");
    let specific = home.join("app");
    let uri = |path: &Path| url::Url::from_file_path(path).unwrap().to_string();
    let config = home.join("config/projects");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("one.json"),
        serde_json::json!({"projectResources":{"resources":[{"folderUri":uri(&shared)}]}})
            .to_string(),
    )
    .unwrap();
    let choices = serde_json::json!([uri(&home), uri(&shared), uri(&specific)]).to_string();
    assert_eq!(
        workspace(&choices, &[], &project_dirs(&app, "one")),
        Some(specific.clone())
    );
    fn field(number: u8, value: &[u8]) -> Vec<u8> {
        let mut bytes = vec![(number << 3) | 2];
        let mut length = value.len();
        while length > 127 {
            bytes.push((length as u8) | 128);
            length >>= 7;
        }
        bytes.push(length as u8);
        bytes.extend_from_slice(value);
        bytes
    }
    let git = field(
        9,
        &[
            field(1, uri(&specific).as_bytes()),
            field(2, b"file:///repo"),
        ]
        .concat(),
    );
    assert_eq!(workspace(&choices, &git, &HashSet::new()), Some(specific));
    assert_eq!(
        workspace(
            &choices,
            &[74, 255, 255, 255, 255, 255, 255, 255, 255, 255, 1],
            &HashSet::new()
        ),
        Some(shared)
    );
    assert_eq!(
        workspace(r#"["https://example.org/"]"#, &[], &HashSet::new()),
        None
    );
}
