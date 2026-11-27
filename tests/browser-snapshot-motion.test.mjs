import assert from "node:assert/strict";
import test from "node:test";
import { SnapshotCadence, snapshotMotion } from "../src/main/services/browser/BrowserSnapshotMotion.ts";

function frame(value, changed = 0, hidden = []) {
  const visible = new Uint8Array(100).fill(1);
  for (const cell of hidden) visible[cell] = 0;
  return { visible, pixels: Buffer.concat([Buffer.alloc(changed * 4, value), Buffer.alloc((100 - changed) * 4)]) };
}

test("motion reflects the changed share of the page visible in both captures", () => {
  assert.equal(snapshotMotion(frame(0), frame(40, 25)), 0.25);
  assert.equal(snapshotMotion(frame(0), frame(7, 90)), 0);
  assert.equal(snapshotMotion(frame(0, 0, [0, 1]), frame(40, 2)), 0);
  assert.equal(snapshotMotion(frame(0), frame(40, 2, [0, 1])), 0);
});

test("a short disturbance updates one frame without raising a quiet cadence", () => {
  const cadence = new SnapshotCadence(30);
  for (let elapsed = 0; elapsed <= 10_000; elapsed += 100) {
    cadence.observe(frame(0), elapsed);
    if (elapsed < 5_000) assert.equal(cadence.fps, 30);
  }
  assert.equal(cadence.fps, 1);
  cadence.observe(frame(50, 100), 11_000);
  assert.equal(cadence.fps, 1);
  cadence.observe(frame(50, 100), 12_000);
  assert.equal(cadence.fps, 1);
  for (let n = 0; n < 7; n++) cadence.observe(frame(100 + (n % 2) * 100, 100), 13_000 + 400 * n);
  assert.equal(cadence.fps, 30);
});

test("a small persistent animation settles at an intermediate rate, capped by the setting", () => {
  const cadence = new SnapshotCadence(30);
  const limited = new SnapshotCadence(3);
  for (let n = 0; n < 100; n++) {
    const next = frame((n % 2) * 150, 10);
    cadence.observe(next, n * 100);
    limited.observe(next, n * 100);
  }
  assert.equal(cadence.fps, 6);
  assert.equal(limited.fps, 3);
});
