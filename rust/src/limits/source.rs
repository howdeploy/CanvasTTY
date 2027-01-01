use super::{PROTOCOL, ReadResult, Scope, windows};
use serde_json::{Value, json};
use std::{
    env,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{ChildStdin, ChildStdout, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const TIMEOUT: &str = "limitTimeout";
const LOGIN: &str = "limitNotAuthenticated";
const NO_CLI: &str = "limitCliNotFound";
const MAX: u64 = 2 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

fn directory(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}
fn home() -> Result<PathBuf> {
    directories::BaseDirs::new()
        .map(|d| d.home_dir().to_path_buf())
        .ok_or(LOGIN)
}

fn get(scope: &Scope, stop: &super::jobs::Pool) -> ReadResult {
    match scope.kind {
        1 => child(scope, &["app-server", "--listen", "stdio://"], stop, codex),
        4 => {
            let port = std::net::TcpListener::bind(("127.0.0.1", 0))
                .and_then(|s| s.local_addr())
                .map_err(|_| PROTOCOL)?
                .port();
            child(
                scope,
                &[
                    "web",
                    "--no-open",
                    "--port",
                    &port.to_string(),
                    "--log-level",
                    "silent",
                ],
                stop,
                move |_input, out| {
                    let token = local_endpoint(out, port)?;
                    request(4, &token, Some(port))
                },
            )
        }
        15 => {
            let run = |mode| {
                child(scope, &[mode], stop, |_, out| {
                    let mut raw = String::new();
                    out.take(MAX + 1)
                        .read_to_string(&mut raw)
                        .map_err(|_| PROTOCOL)?;
                    if raw.len() as u64 > MAX {
                        return Err(PROTOCOL);
                    }
                    Ok(raw)
                })
            };
            if !run("--help")?
                .lines()
                .any(|v| v.split_whitespace().next() == Some("usage"))
            {
                return Err("limitUnsupported");
            }
            windows::antigravity(&run("usage")?)
        }
        2 | 3 | 6 => {
            if !scope.cli.is_file() {
                return Err(NO_CLI);
            }
            let key = provider_session(scope)?;
            if stop.stopped() {
                return Err("limitRefreshError");
            }
            let mut windows = request(scope.kind, &key, None)?;
            if scope.kind == 2 {
                tag(&mut windows, "claude", &key);
            }
            Ok(windows)
        }
        _ => Err("limitUnsupported"),
    }
}

pub(super) fn read(scope: &Scope, stop: &super::jobs::Pool) -> ReadResult {
    let result = get(scope, stop);
    if scope.kind == 1
        && matches!(
            result,
            Err("limitTimeout" | "limitRefreshError" | "limitProtocolError")
        )
        && !stop.stopped()
    {
        let dir = scope
            .home
            .clone()
            .or_else(|| directory("CODEX_HOME"))
            .unwrap_or(home()?.join(".codex"));
        if let Some((percent, reset)) = crate::usage::weekly(&dir) {
            return Ok(vec![super::Window::new(
                Some(10_080),
                Some(percent.into()),
                Some(reset.saturating_mul(1000)),
            )]);
        }
    }
    result
}

fn child<T: Send + 'static>(
    scope: &Scope,
    args: &[&str],
    stop: &super::jobs::Pool,
    consume: impl FnOnce(ChildStdin, ChildStdout) -> Result<T> + Send + 'static,
) -> Result<T> {
    if !scope.cli.is_file() || !scope.cli.is_absolute() {
        return Err(NO_CLI);
    }
    let dir = tempfile::tempdir().map_err(|_| PROTOCOL)?;
    let mut cmd = crate::cli::child(
        &scope.cli,
        &args.iter().map(|v| v.to_string()).collect::<Vec<_>>(),
    )
    .map_err(|_| NO_CLI)?;
    if let Some(root) = &scope.home {
        if !root.is_dir() {
            return Err(LOGIN);
        }
        cmd.env("CODEX_HOME", root);
        for key in [
            "OPENAI_API_KEY",
            "OPENAI_BASE_URL",
            "CODEX_API_KEY",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
        ] {
            cmd.env_remove(key);
        }
    }
    if let Some(path) = crate::cli::launch_path(
        &crate::workspace::APPS[scope.kind].to_ascii_lowercase(),
        &scope.cli,
    ) {
        cmd.env("PATH", path);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    let mut client = stop.start(
        cmd.current_dir(dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )?;
    let (input, output) = client.pipes();
    let (send, receive) = mpsc::sync_channel(1);
    let duration = Duration::from_secs(if scope.kind == 15 { 25 } else { 15 });
    let start = Instant::now();
    std::thread::spawn(move || {
        let _ = send.send(consume(input, output));
    });
    loop {
        if stop.stopped() || start.elapsed() >= duration {
            break Err(TIMEOUT);
        }
        match receive.recv_timeout(Duration::from_millis(100)) {
            Ok(v) => break v,
            Err(mpsc::RecvTimeoutError::Disconnected) => break Err(PROTOCOL),
            _ => (),
        }
    }
}
fn send(out: &mut impl Write, v: Value) -> Result<()> {
    writeln!(out, "{v}")
        .and_then(|_| out.flush())
        .map_err(|_| PROTOCOL)
}
fn answer(input: &mut impl BufRead, id: u64) -> Result<Value> {
    let mut line = Zeroizing::new(Vec::new());
    loop {
        line.clear();
        let n = input
            .take(MAX / 2 + 1)
            .read_until(b'\n', &mut line)
            .map_err(|_| PROTOCOL)?;
        if n == 0 || n as u64 > MAX / 2 || !line.ends_with(b"\n") {
            return Err(PROTOCOL);
        }
        let mut reply: Value = serde_json::from_slice(&line).map_err(|_| PROTOCOL)?;
        if reply["id"] != id {
            continue;
        }
        if let Some(err) = reply.get("error") {
            let text = err["message"].as_str().unwrap_or_default();
            return Err(if text.contains("429") {
                "limitRateLimited"
            } else if text.contains("401") || text.contains("403") {
                LOGIN
            } else {
                "limitRefreshError"
            });
        }
        return reply.get_mut("result").map(Value::take).ok_or(PROTOCOL);
    }
}
fn tag(windows: &mut [super::Window], provider: &str, value: &str) {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(b"canvastty-usage-scope/v1/");
    digest.update(provider.as_bytes());
    digest.update([0]);
    digest.update(value.as_bytes());
    let scope = hex::encode(&digest.finalize()[..12]);
    for w in windows {
        w.scope = Some(scope.clone());
    }
}
fn codex(mut input: impl Write, output: impl Read) -> ReadResult {
    let mut reader = BufReader::new(output);
    send(
        &mut input,
        json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"canvastty","version":env!("CARGO_PKG_VERSION")}}}),
    )?;
    answer(&mut reader, 1)?;
    send(&mut input, json!({"method":"initialized","params":{}}))?;
    send(
        &mut input,
        json!({"id":2,"method":"account/read","params":{"refreshToken":false}}),
    )?;
    let state = answer(&mut reader, 2)?;
    let required = state["requiresOpenaiAuth"].as_bool().ok_or(PROTOCOL)?;
    let account = state.get("account").ok_or(PROTOCOL)?;
    if !required || account["type"] == "apiKey" {
        return Err("limitApiProfile");
    }
    if account.is_null() {
        return Err(LOGIN);
    }
    if !account["type"].is_string() {
        return Err(PROTOCOL);
    }
    send(
        &mut input,
        json!({"id":3,"method":"account/rateLimits/read"}),
    )?;
    let mut windows = windows::parse(1, &answer(&mut reader, 3)?)?;
    if let Some(id) = account["accountId"]
        .as_str()
        .or_else(|| account["account_id"].as_str())
        .filter(|v| !v.is_empty())
    {
        tag(&mut windows, "codex", id);
    }
    Ok(windows)
}
fn local_endpoint(out: impl Read, port: u16) -> Result<Zeroizing<String>> {
    let prefix = format!("http://127.0.0.1:{port}/#token=");
    let mut reader = BufReader::new(out.take(MAX));
    let mut line = Zeroizing::new(String::new());
    while reader.read_line(&mut line).map_err(|_| PROTOCOL)? > 0 {
        if let Some((_, tail)) = line.split_once("Local:")
            && let Some(key) = tail.trim_start().strip_prefix(&prefix)
        {
            let value: String = key
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                .collect();
            if !value.is_empty() && value.len() <= 4096 {
                return Ok(Zeroizing::new(value));
            }
        }
        line.clear()
    }
    Err(PROTOCOL)
}

fn document(path: &Path) -> Result<Zeroizing<Vec<u8>>> {
    let file = crate::material_text::regular(path).map_err(|_| LOGIN)?;
    crate::material_text::read(file, MAX as usize)
        .map(Zeroizing::new)
        .map_err(|_| PROTOCOL)
}
#[cfg(target_os = "macos")]
fn claude_session(root: &Path, custom: bool) -> Result<Zeroizing<Vec<u8>>> {
    use objc2_foundation::NSString;
    use sha2::{Digest, Sha256};
    let default = home()?.join(".claude");
    let root = if custom {
        root.to_owned()
    } else {
        directory("CLAUDE_SECURESTORAGE_CONFIG_DIR").unwrap_or_else(|| root.to_owned())
    };
    let mut service = "Claude Code-credentials".to_owned();
    if root != default {
        let normal = NSString::from_str(root.to_str().ok_or(PROTOCOL)?)
            .precomposedStringWithCanonicalMapping()
            .to_string();
        let hash = format!("{:x}", Sha256::digest(normal.as_bytes()));
        service.push('-');
        service.push_str(&hash[..8]);
    }
    let account = env::var("USER")
        .or_else(|_| env::var("LOGNAME"))
        .map_err(|_| LOGIN)?;
    if account.is_empty() {
        return Err(LOGIN);
    }
    let session = keyring::Entry::new(&service, &account)
        .map_err(|_| LOGIN)?
        .get_secret()
        .map_err(|_| LOGIN)?;
    Ok(Zeroizing::new(session))
}
#[cfg(not(target_os = "macos"))]
fn claude_session(root: &Path, _custom: bool) -> Result<Zeroizing<Vec<u8>>> {
    document(&root.join(".credentials.json"))
}
fn provider_session(scope: &Scope) -> Result<Zeroizing<String>> {
    let base = home()?;
    let data = match scope.kind {
        2 => claude_session(
            &scope
                .home
                .clone()
                .or_else(|| directory("CLAUDE_CONFIG_DIR"))
                .unwrap_or_else(|| base.join(".claude")),
            scope.home.is_some(),
        )?,
        3 => {
            let mut roots = vec![directory("XDG_DATA_HOME")];
            #[cfg(target_os = "macos")]
            roots.push(Some(base.join("Library/Application Support")));
            #[cfg(windows)]
            roots.push(directory("LOCALAPPDATA"));
            roots.push(Some(base.join(".local/share")));
            let file = roots
                .into_iter()
                .flatten()
                .map(|p| p.join("opencode/auth.json"))
                .find(|p| p.is_file())
                .ok_or("limitSubscriptionRequired")?;
            document(&file)?
        }
        6 => document(
            &directory("GROK_HOME")
                .unwrap_or_else(|| base.join(".grok"))
                .join("auth.json"),
        )?,
        _ => return Err(PROTOCOL),
    };
    let v: Value = serde_json::from_slice(&data).map_err(|_| PROTOCOL)?;
    let token = session(scope.kind, &v, chrono::Utc::now().timestamp_millis())?;
    Ok(Zeroizing::new(token.to_owned()))
}

fn session(kind: usize, v: &Value, now: i64) -> Result<&str> {
    let valid =
        |v: &&str| !v.is_empty() && v.len() <= 32 * 1024 && v.bytes().all(|b| b.is_ascii_graphic());
    match kind {
        2 => v["claudeAiOauth"]["accessToken"]
            .as_str()
            .filter(valid)
            .ok_or(LOGIN),
        3 => v["opencode-go"]["key"]
            .as_str()
            .filter(valid)
            .ok_or("limitSubscriptionRequired"),
        6 => {
            let row = v
                .as_object()
                .ok_or(PROTOCOL)?
                .values()
                .filter(|v| v["key"].as_str().is_some_and(|s| valid(&s)))
                .max_by_key(|v| {
                    (
                        v["auth_mode"] == "oidc",
                        windows::number(&v["expires_at"]).unwrap_or_default() as i64,
                    )
                })
                .ok_or(LOGIN)?;
            if row["refresh_token"].as_str().is_some_and(|s| !s.is_empty())
                && windows::epoch(&row["expires_at"]).is_some_and(|v| v <= now)
            {
                return Err("limitSessionExpired");
            }
            row["key"].as_str().ok_or(LOGIN)
        }
        _ => Err(PROTOCOL),
    }
}
fn request(kind: usize, key: &str, port: Option<u16>) -> ReadResult {
    use ureq::tls::{RootCerts, TlsConfig};
    let url = match (kind, port) {
        (2, None) => "https://api.anthropic.com/api/oauth/usage".to_owned(),
        (3, None) => "https://opencode.ai/zen/go/v1/usage".to_owned(),
        (6, None) => "https://cli-chat-proxy.grok.com/v1/billing?format=credits".to_owned(),
        (4, Some(n)) if n > 0 => format!("http://127.0.0.1:{n}/api/v1/oauth/usage"),
        _ => return Err(PROTOCOL),
    };
    let mut config = ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(15)))
        .user_agent(concat!("canvastty/", env!("CARGO_PKG_VERSION")))
        .https_only(port.is_none());
    if port.is_some() {
        config = config.proxy(None)
    } else {
        config = config.tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
    }
    let agent = config.build().new_agent();
    let auth = Zeroizing::new(format!("Bearer {key}"));
    let mut request = agent
        .get(&url)
        .header("Accept", "application/json")
        .header("Authorization", auth.as_str());
    if kind == 2 {
        request = request.header("anthropic-beta", "oauth-2025-04-20")
    }
    if kind == 6 {
        request = request.header("x-xai-token-auth", "xai-grok-cli")
    }
    let reply = request.call().map_err(|e| match e {
        ureq::Error::Timeout(_) => TIMEOUT,
        ureq::Error::StatusCode(401 | 403) => LOGIN,
        ureq::Error::StatusCode(429) => "limitRateLimited",
        _ => "limitRefreshError",
    })?;
    if !reply.status().is_success() {
        return Err(PROTOCOL);
    }
    let mut bytes = Zeroizing::new(Vec::new());
    reply
        .into_body()
        .into_reader()
        .take(MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "limitRefreshError")?;
    if bytes.len() as u64 > MAX {
        return Err(PROTOCOL);
    }
    windows::parse(kind, &serde_json::from_slice(&bytes).map_err(|_| PROTOCOL)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codex_handshake_does_not_refresh_or_request_limits_for_an_api_profile() {
        for (state, want) in [
            (
                json!({"requiresOpenaiAuth":true,"account":{"type":"apiKey"}}),
                "limitApiProfile",
            ),
            (json!({"account":null,"requiresOpenaiAuth":true}), LOGIN),
        ] {
            let mut input = vec![];
            let replies =
                format!("{{\"id\":1,\"result\":{{}}}}\n{{\"id\":2,\"result\":{state}}}\n");
            assert_eq!(codex(&mut input, replies.as_bytes()).unwrap_err(), want);
            let input = String::from_utf8(input).unwrap();
            assert!(!input.contains("rateLimits/read"));
            assert!(input.contains("\"refreshToken\":false"));
        }
        let mut input = vec![];
        let output = r#"{"id":1,"result":{}}
{"method":"account/updated"}
{"id":2,"result":{"account":{"type":"chatgpt"},"requiresOpenaiAuth":true}}
{"id":3,"result":{"rateLimits":{"primary":{"usedPercent":72,"windowDurationMins":300,"resetsAt":1900000000}}}}
"#;
        assert_eq!(
            codex(&mut input, output.as_bytes()).unwrap()[0].percent,
            Some(72.)
        );
        assert!(
            String::from_utf8(input)
                .unwrap()
                .contains("account/rateLimits/read")
        );
        assert!(codex(Vec::new(), vec![b'x'; MAX as usize].as_slice()).is_err());
    }
    #[test]
    fn scope_and_protocol_errors_cannot_redirect_a_usage_query() {
        let fixture = b"Kimi\nLocal:  http://127.0.0.1:10007/#token=sample_value-123\n";
        assert_eq!(
            local_endpoint(fixture.as_slice(), 10007).unwrap().as_str(),
            "sample_value-123"
        );
        assert!(local_endpoint(fixture.as_slice(), 10008).is_err());
        assert!(request(2, "fixture", Some(10007)).is_err());
        let v = json!({"opencode-go":{"key":"local-only"},"claudeAiOauth":{"accessToken":"invalid\nnot-a-header"}});
        assert_eq!(session(3, &v, 0).unwrap(), "local-only");
        assert_eq!(session(2, &v, 0).unwrap_err(), LOGIN);
        assert_eq!(session(6,&json!({"test":{"key":"fixture","auth_mode":"oidc","refresh_token":"sample","expires_at":100}}),200_000).unwrap_err(),"limitSessionExpired");
    }
    #[test]
    fn kimi_uses_only_the_childs_loopback_url_and_maps_rate_limits() {
        use tiny_http::{Response, Server};
        for status in [200, 401, 429, 503] {
            let server = Server::http("127.0.0.1:0").unwrap();
            let port = server.server_addr().to_ip().unwrap().port();
            let peer =
                std::thread::spawn(move || {
                    let r = server
                        .recv_timeout(Duration::from_secs(6))
                        .unwrap()
                        .unwrap();
                    assert_eq!(r.url(), "/api/v1/oauth/usage");
                    assert!(r.headers().iter().any(|h| h.field.equiv("Authorization")
                        && h.value.as_str() == "Bearer local-only"));
                    r.respond(
                        Response::from_string(
                            r#"{"usage":{"limit":20,"used":4,"resetTime":1900000000}}"#,
                        )
                        .with_status_code(status),
                    )
                    .unwrap();
                });
            let result = request(4, "local-only", Some(port));
            peer.join().unwrap();
            match status {
                200 => assert_eq!(result.unwrap()[0].percent, Some(20.)),
                401 => assert_eq!(result.unwrap_err(), LOGIN),
                429 => assert_eq!(result.unwrap_err(), "limitRateLimited"),
                _ => assert_eq!(result.unwrap_err(), "limitRefreshError"),
            }
        }
    }
}
