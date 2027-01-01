use std::io::{self, BufRead, Write};
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let verb = args.first().map(String::as_str);
    if matches!(verb, None | Some("resume" | "--resume")) {
        if verb != Some("--resume") {
            let home = std::path::PathBuf::from(std::env::var_os("CODEX_HOME").unwrap());
            assert_eq!(
                home.canonicalize().unwrap(),
                std::env::current_dir().unwrap().canonicalize().unwrap()
            );
        }
        println!("CLI [{}]", args.join(" "));
        return;
    }
    if args.iter().any(|arg| {
        matches!(arg.as_str(), "--dangerously-bypass-approvals-and-sandbox" | "--dangerously-skip-permissions")
    }) {
        println!("CANVASTTY_TEST_MANUAL_LAUNCH");
        return;
    }
    if args == ["--list-models", "--json"] {
        println!(r#"[{{"id":"synthetic","name":"Fixture","is_downloaded":true}}]"#);
        return;
    }
    if args.first().map(String::as_str) == Some("--transcribe-file") {
        assert_eq!(args[2..], ["--model", "synthetic", "--json"]);
        assert_eq!(std::env::var("HF_HUB_OFFLINE").unwrap(), "1");
        let wav = std::fs::read(&args[1]).unwrap();
        assert_eq!(wav.len(), 6444);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[36..40], b"data");
        if wav[44] == 22 {
            std::thread::sleep(std::time::Duration::from_secs(15));
        }
        println!(r#"{{"text":"  Тест — 你好  "}}"#);
        return;
    }
    if quota_fixture(&args) {
        return;
    }
    assert!(args == ["acp"] || args == ["--no-auto-update", "agent", "stdio"]);
    let mut input = io::stdin().lock().lines();
    let mut send = |method: &str, id: u32, result: &str| {
        let request = input.next().unwrap().unwrap();
        assert!(
            request.contains(&format!("\"method\":\"{method}\""))
                && request.contains(&format!("\"id\":{id}"))
        );
        println!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{result}}}");
        io::stdout().flush().unwrap();
    };
    send("initialize", 1, r#"{"protocolVersion":1}"#);
    send(
        "session/new",
        2,
        r#"{"sessionId":"12345678-1111-2222-aaaa-123456789012"}"#,
    );
    let is_kimi = args[0] == "acp";
    if is_kimi {
        send("session/set_mode", 3, "{}")
    }
    let line = input.next().unwrap().unwrap();
    assert!(line.contains("local-probe") && line.contains("session/prompt"));
    println!(
        r#"{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"12345678-1111-2222-aaaa-123456789012","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"local-response\n"}}}}}}}}"#
    );
    println!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"stopReason\":\"end_turn\"}}}}",
        if is_kimi { 4 } else { 3 }
    );
    io::stdout().flush().unwrap();
    let _ = input.next();
}

fn quota_fixture(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        Some("app-server") => {
            assert_eq!(args, ["app-server", "--listen", "stdio://"]);
            for line in io::stdin().lock().lines() {
                let line = line.unwrap();
                if line.contains("\"initialize\"") {
                    println!(r#"{{"id":1,"result":{{}}}}"#)
                } else if line.contains("\"initialized\"") {
                    continue;
                } else if line.contains("account/read") {
                    assert!(line.contains("\"refreshToken\":false"));
                    println!(
                        r#"{{"id":2,"result":{{"requiresOpenaiAuth":true,"account":{{"type":"chatgpt"}}}}}}"#
                    );
                } else {
                    assert!(line.contains("account/rateLimits/read"));
                    println!(
                        r#"{{"id":3,"result":{{"rateLimits":{{"secondary":{{"windowDurationMins":10080,"usedPercent":35,"resetsAt":1900000000}}}}}}}}"#
                    );
                    break;
                }
                io::stdout().flush().unwrap()
            }
        }
        Some("--help") => println!("  usage   Show current limits"),
        Some("usage") => {
            println!("Gemini Models  Weekly limit remaining   65%  2030-04-04 10:30:45")
        }
        Some("web") => {
            let port = args[3].parse::<u16>().unwrap();
            let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
            println!("Local:  http://127.0.0.1:{port}/#token=local-qa");
            io::stdout().flush().unwrap();
            let mut socket = listener.accept().unwrap().0;
            let mut auth = false;
            for line in io::BufReader::new(&socket).lines() {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                if line.eq_ignore_ascii_case("Authorization: Bearer local-qa") {
                    auth = true
                }
            }
            assert!(auth);
            let data = r#"{"usage":{"limit":1000,"used":350,"resetTime":1900000000}}"#;
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n{data}",data.len()).unwrap();
        }
        Some("--hold") => {
            let me = std::env::current_exe().unwrap();
            let mut child = std::process::Command::new(me)
                .arg("--sleeper")
                .spawn()
                .unwrap();
            let _ = child.wait();
        }
        Some("--sleeper") => {
            println!("ready");
            io::stdout().flush().unwrap();
            std::thread::sleep(std::time::Duration::from_secs(30));
        }
        _ => return false,
    }
    true
}
