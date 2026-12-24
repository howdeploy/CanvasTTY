import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

const source = await readFile(new URL("../src/renderer/src/features/workspace/WorkspaceCanvas.tsx", import.meta.url), "utf8");
const cardStart = source.indexOf("<BrowserCard");
assert.ok(cardStart >= 0);
const visible = source.slice(cardStart, source.indexOf("/>", cardStart)).match(/\bvisible=\{([^}]+)\}/)?.[1];
assert.ok(visible, "test executes the production BrowserCard visibility decision");
const nativeContentVisible = source.match(/const nativeContentVisible = ([\s\S]*?);/)?.[1];
assert.ok(nativeContentVisible, "test executes the shared native content visibility decision");
const preview = source.slice(cardStart, source.indexOf("/>", cardStart)).match(/\bpreviewAllowed=\{([^}]+)\}/)?.[1];
const previewAllowed = source.match(/const browserPreviewAllowed = ([\s\S]*?);/)?.[1];
assert.ok(preview && previewAllowed);
const evaluate = new Function("state", `with (state) {
  const browserPreviewAllowed = (${previewAllowed});
  const nativeContentVisible = (${nativeContentVisible});
  return { visible: (${visible}), preview: (${preview}) };
}`);
const evaluateVisibility = state => evaluate(state).visible;

const unobstructed = {
  browserViewVisible: true,
  fullscreenSessionId: null,
  homeEditing: false,
  contextMenu: null,
  regionEditor: null,
  commandPaletteOpen: false,
  radialLauncher: null
};

test("Edit HOME suspends previews and closing it restores previews under a menu", () => {
  const state = { ...unobstructed, contextMenu: {} };
  assert.deepEqual(evaluate(state), { visible: false, preview: true });
  state.homeEditing = true;
  assert.deepEqual(evaluate(state), { visible: false, preview: false });
  state.homeEditing = false;
  assert.deepEqual(evaluate(state), { visible: false, preview: true });
  assert.equal(evaluate({ ...state, fullscreenSessionId: "shell" }).preview, false);
});

test("native Browser visibility follows terminal fullscreen enter, switch and exit", () => {
  const state = { ...unobstructed };
  assert.equal(evaluateVisibility(state), true);
  for (const fullscreenSessionId of ["shell", "agent", null, "shell", null]) {
    state.fullscreenSessionId = fullscreenSessionId;
    assert.equal(evaluateVisibility(state), fullscreenSessionId === null,
      fullscreenSessionId === null ? "exiting restores Browser visibility" : "any fullscreen terminal hides Browser");
  }
});

test("exiting fullscreen still respects every existing Browser visibility blocker", () => {
  for (const patch of [
    { browserViewVisible: false }, { homeEditing: true }, { contextMenu: {} },
    { regionEditor: {} }, { commandPaletteOpen: true }, { radialLauncher: {} }
  ]) {
    const state = { ...unobstructed, ...patch, fullscreenSessionId: "shell" };
    assert.equal(evaluateVisibility(state), false);
    state.fullscreenSessionId = null;
    assert.equal(evaluateVisibility(state), false, JSON.stringify(patch));
  }
});

test("the native browser yields while modal dialogs or overlays are rendered", async () => {
  const app = await readFile(new URL("../src/renderer/src/App.tsx", import.meta.url), "utf8");
  const visibility = app.match(/browserViewVisible=\{([^\n]+)\}/)?.[1];
  const mounted = app.match(/\{ready && (.*?) && <WorkspaceCanvas/)?.[1];
  const expression = (name) => app.match(new RegExp("const " + name + " = ([\\s\\S]*?);"))?.[1];
  const settings = expression("settingsModal");
  const onboarding = expression("onboardingModal");
  const top = expression("topLayerDialogOpen");
  const dialogs = expression("otherWindowDialogOpen");
  const windowDialogs = expression("windowDialogOpen");
  assert.ok(mounted && visibility && settings && onboarding && top && dialogs && windowDialogs);
  const evaluate = new Function("state", `with (state) {
    const settingsModal = (${settings});
    const onboardingModal = (${onboarding});
    const topLayerDialogOpen = (${top});
    const otherWindowDialogOpen = (${dialogs});
    const windowDialogOpen = (${windowDialogs});
    return (${mounted}) && (${visibility}); }`);
  const state = { duoGuest:false, duoDocument:true, duoFullCanvas:false, duoRestricted:false,
    settingsOpen:false,settingsPresent:false,onboardingOpen:false,onboardingPresent:false,clockEditorPresent:false,closeConfirmOpen:false,
    usageHistoryOpen:false,duoOpen:false,shortcutReferenceOpen:false,
    launchProvider:null,pendingTerminalUrl:null,handoffRemarkIds:null };
  assert.equal(evaluate(state), true);
  for (const change of [{settingsPresent:true}, {onboardingOpen:true}, {onboardingPresent:true}, {clockEditorPresent:true}, {settingsOpen:true}, {closeConfirmOpen:true}, {usageHistoryOpen:true}, {duoOpen:true}, {shortcutReferenceOpen:true},
    {launchProvider:"codex"}, {pendingTerminalUrl:"https://example.com"}, {handoffRemarkIds:["r1"]},
    {duoFullCanvas:true, duoGuest:true, duoDocument:false}, {duoRestricted:true}]) {
    assert.equal(evaluate({...state, ...change}), false);
  }
});
