import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import * as fileSystem from "node:fs/promises";
import * as url from "node:url";
import * as paths from "node:path";
import * as crypto from "node:crypto";
import * as resourceReader from "../src/shared/readDuoResource.ts";
import * as agentAccountProfiles from "../src/shared/agentAccountProfiles.ts";
import * as projectHistory from "../src/shared/projectHistory.ts";
import * as projectHistoryService from "../src/main/services/projectHistory.ts";
import * as duoDocument from "../src/shared/duoDocument.ts";
import * as duoFiles from "../src/main/services/DuoFileTransferService.ts";
import { runInNewContext } from "node:vm";
import { transformSync } from "esbuild";
import test from "node:test";
import * as workspacePresetLayout from "../src/main/services/workspacePresetLayout.ts";
import { SettingsStore } from "../src/main/services/SettingsStore.ts";
import { TerminalManager } from "../src/main/services/TerminalManager.ts";
import { availableRegistry, fakeSpawner } from "./helpers/terminal.mjs";
import { WorkspacePresetStore } from "../src/main/services/WorkspacePresetStore.ts";
import { CanvasDuoService } from "../src/main/services/CanvasDuoService.ts";
import { tmpdir } from "node:os";
import * as contracts from "../src/shared/contracts.ts";
import { PluginBrowserOpenBroker } from "../src/main/ipc/PluginBrowserOpenBroker.ts";

const ipcPath = new URL("../src/main/ipc/registerIpc.ts", import.meta.url);
const senderGuard = /assertMainRenderer\(event, getMainWindow\)|if \(!?isMainRenderer\(event, getMainWindow\)/;

function handlerSource(source, channel) {
  const registrations = [...source.matchAll(/\bipcMain\.(?:handle|on)\(IPC\.(\w+),/g)];
  const index = registrations.findIndex((match) => match[1] === channel);
  assert.notEqual(index, -1, `${channel} handler is registered`);
  return source.slice(registrations[index].index, registrations[index + 1]?.index ?? source.length);
}

// Load the actual registration modules, as in the existing VM main-service tests.
// Unused service imports and Electron APIs are doubles; sender checks and callbacks are not replaced.
async function ipcModules({ platform = process.platform, shell = {}, dialog = {}, terminalFileEditor = {}, canvasHud = {}, userData = tmpdir(), DuoService = CanvasDuoService } = {}) {
  const unusedImports = [
    "../../shared/canvasNavigation", "../windowState", "../services/SkinRegistry",
    "../services/PixelSkinPackRegistry", "../services/AuthorThemeService", "../services/providerCliRegistry", "../services/LimitsService",
    "../services/browser/PluginBrowserOpenPolicy", "../../shared/externalUrl", "../services/homeMedia",
    "../services/agentAccountProfiles", "../services/terminalFileEditor", "../services/materials/materialClipboard.ts", "../services/materials/materialState.ts",
    "../services/hermesProfiles", "../services/hermesConfig"
  ];
  const imports = Object.fromEntries(unusedImports.map((name) => [name, {}]));
  Object.assign(imports, {
    "../services/DuoInvitation": {takeDuoInvitation:()=>undefined},
    "../services/DuoCanvasSurface": {DuoCanvasSurface:class{release(){}}},
    "../services/DuoDocumentService": {DuoDocumentService:class{clear(){}},setDuoAssetProxy(){},setDuoStorageReceiver(){}},
    "../services/DuoFileTransferService":duoFiles,
    "../../shared/duoDocument":duoDocument,
    "../../shared/readDuoResource":resourceReader,
    "../../shared/projectHistory": projectHistory,
    "../../shared/agentAccountProfiles": agentAccountProfiles,
    "node:os": { uptime: () => 100 },
    "../services/projectHistory": projectHistoryService,
    "node:path":paths,"node:crypto":crypto,
    electron: { shell, dialog, app: { getPath: () => userData, getVersion:()=>"1.8.7", once() {} } },
    "../services/workspacePresetLayout": workspacePresetLayout,
    "../services/WorkspacePresetStore": { WorkspacePresetStore },
    "../services/CanvasDuoService": { CanvasDuoService: DuoService }, "node:fs/promises": fileSystem, "node:url": url,
    "../services/terminalFileEditor": terminalFileEditor,
    "../../shared/contracts": contracts, "../../shared/contracts.ts": contracts,
    "./PluginBrowserOpenBroker": { PluginBrowserOpenBroker },
    "../services/browser/BrowserCanvasHud": canvasHud,
    "./desktopWindowIpc": { registerDesktopWindowIpc() {} },
    "./linuxDesktopWindowIpc": { registerLinuxDesktopWindowIpc() {} },
    "../services/systemFonts": { listSystemFonts: async () => [] },
    "node:child_process": { spawn: () => ({ on() {}, unref() {}, stdin: { on() {}, end() {} } }) }
  });
  const load = async (path) => {
    const { code } = transformSync(await readFile(path, "utf8"), { loader: "ts", format: "cjs", target: "es2022" });
    const module = { exports: {} };
    runInNewContext(code, {
      module, exports: module.exports, Error, URL, Buffer, process: { platform,arch:"x64",env:{} }, console, setTimeout, clearTimeout,
      require(name) {
        assert.ok(Object.hasOwn(imports, name), `unexpected IPC module import: ${name}`);
        return imports[name];
      }
    });
    return module.exports;
  };
  const main = await load(ipcPath);
  imports["./registerIpc"] = main;
  const material = await load(new URL("../src/main/ipc/registerMaterialIpc.ts", import.meta.url));
  return { ...main, ...material };
}

function rendererIdentity() {
  const webContents = { mainFrame: {} };
  const window = { webContents, isDestroyed: () => false };
  const event = { sender: webContents, senderFrame: webContents.mainFrame };
  return { window, event };
}

test("privileged browser IPC validates the trusted main renderer", async () => {
  const source = await readFile(ipcPath, "utf8");

  assert.match(source, /function assertMainRenderer/);
  assert.match(source, /event\.sender !== expected\.webContents/);
  assert.match(source, /event\.senderFrame !== expected\.webContents\.mainFrame/);

  for (const channel of [
    "browserGetState",
    "browserOpen",
    "browserClose",
    "browserNewTab",
    "browserSelectTab",
    "browserCloseTab",
    "browserTabAction",
    "browserNavigate",
    "browserBack",
    "browserForward",
    "browserReload",
    "browserFocus",
    "browserSetViewport",
    "browserRequestHudWindow",
    "browserSetHudLayout",
    "browserFocusHudPanel"
  ]) {
    assert.match(handlerSource(source, channel), senderGuard, `${channel} must validate its sender`);
  }
});

test("channels that change settings, plugins, secrets or terminals accept only the main renderer", async () => {
  const source = await readFile(ipcPath, "utf8");
  for (const channel of [
    "duoCommand",
    "duoDiagnostics",
    "workspacePresetsList",
    "workspacePresetsSave",
    "workspacePresetsRestore",
    "workspacePresetsRemove",
    "settingsUpdate",
    "settingsProjectFavorite",
    "settingsProjectEnvironment",
    "authorThemesApply",
    "mediaRead",
    "pluginsPreviewInstall",
    "pluginsInstall",
    "pluginsSetModules",
    "pluginsSetEnabled",
    "pluginsUninstall",
    "pluginsOpenExternal",
    "pluginsSecretsGet",
    "pluginsSecretsSet",
    "pluginsSecretsDelete",
    "providerSecretsStatus",
    "providerSecretsSet",
    "providerSecretsClear",
    "terminalOpenFile",
    "terminalCreate",
    "terminalRestart",
    "terminalInput",
    "terminalDispose",
    // Reads and window-level actions only the app's own renderer asks for.
    "clipboardRead",
    "clipboardWrite",
    "systemUptime",
    "settingsGet",
    "authorThemesList",
    "dialogPickDirectory",
    "dialogPickMedia",
    "limitsGet",
    "pluginsOpenCanvas",
    "pluginsOpenWindow",
    "pluginsStorageGet",
    "pluginsStorageSet",
    "pluginsMediaPickLibrary",
    "pluginsMediaListLibraries",
    "pluginsMediaScanLibrary",
    "pluginsMediaRevokeLibrary",
    "pluginsPlaylistsList",
    "pluginsPlaylistsRead",
    "pluginsPlaylistsWrite",
    "pluginsHermesHudStatus",
    "pluginsHermesHudOpen",
    "pluginsHermesHudClose",
    "terminalList",
    "terminalResize",
    "terminalBounds",
    "terminalRename",
    "terminalSetRestore",
    "terminalSetVisible",
    // The frameless window's own controls.
    "windowMinimize",
    "windowDisconnectOpenAni",
    "windowToggleMaximize",
    "windowClose",
    "windowGetState"
  ]) {
    assert.match(handlerSource(source, channel), senderGuard, `${channel} must validate its sender`);
  }
});

test("assertMainRenderer accepts only the live owner's main frame", async () => {
  const { assertMainRenderer } = await ipcModules();
  const { window, event } = rendererIdentity();
  assert.doesNotThrow(() => assertMainRenderer(event, () => window));
  for (const [name, input, owner] of [
    ["foreign sender", { ...event, sender: {} }, window],
    ["subframe", { ...event, senderFrame: {} }, window],
    ["missing frame", { ...event, senderFrame: null }, window],
    ["missing window", event, null],
    ["destroyed window", event, { ...window, isDestroyed: () => true }]
  ]) {
    assert.throws(() => assertMainRenderer(input, () => owner), /trusted CanvasTTY renderer/, name);
  }
});

test("registered privileged handlers refuse foreign frames before side effects", async () => {
  const calls = [];
  const record = (name) => (...args) => { calls.push([name, ...args]); return name; };
  const { registerIpc, registerMaterialIpc } = await ipcModules({ canvasHud: {
    requestBrowserCanvasHudWindow: record("requestHudWindow"),
    setBrowserCanvasHudLayout: record("setHudLayout"),
    focusBrowserCanvasHudPanel: record("focusHudPanel")
  } });
  const { window, event } = rendererIdentity();
  window.webContents.getZoomFactor = () => 1.25;
  const handlers = new Map();
  const listeners = new Map();
  const ipc = {
    handle(channel, callback) {
      assert.equal(handlers.has(channel), false, `duplicate handler: ${channel}`);
      handlers.set(channel, callback);
    },
    on(channel, callback) {
      assert.equal(listeners.has(channel), false, `duplicate listener: ${channel}`);
      listeners.set(channel, callback);
    }
  };
  registerIpc(ipc, {
    getMainWindow: () => window,
    settings: { get: () => ({}) },
    browser: { navigate: record("navigate") },
    terminals: { input: record("input"), configureProjectLaunch() {} }
  });
  registerMaterialIpc(ipc, {
    getMainWindow: () => window, materials: { addPaths: record("addPaths") }
  });
  const { IPC } = contracts;
  const diagnosticHandler=handlers.get(contracts.IPC.duoDiagnostics);
  for(const denied of [{...event,sender:{}},{...event,senderFrame:{}}])assert.throws(()=>diagnosticHandler(denied),/trusted CanvasTTY renderer/);
  const diagnosticReport=diagnosticHandler(event);
  assert.equal(diagnosticReport.formatVersion,1);
  assert.equal(diagnosticReport.context.appVersion,'1.8.7');
  assert.equal(diagnosticReport.events.length,0);
  const point = { x: 1, y: 2 };
  for (const [channel, name, args, fireAndForget] of [
    [IPC.browserNavigate, "navigate", ["tab", "https://example.test/"], false],
    [IPC.terminalInput, "input", ["terminal", "hello\r"], true],
    [IPC.materialsAddPaths, "addPaths", [["/work/design.png"], point], false]
  ]) {
    const callback = (fireAndForget ? listeners : handlers).get(channel);
    assert.equal(typeof callback, "function", `${channel} is actually registered`);
    for (const denied of [{ ...event, sender: {} }, { ...event, senderFrame: {} }]) {
      calls.length = 0;
      if (fireAndForget) await callback(denied, ...args);
      else await assert.rejects(async () => callback(denied, ...args), /trusted CanvasTTY renderer/);
      assert.deepEqual(calls, [], `${channel}: an untrusted frame never reaches the service`);
    }
    calls.length = 0;
    await callback(event, ...args);
    assert.deepEqual(calls, [[name, ...args, ...(fireAndForget ? [false] : [])]], `${channel}: the trusted frame still reaches the service once`);
  }

  const id = "shortcut-hints";
  const layout = [{ id, x: 20, y: 40, width: 50, height: 20 }];
  const requestHudWindow = handlers.get(IPC.browserRequestHudWindow);
  const setHudLayout = listeners.get(IPC.browserSetHudLayout);
  const focusHudPanel = handlers.get(IPC.browserFocusHudPanel);
  calls.length = 0;
  for (const denied of [{ ...event, sender: {} }, { ...event, senderFrame: {} }]) {
    assert.throws(() => requestHudWindow(denied, id), /trusted CanvasTTY renderer/);
    assert.throws(() => setHudLayout(denied, layout), /trusted CanvasTTY renderer/);
    assert.throws(() => focusHudPanel(denied, id), /trusted CanvasTTY renderer/);
  }
  assert.deepEqual(calls, [], "untrusted frames cannot create, position or focus HUD panels");
  requestHudWindow(event, id);
  setHudLayout(event, layout);
  focusHudPanel(event, id);
  focusHudPanel(event, null);
  assert.deepEqual(calls, [
    ["requestHudWindow", window, id],
    ["setHudLayout", window, layout, 1.25],
    ["focusHudPanel", window, id],
    ["focusHudPanel", window, null]
  ]);
});

test("a favorite update matches a Windows project after its path spelling changes", async () => {
  const { registerIpc } = await ipcModules({ platform: "win32" });
  const { window, event } = rendererIdentity();
  window.webContents.send = () => {};
  const handlers = new Map();
  let history = [{ path: "C:\\Projects\\App", favorite: false, lastLaunchedAt: 1 }];
  const staleKey = projectHistory.projectHistoryKey(history[0]);
  history = projectHistoryService.recordProjectLaunch(history, "c:/projects/app/.", undefined, 2, "win32");
  const environment = { pluginId: "example.env", kind: "box" };
  history = projectHistoryService.recordProjectLaunch(history, "c:/projects/app", environment, 3, "win32");
  registerIpc({ handle: (channel, handler) => handlers.set(channel, handler), on() {} }, {
    getMainWindow: () => window, terminals: { configureProjectLaunch() {} },
    settings: { get: () => ({}), updateLatest: async (derive) => { history = derive({ projectHistory: history }).projectHistory; return { projectHistory: history }; } }
  });
  await handlers.get(contracts.IPC.settingsProjectFavorite)(event, staleKey, true);
  assert.equal(history.find((entry) => !entry.environment).favorite, true);
  assert.equal(history.find((entry) => entry.environment).favorite, false);
});

test("full-canvas host IPC checks the selected account revision before creating a terminal", async () => {
  const state = { role: "host", fullCanvas: true };
  const created = [];
  class HostedDuo {
    state() { return state; }
    validateAccountSelection(request, provider) {
      assert.equal(provider, "codex");
      if (request.accountProfileRevision !== "current") throw new Error("account changed");
    }
  }
  const { registerIpc } = await ipcModules({ DuoService: HostedDuo });
  const { window, event } = rendererIdentity();
  const handlers = new Map();
  registerIpc({ handle: (channel, handler) => handlers.set(channel, handler), on() {} }, {
    getMainWindow: () => window, settings: { get: () => ({}) },
    terminals: { configureProjectLaunch() {}, create: request => created.push(request) }
  });
  const create = handlers.get(contracts.IPC.terminalCreate);
  const named = { provider: "codex", accountProfileId: "work", accountProfileRevision: "current" };
  assert.throws(() => create(event, { ...named, accountProfileRevision: "old" }), /account changed/);
  create(event, named);
  state.personalCanvas = true;
  assert.throws(() => create(event, named), /workspace changed/);
  assert.deepEqual(created, [named]);
});

function projectHistorySettings(updateLatest) {
  const local = { homeLauncherProviders: ["claude"], agentAccountProfiles: [] };
  return {
    get: () => local,
    getWithAvailability: () => ({ availability: { claude: true }, settings: local }),
    updateLatest
  };
}

test("history preserves the chosen symbolic link and parent component", { skip: process.platform === "win32" }, async (t) => {
  const base = await fileSystem.mkdtemp(paths.join(tmpdir(), "ctty-history-link-"));
  t.after(() => fileSystem.rm(base, { recursive: true, force: true }));
  await fileSystem.mkdir(paths.join(base, "work"));
  await fileSystem.mkdir(paths.join(base, "other", "project"), { recursive: true });
  await fileSystem.symlink(paths.join(base, "other", "project"), paths.join(base, "work", "link"));
  const { registerIpc } = await ipcModules();
  const { window, event } = rendererIdentity();
  const events = [];
  window.webContents.send = (...args) => events.push(args);
  const handlers = new Map();
  const calls = [];
  const manager = new TerminalManager(() => {}, availableRegistry(), undefined, undefined, true, fakeSpawner(calls));
  t.after(() => manager.shutdown());
  let recorded;
  registerIpc({ handle: (channel, handler) => handlers.set(channel, handler), on() {} }, {
    getMainWindow: () => window, terminals: manager,
    settings: projectHistorySettings(async (derive) => { recorded = derive({ projectHistory: [] }).projectHistory; return { projectHistory: recorded }; })
  });
  const selected = `${base}/work/link/..`;
  handlers.get(contracts.IPC.terminalCreate)(event, {
    provider: "claude", profile: "normal", cwd: selected, position: { x: 0, y: 0 }
  });
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(recorded[0].path, selected);
  assert.deepEqual(events, [[contracts.IPC.settingsChanged, { projectHistory: recorded }]]);
  assert.equal(calls[0].options.cwd, selected);
  assert.equal(await fileSystem.realpath(recorded[0].path.replace(/\/\.\.$/, "")), await fileSystem.realpath(paths.join(base, "other", "project")));
  assert.equal(calls.length, 1);
});

test("a history write failure never fails or repeats an already started agent", async (t) => {
  const { registerIpc } = await ipcModules();
  const { window, event } = rendererIdentity();
  const handlers = new Map();
  const calls = [];
  const manager = new TerminalManager(() => {}, availableRegistry(), undefined, undefined, true, fakeSpawner(calls));
  t.after(() => manager.shutdown());
  let writes = 0;
  registerIpc({ handle: (channel, handler) => handlers.set(channel, handler), on() {} }, {
    getMainWindow: () => window, terminals: manager,
    settings: projectHistorySettings(async () => { writes++; throw new Error("disk unavailable"); })
  });
  const session = handlers.get(contracts.IPC.terminalCreate)(event, {
    provider: "claude", profile: "normal", cwd: process.cwd(), position: { x: 0, y: 0 }
  });
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(session.exitCode, null);
  assert.equal(calls.length, 1);
  assert.equal(writes, 1);
});

for (const platform of ["linux", "win32", "darwin"]) {
  test(`${platform} completes both file-opening IPC calls and preserves shell errors`, { timeout: 1_000 }, async () => {
    const calls = [];
    let failure = "";
    const path = platform === "win32" ? "C:\\Users\\Тест\\report #.md" : "/tmp/Тест #?.md";
    const shell = {
      async openExternal(value) { calls.push(["external", value]); if (failure) throw new Error(failure); },
      openPath(value) {
        calls.push(["path", value]);
        return platform === "linux" ? new Promise(() => {}) : Promise.resolve(failure);
      }
    };
    const { registerIpc } = await ipcModules({ platform, shell,
      terminalFileEditor: { resolveTerminalFilePath: async () => path, isTerminalProjectFile: async () => true } });
    const { window, event } = rendererIdentity();
    const handlers = new Map();
    registerIpc({ handle: (channel, handler) => handlers.set(channel, handler), on() {} }, {
      getMainWindow: () => window, settings: { get: () => ({}) }, terminals: { getMetadata: () => ({ cwd: "/work" }), configureProjectLaunch() {} },
      mascots: { errorLog: async () => path }
    });
    for (const channel of [contracts.IPC.terminalOpenFile, contracts.IPC.mascotsOpenLog]) {
      calls.length = 0;
      failure = "";
      await handlers.get(channel)(event, "session", "report.md");
      assert.deepEqual(calls, [platform === "linux" ? ["external", url.pathToFileURL(path).href] : ["path", path]]);
      failure = "No associated application";
      await assert.rejects(() => handlers.get(channel)(event, "session", "report.md"), /No associated application/);
    }
  });
}

test("preset restore checks capacity, rolls back failed commits and can be retried", async (t) => {
  const dir = await fileSystem.mkdtemp(paths.join(tmpdir(), "canvas-preset-ipc-"));
  const spawned = [], killed = [];
  const spawn = fakeSpawner(spawned);
  const terminals = new TerminalManager(() => {}, availableRegistry(), undefined, undefined, true, (...args) => {
    const pty = spawn(...args);
    pty.kill = () => killed.push(pty.pid);
    return pty;
  });
  t.after(async () => { await terminals.shutdown(); await fileSystem.rm(dir, { recursive: true, force: true }); });
  const settings = new SettingsStore(dir, "en");
  const { registerIpc } = await ipcModules({ userData: dir });
  const { window, event } = rendererIdentity();
  window.webContents.send = () => {};
  const handlers = new Map();
  let refreshFailure = false;
  registerIpc({ handle: (channel, handler) => handlers.set(channel, handler), on() {} }, {
    getMainWindow: () => window, settings, terminals,
    browser: { getState: () => ({ tabs: [] }) },
    agentChatHistory: { settingsChanged() {} },
    applyBrowserSettings: async () => { if (refreshFailure) throw new Error("refresh failed"); }
  });
  const note = id => ({ id, text: id, position: { x: 0, y: 0 }, size: { width: 300, height: 220 } });
  const terminal = terminals.create({ provider: "terminal", profile: "normal", cwd: dir, position: { x: 0, y: 0 } });
  await settings.update({ stickyNotes: [note("saved")] });
  await handlers.get(contracts.IPC.workspacePresetsSave)(event, "fixture");
  const [preset] = await handlers.get(contracts.IPC.workspacePresetsList)(event);
  terminals.dispose(terminal.id);
  const full = Array.from({ length: 128 }, (_, i) => note("current-" + i));
  await settings.update({ stickyNotes: full });
  const restore = () => handlers.get(contracts.IPC.workspacePresetsRestore)(event, preset.id, "continue");
  const before = spawned.length;
  await assert.rejects(restore(), /card limit/);
  assert.equal(spawned.length, before);
  assert.equal(terminals.list().length, 0);
  assert.deepEqual(settings.get().stickyNotes, full);
  const beforeNotes = full.slice(1);
  await settings.update({ stickyNotes: beforeNotes, persistStickyNotes: true });
  const persisted = paths.join(dir, "settings.json");
  const baseline = await fileSystem.readFile(persisted, "utf8");
  const live = terminals.create({ provider: "terminal", profile: "normal", cwd: dir, position: { x: 8, y: 8 } });
  let fault;
  terminals.configureSessionPersistence({
    async replace(sessions) {
      if (!sessions.some(s => s.id === terminal.id)) return;
      if (fault === "session") throw new Error("session write failed");
      if (fault === "layout") await fileSystem.rm(persisted + ".tmp");
    },
    async flush() {}
  }, "continue");
  for (fault of ["session", "layout"]) {
    const previousKills = killed.length;
    await assert.rejects(restore(), fault === "session" ? /session write failed/ : /ENOENT/);
    assert.deepEqual(terminals.list().map(card => card.id), [live.id]);
    assert.deepEqual(killed.slice(previousKills), [spawned.at(-1).process.pid]);
    assert.deepEqual(settings.get().stickyNotes, beforeNotes);
    assert.equal(await fileSystem.readFile(persisted, "utf8"), baseline);
    await assert.rejects(fileSystem.stat(persisted + ".tmp"), { code: "ENOENT" });
  }
  fault = null;
  const beforeRetry = spawned.length;
  refreshFailure = true;
  const result = await restore();
  assert.equal(result.cards[0].state, "opened");
  assert.equal(result.cards[0].id, terminal.id);
  assert.equal(result.surfaces.added, 1);
  assert.deepEqual([...result.surfaces.failures], ["refresh failed"]);
  refreshFailure = false;
  assert.equal((await restore()).cards[0].state, "existing");
  assert.equal(spawned.length, beforeRetry + 1);
});

test("opening a terminal link outside its project requires host confirmation", async () => {
  const path = "/elsewhere/report.md";
  const opened = [];
  let response = 0;
  const { registerIpc } = await ipcModules({
    platform: "darwin",
    terminalFileEditor: { resolveTerminalFilePath: async () => path, isTerminalProjectFile: async () => false },
    dialog: { showMessageBox: async (_window, options) => {
      assert.equal(options.detail, path);
      assert.equal(options.defaultId, 0);
      return { response };
    } },
    shell: { openPath: async value => { opened.push(value); return ""; } }
  });
  const { window, event } = rendererIdentity();
  const handlers = new Map();
  registerIpc({ handle: (channel, handler) => handlers.set(channel, handler), on() {} }, {
    getMainWindow: () => window, settings: { get: () => ({}) },
    terminals: { getMetadata: () => ({ cwd: "/work" }), configureProjectLaunch() {} }
  });
  const open = () => handlers.get(contracts.IPC.terminalOpenFile)(event, "session", path);
  await open();
  assert.deepEqual(opened, []);
  response = 1;
  await open();
  assert.deepEqual(opened, [path]);
});

test("plugin host IPC accepts only the registered contribution's main frame", async () => {
  const { registerIpc } = await ipcModules();
  const { window, event } = rendererIdentity();
  const entry = "canvastty-plugin://example/panel.html";
  window.webContents.mainFrame.url = entry;
  const handlers = new Map();
  registerIpc({ handle: (name, fn) => handlers.set(name, fn), on() {} }, {
    getMainWindow: () => window, settings: { get: () => ({}) }, terminals: { configureProjectLaunch() {} },
    ownsPluginWindow: (sender, plugin, contribution) => sender === event.sender && plugin === "example" && contribution === "panel",
    plugins: { contribution: () => ({ kind: "window" }), entryUrl: () => entry, storageGet: () => 42 }
  });
  const read = (sender, contribution) => handlers.get(contracts.IPC.pluginsHostInvoke)(sender, "example", contribution, "storage.get", { key: "x" });
  assert.equal(await read(event, "panel"), 42);
  await assert.rejects(read(event, "other"), /sender/);
  await assert.rejects(read({ ...event, senderFrame: { url: entry } }, "panel"), /sender/);
  const otherFrame = { url: entry };
  await assert.rejects(read({ sender: { mainFrame: otherFrame }, senderFrame: otherFrame }, "panel"), /sender/);
});
