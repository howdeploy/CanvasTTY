import assert from 'node:assert/strict';
import test from 'node:test';
import {CanvasDuoService,parseDuoInvite} from '../src/main/services/CanvasDuoService.ts';
import {validSurfaceInputs,validSurfaceFrame} from '../src/shared/duoSurface.ts';
import {fileURLToPath} from 'node:url';
import {buildSync} from 'esbuild';
import {browserServiceHarness} from './fixtures/browser-service-harness.mjs';
// The real port uses Electron types and TS parameter properties. Bundle it with
// the installed project compiler, then exercise it with fake Electron handles.
const surfaceModule=buildSync({entryPoints:[fileURLToPath(new URL('../src/main/services/DuoCanvasSurface.ts',import.meta.url))],bundle:true,platform:'node',format:'esm',write:false,
 define:{'process.platform':'"darwin"'},logLevel:'silent'}).outputFiles[0].text;
const {DuoCanvasSurface}=await import('data:text/javascript;base64,'+Buffer.from(surfaceModule).toString('base64'));
function pair(t){
  const cards=[],actions=[];let controls=0,releases=0,gate=()=>true,pause;
  const surface={action:async(name,allowed)=>{assert.ok(allowed());actions.push(name);},capture:async()=>({id:'frame',at:Date.now(),viewport:{x:0,y:32,width:1280,height:720},image:'data:image/jpeg;base64,AA',layers:[]}),input:async(id,events,authorized)=>{gate=authorized;if(pause)await pause;assert.ok(authorized());controls+=events.length;},release:()=>{releases++;}};
  const terminals={listMetadata:()=>cards,create:r=>{const c={...r,id:'created-'+cards.length,title:'real host',size:{width:700,height:400},exitCode:null};cards.push(c);return c;},readBuffer:()=>{throw Error('Full canvas does not poll hidden terminal buffers');},geometry:()=>({cols:80,rows:24}),inputChecked:()=>true};
  const host=new CanvasDuoService(terminals,{surface});const guest=new CanvasDuoService({...terminals,listMetadata:()=>[],create:()=>{throw Error('must not create locally');}});
  t.after(()=>Promise.all([host.stop(),guest.stop()]));
  return {host,guest,cards,surface,actions,controls:()=>controls,releases:()=>releases,gate:()=>gate(),pause:p=>pause=p};
}
async function connect(p,manage=false){
  const started=await p.host.command({action:'host',transport:'lan',selected:[],controlled:[],fullCanvas:true,manage});
  const invite=parseDuoInvite(started.state.invites[0]);invite.host='127.0.0.1';
  return p.guest.command({action:'join',invite:'canvasduo://'+Buffer.from(JSON.stringify(invite)).toString('base64url')});
}
test('full Canvas starts without a terminal; all existing and newly created host terminals stay in that same workspace',async t=>{
 const p=pair(t);const joined=await connect(p,true);assert.equal(joined.state.fullCanvas,true);assert.equal(joined.snapshot.cards.length,0);
 p.cards.push({id:'host-created',title:'Host agent',provider:'codex',position:{x:10,y:20},size:{width:700,height:400},exitCode:null});
 const next=await p.guest.command({action:'snapshot'});assert.equal(next.snapshot.cards[0].id,'host-created');
 const created=await p.guest.command({action:'create',x:90,y:50});assert.equal(p.cards.length,2);assert.equal(created.snapshot.cards.length,2);
 await p.guest.command({action:'comment',cardId:'canvas',text:'Board note from guest'});
 assert.equal((await p.host.command({action:'snapshot'})).snapshot.comments[0].text,'Board note from guest');
});
test('read-only can see the live complete surface but cannot inject input; host grant and revoke are enforced at delivery',async t=>{
 const p=pair(t);await connect(p);
 assert.equal((await p.guest.command({action:'surface'})).snapshot.surface.id,'frame');
 const input={action:'surface-input',frameId:'frame',events:[{type:'text',text:'shared'}]};
 await assert.rejects(p.guest.command(input),/not granted/);assert.equal(p.controls(),0);
 await p.host.command({action:'select',selected:[],controlled:[],manage:true});await p.guest.command(input);assert.equal(p.controls(),1);assert.equal(p.gate(),true);
 await p.host.command({action:'select',selected:[],controlled:[],manage:false});assert.equal(p.gate(),false);assert.ok(p.releases()>0);
 await assert.rejects(p.guest.command(input),/not granted/);
});
test('revocation while input awaits delivery invalidates the authorization closure',async t=>{
 const p=pair(t);await connect(p,true);let resolve;p.pause(new Promise(r=>resolve=r));
 const sending=p.guest.command({action:'surface-input',frameId:'frame',events:[{type:'text',text:'must not arrive'}]});
 await new Promise(r=>setTimeout(r,30));await p.host.command({action:'select',selected:[],controlled:[],manage:false});resolve();
 await assert.rejects(sending);assert.equal(p.controls(),0);
});
test('whole input batch is validated before any event reaches a widget',async t=>{
 const p=pair(t);await connect(p,true);
 for(const events of [[{type:'mouseDown',x:NaN,y:.2}],[{type:'text',text:'valid'},{type:'shell',command:'bad'}],[{type:'keyDown',key:'x',modifiers:['command']}],Array(33).fill({type:'release'}),[{type:'text',text:'x'.repeat(4097)}]]){
  assert.equal(validSurfaceInputs(events),false);await assert.rejects(p.guest.command({action:'surface-input',frameId:'frame',events}),/Invalid/);
 }
 assert.equal(p.controls(),0);
 assert.equal(validSurfaceInputs([{type:'mouseDown',x:.2,y:.3,button:'left',buttons:1},{type:'mouseMove',x:.6,y:.7,buttons:1},{type:'mouseUp',x:.6,y:.7,buttons:0},{type:'text',text:'Заметка 🌍'},{type:'release'}]),true);
});
test('stop during capture prevents an old frame from reactivating a disconnected guest',async t=>{
 const p=pair(t);await connect(p,true);let resolve;p.surface.capture=()=>new Promise(r=>resolve=r);
 const pending=p.guest.command({action:'surface'});await new Promise(r=>setTimeout(r,30));await p.guest.command({action:'stop'});
 resolve({id:'old',image:'old',layers:[],at:Date.now(),viewport:{x:0,y:0,width:1,height:1}});await assert.rejects(pending,/changed|closed|disconnected/);assert.equal(p.guest.state().role,'idle');
});

test('shared frames cannot load remote URLs, local files, SVG or unbounded native layers',()=>{
 const f={id:'frame',at:1,viewport:{x:0,y:32,width:1280,height:720},image:'data:image/jpeg;base64,AA==',layers:[]};
 assert.ok(validSurfaceFrame(f));
 for(const bad of [{...f,image:'https://tracker.invalid/pixel'},{...f,image:'file:///secret'},{...f,image:'data:image/svg+xml,bad'},{...f,layers:[{x:0,y:0,width:2,height:1,image:f.image}]}])assert.equal(validSurfaceFrame(bad),false);
});

test('native HUD pixels blend once above browser pixels',()=>{
 const code=buildSync({entryPoints:[fileURLToPath(new URL('../src/main/services/DuoNativeCanvasLayers.ts',import.meta.url))],
   bundle:true,external:['electron'],platform:'node',format:'cjs',write:false,logLevel:'silent'}).outputFiles[0].text;
 const module={exports:{}};
 const bitmap=(values,width)=>({getSize:()=>({width,height:1}),toBitmap:()=>Buffer.from(values),
   resize:requested=>{assert.deepEqual({width:requested.width,height:requested.height},{width,height:1});return bitmap(values,width);}});
 const requireElectron=name=>{
   assert.equal(name,'electron');
   return {nativeImage:{createFromBitmap:(pixels,{width})=>bitmap(pixels,width)}};
 };
 new Function('require','module','exports',code)(requireElectron,module,module.exports);
 const {compositeDuoNativeLayers}=module.exports;
 const base=bitmap([0,0,255,255,0,0,255,255,0,0,255,255],3);
 const browser=bitmap([0,255,0,255,0,255,0,255,0,255,0,255],3);
 const hud=bitmap([128,0,0,128],1);
 const result=compositeDuoNativeLayers(base,[{x:0,y:0,width:1,height:1,image:browser},
   {x:1/3,y:0,width:1/3,height:1,image:hud}]);
 assert.deepEqual([...result.toBitmap()],[0,255,0,255,128,127,0,255,0,255,0,255]);
});

test('shared dock actions use the host UI and cannot name arbitrary operations',async t=>{
 const p=pair(t);await connect(p);
 await assert.rejects(p.guest.command({action:'surface-action',name:'note'}),/not granted/);
 await p.host.command({action:'select',selected:[],controlled:[],manage:true});
 for(const name of ['note','terminal','home'])await p.guest.command({action:'surface-action',name});
 assert.deepEqual(p.actions,['note','terminal','home']);
 await assert.rejects(p.guest.command({action:'surface-action',name:'settings-secret'}),/Invalid/);
});

function electronSurface({fullscreen=false,workspace={x:0,y:32,width:1000,height:700}}={}){
 const events=[],text=[],captures=[];let minimized=false,nativeVisible=true,blocked=false,onCapture;
 const contents=name=>({isDestroyed:()=>false,focus:()=>{},sendInputEvent:e=>events.push({target:name,...e}),insertText:async value=>text.push({target:name,value})});
 const main=contents('canvas'),page=contents('browser');
 Object.assign(main,{getZoomFactor:()=>1,executeJavaScript:async script=>script.includes('getBoundingClientRect')&&!script.includes('elementFromPoint')?workspace:blocked,capturePage:async bounds=>{
   captures.push(bounds);onCapture?.();
   return {isEmpty:()=>false,getSize:()=>({width:bounds.width,height:bounds.height}),toJPEG:()=>Buffer.from('JPEG')};
 }});
 const owner={webContents:main,isDestroyed:()=>false,isMinimized:()=>minimized,isFullScreen:()=>fullscreen,
   getContentBounds:()=>({x:0,y:0,width:1000,height:800}),focus:()=>{}};
 const browser={duoCapture:async(_viewport,image)=>({image,layers:[]}),duoInputTarget:(x,y)=>nativeVisible&&x>=500?{contents:page,offsetX:500,offsetY:100}:null,
   isDuoNativeTargetVisible:contents=>nativeVisible&&contents===page};
 return {surface:new DuoCanvasSurface(()=>owner,browser),events,text,captures,minimize:()=>{minimized=true;},hideNative:()=>{nativeVisible=false;},
   setBlocked:value=>{blocked=value;},leaveFullscreen:()=>{fullscreen=false;},duringCapture:callback=>{onCapture=callback;}};
}

test('Duo excludes the titlebar even during fullscreen transition before the renderer updates',async()=>{
 const p=electronSurface({fullscreen:true,workspace:{x:0,y:0,width:1000,height:700}});
 const old=await p.surface.capture();
 assert.equal(old.viewport.y,0);
 p.leaveFullscreen();
 await assert.rejects(p.surface.input(old.id,[{type:'mouseDown',x:.65,y:.01}]),/недоступно/);
 assert.deepEqual(p.events,[]);
 const current=await p.surface.capture();
 assert.deepEqual(current.viewport,{x:0,y:32,width:1000,height:668});
 assert.deepEqual(p.captures.at(-1),current.viewport);
 assert.notEqual(current.id,old.id);

 const pending=electronSurface({fullscreen:true,workspace:{x:0,y:0,width:1000,height:700}});
 pending.duringCapture(pending.leaveFullscreen);
 await assert.rejects(pending.surface.capture(),/geometry changed/);
});

test('full canvas Duo blocks stale input over native footer and comments and protects local HUD focus', async (t) => {
  const {
    DuoCanvasSurface, FakeWindow, FakeContents, FakeContentsView,
    installBrowserCanvasHud, requestBrowserCanvasHudWindow, setBrowserCanvasHudLayout
  } = await browserServiceHarness(t, { platform: 'darwin' });
  const owner = new FakeWindow();
  const events = [];
  const inserted = [];
  owner.focus = () => undefined;
  owner.webContents.executeJavaScript = async script => script.includes('getBoundingClientRect') && !script.includes('elementFromPoint')
    ? { x: 0, y: 32, width: 1100, height: 768 } : false;
  owner.webContents.capturePage = async bounds => ({
    isEmpty: () => false, getSize: () => bounds, toJPEG: () => Buffer.from('JPEG')
  });
  owner.webContents.sendInputEvent = event => events.push(event);
  owner.webContents.insertText = async text => inserted.push(text);
  installBrowserCanvasHud(owner, {
    createView: webContents => new FakeContentsView({ webContents }),
    attachInput: () => undefined
  });
  const mountPanel = id => {
    const frameName = requestBrowserCanvasHudWindow(owner, id);
    assert.ok(frameName);
    const guest = new FakeContents();
    owner.webContents.windowOpenHandler({ url: 'about:blank', frameName }).createWindow({ webContents: guest });
    return guest;
  };
  const surface = new DuoCanvasSurface(() => owner, {
    duoCapture: async (_bounds, image) => ({ image, layers: [] }),
    duoInputTarget: () => null
  });
  const old = await surface.capture();
  mountPanel('duo-footer');
  const comments = mountPanel('duo-comments');
  setBrowserCanvasHudLayout(owner, [
    { id: 'duo-footer', x: 0, y: 738, width: 1100, height: 62 },
    { id: 'duo-comments', x: 550, y: 590, width: 400, height: 135 }
  ], 1);
  for (const y of [.75, .99]) {
    await assert.rejects(surface.input(old.id, [{ type: 'mouseDown', x: .6, y }]), /недоступно/);
  }
  assert.deepEqual(events, []);
  const current = await surface.capture();
  assert.deepEqual(current.viewport, { x: 0, y: 32, width: 1100, height: 706 });
  assert.notEqual(current.id, old.id);
  await surface.input(current.id, [{ type: 'mouseDown', x: .2, y: .2 }, { type: 'mouseUp', x: .2, y: .2 }]);
  assert.deepEqual(events.map(event => event.type), ['mouseMove', 'mouseDown', 'mouseUp']);
  comments.focus();
  await assert.rejects(surface.input(current.id, [{ type: 'text', text: 'no remote input while local panel has focus' }]), /недоступно/);
  assert.deepEqual(inserted, []);
});

test('new native browser target receives enter before press, owns its drag outside bounds and receives real text and Return',async()=>{
 const p=electronSurface(),frame=await p.surface.capture();
 await p.surface.input(frame.id,[{type:'mouseDown',x:.6,y:.5,button:'left',buttons:1},{type:'mouseMove',x:.2,y:.5,buttons:1},{type:'mouseUp',x:.2,y:.5,buttons:0},{type:'text',text:'Общий ввод'},{type:'keyDown',key:'Enter'},{type:'keyUp',key:'Enter'}]);
 assert.deepEqual(p.events.slice(0,2).map(e=>[e.target,e.type]),[['browser','mouseMove'],['browser','mouseDown']]);
 assert.ok(p.events.slice(0,4).every(e=>e.target==='browser'));
 assert.equal(p.events[2].x,-300);assert.deepEqual(p.text,[{target:'browser',value:'Общий ввод'}]);
 assert.deepEqual(p.events.slice(-3).map(e=>[e.type,e.keyCode]),[['keyDown','Return'],['char','\r'],['keyUp','Return']]);
});
test('rejecting a guest pointer releases its drag and routes the next move to the current surface', async () => {
  const p = electronSurface();
  const frame = await p.surface.capture();
  await p.surface.input(frame.id, [{ type: 'mouseDown', x: .6, y: .5, button: 'left' }]);
  p.setBlocked(true);
  await assert.rejects(p.surface.input(frame.id, [{ type: 'mouseUp', x: .2, y: .5 }]), /недоступно/);
  p.setBlocked(false);
  await p.surface.input(frame.id, [{ type: 'mouseMove', x: .2, y: .5 }]);
  assert.deepEqual(p.events.map(event => [event.target, event.type]), [
    ['browser', 'mouseMove'], ['browser', 'mouseDown'], ['browser', 'mouseUp'], ['canvas', 'mouseMove']
  ]);
});

test('minimized host rejects old-frame input; releasing a held drag and modifier sends the matching releases',async()=>{
 const p=electronSurface(),frame=await p.surface.capture();
 await p.surface.input(frame.id,[{type:'mouseDown',x:.2,y:.2,button:'left',buttons:1},{type:'keyDown',key:'Shift'}]);
 p.surface.release();assert.deepEqual(p.events.slice(-2).map(e=>[e.type,e.keyCode??e.button]),[['mouseUp','left'],['keyUp','Shift']]);
 p.minimize();const before=p.events.length;
 await assert.rejects(p.surface.input(frame.id,[{type:'mouseDown',x:.2,y:.2}]),/hidden|geometry/);assert.equal(p.events.length,before);
});

test('hiding a native surface releases its captured input before delivering new text',async()=>{
 const p=electronSurface(),frame=await p.surface.capture();
 await p.surface.input(frame.id,[{type:'mouseDown',x:.6,y:.5,button:'left',buttons:1},{type:'keyDown',key:'Shift'}]);
 p.hideNative();
 await assert.rejects(p.surface.input(frame.id,[{type:'text',text:'must stay out of the hidden page'}]),/no longer visible/);
 assert.deepEqual(p.text,[]);
 assert.deepEqual(p.events.slice(-2).map(e=>[e.target,e.type,e.keyCode??e.button]),[['browser','mouseUp','left'],['browser','keyUp','Shift']]);
});
