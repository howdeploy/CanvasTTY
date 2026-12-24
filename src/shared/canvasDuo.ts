import type { AgentAccountProfile, PluginLaunchValues, LimitProviderId, LimitsSnapshot, AgentProviderId, LaunchProfileId, LaunchRole, ProviderId, SessionBounds, SessionMetadata } from "./contracts";
import type { DuoSurfaceFrame, DuoSurfaceInput } from "./duoSurface";
import type { DuoDocument, DuoDocumentOp } from './duoDocument';
export const DUO_CURSOR_DESIGNS = ["blob", "circle", "triangle", "square", "diamond", "capsule", "cloud", "star", "hexagon", "heart"] as const;
export type DuoCursorDesign = typeof DUO_CURSOR_DESIGNS[number];
export interface DuoSharedFolder { path: string; label: string }
export interface DuoParticipants { host?: string; guest?: string }

export function normalizeDuoCursorDesign(value: unknown): DuoCursorDesign | undefined {
  return DUO_CURSOR_DESIGNS.find(design => design === value);
}

export const DUO_CURSOR_NICKNAME_MAX_LENGTH = 24;

export function normalizeDuoCursorNickname(value: unknown): string | undefined {
  if (typeof value !== "string") return undefined;
  const nickname = value.replace(/[\p{Cc}\p{Bidi_Control}]/gu, "").trim();
  return nickname.length <= DUO_CURSOR_NICKNAME_MAX_LENGTH ? nickname || undefined : undefined;
}

export const DUO_OUTPUT_CHARS = 32_768;
export interface DuoTerminalGrid { cols: number; rows: number }
/** Public host capabilities: no executable, HOME or credential identity crosses the wire. */
export interface DuoAccountProfile extends Pick<AgentAccountProfile, "id" | "name" | "provider" | "launcherEnabled" | "limitsEnabled" | "executableOnly"> {
  available: boolean;
  defaultAvailable?: boolean;
  revision: string;
}
export interface DuoAccountCapabilities {
  profiles: DuoAccountProfile[];
  limitProviders: LimitProviderId[];
  limits: LimitsSnapshot | null;
}
export interface DuoCard {
  accountProfile?: Pick<AgentAccountProfile, "id" | "name" | "provider">;
  participant?: "host" | "guest" | "previous-guest";
  focusedBy?: string[];
  id: string;
  title: string;
  provider: string;
  running: boolean;
  role?: SessionMetadata["role"];
  status?: SessionMetadata["status"];
  turnCompleted?: boolean;
  control: boolean;
  text?: string;
  position: { x: number; y: number };
  size: { width: number; height: number };
  revision?: number;
  nativeEditor?: SessionMetadata["nativeEditor"];
  /** A PTY resize can arrive without new output. Older hosts send geometry only with output. */
  grid?: DuoTerminalGrid;
  output?: DuoTerminalGrid & { buffer: string; outputOffset: number; startOffset?: number; restorePrefix?: string };
}
export interface DuoComment { id: string; cardId: string; author: string; text: string; at: number }
export interface DuoCursor { cardId: string; x: number; y: number; at: number; author: string; design?: DuoCursorDesign; nickname?: string }
export interface DuoDrag { cardId: string; author: "host" | "guest"; x: number; y: number; at: number; design?: DuoCursorDesign; nickname?: string }
export interface DuoSnapshot {
  /** Partial acknowledgements never replace the visible workspace. */
  partial?: boolean;
  /** Complete card metadata, with only changed output/document payloads. */
  incremental?: boolean;
  documentVersion?: string;
  documentPage?: { id: string; length: number };
  documentSync?: boolean;
  document?: DuoDocument;
  result?: unknown;
  sharedFolders?: DuoSharedFolder[];
  availableProviders?: AgentProviderId[];
  accounts?: DuoAccountCapabilities;
  participants?: DuoParticipants;
  latencyMs?: number;
  demo?: boolean;
  dragUpdate?: boolean;
  drags?: DuoDrag[];
  cursorUpdate?: boolean; surface?: DuoSurfaceFrame; fullCanvas?: boolean; sequence?: number; cards: DuoCard[]; comments: DuoComment[]; cursors: DuoCursor[]; expiresAt: number; workspaceId?: string; manage?: boolean; createdId?: string }
export interface DuoState {
  role: "idle" | "host" | "guest";
  /** Local guest view only. The peer connection remains active. */
  personalCanvas?: boolean;
  invites: string[];
  expiresAt: number;
  available: DuoCard[];
  selected: string[];
  controlled: string[];
  peer: boolean;
  status?: "idle" | "waiting" | "connected" | "disconnected";
  workspaceId?: string;
  manage?: boolean;
  fullCanvas?: boolean;
  documentSync?: boolean;
  demo?: boolean;
  sharedFolders?: DuoSharedFolder[];
  availableProviders?: AgentProviderId[];
  accounts?: DuoAccountCapabilities;
  participants?: DuoParticipants;
  latencyMs?: number;
  connection?: {mode:"direct";remoteHost:string;remotePort:number};
}
export type DuoCommand =
  | { action: "state" }
  | { action: "switch-canvas"; workspaceId: string; personal: boolean }
  | { action: "invitation" }
  | { action: "host"; selected: string[]; controlled: string[]; manage?: boolean; fullCanvas?: boolean; documentSync?: boolean; sharedFolders?: string[]; cursorDesign?: DuoCursorDesign; cursorNickname?: string; transport?: "p2p" | "lan" }
  | { action: "select"; selected: string[]; controlled: string[]; manage?: boolean; sharedFolders?: string[] }
  | { action: "demo"; demoRole?: "host" | "guest"; sharedFolders?: string[]; manage?: boolean; cursorDesign?: DuoCursorDesign; cursorNickname?: string }
  | { action: "demo-switch"; demoRole?: "host" | "guest"; manage?: boolean; sharedFolders?: string[] }
  | { action: "join"; invite: string; cursorDesign?: DuoCursorDesign; cursorNickname?: string }
  | { action: "stop" }
  | { action: "snapshot" }
  | { action: "updates"; outputOffsets: Record<string, number>; documentVersion?: string }
  | { action: 'document-edit'; ops: DuoDocumentOp[] }
  | { action: 'resource'; channel: string; args: unknown[] }
  | { action: "surface" }
  | { action: "surface-action"; name:"terminal"|"note"|"home" }
  | { action: "surface-input"; frameId: string; events: DuoSurfaceInput[] }
  | { action: "input"; cardId: string; text: string }
  | { action: 'file-open' | 'file-can-open'; cardId:string; text:string }
  | { action: "comment"; cardId: string; text: string }
  | { action: "focus"; cardId?: string; nickname?: string; design?: DuoCursorDesign }
  | { action: "create"; launchOptions?: Record<string, PluginLaunchValues>; accountProfileId?: string; accountProfileRevision?: string; rootId?: string; cwd?: string; provider?: ProviderId; profile?: LaunchProfileId; role?: LaunchRole; x: number; y: number }
  | { action: "bounds"; cardId: string; bounds: SessionBounds }
  | { action: "rename"; cardId: string; text: string }
  | { action: "close"; cardId: string }
  | { action: "resize"; cardId: string; cols: number; rows: number }
  | { action: "drag"; cardId: string; active: boolean; x?: number; y?: number; design?: DuoCursorDesign; nickname?: string }
  | { action: "cursor"; cardId: string; x: number; y: number; design?: DuoCursorDesign; nickname?: string };
export interface DuoReply { state: DuoState; snapshot?: DuoSnapshot; invitation?: string; error?: string }

export function duoInputChunk(text: string, start = 0): string {
  return duoTextChunk(text, start, 4096);
}

/** Duo offsets count UTF-16 units, but each chunk is encoded separately as UTF-8. */
export function duoTextChunk(text: string, start: number, limit: number): string {
  let end = Math.min(start + limit, text.length);
  if (end < text.length && /[\uD800-\uDBFF]/.test(text[end - 1]) && /[\uDC00-\uDFFF]/.test(text[end])) end--;
  return text.slice(start, end);
}

/** Merge wire deltas without losing terminal history, documents or deleted cards. */
export function mergeDuoSnapshot(previous: DuoSnapshot | undefined, next: DuoSnapshot): DuoSnapshot {
  if (!previous) return next;
  if (next.partial) {
    const cards = previous.documentSync && next.manage !== previous.manage
      ? previous.cards.map(card => ({ ...card, control: next.manage === true }))
      : previous.cards;
    return { ...previous, cards, cursors: next.cursorUpdate ? next.cursors : previous.cursors,
      drags: next.dragUpdate ? (next.drags ?? []) : (next.drags !== undefined ? next.drags : previous.drags),
      manage: next.manage, expiresAt: next.expiresAt,
      ...(next.sharedFolders !== undefined ? { sharedFolders: next.sharedFolders } : {}),
      ...(next.availableProviders !== undefined ? { availableProviders: next.availableProviders } : {}),
      ...(next.accounts !== undefined ? { accounts: next.accounts } : {}),
      ...(next.participants !== undefined ? { participants: next.participants } : {}),
      ...(next.latencyMs !== undefined ? { latencyMs: next.latencyMs } : {}),
      ...(next.demo !== undefined ? { demo: next.demo } : {}) };
  }
  if ((next.sequence ?? 0) < (previous.sequence ?? 0)) return previous;
  if (!next.incremental) return next;
  const cards = next.cards.map(card => {
    const old = previous.cards.find(item => item.id === card.id);
    let output = card.output ?? old?.output;
    if (!card.output && output && card.grid) {
      output = { ...output, cols: card.grid.cols, rows: card.grid.rows };
    }
    if (card.output && old?.output && card.output.startOffset !== undefined) {
      const start = card.output.startOffset;
      const oldStart = old.output.outputOffset - old.output.buffer.length;
      if (start >= oldStart && start <= old.output.outputOffset) {
        const buffer = (old.output.buffer.slice(0, start - oldStart) + card.output.buffer).slice(-DUO_OUTPUT_CHARS);
        output = { ...card.output, buffer, startOffset: card.output.outputOffset - buffer.length, restorePrefix: card.output.restorePrefix ?? old.output.restorePrefix };
      }
    }
    return { ...card, ...(output ? { output } : {}) };
  });
  return { ...next, cards, document: next.document ?? previous.document,
    documentVersion: next.documentVersion ?? (next.document ? undefined : previous.documentVersion),
    drags: next.drags ?? previous.drags,
    sharedFolders: next.sharedFolders ?? previous.sharedFolders,
    availableProviders: next.availableProviders ?? previous.availableProviders,
    accounts: next.accounts ?? previous.accounts,
    participants: next.participants ?? previous.participants,
    latencyMs: next.latencyMs ?? previous.latencyMs,
    demo: next.demo ?? previous.demo };
}
