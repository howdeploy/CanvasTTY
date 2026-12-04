import assert from "node:assert/strict";
import test from "node:test";
import { SnapshotCadence } from "../src/main/services/browser/BrowserSnapshotMotion.ts";

function frame(value, visibleAt = () => true) {
  const width = 128;
  const visible = new Uint8Array(width * 72);
  const pixels = Buffer.alloc(visible.length * 4);
  for (let i = 0; i < visible.length; i++) {
    const x = i % width;
    const y = Math.floor(i / width);
    visible[i] = Number(visibleAt(x, y));
    pixels[i * 4] = value(x, y);
  }
  return { width, pixels, visible };
}

const still = frame(() => 0);
const stripes = (x) => x % 2 ? 80 : 160;
const full = frame(stripes);
const small = frame((x, y) => x < 40 && y < 16 ? stripes(x) : 0);

function alternate(cadence, a, b, start = 0, count = 40) {
  for (let i = 0; i < count; i++) cadence.observe(i % 2 ? b : a, start + i * 50);
  return cadence.fps;
}

test("uniform fills, noise and changes outside the mutually visible area settle at idle", () => {
  const covered = frame((x) => x >= 64 ? stripes(x) : 0, (x) => x < 64);
  assert.equal(alternate(new SnapshotCadence(30), still, frame(() => 100)), 1);
  assert.equal(alternate(new SnapshotCadence(30), still, frame((x) => x % 2 ? 2 : 3)), 1);
  assert.equal(alternate(new SnapshotCadence(30), covered, still), 1);
});

test("concentrated motion gets more frames than the same area split into small icons", () => {
  // Ten separate 8×8 icons change exactly as many pixels as the 40×16 animation.
  const icons = frame((x, y) => x < 60 && y < 24 && x % 12 < 8 && y % 12 < 8 ? stripes(x) : 0);
  const compact = alternate(new SnapshotCadence(30), still, small);
  assert.ok(compact >= 12 && compact <= 18);
  assert.equal(alternate(new SnapshotCadence(30), still, icons), 1);
  assert.equal(alternate(new SnapshotCadence(3), still, small), 3);
  assert.equal(alternate(new SnapshotCadence(30), still, full), 30);
});

test("a single transition gets one early check, sustained motion accelerates and slowing starts immediately", () => {
  const cadence = new SnapshotCadence(30);
  assert.equal(alternate(cadence, still, still), 1);
  cadence.observe(full, 2950);
  assert.ok(cadence.fps > 1 && cadence.fps < 30);
  cadence.observe(full, 3050);
  assert.equal(cadence.fps, 1);
  cadence.observe(still, 4050);
  cadence.observe(full, 4150);
  assert.ok(cadence.fps > 20);
  const active = cadence.fps;
  cadence.observe(full, 4200);
  assert.ok(cadence.fps < active);
  assert.equal(alternate(cadence, full, full, 4250), 1);
});

test("a media hint schedules a capped probe and cannot keep a covered video at high FPS", () => {
  const cadence = new SnapshotCadence(3);
  alternate(cadence, still, still);
  cadence.probe();
  assert.equal(cadence.fps, 3);
  cadence.observe(still, 2300);
  assert.equal(cadence.fps, 1);
});
