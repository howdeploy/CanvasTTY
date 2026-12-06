import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { readFile } from "node:fs/promises";
import { stripTypeScriptTypes } from "node:module";
import test from "node:test";
import { runInNewContext } from "node:vm";

const source = await readFile(new URL("../src/main/services/browser/BrowserHudSmokeInput.ts", import.meta.url), "utf8");
const driver = stripTypeScriptTypes(source.replace(/^import .*;\r?\n/gmu, "")
  .replace("export function", "function").replace("import.meta.url", "moduleUrl"));

test("macOS cleans up the batch when a native send loses focus between down and up", async () => {
  const calls = [];
  const mac = {
    send(_handle, type) {
      calls.push(type);
      if (type === "move") throw Error("focus lost");
    },
    releaseHeld() { calls.push("release"); }
  };
  const create = runInNewContext(driver + "; createBrowserHudSmokeInput", {
    process: { platform: "darwin" }, moduleUrl: import.meta.url, createRequire: () => () => mac, delay: async () => {}
  });
  const input = create({
    getNativeWindowHandle: () => Buffer.alloc(8),
    isFocused: () => true,
    webContents: { getZoomFactor: () => 1 }
  }, "driver.node");
  const point = { x: 50, y: 30 };
  await assert.rejects(input.route([
    { type: "keyDown", key: "Shift" }, { type: "down", point }, { type: "move", point }, { type: "up", point }
  ]), /focus lost/);
  assert.deepEqual(calls, ["keyDown", "down", "move", "release"]);
});

for (const stalled of [false, true]) {
  test(`input timeout waits for helper exit (${stalled ? "forced termination" : "graceful cleanup"})`, async (t) => {
    t.mock.timers.enable({ apis: ["setTimeout"] });
    const signals = [];
    const child = Object.assign(new EventEmitter(), {
      stderr: new EventEmitter(),
      stdin: Object.assign(new EventEmitter(), { end() {} }),
      kill(signal) { signals.push(signal); }
    });
    const run = runInNewContext(driver + "; runHelper", { spawn: () => child, setTimeout, clearTimeout });
    let error;
    const done = run("python3", [], "").catch((cause) => { error = cause; });
    t.mock.timers.tick(7000);
    await Promise.resolve();
    assert.deepEqual(signals, ["SIGTERM"]);
    assert.equal(error, undefined);
    if (stalled) {
      t.mock.timers.tick(1000);
      assert.deepEqual(signals, ["SIGTERM", "SIGKILL"]);
    }
    child.emit("close", stalled ? null : 1, stalled ? "SIGKILL" : null);
    await done;
    assert.match(error.message, /timed out/);
    if (stalled) assert.match(error.message, /cleanup unconfirmed/);
    t.mock.timers.tick(2000);
    assert.equal(signals.length, stalled ? 2 : 1);
  });
}
