//! Storage locations follow each CLI. OMP can share a Pi session directory or migrate to XDG.
use super::*;

fn profile(name: &str) -> Option<&str> {
    let name = name.trim();
    let base = name.split('.').next()?;
    let reserved = matches!(base, "con" | "prn" | "aux" | "nul")
        || (base.starts_with("com") || base.starts_with("lpt"))
            && base.len() == 4
            && base.as_bytes()[3].is_ascii_digit();
    (name != "default"
        && !reserved
        && !name.ends_with('.')
        && name.len() <= 64
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b)))
    .then_some(name)
}

pub(super) fn stores(
    home: &Path,
    kind: usize,
    env: impl Fn(&str) -> Option<String>,
) -> Vec<PathBuf> {
    let path = |key: &str| {
        let value = env(key)?;
        let value = if matches!(
            key,
            "MINIMAX_DATA_DIR" | "MAVIS_DATA_DIR" | "ANTIGRAVITY_APP_DATA_DIR"
        ) {
            value.trim()
        } else {
            &value
        };
        if value.is_empty() {
            return None;
        }
        let raw = Path::new(value);
        if let Ok(rest) = raw.strip_prefix("~") {
            Some(home.join(rest))
        } else {
            std::path::absolute(raw).ok()
        }
    };
    let root = |key: &str, default: &str| path(key).unwrap_or_else(|| home.join(default));
    if matches!(kind, 8 | 11)
        && let Some(dir) = path("PI_CODING_AGENT_SESSION_DIR")
    {
        return vec![dir];
    }
    let dir = match kind {
        1 => root("CODEX_HOME", ".codex"),
        2 => root("CLAUDE_CONFIG_DIR", ".claude").join("projects"),
        3 => root("XDG_DATA_HOME", ".local/share").join("opencode"),
        4 => {
            return vec![
                root("KIMI_CODE_HOME", ".kimi-code"),
                root("KIMI_SHARE_DIR", ".kimi"),
            ];
        }
        5 => root("HERMES_HOME", ".hermes"),
        6 => root("GROK_HOME", ".grok"),
        7 => {
            let qwen = path("QWEN_RUNTIME_DIR").unwrap_or_else(|| root("QWEN_HOME", ".qwen"));
            return vec![qwen.join("projects"), qwen.join("tmp")];
        }
        8 => root("PI_CODING_AGENT_DIR", ".pi/agent").join("sessions"),
        11 => {
            let pi = env("PI_PROFILE");
            let current = env("OMP_PROFILE").or_else(|| pi.clone());
            let selected = current.as_deref().and_then(profile);
            let config = home.join(
                env("PI_CONFIG_DIR")
                    .filter(|s| !s.is_empty())
                    .as_deref()
                    .unwrap_or(".omp"),
            );
            let scoped = |dir: PathBuf| match selected {
                Some(name) => dir.join("profiles").join(name),
                None => dir,
            };
            let inherited = pi
                .as_deref()
                .and_then(profile)
                .map(|name| config.join("profiles").join(name).join("agent"));
            let explicit = path("PI_CODING_AGENT_DIR")
                .filter(|p| selected.is_none() && inherited.as_ref() != Some(p));
            let migrated = if cfg!(unix) {
                match path("XDG_DATA_HOME") {
                    Some(dir) => Some(scoped(dir.join("omp"))).filter(|p| p.is_dir()),
                    // A directory containing only other profiles must not hide legacy history.
                    None => Some(scoped(home.join(".local/share/omp")))
                        .filter(|p| p.join("sessions").is_dir()),
                }
            } else {
                None
            };
            explicit
                .or(migrated)
                .unwrap_or_else(|| scoped(config).join("agent"))
                .join("sessions")
        }
        12 => path("CURSOR_CONFIG_DIR")
            .or_else(|| path("XDG_CONFIG_HOME").map(|p| p.join("cursor")))
            .unwrap_or_else(|| home.join(".cursor")),
        13 => path("MINIMAX_DATA_DIR").unwrap_or_else(|| root("MAVIS_DATA_DIR", ".minimax")),
        15 => root("ANTIGRAVITY_APP_DATA_DIR", ".gemini/antigravity-cli"),
        _ => return vec![],
    };
    vec![dir]
}

#[cfg(test)]
#[test]
fn paths_follow_providers_and_omp_migrations() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let get = |kind, vars: &[(&str, &str)]| {
        stores(home, kind, |name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, val)| val.to_string())
        })
    };
    assert_eq!(
        get(7, &[("QWEN_HOME", "~/old"), ("QWEN_RUNTIME_DIR", "~/new")]),
        [home.join("new/projects"), home.join("new/tmp")]
    );
    assert_eq!(
        get(
            3,
            &[("XDG_DATA_HOME", "~/data"), ("OPENCODE_HOME", "~/ignore")]
        ),
        [home.join("data/opencode")]
    );
    assert_eq!(
        get(
            12,
            &[
                ("CURSOR_CONFIG_DIR", "~/explicit"),
                ("XDG_CONFIG_HOME", "~/ignore")
            ]
        ),
        [home.join("explicit")]
    );
    assert_eq!(
        get(
            13,
            &[("MINIMAX_DATA_DIR", "  "), ("MAVIS_DATA_DIR", " ~/mavis ")]
        ),
        [home.join("mavis")]
    );
    if cfg!(unix) {
        fs::create_dir_all(home.join(".local/share/omp/profiles/standard/sessions")).unwrap();
        assert_eq!(
            get(11, &[("OMP_PROFILE", "standard")]),
            [home.join(".local/share/omp/profiles/standard/sessions")]
        );
    }
    let env = [
        ("OMP_PROFILE", "work"),
        ("PI_CODING_AGENT_DIR", "~/other"),
        ("XDG_DATA_HOME", "~/data"),
    ];
    assert_eq!(
        get(11, &env),
        [home.join(".omp/profiles/work/agent/sessions")]
    );
    fs::create_dir_all(home.join("data/omp/profiles/work")).unwrap();
    if cfg!(unix) {
        assert_eq!(
            get(11, &env),
            [home.join("data/omp/profiles/work/sessions")]
        );
    }
    assert_eq!(
        get(
            11,
            &[
                ("PI_PROFILE", "work"),
                ("OMP_PROFILE", ""),
                ("PI_CODING_AGENT_DIR", "~/.omp/profiles/work/agent")
            ]
        ),
        [home.join(".omp/agent/sessions")]
    );
    for kind in [8, 11] {
        assert_eq!(
            get(
                kind,
                &[
                    ("PI_CODING_AGENT_SESSION_DIR", "~/saved chats"),
                    ("OMP_PROFILE", "work")
                ]
            ),
            [home.join("saved chats")]
        );
    }
    for name in ["../outside", "con", "com1.foo", "work.", "INVALID"] {
        assert_eq!(
            get(11, &[("OMP_PROFILE", name)]),
            [home.join(".omp/agent/sessions")]
        );
    }
}
