//! The orchestrator receives launch capabilities and cached observations, never account paths.
use super::*;
use std::{collections::HashSet, io::Read, process::Stdio, sync::mpsc};

fn sign_in(row: Option<&Value>) -> (&'static str, Option<i64>) {
    let Some(row) = row else {
        return ("unknown", None);
    };
    match row["reason"].as_str() {
        Some("not-authenticated") => (
            "signed_out",
            row["checkedAt"]
                .as_i64()
                .or_else(|| row["failedAt"].as_i64()),
        ),
        Some("session-expired") => (
            "expired",
            row["checkedAt"]
                .as_i64()
                .or_else(|| row["failedAt"].as_i64()),
        ),
        _ if row["state"] == "available" || row["state"] == "stale" => {
            ("ok", row["fetchedAt"].as_i64())
        }
        _ => ("unknown", None),
    }
}
fn format_hint(kind: usize, id: &str) -> String {
    match kind {
        _ if !agents::supports_model(kind) => {
            format!("{id} has no per-launch model option; start it without model.")
        }
        3 => "provider/model as `opencode models` prints it, for example zai-coding-plan/glm-4.6."
            .into(),
        4 => "a model alias configured in Kimi.".into(),
        _ => "the model id its CLI's --model accepts.".into(),
    }
}

#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
fn launch_fields(packs: &[crate::plugins::Pack], provider: &str) -> Vec<Value> {
    use crate::manifest::launch::Kind;
    packs
        .iter()
        .filter_map(|p| {
            let (plugin, name, spec) = crate::plugins::launch::delegated(p, provider)?;
            let fields: Vec<_> = spec
                .fields
                .iter()
                .map(|field| {
                    let kind = match field.kind {
                        Kind::Boolean => "boolean",
                        Kind::Select => "select",
                        Kind::Text => "text",
                    };
                    let mut entry = json!({"key":field.key,"kind":kind});
                    if field.kind == Kind::Select
                        && field.options_from.is_none()
                        && let Some(options) = field.options.as_ref().filter(|v| !v.is_empty())
                    {
                        entry["choices"] =
                            json!(options.iter().map(|o| &o.value).collect::<Vec<_>>());
                    }
                    entry
                })
                .collect();
            Some(json!({"pluginId":plugin,"plugin":name,"fields":fields}))
        })
        .collect()
}
pub(super) fn apply_options(
    launch: &mut crate::agents::Launch,
    packs: &[crate::plugins::Pack],
    kind: usize,
    raw: Option<&Value>,
    target: bool,
) -> Result<(), String> {
    let Some(raw) = raw else { return Ok(()) };
    let options = raw
        .as_object()
        .filter(|m| m.len() <= 16)
        .ok_or("Invalid launch options")?;
    if options.is_empty() {
        return Ok(());
    }
    if target {
        return Err("Local launch options cannot be applied to a remote container".into());
    }
    #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
    {
        let _ = (launch, packs, kind);
        Err("Plugin launch options require the full build".into())
    }
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    {
        let provider = APPS[kind].to_ascii_lowercase();
        for (id, values) in options {
            let (_, _, spec) = packs
                .iter()
                .filter_map(|pack| crate::plugins::launch::delegated(pack, &provider))
                .find(|(plugin, _, _)| plugin == id)
                .ok_or("This plugin does not allow delegated launch options for this provider")?;
            launch.plugins.insert(id.clone(), spec.normalize(values)?);
        }
        Ok(())
    }
}

pub(super) fn directory(
    w: &Workspace,
    limits: &crate::limits::Monitor,
    parent: Option<&Card>,
    catalog: &mut Models,
    ctx: &Context,
) -> Value {
    let scope = limits.plugin_snapshot();
    let cached = scope["snapshot"]["providers"].as_array();
    let rows:Vec<_>=agents::KINDS.into_iter().map(|k|{
        let id=APPS[k].to_ascii_lowercase();
        let name=match k{6=>"Grok Build",7=>"Qwen Code",13=>"MiniMax Code",_=>APPS[k]};
        let account=parent.filter(|p|p.kind==k).map(|p|p.options.account.as_str()).filter(|v|!v.is_empty());
        let program=crate::accounts::resolve(&w.prefs,&id,account.unwrap_or_default()).ok().and_then(|(exe,_)|provider_program(&w.prefs,&id,exe));
        let targets:Vec<_>=w.targets.iter().filter(|t|t.kind==k&&t.allow_agents&&t.valid()).map(|t|t.id.as_str()).collect();
        let available=program.is_some() && (w.prefs["baseProtectionEnabled"]!=true||matches!(k,1..=3|7))
            || !targets.is_empty()&&w.prefs["baseProtectionEnabled"]!=true&&w.prefs["agentIsolation"].as_str().is_none_or(|v|v=="off");
        let profiles:Vec<_>=agents::child_profiles(k,parent.map_or("normal",|p|&p.options.profile)).collect();
        let (login,checked)=sign_in(cached.and_then(|rows|rows.iter().find(|v|v["provider"]==id&&v["accountProfileId"].as_str()==account)));
        let mut row=json!({"id":id,"name":name,"installed":program.is_some(),"available":available&&!profiles.is_empty(),
            "profiles":profiles,"subagent":true,"orchestrator":bridge::supports(k),"signIn":login,
            "model":{"supported":agents::supports_model(k),"format":format_hint(k,&id)}});
        if let Some(time)=checked{row["signInCheckedAt"]=json!(time);}
        if !targets.is_empty(){row["containerTargets"]=json!(targets);}
        let efforts=agents::efforts(k);
        if !efforts.is_empty(){row["efforts"]=json!(efforts);}
        if k==3{
            catalog.refresh(program,ctx);
            if let Some((known,at))=&catalog.known{
                row["model"]["known"]=json!(known);
                row["model"]["knownAt"]=json!(at);
            }
        }
        #[cfg(any(not(target_os="linux"),feature="linux-webkit"))]
        {
            let options=launch_fields(&w.plugins,&id);
            if !options.is_empty(){row["launchOptions"]=json!(options);}
        }
        row
    }).collect();
    json!({"providers":rows,"note":"Pass an available id to spawn_agent.provider. Use a listed profile at or below this session's own. Unknown sign-in means no cached result. Local models and sign-in do not describe containers. Use target with profile normal for an approved container."})
}

#[derive(Default)]
pub(super) struct Models {
    program: Option<PathBuf>,
    known: Option<(Vec<String>, i64)>,
    pending: Option<mpsc::Receiver<Vec<String>>>,
    checked: Option<Instant>,
}
impl Models {
    fn refresh(&mut self, program: Option<PathBuf>, ctx: &Context) {
        if self.program != program {
            *self = Self {
                program,
                ..Self::default()
            };
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(models) if !models.is_empty() => {
                    self.known = Some((models, chrono::Utc::now().timestamp_millis()))
                }
                Err(mpsc::TryRecvError::Empty) => return,
                _ => {}
            }
            self.pending = None;
        }
        if *crate::profile::TESTING
            || cfg!(test)
            || self
                .checked
                .is_some_and(|t| t.elapsed() < Duration::from_secs(600))
        {
            return;
        }
        let Some(path) = self.program.clone() else {
            return;
        };
        self.checked = Some(Instant::now());
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            if tx.send(list_models(&path).unwrap_or_default()).is_ok() {
                ctx.request_repaint();
            }
        });
    }
    pub(super) fn check(
        &mut self,
        prefs: &Value,
        requested: &str,
        ctx: &Context,
    ) -> Result<(), String> {
        self.refresh(provider_program(prefs, "opencode", None), ctx);
        let Some((known, _)) = &self.known else {
            return Ok(());
        };
        if known.iter().any(|m| m == requested) {
            return Ok(());
        }
        let choices = closest(requested, known);
        let hint = if choices.is_empty() {
            String::new()
        } else {
            format!(" Closest: {}.", choices.join(", "))
        };
        Err(format!(
            "OpenCode does not list the model {requested:?}.{hint} Call list_providers for available models."
        ))
    }
}

fn list_models(path: &Path) -> Option<Vec<String>> {
    let version = probe(path, "opencode", &["--version".into()])?;
    probe(path, "opencode", &model_args(&version)).map(|text| parse(&text))
}
fn model_args(version: &str) -> Vec<String> {
    let mut args = vec!["models".into()];
    // A read-only query on v2 otherwise starts a detached service that outlives the card.
    if !crate::guard::opencode::legacy(version) {
        args.push("--standalone".into());
    }
    args
}
pub(super) fn kimi_per_run(path: &Path) -> Option<bool> {
    use std::sync::Mutex;
    static KNOWN: Mutex<Option<(PathBuf, std::time::SystemTime, bool)>> = Mutex::new(None);
    let stamp = path.metadata().ok()?.modified().ok()?;
    if let Some((old, at, supports)) = KNOWN.lock().ok()?.as_ref()
        && old == path
        && stamp == *at
    {
        return Some(*supports);
    }
    let supports = probe(path, "kimi", &["--help".into()])?.contains("--mcp-config-file");
    *KNOWN.lock().ok()? = Some((path.into(), stamp, supports));
    Some(supports)
}
fn probe(path: &Path, provider: &str, args: &[String]) -> Option<String> {
    let kimi = provider == "kimi";
    let (cap, timeout) = if kimi {
        (256 * 1024, 3)
    } else {
        (512 * 1024, 5)
    };
    let mut cmd = crate::cli::child(path, args).ok()?;
    if !kimi {
        cmd.env("OPENCODE_DISABLE_AUTOUPDATE", "1");
    }
    if let Some(path) = crate::cli::launch_path(provider, path) {
        cmd.env("PATH", path);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    let scratch = tempfile::tempdir().ok()?;
    let pool = crate::limits::jobs::Pool::default();
    let mut child = pool
        .start(
            cmd.current_dir(scratch.path())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(if kimi { Stdio::piped() } else { Stdio::null() }),
        )
        .ok()?;
    let (stdin, stdout) = child.pipes();
    drop(stdin);
    let (tx, rx) = mpsc::sync_channel(2);
    let take = |stream: Box<dyn Read + Send>| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut output = String::new();
            if stream.take(cap + 1).read_to_string(&mut output).is_ok()
                && output.len() as u64 <= cap
            {
                let _ = tx.send(output);
            }
        });
    };
    take(Box::new(stdout));
    if kimi {
        take(Box::new(child.stderr()?));
    }
    drop(tx);
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let mut output = rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .ok()?;
    if kimi {
        output.push('\n');
        output.push_str(
            &rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .ok()?,
        );
    }
    while Instant::now() < deadline {
        if let Some(status) = child.finished().ok()? {
            return status.success().then_some(output);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}
fn parse(output: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    output
        .lines()
        .map(str::trim)
        .filter(|line| {
            let Some((provider, name)) = line.split_once('/') else {
                return false;
            };
            let plain = |b: u8| b.is_ascii_alphanumeric() || b"_.@-".contains(&b);
            provider
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && provider.bytes().all(plain)
                && (1..=160).contains(&name.len())
                && name.bytes().all(|b| plain(b) || b":/+".contains(&b))
                && line.len() <= 200
                && seen.insert(*line)
        })
        .take(400)
        .map(str::to_owned)
        .collect()
}
fn closest<'a>(requested: &str, known: &'a [String]) -> Vec<&'a str> {
    let wanted = requested.to_ascii_lowercase();
    let (source, name) = wanted.split_once('/').unwrap_or(("", &wanted));
    let words: Vec<_> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| s.len() > 1)
        .collect();
    let mut scored = Vec::new();
    for model in known {
        let lower = model.to_ascii_lowercase();
        let Some((provider, candidate)) = lower.split_once('/') else {
            continue;
        };
        let same = source == provider;
        let contains = candidate.contains(name) || name.contains(candidate);
        let shared = words
            .iter()
            .filter(|word| candidate.contains(**word))
            .count();
        if !same && !contains && shared == 0 {
            continue;
        }
        let mut row: Vec<_> = (0..=candidate.len()).collect();
        for (i, a) in name.bytes().enumerate() {
            let mut previous = row[0];
            row[0] = i + 1;
            for (j, b) in candidate.bytes().enumerate() {
                let current = row[j + 1];
                row[j + 1] = (current + 1)
                    .min(row[j] + 1)
                    .min(previous + usize::from(a != b));
                previous = current;
            }
        }
        scored.push((
            !same,
            !contains,
            std::cmp::Reverse(shared),
            row[candidate.len()],
            model.as_str(),
        ));
    }
    scored.sort_unstable();
    scored
        .into_iter()
        .take(5)
        .map(|(_, _, _, _, model)| model)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_uses_only_known_cached_states() {
        assert_eq!(sign_in(None), ("unknown", None));
        for (row, state, stamp) in [
            (json!({"state":"available","fetchedAt":10}), "ok", Some(10)),
            (
                json!({"state":"unavailable","reason":"not-authenticated","checkedAt":11}),
                "signed_out",
                Some(11),
            ),
            (
                json!({"state":"unavailable","reason":"session-expired","checkedAt":12}),
                "expired",
                Some(12),
            ),
            (
                json!({"state":"stale","fetchedAt":5,"failedAt":13,"reason":"timeout"}),
                "ok",
                Some(5),
            ),
            (
                json!({"state":"unavailable","reason":"timeout","checkedAt":14}),
                "unknown",
                None,
            ),
        ] {
            assert_eq!(sign_in(Some(&row)), (state, stamp));
        }
    }
    #[test]
    fn reading_the_model_catalog_never_starts_a_shared_v2_service() {
        assert_eq!(model_args("opencode v1.18.5"), ["models"]);
        for version in ["2.6.4\n", "opencode v2.2.6", "unknown"] {
            assert_eq!(model_args(version), ["models", "--standalone"]);
        }
    }

    #[test]
    fn listed_models_are_bounded_verified_and_sorted_by_closest_match() {
        let models = parse(
            "info starting\r\nopencode/qwen-2.5\r\nopenai/gpt-5\nwrong key/invalid\n-injected/id\nanthropic/claude\nopenai/gpt-5\nopenai/gpt-4.1\n",
        );
        assert_eq!(
            models,
            [
                "opencode/qwen-2.5",
                "openai/gpt-5",
                "anthropic/claude",
                "openai/gpt-4.1"
            ]
        );
        assert_eq!(closest("openai/gpt-5.1", &models)[0], "openai/gpt-5");
        assert!(closest("unknown/none", &models).is_empty());
        let many = (0..450)
            .map(|n| format!("qwen/code-{n}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(parse(&many).len(), 400);
    }
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    #[test]
    fn plugin_options_respect_consent_provider_and_dynamic_choice_privacy() {
        let pack = |id: &str,
                    enabled: bool,
                    trusted: bool,
                    delegated: bool|
         -> crate::plugins::Pack {
            serde_json::from_value(json!({
                "name":"Demo","root":"fixture","enabled":enabled,
                "native":trusted.then_some("fixture-hash"),
                "manifest":{"id":id,"permissions":["launch:contribute"],"services":[{"id":"test","launch":{
                    "appliesTo":["grok","codex"],"delegable":delegated,"fields":[
                        {"key":"account","label":"Account","kind":"select","optionsFrom":"service","options":[{"value":"private","label":"User account"}]},
                        {"key":"mode","label":"Mode","kind":"select","options":[{"value":"fast","label":"Fast"}]},
                        {"key":"verbose","label":"Verbose","kind":"boolean"}
                    ]
                }}]}
            })).unwrap()
        };
        let packs = [
            pack("trusted", true, true, true),
            pack("manual", true, true, false),
            pack("off", false, true, true),
            pack("unverified", true, false, true),
        ];
        let fields = launch_fields(&packs, "codex");
        assert_eq!(
            fields,
            vec![json!({"pluginId":"trusted","plugin":"Demo","fields":[
                {"key":"account","kind":"select"},{"key":"mode","kind":"select","choices":["fast"]},{"key":"verbose","kind":"boolean"}
            ]})]
        );
        assert!(launch_fields(&packs, "claude").is_empty());
        let mut launch = crate::agents::Launch::default();
        apply_options(
            &mut launch,
            &packs,
            6,
            Some(&json!({"trusted":{"account":"service-route"}})),
            false,
        )
        .unwrap();
        assert_eq!(
            launch.plugins["trusted"],
            json!({"mode":"fast","account":"service-route","verbose":false})
        );
        for (kind, input, container) in [
            (6, json!({"trusted":{}}), true),
            (2, json!({"trusted":{}}), false),
            (6, json!({"manual":{}}), false),
            (6, json!({"off":{}}), false),
            (6, json!({"unverified":{}}), false),
            (6, json!({"trusted":{"bad":"field"}}), false),
            (6, json!({"trusted":{"mode":"unknown"}}), false),
            (6, json!([]), false),
        ] {
            assert!(apply_options(&mut launch, &packs, kind, Some(&input), container).is_err());
        }
    }
}
