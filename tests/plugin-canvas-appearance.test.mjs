import assert from "node:assert/strict";
import test from "node:test";
import { setPluginCanvasAppearance } from "../src/renderer/src/features/plugins/canvasAppearance.ts";

test("canvas appearance accepts alpha endpoints and fractions, scoped to one card", () => {
  let first = 1, second = 1;
  const setFirst = (alpha) => { first = alpha; };
  const setSecond = (alpha) => { second = alpha; };
  for (const alpha of [0, 0.35, 1]) {
    assert.equal(setPluginCanvasAppearance({ backgroundAlpha: alpha }, "first", "canvas-app", setFirst), null);
    assert.equal(first, alpha);
    assert.equal(second, 1);
  }
  setPluginCanvasAppearance({ backgroundAlpha: 0.7 }, "second", "canvas-app", setSecond);
  assert.equal(first, 1);
  assert.equal(second, 0.7);
});

test("invalid values and target selectors reject without changing appearance", () => {
  let writes = 0;
  const setter = () => { writes++; };
  for (const value of [undefined, null, "0.5", true, NaN, Infinity, -Infinity, -0.01, 1.01, {}, []]) {
    assert.throws(() => setPluginCanvasAppearance({ backgroundAlpha: value }, "one", "canvas-app", setter), /backgroundAlpha/);
  }
  for (const key of ["instanceId", "pluginId", "contributionId", "opacity", "css"]) {
    assert.throws(() => setPluginCanvasAppearance({ backgroundAlpha: 0, [key]: "other" }, "one", "canvas-app", setter));
  }
  assert.equal(writes, 0);
});

test("HOME, separate windows and cards without a setter cannot change canvas appearance", () => {
  let writes = 0;
  for (const [id, kind, setter] of [
    [undefined, "canvas-app", () => { writes++; }],
    ["one", "home-widget", () => { writes++; }],
    ["one", "window", () => { writes++; }],
    ["one", "canvas-app", undefined]
  ]) {
    assert.throws(() => setPluginCanvasAppearance({ backgroundAlpha: 0 }, id, kind, setter), /own canvas app/);
  }
  assert.equal(writes, 0);
});
