import assert from "node:assert/strict";
import { setImmediate } from "node:timers/promises";
import test from "node:test";
import { afterModalExit } from "../src/renderer/src/lib/useModalPresence.ts";

function transition(endTime) {
  const { promise, resolve, reject } = Promise.withResolvers();
  const animation = {
    finished: promise,
    playState: "running",
    pending: false,
    effect: { getComputedTiming: () => ({ endTime }) }
  };
  return {
    surface: { getAnimations: () => [animation] },
    animation,
    finish() {
      animation.playState = "finished";
      resolve();
    },
    cancel() {
      animation.playState = "idle";
      reject(new Error("The CSS transition was cancelled"));
    }
  };
}

test("modal release waits for both finite exit transitions", async () => {
  const backdrop = transition(200);
  const panel = transition(220);
  const unrelated = transition(Infinity);
  let released = 0;
  afterModalExit([backdrop.surface, panel.surface, unrelated.surface], () => released++);

  backdrop.finish();
  await setImmediate();
  assert.equal(released, 0);
  panel.finish();
  await setImmediate();
  assert.equal(released, 1);
});

test("reopening or unmounting invalidates an observed exit", async () => {
  const panel = transition(200);
  let released = 0;
  const stop = afterModalExit([panel.surface], () => released++);
  stop();
  panel.finish();
  await setImmediate();
  assert.equal(released, 0);
});

test("an exit checks replacement transitions and releases when reduced motion cancels them", async () => {
  const original = transition(200);
  const replacement = transition(150);
  let animation = original.animation;
  let released = 0;
  afterModalExit([{ getAnimations: () => [animation] }], () => released++);

  animation = replacement.animation;
  original.cancel();
  await setImmediate();
  assert.equal(released, 0);

  replacement.cancel();
  await setImmediate();
  assert.equal(released, 1);
});

test("a modal without exit animations releases immediately", () => {
  let released = false;
  afterModalExit([{ getAnimations: () => [] }], () => { released = true; });
  assert.ok(released);
});
