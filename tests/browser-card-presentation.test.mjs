import assert from "node:assert/strict";
import test from "node:test";
import { browserCardPresentation } from "../src/renderer/src/features/browser/browserCardPresentation.ts";

const dataUrl = "data:image/jpeg;base64,AA==";
const frame = {
  tabId: "tab-a", documentRevision: 5, width: 800, height: 600, canvasScale: 1.25,
  frameViewportGeneration: 7, generation: 19, active: true, dataUrl
};
const state = {
  tab: { id: "tab-a", documentRevision: 5, loading: false },
  frame,
  surface: "native",
  viewportGeneration: 7
};

test("partial coverage shows a matching snapshot and returns to live when the cover is removed", () => {
  const cached = { ...frame, active: false };
  assert.deepEqual(browserCardPresentation({ ...state, frame: cached, cardOcclusion: "partial" }), {
    kind: "snapshot", dataUrl
  });
  assert.deepEqual(browserCardPresentation({ ...state, frame: cached }), { kind: "live", dataUrl: null });
  assert.deepEqual(browserCardPresentation({ ...state, frame: null, cardOcclusion: "partial" }), {
    kind: "placeholder", dataUrl: null
  });
  assert.deepEqual(browserCardPresentation({ ...state, cardOcclusion: "full" }), {
    kind: "covered", dataUrl: null
  });
});

test("a tab change, navigation or new viewport generation discards its predecessor's snapshot", () => {
  for (const change of [
    { tab: { ...state.tab, id: "tab-b" } },
    { tab: { ...state.tab, documentRevision: 6 } },
    { tab: { ...state.tab, loading: true } },
    { viewportGeneration: 8 }
  ]) {
    assert.deepEqual(browserCardPresentation({ ...state, ...change, cardOcclusion: "partial" }), {
      kind: "placeholder", dataUrl: null
    });
  }
});

test("wheel freeze and other hidden surfaces still use the matching cached frame", () => {
  assert.deepEqual(browserCardPresentation(state), { kind: "snapshot", dataUrl });
  assert.deepEqual(browserCardPresentation({ ...state, surface: "hidden", frame: { ...frame, active: false } }), {
    kind: "snapshot", dataUrl
  });
});

test("a pinned gesture frame follows zoom only within the same loaded document", () => {
  const zoomed = { ...state, viewportGeneration: 8, frame: { ...frame, pinnedSource: true } };
  assert.deepEqual(browserCardPresentation(zoomed), { kind: "snapshot", dataUrl });
  for (const tab of [{ ...state.tab, loading: true }, { ...state.tab, documentRevision: 6 }, { ...state.tab, id: "other" }]) {
    assert.equal(browserCardPresentation({ ...zoomed, surface: "snapshot", tab }).dataUrl, null);
  }
  assert.equal(browserCardPresentation({ ...zoomed, cardOcclusion: "full" }).dataUrl, null);
  assert.equal(browserCardPresentation({ ...zoomed, frame: { ...frame, active: false } }).kind, "live");
});

test("the card retains a frame received before the next document revision renders", async () => {
  const source = await (await import("node:fs/promises")).readFile(new URL(
    "../src/renderer/src/features/browser/BrowserCard.tsx", import.meta.url
  ), "utf8");
  const listener = source.match(/onCanvasFreezeFrame\(\(event\) => \{([\s\S]*?)\n  \}\), \[\]\)/)?.[1];
  assert.ok(listener, "execute the actual subscription callback");
  let received = frame;
  const deliver = new Function("event", "activeFrameTab", "setFreezeFrame", listener);
  const next = { ...frame, documentRevision: 6, generation: 20 };
  const commit = update => { received = update(received); };
  deliver(next, { current: state.tab }, commit);
  assert.equal(browserCardPresentation({ ...state, frame: received, cardOcclusion: "partial" }).dataUrl, null);
  deliver(frame, { current: state.tab }, commit);
  assert.equal(browserCardPresentation({ ...state, tab: { ...state.tab, documentRevision: 6 },
    frame: received, cardOcclusion: "partial" }).dataUrl, dataUrl);
});
