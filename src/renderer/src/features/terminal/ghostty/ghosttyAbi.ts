import ghosttyWasmUrl from "../../../assets/ghostty/ghostty-vt.wasm?url";

/**
 * Exact ABI constants verified against ghostty-vt-1.0.2.wasm (ghostty_type_json).
 */
export const GHOSTTY_SUCCESS = 0;

export const GhosttyTerminalOption = {
  USERDATA: 1,
  WRITE_PTY: 2,
  TITLE: 10,
  COLOR_FOREGROUND: 12,
  COLOR_BACKGROUND: 13,
  COLOR_CURSOR: 14,
  COLOR_PALETTE: 15,
  SELECTION: 22,
  DEFAULT_CURSOR_STYLE: 23,
  DEFAULT_CURSOR_BLINK: 24,
  SCROLLBACK_MAX_BYTES: 28,
  SCROLLBACK_MAX_LINES: 29,
  MODE: 35,
} as const;

export const GhosttyTerminalData = {
  COLS: 1,
  ROWS: 2,
  CURSOR_X: 3,
  CURSOR_Y: 4,
  ACTIVE_SCREEN: 6,
  CURSOR_VISIBLE: 7,
  KITTY_KEYBOARD_FLAGS: 8,
  SCROLLBAR: 9,
  MOUSE_TRACKING: 11,
  TITLE: 12,
  PWD: 13,
  TOTAL_ROWS: 14,
  SCROLLBACK_ROWS: 15,
  SELECTION: 31,
  VIEWPORT_ACTIVE: 32,
  MODE: 37,
} as const;

export const GhosttyTerminalScreen = {
  PRIMARY: 0,
  ALTERNATE: 1,
} as const;

export const GhosttyCursorStyle = {
  BAR: 0,
  BLOCK: 1,
  UNDERLINE: 2,
  BLOCK_HOLLOW: 3,
} as const;

export const GhosttyScrollViewportTag = {
  TOP: 0,
  BOTTOM: 1,
  DELTA: 2,
  ROW: 3,
} as const;

export const GhosttyRenderStateDirty = {
  FALSE: 0,
  PARTIAL: 1,
  FULL: 2,
} as const;

export const GhosttyRenderStateData = {
  COLS: 1,
  ROWS: 2,
  DIRTY: 3,
  ROW_ITERATOR: 4,
  COLOR_BACKGROUND: 5,
  COLOR_FOREGROUND: 6,
  COLOR_CURSOR: 7,
  COLOR_CURSOR_HAS_VALUE: 8,
  COLOR_PALETTE: 9,
  CURSOR: 18,
  COLORS: 19,
} as const;

export const GhosttyRenderStateOption = {
  DIRTY: 1,
} as const;

export const GhosttyRenderStateRowData = {
  DIRTY: 1,
  RAW: 2,
  CELLS: 3,
  SELECTION: 4,
  VIEWPORT_Y: 6,
} as const;

export const GhosttyRenderStateRowCellsData = {
  RAW: 1,
  STYLE: 2,
  GRAPHEMES_LEN: 3,
  GRAPHEMES_BUF: 4,
  BG_COLOR: 5,
  FG_COLOR: 6,
  SELECTED: 7,
  HAS_STYLING: 8,
  GRAPHEMES_UTF8: 9,
} as const;

export const GhosttyStyleColorTag = {
  NONE: 0,
  PALETTE: 1,
  RGB: 2,
} as const;

export const GhosttySgrUnderline = {
  NONE: 0,
  SINGLE: 1,
  DOUBLE: 2,
  CURLY: 3,
  DOTTED: 4,
  DASHED: 5,
} as const;

export const GhosttyCellWide = {
  NARROW: 0,
  WIDE: 1,
  SPACER_TAIL: 2,
  SPACER_HEAD: 3,
} as const;

export const GhosttyCellContentTag = {
  CODEPOINT: 0,
  CODEPOINT_GRAPHEME: 1,
  BG_COLOR_PALETTE: 2,
  BG_COLOR_RGB: 3,
} as const;

export const GhosttyRowData = {
  WRAP: 1,
  WRAP_CONTINUATION: 2,
  HYPERLINK: 5,
} as const;

export const GhosttyPointTag = {
  ACTIVE: 0,
  VIEWPORT: 1,
  SCREEN: 2,
  HISTORY: 3,
} as const;

export const GhosttyKeyAction = {
  RELEASE: 0,
  PRESS: 1,
  REPEAT: 2,
} as const;

export const GhosttyKeyEncoderOption = {
  CURSOR_KEY_APPLICATION: 1,
  KEYPAD_KEY_APPLICATION: 2,
  IGNORE_KEYPAD_WITH_NUMLOCK: 3,
  ALT_ESC_PREFIX: 4,
  MODIFY_OTHER_KEYS_STATE_2: 5,
  KITTY_FLAGS: 6,
  MACOS_OPTION_AS_ALT: 7,
  BACKARROW_KEY_MODE: 8,
} as const;

export const GhosttyMods = {
  SHIFT: 1 << 0,
  CTRL: 1 << 1,
  ALT: 1 << 2,
  SUPER: 1 << 3,
  CAPS_LOCK: 1 << 4,
  NUM_LOCK: 1 << 5,
} as const;

export const GhosttyMouseAction = {
  PRESS: 0,
  RELEASE: 1,
  MOTION: 2,
} as const;

export const GhosttyMouseButton = {
  UNKNOWN: 0,
  LEFT: 1,
  RIGHT: 2,
  MIDDLE: 3,
  FOUR: 4,
  FIVE: 5,
  SIX: 6,
  SEVEN: 7,
  EIGHT: 8,
} as const;

export const GhosttyMouseEncoderOption = {
  EVENT: 1,
  FORMAT: 2,
  SIZE: 3,
  ANY_BUTTON_PRESSED: 4,
  TRACK_LAST_CELL: 5,
} as const;

export const GhosttyFocusEvent = {
  GAINED: 0,
  LOST: 1,
} as const;

export const GhosttySearchOption = {
  NEEDLE: 1,
  SELECT_SCROLL: 4,
} as const;

export const GhosttySearchData = {
  STATUS: 1,
  TOTAL_MATCHES: 3,
  SELECTED_INDEX: 4,
  SELECTED_MATCH: 5,
  VIEWPORT_MATCHES: 7,
} as const;

export const GhosttySearchScroll = {
  IF_NEEDED: 0,
  NONE: 1,
} as const;

export const GhosttyFormatterOption = {
  EMIT: 1,
  UNWRAP: 2,
  TRIM: 3,
  SELECTION: 4,
} as const;

export const GhosttyFormatterFormat = {
  PLAIN: 0,
  VT: 1,
  HTML: 2,
} as const;

/** Pack a DEC/ANSI mode into GhosttyMode (u16: bit 15 = ansi, bits 0..14 = value). */
export function packGhosttyMode(value: number, ansi = false): number {
  return (ansi ? 0x8000 : 0) | (value & 0x7fff);
}

export const GHOSTTY_MODE_FOCUS_EVENT = packGhosttyMode(1004, false);
export const GHOSTTY_MODE_ALT_SCROLL = packGhosttyMode(1007, false);
export const GHOSTTY_MODE_BRACKETED_PASTE = packGhosttyMode(2004, false);
export const GHOSTTY_MODE_SYNC_OUTPUT = packGhosttyMode(2026, false);

export const DOM_CODE_TO_GHOSTTY_KEY: Record<string, number> = {
  Backquote: 1,
  Backslash: 2,
  BracketLeft: 3,
  BracketRight: 4,
  Comma: 5,
  Digit0: 6,
  Digit1: 7,
  Digit2: 8,
  Digit3: 9,
  Digit4: 10,
  Digit5: 11,
  Digit6: 12,
  Digit7: 13,
  Digit8: 14,
  Digit9: 15,
  Equal: 16,
  IntlBackslash: 17,
  IntlRo: 18,
  IntlYen: 19,
  KeyA: 20,
  KeyB: 21,
  KeyC: 22,
  KeyD: 23,
  KeyE: 24,
  KeyF: 25,
  KeyG: 26,
  KeyH: 27,
  KeyI: 28,
  KeyJ: 29,
  KeyK: 30,
  KeyL: 31,
  KeyM: 32,
  KeyN: 33,
  KeyO: 34,
  KeyP: 35,
  KeyQ: 36,
  KeyR: 37,
  KeyS: 38,
  KeyT: 39,
  KeyU: 40,
  KeyV: 41,
  KeyW: 42,
  KeyX: 43,
  KeyY: 44,
  KeyZ: 45,
  Minus: 46,
  Period: 47,
  Quote: 48,
  Semicolon: 49,
  Slash: 50,
  AltLeft: 51,
  AltRight: 52,
  Backspace: 53,
  CapsLock: 54,
  ContextMenu: 55,
  ControlLeft: 56,
  ControlRight: 57,
  Enter: 58,
  MetaLeft: 59,
  MetaRight: 60,
  ShiftLeft: 61,
  ShiftRight: 62,
  Space: 63,
  Tab: 64,
  Convert: 65,
  KanaMode: 66,
  NonConvert: 67,
  Delete: 68,
  End: 69,
  Help: 70,
  Home: 71,
  Insert: 72,
  PageDown: 73,
  PageUp: 74,
  ArrowDown: 75,
  ArrowLeft: 76,
  ArrowRight: 77,
  ArrowUp: 78,
  NumLock: 79,
  Numpad0: 80,
  Numpad1: 81,
  Numpad2: 82,
  Numpad3: 83,
  Numpad4: 84,
  Numpad5: 85,
  Numpad6: 86,
  Numpad7: 87,
  Numpad8: 88,
  Numpad9: 89,
  NumpadAdd: 90,
  NumpadBackspace: 91,
  NumpadClear: 92,
  NumpadClearEntry: 93,
  NumpadComma: 94,
  NumpadDecimal: 95,
  NumpadDivide: 96,
  NumpadEnter: 97,
  NumpadEqual: 98,
  NumpadMultiply: 104,
  NumpadParenLeft: 105,
  NumpadParenRight: 106,
  NumpadSubtract: 107,
  Escape: 120,
  F1: 121,
  F2: 122,
  F3: 123,
  F4: 124,
  F5: 125,
  F6: 126,
  F7: 127,
  F8: 128,
  F9: 129,
  F10: 130,
  F11: 131,
  F12: 132,
  F13: 133,
  F14: 134,
  F15: 135,
  F16: 136,
  F17: 137,
  F18: 138,
  F19: 139,
  F20: 140,
  F21: 141,
  F22: 142,
  F23: 143,
  F24: 144,
  PrintScreen: 148,
  ScrollLock: 149,
  Pause: 150,
};

export interface GhosttyWasmExports {
  memory: WebAssembly.Memory;
  ghostty_wasm_alloc(len: number): number;
  ghostty_wasm_free(ptr: number, len: number): void;
  ghostty_wasm_alloc_opaque(): number;
  ghostty_wasm_free_opaque(slot: number): void;
  ghostty_wasm_take_opaque(slot: number): number;
  ghostty_free(alloc: number, ptr: number, len: number): void;

  ghostty_terminal_new(alloc: number, outSlot: number, cols: number, rows: number): number;
  ghostty_terminal_free(term: number): void;
  ghostty_terminal_reset(term: number): void;
  ghostty_terminal_resize(term: number, cols: number, rows: number, cellWidthPx: number, cellHeightPx: number): number;
  ghostty_terminal_set(term: number, option: number, valuePtr: number): number;
  ghostty_terminal_get(term: number, data: number, outPtr: number): number;
  ghostty_terminal_vt_write(term: number, dataPtr: number, len: number): void;
  ghostty_terminal_scroll_viewport(term: number, behaviorPtr: number): void;
  ghostty_terminal_grid_ref(term: number, pointPtr: number, outRefPtr: number): number;
  ghostty_terminal_point_from_grid_ref(term: number, refPtr: number, tag: number, outCoordPtr: number): number;
  ghostty_terminal_select_word(term: number, optionsPtr: number, outSelPtr: number): number;
  ghostty_terminal_select_line(term: number, optionsPtr: number, outSelPtr: number): number;
  ghostty_terminal_select_all(term: number, outSelPtr: number): number;

  ghostty_grid_ref_row(refPtr: number, outRowPtr: number): number;
  ghostty_grid_ref_hyperlink_uri(refPtr: number, bufPtr: number, bufLen: number, outLenPtr: number): number;
  ghostty_row_get(rowLo: bigint, data: number, outPtr: number): number;

  ghostty_render_state_new(alloc: number, outSlot: number): number;
  ghostty_render_state_free(state: number): void;
  ghostty_render_state_update(state: number, term: number): number;
  ghostty_render_state_clean(state: number): number;
  ghostty_render_state_get(state: number, data: number, outPtr: number): number;
  ghostty_render_state_set(state: number, option: number, valuePtr: number): number;
  ghostty_render_state_row_iterator_new(alloc: number, outSlot: number): number;
  ghostty_render_state_row_iterator_free(iter: number): void;
  ghostty_render_state_row_iterator_next(iter: number): number;
  ghostty_render_state_row_get(iter: number, data: number, outPtr: number): number;
  ghostty_render_state_row_cells_new(alloc: number, outSlot: number): number;
  ghostty_render_state_row_cells_free(cells: number): void;
  ghostty_render_state_row_cells_next(cells: number): number;
  ghostty_render_state_row_cells_get(cells: number, data: number, outPtr: number): number;

  ghostty_key_event_new(alloc: number, outSlot: number): number;
  ghostty_key_event_free(event: number): void;
  ghostty_key_event_set_action(event: number, action: number): void;
  ghostty_key_event_set_key(event: number, key: number): void;
  ghostty_key_event_set_mods(event: number, mods: number): void;
  ghostty_key_event_set_consumed_mods(event: number, mods: number): void;
  ghostty_key_event_set_composing(event: number, composing: number): void;
  ghostty_key_event_set_utf8(event: number, strPtr: number): number;
  ghostty_key_event_set_unshifted_codepoint(event: number, cp: number): void;
  ghostty_key_encoder_new(alloc: number, outSlot: number): number;
  ghostty_key_encoder_free(encoder: number): void;
  ghostty_key_encoder_set(encoder: number, option: number, valuePtr: number): void;
  ghostty_key_encoder_set_from_terminal(encoder: number, term: number): void;
  ghostty_key_encoder_encode(encoder: number, event: number, outBuf: number, outBufLen: number, outWritten: number): number;

  ghostty_mouse_event_new(alloc: number, outSlot: number): number;
  ghostty_mouse_event_free(event: number): void;
  ghostty_mouse_event_set_action(event: number, action: number): void;
  ghostty_mouse_event_set_button(event: number, button: number): void;
  ghostty_mouse_event_clear_button(event: number): void;
  ghostty_mouse_event_set_mods(event: number, mods: number): void;
  ghostty_mouse_event_set_position(event: number, posPtr: number): void;
  ghostty_mouse_encoder_new(alloc: number, outSlot: number): number;
  ghostty_mouse_encoder_free(encoder: number): void;
  ghostty_mouse_encoder_set(encoder: number, option: number, valuePtr: number): void;
  ghostty_mouse_encoder_set_from_terminal(encoder: number, term: number): void;
  ghostty_mouse_encoder_reset(encoder: number): void;
  ghostty_mouse_encoder_encode(encoder: number, event: number, outBuf: number, outBufLen: number, outWritten: number): number;

  ghostty_focus_encode(event: number, outBuf: number, outBufLen: number, outWritten: number): number;
  ghostty_paste_encode(dataPtr: number, dataLen: number, bracketed: number, outBuf: number, outBufLen: number, outWritten: number): number;

  ghostty_formatter_terminal_new(alloc: number, outSlot: number, term: number): number;
  ghostty_formatter_set(fmt: number, option: number, valuePtr: number): number;
  ghostty_formatter_format_buf(fmt: number, bufPtr: number, bufLen: number, outWritten: number): number;
  ghostty_formatter_free(fmt: number): void;

  ghostty_search_new(alloc: number, outSlot: number, term: number): number;
  ghostty_search_free(search: number): void;
  ghostty_search_set(search: number, option: number, valuePtr: number): number;
  ghostty_search_get(search: number, data: number, outPtr: number): number;
  ghostty_search_run(search: number): number;
  ghostty_search_select_next(search: number): number;
  ghostty_search_select_prev(search: number): number;
}

let wasmModulePromise: Promise<WebAssembly.Module> | null = null;

async function loadGhosttyModule(): Promise<WebAssembly.Module> {
  if (!wasmModulePromise) {
    wasmModulePromise = fetch(ghosttyWasmUrl)
      .then((response) => {
        if (!response.ok) throw new Error(`Failed to fetch ghostty-vt.wasm (${response.status})`);
        return response.arrayBuffer();
      })
      .then((bytes) => WebAssembly.compile(bytes))
      .catch((error) => {
        wasmModulePromise = null;
        throw error;
      });
  }
  return wasmModulePromise;
}

/**
 * Instantiates an isolated libghostty-vt WASM instance from the shared compiled module.
 * Each terminal owns its own linear memory and stack, preventing cross-card interference
 * and returning all WASM memory cleanly to GC when the card closes.
 */
export async function loadGhosttyWasm(): Promise<GhosttyWasmExports> {
  const module = await loadGhosttyModule();
  const instance = await WebAssembly.instantiate(module);
  return instance.exports as unknown as GhosttyWasmExports;
}
