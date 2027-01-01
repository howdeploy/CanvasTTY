use crate::manifest;
use serde_json::Value;
use std::{
    fs,
    io::{self, Read},
    path::Path,
    time::Duration,
};
use ureq::tls::{RootCerts, TlsConfig};

pub const SHOWCASE_PAGE_SIZE: usize = 10;
pub const LIMIT: u64 = 25 * 1024 * 1024;
pub fn repository(input: &str) -> Result<String, String> {
    let raw = input.trim();
    let name = raw
        .strip_prefix("https://github.com/")
        .unwrap_or(raw)
        .trim_end_matches('/');
    let name = name.strip_suffix(".git").unwrap_or(name);
    let (owner, repo) = name
        .split_once('/')
        .ok_or("Формат owner/repository или ссылка GitHub")?;
    if ![owner, repo].iter().all(|s| {
        !s.is_empty()
            && s.len() <= 100
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            && !s.starts_with('.')
            && !s.contains("..")
    }) {
        return Err("Некорректное имя репозитория".into());
    }
    Ok(name.to_owned())
}

fn transient(error: &ureq::Error) -> bool {
    matches!(
        error,
        ureq::Error::HostNotFound
            | ureq::Error::Io(_)
            | ureq::Error::Timeout(_)
            | ureq::Error::StatusCode(408 | 429 | 500..=599)
    )
}

fn public_get<T>(
    fallback: bool,
    mut call: impl FnMut(Duration) -> Result<T, ureq::Error>,
) -> Result<T, ureq::Error> {
    let timeout = Duration::from_secs(90);
    let mut result = call(timeout);
    for delay in [1500, 3000] {
        if !matches!(&result,Err(e) if transient(e)&&!(fallback&&unavailable(e))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(delay));
        result = call(timeout);
    }
    result
}
fn request(url: &str) -> Result<ureq::Body, ureq::Error> {
    github(url, false)
}
pub(crate) fn client() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .user_agent("CanvasTTY-Rust")
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .new_agent()
}
fn github(url: &str, raw: bool) -> Result<ureq::Body, ureq::Error> {
    let agent = client();
    let fallback = !url.starts_with("https://api.github.com/");
    let response = public_get(fallback, |remaining| {
        let mut request = agent.get(url);
        if let Some(value) = crate::github_auth::bearer(url) {
            request = request.header("Authorization", value.as_str());
        }
        request
            .config()
            .timeout_global(Some(remaining))
            .timeout_resolve(Some(Duration::from_secs(if fallback { 5 } else { 12 })))
            .timeout_connect(Some(Duration::from_secs(if fallback { 8 } else { 15 })))
            .build()
            .header("Accept-Encoding", "identity")
            .header(
                "Accept",
                if raw {
                    "application/vnd.github.raw+json"
                } else {
                    "*/*"
                },
            )
            .call()
    })?;
    if !response.status().is_success() {
        return Err(ureq::Error::StatusCode(response.status().as_u16()));
    }
    Ok(response.into_body())
}
pub fn search(term: &str, page: usize) -> Result<Vec<String>, String> {
    let term = term
        .trim()
        .strip_prefix("canvastty-plugin-")
        .unwrap_or(term.trim());
    if term.len() > 64
        || !term
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return Err("Проверьте название плагина".into());
    }
    let mut url = url::Url::parse("https://api.github.com/search/repositories").unwrap();
    url.query_pairs_mut()
        .append_pair(
            "q",
            &format!("canvastty-plugin-{term} in:name is:public archived:false"),
        )
        .append_pair("page", &page.clamp(1, 100).to_string())
        .append_pair("per_page", &SHOWCASE_PAGE_SIZE.to_string());
    let mut body = request(url.as_str()).map_err(|e| e.to_string())?;
    let value: Value =
        serde_json::from_reader(body.as_reader().take(1024 * 1024)).map_err(|e| e.to_string())?;
    let names = value["items"]
        .as_array()
        .ok_or("Нет результатов поиска")?
        .iter()
        .filter(|r| r["private"] == false && r["archived"] == false)
        .filter_map(|r| repository(r["full_name"].as_str()?).ok())
        .filter(|name| {
            name.split_once('/')
                .is_some_and(|(_, r)| r.to_ascii_lowercase().starts_with("canvastty-plugin-"))
        })
        .take(SHOWCASE_PAGE_SIZE)
        .collect();
    Ok(names)
}

fn extract(input: impl Read, dir: &Path) -> Result<(), String> {
    let compressed = flate2::read::GzDecoder::new(input.take(LIMIT + 1));
    let mut archive = tar::Archive::new(compressed.take(LIMIT + 2 * 1024 * 1024));
    let mut used = 0u64;
    let mut prefix = None;
    let mut paths = std::collections::HashSet::new();
    let err = |e: io::Error| e.to_string();
    for (count, item) in archive.entries().map_err(err)?.enumerate() {
        if count >= 501 {
            return Err("Больше 500 файлов".into());
        }
        let file = item.map_err(err)?;
        if file.header().entry_type().is_pax_global_extensions()
            && count == 0
            && file.size() <= 1024
        {
            continue;
        }
        let path = file.path().map_err(err)?.into_owned();
        let path = path.to_str().ok_or("Требуется UTF-8")?;
        if file.header().entry_type().is_dir() && !path.contains('/') {
            manifest::safe_relative(path)?;
            prefix = Some(path.to_owned());
            continue;
        }
        let (root, relative) = path
            .split_once('/')
            .ok_or("Ожидался архив GitHub с общим корнем")?;
        manifest::safe_relative(root)?;
        if prefix.get_or_insert_with(|| root.to_owned()) != root {
            return Err("Несколько корней архива".into());
        }
        let ty = file.header().entry_type();
        if relative.is_empty() && ty.is_dir() {
            continue;
        }
        if !ty.is_file() && !ty.is_dir() {
            return Err("Ссылки и специальные файлы не поддерживаются".into());
        }
        let rel = checked_path(relative, &mut paths)?;
        let path = dir.join(rel);
        if ty.is_dir() {
            fs::create_dir_all(path).map_err(err)?;
            continue;
        }
        let len = file.size();
        used = used.saturating_add(len);
        if used > LIMIT || len > 8 * 1024 * 1024 {
            return Err("Превышен размер плагина".into());
        }
        write_file(&path, file, len)?;
    }
    Ok(())
}
// The public API can remain reachable when the two CDN hosts fail name resolution.
// Never switch origins after a rejected permission, rate limit or malformed archive.
fn unavailable(err: &ureq::Error) -> bool {
    matches!(
        err,
        ureq::Error::HostNotFound | ureq::Error::Timeout(_) | ureq::Error::Io(_)
    )
}
fn manifest_source(repo: &str, entry: &str, api: bool) -> Result<ureq::Body, ureq::Error> {
    if !api {
        match request(&format!(
            "https://raw.githubusercontent.com/{repo}/HEAD/{entry}"
        )) {
            Err(e) if unavailable(&e) => (),
            other => return other,
        }
    }
    github(
        &format!("https://api.github.com/repos/{repo}/contents/{entry}"),
        true,
    )
}
pub fn metadata(name: &str) -> Result<Value, String> {
    metadata_from(name, false)
}
fn metadata_from(name: &str, api: bool) -> Result<Value, String> {
    let repo = repository(name)?;
    for entry in ["metadata/canvastty.plugin.json", "canvastty.plugin.json"] {
        let mut body = match manifest_source(&repo, entry, api) {
            Ok(body) => body,
            Err(ureq::Error::StatusCode(404)) => continue,
            Err(e) => return Err(e.to_string()),
        };
        let mut bytes = Vec::new();
        body.as_reader()
            .take(manifest::MAX_MANIFEST + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        return manifest::parse(&bytes);
    }
    Err("Не найден манифест GitHub".into())
}

fn api_files<R: Read>(
    dir: &Path,
    listing: &Value,
    mut read: impl FnMut(&str, u64) -> Result<R, String>,
) -> Result<(), String> {
    let rows = listing["tree"]
        .as_array()
        .filter(|t| listing["truncated"] == false && !t.is_empty() && t.len() <= 500)
        .ok_or("Неполный список файлов с GitHub")?;
    let mut files = vec![];
    let mut used = 0_u64;
    let mut paths = std::collections::HashSet::new();
    for row in rows {
        let path = checked_path(row["path"].as_str().unwrap_or(""), &mut paths)?;
        if row["type"] == "tree" && row["mode"] == "040000" {
            continue;
        }
        if row["type"] != "blob" || !matches!(row["mode"].as_str(), Some("100644" | "100755")) {
            return Err("Ссылки и специальные файлы не поддерживаются".into());
        }
        let id = row["sha"]
            .as_str()
            .filter(|s| s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            .ok_or("Некорректный идентификатор файла")?;
        let size = row["size"].as_u64().ok_or("Неизвестен размер файла")?;
        used = used.saturating_add(size);
        if used > LIMIT || size > 8 * 1024 * 1024 {
            return Err("Превышен размер плагина".into());
        }
        files.push((path, id, size));
    }
    for (path, id, size) in files {
        write_file(&dir.join(path), read(id, size)?, size)?;
    }
    Ok(())
}
fn from_api(name: &str, base: &Path, preview: Value) -> Result<(tempfile::TempDir, Value), String> {
    let prefix = format!("https://api.github.com/repos/{name}/git");
    let mut body =
        request(&format!("{prefix}/trees/HEAD?recursive=1")).map_err(|e| e.to_string())?;
    let listing: Value =
        serde_json::from_reader(body.as_reader().take(1024 * 1024)).map_err(|e| e.to_string())?;
    staging(base, preview, |dir| {
        api_files(dir, &listing, |id, _| {
            github(&format!("{prefix}/blobs/{id}"), true)
                .map(ureq::Body::into_reader)
                .map_err(|e| e.to_string())
        })
    })
}
fn write_file(path: &Path, input: impl Read, len: u64) -> Result<(), String> {
    let err = |e: io::Error| e.to_string();
    fs::create_dir_all(path.parent().ok_or("Нет родителя")?).map_err(err)?;
    let mut out = fs::File::create_new(path).map_err(err)?;
    if io::copy(&mut input.take(len + 1), &mut out).map_err(err)? != len {
        return Err("Размер файла не совпадает".into());
    }
    Ok(())
}
fn checked_path(
    path: &str,
    paths: &mut std::collections::HashSet<String>,
) -> Result<std::path::PathBuf, String> {
    let rel = manifest::safe_relative(path)?;
    if rel.components().count() > 24
        || rel.to_string_lossy().len() > 420
        || !paths.insert(rel.to_string_lossy().to_lowercase())
    {
        return Err("Слишком глубокий или повторяющийся путь".into());
    }
    Ok(rel)
}
pub fn stage(name: &str, base: &Path) -> Result<(tempfile::TempDir, Value), String> {
    let name = repository(name)?;
    let preview = metadata(&name)?;
    let mut body = match request(&format!("https://codeload.github.com/{name}/tar.gz/HEAD")) {
        Ok(body) => body,
        Err(e) if unavailable(&e) => return from_api(&name, base, preview),
        Err(e) => return Err(e.to_string()),
    };
    if body.content_length().is_some_and(|n| n > LIMIT) {
        return Err("Архив превышает 25 МиБ".into());
    }
    unpack(base, body.as_reader(), preview)
}
fn unpack(
    base: &Path,
    stream: impl Read,
    preview: Value,
) -> Result<(tempfile::TempDir, Value), String> {
    staging(base, preview, |dir| extract(stream, dir))
}
fn staging(
    base: &Path,
    preview: Value,
    download: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(tempfile::TempDir, Value), String> {
    fs::create_dir_all(base).map_err(|e| e.to_string())?;
    if base.is_symlink() {
        return Err("Ссылки в каталоге плагинов не поддерживаются".into());
    }
    let dir = tempfile::Builder::new()
        .prefix("plugin-")
        .tempdir_in(base)
        .map_err(|e| e.to_string())?;
    download(dir.path())?;
    let data = manifest::check(dir.path())?;
    if data != preview {
        return Err("Манифест плагина изменился во время загрузки".into());
    }
    Ok((dir, data))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_reconnects_for_transient_get_failures_only() {
        let mut tries = 0;
        let response = public_get(false, |remaining| {
            tries += 1;
            if tries == 1 {
                return Err(ureq::Error::HostNotFound);
            }
            if tries == 2 {
                return Err(ureq::Error::Io(io::Error::other(
                    "failed to lookup address information",
                )));
            }
            assert_eq!(remaining, Duration::from_secs(90));
            Ok(7)
        });
        assert_eq!(response.unwrap(), 7);
        assert_eq!(tries, 3);
        let mut tries = 0;
        let response = public_get::<()>(false, |_| {
            tries += 1;
            Err(ureq::Error::StatusCode(403))
        });
        assert!(response.is_err());
        assert_eq!(tries, 1);
        let mut tries = 0;
        assert!(
            public_get::<()>(true, |_| {
                tries += 1;
                Err(ureq::Error::HostNotFound)
            })
            .is_err()
        );
        assert_eq!(tries, 1);
        for code in [408, 429, 500, 503, 599] {
            assert!(transient(&ureq::Error::StatusCode(code)))
        }
        for code in [301, 401, 403, 404, 422] {
            assert!(!transient(&ureq::Error::StatusCode(code)))
        }
    }
    #[test]
    fn preview_matches_the_downloaded_manifest_and_cleans_failed_installs() {
        let root = tempfile::tempdir().unwrap();
        let mut preview = serde_json::json!({"apiVersion":1,"id":"test.archive","name":"Test","version":"1.2.3","description":"Test","permissions":[],"contributions":[{"kind":"window","id":"view","title":"View","entry":"index.html","defaultSize":{"width":500,"height":420}}]});
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (path, data) in [
            ("repo/metadata/canvastty.plugin.json", preview.to_string()),
            ("repo/index.html", String::from("<!doctype html>")),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_mode(0o644);
            header.set_size(data.len() as u64);
            header.set_cksum();
            tar.append_data(&mut header, path, data.as_bytes()).unwrap();
        }
        let archive = tar.into_inner().unwrap().finish().unwrap();
        let (dir, meta) = unpack(root.path(), archive.as_slice(), preview.clone()).unwrap();
        assert_eq!(meta, preview);
        drop(dir);
        preview["permissions"] = serde_json::json!(["files:read"]);
        assert!(
            unpack(root.path(), archive.as_slice(), preview)
                .unwrap_err()
                .contains("изменился")
        );
        assert!(fs::read_dir(root.path()).unwrap().next().is_none());
    }
    #[test]
    fn github_identity_and_safe_extraction() {
        for raw in [
            "../escape",
            "https://github.com/owner/repo/extra",
            "user/repo?token=private",
            "https://domain.invalid/project/repo",
            "--name/.git",
        ] {
            assert!(repository(raw).is_err())
        }
        assert_eq!(
            repository("https://github.com/test/repository.git").unwrap(),
            "test/repository"
        );
        let tmp = tempfile::tempdir().unwrap();
        let data = |kind| {
            let mut archive = tar::Builder::new(flate2::write::GzEncoder::new(
                Vec::new(),
                flate2::Compression::fast(),
            ));
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(kind);
            h.set_size(5);
            h.set_mode(0o755);
            h.set_cksum();
            archive
                .append_data(&mut h, "user-repo/metadata/demo", &b"hello"[..])
                .unwrap();
            archive.into_inner().unwrap().finish().unwrap()
        };
        assert!(extract(data(tar::EntryType::Symlink).as_slice(), tmp.path()).is_err());
        let bytes = data(tar::EntryType::Regular);
        extract(bytes.as_slice(), tmp.path()).unwrap();
        assert_eq!(
            fs::read(tmp.path().join("metadata/demo")).unwrap(),
            b"hello"
        );
        assert!(extract(bytes.as_slice(), tmp.path()).is_err());
    }
    #[test]
    fn github_api_requires_a_complete_tree_of_bounded_regular_files() {
        use serde_json::json;
        let blob = json!({"type":"blob","path":"meta/entry.txt","sha":"a".repeat(40),"size":3,"mode":"100644"});
        let ok =
            json!({"truncated":false,"tree":[{"type":"tree","path":"meta","mode":"040000"},blob]});
        let tmp = tempfile::tempdir().unwrap();
        for (field, value) in [
            ("mode", json!("120000")),
            ("mode", json!("160000")),
            ("path", json!("../file")),
            ("size", json!(8_388_609)),
            ("sha", json!("x".repeat(40))),
        ] {
            let mut listing = ok.clone();
            listing["tree"][1][field] = value;
            assert!(
                api_files::<&[u8]>(tmp.path(), &listing, |_, _| panic!("unexpected download"))
                    .is_err()
            )
        }
        let mut collision = blob.clone();
        collision["path"] = json!("META/entry.txt");
        for tree in [
            json!({"truncated":true,"tree":[blob]}),
            json!({"truncated":false,"tree":[blob,collision]}),
        ] {
            assert!(api_files::<&[u8]>(tmp.path(), &tree, |_, _| panic!()).is_err())
        }
        for data in [&[1u8, 2][..], &[1u8, 2, 3, 4][..]] {
            assert!(
                staging(tmp.path(), Value::Null, |dir| api_files(
                    dir,
                    &ok,
                    |_, _| Ok(data)
                ))
                .is_err()
            );
        }
        assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
        api_files(tmp.path(), &ok, |id, len| {
            assert_eq!(id, "a".repeat(40));
            assert_eq!(len, 3);
            Ok(&[1u8, 2, 3][..])
        })
        .unwrap();
        assert_eq!(
            fs::read(tmp.path().join("meta/entry.txt")).unwrap(),
            vec![1, 2, 3]
        );
        for code in [301, 403, 404, 429, 503] {
            assert!(!unavailable(&ureq::Error::StatusCode(code)))
        }
    }
    #[test]
    #[ignore = "original public plugin via the GitHub REST API"]
    fn public_api_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = "4444cjtr/canvastty-plugin-example";
        let preview = metadata_from(repo, true).unwrap();
        let (dir, data) = from_api(repo, tmp.path(), preview).unwrap();
        assert_eq!(data["id"], "com.example.plugin");
        assert!(dir.path().join("app.html").is_file());
    }
    #[test]
    #[ignore = "public catalog with network access"]
    fn public_discovery() {
        let hits = search("example", 1).unwrap();
        assert!(
            hits.iter()
                .any(|r| r == "4444cjtr/canvastty-plugin-example")
        );
        assert_eq!(
            metadata("4444cjtr/canvastty-plugin-example").unwrap()["id"],
            "com.example.plugin"
        );
    }
    #[test]
    #[ignore = "public GitHub network fixture"]
    fn public_example() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = "4444cjtr/canvastty-plugin-example";
        let (folder, plugin) = stage(repo, tmp.path()).unwrap();
        assert_eq!(plugin["id"], "com.example.plugin");
        assert!(
            folder
                .path()
                .join("metadata/canvastty.plugin.json")
                .is_file()
        );
        assert!(folder.path().join("app.html").is_file());
        drop(folder);
        assert!(fs::read_dir(tmp.path()).unwrap().next().is_none());
    }
}
