import assert from "node:assert/strict";
import test from "node:test";
import {
  boundsInsideRegion,
  canvasRegionAtPoint,
  constrainCanvasRegionBounds,
  snapCanvasRegionBounds,
  translateBounds
} from "../src/renderer/src/features/workspace/canvasRegions.ts";

const region = {
  id: "region-1",
  title: "Backend",
  color: "#B8CF99",
  position: { x: 100, y: 200 },
  size: { width: 960, height: 600 }
};

test("a named region is centered on the canvas context-menu point", () => {
  assert.deepEqual(canvasRegionAtPoint("Backend", "#B8CF99", { x: 500, y: 400 }, "region-1"), {
    ...region,
    position: { x: 20, y: 100 }
  });
});

test("region membership requires the complete window to remain inside", () => {
  assert.equal(boundsInsideRegion({
    position: { x: 180, y: 260 },
    size: { width: 700, height: 430 }
  }, region), true);
  assert.equal(boundsInsideRegion({
    position: { x: 700, y: 260 },
    size: { width: 700, height: 430 }
  }, region), false);
  assert.equal(boundsInsideRegion({
    position: { x: 100, y: 200 },
    size: { width: 960, height: 600 }
  }, region), true);
});

test("moving a region translates contained window bounds without resizing them", () => {
  const bounds = { position: { x: 180, y: 260 }, size: { width: 700, height: 430 } };
  assert.deepEqual(translateBounds(bounds, { x: 80, y: -30 }), {
    position: { x: 260, y: 230 },
    size: { width: 700, height: 430 }
  });
});

test("region resize keeps the opposite edge while enforcing a usable minimum", () => {
  assert.deepEqual(constrainCanvasRegionBounds({
    position: { x: 700, y: 500 },
    size: { width: 120, height: 100 }
  }, "nw"), {
    position: { x: 460, y: 360 },
    size: { width: 360, height: 240 }
  });
});

test("large regions keep their opposite corner at the shared limit with or without snapping", () => {
  const bounds = { position: { x: -1_000, y: -2_000 }, size: { width: 17_000, height: 14_000 } };
  const maximum = { position: { x: 0, y: 0 }, size: { width: 16_000, height: 12_000 } };
  assert.deepEqual(constrainCanvasRegionBounds(bounds, "nw"), maximum);
  assert.deepEqual(snapCanvasRegionBounds(bounds, "nw", []), maximum);
});

test("region resize preserves 1900px and 380px widths with snapping on or off", () => {
  const wide = { position: { x: 100, y: 100 }, size: { width: 1_900, height: 600 } };
  const west = { position: { x: 220, y: 100 }, size: { width: 380, height: 600 } };

  assert.deepEqual(constrainCanvasRegionBounds(wide, "e"), wide);
  assert.deepEqual(snapCanvasRegionBounds(wide, "e", []), wide);
  assert.deepEqual(constrainCanvasRegionBounds(west, "w"), west);
  assert.deepEqual(snapCanvasRegionBounds(west, "w", []), west);
  assert.equal(west.position.x + west.size.width, 600);
});
