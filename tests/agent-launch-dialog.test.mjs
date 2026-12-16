import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { findAll, importWithFakeReact, tick } from "./helpers/fake-react.mjs";
import { SettingsStore } from "../src/main/services/SettingsStore.ts";
import { tmpdir } from "node:os";

const { AgentLaunchDialog, __render, __flush, __reset, __unmount } = await importWithFakeReact(
  "src/renderer/src/features/launcher/AgentLaunchDialog.tsx", "AgentLaunchDialog"
);

const dialogPath = new URL("../src/renderer/src/features/launcher/AgentLaunchDialog.tsx", import.meta.url);

test("agent launcher can import its project path from the clipboard", async () => {
  const source = await readFile(dialogPath, "utf8");

  assert.match(source, /window\.canvasTTY\.clipboard\.readText\(\)/);
  assert.match(source, /directoryPathFromClipboard/);
  assert.match(source, /folder-field__paste/);
  assert.match(source, /aria-label=\{t\(locale, "pasteProjectPath"\)\}/);
});

test("pasting a target never grants agent access or a host startup program, and only Save enables launchers", async t => {
  const editor = await importWithFakeReact("src/renderer/src/features/settings/ContainerTargetSettings.tsx", "ContainerTargetSettings");
  const previous = globalThis.window;
  const target = { id: "studio", provider: "pi", engine: "openshell", cwd: "/host", name: "work", workdir: "/app",
    gateway: "local", workspace: "default" };
  const text = JSON.stringify({ ...target, allowAgents: true, startup: "/untrusted/program", unknown: "ignored" });
  globalThis.window = { canvasTTY: { clipboard: { readText: async () => text } } };
  t.after(() => { editor.__unmount(); globalThis.window = previous; });
  const settings = new SettingsStore(tmpdir(), "en", "linux", { pi: false }).get();
  const updates = [];
  const render = () => editor.__render(editor.ContainerTargetSettings, { settings, onChange: async patch => updates.push(patch) });
  const button = (tree, title) => findAll(tree, node => node.type === "button" && node.props.children === title)[0];
  button(render(), "Paste JSON").props.onClick();
  await tick();
  editor.__flush();
  assert.equal(updates.length, 0);
  button(render(), "Save").props.onClick();
  await tick();
  assert.deepEqual(updates[0].containerTargets, [target]);
  assert.ok(updates[0].homeLauncherProviders.includes("pi"));
  assert.ok(updates[0].canvasLauncherItems.includes("pi"));
});

async function targetLauncher(t, inventory) {
  const editor = await importWithFakeReact("src/renderer/src/features/settings/ContainerTargetSettings.tsx", "ContainerTargetSettings");
  const previous = globalThis.window;
  const settings = new SettingsStore(tmpdir(), "en", "linux", { pi: false }).get();
  settings.lastDirectory = "/project";
  const calls = [];
  globalThis.window = { canvasTTY: { agents: { containerInventory: inventory }, dialog: { pickDirectory: async () => "/custom/runtime" } } };
  t.after(() => { editor.__unmount(); globalThis.window = previous; });
  const find = predicate => {
    editor.__flush();
    return findAll(editor.__render(editor.ContainerTargetSettings, {
      settings,
      onChange: async patch => { await tick(); Object.assign(settings, patch); calls.push("saved"); },
      onLaunch: async target => calls.push(target.id),
      onContinue: target => calls.push("continue " + target.id)
    }), predicate)[0]?.props;
  };
  const control = label => find(node => node.props?.ariaLabel === label || node.props?.["aria-label"] === label);
  const click = title => find(node => node.type === "button" && (node.props.children === title ||
    (Array.isArray(node.props.children) && node.props.children.includes(title)))).onClick();
  return { settings, calls, control, click };
}

test("the OpenShell launcher selects an existing sandbox and agent, saves first and launches a saved profile in one click", async t => {
  const requests = [];
  const { click, control, settings, calls } = await targetLauncher(t, async query => {
    requests.push(query);
    return { gateways: ["test"], gateway: "test", workspaces: ["dev", "ops"], workspace: query.workspace,
      containers: query.workspace ? [{ name: "My_Box", state: "Stopped" }] : [] };
  });
  click("+ Profile");
  await tick();
  assert.equal(control("Agent").value, "terminal");
  assert.equal(control("Gateway").value, "test");
  control("Dedicated runtime folder, if used").onClick();
  await tick();
  control("Workspace").onChange("dev");
  await tick();
  assert.deepEqual(requests.at(-1), { engine: "openshell", gateway: "test", workspace: "dev", runtimeDir: "/custom/runtime" });
  const option = findAll(control("Sandbox").children, node => node.props?.value === "My_Box")[0];
  assert.equal(option.props.children, "My_Box · Stopped");
  control("Sandbox").onChange("My_Box");
  control("Agent").onChange("pi");
  assert.equal(control("Allow agents to launch this target").checked, false);
  control("Allow agents to launch this target").onChange(true);
  assert.deepEqual(calls, []);
  click("Save and launch");
  await tick();
  assert.deepEqual(calls, ["saved", "my-box-pi"]);
  assert.deepEqual(settings.containerTargets, [{ engine: "openshell", name: "My_Box", id: "my-box-pi", provider: "pi",
    gateway: "test", workspace: "dev", runtimeDir: "/custom/runtime", cwd: "/project", workdir: "/sandbox", allowAgents: true }]);
  click("my-box-pi");
  await tick();
  assert.deepEqual(calls, ["saved", "my-box-pi", "my-box-pi"]);
  control("Continue conversation · my-box-pi").onClick();
  assert.equal(calls.at(-1), "continue my-box-pi");
  control("Edit my-box-pi").onClick();
  await tick();
  control("Workspace").onChange("ops");
  await tick();
  assert.equal(control("Allow agents to launch this target").checked, false);
  assert.equal(control("Sandbox").value, "");
  assert.equal(settings.containerTargets[0].workspace, "dev");
});

test("a late OpenShell response cannot replace the selected Podman container or launch anything", async t => {
  const delayed = Promise.withResolvers();
  const { click, control, settings, calls } = await targetLauncher(t, async query => query.engine === "openshell"
    ? delayed.promise : { gateways: [], workspaces: [], containers: [{ name: "studio", state: "exited" }] });
  click("+ Profile");
  control("Environment").onChange("podman");
  await tick();
  control("Container").onChange("studio");
  control("Agent").onChange("claude");
  delayed.resolve({ gateway: "stale", workspace: "old", containers: [{ name: "other", state: "Ready" }] });
  await tick();
  assert.equal(control("Container").value, "studio");
  click("Save");
  await tick();
  assert.deepEqual(calls, ["saved"]);
  assert.deepEqual(settings.containerTargets, [{ id: "studio-claude", provider: "claude",
    engine: "podman", cwd: "/project", name: "studio", workdir: "/" }]);
});

test("Continue from the OpenShell launcher requires an exact id and keeps the selected profile even with a host CLI", async t => {
  const previous = globalThis.window;
  globalThis.window = { addEventListener() {}, removeEventListener() {}, canvasTTY: { window: { platform: "linux" } } };
  t.after(() => { __unmount(); globalThis.window = previous; });
  __reset();
  const settings = new SettingsStore(tmpdir(), "en", "linux").get();
  settings.containerTargets = ["one", "two"].map(id => ({
    id, provider: "pi", engine: "openshell", gateway: "test", workspace: "work", cwd: "/" + id, name: id, workdir: "/project"
  }));
  const launches = [];
  const render = () => {
    __flush();
    return __render(AgentLaunchDialog, { provider: "pi", resumeTargetId: "two", settings, localAvailable: true,
      onClose() {}, onLaunch: async (...args) => launches.push(args) });
  };
  render();
  const submit = tree => findAll(tree, node => node.props?.className === "launch-submit")[0].props;
  const tree = render();
  const environment = findAll(tree, node => node.type === "select")[0].props;
  assert.equal(environment.value, "two");
  assert.equal(environment.disabled, true);
  assert.equal(submit(tree).disabled, true);
  submit(tree).onClick();
  assert.deepEqual(launches, []);
  const threadId = "01234567-abcd-4321-8123-000000000002";
  findAll(tree, node => node.type === "input" && node.props.required)[0].props.onChange({ currentTarget: { value: threadId } });
  const ready = submit(render());
  assert.equal(ready.disabled, false);
  ready.onClick();
  await tick();
  assert.deepEqual(launches[0], ["pi", "normal", "/two", null, "agent", undefined,
    { pluginId: "canvastty.container", kind: "two" }, { threadId }]);
});

test("a remote-only Pi can reconnect a stopped matching card with an exact id", async t => {
  const previous = globalThis.window;
  const previousDocument = globalThis.document;
  globalThis.document = { activeElement: null, body: {} };
  globalThis.window = { addEventListener() {}, removeEventListener() {}, canvasTTY: { window: { platform: "linux" } } };
  t.after(() => { __unmount(); globalThis.window = previous; globalThis.document = previousDocument; });
  __reset();
  const settings = new SettingsStore(tmpdir(), "en", "linux").get();
  settings.containerTargets = [{ id: "test-pi", provider: "pi", engine: "podman", cwd: "/host", name: "work", workdir: "/app" }];
  const launches = [];
  const threadId = "01234567-abcd-4321-8123-000000000001";
  const card = { id: "old", title: "Existing", provider: "pi", profile: "normal", role: "agent", cwd: "/host", exitCode: 127 };
  const props = { provider: "pi", settings, projectsAvailable: true, localAvailable: false,
    sessions: [card, { ...card, id: "running", exitCode: null }, { ...card, id: "elsewhere", cwd: "/elsewhere" }],
    onClose() {}, onAcknowledge: async () => {}, onEnableAgentControl: async () => {},
    onLaunch: async (...args) => launches.push(args) };
  let tree = __render(AgentLaunchDialog, props);
  const render = () => { __flush(); tree = __render(AgentLaunchDialog, props); };
  render();
  const input = findAll(tree, node => node.type === "input" && node.props.maxLength === 128)[0];
  input.props.onChange({ currentTarget: { value: " " + threadId + " " } });
  render();
  const selects = findAll(tree, node => node.type === "select");
  assert.equal(selects[0].props.value, "test-pi");
  assert.deepEqual(findAll(selects[1], node => node.type === "option").map(node => node.props.value), ["", "old"]);
  selects[1].props.onChange({ currentTarget: { value: card.id } });
  render();
  findAll(tree, node => node.type === "button" && node.props.className === "launch-submit")[0].props.onClick();
  await tick();
  assert.deepEqual(launches[0], ["pi", "normal", "/host", null, "agent", undefined,
    { pluginId: "canvastty.container", kind: "test-pi" }, { threadId, cardId: "old" }]);
  render();
  findAll(tree, node => node.type === "input" && node.props.type === "checkbox")[0]
    .props.onChange({ currentTarget: { checked: true } });
  render();
  assert.equal(findAll(tree, node => node.type === "select").length, 1);
  findAll(tree, node => node.type === "button" && node.props.className === "launch-submit")[0].props.onClick();
  await tick();
  assert.deepEqual(launches[1][7], { threadId, fork: true });
});

test("keyboard focus follows a project between recent and favorite blocks", async (t) => {
  const previousWindow = globalThis.window, previousDocument = globalThis.document;
  const body = {};
  globalThis.document = { activeElement: body, body };
  globalThis.window = { addEventListener() {}, removeEventListener() {}, canvasTTY: {
    window: { platform: "linux" }, settings: { setProjectFavorite: async () => {} }
  } };
  t.after(() => { __unmount(); globalThis.window = previousWindow; globalThis.document = previousDocument; });
  __reset();
  const settings = new SettingsStore(tmpdir(), "en", "linux").get();
  settings.projectHistory = [{ path: "/a", lastLaunchedAt: 1, favorite: false }];
  const props = { provider: "claude", settings, projectsAvailable: true, onClose() {}, onAcknowledge: async () => {},
    onEnableAgentControl: async () => {}, onLaunch: async () => {} };
  let tree = __render(AgentLaunchDialog, props);
  const render = () => { __flush(); tree = __render(AgentLaunchDialog, props); return tree; };
  const star = () => findAll(tree, (node) => node.type === "button" && node.props.className === "launch-projects__star")[0];
  render();
  findAll(tree, (node) => node.type === "button" && node.props["aria-expanded"] === false)[0].props.onClick();
  render();
  let focused = "";
  const destination = { dataset: { projectKey: star().props["data-project-key"] }, getAttribute: () => "true", focus: () => { focused = "favorite"; } };
  const toggle = { focus: () => { focused = "toggle"; } };
  let visibleStar = true;
  findAll(tree, (node) => node.type === "section")[0].props.ref.current = {
    querySelectorAll: () => visibleStar ? [destination] : [], querySelector: (selector) => selector === ".launch-projects__toggle" ? toggle : null
  };
  const source = {};
  document.activeElement = source;
  star().props.onClick({ currentTarget: source });
  document.activeElement = body;
  props.settings = { ...settings, projectHistory: [{ ...settings.projectHistory[0], favorite: true }] };
  render();
  assert.equal(focused, "favorite");
  const favoriteSource = {};
  document.activeElement = favoriteSource;
  star().props.onClick({ currentTarget: favoriteSource });
  document.activeElement = body;
  destination.getAttribute = () => "false";
  focused = "";
  props.settings = { ...settings, projectHistory: [{ ...settings.projectHistory[0], favorite: false }] };
  render();
  assert.equal(focused, "favorite", "the visible recent star receives focus");
  findAll(tree, (node) => node.type === "button" && node.props["aria-expanded"] === true)[0].props.onClick();
  render();
  props.settings = { ...settings, projectHistory: [{ ...settings.projectHistory[0], favorite: true }] };
  render();
  document.activeElement = favoriteSource;
  star().props.onClick({ currentTarget: favoriteSource });
  document.activeElement = body;
  visibleStar = false;
  props.settings = { ...settings, projectHistory: [{ ...settings.projectHistory[0], favorite: false }] };
  render();
  assert.equal(focused, "toggle");
});

test("focus follows a Windows project after its path spelling changes", (t) => {
  const previousWindow = globalThis.window, previousDocument = globalThis.document;
  const body = {}, source = {};
  globalThis.document = { activeElement: body, body };
  globalThis.window = { addEventListener() {}, removeEventListener() {}, canvasTTY: {
    window: { platform: "win32" }, settings: { setProjectFavorite: async () => {} }
  } };
  t.after(() => { __unmount(); globalThis.window = previousWindow; globalThis.document = previousDocument; });
  __reset();
  const settings = new SettingsStore(tmpdir(), "en", "win32").get();
  settings.projectHistory = [{ path: "C:\\Projects\\App", lastLaunchedAt: 1, favorite: false }];
  const props = { provider: "claude", settings, projectsAvailable: true, onClose() {}, onAcknowledge: async () => {},
    onEnableAgentControl: async () => {}, onLaunch: async () => {} };
  let tree = __render(AgentLaunchDialog, props);
  const render = () => { __flush(); tree = __render(AgentLaunchDialog, props); return tree; };
  render();
  findAll(tree, (node) => node.type === "button" && node.props["aria-expanded"] === false)[0].props.onClick();
  render();
  const star = findAll(tree, (node) => node.type === "button" && node.props.className === "launch-projects__star")[0];
  let focused = false;
  const destination = { dataset: { projectKey: JSON.stringify(["c:/projects/app", "null"]) },
    getAttribute: () => "true", focus: () => { focused = true; } };
  findAll(tree, (node) => node.type === "section")[0].props.ref.current = {
    querySelectorAll: () => [destination], querySelector: () => null
  };
  document.activeElement = source;
  star.props.onClick({ currentTarget: source });
  document.activeElement = body;
  props.settings = { ...settings, projectHistory: [{ path: "c:/projects/app", lastLaunchedAt: 2, favorite: true }] };
  render();
  assert.equal(focused, true);
});

test("project selection keeps the launch settings and favorites use shared state", async (t) => {
  const previous = globalThis.window;
  const previousDocument = globalThis.document;
  globalThis.document = { activeElement: null, body: {} };
  const updates = [];
  globalThis.window = { addEventListener() {}, removeEventListener() {}, canvasTTY: {
    window: { platform: "linux" },
    settings: { setProjectFavorite: async (key, favorite) => updates.push({ key, favorite }) }
  } };
  t.after(() => { __unmount(); globalThis.window = previous; globalThis.document = previousDocument; });
  __reset();
  const settings = new SettingsStore(tmpdir(), "en", "linux").get();
  settings.projectHistory = [
    { path: "/a/same", lastLaunchedAt: 2, favorite: false },
    { path: "/b/same", lastLaunchedAt: 1, favorite: true }
  ];
  const launches = [];
  const props = { provider: "claude", settings, projectsAvailable: true, onClose() {}, onAcknowledge: async () => {},
    onEnableAgentControl: async () => {}, onLaunch: async (...args) => launches.push(args) };
  let tree = __render(AgentLaunchDialog, props);
  const render = () => { __flush(); tree = __render(AgentLaunchDialog, props); return tree; };
  const button = (label) => findAll(tree, (node) => node.type === "button" && node.props["aria-label"] === label)[0];
  render();
  const toggle = findAll(tree, (node) => node.type === "button" && node.props["aria-expanded"] === false)[0];
  toggle.props.onClick(); render();
  findAll(tree, (node) => node.type === "button" && node.props.title === "/a/same")[0].props.onClick(); render();
  assert.ok(findAll(tree, (node) => node.type === "strong" && node.props.title === "/a/same").length);
  assert.ok(button("/b/same"));
  button("Add to favorites: /a/same").props.onClick({ currentTarget: {} });
  await tick();
  assert.equal(updates[0].favorite, true);
  assert.match(updates[0].key, /\/a\/same/);
  findAll(tree, (node) => node.type === "button" && node.props.className === "launch-submit")[0].props.onClick();
  await tick();
  assert.equal(launches[0][2], "/a/same");
  assert.equal(launches[0][3], null);
  assert.equal(launches[0][4], "agent");
});
