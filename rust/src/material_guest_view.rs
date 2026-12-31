//! Display only fields granted by a remote MaterialsSnapshot. No host path or blob lookups.
use super::*;
use annotations::Anchor;
use std::collections::HashMap;

pub(crate) fn key(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| {
        !s.is_empty()
            && s.len() <= 160
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    })
}
struct Item {
    name: String,
    kind: String,
    revision: u64,
    versions: HashMap<String, (u64, bool)>,
}

#[derive(Default)]
pub(crate) struct Catalog(HashMap<String, Item>);

impl Catalog {
    pub(crate) fn read(data: &Value) -> (Self, Vec<(String, String)>) {
        let mut entries = HashMap::new();
        let mut materials = vec![];
        for m in data["materials"].as_array().into_iter().flatten().take(256) {
            let Some(id) = key(&m["id"]) else { continue };
            let Some(name) = m["name"]
                .as_str()
                .and_then(|v| v.rsplit(['/', '\\']).next())
                .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
            else {
                continue;
            };
            let name = name.chars().take(80).collect::<String>();
            if entries.contains_key(id) {
                continue;
            }
            let kind = m["kind"].as_str().unwrap_or("file");
            if !matches!(kind, "text" | "image" | "pdf" | "audio" | "video" | "file") {
                continue;
            }
            let versions = m["versions"]
                .as_array()
                .into_iter()
                .flatten()
                .take(20)
                .filter_map(|v| {
                    let id = key(&v["id"]).filter(|id| *id != "live")?;
                    let n = v["number"]
                        .as_u64()
                        .filter(|n| (1..=1_000_000_000).contains(n))?;
                    Some((id.to_owned(), (n, v["current"] == true)))
                })
                .collect();
            let revision = m["liveRevision"].as_u64().unwrap_or(0);
            entries.insert(
                id.to_owned(),
                Item {
                    name: name.clone(),
                    kind: kind.to_string(),
                    revision,
                    versions,
                },
            );
            materials.push((id.to_owned(), name));
        }
        (Self(entries), materials)
    }

    pub(crate) fn same_file(&self, previous: &Self, id: &str) -> bool {
        self.0
            .get(id)
            .zip(previous.0.get(id))
            .is_some_and(|(a, b)| a.revision == b.revision && a.kind == b.kind && a.name == b.name)
    }

    fn target(&self, v: &Value, receipt: bool) -> Option<Value> {
        let mid = key(&v["materialId"])?;
        let m = self.0.get(mid)?;
        let version = key(&v["versionId"])?;
        if version == "live"
            && v.get("liveRevision")
                .is_some_and(|rev| rev.as_u64() != Some(m.revision))
        {
            return None;
        }
        if !receipt && version != "live" && !m.versions.contains_key(version) {
            return None;
        }
        let anchor = Anchor::parse(&v["anchor"])?;
        if !matches!(
            (&anchor, m.kind.as_str()),
            (Anchor::Whole, _)
                | (Anchor::Lines { .. }, "text")
                | (Anchor::Point { .. } | Anchor::Region { .. }, "image")
                | (Anchor::Time { .. }, "audio" | "video")
                | (Anchor::Page { .. }, "pdf")
        ) {
            return None;
        }
        let mut target = json!({"materialId":mid,"versionId":version,"anchor":anchor});
        if version == "live" {
            target["liveRevision"] = json!(m.revision);
        }
        Some(target)
    }

    pub(crate) fn row(&self, raw: &Value, receipt: bool) -> Option<Value> {
        let id = key(&raw["id"])?;
        let status = raw["status"]
            .as_str()
            .filter(|s| matches!(*s, "open" | "sent" | "reported" | "accepted" | "reopened"))?;
        let number = raw["number"]
            .as_u64()
            .filter(|n| (1..=1_000_000_000).contains(n))?;
        let target = self.target(&raw["target"], receipt)?;
        let reference = if raw["reference"].is_null() {
            Value::Null
        } else {
            self.target(&raw["reference"], receipt)?
        };
        let body = text(&raw["text"])?;
        Some(
            json!({"id":id,"number":number,"target":target,"reference":reference,
            "text":body,"status":status,"accepted":status=="accepted"}),
        )
    }

    fn label(&self, v: &Value, l: usize) -> Option<String> {
        let m = self.0.get(v["materialId"].as_str()?)?;
        let version = v["versionId"].as_str()?;
        let anchor = Anchor::parse(&v["anchor"])?;
        let ver = if version == "live" {
            String::new()
        } else {
            let (n, current) = m.versions.get(version)?;
            let stale = if *current {
                String::new()
            } else {
                format!(" · {}", settings::text("remarkOlderVersion", l))
            };
            format!(" · v{n}{stale}")
        };
        Some(format!("{}{ver} · {}", m.name, anchor.label(l)))
    }

    pub(crate) fn show(&self, ui: &mut Ui, row: &Value, l: usize) {
        let Some(label) = self.label(&row["target"], l) else {
            return;
        };
        let status = match row["status"].as_str() {
            Some("sent") => "remarkStatusSent",
            Some("reported") => "remarkStatusReported",
            Some("accepted") => "remarkStatusAccepted",
            Some("reopened") => "remarkStatusReopened",
            _ => "remarkStatusOpen",
        };
        ui.weak(format!(
            "#{} · {} · {label}",
            row["number"],
            settings::text(status, l)
        ));
        ui.label(row["text"].as_str().unwrap_or_default());
        if let Some(refer) = self.label(&row["reference"], l) {
            ui.weak(format!(
                "{} · {refer}",
                settings::text("remarkReference", l)
            ));
        }
    }
}

#[derive(Default)]
pub(crate) struct Draft {
    pub reference: String,
    anchor: Input,
    linked: Input,
}

struct Input {
    mode: u8,
    start: usize,
    end: usize,
    rect: [f64; 4],
}
impl Default for Input {
    fn default() -> Self {
        Self {
            mode: 0,
            start: 1,
            end: 1,
            rect: [0., 0., 0.5, 0.5],
        }
    }
}

impl Input {
    fn show(&mut self, ui: &mut Ui, kind: &str, l: usize) {
        if !matches!(kind, "text" | "image") {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.mode, 0, settings::text("remarkWhole", l));
            if kind == "text" {
                ui.selectable_value(&mut self.mode, 1, ["Строки", "Lines"][l]);
            } else {
                ui.selectable_value(&mut self.mode, 2, ["Точка", "Point"][l]);
                ui.selectable_value(&mut self.mode, 3, ["Область", "Area"][l]);
            }
        });
        if self.mode == 1 {
            ui.horizontal(|ui| {
                ui.add(DragValue::new(&mut self.start).range(1..=material_text::LIMIT + 1));
                self.end = self.end.max(self.start);
                ui.label("–");
                ui.add(DragValue::new(&mut self.end).range(self.start..=material_text::LIMIT + 1));
            });
        } else if self.mode >= 2 {
            ui.horizontal_wrapped(|ui| {
                for i in 0..if self.mode == 2 { 2 } else { 4 } {
                    ui.label(["x", "y", "w", "h"][i]);
                    let (min, max) = if i >= 2 {
                        (0.001, 1. - self.rect[i - 2])
                    } else {
                        (0., if self.mode == 3 { 0.999 } else { 1. })
                    };
                    ui.add(
                        DragValue::new(&mut self.rect[i])
                            .speed(0.01)
                            .range(min..=max.max(min)),
                    );
                }
            });
        }
    }
    fn target(&self, items: &Catalog, id: &str) -> Option<Value> {
        let item = items.0.get(id)?;
        let [x, y, width, height] = self.rect;
        let anchor = match (self.mode, item.kind.as_str()) {
            (0, _) => Anchor::Whole,
            (1, "text") => Anchor::Lines {
                start: self.start,
                end: self.end,
            },
            (2, "image") => Anchor::Point { x, y },
            (3, "image") => Anchor::Region {
                x,
                y,
                width,
                height,
            },
            _ => return None,
        };
        anchor
            .valid()
            .then(|| json!({"materialId":id,"anchor":anchor,"liveRevision":item.revision}))
    }
}

impl Draft {
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        scope: &Catalog,
        materials: &[(String, String)],
        selected: &str,
        l: usize,
    ) {
        let Some(item) = scope.0.get(selected) else {
            return;
        };
        ui.push_id("guest-anchor", |ui| self.anchor.show(ui, &item.kind, l));
        if materials.len() <= 1 {
            return;
        }
        let name = scope.0.get(&self.reference).map_or_else(
            || settings::text("remarkAddReference", l),
            |i| i.name.as_str(),
        );
        ComboBox::from_id_salt("guest-reference")
            .selected_text(name)
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut self.reference,
                    String::new(),
                    settings::text("remarkClearReference", l),
                );
                for (id, name) in materials.iter().filter(|(id, _)| id != selected) {
                    if ui
                        .selectable_value(&mut self.reference, id.to_owned(), name)
                        .changed()
                    {
                        self.linked = Input::default();
                    }
                }
            });
        if let Some(item) = scope.0.get(&self.reference) {
            ui.push_id("guest-reference-anchor", |ui| {
                self.linked.show(ui, &item.kind, l)
            });
        }
    }
    pub(crate) fn value(&self, scope: &Catalog, id: &str, body: &str) -> Option<Value> {
        let mut row = self.anchor.target(scope, id)?;
        row["text"] = json!(body);
        row["reference"] = if self.reference.is_empty() {
            Value::Null
        } else {
            if self.reference == id {
                return None;
            }
            self.linked.target(scope, &self.reference)?
        };
        Some(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn doc() -> Value {
        json!({"materials":[
            {"id":"a","name":"/host/Guide.md","kind":"text","liveRevision":7,"draft":{"text":"hidden"},
                "versions":[{"id":"v2","number":2,"current":false,"path":"never copy this"}]},
            {"id":"b","name":"Example.png","kind":"image","liveRevision":12,
                "versions":[{"id":"v3","number":3,"current":true}]}
        ]})
    }

    #[test]
    fn remote_version_labels_use_only_granted_identifiers_and_safe_fields() {
        let (catalog, items) = Catalog::read(&doc());
        assert_eq!(items[0].1, "Guide.md");
        let mark = json!({"id":"r","number":8,"text":"Review","status":"open","report":{"note":"private"},"handoffs":["hidden"],
            "target":{"materialId":"a","versionId":"v2","anchor":{"kind":"lines","start":2,"end":5}},
            "reference":{"materialId":"b","versionId":"v3","anchor":{"kind":"region","x":0.5,"y":0.5,"width":0.25,"height":0.25}}});
        let clean = catalog.row(&mark, false).unwrap();
        let label = catalog.label(&clean["target"], 1).unwrap();
        assert!(
            label.contains("Guide.md · v2")
                && label.contains("earlier version")
                && label.ends_with("L2–5")
        );
        assert_eq!(
            catalog.label(&clean["reference"], 1).unwrap(),
            "Example.png · v3 · 50.0%, 50.0% · 25.0% × 25.0%"
        );
        for hidden in ["never copy this", "private", "hidden", "/host/"] {
            assert!(!clean.to_string().contains(hidden));
        }
        for part in ["target", "reference"] {
            let mut invalid = mark.clone();
            invalid[part]["versionId"] = json!("ungranted");
            assert!(catalog.row(&invalid, false).is_none());
            invalid[part]["materialId"] = json!("stale");
            assert!(catalog.row(&invalid, true).is_none());
        }
    }

    #[test]
    fn add_form_binds_both_revisions_and_rejects_unsupported_anchors() {
        let (catalog, _) = Catalog::read(&doc());
        let mut draft = Draft {
            reference: "b".into(),
            ..Default::default()
        };
        draft.anchor.mode = 1;
        draft.anchor.start = 2;
        draft.anchor.end = 3;
        draft.linked.mode = 2;
        let command = draft.value(&catalog, "a", "ok").unwrap();
        assert_eq!(command["anchor"], json!({"kind":"lines","start":2,"end":3}));
        assert_eq!(command["liveRevision"], 7);
        assert_eq!(command["reference"]["liveRevision"], 12);
        assert_eq!(command["reference"]["anchor"]["kind"], "point");
        draft.reference = "a".into();
        assert!(draft.value(&catalog, "a", "no").is_none());
        draft.reference = "b".into();
        draft.linked.mode = 1;
        assert!(draft.value(&catalog, "a", "no").is_none());
    }
}
