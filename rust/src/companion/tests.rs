use super::*;
#[test]
fn pairing_boundaries() {
    assert!(valid_origin(LOCAL));
    assert!(valid_origin("https://mac.example.ts.net"));
    for value in [
        "https://mac.example.ts.net/",
        "https://-mac.example.ts.net",
        "https://mac.extra.example.ts.net",
        "https://mac..ts.net",
        "https://example.com",
        "http://0.0.0.0:3481",
        "https://user@mac.example.ts.net",
        "http://mac.example.ts.net",
    ] {
        assert!(!valid_origin(value))
    }

    assert!(Host::start(&Context::default(), LOCAL, "0.0.0.0:0".parse().unwrap()).is_err())
}
#[test]
fn route_changes_preserve_custom_address_without_starting_a_server() {
    let mut companion = Companion {
        origin: "https://mac.example.ts.net".into(),
        ..Default::default()
    };
    companion.open_route(Route::Tailscale);
    assert_eq!(companion.endpoint(), "https://mac.example.ts.net");
    companion.open_route(Route::Usb);
    assert_eq!(companion.endpoint(), LOCAL);
    companion.open_route(Route::Tailscale);
    assert_eq!(companion.endpoint(), "https://mac.example.ts.net");
    assert!(!companion.live());
}

fn fixture(ctx: &Context, w: &mut Workspace, name: &str) -> u64 {
    use crate::session::{Session, tty};
    let id = w.add(NOTE, ctx).unwrap();
    let c = w.cards.last_mut().unwrap();
    c.name = name.into();
    c.kind = 0;
    #[cfg(windows)]
    let shell = tty::Shell::new(
        "cmd.exe".into(),
        vec![
            "/D".into(),
            "/Q".into(),
            "/K".into(),
            "echo CT_READY".into(),
        ],
    );
    #[cfg(unix)]
    let shell = tty::Shell::new("/bin/sh".into(), vec![]);
    c.session = Some(
        Session::start(
            ctx,
            tty::Options {
                shell: Some(shell),
                ..Default::default()
            },
            screen::size(c.rect(), 14.),
            64,
        )
        .unwrap(),
    );
    #[cfg(windows)]
    {
        // Let ConPTY finish attaching before acquiring a history or dropping this fixture.
        let session = c.session.as_ref().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !session.visible_text(1024).contains("CT_READY") {
            assert!(!session.closed() && std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    id
}

#[test]
fn session_replacement_and_revocation_discard_grants_and_streams() {
    let ctx = Context::default();
    let mut w = Workspace::default();
    let first = fixture(&ctx, &mut w, "AAA");
    let second = fixture(&ctx, &mut w, "BBB");
    let mut grants = Grants::default();
    grants.select(&w.cards[0], true);
    grants.sync(&w, true);
    let log = Arc::downgrade(&w.cards[0].session.as_ref().unwrap().share_output());
    assert_eq!(log.strong_count(), 1);
    let mut changed = false;
    let command = |kind: &str, id: u64| json!({"type":kind,"sessionId":id.to_string()});
    let mut call = |g: &mut Grants, v| g.dispatch(&v, &mut w, &ctx, &[], &mut changed);
    assert_eq!(
        call(&mut grants, command("session.read", second)).unwrap_err(),
        "not-shared"
    );
    for event in [
        json!({"type":"session.key","key":"enter","sessionId":first.to_string()}),
        json!({"type":"session.input","text":"test","sessionId":first.to_string()}),
        json!({"type":"session.rename","title":"bad","sessionId":first.to_string()}),
        command("session.close", first),
        json!({"type":"session.create","provider":"terminal"}),
    ] {
        assert_eq!(call(&mut grants, event).unwrap_err(), DENIED)
    }
    grants.input = true;
    grants.create = true;
    for event in [
        json!({"type":"session.key","key":"other","sessionId":first.to_string()}),
        json!({"type":"session.input","text":"\u{1b}[A","sessionId":first.to_string()}),
        json!({"type":"session.input","text":"😃".repeat(4001),"sessionId":first.to_string()}),
        json!({"type":"session.output","cursor":-1,"sessionId":first.to_string()}),
        json!({"type":"session.rename","title":" \n ","sessionId":first.to_string()}),
        json!({"type":"session.create","provider":"terminal","cwd":"."}),
        json!({"type":"sessions.list","other":1}),
        json!({"type":"browser.open","sessionId":first.to_string()}),
        json!({"type":"limits.read"}),
    ] {
        assert!(call(&mut grants, event).is_err())
    }
    assert!(!changed);
    let (left, right) = w.cards.split_at_mut(1);
    std::mem::swap(&mut left[0].session, &mut right[0].session);
    grants.sync(&w, true);
    assert_eq!(log.strong_count(), 0);
    assert!(
        grants
            .dispatch(
                &command("session.read", first),
                &mut w,
                &ctx,
                &[],
                &mut changed
            )
            .is_err()
    );
    grants.select(&w.cards[1], true);
    grants.sync(&w, true);
    let log = Arc::downgrade(&w.cards[1].session.as_ref().unwrap().share_output());
    grants.select(&w.cards[1], false);
    assert_eq!(log.strong_count(), 0);
    assert_eq!(w.cards.len(), 2);
}

#[test]
fn host_checks_origin_legacy_endpoint_and_assets() {
    let h = Host::start(&Context::default(), LOCAL, ([127, 0, 0, 1], 0).into()).unwrap();
    let raw = |method: &str, path: &str, host: &str, origin: &str| {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(h.origin.trim_start_matches("http://")).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
        write!(s,"{method} {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").unwrap();
        let mut bytes = vec![];
        s.read_to_end(&mut bytes).unwrap();
        let cut = bytes.windows(4).position(|p| p == b"\r\n\r\n").unwrap();
        let headers = String::from_utf8_lossy(&bytes[..cut]).to_lowercase();
        if path.ends_with(".wasm") && headers.starts_with("http/1.1 200") {
            let mut b = [0; 4];
            flate2::read::GzDecoder::new(&bytes[cut + 4..])
                .read_exact(&mut b)
                .unwrap();
            assert_eq!(&b, b"\0asm");
        }
        headers
    };
    let host = h.origin.trim_start_matches("http://");
    for path in [
        "/mobile",
        "/mobile/",
        "/mobile/app.js",
        "/mobile/app_bg.wasm",
        "/mobile/style.css",
    ] {
        let headers = raw("GET", path, host, &h.origin);
        assert!(headers.starts_with("http/1.1 200"));
        assert!(
            headers.contains("frame-ancestors 'none'")
                && !headers.contains("access-control-allow-origin")
        );
    }
    assert!(raw("GET", "/mobile/", "wrong.invalid", &h.origin).starts_with("http/1.1 403"));
    assert!(
        raw("POST", "/g2/pair-start", host, "https://invalid.example").starts_with("http/1.1 403")
    );
    for path in [
        "/mobile/pair",
        "/mobile/send",
        "/g2/api/mobile",
        "/g2/api/terminal",
        "/g2/api/pair",
    ] {
        assert!(raw("POST", path, host, &h.origin).starts_with("http/1.1 403"));
    }
}

#[test]
#[ignore = "needs the original mobile client and Node, loopback only"]
fn original_mobile_client() {
    use std::{
        io::Write,
        process::{Command, Stdio},
        thread,
    };
    let assets = PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap());
    let runtime = std::env::var_os("CANVASTTY_DUO_TEST_RUNTIME")
        .map(PathBuf::from)
        .unwrap_or_else(|| assets.parent().unwrap().to_path_buf());
    let ctx = Context::default();
    let mut w = Workspace::default();
    let alpha = fixture(&ctx, &mut w, "A");
    fixture(&ctx, &mut w, "B");
    let private = fixture(&ctx, &mut w, "not shared");
    let mut h = Host::start(&ctx, LOCAL, ([127, 0, 0, 1], 0).into()).unwrap();
    let mut grants = Grants::default();
    grants.select(&w.cards[0], true);
    grants.select(&w.cards[1], true);
    grants.input = true;
    grants.close = true;
    let mut child=Command::new("node").current_dir(runtime).stdin(Stdio::piped()).stdout(Stdio::piped())
        .args(["--input-type=module","-e",r#"
import {readFileSync} from "node:fs";
import assert from "node:assert/strict";
const {base,code,alpha,privateId}=JSON.parse(readFileSync(0,"utf8"));
const mobile=process.env.CANVASTTY_DUO_TEST_RUNTIME ? (await import("./mobile.cjs")).default : await import("./integrations/mobile/src/client.ts");
const kv=new Map();
globalThis.isSecureContext=true; globalThis.location=new URL(base);
Object.defineProperty(globalThis,"localStorage",{value:{getItem:k=>kv.get(k)||null,setItem:(k,v)=>kv.set(k,v),removeItem:k=>kv.delete(k)},configurable:true});
const native=globalThis.fetch;
globalThis.fetch=(url,options)=>{assert.equal(new URL(url).origin,base);return native(url,{...options,headers:{...options.headers,Origin:base}})};
const client=await mobile.startPairing(base,code,AbortSignal.timeout(60000));
assert.equal(mobile.loadSaved().state,"pending");
const overview={type:"sessions.overview"};
await assert.rejects(client.action(overview));
assert.equal(await client.approval(),"pending");
console.log("pending-confirmed");
while((await client.approval())==="pending")await new Promise(r=>setTimeout(r,60));
const c=mobile.markApproved(client);
assert.equal(mobile.loadSaved().state,"approved");
const list=await c.action(overview);
assert.deepEqual(list.sessions.map(s=>s.title),["A","B"]);
assert.equal(list.permissions.allowInput,true);
assert.equal(list.permissions.allowCreate,false);
for(const a of [{type:"session.read",sessionId:privateId},{type:"browser.open",sessionId:alpha},{type:"session.create",provider:"terminal"}])
    await assert.rejects(c.action(a));
await assert.rejects(c.raw("/g2/api/home"));
await assert.rejects(c.raw("/g2/api/terminal?id="+alpha));
const input=process.platform==="win32"?"echo PHONE_%OS%":"echo PHONE_'Unix'";
const expect=process.platform==="win32"?"PHONE_Windows_NT":"PHONE_Unix";
const event={type:"session.input",sessionId:alpha,text:input};
assert.equal((await c.action(event)).delivered,true);
for(let i=0;i<=200;i++){
    const view=await c.action({type:"session.read",sessionId:alpha});
    if(view.body.includes(expect))break;
    if(i===200)throw Error("Missing PTY output");
    await new Promise(r=>setTimeout(r,40));
}
const out=await c.action({type:"session.output",sessionId:alpha,cursor:null});
assert(out.data.includes(expect));
assert(out.offset>0 && out.cols>1 && out.rows>1);
const rename=await c.action({type:"session.rename",sessionId:alpha,title:"  Test   你好  "});
assert.equal(rename.title,"Test 你好");
const closed=await c.action({type:"session.close",sessionId:list.sessions[1].id});
assert(closed.closed);
assert.equal((await c.action(overview)).sessions.length,1);
await assert.rejects(c.action({type:"session.read",sessionId:list.sessions[1].id}));
mobile.forgetPairing();
assert.equal(mobile.loadSaved(),null);
"#]).spawn().unwrap();
    writeln!(child.stdin.take().unwrap(),"{}",json!({"base":h.origin,"code":h.state.pairing.pin.as_str(),"alpha":alpha.to_string(),"privateId":private.to_string()})).unwrap();
    let deadline = Instant::now() + Duration::from_secs(110);
    let output = child.stdout.take().unwrap();
    let (pending, ready) = std::sync::mpsc::sync_channel(1);
    thread::spawn(move || {
        use std::io::BufRead;
        let first = std::io::BufReader::new(output).lines().next();
        if matches!(first,Some(Ok(line)) if line=="pending-confirmed") {
            let _ = pending.send(());
        }
    });
    let mut changed = false;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("Original web companion client timeout");
        }
        grants.sync(&w, h.state.approved);
        changed |= h.poll(&ctx, &mut w, &[], &mut grants);
        if h.state.name().is_some() && !h.state.approved && ready.try_recv().is_ok() {
            h.state.approve_for(Duration::from_secs(3600))
        }
        thread::sleep(Duration::from_millis(6))
    }
    assert!(changed);
    assert_eq!(w.cards.len(), 2);
    assert_eq!(w.cards[0].name, "Test 你好");
    assert_eq!(w.cards[1].id, private);
}
