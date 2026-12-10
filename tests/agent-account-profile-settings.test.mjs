import assert from "node:assert/strict";
import { tmpdir } from "node:os";
import test from "node:test";
import { SettingsStore } from "../src/main/services/SettingsStore.ts";
import { change, findAll, importWithFakeReact, tick } from "./helpers/fake-react.mjs";

const { AgentAccountProfilesSettings, __render, __flush, __reset, __unmount } = await importWithFakeReact(
  "src/renderer/src/features/settings/AgentAccountProfilesSettings.tsx", "AgentAccountProfilesSettings"
);

function mount(t, settingsPatch = {}, persist = async () => {}) {
  __reset();
  t.after(() => __unmount());
  const writes = [];
  const props = {
    settings: { ...new SettingsStore(tmpdir(), "en", "linux").get(), ...settingsPatch },
    availability: { codex: true, claude: true },
    async onChange(patch) {
      writes.push(patch);
      await persist(patch);
      props.settings = { ...props.settings, ...patch };
    }
  };
  let tree;
  const render = () => { __flush(); tree = __render(AgentAccountProfilesSettings, props); return tree; };
  render();
  return {
    props, writes, render,
    get tree() { return tree; },
    field(suffix) { return findAll(tree, node => node.type === "input" && node.props.id?.endsWith(`-${suffix}`))[0]; },
    form() { return findAll(tree, node => node.type === "form")[0]; },
    add() {
      findAll(tree, node => node.type === "button" && node.props.className === "setting-inline-action")[0].props.onClick();
      render();
    },
    submit() { this.form().props.onSubmit({ preventDefault() {} }); }
  };
}

const account = (id, provider, extra = {}) => ({
  id, provider, name: id, homePath: `/accounts/${id}`, launcherEnabled: true, limitsEnabled: true, ...extra
});

test("account form explicitly saves custom name, home, executable and visibility without writing while typing", async (t) => {
  const ui = mount(t, { homeLauncherProviders: [], homeLimitProviders: [], canvasLauncherItems: ["terminal"] });
  ui.add();
  const homeId = ui.field("home").props.id;
  change(ui.field("name"), "  Account Three  ");
  change(ui.field("home"), "  ~/.codex-three  ");
  change(ui.field("binary"), "/opt/codex/bin/codex");
  ui.render();
  assert.equal(ui.writes.length, 0, "draft edits do not persist until Save");
  assert.equal(ui.field("name").props.value, "  Account Three  ", "batched field changes preserve each other");
  assert.equal(ui.field("home").props.id, homeId, "label identities stay stable through edits");
  assert.ok(findAll(ui.tree, node => node.type === "label" && node.props.htmlFor === homeId).length);
  assert.deepEqual(findAll(ui.tree, node => node.type === "option").map(node => node.props.value), ["codex", "claude"]);
  ui.submit();
  ui.submit();
  await tick();
  ui.render();
  assert.equal(ui.writes.length, 1, "duplicate submissions share the synchronous write guard");
  const saved = ui.writes[0].agentAccountProfiles[0];
  assert.ok(saved.id);
  assert.deepEqual({ ...saved, id: "generated" }, {
    id: "generated", name: "Account Three", provider: "codex", homePath: "~/.codex-three", binaryPath: "/opt/codex/bin/codex",
    launcherEnabled: true, limitsEnabled: true
  });
  assert.equal(ui.writes[0].homeLauncherProviders, undefined);
  assert.equal(ui.writes[0].homeLimitProviders, undefined);
  assert.equal(ui.writes[0].canvasLauncherItems, undefined);
  assert.equal(ui.form(), undefined, "successful save closes the draft");
  assert.equal(findAll(ui.tree, node => node.type === "strong" && node.props.children === "Account Three").length, 1);
});

test("failed account persistence retains draft and error and allows retry", async (t) => {
  let fail = true;
  const ui = mount(t, {}, async () => { if (fail) throw new Error("Settings volume is read-only"); });
  ui.add();
  change(ui.field("name"), "Unwritten account");
  change(ui.field("home"), "/accounts/unwritten");
  ui.render();
  ui.submit();
  await tick();
  ui.render();
  assert.ok(ui.form());
  assert.equal(ui.field("name").props.value, "Unwritten account");
  assert.equal(ui.field("home").props.value, "/accounts/unwritten");
  assert.equal(ui.props.settings.agentAccountProfiles.length, 0);
  assert.equal(findAll(ui.tree, node => node.props?.role === "alert")[0].props.children, "Settings volume is read-only");
  assert.equal(findAll(ui.tree, node => node.type === "fieldset")[0].props.disabled, false);
  fail = false;
  ui.submit();
  await tick();
  ui.render();
  assert.equal(ui.writes.length, 2);
  assert.equal(ui.form(), undefined);
  assert.equal(ui.props.settings.agentAccountProfiles[0].name, "Unwritten account");
});

test("relative account homes are rejected without dismissing or persisting the form", async (t) => {
  const ui = mount(t);
  ui.add();
  change(ui.field("name"), "Account");
  change(ui.field("home"), "relative/account");
  ui.render();
  ui.submit();
  await tick();
  ui.render();
  assert.equal(ui.writes.length, 0);
  assert.ok(ui.form());
  assert.equal(ui.field("home").props.value, "relative/account");
  assert.match(findAll(ui.tree, node => node.props?.role === "alert")[0].props.children, /absolute profile directory/);
});

test("editing and removing one profile do not reactivate another provider's visibility", async (t) => {
  const ui = mount(t, {
    agentAccountProfiles: [account("codex-one", "codex", { launcherEnabled: false, limitsEnabled: false }), account("claude-other", "claude")],
    homeLauncherProviders: [], homeLimitProviders: [], canvasLauncherItems: ["terminal"]
  });
  const firstCard = findAll(ui.tree, node => node.type === "article")[0];
  findAll(firstCard, node => node.type === "button" && node.props.children === "Edit profile")[0].props.onClick();
  ui.render();
  change(ui.field("name"), "Renamed Codex");
  ui.render();
  ui.submit();
  await tick();
  ui.render();
  assert.equal(ui.props.settings.agentAccountProfiles[0].name, "Renamed Codex");
  findAll(ui.tree, node => node.type === "button" && node.props["aria-label"] === "Remove profile: Renamed Codex")[0].props.onClick();
  await tick();
  ui.render();
  assert.equal(ui.writes.length, 2);
  for (const patch of ui.writes) {
    assert.equal(patch.homeLauncherProviders, undefined);
    assert.equal(patch.homeLimitProviders, undefined);
    assert.equal(patch.canvasLauncherItems, undefined);
  }
  assert.deepEqual(ui.props.settings.agentAccountProfiles.map(profile => profile.id), ["claude-other"]);
});

test("launcher and usage flags save independently", async (t) => {
  const ui = mount(t, { homeLauncherProviders: [], homeLimitProviders: [], canvasLauncherItems: ["terminal"] });
  ui.add();
  change(ui.field("name"), "Usage only");
  change(ui.field("home"), "/accounts/usage");
  findAll(ui.tree, node => node.type === "input" && node.props.type === "checkbox")[0].props.onChange({ target: { checked: false } });
  ui.render();
  ui.submit();
  await tick();
  ui.render();
  assert.equal(ui.writes[0].agentAccountProfiles[0].launcherEnabled, false);
  assert.equal(ui.writes[0].agentAccountProfiles[0].limitsEnabled, true);
  assert.equal(ui.writes[0].homeLauncherProviders, undefined);
  assert.equal(ui.writes[0].homeLimitProviders, undefined);
});

test("renaming an enabled profile preserves globally hidden launcher and usage", async (t) => {
  const ui = mount(t, {
    agentAccountProfiles: [account("codex-one", "codex")],
    homeLauncherProviders: [], homeLimitProviders: [], canvasLauncherItems: ["terminal"]
  });
  findAll(ui.tree, node => node.type === "button" && node.props.children === "Edit profile")[0].props.onClick();
  ui.render();
  change(ui.field("name"), "New label");
  change(ui.field("home"), "/accounts/moved");
  change(ui.field("binary"), "/new/bin/codex");
  ui.render();
  ui.submit();
  await tick();
  ui.render();
  assert.equal(ui.writes[0].agentAccountProfiles[0].name, "New label");
  assert.equal(ui.writes[0].homeLauncherProviders, undefined);
  assert.equal(ui.writes[0].homeLimitProviders, undefined);
  assert.equal(ui.writes[0].canvasLauncherItems, undefined);
});

test("relative executable path stays in the unsaved draft with a validation error", async (t) => {
  const ui = mount(t);
  ui.add();
  change(ui.field("name"), "Account");
  change(ui.field("home"), "/accounts/valid");
  change(ui.field("binary"), "relative/bin/codex");
  ui.render();
  ui.submit();
  await tick();
  ui.render();
  assert.equal(ui.writes.length, 0);
  assert.ok(ui.form());
  assert.equal(ui.field("binary").props.value, "relative/bin/codex");
  assert.ok(findAll(ui.tree, node => node.props?.role === "alert").length);
});

test("explicitly enabling an existing profile offers its launcher without enabling its usage", async (t) => {
  const ui = mount(t, {
    agentAccountProfiles: [account("codex-one", "codex", { launcherEnabled: false, limitsEnabled: false })],
    homeLauncherProviders: [], homeLimitProviders: [], canvasLauncherItems: ["terminal"]
  });
  findAll(ui.tree, node => node.type === "button" && node.props.children === "Edit profile")[0].props.onClick();
  ui.render();
  findAll(ui.tree, node => node.type === "input" && node.props.type === "checkbox")[0].props.onChange({ target: { checked: true } });
  ui.render();
  ui.submit();
  await tick();
  ui.render();
  assert.equal(ui.writes[0].homeLauncherProviders, undefined);
  assert.equal(ui.writes[0].canvasLauncherItems, undefined);
  assert.equal(ui.writes[0].homeLimitProviders, undefined);
});

test("queued profile activation preserves latest unrelated choices and explicit same-patch off", async t => {
  const { mkdtemp, rm } = await import('node:fs/promises');
  const { join } = await import('node:path');
  const directory = await mkdtemp(join(tmpdir(), 'account-activation-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const store = new SettingsStore(directory, 'en', 'linux', { codex: true, claude: true });
  await store.load();
  await store.update({ homeLauncherProviders: ['claude'], homeLimitProviders: ['claude'], canvasLauncherItems: ['terminal', 'claude'] });
  const entered = Promise.withResolvers(), release = Promise.withResolvers();
  const persist = store.persist.bind(store); let hold = true;
  store.persist = async (...args) => { if (hold) { hold = false; entered.resolve(); await release.promise; } return persist(...args); };
  const toggling = store.update({ homeLauncherProviders: [], homeLimitProviders: [], canvasLauncherItems: ['terminal'] });
  await entered.promise;
  const adding = store.update({ agentAccountProfiles: [account('one', 'codex')] });
  release.resolve(); await Promise.all([toggling, adding]);
  assert.deepEqual(store.get().homeLauncherProviders, ['codex']);
  assert.deepEqual(store.get().homeLimitProviders, ['codex']);
  assert.deepEqual(new Set(store.get().canvasLauncherItems), new Set(['terminal', 'codex']));
  await store.update({ agentAccountProfiles: [account('two', 'claude')], homeLauncherProviders: [], homeLimitProviders: [], canvasLauncherItems: ['terminal'] });
  assert.deepEqual(store.get().homeLimitProviders, []);
  assert.deepEqual(store.get().homeLauncherProviders, []);
  assert.deepEqual(store.get().canvasLauncherItems, ['terminal']);
  const loaded = new SettingsStore(directory, 'en', 'linux', { codex: true, claude: true });
  await loaded.load();
  assert.deepEqual(loaded.get().homeLimitProviders, [], 'loading does not activate existing accounts');
  await loaded.update({ agentAccountProfiles: [account('two', 'claude', { name: 'Renamed', homePath: '/moved', binaryPath: '/custom/claude' })] });
  assert.deepEqual(loaded.get().homeLimitProviders, []);
  await loaded.update({ agentAccountProfiles: [] });
  assert.deepEqual(loaded.get().homeLimitProviders, []);
});
