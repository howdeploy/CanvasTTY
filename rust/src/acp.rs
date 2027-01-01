//! An ACP v1 terminal frontend. All approvals are explicit choices in the card.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

const MAX: usize = 512 * 1024;
#[derive(Serialize, Deserialize)]
pub struct Recipe {
    pub kind: usize,
    pub path: PathBuf,
    pub profile: String,
    pub model: String,
    pub effort: String,
    pub resume: Option<String>,
    #[serde(default)]
    pub browser: bool,
    #[serde(default)]
    pub orchestrator: bool,
    #[serde(default)]
    pub initial: Option<String>,
}
impl Recipe {
    fn cli(&self) -> Result<Vec<String>, String> {
        if !self.path.is_absolute()
            || !self.path.is_file()
            || !matches!(self.kind, 4 | 6)
            || self
                .resume
                .as_deref()
                .is_some_and(|s| crate::history::resume_args(self.kind, s).is_none())
        {
            return Err("Некорректный запуск ACP".into());
        }
        let args = crate::agents::Launch::acp_options(&self.profile, &self.model, &self.effort)
            .args(self.kind)?;
        if self.kind == 4 {
            return Ok(vec!["acp".into()]);
        }
        Ok(std::iter::once("--no-auto-update".into())
            .chain(args)
            .chain(["agent".into(), "stdio".into()])
            .collect())
    }
    fn name(&self) -> &'static str {
        if self.kind == 4 { "Kimi" } else { "Grok" }
    }
}
enum Msg {
    Rpc(Value),
    Input(String),
    Closed,
}
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn lines(reader: impl Read, mut emit: impl FnMut(String) -> bool) {
    let mut reader = BufReader::new(reader);
    let mut line = vec![];
    loop {
        line.clear();
        match reader
            .by_ref()
            .take((MAX + 1) as u64)
            .read_until(b'\n', &mut line)
        {
            Ok(n) if n > 0 && n <= MAX => {
                let Ok(s) = std::str::from_utf8(&line) else {
                    break;
                };
                if !emit(s.trim_end_matches(['\r', '\n']).to_owned()) {
                    break;
                }
            }
            _ => break,
        }
    }
}
fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n'))
        .collect()
}
fn rpc(out: &mut impl Write, msg: &Value) -> Result<(), String> {
    writeln!(out, "{msg}")
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())
}
fn approval(v: &Value, id: &str) -> Result<(), String> {
    if v["params"]["sessionId"] != id
        || v["id"].is_null()
        || !v["params"]["toolCall"].is_object()
        || !v["params"]["options"].as_array().is_some_and(|options| {
            (1..=16).contains(&options.len())
                && options.iter().all(|o| {
                    o["optionId"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && s.len() < 256)
                        && o["name"].is_string()
                })
        })
        || v.to_string().len() > 65_536
    {
        return Err("Некорректный запрос разрешения ACP".into());
    }
    Ok(())
}
fn answer(request: &Value, line: &str) -> Option<Value> {
    let option = request["params"]["options"]
        .as_array()?
        .get(line.trim().parse::<usize>().ok()?.checked_sub(1)?)?;
    Some(
        json!({"jsonrpc":"2.0","id":request["id"],"result":{"outcome":{"outcome":"selected","optionId":option["optionId"]}}}),
    )
}
fn prompt(text: &str) {
    print!("\n{text} > ");
    let _ = io::stdout().flush();
}
struct Client<W> {
    tx: W,
    rx: mpsc::Receiver<Msg>,
    id: u64,
    session: String,
}
impl<W: Write> Client<W> {
    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.id += 1;
        rpc(
            &mut self.tx,
            &json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}),
        )?;
        let mut pending = None;
        let start = std::time::Instant::now();
        loop {
            let msg = if method == "session/prompt" {
                self.rx.recv().map_err(|_| "Канал ACP закрыт")?
            } else {
                self.rx
                    .recv_timeout(Duration::from_secs(30).saturating_sub(start.elapsed()))
                    .map_err(|_| "Тайм-аут ACP")?
            };
            match msg {
                Msg::Closed => return Err("Канал ACP закрыт".into()),
                Msg::Input(line) => {
                    if line == "/cancel" || line == "\x03" {
                        if let Some(req) = pending.take() {
                            self.cancel_request(&req)?;
                        }
                        rpc(
                            &mut self.tx,
                            &json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":self.session}}),
                        )?;
                    } else if let Some(req) = pending.as_ref() {
                        if let Some(reply) = answer(req, &line) {
                            rpc(&mut self.tx, &reply)?;
                            pending = None;
                        } else {
                            prompt("Permission")
                        }
                    } else {
                        println!("Дождитесь ответа. Для отмены используйте /cancel.")
                    }
                }
                Msg::Rpc(v) => {
                    if v["jsonrpc"] != "2.0" {
                        return Err("Ожидался JSON-RPC 2.0".into());
                    }
                    match v["method"].as_str() {
                        Some("session/request_permission") => {
                            approval(&v, &self.session)?;
                            if pending.is_some() || method != "session/prompt" {
                                self.cancel_request(&v)?;
                                continue;
                            }
                            let call = &v["params"]["toolCall"];
                            println!(
                                "\n{}",
                                clean(&serde_json::to_string_pretty(call).unwrap_or_default())
                            );
                            for (i, choice) in v["params"]["options"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .enumerate()
                            {
                                println!(
                                    "{}. {} [{}]",
                                    i + 1,
                                    clean(choice["name"].as_str().unwrap_or_default()),
                                    clean(choice["kind"].as_str().unwrap_or_default())
                                );
                            }
                            prompt("Permission");
                            pending = Some(v);
                        }
                        Some("session/update") if v["params"]["sessionId"] == self.session => {
                            let u = &v["params"]["update"];
                            if u["sessionUpdate"] == "agent_message_chunk"
                                && u["content"]["type"] == "text"
                            {
                                print!(
                                    "{}",
                                    clean(u["content"]["text"].as_str().unwrap_or_default())
                                );
                            } else if u["sessionUpdate"] == "tool_call" {
                                println!("\n{}", clean(u["title"].as_str().unwrap_or_default()));
                            }
                            let _ = io::stdout().flush();
                        }
                        Some(_) if !v["id"].is_null() => rpc(
                            &mut self.tx,
                            &json!({"jsonrpc":"2.0","id":v["id"],"error":{"code":-32601,"message":"Method not found"}}),
                        )?,
                        None if v["id"] == self.id => {
                            if let Some(req) = pending.take() {
                                self.cancel_request(&req)?;
                            }
                            if let Some(error) = v.get("error") {
                                return Err(clean(
                                    error["message"].as_str().unwrap_or("Ошибка ACP"),
                                ));
                            }
                            return v
                                .get("result")
                                .cloned()
                                .ok_or_else(|| "Нет результата ACP".into());
                        }
                        _ => (),
                    }
                }
            }
        }
    }
    fn cancel_request(&mut self, req: &Value) -> Result<(), String> {
        rpc(
            &mut self.tx,
            &json!({"jsonrpc":"2.0","id":req["id"],"result":{"outcome":{"outcome":"cancelled"}}}),
        )
    }
    fn init(&mut self, r: &Recipe) -> Result<(), String> {
        let hello=self.request("initialize",json!({"protocolVersion":1,"clientCapabilities":{},"clientInfo":{"name":"canvastty","version":env!("CARGO_PKG_VERSION")}}))?;
        if hello["protocolVersion"] != 1 {
            return Err("Нужен ACP v1".into());
        }
        if let Some(methods) = hello["authMethods"].as_array().filter(|a| !a.is_empty()) {
            let has = |id: &str| methods.iter().any(|m| m["id"] == id);
            let method = if r.kind == 4 && has("login") {
                "login"
            } else if r.kind == 6
                && std::env::var_os("XAI_API_KEY").is_some_and(|v| !v.is_empty())
                && has("xai.api_key")
            {
                "xai.api_key"
            } else if r.kind == 6 && has("cached_token") {
                "cached_token"
            } else {
                return Err("Войдите в аккаунт через CLI".into());
            };
            self.request(
                "authenticate",
                json!({"methodId":method,"_meta":{"headless":true}}),
            )?;
        }
        let servers = if r.kind == 4 && (r.orchestrator || r.browser) {
            crate::control::bridge::acp_servers(r.browser, r.orchestrator)?
        } else {
            vec![]
        };
        let mut opts =
            json!({"cwd":std::env::current_dir().map_err(|e|e.to_string())?,"mcpServers":servers});
        if r.kind == 6 {
            opts["_meta"] = json!({"x.ai/restore_code":false});
        }
        let method = if let Some(id) = &r.resume {
            opts["sessionId"] = json!(id);
            "session/load"
        } else {
            "session/new"
        };
        let ready = self.request(method, opts)?;
        self.session = ready["sessionId"]
            .as_str()
            .or(r.resume.as_deref())
            .filter(|s| crate::history::resume_args(r.kind, s).is_some())
            .ok_or("Неверная сессия ACP")?
            .to_owned();
        if r.kind == 4 || r.profile == "plan" {
            let mode = if r.profile == "plan" {
                "plan"
            } else {
                "default"
            };
            self.request(
                "session/set_mode",
                json!({"sessionId":self.session,"modeId":mode}),
            )?;
        }
        if !r.model.is_empty() {
            self.request(
                "session/set_model",
                json!({"sessionId":self.session,"modelId":r.model}),
            )?;
        }
        if !r.effort.is_empty() {
            self.request("session/set_config_option",json!({"sessionId":self.session,"configId":if r.kind==4{"thinking"}else{"reasoning_effort"},"value":r.effort}))?;
        }
        Ok(())
    }
}
pub fn run(data: &str) -> Result<(), String> {
    if data.len() > 32768 {
        return Err("Слишком большой запуск ACP".into());
    }
    let mut r: Recipe = serde_json::from_str(data).map_err(|_| "Некорректный запуск ACP")?;
    let args = r.cli()?;
    if let Some(text) = &mut r.initial
        && text.contains("\r\n")
    {
        *text = text.replace("\r\n", "\n");
    }
    if r.initial.as_ref().is_some_and(|text| {
        text.len() > 16384
            || text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    }) {
        return Err("Недопустимое поручение ACP".into());
    }
    println!("{} · CanvasTTY ACP", r.name());
    let mut cmd = crate::cli::child(&r.path, &args).map_err(|e| e.to_string())?;
    let mut child = Process(
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?,
    );
    let (send, rx) = mpsc::sync_channel(32);
    let mut cli = Client {
        tx: child.0.stdin.take().unwrap(),
        rx,
        id: 0,
        session: String::new(),
    };
    let pipe = child.0.stdout.take().unwrap();
    let errors = child.0.stderr.take().unwrap();
    let tx = send.clone();
    thread::spawn(move || {
        lines(pipe, |line| {
            line.is_empty()
                || serde_json::from_str(&line).is_ok_and(|v| tx.send(Msg::Rpc(v)).is_ok())
        });
        let _ = tx.send(Msg::Closed);
    });
    thread::spawn(move || {
        lines(errors, |s| {
            eprintln!("{}", clean(&s));
            true
        })
    });
    cli.init(&r)?;
    println!("Session: {}", cli.session);
    if let Some(text) = &r.initial {
        send.try_send(Msg::Input(text.clone()))
            .map_err(|_| "Канал ACP занят")?;
    }
    thread::spawn(move || {
        lines(io::stdin().lock(), |s| send.send(Msg::Input(s)).is_ok());
        let _ = send.send(Msg::Closed);
    });
    prompt(r.name());
    while let Ok(msg) = cli.rx.recv() {
        match msg {
            Msg::Closed => break,
            Msg::Rpc(v) => {
                if v["method"] == "session/request_permission" {
                    cli.cancel_request(&v)?;
                }
            }
            Msg::Input(line) => {
                if matches!(line.trim(), "/exit" | "/quit") {
                    break;
                }
                if !line.trim().is_empty() {
                    match cli.request(
                        "session/prompt",
                        json!({"sessionId":cli.session,"prompt":[{"type":"text","text":line}]}),
                    ) {
                        Ok(result) if result["stopReason"].is_string() => (),
                        Ok(_) => println!("Некорректный ответ ACP"),
                        Err(e) => return Err(e),
                    }
                }
                prompt(r.name());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "12345678-1111-2222-aaaa-123456789012";
    fn msg(n: usize, v: Value) -> Msg {
        Msg::Rpc(json!({"jsonrpc":"2.0","id":n,"result":v}))
    }
    #[test]
    fn session_init_and_permission_are_scoped() {
        let (tx, rx) = mpsc::channel();
        let mut cli = Client {
            tx: vec![],
            rx,
            id: 0,
            session: String::new(),
        };
        for m in [
            msg(1, json!({"protocolVersion":1})),
            msg(2, json!({"sessionId":ID})),
            msg(3, json!({})),
        ] {
            tx.send(m).unwrap()
        }
        let r = Recipe {
            kind: 4,
            path: std::env::current_exe().unwrap(),
            model: String::new(),
            effort: String::new(),
            profile: "plan".into(),
            resume: Some(ID.into()),
            browser: false,
            orchestrator: false,
            initial: None,
        };
        assert_eq!(r.cli().unwrap(), ["acp"]);
        cli.init(&r).unwrap();
        assert_eq!(cli.session, ID);
        let permission = json!({"jsonrpc":"2.0","id":123,"method":"session/request_permission","params":{"sessionId":ID,"toolCall":{"title":"Test"},"options":[{"name":"Reject","optionId":"reject"}]}});
        assert!(approval(&permission, "wrong").is_err());
        assert!(answer(&permission, "2").is_none());
        tx.send(Msg::Rpc(permission)).unwrap();
        tx.send(Msg::Input("1".into())).unwrap();
        tx.send(msg(4, json!({"stopReason":"end_turn"}))).unwrap();
        cli.request("session/prompt", json!({})).unwrap();
        let wire = String::from_utf8(cli.tx).unwrap();
        for s in [
            "session/load",
            "session/set_mode",
            "session/prompt",
            "reject",
        ] {
            assert!(wire.contains(s));
        }
        assert!(!wire.contains("allow"));
        assert!(!clean("\x1bHello").contains('\x1b'));
    }
}
