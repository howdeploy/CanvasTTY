import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { transformSync } from "esbuild";
import { AGENT_PROVIDERS, DEFAULT_RADIAL_LAUNCHER_ITEMS, RADIAL_LAUNCHER_ITEMS } from "../src/shared/contracts.ts";
import { hasConfiguredAccountCli } from "../src/shared/agentAccountProfiles.ts";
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

async function createAppSettingsHandlers(update, recheck = async () => ({ availability: null, settings: {} }), availability, get) {
  const source = await readFile(new URL("../src/renderer/src/App.tsx", import.meta.url), "utf8");
  const viewStart = source.indexOf("  const availableProviders = useMemo(");
  const viewEnd = source.indexOf("  const [plugins,", viewStart);
  assert.ok(viewStart >= 0 && viewEnd > viewStart, "expected provider filtering in App.tsx");
  assert.match(source, /<SettingsPanel\s[^>]*rawSettings=\{editorSettings\}/);
  const viewCode = transformSync(source.slice(viewStart, viewEnd), { loader: "ts", target: "esnext" }).code;
  const render = new Function("rawSettings", "agentAvailability", "availabilityConfirmed", "pendingOverrideWrites",
    "useMemo", "useState", "useLayoutEffect", "setSettings", "AGENT_PROVIDERS", "filterUnavailableProviders",
    `${viewCode}\nreturn { settings, editorSettings, availableProviders };`);
  const snapshotStart = source.indexOf("  const applySettingsSnapshot =");
  const snapshotEnd = source.indexOf("  const pluginBrowserOpenQueueRef =", snapshotStart);
  assert.ok(snapshotStart >= 0 && snapshotEnd > snapshotStart, "expected the settings snapshot handler");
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
    `const active = true;\n${source.slice(snapshotStart, snapshotEnd)}\n${source.slice(onChangedStart, onChangedEnd)}\n${source.slice(sequencedStart, sequencedEnd)}\n${source.slice(recheckStart, recheckEnd)}`,
    { loader: "ts", target: "esnext" }
  ).code;
  const applied = [];
  const setSettings = (next) => {
    const current = applied.at(-1);
    const updated = typeof next === "function" ? next(current) : next;
    if (updated !== current) applied.push(updated);
  };
  const toasts = [];
  let currentAvailability = null;
  let availabilityConfirmed = false;
  let pendingOverrideWrites = 0;
  let limitsResets = 0;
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
    "setAvailabilityConfirmed",
    "setPendingOverrideWrites",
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
          get,
          onChanged: (listener) => {
            settingsChangedListener = listener;
            return () => {};
          }
        },
        agents: { recheck, availability }
      }
    },
    setSettings,
    (next) => { currentAvailability = next; },
    (next) => { availabilityConfirmed = next; },
    (updateCount) => { pendingOverrideWrites = updateCount(pendingOverrideWrites); },
    () => {},
    () => {},
    () => { limitsResets++; }
  );
  assert.equal(typeof settingsChangedListener, "function", "expected settings.onChanged subscription");
  const view = () => {
    const raw = applied.at(-1);
    const result = render(raw, currentAvailability, availabilityConfirmed, pendingOverrideWrites,
      (fn) => fn(), () => [], (effect) => effect(), setSettings, AGENT_PROVIDERS, filterUnavailableProviders);
    return raw === applied.at(-1) ? result : view();
  };
  const radialMenu = (onChange) => {
    const { editorSettings, settings, availableProviders } = view();
    return renderRadialMenu(editorSettings, settings, availableProviders, onChange);
  };
  return { ...handlers, applied, settings: () => view().settings, radialMenu, toasts, limitsResets: () => limitsResets, emitSettingsChanged: (next) => settingsChangedListener(next) };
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
    const override = deferred();
    const available = new Set(AGENT_PROVIDERS.filter((id) => id !== "codex"));
    const availability = Object.fromEntries([...available].map((id) => [id, true]));
    const initial = { ...selections, radialLauncherItems: [...DEFAULT_RADIAL_LAUNCHER_ITEMS] };
    const pruned = filterUnavailableProviders(initial, available);
    let stored = { ...pruned, locale: "ru" };
    const app = await createAppSettingsHandlers(
      async (patch) => {
        if ("locale" in patch) return save.promise;
        if ("providerCliOverrides" in patch) await override.promise;
        stored = filterUnavailableProviders({ ...stored, ...patch }, available);
        return stored;
      },
      () => recheck.promise,
      async () => availability
    );
    const checking = app.recheckAgentClis();
    const saving = app.persistSettings({ locale: "ru" });
    const finishRecheck = () => recheck.resolve({ availability, settings: { ...pruned, locale: "en" } });
    const finishSave = () => save.resolve({ ...initial, locale: "ru" });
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
    assert.deepEqual(app.settings(), stored);
    const changingPath = app.persistSettings({ providerCliOverrides: { codex: "/opt/bin/codex" } });
    let patch;
    const menu = await app.radialMenu((next) => { patch = next; });
    assert.equal(menu.label, "7/8");
    assert.equal(menu.row("kimi").disabled, false);
    menu.row("kimi").onClick();
    override.resolve();
    await changingPath;
    await app.persistSettings(patch);
    assert.deepEqual(stored.radialLauncherItems, [...pruned.radialLauncherItems, "kimi"]);
    assert.deepEqual(app.settings(), stored);
  });
}

for (const fails of [false, true]) {
  test(`radial reset retains newly detected Codex when a manual recheck ${fails ? "fails" : "finishes"} after the save`, async () => {
    let stored = claudeOnly;
    const detected = new Set(["claude", "codex"]);
    const recheck = deferred();
    const replies = [{ availability: { claude: true }, settings: stored }, recheck.promise];
    const app = await createAppSettingsHandlers(
      async (patch) => (stored = filterUnavailableProviders({ ...stored, ...patch }, detected)),
      async () => replies.shift() ?? { availability: { claude: true, codex: true }, settings: stored }
    );
    await app.recheckAgentClis();
    const checking = app.recheckAgentClis();
    await app.persistSettings({ radialLauncherItems: [...DEFAULT_RADIAL_LAUNCHER_ITEMS] });
    assert.equal((await app.radialMenu()).label, "6/8 · Visible: 5");

    if (fails) {
      recheck.reject(new Error("limits refresh failed"));
      await assert.rejects(checking, /limits refresh failed/);
    } else {
      recheck.resolve({ availability: { claude: true, codex: true }, settings: stored });
      await checking;
      assert.deepEqual(app.settings(), stored);
    }

    let patch;
    const menu = await app.radialMenu((next) => { patch = next; });
    menu.row("browser").onClick();
    await app.persistSettings(patch);
    assert.ok(stored.radialLauncherItems.includes("codex"));
    assert.ok(!stored.radialLauncherItems.includes("browser"));
    if (fails) await app.recheckAgentClis();
    assert.deepEqual(app.settings(), stored);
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

async function renderRadialMenu(rawSettings, settings, available, onChange) {
  const panel = await readFile(new URL("../src/renderer/src/features/settings/SettingsPanel.tsx", import.meta.url), "utf8");
  const counts = panel.match(/const (?:visible|saved)RadialCount = [^;]+;/g);
  const start = panel.lastIndexOf("<CanvasMenuLabel>", panel.indexOf('"quickLauncherCount"'));
  const end = panel.indexOf("<CanvasMenuDivider", start);
  assert.ok(start >= 0 && end > start, "expected the radial menu in SettingsPanel");
  const { code } = transformSync(`${counts?.join("\n") ?? ""}
    const menu = <div>${panel.slice(start, end)}</div>;`, { loader: "tsx", target: "esnext", jsxFactory: "createElement" });
  const scope = {
    rawSettings, settings, onChange, RADIAL_LAUNCHER_ITEMS, setRadialLauncherItemEnabled, hasConfiguredAccountCli,
    agentAvailability: Object.fromEntries([...available].map((id) => [id, true])),
    locale: "en", t: (_, key) => key === "quickLauncherCount" ? "{count}/8" : key,
    itemLabel: (_, item) => item, missingAgentRow: () => null,
    CanvasMenuLabel: "label", CanvasMenuRow: "button", ProviderIcon: "icon",
    createElement: (_, props, ...children) => ({ ...props, children })
  };
  const [label, rows] = new Function(...Object.keys(scope), `${code}\nreturn menu.children;`)(...Object.values(scope));
  return { label: label.children.filter(Boolean).join(""), row: (item) => rows.find((row) => row?.key === item) };
}

test("hidden Codex cannot replace the last visible radial button", async () => {
  const raw = { ...selections, radialLauncherItems: ["codex", "browser"] };
  const available = new Set();
  const menu = await renderRadialMenu(raw, filterUnavailableProviders(raw, available), available);
  assert.equal(menu.row("browser").disabled, true);
  assert.equal(menu.row("note").disabled, false);
});

test("hidden Codex occupies a radial slot without blocking removal of a visible button", async () => {
  const raw = { ...selections, radialLauncherItems: [...DEFAULT_RADIAL_LAUNCHER_ITEMS] };
  const available = new Set(AGENT_PROVIDERS.filter((id) => id !== "codex"));
  const menu = await renderRadialMenu(raw, filterUnavailableProviders(raw, available), available);
  assert.equal(menu.label, "8/8 · Visible: 7");
  assert.equal(menu.row("kimi").disabled, true);
  assert.equal(menu.row("browser").disabled, false);
});

test("a rejected override leaves the previous availability confirmed", async () => {
  const save = deferred();
  const app = await createAppSettingsHandlers(
    () => save.promise,
    async () => ({ availability: { claude: true }, settings: claudeOnly }),
    async () => ({ claude: true })
  );
  await app.recheckAgentClis();
  app.emitSettingsChanged(selections);
  assert.deepEqual(app.settings(), claudeOnly);
  const saving = app.persistSettings({ providerCliOverrides: {} });
  assert.equal((await app.radialMenu()).label, "5/8");
  save.reject(new Error("write failed"));
  await assert.rejects(saving, /write failed/);
  app.emitSettingsChanged(selections);
  assert.equal((await app.radialMenu()).label, "5/8");
  assert.deepEqual(app.toasts, []);
  assert.equal(app.limitsResets(), 2);
});

test("a rejected override resyncs settings and availability after a partial main update", async () => {
  const providerCliOverrides = { codex: "/opt/bin/codex" };
  const stored = { ...selections, providerCliOverrides };
  const app = await createAppSettingsHandlers(
    async () => { throw new Error("limits refresh failed"); },
    async () => ({ availability: { claude: true }, settings: claudeOnly }),
    async () => ({ claude: true, codex: true }),
    async () => stored
  );
  await app.recheckAgentClis();
  await assert.rejects(app.persistSettings({ providerCliOverrides }), /limits refresh failed/);
  assert.deepEqual(app.settings(), stored);
  assert.equal((await app.radialMenu()).label, "6/8");
  assert.deepEqual(app.toasts, []);
  assert.equal(app.limitsResets(), 2);
});

test("a rejected override warns and preserves selections when availability also rejects", async () => {
  const app = await createAppSettingsHandlers(
    async () => { throw new Error("write failed"); },
    async () => ({ availability: { claude: true }, settings: claudeOnly }),
    async () => { throw new Error("availability unavailable"); }
  );
  await app.recheckAgentClis();
  await assert.rejects(app.persistSettings({ providerCliOverrides: {} }), /write failed/);
  assert.deepEqual(app.toasts, ["agentCliRecheckFailed"]);
  app.emitSettingsChanged(selections);
  assert.equal((await app.radialMenu()).label, "6/8 · Visible: 5");
});

test("a failed availability read keeps the confirmed override and hidden Codex through a radial edit", async () => {
  let stored = claudeOnly;
  const reading = deferred();
  const availability = deferred();
  const app = await createAppSettingsHandlers(
    async (patch) => (stored = filterUnavailableProviders({ ...stored, ...patch }, new Set(["claude", "codex"]))),
    async () => ({ availability: { claude: true }, settings: stored }),
    () => { reading.resolve(); return availability.promise; }
  );
  await app.recheckAgentClis();
  const providerCliOverrides = { codex: "/opt/bin/codex" };
  const saving = app.persistSettings({ providerCliOverrides });
  await reading.promise;
  assert.deepEqual(app.applied, [claudeOnly, { ...claudeOnly, providerCliOverrides }]);

  await app.persistSettings({ radialLauncherItems: [...DEFAULT_RADIAL_LAUNCHER_ITEMS] });
  assert.deepEqual(app.settings().radialLauncherItems, claudeOnly.radialLauncherItems);
  assert.ok(stored.radialLauncherItems.includes("codex"));
  assert.equal((await app.radialMenu()).label, "6/8 · Visible: 5");
  availability.reject(new Error("availability unavailable"));
  await saving;
  assert.deepEqual(app.toasts, ["agentCliRecheckFailed"]);

  let patch;
  const menu = await app.radialMenu((next) => { patch = next; });
  assert.equal(menu.row("browser").disabled, false);
  menu.row("browser").onClick();
  await app.persistSettings(patch);
  assert.ok(!stored.radialLauncherItems.includes("browser"));
  assert.ok(stored.radialLauncherItems.includes("codex"));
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

test("SettingsPanel queues CLI overrides, preserves dirty drafts and rolls back failed saves", async () => {
  const panel = await readFile(new URL("../src/renderer/src/features/settings/SettingsPanel.tsx", import.meta.url), "utf8");
  const start = panel.indexOf("const [cliOverrideDrafts,");
  const end = panel.indexOf("const changeAgentDefaultProfile =", start);
  assert.ok(start >= 0 && end > start, "expected the CLI override queue in SettingsPanel");
  const { code } = transformSync(panel.slice(start, end), { loader: "ts", target: "esnext" });
  const settings = { providerCliOverrides: {} };
  const saves = [];
  const first = deferred();
  const second = deferred();
  let drafts;
  let syncDrafts;
  const scope = {
    settings, AGENT_PROVIDERS,
    useState(init) {
      drafts = init();
      return [drafts, (update) => { drafts = update(drafts); }];
    },
    useRef: (current) => ({ current }),
    useEffect: (effect) => { syncDrafts = effect; },
    onSaveCliOverrides: async (overrides) => {
      saves.push({ ...overrides });
      if (saves.length === 1) return first.promise;
      if (saves.length === 2) return second.promise;
      return !("opencode" in overrides);
    }
  };
  const { commit, queue, saved, dirty } = new Function(...Object.keys(scope), `${code}
    return { commit: commitProviderCliOverride, queue: cliOverrideQueueRef,
      saved: savedCliOverridesRef, dirty: dirtyCliOverrideProvidersRef };`)(...Object.values(scope));
  syncDrafts();

  const codex = "/opt/bin/codex";
  const claude = "/opt/bin/claude";
  commit("codex", codex);
  const codexSave = queue.current;
  await Promise.resolve();
  assert.deepEqual(saves, [{ codex }]);
  commit("claude", claude);
  dirty.current.add("kimi");
  drafts = { ...drafts, kimi: "/unfinished/kimi" };
  await Promise.resolve();
  assert.deepEqual(saves, [{ codex }], "Claude must wait for Codex");
  first.resolve(true);
  await codexSave;
  assert.deepEqual(saves, [{ codex }, { codex, claude }]);
  settings.providerCliOverrides = { codex };
  syncDrafts();
  assert.equal(drafts.kimi, "/unfinished/kimi");
  second.resolve(true);
  await queue.current;
  assert.deepEqual(saved.current, { codex, claude });

  const opencode = "/opt/bin/opencode";
  commit("opencode", opencode);
  assert.equal(drafts.opencode, opencode);
  await queue.current;
  assert.deepEqual(saves[2], { codex, claude, opencode });
  assert.deepEqual(saved.current, { codex, claude });
  assert.equal(drafts.opencode, "");
  const qwen = "/opt/bin/qwen";
  commit("qwen", qwen);
  await queue.current;
  assert.deepEqual(saves[3], { codex, claude, qwen });
});

test("SettingsPanel preserves a newer queued override with the same path when an earlier save fails", async () => {
  const panel = await readFile(new URL("../src/renderer/src/features/settings/SettingsPanel.tsx", import.meta.url), "utf8");
  const start = panel.indexOf("const [cliOverrideDrafts,");
  const end = panel.indexOf("const changeAgentDefaultProfile =", start);
  const { code } = transformSync(panel.slice(start, end), { loader: "ts", target: "esnext" });
  const settings = { providerCliOverrides: {} };
  const pendingSaves = [deferred(), deferred(), deferred()];
  const saves = [];
  let drafts;
  let syncDrafts;
  const scope = {
    settings, AGENT_PROVIDERS,
    useState(init) {
      drafts = init();
      return [drafts, (update) => { drafts = update(drafts); }];
    },
    useRef: (current) => ({ current }),
    useEffect: (effect) => { syncDrafts = effect; },
    onSaveCliOverrides: async (overrides) => {
      saves.push({ ...overrides });
      return pendingSaves[saves.length - 1].promise;
    }
  };
  const { commit, queue, saved } = new Function(...Object.keys(scope), `${code}
    return { commit: commitProviderCliOverride, queue: cliOverrideQueueRef, saved: savedCliOverridesRef };`)(...Object.values(scope));
  syncDrafts();

  commit("codex", "/a");
  const firstSave = queue.current;
  commit("codex", "/b");
  commit("codex", "/a");
  assert.equal(drafts.codex, "/a");

  pendingSaves[0].resolve(false);
  await firstSave;
  assert.equal(drafts.codex, "/a", "failed earlier /a must not roll back newer queued /a");
  syncDrafts();
  assert.equal(drafts.codex, "/a", "newer queued /a must remain pending across settings sync");

  pendingSaves[1].resolve(true);
  pendingSaves[2].resolve(true);
  await queue.current;
  assert.deepEqual(saves, [{ codex: "/a" }, { codex: "/b" }, { codex: "/a" }]);
  assert.deepEqual(saved.current, { codex: "/a" });
  assert.equal(drafts.codex, "/a");
});

test("a rejected override skips settings.get when a newer locale save starts during availability recovery", async () => {
  const reading = deferred();
  const availability = deferred();
  let getCalls = 0;
  const app = await createAppSettingsHandlers(
    async (patch) => {
      if ("providerCliOverrides" in patch) throw new Error("override rejected");
      return { ...selections, ...patch };
    },
    undefined,
    () => { reading.resolve(); return availability.promise; },
    async () => { getCalls++; return { ...selections, locale: "en" }; }
  );
  const rejected = assert.rejects(
    app.persistSettings({ providerCliOverrides: { codex: "/opt/bin/codex" } }),
    /override rejected/
  );
  await reading.promise;
  await app.persistSettings({ locale: "ru" });
  availability.resolve({ codex: true, claude: true });
  await rejected;
  assert.equal(getCalls, 0);
  assert.equal(app.settings().locale, "ru");
});
