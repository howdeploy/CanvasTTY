import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { transformSync } from "esbuild";
import { AGENT_PROVIDERS, DEFAULT_RADIAL_LAUNCHER_ITEMS } from "../src/shared/contracts.ts";
import { filterUnavailableProviders } from "../src/shared/providerSelections.ts";
import { setRadialLauncherItemEnabled } from "../src/renderer/src/features/launcher/radialLauncher.ts";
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

async function createAppSettingsHandlers(update, recheck = async () => ({ availability: null, settings: {} }), availability) {
  const source = await readFile(new URL("../src/renderer/src/App.tsx", import.meta.url), "utf8");
  const viewStart = source.indexOf("  const availableProviders = useMemo(");
  const viewEnd = source.indexOf("  const [mediaData,", viewStart);
  assert.ok(viewStart >= 0 && viewEnd > viewStart, "expected provider filtering in App.tsx");
  const render = new Function("rawSettings", "agentAvailability", "useMemo", "AGENT_PROVIDERS", "filterUnavailableProviders",
    `${source.slice(viewStart, viewEnd)}\nreturn settings;`);
  const onChangedStart = source.indexOf("    const unsubscribeSettings = window.canvasTTY.settings.onChanged(");
  const onChangedEnd = source.indexOf("    void loadCriticalSnapshot(", onChangedStart);
  const sequencedStart = source.indexOf("  const runSequencedSettingsOp =");
  const sequencedEnd = source.indexOf("  const saveSettings =", sequencedStart);
  const recheckStart = source.indexOf("  const recheckAgentClis =", sequencedEnd);
  const recheckEnd = source.indexOf("  const createSession =", recheckStart);
  assert.ok(onChangedStart >= 0 && onChangedEnd > onChangedStart, "expected settings.onChanged listener in App.tsx");
  assert.ok(sequencedStart >= 0 && sequencedEnd > sequencedStart, "expected runSequencedSettingsOp and persistSettings in App.tsx");
  assert.ok(recheckStart >= 0 && recheckEnd > recheckStart, "expected recheckAgentClis in App.tsx");
  const code = transformSync(
    `const active = true;\n${source.slice(onChangedStart, onChangedEnd)}\n${source.slice(sequencedStart, sequencedEnd)}\n${source.slice(recheckStart, recheckEnd)}`,
    { loader: "ts", target: "esnext" }
  ).code;
  const applied = [];
  const toasts = [];
  let currentAvailability = null;
  let settingsChangedListener = null;
  const handlers = new Function(
    "useCallback",
    "settingsSaveSequenceRef",
    "minFallbackSettingsSequenceRef",
    "inFlightSettingsSavesRef",
    "skippedSavedSettingsRef",
    "latestSettingsSaveFailedRef",
    "dispatchingSettingsUpdateRef",
    "availabilitySequenceRef",
    "settingsRef",
    "showToast",
    "t",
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
    { current: false },
    { current: 0 },
    { current: { locale: "en" } },
    (message) => toasts.push(message),
    (_, key) => key,
    persistSettingsUpdate,
    {
      canvasTTY: {
        settings: {
          update,
          onChanged: (listener) => {
            settingsChangedListener = listener;
            return () => {};
          }
        },
        agents: { recheck, availability }
      }
    },
    (next) => applied.push(next),
    (next) => { currentAvailability = next; },
    () => {},
    () => {},
    () => {}
  );
  assert.equal(typeof settingsChangedListener, "function", "expected settings.onChanged subscription");
  const settings = () => render(applied.at(-1), currentAvailability, (fn) => fn(), AGENT_PROVIDERS, filterUnavailableProviders);
  return { ...handlers, applied, settings, toasts, emitSettingsChanged: (next) => settingsChangedListener(next) };
}

const selections = {
  homeLauncherProviders: ["codex", "claude"],
  homeLimitProviders: ["codex", "claude"],
  canvasLauncherItems: ["codex", "claude", "terminal"],
  radialLauncherItems: ["codex", "claude", "note", "terminal", "browser", "settings"]
};
const claudeOnly = {
  homeLauncherProviders: ["claude"],
  homeLimitProviders: ["claude"],
  canvasLauncherItems: ["claude", "terminal"],
  radialLauncherItems: ["claude", "note", "terminal", "browser", "settings"]
};

for (const first of ["save", "recheck"]) {
  test(`provider filtering keeps the newer save when ${first} finishes first`, async () => {
    const save = deferred();
    const recheck = deferred();
    const app = await createAppSettingsHandlers(() => save.promise, () => recheck.promise);
    const checking = app.recheckAgentClis();
    const saving = app.persistSettings({ locale: "ru" });
    const finishRecheck = () => recheck.resolve({ availability: { claude: true }, settings: { ...claudeOnly, locale: "en" } });
    const finishSave = () => save.resolve({ ...selections, locale: "ru" });
    if (first === "save") {
      finishSave();
      await saving;
      finishRecheck();
    } else {
      finishRecheck();
      await checking;
      finishSave();
    }
    await Promise.all([saving, checking]);
    assert.deepEqual(app.settings(), { ...claudeOnly, locale: "ru" });
  });
}

test("a CLI override refreshes availability and keeps Codex through radial reset and toggle", async () => {
  let stored = claudeOnly;
  const stale = deferred();
  const app = await createAppSettingsHandlers(
    async (patch) => (stored = { ...stored, ...patch }),
    () => stale.promise,
    async () => Object.fromEntries(AGENT_PROVIDERS.map((id) => [id, true]))
  );
  const checking = app.recheckAgentClis();
  await app.persistSettings({ providerCliOverrides: { codex: "/opt/bin/codex" } });
  stale.resolve({ availability: { claude: true }, settings: claudeOnly });
  await checking;
  await app.persistSettings({ radialLauncherItems: [...DEFAULT_RADIAL_LAUNCHER_ITEMS] });
  assert.equal(app.settings(), stored, "unchanged selections keep the snapshot reference");
  await app.persistSettings({ radialLauncherItems: setRadialLauncherItemEnabled(app.settings().radialLauncherItems, "browser", false) });
  assert.ok(stored.radialLauncherItems.includes("codex"));
});

test("a failed availability read does not reject a confirmed override save", async () => {
  const saved = { ...selections, providerCliOverrides: {} };
  const app = await createAppSettingsHandlers(async () => saved, undefined, async () => {
    throw new Error("availability unavailable");
  });
  await app.persistSettings({ providerCliOverrides: {} });
  assert.deepEqual(app.applied, [saved]);
  assert.deepEqual(app.toasts, ["agentCliRecheckFailed"]);
});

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

test("settings.onChanged defers broadcasts during in-flight saves, preserves Duo rollback and sync projection", async () => {
  const queue = [];
  let syncBroadcastOnNextUpdate = null;
  const { persistSettings, applied, emitSettingsChanged } = await createAppSettingsHandlers(() => {
    if (syncBroadcastOnNextUpdate !== null) {
      const next = syncBroadcastOnNextUpdate;
      syncBroadcastOnNextUpdate = null;
      emitSettingsChanged(next);
    }
    return queue.shift().promise;
  });

  // 1. An older external broadcast during an in-flight save does not overwrite optimistic state before confirmation.
  const s1 = deferred();
  queue.push(s1);
  const staleBroadcast = { locale: "en" };
  const confirmedS1 = { locale: "ru" };
  const pS1 = persistSettings({ locale: "ru" });
  emitSettingsChanged(staleBroadcast);
  assert.deepEqual(applied, [], "broadcast while save is in flight must not immediately overwrite UI");
  s1.resolve(confirmedS1);
  await pS1;
  assert.deepEqual(applied, [confirmedS1], "confirmed save applies cleanly and drops deferred broadcast");

  // 2. A newer Duo host update / rollback broadcast after save A confirmed is preserved if save B fails.
  applied.length = 0;
  const a = deferred();
  const b = deferred();
  queue.push(a, b);
  const snapA = { locale: "ru", stickyNotes: [{ id: "a" }] };
  const snapHostRollback = { locale: "ru", stickyNotes: [{ id: "a" }, { id: "host" }] };
  const pA = persistSettings({ stickyNotes: [{ id: "a" }] });
  const pB = persistSettings({ stickyNotes: [{ id: "a" }, { id: "b" }] });
  a.resolve(snapA);
  await pA;
  assert.deepEqual(applied, []);
  emitSettingsChanged(snapHostRollback);
  assert.deepEqual(applied, [], "broadcast remains deferred while save B is still in flight");
  b.reject(new Error("duo edit rejected"));
  await assert.rejects(pB, /duo edit rejected/);
  assert.deepEqual(applied, [snapHostRollback], "rollback broadcast with host changes wins over earlier snapA on failure");

  // 3. Once the newest save has confirmed, a broadcast applies immediately even if an older save is still in flight.
  applied.length = 0;
  const oldSave = deferred();
  const newSave = deferred();
  queue.push(oldSave, newSave);
  const snapOld = { locale: "en" };
  const snapNew = { locale: "ru" };
  const snapExternal = { locale: "ru", zoomSensitivity: "fast" };
  const pOld = persistSettings({ locale: "en" });
  const pNew = persistSettings({ locale: "ru" });
  newSave.resolve(snapNew);
  await pNew;
  assert.deepEqual(applied, [snapNew]);
  emitSettingsChanged(snapExternal);
  assert.deepEqual(applied, [snapNew, snapExternal], "broadcast applies immediately after newest save confirmed");
  oldSave.resolve(snapOld);
  await pOld;
  assert.deepEqual(applied, [snapNew, snapExternal], "stale earlier save does not overwrite newer broadcast");

  // 4. Synchronous optimistic broadcast inside settings.update (Duo guest) applies immediately without polluting fallback.
  applied.length = 0;
  const duoSaveNoRollback = deferred();
  queue.push(duoSaveNoRollback);
  const optimisticDuo = { locale: "ru", browserCanvas: { position: { x: 1, y: 2 }, size: { width: 800, height: 600 } } };
  const rollbackDuo = { locale: "ru", browserCanvas: null };
  syncBroadcastOnNextUpdate = optimisticDuo;
  const pDuoNoRollback = persistSettings({ browserCanvas: optimisticDuo.browserCanvas });
  assert.deepEqual(applied, [optimisticDuo], "synchronous Duo optimistic projection applies immediately");
  duoSaveNoRollback.reject(new Error("private patch failed"));
  await assert.rejects(pDuoNoRollback, /private patch failed/);
  assert.deepEqual(applied, [optimisticDuo], "synchronous optimistic broadcast must not be re-applied as a confirmed fallback");

  applied.length = 0;
  const duoSave = deferred();
  queue.push(duoSave);
  syncBroadcastOnNextUpdate = optimisticDuo;
  const pDuo = persistSettings({ browserCanvas: optimisticDuo.browserCanvas });
  assert.deepEqual(applied, [optimisticDuo], "synchronous Duo optimistic projection applies immediately");
  emitSettingsChanged(rollbackDuo);
  duoSave.reject(new Error("host disconnected"));
  await assert.rejects(pDuo, /host disconnected/);
  assert.deepEqual(applied, [optimisticDuo, rollbackDuo], "async rollback broadcast restores confirmed state on failure");

  // 5. When no saves are in flight, external broadcasts apply immediately.
  applied.length = 0;
  const idleExternal = { locale: "en" };
  emitSettingsChanged(idleExternal);
  assert.deepEqual(applied, [idleExternal]);
});
