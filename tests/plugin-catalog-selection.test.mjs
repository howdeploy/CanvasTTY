import assert from "node:assert/strict";
import test from "node:test";
import { change, findAll, importWithFakeReact, tick } from "./helpers/fake-react.mjs";

const section = await importWithFakeReact("src/renderer/src/features/plugins/PluginSettingsSection.tsx", "PluginSettingsSection");
const result = { fullName: "example/sample", url: "https://github.com/example/sample" };
const other = { fullName: "example/other", url: "https://github.com/example/other" };
const manifest = { id: "sample", name: "Sample", version: "1.0", description: "Fixture", permissions: [],
  modules: [{ id: "extra", title: "Extra", defaultSelected: true, files: [], permissions: [] }] };
const batch = { [result.url]: manifest };

function setup(t, previewManifests, results = [result]) {
  const priorWindow = globalThis.window;
  globalThis.window = { canvasTTY: { githubAuth: { status: async () => ({ configured: false }) }, appVersion: async () => "1.9.5" } };
  section.__reset();
  t.after(() => { section.__unmount(); globalThis.window = priorWindow; });
  const previews = [];
  const installed = [];
  const props = {
    settings: { locale: "en" }, plugins: [],
    onSearchPlugins: async () => results, onShowcasePlugins: async () => results,
    onPreviewManifests: previewManifests, onFetchPluginIcons: async () => ({}),
    onPreviewPlugin: async (url) => { previews.push(url); return { token: "preview", manifest }; },
    onInstallPlugin: async (token, modules) => installed.push({ token, modules })
  };
  let tree;
  const render = () => { section.__flush(); tree = section.__render(section.PluginSettingsSection, props); };
  const settle = async () => { render(); await tick(); render(); };
  const find = (predicate) => findAll(tree, predicate)[0];
  const byClass = (name) => find((node) => node.props?.className?.split(" ").includes(name));
  const click = async (control) => { assert.ok(control); control.props.onClick(); await settle(); };
  render();
  return { settle, click, byClass, find, previews, installed };
}

test("search before loading the showcase opens plugin details and installs the search result", async (t) => {
  const ui = setup(t, async () => batch);
  const input = ui.find((node) => node.type === "input" && node.props.type === "text");
  change(input, "sample");
  await ui.settle();
  await ui.click(ui.find((node) => node.type === "button" && node.props.children === "Search"));
  await ui.settle();
  await ui.click(ui.byClass("plugin-showcase-tile__head"));
  await ui.click(ui.byClass("plugin-install-btn"));
  assert.deepEqual(ui.previews, [result.url]);
  assert.deepEqual(ui.installed, [{ token: "preview", modules: ["extra"] }]);
  assert.equal(ui.byClass("plugin-showcase-tile__head"), undefined);
});

for (const deselect of [false, true]) {
  test(`opening a tile before its manifest preserves the ${deselect ? "explicitly cleared" : "default"} selection`, async (t) => {
    const { promise, resolve } = Promise.withResolvers();
    const ui = setup(t, () => promise);
    await ui.click(ui.byClass("plugin-showcase-refresh"));
    await ui.click(ui.byClass("plugin-showcase-tile__head"));
    resolve(batch);
    await ui.settle();
    const moduleList = ui.find((node) => Array.isArray(node.props?.modules));
    assert.deepEqual(moduleList.props.selected, ["extra"]);
    if (deselect) {
      moduleList.props.onChange([]);
      await ui.settle();
    }
    await ui.click(ui.byClass("plugin-install-btn"));
    assert.deepEqual(ui.installed, [{ token: "preview", modules: deselect ? [] : ["extra"] }]);
  });
}

test("an omitted manifest offers a retry scoped to that tile and recovers its install action", async (t) => {
  const calls = [];
  const ui = setup(t, async (urls) => {
    calls.push(urls);
    return calls.length === 1 ? { [other.url]: manifest } : batch;
  }, [result, other]);
  await ui.click(ui.byClass("plugin-showcase-refresh"));
  await ui.settle();
  await ui.click(ui.byClass("plugin-showcase-tile__head"));
  const status = ui.find((node) => node.type === "div" && node.props.role === "status" && node.props.className === "plugin-settings__empty");
  assert.ok(status);
  assert.equal(ui.byClass("plugin-install-btn"), undefined);
  const retry = findAll(status, (node) => node.type === "button")[0];
  await ui.click(retry);
  await ui.settle();
  assert.deepEqual(calls, [[result.url, other.url], [result.url]]);
  await ui.click(ui.byClass("plugin-install-btn"));
  assert.equal(ui.installed.length, 1);
});
