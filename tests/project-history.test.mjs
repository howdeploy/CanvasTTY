import assert from "node:assert/strict";
import test from "node:test";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SettingsStore } from "../src/main/services/SettingsStore.ts";
import { normalizeProjectHistory, recordProjectLaunch } from "../src/main/services/projectHistory.ts";
import { projectEnvironmentKey, projectFolderName, projectHistoryKey } from "../src/shared/projectHistory.ts";
import { pickDuoSettings } from "../src/shared/duoDocument.ts";

test("recent launches deduplicate, reorder and preserve favorites without a history limit", () => {
  let history = [];
  for (let n = 1; n <= 15; n++) history = recordProjectLaunch(history, `/projects/${n}`, undefined, n, "linux");
  history = history.map((entry) => entry.path === "/projects/1" ? { ...entry, favorite: true } : entry);
  history = recordProjectLaunch(history, "/projects/1/.", undefined, 20, "linux");
  assert.equal(history.length, 15);
  assert.equal(history[0].path, "/projects/1");
  assert.equal(history[0].favorite, true);
  history = recordProjectLaunch(history, "/projects/1", undefined, 10, "linux");
  assert.equal(history[0].lastLaunchedAt, 20);
  history = history.map((entry) => entry.path === "/projects/1" ? { ...entry, favorite: false } : entry);
  assert.equal(history.filter((entry) => !entry.favorite)[0].lastLaunchedAt, 20);
});

test("identities use full paths and environment options, with platform-aware local paths", () => {
  const a = { pluginId: "example.env", kind: "host", options: { host: "one" } };
  const b = { pluginId: "example.env", kind: "host", options: { host: "two" } };
  let history = recordProjectLaunch([], "/same/name", undefined, 1, "linux");
  history = recordProjectLaunch(history, "/other/name", undefined, 2, "linux");
  history = recordProjectLaunch(history, "/same/name", a, 3, "linux");
  history = recordProjectLaunch(history, "/same/name", b, 4, "linux");
  assert.equal(history.length, 4);
  assert.equal(new Set(history.map(projectHistoryKey)).size, 4);
  assert.doesNotMatch(JSON.stringify(history), /\"one\"|\"two\"/);
  assert.equal(projectFolderName("/other/name/", "linux"), "name");
  assert.equal(projectEnvironmentKey(a), projectEnvironmentKey({ ...a, options: { host: "one" } }));
  let windows = recordProjectLaunch([], "C:\\Projects\\App", undefined, 1, "windows");
  windows = recordProjectLaunch(windows, "c:\\projects\\app\\", undefined, 2, "windows");
  assert.equal(windows.length, 1);
  assert.equal(windows[0].lastLaunchedAt, 2);
  let posix = recordProjectLaunch([], "/project\\name", undefined, 1, "linux");
  posix = recordProjectLaunch(posix, "/project/name", undefined, 2, "linux");
  assert.equal(posix.length, 2);
});

test("environment projects merge trailing separators while preserving favorites and distinct environments", () => {
  const a = { pluginId: "example.env", kind: "host", options: { host: "one" } };
  const b = { pluginId: "example.env", kind: "host", options: { host: "two" } };
  for (const [platform, path, separator] of [["linux", "/same/name", "/"], ["win32", "C:\\same\\name", "\\"]]) {
    let history = recordProjectLaunch([], path, a, 1, platform);
    history[0].favorite = true;
    history = recordProjectLaunch(history, path + separator, a, 3, platform);
    history = recordProjectLaunch(history, path + separator, b, 2, platform);
    assert.equal(history.length, 2);
    assert.equal(history[0].path, path);
    assert.equal(history[0].favorite, true);
    assert.equal(history[0].lastLaunchedAt, 3);
    const duplicates = normalizeProjectHistory([
      { ...history[0], path: path + separator, lastLaunchedAt: 4, favorite: false },
      { ...history[0], lastLaunchedAt: 3, favorite: true },
      history[1]
    ], platform);
    assert.equal(duplicates.length, 2);
    assert.equal(duplicates[0].favorite, true);
    assert.equal(duplicates[0].lastLaunchedAt, 4);
  }
  const root = recordProjectLaunch([], "/", a, 1, "linux");
  assert.equal(root[0].path, "/");
  const posix = recordProjectLaunch([], "/same/name\\", a, 1, "linux");
  assert.equal(posix[0].path, "/same/name\\");
});

test("invalid saved entries are discarded without dropping temporarily missing folders", () => {
  const history = normalizeProjectHistory([
    { path: "/missing/project", lastLaunchedAt: 1, favorite: true },
    { path: "relative", lastLaunchedAt: 2, favorite: false },
    { path: "/bad", lastLaunchedAt: -1, favorite: false },
    { path: "/bad", lastLaunchedAt: 3, favorite: "yes" },
    { path: "/bad", lastLaunchedAt: 3, favorite: false, environment: { pluginId: "p", kind: "k", options: { x: {} } } }
  ], "linux");
  assert.deepEqual(history, [{ path: "/missing/project", lastLaunchedAt: 1, favorite: true }]);
});

test("old settings load empty and queued history survives reload without entering Duo settings", async (t) => {
  const root = await mkdtemp(join(tmpdir(), "canvastty-project-history-"));
  t.after(() => rm(root, { recursive: true, force: true }));
  await writeFile(join(root, "settings.json"), JSON.stringify({ lastDirectory: "/old" }));
  const store = new SettingsStore(root, "en", "linux");
  assert.deepEqual((await store.load()).projectHistory, []);
  await store.updateLatest((latest) => ({ projectHistory: recordProjectLaunch(latest.projectHistory, "/missing", undefined, 100, "linux") }));
  const restored = await new SettingsStore(root, "en", "linux").load();
  assert.equal(restored.lastDirectory, "/old");
  assert.equal(restored.projectHistory[0].path, "/missing");
  assert.equal("projectHistory" in pickDuoSettings(restored), false);
});
