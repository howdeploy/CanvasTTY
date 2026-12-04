import assert from "node:assert/strict";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import test from "node:test";
import { browserServiceHarness, flushBrowser } from "./fixtures/browser-service-harness.mjs";
import { IPC } from "../src/shared/contracts.ts";
import { browserTabShortcut } from "../src/shared/browserTabShortcut.ts";

const saved = {
  version: 1,
  tabs: [
    { id: "saved-first", url: "https://fixture.test/first" },
    { id: "saved-active", url: "https://fixture.test/active" }
  ],
  activeTabId: "saved-active"
};

async function savedBrowser(t) {
  const { BrowserService, FakeWindow, root, onCleanup } = await browserServiceHarness(t);
  const path = join(root, "browser-state.json");
  await writeFile(path, JSON.stringify(saved));
  const owner = new FakeWindow();
  const browser = new BrowserService(() => owner, { userDataPath: root, restoreTabs: true });
  onCleanup(() => browser.dispose());
  await browser.ready();
  return { browser, owner, readSaved: async () => JSON.parse(await readFile(path, "utf8")) };
}

test("tab shortcuts use physical keys and only the platform modifier", () => {
  for (const mac of [true, false]) {
    const input = { code: "KeyW", key: "ц", meta: mac, control: !mac, shift: false, alt: false };
    assert.equal(browserTabShortcut(input, mac), "close");
    assert.equal(browserTabShortcut(input, !mac), null);
    assert.equal(browserTabShortcut({ ...input, shift: true }, mac), null);
    assert.equal(browserTabShortcut({ ...input, alt: true }, mac), null);
    assert.equal(browserTabShortcut({ ...input, meta: true, control: true }, mac), null);
    assert.equal(browserTabShortcut({ ...input, code: "KeyR" }, mac), null);
    const open = { ...input, code: "KeyT", key: "е" };
    assert.equal(browserTabShortcut(open, mac), "new");
    assert.equal(browserTabShortcut({ ...open, shift: true }, mac), "reopen");
    const tab = { ...input, code: "Tab", meta: false, control: true };
    assert.equal(browserTabShortcut(tab, mac), "next");
    assert.equal(browserTabShortcut({ ...tab, shift: true }, mac), "previous");
    assert.equal(browserTabShortcut({ ...tab, meta: true, control: false }, mac), null);
    assert.equal(browserTabShortcut({ ...tab, control: false }, mac), null);
    const arrow = { ...input, code: "ArrowLeft", control: false, alt: !mac };
    assert.equal(browserTabShortcut(arrow, mac), "back");
    assert.equal(browserTabShortcut({ ...arrow, code: "ArrowRight" }, mac), "forward");
    assert.equal(browserTabShortcut(arrow, !mac), null);
    assert.equal(browserTabShortcut({ ...arrow, shift: true }, mac), null);
  }
});

test("tab switching follows strip order, wraps both ways and tolerates empty and single tabs", async t => {
  const { browser } = await savedBrowser(t);
  await browser.open();
  const third = (await browser.newTab()).activeTabId;
  const first = saved.tabs[0].id;
  assert.equal((await browser.tabAction("next")).activeTabId, first);
  assert.equal((await browser.tabAction("previous")).activeTabId, third);
  await Promise.all([browser.tabAction("next"), browser.tabAction("next")]);
  assert.equal(browser.getState().activeTabId, saved.activeTabId);
  await browser.closeAllTabs();
  assert.equal((await browser.tabAction("previous")).activeTabId, null);
  const only = (await browser.newTab()).activeTabId;
  assert.equal((await browser.tabAction("next")).activeTabId, only);
});

test("history shortcuts follow the active page and stop at history boundaries", async t => {
  const { browser } = await savedBrowser(t);
  await browser.open();
  const page = browser.tabs.get(saved.activeTabId).view.webContents;
  const moves = [];
  page.navigationHistory = {
    canGoBack: () => moves.length === 0,
    canGoForward: () => moves.length === 1,
    goBack: () => moves.push("back"),
    goForward: () => moves.push("forward")
  };
  for (const action of ["forward", "back", "back", "forward"]) await browser.tabAction(action);
  assert.deepEqual(moves, ["back", "forward"]);
  assert.equal(browser.getState().activeTabId, saved.activeTabId);
});

test("focused native pages consume repeats and forward one tab command per press", async t => {
  const { browser, owner } = await savedBrowser(t);
  await browser.open();
  const page = browser.tabs.get(saved.activeTabId).view.webContents;
  const sent = [];
  owner.webContents.send = (...args) => sent.push(args);
  page.isFocused = () => true;
  let prevented = 0;
  const press = isAutoRepeat => page.emit("before-input-event", { preventDefault: () => prevented++ },
    { type: "keyDown", code: "KeyW", control: false, meta: true, shift: false, alt: false, isAutoRepeat });
  press(false);
  press(true);
  page.isFocused = () => false;
  press(false);
  assert.equal(prevented, 2);
  assert.deepEqual(sent, [[IPC.browserTabShortcut, "close"]]);
});

test("button and keyboard closes restore the latest URLs once in reverse order", async t => {
  const { browser, owner } = await savedBrowser(t);
  await browser.open();
  await browser.navigate(saved.activeTabId, "https://fixture.test/latest#section");
  await browser.tabAction("close", saved.tabs[0].id);
  const page = browser.tabs.get(saved.activeTabId).view.webContents;
  page.isFocused = () => true;
  let cardFocused = false;
  owner.webContents.focus = () => { cardFocused = !page.isDestroyed(); };
  const empty = await browser.tabAction("close");
  assert.equal(cardFocused, true, "return keyboard focus before destroying the last page");
  assert.equal(empty.visible, true);
  assert.equal(empty.tabs.length, 0);
  const open = browser.newTab.bind(browser);
  browser.newTab = async () => { throw Error("tab limit"); };
  await assert.rejects(browser.tabAction("reopen"), /tab limit/);
  browser.newTab = open;
  const [, restored] = await Promise.all([browser.tabAction("reopen"), browser.tabAction("reopen")]);
  assert.deepEqual(restored.tabs.map(tab => tab.url), ["https://fixture.test/latest#section", saved.tabs[0].url]);
  assert.equal(restored.activeTabId, restored.tabs[1].id);
  assert.equal((await browser.tabAction("reopen")).tabs.length, 2);
  assert.equal((await browser.tabAction("new")).tabs.length, 3);
});

test("Duo history belongs to the connected guest and clearing data forgets both histories", async t => {
  const { browser } = await savedBrowser(t);
  await browser.open();
  const guest = action => browser.duoDocumentResource(IPC.browserTabAction, [action]);
  await browser.duoDocumentResource(IPC.browserCloseTab, [saved.activeTabId]);
  assert.equal((await browser.tabAction("reopen")).tabs.length, 1);
  assert.equal((await guest("reopen")).tabs.at(-1).url, saved.tabs[1].url);
  await guest("close");
  await browser.duoDocumentResource("browser-disconnect", []);
  assert.equal((await guest("reopen")).tabs.length, 1);
  await browser.tabAction("new");
  await guest("close");
  await browser.tabAction("close");
  Object.assign(browser.browserSession, { clearStorageData() {}, clearCache() {}, clearAuthCache() {} });
  const cleared = await browser.clearData();
  assert.equal((await guest("reopen")).tabs.length, cleared.tabs.length);
  assert.equal((await browser.tabAction("reopen")).tabs.length, cleared.tabs.length);
});

test("reapplying enabled restore before opening Browser preserves saved tabs and active selection", async (t) => {
  const { browser, readSaved } = await savedBrowser(t);
  assert.equal(browser.tabs.size, 0, "startup leaves runtime tabs lazy");
  await browser.setRestoreTabs(true);
  assert.deepEqual(await readSaved(), saved);
  const restored = await browser.open();
  assert.deepEqual(restored.tabs.map(({ id, url }) => ({ id, url })), saved.tabs);
  assert.equal(restored.activeTabId, saved.activeTabId);
});

test("quitting before opening Browser preserves saved tabs and active selection", async (t) => {
  const { browser, readSaved } = await savedBrowser(t);
  assert.equal(browser.tabs.size, 0, "startup leaves runtime tabs lazy");
  await browser.dispose();
  assert.deepEqual(await readSaved(), saved);
});

test("explicitly closing the last restored tab persists an empty tab list", async (t) => {
  const { browser, readSaved } = await savedBrowser(t);
  await browser.open();
  for (const { id } of saved.tabs) await browser.closeTab(id);
  await flushBrowser();
  await browser.setRestoreTabs(true);
  await browser.dispose();
  assert.deepEqual(await readSaved(), { version: 1, tabs: [], activeTabId: null });
});

test("disabling restore before opening Browser explicitly clears saved tabs", async (t) => {
  const { browser, readSaved } = await savedBrowser(t);
  await browser.setRestoreTabs(false);
  assert.deepEqual(await readSaved(), { version: 1, tabs: [], activeTabId: null });
  await browser.setRestoreTabs(true);
  await browser.dispose();
  assert.deepEqual(await readSaved(), { version: 1, tabs: [], activeTabId: null });
});
