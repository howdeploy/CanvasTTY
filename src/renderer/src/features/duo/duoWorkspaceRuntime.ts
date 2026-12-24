import { useSyncExternalStore } from "react";
import type { CanvasTTYApi, ProviderId, SessionSnapshot, TerminalDataEvent } from "../../../../shared/contracts";
import type { DuoCard, DuoCommand, DuoReply, DuoTerminalGrid } from "../../../../shared/canvasDuo";
import { duoInputChunk, mergeDuoSnapshot } from '../../../../shared/canvasDuo.ts';

type View = { reply: DuoReply | null; error: string; connected: boolean };
const personalView: View = { reply: null, error: "", connected: false };
let connection = personalView;
let view = personalView;
let workspaceEpoch = 0;
const listeners = new Set<() => void>();
const dataListeners = new Set<(event: TerminalDataEvent) => void>();
const sessions = new Map<string, { key: string; session: SessionSnapshot }>();
export const duoWorkspace = {
  get: (): View => view,
  subscribe: (listener: () => void): (() => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; },
  publish(reply: DuoReply): void {
    const previous = view.reply?.snapshot;
    const prior = connection.reply?.state;
    const sameWorkspace = reply.state.workspaceId === prior?.workspaceId && reply.state.role === prior?.role
      && reply.state.personalCanvas === prior?.personalCanvas;
    if (sameWorkspace && reply.snapshot) reply = { ...reply, snapshot: mergeDuoSnapshot(previous, reply.snapshot) };
    if (!sameWorkspace) {
      workspaceEpoch++;
      sessions.clear();
    }
    if (!reply.snapshot && !reply.state.personalCanvas && sameWorkspace) reply = { ...reply, snapshot: previous };
    connection = { reply, error: reply.error ?? "", connected: reply.state.status === "connected" || (reply.state.status === undefined && reply.state.role === "guest") };
    // Only the Duo panel sees the background connection. All canvas consumers see the local workspace.
    view = reply.state.personalCanvas ? personalView : connection;
    for (const c of view.reply?.snapshot?.cards ?? []) {
      if (!c.output) continue;
      const old = sameWorkspace ? previous?.cards.find(item => item.id === c.id)?.output : undefined;
      if (!old || c.output.outputOffset > old.outputOffset) {
        const event = { id: c.id, data: c.output.buffer, outputOffset: c.output.outputOffset };
        for (const listener of dataListeners) listener(event);
      }
    }
    for (const listener of listeners) listener();
  },
  fail(error: unknown, disconnected = true): void {
    if (connection.reply?.state.personalCanvas) return;
    connection = view = { ...view, error: error instanceof Error ? error.message : String(error), connected: disconnected ? false : view.connected };
    for (const listener of listeners) listener();
  },
  async command(command: DuoCommand): Promise<DuoReply> {
    try { const reply = await window.canvasTTY.duo.command(command); duoWorkspace.publish(reply); return reply; }
    catch (error) { duoWorkspace.fail(error, /disconnected|timed out|closed|invitation|Start or join|connection/i.test(String(error))); throw error; }
  }
};
export function useDuoWorkspace(): View { return useSyncExternalStore(duoWorkspace.subscribe, duoWorkspace.get); }
export function useDuoConnection(): View { return useSyncExternalStore(duoWorkspace.subscribe, () => connection); }
export function duoSession(card: DuoCard): SessionSnapshot {
  const key = JSON.stringify([card.title, card.provider, card.position, card.size, card.running, card.revision, card.control, card.nativeEditor, card.role, card.status, card.turnCompleted, card.accountProfile]);
  const old = sessions.get(card.id); if (old?.key === key) return old.session;
  const session: SessionSnapshot = { id: card.id, revision: card.revision ?? 1, provider: card.provider as ProviderId, profile: "normal", title: card.title, titleCustomized: true, cwd: "", position: card.position, size: card.size, role: card.role ?? "agent", status: card.status ?? (card.running ? "idle" : "done"), turnCompleted: card.turnCompleted, startedAt: 0, exitCode: card.running ? null : 0, failureDetails: null, buffer: "", ...(card.accountProfile ? { accountProfileBadge: card.accountProfile } : {}), nativeEditor: card.nativeEditor };
  sessions.set(card.id, { key, session }); return session;
}
const guest = (): boolean => view.reply?.state.role === "guest";
const card = (id: string): DuoCard => {
  const c = view.reply?.snapshot?.cards.find(c => c.id === id);
  if (!c) throw new Error("This terminal is not in the shared workspace."); return c;
};
const send = (command: DuoCommand): void => { void duoWorkspace.command(command).catch(() => undefined); };

/** Apply the initial PTY size before history, then follow host resizes even on an idle terminal. */
export function followDuoTerminalGrid(id: string, apply: (grid: DuoTerminalGrid) => void): () => void {
  if (!guest()) return () => {};
  const workspaceId = view.reply?.state.workspaceId;
  let previous: DuoTerminalGrid | undefined;
  const sync = (): void => {
    if (!guest() || view.reply?.state.workspaceId !== workspaceId) return;
    const shared = view.reply?.snapshot?.cards.find(item => item.id === id);
    const grid = shared?.grid ?? shared?.output;
    if (!grid) return;
    const { cols, rows } = grid;
    // Enforce TerminalManager's PTY bounds before allocating a renderer grid from peer data.
    if (!Number.isInteger(cols) || cols < 20 || cols > 400 || !Number.isInteger(rows) || rows < 5 || rows > 200) return;
    if (previous?.cols === cols && previous.rows === rows) return;
    previous = { cols, rows };
    apply(previous);
  };
  sync();
  return duoWorkspace.subscribe(sync);
}

/** A mounted guest card must never fall back to a local PTY after a canvas switch. */
export function duoTerminalTransport(local: CanvasTTYApi["terminal"]): CanvasTTYApi["terminal"] {
  const state = view.reply?.state;
  if (!state || state.role === "idle" || (state.role === "host" && state.fullCanvas && !state.demo)) return local;
  const epoch = workspaceEpoch;
  const requireConnection = (): void => {
    if (epoch !== workspaceEpoch) throw new Error("Duo workspace changed.");
    if (guest() && !view.connected) throw new Error("Duo: connection lost. Reconnect before editing the shared workspace.");
  };
  const create: CanvasTTYApi["terminal"]["create"] = async request => {
    requireConnection();
    if (request.accountProfileId && !view.reply?.state.accounts) throw new Error("This Duo host does not support named profiles.");
    if (guest() && request.launchOptions) throw new Error("Plugin launch options must be selected by the host.");
    const reply = await duoWorkspace.command({
      action: "create",
      ...(request.launchOptions ? { launchOptions: request.launchOptions } : {}),
      ...(request.accountProfileId ? { accountProfileId: request.accountProfileId, accountProfileRevision: request.accountProfileRevision } : {}),
      provider: request.provider,
      profile: request.profile,
      cwd: request.cwd,
      ...(request.role && request.role !== "subagent" ? { role: request.role } : {}),
      x: request.position.x,
      y: request.position.y
    });
    requireConnection();
    const created = reply.snapshot?.cards.find(c => c.id === reply.snapshot?.createdId);
    if (!created) throw new Error("Shared terminal was not confirmed by the host.");
    return duoSession(created);
  };
  if (state.role === "host") return { ...local, create };

  const pendingInput = new Map<string, { text: string; running: boolean }>();
  let lastInputAt = -Infinity;
  const flushInput = async (id: string): Promise<void> => {
    const pending = pendingInput.get(id);
    if (!pending || epoch !== workspaceEpoch) return;
    // Keep room under the host's 30 requests/s limit for updates and heartbeat.
    // The first key still gets the short batch delay; sustained input is coalesced.
    const wait = 50 - (performance.now() - lastInputAt);
    if (wait > 0) { setTimeout(() => void flushInput(id), Math.ceil(wait)); return; }
    try {
      requireConnection();
      if (!card(id).control) throw new Error("Duo: input permission changed. Pending input discarded.");
      lastInputAt = performance.now();
      const text = duoInputChunk(pending.text);
      pending.text = pending.text.slice(text.length);
      await duoWorkspace.command({ action: "input", cardId: id, text });
      if (pending.text) { setTimeout(() => void flushInput(id), 8); return; }
    } catch (error) { duoWorkspace.fail(error, /connection|disconnected|expired|rejected/i.test(String(error))); }
    pendingInput.delete(id);
  };
  return {
    ...local,
    create,
    list: async () => epoch === workspaceEpoch ? (view.reply?.snapshot?.cards ?? []).map(duoSession) : [],
    async readBuffer(id) {
      // A large document can defer this card's first buffer to the next poll.
      if (epoch === workspaceEpoch && state.documentSync && !card(id).output) {
        await new Promise<void>(resolve => {
          const unsubscribe = duoWorkspace.subscribe(() => {
            const item = view.reply?.snapshot?.cards.find(c => c.id === id);
            if (epoch === workspaceEpoch && item && !item.output) return;
            unsubscribe();
            resolve();
          });
        });
      }
      if (epoch !== workspaceEpoch) throw new Error("Duo workspace changed.");
      const output = card(id).output;
      if (!output) throw new Error("Host needs the shared-workspace update.");
      return output;
    },
    onData: (listener, id) => {
      const filtered = (event: TerminalDataEvent): void => { if (epoch === workspaceEpoch && (!id || id === event.id)) listener(event); };
      dataListeners.add(filtered); return () => { dataListeners.delete(filtered); };
    },
    input: (id, text, protocolReply) => {
      if (protocolReply || epoch !== workspaceEpoch) return; // The host handles its own terminal queries.
      try { requireConnection(); if (!card(id).control) throw new Error("Хост не разрешил ввод в этот терминал."); if (!text) return;
        const pending = pendingInput.get(id) ?? { text: "", running: false };
        if (pending.text.length + text.length > 131072) throw new Error("Duo: слишком большой объём ввода. Отправьте текст частями.");
        pending.text += text; pendingInput.set(id, pending);
        if (!pending.running) { pending.running = true; setTimeout(() => void flushInput(id), 8); } }
      catch (error) { duoWorkspace.fail(error, false); }
    },
    // The host owns the PTY grid and parser credits in both sharing modes.
    resize: () => {},
    setVisible: () => {},
    acknowledgeOutput: undefined,
    setBounds: (id, bounds) => {
      if (!view.connected || epoch !== workspaceEpoch) return;
      send({ action: "bounds", cardId: id, bounds });
    },
    async rename(id, title) {
      requireConnection(); await duoWorkspace.command({ action: "rename", cardId: id, text: title }); return duoSession(card(id));
    },
    async dispose(id) {
      requireConnection(); await duoWorkspace.command({ action: "close", cardId: id });
    },
    restart: () => Promise.reject(new Error("Перезапуск выполняет хост.")),
    setRestore: async id => { requireConnection(); return duoSession(card(id)); },
    async openFile(id, reference) {
      requireConnection();await duoWorkspace.command({action:'file-open',cardId:id,text:reference});
    },
    async canOpenFile(id,reference) {
      if(epoch !== workspaceEpoch || !view.connected||!view.reply?.state.manage)return false;
      return (await duoWorkspace.command({action:'file-can-open',cardId:id,text:reference})).snapshot?.result===true;
    },
    fileDropText: files => {requireConnection();return local.fileDropText(files);}
  };
}
