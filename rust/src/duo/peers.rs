//! Two distinct processes and workspaces. The guest reads its invitation only on stdin.
use super::*;
use std::{
    io::Write,
    process::{Command, Stdio},
    thread,
};

#[track_caller]
fn wait(
    duo: &mut Duo,
    w: &mut Workspace,
    ctx: &Context,
    condition: impl Fn(&Duo, &Workspace) -> bool,
) {
    // The reference peer requests several full documents before returning.
    // Detect a stalled exchange independently of the whole scenario's deadline.
    let start = Instant::now();
    let mut progress = start;
    let mut sequence = duo.share.sequence;
    while progress.elapsed() < Duration::from_secs(45) && start.elapsed() < Duration::from_secs(150)
    {
        duo.process(w, ctx, &[]);
        if sequence != duo.share.sequence {
            progress = Instant::now();
            sequence = duo.share.sequence;
        }
        if condition(duo, w) {
            return;
        }
        assert!(duo.live(), "Duo ended unexpectedly: {}", duo.message);
        thread::sleep(Duration::from_millis(12));
    }
    panic!(
        "Duo step timed out. Connected={} approved={} edit={} message={}",
        duo.connected, duo.approved, duo.allowed, duo.message
    )
}
fn change(duo: &mut Duo, text: &str) -> Value {
    let mut next = duo.doc.clone();
    next["stickyNotes"][0]["text"] = json!(text);
    json!({"action":"document-edit","ops":diff(&duo.doc,&next).unwrap(),"grant":duo.grant})
}
#[test]
fn guest_process() {
    if std::env::var_os("CANVASTTY_DUO_TEST_CHILD").is_none() {
        return;
    }
    let ctx = Context::default();
    let mut w = Workspace::default();
    w.add(NOTE, &ctx);
    w.cards[0].note = "local guest note".into();
    let mut input = String::new();
    std::io::stdin().read_line(&mut input).unwrap();
    let mut duo = Duo {
        link: Some(lan::join(&ctx, &input).unwrap()),
        ..Default::default()
    };
    wait(&mut duo, &mut w, &ctx, |d, _| d.connected);
    assert!(duo.doc.is_null() && !duo.approved && duo.share.cards.is_empty());
    duo.send(json!({"action":"heartbeat","observed":"no-access"}));
    wait(&mut duo, &mut w, &ctx, |d, _| d.approved);
    assert_eq!(duo.doc["stickyNotes"][0]["text"], "host α");
    assert!(!duo.allowed);
    assert!(!duo.doc.to_string().contains("excluded-folder"));
    let denied = change(&mut duo, "early");
    duo.send(denied);
    wait(&mut duo, &mut w, &ctx, |d, _| !d.message.is_empty());
    duo.send(json!({"action":"comment","cardId":"canvas","text":"request access"}));
    wait(&mut duo, &mut w, &ctx, |d, _| d.allowed);
    let edit = change(&mut duo, "共同 • редактирование");
    duo.send(edit);
    wait(&mut duo, &mut w, &ctx, |d, _| {
        d.doc["stickyNotes"][0]["text"] == "共同 • редактирование"
    });
    wait(&mut duo, &mut w, &ctx, |d, _| d.share.allow_create);
    let folder = duo.share.folders.guest.roots[0].0.clone();
    assert!(folder.starts_with("/Duo/"));
    duo.send(json!({"action":"create","provider":"terminal","profile":"normal","x":134,"y":120,"cwd":folder,"grant":duo.grant}));
    wait(&mut duo, &mut w, &ctx, |d, _| {
        d.share
            .cards
            .iter()
            .any(|r| r["control"] == true && r["running"] == true)
    });
    let id = duo.share.cards[0]["id"].clone();
    // The host may use a different OS from the guest. Keep the marker out of the input echo.
    let cmd = "echo DUO_\"PAIR_OK\"\r";
    duo.send(json!({"action":"input","cardId":id,"text":cmd,"grant":duo.grant}));
    wait(&mut duo, &mut w, &ctx, |d, _| {
        d.share.cards[0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("DUO_PAIR_OK"))
    });
    let payload = tempfile::tempdir().unwrap();
    let file = payload.path().join("drop ' example.txt");
    std::fs::write(&file, vec![0x51; 65_537]).unwrap();
    duo.message.clear();
    duo.drop_files(&ctx, id.as_str().unwrap().into(), vec![file.clone()])
        .unwrap();
    wait(&mut duo, &mut w, &ctx, |d, _| d.dropping.is_none());
    assert!(duo.message.is_empty(), "{}", duo.message);
    wait(&mut duo, &mut w, &ctx, |d, _| {
        d.share.cards[0]["text"]
            .as_str()
            // The PowerShell prompt and temporary paths may wrap in ConPTY.
            // Verify the exact filename across physical grid rows.
            .is_some_and(|s| s.replace(['\r', '\n'], "").contains("example.txt"))
    });
    // Clear the unsubmitted path before the remaining terminal checks.
    duo.send(json!({"action":"input","cardId":id,"text":"\u{15}","grant":duo.grant}));
    duo.send(json!({"action":"rename","cardId":id,"text":"Удалённый терминал","grant":duo.grant}));
    wait(&mut duo, &mut w, &ctx, |d, _| {
        d.share.cards[0]["title"] == "Удалённый терминал"
    });
    assert_eq!(w.cards.len(), 1);
    let stale = change(&mut duo, "after revoke");
    duo.send(json!({"action":"comment","cardId":"canvas","text":"revoke"}));
    wait(&mut duo, &mut w, &ctx, |d, _| !d.allowed);
    assert!(
        duo.drop_files(&ctx, id.as_str().unwrap().into(), vec![file])
            .is_err()
    );
    duo.message.clear();
    duo.send(json!({"action":"close","cardId":id,"grant":duo.grant}));
    wait(&mut duo, &mut w, &ctx, |d, _| !d.message.is_empty());
    assert_eq!(duo.share.cards.len(), 1);
    duo.message.clear();
    duo.send(stale);
    wait(&mut duo, &mut w, &ctx, |d, _| !d.message.is_empty());
    assert_eq!(w.cards[0].note, "local guest note");
    duo.send(json!({"action":"comment","cardId":"canvas","text":"finished"}));
    wait(&mut duo, &mut w, &ctx, |d, _| !d.live());
}
#[test]
fn two_clients_wait_for_consent_edit_revoke_stop() {
    let ctx = Context::default();
    let mut w = Workspace {
        directory: "excluded-folder".into(),
        ..Default::default()
    };
    w.add(NOTE, &ctx);
    w.cards[0].note = "host α".into();
    let remote = std::env::var_os("CANVASTTY_DUO_TEST_LINK").map(std::path::PathBuf::from);
    let ip = if remote.is_some() {
        std::env::var("CANVASTTY_DUO_TEST_BIND")
            .unwrap()
            .parse()
            .unwrap()
    } else {
        "127.0.0.1".parse().unwrap()
    };
    let (link, invite) = lan::host(&ctx, ip).unwrap();
    let mut duo = Duo {
        link: Some(link),
        host: true,
        ..Default::default()
    };
    let shared = tempfile::tempdir().unwrap();
    duo.share.folders.add(shared.path().to_owned()).unwrap();
    duo.share.allow_create = true;
    let imports = tempfile::tempdir().unwrap();
    duo.imports.root = Some(imports.path().to_owned());
    let mut client = if let Some(path) = remote {
        assert!(path.is_absolute());
        let mut open = std::fs::OpenOptions::new();
        open.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            open.mode(0o600);
        }
        writeln!(open.open(&path).unwrap(), "{invite}").unwrap();
        None
    } else {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "duo::peers::guest_process", "--nocapture"])
            .env("CANVASTTY_DUO_TEST_CHILD", "1")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "{invite}").unwrap();
        Some(child)
    };
    // Approval must happen after the guest has observed the initial unshared
    // snapshot. Connected alone only means the transport accepted the peer.
    let until = Instant::now() + Duration::from_secs(45);
    loop {
        let event = duo
            .link
            .as_ref()
            .unwrap()
            .incoming
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .unwrap();
        match event {
            Event::Joined => duo.connected = true,
            Event::Request(request) => {
                let acknowledged = request.command["action"] == "heartbeat"
                    && request.command["observed"] == "no-access";
                let (snapshot, changed) = duo
                    .handle_request(&mut w, &ctx, &[], request.command)
                    .unwrap();
                assert!(
                    !changed
                        && snapshot["waiting"] == true
                        && snapshot["document"].is_null()
                        && snapshot["cards"] == json!([])
                        && snapshot["sharedFolders"].is_null()
                );
                request.reply.send(Ok(snapshot)).unwrap();
                if acknowledged {
                    break;
                }
            }
            Event::Ended(e) => panic!("Pre-approval exchange failed: {e}"),
            _ => panic!("Unexpected pre-approval message"),
        }
    }
    assert!(duo.connected && !duo.approved);
    duo.approved = true;
    wait(&mut duo, &mut w, &ctx, |d, _| {
        d.share
            .comments
            .last()
            .is_some_and(|v| v["text"] == "request access")
    });
    assert_eq!(w.cards[0].note, "host α");
    duo.grant(true);
    wait(&mut duo, &mut w, &ctx, |d, _| {
        d.share
            .comments
            .last()
            .is_some_and(|v| v["text"] == "revoke")
    });
    assert_eq!(w.cards[0].note, "共同 • редактирование");
    assert_eq!(w.directory, "excluded-folder");
    assert_eq!(w.cards[1].dir, shared.path().canonicalize().unwrap());
    assert_eq!(w.cards[1].name, "Удалённый терминал");
    let uploaded = std::fs::read_dir(imports.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("file-drop ' example.txt");
    assert_eq!(std::fs::read(&uploaded).unwrap(), vec![0x51; 65_537]);
    duo.grant(false);
    wait(&mut duo, &mut w, &ctx, |d, _| {
        d.share
            .comments
            .last()
            .is_some_and(|v| v["text"] == "finished")
    });
    assert_eq!(w.cards[0].note, "共同 • редактирование");
    assert_eq!(w.cards.len(), 2);
    duo.stop(String::new());
    if let Some(child) = &mut client {
        assert!(child.wait().unwrap().success());
    }
}

#[test]
#[ignore = "requires CanvasTTY v2.2.2 source with its Node modules"]
fn original_duo_lan_both_directions() {
    original_service(false)
}

#[cfg(feature = "duo-p2p")]
#[test]
#[ignore = "requires CanvasTTY v2.2.2 source and hyperdht/testnet.js"]
fn original_duo_p2p_both_directions() {
    original_service(true)
}

fn original_service(p2p: bool) {
    use std::io::{BufRead, BufReader};
    let ctx = Context::default();
    let dir = std::path::PathBuf::from(std::env::var_os("CANVASTTY_TEST_ASSETS").unwrap());
    let runtime = std::env::var_os("CANVASTTY_DUO_TEST_RUNTIME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| dir.parent().unwrap().to_path_buf());
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("example.txt"),
        format!("original 你好{}", "z".repeat(520_000)),
    )
    .unwrap();
    let imported = tempfile::tempdir().unwrap();
    let received = tempfile::tempdir().unwrap();
    let mut child=Command::new("node").current_dir(runtime).env("CANVASTTY_REFERENCE_FOLDER",folder.path()).env("CANVASTTY_REFERENCE_UPLOAD",received.path()).env("TEST_TRANSPORT",if p2p{"p2p"}else{"lan"}).args(["--input-type=module","-e",r#"
import { CanvasDuoService, parseDuoInvite } from './src/main/services/CanvasDuoService.ts';
import { Server } from 'node:net';
import { sendDuoFiles,DuoFileTransferService } from './src/main/services/DuoFileTransferService.ts';
import { join } from "node:path";
import { createInterface } from 'node:readline';
import assert from 'node:assert/strict';
const listen=Server.prototype.listen;
// Keep the upstream server inside this disposable fixture's loopback.
Server.prototype.listen=function (port,host,...args){ return listen.call(this,port,host==='0.0.0.0'?'127.0.0.1':host,...args); };
const input=createInterface({input:process.stdin})[Symbol.asyncIterator]();
const p2p=process.env.TEST_TRANSPORT==='p2p';
const network=p2p?await (await import("hyperdht/testnet.js")).default(3):null;
const peerOptions=p2p?{host:"127.0.0.1",bootstrap:network.bootstrap,firewalled:false}:{};
if(p2p)console.log("127.0.0.1:"+network.bootstrap[0].port);
const timer=setTimeout(()=>process.exit(1),180000);
const peer=new CanvasDuoService({listMetadata:()=>[]},{peerOptions});
const cmd=peer.command.bind(peer);
peer.command=async message=>{
 const since=Date.now();
 try{return await cmd(message)}finally{
  if(process.env.CANVASTTY_TEST_TIMING)console.error('Duo',message.action,Date.now()-since);
 }
};
try{
const invite=(await input.next()).value;
const {snapshot}=await peer.command({action:'join',invite});
const row=snapshot.document.settings.stickyNotes[0];
assert.equal(row.text,'hello');
assert.equal(snapshot.document.settings.stickyNotes.length,33);
assert(snapshot.document.settings.stickyNotes[32].text.endsWith("😀"));
const [terminal]=snapshot.cards;
assert.equal(terminal.control,true);
assert.equal(terminal.title,"Rust shell");
assert.equal(typeof terminal.output.buffer,"string");
const command=process.platform==="win32"?"echo DUO_SHELL_%OS%\r":"printf 'DUO_SHELL_%s\\n' Unix\r";
const marker=process.platform==="win32"?"DUO_SHELL_Windows_NT":"DUO_SHELL_Unix";
await peer.command({action:"input",cardId:terminal.id,text:command});
let matched=false;
for(let i=0;i<20&&!matched;i++){
 await new Promise(ok=>setTimeout(ok,120));
 const {snapshot:updated}=await peer.command({action:"updates",outputOffsets:{},documentVersion:snapshot.documentVersion});
 matched=updated.cards.some(r=>r.output?.buffer.includes(marker)||r.text?.includes(marker));
}
assert(matched,"real PTY reply missing");
const drop=await sendDuoFiles([join(process.env.CANVASTTY_REFERENCE_FOLDER,'example.txt')],
 async args=>(await peer.command({action:'resource',channel:'file-upload',args})).snapshot.result.value,()=>true);
assert(drop.endsWith("file-example.txt' ")&&!/[\r\n]/.test(drop));
const [folder]=snapshot.sharedFolders;
assert.match(folder.path,/^\/Duo\/[0-9a-f]+$/);
const resource=async(channel,...args)=>(await peer.command({action:'resource',channel,args})).snapshot.result.value;
const shared=await resource('files:register-root',{rootType:'folder',folderPath:folder.path});
const listing=await resource('files:list',shared.rootId,'');
const created=(await peer.command({action:"create",provider:"terminal",rootId:shared.rootId,x:208,y:198})).snapshot;
assert(created.createdId && created.cards.find(c=>c.id===created.createdId && c.participant==="guest"));
const guestId=created.createdId;
const renamed=(await peer.command({action:"rename",cardId:guestId,text:"Guest window 你好"})).snapshot;
assert(renamed.cards.find(c=>c.id===guestId && c.title==="Guest window 你好"));
await peer.command({action:"focus",cardId:guestId});
await peer.command({action:"drag",cardId:guestId,active:true,x:41,y:51});
const moved=(await peer.command({action:"bounds",cardId:guestId,bounds:{position:{x:-30,y:130},size:{width:640,height:460}}})).snapshot;
assert.equal(moved.cards.find(c=>c.id===guestId).position.x,-30);
await peer.command({action:"resize",cardId:guestId,cols:91,rows:26});
const after=(await peer.command({action:"close",cardId:guestId})).snapshot;
assert(!after.cards.some(c=>c.id===guestId));
assert.equal(listing.length,1);
assert.equal(listing[0].name,'readme.txt');
assert.equal((await resource('files:read',shared.rootId,'readme.txt')).content,'sample 你好');
assert.deepEqual((await resource('files:search',shared.rootId,'readme')).relativePaths,['readme.txt']);
assert.equal(await resource('files:close-root',shared.rootId),true);
const ops=[{key:'stickyNotes',id:row.id,before:row,after:{...row,text:'из 2.2.2'},fields:['text']}];
await peer.command({action:'document-edit',ops});
await peer.command({action:'comment',cardId:'canvas',text:'original guest'});
await peer.command({action:'stop'});
}finally{await peer.stop()}
let edited=false;
const {DuoDocumentService,FileAccessService}=process.env.CANVASTTY_DUO_TEST_RUNTIME?await import("./files.mjs"):await (async()=>{
 const {build}=await import("esbuild");
 const out=await build({stdin:{resolveDir:process.cwd(),contents:"export {DuoDocumentService} from './src/main/services/DuoDocumentService.ts';export {FileAccessService} from './src/main/services/FileAccessService.ts';"},bundle:true,write:false,platform:"node",format:"esm"});
 return import('data:text/javascript;base64,'+Buffer.from(out.outputFiles[0].contents).toString("base64"));
})();
const files=new FileAccessService({resolveSessionCwd:()=>null});
const gate=new DuoDocumentService({get:()=>({fileCards:[]})},async(channel,args)=>{
 switch(channel){
 case 'files:register-root':return files.registerRoot(args[0]);
 case 'files:list':return files.list(...args);
 case 'files:read':return files.read(...args);
 case 'files:search':return files.search(...args);
 case 'files:close-root':files.releaseRoot(args[0]);return true;
 default:throw Error('Unexpected test channel');
 }
},undefined,()=>{},async channel=>{assert.equal(channel,"browser-disconnect")},new DuoFileTransferService(process.env.CANVASTTY_REFERENCE_UPLOAD));
const large=Array.from({length:32},(_,n)=>({id:"extra"+n,text:"界".repeat(16000),position:{x:0,y:0},size:{width:300,height:200}}));
const document={
 clear:()=>gate.clear(),setSharedFolders:args=>gate.setSharedFolders(args),
 resource:(...args)=>gate.resource(...args),
 async snapshot(){return {settings:{stickyNotes:[{id:'abc',text:edited?'from rust':'reference note'},...large],canvasRegions:[]},plugins:[],browser:{},materials:{}}},
 async edit(ops,allowed){assert(allowed());assert.equal(ops[0].after.text,'from rust');edited=true}
};
let dropped=false;
let screen="\x1b[31mPTY start 你好\x1b[0m";
const terminals={
 listMetadata:()=>[{id:"shared",title:"Reference shell",provider:"terminal",exitCode:null,position:{x:0,y:0},size:{width:700,height:430}}],
 readBuffer:id=>({buffer:screen,outputOffset:screen.length}),
 geometry:()=>({cols:80,rows:24}),
 inputChecked:(id,text)=>{
  if(id!=="shared")return false;
  if(text==="test input\r"){screen+="\r\nreply 你好";return true;}
  assert(text.endsWith("file-example.txt' ")&&!/[\r\n]/.test(text));
  dropped=true;
  screen+="\r\nTRANSFERRED";
  return true;
 }
};
const host=new CanvasDuoService(terminals,{document,peerOptions});
try{
const {state}=await host.command({action:'host',transport:process.env.TEST_TRANSPORT,selected:[],controlled:[],fullCanvas:true,documentSync:true,manage:true,sharedFolders:[process.env.CANVASTTY_REFERENCE_FOLDER]});
const spec=parseDuoInvite(state.invites[0]);
if(!p2p)spec.host='127.0.0.1';
console.log('canvasduo://'+Buffer.from(JSON.stringify(spec)).toString('base64url'));
await input.next();
assert(edited&&dropped);
}finally{await host.stop();if(network)await network.destroy();clearTimeout(timer);process.exitCode=edited?0:1}
"#]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut w = Workspace::default();
    w.add(NOTE, &ctx);
    w.cards[0].note = "hello".into();
    for _ in 0..32 {
        w.add(NOTE, &ctx).unwrap();
        w.cards.last_mut().unwrap().note = format!("{}😀", "界".repeat(16000));
    }
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut bootstrap: Option<std::net::SocketAddr> = None;
    if p2p {
        let mut port = String::new();
        output.read_line(&mut port).unwrap();
        let addr: std::net::SocketAddr = port.trim().parse().unwrap();
        assert!(addr.ip().is_loopback());
        bootstrap = Some(addr);
    }
    let (link, mut invite) = if bootstrap.is_some() {
        #[cfg(feature = "duo-p2p")]
        {
            (lan::peer::host(&ctx, bootstrap).unwrap(), String::new())
        }
        #[cfg(not(feature = "duo-p2p"))]
        unreachable!()
    } else {
        lan::host(&ctx, "127.0.0.1".parse().unwrap()).unwrap()
    };
    let mut duo = Duo {
        host: true,
        link: Some(link),
        approved: true,
        ..Default::default()
    };
    let terminal = w.add(NOTE, &ctx).unwrap();
    let card = w.cards.last_mut().unwrap();
    card.kind = 0;
    card.name = "Rust shell".into();
    #[cfg(windows)]
    let shell = crate::session::tty::Shell::new("cmd.exe".into(), vec!["/D".into(), "/Q".into()]);
    #[cfg(unix)]
    let shell = crate::session::tty::Shell::new("/bin/sh".into(), vec![]);
    let s = crate::session::Session::start(
        &ctx,
        crate::session::tty::Options {
            shell: Some(shell),
            working_directory: Some(folder.path().to_owned()),
            ..Default::default()
        },
        crate::screen::size(card.rect(), 14.),
        64,
    )
    .unwrap();
    duo.share.selected.push(sharing::Access {
        guest: false,
        card: terminal,
        started: s.started,
        input: true,
    });
    card.session = Some(s);
    let shared = tempfile::tempdir().unwrap();
    std::fs::write(shared.path().join("readme.txt"), "sample 你好").unwrap();
    std::fs::write(shared.path().join(".env"), "not shared").unwrap();
    duo.share.folders.add(shared.path().to_owned()).unwrap();
    duo.imports.root = Some(imported.path().to_owned());
    duo.share.allow_create = true;
    duo.grant(true);
    if p2p {
        wait(&mut duo, &mut w, &ctx, |d, _| !d.invitation.is_empty());
        invite = std::mem::take(&mut duo.invitation);
    }
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{invite}").unwrap();
    wait(&mut duo, &mut w, &ctx, |d, _| !d.live());
    assert_eq!(w.cards[0].note, "из 2.2.2");
    let verify = |root: &std::path::Path| {
        let target = std::fs::read_dir(root)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
            .join("file-example.txt");
        assert_eq!(
            std::fs::read(target).unwrap(),
            std::fs::read(folder.path().join("example.txt")).unwrap()
        );
    };
    verify(imported.path());
    let mut invite = String::new();
    output.read_line(&mut invite).unwrap();
    let connection = if p2p {
        #[cfg(feature = "duo-p2p")]
        {
            lan::peer::join(&ctx, &lan::decode_invite(&invite).unwrap(), bootstrap).unwrap()
        }
        #[cfg(not(feature = "duo-p2p"))]
        unreachable!()
    } else {
        lan::join(&ctx, &invite).unwrap()
    };
    let mut duo = Duo {
        link: Some(connection),
        ..Default::default()
    };
    wait(&mut duo, &mut w, &ctx, |d, _| d.allowed);
    assert_eq!(duo.doc["stickyNotes"].as_array().unwrap().len(), 33);
    assert_eq!(duo.share.cards[0]["text"], "PTY start 你好");
    duo.send(json!({"action":"input","cardId":"shared","text":"test input\r"}));
    wait(&mut duo, &mut w, &ctx, |d, _| {
        d.share
            .cards
            .first()
            .and_then(|v| v["text"].as_str())
            .is_some_and(|v| v.contains("PTY start 你好") && v.contains("reply 你好"))
    });
    duo.message.clear();
    duo.drop_files(
        &ctx,
        "shared".into(),
        vec![folder.path().join("example.txt")],
    )
    .unwrap();
    wait(&mut duo, &mut w, &ctx, |d, _| d.dropping.is_none());
    assert!(duo.message.is_empty(), "{}", duo.message);
    wait(&mut duo, &mut w, &ctx, |d, _| {
        d.share.cards[0]["text"]
            .as_str()
            .is_some_and(|s| s.contains("TRANSFERRED"))
    });
    verify(received.path());
    for step in 0..3 {
        duo.share
            .folders
            .guest
            .request_fixture(duo.link.as_ref().unwrap(), step);
        wait(&mut duo, &mut w, &ctx, |d, _| {
            d.share.folders.guest.fixture_ready()
        });
        assert!(duo.message.is_empty(), "{}", duo.message);
        duo.share.folders.guest.assert_fixture(step);
    }
    let row = &duo.doc["stickyNotes"][0];
    assert_eq!(row["text"], "reference note");
    duo.submit_note(row, "from rust").unwrap();
    wait(&mut duo, &mut w, &ctx, |d, _| {
        d.doc["stickyNotes"][0]["text"] == "from rust"
    });
    assert_eq!(w.cards[0].note, "из 2.2.2");
    drop(duo);
    drop(stdin);
    assert!(child.wait().unwrap().success());
}
