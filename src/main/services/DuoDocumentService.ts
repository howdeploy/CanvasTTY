import { randomUUID } from 'node:crypto';
import { realpathSync, statSync } from 'node:fs';
import { basename, sep } from 'node:path';
import { IPC, type AppSettings, type FileCard, type FileLocation, type FileRootDescriptor, type FileRootReference } from '../../shared/contracts';
import { applyDuoSettingsOps, pickDuoSettings, type DuoDocument, type DuoDocumentOp, type DuoDocumentPort } from '../../shared/duoDocument';
import { DUO_RESOURCE_TRANSFER_LIMIT, DUO_FILE_READ_CHANNELS, DUO_READ_CHANNELS, DUO_WRITE_CHANNELS } from '../../shared/duoResources';
import type { DuoFileTransferService } from './DuoFileTransferService';
import { MAX_WALLPAPER_BYTES, MAX_WALLPAPER_PACKAGE_BYTES } from '../../shared/wallpaper';
import { MAX_DUO_RESOURCE_CHARS } from '../../shared/readDuoResource';

const CHUNK = 512_000;
const CHUNK_TTL_MS = 180_000;

function normalizeComparePath(value: string): string {
  if (process.platform !== 'win32') return value;
  const withoutLongPrefix = value.startsWith('\\\\?\\') ? value.slice(4) : value;
  return withoutLongPrefix.toLowerCase();
}

function isContainedPath(root: string, candidate: string): boolean {
  const normalizedRoot = normalizeComparePath(root);
  const normalizedCandidate = normalizeComparePath(candidate);
  if (normalizedCandidate === normalizedRoot) return true;
  const prefix = normalizedRoot.endsWith(sep) ? normalizedRoot : `${normalizedRoot}${sep}`;
  return normalizedCandidate.startsWith(prefix);
}

function isPluginShared(settings: AppSettings, pluginId: string): boolean {
  return settings.pluginCanvas.some(card => card.pluginId === pluginId)
    || settings.homeLayout.some(widget => widget.widgetId.startsWith(`plugin:${pluginId}:`));
}

export class DuoDocumentService implements DuoDocumentPort {
  private chunks = new Map<string, { text: string; at: number; owner: string; allowed: () => boolean }>();
  private fileRoots = new Map<string, FileRootReference>();
  private sharedFolders: string[] | null = null;

  setSharedFolders(paths: readonly string[] | null): void {
    if (paths === null) {
      this.sharedFolders = null;
      return;
    }
    const canonical: string[] = [];
    const seen = new Set<string>();
    for (const raw of paths) {
      if (typeof raw !== 'string' || !raw.trim()) continue;
      try {
        const real = realpathSync(raw);
        if (!statSync(real).isDirectory()) continue;
        const key = normalizeComparePath(real);
        if (seen.has(key)) continue;
        seen.add(key);
        canonical.push(real);
      } catch {
        continue;
      }
    }
    this.sharedFolders = canonical;
    // Release any previously registered root that is outside the updated shared folders.
    for (const [id, reference] of this.fileRoots) {
      if (reference.rootType !== 'folder' || !reference.folderPath || !this.isPathAllowed(reference.folderPath)) {
        this.fileRoots.delete(id);
        void this.invoke(IPC.filesCloseRoot, [id]).catch(() => undefined);
      }
    }
  }

  isPathAllowed(candidatePath: string): string | null {
    if (typeof candidatePath !== 'string' || !candidatePath.trim()) return null;
    let real: string;
    try {
      real = realpathSync(candidatePath);
    } catch {
      return null;
    }
    if (this.sharedFolders === null) return real;
    if (this.sharedFolders.length === 0) return null;
    return this.sharedFolders.some(root => isContainedPath(root, real)) ? real : null;
  }

  private sharedRoot(reference: FileRootReference): boolean {
    if (this.sharedFolders !== null) {
      if (reference.rootType !== 'folder' || typeof reference.folderPath !== 'string' || !reference.folderPath) {
        return false;
      }
      return this.isPathAllowed(reference.folderPath) !== null;
    }
    const cards = this.settings.get().fileCards;
    if (reference.rootType === 'session' && typeof reference.sessionId === 'string' && reference.sessionId) {
      return cards.some(({ root }) => root.rootType === 'session' && root.sessionId === reference.sessionId);
    }
    if (reference.rootType === 'folder' && typeof reference.folderPath === 'string' && reference.folderPath) {
      return cards.some(({ root, folderPath }) => root.rootType === 'folder' && (folderPath ?? root.folderPath) === reference.folderPath);
    }
    return false;
  }

  private rootReadable(id: unknown, authorized: () => boolean): boolean {
    const reference = typeof id === 'string' ? this.fileRoots.get(id) : undefined;
    if (!reference) return false;
    if (this.sharedFolders !== null) {
      return reference.rootType === 'folder'
        && typeof reference.folderPath === 'string'
        && this.isPathAllowed(reference.folderPath) !== null;
    }
    return this.sharedRoot(reference) || authorized();
  }
  terminalDirectory(rootId: string): string | undefined {
    const root = this.fileRoots.get(rootId);
    if (root?.rootType !== 'folder' || !root.folderPath) return undefined;
    if (this.sharedFolders !== null) return this.isPathAllowed(root.folderPath) ?? undefined;
    return root.folderPath;
  }
  private storage=new Map<string,{pluginId:string;key:string;value:unknown;version:number}>();
  private storageVersion=0;
  storageChanged(pluginId:string,key:string,value:unknown):void{
    if(JSON.stringify(value??null).length>64*1024)return;
    const id=pluginId+'\0'+key;this.storage.delete(id);this.storage.set(id,{pluginId,key,value,version:++this.storageVersion});
    let size=0;for(const item of this.storage.values())size+=JSON.stringify(item).length;
    while(this.storage.size>128||size>512_000){const first=this.storage.keys().next().value!;size-=JSON.stringify(this.storage.get(first)).length;this.storage.delete(first);}
  }
  private edits:Promise<unknown>=Promise.resolve();
  constructor(private settings:{get():AppSettings;update(patch:Partial<AppSettings>):Promise<AppSettings>},
    private invoke:(channel:string,args:unknown[])=>Promise<any>,
    private protocol:(request:Request)=>Promise<Response>,
    private changed:(settings:AppSettings)=>void,
    private browserResource:(channel:string,args:unknown[],authorized:()=>boolean)=>Promise<unknown>,private transfers?:DuoFileTransferService){}
  private isSharedFolderCard(card: FileCard): boolean {
    const root = card.root;
    if (root?.rootType !== 'folder') return false;
    const path = root.folderPath ?? card.folderPath;
    return typeof path === 'string'
      && this.isPathAllowed(path) !== null
      && (card.folderPath == null || card.folderPath === path || this.isPathAllowed(card.folderPath) !== null);
  }
  async snapshot():Promise<DuoDocument>{
    const [materials,plugins,browser]=await Promise.all([
      this.invoke(IPC.materialsSnapshot,[]),this.invoke(IPC.pluginsList,[]),this.invoke(IPC.browserGetState,[])
    ]);
    const settings = this.settings.get();
    const picked = pickDuoSettings(settings);
    if (this.sharedFolders !== null) {
      picked.fileCards = (picked.fileCards ?? []).filter(card => this.isSharedFolderCard(card));
    }
    return {settings:picked,materials,plugins,browser,storageEvents:[...this.storage.values()].filter(e=>isPluginShared(settings,e.pluginId))};
  }
  edit(ops:DuoDocumentOp[],authorized:()=>boolean):Promise<void>{
    const task=this.edits.catch(()=>undefined).then(async()=>{
      if(!authorized())throw Error('Shared workspace control was revoked.');
      const current = this.settings.get();
      const patch = applyDuoSettingsOps(current, ops);
      if (this.sharedFolders !== null && patch.fileCards) {
        const editedIds = new Set(ops.filter(op => op.key === 'fileCards').map(op => op.id));
        for (const cards of [current.fileCards, patch.fileCards]) {
          if (cards.some(card => editedIds.has(card.id) && !this.isSharedFolderCard(card))) {
            throw Error("This folder is outside the host's shared folders.");
          }
        }
      }
      if(!authorized())throw Error('Shared workspace control was revoked.');
      const next=await this.settings.update(patch);this.changed(next);
    });this.edits=task;return task;
  }
  async resource(channel:string,args:unknown[],authorized:()=>boolean,manage:boolean, connected:()=>boolean=()=>true, owner='local'):Promise<unknown>{
    if (!connected()) throw Error('Duo session changed.');
    if(typeof channel!=='string'||!Array.isArray(args)||args.length>6||JSON.stringify(args).length>48_000)throw Error('Invalid Canvas resource request.');
    for(const [id,c] of this.chunks)if(Date.now()-c.at>CHUNK_TTL_MS)this.chunks.delete(id);
    if (channel === 'chunk-abandon') {
      if (typeof args[0] !== 'string') throw Error('Invalid transfer ID.');
      if (this.chunks.get(args[0])?.owner === owner) this.chunks.delete(args[0]);
      return {value: null};
    }
    if(channel==='chunk'){
      const [id,offset]=args as [string,number],c=this.chunks.get(id);
      if(!c||c.owner!==owner||!Number.isSafeInteger(offset)||offset<0||offset>=c.text.length)throw Error('Canvas resource expired.');
      if (!c.allowed()) {
        this.chunks.delete(id);
        throw Error('Shared resource access was revoked.');
      }
      c.at = Date.now();
      const data = c.text.slice(offset, offset + CHUNK);
      if (offset + data.length === c.text.length) this.chunks.delete(id);
      return {chunk:id,total:c.text.length,offset,data};
    }
    const reference = args[0] as FileRootReference | null;
    const register = channel === IPC.filesRegisterRoot;
    if (channel === IPC.filesLocations && this.sharedFolders !== null) {
      const scopedLocations: FileLocation[] = this.sharedFolders.map((folderPath, index) => ({
        label: basename(folderPath) || folderPath,
        path: folderPath,
        kind: index === 0 ? 'home' : 'disk'
      }));
      return { value: scopedLocations };
    }
    if (register && this.sharedFolders !== null) {
      if (!reference || reference.rootType !== 'folder' || typeof reference.folderPath !== 'string' || !this.isPathAllowed(reference.folderPath)) {
        throw Error('This folder is outside the host\'s shared folders.');
      }
    }
    const scopedRegister = register && reference && this.sharedRoot(reference);
    const closingRoot = channel === IPC.filesCloseRoot && typeof args[0] === 'string' && this.fileRoots.has(args[0]);
    const fileRead = DUO_FILE_READ_CHANNELS.has(channel);
    const read = DUO_READ_CHANNELS.has(channel) || channel === 'protocol' || channel === 'browser-frame' || scopedRegister || closingRoot;
    let allowed = () => connected() && (Boolean(read) || authorized());
    if (fileRead || channel === IPC.filesResolvePath) {
      allowed = () => connected()
        && this.rootReadable(args[0], authorized)
        && (fileRead || authorized());
    }
    if ((channel === IPC.filesCloseRoot && !closingRoot)
        || ((fileRead || channel === IPC.filesResolvePath) && !allowed())) {
      throw Error('This Files folder is not shared.');
    }
    if(!read&&!DUO_WRITE_CHANNELS.has(channel)&&channel!=='browser-input'&&channel!=='file-upload')throw Error('This Canvas capability is not shared.');
    if(!read&&(!manage||!authorized()))throw Error('The host has not granted shared workspace control.');
    let stillShared = () => true;
    let result:unknown;
    if(channel==='file-upload'){
      if(!this.transfers)throw Error('Duo file transfer is unavailable.');
      result=await this.transfers.receive(args,authorized);
    }else if(channel==='protocol'){
      const [value,range]=args;
      const url=new URL(String(value));
      if(!['canvastty-preview:','canvastty-material:','canvastty-plugin:','canvastty-files:','canvastty-media:'].includes(url.protocol))throw Error('Unsupported shared asset.');
      if (url.protocol === 'canvastty-preview:') {
        allowed = () => connected() && this.rootReadable(url.hostname, authorized);
        if (!allowed()) throw Error('This Files folder is not shared.');
      }
      if (url.protocol === 'canvastty-plugin:' && url.hostname !== 'host') {
        stillShared = () => isPluginShared(this.settings.get(), url.hostname);
        if (!stillShared()) throw Error('This plugin is not on the shared canvas.');
      }
      const headers=new Headers();
      if(range!==null&&range!==undefined){
        const match=/^bytes=(\d+)-(\d*)$/.exec(String(range));if(!match)throw Error('Invalid media range.');
        const start=Number(match[1]),end=match[2]?Math.min(Number(match[2]),start+128_000-1):start+128_000-1;
        headers.set('range',`bytes=${start}-${end}`);
      }
      const response=await this.protocol(new Request(url,{headers}));
      const length=Number(response.headers.get('content-length')||0);if(length>MAX_DUO_RESOURCE_CHARS)throw Error('Shared asset is too large.');
      const reader=response.body?.getReader(),parts:Uint8Array[]=[];let size=0;
      if(reader)try{while(true){const p=await reader.read();if(p.done)break;size+=p.value.byteLength;if(size>MAX_DUO_RESOURCE_CHARS)throw Error('Shared asset is too large.');parts.push(p.value);}}finally{await reader.cancel().catch(()=>undefined);}
      result={status:response.status,headers:Object.fromEntries(response.headers),body:Buffer.concat(parts).toString('base64')};
    }else if(channel==='browser-frame'||channel==='browser-input'
        ||channel===IPC.browserCloseTab||channel===IPC.browserTabAction){
      result=await this.browserResource(channel,args,authorized);
    }else{
      if(channel.startsWith('plugins:')){
        const pluginId = args[0];
        stillShared = () => typeof pluginId === 'string' && isPluginShared(this.settings.get(), pluginId);
        if (!stillShared()) {
          throw Error('This plugin is not on the shared canvas.');
        }
      }
      if (channel === IPC.mediaRead) {
        const path = args[0];
        stillShared = () => typeof path === 'string' && path === this.settings.get().mediaPath;
        if (!stillShared()) throw Error('Only the shared background media is readable.');
      }
      if (register && this.fileRoots.size >= 256) throw Error('Too many shared Files folders.');
      result=await this.invoke(channel,args);
      if (channel === IPC.filesListRoots) {
        const visibleRoots = (result as FileRootDescriptor[]).filter(root => this.rootReadable(root.rootId, authorized));
        stillShared = () => visibleRoots.every(root => this.rootReadable(root.rootId, authorized));
        result = visibleRoots;
      }
      if (register && result) {
        const { rootId, folderPath } = result as FileRootDescriptor;
        const pathPermitted = this.sharedFolders === null
          || (typeof folderPath === 'string' && this.isPathAllowed(folderPath) !== null);
        if (!connected() || !reference || !pathPermitted || (!authorized() && !this.sharedRoot(reference))) {
          await this.invoke(IPC.filesCloseRoot, [rootId]);
          throw Error('Shared Files access was revoked.');
        }
        this.fileRoots.set(rootId, folderPath && reference.rootType === 'folder'
          ? { rootType: 'folder', folderPath } : reference);
      }
      if (closingRoot) this.fileRoots.delete(args[0] as string);
    }
    const canDeliver = () => allowed() && stillShared();
    if(!canDeliver())throw Error('Shared resource access was revoked.');
    if (result instanceof Uint8Array && (channel === IPC.authorThemesPreview || channel === IPC.pixelSkinsReadAsset)) {
      result = { base64: Buffer.from(result).toString('base64') };
    } else if (channel === IPC.wallpapersRead && result) {
      const { summary, bytes } = result as { summary: unknown; bytes: Uint8Array };
      if (bytes.byteLength > MAX_WALLPAPER_BYTES) throw Error('Wallpaper media is too large.');
      result = { summary, base64: Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength).toString('base64') };
    }
    const maxChars = channel === IPC.wallpapersRead ? MAX_WALLPAPER_PACKAGE_BYTES : MAX_DUO_RESOURCE_CHARS;
    const text=JSON.stringify(result??null);if(text.length>maxChars)throw Error('Canvas resource is too large.');
    if(text.length<=CHUNK)return {value:result??null};
    if (this.chunks.size >= DUO_RESOURCE_TRANSFER_LIMIT) throw Error("Too many active shared resource transfers.");
    const id=randomUUID();this.chunks.set(id,{text,at:Date.now(),owner,allowed:canDeliver});
    return {chunk:id,total:text.length,offset:0,data:text.slice(0,CHUNK)};
  }
  revokeControl(): void {
    // The picker can unmount after revocation, when it can no longer release its temporary roots.
    for (const [id, reference] of this.fileRoots) {
      if (this.sharedRoot(reference)) continue;
      this.fileRoots.delete(id);
      void this.invoke(IPC.filesCloseRoot, [id]).catch(() => undefined);
    }
    this.transfers?.clear();
    void this.browserResource('browser-release', [], () => true).catch(() => undefined);
    for (const [id, chunk] of this.chunks) if (!chunk.allowed()) this.chunks.delete(id);
  }

  clear(): void {
    this.chunks.clear();
    void this.browserResource("browser-disconnect", [], () => true).catch(() => undefined);
    this.revokeControl();
    for (const id of this.fileRoots.keys()) void this.invoke(IPC.filesCloseRoot, [id]).catch(() => undefined);
    this.fileRoots.clear();
    this.sharedFolders = null;
  }
}

let storageReceiver:((pluginId:string,key:string,value:unknown)=>void)|null=null;
export function setDuoStorageReceiver(handler:typeof storageReceiver):void{storageReceiver=handler;}
export function notifyDuoStorage(pluginId:string,key:string,value:unknown):void{storageReceiver?.(pluginId,key,value);}
let proxy:((request:Request)=>Promise<Response|null>)|null=null;
export function setDuoAssetProxy(handler:typeof proxy):void{proxy=handler;}
export async function proxyDuoAsset(request:Request,local:()=>Promise<Response>):Promise<Response>{
  return (await proxy?.(request))??local();
}
