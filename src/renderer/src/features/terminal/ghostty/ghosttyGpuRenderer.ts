import { GhosttyCellWide, GhosttyCursorStyle, GhosttySgrUnderline } from "./ghosttyAbi";
import { GhosttyGlyphAtlas, type GhosttyCellMetrics } from "./glyphAtlas";
import type { GhosttyFrameSnapshot, GhosttySearchViewportMatch, GhosttyThemeColors } from "./ghosttyVt";

export type GhosttyGpuBackendKind = "webgpu" | "webgl2";

export interface GhosttyRenderParams {
  frame: GhosttyFrameSnapshot;
  metrics: GhosttyCellMetrics;
  theme: GhosttyThemeColors;
  focused: boolean;
  cursorBlinkVisible: boolean;
  asciiReadable: boolean;
  readabilityStrength: number;
  searchMatches: GhosttySearchViewportMatch[];
  hoverLinkRange: { row: number; startCol: number; endCol: number } | null;
}

// Instance layout:
// Rect instance: 10 floats = [x, y, w, h, r, g, b, a, rectType, extra]
const RECT_FLOATS = 10;
// Glyph instance: 14 floats = [x, y, w, h, u0, v0, u1, v1, r, g, b, a, isColor, haloStrength]
const GLYPH_FLOATS = 14;

const RECT_TYPE_SOLID = 0;
const RECT_TYPE_PILL = 1;
const RECT_TYPE_HOLLOW_BOX = 2;
const RECT_TYPE_DOUBLE_UL = 3;
const RECT_TYPE_CURLY_UL = 4;
const RECT_TYPE_DOTTED_UL = 5;
const RECT_TYPE_DASHED_UL = 6;

const SEARCH_OTHER_COLOR: [number, number, number, number] = [0.76, 0.56, 0.36, 0.28];
const SEARCH_ACTIVE_COLOR: [number, number, number, number] = [0.95, 0.69, 0.34, 0.52];

class InstanceBufferBuilder {
  rectData = new Float32Array(4096 * RECT_FLOATS);
  rectCount = 0;
  glyphData = new Float32Array(4096 * GLYPH_FLOATS);
  glyphCount = 0;

  reset(): void {
    this.rectCount = 0;
    this.glyphCount = 0;
  }

  pushRect(
    x: number,
    y: number,
    w: number,
    h: number,
    r: number,
    g: number,
    b: number,
    a: number,
    rectType = RECT_TYPE_SOLID,
    extra = 0
  ): void {
    if (w <= 0 || h <= 0 || a <= 0) return;
    const needed = (this.rectCount + 1) * RECT_FLOATS;
    if (needed > this.rectData.length) {
      const next = new Float32Array(Math.max(needed, this.rectData.length * 2));
      next.set(this.rectData);
      this.rectData = next;
    }
    const o = this.rectCount * RECT_FLOATS;
    this.rectData[o] = x;
    this.rectData[o + 1] = y;
    this.rectData[o + 2] = w;
    this.rectData[o + 3] = h;
    this.rectData[o + 4] = r;
    this.rectData[o + 5] = g;
    this.rectData[o + 6] = b;
    this.rectData[o + 7] = a;
    this.rectData[o + 8] = rectType;
    this.rectData[o + 9] = extra;
    this.rectCount += 1;
  }

  pushGlyph(
    x: number,
    y: number,
    w: number,
    h: number,
    u0: number,
    v0: number,
    u1: number,
    v1: number,
    r: number,
    g: number,
    b: number,
    a: number,
    isColor: boolean,
    haloStrength: number
  ): void {
    if (w <= 0 || h <= 0 || a <= 0) return;
    const needed = (this.glyphCount + 1) * GLYPH_FLOATS;
    if (needed > this.glyphData.length) {
      const next = new Float32Array(Math.max(needed, this.glyphData.length * 2));
      next.set(this.glyphData);
      this.glyphData = next;
    }
    const o = this.glyphCount * GLYPH_FLOATS;
    this.glyphData[o] = x;
    this.glyphData[o + 1] = y;
    this.glyphData[o + 2] = w;
    this.glyphData[o + 3] = h;
    this.glyphData[o + 4] = u0;
    this.glyphData[o + 5] = v0;
    this.glyphData[o + 6] = u1;
    this.glyphData[o + 7] = v1;
    this.glyphData[o + 8] = r;
    this.glyphData[o + 9] = g;
    this.glyphData[o + 10] = b;
    this.glyphData[o + 11] = a;
    this.glyphData[o + 12] = isColor ? 1 : 0;
    this.glyphData[o + 13] = haloStrength;
    this.glyphCount += 1;
  }
}

function buildFrameInstances(
  builder: InstanceBufferBuilder,
  atlas: GhosttyGlyphAtlas,
  params: GhosttyRenderParams,
  canvasWidth: number,
  canvasHeight: number
): void {
  builder.reset();
  const { frame, metrics, theme, focused, cursorBlinkVisible, asciiReadable, readabilityStrength, searchMatches, hoverLinkRange } = params;
  const cw = metrics.cellWidthPx;
  const ch = metrics.cellHeightPx;
  const dpr = metrics.dpr;
  const strokePx = Math.max(1, Math.round(dpr));
  const ulThickness = Math.max(1, Math.round(dpr));
  const ulYOffset = Math.min(ch - ulThickness, metrics.baselinePx + Math.max(1, Math.round(2 * dpr)));
  const strikeYOffset = Math.round(ch * 0.52);
  const backdropAlpha = asciiReadable ? Math.min(1, Math.max(0, readabilityStrength)) : 0;

  // 1. Optional opaque terminal background (transparent when alpha === 0 for ASCII backgrounds & pixel skins)
  if (theme.backgroundAlpha > 0) {
    builder.pushRect(
      0,
      0,
      canvasWidth,
      canvasHeight,
      frame.bgDefault.r / 255,
      frame.bgDefault.g / 255,
      frame.bgDefault.b / 255,
      theme.backgroundAlpha
    );
  }

  const cursor = frame.cursor;
  const cursorVisibleNow = cursor.hasValue && cursor.visible && (!focused || !cursor.blinking || cursorBlinkVisible);
  const isBlockCursor = cursorVisibleNow && focused && cursor.style === GhosttyCursorStyle.BLOCK;
  const cursorCol = cursor.wideTail && cursor.x > 0 ? cursor.x - 1 : cursor.x;

  // 2. Per-row backgrounds, ASCII readability pills, selection, underlines, and glyphs
  for (let rowIdx = 0; rowIdx < frame.rowList.length; rowIdx += 1) {
    const row = frame.rowList[rowIdx];
    if (!row) continue;
    const rowY = rowIdx * ch;

    // 2a. GPU-native ASCII readability backdrop pills behind default-bg non-empty text runs
    if (backdropAlpha > 0) {
      let runStart = -1;
      let runEnd = 0;
      for (let c = 0; c < row.cells.length; c += 1) {
        const cell = row.cells[c];
        const hasGlyph = cell.text.trim().length > 0;
        if (hasGlyph && cell.bgIsDefault && !cell.inverse) {
          if (runStart < 0) runStart = c;
          runEnd = Math.min(frame.cols, c + (cell.wide === GhosttyCellWide.WIDE ? 2 : 1));
        } else if (runStart >= 0 && c >= runEnd) {
          builder.pushRect(
            runStart * cw - Math.round(dpr),
            rowY + Math.round(dpr),
            (runEnd - runStart) * cw + Math.round(2 * dpr),
            Math.max(1, ch - Math.round(2 * dpr)),
            2 / 255,
            4 / 255,
            10 / 255,
            backdropAlpha,
            RECT_TYPE_PILL,
            Math.max(2, Math.round(3 * dpr))
          );
          runStart = -1;
        }
      }
      if (runStart >= 0) {
        builder.pushRect(
          runStart * cw - Math.round(dpr),
          rowY + Math.round(dpr),
          (runEnd - runStart) * cw + Math.round(2 * dpr),
          Math.max(1, ch - Math.round(2 * dpr)),
          2 / 255,
          4 / 255,
          10 / 255,
          backdropAlpha,
          RECT_TYPE_PILL,
          Math.max(2, Math.round(3 * dpr))
        );
      }
    }

    // 2b. Coalesced non-default cell background runs FIRST so they never overwrite selection highlights
    let bgRunStart = -1;
    let bgR = 0;
    let bgG = 0;
    let bgB = 0;
    let bgA = 0;
    const flushBgRun = (endCol: number): void => {
      if (bgRunStart < 0) return;
      builder.pushRect(bgRunStart * cw, rowY, (endCol - bgRunStart) * cw, ch, bgR, bgG, bgB, bgA);
      bgRunStart = -1;
    };

    let lastContentCol = -1;
    let selFirst = -1;
    let selLast = -1;
    for (let c = 0; c < row.cells.length; c += 1) {
      const cell = row.cells[c];
      if ((cell.text && cell.text !== " ") || !cell.bgIsDefault) {
        lastContentCol = Math.max(lastContentCol, c + (cell.wide === GhosttyCellWide.WIDE ? 1 : 0));
      }
      if (cell.selected) {
        if (selFirst < 0) selFirst = c;
        selLast = c;
      }
      if (!cell.bgIsDefault && cell.bg[3] > 0) {
        if (bgRunStart >= 0 && cell.bg[0] === bgR && cell.bg[1] === bgG && cell.bg[2] === bgB && cell.bg[3] === bgA) {
          // continue run
        } else {
          flushBgRun(c);
          bgRunStart = c;
          bgR = cell.bg[0];
          bgG = cell.bg[1];
          bgB = cell.bg[2];
          bgA = cell.bg[3];
        }
      } else {
        flushBgRun(c);
      }
    }
    flushBgRun(row.cells.length);

    // 2c. Coalesced selection highlight runs drawn cleanly OVER cell backgrounds and UNDER glyphs.
    // On multi-line selections that span to the right margin, hug the actual text content instead
    // of painting a detached block across trailing empty space over animated backgrounds.
    if (selFirst >= 0) {
      const nextRow = frame.rowList[rowIdx + 1];
      const nextRowSelected = Boolean(nextRow && nextRow.cells.some((cell) => cell.selected));
      const trimTrailingEmpty = nextRowSelected && selLast >= row.cells.length - 1;
      const maxHighlightCol = trimTrailingEmpty
        ? Math.max(selFirst, Math.min(selLast, lastContentCol >= 0 ? lastContentCol + 1 : selFirst))
        : selLast;

      let selRunStart = -1;
      const flushSelRun = (endCol: number): void => {
        if (selRunStart < 0) return;
        builder.pushRect(
          selRunStart * cw,
          rowY,
          (endCol - selRunStart) * cw,
          ch,
          theme.selectionBackground[0],
          theme.selectionBackground[1],
          theme.selectionBackground[2],
          theme.selectionBackground[3]
        );
        selRunStart = -1;
      };
      for (let c = selFirst; c <= maxHighlightCol; c += 1) {
        if (row.cells[c]?.selected) {
          if (selRunStart < 0) selRunStart = c;
        } else {
          flushSelRun(c);
        }
      }
      flushSelRun(maxHighlightCol + 1);
    }

    // 2d. Block cursor background, decorations (underlines/strikethrough/overline), and glyphs
    for (let c = 0; c < row.cells.length; c += 1) {
      const cell = row.cells[c];
      const cellX = c * cw;

      const cellSpan = cell.wide === GhosttyCellWide.WIDE ? 2 : 1;
      const onBlockCursor = isBlockCursor && cursor.y === rowIdx && c === cursorCol;

      // Draw block cursor background before glyph so glyph renders in inverted contrast on top
      if (isBlockCursor && cursor.y === rowIdx && c === cursorCol) {
        const curW = cellSpan * cw;
        builder.pushRect(
          cellX,
          rowY,
          curW,
          ch,
          frame.cursorColor.r / 255,
          frame.cursorColor.g / 255,
          frame.cursorColor.b / 255,
          0.92
        );
      }

      // Skip spacer tail cell for wide glyphs
      if (cell.wide === GhosttyCellWide.SPACER_TAIL) continue;

      // Decorations: underline / hover link underline / strikethrough / overline
      const hoveredLink = hoverLinkRange !== null
        && hoverLinkRange.row === rowIdx
        && c >= hoverLinkRange.startCol
        && c <= hoverLinkRange.endCol;

      const ulStyle = hoveredLink ? GhosttySgrUnderline.SINGLE : cell.underline;
      if (ulStyle !== GhosttySgrUnderline.NONE) {
        const ulW = cellSpan * cw;
        const [ur, ug, ub, ua] = cell.ulColor;
        if (ulStyle === GhosttySgrUnderline.SINGLE) {
          builder.pushRect(cellX, rowY + ulYOffset, ulW, ulThickness, ur, ug, ub, ua, RECT_TYPE_SOLID);
        } else if (ulStyle === GhosttySgrUnderline.DOUBLE) {
          builder.pushRect(cellX, rowY + ulYOffset - ulThickness, ulW, ulThickness * 3, ur, ug, ub, ua, RECT_TYPE_DOUBLE_UL, ulThickness);
        } else if (ulStyle === GhosttySgrUnderline.CURLY) {
          builder.pushRect(cellX, rowY + ulYOffset - ulThickness, ulW, ulThickness * 3 + 1, ur, ug, ub, ua, RECT_TYPE_CURLY_UL, dpr);
        } else if (ulStyle === GhosttySgrUnderline.DOTTED) {
          builder.pushRect(cellX, rowY + ulYOffset, ulW, ulThickness, ur, ug, ub, ua, RECT_TYPE_DOTTED_UL, dpr);
        } else if (ulStyle === GhosttySgrUnderline.DASHED) {
          builder.pushRect(cellX, rowY + ulYOffset, ulW, ulThickness, ur, ug, ub, ua, RECT_TYPE_DASHED_UL, dpr);
        }
      }

      if (cell.strikethrough) {
        builder.pushRect(cellX, rowY + strikeYOffset, cellSpan * cw, ulThickness, cell.fg[0], cell.fg[1], cell.fg[2], cell.fg[3]);
      }
      if (cell.overline) {
        builder.pushRect(cellX, rowY, cellSpan * cw, ulThickness, cell.fg[0], cell.fg[1], cell.fg[2], cell.fg[3]);
      }

      // Rasterize and emit glyph quad
      if (cell.text && cell.text !== " " && !cell.invisible) {
        const glyph = atlas.getGlyph(cell.text, cell.codepoint, cell.bold, cell.italic, cell.wide === GhosttyCellWide.WIDE);
        if (glyph) {
          const fgR = onBlockCursor ? frame.bgDefault.r / 255 : cell.fg[0];
          const fgG = onBlockCursor ? frame.bgDefault.g / 255 : cell.fg[1];
          const fgB = onBlockCursor ? frame.bgDefault.b / 255 : cell.fg[2];
          const fgA = onBlockCursor ? 1 : cell.fg[3];
          const halo = asciiReadable && cell.bgIsDefault && !cell.inverse && !onBlockCursor ? 1 : 0;
          builder.pushGlyph(
            cellX + glyph.offsetX,
            rowY + glyph.offsetY,
            glyph.widthPx,
            glyph.heightPx,
            glyph.u0,
            glyph.v0,
            glyph.u1,
            glyph.v1,
            fgR,
            fgG,
            fgB,
            fgA,
            glyph.isColor,
            halo
          );
        }
      }
    }
  }

  // 3. Search match highlights
  for (let i = 0; i < searchMatches.length; i += 1) {
    const m = searchMatches[i];
    const col = m.active ? SEARCH_ACTIVE_COLOR : SEARCH_OTHER_COLOR;
    const minY = Math.max(0, Math.min(frame.rows - 1, m.startY));
    const maxY = Math.max(0, Math.min(frame.rows - 1, m.endY));
    for (let y = minY; y <= maxY; y += 1) {
      const sx = y === minY ? m.startX : 0;
      const ex = y === maxY ? m.endX : frame.cols - 1;
      if (ex >= sx) {
        builder.pushRect(sx * cw, y * ch, (ex - sx + 1) * cw, ch, col[0], col[1], col[2], col[3]);
      }
    }
  }

  // 4. Non-block or unfocused cursor overlays
  if (cursorVisibleNow && !isBlockCursor) {
    const cx = cursorCol * cw;
    const cy = cursor.y * ch;
    const curCell = frame.rowList[cursor.y]?.cells[cursorCol];
    const curW = (curCell?.wide === GhosttyCellWide.WIDE ? 2 : 1) * cw;
    const cr = frame.cursorColor.r / 255;
    const cg = frame.cursorColor.g / 255;
    const cb = frame.cursorColor.b / 255;
    if (!focused || cursor.style === GhosttyCursorStyle.BLOCK_HOLLOW) {
      builder.pushRect(cx, cy, curW, ch, cr, cg, cb, 0.8, RECT_TYPE_HOLLOW_BOX, strokePx);
    } else if (cursor.style === GhosttyCursorStyle.BAR) {
      builder.pushRect(cx, cy, Math.max(2, Math.round(2 * dpr)), ch, cr, cg, cb, 0.95);
    } else if (cursor.style === GhosttyCursorStyle.UNDERLINE) {
      const uh = Math.max(2, Math.round(2 * dpr));
      builder.pushRect(cx, cy + ch - uh, curW, uh, cr, cg, cb, 0.95);
    }
  }
}

// ============================================================================
// WGSL Shaders (WebGPU primary backend)
// ============================================================================

const RECT_WGSL = /* wgsl */ `
struct Uniforms {
  resolution: vec2<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct VertexOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) color: vec4<f32>,
  @location(1) localPx: vec2<f32>,
  @location(2) sizePx: vec2<f32>,
  @location(3) rectType: f32,
  @location(4) extra: f32,
};

@vertex
fn vs_main(
  @builtin(vertex_index) vid: u32,
  @location(0) rectPos: vec2<f32>,
  @location(1) rectSize: vec2<f32>,
  @location(2) color: vec4<f32>,
  @location(3) rectMeta: vec2<f32>
) -> VertexOut {
  var corners = array<vec2<f32>, 4>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(1.0, 1.0)
  );
  let unit = corners[vid];
  let px = rectPos + unit * rectSize;
  let clip = vec2<f32>(
    (px.x / u.resolution.x) * 2.0 - 1.0,
    1.0 - (px.y / u.resolution.y) * 2.0
  );
  var out: VertexOut;
  out.pos = vec4<f32>(clip, 0.0, 1.0);
  out.color = color;
  out.localPx = unit * rectSize;
  out.sizePx = rectSize;
  out.rectType = rectMeta.x;
  out.extra = rectMeta.y;
  return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
  var alpha = in.color.a;
  let rtype = i32(in.rectType + 0.5);

  if (rtype == 1) {
    // Rounded pill backdrop for ASCII readability
    let r = min(in.extra, min(in.sizePx.x, in.sizePx.y) * 0.5);
    let q = abs(in.localPx - in.sizePx * 0.5) - (in.sizePx * 0.5 - vec2<f32>(r));
    let dist = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
    alpha = alpha * (1.0 - smoothstep(-0.75, 0.75, dist));
  } else if (rtype == 2) {
    // Hollow cursor border
    let t = max(1.0, in.extra);
    let onEdge = in.localPx.x < t || in.localPx.x > in.sizePx.x - t || in.localPx.y < t || in.localPx.y > in.sizePx.y - t;
    if (!onEdge) { discard; }
  } else if (rtype == 3) {
    // Double underline
    let t = max(1.0, in.extra);
    if (in.localPx.y >= t && in.localPx.y < in.sizePx.y - t) { discard; }
  } else if (rtype == 4) {
    // Curly underline
    let dpr = max(1.0, in.extra);
    let mid = in.sizePx.y * 0.5;
    let amp = max(1.0, in.sizePx.y * 0.32);
    let wave = mid + sin(in.localPx.x * (3.14159265 / (2.5 * dpr))) * amp;
    let dist = abs(in.localPx.y - wave);
    alpha = alpha * (1.0 - smoothstep(0.45 * dpr, 1.1 * dpr, dist));
  } else if (rtype == 5) {
    // Dotted underline
    let stepPx = max(2.0, in.extra * 2.0);
    if (fract(in.localPx.x / (stepPx * 2.0)) > 0.5) { discard; }
  } else if (rtype == 6) {
    // Dashed underline
    let stepPx = max(4.0, in.extra * 4.0);
    if (fract(in.localPx.x / (stepPx * 2.0)) > 0.62) { discard; }
  }

  if (alpha <= 0.001) { discard; }
  return vec4<f32>(in.color.rgb * alpha, alpha);
}
`;

const GLYPH_WGSL = /* wgsl */ `
struct Uniforms {
  resolution: vec2<f32>,
  atlasSize: vec2<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var atlasSampler: sampler;
@group(0) @binding(2) var atlasTex: texture_2d<f32>;

struct VertexOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) color: vec4<f32>,
  @location(2) isColor: f32,
  @location(3) halo: f32,
};

@vertex
fn vs_main(
  @builtin(vertex_index) vid: u32,
  @location(0) rectPos: vec2<f32>,
  @location(1) rectSize: vec2<f32>,
  @location(2) uvRect: vec4<f32>,
  @location(3) color: vec4<f32>,
  @location(4) flags: vec2<f32>
) -> VertexOut {
  var corners = array<vec2<f32>, 4>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(1.0, 1.0)
  );
  let unit = corners[vid];
  let px = rectPos + unit * rectSize;
  let clip = vec2<f32>(
    (px.x / u.resolution.x) * 2.0 - 1.0,
    1.0 - (px.y / u.resolution.y) * 2.0
  );
  var out: VertexOut;
  out.pos = vec4<f32>(clip, 0.0, 1.0);
  out.uv = mix(uvRect.xy, uvRect.zw, unit);
  out.color = color;
  out.isColor = flags.x;
  out.halo = flags.y;
  return out;
}

@fragment
fn fs_main(vIn: VertexOut) -> @location(0) vec4<f32> {
  let tex = textureSampleLevel(atlasTex, atlasSampler, vIn.uv, 0.0);
  var fgRgb: vec3<f32>;
  var fgAlpha: f32;
  if (vIn.isColor > 0.5) {
    fgRgb = tex.rgb;
    fgAlpha = tex.a * vIn.color.a;
  } else {
    fgRgb = vIn.color.rgb;
    fgAlpha = tex.a * vIn.color.a;
  }

  if (vIn.halo > 0.5) {
    let px = 1.0 / u.atlasSize;
    let h1 = textureSampleLevel(atlasTex, atlasSampler, vIn.uv + vec2<f32>(px.x, 0.0), 0.0).a;
    let h2 = textureSampleLevel(atlasTex, atlasSampler, vIn.uv + vec2<f32>(-px.x, 0.0), 0.0).a;
    let h3 = textureSampleLevel(atlasTex, atlasSampler, vIn.uv + vec2<f32>(0.0, px.y), 0.0).a;
    let h4 = textureSampleLevel(atlasTex, atlasSampler, vIn.uv + vec2<f32>(0.0, -px.y), 0.0).a;
    let haloAlpha = min(1.0, max(max(h1, h2), max(h3, h4)) * 0.92);
    let outAlpha = fgAlpha + haloAlpha * (1.0 - fgAlpha);
    if (outAlpha <= 0.001) { discard; }
    let haloRgb = vec3<f32>(0.008, 0.016, 0.039);
    let outRgb = fgRgb * fgAlpha + haloRgb * (haloAlpha * (1.0 - fgAlpha));
    return vec4<f32>(outRgb, outAlpha);
  }

  if (fgAlpha <= 0.001) { discard; }
  return vec4<f32>(fgRgb * fgAlpha, fgAlpha);
}
`;

// ============================================================================
// GLSL 300 es Shaders (Single shared offscreen WebGL2 fallback backend)
// ============================================================================

const RECT_GLSL_VS = `#version 300 es
layout(location = 0) in vec2 a_unit;
layout(location = 1) in vec2 a_pos;
layout(location = 2) in vec2 a_size;
layout(location = 3) in vec4 a_color;
layout(location = 4) in vec2 a_meta;

uniform vec2 u_resolution;

out vec4 v_color;
out vec2 v_localPx;
out vec2 v_sizePx;
out float v_rectType;
out float v_extra;

void main() {
  vec2 px = a_pos + a_unit * a_size;
  vec2 clip = vec2((px.x / u_resolution.x) * 2.0 - 1.0, 1.0 - (px.y / u_resolution.y) * 2.0);
  gl_Position = vec4(clip, 0.0, 1.0);
  v_color = a_color;
  v_localPx = a_unit * a_size;
  v_sizePx = a_size;
  v_rectType = a_meta.x;
  v_extra = a_meta.y;
}
`;

const RECT_GLSL_FS = `#version 300 es
precision mediump float;

in vec4 v_color;
in vec2 v_localPx;
in vec2 v_sizePx;
in float v_rectType;
in float v_extra;

out vec4 outColor;

void main() {
  float alpha = v_color.a;
  int rtype = int(v_rectType + 0.5);
  if (rtype == 1) {
    float r = min(v_extra, min(v_sizePx.x, v_sizePx.y) * 0.5);
    vec2 q = abs(v_localPx - v_sizePx * 0.5) - (v_sizePx * 0.5 - vec2(r));
    float dist = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
    alpha *= (1.0 - smoothstep(-0.75, 0.75, dist));
  } else if (rtype == 2) {
    float t = max(1.0, v_extra);
    if (v_localPx.x >= t && v_localPx.x <= v_sizePx.x - t && v_localPx.y >= t && v_localPx.y <= v_sizePx.y - t) discard;
  } else if (rtype == 3) {
    float t = max(1.0, v_extra);
    if (v_localPx.y >= t && v_localPx.y < v_sizePx.y - t) discard;
  } else if (rtype == 4) {
    float dpr = max(1.0, v_extra);
    float mid = v_sizePx.y * 0.5;
    float amp = max(1.0, v_sizePx.y * 0.32);
    float wave = mid + sin(v_localPx.x * (3.14159265 / (2.5 * dpr))) * amp;
    float dist = abs(v_localPx.y - wave);
    alpha *= (1.0 - smoothstep(0.45 * dpr, 1.1 * dpr, dist));
  } else if (rtype == 5) {
    float stepPx = max(2.0, v_extra * 2.0);
    if (fract(v_localPx.x / (stepPx * 2.0)) > 0.5) discard;
  } else if (rtype == 6) {
    float stepPx = max(4.0, v_extra * 4.0);
    if (fract(v_localPx.x / (stepPx * 2.0)) > 0.62) discard;
  }
  if (alpha <= 0.001) discard;
  outColor = vec4(v_color.rgb * alpha, alpha);
}
`;

const GLYPH_GLSL_VS = `#version 300 es
layout(location = 0) in vec2 a_unit;
layout(location = 1) in vec2 a_pos;
layout(location = 2) in vec2 a_size;
layout(location = 3) in vec4 a_uvRect;
layout(location = 4) in vec4 a_color;
layout(location = 5) in vec2 a_flags;

uniform vec2 u_resolution;

out vec2 v_uv;
out vec4 v_color;
out float v_isColor;
out float v_halo;

void main() {
  vec2 px = a_pos + a_unit * a_size;
  vec2 clip = vec2((px.x / u_resolution.x) * 2.0 - 1.0, 1.0 - (px.y / u_resolution.y) * 2.0);
  gl_Position = vec4(clip, 0.0, 1.0);
  v_uv = mix(a_uvRect.xy, a_uvRect.zw, a_unit);
  v_color = a_color;
  v_isColor = a_flags.x;
  v_halo = a_flags.y;
}
`;

const GLYPH_GLSL_FS = `#version 300 es
precision mediump float;

uniform sampler2D u_atlas;
uniform vec2 u_atlasSize;

in vec2 v_uv;
in vec4 v_color;
in float v_isColor;
in float v_halo;

out vec4 outColor;

void main() {
  vec4 tex = texture(u_atlas, v_uv);
  vec3 fgRgb = v_isColor > 0.5 ? tex.rgb : v_color.rgb;
  float fgAlpha = tex.a * v_color.a;

  if (v_halo > 0.5) {
    vec2 px = 1.0 / u_atlasSize;
    float h1 = texture(u_atlas, v_uv + vec2(px.x, 0.0)).a;
    float h2 = texture(u_atlas, v_uv + vec2(-px.x, 0.0)).a;
    float h3 = texture(u_atlas, v_uv + vec2(0.0, px.y)).a;
    float h4 = texture(u_atlas, v_uv + vec2(0.0, -px.y)).a;
    float haloAlpha = min(1.0, max(max(h1, h2), max(h3, h4)) * 0.92);
    float outAlpha = fgAlpha + haloAlpha * (1.0 - fgAlpha);
    if (outAlpha <= 0.001) discard;
    vec3 haloRgb = vec3(0.008, 0.016, 0.039);
    vec3 outRgb = fgRgb * fgAlpha + haloRgb * (haloAlpha * (1.0 - fgAlpha));
    outColor = vec4(outRgb, outAlpha);
    return;
  }

  if (fgAlpha <= 0.001) discard;
  outColor = vec4(fgRgb * fgAlpha, fgAlpha);
}
`;

// ============================================================================
// WebGPU Shared Renderer (self-contained minimal W3C WebGPU types)
// ============================================================================

const GPU_BUFFER_USAGE_COPY_DST = 0x0008;
const GPU_BUFFER_USAGE_VERTEX = 0x0020;
const GPU_BUFFER_USAGE_UNIFORM = 0x0040;
const GPU_TEXTURE_USAGE_COPY_DST = 0x0002;
const GPU_TEXTURE_USAGE_TEXTURE_BINDING = 0x0004;
const GPU_TEXTURE_USAGE_RENDER_ATTACHMENT = 0x0010;

interface WgGpuBuffer {
  readonly size: number;
  destroy(): void;
}
interface WgGpuTextureView {}
interface WgGpuTexture {
  readonly width: number;
  readonly height: number;
  createView(): WgGpuTextureView;
  destroy(): void;
}
interface WgGpuBindGroup {}
interface WgGpuSampler {}
interface WgGpuRenderPipeline {
  getBindGroupLayout(index: number): unknown;
}
interface WgGpuRenderPassEncoder {
  setPipeline(pipeline: WgGpuRenderPipeline): void;
  setBindGroup(index: number, bindGroup: WgGpuBindGroup): void;
  setVertexBuffer(slot: number, buffer: WgGpuBuffer, offset?: number, size?: number): void;
  draw(vertexCount: number, instanceCount?: number, firstVertex?: number, firstInstance?: number): void;
  end(): void;
}
interface WgGpuCommandEncoder {
  beginRenderPass(descriptor: unknown): WgGpuRenderPassEncoder;
  finish(): unknown;
}
interface WgGpuQueue {
  writeBuffer(buffer: WgGpuBuffer, bufferOffset: number, data: ArrayBuffer | ArrayBufferView, dataOffset?: number, size?: number): void;
  copyExternalImageToTexture(source: { source: HTMLCanvasElement; origin?: [number, number] }, destination: { texture: WgGpuTexture; origin?: [number, number] }, copySize: [number, number]): void;
  submit(commands: unknown[]): void;
}
interface WgGpuDevice {
  readonly queue: WgGpuQueue;
  readonly lost: Promise<unknown>;
  destroy?(): void;
  pushErrorScope?(filter: "validation" | "out-of-memory" | "internal"): void;
  popErrorScope?(): Promise<{ message?: string } | null>;
  createShaderModule(descriptor: { code: string }): unknown;
  createRenderPipeline(descriptor: unknown): WgGpuRenderPipeline;
  createBuffer(descriptor: { size: number; usage: number }): WgGpuBuffer;
  createBindGroup(descriptor: unknown): WgGpuBindGroup;
  createSampler(descriptor: unknown): WgGpuSampler;
  createTexture(descriptor: { size: [number, number]; format: string; usage: number }): WgGpuTexture;
  createCommandEncoder(): WgGpuCommandEncoder;
}
interface WgGpuAdapter {
  requestDevice(): Promise<WgGpuDevice>;
}
interface WgGpuNavigator {
  requestAdapter(options?: { powerPreference?: string }): Promise<WgGpuAdapter | null>;
  getPreferredCanvasFormat(): string;
}
interface WgGpuCanvasContext {
  configure(config: { device: WgGpuDevice; format: string; alphaMode: string }): void;
  unconfigure(): void;
  getCurrentTexture(): WgGpuTexture;
}

interface WebGpuSharedRenderer {
  readonly kind: "webgpu";
  renderToCanvas(canvas: HTMLCanvasElement, atlas: GhosttyGlyphAtlas, params: GhosttyRenderParams): void;
  releaseCanvas(canvas: HTMLCanvasElement): void;
  dispose?(): void;
}

async function createWebGpuRenderer(onLost?: () => void): Promise<WebGpuSharedRenderer | null> {
  const gpu = (navigator as unknown as { gpu?: WgGpuNavigator }).gpu;
  if (!gpu) return null;
  let adapter: WgGpuAdapter | null = null;
  try {
    adapter = await gpu.requestAdapter({ powerPreference: "high-performance" });
  } catch {
    return null;
  }
  if (!adapter) return null;
  let device: WgGpuDevice;
  try {
    device = await adapter.requestDevice();
  } catch {
    return null;
  }

  const format = gpu.getPreferredCanvasFormat();
  // Verify WebGPU canvas presentation actually works on this platform before committing to WebGPU.
  try {
    const probeCanvas = document.createElement("canvas");
    probeCanvas.width = 2;
    probeCanvas.height = 2;
    const probeCtx = (probeCanvas.getContext as (id: string) => WgGpuCanvasContext | null)("webgpu");
    if (!probeCtx) return null;
    probeCtx.configure({ device, format, alphaMode: "premultiplied" });
    probeCtx.getCurrentTexture();
    probeCtx.unconfigure();
  } catch {
    return null;
  }

  let deviceLost = false;
  let ready = false;
  void device.lost.then(() => {
    deviceLost = true;
    if (ready) onLost?.();
  });

  const builder = new InstanceBufferBuilder();
  const contexts = new WeakMap<HTMLCanvasElement, WgGpuCanvasContext>();

  device.pushErrorScope?.("validation");

  const rectModule = device.createShaderModule({ code: RECT_WGSL });
  const glyphModule = device.createShaderModule({ code: GLYPH_WGSL });

  const premulBlend = {
    color: { srcFactor: "one", dstFactor: "one-minus-src-alpha", operation: "add" },
    alpha: { srcFactor: "one", dstFactor: "one-minus-src-alpha", operation: "add" },
  };

  const rectPipeline = device.createRenderPipeline({
    layout: "auto",
    vertex: {
      module: rectModule,
      entryPoint: "vs_main",
      buffers: [{
        arrayStride: RECT_FLOATS * 4,
        stepMode: "instance",
        attributes: [
          { shaderLocation: 0, offset: 0, format: "float32x2" },
          { shaderLocation: 1, offset: 8, format: "float32x2" },
          { shaderLocation: 2, offset: 16, format: "float32x4" },
          { shaderLocation: 3, offset: 32, format: "float32x2" },
        ],
      }],
    },
    fragment: {
      module: rectModule,
      entryPoint: "fs_main",
      targets: [{ format, blend: premulBlend }],
    },
    primitive: { topology: "triangle-strip" },
  });

  const glyphPipeline = device.createRenderPipeline({
    layout: "auto",
    vertex: {
      module: glyphModule,
      entryPoint: "vs_main",
      buffers: [{
        arrayStride: GLYPH_FLOATS * 4,
        stepMode: "instance",
        attributes: [
          { shaderLocation: 0, offset: 0, format: "float32x2" },
          { shaderLocation: 1, offset: 8, format: "float32x2" },
          { shaderLocation: 2, offset: 16, format: "float32x4" },
          { shaderLocation: 3, offset: 32, format: "float32x4" },
          { shaderLocation: 4, offset: 48, format: "float32x2" },
        ],
      }],
    },
    fragment: {
      module: glyphModule,
      entryPoint: "fs_main",
      targets: [{ format, blend: premulBlend }],
    },
    primitive: { topology: "triangle-strip" },
  });

  const rectUniformBuf = device.createBuffer({
    size: 16,
    usage: GPU_BUFFER_USAGE_UNIFORM | GPU_BUFFER_USAGE_COPY_DST,
  });
  const glyphUniformBuf = device.createBuffer({
    size: 16,
    usage: GPU_BUFFER_USAGE_UNIFORM | GPU_BUFFER_USAGE_COPY_DST,
  });

  const rectBindGroup = device.createBindGroup({
    layout: rectPipeline.getBindGroupLayout(0),
    entries: [{ binding: 0, resource: { buffer: rectUniformBuf } }],
  });

  if (device.popErrorScope) {
    const validationError = await device.popErrorScope();
    if (validationError) {
      console.warn("Ghostty WebGPU pipeline validation failed, falling back to WebGL2:", validationError.message);
      device.destroy?.();
      return null;
    }
  }
  if (deviceLost) {
    device.destroy?.();
    return null;
  }

  const sampler: WgGpuSampler = device.createSampler({ magFilter: "linear", minFilter: "linear" });

  let atlasTexture: WgGpuTexture | null = null;
  let glyphBindGroup: WgGpuBindGroup | null = null;
  let uploadedAtlas: GhosttyGlyphAtlas | null = null;
  let uploadedVersion = -1;
  let uploadedGen = -1;

  let rectInstanceBuf = device.createBuffer({
    size: 4096 * RECT_FLOATS * 4,
    usage: GPU_BUFFER_USAGE_VERTEX | GPU_BUFFER_USAGE_COPY_DST,
  });
  let glyphInstanceBuf = device.createBuffer({
    size: 4096 * GLYPH_FLOATS * 4,
    usage: GPU_BUFFER_USAGE_VERTEX | GPU_BUFFER_USAGE_COPY_DST,
  });

  const ensureAtlasUploaded = (atlas: GhosttyGlyphAtlas): void => {
    if (!atlasTexture || atlasTexture.width !== atlas.width || atlasTexture.height !== atlas.height) {
      atlasTexture?.destroy();
      atlasTexture = device.createTexture({
        size: [atlas.width, atlas.height],
        format: "rgba8unorm",
        usage: GPU_TEXTURE_USAGE_TEXTURE_BINDING | GPU_TEXTURE_USAGE_COPY_DST | GPU_TEXTURE_USAGE_RENDER_ATTACHMENT,
      });
      glyphBindGroup = device.createBindGroup({
        layout: glyphPipeline.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: { buffer: glyphUniformBuf } },
          { binding: 1, resource: sampler },
          { binding: 2, resource: atlasTexture.createView() },
        ],
      });
      uploadedAtlas = null;
    }
    if (uploadedAtlas !== atlas || uploadedGen !== atlas.generation) {
      device.queue.copyExternalImageToTexture(
        { source: atlas.canvas },
        { texture: atlasTexture },
        [atlas.width, atlas.height]
      );
      atlas.consumeDirtyBand();
      uploadedAtlas = atlas;
      uploadedVersion = atlas.version;
      uploadedGen = atlas.generation;
    } else if (uploadedVersion !== atlas.version) {
      const band = atlas.consumeDirtyBand();
      if (band) {
        device.queue.copyExternalImageToTexture(
          { source: atlas.canvas, origin: [0, band.y] },
          { texture: atlasTexture, origin: [0, band.y] },
          [atlas.width, band.height]
        );
      }
      uploadedAtlas = atlas;
      uploadedVersion = atlas.version;
      uploadedGen = atlas.generation;
    }
  };

  const ensureBuffer = (existing: WgGpuBuffer, bytes: number): WgGpuBuffer => {
    if (existing.size >= bytes) return existing;
    existing.destroy();
    return device.createBuffer({
      size: Math.max(bytes, existing.size * 2),
      usage: GPU_BUFFER_USAGE_VERTEX | GPU_BUFFER_USAGE_COPY_DST,
    });
  };

  ready = true;
  return {
    kind: "webgpu",
    dispose() {
      ready = false;
      deviceLost = true;
      device.destroy?.();
    },
    renderToCanvas(canvas, atlas, params) {
      if (deviceLost || canvas.width <= 0 || canvas.height <= 0) return;
      let context = contexts.get(canvas);
      if (!context) {
        const ctx = (canvas.getContext as (id: string) => WgGpuCanvasContext | null)("webgpu");
        if (!ctx) return;
        ctx.configure({ device, format, alphaMode: "premultiplied" });
        contexts.set(canvas, ctx);
        context = ctx;
      }

      buildFrameInstances(builder, atlas, params, canvas.width, canvas.height);
      ensureAtlasUploaded(atlas);

      const rectBytes = builder.rectCount * RECT_FLOATS * 4;
      const glyphBytes = builder.glyphCount * GLYPH_FLOATS * 4;
      if (rectBytes > 0) {
        rectInstanceBuf = ensureBuffer(rectInstanceBuf, rectBytes);
        device.queue.writeBuffer(rectInstanceBuf, 0, builder.rectData.buffer, 0, rectBytes);
      }
      if (glyphBytes > 0) {
        glyphInstanceBuf = ensureBuffer(glyphInstanceBuf, glyphBytes);
        device.queue.writeBuffer(glyphInstanceBuf, 0, builder.glyphData.buffer, 0, glyphBytes);
      }

      device.queue.writeBuffer(rectUniformBuf, 0, new Float32Array([canvas.width, canvas.height, 0, 0]));
      device.queue.writeBuffer(glyphUniformBuf, 0, new Float32Array([canvas.width, canvas.height, atlas.width, atlas.height]));

      let view: WgGpuTextureView;
      try {
        view = context.getCurrentTexture().createView();
      } catch {
        context.configure({ device, format, alphaMode: "premultiplied" });
        view = context.getCurrentTexture().createView();
      }

      const encoder = device.createCommandEncoder();
      const pass = encoder.beginRenderPass({
        colorAttachments: [{
          view,
          clearValue: { r: 0, g: 0, b: 0, a: 0 },
          loadOp: "clear",
          storeOp: "store",
        }],
      });

      if (builder.rectCount > 0) {
        pass.setPipeline(rectPipeline);
        pass.setBindGroup(0, rectBindGroup);
        pass.setVertexBuffer(0, rectInstanceBuf, 0, rectBytes);
        pass.draw(4, builder.rectCount, 0, 0);
      }

      if (builder.glyphCount > 0 && glyphBindGroup) {
        pass.setPipeline(glyphPipeline);
        pass.setBindGroup(0, glyphBindGroup);
        pass.setVertexBuffer(0, glyphInstanceBuf, 0, glyphBytes);
        pass.draw(4, builder.glyphCount, 0, 0);
      }

      pass.end();
      device.queue.submit([encoder.finish()]);
    },
    releaseCanvas(canvas) {
      const ctx = contexts.get(canvas);
      if (ctx) {
        try { ctx.unconfigure(); } catch { /* ignore */ }
        contexts.delete(canvas);
      }
    },
  };
}

// ============================================================================
// Single Shared Offscreen WebGL2 Fallback Renderer (Zero 16-context limit!)
// ============================================================================

interface WebGl2SharedRenderer {
  readonly kind: "webgl2";
  renderToCanvas(canvas: HTMLCanvasElement, atlas: GhosttyGlyphAtlas, params: GhosttyRenderParams): void;
  releaseCanvas(canvas: HTMLCanvasElement): void;
}

function compileShader(gl: WebGL2RenderingContext, type: number, source: string): WebGLShader {
  const shader = gl.createShader(type);
  if (!shader) throw new Error("Could not create WebGL2 shader.");
  gl.shaderSource(shader, source);
  gl.compileShader(shader);
  if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
    const log = gl.getShaderInfoLog(shader) ?? "unknown error";
    gl.deleteShader(shader);
    throw new Error(`WebGL2 shader compile failed: ${log}`);
  }
  return shader;
}

function createProgram(gl: WebGL2RenderingContext, vsSource: string, fsSource: string): WebGLProgram {
  const vs = compileShader(gl, gl.VERTEX_SHADER, vsSource);
  const fs = compileShader(gl, gl.FRAGMENT_SHADER, fsSource);
  const program = gl.createProgram();
  if (!program) throw new Error("Could not create WebGL2 program.");
  gl.attachShader(program, vs);
  gl.attachShader(program, fs);
  gl.linkProgram(program);
  gl.deleteShader(vs);
  gl.deleteShader(fs);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
    const log = gl.getProgramInfoLog(program) ?? "unknown error";
    gl.deleteProgram(program);
    throw new Error(`WebGL2 program link failed: ${log}`);
  }
  return program;
}

function createWebGl2Renderer(onRestored?: () => void): WebGl2SharedRenderer {
  const offscreen = document.createElement("canvas");
  offscreen.width = 1;
  offscreen.height = 1;
  offscreen.addEventListener("webglcontextlost", (e) => {
    e.preventDefault();
  });
  offscreen.addEventListener("webglcontextrestored", () => {
    onRestored?.();
  });
  const gl = offscreen.getContext("webgl2", {
    alpha: true,
    antialias: false,
    depth: false,
    stencil: false,
    premultipliedAlpha: true,
    preserveDrawingBuffer: false,
    powerPreference: "high-performance",
  });
  if (!gl) throw new Error("WebGL2 unavailable for Ghostty terminal renderer.");

  const builder = new InstanceBufferBuilder();
  const rectProgram = createProgram(gl, RECT_GLSL_VS, RECT_GLSL_FS);
  const glyphProgram = createProgram(gl, GLYPH_GLSL_VS, GLYPH_GLSL_FS);

  const uRectRes = gl.getUniformLocation(rectProgram, "u_resolution");
  const uGlyphRes = gl.getUniformLocation(glyphProgram, "u_resolution");
  const uGlyphAtlas = gl.getUniformLocation(glyphProgram, "u_atlas");
  const uGlyphAtlasSize = gl.getUniformLocation(glyphProgram, "u_atlasSize");

  const unitQuadBuf = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, unitQuadBuf);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW);

  // Rect VAO
  const rectVao = gl.createVertexArray();
  const rectBuf = gl.createBuffer();
  gl.bindVertexArray(rectVao);
  gl.bindBuffer(gl.ARRAY_BUFFER, unitQuadBuf);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  gl.bindBuffer(gl.ARRAY_BUFFER, rectBuf);
  const rectStride = RECT_FLOATS * 4;
  gl.enableVertexAttribArray(1);
  gl.vertexAttribPointer(1, 2, gl.FLOAT, false, rectStride, 0);
  gl.vertexAttribDivisor(1, 1);
  gl.enableVertexAttribArray(2);
  gl.vertexAttribPointer(2, 2, gl.FLOAT, false, rectStride, 8);
  gl.vertexAttribDivisor(2, 1);
  gl.enableVertexAttribArray(3);
  gl.vertexAttribPointer(3, 4, gl.FLOAT, false, rectStride, 16);
  gl.vertexAttribDivisor(3, 1);
  gl.enableVertexAttribArray(4);
  gl.vertexAttribPointer(4, 2, gl.FLOAT, false, rectStride, 32);
  gl.vertexAttribDivisor(4, 1);

  // Glyph VAO
  const glyphVao = gl.createVertexArray();
  const glyphBuf = gl.createBuffer();
  gl.bindVertexArray(glyphVao);
  gl.bindBuffer(gl.ARRAY_BUFFER, unitQuadBuf);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  gl.bindBuffer(gl.ARRAY_BUFFER, glyphBuf);
  const glyphStride = GLYPH_FLOATS * 4;
  gl.enableVertexAttribArray(1);
  gl.vertexAttribPointer(1, 2, gl.FLOAT, false, glyphStride, 0);
  gl.vertexAttribDivisor(1, 1);
  gl.enableVertexAttribArray(2);
  gl.vertexAttribPointer(2, 2, gl.FLOAT, false, glyphStride, 8);
  gl.vertexAttribDivisor(2, 1);
  gl.enableVertexAttribArray(3);
  gl.vertexAttribPointer(3, 4, gl.FLOAT, false, glyphStride, 16);
  gl.vertexAttribDivisor(3, 1);
  gl.enableVertexAttribArray(4);
  gl.vertexAttribPointer(4, 4, gl.FLOAT, false, glyphStride, 32);
  gl.vertexAttribDivisor(4, 1);
  gl.enableVertexAttribArray(5);
  gl.vertexAttribPointer(5, 2, gl.FLOAT, false, glyphStride, 48);
  gl.vertexAttribDivisor(5, 1);
  gl.bindVertexArray(null);

  const atlasTex = gl.createTexture();
  gl.activeTexture(gl.TEXTURE0);
  gl.bindTexture(gl.TEXTURE_2D, atlasTex);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);

  let uploadedAtlas: GhosttyGlyphAtlas | null = null;
  let uploadedVersion = -1;
  let uploadedGen = -1;

  gl.enable(gl.BLEND);
  gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);

  return {
    kind: "webgl2",
    renderToCanvas(canvas, atlas, params) {
      if (gl.isContextLost() || canvas.width <= 0 || canvas.height <= 0) return;

      // Grow the shared offscreen WebGL2 canvas monotonically (high-water mark) so rendering
      // multiple differently-sized cards in the same rAF never reallocates the GPU backbuffer.
      if (offscreen.width < canvas.width || offscreen.height < canvas.height) {
        offscreen.width = Math.max(offscreen.width, canvas.width);
        offscreen.height = Math.max(offscreen.height, canvas.height);
      }

      buildFrameInstances(builder, atlas, params, canvas.width, canvas.height);

      // WebGL's origin is bottom-left while 2D drawImage reads from top-left; anchor the sub-rect
      // at the top-left of the offscreen surface and scissor-clear only the active region.
      const glViewportY = offscreen.height - canvas.height;
      gl.viewport(0, glViewportY, canvas.width, canvas.height);
      gl.enable(gl.SCISSOR_TEST);
      gl.scissor(0, glViewportY, canvas.width, canvas.height);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);

      if (builder.rectCount > 0) {
        gl.useProgram(rectProgram);
        gl.uniform2f(uRectRes, canvas.width, canvas.height);
        gl.bindVertexArray(rectVao);
        gl.bindBuffer(gl.ARRAY_BUFFER, rectBuf);
        gl.bufferData(gl.ARRAY_BUFFER, builder.rectData.subarray(0, builder.rectCount * RECT_FLOATS), gl.STREAM_DRAW);
        gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, builder.rectCount);
      }

      if (builder.glyphCount > 0) {
        if (uploadedAtlas !== atlas || uploadedGen !== atlas.generation) {
          gl.activeTexture(gl.TEXTURE0);
          gl.bindTexture(gl.TEXTURE_2D, atlasTex);
          gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, atlas.canvas);
          atlas.consumeDirtyBand();
          uploadedAtlas = atlas;
          uploadedVersion = atlas.version;
          uploadedGen = atlas.generation;
        } else if (uploadedVersion !== atlas.version) {
          const band = atlas.consumeDirtyBand();
          if (band) {
            gl.activeTexture(gl.TEXTURE0);
            gl.bindTexture(gl.TEXTURE_2D, atlasTex);
            gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, band.y, atlas.width, band.height, gl.RGBA, gl.UNSIGNED_BYTE, atlas.ctx.getImageData(0, band.y, atlas.width, band.height));
          }
          uploadedAtlas = atlas;
          uploadedVersion = atlas.version;
          uploadedGen = atlas.generation;
        }
        gl.useProgram(glyphProgram);
        gl.uniform2f(uGlyphRes, canvas.width, canvas.height);
        gl.uniform2f(uGlyphAtlasSize, atlas.width, atlas.height);
        gl.uniform1i(uGlyphAtlas, 0);
        gl.bindVertexArray(glyphVao);
        gl.bindBuffer(gl.ARRAY_BUFFER, glyphBuf);
        gl.bufferData(gl.ARRAY_BUFFER, builder.glyphData.subarray(0, builder.glyphCount * GLYPH_FLOATS), gl.STREAM_DRAW);
        gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, builder.glyphCount);
      }

      gl.bindVertexArray(null);
      gl.disable(gl.SCISSOR_TEST);

      // Blit onto the card's lightweight 2D canvas to keep full DOM layering with skins & ASCII backgrounds
      const dstCtx = canvas.getContext("2d", { alpha: true });
      if (dstCtx) {
        dstCtx.clearRect(0, 0, canvas.width, canvas.height);
        dstCtx.drawImage(offscreen, 0, 0, canvas.width, canvas.height, 0, 0, canvas.width, canvas.height);
      }
    },
    releaseCanvas() {
      // Lightweight 2D target canvases need no explicit GPU teardown.
    },
  };
}

// ============================================================================
// Shared Hub Singleton (Atlas pool + WebGPU/WebGL2 backend)
// ============================================================================

export interface GhosttyGpuHub {
  readonly backendKind: GhosttyGpuBackendKind;
  acquireAtlas(metrics: GhosttyCellMetrics): GhosttyGlyphAtlas;
  render(canvas: HTMLCanvasElement, atlas: GhosttyGlyphAtlas, params: GhosttyRenderParams): void;
  releaseCanvas(canvas: HTMLCanvasElement): void;
  onBackendRestored(listener: () => void): () => void;
}

let sharedHubPromise: Promise<GhosttyGpuHub> | null = null;

if (import.meta.hot) {
  import.meta.hot.dispose(() => {
    sharedHubPromise = null;
  });
}

export interface GhosttyGpuBackend {
  readonly kind: GhosttyGpuBackendKind;
  renderToCanvas(canvas: HTMLCanvasElement, atlas: GhosttyGlyphAtlas, params: GhosttyRenderParams): void;
  releaseCanvas(canvas: HTMLCanvasElement): void;
  dispose?(): void;
}

export interface GhosttyGpuHubDeps {
  isLinux?: boolean;
  createWebGpu?: (onLost: () => void) => Promise<GhosttyGpuBackend | null>;
  createWebGl2?: (onRestored: () => void) => GhosttyGpuBackend;
  scheduleRetry?: (fn: () => void, delayMs: number) => void;
  baseRetryDelayMs?: number;
}

const GPU_RECOVERY_MAX_RETRY_DELAY_MS = 5000;

export async function createGhosttyGpuHub(deps: GhosttyGpuHubDeps = {}): Promise<GhosttyGpuHub> {
  // Chromium/Electron 43 Dawn WebGPU on Linux Wayland conflicts with Vulkan
  // (lvp_icd.json / wayland_surface_factory) and can SIGSEGV the renderer (exitCode=139).
  // Use the single shared offscreen WebGL2 renderer directly on Linux; keep WebGPU primary on macOS/Windows.
  const isLinux = deps.isLinux ?? (
    (typeof window !== "undefined" && window.canvasTTY?.window?.platform === "linux")
    || (typeof navigator !== "undefined" && /\bLinux\b/i.test(navigator.userAgent))
  );
  const createWebGpu = deps.createWebGpu ?? ((onLost: () => void) => createWebGpuRenderer(onLost));
  const createWebGl2 = deps.createWebGl2 ?? ((onRestored: () => void) => createWebGl2Renderer(onRestored));
  const scheduleRetry = deps.scheduleRetry ?? ((fn: () => void, delayMs: number) => {
    setTimeout(fn, delayMs);
  });
  const baseRetryDelayMs = deps.baseRetryDelayMs ?? 150;

  const restoreListeners = new Set<() => void>();
  let backend: GhosttyGpuBackend | null = null;
  let initialized = false;
  let recovering = false;
  let pendingTryWebGpu: boolean | null = null;
  let retryScheduled = false;
  let retryAttempt = 0;

  function notifyRestored(): void {
    for (const listener of restoreListeners) {
      listener();
    }
  }

  function onGlRestored(): void {
    requestRecover(false);
  }

  function requestRecover(tryWebGpu: boolean): void {
    pendingTryWebGpu = pendingTryWebGpu === null ? tryWebGpu : (pendingTryWebGpu && tryWebGpu);
    if (!initialized || recovering || retryScheduled) return;
    void runRecoveryLoop();
  }

  async function runRecoveryLoop(): Promise<void> {
    if (recovering) return;
    recovering = true;
    try {
      while (pendingTryWebGpu !== null) {
        const tryWebGpu = pendingTryWebGpu;
        pendingTryWebGpu = null;
        let next: GhosttyGpuBackend;
        try {
          if (tryWebGpu && !isLinux) {
            let webgpu: GhosttyGpuBackend | null = null;
            try {
              webgpu = await createWebGpu(() => {
                requestRecover(false);
              });
            } catch (gpuErr) {
              console.warn("Ghostty WebGPU recovery failed, falling back to WebGL2:", gpuErr);
            }
            next = webgpu ?? createWebGl2(onGlRestored);
          } else {
            next = createWebGl2(onGlRestored);
          }
        } catch (err) {
          console.warn("Ghostty GPU recovery failed, scheduling retry:", err);
          retryAttempt += 1;
          // Retry WebGL2 first; if WebGL2 keeps failing on macOS/Windows, reconsider WebGPU on later backoff attempts.
          pendingTryWebGpu = !isLinux && retryAttempt >= 2;
          const delayMs = Math.min(
            GPU_RECOVERY_MAX_RETRY_DELAY_MS,
            baseRetryDelayMs * (2 ** Math.min(retryAttempt - 1, 5))
          );
          if (!retryScheduled) {
            retryScheduled = true;
            scheduleRetry(() => {
              retryScheduled = false;
              if (pendingTryWebGpu !== null) {
                void runRecoveryLoop();
              }
            }, delayMs);
          }
          return;
        }
        // If another loss arrived while creating `next`, release it and retry instead of installing a lost backend.
        if (pendingTryWebGpu !== null) {
          next.dispose?.();
          continue;
        }
        retryAttempt = 0;
        backend = next;
        notifyRestored();
      }
    } finally {
      recovering = false;
      if (initialized && pendingTryWebGpu !== null && !retryScheduled) {
        void runRecoveryLoop();
      }
    }
  }

  let gpuRenderer: GhosttyGpuBackend | null = null;
  if (!isLinux) {
    try {
      gpuRenderer = await createWebGpu(() => {
        requestRecover(true);
      });
    } catch (gpuErr) {
      console.warn("Ghostty WebGPU init failed, falling back to WebGL2:", gpuErr);
    }
  }
  backend = gpuRenderer ?? createWebGl2(onGlRestored);
  initialized = true;
  if (pendingTryWebGpu !== null) {
    await runRecoveryLoop();
  }
  const atlases: GhosttyGlyphAtlas[] = [];

  return {
    get backendKind(): GhosttyGpuBackendKind {
      return backend!.kind;
    },
    acquireAtlas(metrics: GhosttyCellMetrics): GhosttyGlyphAtlas {
      const existing = atlases.find((a) => a.matches(metrics));
      if (existing) return existing;
      if (atlases.length >= 6) {
        atlases.shift();
      }
      const created = new GhosttyGlyphAtlas(metrics);
      atlases.push(created);
      return created;
    },
    render(canvas: HTMLCanvasElement, atlas: GhosttyGlyphAtlas, params: GhosttyRenderParams): void {
      backend!.renderToCanvas(canvas, atlas, params);
    },
    releaseCanvas(canvas: HTMLCanvasElement): void {
      backend!.releaseCanvas(canvas);
    },
    onBackendRestored(listener: () => void): () => void {
      restoreListeners.add(listener);
      return () => {
        restoreListeners.delete(listener);
      };
    },
  };
}

export function getGhosttyGpuHub(): Promise<GhosttyGpuHub> {
  if (!sharedHubPromise) {
    sharedHubPromise = createGhosttyGpuHub().catch((error) => {
      sharedHubPromise = null;
      throw error;
    });
  }
  return sharedHubPromise;
}
