//! Only files selected by the host can be placed or pinned. Version handles are
//! scoped to the current grant and never resolve guest strings as local paths.
use super::*;
use crate::{Canvas, FILES, files::shared::DENIED, material::Material, material_text, pairing};
use std::{fs::File, path::PathBuf, sync::atomic::Ordering};

pub(super) const ADD: &str = "materials:add-paths";
pub(super) const PIN: &str = "materials:pin-version";
pub(super) const REMOVE: &str = "materials:remove";
pub(super) fn handles(channel: &Value) -> bool {
    matches!(channel.as_str(), Some(ADD | PIN | REMOVE))
}

#[derive(Clone)]
pub(super) struct Pin {
    source_id: [u64; 2],
    source_alias: String,
    source_modified: std::time::SystemTime,
    file: PathBuf,
    file_id: [u64; 2],
    data: Value,
}
impl Pin {
    pub(super) fn matches(&self, material: &Material, source: &File, alias: &str) -> bool {
        self.source_alias == alias
            && material.has_snapshot(&self.file)
            && material_text::identity(source).ok() == Some((self.source_id, true))
    }
    pub(super) fn row(&self, meta: &std::fs::Metadata) -> Value {
        let mut row = self.data.clone();
        row["current"] = json!(
            meta.modified().ok() == Some(self.source_modified) && row["byteSize"] == meta.len()
        );
        row
    }
    pub(super) fn open(&self, version: &str) -> Option<File> {
        if self.data["id"] != version {
            return None;
        }
        let file = material_text::regular(&self.file).ok()?;
        (material_text::identity(&file).ok() == Some((self.file_id, true))
            && self.data["byteSize"] == file.metadata().ok()?.len())
        .then_some(file)
    }
}

impl Canvas {
    pub(crate) fn shared_material_request(&mut self, ctx: &Context) {
        let Some(req) = self.duo.material_request.take() else {
            return;
        };
        let result = self
            .shared_material_edit(ctx, &req.command, req.until)
            .and_then(|result| {
                self.shared_change(ctx);
                let mut reply = self.duo.snapshot(&self.w, true)?;
                reply["result"] = json!({"value":result});
                Ok(reply)
            });
        let _ = req.reply.try_send(result);
    }
    fn shared_material_edit(
        &mut self,
        ctx: &Context,
        cmd: &Value,
        until: Instant,
    ) -> Result<Value, String> {
        let duo = &self.duo;
        if !duo.host
            || !duo.connected
            || !duo.can_edit()
            || duo.share.terminals_only
            || !duo.share.resources.files
            || !duo.share.resources.material_control
            || self.quitting
            || self.close.is_some()
            || Instant::now() >= until
            || cmd.get("grant").is_some_and(|g| g != duo.grant)
            || cmd["action"] != "resource"
            || (!handles(&cmd["channel"]) && cmd["channel"] != remarks::ADD)
            || serde_json::to_vec(cmd).map_or(true, |v| v.len() > 48000)
        {
            return Err(DENIED.into());
        }
        if cmd["channel"] == remarks::ADD {
            return self.versioned_remark(cmd, until);
        }
        let args = cmd["args"].as_array().ok_or(DENIED)?;
        if cmd["channel"] == ADD && args.len() == 2 {
            return self.add_from_share(ctx, &args[0], &args[1], until);
        }
        let [id] = args.as_slice() else {
            return Err(DENIED.into());
        };
        let id = id.as_str().ok_or(DENIED)?;
        self.modify_shared_card(id, cmd["channel"].as_str().ok_or(DENIED)?, until)
    }
    fn modify_shared_card(
        &mut self,
        id: &str,
        channel: &str,
        until: Instant,
    ) -> Result<Value, String> {
        let duo = &self.duo;
        let card = self
            .w
            .cards
            .iter_mut()
            .find(|c| c.kind == FILES && id == format!("material-{}", c.id))
            .ok_or(DENIED)?;
        let material = card
            .material
            .as_deref_mut()
            .filter(|m| m.guest_can_close())
            .ok_or(DENIED)?;
        let scope = duo.share.folders.locate(&material.path).ok_or(DENIED)?;
        let (_, source) = crate::files::shared::verified(&scope.root, &scope.relative)?;
        if scope.revoked.load(Ordering::Acquire) || !duo.can_edit() || Instant::now() >= until {
            return Err(DENIED.into());
        }
        let card_id = card.id;
        if channel == REMOVE {
            // Reuse the local transactional close, including saving and reference cleanup.
            if !self.close_material(card_id) {
                return Err(DENIED.into());
            }
            self.duo.share.resources.pins.remove(id);
            self.duo.share.resources.invalidate();
            return Ok(Value::Null);
        }
        let as_remark = channel == remarks::ADD;
        if as_remark {
            let verified = crate::material::duo_remarks::Source::verified(
                &source,
                &scope.alias,
                &material.path,
            )
            .ok_or(DENIED)?;
            if !duo.share.resources.remarks.allows(id, &verified) {
                return Err(DENIED.into());
            }
        } else if channel != PIN {
            return Err(DENIED.into());
        }
        let source_id = material_text::identity(&source).map_err(|_| DENIED)?.0;
        let source_modified = source
            .metadata()
            .and_then(|m| m.modified())
            .map_err(|_| DENIED)?;
        let Ok((file, size, at)) = material.guest_pin(&self.path, source, as_remark) else {
            return Ok(json!({"ok":false,"reason":"unavailable"}));
        };
        let (file_id, true) =
            material_text::identity(&material_text::regular(&file).map_err(|_| DENIED)?)
                .map_err(|_| DENIED)?
        else {
            return Err(DENIED.into());
        };
        let pins = self
            .duo
            .share
            .resources
            .pins
            .entry(id.to_owned())
            .or_default();
        pins.retain(|p| {
            p.source_id == source_id
                && p.source_alias == scope.alias
                && material.has_snapshot(&p.file)
        });
        if let Some(pin) = pins.iter_mut().find(|p| p.file_id == file_id) {
            pin.source_modified = source_modified;
            if !as_remark {
                pin.data["reason"] = json!("pinned");
            }
            return Ok(json!({"ok":true,"version":pin.data}));
        }
        let number = pins
            .last()
            .and_then(|p| p.data["number"].as_u64())
            .unwrap_or(0)
            + 1;
        let data = json!({"id":pairing::id(16)?,"number":number,"createdAt":at,"byteSize":size,"reason":if as_remark{"remark"}else{"pinned"},"current":true,"natural":null});
        pins.push(Pin {
            source_id,
            source_alias: scope.alias,
            source_modified,
            file,
            file_id,
            data: data.clone(),
        });
        self.duo.share.resources.invalidate();
        Ok(json!({"ok":true,"version":data}))
    }
    fn versioned_remark(&mut self, cmd: &Value, until: Instant) -> Result<Value, String> {
        let draft = &cmd["args"][0];
        let mut before = vec![];
        let references = &draft["reference"];
        for row in std::iter::once(draft).chain((!references.is_null()).then_some(references)) {
            let id = row["materialId"].as_str().ok_or(DENIED)?;
            let (index, card) = self
                .w
                .cards
                .iter()
                .enumerate()
                .find(|(_, c)| c.kind == FILES && id == format!("material-{}", c.id))
                .ok_or(DENIED)?;
            let m = card.material.as_ref().ok_or(DENIED)?;
            let old = self
                .duo
                .share
                .resources
                .pins
                .get(id)
                .cloned()
                .unwrap_or_default();
            before.push((id, index, crate::material::Previous::new(m), old));
        }
        let owner = before[0].1;
        let target = before.get(1).map(|i| i.1);
        self.duo
            .share
            .resources
            .remark(&mut self.w, &self.duo.share.folders, cmd, until)?;
        let mut versions = vec![];
        for (id, _, _, _) in &before {
            let Ok(reply) = self.modify_shared_card(id, remarks::ADD, until) else {
                break;
            };
            if reply["ok"] != true {
                break;
            }
            versions.push(reply["version"]["id"].clone());
        }
        if versions.len() == before.len()
            && self.duo.can_edit()
            && Instant::now() < until
            && let Some(response) = crate::material::duo_remarks::Session::attach_versions(
                &mut self.w.cards,
                owner,
                target,
                &versions,
            )
        {
            return Ok(response);
        }
        self.duo
            .share
            .resources
            .remarks
            .rollback_add(self.w.cards[owner].material.as_mut().unwrap());
        for (id, i, previous, pins) in before {
            let orphan = previous.restore(self.w.cards[i].material.as_mut().unwrap());
            self.collect_material_files(orphan);
            self.duo.share.resources.pins.insert(id.to_owned(), pins);
        }
        Err(DENIED.into())
    }
    fn add_from_share(
        &mut self,
        ctx: &Context,
        paths: &Value,
        point: &Value,
        until: Instant,
    ) -> Result<Value, String> {
        let paths = paths
            .as_array()
            .filter(|p| !p.is_empty() && p.len() <= crate::material::MAX_FILES)
            .ok_or(DENIED)?;
        let coordinate = |key: &str| {
            point[key]
                .as_f64()
                .filter(|n| n.abs() < 990_000.)
                .map(|n| n as f32)
                .ok_or(DENIED)
        };
        let at = pos2(coordinate("x")?, coordinate("y")?);
        let mut next = at;
        let auto = point["auto"] == true;
        let mut count = self.w.cards.iter().filter(|c| c.material.is_some()).count();
        let mut added = Vec::new();
        let mut existing = Vec::new();
        let mut rejected = Vec::new();
        let mut height = 0f32;
        for item in paths {
            let alias = item.as_str().unwrap_or_default();
            let name = alias
                .rsplit('/')
                .next()
                .unwrap_or("file")
                .chars()
                .take(128)
                .collect::<String>();
            let Some((path, _file)) = self.duo.share.folders.file_for_alias(alias) else {
                rejected.push(json!({"name":name,"reason":"unreadable"}));
                continue;
            };
            if let Some(c) = self
                .w
                .cards
                .iter()
                .find(|c| c.material.as_ref().is_some_and(|m| m.path == path))
            {
                existing.push(format!("material-{}", c.id));
                continue;
            }
            if !self.duo.can_edit()
                || Instant::now() >= until
                || count >= crate::material::MAX_FILES
                || self.w.card_count() >= crate::workspace::MAX_CARDS
            {
                rejected.push(json!({"name":name,"reason":"limit"}));
                continue;
            }
            let previous = self.w.next_thread.take();
            let id = self.w.add(FILES, ctx);
            self.w.next_thread = previous;
            let Some(id) = id else {
                rejected.push(json!({"name":name,"reason":"limit"}));
                continue;
            };
            let card = self.w.cards.last_mut().unwrap();
            card.set_material(path, None);
            if !auto {
                card.xy = next.into();
            }
            height = height.max(card.wh[1]);
            next.x += card.wh[0] + 24.;
            added.push(format!("material-{id}"));
            count += 1;
            if added.len() % 4 == 0 {
                next.y = (next.y + height + 24.).min(1e6);
                next.x = at.x;
                height = 0.;
            }
        }
        Ok(json!({"added":added,"existing":existing,"rejected":rejected}))
    }
}

#[derive(Default)]
pub(super) struct Guest {
    grant: Option<u64>,
    files: Vec<Entry>,
    confirm: Option<String>,
    pending: Option<&'static str>,
    pub failed: bool,
}
struct Entry {
    id: String,
    name: String,
    kind: String,
    versions: Vec<(String, u64)>,
}

impl Guest {
    pub(super) fn receive(&mut self, doc: &Value, grant: u64) {
        if self.grant != Some(grant) {
            *self = Self {
                grant: Some(grant),
                ..Default::default()
            };
        }
        let data = &doc["materials"];
        let (_, names) = crate::material::duo_remarks::remote::Catalog::read(data);
        self.files = names
            .into_iter()
            .filter_map(|(id, name)| {
                let row = data["materials"]
                    .as_array()?
                    .iter()
                    .take(256)
                    .find(|r| r["id"] == id)?;
                let kind = row["kind"].as_str()?.to_owned();
                let versions = row["versions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(20)
                    .filter_map(|v| {
                        let key = crate::material::duo_remarks::remote::key(&v["id"])?;
                        Some((key.to_owned(), v["number"].as_u64()?))
                    })
                    .collect();
                Some(Entry {
                    id,
                    name,
                    kind,
                    versions,
                })
            })
            .collect();
        if self
            .confirm
            .as_ref()
            .is_some_and(|id| !self.files.iter().any(|f| &f.id == id))
        {
            self.confirm = None
        }
    }
    pub(super) fn can_add(&self) -> bool {
        self.grant.is_some() && self.pending.is_none()
    }
    pub(super) fn has_files(&self) -> bool {
        !self.files.is_empty()
    }
    pub(super) fn send(
        &mut self,
        link: &Link,
        ch: &'static str,
        args: Value,
    ) -> Result<(), String> {
        let grant = self
            .grant
            .filter(|_| self.pending.is_none())
            .ok_or(DENIED)?;
        link.send(json!({"action":"resource","channel":ch,"args":args,"grant":grant}))?;
        self.pending = Some(ch);
        self.failed = false;
        Ok(())
    }
    pub(super) fn reply(&mut self, channel: &Value, value: Option<&Value>) {
        if self.pending.is_none_or(|c| c != channel) {
            return;
        }
        let result = value.unwrap_or(&Value::Null);
        self.failed = match self.pending.take() {
            Some(ADD) => {
                result["added"].as_array().is_none_or(Vec::is_empty)
                    && result["existing"].as_array().is_none_or(Vec::is_empty)
            }
            Some(PIN) => result["ok"] != true,
            Some(REMOVE) => value.is_none(),
            _ => true,
        };
        self.confirm = None;
    }
    pub(super) fn show(
        &mut self,
        link: &Link,
        ui: &mut Ui,
        l: usize,
    ) -> Option<(String, &'static str, Value)> {
        self.grant?;
        if self.failed {
            ui.weak(
                [
                    "Не удалось изменить карточку материала",
                    "Could not change the material card",
                ][l],
            );
        }
        if self.pending.is_some() {
            ui.spinner();
            return None;
        }
        if self.files.is_empty() {
            return None;
        }
        let mut action = None;
        let mut preview = None;
        CollapsingHeader::new(["Материалы на холсте", "Materials on canvas"][l]).show(ui, |ui| {
            for file in &self.files {
                ui.push_id(&file.id, |ui| {
                    ui.label(RichText::new(&file.name).strong());
                    ui.horizontal_wrapped(|ui| {
                        if self.confirm.as_ref() == Some(&file.id) {
                            ui.label(
                                [
                                    "Убрать карточку с версиями и замечаниями?",
                                    "Remove this card, versions and remarks?",
                                ][l],
                            );
                            if ui.small_button(["Отмена", "Cancel"][l]).clicked() {
                                self.confirm = None
                            }
                            if ui.small_button(["Убрать", "Remove"][l]).clicked() {
                                action = Some((REMOVE, json!([file.id])));
                            }
                        } else {
                            if ui
                                .small_button(["Закрепить версию", "Pin version"][l])
                                .clicked()
                            {
                                action = Some((PIN, json!([file.id])));
                            }
                            if ui
                                .small_button(["Убрать с холста…", "Remove from canvas…"][l])
                                .clicked()
                            {
                                self.confirm = Some(file.id.clone());
                            }
                            for (id, n) in &file.versions {
                                let text = format!("v{n}");
                                if matches!(file.kind.as_str(), "text" | "image") {
                                    if ui.small_button(text).clicked() {
                                        preview = Some(if file.kind == "text" {
                                            (
                                                file.id.clone(),
                                                "materials:read-text",
                                                json!([file.id, id]),
                                            )
                                        } else {
                                            (
                                                file.id.clone(),
                                                "protocol",
                                                json!([
                                                    format!(
                                                        "canvastty-material://{}/v/{id}",
                                                        file.id
                                                    ),
                                                    null
                                                ]),
                                            )
                                        });
                                    }
                                } else {
                                    ui.weak(text);
                                }
                            }
                        }
                    });
                });
            }
        });
        if let Some((ch, args)) = action
            && self.send(link, ch, args).is_err()
        {
            self.failed = true
        }
        preview
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::mpsc};
    fn app(dir: &std::path::Path, ctx: &Context) -> Canvas {
        let mut app = Canvas::from_workspace(
            ctx,
            Workspace::default(),
            dir.join("workspace.json"),
            false,
            String::new(),
            false,
        );
        app.duo.host = true;
        app.duo.connected = true;
        app.duo.approved = true;
        app.duo.share.folders.add(dir.join("shared")).unwrap();
        app.duo.share.resources.files = true;
        app.duo.share.resources.material_control = true;
        app.duo.grant(true);
        app
    }
    fn read(app: &mut Canvas, id: &Value, v: &Value) -> Result<Value, String> {
        let (tx, rx) = mpsc::sync_channel(1);
        app.duo.share.resources.handle(
            &app.w,
            &app.duo.share.folders,
            lan::Request {
                command: json!({"channel":"materials:read-text","args":[id,v]}),
                reply: tx,
                until: Instant::now() + Duration::from_secs(4),
            },
            json!({}),
        );
        rx.recv_timeout(Duration::from_secs(5))
            .unwrap()
            .map(|v| v["result"]["value"]["content"]["text"].clone())
    }
    #[test]
    fn changes_require_a_live_grant_and_never_read_a_private_revision() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let ctx = Context::default();
        let share = dir.join("shared");
        fs::create_dir(&share).unwrap();
        let file = share.join("Тест 你好.txt");
        fs::write(&file, "first").unwrap();
        fs::write(share.join(".env"), "not shared").unwrap();
        let mut app = app(&dir, &ctx);
        let alias = app.duo.share.folders.descriptors()[0]["path"]
            .as_str()
            .unwrap()
            .to_owned();
        let add = json!({"action":"resource","channel":ADD,"grant":app.duo.grant,"args":[
            [format!("{alias}/Тест 你好.txt"),format!("{alias}/.env"),format!("{alias}/../workspace.json"),file],
            {"x":150,"y":200}]});
        let until = Instant::now() + Duration::from_secs(10);
        app.duo.share.resources.material_control = false;
        assert!(app.shared_material_edit(&ctx, &add, until).is_err());
        app.duo.share.resources.material_control = true;
        assert!(
            app.shared_material_edit(&ctx, &add, Instant::now())
                .is_err()
        );
        let rows = app.shared_material_edit(&ctx, &add, until).unwrap();
        assert_eq!(rows["added"].as_array().unwrap().len(), 1);
        assert_eq!(rows["rejected"].as_array().unwrap().len(), 3);
        let id = &rows["added"][0];
        assert_eq!(app.w.cards[0].xy, [150., 200.]);
        assert_eq!(
            app.shared_material_edit(&ctx, &add, until).unwrap()["existing"][0],
            *id
        );
        let pin = json!({"action":"resource","channel":PIN,"args":[id],"grant":app.duo.grant});
        let first = app.shared_material_edit(&ctx, &pin, until).unwrap();
        assert_eq!(first["ok"], true);
        assert_eq!(app.shared_material_edit(&ctx, &pin, until).unwrap(), first);
        let v = &first["version"]["id"];
        let doc = app
            .duo
            .share
            .resources
            .snapshot(&app.w, &app.duo.share.folders);
        assert_eq!(doc["materials"]["materials"][0]["versions"][0]["id"], *v);
        let local = fs::read_dir(dir.join("materials"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .file_name();
        assert!(!doc.to_string().contains(local.to_str().unwrap()));
        assert!(read(&mut app, id, &json!(local)).is_err());
        fs::write(&file, "new on disk").unwrap();
        assert_eq!(read(&mut app, id, v).unwrap(), "first");
        assert_eq!(read(&mut app, id, &Value::Null).unwrap(), "new on disk");
        let second = app.shared_material_edit(&ctx, &pin, until).unwrap();
        assert_ne!(second["version"]["id"], *v);
        app.duo.grant(false);
        assert!(read(&mut app, id, v).is_err());
        app.duo.grant(true);
        assert!(app.shared_material_edit(&ctx, &pin, until).is_err());
        assert!(read(&mut app, id, v).is_err());
        let remove =
            json!({"action":"resource","channel":REMOVE,"args":[id],"grant":app.duo.grant});
        let path = app.path.clone();
        app.path = dir.clone();
        assert!(app.shared_material_edit(&ctx, &remove, until).is_err());
        assert_eq!(app.w.cards.len(), 1);
        app.path = path;
        app.shared_material_edit(&ctx, &remove, until).unwrap();
        assert!(app.w.cards.is_empty());
        assert_eq!(fs::read_to_string(file).unwrap(), "new on disk");
    }
    #[test]
    fn linked_remark_versions_are_atomic_and_survive_host_reload() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let ctx = Context::default();
        let folder = dir.join("shared");
        fs::create_dir(&folder).unwrap();
        for name in ["one.txt", "two.txt"] {
            fs::write(folder.join(name), name).unwrap();
        }
        let mut app = app(&dir, &ctx);
        let until = Instant::now() + Duration::from_secs(20);
        let alias = app.duo.share.folders.descriptors()[0]["path"]
            .as_str()
            .unwrap()
            .to_owned();
        let add = json!({"action":"resource","channel":ADD,"grant":app.duo.grant,"args":[
            [format!("{alias}/one.txt"),format!("{alias}/two.txt")],{"x":20,"y":20}]});
        let reply = app.shared_material_edit(&ctx, &add, until).unwrap();
        let id = &reply["added"][0];
        let other = &reply["added"][1];
        let message = json!({"action":"resource","channel":remarks::ADD,"grant":app.duo.grant,"args":[{
        "materialId":id,"text":"linked","anchor":{"kind":"whole"},"reference":{
            "materialId":other,"anchor":{"kind":"lines","start":1,"end":1}
        }}]});
        assert!(app.shared_material_edit(&ctx, &message, until).is_err());
        app.duo.share.resources.annotate = true;
        let second = app.w.cards[1].material.take().unwrap();
        let mut draft = serde_json::to_value(&second).unwrap();
        draft["draft_id"] = json!("a".repeat(32));
        app.w.cards[1].material = Some(serde_json::from_value(draft).unwrap());
        assert!(app.shared_material_edit(&ctx, &message, until).is_err());
        let owner = serde_json::to_value(&app.w.cards[0].material).unwrap();
        assert_eq!(owner["versions"], json!([]));
        assert_eq!(owner["remarks"], json!([]));
        assert_eq!(fs::read_dir(dir.join("materials")).unwrap().count(), 0);
        app.w.cards[1].material = Some(second);
        let ok = app.shared_material_edit(&ctx, &message, until).unwrap();
        let row = &ok["remark"];
        assert_eq!(ok["ok"], true);
        assert_eq!(row["number"], 1);
        assert_eq!(
            read(&mut app, id, &row["target"]["versionId"]).unwrap(),
            "one.txt"
        );
        assert_eq!(
            read(&mut app, other, &row["reference"]["versionId"]).unwrap(),
            "two.txt"
        );
        assert!(app.save_now());
        let w = Workspace::load(&app.path).unwrap();
        let owner = serde_json::to_value(&w.cards[0].material).unwrap();
        let second = serde_json::to_value(&w.cards[1].material).unwrap();
        assert_eq!(owner["remarks"][0]["version"], 0);
        assert_eq!(
            owner["remarks"][0]["extra"]["reference"]["version"],
            second["versions"][0]["id"]
        );
        assert_eq!(second["versions"][0]["referenced"], true);
        assert!(
            !owner
                .to_string()
                .contains(row["target"]["versionId"].as_str().unwrap())
        );
    }
    #[test]
    fn loopback_add_pin_and_revoke_without_transferring_source_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        fs::create_dir(base.join("shared")).unwrap();
        fs::write(base.join("shared/readme.txt"), "loopback material").unwrap();
        let fixture::Room {
            host,
            mut guest,
            ctx,
            ..
        } = fixture::Room::connect();
        let mut app = app(&base, &ctx);
        app.duo.link = host.link;
        let mut w = Workspace::default();
        let mut wait = |app: &mut Canvas, guest: &mut Duo, done: fn(&Guest) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(12);
            loop {
                app.duo.process(&mut app.w, &ctx, &[]);
                app.shared_material_request(&ctx);
                guest.process(&mut w, &ctx, &[]);
                let state = &guest.share.folders.guest.edits;
                assert!(!state.failed, "{} / {}", guest.message, app.duo.message);
                if done(state) {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "grant={:?} pending={:?} shared={} host={} {} / {}",
                    state.grant,
                    state.pending,
                    state.files.len(),
                    app.w.cards.len(),
                    guest.message,
                    app.duo.message
                );
                std::thread::sleep(Duration::from_millis(8));
            }
        };
        wait(&mut app, &mut guest, Guest::can_add);
        let alias = &guest.share.folders.guest.roots[0].0;
        assert!(!alias.contains(&base.to_string_lossy().to_string()));
        guest
            .share
            .folders
            .guest
            .edits
            .send(
                guest.link.as_ref().unwrap(),
                ADD,
                json!([[format!("{alias}/readme.txt")],{"x":100,"y":250}]),
            )
            .unwrap();
        wait(&mut app, &mut guest, |g| g.can_add() && g.has_files());
        let id = guest.share.folders.guest.edits.files[0].id.clone();
        guest
            .share
            .folders
            .guest
            .edits
            .send(guest.link.as_ref().unwrap(), PIN, json!([id]))
            .unwrap();
        wait(&mut app, &mut guest, |g| {
            g.can_add() && !g.files[0].versions.is_empty()
        });
        app.duo.grant(false);
        wait(&mut app, &mut guest, |g| !g.can_add() && !g.has_files());
        assert_eq!(app.w.cards.len(), 1);
    }
}
