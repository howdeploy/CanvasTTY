//! Tools contributed by currently trusted services, scoped to the calling agent.
use super::*;
use crate::control::bridge::Request as AgentRequest;
use sha2::{Digest, Sha256};

fn name(plugin: &str, tool: &str) -> String {
    let prefix = plugin.replace('.', "_");
    if prefix.len() + 2 + tool.len() <= 64 {
        return format!("{prefix}__{tool}");
    }
    let hash = hex::encode(Sha256::digest(plugin.as_bytes()));
    let short = &prefix[..64 - tool.len() - 11];
    format!(
        "{}-{}__{tool}",
        short.trim_end_matches(['_', '-']),
        &hash[..8]
    )
}
struct Entry<'a> {
    name: String,
    pack: &'a Pack,
    service: &'a str,
    tool: &'a Value,
}
fn eligible(p: &Pack) -> bool {
    p.enabled && p.native.is_some() && p.session_api && permission(p, "tools:agents")
}
pub(crate) fn present(packs: &[Pack]) -> bool {
    packs.iter().any(eligible)
}
fn entries<'a>(packs: &'a [Pack], caller: &Card) -> Vec<Entry<'a>> {
    if !matches!(caller.kind, 1 | 2 | 3 | 7) {
        return vec![];
    }
    let mut result = vec![];
    let mut counts = BTreeMap::<String, usize>::new();
    for p in packs.iter().filter(|p| eligible(p)) {
        let Some(plugin) = p.manifest["id"].as_str().filter(|s| s.is_ascii()) else {
            continue;
        };
        for service in p.manifest["services"].as_array().into_iter().flatten() {
            let Some(id) = service["id"].as_str().filter(|s| p.runtime.running(s)) else {
                continue;
            };
            for tool in service["tools"].as_array().into_iter().flatten() {
                if !tool["roles"]
                    .as_array()
                    .is_some_and(|roles| roles.iter().any(|r| r == caller.role()))
                {
                    continue;
                }
                let Some(n) = tool["name"].as_str().filter(|s| s.len() <= 40) else {
                    continue;
                };
                let key = name(plugin, n);
                *counts.entry(key.clone()).or_default() += 1;
                result.push(Entry {
                    name: key,
                    pack: p,
                    service: id,
                    tool,
                });
            }
        }
    }
    result.retain(|e| counts[&e.name] == 1);
    result.sort_by_key(|e| e.pack.manifest["id"].as_str().unwrap_or_default());
    result
}
pub(crate) fn catalog(packs: &[Pack], caller: &Card) -> Value {
    let mut room = 84 * 1024usize;
    Value::Array(entries(packs,caller).into_iter().filter_map(|e|{
        let description=format!("{} (CanvasTTY plugin \"{}\")",e.tool["description"].as_str()?,e.pack.name);
        let value=json!({"name":e.name,"description":description,"inputSchema":e.tool["inputSchema"]});
        room=room.checked_sub(value.to_string().len()+1)?;
        Some(value)
    }).collect())
}
fn check(schema: &Value, input: &Value) -> Result<(), String> {
    let args = input
        .as_object()
        .ok_or("Tool arguments must be an object.")?;
    for key in schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !args.contains_key(key) {
            return Err(format!("Missing required argument: {key}."));
        }
    }
    for (k, v) in args {
        let Some(property) = schema["properties"].get(k) else {
            if schema["additionalProperties"] == false {
                return Err(format!("Unexpected argument: {k}."));
            }
            continue;
        };
        let Some(ty) = property["type"].as_str() else {
            continue;
        };
        if !match ty {
            "number" => v.is_number(),
            "integer" => v.as_f64().is_some_and(|n| n.fract() == 0.),
            "boolean" => v.is_boolean(),
            "string" => v.is_string(),
            "array" => v.is_array(),
            "object" => v.is_object(),
            "null" => v.is_null(),
            _ => true,
        } {
            return Err(format!(
                "{k} must be {} {ty}.",
                if ty == "integer" { "an" } else { "a" }
            ));
        }
    }
    Ok(())
}
fn bound(s: &str) -> String {
    let text = redact::masked_tail(s, s.len());
    let mut room = 32768;
    let mut bytes = 2;
    let mut out = String::new();
    for ch in text.chars() {
        let encoded = match ch {
            '\n' | '\t' | '\\' | '"' => 2,
            _ => ch.len_utf8(),
        };
        if ch.len_utf16() > room || bytes + encoded > 96 * 1024 {
            out.push_str("\n[cut: the plugin answer was too long]");
            break;
        }
        bytes += encoded;
        room -= ch.len_utf16();
        out.push(ch)
    }
    out
}
fn start(packs: &[Pack], caller: &Card, args: &Value) -> Result<Ticket, String> {
    let key = args["tool"].as_str().ok_or(REFUSED)?;
    let e = entries(packs, caller)
        .into_iter()
        .find(|e| e.name == key)
        .ok_or(REFUSED)?;
    check(&e.tool["inputSchema"], &args["input"])?;
    let params = json!({"tool":e.tool["name"],"callerSessionId":caller.id.to_string(),"caller":sessions::summary(caller),"input":args["input"]});
    e.pack
        .runtime
        .request(
            e.service,
            "canvastty.tools.call",
            &params,
            Duration::from_secs(15),
        )
        .map_err(String::from)
}
pub(crate) fn dispatch(packs: &[Pack], caller: &Card, request: AgentRequest) {
    match start(packs, caller, &request.args) {
        Err(e) => request.answer(Err(e)),
        Ok(ticket) => {
            // Wait off the UI thread: the frame pump must still process service replies.
            std::thread::spawn(move || {
                let answer = ticket
                    .recv_timeout(Duration::from_secs(15))
                    .unwrap_or_else(|_| Err("The plugin tool did not answer in time.".into()));
                let result = match answer {
                    Err(msg) => Err(bound(&msg)),
                    Ok(v) => {
                        let value = v.get("content").unwrap_or(&v);
                        let content = match value.as_str() {
                            Some(s) => bound(s),
                            None => bound(&value.to_string()),
                        };
                        if v["isError"] == true {
                            Err(content)
                        } else {
                            Ok(Value::String(content))
                        }
                    }
                };
                request.answer(result)
            });
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_uses_original_names_and_checks_top_level_schema() {
        assert_eq!(name("com.a.demo", "do_it"), "com_a_demo__do_it");
        let id = "a".repeat(75);
        assert_eq!(name(&id, "x").len(), 64);
        assert_ne!(name(&id, "x"), name(&(id + "a"), "x"));
        let schema = json!({"required":["size"],"properties":{"size":{"type":"integer"}},"additionalProperties":false});
        assert!(check(&schema, &json!({"size":2})).is_ok());
        for bad in [
            json!(null),
            json!({}),
            json!({"size":2.5}),
            json!({"size":1,"extra":true}),
        ] {
            assert!(check(&schema, &bad).is_err())
        }
    }
    #[test]
    fn redacts_before_cutting_non_bmp_text() {
        let text = bound(&format!(
            "api_key=never_export_this_value\n{}",
            "🐈".repeat(19000)
        ));
        assert!(!text.contains("never_export_this_value"));
        assert!(text.ends_with("[cut: the plugin answer was too long]"));
        assert!(text.chars().count() < 16500);
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires v2.2.2 collect-demo, Git and Node.js"]
fn original_collect_demo_with_session_events_badge_and_roles() {
    let mut pack = crate::plugins::example(
        "collect-demo",
        "6614ef2aec8fdee5272bea8140298d17209c0723d8440bd5526ee6b83e66eb52",
    );
    pack.session_api = true;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("project");
    let profile = tmp.path().join("profile.json");
    std::fs::create_dir(&repo).unwrap();
    let file = repo.join("fixture.txt");
    std::fs::write(&file, "original\n").unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["add", "fixture.txt"],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "fixture",
        ],
    ] {
        assert!(
            std::process::Command::new("git")
                .current_dir(&repo)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", tmp.path().join("empty-config"))
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    std::fs::write(file, "changed\n").unwrap();
    let ctx = Context::default();
    let mut w = Workspace::default();
    let caller = w.add(NOTE, &ctx).unwrap();
    w.cards[0].kind = 1;
    w.cards[0].dir = repo.clone();
    w.plugins.push(pack);
    let pump = |w: &Workspace| {
        let p = &w.plugins[0];
        p.runtime
            .tick(&ctx, p, &profile, w, &Default::default())
            .unwrap();
        std::thread::sleep(Duration::from_millis(10));
    };
    let wait = |w: &Workspace, ticket: Ticket| {
        let end = Instant::now() + Duration::from_secs(6);
        loop {
            pump(w);
            if let Ok(answer) = ticket.try_recv() {
                break answer.unwrap();
            }
            assert!(Instant::now() < end, "collect-demo did not reply");
        }
    };
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        pump(&w);
        if w.plugins[0].runtime.services.borrow()["collect"]
            .subscription
            .is_some()
        {
            break;
        }
        assert!(Instant::now() < end, "did not subscribe");
    }
    let child = w.add(NOTE, &ctx).unwrap();
    w.cards[1].kind = 2;
    w.cards[1].restart.parent = Some(caller);
    w.cards[1].dir = repo;
    pump(&w);
    assert_eq!(catalog(&w.plugins, &w.cards[0]), json!([]));
    w.cards[0].options.orchestrator = true;
    assert_eq!(
        catalog(&w.plugins, &w.cards[0])[0]["name"],
        "collect-demo__diffstat"
    );
    let call = |i: &Value| {
        start(
            &w.plugins,
            &w.cards[0],
            &json!({"tool":"collect-demo__diffstat","input":i}),
        )
    };
    assert!(call(&json!({"extra":1})).is_err());
    let data = wait(&w, call(&json!({"sessionId":child.to_string()})).unwrap());
    assert!(
        data["content"].as_str().unwrap().contains("fixture.txt"),
        "{data}"
    );
    let other = wait(&w, call(&json!({"sessionId":"foreign"})).unwrap());
    assert_eq!(other["isError"], true);
    let reply=wait(&w,w.plugins[0].runtime.request("collect","canvastty.cards.invoke",&json!({
        "session":sessions::summary(&w.cards[1]),"actionId":"show-changes","sessionId":child.to_string()
    }),Duration::from_secs(5)).unwrap());
    assert_eq!(reply["tone"], "info");
    assert!(w.plugins[0].runtime.badges.borrow().contains_key(&child));
    w.plugins[0].runtime.stop();
    assert_eq!(catalog(&w.plugins, &w.cards[0]), json!([]));
}
