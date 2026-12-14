export interface GhosttyCellMetrics {
  fontFamily: string;
  fontSize: number;
  lineHeight: number;
  dpr: number;
  /** Physical pixel dimensions of one terminal cell (exact integers). */
  cellWidthPx: number;
  cellHeightPx: number;
  /** Logical CSS pixel dimensions of one terminal cell. */
  cellWidthCss: number;
  cellHeightCss: number;
  /** Baseline offset in physical pixels from top of cell. */
  baselinePx: number;
}

export interface AtlasGlyphEntry {
  /** Normalized UV coordinates in [0, 1]. */
  u0: number;
  v0: number;
  u1: number;
  v1: number;
  /** Physical pixel size of the rasterized glyph quad. */
  widthPx: number;
  heightPx: number;
  /** Offset from cell top-left in physical pixels. */
  offsetX: number;
  offsetY: number;
  /** True when the glyph carries embedded RGB colors (e.g. color emoji). */
  isColor: boolean;
}

let measureCanvas: HTMLCanvasElement | null = null;
let measureCtx: CanvasRenderingContext2D | null = null;

function getMeasureContext(): CanvasRenderingContext2D {
  if (!measureCtx) {
    measureCanvas = document.createElement("canvas");
    measureCanvas.width = 64;
    measureCanvas.height = 64;
    measureCtx = measureCanvas.getContext("2d", { alpha: true });
    if (!measureCtx) throw new Error("2D canvas context unavailable for font measurement.");
  }
  return measureCtx;
}

export function measureGhosttyCellMetrics(
  fontFamily: string,
  fontSize: number,
  lineHeight: number,
  dpr: number
): GhosttyCellMetrics {
  const safeDpr = Math.max(1, Math.min(4, Number.isFinite(dpr) ? dpr : 1));
  const ctx = getMeasureContext();
  const sample = "MMMMMMMMMMMMMMMM";
  ctx.font = `400 ${fontSize}px ${fontFamily}`;
  const metrics = ctx.measureText(sample);
  const rawWidthCss = metrics.width / sample.length;
  const cellWidthPx = Math.max(4, Math.round(rawWidthCss * safeDpr));
  const cellHeightPx = Math.max(8, Math.round(fontSize * lineHeight * safeDpr));

  const ascent = Number.isFinite(metrics.fontBoundingBoxAscent) && metrics.fontBoundingBoxAscent > 0
    ? metrics.fontBoundingBoxAscent
    : fontSize * 0.82;
  const descent = Number.isFinite(metrics.fontBoundingBoxDescent) && metrics.fontBoundingBoxDescent >= 0
    ? metrics.fontBoundingBoxDescent
    : fontSize * 0.22;
  const fontSpanPx = (ascent + descent) * safeDpr;
  const topLeadPx = Math.max(0, (cellHeightPx - fontSpanPx) / 2);
  const baselinePx = Math.round(topLeadPx + ascent * safeDpr);

  return {
    fontFamily,
    fontSize,
    lineHeight,
    dpr: safeDpr,
    cellWidthPx,
    cellHeightPx,
    cellWidthCss: cellWidthPx / safeDpr,
    cellHeightCss: cellHeightPx / safeDpr,
    baselinePx,
  };
}

/**
 * Procedural rasterizer for common box-drawing and block-element glyphs (U+2500..U+259F).
 * Produces crisp, seamless pixel-aligned joins for TUI borders across all platforms and DPIs.
 */
function drawBoxOrBlockGlyph(
  ctx: CanvasRenderingContext2D,
  cp: number,
  x: number,
  y: number,
  w: number,
  h: number,
  dpr: number
): boolean {
  if (cp < 0x2500 || cp > 0x259f) return false;

  const thin = Math.max(1, Math.round(dpr));
  const thick = Math.max(2, Math.round(dpr * 2));
  const cx = Math.floor(w / 2);
  const cy = Math.floor(h / 2);
  const fill = (rx: number, ry: number, rw: number, rh: number): void => {
    ctx.fillRect(x + rx, y + ry, rw, rh);
  };

  ctx.fillStyle = "#ffffff";

  // Block elements U+2580..U+259F
  if (cp >= 0x2580 && cp <= 0x259f) {
    if (cp === 0x2588) { fill(0, 0, w, h); return true; } // FULL BLOCK
    if (cp === 0x2580) { fill(0, 0, w, cy); return true; } // UPPER HALF
    if (cp === 0x2584) { fill(0, cy, w, h - cy); return true; } // LOWER HALF
    if (cp === 0x258c) { fill(0, 0, cx, h); return true; } // LEFT HALF
    if (cp === 0x2590) { fill(cx, 0, w - cx, h); return true; } // RIGHT HALF
    if (cp >= 0x2581 && cp <= 0x2587) {
      const frac = (cp - 0x2580) / 8;
      const bh = Math.max(1, Math.round(h * frac));
      fill(0, h - bh, w, bh);
      return true;
    }
    if (cp >= 0x2589 && cp <= 0x258f) {
      const frac = (0x2590 - cp) / 8;
      const bw = Math.max(1, Math.round(w * frac));
      fill(0, 0, bw, h);
      return true;
    }
    if (cp === 0x2591 || cp === 0x2592 || cp === 0x2593) {
      ctx.globalAlpha = cp === 0x2591 ? 0.25 : cp === 0x2592 ? 0.5 : 0.75;
      fill(0, 0, w, h);
      ctx.globalAlpha = 1;
      return true;
    }
    if (cp === 0x2594) { fill(0, 0, w, Math.max(1, Math.round(h / 8))); return true; }
    if (cp === 0x2595) { const bw = Math.max(1, Math.round(w / 8)); fill(w - bw, 0, bw, h); return true; }
    return false;
  }

  // Box drawing helpers: [left, right, up, down] weights: 0=none, 1=thin, 2=thick
  const boxMap: Record<number, [number, number, number, number]> = {
    0x2500: [1, 1, 0, 0], // ─
    0x2501: [2, 2, 0, 0], // ━
    0x2502: [0, 0, 1, 1], // │
    0x2503: [0, 0, 2, 2], // ┃
    0x250c: [0, 1, 0, 1], // ┌
    0x250f: [0, 2, 0, 2], // ┏
    0x2510: [1, 0, 0, 1], // ┐
    0x2513: [2, 0, 0, 2], // ┓
    0x2514: [0, 1, 1, 0], // └
    0x2517: [0, 2, 2, 0], // ┗
    0x2518: [1, 0, 1, 0], // ┘
    0x251b: [2, 0, 2, 0], // ┛
    0x251c: [0, 1, 1, 1], // ├
    0x2523: [0, 2, 2, 2], // ┣
    0x2524: [1, 0, 1, 1], // ┤
    0x252b: [2, 0, 2, 2], // ┫
    0x252c: [1, 1, 0, 1], // ┬
    0x2533: [2, 2, 0, 2], // ┳
    0x2534: [1, 1, 1, 0], // ┴
    0x253b: [2, 2, 2, 0], // ┻
    0x253c: [1, 1, 1, 1], // ┼
    0x254b: [2, 2, 2, 2], // ╋
    0x2574: [1, 0, 0, 0], // ╴
    0x2575: [0, 0, 1, 0], // ╵
    0x2576: [0, 1, 0, 0], // ╶
    0x2577: [0, 0, 0, 1], // ╷
    0x2578: [2, 0, 0, 0], // ╸
    0x2579: [0, 0, 2, 0], // ╹
    0x257a: [0, 2, 0, 0], // ╺
    0x257b: [0, 0, 0, 2], // ╻
  };

  const arms = boxMap[cp];
  if (arms) {
    const [left, right, up, down] = arms;
    const lw = left === 2 ? thick : thin;
    const rw = right === 2 ? thick : thin;
    const uw = up === 2 ? thick : thin;
    const dw = down === 2 ? thick : thin;
    const maxV = Math.max(up ? uw : 0, down ? dw : 0, left || right ? thin : 0);
    const maxH = Math.max(left ? lw : 0, right ? rw : 0, up || down ? thin : 0);
    const vx = cx - Math.floor(maxV / 2);
    const hy = cy - Math.floor(maxH / 2);
    if (left) fill(0, hy, vx + maxV, lw);
    if (right) fill(vx, hy, w - vx, rw);
    if (up) fill(vx, 0, uw, hy + maxH);
    if (down) fill(vx, hy, dw, h - hy);
    return true;
  }

  // Rounded corners ╭ ╮ ╯ ╰
  if (cp >= 0x256d && cp <= 0x2570) {
    ctx.strokeStyle = "#ffffff";
    ctx.lineWidth = thin;
    ctx.lineCap = "butt";
    const r = Math.min(cx, cy);
    const ox = x + cx + (thin % 2 === 1 ? 0.5 : 0);
    const oy = y + cy + (thin % 2 === 1 ? 0.5 : 0);
    ctx.beginPath();
    if (cp === 0x256d) { // ╭
      ctx.moveTo(x + w, oy);
      ctx.lineTo(ox + r, oy);
      ctx.arcTo(ox, oy, ox, oy + r, r);
      ctx.lineTo(ox, y + h);
    } else if (cp === 0x256e) { // ╮
      ctx.moveTo(x, oy);
      ctx.lineTo(ox - r, oy);
      ctx.arcTo(ox, oy, ox, oy + r, r);
      ctx.lineTo(ox, y + h);
    } else if (cp === 0x256f) { // ╯
      ctx.moveTo(x, oy);
      ctx.lineTo(ox - r, oy);
      ctx.arcTo(ox, oy, ox, oy - r, r);
      ctx.lineTo(ox, y);
    } else { // ╰
      ctx.moveTo(x + w, oy);
      ctx.lineTo(ox + r, oy);
      ctx.arcTo(ox, oy, ox, oy - r, r);
      ctx.lineTo(ox, y);
    }
    ctx.stroke();
    return true;
  }

  return false;
}

const ATLAS_SIZE = 2048;
const GLYPH_PAD = 2;

/**
 * Single-page DPR-aware glyph texture atlas.
 * Avoids multi-page merge/index-desync bugs completely: when full, cleanly clears and
 * increments `generation` so the GPU renderer re-uploads and redraws every active card.
 */
export class GhosttyGlyphAtlas {
  readonly canvas: HTMLCanvasElement;
  readonly ctx: CanvasRenderingContext2D;
  readonly scratch: HTMLCanvasElement;
  readonly scratchCtx: CanvasRenderingContext2D;

  private metrics: GhosttyCellMetrics;
  private readonly cache = new Map<string, AtlasGlyphEntry>();
  private cursorX = GLYPH_PAD;
  private cursorY = GLYPH_PAD;
  private rowHeight = 0;
  private dirtyMinY = 0;
  private dirtyMaxY = ATLAS_SIZE;

  version = 1;
  generation = 1;

  constructor(metrics: GhosttyCellMetrics) {
    this.metrics = metrics;
    this.canvas = document.createElement("canvas");
    this.canvas.width = ATLAS_SIZE;
    this.canvas.height = ATLAS_SIZE;
    const ctx = this.canvas.getContext("2d", { alpha: true });
    if (!ctx) throw new Error("Failed to create 2D glyph atlas context.");
    this.ctx = ctx;

    this.scratch = document.createElement("canvas");
    this.scratch.width = 256;
    this.scratch.height = 128;
    const sctx = this.scratch.getContext("2d", { alpha: true, willReadFrequently: true });
    if (!sctx) throw new Error("Failed to create 2D glyph scratch context.");
    this.scratchCtx = sctx;
  }

  get currentMetrics(): GhosttyCellMetrics {
    return this.metrics;
  }

  get width(): number {
    return this.canvas.width;
  }

  get height(): number {
    return this.canvas.height;
  }

  matches(metrics: GhosttyCellMetrics): boolean {
    return this.metrics.fontFamily === metrics.fontFamily
      && this.metrics.fontSize === metrics.fontSize
      && this.metrics.lineHeight === metrics.lineHeight
      && this.metrics.cellWidthPx === metrics.cellWidthPx
      && this.metrics.cellHeightPx === metrics.cellHeightPx
      && this.metrics.dpr === metrics.dpr;
  }

  reset(metrics: GhosttyCellMetrics): void {
    this.metrics = metrics;
    this.cache.clear();
    this.ctx.clearRect(0, 0, this.canvas.width, this.canvas.height);
    this.cursorX = GLYPH_PAD;
    this.cursorY = GLYPH_PAD;
    this.rowHeight = 0;
    this.dirtyMinY = 0;
    this.dirtyMaxY = this.canvas.height;
    this.generation += 1;
    this.version += 1;
  }

  getGlyph(text: string, codepoint: number, bold: boolean, italic: boolean, wide: boolean): AtlasGlyphEntry | null {
    if (!text || text === " ") return null;
    const key = `${bold ? "1" : "0"}${italic ? "1" : "0"}${wide ? "2" : "1"}:${text}`;
    const existing = this.cache.get(key);
    if (existing) return existing;

    const entry = this.rasterize(text, codepoint, bold, italic, wide);
    if (entry) {
      this.cache.set(key, entry);
      this.version += 1;
    }
    return entry;
  }

  private rasterize(
    text: string,
    codepoint: number,
    bold: boolean,
    italic: boolean,
    wide: boolean
  ): AtlasGlyphEntry | null {
    const m = this.metrics;
    const cellSpan = wide ? 2 : 1;
    const cellW = m.cellWidthPx * cellSpan;
    const cellH = m.cellHeightPx;

    // Extra horizontal padding for italic overhang / wide emoji
    const padX = Math.max(2, Math.ceil(m.cellWidthPx * 0.35));
    const padY = Math.max(2, Math.ceil(m.cellHeightPx * 0.15));
    const boxW = Math.min(250, cellW + padX * 2);
    const boxH = Math.min(124, cellH + padY * 2);

    if (this.scratch.width < boxW || this.scratch.height < boxH) {
      this.scratch.width = Math.max(this.scratch.width, boxW);
      this.scratch.height = Math.max(this.scratch.height, boxH);
    }

    const sctx = this.scratchCtx;
    sctx.clearRect(0, 0, boxW, boxH);

    // Try crisp procedural box/block geometry first
    const drewBox = !italic && text.length === 1 && drawBoxOrBlockGlyph(sctx, codepoint, padX, padY, cellW, cellH, m.dpr);
    let isColor = false;

    if (!drewBox) {
      const weight = bold ? "700" : "400";
      const slant = italic ? "italic" : "normal";
      sctx.font = `${slant} ${weight} ${m.fontSize * m.dpr}px ${m.fontFamily}`;
      sctx.fillStyle = "#ffffff";
      sctx.textBaseline = "alphabetic";
      sctx.textAlign = "left";
      sctx.fillText(text, padX, padY + m.baselinePx);

      // Detect embedded color glyphs (color emoji) by inspecting non-white RGB channels
      if (codepoint > 0x2000 || text.length > 1) {
        const img = sctx.getImageData(0, 0, boxW, boxH).data;
        for (let i = 0; i < img.length; i += 4) {
          if (img[i + 3] > 24) {
            const r = img[i];
            const g = img[i + 1];
            const b = img[i + 2];
            if (Math.abs(r - g) > 16 || Math.abs(r - b) > 16 || Math.abs(g - b) > 16) {
              isColor = true;
              break;
            }
          }
        }
      }
    }

    // Allocate slot in atlas (wrap row or reset atlas cleanly if full)
    if (this.cursorX + boxW + GLYPH_PAD > this.canvas.width) {
      this.cursorX = GLYPH_PAD;
      this.cursorY += this.rowHeight + GLYPH_PAD;
      this.rowHeight = 0;
    }
    if (this.cursorY + boxH + GLYPH_PAD > this.canvas.height) {
      // Atlas full: clean reset so every active card refreshes cleanly
      this.reset(this.metrics);
    }

    const dstX = this.cursorX;
    const dstY = this.cursorY;
    this.ctx.clearRect(dstX, dstY, boxW, boxH);
    this.ctx.drawImage(this.scratch, 0, 0, boxW, boxH, dstX, dstY, boxW, boxH);
    this.dirtyMinY = Math.min(this.dirtyMinY, dstY);
    this.dirtyMaxY = Math.max(this.dirtyMaxY, dstY + boxH);

    this.cursorX += boxW + GLYPH_PAD;
    this.rowHeight = Math.max(this.rowHeight, boxH);

    return {
      u0: dstX / this.canvas.width,
      v0: dstY / this.canvas.height,
      u1: (dstX + boxW) / this.canvas.width,
      v1: (dstY + boxH) / this.canvas.height,
      widthPx: boxW,
      heightPx: boxH,
      offsetX: -padX,
      offsetY: -padY,
      isColor,
    };
  }

  consumeDirtyBand(): { y: number; height: number } | null {
    if (this.dirtyMaxY <= this.dirtyMinY) return null;
    const y = Math.max(0, this.dirtyMinY);
    const height = Math.min(this.canvas.height, this.dirtyMaxY) - y;
    this.dirtyMinY = this.canvas.height;
    this.dirtyMaxY = 0;
    return height > 0 ? { y, height } : null;
  }
}
