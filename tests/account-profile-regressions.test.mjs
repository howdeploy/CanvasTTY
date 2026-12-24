import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, mkdir, writeFile, rm, chmod } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { TerminalManager } from '../src/main/services/TerminalManager.ts';
import { TerminalSessionStore } from '../src/main/services/TerminalSessionStore.ts';
import { SettingsStore } from '../src/main/services/SettingsStore.ts';
import { isolationPaths } from '../src/main/services/isolation/isolationPaths.ts';
import { accountProfileCli } from '../src/main/services/agentAccountProfiles.ts';
import { listProviderDirectory } from '../src/main/services/providerDirectory.ts';
import { EnvironmentRegistry } from '../src/main/services/EnvironmentRegistry.ts';
import { availableRegistry, fakeSpawner } from './helpers/terminal.mjs';
import { importWithFakeReact, findAll, tick } from './helpers/fake-react.mjs';
const profile=(id,homePath,extra={})=>({id,name:`Account ${id}`,provider:'codex',homePath,launcherEnabled:true,limitsEnabled:true,...extra});
const request=(accountProfileId,extra={})=>({provider:'codex',profile:'normal',cwd:process.cwd(),position:{x:0,y:0},...(accountProfileId?{accountProfileId}:{}),...extra});
function manager(profiles,calls,directory){const m=new TerminalManager(()=>{},availableRegistry(),undefined,undefined,true,fakeSpawner(calls));m.configureAccountProfiles(()=>profiles);if(directory)m.configureSessionPersistence(new TerminalSessionStore(directory),'continue');return m;}
async function waitFor(fn){const until=Date.now()+2000;while(Date.now()<until){if(await fn())return;await new Promise(r=>setTimeout(r,5));}throw Error('fixture timed out');}

test('inherited local accounts reject plugin environments before preparation or child registration',async()=>{
 const dir=await mkdtemp(join(tmpdir(),'profile-repro-env-'));const calls=[];const m=manager([profile('a',join(dir,'a'))],calls,dir);let prepares=0;
 const reg=new EnvironmentRegistry({providers:()=>[{pluginId:'com.fixture.env',pluginName:'Fixture',serviceId:'env',kinds:[{kind:'box',label:'Box',fields:[]}],secrets:false}],secret:async()=>null,call:async(_p,_s,method,params)=>{
  if(method.endsWith('.prepare')){prepares++;return {ref:{box:'one'},label:'Box'};}
  if(method.endsWith('.wrap'))return {command:'/bin/true',args:[],cwd:params.cwd};
  if(method.endsWith('.resume'))return {ok:true};return {};
 }});m.configureEnvironments(reg);
 try{
  await m.restorePersistedSessions();const parent=m.create(request('a'));
  let child,earlyError=null;try{child=m.create(request(undefined,{role:'subagent',parentSessionId:parent.id,environment:{pluginId:'com.fixture.env',kind:'box'}}));}catch(e){earlyError=e.message;}
  if(child)await waitFor(()=>m.getMetadata(child.id)?.status==='failed');
  const live=child?m.getMetadata(child.id):null;
  await m.shutdown();const restored=await new TerminalSessionStore(dir).load();
  assert.match(earlyError, /local account profile cannot be combined/);
  assert.equal(child, undefined);
  assert.equal(calls.length, 1, 'only the parent PTY starts');
  assert.equal(prepares,0,'incompatible local account must be rejected before environment preparation');
  assert.equal(restored.length, 1, 'the persisted parent is intact');
 }finally{await m.shutdown();await rm(dir,{recursive:true,force:true});}
});

test('closed restored homes leave the isolation inventory and permit a replacement parent home',async()=>{
 const dir=await mkdtemp(join(tmpdir(),'profile-repro-restore-'));const a=profile('a',join(dir,'accounts','old'));let initial,restored;
 try{
  await mkdir(a.homePath,{recursive:true});initial=manager([a],[],dir);await initial.restorePersistedSessions();initial.create(request('a'));await initial.shutdown();
  restored=manager([],[],dir);await restored.restorePersistedSessions();const card=restored.list()[0];assert.ok(card);restored.dispose(card.id);
  const inventory=restored.accountProfilesForIsolation().map(p=>p.homePath);let blocked=null;
  try{isolationPaths({provider:'codex',cwd:process.cwd(),sessionTemp:join(dir,'temp'),env:{HOME:join(dir,'home'),CODEX_HOME:join(dir,'accounts')},hostEnvironment:{HOME:join(dir,'home')},userDataPath:join(dir,'app'),sessionId:'replacement',accountHomes:inventory,namedAccount:true});}catch(e){blocked=e.message;}
  assert.equal(blocked,null,'a closed, removed account must not block a replacement home');
 }finally{await initial?.shutdown();await restored?.shutdown();await rm(dir,{recursive:true,force:true});}
});

test('deleted explicit executables are unavailable despite a fallback on PATH',async()=>{
 const dir=await mkdtemp(join(tmpdir(),'profile-repro-cli-'));const beforePath=process.env.PATH;
 try{
  const bin=join(dir,'bin');await mkdir(bin);await writeFile(join(bin,'codex'),'#!/bin/sh\nexit 0\n');await chmod(join(bin,'codex'),0o755);
  const executable=join(dir,'custom-codex');await writeFile(executable,'#!/bin/sh\nexit 0\n');await chmod(executable,0o755);process.env.PATH=bin;
  const a=profile('a',join(dir,'a'),{binaryPath:executable});accountProfileCli(availableRegistry(),a);await rm(executable);
  let error=null;try{accountProfileCli(availableRegistry(),a);}catch(e){error=e.message;}
  const entry=listProviderDirectory({cli:(id,p)=>id==='codex'?accountProfileCli(availableRegistry(),p).state:'unavailable',limits:()=>null},[],a).providers.find(p=>p.id==='codex');
  assert.equal(entry.available,false,'provider directory must not promise a CLI whose explicit executable disappeared');
  for (const account of [undefined, {...a, provider:'claude'}]) {
    const unknown=listProviderDirectory({cli:()=>{throw Error('unknown registry');},limits:()=>null},[],account).providers.find(p=>p.id==='codex');
    assert.equal(unknown.installed,null);
  }
 }finally{process.env.PATH=beforePath;await rm(dir,{recursive:true,force:true});}
});

test('nested account homes named ..b and ... are refused like ordinary child directories',async()=>{
 const dir=await mkdtemp(join(tmpdir(),'profile-repro-overlap-'));
 try{
  const a=join(dir,'accounts','a');await mkdir(join(a,'..b'),{recursive:true});await mkdir(join(a,'b'));await mkdir(join(a,'...'));
  const plan=child=>isolationPaths({provider:'codex',cwd:process.cwd(),sessionTemp:join(dir,'temp'),env:{HOME:join(dir,'home'),CODEX_HOME:a},hostEnvironment:{HOME:join(dir,'home')},userDataPath:join(dir,'app'),sessionId:'test',accountHomes:[a,join(a,child)],namedAccount:true});
  let normalError=null,oddError=null,odd;
  try{plan('b');}catch(e){normalError=e.message;}
  try{odd=plan('..b');}catch(e){oddError=e.message;}
  assert.ok(oddError,'a real child named ..b must be rejected like any other nested account home');
  assert.throws(()=>plan('...'), /overlap/);
 }finally{await rm(dir,{recursive:true,force:true});}
});

test('profile save preserves an in-flight limits toggle instead of restoring stale visibility',async t=>{
 const dir=await mkdtemp(join(tmpdir(),'profile-repro-save-'));const store=new SettingsStore(dir,'en','linux',{codex:true});
 const ui=await importWithFakeReact('src/renderer/src/features/settings/AgentAccountProfilesSettings.tsx','AgentAccountProfilesSettings');
 try{
  await store.load();const a=profile('a',join(dir,'a'));await store.update({agentAccountProfiles:[a],homeLimitProviders:['codex'],homeLauncherProviders:['codex'],canvasLauncherItems:['terminal','codex']});
  const stale=store.get(),entered=Promise.withResolvers(),release=Promise.withResolvers();const originalPersist=store.persist.bind(store);let held=true;
  store.persist=async(...args)=>{if(held){held=false;entered.resolve();await release.promise;}return originalPersist(...args);};
  const saving=[];let patch;
  const props={settings:stale,availability:{codex:true,claude:true},onChange:p=>{patch=p;const work=store.update(p);saving.push(work);return work;}};
  let tree;const render=()=>{ui.__flush();tree=ui.__render(ui.AgentAccountProfilesSettings,props);};render();
  findAll(tree,n=>n.type==='button'&&n.props.children==='Edit profile')[0].props.onClick();render();
  findAll(tree,n=>n.type==='input'&&n.props.id?.endsWith('-name'))[0].props.onChange({target:{value:'Renamed A'}});render();
  const toggling=store.update({homeLimitProviders:[]});await entered.promise;
  findAll(tree,n=>n.type==='form')[0].props.onSubmit({preventDefault(){}});assert.equal(saving.length,1);
  release.resolve();const toggled=await toggling;await Promise.all(saving);
  const final=store.get();
  assert.deepEqual(Object.keys(patch), ["agentAccountProfiles"]);
  assert.equal(final.agentAccountProfiles[0].name, "Renamed A");
  assert.deepEqual(final.homeLimitProviders,[],'saving a profile must not undo the preceding queued limits toggle');
 }finally{ui.__unmount();await rm(dir,{recursive:true,force:true});}
});
