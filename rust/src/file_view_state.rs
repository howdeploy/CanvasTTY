//! Only relative UI state travels with a Files card. Resolve it after the root is authorized.
use super::*;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct View {
    active_file: Option<String>,
    expanded_folders: Vec<String>,
    #[serde(skip)]
    next: usize,
    #[serde(skip)]
    opened: bool,
}

pub(super) fn allowed(part: &str) -> bool {
    !matches!(part, "" | "." | "..")
        && !part.contains(['/', '\\', ':'])
        && !part.chars().any(char::is_control)
        && safe_name(part)
}

fn relative(raw: &str) -> Option<String> {
    if raw.encode_utf16().count() > 1024 {
        return None;
    }
    let name = raw.replace('\\', "/");
    name.split('/').all(allowed).then_some(name)
}

impl Files {
    pub(crate) fn restore_view(value: &serde_json::Value) -> Self {
        let active_file = value["activeFile"].as_str().and_then(relative);
        let mut expanded_folders: Vec<_> = value["expandedFolders"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().and_then(relative))
            .take(256)
            .collect();
        expanded_folders.sort_by_key(|s| s.matches('/').count());
        let mut seen = std::collections::HashSet::new();
        expanded_folders.retain(|s| seen.insert(s.clone()));
        let restore = (active_file.is_some() || !expanded_folders.is_empty()).then_some(View {
            active_file,
            expanded_folders,
            ..Default::default()
        });
        Self {
            restore: restore.map(Box::new),
            ..Default::default()
        }
    }

    pub(crate) fn empty(&self) -> bool {
        self.restore.is_none()
            && self.selected.is_none()
            && !self.entries.iter().any(|item| item.expanded)
    }

    pub(crate) fn take_view_change(&mut self) -> bool {
        std::mem::take(&mut self.view_changed)
    }

    pub(super) fn restore_pending(&mut self, ctx: &Context) {
        if self.task.is_some() || self.expanding.is_some() || self.directory.is_none() {
            return;
        }
        let Some(mut view) = self.restore.take() else {
            return;
        };
        let dir = self.directory.clone().unwrap();
        if !view.opened {
            if let Some(rel) = &view.active_file
                && let Some(path) = shared::resolve_under(&dir, rel, allowed)
                && let Ok(f) = preview_file(&dir, &path)
            {
                self.open_preview(
                    ctx,
                    &Entry {
                        path,
                        name: rel.clone(),
                        directory: false,
                        expanded: false,
                        depth: 0,
                        size: f.metadata().map_or(0, |m| m.len()),
                    },
                );
            }
            view.opened = true;
        }
        while let Some(rel) = view.expanded_folders.get(view.next) {
            view.next += 1;
            let path = dir.join(rel);
            if self
                .entries
                .iter()
                .any(|e| e.directory && !e.expanded && e.path == path)
                && shared::resolve_under(&dir, rel, allowed).is_some()
            {
                self.toggle_folder(&path, ctx);
                self.restore = Some(view);
                break;
            }
        }
    }
}

impl Serialize for Files {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Some(v) = &self.restore {
            return v.serialize(serializer);
        }
        let name =
            |path: &Path| relative(path.strip_prefix(self.directory.as_ref()?).ok()?.to_str()?);
        View {
            active_file: self.selected.as_deref().and_then(name),
            expanded_folders: self
                .entries
                .iter()
                .filter(|e| e.expanded)
                .filter_map(|e| name(&e.path))
                .take(256)
                .collect(),
            ..Default::default()
        }
        .serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for Files {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::restore_view(&serde_json::Value::deserialize(
            deserializer,
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn persisted_views_are_bounded_relative_and_root_scoped() {
        let input = json!({"activeFile":"src/nested/test.rs",
            "expandedFolders":["src/nested","src","../up","/abs","C:/x","a/../../b","secret","src",".ssh/key"]});
        let mut files = Files::restore_view(&input);
        let expected =
            json!({"activeFile":"src/nested/test.rs","expandedFolders":["src","src/nested"]});
        assert_eq!(serde_json::to_value(&files).unwrap(), expected);
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("src/nested")).unwrap();
        fs::write(root.join("src/nested/test.rs"), "private fixture body").unwrap();
        let ctx = Context::default();
        let _ = ctx.run(RawInput::default(), |_| {});
        files.directory = Some(root.clone());
        files.root = Some(root.clone());
        files.entries = scan_directory(&root, &root).unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        while files.restore.is_some() && Instant::now() < deadline {
            files.poll_folder();
            files.restore_pending(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(files.restore.is_none());
        assert_eq!(
            files.preview.as_ref().unwrap().text(),
            "private fixture body"
        );
        assert_eq!(files.entries.iter().filter(|e| e.expanded).count(), 2);
        assert_eq!(serde_json::to_value(&files).unwrap(), expected);
        let reloaded: Files = serde_json::from_value(expected.clone()).unwrap();
        assert_eq!(serde_json::to_value(reloaded).unwrap(), expected);
        assert!(Files::restore_view(&json!({"activeFile":"../bad.rs"})).empty());
        assert!(Files::restore_view(&json!({"activeFile":"a".repeat(1025)})).empty());
    }

    #[cfg(unix)]
    #[test]
    fn restored_view_does_not_follow_symlinks_or_select_an_outside_document() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let root = dir.join("project");
        fs::create_dir(&root).unwrap();
        fs::write(dir.join("outside"), "private").unwrap();
        std::os::unix::fs::symlink(&dir, root.join("link")).unwrap();
        let mut files =
            Files::restore_view(&json!({"activeFile":"link/outside","expandedFolders":["link"]}));
        files.root = Some(root.clone());
        files.directory = Some(root);
        files.restore_pending(&Context::default());
        assert!(files.selected.is_none() && files.preview.is_none() && files.empty());
    }
}
