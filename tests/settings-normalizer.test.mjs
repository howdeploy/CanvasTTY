import assert from "node:assert/strict";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { normalizeHomeTime } from "../src/shared/homeTime.ts";
import { keyboardPresetShortcuts } from "../src/shared/contracts.ts";
import { createProviderCliRegistry, providerCliAvailability } from "../src/main/services/providerCliRegistry.ts";
import {
  normalizeHomeGridSize,
  normalizeHomeLayout,
  normalizeSettings,
  SettingsStore
} from "../src/main/services/SettingsStore.ts";

const fallback = {
  locale: "en",
  sessionRestoreMode: "off",
  persistCanvasRegions: true,
  persistStickyNotes: true,
  palette: "sage",
  homeAccentPreset: "classic",
  homeAccentColors: {
    clock: "#D8E1C5",
    launcher: "#B8CF99",
    browser: "#9CC7DC",
    settings: "#D5A2C9",
    media: "#D5A2C9"
  },
  sessionRowColorMode: "status",
  homeLauncherProviders: ["codex", "claude", "qwen", "kimi", "opencode", "hermes", "grok", "omp", "pi", "cursor", "minimax", "devin", "antigravity"],
  homeLimitProviders: ["codex", "claude", "qwen", "kimi", "opencode", "grok", "antigravity"],
  canvasLauncherItems: ["codex", "claude", "qwen", "opencode", "terminal"],
  radialLauncherItems: ["codex", "claude", "qwen", "opencode", "note", "terminal", "browser", "settings"],
  radialLauncherEnabled: false,
  agentLifecycleHooksEnabled: true,
  uiScale: 1,
  canvasColor: "sage",
  canvasBackground: "none",
  pattern: "dots",
  terminalBorderSkin: "classic",
  terminalBackground: "none",
  terminalBackgroundBrightness: 45,
  terminalBackgroundContrast: 100,
  terminalBackgroundSaturation: 100,
  terminalBackgroundPaused: false,
  terminalBackgroundSpeed: 1,
  terminalBackgroundScale: 100,
  terminalBackgroundOffsetX: 0,
  terminalBackgroundOffsetY: 0,
  terminalBackgroundReadability: true,
  terminalBackgroundReadabilityStrength: 86,
  terminalBackgroundPauseOnOutput: false,
  terminalBackgroundSynchronized: false,
  terminalBackgroundPauseInactive: false,
  terminalBackgroundOverrides: {},
  terminalBackgroundPresets: [],
  terminalBackgroundFavorites: [],
  terminalSkinDetail: "detailed",
  terminalSkinAnimationEnabled: true,
  appSkin: "classic",
  snapToGrid: true,
  invertTerminalWheel: false,
  invertCanvasWheel: false,
  edgePan: true,
  edgePanSpeed: "normal",
  zoomSensitivity: "normal",
  canvasWheelCaptureMode: "key",
  useScrollWheelToZoom: false,
  canvasWheelOverride: "Meta",
  canvasNavigationOverride: "Alt",
  focusActivation: "off",
  hoverFocus: false,
  hoverFocusSpeed: "normal",
  showShortcutHints: true,
  minimapPlacement: "top-right",
  minimapInteractionMode: "click",
  shortcutHintsPlacement: "bottom-right",
  canvasControlsPlacement: "bottom-left",
  shortcuts: { home: "Home", renameWindow: "F2", toggleFullscreen: "Meta+F" },
  mediaPath: null,
  mediaFit: "cover",
  lastDirectory: "/",
  acknowledgedDangerousProfiles: [],
  homeGridSize: { columns: 16, rows: 12 },
  homeLayout: [
    { widgetId: "core.clock", column: 0, row: 0, columnSpan: 10, rowSpan: 6 },
    { widgetId: "core.settings", column: 10, row: 6, columnSpan: 2, rowSpan: 2 }
  ],
  canvasRegions: [],
  stickyNotes: [],
  pluginCanvas: [],
  browserCanvas: null,
  browserAgentAccess: true,
  browserShowAgentPresence: true,
  browserRestoreTabs: true,
  browserPauseHiddenTabs: true,
  browserOverlapSnapshotFps: 30
};

test("named copy presets migrate and persist without changing custom bindings", async () => {
  for (const [platform, preset, savedCopy, expectedCopy] of [
    ["win32", "windows", "Ctrl+Shift+C", "Ctrl+C"],
    ["linux", "linux", "Ctrl+C", "Ctrl+Shift+C"],
    ["win32", "custom", "Ctrl+Shift+C", "Ctrl+Shift+C"],
    ["win32", "windows", "F9", "F9"]
  ]) {
    const dir = await mkdtemp(join(tmpdir(), "canvastty-copy-preset-"));
    try {
      const store = new SettingsStore(dir, "en", platform);
      await store.load();
      assert.equal(store.get().shortcuts.terminalCopy, platform === "win32" ? "Ctrl+C" : "Ctrl+Shift+C");
      const settings = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
      settings.keyboardPreset = preset;
      settings.shortcuts.terminalCopy = savedCopy;
      await writeFile(join(dir, "settings.json"), JSON.stringify(settings));
      const restored = await new SettingsStore(dir, "en", platform).load();
      assert.deepEqual(restored.shortcuts, { ...settings.shortcuts, terminalCopy: expectedCopy });
      assert.equal(restored.keyboardPreset, preset);
      const persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
      assert.equal(persisted.shortcuts.terminalCopy, expectedCopy);
    } finally {
      await rm(dir, { recursive: true, force: true });
    }
  }
});

test("appearance shortcut migration frees F8 without replacing customized bindings or design", async () => {
  const oldShortcuts = { ...keyboardPresetShortcuts("linux"), momEntered: "F8" };
  delete oldShortcuts.disableDesign;
  for (const [shortcuts, overrides, expected] of [
    [oldShortcuts, {}, ["Shift+F6", "Shift+F7"]],
    [{ ...oldShortcuts, momEntered: "F12" }, {}, ["F12", "Shift+F7"]],
    [{ ...oldShortcuts, momEntered: "" }, {}, ["", "Shift+F7"]],
    [{ ...oldShortcuts, terminalSearch: "Shift+F6", terminalPaste: "Shift+F7" }, {}, ["", ""]],
    [oldShortcuts, { canvasNavigationOverride: "Shift+F6", canvasWheelOverride: "Shift+F7" }, ["", ""]]
  ]) {
    const dir = await mkdtemp(join(tmpdir(), "canvastty-appearance-shortcuts-"));
    try {
      await writeFile(join(dir, "settings.json"), JSON.stringify({
        ...fallback, settingsVersion: 21, keyboardPreset: "custom", shortcuts,
        appSkin: "midnight", terminalBorderSkin: "sakura", terminalBackground: "lantern-lake",
        baseProtectionEnabled: false, agentIsolation: "off", invertTerminalWheel: true,
        ...overrides
      }));
      const store = new SettingsStore(dir, "en", "linux");
      const loaded = await store.load();
      assert.equal(loaded.shortcuts.momEntered, expected[0]);
      assert.equal(loaded.shortcuts.disableDesign, expected[1]);
      for (const [action, binding] of Object.entries(shortcuts)) {
        if (action !== "momEntered") assert.equal(loaded.shortcuts[action], binding);
      }
      for (const [field, binding] of Object.entries(overrides)) assert.equal(loaded[field], binding);
      assert.equal(loaded.appSkin, "midnight");
      assert.equal(loaded.terminalBorderSkin, "sakura");
      assert.equal(loaded.terminalBackground, "lantern-lake");
      assert.equal(loaded.baseProtectionEnabled, false);
      assert.equal(loaded.agentIsolation, "off");
      assert.equal(loaded.invertTerminalWheel, true);
      const persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
      assert.equal(persisted.settingsVersion, 22);
      assert.deepEqual(persisted.shortcuts, loaded.shortcuts);
      // A deliberate rebind after migration must survive the next application launch.
      await store.update({ shortcuts: { ...loaded.shortcuts, momEntered: "F8" } });
      assert.equal((await new SettingsStore(dir, "en", "linux").load()).shortcuts.momEntered, "F8");
    } finally {
      await rm(dir, { recursive: true, force: true });
    }
  }
});

test("new profiles default to the centered new clock while existing profiles without homeClockDesign keep classic", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-clock-design-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const fresh = new SettingsStore(dir, "en");
  const initial = await fresh.load();
  assert.equal(initial.homeClockDesign, "new");
  const clock = normalizeHomeTime(initial.homeTime);
  assert.equal(clock.centerClock, true);
  assert.equal(clock.showTimers, false);
  assert.equal(fresh.isNewProfile, true);
  assert.equal((await fresh.update({ homeClockDesign: "classic" })).homeClockDesign, "classic");

  const reopened = new SettingsStore(dir, "en");
  assert.equal((await reopened.load()).homeClockDesign, "classic");
  assert.equal(reopened.isNewProfile, false);

  await writeFile(join(dir, "settings.json"), JSON.stringify({ locale: "en", homeClockFont: "pixel" }));
  const existing = new SettingsStore(dir, "en");
  const settings = await existing.load();
  assert.equal(settings.homeClockDesign, "classic");
  assert.equal(settings.homeClockFont, "pixel");
  assert.equal(existing.isNewProfile, false);
});

test("protection and wheel inversion default off while explicit choices survive reload on every platform", async (t) => {
  for (const platform of ["linux", "darwin", "win32"]) {
    const dir = await mkdtemp(join(tmpdir(), "canvastty-protection-opt-in-"));
    t.after(() => rm(dir, { recursive: true, force: true }));
    const store = new SettingsStore(dir, "en", platform);
    assert.equal(store.get().baseProtectionEnabled, false, `${platform}: constructor`);
    assert.equal(store.get().agentIsolation, "off", `${platform}: constructor`);
    assert.equal(store.get().invertTerminalWheel, false, `${platform}: constructor`);
    assert.equal(store.get().invertCanvasWheel, false, `${platform}: constructor`);
    const fresh = await store.load();
    assert.equal(fresh.baseProtectionEnabled, false, `${platform}: fresh profile`);
    assert.equal(fresh.agentIsolation, "off", `${platform}: fresh profile`);
    assert.equal(fresh.invertTerminalWheel, false, `${platform}: fresh profile`);
    assert.equal(fresh.invertCanvasWheel, false, `${platform}: fresh profile`);

    for (const protection of [{}, { baseProtectionEnabled: "true", agentIsolation: true,
      invertTerminalWheel: "true", invertCanvasWheel: "true" }]) {
      await writeFile(join(dir, "settings.json"), JSON.stringify({ settingsVersion: 0, ...protection }));
      const legacy = await new SettingsStore(dir, "en", platform).load();
      assert.equal(legacy.baseProtectionEnabled, false, `${platform}: legacy profile`);
      assert.equal(legacy.agentIsolation, "off", `${platform}: legacy profile`);
      assert.equal(legacy.invertTerminalWheel, false, `${platform}: legacy profile`);
      assert.equal(legacy.invertCanvasWheel, false, `${platform}: legacy profile`);
      const persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
      assert.equal(persisted.baseProtectionEnabled, false);
      assert.equal(persisted.agentIsolation, "off");
      assert.equal(persisted.invertTerminalWheel, false);
      assert.equal(persisted.invertCanvasWheel, false);
    }

    const restored = new SettingsStore(dir, "en", platform);
    await restored.load();
    for (const [enabled, isolation] of [[true, "on"], [false, "off"]]) {
      await restored.update({ baseProtectionEnabled: enabled, agentIsolation: isolation,
        invertTerminalWheel: enabled, invertCanvasWheel: enabled });
      const reloaded = await new SettingsStore(dir, "en", platform).load();
      assert.equal(reloaded.baseProtectionEnabled, enabled, `${platform}: explicit choice`);
      assert.equal(reloaded.agentIsolation, isolation, `${platform}: explicit choice`);
      assert.equal(reloaded.invertTerminalWheel, enabled, `${platform}: explicit choice`);
      assert.equal(reloaded.invertCanvasWheel, enabled, `${platform}: explicit choice`);
    }
  }
});

test("persists ASCII scene settings and rejects invalid scene paths and brightness", () => {
  const valid = normalizeSettings({ terminalBackground: "lantern-lake", terminalBackgroundBrightness: 70, terminalBackgroundPaused: true }, fallback);
  assert.equal(valid.terminalBackground, "lantern-lake");
  assert.equal(valid.terminalBackgroundBrightness, 70);
  assert.equal(valid.terminalBackgroundPaused, true);
  for (const value of ["../../remote", "https://example.com/art.js", null, 42]) {
    assert.equal(normalizeSettings({ terminalBackground: value }, fallback).terminalBackground, "none");
  }
  assert.equal(normalizeSettings({ terminalBackgroundBrightness: Infinity }, fallback).terminalBackgroundBrightness, 45);
  assert.equal(normalizeSettings({ terminalBackgroundBrightness: -20 }, fallback).terminalBackgroundBrightness, 10);
  assert.equal(normalizeSettings({ terminalBackgroundBrightness: 150 }, fallback).terminalBackgroundBrightness, 100);
  const legacy = normalizeSettings({}, fallback);
  assert.equal(legacy.terminalBackground, "none");
  assert.equal(legacy.terminalBackgroundPaused, false);
  assert.equal(legacy.terminalBackgroundReadability, true);
  assert.equal(normalizeSettings({ terminalBackgroundReadability: false }, fallback).terminalBackgroundReadability, false);
  assert.equal(normalizeSettings({ terminalBackgroundReadability: true }, fallback).terminalBackgroundReadability, true);
  assert.equal(normalizeSettings({ terminalBackgroundReadability: "off" }, fallback).terminalBackgroundReadability, true);
});

test("background scale and position validate old settings and persist independently of speed", async () => {
  const defaults = normalizeSettings({}, fallback);
  assert.equal(defaults.terminalBackgroundScale, 100);
  assert.equal(defaults.terminalBackgroundOffsetX, 0);
  assert.equal(defaults.terminalBackgroundOffsetY, 0);
  const invalid = normalizeSettings({ terminalBackgroundScale: NaN, terminalBackgroundOffsetX: Infinity, terminalBackgroundOffsetY: "down" }, fallback);
  assert.equal(invalid.terminalBackgroundScale, 100);
  assert.equal(invalid.terminalBackgroundOffsetX, 0);
  assert.equal(invalid.terminalBackgroundOffsetY, 0);
  const clamped = normalizeSettings({ terminalBackgroundScale: 999, terminalBackgroundOffsetX: -99, terminalBackgroundOffsetY: 99 }, fallback);
  assert.equal(clamped.terminalBackgroundScale, 300);
  assert.equal(clamped.terminalBackgroundOffsetX, -50);
  assert.equal(clamped.terminalBackgroundOffsetY, 50);
  assert.equal(normalizeSettings({ terminalBackgroundScale: -1 }, fallback).terminalBackgroundScale, 25);
  const dir = await mkdtemp(join(tmpdir(), "canvastty-background-transform-"));
  try {
    const store = new SettingsStore(dir, "en");
    await store.update({ terminalBackgroundScale: 175, terminalBackgroundOffsetX: -20, terminalBackgroundOffsetY: 15, terminalBackgroundSpeed: 0.5 });
    const restored = await new SettingsStore(dir, "en").load();
    assert.equal(restored.terminalBackgroundScale, 175);
    assert.equal(restored.terminalBackgroundOffsetX, -20);
    assert.equal(restored.terminalBackgroundOffsetY, 15);
    await store.update({ terminalBackgroundScale: 100, terminalBackgroundOffsetX: 0, terminalBackgroundOffsetY: 0 });
    assert.equal((await new SettingsStore(dir, "en").load()).terminalBackgroundSpeed, 0.5);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("background speed defaults to 1x, clamps invalid input and survives restart while paused", async () => {
  assert.equal(normalizeSettings({}, fallback).terminalBackgroundSpeed, 1);
  for (const value of [NaN, Infinity, "fast", null]) {
    assert.equal(normalizeSettings({ terminalBackgroundSpeed: value }, fallback).terminalBackgroundSpeed, 1);
  }
  assert.equal(normalizeSettings({ terminalBackgroundSpeed: -1 }, fallback).terminalBackgroundSpeed, 0.25);
  assert.equal(normalizeSettings({ terminalBackgroundSpeed: 10 }, fallback).terminalBackgroundSpeed, 2);
  const dir = await mkdtemp(join(tmpdir(), "canvastty-background-speed-"));
  try {
    const store = new SettingsStore(dir, "en");
    await store.update({ terminalBackgroundSpeed: 0.5, terminalBackgroundPaused: true });
    const restored = await new SettingsStore(dir, "en").load();
    assert.equal(restored.terminalBackgroundSpeed, 0.5);
    assert.equal(restored.terminalBackgroundPaused, true);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("favorite backgrounds are validated, deduplicated and persist without changing the active scene", async () => {
  assert.deepEqual(normalizeSettings({ terminalBackgroundFavorites: ["aurora-fjord", "none", "../../bad", "aurora-fjord", 1, "donut"] }, fallback).terminalBackgroundFavorites,
    ["aurora-fjord", "donut"]);
  assert.deepEqual(normalizeSettings({}, fallback).terminalBackgroundFavorites, []);
  assert.deepEqual(normalizeSettings({ terminalBackgroundFavorites: "donut" }, fallback).terminalBackgroundFavorites, []);
  const dir = await mkdtemp(join(tmpdir(), "canvastty-background-favorites-"));
  try {
    const store = new SettingsStore(dir, "en");
    await store.update({ terminalBackground: "aurora-fjord", terminalBackgroundFavorites: ["donut"] });
    const restored = await new SettingsStore(dir, "en").load();
    assert.deepEqual(restored.terminalBackgroundFavorites, ["donut"]);
    assert.equal(restored.terminalBackground, "aurora-fjord");
    await store.update({ terminalBackgroundFavorites: [] });
    assert.deepEqual((await new SettingsStore(dir, "en").load()).terminalBackgroundFavorites, []);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("background readability survives reload and background changes", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-background-readability-"));
  try {
    const store = new SettingsStore(dir, "en");
    await store.update({ terminalBackground: "aurora-fjord", terminalBackgroundReadability: false });
    assert.equal((await new SettingsStore(dir, "en").load()).terminalBackgroundReadability, false);
    await store.update({ terminalBackground: "none" });
    assert.equal((await new SettingsStore(dir, "en").load()).terminalBackgroundReadability, false);
    await store.update({ terminalBackgroundReadability: true });
    assert.equal((await new SettingsStore(dir, "en").load()).terminalBackgroundReadability, true);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("keeps valid wheel, edge pan, zoom, and focus values", () => {
  const normalized = normalizeSettings(
    {
      invertTerminalWheel: false,
      invertCanvasWheel: true,
      edgePan: false,
      edgePanSpeed: "fast",
      zoomSensitivity: "slow",
      canvasWheelCaptureMode: "always",
      minimapInteractionMode: "drag",
      hoverFocus: true,
      hoverFocusSpeed: "fast"
    },
    fallback
  );
  assert.equal(normalized.invertTerminalWheel, false);
  assert.equal(normalized.invertCanvasWheel, true);
  assert.equal(normalized.edgePan, false);
  assert.equal(normalized.edgePanSpeed, "fast");
  assert.equal(normalized.zoomSensitivity, "slow");
  assert.equal(normalized.canvasWheelCaptureMode, "always");
  assert.equal(normalized.minimapInteractionMode, "drag");
  assert.equal(normalized.hoverFocus, true);
  assert.equal(normalized.hoverFocusSpeed, "fast");
});

test("falls back when edge pan and zoom values are garbage", () => {
  const normalized = normalizeSettings(
    { edgePan: "yes", edgePanSpeed: "warp", zoomSensitivity: 11 },
    fallback
  );
  assert.equal(normalized.edgePan, fallback.edgePan);
  assert.equal(normalized.edgePanSpeed, fallback.edgePanSpeed);
  assert.equal(normalized.zoomSensitivity, fallback.zoomSensitivity);
  assert.equal(normalized.canvasWheelCaptureMode, fallback.canvasWheelCaptureMode);
  assert.equal(normalized.invertTerminalWheel, fallback.invertTerminalWheel);
  assert.equal(normalized.invertCanvasWheel, fallback.invertCanvasWheel);
  assert.equal(normalized.focusActivation, fallback.focusActivation);
  assert.equal(normalized.hoverFocus, fallback.hoverFocus);
  assert.equal(normalized.hoverFocusSpeed, fallback.hoverFocusSpeed);
  assert.equal(normalized.showShortcutHints, fallback.showShortcutHints);
  assert.equal(normalized.sessionRowColorMode, fallback.sessionRowColorMode);
  assert.equal(normalized.minimapPlacement, fallback.minimapPlacement);
  assert.equal(normalized.minimapInteractionMode, fallback.minimapInteractionMode);
  assert.equal(normalized.shortcutHintsPlacement, fallback.shortcutHintsPlacement);
  assert.equal(normalized.canvasControlsPlacement, fallback.canvasControlsPlacement);
  assert.deepEqual(normalized.shortcuts, fallback.shortcuts);
});

test("older settings files without the new keys inherit defaults", () => {
  const normalized = normalizeSettings({ locale: "ru", snapToGrid: false }, fallback);
  assert.equal(normalized.locale, "ru");
  assert.equal(normalized.snapToGrid, false);
  assert.equal(normalized.homeAccentPreset, fallback.homeAccentPreset);
  assert.deepEqual(normalized.homeAccentColors, fallback.homeAccentColors);
  assert.equal(normalized.sessionRowColorMode, fallback.sessionRowColorMode);
  assert.deepEqual(normalized.homeLauncherProviders, fallback.homeLauncherProviders);
  assert.deepEqual(normalized.homeLimitProviders, fallback.homeLimitProviders);
  assert.equal(normalized.canvasColor, fallback.canvasColor);
  assert.equal(normalized.terminalBorderSkin, "classic");
  assert.equal(normalized.appSkin, "classic");
  assert.equal(normalized.edgePan, fallback.edgePan);
  assert.equal(normalized.edgePanSpeed, fallback.edgePanSpeed);
  assert.equal(normalized.zoomSensitivity, fallback.zoomSensitivity);
  assert.equal(normalized.canvasWheelCaptureMode, fallback.canvasWheelCaptureMode);
  assert.equal(normalized.invertTerminalWheel, fallback.invertTerminalWheel);
  assert.equal(normalized.invertCanvasWheel, fallback.invertCanvasWheel);
  assert.equal(normalized.hoverFocus, fallback.hoverFocus);
  assert.equal(normalized.hoverFocusSpeed, fallback.hoverFocusSpeed);
  assert.equal(normalized.agentLifecycleHooksEnabled, true);
  assert.equal(normalized.persistCanvasRegions, true);
  assert.equal(normalized.persistStickyNotes, true);
});

test("terminal border skin accepts supported choices and rejects unknown values", () => {
  for (const skin of ["classic", "minimal", "glass", "cyber", "nord", "gradient", "cybercore", "titanium", "retro", "sakura", "matrix", "forest-cabin", "gold-black", "cat", "gothic-eclipse"]) {
    assert.equal(normalizeSettings({ terminalBorderSkin: skin }, fallback).terminalBorderSkin, skin);
  }
  assert.equal(normalizeSettings({ terminalBorderSkin: "custom:aurora" }, fallback).terminalBorderSkin, "custom:aurora");
  for (const skin of ["custom:", "custom:Bad", "custom:two words", "custom:../escape", "custom:a/b", `custom:${"a".repeat(49)}`]) {
    assert.equal(normalizeSettings({ terminalBorderSkin: skin }, fallback).terminalBorderSkin, "classic");
  }
  assert.equal(normalizeSettings({ terminalBorderSkin: "unknown" }, fallback).terminalBorderSkin, "classic");
  assert.equal(normalizeSettings({ terminalBorderSkin: "botanical" }, fallback).terminalBorderSkin, "classic");
});

test("terminal skin animation setting is boolean and persists independently of the selected skin", async () => {
  assert.equal(normalizeSettings({ terminalSkinDetail: "minimal" }, fallback).terminalSkinDetail, "minimal");
  assert.equal(normalizeSettings({ terminalSkinDetail: "master" }, fallback).terminalSkinDetail, "detailed");
  assert.equal(normalizeSettings({ terminalSkinAnimationEnabled: false }, fallback).terminalSkinAnimationEnabled, false);
  assert.equal(normalizeSettings({ terminalSkinAnimationEnabled: "false" }, fallback).terminalSkinAnimationEnabled, true);
  const dir = await mkdtemp(join(tmpdir(), "canvastty-skin-motion-"));
  try {
    const store = new SettingsStore(dir, "en");
    await store.update({ terminalBorderSkin: "sakura", terminalSkinDetail: "minimal", terminalSkinAnimationEnabled: false });
    const restored = await new SettingsStore(dir, "en").load();
    assert.equal(restored.terminalBorderSkin, "sakura");
    assert.equal(restored.terminalSkinDetail, "minimal");
    assert.equal(restored.terminalSkinAnimationEnabled, false);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("canvas backgrounds migrate once and persist independently of terminal borders", async () => {
  const pixel = "pixel:12345678-1234-1234-1234-123456789abc";
  for (const skin of ["sakura", "matrix", "forest-cabin", "gold-black", "cat", "gothic-eclipse", pixel]) {
    assert.equal(normalizeSettings({ terminalBorderSkin: skin }, fallback).canvasBackground, skin);
    assert.equal(normalizeSettings({ terminalBorderSkin: skin, canvasBackground: "none" }, fallback).canvasBackground, "none");
    assert.equal(normalizeSettings({ terminalBorderSkin: "classic", canvasBackground: skin }, fallback).canvasBackground, skin);
  }
  for (const invalid of ["glass", "custom:aurora", "pixel:bad", "../background.png", null, 1]) {
    assert.equal(normalizeSettings({ canvasBackground: invalid }, fallback).canvasBackground, "none");
  }
  const dir = await mkdtemp(join(tmpdir(), "canvastty-background-"));
  try {
    await writeFile(join(dir, "settings.json"), JSON.stringify({ terminalBorderSkin: "sakura" }));
    const store = new SettingsStore(dir, "en");
    assert.equal((await store.load()).canvasBackground, "sakura");
    assert.equal(JSON.parse(await readFile(join(dir, "settings.json"), "utf8")).canvasBackground, "sakura");
    await store.update({ terminalBorderSkin: "cat" });
    assert.equal((await new SettingsStore(dir, "en").load()).canvasBackground, "sakura");
    await store.update({ canvasBackground: pixel });
    assert.equal((await new SettingsStore(dir, "en").load()).terminalBorderSkin, "cat");
    await store.update({ canvasBackground: "none" });
    const restored = await new SettingsStore(dir, "en").load();
    assert.equal(restored.canvasBackground, "none");
    assert.equal(restored.terminalBorderSkin, "cat");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("application skin accepts supported choices and rejects unknown values", () => {
  for (const skin of ["classic", "atelier", "signal", "greenhouse", "midnight"]) {
    assert.equal(normalizeSettings({ appSkin: skin }, fallback).appSkin, skin);
  }
  assert.equal(normalizeSettings({ appSkin: "unknown" }, fallback).appSkin, "classic");
});

test("terminal border skin persists across settings reload", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-terminal-border-skin-"));
  try {
    const store = new SettingsStore(dir, "en");
    await store.update({ terminalBorderSkin: "cyber" });
    assert.equal(JSON.parse(await readFile(join(dir, "settings.json"), "utf8")).terminalBorderSkin, "cyber");
    assert.equal((await new SettingsStore(dir, "en").load()).terminalBorderSkin, "cyber");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("preserves an explicit lifecycle hook revocation", () => {
  const normalized = normalizeSettings({ agentLifecycleHooksEnabled: false }, fallback);
  assert.equal(normalized.agentLifecycleHooksEnabled, false);
});

test("terminal restore remains opt-in and canvas regions are bounded and normalized", () => {
  const normalized = normalizeSettings({
    restoreTerminalSessions: true,
    canvasRegions: [{
      id: "region-1",
      title: "  Backend  ",
      color: "#aabbcc",
      position: { x: 20, y: 30 },
      size: { width: 120, height: 9_000 }
    }]
  }, fallback);

  // The old on/off switch continued conversations, so "on" migrates to "continue".
  assert.equal(normalized.sessionRestoreMode, "continue");
  assert.deepEqual(normalized.canvasRegions, [{
    id: "region-1",
    title: "Backend",
    color: "#AABBCC",
    position: { x: 20, y: 30 },
    size: { width: 360, height: 9_000 }
  }]);
  const oversized = { ...normalized.canvasRegions[0], size: { width: 30_000, height: 30_000 } };
  assert.deepEqual(normalizeSettings({ canvasRegions: [oversized] }, fallback).canvasRegions[0].size,
    { width: 16_000, height: 12_000 });
  assert.equal(normalizeSettings({ restoreTerminalSessions: "yes" }, fallback).sessionRestoreMode, "off");
  assert.equal(normalizeSettings({ restoreTerminalSessions: false }, fallback).sessionRestoreMode, "off");
  assert.equal(normalizeSettings({ sessionRestoreMode: "reopen", restoreTerminalSessions: true }, fallback).sessionRestoreMode, "reopen");
  assert.equal(normalizeSettings({ sessionRestoreMode: "later" }, fallback).sessionRestoreMode, "off");
  assert.equal("restoreTerminalSessions" in normalized, false);
});

test("colored regions and notes use independent exit persistence gates", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-canvas-persistence-"));
  const region = {
    id: "region-persisted",
    title: "Work",
    color: "#AABBCC",
    position: { x: 20, y: 30 },
    size: { width: 14_000, height: 10_000 }
  };
  const note = {
    id: "note-persisted",
    text: "Current-session note",
    position: { x: 60, y: 80 },
    size: { width: 300, height: 220 }
  };

  try {
    const store = new SettingsStore(dir, "en");
    await store.load();
    await store.update({ canvasRegions: [region], stickyNotes: [note] });

    const liveAfterDisable = await store.update({
      persistCanvasRegions: false,
      persistStickyNotes: false
    });
    assert.deepEqual(liveAfterDisable.canvasRegions, [region]);
    assert.deepEqual(liveAfterDisable.stickyNotes, [note]);

    let persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.persistCanvasRegions, false);
    assert.equal(persisted.persistStickyNotes, false);
    assert.deepEqual(persisted.canvasRegions, []);
    assert.deepEqual(persisted.stickyNotes, []);

    const liveAfterRegionEnable = await store.update({ persistCanvasRegions: true });
    assert.deepEqual(liveAfterRegionEnable.canvasRegions, [region]);
    assert.deepEqual(liveAfterRegionEnable.stickyNotes, [note]);

    persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.deepEqual(persisted.canvasRegions, [region]);
    assert.deepEqual(persisted.stickyNotes, []);

    const restored = await new SettingsStore(dir, "en").load();
    assert.equal(restored.persistCanvasRegions, true);
    assert.equal(restored.persistStickyNotes, false);
    assert.deepEqual(restored.canvasRegions, [region]);
    assert.deepEqual(restored.stickyNotes, []);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("a failed settings save does not publish its value and a later update persists cleanly", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-failed-save-"));

  try {
    const store = new SettingsStore(dir, "en");
    await store.load();
    const persist = store.persist.bind(store);
    store.persist = async () => {
      throw new Error("synthetic settings write failure");
    };

    await assert.rejects(store.update({ palette: "night" }), /synthetic settings write failure/);
    assert.equal(store.get().palette, "sage");
    let persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.palette, "sage");

    store.persist = persist;
    await store.update({ locale: "ru" });

    persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.palette, "sage");
    assert.equal(persisted.locale, "ru");
    assert.equal(store.get().palette, "sage");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("concurrent settings updates keep their write-queue order", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-write-queue-"));

  try {
    const store = new SettingsStore(dir, "en");
    await store.load();

    await Promise.all([
      store.update({ palette: "night" }),
      store.update({ locale: "ru" })
    ]);

    const persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.palette, "night");
    assert.equal(persisted.locale, "ru");
    assert.equal(store.get().palette, "night");
    assert.equal(store.get().locale, "ru");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("normalizes HOME accents, Canvas colors, and the expanded pattern set", () => {
  const normalized = normalizeSettings({
    homeAccentPreset: "custom",
    homeAccentColors: {
      clock: "#102030",
      launcher: "#aabbcc",
      browser: "#334455",
      settings: "#DDEEFF",
      media: "#778899"
    },
    canvasColor: "slate",
    pattern: "rings"
  }, fallback);

  assert.equal(normalized.homeAccentPreset, "custom");
  assert.deepEqual(normalized.homeAccentColors, {
    clock: "#102030",
    launcher: "#AABBCC",
    browser: "#334455",
    settings: "#DDEEFF",
    media: "#778899"
  });
  assert.equal(normalized.canvasColor, "slate");
  assert.equal(normalized.pattern, "rings");

  const invalid = normalizeSettings({
    homeAccentPreset: "rainbow",
    homeAccentColors: {
      clock: "red",
      launcher: "#123",
      browser: "url(file:///tmp/nope)",
      settings: "#12345678",
      media: null
    },
    canvasColor: "transparent",
    pattern: "noise"
  }, fallback);
  assert.equal(invalid.homeAccentPreset, fallback.homeAccentPreset);
  assert.deepEqual(invalid.homeAccentColors, fallback.homeAccentColors);
  assert.equal(invalid.canvasColor, fallback.canvasColor);
  assert.equal(invalid.pattern, fallback.pattern);
});

test("normalizes the persisted session-row color mode", () => {
  assert.equal(normalizeSettings({ sessionRowColorMode: "monochrome" }, fallback).sessionRowColorMode, "monochrome");
  assert.equal(normalizeSettings({ sessionRowColorMode: "status" }, fallback).sessionRowColorMode, "status");
  assert.equal(normalizeSettings({ sessionRowColorMode: "rainbow" }, fallback).sessionRowColorMode, "status");
});

test("migrates legacy palette-backed Canvas colors to an independent concrete background", () => {
  assert.equal(normalizeSettings({ palette: "night", canvasColor: "palette" }, fallback).canvasColor, "night");
  assert.equal(normalizeSettings({ palette: "lilac" }, fallback).canvasColor, "lilac");
});

test("normalizes the HOME launcher provider selection in canonical order", () => {
  assert.deepEqual(
    normalizeSettings({ homeLauncherProviders: ["hermes", "opencode", "unknown", "hermes"] }, fallback)
      .homeLauncherProviders,
    ["opencode", "hermes"]
  );
  assert.deepEqual(normalizeSettings({ homeLauncherProviders: [] }, fallback).homeLauncherProviders, []);
  assert.deepEqual(
    normalizeSettings({ homeLauncherProviders: "codex" }, fallback).homeLauncherProviders,
    fallback.homeLauncherProviders
  );
});

test("normalizes the HOME limit provider selection independently in canonical order", () => {
  const normalized = normalizeSettings({
    homeLauncherProviders: ["grok"],
    homeLimitProviders: ["kimi", "unknown", "opencode", "codex", "kimi", "grok"]
  }, fallback);
  assert.deepEqual(normalized.homeLauncherProviders, ["grok"]);
  assert.deepEqual(normalized.homeLimitProviders, ["codex", "kimi", "opencode", "grok"]);
  assert.deepEqual(normalizeSettings({ homeLimitProviders: [] }, fallback).homeLimitProviders, []);
  assert.deepEqual(
    normalizeSettings({ homeLimitProviders: "kimi" }, fallback).homeLimitProviders,
    fallback.homeLimitProviders
  );
});

test("a persisted pre-Grok launcher subset gains Grok exactly once", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-grok-migration-"));
  try {
    await writeFile(join(dir, "settings.json"), JSON.stringify({
      ...fallback,
      homeLauncherProviders: ["codex", "kimi", "hermes"]
    }));
    const store = new SettingsStore(dir, "en");
    const loaded = await store.load();
    assert.deepEqual(loaded.homeLauncherProviders, ["codex", "kimi", "hermes", "grok", "omp", "pi", "cursor", "minimax", "devin", "antigravity"]);

    await store.update({ homeLauncherProviders: ["codex", "claude", "kimi", "opencode", "hermes"] });
    const reloaded = new SettingsStore(dir, "en");
    assert.deepEqual(
      (await reloaded.load()).homeLauncherProviders,
      ["codex", "claude", "kimi", "opencode", "hermes"]
    );
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("the pre-Qwen default selections gain Qwen while curated subsets remain unchanged", async () => {
  const defaultDir = await mkdtemp(join(tmpdir(), "canvastty-settings-qwen-default-"));
  const curatedDir = await mkdtemp(join(tmpdir(), "canvastty-settings-qwen-curated-"));
  try {
    const preQwen = {
      ...fallback,
      settingsVersion: 5,
      homeLauncherProviders: ["codex", "claude", "kimi", "opencode", "hermes", "grok"],
      homeLimitProviders: ["codex", "claude", "kimi", "opencode", "grok"]
    };
    await writeFile(join(defaultDir, "settings.json"), JSON.stringify(preQwen));
    const migrated = await new SettingsStore(defaultDir, "en").load();
    assert.deepEqual(migrated.homeLauncherProviders, fallback.homeLauncherProviders);
    assert.deepEqual(migrated.homeLimitProviders, fallback.homeLimitProviders);

    await writeFile(join(curatedDir, "settings.json"), JSON.stringify({
      ...preQwen,
      homeLauncherProviders: ["codex", "hermes"],
      homeLimitProviders: ["kimi"]
    }));
    const curated = await new SettingsStore(curatedDir, "en").load();
    assert.deepEqual(curated.homeLauncherProviders, ["codex", "hermes", "omp", "pi", "cursor", "minimax", "devin", "antigravity"]);
    assert.deepEqual(curated.homeLimitProviders, ["kimi"]);
  } finally {
    await Promise.all([
      rm(defaultDir, { recursive: true, force: true }),
      rm(curatedDir, { recursive: true, force: true })
    ]);
  }
});

test("the Qwen migration does not rerun the older expanded-limit migration", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-qwen-limit-subset-"));
  try {
    await writeFile(join(dir, "settings.json"), JSON.stringify({
      ...fallback,
      settingsVersion: 5,
      homeLimitProviders: ["codex", "claude", "kimi"]
    }));
    const loaded = await new SettingsStore(dir, "en").load();
    assert.deepEqual(loaded.homeLimitProviders, ["codex", "claude", "kimi"]);

    const persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.settingsVersion, 22);
    assert.equal(persisted.agentLifecycleHooksEnabled, true);
    assert.deepEqual(persisted.homeLimitProviders, ["codex", "claude", "kimi"]);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("the limit-display migration preserves a version-three launcher subset", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-limit-migration-"));
  try {
    await writeFile(join(dir, "settings.json"), JSON.stringify({
      ...fallback,
      settingsVersion: 3,
      homeLauncherProviders: ["codex", "kimi"],
      homeLimitProviders: ["codex", "claude", "kimi"]
    }));
    const store = new SettingsStore(dir, "en");
    const loaded = await store.load();
    assert.deepEqual(loaded.homeLauncherProviders, ["codex", "kimi", "omp", "pi", "cursor", "minimax", "devin", "antigravity"]);
    assert.deepEqual(loaded.homeLimitProviders, fallback.homeLimitProviders);

    const persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.settingsVersion, 22);
    assert.equal(persisted.agentLifecycleHooksEnabled, true);
    assert.deepEqual(persisted.homeLimitProviders, fallback.homeLimitProviders);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("the expanded limit migration preserves a curated version-four subset", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-limit-subset-migration-"));
  try {
    await writeFile(join(dir, "settings.json"), JSON.stringify({
      ...fallback,
      settingsVersion: 4,
      homeLimitProviders: ["kimi"]
    }));
    const loaded = await new SettingsStore(dir, "en").load();
    assert.deepEqual(loaded.homeLimitProviders, ["kimi"]);

    const persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.settingsVersion, 22);
    assert.equal(persisted.agentLifecycleHooksEnabled, true);
    assert.deepEqual(persisted.homeLimitProviders, ["kimi"]);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("the HOME limit selection persists without changing the launcher selection", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-limit-selection-"));
  try {
    const store = new SettingsStore(dir, "en");
    await store.load();
    await store.update({ homeLimitProviders: ["kimi"] });

    const reloaded = new SettingsStore(dir, "en");
    const loaded = await reloaded.load();
    assert.deepEqual(loaded.homeLimitProviders, ["kimi"]);
    assert.deepEqual(loaded.homeLauncherProviders, fallback.homeLauncherProviders);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("CLI availability permanently prunes all four selections and leaves reinstalled agents off", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-cli-availability-"));
  const available = Object.fromEntries(
    ["codex", "claude", "qwen", "kimi", "opencode", "hermes", "grok", "omp", "pi"]
      .map((provider) => [provider, provider === "codex"])
  );
  try {
    const fresh = new SettingsStore(dir, "en", "darwin", available);
    const defaults = await fresh.load();
    assert.deepEqual(defaults.homeLauncherProviders, ["codex"]);
    assert.deepEqual(defaults.homeLimitProviders, ["codex"]);
    assert.deepEqual(defaults.canvasLauncherItems, ["codex", "terminal"]);
    assert.deepEqual(defaults.radialLauncherItems, ["codex", "note", "terminal", "browser", "settings"]);

    await writeFile(join(dir, "settings.json"), JSON.stringify({ ...fallback, settingsVersion: 15 }));
    const existing = new SettingsStore(dir, "en", "darwin", available);
    const pruned = await existing.load();
    assert.deepEqual(pruned.homeLimitProviders, ["codex"]);
    assert.deepEqual(pruned.canvasLauncherItems, ["codex", "terminal"]);
    assert.deepEqual(JSON.parse(await readFile(join(dir, "settings.json"), "utf8")).homeLauncherProviders, ["codex"]);

    const afterInstall = await existing.setAvailableProviders({ ...available, claude: true });
    assert.deepEqual(afterInstall.homeLauncherProviders, ["codex"]);
    assert.deepEqual(afterInstall.homeLimitProviders, ["codex"]);
    await existing.update({ homeLimitProviders: ["codex", "claude"] });
    assert.deepEqual(existing.get().homeLimitProviders, ["codex", "claude"]);
    assert.deepEqual(existing.get().homeLauncherProviders, ["codex"]);
    await existing.update({ canvasLauncherItems: ["codex", "claude", "terminal"] });
    assert.deepEqual(existing.get().canvasLauncherItems, ["codex", "claude", "terminal"]);
    assert.deepEqual(existing.get().radialLauncherItems, ["codex", "note", "terminal", "browser", "settings"]);
    await existing.update({ radialLauncherItems: ["codex", "claude", "note", "terminal", "browser", "settings"] });
    assert.deepEqual(existing.get().radialLauncherItems, ["codex", "claude", "note", "terminal", "browser", "settings"]);
    assert.deepEqual(existing.get().homeLauncherProviders, ["codex"]);
    await existing.setAvailableProviders(available);
    assert.deepEqual(existing.get().homeLimitProviders, ["codex"]);
    assert.deepEqual(existing.get().canvasLauncherItems, ["codex", "terminal"]);
    assert.deepEqual(existing.get().radialLauncherItems, ["codex", "note", "terminal", "browser", "settings"]);
    const noneAvailable = Object.fromEntries(Object.keys(available).map((provider) => [provider, false]));
    await existing.setAvailableProviders(noneAvailable);
    assert.deepEqual(existing.get().homeLimitProviders, []);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("startup resolves saved CLI overrides before pruning all four provider selections", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-cli-override-"));
  try {
    const codex = "/custom/my-codex";
    const original = new SettingsStore(dir, "en", "linux");
    await original.load();
    await original.update({
      providerCliOverrides: { codex },
      homeLauncherProviders: ["codex", "claude"],
      homeLimitProviders: ["codex", "claude"],
      canvasLauncherItems: ["codex", "claude", "terminal"],
      radialLauncherItems: ["codex", "claude", "note"]
    });

    const registry = createProviderCliRegistry({
      platform: "linux",
      environment: { PATH: "/tools" },
      homeDirectory: "/test-home",
      directoryExists: () => true,
      inspectCandidate: (path) => path === codex ? null : "missing"
    });
    const initial = providerCliAvailability(registry);
    assert.equal(initial.codex, false);
    const reopened = new SettingsStore(dir, "en", "linux", initial);
    const loaded = await reopened.load((overrides) => {
      registry.setOverrides(overrides);
      return providerCliAvailability(registry);
    });

    function assertSelections(settings) {
      assert.deepEqual(settings.providerCliOverrides, { codex });
      assert.deepEqual(settings.homeLauncherProviders, ["codex"]);
      assert.deepEqual(settings.homeLimitProviders, ["codex"]);
      assert.deepEqual(settings.canvasLauncherItems, ["codex", "terminal"]);
      assert.deepEqual(settings.radialLauncherItems, ["codex", "note"]);
    }
    const readSettings = async () => JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assertSelections(loaded);
    assertSelections(await readSettings());
    assertSelections(await reopened.update({ locale: "ru" }));
    const saved = await readSettings();
    assert.equal(saved.locale, "ru");
    assertSelections(saved);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("OpenCode and Hermes dangerous-profile acknowledgements survive normalization", () => {
  const normalized = normalizeSettings({
    acknowledgedDangerousProfiles: ["opencode", "hermes", "unknown", "codex"]
  }, fallback);
  assert.deepEqual(normalized.acknowledgedDangerousProfiles, ["opencode", "hermes", "codex"]);
});

test("a non-object candidate yields the fallback wholesale", () => {
  assert.equal(normalizeSettings(null, fallback), fallback);
  assert.equal(normalizeSettings("settings", fallback), fallback);
});

test("fresh installs default to scroll pan and key-gated widget wheel input", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-"));
  try {
    const store = new SettingsStore(dir, "en");
    await store.load();
    assert.equal(store.get().edgePan, false);
    assert.equal(store.get().edgePanSpeed, "normal");
    assert.equal(store.get().zoomSensitivity, "normal");
    assert.equal(store.get().canvasWheelCaptureMode, "key");
    assert.equal(store.get().useScrollWheelToZoom, false);
    assert.equal(store.get().canvasWheelOverride, process.platform === "darwin" ? "Meta" : "Ctrl");
    assert.equal(store.get().canvasNavigationOverride, "Alt");
    assert.equal(store.get().invertTerminalWheel, false);
    assert.equal(store.get().invertCanvasWheel, false);
    assert.equal(store.get().focusActivation, "off");
    assert.equal(store.get().hoverFocus, false);
    assert.equal(store.get().hoverFocusSpeed, "normal");
    assert.equal(store.get().showShortcutHints, true);
    assert.equal(store.get().minimapPlacement, "top-right");
    assert.equal(store.get().minimapInteractionMode, "click");
    assert.equal(store.get().shortcutHintsPlacement, "bottom-right");
    assert.equal(store.get().canvasControlsPlacement, "bottom-left");
    assert.equal(store.get().homeAccentPreset, "classic");
    assert.equal(store.get().sessionRowColorMode, "status");
    assert.deepEqual(store.get().homeAccentColors, fallback.homeAccentColors);
    assert.deepEqual(store.get().homeLauncherProviders, fallback.homeLauncherProviders);
    assert.deepEqual(store.get().homeLimitProviders, fallback.homeLimitProviders);
    assert.equal(store.get().canvasColor, "sage");
    assert.equal(store.get().pattern, "dots");
    assert.deepEqual(store.get().homeGridSize, { columns: 16, rows: 12 });
    assert.equal(store.get().browserCanvas, null);
    assert.equal(store.get().browserAgentAccess, true);
    assert.equal(store.get().browserShowAgentPresence, true);
    assert.equal(store.get().browserRestoreTabs, true);
    assert.equal(store.get().persistCanvasRegions, true);
    assert.equal(store.get().persistStickyNotes, true);
    const preset = process.platform === "darwin" ? "macos" : process.platform === "win32" ? "windows" : "linux";
    assert.equal(store.get().keyboardPreset, preset);
    assert.deepEqual(store.get().shortcuts, keyboardPresetShortcuts(preset));
    const persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(Object.hasOwn(persisted, "zoomOverApplications"), false);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("fresh wheel capture binding follows the host platform", async () => {
  const macDir = await mkdtemp(join(tmpdir(), "canvastty-settings-mac-wheel-"));
  const otherDir = await mkdtemp(join(tmpdir(), "canvastty-settings-other-wheel-"));
  try {
    const mac = new SettingsStore(macDir, "en", "darwin");
    const other = new SettingsStore(otherDir, "en", "linux");
    await Promise.all([mac.load(), other.load()]);
    assert.equal(mac.get().canvasWheelOverride, "Meta");
    assert.equal(other.get().canvasWheelOverride, "Ctrl");
  } finally {
    await Promise.all([
      rm(macDir, { recursive: true, force: true }),
      rm(otherDir, { recursive: true, force: true })
    ]);
  }
});

test("existing profiles migrate minimap interaction to click and persist later changes", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-minimap-interaction-"));
  try {
    const legacy = { ...fallback, settingsVersion: 10 };
    delete legacy.minimapInteractionMode;
    await writeFile(join(dir, "settings.json"), JSON.stringify(legacy));

    const store = new SettingsStore(dir, "en");
    assert.equal((await store.load()).minimapInteractionMode, "click");
    let persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.settingsVersion, 22);
    assert.equal(persisted.minimapInteractionMode, "click");

    await store.update({ minimapInteractionMode: "drag" });
    const reloaded = new SettingsStore(dir, "en");
    assert.equal((await reloaded.load()).minimapInteractionMode, "drag");
    persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.minimapInteractionMode, "drag");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("existing settings migrate to wheel zoom and preserve legacy widget capture", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-migration-"));
  try {
    await writeFile(join(dir, "settings.json"), JSON.stringify({
      locale: "en",
      zoomOverApplications: false
    }), "utf8");

    const store = new SettingsStore(dir, "en");
    const migrated = await store.load();
    assert.equal(migrated.useScrollWheelToZoom, true);
    assert.equal(migrated.canvasWheelCaptureMode, "off");
    assert.equal(migrated.canvasNavigationOverride, "Alt");
    assert.equal(migrated.canvasWheelOverride, null);

    const persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.useScrollWheelToZoom, true);
    assert.equal(persisted.zoomOverApplications, false);
    assert.equal(persisted.canvasNavigationOverride, "Alt");
    assert.equal(persisted.canvasWheelOverride, null);
    assert.equal(persisted.homeAccentPreset, "classic");
    assert.deepEqual(persisted.homeLauncherProviders, fallback.homeLauncherProviders);
    assert.deepEqual(persisted.homeLimitProviders, fallback.homeLimitProviders);
    assert.equal(persisted.canvasColor, "sage");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("existing settings without the legacy key use key mode and keep the legacy key absent", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-legacy-wheel-"));
  try {
    await writeFile(join(dir, "settings.json"), JSON.stringify({ locale: "ru" }), "utf8");
    const store = new SettingsStore(dir, "ru");
    const migrated = await store.load();
    assert.equal(migrated.useScrollWheelToZoom, true);
    assert.equal(migrated.canvasWheelCaptureMode, "key");
    assert.equal(migrated.canvasWheelOverride, process.platform === "darwin" ? "Meta" : "Ctrl");

    const persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(Object.hasOwn(persisted, "zoomOverApplications"), false);

    await store.update({ palette: "night" });
    const updated = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(Object.hasOwn(updated, "zoomOverApplications"), false);

    await store.update({ canvasWheelCaptureMode: "always" });
    const explicitlyEnabled = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(explicitlyEnabled.zoomOverApplications, true);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("migration preserves an explicitly enabled legacy widget capture value", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-legacy-wheel-enabled-"));
  try {
    await writeFile(join(dir, "settings.json"), JSON.stringify({
      locale: "en",
      zoomOverApplications: true
    }), "utf8");

    const store = new SettingsStore(dir, "en");
    const migrated = await store.load();
    assert.equal(migrated.canvasWheelCaptureMode, "always");

    const persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.zoomOverApplications, true);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("legacy false with a valid wheel binding migrates to key mode", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-legacy-wheel-key-"));
  try {
    await writeFile(join(dir, "settings.json"), JSON.stringify({
      zoomOverApplications: false,
      canvasWheelOverride: "Alt"
    }), "utf8");
    const store = new SettingsStore(dir, "en", "darwin");
    const migrated = await store.load();
    assert.equal(migrated.canvasWheelCaptureMode, "key");
    assert.equal(migrated.canvasWheelOverride, "Alt");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("selecting Key without a saved binding assigns the platform default", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-wheel-key-default-"));
  try {
    await writeFile(join(dir, "settings.json"), JSON.stringify({
      zoomOverApplications: false,
      canvasWheelOverride: null
    }), "utf8");
    const store = new SettingsStore(dir, "en", "darwin");
    await store.load();
    assert.equal(store.get().canvasWheelCaptureMode, "off");
    await store.update({ canvasWheelCaptureMode: "key" });
    assert.equal(store.get().canvasWheelCaptureMode, "key");
    assert.equal(store.get().canvasWheelOverride, "Meta");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("invalid explicit key mode fails closed without replacing action shortcuts", () => {
  const normalized = normalizeSettings({
    canvasWheelCaptureMode: "key",
    canvasWheelOverride: "Meta+Space",
    shortcuts: { home: "Meta+Space", renameWindow: "F2" }
  }, fallback, "darwin");
  assert.equal(normalized.canvasWheelCaptureMode, "off");
  assert.equal(normalized.canvasWheelOverride, null);
  assert.deepEqual(normalized.shortcuts, { home: "Meta+Space", renameWindow: "F2", toggleFullscreen: "Meta+F" });
});

test("mode changes persist the compatible legacy boolean and preserve the hidden binding", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-settings-wheel-mode-"));
  try {
    const store = new SettingsStore(dir, "en", "darwin");
    await store.load();
    await store.update({ canvasWheelOverride: "Alt" });
    await store.update({ canvasWheelCaptureMode: "off" });
    assert.equal(store.get().canvasWheelOverride, "Alt");
    let persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.zoomOverApplications, false);

    await store.update({ canvasWheelCaptureMode: "always" });
    assert.equal(store.get().canvasWheelOverride, "Alt");
    persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.zoomOverApplications, true);

    await store.update({ canvasWheelCaptureMode: "key" });
    assert.equal(store.get().canvasWheelCaptureMode, "key");
    assert.equal(store.get().canvasWheelOverride, "Alt");
    persisted = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
    assert.equal(persisted.zoomOverApplications, false);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("browser overlap snapshots use only the supported refresh rates", () => {
  for (const rate of [0, 1, 3, 6, 12, 24, 30]) {
    assert.equal(normalizeSettings({ browserOverlapSnapshotFps: rate }, fallback).browserOverlapSnapshotFps, rate);
  }
  assert.equal(normalizeSettings({}, fallback).browserOverlapSnapshotFps, 30);
  for (const rate of [-1, 2, 60, "30", null]) {
    const previous = { ...fallback, browserOverlapSnapshotFps: 6 };
    assert.equal(normalizeSettings({ browserOverlapSnapshotFps: rate }, previous).browserOverlapSnapshotFps, 6);
  }
});

test("browser snapshot refresh rate defaults to 30 and persists the static preset", async () => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-snapshot-fps-"));
  try {
    const store = new SettingsStore(dir, "en");
    assert.equal(store.get().browserOverlapSnapshotFps, 30);
    await store.update({ browserOverlapSnapshotFps: 0 });
    const restored = new SettingsStore(dir, "en");
    assert.equal((await restored.load()).browserOverlapSnapshotFps, 0);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("normalizes browser agent access, indicators, and tab restore preferences", () => {
  const disabled = normalizeSettings({
    browserAgentAccess: false,
    browserShowAgentPresence: false,
    browserRestoreTabs: false,
    browserPauseHiddenTabs: false
  }, fallback);
  assert.equal(disabled.browserPauseHiddenTabs, false);
  assert.equal(disabled.browserAgentAccess, false);
  assert.equal(disabled.browserShowAgentPresence, false);
  assert.equal(disabled.browserRestoreTabs, false);

  const invalid = normalizeSettings({
    browserAgentAccess: "yes",
    browserShowAgentPresence: "sometimes",
    browserRestoreTabs: 1,
    browserPauseHiddenTabs: "off"
  }, fallback);
  assert.equal(invalid.browserPauseHiddenTabs, true, "pausing hidden tabs is on unless turned off");
  assert.equal(invalid.browserAgentAccess, true);
  assert.equal(invalid.browserShowAgentPresence, true);
  assert.equal(invalid.browserRestoreTabs, true);
});

test("normalizes the optional built-in browser canvas bounds", () => {
  assert.deepEqual(normalizeSettings({
    browserCanvas: { position: { x: 320, y: -40 }, size: { width: 900, height: 640 } }
  }, fallback).browserCanvas, {
    position: { x: 320, y: -40 }, size: { width: 900, height: 640 }
  });
  assert.deepEqual(normalizeSettings({
    browserCanvas: { position: { x: 0, y: 0 }, size: { width: 20, height: 9_000 } }
  }, fallback).browserCanvas?.size, { width: 560, height: 1_100 });
});

test("preserves narrow plugin canvas bounds for mascot cards", () => {
  const normalized = normalizeSettings({
    pluginCanvas: [{
      id: "instance-1",
      pluginId: "com.example.music",
      contributionId: "player",
      title: "Player",
      position: { x: 120, y: 80 },
      size: { width: 120, height: 90 }
    }]
  }, fallback);
  assert.deepEqual(normalized.pluginCanvas[0]?.size, { width: 128, height: 140 });
});

test("normalizes resizable Home boundaries within generous safety limits", () => {
  assert.deepEqual(normalizeHomeGridSize({ columns: 24, rows: 20 }), { columns: 24, rows: 20 });
  assert.deepEqual(normalizeHomeGridSize({ columns: 2, rows: 80 }), { columns: 12, rows: 36 });
  assert.deepEqual(normalizeHomeGridSize({ columns: "wide", rows: 20 }), { columns: 16, rows: 12 });
});

test("valid custom shortcuts survive normalization", () => {
  const normalized = normalizeSettings({
    focusActivation: "double",
    showShortcutHints: false,
    shortcuts: { home: "Ctrl+H", renameWindow: "Ctrl+Shift+R" }
  }, fallback);
  assert.equal(normalized.focusActivation, "double");
  assert.equal(normalized.showShortcutHints, false);
  assert.deepEqual(normalized.shortcuts, { home: "Ctrl+H", renameWindow: "Ctrl+Shift+R", toggleFullscreen: "Meta+F" });
});

test("fullscreen shortcuts migrate, retain custom bindings and reject conflicts", () => {
  assert.equal(normalizeSettings({ shortcuts: { home: "Home", renameWindow: "F2" } }, fallback).shortcuts.toggleFullscreen, "Meta+F");
  assert.equal(normalizeSettings({ shortcuts: { toggleFullscreen: "Ctrl+Shift+F" } }, fallback).shortcuts.toggleFullscreen, "Ctrl+Shift+F");
  assert.deepEqual(normalizeSettings({ shortcuts: { toggleFullscreen: "F2" } }, fallback).shortcuts, fallback.shortcuts);
});

test("mouse buttons survive action shortcut normalization", () => {
  const normalized = normalizeSettings({
    shortcuts: { home: "Mouse4", renameWindow: "Ctrl+Mouse5" }
  }, fallback);
  assert.deepEqual(normalized.shortcuts, { home: "Mouse4", renameWindow: "Ctrl+Mouse5", toggleFullscreen: "Meta+F" });
});

test("normalizes canvas overlay positions independently", () => {
  const normalized = normalizeSettings({
    minimapPlacement: "bottom-left",
    shortcutHintsPlacement: "top-left",
    canvasControlsPlacement: "top-right"
  }, fallback);
  assert.equal(normalized.minimapPlacement, "bottom-left");
  assert.equal(normalized.shortcutHintsPlacement, "top-left");
  assert.equal(normalized.canvasControlsPlacement, "top-right");

  const invalid = normalizeSettings({
    minimapPlacement: "center",
    shortcutHintsPlacement: null,
    canvasControlsPlacement: 42
  }, fallback);
  assert.equal(invalid.minimapPlacement, fallback.minimapPlacement);
  assert.equal(invalid.shortcutHintsPlacement, fallback.shortcutHintsPlacement);
  assert.equal(invalid.canvasControlsPlacement, fallback.canvasControlsPlacement);
});

test("normalizes minimap interaction independently", () => {
  assert.equal(normalizeSettings({ minimapInteractionMode: "drag" }, fallback).minimapInteractionMode, "drag");
  assert.equal(normalizeSettings({ minimapInteractionMode: "click" }, fallback).minimapInteractionMode, "click");
  assert.equal(normalizeSettings({ minimapInteractionMode: "pan" }, fallback).minimapInteractionMode, "click");
});

test("conflicting or malformed shortcuts fall back together", () => {
  assert.deepEqual(
    normalizeSettings({ shortcuts: { home: "F2", renameWindow: "F2" } }, fallback).shortcuts,
    fallback.shortcuts
  );
  assert.deepEqual(
    normalizeSettings({ shortcuts: { home: "???", renameWindow: "F2" } }, fallback).shortcuts,
    fallback.shortcuts
  );
});

test("normalization preserves action shortcuts and allows modifier-only navigation overrides", () => {
  const conflict = normalizeSettings({
    shortcuts: { home: "Alt+H", renameWindow: "F2" },
    canvasNavigationOverride: "Alt"
  }, fallback, "darwin");
  assert.deepEqual(conflict.shortcuts, { home: "Alt+H", renameWindow: "F2", toggleFullscreen: "Meta+F" });
  assert.equal(conflict.canvasNavigationOverride, "Alt");

  const reserved = normalizeSettings({ canvasNavigationOverride: "Meta" }, fallback, "darwin");
  assert.equal(reserved.canvasNavigationOverride, "Meta");
  assert.equal(normalizeSettings({ canvasNavigationOverride: null }, fallback).canvasNavigationOverride, null);

  const migratedConflict = normalizeSettings({
    shortcuts: { home: "Alt+H", renameWindow: "F2" }
  }, fallback, "darwin");
  assert.deepEqual(migratedConflict.shortcuts, { home: "Alt+H", renameWindow: "F2", toggleFullscreen: "Meta+F" });
  assert.equal(migratedConflict.canvasNavigationOverride, "Alt");
});

test("both overrides accept zoom modifiers without swallowing ordinary shortcuts", () => {
  const normalized = normalizeSettings({
    shortcuts: { home: "Meta+H", renameWindow: "F2" },
    canvasWheelOverride: "Meta",
    canvasNavigationOverride: "Meta"
  }, fallback, "darwin");
  assert.equal(normalized.canvasWheelOverride, "Meta");
  assert.equal(normalized.canvasNavigationOverride, "Meta");

  const conflictingChord = normalizeSettings({
    shortcuts: { home: "Meta+Space", renameWindow: "F2" },
    canvasWheelOverride: "Meta+Space"
  }, fallback, "darwin");
  assert.equal(conflictingChord.canvasWheelOverride, null);

  const mouseBindings = normalizeSettings({
    canvasWheelOverride: "Mouse4",
    canvasNavigationOverride: "Shift+Mouse5"
  }, fallback);
  assert.equal(mouseBindings.canvasWheelOverride, "Mouse4");
  assert.equal(mouseBindings.canvasNavigationOverride, "Shift+Mouse5");
});

test("inactive background pause accepts booleans and preserves the saved fallback", () => {
  assert.equal(normalizeSettings({ terminalBackgroundPauseInactive: true }, fallback).terminalBackgroundPauseInactive, true);
  assert.equal(normalizeSettings({ terminalBackgroundPauseInactive: false }, { ...fallback, terminalBackgroundPauseInactive: true }).terminalBackgroundPauseInactive, false);
  assert.equal(normalizeSettings({ terminalBackgroundPauseInactive: "true" }, fallback).terminalBackgroundPauseInactive, false);
  assert.equal(normalizeSettings({}, { ...fallback, terminalBackgroundPauseInactive: true }).terminalBackgroundPauseInactive, true);
});

test("a saved edge pan preference survives normalization", () => {
  const normalized = normalizeSettings({ edgePan: true, edgePanSpeed: "fast" }, fallback);
  assert.equal(normalized.edgePan, true);
  assert.equal(normalized.edgePanSpeed, "fast");
});

test("keeps a valid custom Home grid including plugin widgets", () => {
  const layout = normalizeHomeLayout([
    { widgetId: "core.clock", column: 0, row: 0, columnSpan: 8, rowSpan: 4 },
    { widgetId: "plugin:com.example.clock:weather", column: 8, row: 0, columnSpan: 4, rowSpan: 4 },
    { widgetId: "core.settings", column: 10, row: 6, columnSpan: 2, rowSpan: 2 }
  ]);

  assert.deepEqual(layout.map((item) => item.widgetId), [
    "core.clock",
    "plugin:com.example.clock:weather",
    "core.settings"
  ]);
});

test("drops overlapping Home placements and always preserves a Settings entry point", () => {
  const layout = normalizeHomeLayout([
    { widgetId: "core.clock", column: 0, row: 0, columnSpan: 12, rowSpan: 10 },
    { widgetId: "core.media", column: 0, row: 0, columnSpan: 2, rowSpan: 2 }
  ]);

  assert.deepEqual(layout.map((item) => item.widgetId), ["core.settings"]);
});

test("a provider recheck during a settings update does not write the settings without the update", async (t) => {
  const root = await mkdtemp(join(tmpdir(), "canvastty-settings-race-"));
  t.after(() => rm(root, { recursive: true, force: true }));
  const store = new SettingsStore(root, "en");
  await store.load();
  const providers = ["codex", "claude", "qwen", "kimi", "opencode", "hermes", "grok", "omp", "pi", "cursor", "minimax", "devin", "antigravity"];
  const availability = Object.fromEntries(providers.map((provider) => [provider, provider !== "grok"]));
  const updating = store.update({ palette: "night" });
  const rechecking = store.setAvailableProviders(availability);
  await Promise.all([updating, rechecking]);
  const memory = store.get();
  const disk = JSON.parse(await readFile(join(root, "settings.json"), "utf8"));
  assert.equal(memory.palette, "night");
  assert.equal(disk.palette, "night", "the file keeps the update");
  assert.equal(disk.homeLauncherProviders.includes("grok"), false);
  assert.deepEqual(disk.homeLauncherProviders, memory.homeLauncherProviders);
});

test("live wallpaper fit and pause settings validate and survive profile reload", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-live-settings-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const store = new SettingsStore(dir, "ru");
  await store.load();
  await store.update({ canvasBackgroundPaused: true, canvasBackgroundFit: "cover" });
  const settings = await new SettingsStore(dir, "ru").load();
  assert.equal(settings.canvasBackgroundPaused, true);
  assert.equal(settings.canvasBackgroundFit, "cover");
  assert.equal(normalizeSettings({ canvasBackgroundFit: "invalid" }, settings).canvasBackgroundFit, "cover");
  assert.equal(normalizeSettings({ canvasBackgroundPaused: "true" }, settings).canvasBackgroundPaused, true);
});

function overrideOnlyRegistry(codex) {
  return createProviderCliRegistry({
    platform: "linux",
    environment: { PATH: "/tools" },
    homeDirectory: "/test-home",
    directoryExists: () => true,
    inspectCandidate: (path) => path === codex ? null : "missing"
  });
}

function assertCodexSelected(settings) {
  for (const key of ["homeLauncherProviders", "homeLimitProviders", "canvasLauncherItems", "radialLauncherItems"]) {
    assert.ok(settings[key].includes("codex"), `${key} should contain codex`);
  }
}

test("a concurrent provider refresh uses the queued CLI override before pruning selections", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-cli-refresh-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const codex = "/custom/my-codex";
  const registry = overrideOnlyRegistry(codex);
  assert.equal(providerCliAvailability(registry).codex, false);
  const store = new SettingsStore(dir, "en", "linux");
  await store.load();
  await store.update({
    homeLauncherProviders: ["codex"],
    homeLimitProviders: ["codex"],
    canvasLauncherItems: ["codex", "terminal"],
    radialLauncherItems: ["codex", "note"]
  });

  const updating = store.update({ providerCliOverrides: { codex } });
  const refreshing = store.refreshAvailableProviders((overrides) => {
    registry.setOverrides(overrides);
    return providerCliAvailability(registry);
  });
  await Promise.all([updating, refreshing]);

  const disk = JSON.parse(await readFile(join(dir, "settings.json"), "utf8"));
  for (const settings of [store.get(), disk]) {
    assert.deepEqual(settings.providerCliOverrides, { codex });
    assertCodexSelected(settings);
  }
  const coherent = store.getWithAvailability();
  assert.equal(coherent.availability.codex, true);
  assert.equal(coherent.availability.claude, false);
  assert.deepEqual(coherent.settings, store.get());
});

test("load uses unfiltered defaults for missing canvas and radial lists before applying CLI availability", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "canvastty-cli-defaults-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const codex = "/custom/my-codex";
  await writeFile(join(dir, "settings.json"), JSON.stringify({
    providerCliOverrides: { codex },
    homeLauncherProviders: ["codex"],
    homeLimitProviders: ["codex"]
  }));
  const registry = overrideOnlyRegistry(codex);
  const initial = providerCliAvailability(registry);
  assert.equal(initial.codex, false);
  const store = new SettingsStore(dir, "en", "linux", initial);
  const loaded = await store.load((overrides) => {
    registry.setOverrides(overrides);
    return providerCliAvailability(registry);
  });
  assertCodexSelected(loaded);
});
