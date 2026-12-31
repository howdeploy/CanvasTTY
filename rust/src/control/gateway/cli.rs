//! Rust equivalent of scripts/canvastty-control.mjs.
use super::*;
use interprocess::local_socket::{Stream, prelude::*};
use std::io;

const HELP:&str="CanvasTTY --control <command> [--connection FILE] [--client-file FILE] [--request-id ID] [--json]
  providers | list
  open [--provider NAME] [--cwd DIR] [--title NAME] [--thread UUID] [--sandbox NAME]
  create --cwd DIR [--provider NAME] [--profile MODE] [--model ID] [--effort LEVEL]
  create --target ID | create --sandbox NAME
  status ID | screen ID | result ID [--after N] | interrupt ID
  send ID --text TEXT | send ID --prompt-file FILE
  choose ID --choice N --revision HASH | dismiss ID --revision HASH
  skin-list | skin-select ID [--detail minimal|detailed]
  skin-install --archive ZIP [--name NAME] [--apertures JSON] [--activate] [--detail MODE]
  wallpaper-list | wallpaper-install --package FILE [--target canvas|avatar|clock]
  wallpaper-select ID --target canvas|avatar|clock
Enable agent orchestration in Settings or start with --agent-control.
For a local worker use --profile normal for manual approvals. As in v2.2.2,
the default personal create profile requires prior YOLO acknowledgment in the launcher.
Only sessions created by the same private controller can be operated.";
pub(crate) fn command(arg: Option<&str>) -> bool {
    arg == Some("--control")
        || arg.is_some_and(|s| wire::METHODS.contains(&s))
            && std::env::var_os(wire::CONNECTION).is_some()
            && std::env::var_os(wire::CLI).map(PathBuf::from) == std::env::current_exe().ok()
}
pub(crate) fn run() {
    #[cfg(all(windows, not(debug_assertions), not(feature = "visual-tests")))]
    {
        use windows_sys::Win32::System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
        };
        // A GUI-subsystem executable has no inherited console. Keep redirected pipes intact.
        unsafe {
            if GetStdHandle(STD_OUTPUT_HANDLE).is_null() {
                AttachConsole(ATTACH_PARENT_PROCESS);
            }
        }
    }
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let args = if args.first().is_some_and(|s| s == "--control") {
        &args[1..]
    } else {
        &args[..]
    };
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        println!("{HELP}");
        return;
    }
    let mut id = bridge::nonce().unwrap_or_default();
    match execute(args, &mut id) {
        Ok(result) => println!("{}", json!({"requestId":id,"result":result})),
        Err(error) => {
            eprintln!("{}", json!({"requestId":id,"error":error}));
            std::process::exit(1);
        }
    }
}

fn parse(args: &[String]) -> Result<(String, Value, HashMap<String, String>), Failure> {
    let mut words = Vec::new();
    let mut flags = HashMap::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            words.extend(rest);
            break;
        }
        if arg == "--json" {
            continue;
        }
        let Some(option) = arg.strip_prefix("--") else {
            words.push(arg);
            continue;
        };
        let (key, value) = if matches!(option, "activate" | "yolo") {
            (option, "true")
        } else if let Some(pair) = option.split_once('=') {
            pair
        } else {
            (
                option,
                rest.next()
                    .ok_or_else(|| invalid("Missing option value"))?
                    .as_str(),
            )
        };
        if flags.insert(key.to_owned(), value.to_owned()).is_some() {
            return Err(invalid("Duplicate option"));
        }
    }
    let method = words
        .first()
        .map(|s| s.as_str())
        .ok_or_else(|| invalid("Missing command"))?;
    let allowed: &[&str] = match method {
        "providers" | "list" | "screen" | "status" | "interrupt" | "skin-list"
        | "wallpaper-list" => &[],
        "open" => &["provider", "cwd", "title", "thread", "sandbox"],
        "create" => &[
            "provider", "cwd", "title", "profile", "model", "effort", "target", "sandbox", "yolo",
        ],
        "send" => &["text", "prompt-file"],
        "choose" => &["choice", "revision"],
        "dismiss" => &["revision"],
        "result" => &["after"],
        "skin-select" => &["detail"],
        "skin-install" => &["archive", "name", "apertures", "activate", "detail"],
        "wallpaper-select" => &["target"],
        "wallpaper-install" => &["package", "target"],
        _ => return Err(invalid("Unknown command. Use --control --help.")),
    };
    let expected = if matches!(
        method,
        "providers"
            | "list"
            | "open"
            | "create"
            | "skin-list"
            | "skin-install"
            | "wallpaper-list"
            | "wallpaper-install"
    ) {
        1
    } else {
        2
    };
    if words.len() != expected {
        return Err(invalid("Unexpected or missing positional argument"));
    }
    let mut params = json!({});
    if let Some(id) = words.get(1) {
        let field = match method {
            "skin-select" => "skinId",
            "wallpaper-select" => "wallpaperId",
            _ => "sessionId",
        };
        params[field] = json!(id);
    }
    let has = |name: &str| flags.contains_key(name);
    if method == "send" && has("text") == has("prompt-file") {
        return Err(invalid("Supply one of --text or --prompt-file"));
    }
    if method == "create" && !has("cwd") && !has("target") && !has("sandbox") {
        return Err(invalid("create requires --cwd or a target"));
    }
    if has("sandbox") && (has("target") || has("thread")) {
        return Err(invalid("Conflicting launch locations"));
    }
    if method == "create" && (has("sandbox") || has("target")) {
        if has("yolo") || flags.get("profile").is_some_and(|s| s != "normal") {
            return Err(invalid("Containers require the normal profile"));
        }
        params["profile"] = json!("normal");
    }
    if has("yolo") && flags.get("profile").is_some_and(|s| s != "yolo") {
        return Err(invalid("Conflicting launch profiles"));
    }
    if matches!(method, "create" | "open") && !has("target") && !has("sandbox") && !has("provider")
    {
        params["provider"] = json!(if method == "open" {
            "terminal"
        } else {
            "codex"
        });
    }
    if method == "open" && !has("cwd") && !has("sandbox") {
        params["cwd"] = json!(std::env::current_dir()?);
    }
    for (name, value) in &flags {
        let name = name.as_str();
        if matches!(name, "request-id" | "connection" | "client-file") {
            continue;
        }
        if !allowed.contains(&name) {
            return Err(invalid("Option does not apply to this command"));
        }
        match name {
            "prompt-file" | "apertures" => {
                let file = crate::material_text::regular(Path::new(value))
                    .map_err(|_| invalid("File unavailable"))?;
                let bytes = crate::material_text::read(file, wire::REQUEST)
                    .map_err(|_| invalid("File too large"))?;
                if name == "apertures" {
                    params[name] = serde_json::from_slice(&bytes)
                        .map_err(|_| invalid("Invalid apertures JSON"))?;
                } else {
                    params["text"] = json!(
                        String::from_utf8(bytes).map_err(|_| invalid("Prompt must be UTF-8"))?
                    );
                }
            }
            "cwd" | "archive" | "package" => {
                let key = match name {
                    "archive" => "archivePath",
                    "package" => "packagePath",
                    _ => "cwd",
                };
                params[key] = json!(std::path::absolute(value)?);
            }
            "after" | "choice" => {
                params[name] = json!(
                    value
                        .parse::<u64>()
                        .ok()
                        .filter(|v| *v < (1 << 53))
                        .ok_or_else(|| invalid("Invalid integer"))?
                )
            }
            "activate" => {
                params[name] = json!(
                    value
                        .parse::<bool>()
                        .map_err(|_| invalid("Expected --activate=true or false"))?
                )
            }
            "yolo" if value != "true" => {
                return Err(invalid("Use --profile normal for manual approvals"));
            }
            "yolo" => params["profile"] = json!("yolo"),
            _ => params[name] = json!(value),
        }
    }
    Ok((method.into(), params, flags))
}

fn read_json(path: &Path) -> io::Result<Value> {
    serde_json::from_str(&wire::read_private(path, 16384)?).map_err(io::Error::other)
}
fn controller(path: &Path, instance: &str, rotate: bool) -> Result<String, Failure> {
    let exists = path.try_exists()?;
    if exists {
        let old = read_json(path)?;
        let raw = old["controller"]
            .as_str()
            .filter(|s| wire::secret(s, 64))
            .ok_or_else(|| invalid("Invalid controller file"))?;
        if old["v"] != 1 {
            return Err(invalid("Invalid controller version"));
        }
        if old["instanceId"] == instance {
            return Ok(raw.into());
        }
        if !rotate {
            return Err(invalid(
                "Controller belongs to a previous application instance",
            ));
        }
    }
    if let Some(parent) = path.parent()
        && !parent.exists()
    {
        wire::private_dir(parent)?;
    }
    let token = bridge::nonce()?;
    let body = json!({"v":1,"instanceId":instance,"controller":token});
    match wire::save_private(path, &body.to_string(), exists) {
        Ok(()) => Ok(token),
        Err(e) if !exists && e.kind() == io::ErrorKind::AlreadyExists => {
            controller(path, instance, false)
        }
        Err(e) => Err(e.into()),
    }
}

pub(super) fn execute(args: &[String], id: &mut String) -> Answer {
    let (method, mut params, flags) = parse(args)?;
    if let Some(request) = flags.get("request-id") {
        id.clone_from(request);
    }
    if !wire::valid_id(id) {
        return Err(invalid("Invalid request ID"));
    }
    let descriptor = match flags
        .get("connection")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os(wire::CONNECTION).map(PathBuf::from))
    {
        Some(path) => std::path::absolute(path)?,
        None => wire::root()?.join("connection.json"),
    };
    let conn = read_json(&descriptor).map_err(|_| {
        Failure::new(
            "UNAVAILABLE",
            "Enable agent orchestration and verify the private connection file.",
        )
    })?;
    let dir = descriptor
        .parent()
        .ok_or_else(|| invalid("Invalid control path"))?;
    let instance = conn["instanceId"]
        .as_str()
        .filter(|v| wire::secret(v, 32))
        .ok_or_else(|| invalid("Invalid instance"))?;
    let endpoint = conn["endpoint"]
        .as_str()
        .ok_or_else(|| invalid("Invalid endpoint"))?;
    let token_path = dir.join(format!("token-{instance}"));
    let token_file = conn["tokenFile"]
        .as_str()
        .ok_or_else(|| invalid("Invalid token path"))?;
    if conn["v"] != 1
        || conn["service"] != wire::SERVICE
        || token_path.canonicalize()? != Path::new(token_file).canonicalize()?
    {
        return Err(invalid("Invalid control descriptor"));
    }
    let capability = wire::read_private(&token_path, 128)?;
    if !wire::secret(capability.trim(), 64) {
        return Err(invalid("Invalid control credential"));
    }
    let session = conn["scope"] == "session";
    let controller_path = match flags.get("client-file") {
        Some(p) => std::path::absolute(p)?,
        None => dir.join("controller.json"),
    };
    let controller = controller(
        &controller_path,
        instance,
        !session && !flags.contains_key("client-file"),
    )?;
    if method == "create" && !session {
        if params.get("profile").is_none() {
            params["profile"] = json!("yolo");
        }
        if conn["supportsPlacementSessionId"] == true
            && let Some(source) = [
                "CANVASTTY_RUNTIME_TERMINAL_SESSION_ID",
                "CANVASTTY_TERMINAL_SESSION_ID",
            ]
            .into_iter()
            .find_map(|key| std::env::var(key).ok())
            .filter(|v| wire::valid_id(v))
        {
            params["placementSessionId"] = json!(source);
        }
    }
    let mut peer = crate::local_socket::bounded(
        Stream::connect(wire::address(endpoint)?)?,
        wire::timeout(&method),
        Duration::from_secs(3),
    )?;
    let envelope = json!({"v":1,"id":id,"instanceId":instance,"token":capability.trim(),"controller":controller,"method":method,"params":params});
    wire::send(&mut peer, &envelope, wire::REQUEST)?;
    let reply: Value = serde_json::from_slice(&wire::read_line(&mut peer, wire::RESPONSE)?)
        .map_err(|_| invalid("Invalid control reply"))?;
    if reply["v"] != 1 || reply["ok"] != false && reply["id"].as_str() != Some(id.as_str()) {
        return Err(invalid("Mismatched control reply"));
    }
    if reply["ok"] == true {
        Ok(reply["result"].clone())
    } else {
        Err(Failure::new(
            reply["error"]["code"].as_str().unwrap_or("CONTROL_FAILED"),
            reply["error"]["message"]
                .as_str()
                .unwrap_or("Control request failed"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input(argv: &str) -> Answer {
        parse(
            &argv
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        )
        .map(|r| r.1)
    }
    #[test]
    fn explicit_boolean_options_are_not_silently_enabled() {
        assert_eq!(
            input("skin-install --archive skin.zip --activate=false").unwrap()["activate"],
            false
        );
        assert_eq!(
            input("skin-install --archive skin.zip --activate").unwrap()["activate"],
            true
        );
        assert!(input("skin-install --archive skin.zip --activate=nope").is_err());
        assert!(input("create --cwd . --yolo=false").is_err());
    }
    #[test]
    fn cli_maps_arguments_and_refuses_ambiguous_input() {
        assert_eq!(input("open").unwrap()["provider"], "terminal");
        assert_eq!(
            input("create --target host").unwrap(),
            json!({"target":"host","profile":"normal"})
        );
        assert_eq!(
            input("choose 12 --choice=1 --revision abc").unwrap(),
            json!({"sessionId":"12","choice":1,"revision":"abc"})
        );
        for args in [
            "send 12",
            "send 12 --text abc --prompt-file test",
            "open --text nope",
            "open --title a --title b",
            "status",
            "create --sandbox a --yolo",
            "list x",
            "create --cwd . --target y --sandbox z",
        ] {
            assert!(input(args).is_err(), "{args}");
        }
    }
}
