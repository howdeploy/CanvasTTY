import type { NativeImage } from "electron";
import type { BrowserViewportClipBounds } from "../../../shared/contracts.ts";

const SAMPLE_EDGE = 128;
const BLOCK = 4;

export interface SnapshotRegion {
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

// A flat tint changes many pixels in the same direction. Count motion only
// where the changed pixels also differ in how their RGB values moved.
function movingArea(previous: SnapshotSample, next: SnapshotSample, elapsed: number): number {
  const { width, pixels, visible } = next;
  if (width !== previous.width || pixels.length !== previous.pixels.length) return 0;
  const height = visible.length / width;
  const stride = Math.ceil(width / BLOCK) + 2;
  const motion = new Uint8Array(stride * (Math.ceil(height / BLOCK) + 2));
  // Allow smaller differences between closely spaced captures.
  const threshold = Math.min(12, Math.max(2, elapsed * 0.06));
  let compared = 0;
  for (let y = 0; y < height; y += BLOCK) {
    for (let x = 0; x < width; x += BLOCK) {
      let count = 0;
      let red = 0;
      let green = 0;
      let blue = 0;
      let squares = 0;
      for (let row = y; row < Math.min(y + BLOCK, height); row++) {
        for (let col = x; col < Math.min(x + BLOCK, width); col++) {
          const i = row * width + col;
          if (!visible[i] || !previous.visible[i]) continue;
          compared++;
          const offset = i * 4;
          const r = pixels[offset] - previous.pixels[offset];
          const g = pixels[offset + 1] - previous.pixels[offset + 1];
          const b = pixels[offset + 2] - previous.pixels[offset + 2];
          if (Math.max(Math.abs(r), Math.abs(g), Math.abs(b)) < threshold) continue;
          count++;
          red += r;
          green += g;
          blue += b;
          squares += r * r + g * g + b * b;
        }
      }
      if (!count) continue;
      const variance = squares / count - (red * red + green * green + blue * blue) / (count * count);
      if (variance >= 1) motion[(y / BLOCK + 1) * stride + x / BLOCK + 1] = count;
    }
  }
  return compared ? connectedArea(motion, stride, compared) : 0;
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
  private previousTarget = 1;
  private previous?: SnapshotSample;
  private observedAt = 0;

  constructor(maximum: number) {
    this.maximum = maximum;
    this.rate = maximum;
  }

  get fps(): number {
    return this.probing ? Math.min(this.maximum, Math.max(10, this.rate)) : this.rate;
  }

  probe(): void {
    this.probing = true;
  }

  observe(sample: SnapshotSample, now: number): void {
    const previous = this.previous;
    const elapsed = Math.max(1, now - this.observedAt);
    this.previous = sample;
    this.observedAt = now;
    if (!previous) return;

    // A compact animation covering about 7% of the page merits roughly 15 FPS.
    const area = movingArea(previous, sample, elapsed);
    const requested = Math.min(this.maximum, 1 + 60 * Math.sqrt(area));
    // Confirm increases across two intervals so a scene cut costs at most one extra probe.
    const target = Math.min(requested, Math.max(this.rate, this.previousTarget));
    this.probing = requested > target;
    this.previousTarget = requested;
    const timeConstant = target > this.rate ? 70 : 220;
    this.rate = target + (this.rate - target) * Math.exp(-elapsed / timeConstant);
    if (Math.abs(this.rate - target) < 0.25) this.rate = target;
  }
}
