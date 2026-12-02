import { GhosttyMouseButton, loadGhosttyWasm } from "./ghosttyAbi";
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
import { parseTerminalFileLink } from "../../../../../shared/terminalFileLink";
import "./ghosttyTerminal.css";

const URL_REGEX = /\bhttps?:\/\/[^\s<>"'`)\]]+/g;
const FILE_LINK_REGEX = /(?:^|[\s([{"'`])((?:(?:[A-Za-z]:[\\/]|\/|~\/|\.\.?\/)?(?:[\w.@+-]+[\\/])*[\w.@+-]+\.[A-Za-z0-9]{1,12})(?::\d+(?::\d+)?)?)/g;

const CURSOR_BLINK_MS = 530;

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
  private readonly canvas: HTMLCanvasElement;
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
  private lastFrame: GhosttyFrameSnapshot | null = null;
  private searchMatches: GhosttySearchViewportMatch[] = [];
  private hoverLink: LinkHit | null = null;
  private wheelRemainder = 0;

  // Selection drag state
  private selecting = false;
  private selStartCol = 0;
  private selStartScreenRow = 0;
  private selMoved = false;
  private selRectangle = false;
  private mouseButtonDown: number | null = null;
  private scrollbarDragging = false;
  private scrollbarDragStartY = 0;
  private scrollbarDragStartOffset = 0;

  // Pending writes buffered during async WASM/GPU init
  private pendingWrites: Array<{ data: string; parsed?: () => void }> = [];
  private composing = false;
  private fileCheckCache = new Map<string, boolean>();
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
    this.resetCursorBlink();
    if (document.activeElement !== this.textarea) {
      this.textarea.focus({ preventScroll: true });
    }
    this.scheduleRender(false);
  }

  blur(): void {
    this.focused = false;
    this.stopCursorBlink();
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
    const prevSb = this.engine.getScrollbar();
    const maxPrev = Math.max(0, prevSb.total - prevSb.len);
    const wasScrolledUp = !this.engine.isAlternateScreen() && maxPrev > 0 && prevSb.offset < maxPrev;
    const prevOffset = prevSb.offset;

    const { titleChanged, queryReplies } = this.engine.write(data);
    if (wasScrolledUp && !this.engine.isAlternateScreen()) {
      const nextSb = this.engine.getScrollbar();
      const maxNext = Math.max(0, nextSb.total - nextSb.len);
      if (nextSb.offset !== prevOffset && nextSb.offset >= maxNext) {
        this.engine.scrollViewportRow(Math.min(prevOffset, maxNext));
      }
    }
    if (titleChanged !== null) {
      this.opts.onTitleChange(titleChanged.trim() ? titleChanged : null);
    }
    for (const reply of queryReplies) {
      this.opts.onData(reply, true);
    }
    parsed?.();
    this.scheduleRender(false);
    this.opts.onViewportOrCursorChange();
  }

  paste(text: string): void {
    if (!this.engine || !text || this.disposed) return;
    const encoded = this.engine.encodePasteText(text);
    if (encoded) {
      this.opts.onData(encoded, false);
    }
  }

  scrollPages(direction: number): void {
    if (!this.engine || direction === 0) return;
    const step = Math.max(1, this.engine.currentRows - 1) * direction;
    this.engine.scrollViewportDelta(step);
    this.scheduleRender(true);
    this.opts.onViewportOrCursorChange();
  }

  scrollToBottom(): void {
    if (!this.engine) return;
    this.engine.scrollViewportBottom();
    this.scheduleRender(true);
    this.opts.onViewportOrCursorChange();
  }

  search(query: string, direction: "next" | "previous"): void {
    if (!this.engine) return;
    if (!query) {
      this.clearSearch();
      return;
    }
    const result = this.engine.search(query, direction === "next" ? "next" : "prev");
    this.searchMatches = result.matches;
    this.opts.onSearchResults({ current: result.current, total: result.total });
    this.scheduleRender(true);
    this.opts.onViewportOrCursorChange();
  }

  clearSearch(): void {
    if (!this.engine) return;
    this.engine.clearSearch();
    this.searchMatches = [];
    this.opts.onSearchResults({ current: 0, total: 0 });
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
    const dims = this.computeGridDimensions();
    if (!dims) return;

    const prevSb = this.engine.getScrollbar();
    const maxPrev = Math.max(0, prevSb.total - prevSb.len);
    const wasAtBottom = prevSb.offset >= maxPrev;
    const prevDistanceFromBottom = maxPrev - prevSb.offset;

    const changed = dims.cols !== this.engine.currentCols || dims.rows !== this.engine.currentRows;
    this.syncCanvasSize(dims.cols, dims.rows);
    if (changed) {
      this.engine.resize(dims.cols, dims.rows, this.metrics.cellWidthPx, this.metrics.cellHeightPx);
      if (wasAtBottom) {
        this.engine.scrollViewportBottom();
      } else if (!this.engine.isAlternateScreen()) {
        const nextSb = this.engine.getScrollbar();
        const maxNext = Math.max(0, nextSb.total - nextSb.len);
        const restoredRow = Math.max(0, Math.min(maxNext, maxNext - prevDistanceFromBottom));
        this.engine.scrollViewportRow(restoredRow);
      }
      this.opts.onResize(dims.cols, dims.rows);
    }
    this.scheduleRender(true);
    this.opts.onViewportOrCursorChange();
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
    const force = this.forceFullRender;
    this.forceFullRender = false;

    const prevGen = this.atlas.generation;
    const frame = this.engine.extractFrame(force);
    this.lastFrame = frame;

    const widthPx = frame.cols * this.metrics.cellWidthPx;
    const heightPx = frame.rows * this.metrics.cellHeightPx;
    if (this.canvas.width !== widthPx || this.canvas.height !== heightPx) {
      this.syncCanvasSize(frame.cols, frame.rows);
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
    const thumbH = Math.max(20, Math.round((sb.len / sb.total) * trackH));
    const maxOffset = Math.max(1, sb.total - sb.len);
    const ratio = Math.min(1, Math.max(0, sb.offset / maxOffset));
    const top = Math.round(ratio * (trackH - thumbH));
    this.scrollbarThumb.style.height = `${thumbH}px`;
    this.scrollbarThumb.style.transform = `translateY(${top}px)`;
  }

  private resetCursorBlink(): void {
    this.stopCursorBlink();
    this.cursorBlinkVisible = true;
    if (!this.focused || !this.live) return;
    this.cursorBlinkTimer = window.setInterval(() => {
      if (!this.focused || !this.live || !this.lastFrame?.cursor.blinking) {
        if (!this.cursorBlinkVisible) {
          this.cursorBlinkVisible = true;
          this.scheduleRender(false);
        }
        return;
      }
      this.cursorBlinkVisible = !this.cursorBlinkVisible;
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

  private detectLinkAt(col: number, row: number): LinkHit | null {
    if (!this.engine) return null;

    // 1. Native OSC 8 hyperlink from libghostty-vt
    const oscUri = this.engine.getHyperlinkAtViewport(col, row);
    if (oscUri) {
      let startCol = col;
      let endCol = col;
      while (startCol > 0 && this.engine.getHyperlinkAtViewport(startCol - 1, row) === oscUri) startCol -= 1;
      while (endCol + 1 < this.cols && this.engine.getHyperlinkAtViewport(endCol + 1, row) === oscUri) endCol += 1;
      return {
        row,
        startCol,
        endCol,
        kind: parseTerminalFileLink(oscUri) ? "file" : "url",
        target: oscUri,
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

    // 3. File path link (verified via canOpenFile with small cache)
    FILE_LINK_REGEX.lastIndex = 0;
    while ((m = FILE_LINK_REGEX.exec(line.text)) !== null) {
      const candidate = m[1];
      const offsetInMatch = m[0].indexOf(candidate);
      const start = m.index + offsetInMatch;
      const end = start + candidate.length - 1;
      if (index >= start && index <= end) {
        const hit: LinkHit = { row, ...columnsFor(start, end), kind: "file", target: candidate };
        const cached = this.fileCheckCache.get(candidate);
        if (cached === true) {
          return hit;
        }
        if (cached === undefined) {
          this.fileCheckCache.set(candidate, false);
          if (this.fileCheckCache.size > 200) this.fileCheckCache.clear();
          void this.opts.canOpenFile(candidate).then((ok) => {
            if (this.disposed) return;
            this.fileCheckCache.set(candidate, ok);
            if (ok) {
              this.hoverLink = hit;
              this.root.classList.add("ghostty-terminal--link-hover");
              this.scheduleRender(false);
            }
          });
        }
      }
    }

    return null;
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
    this.root.addEventListener("pointerleave", this.onPointerLeave);
    this.root.addEventListener("wheel", this.onWheel, { passive: false });

    this.scrollbar.addEventListener("pointerdown", this.onScrollbarPointerDown);
    window.addEventListener("pointermove", this.onScrollbarPointerMove);
    window.addEventListener("pointerup", this.onScrollbarPointerUp);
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
    this.root.removeEventListener("pointerleave", this.onPointerLeave);
    this.root.removeEventListener("wheel", this.onWheel);

    this.scrollbar.removeEventListener("pointerdown", this.onScrollbarPointerDown);
    window.removeEventListener("pointermove", this.onScrollbarPointerMove);
    window.removeEventListener("pointerup", this.onScrollbarPointerUp);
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
    this.resetCursorBlink();
    if (!this.opts.getSuppressFocusReport()) {
      const seq = this.engine?.encodeFocusEvent(true);
      if (seq) this.opts.onData(seq, true);
    }
    this.scheduleRender(false);
  };

  private readonly onTextareaBlur = (): void => {
    this.focused = false;
    this.composing = false;
    this.stopCursorBlink();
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
      this.engine?.clearSelection();
      this.opts.onData(text, false);
      this.resetCursorBlink();
    }
  };

  private readonly onTextareaInput = (): void => {
    if (this.composing) return;
    const text = this.textarea.value;
    this.textarea.value = "";
    if (text) {
      this.engine?.clearSelection();
      this.opts.onData(text, false);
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
      this.textarea.value = "";
      if (!isModifierOrLayoutKey) {
        this.engine.clearSelection();
      }
      this.opts.onData(encoded, false);
      this.resetCursorBlink();
      return;
    }

    // Fallback for any single-codepoint printable key (ASCII, Cyrillic, symbols, emoji)
    if (!event.ctrlKey && !event.metaKey && !event.altKey && Array.from(event.key).length === 1) {
      event.preventDefault();
      event.stopPropagation();
      this.textarea.value = "";
      this.engine.clearSelection();
      this.opts.onData(event.key, false);
      this.resetCursorBlink();
    }
  };

  private readonly onKeyUp = (event: KeyboardEvent): void => {
    if (!this.engine || event.isComposing || this.composing) return;
    const encoded = this.engine.encodeKeyEvent(event, "release");
    if (encoded) {
      this.opts.onData(encoded, false);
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
    if ((event.target as HTMLElement).closest(".ghostty-terminal__scrollbar")) return;

    this.focus();
    const pos = this.clientToSurfacePx(event.clientX, event.clientY);

    const bypassMouseReporting = event.shiftKey || (this.opts.isMacOS && event.altKey && this.opts.getCopyOnSelect());
    if (this.engine.isMouseTracking() && !bypassMouseReporting) {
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
        this.opts.onData(seq, false);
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

    if (this.selecting) {
      // Auto-scroll when dragging above or below viewport
      const rect = this.canvas.getBoundingClientRect();
      if (event.clientY < rect.top - 4) {
        this.engine.scrollViewportDelta(-1);
        this.selMoved = true;
      } else if (event.clientY > rect.bottom + 4) {
        this.engine.scrollViewportDelta(1);
        this.selMoved = true;
      }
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
        this.scheduleRender(true);
      }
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
      this.root.classList.toggle("ghostty-terminal--link-hover", hit !== null);
      this.scheduleRender(false);
    }
  };

  private readonly onPointerUp = (event: PointerEvent): void => {
    if (!this.engine) return;
    const pos = this.clientToSurfacePx(event.clientX, event.clientY);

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
        if (seq) this.opts.onData(seq, false);
      }
      return;
    }

    if (!this.selecting) return;
    this.selecting = false;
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
      const hit = this.detectLinkAt(pos.col, pos.row);
      if (hit) {
        if (hit.kind === "file") {
          this.opts.onOpenFile(event, hit.target);
        } else {
          event.preventDefault();
          event.stopPropagation();
          this.opts.onOpenUrl(hit.target);
        }
      }
    }
  };

  private readonly onPointerLeave = (): void => {
    if (this.hoverLink) {
      this.hoverLink = null;
      this.root.classList.remove("ghostty-terminal--link-hover");
      this.scheduleRender(false);
    }
  };

  private maybeCopyOnSelect(): void {
    if (!this.opts.getCopyOnSelect() || !this.engine?.hasSelection) return;
    const text = this.engine.getSelectionText();
    if (text) {
      void window.canvasTTY.clipboard.writeText(text);
    }
  }

  private readonly onWheel = (event: WheelEvent): void => {
    if (!this.engine) return;
    // Canvas capture-phase wheel router already intercepts and stops canvas-owned wheel events
    // before they reach .ghostty-terminal; here we only defer modifier zoom chords and pure horizontal scroll.
    if (event.ctrlKey || event.metaKey) return;
    if (Math.abs(event.deltaY) < 0.001) return;

    event.preventDefault();
    event.stopPropagation();

    const dir = this.opts.getInvertWheel() ? -1 : 1;
    const lineStepPx = Math.max(12, this.metrics.cellHeightCss);
    const linesDelta = event.deltaMode === WheelEvent.DOM_DELTA_LINE
      ? event.deltaY * dir
      : event.deltaMode === WheelEvent.DOM_DELTA_PAGE
        ? event.deltaY * this.rows * dir
        : (event.deltaY * dir) / (lineStepPx * 2);

    this.wheelRemainder += linesDelta;
    const lines = this.wheelRemainder > 0 ? Math.floor(this.wheelRemainder) : Math.ceil(this.wheelRemainder);
    if (lines === 0) return;
    this.wheelRemainder -= lines;

    const pos = this.clientToSurfacePx(event.clientX, event.clientY);
    const appSeq = event.shiftKey
      ? null
      : this.engine.encodeWheelAsMouseOrKeys(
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
        Math.abs(lines)
      );
    if (appSeq) {
      // Clear local grid selection when the TUI scrolls its own content underneath
      if (this.engine.hasSelection) {
        this.engine.clearSelection();
        this.scheduleRender(true);
      }
      this.opts.onData(appSeq, false);
      return;
    }

    // Smooth scrollback scrolling in normal screen
    this.engine.scrollViewportDelta(lines);
    this.scheduleRender(true);
    this.opts.onViewportOrCursorChange();
  };

  private readonly onScrollbarPointerDown = (event: PointerEvent): void => {
    if (!this.engine || event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    const sb = this.engine.getScrollbar();
    if (sb.total <= sb.len) return;

    if (event.target === this.scrollbarThumb) {
      this.scrollbarDragging = true;
      this.scrollbarDragStartY = event.clientY;
      this.scrollbarDragStartOffset = sb.offset;
      this.scrollbar.classList.add("ghostty-terminal__scrollbar--dragging");
      return;
    }

    // Click on scrollbar track jumps directly to position
    const rect = this.scrollbar.getBoundingClientRect();
    const frac = Math.min(1, Math.max(0, (event.clientY - rect.top) / Math.max(1, rect.height)));
    const targetRow = Math.round(frac * Math.max(0, sb.total - sb.len));
    this.engine.scrollViewportRow(targetRow);
    this.scheduleRender(true);
    this.opts.onViewportOrCursorChange();
  };

  private readonly onScrollbarPointerMove = (event: PointerEvent): void => {
    if (!this.scrollbarDragging || !this.engine) return;
    const sb = this.engine.getScrollbar();
    const maxOffset = Math.max(1, sb.total - sb.len);
    const trackH = this.scrollbar.getBoundingClientRect().height || 1;
    const thumbH = Math.max(20, (sb.len / sb.total) * trackH);
    const usable = Math.max(1, trackH - thumbH);
    const deltaOffset = Math.round(((event.clientY - this.scrollbarDragStartY) / usable) * maxOffset);
    const nextRow = Math.max(0, Math.min(maxOffset, this.scrollbarDragStartOffset + deltaOffset));
    this.engine.scrollViewportRow(nextRow);
    this.scheduleRender(true);
    this.opts.onViewportOrCursorChange();
  };

  private readonly onScrollbarPointerUp = (): void => {
    if (!this.scrollbarDragging) return;
    this.scrollbarDragging = false;
    this.scrollbar.classList.remove("ghostty-terminal__scrollbar--dragging");
  };

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.stopCursorBlink();
    if (this.renderRaf !== null) {
      cancelAnimationFrame(this.renderRaf);
      this.renderRaf = null;
    }
    this.resizeObserver.disconnect();
    if (this.dprMediaQuery && this.dprListener) {
      this.dprMediaQuery.removeEventListener("change", this.dprListener);
    }
    this.detachDomListeners();
    this.hub?.releaseCanvas(this.canvas);
    this.engine?.dispose();
    this.engine = null;
    this.pendingWrites = [];
    this.root.remove();
  }
}
