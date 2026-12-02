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
  history = recordProjectLaunch(history, "/projects/1/./", undefined, 20, "linux");
  assert.equal(history.length, 15);
  assert.equal(history[0].path, "/projects/1/.");
  assert.equal(history[0].favorite, true);
  history = recordProjectLaunch(history, "/projects/1", undefined, 10, "linux");
  assert.equal(history[0].lastLaunchedAt, 20);
  history = history.map((entry) => entry.path === "/projects/1/." ? { ...entry, favorite: false } : entry);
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
  assert.equal(projectFolderName("/other/link/./.", "linux"), "link");
  assert.equal(projectFolderName("C:\\Projects\\Link\\.\\", "win32"), "Link");
  assert.equal(projectFolderName("/other/link/..", "linux"), "..");
  assert.equal(projectEnvironmentKey(a), projectEnvironmentKey({ ...a, options: { host: "one" } }));
  let windows = recordProjectLaunch([], "C:\\Projects\\App", undefined, 1, "windows");
  windows[0].favorite = true;
  windows = recordProjectLaunch(windows, "c:/projects/app/", undefined, 2, "windows");
  assert.equal(windows.length, 1);
  assert.equal(windows[0].path, "c:/projects/app");
  assert.equal(windows[0].favorite, true);
  assert.equal(windows[0].lastLaunchedAt, 2);
  const loadedWindows = normalizeProjectHistory([
    { path: "C:\\Projects\\App", favorite: true, lastLaunchedAt: 1 },
    { path: "c:/projects/app", favorite: false, lastLaunchedAt: 2 }
  ], "win32");
  assert.equal(loadedWindows.length, 1);
  assert.equal(loadedWindows[0].favorite, true);
  assert.equal(loadedWindows[0].lastLaunchedAt, 2);
  const parentWindows = recordProjectLaunch([], "C:/link/..", undefined, 3, "win32");
  assert.equal(parentWindows[0].path, "C:/link/..");
  const dottedWindows = recordProjectLaunch(windows, "C:\\Projects\\App\\.", undefined, 4, "win32");
  assert.equal(dottedWindows.length, 1);
  assert.equal(dottedWindows[0].favorite, true);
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
    history = recordProjectLaunch(history, path + separator + ".", a, 3, platform);
    history = recordProjectLaunch(history, path + separator, b, 2, platform);
    assert.equal(history.length, 2);
    assert.equal(history[0].path, path + separator + ".");
    assert.equal(history[0].favorite, true);
    assert.equal(history[0].lastLaunchedAt, 3);
    const duplicates = normalizeProjectHistory([
      { ...history[0], path: path + separator, lastLaunchedAt: 4, favorite: false },
      { ...history[0], path, lastLaunchedAt: 3, favorite: true },
      history[1]
    ], platform);
    assert.equal(duplicates.length, 2);
    assert.equal(duplicates[0].favorite, true);
    assert.equal(duplicates[0].lastLaunchedAt, 4);
  }
  for (const [platform, rootPath, repeated] of [["linux", "/", "///"], ["win32", "C:/", "C://"]]) {
    let roots = recordProjectLaunch([], rootPath, a, 1, platform);
    roots[0].favorite = true;
    roots = recordProjectLaunch(roots, repeated, a, 2, platform);
    assert.equal(roots.length, 1);
    assert.equal(roots[0].path, rootPath);
    assert.equal(roots[0].favorite, true);
    assert.equal(normalizeProjectHistory(roots, platform).length, 1);
  }
  const posix = recordProjectLaunch([], "/same/name\\", a, 1, "linux");
  assert.equal(posix[0].path, "/same/name\\");
  for (const [platform, root, dotted] of [["linux", "/", "/."], ["win32", "C:\\", "C:\\."]]) {
    let history = recordProjectLaunch([], root, undefined, 1, platform);
    history[0].favorite = true;
    history = recordProjectLaunch(history, dotted, undefined, 2, platform);
    assert.equal(history.length, 1);
    assert.equal(history[0].favorite, true);
  }
});

test("local identity removes internal dots and duplicate separators without resolving parent components", () => {
  for (const [platform, first, second, parent, expected] of [
    ["linux", "/projects/app", "/projects//./app", "/projects/link/../app", "/projects//./app"],
    ["win32", "C:\\Projects\\App", "c:/projects//./app", "C:/projects/link/../app", "c:/projects//./app"]
  ]) {
    let history = recordProjectLaunch([], first, undefined, 1, platform);
    history[0].favorite = true;
    history = recordProjectLaunch(history, second, undefined, 2, platform);
    assert.equal(history.length, 1);
    assert.equal(history[0].path, expected);
    assert.equal(history[0].favorite, true);
    history = recordProjectLaunch(history, parent, undefined, 3, platform);
    assert.equal(history.length, 2);
  }
  const environment = { pluginId: "example.env", kind: "host" };
  let history = recordProjectLaunch([], "/projects/app", environment, 1, "linux");
  history = recordProjectLaunch(history, "/projects//./app", environment, 2, "linux");
  assert.equal(history.length, 2);
});

test("saved local paths keep parent components until the filesystem resolves them", () => {
  const history = normalizeProjectHistory([{ path: "/work/link/..", lastLaunchedAt: 1, favorite: true }], "linux");
  assert.equal(history[0].path, "/work/link/..");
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
