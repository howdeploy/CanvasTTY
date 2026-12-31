//! Pi writes a session file only after a reply. Reuse a reserved ID until the file exists.
use crate::{history::resume_args, ids::uuid};

pub(super) struct Plan {
    pub id: String,
    pub empty: bool,
    pub app: Option<String>,
    fork: Option<String>,
}

impl Plan {
    pub fn new(
        resume: Option<&str>,
        empty_id: Option<&str>,
        fork: bool,
        observe: bool,
    ) -> Result<Self, String> {
        let source = resume
            .map(|id| {
                resume_args(8, id)
                    .map(|[_, id]| id)
                    .ok_or("Выберите конкретный диалог Pi")
            })
            .transpose()?;
        let (id, empty, fork) = match (source, fork) {
            (Some(id), false) => {
                let empty = empty_id.is_some_and(|s| s.eq_ignore_ascii_case(&id));
                (id, empty, None)
            }
            (Some(id), true) => (uuid()?, false, Some(id)),
            (None, false) => (uuid()?, true, None),
            (None, true) => return Err("Выберите диалог Pi для копирования".into()),
        };
        let app = if observe {
            Some(format!("canvastty-pi-{}", uuid()?))
        } else {
            None
        };
        Ok(Self {
            id,
            empty,
            app,
            fork,
        })
    }

    pub fn args(&self) -> Vec<String> {
        let mut args = vec![];
        if let Some(source) = &self.fork {
            args.extend(["--fork".into(), source.clone()]);
        }
        let flag = if self.empty || self.fork.is_some() {
            "--session-id"
        } else {
            "--session"
        };
        args.extend([flag.into(), self.id.clone()]);
        args
    }
}

pub(super) fn extension(app: &str) -> [String; 5] {
    // Pass the module and all CLI arguments positionally. The extension must survive /reload.
    const LOAD: &str = r#"extension=$1; shift
dir=$(mktemp -d /tmp/canvastty-pi.XXXXXXXX) || exec "$@"
trap 'rm -f -- "$dir/lifecycle.mjs"; rmdir -- "$dir"' EXIT
if printf '%s' "$extension" > "$dir/lifecycle.mjs"; then set -- "$@" --extension "$dir/lifecycle.mjs"; fi
"$@""#;
    let module = include_str!("../../assets/hooks/pi.mjs");
    let source = format!(
        "{module}\nexport default api => activate(api, {});\n",
        serde_json::json!(app)
    );
    [
        "sh".into(),
        "-c".into(),
        LOAD.into(),
        "canvastty-pi".into(),
        source,
    ]
}
