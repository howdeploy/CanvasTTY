import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createHash } from 'node:crypto';
import { renderToStaticMarkup } from 'react-dom/server';
import { FileAccessService } from '../src/main/services/FileAccessService.ts';
import { classifyFileRead } from '../src/renderer/src/features/files/fileViewer.ts';
import { createMarkdownElement } from '../src/renderer/src/features/files/markdownPipeline.ts';
import { WallpaperRegistry } from '../src/main/services/WallpaperRegistry.ts';
import { DEFAULT_WALLPAPER_RECIPE, MAX_WALLPAPER_BYTES } from '../src/shared/wallpaper.ts';
import { readDuoResource } from '../src/shared/readDuoResource.ts';
import {buildSync} from 'esbuild';
import {CanvasDuoService,parseDuoInvite} from '../src/main/services/CanvasDuoService.ts';
import {duoWorkspace,duoTerminalTransport,duoSession} from '../src/renderer/src/features/duo/duoWorkspaceRuntime.ts';
import {mergeDuoSnapshot} from '../src/shared/canvasDuo.ts';
const code=buildSync({stdin:{contents:`export * from './src/shared/duoDocument.ts';export * from './src/main/services/DuoDocumentService.ts';export * from './src/preload/duoDocumentRouter.ts';export {IPC} from './src/shared/contracts.ts';`,resolveDir:process.cwd()},bundle:true,platform:'node',format:'esm',write:false,logLevel:'silent'}).outputFiles[0].text;
const {pickDuoSettings,duoSettingsOps,applyDuoSettingsOps,DuoDocumentService,createDuoDocumentRouter,IPC}=await import('data:text/javascript;base64,'+Buffer.from(code).toString('base64'));
const note=(id,text='')=>({id,text,position:{x:50,y:70},size:{width:300,height:220}});
const initial=()=>({locale:'ru',lastDirectory:'/private-guest',stickyNotes:[note('a','first'),note('b','second')],canvasRegions:[],fileCards:[],pluginCanvas:[],homeLayout:[],browserCanvas:null,terminalBackgroundOverrides:{},canvasColor:'#17191c'});
const materials={materials:[],remarks:[],handoffs:[]},browser={tabs:[],activeTabId:null};
function pair(t,options={}){
 let settings=initial(),buffer='\x1b[32mHOST\x1b[0m';const cards=[],writes=[],calls=[];
 const doc=new DuoDocumentService({get:()=>settings,update:async p=>(settings={...settings,...p})},async(channel,args)=>{calls.push({channel,args});if(channel===IPC.materialsSnapshot)return materials;if(channel===IPC.pluginsList)return [];if(channel===IPC.browserGetState)return browser;if(channel===IPC.filesRegisterRoot)return {rootId:'registered-root',available:true};if(channel===IPC.filesList)return [];return null;},async request=>new Response('host-only-asset',{headers:{'content-type':'text/plain'}}),()=>{},async()=>null);
 const terminals={listMetadata:()=>cards,create:r=>{const c={...r,id:'terminal-'+cards.length,title:'Shared terminal',exitCode:null,size:{width:700,height:400}};cards.push(c);return c;},geometry:()=>({cols:80,rows:24}),readBuffer:()=>({buffer:'\x1b[32mHOST\x1b[0m',outputOffset:18}),inputChecked:(id,text)=>{writes.push({id,text});return true;},setBounds:(id,b)=>Object.assign(cards.find(c=>c.id===id),b),resize:()=>{throw Error('local fit must not resize host PTY');}};
 terminals.readBuffer=()=>({buffer,outputOffset:buffer.length});
 const host=new CanvasDuoService(terminals,{document:doc,files:options.files,onChanged:options.hostChanged}),guest=new CanvasDuoService({...terminals,listMetadata:()=>[],create:()=>{throw Error('Guest must not create local PTY');}},{onChanged:options.guestChanged});
 t.after(()=>Promise.all([host.stop(),guest.stop()]));
 return {host,guest,doc,cards,writes,calls,get:()=>settings,set:p=>{settings={...settings,...p};},append:text=>{buffer+=text;}};
}
function loopbackInvite(state) {
  const invite = parseDuoInvite(state.invites[0]);
  invite.host = '127.0.0.1';
  return 'canvasduo://' + Buffer.from(JSON.stringify(invite)).toString('base64url');
}
async function connect(p,manage=true){
  const h=await p.host.command({action:'host',transport:'lan',selected:[],controlled:[],fullCanvas:true,documentSync:true,manage});
  return p.guest.command({action:'join',invite:loopbackInvite(h.state)});
}

test('shared document has no camera, focus, accounts, shortcuts or private profile settings',()=>{
 const doc=pickDuoSettings({...initial(),camera:{x:1,zoom:9},activeSessionId:'private',apiKey:'secret',uiScale:2});
 for(const k of ['camera','activeSessionId','apiKey','uiScale','locale','lastDirectory'])assert.equal(k in doc,false);
 assert.throws(()=>applyDuoSettingsOps(initial(),[{key:'camera',before:null,after:{zoom:2}}]),/private/);
});
test('concurrent edits merge different objects and different fields; same-field conflict is explicit',()=>{
 const base=initial(),a=duoSettingsOps(pickDuoSettings(base),{stickyNotes:[note('a','guest'),note('b','second')]}),b=duoSettingsOps(pickDuoSettings(base),{stickyNotes:[note('a','first'),note('b','host')]});
 const merged={...base,...applyDuoSettingsOps(base,b)};Object.assign(merged,applyDuoSettingsOps(merged,a));
 assert.deepEqual(merged.stickyNotes.map(n=>n.text),['guest','host']);
 const moved={...base,stickyNotes:[{...note('a','first'),position:{x:400,y:500}},note('b','second')]};
 assert.deepEqual(applyDuoSettingsOps(moved,a).stickyNotes[0],{...note('a','guest'),position:{x:400,y:500}});
 assert.throws(()=>applyDuoSettingsOps({...base,stickyNotes:[note('a','other'),note('b','second')]},a),/Поле изменено/);
});
test('removed object cannot be resurrected by a stale edit; edit validation is atomic',()=>{
 const base=initial(),ops=duoSettingsOps(pickDuoSettings(base),{stickyNotes:[note('a','new'),note('b','second')]});
 assert.throws(()=>applyDuoSettingsOps({...base,stickyNotes:[note('b')]},ops),/removed/);assert.equal(base.stickyNotes[0].text,'first');
 assert.throws(()=>applyDuoSettingsOps(base,[{key:'stickyNotes',id:'a',before:note('a'),after:note('a'),fields:['__proto__']}]),/Invalid/);
});
test('real encrypted transport shares all objects and host terminals, rejects desktop control and world-camera commands',async t=>{
 const p=pair(t),joined=await connect(p);assert.equal(joined.state.documentSync,true);assert.equal(joined.snapshot.document.settings.stickyNotes.length,2);
 const c=await p.guest.command({action:'create',x:2000,y:100});assert.equal(p.cards.length,1);assert.match(c.snapshot.cards[0].output.buffer,/HOST/);
 await p.guest.command({action:'document-edit',ops:duoSettingsOps(pickDuoSettings(p.get()),{stickyNotes:[note('a','Windows note'),note('b','second')]})});
 assert.equal(p.get().stickyNotes[0].text,'Windows note');
 await p.guest.command({action:'input',cardId:p.cards[0].id,text:'echo shared\r'});assert.equal(p.writes[0].text,'echo shared\r');
 await p.guest.command({action:'cursor',cardId:'canvas',x:-3400,y:2400,design:'heart',nickname:'Canvas guest'});
 const [cursor] = (await p.host.command({action:'snapshot'})).snapshot.cursors;
 assert.equal(cursor.x,-3400);
 assert.equal(cursor.design,'heart');
 assert.equal(cursor.nickname,'Canvas guest');
 await assert.rejects(p.guest.command({action:'surface-action',name:'home'}),/not enabled/);
 await assert.rejects(p.guest.command({action:'document-edit',ops:[{key:'camera',before:null,after:{x:7}}]}),/private/);
});
test('guest local terminal fit never resizes the shared host PTY',async t=>{
 const p=pair(t);await connect(p);const created=await p.guest.command({action:'create',x:1,y:2});
 globalThis.window={canvasTTY:{duo:{command:c=>p.guest.command(c)}}};duoWorkspace.publish(created);
 t.after(()=>{delete globalThis.window;duoWorkspace.publish({state:{role:'idle',invites:[],expiresAt:0,available:[],selected:[],controlled:[],peer:false}});});
 const transport=duoTerminalTransport({resize:()=>{throw Error('No local resize');}});transport.resize(p.cards[0].id,40,10);await new Promise(r=>setTimeout(r,210));assert.equal(duoWorkspace.get().error,'');
});
test('input acknowledgement does not read documents or render a headless terminal',async t=>{
 const p=pair(t);await connect(p);const created=await p.guest.command({action:'create',x:1,y:2});
 const original=p.doc.snapshot;p.doc.snapshot=()=>{throw Error('Slow document must not delay input');};
 const ack=await p.guest.command({action:'input',cardId:p.cards[0].id,text:'exactly once\r'});
 assert.equal(ack.snapshot.partial,true);assert.deepEqual(p.writes,[{id:p.cards[0].id,text:'exactly once\r'}]);
 const merged=mergeDuoSnapshot(created.snapshot,ack.snapshot);assert.equal(merged.cards.length,1);assert.equal(merged.document.settings.stickyNotes.length,2);
 assert.equal(p.host.screens.size,0,'Document mode must not allocate or await the legacy headless screen');
 p.doc.snapshot=original;
});
test('incremental updates omit unchanged document and send only new terminal bytes; deletion is authoritative',async t=>{
 const p=pair(t);await connect(p);const created=await p.guest.command({action:'create',x:1,y:2}),id=p.cards[0].id;
 const base=created.snapshot,offset=base.cards[0].output.outputOffset;
 const request={action:'updates',outputOffsets:{[id]:offset},documentVersion:base.documentVersion};
 const idle=(await p.guest.command(request)).snapshot;assert.equal(idle.document,undefined);assert.equal(idle.cards[0].output,undefined);
 p.append('NEXT\r\n');const delta=(await p.guest.command(request)).snapshot;
 assert.equal(delta.cards[0].output.buffer,'NEXT\r\n');assert.equal(delta.cards[0].output.startOffset,offset);
 const merged=mergeDuoSnapshot(base,delta);assert.equal(merged.cards[0].output.buffer,base.cards[0].output.buffer+'NEXT\r\n');assert.equal(merged.document,base.document);
 assert.equal(mergeDuoSnapshot(merged,delta).cards[0].output.buffer,merged.cards[0].output.buffer,'Duplicate delivery must not replay output');
 p.set({canvasColor:'#changed'});const changed=(await p.guest.command({...request,outputOffsets:{[id]:merged.cards[0].output.outputOffset}})).snapshot;
 assert.equal(changed.document.settings.canvasColor,'#changed');assert.notEqual(changed.documentVersion,base.documentVersion);
 p.cards.length=0;const removed=(await p.guest.command(request)).snapshot;assert.equal(mergeDuoSnapshot(merged,removed).cards.length,0);
 await assert.rejects(p.guest.command({...request,outputOffsets:{[id]:-1}}),/cursor/);
 await assert.rejects(p.guest.command({...request,documentVersion:'invalid'}),/cursor/);
});
test('main-process updates deliver host edits without any renderer polling and stop cleanly',async t=>{
 const events=[],p=pair(t,{guestChanged:r=>events.push(r)});await connect(p);
 p.set({canvasColor:'#main-process'});
 const end=Date.now()+3000;while(Date.now()<end&&!events.some(r=>r.snapshot?.document?.settings.canvasColor==='#main-process'))await new Promise(r=>setTimeout(r,10));
 assert(events.some(r=>r.snapshot?.document?.settings.canvasColor==='#main-process'));
 const before=events.length;await new Promise(r=>setTimeout(r,400));assert.equal(events.length,before,'Unchanged workspace must not trigger UI renders');
 const restored=await p.guest.command({action:'state'});assert.equal(restored.snapshot.document.settings.canvasColor,'#main-process','Reloaded UI must receive unchanged shared state');
 await p.guest.command({action:'stop'});const count=events.length;await new Promise(r=>setTimeout(r,250));assert.equal(events.length,count);assert.equal(events.at(-1).state.role,'idle');
});
test('read-only and revoked guest cannot modify shared document or invoke private IPC',async t=>{
 const p=pair(t);await connect(p,false);const ops=duoSettingsOps(pickDuoSettings(p.get()),{canvasColor:'#abcdef'});
 await assert.rejects(p.guest.command({action:'document-edit',ops}),/not granted/);
 await assert.rejects(p.guest.command({action:'resource',channel:IPC.settingsGet,args:[]}),/not shared/);
 await p.host.command({action:'select',selected:[],controlled:[],manage:true});await p.guest.command({action:'document-edit',ops});
 await p.host.command({action:'select',selected:[],controlled:[],manage:false});await assert.rejects(p.guest.command({action:'resource',channel:IPC.browserNewTab,args:[]}),/not granted/);
});
test('terminal file links are explicit host capabilities, require control and recheck revocation after resolution',async t=>{
 const opened=[],p=pair(t,{files:{canOpen:async()=>true,open:async(id,reference,authorized)=>{assert.equal(authorized(),true);opened.push({id,reference});}}});
 await connect(p);await p.guest.command({action:'create',x:1,y:2});const id=p.cards[0].id;
 assert.equal((await p.guest.command({action:'file-can-open',cardId:id,text:'./host.png'})).snapshot.result,true);
 await p.guest.command({action:'file-open',cardId:id,text:'./host.png'});assert.deepEqual(opened,[{id,reference:'./host.png'}]);
 await p.host.command({action:'select',selected:[],controlled:[],manage:false});
 await assert.rejects(p.guest.command({action:'file-open',cardId:id,text:'./host.png'}),/not granted/);
 await assert.rejects(p.guest.command({action:'file-open',cardId:'private',text:'./host.png'}),/not shared/);
 assert.equal(opened.length,1);
});
test('idle guest keeps its lease without renderer polling; heartbeat never restores revoked control', {timeout:25000}, async t=>{
 const p=pair(t);await connect(p);const reads=p.calls.length;
 // Renderer timers may be suspended for much longer than the 15s peer lease.
 await new Promise(resolve=>setTimeout(resolve,16200));
 assert.equal(p.host.state().manage,true,'A live but backgrounded guest lost control');
 assert.equal(p.guest.state().status,'connected');
 assert.equal(p.calls.length,reads,'Keepalive must not capture documents, pages or terminal output');
 await p.host.command({action:'select',selected:[],controlled:[],manage:false});
 await new Promise(resolve=>setTimeout(resolve,2200));
 assert.equal(p.host.state().manage,false);assert.equal(p.guest.state().manage,false);
 const ops=duoSettingsOps(pickDuoSettings(p.get()),{canvasColor:'#abcdef'});
 await assert.rejects(p.guest.command({action:'document-edit',ops}),/not granted/);
});
test('asset capability rejects arbitrary URLs, private media, non-shared plugins and invalid ranges',async t=>{
 const p=pair(t);
 for(const args of [['file:///etc/passwd',null],['https://invalid.test',null],['canvastty-plugin://private/index.html',null],['canvastty-preview://root/path','bytes=0-1,4-5']])await assert.rejects(p.doc.resource('protocol',args,()=>true,true));
 await assert.rejects(p.doc.resource(IPC.mediaRead,['/private/image.png'],()=>true,true),/background/);
 await assert.rejects(p.doc.resource('protocol',['canvastty-preview://root/file',null],()=>false,false),/not shared/);
});
test('large resource chunks are bounded, revocable and removed on disconnect',async()=>{
 const doc=new DuoDocumentService({get:()=>({...initial(),pluginCanvas:[{pluginId:'shared'}]}),update:async()=>initial()},async()=>({data:'x'.repeat(600000)}),async()=>new Response(''),()=>{},async()=>null);
 let allowed = true;
 const authorized = () => allowed;
 const first=await doc.resource(IPC.pluginsPlaylistsWrite,['shared'],authorized,true);assert.equal(first.data.length,512000);
 allowed = false;
 await assert.rejects(doc.resource('chunk',[first.chunk,512000],authorized,false),/revoked/);
 doc.clear();await assert.rejects(doc.resource('chunk',[first.chunk,512000],()=>true,true),/expired/);
});

test('preload keeps rapid note edits pending across old polls, preserves guest profile and restores it on disconnect',async t=>{
 const p=pair(t),joined=await connect(p),events=[],local={...initial(),locale:'en',canvasColor:'#local',stickyNotes:[]};let release;
 const barrier=new Promise(r=>release=r);let delayed=true;
 const router=createDuoDocumentRouter(async(channel,...args)=>{
   if(channel===IPC.settingsGet)return local;
   if(channel===IPC.materialsSnapshot)return materials;if(channel===IPC.browserGetState)return browser;
   if(channel===IPC.settingsUpdate){Object.assign(local,args[0]);return local;}
   if(channel===IPC.duoCommand){if(args[0].action==='document-edit'&&delayed){delayed=false;await barrier;}return p.guest.command(args[0]);}
   throw Error('Unexpected local capability '+channel);
 },(channel,value)=>events.push({channel,value}));
 await router.invoke(IPC.duoCommand,{action:'snapshot'});
 const first=router.invoke(IPC.settingsUpdate,{stickyNotes:[note('a','W'),note('b','second')]}),second=router.invoke(IPC.settingsUpdate,{stickyNotes:[note('a','Wi'),note('b','second')]});
 await router.invoke(IPC.duoCommand,{action:'snapshot'});assert.equal((await router.invoke(IPC.settingsGet)).stickyNotes[0].text,'Wi');
 release();await Promise.all([first,second]);assert.equal(p.get().stickyNotes[0].text,'Wi');assert.equal(local.stickyNotes.length,0);assert.equal(local.canvasColor,'#local');
 assert.equal(router.localEvent(IPC.settingsChanged,local).stickyNotes[0].text,'Wi');
 await router.invoke(IPC.duoCommand,{action:'stop'});assert.equal((await router.invoke(IPC.settingsGet)).canvasColor,'#local');assert.equal(router.active(),false);
});


test('view-only guest opens an existing Files card, cannot register a new folder, and loses access after removal', async t => {
  const p = pair(t);
  const root = { rootType: 'folder', folderPath: '/shared' };
  p.set({ fileCards: [{ id: 'files', root, folderPath: '/shared' }] });
  await connect(p, false);
  const request = async (channel, args) => (await p.guest.command({ action: 'resource', channel, args })).snapshot.result.value;
  const { rootId } = await request(IPC.filesRegisterRoot, [root]);
  assert.deepEqual(await request(IPC.filesList, [rootId, '']), []);
  const response = await request('protocol', [`canvastty-preview://${rootId}/preview.mp4`, null]);
  assert.equal(Buffer.from(response.body, 'base64').toString(), 'host-only-asset');
  await assert.rejects(request(IPC.filesRegisterRoot, [{...root, folderPath: '/private'}]), /not granted/);
  await assert.rejects(request(IPC.filesRead, ['host-local-root', 'preview.mp4']), /not shared/);
  p.set({ fileCards: [] });
  await assert.rejects(request(IPC.filesList, [rootId, '']), /not shared/);
  await assert.rejects(request('protocol', [`canvastty-preview://${rootId}/preview.mp4`, null]), /not shared/);
  await request(IPC.filesCloseRoot, [rootId]);
});

test('host directory handles, participant focus and cursor acknowledgements cross the Duo connection', async t => {
 const p = pair(t);
 await connect(p);
 const selected = await p.guest.command({action:'resource',channel:IPC.filesRegisterRoot,args:[{rootType:'folder',folderPath:'/host/project'}]});
 const rootId = selected.snapshot.result.value.rootId;
 const created = await p.guest.command({action:'create',rootId,x:24,y:32});
 assert.equal(p.cards[0].cwd,'/host/project');
 const cardId = created.snapshot.createdId;
 assert.equal(created.snapshot.cards[0].participant,'guest');
 for (const peer of [p.host,p.guest]) await peer.command({action:'focus',cardId,nickname:'Teo',design:'diamond'});
 const cursor = await p.guest.command({action:'cursor',cardId:'canvas',x:15,y:2,nickname:'Teo',design:'diamond'});
 assert.equal(cursor.snapshot.cursors[0].nickname,'Teo 2');
 assert.notEqual(cursor.snapshot.cursors[0].design,'diamond');
 assert.equal(cursor.snapshot.partial,true);
 assert.ok(!cursor.snapshot.document && !cursor.snapshot.cards.length);
 assert.deepEqual((await p.host.command({action:'snapshot'})).snapshot.cards[0].focusedBy,['Teo','Teo 2']);
 await p.guest.command({action:'resource',channel:IPC.filesCloseRoot,args:[rootId]});
 await assert.rejects(p.guest.command({action:'create',rootId,x:0,y:0}),/no longer available/);
});

test('replacing and rejoining guests see terminal creators relative to the active participant', async t => {
  const {host, guest: a} = pair(t);
  const b = new CanvasDuoService({listMetadata: () => []});
  t.after(() => b.stop());
  await connect({host, guest: a});
  const joinRoom = {action: 'join', invite: loopbackInvite(host.state())};
  const create = {action: 'create', x: 0, y: 0};
  await host.command(create);
  await a.command(create);
  await a.command({action: 'stop'});

  const owners = reply => reply.snapshot.cards.map(card => card.participant);
  assert.deepEqual(owners(await b.command(joinRoom)), ['host', 'previous-guest']);
  await host.command({action:'select', selected:[], controlled:[], manage:true});
  assert.deepEqual(owners(await b.command(create)), ['host', 'previous-guest', 'guest']);
  await b.command({action: 'stop'});
  assert.deepEqual(owners(await a.command(joinRoom)), ['host', 'guest', 'previous-guest']);
  assert.deepEqual(host.state().available.map(card => card.participant), ['host', 'guest', 'previous-guest']);
});

test('guest reads complete installed MP4 wallpapers at 25 MiB and the 80 MiB media limit', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'canvas-duo-wallpaper-'));
  t.after(() => rm(dir, {recursive:true, force:true}));
  const registry = new WallpaperRegistry(dir);
  await registry.initialize();
  const mp4 = await readFile(new URL('./fixtures/live-skins/background.mp4', import.meta.url));
  const service = new DuoDocumentService({get:initial}, (_channel, [id]) => registry.read(id));
  const state = {role:'guest',documentSync:true,workspaceId:'wallpaper-test'};
  const router = createDuoDocumentRouter(async(channel,request)=>{
    if(channel===IPC.settingsGet)return initial();
    return {state,snapshot:{result:await service.resource(request.channel,request.args,()=>true,true)}};
  },()=>{});
  await router.accept({state,snapshot:{document:{settings:pickDuoSettings(initial()),materials,plugins:[],browser}}});

  for (const size of [25 * 1024 * 1024, MAX_WALLPAPER_BYTES]) {
    const media = Buffer.alloc(size, 0x6a);
    mp4.copy(media);
    // A legal MP4 padding box preserves the playable track.
    media.writeUInt32BE(size - mp4.length, mp4.length);
    media.write('free', mp4.length + 4);
    const summary = await registry.install({name:'Duo video', bytes:media, width:320, height:200, recipe:DEFAULT_WALLPAPER_RECIPE});
    const result = await router.invoke(IPC.wallpapersRead, summary.id);
    assert.deepEqual(result.summary, summary);
    assert.equal(result.bytes.length, size);
    const digest = bytes => createHash('sha256').update(bytes).digest('hex');
    assert.equal(digest(result.bytes), digest(media));
  }
});

test('unrelated Duo resources retain their 32 MiB result limit on both sides', async () => {
  const bytes = new Uint8Array(25 * 1024 * 1024);
  const service = new DuoDocumentService({get:initial}, async () => bytes);
  await assert.rejects(service.resource(IPC.pixelSkinsReadAsset, [], () => true, true), /too large/);
  const calls = [];
  await assert.rejects(readDuoResource(async channel => {
    calls.push(channel);
    return {chunk:'test', offset:0, total:32 * 1024 * 1024 + 1, data:'a'};
  }, IPC.pixelSkinsReadAsset, []), /Invalid shared resource size/);
  assert.deepEqual(calls, [IPC.pixelSkinsReadAsset, 'chunk-abandon']);
});

test('parallel theme assets finish without evicting a still-visible frame', async () => {
  const bytes = new Uint8Array(150000).fill(0x4b);
  const doc = new DuoDocumentService({ get: initial }, async () => bytes);
  const state = { role: 'guest', workspaceId: 'skin-test', documentSync: true };
  const router = createDuoDocumentRouter(async (_channel, request) => {
    if (!request) return initial();
    await new Promise(resolve => setImmediate(resolve));
    return {state, snapshot:{result:await doc.resource(request.channel, request.args, () => true, true)}};
  }, () => {});
  await router.accept({state, snapshot:{document:{settings:pickDuoSettings(initial()),materials,plugins:[],browser}}});
  const assets = await Promise.all(Array.from({length:12}, () => router.resource(IPC.pixelSkinsReadAsset, ['id','minimal_idle'])));
  for (const asset of assets) assert.deepEqual(asset, bytes);
});

test('guest updates skin state and orchestrator detail even when terminal output is unchanged', () => {
  const card = {id:'skin-state', running:true, title:'Build', provider:'terminal'};
  assert.equal(duoSession(card).status, 'idle');
  const working = duoSession({...card, role:'orchestrator', status:'working'});
  assert.equal(working.role, 'orchestrator');
  assert.equal(working.status, 'working');
  assert.equal(duoSession({...card, status:'idle', turnCompleted:true}).turnCompleted, true);
});

test('revoking control releases temporary folder handles and keeps visible Files cards readable', async () => {
  const settings = initial();
  const shared = {rootType:'folder', folderPath:'/project'};
  settings.fileCards = [{id:'project-card', root:shared}];
  const closed = [];
  const doc = new DuoDocumentService({get:() => settings}, async (channel, [arg]) => {
    if (channel === IPC.filesRegisterRoot) return {rootId:arg.folderPath, folderPath:arg.folderPath};
    if (channel === IPC.filesCloseRoot) closed.push(arg);
    if (channel === IPC.filesList) return [];
  }, undefined, () => {}, async () => null);
  for (const folder of [shared, {rootType:'folder', folderPath:'/temporary'}]) {
    await doc.resource(IPC.filesRegisterRoot, [folder], () => true, true);
  }
  doc.revokeControl();
  assert.deepEqual(closed, ['/temporary']);
  assert.equal(doc.terminalDirectory('/temporary'), undefined);
  assert.deepEqual(await doc.resource(IPC.filesList, ['/project',''], () => false, false), {value:[]});
  doc.clear();
  assert.deepEqual(closed, ['/temporary','/project']);
});

test('discard an in-flight local skin read when the guest changes rooms', async () => {
  const pack = {id:'test-pack', bundledSha256:'same-digest'};
  const state = {role:'guest', documentSync:true, workspaceId:'first'};
  const document = {settings:pickDuoSettings(initial()), materials, plugins:[], browser};
  const started = Promise.withResolvers();
  const read = Promise.withResolvers();
  const router = createDuoDocumentRouter(async (channel) => {
    if (channel === IPC.settingsGet) return initial();
    if (channel === IPC.pixelSkinsList) return [pack];
    if (channel === IPC.duoCommand) return {state, snapshot:{result:{value:[pack]}}};
    if (channel === IPC.pixelSkinsReadAsset) { started.resolve(); return read.promise; }
    assert.fail('Unexpected IPC call');
  }, () => {});
  await router.accept({state, snapshot:{document}});
  const pending = router.invoke(IPC.pixelSkinsReadAsset, pack.id, 'minimal_idle');
  await started.promise;
  await router.accept({state:{...state,workspaceId:'second'}, snapshot:{document}});
  read.resolve(new Uint8Array([1]));
  await assert.rejects(pending, /workspace changed/);
});

test('a failed chunk releases only its host slot before the next read', async () => {
  const bytes = new Uint8Array(600000).fill(11);
  const service = new DuoDocumentService({get:initial}, async () => bytes);
  const read = (channel, args) => service.resource(channel, args, () => false, false);
  const other = await Promise.all(Array.from({length:7}, () => read(IPC.pixelSkinsReadAsset, ['other','background'])));
  const state = {role:'guest', workspaceId:'transfer-room', documentSync:true};
  let fail = true;
  const router = createDuoDocumentRouter(async (channel, request) => {
    if (channel === IPC.settingsGet) return initial();
    if (request.channel === 'chunk' && fail) { fail = false; throw Error('interrupted chunk'); }
    return {state, snapshot:{result:await read(request.channel, request.args)}};
  }, () => {});
  await router.accept({state, snapshot:{document:{settings:pickDuoSettings(initial()), materials, plugins:[], browser}}});
  await assert.rejects(router.resource(IPC.pixelSkinsReadAsset, ['frame','background']), /interrupted chunk/);
  assert.deepEqual(await router.resource(IPC.pixelSkinsReadAsset, ['replacement','background']), bytes);
  for (const transfer of other) assert.equal((await read('chunk', [transfer.chunk, transfer.data.length])).chunk, transfer.chunk);
});

test('a skin cache key must match the source before local or guest IO starts', async () => {
  const document = {settings:pickDuoSettings(initial()), materials, plugins:[], browser};
  const local = {role:'idle'};
  const remote = workspaceId => ({role:'guest', documentSync:true, workspaceId});
  let reads = 0;
  const router = createDuoDocumentRouter(async (channel) => {
    if (channel === IPC.pixelSkinsReadAsset) { reads++; return new Uint8Array([7]); }
    if (channel === IPC.settingsGet) return initial();
    if (channel === IPC.materialsSnapshot) return materials;
    if (channel === IPC.browserGetState) return browser;
    throw Error('unexpected asset IO');
  }, () => {});
  const scoped = source => router.invoke(IPC.pixelSkinsReadAsset, 'pack', 'background', source);
  await router.accept({state:remote('A'), snapshot:{document}});
  await router.accept({state:remote('B')});
  await assert.rejects(scoped('A'), /workspace changed/);
  await assert.rejects(scoped('B'), /workspace changed/);
  await router.accept({state:remote('B'), snapshot:{document}});
  await assert.rejects(scoped('A'), /workspace changed/);
  await assert.rejects(scoped('local'), /workspace changed/);
  await router.accept({state:local});
  await assert.rejects(scoped('B'), /workspace changed/);
  assert.equal(reads, 0);
  assert.deepEqual(await scoped('local'), new Uint8Array([7]));
});

test('a guest reads shared text from the host but cannot save it or touch its drafts', async () => {
  const content = {text:'{"from":"host"}\n', hash:'h1', eol:'lf', bom:false, editable:true, byteSize:17};
  const hostCalls = [];
  const service = new DuoDocumentService({get:initial}, async (channel, args) => {
    hostCalls.push({channel, args});
    if (channel === IPC.materialsReadText) return {ok:true, content};
    throw Error('unexpected host capability ' + channel);
  });
  const hostOnly = [
    [IPC.materialsSaveText, ['m1', {baseHash:'h1', text:'guest'}]],
    [IPC.materialsReadDraft, ['m1']],
    [IPC.materialsWriteDraft, ['m1', {baseHash:'h1', text:'guest'}]],
    [IPC.materialsDiscardDraft, ['m1']]
  ];
  assert.deepEqual(await service.resource(IPC.materialsReadText, ['m1', null], () => false, false), {value:{ok:true, content}});
  for (const [channel, args] of hostOnly) await assert.rejects(service.resource(channel, args, () => true, true), /not shared/);

  const state = {role:'guest', workspaceId:'text-room', documentSync:true};
  const router = createDuoDocumentRouter(async (channel, request) => {
    if (channel === IPC.settingsGet) return initial();
    if (channel === IPC.duoCommand) return {state, snapshot:{result:await service.resource(request.channel, request.args, () => false, false)}};
    throw Error('guest-local capability ' + channel);
  }, () => {});
  await router.accept({state, snapshot:{document:{settings:pickDuoSettings(initial()), materials, plugins:[], browser}}});
  assert.deepEqual(await router.invoke(IPC.materialsReadText, 'm1', null), {ok:true, content});
  for (const [channel, args] of hostOnly) await assert.rejects(router.invoke(channel, ...args), /хозяином/);
  assert.deepEqual(hostCalls, [
    {channel:IPC.materialsReadText, args:['m1', null]},
    {channel:IPC.materialsReadText, args:['m1', null]}
  ]);
});

test('Duo rechecks shared media and plugin membership before sending later chunks', async () => {
  let settings = { ...initial(), mediaPath: '/background.png', pluginCanvas: [{ pluginId: 'shared' }] };
  const contents = 'x'.repeat(600000);
  const doc = new DuoDocumentService({ get: () => settings }, async () => contents,
    async () => new Response(contents), () => {}, async () => null);
  const guest = () => true;
  const transfers = await Promise.all([
    doc.resource(IPC.mediaRead, ['/background.png'], guest, true),
    doc.resource(IPC.pluginsPlaylistsWrite, ['shared'], guest, true),
    doc.resource('protocol', ['canvastty-plugin://shared/icon.png'], guest, true)
  ]);
  settings = { ...settings, mediaPath: '/new.png', pluginCanvas: [] };
  for (const { chunk, data } of transfers) {
    await assert.rejects(doc.resource('chunk', [chunk, data.length], guest, true), /revoked/);
    await assert.rejects(doc.resource('chunk', [chunk, data.length], guest, true), /expired/);
  }
});

test('only the originating Duo participant can consume or abandon a transfer', async () => {
  const doc = new DuoDocumentService({ get: () => ({ ...initial(), mediaPath: '/shared.png' }) },
    async () => 'x'.repeat(600000), async () => new Response(''), () => {}, async () => null);
  const request = (channel, args, owner) => doc.resource(channel, args, () => true, true, () => true, owner);
  const first = await request(IPC.mediaRead, ['/shared.png'], 'host');
  await request('chunk-abandon', [first.chunk], 'guest:1:2');
  await assert.rejects(request('chunk', [first.chunk, first.data.length], 'guest:1:2'), /expired/);
  const last = await request('chunk', [first.chunk, first.data.length], 'host');
  assert.equal(first.data.length + last.data.length, first.total);
});

test('Duo folder sharing scopes both card paths and edits only visible cards', async t => {
  const p = pair(t);
  const shared = await mkdtemp(join(tmpdir(), 'duo-shared-'));
  t.after(() => rm(shared, {recursive:true, force:true}));
  p.doc.setSharedFolders([shared]);
  const visible = {id:'visible', root:{rootType:'folder', folderPath:shared}, folderPath:null};
  const cardPathOnly = {id:'card-folder', root:{rootType:'folder'}, folderPath:shared};
  const hidden = {id:'hidden', root:{rootType:'folder', folderPath:tmpdir()}, folderPath:shared};
  const hiddenDisplay = {...visible, id:'hidden-display', folderPath:tmpdir()};
  p.set({fileCards:[visible, cardPathOnly, hidden, hiddenDisplay]});
  const snapshot = (await p.doc.snapshot()).settings;
  assert.deepEqual(snapshot.fileCards, [visible, cardPathOnly]);
  const edit = ops => p.doc.edit(ops, () => true);
  await assert.rejects(edit([{key:'fileCards', id:hidden.id, before:hidden, after:null}]), /outside/);
  const mixed = {...hidden, id:'mixed'};
  await assert.rejects(edit(duoSettingsOps(snapshot, {fileCards:[visible, cardPathOnly, mixed]})), /outside/);
  const renamed = {...cardPathOnly, label:'Project'};
  const initialized = {...cardPathOnly, id:'guest-registered', label:'Guest folder'};
  await edit(duoSettingsOps(snapshot, {fileCards:[visible, renamed, initialized]}));
  assert.deepEqual(p.get().fileCards, [visible, renamed, hidden, hiddenDisplay, initialized]);
});

test('Duo lists only registered and currently readable Files roots', async () => {
  const local = {rootId:'host-only', folderPath:'/local'};
  const shared = {rootId:'duo-folder', folderPath:'/shared'};
  const settings = initial();
  const doc = new DuoDocumentService({get:() => settings}, async channel => {
    if (channel === IPC.filesRegisterRoot) return shared;
    if (channel === IPC.filesListRoots) return [local, shared];
  }, async () => new Response(), () => {}, async () => null);
  const request = (channel, args = []) => doc.resource(channel, args, () => true, true);
  assert.deepEqual((await request(IPC.filesListRoots)).value, []);
  await request(IPC.filesRegisterRoot, [{rootType:'folder', folderPath:shared.folderPath}]);
  assert.deepEqual((await request(IPC.filesListRoots)).value, [shared]);
  doc.setSharedFolders([]);
  assert.deepEqual((await request(IPC.filesListRoots)).value, []);
});

test('a shared Markdown file renders its embedded APNG in the Files preview', async t => {
  const shared = await mkdtemp(join(tmpdir(), 'duo-apng-'));
  t.after(() => rm(shared, {recursive:true, force:true}));
  const fixture = await readFile(new URL('./fixtures/live-skins/frame.apng', import.meta.url));
  const dataUrl = `data:image/apng;base64,${fixture.toString('base64')}`;
  const relativePath = 'preview.md';
  await writeFile(join(shared, relativePath), `![Animated preview](${dataUrl})`);

  const files = new FileAccessService({resolveSessionCwd: () => undefined});
  const doc = new DuoDocumentService({get: initial}, async (channel, args) => {
    if (channel === IPC.filesRegisterRoot) return files.registerRoot(args[0]);
    if (channel === IPC.filesRead) return files.read(args[0], args[1]);
    throw Error('Unexpected capability: ' + channel);
  }, async () => new Response(), () => {}, async () => null);
  doc.setSharedFolders([shared]);

  const request = async (channel, args) => (await doc.resource(channel, args, () => false, false)).value;
  const root = await request(IPC.filesRegisterRoot, [{rootType:'folder', folderPath:shared}]);
  const result = await request(IPC.filesRead, [root.rootId, relativePath]);
  const viewer = classifyFileRead(result, relativePath);
  assert.equal(viewer.renderKind, 'markdown');
  const html = renderToStaticMarkup(createMarkdownElement(viewer.content));
  assert.ok(html.includes(`<img src="${dataUrl}" alt="Animated preview"`), 'the APNG bytes and MIME type reach the rendered img');
});

test('guest agent recheck refreshes private settings without replacing shared notes on the next save', async t => {
  const p = pair(t);
  await connect(p, true);
  const hostNotes = initial().stickyNotes;
  const guestLocal = {...initial(), locale:'en', stickyNotes:[note('guest-private')], homeLauncherProviders:['claude']};
  const router = createDuoDocumentRouter(async (channel, request) => {
    if (channel === IPC.settingsGet) return {...guestLocal, homeLauncherProviders:['codex']};
    if (channel === IPC.materialsSnapshot) return materials;
    if (channel === IPC.browserGetState) return browser;
    if (channel === IPC.duoCommand) return p.guest.command(request);
    if (channel === IPC.agentsRecheck) return {availability:{claude:true}, settings:guestLocal};
    throw Error('Unexpected local capability ' + channel);
  }, () => {});
  await router.invoke(IPC.duoCommand, {action:'snapshot'});
  const rechecked = await router.invoke(IPC.agentsRecheck);
  assert.deepEqual(rechecked.availability, {claude:true});
  assert.deepEqual(rechecked.settings.stickyNotes, hostNotes);
  assert.deepEqual(rechecked.settings.homeLauncherProviders, ['claude']);
  assert.equal(rechecked.settings.locale, 'en');

  await router.invoke(IPC.settingsUpdate, {stickyNotes:[...rechecked.settings.stickyNotes, note('c', 'Added')]});
  assert.deepEqual(p.get().stickyNotes, [...hostNotes, note('c', 'Added')]);
});
