//! A Duo peer can send a bounded text message to an already running Echo service.
//! It cannot start a plugin, select arbitrary RPC methods or request storage or secrets.
use super::{Pack, services};
use serde_json::{Value, json};

const ECHO_EXAMPLE: &str = "2a45b3de652564ff01197fd0d744448e3efdbc2a7b9f5d00b6c3b4a27bc02e60";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Echo {
    pub plugin: String,
    pub placement: String,
    revision: String,
    contribution: String,
}
fn eligible(p: &Pack) -> bool {
    p.enabled && p.session_api && p.native.is_some() && p.runtime.running("echo")
        && p.manifest["services"].as_array().is_some_and(|rows|rows.iter().any(|s|s["id"]=="echo"))
        // The known v2.2.2 demo also declares "secrets" for a different method. Its
        // verified echo handler only increments a local counter. No other such grants.
        && (p.native.as_deref()==Some(ECHO_EXAMPLE) ||
            p.manifest["permissions"].as_array().is_some_and(|rows|rows.iter().all(|i|i=="storage")))
}

impl Echo {
    pub(crate) fn for_placement(pack: &Pack, row: &Value) -> Option<Self> {
        let plugin = pack.manifest["id"].as_str()?;
        let placement = row["id"].as_str()?;
        let contribution = row["contributionId"].as_str()?;
        if !eligible(pack)
            || row["pluginId"] != plugin
            || !crate::manifest::valid_id(plugin, 80)
            || !crate::manifest::valid_id(contribution, 64)
            || placement.is_empty()
            || placement.len() > 80
            || !placement
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
            || !pack.manifest["contributions"]
                .as_array()?
                .iter()
                .any(|c| c["id"] == contribution && c["kind"] == "canvas-app")
        {
            return None;
        }
        Some(Self {
            plugin: plugin.to_owned(),
            placement: placement.to_owned(),
            revision: pack.native.clone()?,
            contribution: contribution.to_owned(),
        })
    }
    pub(crate) fn live(&self, pack: &Pack, row: &Value) -> bool {
        Self::for_placement(pack, row).as_ref() == Some(self)
    }
    pub(crate) fn send(
        &self,
        pack: &Pack,
        args: &Value,
        until: std::time::Instant,
    ) -> Option<Reply> {
        let text = message(args, &self.plugin)?;
        if !eligible(pack)
            || pack.manifest["id"] != self.plugin
            || pack.native.as_ref() != Some(&self.revision)
            || pack.checked_manifest().ok()? != pack.manifest
            || crate::manifest::digest(&pack.root).ok()? != self.revision
        {
            return None;
        }
        if std::time::Instant::now() >= until {
            return None;
        }
        let ticket = pack
            .runtime
            .call(&json!({"serviceId":"echo","method":"echo","params":{"text":text}}))
            .ok()?;
        Some(Reply {
            ticket,
            text: text.to_owned(),
        })
    }
}

fn message<'a>(args: &'a Value, plugin: &str) -> Option<&'a str> {
    if args.as_array()?.len() != 4
        || args[0] != plugin
        || args[1] != "echo"
        || args[2] != "echo"
        || args[3].as_object()?.len() != 1
    {
        return None;
    }
    args[3]["text"].as_str().filter(|s| {
        !s.trim().is_empty() && !s.chars().any(char::is_control) && s.encode_utf16().count() <= 2048
    })
}
pub(crate) struct Reply {
    ticket: services::Ticket,
    text: String,
}
impl Reply {
    pub(crate) fn poll(&self) -> Result<Option<Value>, ()> {
        match self.ticket.try_recv() {
            Ok(Ok(data)) if data["echo"]["text"] == self.text => {
                let count = data["count"]
                    .as_u64()
                    .filter(|n| *n <= 9_007_199_254_740_991)
                    .ok_or(())?;
                Ok(Some(
                    json!({"echo":{"text":self.text},"count":count,"serviceId":"echo"}),
                ))
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
            _ => Err(()),
        }
    }
}

#[cfg(test)]
pub(crate) fn fixture(
    w: &mut crate::Workspace,
) -> impl Fn(&crate::Workspace, &eframe::egui::Context) + use<> {
    let temp = tempfile::tempdir().unwrap();
    let mut pack = super::example("service-echo", ECHO_EXAMPLE);
    pack.session_api = true;
    w.plugins.push(pack);
    move |w, ctx| {
        let p = w.plugins.last().unwrap();
        p.runtime
            .tick(
                ctx,
                p,
                &temp.path().join("profile.json"),
                w,
                &Default::default(),
            )
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn echo_bridge_rejects_hidden_methods_parameters_and_extra_response_fields() {
        let plugin = "com.example.service-echo";
        let args = json!([plugin,"echo","echo",{"text":"test"}]);
        assert_eq!(message(&args, plugin), Some("test"));
        assert!(message(&args, "other").is_none());
        for bad in [
            json!([plugin, "echo", "token", {}]),
            json!([plugin, "echo", "canvastty.initialize", {}]),
            json!([plugin,"other","echo",{"text":"test"}]),
            json!([plugin,"echo","echo",{"text":"test","key":"count"}]),
            json!([plugin,"echo","echo",{"text":"x".repeat(2049)}]),
            json!([plugin,"echo","echo",{"text":"x\n"}]),
        ] {
            assert!(message(&bad, plugin).is_none());
        }
        let (tx, ticket) = std::sync::mpsc::sync_channel(1);
        let reply = Reply {
            ticket,
            text: "test".into(),
        };
        tx.send(Ok(
            json!({"echo":{"text":"test","other":"no"},"count":1,"secret":"no"}),
        ))
        .unwrap();
        assert_eq!(
            reply.poll(),
            Ok(Some(
                json!({"echo":{"text":"test"},"count":1,"serviceId":"echo"})
            ))
        );
        tx.send(Ok(json!({"echo":{"text":"other"},"count":2})))
            .unwrap();
        assert!(reply.poll().is_err());
    }

    #[test]
    #[ignore = "requires Node and the unmodified v2.2.2 example, isolated profile only"]
    fn original_echo_via_duo_needs_a_placed_running_trusted_revision() {
        use eframe::egui::Context;
        use std::time::{Duration, Instant};
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("profile.json");
        let w = crate::Workspace::default();
        let ctx = Context::default();
        let mut pack = super::super::example("service-echo", ECHO_EXAMPLE);
        let row =
            json!({"id":"canvas-1","pluginId":"com.example.service-echo","contributionId":"echo"});
        assert!(Echo::for_placement(&pack, &row).is_none());
        pack.session_api = true;
        assert!(Echo::for_placement(&pack, &row).is_none());
        let run = |p: &Pack| {
            p.runtime
                .tick(&ctx, p, &path, &w, &Default::default())
                .unwrap()
        };
        run(&pack);
        let target = Echo::for_placement(&pack, &row).unwrap();
        assert!(!target.live(
            &pack,
            &json!({"id":"canvas-2","pluginId":target.plugin,"contributionId":"echo"})
        ));
        let args = json!([target.plugin,"echo","echo",{"text":"Duo"}]);
        let reply = target
            .send(&pack, &args, Instant::now() + Duration::from_secs(5))
            .unwrap();
        let until = Instant::now() + Duration::from_secs(6);
        loop {
            run(&pack);
            if let Some(answer) = reply.poll().unwrap() {
                assert_eq!(
                    answer,
                    json!({"echo":{"text":"Duo"},"count":1,"serviceId":"echo"})
                );
                break;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(20));
        }
        pack.session_api = false;
        assert!(!target.live(&pack, &row));
        assert!(
            target
                .send(&pack, &args, Instant::now() + Duration::from_secs(5))
                .is_none()
        );
        pack.session_api = true;
        pack.native = Some("different".into());
        assert!(!target.live(&pack, &row));
        pack.runtime.stop();
    }
}

/// The Duo adapter exposes only strongly typed, read-only discovery and explicit
/// playlist creation. No callable plugin page, host credentials or absolute paths.
pub(crate) mod data {
    use super::super::{Pack, bridge, resources::Roots, services};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
    use serde_json::{Value, json};
    use std::path::Path;
    use wry::http::Request;

    #[derive(Clone, PartialEq, Eq)]
    pub(crate) struct Access {
        pub plugin: String,
        pub version: String,
        pub placement: String,
        contribution: String,
        revision: String,
        pub storage: bool,
        pub files: bool,
        pub media: bool,
        pub browser: bool,
        pub read: bool,
        pub write: bool,
    }
    impl Access {
        pub(crate) fn candidate(pack: &Pack, row: &Value) -> Option<Self> {
            let plugin = pack.manifest["id"].as_str()?;
            let placement = row["id"].as_str()?;
            let contribution = row["contributionId"].as_str()?;
            let revision = pack.scripts.as_ref()?;
            if !pack.enabled
                || pack.api.as_ref() != Some(revision)
                || !crate::pairing::valid(revision, 32)
                || !crate::manifest::valid_id(plugin, 80)
                || row["pluginId"] != plugin
                || placement.is_empty()
                || placement.len() > 80
                || !placement
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                || !crate::manifest::valid_id(contribution, 64)
                || !pack.manifest["contributions"]
                    .as_array()?
                    .iter()
                    .any(|v| v["kind"] == "canvas-app" && v["id"] == contribution)
            {
                return None;
            }
            let storage = services::permission(pack, "storage");
            let files = services::permission(pack, "files:read");
            let media = pack.extended_api && services::permission(pack, "media:library");
            let browser = services::permission(pack, "browser:open");
            if !storage && !files && !media && !browser {
                return None;
            }
            let version = pack.manifest["version"]
                .as_str()
                .filter(|v| crate::manifest::semver(v, false).is_some())?;
            Some(Self {
                plugin: plugin.to_owned(),
                version: version.to_owned(),
                placement: placement.to_owned(),
                revision: revision.clone(),
                contribution: contribution.to_owned(),
                storage,
                files,
                media,
                browser,
                read: media && services::permission(pack, "playlists:read"),
                write: media && services::permission(pack, "playlists:write"),
            })
        }
        pub(crate) fn bound(&self, pack: &Pack, row: &Value, verify: bool) -> bool {
            Self::candidate(pack, row).as_ref() == Some(self)
                && (!verify
                    || pack
                        .checked_manifest()
                        .is_ok_and(|manifest| manifest == pack.manifest)
                        && crate::manifest::digest(&pack.root).as_ref() == Ok(&self.revision))
        }
        pub(crate) fn choices(&self, pack: &Pack, library: bool) -> Vec<(String, String)> {
            let allowed = if library { self.media } else { self.files };
            if !allowed || pack.manifest["id"] != self.plugin {
                return vec![];
            }
            let roots = if library {
                &pack.libraries
            } else {
                &pack.roots
            };
            let Ok(list) = roots.list() else {
                return vec![];
            };
            list.as_array()
                .into_iter()
                .flatten()
                .take(32)
                .filter_map(|row| {
                    let id = row["id"]
                        .as_str()
                        .filter(|id| crate::pairing::valid(id, 16))?;
                    let name = row["name"].as_str().filter(|n| part(n))?;
                    Some((id.to_owned(), name.to_owned()))
                })
                .collect()
        }
        pub(crate) fn select(
            &self,
            pack: &Pack,
            row: &Value,
            library: bool,
            id: &str,
        ) -> Option<Root> {
            if !self.bound(pack, row, true) {
                return None;
            }
            let (_, name) = self
                .choices(pack, library)
                .into_iter()
                .find(|(key, _)| key == id)?;
            let grants = if library {
                &pack.libraries
            } else {
                &pack.roots
            };
            Some(Root {
                grants: grants.clone(),
                id: id.to_owned(),
                name,
                alias: crate::pairing::id(16).ok()?,
                stamp: grants.duo_root_identity(id)?,
                library,
            })
        }
    }

    pub(crate) fn key(raw: &str) -> bool {
        let lower = raw.to_ascii_lowercase();
        bridge::storage_key(raw)
            && !raw.starts_with(['.', '_'])
            && crate::files::safe_name(raw)
            && ![
                "secret",
                "token",
                "pass",
                "credential",
                "keyring",
                "cookie",
                "auth",
                "session",
                "draft",
                "apikey",
                "api_key",
                "api-key",
                "prototype",
                "constructor",
            ]
            .iter()
            .any(|s| lower.contains(s))
    }
    pub(crate) struct GuestStore {
        pub key: String,
        dir: tempfile::TempDir,
    }
    impl GuestStore {
        pub(crate) fn new(name: &str) -> Option<Self> {
            if !key(name) {
                return None;
            }
            let mut directory = tempfile::Builder::new();
            directory.prefix("canvastty-duo-");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                directory.permissions(std::fs::Permissions::from_mode(0o700));
            }
            Some(Self {
                key: name.to_owned(),
                dir: directory.tempdir().ok()?,
            })
        }
        pub(crate) fn read(&self) -> Option<Value> {
            bridge::storage(&self.dir.path().join("guest.json"), &self.key, None).ok()
        }
        pub(crate) fn write(&self, value: &Value) -> Option<Value> {
            bridge::storage(&self.dir.path().join("guest.json"), &self.key, Some(value)).ok()
        }
    }

    pub(crate) fn part(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 240
            && name.trim() == name
            && !name.starts_with('.')
            && !name.ends_with(['.', ' '])
            && crate::files::safe_name(name)
            && !name.contains(['/', '\\', ':', '?', '*', '<', '>', '|', '"'])
            && !name.chars().any(|c| {
                c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
    }
    pub(crate) fn relative(path: &str) -> bool {
        path.len() <= 1024 && path.split('/').count() <= 8 && path.split('/').all(part)
    }
    pub(crate) fn playlist(path: &str) -> bool {
        relative(path)
            && Path::new(path)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|s| {
                    matches!(
                        s.to_ascii_lowercase().as_str(),
                        "m3u" | "m3u8" | "pls" | "json"
                    )
                })
    }
    fn tracks_pls(value: &str) -> Option<Vec<String>> {
        let mut lines = value.lines();
        if lines.next() != Some("[playlist]") {
            return None;
        }
        let mut out = Vec::new();
        let mut count = None;
        for line in lines.filter(|line| !line.is_empty()) {
            let (key, item) = line.split_once('=')?;
            if key == "NumberOfEntries" && count.is_none() {
                count = Some(item.parse::<usize>().ok()?);
            } else if key == "Version" && item == "2" {
                continue;
            } else if key == format!("File{}", out.len() + 1) {
                out.push(item.to_owned());
            } else {
                return None;
            }
        }
        (count == Some(out.len())).then_some(out)
    }
    pub(crate) fn references(name: &str, value: &str) -> Option<Vec<String>> {
        if value.len() > 16_384 || value.contains('\0') || !playlist(name) {
            return None;
        }
        let tracks = match name.rsplit('.').next()?.to_ascii_lowercase().as_str() {
            "json" => serde_json::from_str::<Vec<String>>(value).ok()?,
            "pls" => tracks_pls(value)?,
            _ => value
                .lines()
                .enumerate()
                .filter(|(n, s)| !s.is_empty() && !(*n == 0 && *s == "#EXTM3U"))
                .map(|(_, s)| s.to_string())
                .collect(),
        };
        if tracks.len() > 128 {
            return None;
        }
        for line in &tracks {
            let mime = crate::material::mime(Path::new(line));
            if !relative(line)
                || line.starts_with('#')
                || !mime.starts_with("audio/") && mime != "video/webm"
            {
                return None;
            }
        }
        Some(tracks)
    }
    pub(crate) fn append_track(name: &str, current: &str, path: &str) -> Option<String> {
        let file = if name.is_empty() {
            "playlist.m3u8"
        } else {
            name
        };
        let mut list = if current.is_empty() {
            Vec::new()
        } else {
            references(file, current)?
        };
        list.push(path.to_owned());
        let text = match file.rsplit('.').next()?.to_ascii_lowercase().as_str() {
            "json" => serde_json::to_string_pretty(&list).ok()?,
            "pls" => {
                let mut result = String::from("[playlist]\n");
                for (n, item) in list.iter().enumerate() {
                    result.push_str(&format!("File{}={}\n", n + 1, item));
                }
                result.push_str(&format!("NumberOfEntries={}\nVersion=2\n", list.len()));
                result
            }
            _ => format!("#EXTM3U\n{}\n", list.join("\n")),
        };
        references(file, &text)?;
        Some(text)
    }

    #[derive(Clone)]
    pub(crate) struct Root {
        grants: Roots,
        id: String,
        stamp: [u64; 2],
        name: String,
        pub alias: String,
        library: bool,
    }
    impl Root {
        pub(crate) fn descriptor(&self) -> Value {
            json!({"id":self.alias,"name":self.name})
        }
        pub(crate) fn name(&self) -> &str {
            &self.name
        }
        pub(crate) fn live(&self, pack: &Pack) -> bool {
            let roots = if self.library {
                &pack.libraries
            } else {
                &pack.roots
            };
            roots.has(&self.id)
                && roots.duo_root_identity(&self.id) == Some(self.stamp)
                && self.grants.duo_root_identity(&self.id) == Some(self.stamp)
        }
        pub(crate) fn scan(
            &self,
            tracks: bool,
            plugin: &str,
            stream: bool,
            valid: &dyn Fn() -> bool,
        ) -> Option<Value> {
            if !self.library || !valid() {
                return None;
            }
            let method = if tracks {
                "media.scanLibrary"
            } else {
                "playlists.list"
            };
            let data = self
                .grants
                .guest_library_request(method, &self.id, &Value::Null, valid)
                .ok()?;
            let mut rows = Vec::new();
            for v in data.as_array()? {
                let Some(path) = v["relativePath"].as_str().filter(|s| relative(s)) else {
                    continue;
                };
                if !tracks && !playlist(path) {
                    continue;
                }
                let mut row =
                    json!({"id":path,"relativePath":path,"size":v["size"],"name":v["name"]});
                if tracks {
                    row["mimeType"] = v["mimeType"].clone();
                    row["streamUrl"] = if stream {
                        // Match v2.2.2 encodeURIComponent for each individual segment.
                        const COMPONENT: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
                            .remove(b'-')
                            .remove(b'_')
                            .remove(b'.')
                            .remove(b'!')
                            .remove(b'~')
                            .remove(b'*')
                            .remove(b'\'')
                            .remove(b'(')
                            .remove(b')');
                        let escaped = path
                            .split('/')
                            .map(|s| utf8_percent_encode(s, COMPONENT).to_string())
                            .collect::<Vec<_>>()
                            .join("/");
                        json!(format!(
                            "canvastty-media://{plugin}/{}/{escaped}",
                            self.alias
                        ))
                    } else {
                        json!("")
                    };
                }
                rows.push(row);
            }
            Some(Value::Array(rows))
        }
        pub(crate) fn contents(&self, path: &str, valid: &dyn Fn() -> bool) -> Option<Value> {
            if !self.library || !playlist(path) {
                return None;
            }
            let value = self
                .grants
                .guest_library_request(
                    "playlists.read",
                    &self.id,
                    &json!({"playlistId":path}),
                    valid,
                )
                .ok()?;
            references(path, value.as_str()?)?;
            Some(value)
        }
        pub(crate) fn create(
            &self,
            name: &str,
            content: &str,
            valid: &dyn Fn() -> bool,
        ) -> Option<Value> {
            if !self.library || !part(name) || !playlist(name) || name.encode_utf16().count() > 180
            {
                return None;
            }
            for track in references(name, content)? {
                if !valid() || !self.grants.duo_audio(&self.id, &track) {
                    return None;
                }
            }
            if self.grants.duo_root_identity(&self.id) != Some(self.stamp) {
                return None;
            }
            self.grants
                .guest_library_request(
                    "playlists.write",
                    &self.id,
                    &json!({"name":name,"content":content}),
                    valid,
                )
                .ok()
        }
        pub(crate) fn files(
            &self,
            method: &str,
            args: &Value,
            live: &dyn Fn() -> bool,
        ) -> Option<Value> {
            if self.library
                || !matches!(method, "files.list" | "files.stat")
                || args["rootId"] != self.alias
            {
                return None;
            }
            let path = args.get("relativePath").map_or(Some(""), Value::as_str)?;
            if !path.is_empty() && !relative(path) {
                return None;
            }
            let offset = args
                .get("offset")
                .or_else(|| args["options"].get("offset"))
                .map_or(Some(0), Value::as_u64)?
                .min(4096);
            let query = args
                .get("query")
                .or_else(|| args["options"].get("query"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let data = self
                .grants
                .duo_metadata(
                    method,
                    &self.id,
                    path,
                    &json!({"offset":offset,"query":query}),
                    live,
                )
                .ok()?;
            let safe = |r: &Value| {
                let path = r["relativePath"].as_str()?;
                if !path.is_empty() && !relative(path) {
                    return None;
                }
                Some(
                    json!({"relativePath":path,"name":r["name"],"kind":r["kind"],"mimeType":r["mimeType"],"size":r["size"],"modifiedAt":r["modifiedAt"],"streamUrl":null}),
                )
            };
            if method == "files.stat" {
                return safe(&data);
            }
            let rows: Vec<_> = data["entries"]
                .as_array()?
                .iter()
                .filter_map(safe)
                .collect();
            Some(json!({"entries":rows,"total":data["total"],"nextOffset":data["nextOffset"]}))
        }
        pub(crate) fn range(&self, relative_path: &str, range: &str) -> Option<Value> {
            if !self.library || !relative(relative_path) {
                return None;
            }
            let (a, b) = range.strip_prefix("bytes=")?.split_once('-')?;
            if a.is_empty() || !a.bytes().chain(b.bytes()).all(|v| v.is_ascii_digit()) {
                return None;
            }
            let start = a.parse::<u64>().ok()?;
            let cap = start.checked_add(127999)?;
            let end = if b.is_empty() {
                cap
            } else {
                b.parse::<u64>().ok()?.min(cap)
            };
            if end < start {
                return None;
            }
            let escaped = utf8_percent_encode(relative_path, NON_ALPHANUMERIC);
            let req = Request::builder()
                .uri(format!("/__media/{}/{escaped}", self.id))
                .header("Range", format!("bytes={start}-{end}"))
                .body(vec![])
                .ok()?;
            let result = self.grants.serve_media(req)?;
            if result.status() != 206 || result.body().len() > 128000 {
                return None;
            }
            let mut headers = json!({});
            for name in [
                "content-type",
                "content-length",
                "accept-ranges",
                "content-range",
            ] {
                if let Some(v) = result.headers().get(name) {
                    headers[name] = json!(v.to_str().ok()?);
                }
            }
            Some(json!({"status":206,"headers":headers,"body":STANDARD.encode(result.body())}))
        }
    }

    #[cfg(test)]
    pub(crate) fn example(name: &str) -> Pack {
        let digest = match name {
            "studio-kit" => "5371c74b7b674f7f67bc73816325044d7c55ff05b12e7ad6355b16a6ef8ec13d",
            "file-explorer" => "b1f66d3a8a9423c0c5edb05e473d17225ce8592290ca1a73614a3ca47e84e7e5",
            _ => panic!("unknown reference"),
        };
        let mut p = super::super::example(name, digest);
        p.native = None;
        p.scripts = Some(digest.into());
        p.api = p.scripts.clone();
        p
    }
    #[cfg(test)]
    pub(crate) fn example_library(pack: &mut Pack, root: &Path, library: bool) -> String {
        let roots = if library {
            &pack.libraries
        } else {
            &pack.roots
        };
        roots.add(root).unwrap()["id"].as_str().unwrap().to_string()
    }
    #[cfg(test)]
    pub(crate) fn revoke_fixture(pack: &mut Pack) {
        pack.libraries.clear();
        pack.roots.clear();
        pack.api = None;
    }
    #[cfg(test)]
    pub(crate) fn fixture(root: &Path) -> Pack {
        let metadata = json!({"apiVersion":2,"id":"com.example.player","name":"Media","version":"1.0.0","description":"Local fixture",
            "permissions":["storage","media:library","playlists:read","playlists:write","files:read","browser:open"],
            "contributions":[{"id":"player","kind":"canvas-app","title":"Player","entry":"app.html","defaultSize":{"width":440,"height":310}}]});
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(root.join("canvastty.plugin.json"), metadata.to_string()).unwrap();
        std::fs::write(root.join("app.html"), "<!doctype html><body>Local</body>").unwrap();
        let mut p = super::super::package(root.display().to_string())
            .unwrap()
            .pack;
        p.enabled = true;
        p.scripts = Some(crate::manifest::digest(root).unwrap());
        p.api = p.scripts.clone();
        p.extended_api = true;
        p
    }
}
