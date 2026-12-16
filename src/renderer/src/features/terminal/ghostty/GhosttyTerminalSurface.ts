import { GhosttyMouseButton, GhosttyRenderStateDirty, loadGhosttyWasm } from "./ghosttyAbi";
import { getGhosttyGpuHub, type GhosttyGpuHub } from "./ghosttyGpuRenderer";
import { GhosttyGlyphAtlas, measureGhosttyCellMetrics, type GhosttyCellMetrics } from "./glyphAtlas";
import {
  GhosttyTerminalEngine,
  buildGhosttyThemeColors,
  type GhosttyFrameSnapshot,
  type GhosttySearchViewportMatch,
  type GhosttyThemeColors,
} from "./ghosttyVt";
import type { TerminalBufferLike, TerminalBufferLineLike } from "../terminalPinnedInput";
import { scaleTerminalGrid } from "../terminalViewport";
import { findTerminalFileLinks, parseTerminalFileLink } from "../../../../../shared/terminalFileLink";
import { terminalLinkTarget } from "../terminalLinkTarget";
import "./ghosttyTerminal.css";

const URL_REGEX = /\bhttps?:\/\/[^\s<>"'`)\]]+/g;
const FILE_CHECK_TTL_MS = 1_000;

const CURSOR_BLINK_MS = 530;
const SCROLLBAR_MIN_THUMB_PX = 24;
const CLEAR_SCROLLBACK_OR_SYNC_RE = /\x1b\[(?:\?2026[hl]|(?:[0-9;]*;)?3(?:;[0-9;]*)?J)/g;
const REDRAW_ANCHOR_TTL_MS = 1200;
const NON_SYNC_REDRAW_SETTLE_MS = 60;
const SYNC_RENDER_TIMEOUT_MS = 1000;
const WHEEL_IDLE_RESET_MS = 150;
const WHEEL_DISCRETE_LINES = 3;
const SELECTION_AUTOSCROLL_MS = 50;

export interface GhosttyThemeInput {
  background: string;
  foreground: string;
  cursor: string;
  selectionBackground: string;
}

export interface GhosttySurfaceOptions {
  host: HTMLElement;
  initialCols: number;
  initialRows: number;
  getFixedGrid?: () => { cols: number; rows: number } | undefined;
  fontFamily: string;
  fontSize?: number;
  lineHeight?: number;
  scrollbackLines?: number;
  theme: GhosttyThemeInput;
  asciiReadable: boolean;
  readabilityStrength: number;
  isMacOS: boolean;
  getCopyOnSelect: () => boolean;
  getInvertWheel: () => boolean;
  getCaptureCanvasWheel: () => boolean;
  getSuppressFocusReport: () => boolean;
  onData: (data: string, isReply?: boolean) => void;
  onResize: (cols: number, rows: number) => void;
  onTitleChange: (title: string | null) => void;
  onOpenUrl: (url: string) => void;
  onOpenFile: (event: MouseEvent, reference: string) => void;
  canOpenFile: (reference: string) => Promise<boolean>;
  onSearchResults: (results: { current: number; total: number }) => void;
  onViewportOrCursorChange: () => void;
  customKeyEventHandler: (event: KeyboardEvent) => boolean;
}

interface LinkHit {
  row: number;
  startCol: number;
  endCol: number;
  kind: "url" | "file";
  target: string;
}

export class GhosttyTerminalSurface {
  private readonly opts: GhosttySurfaceOptions;
  private readonly root: HTMLDivElement;
  private canvas: HTMLCanvasElement;
  private readonly textarea: HTMLTextAreaElement;
  private readonly scrollbar: HTMLDivElement;
  private readonly scrollbarThumb: HTMLDivElement;

  private engine: GhosttyTerminalEngine | null = null;
  private hub: GhosttyGpuHub | null = null;
  private atlas: GhosttyGlyphAtlas | null = null;
  private metrics: GhosttyCellMetrics;
  private themeColors: GhosttyThemeColors;
  private asciiReadable: boolean;
  private readabilityStrength: number;
  private fontFamily: string;
  private readonly fontSize: number;
  private readonly lineHeight: number;

  private disposed = false;
  private live = true;
  private focused = false;
  private cursorBlinkVisible = true;
  private cursorBlinkTimer: number | null = null;
  private renderRaf: number | null = null;
  private forceFullRender = true;
  private unsubBackendRestored: (() => void) | null = null;
  private visualDirty = true;
  private syncRenderTimer: number | null = null;
  private syncHoldTimedOut = false;
  private ignoreSyncHoldOnce = false;
  private lastFrame: GhosttyFrameSnapshot | null = null;
  private searchMatches: GhosttySearchViewportMatch[] = [];
  private activeSearchQuery = "";
  private lastSearchCounts: { current: number; total: number } = { current: 0, total: 0 };
  private hoverLink: LinkHit | null = null;
  private wheelRemainder = 0;
  private wheelLastTimestamp = 0;
  private wheelCardTarget: HTMLElement | null = null;
  private csiTail = "";

  // Selection drag state
  private selecting = false;
  private selStartCol = 0;
  private selStartScreenRow = 0;
  private selMoved = false;
  private selRectangle = false;
  private mouseButtonDown: number | null = null;
  private ptyInputSeq = 0;
  private linkClickStart: {
    col: number;
    row: number;
    kind: LinkHit["kind"];
    target: string;
    fallbackMouse?: { pressSeq: string; button: number };
  } | null = null;
  private scrollbarDragging = false;
  private scrollbarDragStartY = 0;
  private scrollbarDragStartOffset = 0;
  private scrollbarDragPointerId: number | null = null;
  private pendingFitAfterDrag = false;
  private redrawScrollAnchor: {
    offset: number;
    ratio: number;
    cols: number;
    inSync: boolean;
    nonSyncSettleAt: number;
    expiresAt: number;
  } | null = null;
  private wheelIdleTimer: number | null = null;
  private selAutoScrollTimer: number | null = null;
  private selPointerClientX = 0;
  private selPointerClientY = 0;

  // Pending writes buffered during async WASM/GPU init
  private pendingWrites: Array<{ data: string; parsed?: () => void }> = [];
  private composing = false;
  private readonly suppressedKeyCodes = new Set<string>();
  private fileCheckCache = new Map<string, { time: number; result: Promise<boolean>; ok?: boolean }>();
  private hoverCell: { col: number; row: number } | null = null;
  private resizeObserver: ResizeObserver;
  private dprMediaQuery: MediaQueryList | null = null;
  private dprListener: (() => void) | null = null;

  constructor(options: GhosttySurfaceOptions) {
    this.opts = options;
    this.fontFamily = options.fontFamily;
    this.fontSize = options.fontSize ?? 14;
    this.lineHeight = options.lineHeight ?? 1.2;
    this.themeColors = buildGhosttyThemeColors(options.theme);
    this.asciiReadable = options.asciiReadable;
    this.readabilityStrength = options.readabilityStrength;
    this.metrics = measureGhosttyCellMetrics(
      this.fontFamily,
      this.fontSize,
      this.lineHeight,
      window.devicePixelRatio || 1
    );

    this.root = document.createElement("div");
    this.root.className = "ghostty-terminal";
    this.root.dataset.renderer = "ghostty-loading";

    this.canvas = document.createElement("canvas");
    this.canvas.className = "ghostty-terminal__canvas";

    this.textarea = document.createElement("textarea");
    this.textarea.className = "ghostty-terminal__ime";
    this.textarea.setAttribute("autocorrect", "off");
    this.textarea.setAttribute("autocapitalize", "off");
    this.textarea.setAttribute("autocomplete", "off");
    this.textarea.setAttribute("spellcheck", "false");
    this.textarea.setAttribute("aria-label", "Terminal input");
    this.textarea.tabIndex = 0;

    this.scrollbar = document.createElement("div");
    this.scrollbar.className = "ghostty-terminal__scrollbar";
    this.scrollbarThumb = document.createElement("div");
    this.scrollbarThumb.className = "ghostty-terminal__scrollbar-thumb";
    this.scrollbar.append(this.scrollbarThumb);

    this.root.append(this.textarea, this.canvas, this.scrollbar);
    options.host.append(this.root);

    this.attachDomListeners();

    this.resizeObserver = new ResizeObserver(() => {
      this.fit();
    });
    this.resizeObserver.observe(options.host);
    this.watchDpr();

    void this.initAsync();
  }

  private async initAsync(): Promise<void> {
    try {
      const [exports, hub] = await Promise.all([loadGhosttyWasm(), getGhosttyGpuHub()]);
      if (this.disposed) return;

      this.hub = hub;
      this.unsubBackendRestored = hub.onBackendRestored(() => {
        if (this.disposed) return;
        const nextRenderer = `ghostty-${hub.backendKind}`;
        if (this.root.dataset.renderer !== nextRenderer) {
          // A <canvas> previously bound to "webgpu" permanently returns null for getContext("2d").
          const nextCanvas = document.createElement("canvas");
          nextCanvas.className = "ghostty-terminal__canvas";
          this.canvas.replaceWith(nextCanvas);
          this.canvas = nextCanvas;
          this.root.dataset.renderer = nextRenderer;
          this.syncCanvasSize(this.cols, this.rows);
        }
        this.visualDirty = true;
        this.scheduleRender(true);
      });
      this.root.dataset.renderer = `ghostty-${hub.backendKind}`;
      this.atlas = hub.acquireAtlas(this.metrics);

      const dims = this.computeGridDimensions();
      const cols = dims?.cols ?? this.opts.initialCols;
      const rows = dims?.rows ?? this.opts.initialRows;

      this.engine = new GhosttyTerminalEngine(exports, {
        cols,
        rows,
        scrollbackLines: this.opts.scrollbackLines ?? 5_000,
        theme: this.themeColors,
        macosOptionAsAlt: this.opts.isMacOS,
      });

      this.syncCanvasSize(cols, rows);
      this.opts.onResize(cols, rows);

      // Flush buffered output received during async WASM init
      const queued = this.pendingWrites;
      this.pendingWrites = [];
      for (const item of queued) {
        this.writeImmediate(item.data, item.parsed);
      }

      if (this.focused) {
        this.textarea.focus({ preventScroll: true });
      }
      this.scheduleRender(true);
    } catch (error) {
      console.error("CanvasTTY Ghostty terminal initialization failed:", error);
      this.root.dataset.renderer = "ghostty-error";
      const notice = document.createElement("pre");
      notice.style.cssText = "margin:0;padding:12px;color:#ffb4a2;font:12px/1.4 monospace;white-space:pre-wrap;";
      notice.textContent = `[Ghostty init error] ${error instanceof Error ? error.message : String(error)}`;
      this.root.append(notice);
    }
  }

  private watchDpr(): void {
    if (this.dprMediaQuery && this.dprListener) {
      this.dprMediaQuery.removeEventListener("change", this.dprListener);
    }
    const dpr = window.devicePixelRatio || 1;
    this.dprMediaQuery = window.matchMedia(`(resolution: ${dpr}dppx)`);
    this.dprListener = () => {
      if (this.disposed) return;
      this.refreshMetrics();
      this.watchDpr();
    };
    this.dprMediaQuery.addEventListener("change", this.dprListener);
  }

  get cols(): number {
    return this.engine?.currentCols ?? this.opts.initialCols;
  }

  get rows(): number {
    return this.engine?.currentRows ?? this.opts.initialRows;
  }

  get element(): HTMLElement {
    return this.root;
  }

  get isRedrawing(): boolean {
    return Boolean(this.engine?.isSynchronizedOutput() || this.redrawScrollAnchor !== null);
  }

  hasSelection(): boolean {
    return this.engine?.hasSelection ?? false;
  }

  getSelection(): string {
    return this.engine?.getSelectionText() ?? "";
  }

  clearSelection(): void {
    if (!this.engine) return;
    this.engine.clearSelection();
    this.scheduleRender(true);
  }

  focus(): void {
    this.focused = true;
    this.visualDirty = true;
    this.resetCursorBlink();
    if (document.activeElement !== this.textarea) {
      this.textarea.focus({ preventScroll: true });
    }
    this.scheduleRender(false);
  }

  blur(): void {
    this.focused = false;
    this.visualDirty = true;
    this.stopCursorBlink();
    this.suppressedKeyCodes.clear();
    if (document.activeElement === this.textarea) {
      this.textarea.blur();
    }
    this.scheduleRender(false);
  }

  setLive(live: boolean): void {
    if (this.live === live) return;
    this.live = live;
    if (live) {
      this.resetCursorBlink();
      this.fit();
      this.scheduleRender(true);
    } else {
      this.stopCursorBlink();
    }
  }

  setTheme(theme: GhosttyThemeInput, asciiReadable: boolean, readabilityStrength: number): void {
    this.themeColors = buildGhosttyThemeColors(theme);
    this.asciiReadable = asciiReadable;
    this.readabilityStrength = readabilityStrength;
    this.engine?.setThemeColors(this.themeColors);
    this.scheduleRender(true);
  }

  setFontFamily(fontFamily: string): void {
    if (!fontFamily || fontFamily === this.fontFamily) return;
    this.fontFamily = fontFamily;
    this.refreshMetrics();
  }

  refreshMetrics(): void {
    const dpr = window.devicePixelRatio || 1;
    const next = measureGhosttyCellMetrics(this.fontFamily, this.fontSize, this.lineHeight, dpr);
    const changed = next.cellWidthPx !== this.metrics.cellWidthPx
      || next.cellHeightPx !== this.metrics.cellHeightPx
      || next.dpr !== this.metrics.dpr
      || next.fontFamily !== this.metrics.fontFamily;
    this.metrics = next;
    if (this.hub) {
      this.atlas = this.hub.acquireAtlas(this.metrics);
    }
    if (changed) {
      this.fit();
      this.scheduleRender(true);
    }
  }

  write(data: string, parsed?: () => void): void {
    if (this.disposed) return;
    if (!this.engine) {
      this.pendingWrites.push({ data, parsed });
      return;
    }
    this.writeImmediate(data, parsed);
  }

  private writeImmediate(data: string, parsed?: () => void): void {
    if (!this.engine || this.disposed) return;
    const now = performance.now();
    const wasAlt = this.engine.isAlternateScreen();
    const wasSync = this.engine.isSynchronizedOutput();
    const wasAtBottom = this.engine.isViewportActive();
    const prevSb = this.engine.getScrollbar();
    const maxPrev = Math.max(0, prevSb.total - prevSb.len);
    const wasScrolledUp = !wasAlt && !wasAtBottom && maxPrev > 0;
    const prevOffset = prevSb.offset;

    // Detect CSI 3 J (clear scrollback) and DEC 2026 boundaries in exact stream order, even across chunks.
    const combined = this.csiTail ? this.csiTail + data : data;
    let lastConsumedEnd = 0;
    let hasClearScrollback = false;
    let syncOpenedAfterClear = false;
    let syncClosedAfterClear = false;
    let syncOpenInScan = wasSync;
    CLEAR_SCROLLBACK_OR_SYNC_RE.lastIndex = 0;
    let seqMatch: RegExpExecArray | null;
    while ((seqMatch = CLEAR_SCROLLBACK_OR_SYNC_RE.exec(combined)) !== null) {
      lastConsumedEnd = CLEAR_SCROLLBACK_OR_SYNC_RE.lastIndex;
      const seq = seqMatch[0];
      if (seq === "\x1b[?2026h") {
        syncOpenInScan = true;
        if (hasClearScrollback) syncOpenedAfterClear = true;
      } else if (seq === "\x1b[?2026l") {
        if (hasClearScrollback && syncOpenInScan) syncClosedAfterClear = true;
        syncOpenInScan = false;
      } else {
        hasClearScrollback = true;
        syncOpenedAfterClear = syncOpenInScan;
        syncClosedAfterClear = false;
      }
    }
    const lastEsc = combined.lastIndexOf("\x1b");
    this.csiTail = lastEsc >= lastConsumedEnd && combined.length - lastEsc <= 16
      ? combined.slice(lastEsc)
      : "";

    if (wasScrolledUp && hasClearScrollback && !this.redrawScrollAnchor) {
      this.redrawScrollAnchor = {
        offset: prevOffset,
        ratio: prevOffset / maxPrev,
        cols: this.engine.currentCols,
        inSync: syncOpenedAfterClear,
        nonSyncSettleAt: 0,
        expiresAt: now + REDRAW_ANCHOR_TTL_MS,
      };
    }

    const { titleChanged, queryReplies } = this.engine.write(data);
    const isAlt = this.engine.isAlternateScreen();
    const isSync = this.engine.isSynchronizedOutput();

    if (isAlt || (this.redrawScrollAnchor && now > this.redrawScrollAnchor.expiresAt)) {
      this.redrawScrollAnchor = null;
    } else if (this.redrawScrollAnchor) {
      const anchor = this.redrawScrollAnchor;
      const enteredSync = isSync || (!hasClearScrollback && combined.includes("\x1b[?2026h")) || syncOpenedAfterClear;
      anchor.inSync = anchor.inSync || enteredSync;
      const syncEnded = !isSync && (syncClosedAfterClear || anchor.inSync || combined.includes("\x1b[?2026l"));
      if (syncEnded) this.restoreRedrawScrollAnchor();
    } else if (wasScrolledUp && !isAlt && !data.includes("\x1bc")) {
      if (this.engine.isViewportActive()) {
        const nextSb = this.engine.getScrollbar();
        const maxNext = Math.max(0, nextSb.total - nextSb.len);
        if (maxNext > 0) {
          this.engine.scrollViewportRow(Math.min(prevOffset, maxNext));
        }
      }
    }

    if (titleChanged !== null) {
      this.opts.onTitleChange(titleChanged.trim() ? titleChanged : null);
    }
    for (const reply of queryReplies) {
      this.opts.onData(reply, true);
    }
    parsed?.();

    // Respect DEC mode 2026 (synchronized output) like standalone Ghostty:
    // pause frame updates until the hold ends or the 1s safety deadline expires.
    if (isSync) {
      if (!wasSync) {
        this.syncHoldTimedOut = false;
      }
      if (this.syncRenderTimer === null && !this.syncHoldTimedOut && this.live) {
        this.syncRenderTimer = window.setTimeout(() => {
          this.syncRenderTimer = null;
          this.syncHoldTimedOut = true;
          if (!this.disposed) {
            this.scheduleRender(false);
            this.opts.onViewportOrCursorChange();
          }
        }, SYNC_RENDER_TIMEOUT_MS);
      }
    } else {
      this.syncHoldTimedOut = false;
      if (this.syncRenderTimer !== null) {
        window.clearTimeout(this.syncRenderTimer);
        this.syncRenderTimer = null;
      }
      if (this.redrawScrollAnchor) {
        this.deferNonSyncRedraw();
        return;
      }
      this.scheduleRender(false);
      this.opts.onViewportOrCursorChange();
    }
  }

  private deferNonSyncRedraw(): void {
    const anchor = this.redrawScrollAnchor;
    if (!anchor) return;
    const alreadyScheduled = anchor.nonSyncSettleAt !== 0;
    anchor.nonSyncSettleAt = performance.now() + NON_SYNC_REDRAW_SETTLE_MS;
    if (alreadyScheduled) return;

    const settle = (): void => {
      if (this.disposed || this.redrawScrollAnchor !== anchor || anchor.inSync) return;
      const remaining = Math.min(anchor.nonSyncSettleAt, anchor.expiresAt) - performance.now();
      if (remaining > 0) {
        window.setTimeout(settle, remaining);
        return;
      }
      this.restoreRedrawScrollAnchor();
      this.scheduleRender(false);
      this.opts.onViewportOrCursorChange();
    };
    window.setTimeout(settle, NON_SYNC_REDRAW_SETTLE_MS);
  }

  private restoreRedrawScrollAnchor(): void {
    const anchor = this.redrawScrollAnchor;
    if (!this.engine || !anchor) return;
    this.redrawScrollAnchor = null;
    const sb = this.engine.getScrollbar();
    const max = Math.max(0, sb.total - sb.len);
    if (max === 0) return;
    // Preserve exact top row when column width didn't change so growing output never jitters the viewport.
    const targetRow = this.engine.currentCols === anchor.cols
      ? Math.max(0, Math.min(max, anchor.offset))
      : Math.max(0, Math.min(max, Math.round(anchor.ratio * max)));
    if (targetRow >= max) this.engine.scrollViewportBottom();
    else if (sb.offset !== targetRow) this.engine.scrollViewportRow(targetRow);
  }

  get isWheelScrolling(): boolean {
    return this.wheelIdleTimer !== null;
  }

  private emitPtyInput(data: string): void {
    this.ptyInputSeq += 1;
    this.opts.onData(data, false);
  }

  paste(text: string): void {
    if (!this.engine || !text || this.disposed) return;
    this.redrawScrollAnchor = null;
    const encoded = this.engine.encodePasteText(text);
    if (encoded) {
      this.emitPtyInput(encoded);
    }
  }

  private scrollViewportByDelta(delta: number): void {
    if (!this.engine || delta === 0) return;
    this.redrawScrollAnchor = null;
    const prevOffset = this.engine.getScrollbar().offset;
    this.engine.scrollViewportDelta(delta);
    if (this.engine.getScrollbar().offset !== prevOffset) {
      this.ignoreSyncHoldOnce = true;
      this.scheduleRender(false);
      this.opts.onViewportOrCursorChange();
    }
  }

  private scrollViewportToRow(row: number): void {
    if (!this.engine) return;
    this.redrawScrollAnchor = null;
    const prevOffset = this.engine.getScrollbar().offset;
    this.engine.scrollViewportRow(row);
    if (this.engine.getScrollbar().offset !== prevOffset) {
      this.ignoreSyncHoldOnce = true;
      this.scheduleRender(false);
      this.opts.onViewportOrCursorChange();
    }
  }

  scrollPages(direction: number): void {
    if (!this.engine || direction === 0) return;
    const step = Math.max(1, this.engine.currentRows - 1) * direction;
    this.scrollViewportByDelta(step);
  }

  scrollToBottom(): void {
    if (!this.engine) return;
    this.redrawScrollAnchor = null;
    const prevOffset = this.engine.getScrollbar().offset;
    this.engine.scrollViewportBottom();
    if (this.engine.getScrollbar().offset !== prevOffset) {
      this.ignoreSyncHoldOnce = true;
      this.scheduleRender(false);
      this.opts.onViewportOrCursorChange();
    }
  }

  private publishSearchResults(current: number, total: number, force = false): void {
    if (!force && this.lastSearchCounts.current === current && this.lastSearchCounts.total === total) {
      return;
    }
    this.lastSearchCounts = { current, total };
    this.opts.onSearchResults({ current, total });
  }

  search(query: string, direction: "next" | "previous"): void {
    if (!this.engine) return;
    if (!query) {
      this.clearSearch();
      return;
    }
    this.activeSearchQuery = query;
    const result = this.engine.search(query, direction === "next" ? "next" : "prev");
    this.searchMatches = result.matches;
    this.publishSearchResults(result.current, result.total, true);
    this.ignoreSyncHoldOnce = true;
    this.scheduleRender(true);
    this.opts.onViewportOrCursorChange();
  }

  clearSearch(): void {
    if (!this.engine) return;
    this.activeSearchQuery = "";
    this.engine.clearSearch();
    this.searchMatches = [];
    this.publishSearchResults(0, 0, true);
    this.scheduleRender(true);
  }

  getBufferLike(): TerminalBufferLike {
    const engine = this.engine;
    if (!engine) {
      return {
        type: "normal",
        baseY: 0,
        viewportY: 0,
        cursorY: 0,
        cursorX: 0,
        getLine: () => undefined,
      };
    }
    const sb = engine.getScrollbar();
    const cur = engine.getCursorPosition();
    const baseY = Math.max(0, sb.total - sb.len);
    const isAlt = engine.isAlternateScreen();
    return {
      type: isAlt ? "alternate" : "normal",
      baseY,
      viewportY: sb.offset,
      cursorY: cur.y,
      cursorX: cur.x,
      getLine(index: number): TerminalBufferLineLike | undefined {
        const line = engine.getScreenLine(index);
        if (!line) return undefined;
        return {
          isWrapped: line.isWrapped,
          translateToString(trimRight?: boolean): string {
            return trimRight ? line.text.trimEnd() : line.text;
          },
        };
      },
    };
  }

  private computeGridDimensions(): { cols: number; rows: number } | null {
    const fixed = this.opts.getFixedGrid?.();
    if (fixed) {
      scaleTerminalGrid(this.opts.host, this.root, fixed.cols * this.metrics.cellWidthCss, fixed.rows * this.metrics.cellHeightCss);
      return fixed;
    }
    const widthCss = this.root.clientWidth;
    const heightCss = this.root.clientHeight;
    if (!widthCss || !heightCss || widthCss < 16 || heightCss < 16) return null;
    // Leave small right gutter for overlay scrollbar
    const cols = Math.max(2, Math.floor(widthCss / this.metrics.cellWidthCss));
    const rows = Math.max(1, Math.floor(heightCss / this.metrics.cellHeightCss));
    return { cols, rows };
  }

  private syncCanvasSize(cols: number, rows: number): void {
    const widthPx = cols * this.metrics.cellWidthPx;
    const heightPx = rows * this.metrics.cellHeightPx;
    if (this.canvas.width !== widthPx || this.canvas.height !== heightPx) {
      this.canvas.width = widthPx;
      this.canvas.height = heightPx;
    }
    this.canvas.style.width = `${cols * this.metrics.cellWidthCss}px`;
    this.canvas.style.height = `${rows * this.metrics.cellHeightCss}px`;
  }

  fit(): void {
    if (this.disposed || !this.engine) return;
    if (this.scrollbarDragging && !this.opts.getFixedGrid?.()) {
      this.pendingFitAfterDrag = true;
      return;
    }
    const dims = this.computeGridDimensions();
    if (!dims) return;

    const prevCols = this.engine.currentCols;
    const prevSb = this.engine.getScrollbar();
    const maxPrev = Math.max(0, prevSb.total - prevSb.len);
    const wasAtBottom = this.engine.isViewportActive();
    const prevRatio = maxPrev > 0 ? prevSb.offset / maxPrev : 1;

    const changed = dims.cols !== prevCols || dims.rows !== this.engine.currentRows;
    if (changed) {
      this.engine.resize(dims.cols, dims.rows, this.metrics.cellWidthPx, this.metrics.cellHeightPx);
      if (wasAtBottom) {
        this.engine.scrollViewportBottom();
      } else if (!this.engine.isAlternateScreen() && this.engine.isViewportActive()) {
        // libghostty-vt keeps viewport_pin across resize; only restore if resize snapped to active.
        const nextSb = this.engine.getScrollbar();
        const maxNext = Math.max(0, nextSb.total - nextSb.len);
        const restoredRow = dims.cols === prevCols
          ? Math.max(0, Math.min(maxNext, prevSb.offset))
          : Math.max(0, Math.min(maxNext, Math.round(prevRatio * maxNext)));
        this.engine.scrollViewportRow(restoredRow);
      }
      this.visualDirty = true;
      this.ignoreSyncHoldOnce = true;
      this.opts.onResize(dims.cols, dims.rows);
      // Defer canvas.width/height resize to renderNow() so the canvas is never wiped blank between frames.
      this.scheduleRender(true);
      this.opts.onViewportOrCursorChange();
      return;
    }

    const expectedW = dims.cols * this.metrics.cellWidthPx;
    const expectedH = dims.rows * this.metrics.cellHeightPx;
    if (this.canvas.width !== expectedW || this.canvas.height !== expectedH) {
      this.visualDirty = true;
      this.scheduleRender(true);
    }
  }

  private scheduleRender(forceFull: boolean): void {
    if (forceFull) this.forceFullRender = true;
    if (this.disposed || !this.live || this.renderRaf !== null) return;
    this.renderRaf = requestAnimationFrame(() => {
      this.renderRaf = null;
      this.renderNow();
    });
  }

  private renderNow(): void {
    if (this.disposed || !this.live || !this.engine || !this.hub || !this.atlas) return;
    // Honor DEC 2026 synchronized output hold (matching standalone Ghostty's generic.zig):
    // never snapshot half-drawn/cleared frames on cursor blink, hover, or focus ticks.
    // Interactive scroll/selection/resize sets ignoreSyncHoldOnce to stay immediately responsive.
    const bypassHold = this.ignoreSyncHoldOnce;
    this.ignoreSyncHoldOnce = false;
    if (!bypassHold && ((this.engine.isSynchronizedOutput() && !this.syncHoldTimedOut) || this.redrawScrollAnchor !== null)) {
      return;
    }

    const force = this.forceFullRender;
    this.forceFullRender = false;

    const prevGen = this.atlas.generation;
    const prev = this.lastFrame;
    const frame = this.engine.extractFrame(force);
    let cursorChanged =
      !prev ||
      prev.cursor.hasValue !== frame.cursor.hasValue ||
      prev.cursor.x !== frame.cursor.x ||
      prev.cursor.y !== frame.cursor.y ||
      prev.cursor.wideTail !== frame.cursor.wideTail ||
      prev.cursor.visible !== frame.cursor.visible ||
      prev.cursor.blinking !== frame.cursor.blinking ||
      prev.cursor.style !== frame.cursor.style ||
      prev.cursorColor.r !== frame.cursorColor.r ||
      prev.cursorColor.g !== frame.cursorColor.g ||
      prev.cursorColor.b !== frame.cursorColor.b;
    this.lastFrame = frame;

    const widthPx = frame.cols * this.metrics.cellWidthPx;
    const heightPx = frame.rows * this.metrics.cellHeightPx;
    const needsCanvasResize = this.canvas.width !== widthPx || this.canvas.height !== heightPx;

    if (
      !force &&
      !this.visualDirty &&
      !needsCanvasResize &&
      frame.dirty === GhosttyRenderStateDirty.FALSE &&
      !cursorChanged
    ) {
      this.syncScrollbar();
      return;
    }

    this.visualDirty = false;
    if (needsCanvasResize) {
      this.syncCanvasSize(frame.cols, frame.rows);
    }

    if (this.activeSearchQuery) {
      const searchRes = this.engine.readSearchResults();
      this.searchMatches = searchRes.matches;
      this.publishSearchResults(searchRes.current, searchRes.total);
    }

    this.hub.render(this.canvas, this.atlas, {
      frame,
      metrics: this.metrics,
      theme: this.themeColors,
      focused: this.focused,
      cursorBlinkVisible: this.cursorBlinkVisible,
      asciiReadable: this.asciiReadable,
      readabilityStrength: this.readabilityStrength,
      searchMatches: this.searchMatches,
      hoverLinkRange: this.hoverLink
        ? { row: this.hoverLink.row, startCol: this.hoverLink.startCol, endCol: this.hoverLink.endCol }
        : null,
    });

    // If the glyph atlas wrapped around and reset mid-frame, re-render once immediately so all glyphs are fresh
    if (this.atlas.generation !== prevGen) {
      this.hub.render(this.canvas, this.atlas, {
        frame,
        metrics: this.metrics,
        theme: this.themeColors,
        focused: this.focused,
        cursorBlinkVisible: this.cursorBlinkVisible,
        asciiReadable: this.asciiReadable,
        readabilityStrength: this.readabilityStrength,
        searchMatches: this.searchMatches,
        hoverLinkRange: this.hoverLink
          ? { row: this.hoverLink.row, startCol: this.hoverLink.startCol, endCol: this.hoverLink.endCol }
          : null,
      });
    }

    this.syncImePosition(frame);
    this.syncScrollbar();
  }

  private syncImePosition(frame: GhosttyFrameSnapshot): void {
    const cx = frame.cursor.hasValue ? frame.cursor.x : 0;
    const cy = frame.cursor.hasValue ? frame.cursor.y : 0;
    this.textarea.style.left = `${Math.round(cx * this.metrics.cellWidthCss)}px`;
    this.textarea.style.top = `${Math.round(cy * this.metrics.cellHeightCss)}px`;
  }

  private syncScrollbar(): void {
    if (!this.engine) return;
    const sb = this.engine.getScrollbar();
    const scrollable = sb.total > sb.len && !this.engine.isAlternateScreen();
    this.scrollbar.classList.toggle("ghostty-terminal__scrollbar--visible", scrollable);
    if (!scrollable) return;

    const trackH = this.scrollbar.clientHeight || this.root.clientHeight;
    if (trackH <= 0) return;
    const thumbH = Math.max(SCROLLBAR_MIN_THUMB_PX, Math.round((sb.len / sb.total) * trackH));
    const maxOffset = Math.max(1, sb.total - sb.len);
    const ratio = Math.min(1, Math.max(0, sb.offset / maxOffset));
    const top = Math.round(ratio * (trackH - thumbH));
    this.scrollbarThumb.style.height = `${thumbH}px`;
    this.scrollbarThumb.style.transform = `translateY(${top}px)`;
  }

  private resetCursorBlink(): void {
    const wasHidden = !this.cursorBlinkVisible;
    this.stopCursorBlink();
    this.cursorBlinkVisible = true;
    if (wasHidden) {
      this.visualDirty = true;
      this.scheduleRender(false);
    }
    if (!this.focused || !this.live) return;
    this.cursorBlinkTimer = window.setInterval(() => {
      if (!this.focused || !this.live || !this.lastFrame?.cursor.blinking) {
        if (!this.cursorBlinkVisible) {
          this.cursorBlinkVisible = true;
          this.visualDirty = true;
          this.scheduleRender(false);
        }
        return;
      }
      this.cursorBlinkVisible = !this.cursorBlinkVisible;
      this.visualDirty = true;
      this.scheduleRender(false);
    }, CURSOR_BLINK_MS);
  }

  private stopCursorBlink(): void {
    if (this.cursorBlinkTimer !== null) {
      window.clearInterval(this.cursorBlinkTimer);
      this.cursorBlinkTimer = null;
    }
    this.cursorBlinkVisible = true;
  }

  // ============================================================================
  // Coordinate conversion (zoom-invariant on the spatial canvas!)
  // ============================================================================

  private clientToSurfacePx(clientX: number, clientY: number): { xCss: number; yCss: number; col: number; row: number } {
    const rect = this.canvas.getBoundingClientRect();
    const logicalW = this.canvas.offsetWidth || rect.width || 1;
    const logicalH = this.canvas.offsetHeight || rect.height || 1;
    const scaleX = rect.width > 0 ? rect.width / logicalW : 1;
    const scaleY = rect.height > 0 ? rect.height / logicalH : 1;
    const xCss = Math.max(0, Math.min(logicalW - 0.01, (clientX - rect.left) / scaleX));
    const yCss = Math.max(0, Math.min(logicalH - 0.01, (clientY - rect.top) / scaleY));
    const col = Math.max(0, Math.min(this.cols - 1, Math.floor(xCss / this.metrics.cellWidthCss)));
    const row = Math.max(0, Math.min(this.rows - 1, Math.floor(yCss / this.metrics.cellHeightCss)));
    return { xCss, yCss, col, row };
  }

  // ============================================================================
  // Link detection (OSC 8 hyperlinks + URLs + project file references)
  // ============================================================================

  private checkFileLink(candidate: string): Promise<boolean> {
    const now = Date.now();
    const cached = this.fileCheckCache.get(candidate);
    if (cached && now - cached.time < FILE_CHECK_TTL_MS) {
      return cached.result;
    }
    let pending: Promise<boolean>;
    try {
      pending = Promise.resolve(this.opts.canOpenFile(candidate)).catch(() => false);
    } catch {
      pending = Promise.resolve(false);
    }
    const entry: { time: number; result: Promise<boolean>; ok?: boolean } = {
      time: now,
      result: pending,
    };
    void entry.result.then((ok) => {
      entry.ok = ok;
    });
    this.fileCheckCache.set(candidate, entry);
    if (this.fileCheckCache.size > 128) {
      const oldest = this.fileCheckCache.keys().next();
      if (!oldest.done) this.fileCheckCache.delete(oldest.value);
    }
    return entry.result;
  }

  private detectLinkAt(col: number, row: number, includePendingFile = false): LinkHit | null {
    if (!this.engine) return null;

    // 1. Native OSC 8 hyperlink from libghostty-vt
    const oscUri = this.engine.getHyperlinkAtViewport(col, row);
    if (oscUri) {
      let startCol = col;
      let endCol = col;
      while (startCol > 0 && this.engine.getHyperlinkAtViewport(startCol - 1, row) === oscUri) startCol -= 1;
      while (endCol + 1 < this.cols && this.engine.getHyperlinkAtViewport(endCol + 1, row) === oscUri) endCol += 1;
      const isFile = Boolean(parseTerminalFileLink(oscUri));
      let target = oscUri;
      if (!isFile) {
        const rowInfo = this.engine.getViewportRowSlice(row, 0, 0);
        target = terminalLinkTarget(
          oscUri,
          { start: { x: startCol + 1, y: 1 }, end: { x: endCol + 1, y: 1 } },
          {
            getLine: (i) => i === 0 && rowInfo ? {
              isWrapped: rowInfo.isWrapped,
              translateToString: (_t, s = 0, e = this.cols) => this.engine!.getViewportRowSlice(row, s, e)?.text ?? "",
            } : undefined,
          },
          this.cols
        );
      }
      return {
        row,
        startCol,
        endCol,
        kind: isFile ? "file" : "url",
        target,
      };
    }

    const line = this.engine.getLinkLineAtViewport(col, row);
    if (!line) return null;
    const index = line.offsets[col];
    const columnsFor = (start: number, end: number) => ({
      startCol: line.offsets.findIndex((offset) => offset >= start && offset <= end),
      endCol: line.offsets.reduce((last, offset, i) => offset >= start && offset <= end ? i : last, -1),
    });

    // 2. Plain HTTP/HTTPS URL
    URL_REGEX.lastIndex = 0;
    let m: RegExpExecArray | null;
    while ((m = URL_REGEX.exec(line.text)) !== null) {
      const start = m.index;
      let raw = m[0];
      while (/[.,;:!?]$/.test(raw)) raw = raw.slice(0, -1);
      const end = start + raw.length - 1;
      if (index >= start && index <= end) {
        return { row, ...columnsFor(start, end), kind: "url", target: raw };
      }
    }

    // 3. File path link (verified via canOpenFile with a small TTL cache)
    const now = Date.now();
    for (const link of findTerminalFileLinks(line.text)) {
      if (!(index >= link.start && index < link.end)) continue;
      const cached = this.fileCheckCache.get(link.text);
      const cacheFresh = Boolean(cached && now - cached.time < FILE_CHECK_TTL_MS);
      if (cacheFresh && cached?.ok === false) continue;
      const hit: LinkHit = {
        row,
        ...columnsFor(link.start, link.end - 1),
        kind: "file",
        target: link.text,
      };
      if (includePendingFile || (cacheFresh && cached?.ok === true)) return hit;
      void this.checkFileLink(link.text).then((ok) => {
        if (!this.disposed && ok && this.hoverCell?.col === col && this.hoverCell?.row === row) {
          this.hoverLink = hit;
          this.visualDirty = true;
          this.root.classList.add("ghostty-terminal--link-hover");
          this.scheduleRender(false);
        }
      });
    }

    return null;
  }

  private activateLinkAt(
    event: MouseEvent,
    col: number,
    row: number,
    onRejected?: () => void,
    expected?: { kind: LinkHit["kind"]; target: string }
  ): void {
    const hit = this.detectLinkAt(col, row, true);
    if (!hit) {
      onRejected?.();
      return;
    }
    if (expected && (hit.kind !== expected.kind || hit.target !== expected.target)) {
      return;
    }
    if (hit.kind === "url") {
      event.preventDefault();
      event.stopPropagation();
      this.opts.onOpenUrl(hit.target);
      return;
    }
    const cached = this.fileCheckCache.get(hit.target);
    if (cached && Date.now() - cached.time < FILE_CHECK_TTL_MS && cached.ok === true) {
      this.opts.onOpenFile(event, hit.target);
      return;
    }
    void this.checkFileLink(hit.target).then((ok) => {
      if (this.disposed) return;
      if (ok) {
        this.opts.onOpenFile(event, hit.target);
      } else {
        onRejected?.();
      }
    });
  }

  // ============================================================================
  // DOM Event Handlers (Keyboard, IME, Mouse, Wheel, Scrollbar)
  // ============================================================================

  private attachDomListeners(): void {
    this.textarea.addEventListener("keydown", this.onKeyDown);
    this.textarea.addEventListener("keyup", this.onKeyUp);
    this.textarea.addEventListener("compositionstart", this.onCompositionStart);
    this.textarea.addEventListener("compositionend", this.onCompositionEnd);
    this.textarea.addEventListener("compositioncancel", this.onCompositionCancel);
    this.textarea.addEventListener("input", this.onTextareaInput);
    this.textarea.addEventListener("copy", this.onTextareaCopy);
    this.textarea.addEventListener("paste", this.onTextareaPaste);
    this.textarea.addEventListener("focus", this.onTextareaFocus);
    this.textarea.addEventListener("blur", this.onTextareaBlur);

    this.root.addEventListener("mousedown", this.onMouseDown);
    this.root.addEventListener("pointerdown", this.onPointerDown);
    this.root.addEventListener("pointermove", this.onPointerMove);
    this.root.addEventListener("pointerup", this.onPointerUp);
    this.root.addEventListener("pointercancel", this.onPointerUp);
    this.root.addEventListener("pointerleave", this.onPointerLeave);
    this.opts.host.addEventListener("wheel", this.onWheel, { passive: false });
    this.wheelCardTarget = this.opts.host.closest<HTMLElement>(".terminal-card");
    this.wheelCardTarget?.addEventListener("wheel", this.onCardWheelCapture, { capture: true, passive: false });

    this.scrollbar.addEventListener("pointerdown", this.onScrollbarPointerDown);
    window.addEventListener("pointermove", this.onScrollbarPointerMove);
    window.addEventListener("pointerup", this.onScrollbarPointerUp);
    window.addEventListener("pointercancel", this.onScrollbarPointerUp);
  }

  private detachDomListeners(): void {
    this.textarea.removeEventListener("keydown", this.onKeyDown);
    this.textarea.removeEventListener("keyup", this.onKeyUp);
    this.textarea.removeEventListener("compositionstart", this.onCompositionStart);
    this.textarea.removeEventListener("compositionend", this.onCompositionEnd);
    this.textarea.removeEventListener("compositioncancel", this.onCompositionCancel);
    this.textarea.removeEventListener("input", this.onTextareaInput);
    this.textarea.removeEventListener("copy", this.onTextareaCopy);
    this.textarea.removeEventListener("paste", this.onTextareaPaste);
    this.textarea.removeEventListener("focus", this.onTextareaFocus);
    this.textarea.removeEventListener("blur", this.onTextareaBlur);

    this.root.removeEventListener("mousedown", this.onMouseDown);
    this.root.removeEventListener("pointerdown", this.onPointerDown);
    this.root.removeEventListener("pointermove", this.onPointerMove);
    this.root.removeEventListener("pointerup", this.onPointerUp);
    this.root.removeEventListener("pointercancel", this.onPointerUp);
    this.root.removeEventListener("pointerleave", this.onPointerLeave);
    this.opts.host.removeEventListener("wheel", this.onWheel);
    this.wheelCardTarget?.removeEventListener("wheel", this.onCardWheelCapture, true);
    this.wheelCardTarget = null;

    this.scrollbar.removeEventListener("pointerdown", this.onScrollbarPointerDown);
    window.removeEventListener("pointermove", this.onScrollbarPointerMove);
    window.removeEventListener("pointerup", this.onScrollbarPointerUp);
    window.removeEventListener("pointercancel", this.onScrollbarPointerUp);
  }

  private readonly onMouseDown = (event: MouseEvent): void => {
    if ((event.target as HTMLElement).closest(".ghostty-terminal__scrollbar")) return;
    // Prevent Chromium from moving focus to ancestor <article class="terminal-card" tabIndex={-1}>
    // and blurring our hidden IME textarea immediately after pointerdown.
    event.preventDefault();
    this.focus();
    if (!this.selecting || !this.engine || event.button !== 0 || event.detail < 2) return;
    this.selecting = false;
    const { col, row } = this.clientToSurfacePx(event.clientX, event.clientY);
    const selected = event.detail === 2
      ? this.engine.selectWordAtViewport(col, row)
      : this.engine.selectLineAtViewport(col, row);
    if (selected) {
      this.scheduleRender(true);
      this.maybeCopyOnSelect();
    }
  };

  private readonly onTextareaCopy = (event: ClipboardEvent): void => {
    if (!this.engine?.hasSelection) return;
    const text = this.engine.getSelectionText();
    if (!text) return;
    event.preventDefault();
    event.clipboardData?.setData("text/plain", text);
    void window.canvasTTY.clipboard.writeText(text);
  };

  private readonly onTextareaPaste = (event: ClipboardEvent): void => {
    const text = event.clipboardData?.getData("text/plain");
    if (!text) return;
    event.preventDefault();
    this.paste(text);
  };

  private readonly onTextareaFocus = (): void => {
    this.focused = true;
    this.visualDirty = true;
    this.resetCursorBlink();
    if (!this.opts.getSuppressFocusReport()) {
      const seq = this.engine?.encodeFocusEvent(true);
      if (seq) this.opts.onData(seq, true);
    }
    this.scheduleRender(false);
  };

  private readonly onTextareaBlur = (): void => {
    this.focused = false;
    this.visualDirty = true;
    this.composing = false;
    this.stopCursorBlink();
    this.suppressedKeyCodes.clear();
    if (!this.opts.getSuppressFocusReport()) {
      const seq = this.engine?.encodeFocusEvent(false);
      if (seq) this.opts.onData(seq, true);
    }
    this.scheduleRender(false);
  };

  private readonly onCompositionStart = (): void => {
    this.composing = true;
  };

  private readonly onCompositionCancel = (): void => {
    this.composing = false;
    this.textarea.value = "";
  };

  private readonly onCompositionEnd = (event: CompositionEvent): void => {
    this.composing = false;
    const text = event.data || this.textarea.value;
    this.textarea.value = "";
    if (text) {
      this.redrawScrollAnchor = null;
      this.engine?.clearSelection();
      this.emitPtyInput(text);
      this.resetCursorBlink();
    }
  };

  private readonly onTextareaInput = (): void => {
    if (this.composing) return;
    const text = this.textarea.value;
    this.textarea.value = "";
    if (text) {
      this.redrawScrollAnchor = null;
      this.engine?.clearSelection();
      this.emitPtyInput(text);
      this.resetCursorBlink();
    }
  };

  private readonly onKeyDown = (event: KeyboardEvent): void => {
    if (!this.engine) return;
    if (event.isComposing || event.key === "Process" || event.key === "Dead") {
      return;
    }
    // Never allow a stale composing flag (e.g. after Wayland layout switch) to block normal keys
    this.composing = false;

    // Run CanvasTTY's custom shortcut handler first (copy, paste, search, page scroll, Codex keys, etc.)
    const allowDefault = this.opts.customKeyEventHandler(event);
    if (!allowDefault) {
      if (!event.repeat) {
        this.suppressedKeyCodes.add(event.code);
      }
      this.textarea.value = "";
      return;
    }

    // Pure modifier/layout-switch keys must NEVER clear an active selection (otherwise pressing
    // Ctrl or Shift before Ctrl+Shift+C wipes selection in Kitty keyboard report-all-keys mode).
    const isModifierOrLayoutKey =
      event.key === "Control" || event.key === "Shift" || event.key === "Alt" || event.key === "Meta"
      || event.key === "AltGraph" || event.key === "CapsLock" || event.key === "NumLock"
      || event.key === "ScrollLock" || event.key === "GroupNext" || event.key === "GroupPrevious"
      || event.key === "ISO_Next_Group" || event.key === "ISO_Prev_Group" || event.key === "ModeSwitch";

    // Pure modifier/layout-switch presses return null unless Kitty keyboard protocol asks for them
    const encoded = this.engine.encodeKeyEvent(event, event.repeat ? "repeat" : "press");
    if (encoded) {
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) this.suppressedKeyCodes.delete(event.code);
      this.textarea.value = "";
      if (!isModifierOrLayoutKey) {
        this.redrawScrollAnchor = null;
        this.engine.clearSelection();
      }
      this.emitPtyInput(encoded);
      this.resetCursorBlink();
      return;
    }

    // Fallback for any single-codepoint printable key (ASCII, Cyrillic, symbols, emoji)
    if (!event.ctrlKey && !event.metaKey && !event.altKey && Array.from(event.key).length === 1) {
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) this.suppressedKeyCodes.delete(event.code);
      this.textarea.value = "";
      this.redrawScrollAnchor = null;
      this.engine.clearSelection();
      this.emitPtyInput(event.key);
      this.resetCursorBlink();
    }
  };

  private readonly onKeyUp = (event: KeyboardEvent): void => {
    if (this.suppressedKeyCodes.delete(event.code)) return;
    if (!this.engine || event.isComposing || this.composing) return;
    const encoded = this.engine.encodeKeyEvent(event, "release");
    if (encoded) {
      this.emitPtyInput(encoded);
    }
  };

  private domButtonToGhostty(button: number): number {
    if (button === 0) return GhosttyMouseButton.LEFT;
    if (button === 1) return GhosttyMouseButton.MIDDLE;
    if (button === 2) return GhosttyMouseButton.RIGHT;
    return GhosttyMouseButton.UNKNOWN;
  }

  private readonly onPointerDown = (event: PointerEvent): void => {
    if (!this.engine) return;
    this.linkClickStart = null;
    if ((event.target as HTMLElement).closest(".ghostty-terminal__scrollbar")) return;

    this.focus();
    const pos = this.clientToSurfacePx(event.clientX, event.clientY);

    const bypassMouseReporting = event.shiftKey || (this.opts.isMacOS && event.altKey && this.opts.getCopyOnSelect());
    if (this.engine.isMouseTracking() && !bypassMouseReporting) {
      const linkModifier = this.opts.isMacOS ? event.metaKey : event.ctrlKey;
      const hit = event.button === 0 ? this.detectLinkAt(pos.col, pos.row, linkModifier) : null;
      if (hit !== null) {
        const cached = hit.kind === "file" ? this.fileCheckCache.get(hit.target) : undefined;
        const confirmedFile = cached !== undefined && Date.now() - cached.time < FILE_CHECK_TTL_MS && cached.ok === true;
        let fallbackMouse: { pressSeq: string; button: number } | undefined;
        if (hit.kind === "file" && !confirmedFile) {
          const btn = this.domButtonToGhostty(event.button);
          const pressSeq = this.engine.encodeMouseEvent({
            action: "press",
            button: btn,
            xPx: pos.xCss * this.metrics.dpr,
            yPx: pos.yCss * this.metrics.dpr,
            screenWidth: this.canvas.width,
            screenHeight: this.canvas.height,
            cellWidth: this.metrics.cellWidthPx,
            cellHeight: this.metrics.cellHeightPx,
            shift: event.shiftKey,
            ctrl: event.ctrlKey,
            alt: event.altKey,
            meta: event.metaKey,
            anyButtonPressed: true,
          });
          if (pressSeq) fallbackMouse = { pressSeq, button: btn };
        }
        this.linkClickStart = { col: pos.col, row: pos.row, kind: hit.kind, target: hit.target, fallbackMouse };
        event.preventDefault();
        return;
      }
      const btn = this.domButtonToGhostty(event.button);
      this.mouseButtonDown = btn;
      const seq = this.engine.encodeMouseEvent({
        action: "press",
        button: btn,
        xPx: pos.xCss * this.metrics.dpr,
        yPx: pos.yCss * this.metrics.dpr,
        screenWidth: this.canvas.width,
        screenHeight: this.canvas.height,
        cellWidth: this.metrics.cellWidthPx,
        cellHeight: this.metrics.cellHeightPx,
        shift: event.shiftKey,
        ctrl: event.ctrlKey,
        alt: event.altKey,
        meta: event.metaKey,
        anyButtonPressed: true,
      });
      if (seq) {
        event.preventDefault();
        this.emitPtyInput(seq);
        return;
      }
    }

    if (event.button !== 0) return;

    // Cancel mousedown below instead: Chromium suppresses that event (and its click count)
    // if the preceding mouse pointerdown is canceled.
    if (event.pointerType !== "mouse") event.preventDefault();
    // Anchor in screen coordinates so auto-scroll never detaches the start from the text.
    const sb = this.engine.getScrollbar();
    this.selecting = true;
    this.selMoved = false;
    this.selStartCol = pos.col;
    this.selStartScreenRow = sb.offset + pos.row;
    this.selRectangle = event.altKey;
    try {
      this.root.setPointerCapture(event.pointerId);
    } catch { /* ignore */ }
  };

  private readonly onPointerMove = (event: PointerEvent): void => {
    if (!this.engine) return;
    const pos = this.clientToSurfacePx(event.clientX, event.clientY);
    this.hoverCell = { col: pos.col, row: pos.row };

    if (this.selecting) {
      this.selPointerClientX = event.clientX;
      this.selPointerClientY = event.clientY;
      this.updateSelectionFromPointer(event.clientX, event.clientY);
      this.syncSelectionAutoScroll();
      return;
    }

    if (this.engine.isMouseTracking() && !event.shiftKey) {
      const seq = this.engine.encodeMouseEvent({
        action: "motion",
        button: this.mouseButtonDown,
        xPx: pos.xCss * this.metrics.dpr,
        yPx: pos.yCss * this.metrics.dpr,
        screenWidth: this.canvas.width,
        screenHeight: this.canvas.height,
        cellWidth: this.metrics.cellWidthPx,
        cellHeight: this.metrics.cellHeightPx,
        shift: event.shiftKey,
        ctrl: event.ctrlKey,
        alt: event.altKey,
        meta: event.metaKey,
        anyButtonPressed: event.buttons !== 0,
      });
      if (seq) this.opts.onData(seq, false);
    }

    // Update hover link underline
    const hit = this.detectLinkAt(pos.col, pos.row);
    const changed = (hit?.target ?? null) !== (this.hoverLink?.target ?? null)
      || (hit?.row ?? -1) !== (this.hoverLink?.row ?? -1);
    if (changed) {
      this.hoverLink = hit;
      this.visualDirty = true;
      this.root.classList.toggle("ghostty-terminal--link-hover", hit !== null);
      this.scheduleRender(false);
    }
  };

  private readonly onPointerUp = (event: PointerEvent): void => {
    if (!this.engine) return;
    const pos = this.clientToSurfacePx(event.clientX, event.clientY);

    if (this.linkClickStart !== null) {
      const start = this.linkClickStart;
      this.linkClickStart = null;
      if (event.type !== "pointercancel" && start.col === pos.col && start.row === pos.row) {
        const fallback = start.fallbackMouse;
        const releaseInputSeq = this.ptyInputSeq;
        const forwardFallback = fallback ? (): void => {
          // Drop stale fallback if the user already sent newer PTY input while canOpenFile was pending.
          if (this.disposed || !this.engine?.isMouseTracking() || this.ptyInputSeq !== releaseInputSeq) return;
          this.emitPtyInput(fallback.pressSeq);
          const releaseSeq = this.engine.encodeMouseEvent({
            action: "release",
            button: fallback.button,
            xPx: pos.xCss * this.metrics.dpr,
            yPx: pos.yCss * this.metrics.dpr,
            screenWidth: this.canvas.width,
            screenHeight: this.canvas.height,
            cellWidth: this.metrics.cellWidthPx,
            cellHeight: this.metrics.cellHeightPx,
            shift: event.shiftKey,
            ctrl: event.ctrlKey,
            alt: event.altKey,
            meta: event.metaKey,
            anyButtonPressed: false,
          });
          if (releaseSeq) this.emitPtyInput(releaseSeq);
        } : undefined;
        this.activateLinkAt(event, pos.col, pos.row, forwardFallback, { kind: start.kind, target: start.target });
      }
      return;
    }

    if (this.mouseButtonDown !== null) {
      const btn = this.mouseButtonDown;
      this.mouseButtonDown = null;
      if (this.engine.isMouseTracking()) {
        const seq = this.engine.encodeMouseEvent({
          action: "release",
          button: btn,
          xPx: pos.xCss * this.metrics.dpr,
          yPx: pos.yCss * this.metrics.dpr,
          screenWidth: this.canvas.width,
          screenHeight: this.canvas.height,
          cellWidth: this.metrics.cellWidthPx,
          cellHeight: this.metrics.cellHeightPx,
          shift: event.shiftKey,
          ctrl: event.ctrlKey,
          alt: event.altKey,
          meta: event.metaKey,
          anyButtonPressed: false,
        });
        if (seq) this.emitPtyInput(seq);
      }
      return;
    }

    if (!this.selecting) return;
    this.selecting = false;
    this.stopSelectionAutoScroll();
    try {
      if (this.root.hasPointerCapture(event.pointerId)) {
        this.root.releasePointerCapture(event.pointerId);
      }
    } catch { /* ignore */ }

    if (this.selMoved) {
      this.maybeCopyOnSelect();
    } else {
      // Plain click without drag: clear selection or open hovered link
      if (this.engine.hasSelection) {
        this.engine.clearSelection();
        this.scheduleRender(true);
      }
      if (event.type !== "pointercancel") {
        this.activateLinkAt(event, pos.col, pos.row);
      }
    }
  };

  private readonly onPointerLeave = (): void => {
    this.hoverCell = null;
    this.linkClickStart = null;
    if (this.hoverLink) {
      this.hoverLink = null;
      this.visualDirty = true;
      this.root.classList.remove("ghostty-terminal--link-hover");
      this.scheduleRender(false);
    }
  };

  private updateSelectionFromPointer(clientX: number, clientY: number): void {
    if (!this.engine) return;
    const pos = this.clientToSurfacePx(clientX, clientY);
    const sb = this.engine.getScrollbar();
    const endScreenRow = sb.offset + pos.row;
    if (pos.col !== this.selStartCol || endScreenRow !== this.selStartScreenRow) {
      this.selMoved = true;
    }
    if (this.selMoved) {
      this.engine.setSelectionByScreen(
        this.selStartCol,
        this.selStartScreenRow,
        pos.col,
        endScreenRow,
        this.selRectangle
      );
      this.ignoreSyncHoldOnce = true;
      this.scheduleRender(true);
    }
  }

  private selectionAutoScrollStep(): number {
    const rect = this.canvas.getBoundingClientRect();
    const logicalH = this.canvas.offsetHeight || rect.height || 1;
    const scaleY = rect.height > 0 ? rect.height / logicalH : 1;
    const invScale = Number.isFinite(scaleY) && scaleY > 0 ? 1 / scaleY : 1;
    const overshootTop = (rect.top - this.selPointerClientY) * invScale - 4;
    if (overshootTop > 0) {
      return -Math.min(6, Math.max(1, Math.ceil(overshootTop / 24)));
    }
    const overshootBottom = (this.selPointerClientY - rect.bottom) * invScale - 4;
    if (overshootBottom > 0) {
      return Math.min(6, Math.max(1, Math.ceil(overshootBottom / 24)));
    }
    return 0;
  }

  private syncSelectionAutoScroll(): void {
    if (!this.selecting || this.selectionAutoScrollStep() === 0) {
      this.stopSelectionAutoScroll();
      return;
    }
    if (this.selAutoScrollTimer !== null) return;
    this.selAutoScrollTimer = window.setInterval(() => {
      if (!this.selecting || !this.engine || this.disposed) {
        this.stopSelectionAutoScroll();
        return;
      }
      const delta = this.selectionAutoScrollStep();
      if (delta === 0) {
        this.stopSelectionAutoScroll();
        return;
      }
      this.scrollViewportByDelta(delta);
      this.selMoved = true;
      this.updateSelectionFromPointer(this.selPointerClientX, this.selPointerClientY);
    }, SELECTION_AUTOSCROLL_MS);
  }

  private stopSelectionAutoScroll(): void {
    if (this.selAutoScrollTimer !== null) {
      clearInterval(this.selAutoScrollTimer);
      this.selAutoScrollTimer = null;
    }
  }

  private maybeCopyOnSelect(): void {
    if (!this.opts.getCopyOnSelect() || !this.engine?.hasSelection) return;
    const text = this.engine.getSelectionText();
    if (text) {
      void window.canvasTTY.clipboard.writeText(text);
    }
  }

  private readonly onCardWheelCapture = (event: WheelEvent): void => {
    const target = event.target;
    if (!(target instanceof Element) || this.opts.host.contains(target)) return;
    if (this.opts.getCaptureCanvasWheel()) return;
    if (!target.closest(".terminal-card__resize-handle")) return;
    const rect = this.opts.host.getBoundingClientRect();
    if (
      event.clientX >= rect.left && event.clientX < rect.left + rect.width
      && event.clientY >= rect.top && event.clientY < rect.top + rect.height
    ) {
      this.onWheel(event);
    }
  };

  private readonly onWheel = (event: WheelEvent): void => {
    if (!this.engine) return;
    // Canvas capture-phase wheel router already intercepts and stops canvas-owned wheel events
    // before they reach the terminal; here we only defer modifier zoom chords and pure horizontal scroll.
    if (event.ctrlKey || event.metaKey) return;
    // Read the units first: browsers may choose legacy delta units on first access.
    const deltaMode = event.deltaMode;
    const deltaY = event.deltaY;
    if (!Number.isFinite(deltaY) || Math.abs(deltaY) < 0.001) return;

    event.preventDefault();
    event.stopPropagation();

    const now = performance.now();
    const dir = this.opts.getInvertWheel() ? -1 : 1;
    const rawSigned = deltaY * dir;

    // Reset fractional remainder when direction flips or after an idle pause (matches native Ghostty).
    if (
      now - this.wheelLastTimestamp > WHEEL_IDLE_RESET_MS
      || (this.wheelRemainder !== 0 && Math.sign(rawSigned) !== Math.sign(this.wheelRemainder))
    ) {
      this.wheelRemainder = 0;
    }
    this.wheelLastTimestamp = now;
    if (this.wheelIdleTimer !== null) window.clearTimeout(this.wheelIdleTimer);
    this.wheelIdleTimer = window.setTimeout(() => {
      this.wheelIdleTimer = null;
      if (!this.disposed) this.opts.onViewportOrCursorChange();
    }, WHEEL_IDLE_RESET_MS);

    const lineStepPx = Math.max(12, this.metrics.cellHeightCss);
    let linesDelta = 0;
    let discreteNotches = 0;

    if (deltaMode === WheelEvent.DOM_DELTA_LINE) {
      linesDelta = rawSigned;
      discreteNotches = Math.max(1, Math.round(Math.abs(deltaY) / WHEEL_DISCRETE_LINES));
    } else if (deltaMode === WheelEvent.DOM_DELTA_PAGE) {
      linesDelta = rawSigned * this.rows;
      discreteNotches = 1;
    } else {
      const wheelDeltaY = (event as WheelEvent & { wheelDeltaY?: number }).wheelDeltaY;
      // Large integer pixel deltas can come from trackpad momentum too.
      if (typeof wheelDeltaY === "number" && wheelDeltaY !== 0 && wheelDeltaY % 120 === 0 && Math.abs(deltaY) >= 32) {
        discreteNotches = Math.abs(wheelDeltaY) / 120;
        linesDelta = Math.sign(rawSigned) * discreteNotches * WHEEL_DISCRETE_LINES;
      } else {
        // Precision trackpad / high-res wheel: accumulate in cell-height units.
        linesDelta = rawSigned / lineStepPx;
      }
    }

    this.wheelRemainder += linesDelta;
    const lines = Math.trunc(this.wheelRemainder);
    if (lines === 0) return;
    this.wheelRemainder -= lines;

    if (!event.shiftKey) {
      const pos = this.clientToSurfacePx(event.clientX, event.clientY);
      const isMouse = this.engine.isMouseTracking();
      // In mouse-tracking TUIs, send 1 wheel event per discrete notch (matching xterm & Ghostty),
      // rather than repeating 3x per notch. In alt-scroll (mode 1007), send line-count arrows.
      const appTicks = isMouse
        ? (discreteNotches > 0 ? discreteNotches : Math.min(3, Math.abs(lines)))
        : Math.abs(lines);
      const appSeq = this.engine.encodeWheelAsMouseOrKeys(
        lines,
        pos.xCss * this.metrics.dpr,
        pos.yCss * this.metrics.dpr,
        {
          screenWidth: this.canvas.width,
          screenHeight: this.canvas.height,
          cellWidth: this.metrics.cellWidthPx,
          cellHeight: this.metrics.cellHeightPx,
        },
        { shift: event.shiftKey, ctrl: event.ctrlKey, alt: event.altKey, meta: event.metaKey },
        appTicks
      );
      if (appSeq) {
        // Clear local grid selection when the TUI scrolls its own content underneath
        if (this.engine.hasSelection) {
          this.engine.clearSelection();
          this.scheduleRender(true);
        }
        this.emitPtyInput(appSeq);
        return;
      }
    }

    // Always respond to local scrollback wheel gestures immediately (matching standalone Ghostty).
    this.scrollViewportByDelta(lines);
  };

  private readonly onScrollbarPointerDown = (event: PointerEvent): void => {
    if (!this.engine || event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    const sb = this.engine.getScrollbar();
    if (sb.total <= sb.len) return;
    this.redrawScrollAnchor = null;

    if (event.target === this.scrollbarThumb) {
      this.scrollbarDragging = true;
      this.scrollbarDragStartY = event.clientY;
      this.scrollbarDragStartOffset = sb.offset;
      this.scrollbarDragPointerId = event.pointerId;
      this.scrollbar.classList.add("ghostty-terminal__scrollbar--dragging");
      try {
        this.scrollbar.setPointerCapture(event.pointerId);
      } catch { /* ignore */ }
      return;
    }

    // Click on scrollbar track centers the thumb on the pointer using the exact same geometry as drag/sync
    const rect = this.scrollbar.getBoundingClientRect();
    const cssTrackH = this.scrollbar.clientHeight || this.root.clientHeight || 1;
    const scale = rect.height > 0 ? rect.height / cssTrackH : 1;
    const invScale = Number.isFinite(scale) && scale > 0 ? 1 / scale : 1;
    const thumbH = Math.max(SCROLLBAR_MIN_THUMB_PX, Math.round((sb.len / sb.total) * cssTrackH));
    const usable = Math.max(1, cssTrackH - thumbH);
    const clickCssY = (event.clientY - rect.top) * invScale;
    const frac = Math.min(1, Math.max(0, (clickCssY - thumbH / 2) / usable));
    const targetRow = Math.round(frac * Math.max(0, sb.total - sb.len));
    this.scrollViewportToRow(targetRow);

    // Allow holding and dragging immediately after a track click
    this.scrollbarDragging = true;
    this.scrollbarDragStartY = event.clientY;
    this.scrollbarDragStartOffset = targetRow;
    this.scrollbarDragPointerId = event.pointerId;
    this.scrollbar.classList.add("ghostty-terminal__scrollbar--dragging");
    try {
      this.scrollbar.setPointerCapture(event.pointerId);
    } catch { /* ignore */ }
  };

  private readonly onScrollbarPointerMove = (event: PointerEvent): void => {
    if (!this.scrollbarDragging || !this.engine) return;
    const sb = this.engine.getScrollbar();
    const maxOffset = Math.max(1, sb.total - sb.len);
    const rect = this.scrollbar.getBoundingClientRect();
    const cssTrackH = this.scrollbar.clientHeight || this.root.clientHeight || 1;
    const scale = rect.height > 0 ? rect.height / cssTrackH : 1;
    const thumbH = Math.max(SCROLLBAR_MIN_THUMB_PX, Math.round((sb.len / sb.total) * cssTrackH));
    const usable = Math.max(1, cssTrackH - thumbH);
    const deltaCssY = (event.clientY - this.scrollbarDragStartY) / (Number.isFinite(scale) && scale > 0 ? scale : 1);
    const deltaOffset = Math.round((deltaCssY / usable) * maxOffset);
    const nextRow = Math.max(0, Math.min(maxOffset, this.scrollbarDragStartOffset + deltaOffset));
    this.scrollViewportToRow(nextRow);
  };

  private readonly onScrollbarPointerUp = (): void => {
    if (!this.scrollbarDragging) return;
    this.scrollbarDragging = false;
    if (this.scrollbarDragPointerId !== null) {
      try {
        if (this.scrollbar.hasPointerCapture(this.scrollbarDragPointerId)) {
          this.scrollbar.releasePointerCapture(this.scrollbarDragPointerId);
        }
      } catch { /* ignore */ }
      this.scrollbarDragPointerId = null;
    }
    this.scrollbar.classList.remove("ghostty-terminal__scrollbar--dragging");
    if (this.pendingFitAfterDrag) {
      this.pendingFitAfterDrag = false;
      this.fit();
    }
  };

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.stopCursorBlink();
    this.stopSelectionAutoScroll();
    if (this.syncRenderTimer !== null) {
      window.clearTimeout(this.syncRenderTimer);
      this.syncRenderTimer = null;
    }
    if (this.wheelIdleTimer !== null) {
      window.clearTimeout(this.wheelIdleTimer);
      this.wheelIdleTimer = null;
    }
    if (this.renderRaf !== null) {
      cancelAnimationFrame(this.renderRaf);
      this.renderRaf = null;
    }
    this.resizeObserver.disconnect();
    if (this.dprMediaQuery && this.dprListener) {
      this.dprMediaQuery.removeEventListener("change", this.dprListener);
    }
    this.detachDomListeners();
    this.unsubBackendRestored?.();
    this.unsubBackendRestored = null;
    this.hub?.releaseCanvas(this.canvas);
    this.engine?.dispose();
    this.engine = null;
    this.pendingWrites = [];
    this.root.remove();
  }
}
