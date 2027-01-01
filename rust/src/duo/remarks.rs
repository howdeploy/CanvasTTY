//! Authorized guest annotations are separate from saving the material or editing a host draft.
use super::*;
use crate::files::shared::DENIED;
use crate::material::duo_remarks::remote;
pub(super) const ADD: &str = "materials:add-remark";
pub(super) const UPDATE: &str = "materials:update-remark";
pub(super) const DELETE: &str = "materials:delete-remark";
pub(super) fn handles(channel: &Value) -> bool {
    matches!(channel.as_str(), Some(ADD | UPDATE | DELETE))
}

impl resources::Exports {
    pub(super) fn remark(
        &mut self,
        w: &mut Workspace,
        folders: &folders::Folders,
        cmd: &Value,
        until: Instant,
    ) -> Result<Value, String> {
        if !self.files
            || !self.annotate
            || Instant::now() >= until
            || serde_json::to_vec(cmd).map_or(true, |v| v.len() > 48_000)
        {
            return Err(DENIED.into());
        }
        let scope = self.snapshot(w, folders);
        let arg = &cmd["args"][0];
        let row = if cmd["channel"] == ADD {
            arg
        } else {
            scope["materials"]["remarks"]
                .as_array()
                .and_then(|rows| rows.iter().find(|r| r["id"] == *arg))
                .ok_or(DENIED)?
        };
        let id = if cmd["channel"] == ADD {
            &row["materialId"]
        } else {
            &row["target"]["materialId"]
        };
        let id = id.as_str().ok_or(DENIED)?;
        let check = |key: &str| {
            let material = w
                .cards
                .iter()
                .find(|c| c.kind == crate::FILES && format!("material-{}", c.id) == key)?
                .material
                .as_ref()?;
            let source = folders.locate(&material.path)?;
            let (_, file) = crate::files::shared::verified(&source.root, &source.relative).ok()?;
            let checked = crate::material::duo_remarks::Source::verified(
                &file,
                &source.alias,
                &material.path,
            )?;
            (self.remarks.allows(key, &checked)
                && !source.revoked.load(std::sync::atomic::Ordering::Acquire))
            .then_some(checked.key())
        };
        if !row["reference"].is_null() {
            check(row["reference"]["materialId"].as_str().ok_or(DENIED)?).ok_or(DENIED)?;
        }
        let key = check(id).ok_or(DENIED)?;
        let material = w
            .cards
            .iter_mut()
            .find(|c| c.kind == crate::FILES && format!("material-{}", c.id) == id)
            .and_then(|c| c.material.as_deref_mut())
            .ok_or(DENIED)?;
        if Instant::now() >= until {
            return Err(DENIED.into());
        }
        self.remarks
            .edit(material, id, key, cmd)
            .ok_or_else(|| DENIED.to_owned())
    }
}

#[derive(Default)]
pub(super) struct Guest {
    materials: Vec<(String, String)>,
    catalog: remote::Catalog,
    draft: remote::Draft,
    visible: Vec<Value>,
    own: Vec<Value>,
    selected: String,
    editing: Option<String>,
    text: String,
    failed: bool,
    pending: Option<Value>,
    awaiting_version: Option<Value>,
}
impl Guest {
    pub(super) fn receive(&mut self, doc: &Value, allowed: bool) {
        if !allowed {
            *self = Self::default();
            return;
        }
        let data = &doc["materials"];
        let (next, materials) = remote::Catalog::read(data);
        if !next.same_file(&self.catalog, &self.selected)
            || !self.draft.reference.is_empty()
                && !next.same_file(&self.catalog, &self.draft.reference)
        {
            if !materials.iter().any(|(id, _)| *id == self.selected) {
                self.selected = materials.first().map(|p| p.0.clone()).unwrap_or_default();
            }
            self.pending = None;
            self.awaiting_version = None;
            self.draft = Default::default();
            self.editing = None;
            self.text.clear();
        }
        self.materials = materials;
        self.catalog = next;
        let mut ids = std::collections::HashSet::new();
        self.visible = data["remarks"]
            .as_array()
            .into_iter()
            .flatten()
            .take(2000)
            .filter_map(|r| self.catalog.row(r, false))
            .filter(|r| ids.insert(r["id"].clone()))
            .collect();
        self.own.retain(|row| self.visible.contains(row));
        // The original host can pin a new version while processing an add request. No edit
        // rights until a document from this same grant advertises that version and remark.
        if let Some(row) = self.awaiting_version.as_ref()
            && self.visible.contains(row)
            && self.own.len() < 64
            && !self.own.iter().any(|v| v["id"] == row["id"])
        {
            self.own.push(row.clone());
            self.awaiting_version = None;
        }
        self.visible.retain(|row| !self.own.contains(row));
        if self
            .editing
            .as_ref()
            .is_some_and(|id| !self.own.iter().any(|r| r["id"] == *id))
        {
            self.editing = None;
            self.text.clear();
        }
    }
    fn send(&mut self, link: &Link, grant: u64, channel: &str, args: Value) {
        if self.pending.is_some() {
            return;
        }
        let cmd = json!({"action":"resource","grant":grant,"channel":channel,"args":args});
        self.failed = link.send(cmd.clone()).is_err();
        if !self.failed {
            self.pending = Some(cmd);
        }
    }
    pub(super) fn reply(&mut self, result: Option<&Value>) {
        let Some(cmd) = self.pending.take() else {
            return;
        };
        self.failed = true;
        let Some(value) = result else {
            return;
        };
        let args = &cmd["args"];
        if cmd["channel"] == DELETE {
            if value.is_null() {
                if self.editing.as_deref().is_some_and(|id| args[0] == id) {
                    self.editing = None;
                    self.text.clear();
                    self.draft = Default::default();
                }
                self.own.retain(|r| r["id"] != args[0]);
                self.failed = false;
            }
            return;
        }
        let Some(row) = self.catalog.row(&value["remark"], true) else {
            return;
        };
        let Some(id) = row["id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 160 && !s.chars().any(char::is_control))
        else {
            return;
        };
        let mid = &row["target"]["materialId"];
        if value["ok"] != true || !self.materials.iter().any(|pair| *mid == pair.0) {
            return;
        }
        if cmd["channel"] == ADD {
            if *mid != args[0]["materialId"]
                || row["text"] != args[0]["text"]
                || row["status"] != "open"
                || row["target"]["anchor"] != args[0]["anchor"]
                || row["reference"]["materialId"] != args[0]["reference"]["materialId"]
                || row["reference"]["anchor"] != args[0]["reference"]["anchor"]
                || self.visible.iter().any(|r| r["id"] == id)
                || self.own.len() >= 64
                || self.own.iter().any(|r| r["id"] == id)
            {
                return;
            }
        } else {
            let Some(old) = self
                .own
                .iter()
                .find(|r| r["id"] == args[0] && r["id"] == id && r["target"]["materialId"] == *mid)
            else {
                return;
            };
            if &row["text"] != args[1].get("text").unwrap_or(&old["text"])
                || &row["status"] != args[1].get("status").unwrap_or(&old["status"])
                || row["target"] != old["target"]
                || row["reference"] != old["reference"]
                || row["number"] != old["number"]
            {
                return;
            }
        }
        self.own.retain(|r| r["id"] != id);
        if self.catalog.row(&value["remark"], false).is_some() {
            self.own.push(row);
        } else {
            self.awaiting_version = Some(row);
        }
        if cmd["channel"] == ADD || args[1].get("text").is_some() {
            self.draft = Default::default();
            self.text.clear();
            self.editing = None;
        }
        self.failed = false;
    }
    pub(super) fn show(&mut self, ui: &mut Ui, link: &Link, grant: u64, l: usize) {
        if self.materials.is_empty() {
            return;
        }
        ui.collapsing(
            ["Замечания к материалам", "Material remarks"][l],
            |ui| {
                ui.add_enabled_ui(self.pending.is_none(), |ui| {
                    let chosen = self
                        .materials
                        .iter()
                        .find(|(id, _)| *id == self.selected)
                        .map(|(_, s)| s.as_str())
                        .unwrap_or("");
                    ComboBox::from_id_salt("duo-material")
                        .selected_text(chosen)
                        .show_ui(ui, |ui| {
                            for (id, name) in &self.materials {
                                if ui
                                    .selectable_value(&mut self.selected, id.clone(), name)
                                    .changed()
                                {
                                    self.text.clear();
                                    self.editing = None;
                                    self.draft = Default::default();
                                }
                            }
                        });
                    if self.editing.is_none() {
                        self.draft
                            .show(ui, &self.catalog, &self.materials, &self.selected, l);
                    }
                    ui.add(
                        TextEdit::multiline(&mut self.text)
                            .desired_rows(2)
                            .char_limit(2000),
                    );
                    ui.horizontal(|ui| {
                        let text = self.text.trim().to_owned();
                        if ui
                            .add_enabled(
                                !text.is_empty() && text.encode_utf16().count() <= 2000,
                                Button::new(["Сохранить замечание", "Save remark"][l]),
                            )
                            .clicked()
                        {
                            if let Some(id) = &self.editing {
                                self.send(link, grant, UPDATE, json!([id,{"text":text}]))
                            } else if let Some(item) =
                                self.draft.value(&self.catalog, &self.selected, &text)
                            {
                                self.send(link, grant, ADD, json!([item]))
                            }
                        }
                        if self.editing.is_some() && ui.button(["Отмена", "Cancel"][l]).clicked()
                        {
                            self.editing = None;
                            self.text.clear();
                        }
                    });
                    if self.failed {
                        ui.weak(["Правка отклонена", "Change rejected"][l]);
                    }
                    for row in self
                        .visible
                        .iter()
                        .filter(|r| r["target"]["materialId"] == self.selected)
                    {
                        self.catalog.show(ui, row, l);
                    }
                    let mut update = None;
                    for row in self
                        .own
                        .iter()
                        .filter(|r| r["target"]["materialId"] == self.selected)
                    {
                        let Some(id) = row["id"].as_str() else {
                            continue;
                        };
                        let text = row["text"].as_str().unwrap_or("");
                        self.catalog.show(ui, row, l);
                        ui.push_id(id, |ui| {
                            ui.horizontal(|ui| {
                                let done = row["accepted"] == true;
                                if !done && ui.small_button(["Изменить", "Edit"][l]).clicked()
                                {
                                    self.editing = Some(id.to_owned());
                                    self.text = text.into();
                                }
                                if ui
                                    .small_button(if done {
                                        ["Вернуть", "Reopen"][l]
                                    } else {
                                        ["Принять", "Accept"][l]
                                    })
                                    .clicked()
                                {
                                    update = Some((
                                        UPDATE,
                                        json!([id,{"status":if done{"reopened"}else{"accepted"}}]),
                                    ));
                                }
                                if ui.small_button(["Удалить", "Delete"][l]).clicked() {
                                    update = Some((DELETE, json!([id])))
                                }
                            })
                        });
                    }
                    if let Some((channel, args)) = update {
                        self.send(link, grant, channel, args)
                    }
                });
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_can_edit_only_own_remarks_on_a_still_shared_file_never_drafts_or_content() {
        let root = tempfile::tempdir().unwrap();
        let base = root.path().canonicalize().unwrap();
        let path = base.join("source.rs");
        std::fs::write(&path, "original\ncode").unwrap();
        let mut w = Workspace::default();
        let ctx = Context::default();
        let card = w.add(crate::FILES, &ctx).unwrap();
        w.cards[0].material = Some(Box::new(
            serde_json::from_value(json!({
                "path":path,"versions":[],"draft_id":"local-draft",
                "remarks":[{"body":"private remark","done":false,"version":null,"point":null}]
            }))
            .unwrap(),
        ));
        let mut host = Duo {
            host: true,
            connected: true,
            approved: true,
            ..Default::default()
        };
        host.share.folders.add(base.clone()).unwrap();
        host.share.resources.files = true;
        host.grant(true);
        let material = format!("material-{card}");
        let cmd = |channel: &str, args: Value, grant: u64| json!({"action":"resource","channel":channel,"args":args,"grant":grant});
        let add = cmd(
            ADD,
            json!([{"materialId":material,"text":"peer note","reference":null,"anchor":{"kind":"lines","start":1,"end":2}}]),
            host.grant,
        );
        let apply = |host: &mut Duo, w: &mut Workspace, v: &Value| {
            host.handle_request(w, &ctx, &[], v.clone())
        };
        assert!(apply(&mut host, &mut w, &add).is_err());
        host.share.resources.annotate = true;
        let mut invalid = add.clone();
        invalid["args"][0]["anchor"]["start"] = json!(0);
        assert!(apply(&mut host, &mut w, &invalid).is_err());
        invalid["args"][0]["anchor"] = json!({"kind":"whole"});
        invalid["args"][0]["reference"] = json!({"materialId":"unknown"});
        assert!(apply(&mut host, &mut w, &invalid).is_err());
        invalid["args"][0]["reference"] = Value::Null;
        invalid["args"][0]["materialId"] = json!("foreign");
        assert!(apply(&mut host, &mut w, &invalid).is_err());
        let (created, changed) = apply(&mut host, &mut w, &add).unwrap();
        assert!(changed && created["result"]["value"]["ok"] == true);
        let id = &created["result"]["value"]["remark"]["id"];
        assert_eq!(
            created["result"]["value"]["remark"]["target"]["anchor"],
            add["args"][0]["anchor"]
        );
        let snap = host.snapshot(&w, false).unwrap();
        assert_eq!(
            snap["document"]["materials"]["remarks"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let data = snap["document"].to_string();
        assert!(
            !data.contains("private remark")
                && !data.contains("local-draft")
                && !data.contains(base.to_str().unwrap())
        );
        assert!(data.contains("peer note"));
        let update = cmd(
            UPDATE,
            json!([id,{"status":"accepted","text":"new"}]),
            host.grant,
        );
        let wrong = cmd(UPDATE, json!(["other",{"text":"update"}]), host.grant);
        let bad = cmd(
            UPDATE,
            json!([id,{"text":"invalid","status":"sent"}]),
            host.grant,
        );
        for request in [&wrong, &bad] {
            assert!(apply(&mut host, &mut w, request).is_err());
        }
        assert_eq!(
            host.snapshot(&w, false).unwrap()["document"]["materials"]["remarks"][0]["text"],
            "peer note"
        );
        assert_eq!(
            apply(&mut host, &mut w, &update).unwrap().0["result"]["value"]["remark"]["status"],
            "accepted"
        );
        let del = cmd(DELETE, json!([id]), host.grant);
        assert!(apply(&mut host, &mut w, &del).unwrap().0["result"]["value"].is_null());
        assert!(apply(&mut host, &mut w, &del).is_err());
        let created = apply(&mut host, &mut w, &add).unwrap().0;
        let old = &created["result"]["value"]["remark"]["id"];
        host.grant(false);
        host.grant(true);
        let stale = cmd(DELETE, json!([old]), host.grant);
        for request in [&stale, &add] {
            assert!(apply(&mut host, &mut w, request).is_err());
        }
        for channel in [
            "materials:save-text",
            "materials:write-draft",
            "materials:read-draft",
            "materials:discard-draft",
        ] {
            let request = cmd(channel, json!([material]), host.grant);
            assert!(apply(&mut host, &mut w, &request).is_err())
        }
        let stored = serde_json::to_value(w.cards[0].material.as_ref().unwrap()).unwrap();
        assert_eq!(stored["remarks"][0]["body"], "private remark");
        assert_eq!(stored["remarks"][1]["body"], "peer note");
        assert!(stored["remarks"][1]["guest"].is_object());
        assert!(stored["remarks"][1]["guest"].get("session").is_none());
        assert_eq!(stored["draft_id"], "local-draft");
        assert_eq!(stored["versions"], json!([]));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original\ncode");
        let current = cmd(ADD, add["args"].clone(), host.grant);
        host.share.folders = Default::default();
        assert!(apply(&mut host, &mut w, &current).is_err());
    }
    #[test]
    fn status_reply_preserves_an_unrelated_draft_and_delete_ends_the_matching_edit() {
        let mut guest = Guest::default();
        guest.receive(
            &json!({"materials":{"materials":[{"id":"m","name":"test"}],"remarks":[]}}),
            true,
        );
        let (link, _rx) = Link::recorder();
        let mut receipt = json!({"ok":true,"remark":{"id":"a","number":1,"target":{"materialId":"m","versionId":"live","anchor":{"kind":"whole"}},"text":"mine","status":"open"}});
        guest.send(
            &link,
            18,
            ADD,
            json!([{"materialId":"m","anchor":{"kind":"whole"},"text":"mine"}]),
        );
        guest.reply(Some(&receipt));
        assert_eq!(guest.own.len(), 1);
        guest.text = "unsaved".into();
        guest.send(&link, 18, UPDATE, json!(["a",{"status":"accepted"}]));
        receipt["remark"]["status"] = json!("accepted");
        guest.reply(Some(&receipt));
        assert!(!guest.failed);
        assert_eq!(guest.text, "unsaved");
        guest.editing = Some("a".into());
        guest.send(&link, 18, DELETE, json!(["a"]));
        guest.reply(Some(&Value::Null));
        assert!(guest.editing.is_none() && guest.text.is_empty() && guest.own.is_empty());
    }
    #[test]
    fn guest_form_never_adopts_another_participants_remark() {
        let mut doc = json!({"materials":{"materials":[{"id":"m","name":"test"}],"remarks":[{"id":"h","text":"host"}]}});
        let mut guest = Guest::default();
        guest.receive(&doc, true);
        assert!(guest.own.is_empty());
        let (link, rx) = Link::recorder();
        let args =
            json!([{"materialId":"m","anchor":{"kind":"whole"},"text":"my note","reference":null}]);
        guest.send(&link, 18, ADD, args);
        assert_eq!(rx.try_recv().unwrap()["grant"], 18);
        let receipt = json!({"ok":true,"remark":{"id":"a","number":1,"target":{"materialId":"m","versionId":"live","anchor":{"kind":"whole"}},"text":"my note","status":"open"}});
        guest.reply(Some(&receipt));
        doc["materials"]["remarks"]
            .as_array_mut()
            .unwrap()
            .push(receipt["remark"].clone());
        guest.receive(&doc, true);
        assert_eq!(guest.own.len(), 1);
        doc["materials"]["remarks"][1]["text"] = json!("owner took over");
        guest.receive(&doc, true);
        assert!(guest.own.is_empty());
        guest.receive(&doc, false);
        assert!(guest.materials.is_empty());
    }
}

#[test]
fn loopback_guest_receives_only_its_own_remarks_and_loses_access_on_revoke() {
    let mut room = fixture::Room::connect();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().canonicalize().unwrap().join("note.txt");
    std::fs::write(&file, "left on disk").unwrap();
    room.material(&file);
    room.host.approved = true;
    room.host.share.resources.annotate = true;
    room.wait(|r| r.guest.approved);
    assert!(room.guest.share.remarks.materials.is_empty());
    room.host.grant(true);
    room.wait(|r| !r.guest.share.remarks.materials.is_empty());
    let g = &mut room.guest;
    let id = g.share.remarks.selected.clone();
    assert!(g.share.remarks.own.is_empty());
    g.share.remarks.send(
        g.link.as_ref().unwrap(),
        g.grant,
        ADD,
        json!([{"materialId":id,"anchor":{"kind":"whole"},"text":"from guest","reference":null}]),
    );
    room.wait(|r| !r.guest.share.remarks.own.is_empty());
    let g = &mut room.guest;
    let own = g.share.remarks.own[0]["id"].clone();
    g.share.remarks.send(
        g.link.as_ref().unwrap(),
        g.grant,
        UPDATE,
        json!([own,{"text":"edited"}]),
    );
    room.wait(|r| {
        r.guest
            .share
            .remarks
            .own
            .first()
            .is_some_and(|row| row["text"] == "edited")
    });
    room.host.grant(false);
    room.wait(|r| !r.guest.allowed && r.guest.share.remarks.own.is_empty());
    room.host.grant(true);
    room.wait(|r| r.guest.allowed);
    let g = &mut room.guest;
    g.share
        .remarks
        .send(g.link.as_ref().unwrap(), g.grant, DELETE, json!([own]));
    room.wait(|r| r.guest.share.remarks.failed);
    let stored = serde_json::to_value(room.w.cards[0].material.as_ref().unwrap()).unwrap();
    assert_eq!(stored["remarks"][0]["body"], "local host");
    assert_eq!(stored["remarks"][1]["body"], "edited");
    assert_eq!(std::fs::read_to_string(file).unwrap(), "left on disk");
}

#[cfg(test)]
#[test]
fn stale_remote_rows_display_without_edit_rights_and_late_acknowledgements_are_ignored() {
    let doc = json!({"materials":{
        "materials":[{"id":"a","name":"note.txt","kind":"text","liveRevision":5,
            "versions":[{"id":"v1","number":3,"current":false}]}],
        "remarks":[{"id":"host","text":"existing","status":"open","number":8,
            "target":{"materialId":"a","versionId":"v1","anchor":{"kind":"lines","start":2,"end":2}}}]
    }});
    let mut guest = Guest::default();
    guest.receive(&doc, true);
    assert_eq!((guest.visible.len(), guest.own.len()), (1, 0));
    let (link, rx) = Link::recorder();
    let cmd = guest.draft.value(&guest.catalog, "a", "ok").unwrap();
    guest.send(&link, 100, ADD, json!([cmd]));
    assert_eq!(rx.try_recv().unwrap()["args"][0]["liveRevision"], 5);
    let receipt = json!({"ok":true,"remark":{"id":"late","number":9,"status":"open","text":"ok",
        "target":{"materialId":"a","versionId":"live","anchor":{"kind":"whole"}}}});
    let mut changed = doc.clone();
    changed["materials"]["materials"][0]["liveRevision"] = json!(6);
    guest.receive(&changed, true);
    guest.reply(Some(&receipt));
    assert!(guest.own.is_empty());
    guest.send(&link, 100, ADD, json!([cmd]));
    guest.receive(&changed, false);
    guest.reply(Some(&receipt));
    assert!(guest.own.is_empty() && guest.visible.is_empty() && guest.materials.is_empty());
}

#[cfg(test)]
#[test]
fn pair_of_granted_files_is_rechecked_on_each_guest_reference_and_edit() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    let source = dir.join("source.txt");
    let target = dir.join("reference.txt");
    std::fs::write(&source, "first").unwrap();
    std::fs::write(&target, "second").unwrap();
    let mut w = Workspace::default();
    let ctx = Context::default();
    let mut ids = vec![];
    for path in [&source, &target] {
        let id = w.add(crate::FILES, &ctx).unwrap();
        w.cards.last_mut().unwrap().material = Some(Box::new(
            serde_json::from_value(json!({
                "path":path,"versions":[],"remarks":[],"draft_id":"never-export"
            }))
            .unwrap(),
        ));
        ids.push(format!("material-{id}"));
    }
    let mut folders = folders::Folders::default();
    folders.add(dir.clone()).unwrap();
    let mut host = resources::Exports::default();
    host.files = true;
    host.annotate = true;
    let until = Instant::now() + std::time::Duration::from_secs(10);
    let draft = json!({"channel":ADD,"args":[{"materialId":ids[0],"text":"Compare",
        "anchor":{"kind":"whole"},
        "reference":{"materialId":ids[1],"anchor":{"kind":"lines","start":1,"end":1}}}]});
    let mut invalid = draft.clone();
    invalid["args"][0]["reference"]["versionId"] = json!("private-v1");
    assert!(host.remark(&mut w, &folders, &invalid, until).is_err());
    invalid["args"][0]["reference"] =
        json!({"materialId":ids[1],"liveRevision":0,"anchor":{"kind":"whole"}});
    assert!(host.remark(&mut w, &folders, &invalid, until).is_err());
    invalid["args"][0]["reference"] = json!({"materialId":ids[0],"anchor":{"kind":"whole"}});
    assert!(host.remark(&mut w, &folders, &invalid, until).is_err());
    let result = host.remark(&mut w, &folders, &draft, until).unwrap();
    let row = &result["remark"];
    assert_eq!(row["reference"]["materialId"], ids[1]);
    assert_eq!(row["reference"]["versionId"], "live");
    assert!(!result.to_string().contains("never-export"));
    let change = json!({"channel":UPDATE,"args":[row["id"],{"text":"updated"}]});
    assert!(host.remark(&mut w, &folders, &change, until).is_ok());
    std::fs::write(&target, "content changed without replacing inode").unwrap();
    assert!(host.remark(&mut w, &folders, &change, until).is_err());
    assert_eq!(
        host.snapshot(&w, &folders)["materials"]["remarks"],
        json!([])
    );
    let again = host.remark(&mut w, &folders, &draft, until).unwrap();
    let del = json!({"channel":DELETE,"args":[again["remark"]["id"]]});
    host.annotate = false;
    host.snapshot(&w, &folders);
    host.annotate = true;
    assert!(host.remark(&mut w, &folders, &del, until).is_err());
    assert!(
        w.cards
            .iter()
            .all(|c| serde_json::to_value(&c.material).unwrap()["versions"] == json!([]))
    );
    assert_eq!(std::fs::read_to_string(source).unwrap(), "first");
    assert_eq!(
        std::fs::read_to_string(target).unwrap(),
        "content changed without replacing inode"
    );
}

#[cfg(test)]
#[test]
fn loopback_linked_live_remarks_expire_when_the_second_file_changes() {
    let mut room = fixture::Room::connect();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    let source = dir.join("Guide.txt");
    let reference = dir.join("Example.txt");
    std::fs::write(&source, "owner text").unwrap();
    std::fs::write(&reference, "live reference").unwrap();
    room.material(&source);
    room.material(&reference);
    room.host.approved = true;
    room.host.share.resources.annotate = true;
    room.host.grant(true);
    room.wait(|r| r.guest.share.remarks.materials.len() == 2);
    let g = &mut room.guest;
    let f = &mut g.share.remarks;
    let id = |name: &str| f.materials.iter().find(|m| m.1 == name).unwrap().0.clone();
    let primary = id("Guide.txt");
    let other = id("Example.txt");
    f.selected = primary.clone();
    f.draft.reference = other.clone();
    let args = f
        .draft
        .value(&f.catalog, &primary, "Match this file")
        .unwrap();
    assert!(args["liveRevision"].is_number() && args["reference"]["liveRevision"].is_number());
    f.send(g.link.as_ref().unwrap(), g.grant, ADD, json!([args]));
    room.wait(|r| !r.guest.share.remarks.own.is_empty());
    let row = room.guest.share.remarks.own[0].clone();
    assert_eq!(row["reference"]["materialId"], other);
    assert_eq!(row["target"]["materialId"], primary);
    assert_eq!(row["text"], "Match this file");
    assert!(!row.to_string().contains("local host"));
    std::fs::write(&reference, "changed in place").unwrap();
    room.wait(|r| r.guest.share.remarks.own.is_empty() && r.guest.share.remarks.visible.is_empty());
    let g = &mut room.guest;
    g.share.remarks.send(
        g.link.as_ref().unwrap(),
        g.grant,
        UPDATE,
        json!([row["id"],{"text":"not authorized"}]),
    );
    room.wait(|r| r.guest.share.remarks.failed);
    let host = serde_json::to_value(&room.w.cards[0].material).unwrap();
    assert_eq!(host["remarks"][1]["body"], "Match this file");
    assert_eq!(host["versions"], json!([]));
    assert_eq!(std::fs::read_to_string(source).unwrap(), "owner text");
}

#[cfg(test)]
#[test]
fn original_host_new_version_must_arrive_in_the_same_granted_document() {
    let mut doc = json!({"materials":{"materials":[{"id":"m","name":"note.txt","liveRevision":11,"kind":"text","versions":[]}],"remarks":[]}});
    let (link, rx) = Link::recorder();
    let mut guest = Guest::default();
    guest.receive(&doc, true);
    let args = json!([guest.draft.value(&guest.catalog, "m", "Review").unwrap()]);
    guest.send(&link, 42, ADD, args);
    assert_eq!(rx.try_recv().unwrap()["grant"], 42);
    let confirmation = json!({"ok":true,"remark":{"number":1,"id":"fresh","text":"Review","status":"open",
        "target":{"materialId":"m","versionId":"new-version","anchor":{"kind":"whole"}}}});
    guest.reply(Some(&confirmation));
    assert!(guest.own.is_empty() && guest.visible.is_empty());
    // A snapshot sent before the add reply may still be in flight.
    guest.receive(&doc, true);
    assert!(guest.own.is_empty());
    doc["materials"]["materials"][0]["versions"] =
        json!([{"id":"new-version","number":1,"current":true}]);
    doc["materials"]["remarks"] = json!([confirmation["remark"]]);
    guest.receive(&doc, true);
    assert_eq!(guest.own[0]["target"]["versionId"], "new-version");
    doc["materials"]["materials"][0]["versions"] = json!([]);
    guest.receive(&doc, true);
    assert!(guest.own.is_empty() && guest.visible.is_empty());
}
