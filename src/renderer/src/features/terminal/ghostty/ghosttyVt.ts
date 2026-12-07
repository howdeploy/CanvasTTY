import {
  DOM_CODE_TO_GHOSTTY_KEY,
  GHOSTTY_MODE_ALT_SCROLL,
  GHOSTTY_MODE_BRACKETED_PASTE,
  GHOSTTY_MODE_FOCUS_EVENT,
  GHOSTTY_MODE_SYNC_OUTPUT,
  GHOSTTY_SUCCESS,
  GhosttyCellContentTag,
  GhosttyCellWide,
  GhosttyCursorStyle,
  GhosttyFocusEvent,
  GhosttyFormatterFormat,
  GhosttyFormatterOption,
  GhosttyKeyAction,
  GhosttyKeyEncoderOption,
  GhosttyMods,
  GhosttyMouseAction,
  GhosttyMouseButton,
  GhosttyMouseEncoderOption,
  GhosttyPointTag,
  GhosttyRenderStateData,
  GhosttyRenderStateDirty,
  GhosttyRenderStateRowCellsData,
  GhosttyRenderStateRowData,
  GhosttyRowData,
  GhosttyScrollViewportTag,
  GhosttySearchData,
  GhosttySearchOption,
  GhosttySearchScroll,
  GhosttyStyleColorTag,
  GhosttyTerminalData,
  GhosttyTerminalOption,
  GhosttyTerminalScreen,
  packGhosttyMode,
  type GhosttyWasmExports,
} from "./ghosttyAbi";

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

export interface RgbColor {
  r: number;
  g: number;
  b: number;
}

export interface GhosttyThemeColors {
  foreground: RgbColor;
  background: RgbColor;
  backgroundAlpha: number;
  cursor: RgbColor;
  selectionBackground: [number, number, number, number];
}

export interface GhosttyCellRenderData {
  col: number;
  text: string;
  codepoint: number;
  wide: number;
  fg: [number, number, number, number];
  bg: [number, number, number, number];
  bgIsDefault: boolean;
  ulColor: [number, number, number, number];
  bold: boolean;
  italic: boolean;
  faint: boolean;
  inverse: boolean;
  invisible: boolean;
  strikethrough: boolean;
  overline: boolean;
  underline: number;
  selected: boolean;
  hasHyperlink: boolean;
}

export interface GhosttyRowRenderData {
  y: number;
  dirty: boolean;
  wrapped: boolean;
  cells: GhosttyCellRenderData[];
  plainText: string;
}

export interface GhosttyCursorRenderData {
  hasValue: boolean;
  x: number;
  y: number;
  wideTail: boolean;
  visible: boolean;
  blinking: boolean;
  style: number;
}

export interface GhosttySearchViewportMatch {
  startX: number;
  startY: number;
  endX: number;
  endY: number;
  active: boolean;
}

export interface GhosttyFrameSnapshot {
  cols: number;
  rows: number;
  dirty: number;
  cursor: GhosttyCursorRenderData;
  fgDefault: RgbColor;
  bgDefault: RgbColor;
  cursorColor: RgbColor;
  rowList: GhosttyRowRenderData[];
}

export interface GhosttyScrollbarState {
  total: number;
  offset: number;
  len: number;
}

const SCRATCH_SIZE = 1024;
const UTF8_BUF_SIZE = 512;
const IO_BUF_SIZE = 4096;
const SELECTION_LIST_CAP = 256;
// The file opener accepts up to 4096 characters and the URL opener accepts 2048.
// Bound offscreen reads when hovering over an unbroken stream of terminal output.
const MAX_LINK_CONTEXT = 4096;
const linkSeparator = /[\s<>"'`)\]]/;
const CODE_TO_ASCII: Record<string, number> = {
  Backquote: 96,
  Minus: 45,
  Equal: 61,
  BracketLeft: 91,
  BracketRight: 93,
  Backslash: 92,
  Semicolon: 59,
  Quote: 39,
  Comma: 44,
  Period: 46,
  Slash: 47,
  Space: 32,
};

function parseHexColor(hex: string, fallback: RgbColor): { rgb: RgbColor; alpha: number } {
  const clean = hex.trim().replace(/^#/, "");
  if (clean.length === 6) {
    const n = Number.parseInt(clean, 16);
    if (Number.isFinite(n)) {
      return { rgb: { r: (n >> 16) & 0xff, g: (n >> 8) & 0xff, b: n & 0xff }, alpha: 1 };
    }
  } else if (clean.length === 8) {
    const n = Number.parseInt(clean, 16);
    if (Number.isFinite(n)) {
      return {
        rgb: { r: (n >>> 24) & 0xff, g: (n >>> 16) & 0xff, b: (n >>> 8) & 0xff },
        alpha: (n & 0xff) / 255,
      };
    }
  }
  return { rgb: fallback, alpha: 1 };
}

export function buildGhosttyThemeColors(theme: {
  background: string;
  foreground: string;
  cursor: string;
  selectionBackground: string;
}): GhosttyThemeColors {
  const bg = parseHexColor(theme.background, { r: 32, g: 36, b: 48 });
  const fg = parseHexColor(theme.foreground, { r: 247, g: 244, b: 236 });
  const cur = parseHexColor(theme.cursor, { r: 184, g: 207, b: 153 });
  const sel = parseHexColor(theme.selectionBackground, { r: 123, g: 120, b: 153 });
  return {
    foreground: fg.rgb,
    background: bg.rgb,
    backgroundAlpha: bg.alpha,
    cursor: cur.rgb,
    selectionBackground: [sel.rgb.r / 255, sel.rgb.g / 255, sel.rgb.b / 255, sel.alpha],
  };
}

/**
 * High-level wrapper around a single libghostty-vt terminal instance inside WASM memory.
 * Re-acquires ArrayBuffer views on every read/write so WebAssembly memory.grow() is always safe.
 */
export class GhosttyTerminalEngine {
  private readonly ex: GhosttyWasmExports;
  private term = 0;
  private renderState = 0;
  private rowIterSlot = 0;
  private rowIter = 0;
  private cellsSlot = 0;
  private cellsHandle = 0;
  private keyEncoder = 0;
  private keyEvent = 0;
  private mouseEncoder = 0;
  private mouseEvent = 0;
  private searchHandle = 0;

  private scratchPtr = 0;
  private utf8Ptr = 0;
  private ioPtr = 0;
  private selListPtr = 0;
  private opaqueSlot = 0;

  private disposed = false;
  private lastTitle = "";
  private cols: number;
  private rows: number;
  private queryTail = "";
  private cachedRows: GhosttyRowRenderData[] = [];
  private activeSelectionPresent = false;
  private searchNeedle = "";
  private searchDirty = false;
  private themeColors: GhosttyThemeColors;
  private cachedMemoryBuffer: ArrayBuffer | null = null;
  private cachedDv: DataView | null = null;
  private cachedU8: Uint8Array | null = null;
  private readonly palette = new Uint8Array(768);
  private readonly macosOptionAsAlt: boolean;

  constructor(
    exports: GhosttyWasmExports,
    options: {
      cols: number;
      rows: number;
      scrollbackLines?: number;
      theme: GhosttyThemeColors;
      macosOptionAsAlt?: boolean;
    }
  ) {
    this.ex = exports;
    this.cols = Math.max(2, options.cols);
    this.rows = Math.max(1, options.rows);
    this.themeColors = options.theme;
    this.macosOptionAsAlt = Boolean(options.macosOptionAsAlt);

    this.opaqueSlot = this.ex.ghostty_wasm_alloc_opaque();
    this.rowIterSlot = this.ex.ghostty_wasm_alloc_opaque();
    this.cellsSlot = this.ex.ghostty_wasm_alloc_opaque();
    this.scratchPtr = this.ex.ghostty_wasm_alloc(SCRATCH_SIZE);
    this.utf8Ptr = this.ex.ghostty_wasm_alloc(UTF8_BUF_SIZE);
    this.ioPtr = this.ex.ghostty_wasm_alloc(IO_BUF_SIZE);
    this.selListPtr = this.ex.ghostty_wasm_alloc(SELECTION_LIST_CAP * 20);

    if (!this.opaqueSlot || !this.rowIterSlot || !this.cellsSlot || !this.scratchPtr || !this.utf8Ptr || !this.ioPtr || !this.selListPtr) {
      this.dispose();
      throw new Error("libghostty-vt WASM out of memory during initialization.");
    }

    this.check(this.ex.ghostty_terminal_new(0, this.opaqueSlot, this.cols, this.rows), "terminal_new");
    this.term = this.ex.ghostty_wasm_take_opaque(this.opaqueSlot);

    this.check(this.ex.ghostty_render_state_new(0, this.opaqueSlot), "render_state_new");
    this.renderState = this.ex.ghostty_wasm_take_opaque(this.opaqueSlot);

    this.check(this.ex.ghostty_render_state_row_iterator_new(0, this.rowIterSlot), "row_iterator_new");
    this.rowIter = this.dv().getUint32(this.rowIterSlot, true);

    this.check(this.ex.ghostty_render_state_row_cells_new(0, this.cellsSlot), "row_cells_new");
    this.cellsHandle = this.dv().getUint32(this.cellsSlot, true);

    this.check(this.ex.ghostty_key_encoder_new(0, this.opaqueSlot), "key_encoder_new");
    this.keyEncoder = this.ex.ghostty_wasm_take_opaque(this.opaqueSlot);

    this.check(this.ex.ghostty_key_event_new(0, this.opaqueSlot), "key_event_new");
    this.keyEvent = this.ex.ghostty_wasm_take_opaque(this.opaqueSlot);

    this.check(this.ex.ghostty_mouse_encoder_new(0, this.opaqueSlot), "mouse_encoder_new");
    this.mouseEncoder = this.ex.ghostty_wasm_take_opaque(this.opaqueSlot);

    this.check(this.ex.ghostty_mouse_event_new(0, this.opaqueSlot), "mouse_event_new");
    this.mouseEvent = this.ex.ghostty_wasm_take_opaque(this.opaqueSlot);

    this.check(this.ex.ghostty_search_new(0, this.opaqueSlot, this.term), "search_new");
    this.searchHandle = this.ex.ghostty_wasm_take_opaque(this.opaqueSlot);

    // Configure scrollback, cursor defaults, and theme colors
    this.setScrollbackLines(options.scrollbackLines ?? 5_000);
    this.setDefaultCursorStyle(GhosttyCursorStyle.BLOCK, true);
    this.setThemeColors(options.theme);
    if (options.macosOptionAsAlt !== undefined) {
      this.dv().setInt32(this.scratchPtr, options.macosOptionAsAlt ? 1 : 0, true);
      this.ex.ghostty_key_encoder_set(this.keyEncoder, GhosttyKeyEncoderOption.MACOS_OPTION_AS_ALT, this.scratchPtr);
    }
  }

  private ensureMemoryViews(): void {
    const buf = this.ex.memory.buffer;
    if (buf !== this.cachedMemoryBuffer) {
      this.cachedMemoryBuffer = buf;
      this.cachedDv = new DataView(buf);
      this.cachedU8 = new Uint8Array(buf);
    }
  }

  private dv(): DataView {
    this.ensureMemoryViews();
    return this.cachedDv!;
  }

  private u8(): Uint8Array {
    this.ensureMemoryViews();
    return this.cachedU8!;
  }

  private check(result: number, op: string): void {
    if (result !== GHOSTTY_SUCCESS) {
      throw new Error(`libghostty-vt ${op} failed with code ${result}`);
    }
  }

  get currentCols(): number {
    return this.cols;
  }

  get currentRows(): number {
    return this.rows;
  }

  get hasSelection(): boolean {
    if (this.disposed || !this.activeSelectionPresent) return false;
    const present = this.ex.ghostty_terminal_get(this.term, GhosttyTerminalData.SELECTION, this.scratchPtr) === GHOSTTY_SUCCESS;
    if (!present) this.activeSelectionPresent = false;
    return present;
  }

  setScrollbackLines(lines: number): void {
    if (this.disposed) return;
    this.dv().setUint32(this.scratchPtr, Math.max(0, lines), true);
    this.ex.ghostty_terminal_set(this.term, GhosttyTerminalOption.SCROLLBACK_MAX_LINES, this.scratchPtr);
  }

  setDefaultCursorStyle(style: number, blinking: boolean): void {
    if (this.disposed) return;
    this.dv().setInt32(this.scratchPtr, style, true);
    this.ex.ghostty_terminal_set(this.term, GhosttyTerminalOption.DEFAULT_CURSOR_STYLE, this.scratchPtr);
    this.u8()[this.scratchPtr] = blinking ? 1 : 0;
    this.ex.ghostty_terminal_set(this.term, GhosttyTerminalOption.DEFAULT_CURSOR_BLINK, this.scratchPtr);
  }

  setThemeColors(colors: GhosttyThemeColors): void {
    if (this.disposed) return;
    this.themeColors = colors;
    const writeRgb = (option: number, c: RgbColor): void => {
      const mem = this.u8();
      mem[this.scratchPtr] = c.r;
      mem[this.scratchPtr + 1] = c.g;
      mem[this.scratchPtr + 2] = c.b;
      this.ex.ghostty_terminal_set(this.term, option, this.scratchPtr);
    };
    writeRgb(GhosttyTerminalOption.COLOR_FOREGROUND, colors.foreground);
    writeRgb(GhosttyTerminalOption.COLOR_BACKGROUND, colors.background);
    writeRgb(GhosttyTerminalOption.COLOR_CURSOR, colors.cursor);
    this.markFullDirty();
  }

  markFullDirty(): void {
    if (this.disposed) return;
    this.dv().setInt32(this.scratchPtr, GhosttyRenderStateDirty.FULL, true);
    this.ex.ghostty_render_state_set(this.renderState, 1, this.scratchPtr);
  }

  /**
   * Feeds UTF-8 VT bytes into libghostty-vt and returns any protocol query replies
   * (DA1, DA2, DSR/CPR, XTVERSION, OSC 10/11) and updated OSC window title if changed.
   */
  write(data: string): { titleChanged: string | null; queryReplies: string[] } {
    if (this.disposed || !data) return { titleChanged: null, queryReplies: [] };

    const queryReplies: string[] = [];
    const prefixLength = this.queryTail.length;
    const combined = this.queryTail + data;
    this.queryTail = "";
    let written = 0;

    if (combined.includes("\x1b")) {
      // Match standard terminal queries:
      // DA1 (CSI c), DA2 (CSI > c), DSR (CSI 5 n), CPR (CSI 6 n), XTVERSION (CSI > q),
      // DECRQM (CSI ? Ps $ p), Kitty keyboard query (CSI ? u), OSC 10/11 color queries.
      const pattern = /\x1b(?:\[(?:0?c|>0?c|5n|6n|>0?q|\?u|\?(\d+)\$p)|\]1([01]);\?(?:\x07|\x1b\\))/g;
      let match: RegExpExecArray | null;
      let lastMatchEnd = 0;
      const flushUpTo = (endInCombined: number): void => {
        const end = Math.max(written, endInCombined - prefixLength);
        if (end > written) {
          this.writeVt(data.slice(written, end));
          written = end;
        }
      };
      while ((match = pattern.exec(combined)) !== null) {
        lastMatchEnd = pattern.lastIndex;
        const seq = match[0];
        if (seq === "\x1b[c" || seq === "\x1b[0c") {
          queryReplies.push("\x1b[?62;22c");
        } else if (seq === "\x1b[>c" || seq === "\x1b[>0c") {
          queryReplies.push("\x1b[>1;10;0c");
        } else if (seq === "\x1b[5n") {
          queryReplies.push("\x1b[0n");
        } else if (seq === "\x1b[6n") {
          // The cursor must reflect exactly the bytes up to this CPR.
          flushUpTo(lastMatchEnd);
          const pos = this.getCursorPosition();
          queryReplies.push(`\x1b[${pos.y + 1};${pos.x + 1}R`);
        } else if (seq === "\x1b[>q" || seq === "\x1b[>0q") {
          queryReplies.push("\x1bP>|ghostty 1.0.2\x1b\\");
        } else if (seq === "\x1b[?u") {
          flushUpTo(lastMatchEnd);
          const r = this.ex.ghostty_terminal_get(this.term, GhosttyTerminalData.KITTY_KEYBOARD_FLAGS, this.scratchPtr);
          const flags = r === GHOSTTY_SUCCESS ? this.u8()[this.scratchPtr] : 0;
          queryReplies.push(`\x1b[?${flags}u`);
        } else if (match[1] !== undefined) {
          flushUpTo(lastMatchEnd);
          const modeNum = Number.parseInt(match[1], 10);
          if (Number.isFinite(modeNum) && modeNum >= 0 && modeNum <= 0x7fff) {
            this.dv().setUint16(this.scratchPtr, packGhosttyMode(modeNum, false), true);
            this.u8()[this.scratchPtr + 2] = 0;
            const r = this.ex.ghostty_terminal_get(this.term, GhosttyTerminalData.MODE, this.scratchPtr);
            const status = r === GHOSTTY_SUCCESS ? (this.u8()[this.scratchPtr + 2] !== 0 ? 1 : 2) : 0;
            queryReplies.push(`\x1b[?${modeNum};${status}$y`);
          }
        } else if (match[2] === "0" || match[2] === "1") {
          const c = match[2] === "0" ? this.themeColors.foreground : this.themeColors.background;
          const hex4 = (v: number): string => ((v << 8) | v).toString(16).padStart(4, "0");
          queryReplies.push(`\x1b]1${match[2]};rgb:${hex4(c.r)}/${hex4(c.g)}/${hex4(c.b)}\x1b\\`);
        }
      }

      // Keep only an unmatched trailing partial escape sequence for cross-chunk queries.
      // Use the earliest ESC within the trailing window so multi-ESC sequences like OSC ST (\x1b]10;?\x1b\\) stay intact.
      const tailStart = combined.indexOf("\x1b", Math.max(lastMatchEnd, combined.length - 24));
      if (tailStart >= lastMatchEnd) {
        this.queryTail = combined.slice(tailStart);
      }
    }

    this.writeVt(data.slice(written));

    let titleChanged: string | null = null;
    const title = this.getTitle();
    if (title !== this.lastTitle) {
      this.lastTitle = title;
      titleChanged = title;
    }

    return { titleChanged, queryReplies };
  }

  private writeVt(data: string): void {
    if (!data) return;
    const bytes = textEncoder.encode(data);
    for (let offset = 0; offset < bytes.length; offset += IO_BUF_SIZE) {
      const part = bytes.subarray(offset, offset + IO_BUF_SIZE);
      this.u8().set(part, this.ioPtr);
      this.ex.ghostty_terminal_vt_write(this.term, this.ioPtr, part.length);
    }
    if (this.searchNeedle) this.searchDirty = true;
  }

  resize(cols: number, rows: number, cellWidthPx: number, cellHeightPx: number): void {
    if (this.disposed) return;
    const nextCols = Math.max(2, Math.min(400, Math.floor(cols)));
    const nextRows = Math.max(1, Math.min(200, Math.floor(rows)));
    if (nextCols === this.cols && nextRows === this.rows) return;
    this.cols = nextCols;
    this.rows = nextRows;
    this.ex.ghostty_terminal_resize(
      this.term,
      nextCols,
      nextRows,
      Math.max(1, Math.round(cellWidthPx)),
      Math.max(1, Math.round(cellHeightPx))
    );
    this.cachedRows = [];
    if (this.searchNeedle) this.searchDirty = true;
    this.markFullDirty();
  }

  reset(): void {
    if (this.disposed) return;
    this.ex.ghostty_terminal_reset(this.term);
    this.queryTail = "";
    this.cachedRows = [];
    this.activeSelectionPresent = false;
    if (this.searchNeedle) this.searchDirty = true;
    this.markFullDirty();
  }

  scrollViewportTop(): void {
    if (this.disposed) return;
    this.dv().setInt32(this.scratchPtr, GhosttyScrollViewportTag.TOP, true);
    this.ex.ghostty_terminal_scroll_viewport(this.term, this.scratchPtr);
  }

  scrollViewportBottom(): void {
    if (this.disposed) return;
    this.dv().setInt32(this.scratchPtr, GhosttyScrollViewportTag.BOTTOM, true);
    this.ex.ghostty_terminal_scroll_viewport(this.term, this.scratchPtr);
  }

  scrollViewportDelta(delta: number): void {
    if (this.disposed || delta === 0) return;
    const view = this.dv();
    view.setInt32(this.scratchPtr, GhosttyScrollViewportTag.DELTA, true);
    view.setInt32(this.scratchPtr + 8, Math.trunc(delta), true);
    this.ex.ghostty_terminal_scroll_viewport(this.term, this.scratchPtr);
  }

  scrollViewportRow(row: number): void {
    if (this.disposed) return;
    const view = this.dv();
    view.setInt32(this.scratchPtr, GhosttyScrollViewportTag.ROW, true);
    view.setUint32(this.scratchPtr + 8, Math.max(0, Math.trunc(row)), true);
    this.ex.ghostty_terminal_scroll_viewport(this.term, this.scratchPtr);
  }

  getScrollbar(): GhosttyScrollbarState {
    if (this.disposed) return { total: this.rows, offset: 0, len: this.rows };
    const r = this.ex.ghostty_terminal_get(this.term, GhosttyTerminalData.SCROLLBAR, this.scratchPtr);
    if (r !== GHOSTTY_SUCCESS) return { total: this.rows, offset: 0, len: this.rows };
    const view = this.dv();
    return {
      total: Number(view.getBigUint64(this.scratchPtr, true)),
      offset: Number(view.getBigUint64(this.scratchPtr + 8, true)),
      len: Number(view.getBigUint64(this.scratchPtr + 16, true)),
    };
  }

  getCursorPosition(): { x: number; y: number } {
    if (this.disposed) return { x: 0, y: 0 };
    this.ex.ghostty_terminal_get(this.term, GhosttyTerminalData.CURSOR_X, this.scratchPtr);
    const x = this.dv().getUint16(this.scratchPtr, true);
    this.ex.ghostty_terminal_get(this.term, GhosttyTerminalData.CURSOR_Y, this.scratchPtr);
    const y = this.dv().getUint16(this.scratchPtr, true);
    return { x, y };
  }

  isAlternateScreen(): boolean {
    if (this.disposed) return false;
    this.ex.ghostty_terminal_get(this.term, GhosttyTerminalData.ACTIVE_SCREEN, this.scratchPtr);
    return this.dv().getInt32(this.scratchPtr, true) === GhosttyTerminalScreen.ALTERNATE;
  }

  isMouseTracking(): boolean {
    if (this.disposed) return false;
    this.ex.ghostty_terminal_get(this.term, GhosttyTerminalData.MOUSE_TRACKING, this.scratchPtr);
    return this.u8()[this.scratchPtr] !== 0;
  }

  isViewportActive(): boolean {
    if (this.disposed) return true;
    const r = this.ex.ghostty_terminal_get(this.term, GhosttyTerminalData.VIEWPORT_ACTIVE, this.scratchPtr);
    return r !== GHOSTTY_SUCCESS || this.u8()[this.scratchPtr] !== 0;
  }

  isSynchronizedOutput(): boolean {
    return this.getMode(GHOSTTY_MODE_SYNC_OUTPUT);
  }

  getMode(packedMode: number): boolean {
    if (this.disposed) return false;
    this.dv().setUint16(this.scratchPtr, packedMode, true);
    this.u8()[this.scratchPtr + 2] = 0;
    const r = this.ex.ghostty_terminal_get(this.term, GhosttyTerminalData.MODE, this.scratchPtr);
    return r === GHOSTTY_SUCCESS && this.u8()[this.scratchPtr + 2] !== 0;
  }

  getTitle(): string {
    if (this.disposed) return "";
    const r = this.ex.ghostty_terminal_get(this.term, GhosttyTerminalData.TITLE, this.scratchPtr);
    if (r !== GHOSTTY_SUCCESS) return "";
    const ptr = this.dv().getUint32(this.scratchPtr, true);
    const len = this.dv().getUint32(this.scratchPtr + 4, true);
    if (!ptr || !len) return "";
    return textDecoder.decode(this.u8().subarray(ptr, ptr + len));
  }

  /**
   * Synchronizes libghostty-vt RenderState and extracts all viewport rows ready for GPU rendering.
   * Reuses unchanged rows when RenderState reports partial dirty updates.
   */
  extractFrame(forceFull = false): GhosttyFrameSnapshot {
    if (this.disposed) {
      return {
        cols: this.cols,
        rows: this.rows,
        dirty: GhosttyRenderStateDirty.FALSE,
        cursor: { hasValue: false, x: 0, y: 0, wideTail: false, visible: false, blinking: false, style: GhosttyCursorStyle.BLOCK },
        fgDefault: this.themeColors.foreground,
        bgDefault: this.themeColors.background,
        cursorColor: this.themeColors.cursor,
        rowList: [],
      };
    }

    if (forceFull) this.markFullDirty();
    this.ex.ghostty_render_state_update(this.renderState, this.term);

    this.ex.ghostty_render_state_get(this.renderState, GhosttyRenderStateData.COLS, this.scratchPtr);
    const cols = this.dv().getUint16(this.scratchPtr, true);
    this.ex.ghostty_render_state_get(this.renderState, GhosttyRenderStateData.ROWS, this.scratchPtr);
    const rows = this.dv().getUint16(this.scratchPtr, true);
    this.ex.ghostty_render_state_get(this.renderState, GhosttyRenderStateData.DIRTY, this.scratchPtr);
    const dirty = forceFull ? GhosttyRenderStateDirty.FULL : this.dv().getInt32(this.scratchPtr, true);

    // Cursor (GhosttyRenderStateCursor: 20 bytes, size=20 at offset 0)
    this.dv().setUint32(this.scratchPtr, 20, true);
    this.ex.ghostty_render_state_get(this.renderState, GhosttyRenderStateData.CURSOR, this.scratchPtr);
    const curU8 = this.u8();
    const curDv = this.dv();
    const cursor: GhosttyCursorRenderData = {
      hasValue: curU8[this.scratchPtr + 4] !== 0,
      x: curDv.getUint16(this.scratchPtr + 6, true),
      y: curDv.getUint16(this.scratchPtr + 8, true),
      wideTail: curU8[this.scratchPtr + 10] !== 0,
      visible: curU8[this.scratchPtr + 11] !== 0,
      blinking: curU8[this.scratchPtr + 12] !== 0,
      style: curDv.getInt32(this.scratchPtr + 16, true),
    };

    // Colors (GhosttyRenderStateColors: 784 bytes, size=784 at offset 0)
    this.dv().setUint32(this.scratchPtr, 784, true);
    this.ex.ghostty_render_state_get(this.renderState, GhosttyRenderStateData.COLORS, this.scratchPtr);
    const colU8 = this.u8();
    const bgDefault: RgbColor = {
      r: colU8[this.scratchPtr + 4],
      g: colU8[this.scratchPtr + 5],
      b: colU8[this.scratchPtr + 6],
    };
    const fgDefault: RgbColor = {
      r: colU8[this.scratchPtr + 7],
      g: colU8[this.scratchPtr + 8],
      b: colU8[this.scratchPtr + 9],
    };
    const cursorHasColor = colU8[this.scratchPtr + 13] !== 0;
    const cursorColor: RgbColor = cursorHasColor
      ? {
          r: colU8[this.scratchPtr + 10],
          g: colU8[this.scratchPtr + 11],
          b: colU8[this.scratchPtr + 12],
        }
      : this.themeColors.cursor;

    if (dirty !== GhosttyRenderStateDirty.FALSE || this.cachedRows.length !== rows) {
      this.palette.set(colU8.subarray(this.scratchPtr + 14, this.scratchPtr + 14 + 768));
      const rebuildAll = dirty === GhosttyRenderStateDirty.FULL || this.cachedRows.length !== rows;
      if (this.cachedRows.length !== rows) {
        this.cachedRows = new Array<GhosttyRowRenderData>(rows);
      }

      // Bind row iterator
      this.dv().setUint32(this.rowIterSlot, this.rowIter, true);
      if (this.ex.ghostty_render_state_get(this.renderState, GhosttyRenderStateData.ROW_ITERATOR, this.rowIterSlot) === GHOSTTY_SUCCESS) {
        let y = 0;
        while (this.ex.ghostty_render_state_row_iterator_next(this.rowIter) && y < rows) {
          this.ex.ghostty_render_state_row_get(this.rowIter, GhosttyRenderStateRowData.DIRTY, this.scratchPtr);
          const rowDirty = this.u8()[this.scratchPtr] !== 0;

          if (rebuildAll || rowDirty || !this.cachedRows[y]) {
            this.ex.ghostty_render_state_row_get(this.rowIter, GhosttyRenderStateRowData.RAW, this.scratchPtr);
            const rawRow = this.dv().getBigUint64(this.scratchPtr, true);
            this.ex.ghostty_row_get(rawRow, GhosttyRowData.WRAP_CONTINUATION, this.scratchPtr);
            const wrapped = this.u8()[this.scratchPtr] !== 0;

            const cells: GhosttyCellRenderData[] = [];
            let plainText = "";

            this.dv().setUint32(this.cellsSlot, this.cellsHandle, true);
            if (this.ex.ghostty_render_state_row_get(this.rowIter, GhosttyRenderStateRowData.CELLS, this.cellsSlot) === GHOSTTY_SUCCESS) {
              let col = 0;
              while (this.ex.ghostty_render_state_row_cells_next(this.cellsHandle) && col < cols) {
                const cell = this.readCurrentCell(col, fgDefault, bgDefault, this.palette);
                cells.push(cell);
                if (cell.wide !== GhosttyCellWide.SPACER_TAIL && cell.wide !== GhosttyCellWide.SPACER_HEAD) {
                  plainText += cell.text || " ";
                }
                col += 1;
              }
            }

            this.cachedRows[y] = { y, dirty: true, wrapped, cells, plainText };
          } else {
            this.cachedRows[y].dirty = false;
          }
          y += 1;
        }
      }
      this.ex.ghostty_render_state_clean(this.renderState);
    }

    return {
      cols,
      rows,
      dirty,
      cursor,
      fgDefault,
      bgDefault,
      cursorColor,
      rowList: this.cachedRows,
    };
  }

  private readCurrentCell(
    col: number,
    fgDefault: RgbColor,
    bgDefault: RgbColor,
    palette: Uint8Array
  ): GhosttyCellRenderData {
    // 1. Raw u64 cell bitfield
    this.ex.ghostty_render_state_row_cells_get(this.cellsHandle, GhosttyRenderStateRowCellsData.RAW, this.scratchPtr);
    const raw = this.dv().getBigUint64(this.scratchPtr, true);
    const contentTag = Number(raw & 3n);
    const contentBits = Number((raw >> 2n) & 0xffffffn);
    const wide = Number((raw >> 42n) & 3n);
    const hasHyperlink = ((raw >> 45n) & 1n) !== 0n;

    let codepoint = 0;
    let text = "";
    if (contentTag === GhosttyCellContentTag.CODEPOINT) {
      codepoint = contentBits & 0x1fffff;
      if (codepoint > 0x20) {
        text = String.fromCodePoint(codepoint);
      } else if (codepoint === 0x20) {
        text = " ";
      }
    } else if (contentTag === GhosttyCellContentTag.CODEPOINT_GRAPHEME) {
      codepoint = contentBits & 0x1fffff;
      const view = this.dv();
      view.setUint32(this.scratchPtr, this.utf8Ptr, true);
      view.setUint32(this.scratchPtr + 4, UTF8_BUF_SIZE, true);
      view.setUint32(this.scratchPtr + 8, 0, true);
      const gr = this.ex.ghostty_render_state_row_cells_get(
        this.cellsHandle,
        GhosttyRenderStateRowCellsData.GRAPHEMES_UTF8,
        this.scratchPtr
      );
      const glen = this.dv().getUint32(this.scratchPtr + 8, true);
      if (gr === GHOSTTY_SUCCESS && glen > 0) {
        text = textDecoder.decode(this.u8().subarray(this.utf8Ptr, this.utf8Ptr + glen));
      } else if (codepoint > 0) {
        text = String.fromCodePoint(codepoint);
      }
    }

    // 2. Style flags + underline color
    let bold = false;
    let italic = false;
    let faint = false;
    let inverse = false;
    let invisible = false;
    let strikethrough = false;
    let overline = false;
    let underline = 0;
    let ulColor: [number, number, number, number] | null = null;
    let fgRgb = fgDefault;
    let bgRgb = bgDefault;
    let bgIsDefault = true;

    this.ex.ghostty_render_state_row_cells_get(this.cellsHandle, GhosttyRenderStateRowCellsData.HAS_STYLING, this.scratchPtr);
    const hasStyling = this.u8()[this.scratchPtr] !== 0;

    if (hasStyling) {
      this.ex.ghostty_render_state_row_cells_get(this.cellsHandle, GhosttyRenderStateRowCellsData.STYLE, this.scratchPtr);
      const sU8 = this.u8();
      const flags = this.dv().getUint16(this.scratchPtr + 12, true);
      bold = (flags & 1) !== 0;
      italic = (flags & 2) !== 0;
      faint = (flags & 4) !== 0;
      inverse = (flags & 16) !== 0;
      invisible = (flags & 32) !== 0;
      strikethrough = (flags & 64) !== 0;
      overline = (flags & 128) !== 0;
      underline = (flags >> 8) & 7;

      // Resolve foreground color (offset 0: tag u8, value 3B)
      const fgTag = sU8[this.scratchPtr];
      if (fgTag === GhosttyStyleColorTag.PALETTE) {
        const idx = sU8[this.scratchPtr + 1];
        // Draw bold ANSI 0..7 in bright 8..15 (matching Ghostty / xterm default readability)
        const resolvedIdx = bold && idx < 8 ? idx + 8 : idx;
        fgRgb = { r: palette[resolvedIdx * 3], g: palette[resolvedIdx * 3 + 1], b: palette[resolvedIdx * 3 + 2] };
      } else if (fgTag === GhosttyStyleColorTag.RGB) {
        fgRgb = { r: sU8[this.scratchPtr + 1], g: sU8[this.scratchPtr + 2], b: sU8[this.scratchPtr + 3] };
      }

      // Resolve background color (offset 4: tag u8, value 3B)
      const bgTag = sU8[this.scratchPtr + 4];
      if (bgTag === GhosttyStyleColorTag.PALETTE) {
        const idx = sU8[this.scratchPtr + 5];
        bgRgb = { r: palette[idx * 3], g: palette[idx * 3 + 1], b: palette[idx * 3 + 2] };
        bgIsDefault = false;
      } else if (bgTag === GhosttyStyleColorTag.RGB) {
        bgRgb = { r: sU8[this.scratchPtr + 5], g: sU8[this.scratchPtr + 6], b: sU8[this.scratchPtr + 7] };
        bgIsDefault = false;
      }

      // Resolve underline color (offset 8: tag u8, value 3B)
      const ulTag = sU8[this.scratchPtr + 8];
      if (ulTag === GhosttyStyleColorTag.PALETTE) {
        const idx = sU8[this.scratchPtr + 9];
        ulColor = [palette[idx * 3] / 255, palette[idx * 3 + 1] / 255, palette[idx * 3 + 2] / 255, 1];
      } else if (ulTag === GhosttyStyleColorTag.RGB) {
        ulColor = [sU8[this.scratchPtr + 9] / 255, sU8[this.scratchPtr + 10] / 255, sU8[this.scratchPtr + 11] / 255, 1];
      }
    }

    // Cells that carry background-only content tags without style_id
    if (contentTag === GhosttyCellContentTag.BG_COLOR_PALETTE) {
      const idx = contentBits & 0xff;
      bgRgb = { r: palette[idx * 3], g: palette[idx * 3 + 1], b: palette[idx * 3 + 2] };
      bgIsDefault = false;
    } else if (contentTag === GhosttyCellContentTag.BG_COLOR_RGB) {
      bgRgb = { r: contentBits & 0xff, g: (contentBits >> 8) & 0xff, b: (contentBits >> 16) & 0xff };
      bgIsDefault = false;
    }

    if (inverse) {
      const tmp = fgRgb;
      fgRgb = bgRgb;
      bgRgb = tmp;
      bgIsDefault = false;
    }

    // 3. Selection flag
    this.ex.ghostty_render_state_row_cells_get(this.cellsHandle, GhosttyRenderStateRowCellsData.SELECTED, this.scratchPtr);
    const selected = this.u8()[this.scratchPtr] !== 0;

    const fgAlpha = invisible ? 0 : faint ? 0.55 : 1;
    const fg: [number, number, number, number] = [fgRgb.r / 255, fgRgb.g / 255, fgRgb.b / 255, fgAlpha];
    const bg: [number, number, number, number] = bgIsDefault
      ? [bgDefault.r / 255, bgDefault.g / 255, bgDefault.b / 255, this.themeColors.backgroundAlpha]
      : [bgRgb.r / 255, bgRgb.g / 255, bgRgb.b / 255, 1];

    return {
      col,
      text,
      codepoint,
      wide,
      fg,
      bg,
      bgIsDefault,
      ulColor: ulColor ?? fg,
      bold,
      italic,
      faint,
      inverse,
      invisible,
      strikethrough,
      overline,
      underline,
      selected,
      hasHyperlink,
    };
  }

  encodeKeyEvent(event: KeyboardEvent, action: "press" | "release" | "repeat" = "press"): string | null {
    if (this.disposed) return null;
    this.ex.ghostty_key_encoder_set_from_terminal(this.keyEncoder, this.term);

    const actionVal = action === "release"
      ? GhosttyKeyAction.RELEASE
      : action === "repeat"
        ? GhosttyKeyAction.REPEAT
        : GhosttyKeyAction.PRESS;
    const keyCode = DOM_CODE_TO_GHOSTTY_KEY[event.code] ?? 0;

    let mods = 0;
    if (event.shiftKey) mods |= GhosttyMods.SHIFT;
    if (event.ctrlKey) mods |= GhosttyMods.CTRL;
    if (event.altKey) mods |= GhosttyMods.ALT;
    if (event.metaKey) mods |= GhosttyMods.SUPER;
    if (event.getModifierState?.("CapsLock")) mods |= GhosttyMods.CAPS_LOCK;
    if (event.getModifierState?.("NumLock")) mods |= GhosttyMods.NUM_LOCK;

    this.ex.ghostty_key_event_set_action(this.keyEvent, actionVal);
    this.ex.ghostty_key_event_set_key(this.keyEvent, keyCode);
    this.ex.ghostty_key_event_set_mods(this.keyEvent, mods);
    this.ex.ghostty_key_event_set_composing(this.keyEvent, event.isComposing ? 1 : 0);

    // Only single Unicode codepoints (ASCII, Cyrillic, symbols, emoji) are printable text.
    // Named W3C keys like "GroupNext", "ISO_Next_Group", "Enter", "Shift", "Dead", "Process"
    // have >1 codepoint and must NEVER be passed as utf8 into ghostty_key_encoder_encode
    // (passing multi-char ASCII with Alt triggers a WASM bounds trap in libghostty-vt 1.0.2).
    const keyCodepoints = Array.from(event.key);
    const isPrintable = keyCodepoints.length === 1;

    // Ignore unknown non-printable layout/OS keys (e.g. GroupNext / ISO_Next_Group with keyCode=0)
    if (keyCode === 0 && !isPrintable) {
      return null;
    }

    const strPtr = this.scratchPtr + 16; // GhosttyString { ptr: u32, len: u32 }
    if (isPrintable && !event.ctrlKey && !event.metaKey && !(this.macosOptionAsAlt && event.altKey)) {
      const utf8 = textEncoder.encode(event.key);
      if (utf8.length <= UTF8_BUF_SIZE) {
        this.u8().set(utf8, this.utf8Ptr);
        this.dv().setUint32(strPtr, this.utf8Ptr, true);
        this.dv().setUint32(strPtr + 4, utf8.length, true);
        this.ex.ghostty_key_event_set_utf8(this.keyEvent, strPtr);
      } else {
        this.dv().setUint32(strPtr, 0, true);
        this.dv().setUint32(strPtr + 4, 0, true);
        this.ex.ghostty_key_event_set_utf8(this.keyEvent, strPtr);
      }
      const lower = event.key.toLowerCase();
      const cp = (lower.codePointAt(0) ?? event.key.codePointAt(0) ?? 0);
      this.ex.ghostty_key_event_set_unshifted_codepoint(this.keyEvent, cp);
      let consumedMods = 0;
      if (event.shiftKey) consumedMods |= GhosttyMods.SHIFT;
      if (event.getModifierState?.("CapsLock")) consumedMods |= GhosttyMods.CAPS_LOCK;
      this.ex.ghostty_key_event_set_consumed_mods(this.keyEvent, consumedMods);
    } else {
      let consumedMods = 0;
      if (
        event.ctrlKey &&
        event.shiftKey &&
        !event.altKey &&
        !event.metaKey &&
        (event.key === "_" || event.key === "^")
      ) {
        const utf8 = textEncoder.encode(event.key);
        if (utf8.length <= UTF8_BUF_SIZE) {
          this.u8().set(utf8, this.utf8Ptr);
          this.dv().setUint32(strPtr, this.utf8Ptr, true);
          this.dv().setUint32(strPtr + 4, utf8.length, true);
          consumedMods = GhosttyMods.SHIFT;
        } else {
          this.dv().setUint32(strPtr, 0, true);
          this.dv().setUint32(strPtr + 4, 0, true);
        }
      } else {
        this.dv().setUint32(strPtr, 0, true);
        this.dv().setUint32(strPtr + 4, 0, true);
      }
      this.ex.ghostty_key_event_set_utf8(this.keyEvent, strPtr);
      this.ex.ghostty_key_event_set_consumed_mods(this.keyEvent, consumedMods);

      let unshiftedCp = 0;
      if (event.code.startsWith("Key") && event.code.length === 4) {
        unshiftedCp = event.code.charCodeAt(3) + 32;
      } else if (event.code.startsWith("Digit") && event.code.length === 6) {
        unshiftedCp = event.code.charCodeAt(5);
      } else {
        unshiftedCp = CODE_TO_ASCII[event.code] ?? 0;
      }
      this.ex.ghostty_key_event_set_unshifted_codepoint(this.keyEvent, unshiftedCp);
    }

    const outLenPtr = this.scratchPtr;
    try {
      const res = this.ex.ghostty_key_encoder_encode(this.keyEncoder, this.keyEvent, this.ioPtr, IO_BUF_SIZE, outLenPtr);
      if (res !== GHOSTTY_SUCCESS) return null;
      const written = this.dv().getUint32(outLenPtr, true);
      if (written === 0) return null;
      return textDecoder.decode(this.u8().subarray(this.ioPtr, this.ioPtr + written));
    } catch {
      return null;
    }
  }

  encodeMouseEvent(params: {
    action: "press" | "release" | "motion";
    button: number | null;
    xPx: number;
    yPx: number;
    screenWidth: number;
    screenHeight: number;
    cellWidth: number;
    cellHeight: number;
    shift: boolean;
    ctrl: boolean;
    alt: boolean;
    meta: boolean;
    anyButtonPressed: boolean;
  }): string | null {
    if (this.disposed || !this.isMouseTracking()) return null;

    this.ex.ghostty_mouse_encoder_set_from_terminal(this.mouseEncoder, this.term);

    // GhosttyMouseEncoderSize: 36 bytes
    const dv = this.dv();
    dv.setUint32(this.scratchPtr, 36, true);
    dv.setUint32(this.scratchPtr + 4, Math.max(1, Math.round(params.screenWidth)), true);
    dv.setUint32(this.scratchPtr + 8, Math.max(1, Math.round(params.screenHeight)), true);
    dv.setUint32(this.scratchPtr + 12, Math.max(1, Math.round(params.cellWidth)), true);
    dv.setUint32(this.scratchPtr + 16, Math.max(1, Math.round(params.cellHeight)), true);
    dv.setUint32(this.scratchPtr + 20, 0, true);
    dv.setUint32(this.scratchPtr + 24, 0, true);
    dv.setUint32(this.scratchPtr + 28, 0, true);
    dv.setUint32(this.scratchPtr + 32, 0, true);
    this.ex.ghostty_mouse_encoder_set(this.mouseEncoder, GhosttyMouseEncoderOption.SIZE, this.scratchPtr);

    this.u8()[this.scratchPtr] = params.anyButtonPressed ? 1 : 0;
    this.ex.ghostty_mouse_encoder_set(this.mouseEncoder, GhosttyMouseEncoderOption.ANY_BUTTON_PRESSED, this.scratchPtr);

    const act = params.action === "press"
      ? GhosttyMouseAction.PRESS
      : params.action === "release"
        ? GhosttyMouseAction.RELEASE
        : GhosttyMouseAction.MOTION;
    this.ex.ghostty_mouse_event_set_action(this.mouseEvent, act);
    if (params.button !== null) {
      this.ex.ghostty_mouse_event_set_button(this.mouseEvent, params.button);
    } else {
      this.ex.ghostty_mouse_event_clear_button(this.mouseEvent);
    }

    let mods = 0;
    if (params.shift) mods |= GhosttyMods.SHIFT;
    if (params.ctrl) mods |= GhosttyMods.CTRL;
    if (params.alt) mods |= GhosttyMods.ALT;
    if (params.meta) mods |= GhosttyMods.SUPER;
    this.ex.ghostty_mouse_event_set_mods(this.mouseEvent, mods);

    // GhosttyMousePosition: 8 bytes (f32 x, f32 y)
    this.dv().setFloat32(this.scratchPtr, params.xPx, true);
    this.dv().setFloat32(this.scratchPtr + 4, params.yPx, true);
    this.ex.ghostty_mouse_event_set_position(this.mouseEvent, this.scratchPtr);

    const outLenPtr = this.scratchPtr + 16;
    const res = this.ex.ghostty_mouse_encoder_encode(this.mouseEncoder, this.mouseEvent, this.ioPtr, IO_BUF_SIZE, outLenPtr);
    if (res !== GHOSTTY_SUCCESS) return null;
    const written = this.dv().getUint32(outLenPtr, true);
    if (written === 0) return null;
    return textDecoder.decode(this.u8().subarray(this.ioPtr, this.ioPtr + written));
  }

  encodeWheelAsMouseOrKeys(deltaY: number, xPx: number, yPx: number, metrics: {
    screenWidth: number;
    screenHeight: number;
    cellWidth: number;
    cellHeight: number;
  }, modifiers: { shift: boolean; ctrl: boolean; alt: boolean; meta: boolean }, ticks = 1): string | null {
    if (this.disposed || Math.abs(deltaY) < 0.001) return null;
    const up = deltaY < 0;
    const count = Math.max(1, Math.min(8, Math.trunc(ticks)));
    if (this.isMouseTracking()) {
      const seq = this.encodeMouseEvent({
        action: "press",
        button: up ? GhosttyMouseButton.FOUR : GhosttyMouseButton.FIVE,
        xPx,
        yPx,
        ...metrics,
        ...modifiers,
        anyButtonPressed: false,
      });
      return seq ? seq.repeat(count) : null;
    }
    if (this.isAlternateScreen() && this.getMode(GHOSTTY_MODE_ALT_SCROLL)) {
      const appCursor = this.getMode(packGhosttyMode(1, false));
      const seq = up ? (appCursor ? "\x1bOA" : "\x1b[A") : (appCursor ? "\x1bOB" : "\x1b[B");
      return seq.repeat(count);
    }
    return null;
  }

  encodeFocusEvent(focused: boolean): string | null {
    if (this.disposed || !this.getMode(GHOSTTY_MODE_FOCUS_EVENT)) return null;
    const outLenPtr = this.scratchPtr;
    const res = this.ex.ghostty_focus_encode(
      focused ? GhosttyFocusEvent.GAINED : GhosttyFocusEvent.LOST,
      this.ioPtr,
      IO_BUF_SIZE,
      outLenPtr
    );
    if (res !== GHOSTTY_SUCCESS) return null;
    const written = this.dv().getUint32(outLenPtr, true);
    return written > 0 ? textDecoder.decode(this.u8().subarray(this.ioPtr, this.ioPtr + written)) : null;
  }

  encodePasteText(text: string): string {
    if (this.disposed || !text) return "";
    const bracketed = this.getMode(GHOSTTY_MODE_BRACKETED_PASTE);
    const bytes = textEncoder.encode(text);
    const inPtr = this.ex.ghostty_wasm_alloc(bytes.length);
    const outCap = bytes.length + 32;
    const outPtr = this.ex.ghostty_wasm_alloc(outCap);
    if (!inPtr || !outPtr) {
      if (inPtr) this.ex.ghostty_wasm_free(inPtr, bytes.length);
      if (outPtr) this.ex.ghostty_wasm_free(outPtr, outCap);
      return bracketed ? `\x1b[200~${text}\x1b[201~` : text;
    }
    try {
      this.u8().set(bytes, inPtr);
      const res = this.ex.ghostty_paste_encode(inPtr, bytes.length, bracketed ? 1 : 0, outPtr, outCap, this.scratchPtr);
      if (res !== GHOSTTY_SUCCESS) return bracketed ? `\x1b[200~${text}\x1b[201~` : text;
      const written = this.dv().getUint32(this.scratchPtr, true);
      return textDecoder.decode(this.u8().subarray(outPtr, outPtr + written));
    } finally {
      this.ex.ghostty_wasm_free(inPtr, bytes.length);
      this.ex.ghostty_wasm_free(outPtr, outCap);
    }
  }

  private writeViewportPoint(ptr: number, x: number, y: number): void {
    const view = this.dv();
    view.setInt32(ptr, GhosttyPointTag.VIEWPORT, true);
    view.setUint16(ptr + 8, Math.max(0, Math.min(this.cols - 1, x)), true);
    view.setUint32(ptr + 12, Math.max(0, Math.min(this.rows - 1, y)), true);
  }

  private writeScreenPoint(ptr: number, x: number, screenY: number, maxScreenY: number): void {
    const view = this.dv();
    view.setInt32(ptr, GhosttyPointTag.SCREEN, true);
    view.setUint16(ptr + 8, Math.max(0, Math.min(this.cols - 1, x)), true);
    view.setUint32(ptr + 12, Math.max(0, Math.min(maxScreenY, Math.trunc(screenY))), true);
  }

  setSelectionByViewport(startX: number, startY: number, endX: number, endY: number, rectangle = false): boolean {
    if (this.disposed) return false;
    const ptA = this.scratchPtr;
    const ptB = this.scratchPtr + 24;
    const selPtr = this.scratchPtr + 48; // 20 bytes: start(8), end(8), rectangle(1)
    this.writeViewportPoint(ptA, startX, startY);
    this.writeViewportPoint(ptB, endX, endY);
    if (this.ex.ghostty_terminal_grid_ref(this.term, ptA, selPtr) !== GHOSTTY_SUCCESS) return false;
    if (this.ex.ghostty_terminal_grid_ref(this.term, ptB, selPtr + 8) !== GHOSTTY_SUCCESS) return false;
    this.u8()[selPtr + 16] = rectangle ? 1 : 0;
    const res = this.ex.ghostty_terminal_set(this.term, GhosttyTerminalOption.SELECTION, selPtr);
    if (res === GHOSTTY_SUCCESS) {
      this.activeSelectionPresent = true;
      return true;
    }
    return false;
  }

  setSelectionByScreen(startX: number, startScreenY: number, endX: number, endScreenY: number, rectangle = false): boolean {
    if (this.disposed) return false;
    const sb = this.getScrollbar();
    const maxScreenY = Math.max(0, sb.total - 1);
    const ptA = this.scratchPtr;
    const ptB = this.scratchPtr + 24;
    const selPtr = this.scratchPtr + 48;
    this.writeScreenPoint(ptA, startX, startScreenY, maxScreenY);
    this.writeScreenPoint(ptB, endX, endScreenY, maxScreenY);
    if (this.ex.ghostty_terminal_grid_ref(this.term, ptA, selPtr) !== GHOSTTY_SUCCESS) return false;
    if (this.ex.ghostty_terminal_grid_ref(this.term, ptB, selPtr + 8) !== GHOSTTY_SUCCESS) return false;
    this.u8()[selPtr + 16] = rectangle ? 1 : 0;
    const res = this.ex.ghostty_terminal_set(this.term, GhosttyTerminalOption.SELECTION, selPtr);
    if (res === GHOSTTY_SUCCESS) {
      this.activeSelectionPresent = true;
      return true;
    }
    return false;
  }

  selectWordAtViewport(x: number, y: number): boolean {
    if (this.disposed) return false;
    const ptPtr = this.scratchPtr;
    const optsPtr = this.scratchPtr + 24; // GhosttyTerminalSelectWordOptions: 20 bytes
    const selPtr = this.scratchPtr + 48; // GhosttySelection: 20 bytes
    this.writeViewportPoint(ptPtr, x, y);
    if (this.ex.ghostty_terminal_grid_ref(this.term, ptPtr, optsPtr + 4) !== GHOSTTY_SUCCESS) return false;
    const view = this.dv();
    view.setUint32(optsPtr, 20, true);
    view.setUint32(optsPtr + 12, 0, true);
    view.setUint32(optsPtr + 16, 0, true);
    if (this.ex.ghostty_terminal_select_word(this.term, optsPtr, selPtr) !== GHOSTTY_SUCCESS) return false;
    if (this.ex.ghostty_terminal_set(this.term, GhosttyTerminalOption.SELECTION, selPtr) !== GHOSTTY_SUCCESS) return false;
    this.activeSelectionPresent = true;
    return true;
  }

  selectLineAtViewport(x: number, y: number): boolean {
    if (this.disposed) return false;
    const ptPtr = this.scratchPtr;
    const optsPtr = this.scratchPtr + 24; // GhosttyTerminalSelectLineOptions: 24 bytes
    const selPtr = this.scratchPtr + 56; // GhosttySelection: 20 bytes
    this.writeViewportPoint(ptPtr, x, y);
    if (this.ex.ghostty_terminal_grid_ref(this.term, ptPtr, optsPtr + 4) !== GHOSTTY_SUCCESS) return false;
    const view = this.dv();
    view.setUint32(optsPtr, 24, true);
    view.setUint32(optsPtr + 12, 0, true);
    view.setUint32(optsPtr + 16, 0, true);
    this.u8()[optsPtr + 20] = 0;
    if (this.ex.ghostty_terminal_select_line(this.term, optsPtr, selPtr) !== GHOSTTY_SUCCESS) return false;
    if (this.ex.ghostty_terminal_set(this.term, GhosttyTerminalOption.SELECTION, selPtr) !== GHOSTTY_SUCCESS) return false;
    this.activeSelectionPresent = true;
    return true;
  }

  selectAll(): boolean {
    if (this.disposed) return false;
    const selPtr = this.scratchPtr;
    if (this.ex.ghostty_terminal_select_all(this.term, selPtr) !== GHOSTTY_SUCCESS) return false;
    if (this.ex.ghostty_terminal_set(this.term, GhosttyTerminalOption.SELECTION, selPtr) !== GHOSTTY_SUCCESS) return false;
    this.activeSelectionPresent = true;
    return true;
  }

  clearSelection(): void {
    if (this.disposed || !this.activeSelectionPresent) return;
    this.ex.ghostty_terminal_set(this.term, GhosttyTerminalOption.SELECTION, 0);
    this.activeSelectionPresent = false;
  }

  getSelectionText(): string {
    if (this.disposed || !this.activeSelectionPresent) return "";
    const selPtr = this.scratchPtr;
    if (this.ex.ghostty_terminal_get(this.term, GhosttyTerminalData.SELECTION, selPtr) !== GHOSTTY_SUCCESS) {
      return "";
    }
    if (this.ex.ghostty_formatter_terminal_new(0, this.opaqueSlot, this.term) !== GHOSTTY_SUCCESS) {
      return "";
    }
    const fmt = this.ex.ghostty_wasm_take_opaque(this.opaqueSlot);
    try {
      this.dv().setInt32(this.scratchPtr + 32, GhosttyFormatterFormat.PLAIN, true);
      this.ex.ghostty_formatter_set(fmt, GhosttyFormatterOption.EMIT, this.scratchPtr + 32);
      this.u8()[this.scratchPtr + 36] = 1;
      this.ex.ghostty_formatter_set(fmt, GhosttyFormatterOption.UNWRAP, this.scratchPtr + 36);
      this.u8()[this.scratchPtr + 37] = 1;
      this.ex.ghostty_formatter_set(fmt, GhosttyFormatterOption.TRIM, this.scratchPtr + 37);
      this.ex.ghostty_formatter_set(fmt, GhosttyFormatterOption.SELECTION, selPtr);

      // Query needed size or format into growing buffer
      let cap = 8192;
      for (let attempt = 0; attempt < 4; attempt += 1) {
        const allocCap = cap;
        const bufPtr = this.ex.ghostty_wasm_alloc(allocCap);
        if (!bufPtr) return "";
        try {
          const outLenPtr = this.scratchPtr + 40;
          const res = this.ex.ghostty_formatter_format_buf(fmt, bufPtr, allocCap, outLenPtr);
          const written = this.dv().getUint32(outLenPtr, true);
          if (res === GHOSTTY_SUCCESS) {
            return textDecoder.decode(this.u8().subarray(bufPtr, bufPtr + written));
          }
          if (res === -3 && written > allocCap) {
            cap = Math.min(2 * 1024 * 1024, written + 64);
          } else {
            return "";
          }
        } finally {
          this.ex.ghostty_wasm_free(bufPtr, allocCap);
        }
      }
      return "";
    } finally {
      this.ex.ghostty_formatter_free(fmt);
    }
  }

  getHyperlinkAtViewport(x: number, y: number): string | null {
    if (this.disposed) return null;
    const ptPtr = this.scratchPtr;
    const refPtr = this.scratchPtr + 24;
    const outLenPtr = this.scratchPtr + 40;
    this.writeViewportPoint(ptPtr, x, y);
    if (this.ex.ghostty_terminal_grid_ref(this.term, ptPtr, refPtr) !== GHOSTTY_SUCCESS) return null;
    const res = this.ex.ghostty_grid_ref_hyperlink_uri(refPtr, this.ioPtr, IO_BUF_SIZE, outLenPtr);
    if (res !== GHOSTTY_SUCCESS) return null;
    const len = this.dv().getUint32(outLenPtr, true);
    if (!len) return null;
    return textDecoder.decode(this.u8().subarray(this.ioPtr, this.ioPtr + len));
  }

  getViewportLineText(y: number): string {
    return this.cachedRows[y]?.plainText ?? "";
  }

  getViewportRowSlice(y: number, startCol: number, endCol: number): { isWrapped: boolean; text: string } | null {
    const row = this.cachedRows[y];
    if (!row) return null;
    let text = "";
    const from = Math.max(0, startCol);
    const to = Math.min(row.cells.length, endCol);
    for (let c = from; c < to; c += 1) {
      const cell = row.cells[c];
      if (cell.wide !== GhosttyCellWide.SPACER_TAIL && cell.wide !== GhosttyCellWide.SPACER_HEAD) {
        text += cell.text || " ";
      }
    }
    return { isWrapped: row.wrapped, text };
  }

  /** Map the hovered row's columns to UTF-16 offsets in its wrapped text. */
  getLinkLineAtViewport(x: number, y: number): { text: string; offsets: number[] } | null {
    const row = this.cachedRows[y];
    if (!row) return null;
    const offsets: number[] = [];
    let offset = 0;
    for (const cell of row.cells) {
      if (cell.wide === GhosttyCellWide.SPACER_TAIL) {
        offsets.push(offsets[cell.col - 1] ?? -1);
      } else if (cell.wide === GhosttyCellWide.SPACER_HEAD) {
        offsets.push(-1);
      } else {
        offsets.push(offset);
        offset += cell.text.length || 1;
      }
    }
    const index = offsets[x];
    if (index === undefined || index < 0 || linkSeparator.test(row.plainText.charAt(index))) return null;

    const sb = this.getScrollbar();
    const screenY = sb.offset + y;
    let before = "";
    let after = "";
    let wrapped = row.wrapped && !linkSeparator.test(row.plainText.slice(0, index));
    for (let line = screenY - 1; wrapped && line >= 0; line--) {
      const previous = this.getScreenLine(line, false);
      if (!previous) return null;
      before = previous.text + before;
      if (linkSeparator.test(previous.text)) break;
      if (before.length > MAX_LINK_CONTEXT) return null;
      wrapped = previous.isWrapped;
    }
    if (!linkSeparator.test(row.plainText.slice(index))) {
      for (let line = screenY + 1; line < sb.total; line++) {
        const next = this.getScreenLine(line, false);
        if (!next?.isWrapped) break;
        after += next.text;
        if (linkSeparator.test(next.text)) break;
        if (after.length > MAX_LINK_CONTEXT) return null;
      }
    }

    return {
      text: before + row.plainText + after,
      offsets: offsets.map((start) => start < 0 ? -1 : before.length + start),
    };
  }

  search(
    needle: string,
    direction: "next" | "prev" | "current" = "next"
  ): { current: number; total: number; matches: GhosttySearchViewportMatch[] } {
    if (this.disposed) return { current: 0, total: 0, matches: [] };
    if (!needle) {
      this.clearSearch();
      return { current: 0, total: 0, matches: [] };
    }

    if (needle !== this.searchNeedle) {
      this.searchNeedle = needle;
      const bytes = textEncoder.encode(needle);
      const ptr = this.ex.ghostty_wasm_alloc(bytes.length);
      if (!ptr) return { current: 0, total: 0, matches: [] };
      try {
        this.u8().set(bytes, ptr);
        this.dv().setUint32(this.scratchPtr, ptr, true);
        this.dv().setUint32(this.scratchPtr + 4, bytes.length, true);
        this.ex.ghostty_search_set(this.searchHandle, GhosttySearchOption.NEEDLE, this.scratchPtr);
      } finally {
        this.ex.ghostty_wasm_free(ptr, bytes.length);
      }
      this.dv().setInt32(this.scratchPtr, GhosttySearchScroll.IF_NEEDED, true);
      this.ex.ghostty_search_set(this.searchHandle, GhosttySearchOption.SELECT_SCROLL, this.scratchPtr);
      this.ex.ghostty_search_run(this.searchHandle);
    } else {
      this.ex.ghostty_search_run(this.searchHandle);
    }
    this.searchDirty = false;

    if (direction === "next") {
      this.ex.ghostty_search_select_next(this.searchHandle);
    } else if (direction === "prev") {
      this.ex.ghostty_search_select_prev(this.searchHandle);
    }

    return this.readSearchResults();
  }

  clearSearch(): void {
    if (this.disposed) return;
    this.searchNeedle = "";
    this.searchDirty = false;
    this.dv().setUint32(this.scratchPtr, 0, true);
    this.dv().setUint32(this.scratchPtr + 4, 0, true);
    this.ex.ghostty_search_set(this.searchHandle, GhosttySearchOption.NEEDLE, this.scratchPtr);
  }

  readSearchResults(): { current: number; total: number; matches: GhosttySearchViewportMatch[] } {
    if (this.disposed || !this.searchNeedle) return { current: 0, total: 0, matches: [] };
    if (this.searchDirty) {
      this.searchDirty = false;
      this.ex.ghostty_search_run(this.searchHandle);
    }

    this.ex.ghostty_search_get(this.searchHandle, GhosttySearchData.TOTAL_MATCHES, this.scratchPtr);
    const total = this.dv().getUint32(this.scratchPtr, true);
    if (total === 0) return { current: 0, total: 0, matches: [] };

    let selectedIdx = -1;
    if (this.ex.ghostty_search_get(this.searchHandle, GhosttySearchData.SELECTED_INDEX, this.scratchPtr) === GHOSTTY_SUCCESS) {
      selectedIdx = this.dv().getUint32(this.scratchPtr, true);
    }

    // Active match selection (20 bytes)
    let activeStartX = -1;
    let activeStartY = -1;
    const selMatchPtr = this.scratchPtr + 32;
    const coordPtr = this.scratchPtr + 64;
    if (this.ex.ghostty_search_get(this.searchHandle, GhosttySearchData.SELECTED_MATCH, selMatchPtr) === GHOSTTY_SUCCESS) {
      if (this.ex.ghostty_terminal_point_from_grid_ref(this.term, selMatchPtr, GhosttyPointTag.VIEWPORT, coordPtr) === GHOSTTY_SUCCESS) {
        activeStartX = this.dv().getUint16(coordPtr, true);
        activeStartY = this.dv().getUint32(coordPtr + 4, true);
      }
    }

    // Viewport matches (GhosttySelectionBuffer: ptr(0), cap(4), len(8))
    const bufStruct = this.scratchPtr;
    this.dv().setUint32(bufStruct, this.selListPtr, true);
    this.dv().setUint32(bufStruct + 4, SELECTION_LIST_CAP, true);
    this.dv().setUint32(bufStruct + 8, 0, true);

    const matches: GhosttySearchViewportMatch[] = [];
    if (this.ex.ghostty_search_get(this.searchHandle, GhosttySearchData.VIEWPORT_MATCHES, bufStruct) === GHOSTTY_SUCCESS) {
      const count = Math.min(SELECTION_LIST_CAP, this.dv().getUint32(bufStruct + 8, true));
      for (let i = 0; i < count; i += 1) {
        const entry = this.selListPtr + i * 20;
        const okStart = this.ex.ghostty_terminal_point_from_grid_ref(this.term, entry, GhosttyPointTag.VIEWPORT, coordPtr);
        const startX = this.dv().getUint16(coordPtr, true);
        const startY = this.dv().getUint32(coordPtr + 4, true);
        const okEnd = this.ex.ghostty_terminal_point_from_grid_ref(this.term, entry + 8, GhosttyPointTag.VIEWPORT, coordPtr);
        const endX = this.dv().getUint16(coordPtr, true);
        const endY = this.dv().getUint32(coordPtr + 4, true);
        if (okStart === GHOSTTY_SUCCESS && okEnd === GHOSTTY_SUCCESS) {
          matches.push({
            startX,
            startY,
            endX,
            endY,
            active: startX === activeStartX && startY === activeStartY,
          });
        }
      }
    }

    return {
      current: selectedIdx >= 0 ? selectedIdx + 1 : 0,
      total,
      matches,
    };
  }

  /**
   * Read an arbitrary screen-relative line (0 = oldest scrollback row) for pinnedInput compatibility.
   */
  getScreenLine(screenY: number, trim = true): { isWrapped: boolean; text: string } | null {
    if (this.disposed || screenY < 0) return null;
    const sb = this.getScrollbar();
    if (screenY >= sb.total) return null;
    // Fast path if line is inside current viewport
    const vpY = screenY - sb.offset;
    if (vpY >= 0 && vpY < this.cachedRows.length && this.cachedRows[vpY]) {
      return { isWrapped: this.cachedRows[vpY].wrapped, text: this.cachedRows[vpY].plainText };
    }
    // Fallback for cursor row in active area when viewport is scrolled up
    const ptPtr = this.scratchPtr;
    const refPtr = this.scratchPtr + 24;
    const rowPtr = this.scratchPtr + 40;
    const view = this.dv();
    view.setInt32(ptPtr, GhosttyPointTag.SCREEN, true);
    view.setUint16(ptPtr + 8, 0, true);
    view.setUint32(ptPtr + 12, screenY, true);
    if (this.ex.ghostty_terminal_grid_ref(this.term, ptPtr, refPtr) !== GHOSTTY_SUCCESS) return null;
    if (this.ex.ghostty_grid_ref_row(refPtr, rowPtr) !== GHOSTTY_SUCCESS) return null;
    const rawRow = this.dv().getBigUint64(rowPtr, true);
    this.ex.ghostty_row_get(rawRow, GhosttyRowData.WRAP_CONTINUATION, this.scratchPtr + 56);
    const isWrapped = this.u8()[this.scratchPtr + 56] !== 0;

    // Select that single row via temporary selection + formatter
    const selPtr = this.scratchPtr + 64;
    const endPtPtr = this.scratchPtr + 96;
    view.setInt32(endPtPtr, GhosttyPointTag.SCREEN, true);
    view.setUint16(endPtPtr + 8, Math.max(0, this.cols - 1), true);
    view.setUint32(endPtPtr + 12, screenY, true);
    this.u8().set(this.u8().subarray(refPtr, refPtr + 8), selPtr);
    if (this.ex.ghostty_terminal_grid_ref(this.term, endPtPtr, selPtr + 8) !== GHOSTTY_SUCCESS) {
      return { isWrapped, text: "" };
    }
    this.u8()[selPtr + 16] = 0;

    if (this.ex.ghostty_formatter_terminal_new(0, this.opaqueSlot, this.term) !== GHOSTTY_SUCCESS) {
      return { isWrapped, text: "" };
    }
    const fmt = this.ex.ghostty_wasm_take_opaque(this.opaqueSlot);
    try {
      this.dv().setInt32(this.scratchPtr + 128, GhosttyFormatterFormat.PLAIN, true);
      this.ex.ghostty_formatter_set(fmt, GhosttyFormatterOption.EMIT, this.scratchPtr + 128);
      this.u8()[this.scratchPtr + 132] = 0;
      this.ex.ghostty_formatter_set(fmt, GhosttyFormatterOption.UNWRAP, this.scratchPtr + 132);
      this.u8()[this.scratchPtr + 133] = trim ? 1 : 0;
      this.ex.ghostty_formatter_set(fmt, GhosttyFormatterOption.TRIM, this.scratchPtr + 133);
      this.ex.ghostty_formatter_set(fmt, GhosttyFormatterOption.SELECTION, selPtr);
      const outLenPtr = this.scratchPtr + 136;
      const res = this.ex.ghostty_formatter_format_buf(fmt, this.ioPtr, IO_BUF_SIZE, outLenPtr);
      if (res !== GHOSTTY_SUCCESS) return { isWrapped, text: "" };
      const len = this.dv().getUint32(outLenPtr, true);
      return { isWrapped, text: textDecoder.decode(this.u8().subarray(this.ioPtr, this.ioPtr + len)) };
    } finally {
      this.ex.ghostty_formatter_free(fmt);
    }
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    if (this.searchHandle) this.ex.ghostty_search_free(this.searchHandle);
    if (this.mouseEvent) this.ex.ghostty_mouse_event_free(this.mouseEvent);
    if (this.mouseEncoder) this.ex.ghostty_mouse_encoder_free(this.mouseEncoder);
    if (this.keyEvent) this.ex.ghostty_key_event_free(this.keyEvent);
    if (this.keyEncoder) this.ex.ghostty_key_encoder_free(this.keyEncoder);
    if (this.cellsHandle) this.ex.ghostty_render_state_row_cells_free(this.cellsHandle);
    if (this.rowIter) this.ex.ghostty_render_state_row_iterator_free(this.rowIter);
    if (this.renderState) this.ex.ghostty_render_state_free(this.renderState);
    if (this.term) this.ex.ghostty_terminal_free(this.term);
    if (this.selListPtr) this.ex.ghostty_wasm_free(this.selListPtr, SELECTION_LIST_CAP * 20);
    if (this.ioPtr) this.ex.ghostty_wasm_free(this.ioPtr, IO_BUF_SIZE);
    if (this.utf8Ptr) this.ex.ghostty_wasm_free(this.utf8Ptr, UTF8_BUF_SIZE);
    if (this.scratchPtr) this.ex.ghostty_wasm_free(this.scratchPtr, SCRATCH_SIZE);
    if (this.cellsSlot) this.ex.ghostty_wasm_free_opaque(this.cellsSlot);
    if (this.rowIterSlot) this.ex.ghostty_wasm_free_opaque(this.rowIterSlot);
    if (this.opaqueSlot) this.ex.ghostty_wasm_free_opaque(this.opaqueSlot);
    this.cachedRows = [];
  }
}
