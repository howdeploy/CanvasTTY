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

test("blinking fills, noise and changes outside the mutually visible area settle at idle", () => {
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
  const scattered = alternate(new SnapshotCadence(30), still, icons);
  assert.ok(scattered >= 5 && scattered <= 7);
  const pair = frame((x, y) => x % 32 < 20 && x < 64 && y < 16 ? stripes(x) : 0);
  const widgets = alternate(new SnapshotCadence(30), still, pair);
  assert.ok(scattered < widgets && widgets < compact);
  const single = frame((x, y) => x < 8 && y < 8 ? stripes(x) : 0);
  assert.ok(alternate(new SnapshotCadence(30), still, single) <= 2);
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

test("a continuous tint scales with visible area and speed, while a single switch only probes", () => {
  function fade(width, step, maximum = 30) {
    const cadence = new SnapshotCadence(maximum);
    for (let i = 0; i <= 20; i++) {
      cadence.observe(frame((x) => x < width ? i * step : 0), i * 100);
    }
    return cadence.fps;
  }
  assert.equal(fade(128, 12), 15);
  assert.ok(fade(64, 12) >= 9 && fade(64, 12) <= 12);
  assert.ok(fade(13, 12) >= 4 && fade(13, 12) <= 6);
  assert.ok(fade(128, 1) >= 3 && fade(128, 1) <= 6);
  assert.equal(fade(128, 12, 3), 3);

  const cadence = new SnapshotCadence(30);
  alternate(cadence, still, still);
  const switched = frame(() => 180);
  cadence.observe(switched, 2950);
  assert.ok(cadence.fps > 1);
  cadence.observe(switched, 3050);
  assert.equal(cadence.fps, 1);
});

test("duplicate frames limit polling at slow sources and leave room for acceleration", () => {
  const frames = Array.from({ length: 16 }, (_, i) => frame((x) => i * (x % 2 ? 8 : 16)));
  for (const [hz, upper] of [[1, 2.5], [5, 7], [12, 16], [24, 30]]) {
    const cadence = new SnapshotCadence(30);
    alternate(cadence, still, still);
    let now = 3000;
    let captures = 0;
    const seen = new Set();
    while (now < 15000) {
      const index = Math.floor(now * hz / 1000);
      cadence.observe(frames[index % frames.length], now);
      if (now >= 9000) {
        captures++;
        seen.add(index);
      }
      now += Math.ceil(cadence.intervalMs);
    }
    assert.ok(captures / 6 <= upper, `${hz} Hz caused ${captures / 6} captures/s`);
    assert.ok(seen.size / 6 >= hz * 0.9, `${hz} Hz delivered ${seen.size / 6} updates/s`);
    for (let i = 0; i < 40; i++) cadence.observe(i % 2 ? full : still, now + i * 33);
    assert.equal(cadence.fps, 30);
    assert.equal(alternate(cadence, still, still, now + 2000), 1);
  }
});

test("a larger animation immediately outgrows a slow indicator's sampling rate", () => {
  const cadence = new SnapshotCadence(30);
  const icon = frame((x, y) => x < 8 && y < 8 ? stripes(x) : 0);
  alternate(cadence, still, still);
  for (let i = 0; i < 12; i++) {
    cadence.observe((i + 1) % 4 < 2 ? icon : still, 3000 + i * 400);
  }
  assert.ok(cadence.fps <= 2);
  cadence.observe(full, 8000);
  cadence.observe(still, 8000 + cadence.intervalMs);
  assert.ok(cadence.fps > 20);
});

function periodicUpdates(colorAt, maximum = 30) {
  const cadence = new SnapshotCadence(maximum);
  const frames = new Map();
  let previous;
  let captures = 0;
  let updates = 0;
  // Start the animation after the page has gone idle and follow the actual timer.
  for (let now = 0; now < 23000; now += Math.ceil(cadence.intervalMs)) {
    const color = now < 3000 ? 0 : colorAt(now - 3000);
    if (!frames.has(color)) frames.set(color, frame(() => color));
    cadence.observe(frames.get(color), now);
    assert.ok(cadence.intervalMs >= 1000 / maximum);
    if (now >= 13000) {
      captures++;
      if (color !== previous) updates++;
    }
    previous = color;
  }
  return { captures, updates };
}

test("idle checks discover a twice-per-second switch at different starting phases", () => {
  for (const offset of [0, 125, 375, 625, 875]) {
    const { captures, updates } = periodicUpdates((ms) => (ms + offset) % 1000 < 500 ? 180 : 0);
    assert.ok(updates >= 16, `phase ${offset} delivered only ${updates} switches in ten seconds`);
    assert.ok(captures <= 25, `phase ${offset} caused ${captures} captures in ten seconds`);
  }
  const quiet = periodicUpdates(() => 0);
  assert.ok(quiet.captures >= 9 && quiet.captures <= 11);
  assert.equal(quiet.updates, 0);
  const limited = periodicUpdates((ms) => ms % 1000 < 500 ? 180 : 0, 1);
  assert.ok(limited.updates > 0);
});

test("a smooth color fade keeps updating through direction changes", () => {
  for (const period of [1000, 500]) {
    const { updates } = periodicUpdates((ms) => Math.round(127 + 120 * Math.cos(ms * 2 * Math.PI / period)));
    assert.ok(updates >= 100, `period ${period} delivered only ${updates} updates in ten seconds`);
  }
});

test("tiny isolated color changes do not trigger fast probes", () => {
  const cadence = new SnapshotCadence(30);
  alternate(cadence, still, still);
  const cursor = frame((x, y) => x < 2 && y < 4 ? 255 : 0);
  cadence.observe(cursor, 3000);
  assert.ok(cadence.intervalMs >= 500);
  cadence.observe(cursor, 4000);
  assert.equal(cadence.fps, 1);
});

test("a flat background fluctuating by two color levels stays near idle", () => {
  const { captures } = periodicUpdates((ms) => Math.floor(ms / 500) % 3);
  assert.ok(captures <= 11, `noise caused ${captures} captures in ten seconds`);
});
