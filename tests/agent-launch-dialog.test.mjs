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

test("project selection keeps the launch settings and favorites use shared state", async (t) => {
  const previous = globalThis.window;
  const updates = [];
  globalThis.window = { addEventListener() {}, removeEventListener() {}, canvasTTY: {
    window: { platform: "linux" },
    settings: { setProjectFavorite: async (key, favorite) => updates.push({ key, favorite }) }
  } };
  t.after(() => { __unmount(); globalThis.window = previous; });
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
  button("Add to favorites: /a/same").props.onClick();
  await tick();
  assert.equal(updates[0].favorite, true);
  assert.match(updates[0].key, /\/a\/same/);
  findAll(tree, (node) => node.type === "button" && node.props.className === "launch-submit")[0].props.onClick();
  await tick();
  assert.equal(launches[0][2], "/a/same");
  assert.equal(launches[0][3], "agent");
});
