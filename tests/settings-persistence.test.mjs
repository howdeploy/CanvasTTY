import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { transformSync } from "esbuild";
import { persistSettingsUpdate } from "../src/renderer/src/features/settings/persistSettings.ts";

test("settings persistence rejects without applying a partial Browser card state", async () => {
  let applied;
  await assert.rejects(
    persistSettingsUpdate(
      async () => { throw new Error("settings I/O failed"); },
      (settings) => { applied = settings; },
      { browserCanvas: { position: { x: 1, y: 2 }, size: { width: 920, height: 620 } } }
    ),
    /settings I\/O failed/
  );
  assert.equal(applied, undefined);
});

test("settings persistence applies only the host-confirmed settings snapshot", async () => {
  let applied;
  const updated = { locale: "en" };
  await persistSettingsUpdate(async () => updated, (settings) => { applied = settings; }, { locale: "ru" });
  assert.equal(applied, updated);
});

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

async function createAppSettingsHandlers(update, recheck = async () => ({ availability: null, settings: {} })) {
  const source = await readFile(new URL("../src/renderer/src/App.tsx", import.meta.url), "utf8");
  const persistStart = source.indexOf("  const persistSettings =");
  const persistEnd = source.indexOf("  const saveSettings =", persistStart);
  const recheckStart = source.indexOf("  const recheckAgentClis =", persistEnd);
  const recheckEnd = source.indexOf("  const createSession =", recheckStart);
  const code = transformSync(
    `${source.slice(persistStart, persistEnd)}\n${source.slice(recheckStart, recheckEnd)}`,
    { loader: "ts", target: "esnext" }
  ).code;
  const applied = [];
  const handlers = new Function(
    "useCallback",
    "settingsSaveSequenceRef",
    "minFallbackSettingsSequenceRef",
    "inFlightSettingsSavesRef",
    "skippedSavedSettingsRef",
    "latestSettingsSaveFailedRef",
    "persistSettingsUpdate",
    "window",
    "setSettings",
    "setAgentAvailability",
    "setLimits",
    "setLimitsLoadState",
    "setLimitsRevision",
    `${code}; return { persistSettings, recheckAgentClis };`
  )(
    (fn) => fn,
    { current: 0 },
    { current: 0 },
    { current: 0 },
    { current: null },
    { current: false },
    persistSettingsUpdate,
    { canvasTTY: { settings: { update }, agents: { recheck } } },
    (next) => applied.push(next),
    () => {},
    () => {},
    () => {},
    () => {}
  );
  return { ...handlers, applied };
}

test("persistSettings applies the newest confirmed snapshot when the latest save fails while older saves are still in flight", async () => {
  const queue = [];
  const recheckQueue = [];
  const { persistSettings, recheckAgentClis, applied } = await createAppSettingsHandlers(
    () => queue.shift().promise,
    () => recheckQueue.shift().promise
  );

  const a = deferred();
  const b = deferred();
  queue.push(a, b);
  const snapA = { browserCanvas: { position: { x: 10, y: 20 }, size: { width: 920, height: 620 } } };
  const pA = persistSettings({ browserCanvas: snapA.browserCanvas });
  const pB = persistSettings({ locale: "ru" });

  b.reject(new Error("latest save failed"));
  await assert.rejects(pB, /latest save failed/);
  assert.deepEqual(applied, [], "wait for remaining in-flight saves before reconciling");

  a.resolve(snapA);
  await pA;
  assert.deepEqual(applied, [snapA], "older confirmed save applies once the batch settles");

  // Out-of-order completion under failure keeps the highest-sequence confirmed snapshot.
  applied.length = 0;
  const c1 = deferred();
  const c2 = deferred();
  const c3 = deferred();
  queue.push(c1, c2, c3);
  const snap1 = { locale: "en" };
  const snap2 = { locale: "ru" };
  const p1 = persistSettings({ locale: "en" });
  const p2 = persistSettings({ locale: "ru" });
  const p3 = persistSettings({ zoomSensitivity: "fast" });

  c3.reject(new Error("third save failed"));
  await assert.rejects(p3, /third save failed/);
  c2.resolve(snap2);
  await p2;
  assert.deepEqual(applied, []);
  c1.resolve(snap1);
  await p1;
  assert.deepEqual(applied, [snap2], "stale earlier completion must not overwrite newer confirmed snapshot");

  // When the latest save succeeds, skipped earlier snapshots are never applied.
  applied.length = 0;
  const d1 = deferred();
  const d2 = deferred();
  queue.push(d1, d2);
  const pD1 = persistSettings({ locale: "en" });
  const pD2 = persistSettings({ locale: "ru" });
  d1.resolve(snap1);
  await pD1;
  assert.deepEqual(applied, []);
  d2.resolve(snap2);
  await pD2;
  assert.deepEqual(applied, [snap2]);

  // A reply older than an already-applied newer save cannot become a fallback when a later save fails.
  applied.length = 0;
  const e1 = deferred();
  const e2 = deferred();
  const e3 = deferred();
  queue.push(e1, e2, e3);
  const pE1 = persistSettings({ locale: "en" });
  const pE2 = persistSettings({ locale: "ru" });
  e2.resolve(snap2);
  await pE2;
  assert.deepEqual(applied, [snap2]);

  const pE3 = persistSettings({ zoomSensitivity: "fast" });
  e3.reject(new Error("later save failed"));
  await assert.rejects(pE3, /later save failed/);
  e1.resolve(snap1);
  await pE1;
  assert.deepEqual(applied, [snap2], "older in-flight reply must not revert the newer applied snapshot");

  // A CLI recheck started before a newer settings save cannot invalidate or overwrite that save.
  applied.length = 0;
  const r1 = deferred();
  const s1 = deferred();
  recheckQueue.push(r1);
  queue.push(s1);
  const snapRecheck = { defaultLaunchProfile: "auto" };
  const snapProfile = { defaultLaunchProfile: "yolo" };
  const pRecheck = recheckAgentClis();
  const pProfile = persistSettings({ defaultLaunchProfile: "yolo" });
  r1.resolve({ availability: null, settings: snapRecheck });
  await pRecheck;
  assert.deepEqual(applied, [], "recheck reply must not apply over a newer pending save");
  s1.resolve(snapProfile);
  await pProfile;
  assert.deepEqual(applied, [snapProfile], "newer settings save still applies after earlier recheck finishes");
});
