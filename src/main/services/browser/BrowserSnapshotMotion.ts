import type { NativeImage } from "electron";
import type { BrowserViewportClipBounds } from "../../../shared/contracts.ts";

const SAMPLE_EDGE = 128;
const QUIET_MS = 5_000;

export interface SnapshotRegion {
  viewport: BrowserViewportClipBounds;
  visible: BrowserViewportClipBounds;
  covered: readonly BrowserViewportClipBounds[];
}

export interface SnapshotSample {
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
  return { pixels, visible: mask };
}

export function snapshotMotion(previous: SnapshotSample, next: SnapshotSample): number {
  if (previous.pixels.length !== next.pixels.length) return 0;
  let changed = 0;
  let compared = 0;
  for (let i = 0; i < next.visible.length; i++) {
    if (!next.visible[i] || !previous.visible[i]) continue;
    compared++;
    const offset = i * 4;
    if (Math.max(
      Math.abs(previous.pixels[offset] - next.pixels[offset]),
      Math.abs(previous.pixels[offset + 1] - next.pixels[offset + 1]),
      Math.abs(previous.pixels[offset + 2] - next.pixels[offset + 2])
    ) >= 12) changed++;
  }
  return compared ? changed / compared : 0;
}

export class SnapshotCadence {
  fps: number;
  private readonly maximum: number;
  private previous?: SnapshotSample;
  private lowerSince?: number;
  private increases = 0;

  constructor(maximum: number) {
    this.maximum = maximum;
    this.fps = maximum;
  }

  observe(sample: SnapshotSample, now: number): void {
    const previous = this.previous;
    this.previous = sample;
    if (!previous) return;
    const motion = snapshotMotion(previous, sample);
    const target = Math.min(this.maximum, motion >= 0.30 ? this.maximum
      : motion >= 0.15 ? 12 : motion >= 0.05 ? 6 : motion >= 0.01 ? 3 : 1);
    if (target >= this.fps) {
      this.lowerSince = undefined;
      if (target === this.fps) {
        this.increases = 0;
      } else if (++this.increases >= 2) {
        this.fps = Math.min(target, this.fps * 2);
      }
      return;
    }
    this.increases = 0;
    this.lowerSince ??= now;
    if (now - this.lowerSince >= QUIET_MS) {
      this.fps = Math.max(target, this.fps / 2);
      this.lowerSince = now - QUIET_MS + 1_000;
    }
  }
}
