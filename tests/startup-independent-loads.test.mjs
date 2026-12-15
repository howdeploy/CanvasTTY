/**
 * initializeServices() (src/main/index.ts) starts five persistence loads that read no state from
 * one another: SettingsStore, SkinRegistry, PixelSkinPackRegistry and PluginManager, each rooted
 * in its own subfolder of userDataPath. Awaiting them one after another only adds their latencies
 * together before the renderer's application surface can load; they belong in one Promise.all.
 */
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { stripTypeScriptTypes } from "node:module";
import { runInNewContext } from "node:vm";
import test from "node:test";

const mainPath = new URL("../src/main/index.ts", import.meta.url);

async function persistenceStartup() {
  const source = await readFile(mainPath, "utf8");
  const start = source.indexOf("async function initializeServices(");
  const end = source.indexOf('protocol.handle("canvastty-plugin"', start);
  assert.ok(start >= 0 && end > start, "run the real initialization through its persistence barrier");
  const started = [];
  const loads = {};
  const store = (name, method) => function () {
    let resolve, reject;
    const promise = new Promise((done, fail) => { resolve = done; reject = fail; });
    loads[name] = { resolve, reject };
    return {
      [method](resolveAvailability) {
        started.push(name);
        if (name === "settings") loads.settings.resolveAvailability = resolveAvailability;
        return promise;
      },
      get: () => ({})
    };
  };
  const context = {
    session: { defaultSession: {
      setPermissionRequestHandler() {}, setPermissionCheckHandler() {}, setDevicePermissionHandler() {}
    } },
    providerClis: null,
    buildProviderCliRegistry: () => ({ setOverrides(overrides) { this.overrides = overrides; } }),
    providerCliAvailability: registry => ({ codex: registry.overrides?.codex === "/custom/my-codex" }),
    resolveHermesHomeDirectory: () => "/fixture/hermes",
    DEFAULT_HERMES_PROFILE: "default",
    listHermesProfiles: (home) => [{ name: "default", home, label: "default" }],
    resolveKimiHomeDirectory: () => "/fixture/kimi",
    recoverHermesConfigurationOnStartup() {},
    recoverKimiConfigurationOnStartup() {},
    HermesHudService: class {},
    hermesHudService: null,
    app: { getPath: () => "/fixture/user-data", getAppPath:()=>"/fixture/app", getLocale: () => "en" },
    process: { platform: "linux" },
    join:(...parts)=>parts.join("/"),
    editMenuLocale: null,
    pluginManager: null,
    SettingsStore: store("settings", "load"),
    SkinRegistry: store("borders", "initialize"),
    PixelSkinPackRegistry: store("pixel", "initialize"),
    WallpaperRegistry: store("wallpapers", "initialize"),
    PluginManager: store("plugins", "load")
  };
  const initialize = runInNewContext(`${stripTypeScriptTypes(`${source.slice(start, end)}\n}`)}; initializeServices`, context);
  return { initialize, started, loads };
}

test("initializeServices starts every independent load before waiting and propagates a load failure", async () => {
  const startup = await persistenceStartup();
  let finished = false;
  const running = startup.initialize({}).then(() => { finished = true; });
  assert.deepEqual(startup.started.toSorted(), ["borders", "pixel", "plugins", "settings", "wallpapers"]);
  const availability = startup.loads.settings.resolveAvailability({ codex: "/custom/my-codex" });
  assert.equal(availability.codex, true, "settings.load must see availability with the saved CLI path");
  startup.loads.settings.resolve();
  startup.loads.borders.resolve();
  startup.loads.pixel.resolve();
  startup.loads.wallpapers.resolve();
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(finished, false, "initialization must wait for the last store");
  startup.loads.plugins.resolve();
  await running;
  assert.equal(finished, true);

  const failed = await persistenceStartup();
  const failure = new Error("plugin state could not be read");
  const rejected = assert.rejects(failed.initialize({}), (error) => error === failure);
  assert.deepEqual(failed.started.toSorted(), ["borders", "pixel", "plugins", "settings", "wallpapers"]);
  failed.loads.plugins.reject(failure);
  for (const name of ["settings", "borders", "pixel", "wallpapers"]) failed.loads[name].resolve();
  await rejected;
});
