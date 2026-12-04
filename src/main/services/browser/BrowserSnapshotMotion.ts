import type { NativeImage } from "electron";
import type { BrowserViewportClipBounds } from "../../../shared/contracts.ts";

const SAMPLE_EDGE = 128;
const BLOCK = 4;

export interface SnapshotRegion {
  displayScale: number;
  viewport: BrowserViewportClipBounds;
  visible: BrowserViewportClipBounds;
  covered: readonly BrowserViewportClipBounds[];
}

export interface SnapshotSample {
  width: number;
  pixels: Buffer;
  visible: Uint8Array;
}

export function sampleSnapshot(image: NativeImage, region: SnapshotRegion): SnapshotSample | null {
  const { viewport, visible, covered } = region;
  const scale = SAMPLE_EDGE / Math.max(viewport.width, viewport.height);
  const width = Math.max(1, Math.round(viewport.width * scale));
  const height = Math.max(1, Math.round(viewport.height * scale));
  const pixels = image.resize({ width, height, quality: "good" }).toBitmap({ scaleFactor: 1 });
  if (pixels.length !== width * height * 4) return null;
  const mask = new Uint8Array(width * height);
  const paint = (rect: BrowserViewportClipBounds, value: number): void => {
    const edge = (position: number, origin: number, factor: number, limit: number): number =>
      Math.max(0, Math.min(limit, Math.ceil((position - origin) * factor - 0.5)));
    const left = edge(rect.x, viewport.x, width / viewport.width, width);
    const right = edge(rect.x + rect.width, viewport.x, width / viewport.width, width);
    const top = edge(rect.y, viewport.y, height / viewport.height, height);
    const bottom = edge(rect.y + rect.height, viewport.y, height / viewport.height, height);
    for (let y = top; y < bottom; y++) mask.fill(value, y * width + left, y * width + right);
  };
  paint(visible, 1);
  for (const rect of covered) paint(rect, 0);
  return { width, pixels, visible: mask };
}

interface Tint {
  red: number;
  green: number;
  blue: number;
}

// A switch back to the previous color nearly cancels the entire RGB delta.
// A fade can reverse direction while still passing through intermediate colors.
function cancelsTint(previous: Tint, next: Tint): boolean {
  const residual = Math.hypot(previous.red + next.red, previous.green + next.green, previous.blue + next.blue);
  return residual <= 0.05 * Math.hypot(previous.red, previous.green, previous.blue);
}

function measureMotion(previous: SnapshotSample, next: SnapshotSample, elapsed: number) {
  const { width, pixels, visible } = next;
  if (width !== previous.width || pixels.length !== previous.pixels.length) return;
  const height = visible.length / width;
  const stride = Math.ceil(width / BLOCK) + 2;
  const motion = new Uint8Array(stride * (Math.ceil(height / BLOCK) + 2));
  // Allow smaller differences between closely spaced captures.
  const threshold = Math.min(12, Math.max(2, elapsed * 0.06));
  let compared = 0;
  let activePixels = 0;
  let tinted = 0;
  const tint: Tint = { red: 0, green: 0, blue: 0 };
  for (let y = 0; y < height; y += BLOCK) {
    for (let x = 0; x < width; x += BLOCK) {
      let count = 0;
      let red = 0;
      let green = 0;
      let blue = 0;
      let squares = 0;
      let changed = 0;
      let visibleCount = 0;
      for (let row = y; row < Math.min(y + BLOCK, height); row++) {
        for (let col = x; col < Math.min(x + BLOCK, width); col++) {
          const i = row * width + col;
          if (!visible[i] || !previous.visible[i]) continue;
          visibleCount++;
          const offset = i * 4;
          const r = pixels[offset] - previous.pixels[offset];
          const g = pixels[offset + 1] - previous.pixels[offset + 1];
          const b = pixels[offset + 2] - previous.pixels[offset + 2];
          const delta = Math.max(Math.abs(r), Math.abs(g), Math.abs(b));
          if (!delta) continue;
          if (delta >= threshold) changed++;
          count++;
          red += r;
          green += g;
          blue += b;
          squares += r * r + g * g + b * b;
        }
      }
      compared += visibleCount;
      if (!count) continue;
      const variance = squares / count - (red * red + green * green + blue * blue) / (count * count);
      if (variance >= 1 && changed) {
        motion[(y / BLOCK + 1) * stride + x / BLOCK + 1] = changed;
        // Thin moving strokes occupy more space than their changed pixels alone.
        activePixels += Math.min(visibleCount, changed * 2);
      } else if (variance < 1) {
        tinted += count;
        tint.red += red;
        tint.green += green;
        tint.blue += blue;
      }
    }
  }
  if (!compared) return;
  const compact = 60 * Math.sqrt(connectedArea(motion, stride, compared));
  const scattered = 23 * Math.sqrt(Math.max(0, activePixels / compared - 0.006));
  if (tinted) {
    tint.red /= tinted;
    tint.green /= tinted;
    tint.blue /= tinted;
  }
  // Normalize by elapsed time so sampling faster does not make a fade look slower.
  const speed = Math.hypot(tint.red, tint.green, tint.blue) * 1000 / elapsed;
  const fade = 14 * Math.sqrt(tinted / compared * Math.min(1, speed / 90));
  return { detail: Math.max(compact, scattered), tint, fade };
}

// The zero border keeps the flood fill inside the grid. Combining areas
// quadratically gives a continuous region more weight than scattered icons.
function connectedArea(motion: Uint8Array, stride: number, compared: number): number {
  const neighbors = [-1, 1, -stride, stride];
  const pending: number[] = [];
  let squares = 0;
  for (let start = 0; start < motion.length; start++) {
    if (!motion[start]) continue;
    let area = motion[start];
    motion[start] = 0;
    pending.push(start);
    while (pending.length) {
      const index = pending.pop()!;
      for (const delta of neighbors) {
        const adjacent = index + delta;
        if (!motion[adjacent]) continue;
        area += motion[adjacent];
        motion[adjacent] = 0;
        pending.push(adjacent);
      }
    }
    const share = Math.max(0, area / compared - 0.01);
    squares += share * share;
  }
  return Math.sqrt(squares);
}

export class SnapshotCadence {
  private readonly maximum: number;
  private rate: number;
  private probing = false;
  private idleStep = 0;
  private previousTarget = 1;
  private previousTint?: Tint;
  private readonly drift: Tint = { red: 0, green: 0, blue: 0 };
  private previous?: SnapshotSample;
  private observedAt = 0;
  private changedAt = -Infinity;
  private sourceInterval = 0;
  private lastDemand = 0;
  private consecutiveChanges = 0;

  constructor(maximum: number) {
    this.maximum = maximum;
    this.rate = maximum;
  }

  get fps(): number {
    return this.probing ? Math.min(this.maximum, Math.max(10, this.rate)) : this.rate;
  }

  get intervalMs(): number {
    const fps = this.fps;
    if (fps !== 1) return 1000 / fps;
    // Four shorter checks shift the sample by more than half a second, exposing
    // both halves of a one-second blink. Four longer checks balance the cost.
    return Math.max(1000 / this.maximum, this.idleStep < 4 ? 860 : 1140);
  }

  probe(): void {
    this.probing = true;
  }

  // Repeated frames reveal a slower source. Estimate its period between distinct
  // samples and leave headroom to detect acceleration without polling at the cap.
  private sourceLimitedRate(demand: number, distinct: boolean, now: number, elapsed: number): number {
    const gap = now - this.changedAt;
    this.consecutiveChanges = distinct ? this.consecutiveChanges + 1 : 0;
    if (!distinct) {
      if (this.sourceInterval && gap < Math.min(1000, 1.5 * this.sourceInterval)) return this.previousTarget;
      return 1;
    }
    this.changedAt = now;
    // A larger moving region can replace a slow indicator between two samples.
    // Its first frames must not inherit the indicator's estimated period.
    if (gap > 1200 || gap < this.sourceInterval * 0.45 || demand > this.lastDemand * 1.5 + 1) this.sourceInterval = 0;
    else if (this.sourceInterval) this.sourceInterval += (gap - this.sourceInterval) * 0.35;
    else if (gap > elapsed + 1) this.sourceInterval = gap;
    this.lastDemand = demand;
    const ceiling = this.sourceInterval ? Math.max(2, 1200 / this.sourceInterval) : this.maximum;
    return Math.min(this.maximum, ceiling, 1 + demand);
  }

  // A slow fade can move by just one color level per frame. Accumulate signed
  // changes so sustained movement passes the noise floor while jitter cancels.
  private visibleTint(tint: Tint, elapsed: number): boolean {
    const peak = Math.max(Math.abs(tint.red), Math.abs(tint.green), Math.abs(tint.blue));
    if (peak > 2) {
      this.drift.red = this.drift.green = this.drift.blue = 0;
      return true;
    }
    const retain = Math.exp(-elapsed / 1000);
    this.drift.red = retain * this.drift.red + tint.red;
    this.drift.green = retain * this.drift.green + tint.green;
    this.drift.blue = retain * this.drift.blue + tint.blue;
    return Math.max(Math.abs(this.drift.red), Math.abs(this.drift.green), Math.abs(this.drift.blue)) > 2;
  }

  observe(sample: SnapshotSample, now: number): void {
    const previous = this.previous;
    const elapsed = Math.max(1, now - this.observedAt);
    this.previous = sample;
    this.observedAt = now;
    if (!previous) return;

    const motion = measureMotion(previous, sample, elapsed);
    const fade = motion && this.visibleTint(motion.tint, elapsed) ? motion.fade : 0;
    const distinct = !!motion && (motion.detail > 0 || fade > 0);
    const tint = fade ? motion?.tint : undefined;
    const blink = tint && this.previousTint && cancelsTint(this.previousTint, tint);
    // Keep the last tint across duplicate frames between switches.
    if (!motion || distinct) this.previousTint = tint;
    // Follow slow switches at up to 2 FPS. Rapid alternating flashes can stay idle.
    let colorDemand = fade;
    if (blink) colorDemand = elapsed >= 250 ? Math.min(colorDemand, 1) : 0;
    const demand = Math.max(motion?.detail ?? 0, colorDemand);
    const requested = this.sourceLimitedRate(demand, distinct, now, elapsed);
    // Confirm substantial increases from idle. Tiny changes need no fast probe.
    const confirm = this.previousTarget === 1 && !blink && requested >= 2;
    const target = confirm ? Math.min(this.rate, requested) : requested;
    // If every capture changes, occasionally sample early to escape a stale
    // estimate even when the same region starts animating faster.
    const checkSource = this.sourceInterval > 0 && this.consecutiveChanges >= 4 && 1 + demand > requested;
    if (checkSource) this.consecutiveChanges = 0;
    this.probing = requested > target || checkSource;
    this.previousTarget = requested;
    const timeConstant = target > this.rate ? 70 : 220;
    this.rate = target + (this.rate - target) * Math.exp(-elapsed / timeConstant);
    if (Math.abs(this.rate - target) < 0.25) this.rate = target;
    if (this.fps === 1) this.idleStep = (this.idleStep + 1) % 8;
  }
}
