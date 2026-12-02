import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import test from "node:test";
import { browserServiceHarness } from "./fixtures/browser-service-harness.mjs";

test("download wait follows the newest pending file on the selected tab", async (t) => {
  const { BrowserService, FakeWindow, root, browserSession, onCleanup } = await browserServiceHarness(t, { platform: process.platform });
  const owner = new FakeWindow();
  // Identical timestamps ensure identity, rather than timestamp ordering, decides concurrent downloads.
  const browser = new BrowserService(() => owner, { userDataPath: root, downloadRoot: root, now: () => 1000 });
  onCleanup(() => browser.dispose());
  const tab = (await browser.newTab("https://fixture.test/downloads")).activeTabId;
  const other = (await browser.newTab("https://fixture.test/other")).activeTabId;
  function start(tabId, fileName) {
    const item = Object.assign(new EventEmitter(), {
      getFilename: () => fileName, setSavePath() {}, getReceivedBytes: () => 0, getTotalBytes: () => 1
    });
    browserSession.emit("will-download", {}, item, browser.tabs.get(tabId).view.webContents);
    return () => item.emit("done", {}, "completed");
  }
  start(tab, "first.txt")();
  assert.equal((await browser.waitForDownload(tab, 5000)).fileName, "first.txt");
  const finishSecond = start(tab, "second.txt");
  const finishThird = start(tab, "third.txt");
  let settled = false;
  const waiting = browser.waitForDownload(tab, 5000).then((value) => { settled = true; return value; });
  finishSecond();
  start(other, "unrelated.txt")();
  start(tab, "later.txt")();
  await Promise.resolve();
  assert.equal(settled, false);
  finishThird();
  const result = await waiting;
  assert.equal(result.fileName, "third.txt");
  assert.equal(result.status, "completed");
});
