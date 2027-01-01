//! Snapshot of explicitly shared live files. Never open a historical version on guest request.
use super::*;
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
    time::SystemTime,
};

#[derive(PartialEq)]
pub(crate) struct Source {
    identity: [u64; 2],
    alias: String,
    name: String,
    category: Kind,
    modified: SystemTime,
    size: u64,
}

impl Source {
    pub(crate) fn verified(file: &fs::File, alias: &str, path: &Path) -> Option<Self> {
        let (identity, single) = material_text::identity(file).ok()?;
        if !single {
            return None;
        }
        let meta = file.metadata().ok()?;
        Some(Self {
            identity,
            alias: alias.to_owned(),
            name: path.file_name()?.to_str()?.to_owned(),
            category: kind(path),
            modified: meta.modified().ok()?,
            size: meta.len(),
        })
    }
    pub(crate) fn key(&self) -> [u64; 2] {
        self.identity
    }
    fn revision(&self) -> u64 {
        self.modified
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64)
    }
    pub(super) fn matches(&self, v: &Value) -> bool {
        v.get("liveRevision")
            .is_none_or(|rev| rev.as_u64() == Some(self.revision()))
    }
    pub(super) fn anchor(&self, v: &Value) -> Option<annotations::Anchor> {
        let a = annotations::Anchor::parse(&v["anchor"])?;
        // MaterialService.anchorFits in 2.2.2 accepts time/page only when restoring old data.
        match (&a, self.category) {
            (annotations::Anchor::Whole, _) => Some(a),
            (annotations::Anchor::Lines { end, .. }, Kind::Text)
                if *end <= material_text::LIMIT + 1 =>
            {
                Some(a)
            }
            (
                annotations::Anchor::Point { .. } | annotations::Anchor::Region { .. },
                Kind::Image,
            ) => Some(a),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Scope(HashMap<String, Arc<Source>>);

impl Session {
    pub(crate) fn bind(&mut self, sources: HashMap<String, Source>) {
        self.scope.0 = sources
            .into_iter()
            .map(|(id, item)| {
                // A removed file can never revive an old receipt, even when re-added verbatim.
                let current = self
                    .scope
                    .0
                    .remove(&id)
                    .filter(|p| **p == item)
                    .unwrap_or_else(|| Arc::new(item));
                (id, current)
            })
            .collect();
    }
    pub(crate) fn allows(&self, id: &str, source: &Source) -> bool {
        self.scope
            .0
            .get(id)
            .is_some_and(|current| **current == *source)
    }
    pub(super) fn source(&self, id: &str) -> Option<&Arc<Source>> {
        self.scope.0.get(id)
    }

    pub(super) fn owns(&self, receipt: &Receipt, id: &str, source: [u64; 2]) -> bool {
        let granted = |key: &str, handle: &Weak<Source>| {
            self.source(key).is_some_and(|p| {
                p.as_ref().identity == source && Weak::ptr_eq(&Arc::downgrade(p), handle)
            })
        };
        self.owner.as_ref() == Some(&receipt.owner)
            && receipt.row["target"]["materialId"] == id
            && granted(id, &receipt.source)
            && receipt.reference.as_ref().is_none_or(|link| {
                receipt.row["reference"]["materialId"]
                    .as_str()
                    .and_then(|key| self.source(key))
                    .is_some_and(|p| Weak::ptr_eq(&Arc::downgrade(p), link))
            })
    }
}

impl Origin {
    pub(in crate::material) fn reference_label(&self, l: usize) -> Option<String> {
        let receipt = self.session.as_ref()?;
        receipt.source.upgrade()?;
        let target = receipt.reference.as_ref()?.upgrade()?;
        let anchor = annotations::Anchor::parse(&receipt.row["reference"]["anchor"])?;
        Some(format!(
            "{} · {} · {}",
            settings::text("remarkReference", l),
            target.name,
            anchor.label(l)
        ))
    }
}
