//! Host-owned remarks remain private. Only the live grant that created a remark can change it.
use super::*;
use serde_json::{Value, json};
use std::sync::{Arc, Weak};
#[path = "material_guest_scope.rs"]
mod scope;
pub(crate) use scope::Source;
#[path = "material_guest_view.rs"]
pub(crate) mod remote;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Origin {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    time: Option<(f64, Option<f64>)>,
    #[serde(skip)]
    session: Option<Receipt>,
}
impl Origin {
    pub(super) fn detach(&mut self) {
        self.session = None
    }
    pub(super) fn label(&self) -> String {
        if let Some(page) = self.page {
            format!(" · p.{page}")
        } else if let Some((start, end)) = self.time {
            end.map_or_else(
                || format!(" · {start:.2}s"),
                |end| format!(" · {start:.2}–{end:.2}s"),
            )
        } else {
            String::new()
        }
    }
}
struct Receipt {
    owner: String,
    source: Weak<Source>,
    reference: Option<Weak<Source>>,
    row: Value,
}

#[derive(Default)]
pub(crate) struct Session {
    scope: scope::Scope,
    owner: Option<String>,
    number: u64,
}
fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && s.encode_utf16().count() <= 2000
                && !s
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\t' | '\n'))
        })
        .map(str::to_owned)
}

impl Session {
    pub(crate) fn rollback_add(&mut self, m: &mut Material) {
        m.remarks.pop();
        self.number = self.number.saturating_sub(1);
    }
    pub(crate) fn attach_versions(
        cards: &mut [Card],
        owner: usize,
        target: Option<usize>,
        versions: &[Value],
    ) -> Option<Value> {
        let reference = if let Some(index) = target {
            let other = cards.get(index)?.material.as_ref()?;
            let last = other.versions.len().checked_sub(1)?;
            let row = &cards[owner]
                .material
                .as_ref()?
                .remarks
                .last()?
                .guest
                .as_ref()?
                .session
                .as_ref()?
                .row;
            Some(annotations::Reference {
                name: cards[index].name.clone(),
                version: other.versions[last].id.clone(),
                number: other.version_number(last),
                anchor: annotations::Anchor::parse(&row["reference"]["anchor"])?,
            })
        } else {
            None
        };
        let m = cards[owner].material.as_mut()?;
        let version = m.versions.len().checked_sub(1)?;
        let r = m.remarks.last_mut()?;
        let receipt = r.guest.as_mut()?.session.as_mut()?;
        receipt.row["target"]["versionId"] = versions.first()?.clone();
        if reference.is_some() {
            receipt.row["reference"]["versionId"] = versions.get(1)?.clone();
        }
        let row = receipt.row.clone();
        r.version = Some(version);
        if reference.is_some() {
            r.details().reference = reference;
        }
        m.rt.live_version = Some(version);
        annotations::refresh_references(cards);
        Some(json!({"ok":true,"remark":row}))
    }
    pub(crate) fn visible(&self, m: &Material, id: &str, source: [u64; 2]) -> Vec<Value> {
        m.remarks
            .iter()
            .filter(|r| !r.sent)
            .filter_map(|r| r.guest.as_ref()?.session.as_ref())
            .filter(|receipt| self.owns(receipt, id, source))
            .map(|receipt| receipt.row.clone())
            .take(64)
            .collect()
    }
    pub(crate) fn edit(
        &mut self,
        m: &mut Material,
        id: &str,
        source: [u64; 2],
        command: &Value,
    ) -> Option<Value> {
        if m.rt.editing_remark.is_some()
            || m.rt.deleting_remark.is_some()
            || m.rt.handoff.is_some()
            || m.rt.viewing.is_some()
        {
            return None;
        }
        let args = command["args"].as_array()?;
        let now = chrono::Utc::now().timestamp_millis();
        if command["channel"] == "materials:add-remark" {
            if args.len() != 1 || self.number >= 64 || m.remarks.len() >= 2000 {
                return None;
            }
            let draft = &args[0];
            let approved = self.source(id)?;
            if draft["materialId"] != id
                || approved.key() != source
                || !approved.matches(draft)
                || draft.get("versionId").is_some()
            {
                return None;
            }
            let mut r = Remark {
                extra: None,
                guest: None,
                body: text(&draft["text"])?,
                done: false,
                point: None,
                version: None,
                sent: false,
                extent: None,
                lines: None,
            };
            let mut origin = Origin::default();
            let anchor = approved.anchor(draft)?;
            anchor.clone().restore(&mut r);
            let source = Arc::downgrade(approved);
            let link = &draft["reference"];
            let (reference, linked) = if link.is_null() {
                (Value::Null, None)
            } else {
                let key = link["materialId"].as_str().filter(|s| *s != id)?;
                let target = self.source(key)?;
                if !target.matches(link) || link.get("versionId").is_some() {
                    return None;
                }
                let anchor = target.anchor(link)?;
                (
                    json!({"materialId":key,"versionId":"live","anchor":anchor}),
                    Some(Arc::downgrade(target)),
                )
            };
            let key = crate::pairing::id(16).ok()?;
            let owner = self.owner.get_or_insert(crate::pairing::id(16).ok()?);
            self.number += 1;
            let row = json!({"id":key,"number":self.number,"target":{"materialId":id,"versionId":"live","anchor":anchor},
                "reference":reference,"text":r.body,"status":"open","createdAt":now,"updatedAt":now,"handoffIds":[],"report":null});
            origin.session = Some(Receipt {
                owner: owner.clone(),
                source,
                reference: linked,
                row: row.clone(),
            });
            r.guest = Some(origin);
            m.remarks.push(r);
            m.rt.new_remark = true;
            return Some(json!({"ok":true,"remark":row}));
        }
        let key = args.first()?.as_str()?;
        let index = m.remarks.iter().position(|r| {
            !r.sent
                && r.guest
                    .as_ref()
                    .and_then(|o| o.session.as_ref())
                    .is_some_and(|rec| rec.row["id"] == key && self.owns(rec, id, source))
        })?;
        match command["channel"].as_str()? {
            "materials:delete-remark" if args.len() == 1 => {
                m.remarks.remove(index);
                Some(Value::Null)
            }
            "materials:update-remark" if args.len() == 2 => {
                let patch = args[1].as_object()?;
                if patch.is_empty()
                    || patch
                        .keys()
                        .any(|k| !matches!(k.as_str(), "status" | "text"))
                {
                    return None;
                }
                let r = &mut m.remarks[index];
                let rec = r.guest.as_mut()?.session.as_mut()?;
                let previous = rec.row["status"].as_str()?;
                let next = if let Some(v) = patch.get("text") {
                    if !matches!(previous, "open" | "reopened") {
                        return None;
                    }
                    text(v)?
                } else {
                    r.body.clone()
                };
                let status = patch.get("status").unwrap_or(&rec.row["status"]).as_str()?;
                if patch.contains_key("status") {
                    match status {
                        "accepted" if previous != "accepted" => (),
                        "reopened" if matches!(previous, "accepted" | "sent" | "reported") => (),
                        "open" if previous == "reopened" => (),
                        _ => return None,
                    }
                }
                let reopened = status == "reopened";
                r.done = status == "accepted";
                r.body = next;
                let status = json!(status);
                rec.row["status"] = status;
                rec.row["text"] = json!(r.body);
                rec.row["updatedAt"] = json!(now);
                let result = json!({"ok":true,"remark":rec.row});
                r.details().reopened = reopened;
                Some(result)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guest_receipt_ends_at_host_edit_replacement_or_reload() {
        let id = "material-1";
        let root = tempfile::tempdir().unwrap();
        let mut material = Material::new(root.path().join("image.png"));
        let mut owner = Session::default();
        let mut create = json!({"channel":"materials:add-remark","args":[{"materialId":id,"text":"Guest","anchor":{"kind":"region","x":0.2,"y":0.3,"width":0.9,"height":0.5}}]});
        fs::write(&material.path, b"synthetic").unwrap();
        let stamp = Source::verified(
            &material_text::regular(&material.path).unwrap(),
            "root",
            &material.path,
        )
        .unwrap();
        let source = stamp.key();
        owner.bind([(id.to_owned(), stamp)].into());
        assert!(owner.edit(&mut material, id, source, &create).is_none());
        create["args"][0]["anchor"]["width"] = json!(0.2);
        let receipt = owner.edit(&mut material, id, source, &create).unwrap();
        let change = json!({"channel":"materials:update-remark","args":[receipt["remark"]["id"],{"text":"second"}]});
        assert_eq!(owner.visible(&material, id, source).len(), 1);
        assert!(owner.visible(&material, id, [7, 42]).is_empty());
        assert!(owner.edit(&mut material, id, [7, 42], &change).is_none());
        let restored: Material =
            serde_json::from_value(serde_json::to_value(&material).unwrap()).unwrap();
        assert!(owner.visible(&restored, id, source).is_empty());
        assert!(material.handoff(1, None).contains("[Duo guest]"));
        material.rt.editing_remark = Some(0);
        assert!(owner.edit(&mut material, id, source, &change).is_none());
        material.rt.draft = "host edit".into();
        material.add_remark(&root.path().join("profile")).unwrap();
        assert!(owner.visible(&material, id, source).is_empty());
        assert!(owner.edit(&mut material, id, source, &change).is_none());
        assert_eq!(material.remarks[0].body, "host edit");
    }
}
