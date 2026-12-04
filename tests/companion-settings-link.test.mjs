import assert from "node:assert/strict";
import test from "node:test";
import { readFile } from "node:fs/promises";
import { build } from "esbuild";

const compiled = await build({
  entryPoints: ["src/renderer/src/features/settings/CompanionLink.tsx"],
  write: false, bundle: true, platform: "node", format: "esm", jsx: "automatic",
  define: { "process.env.NODE_ENV": '"production"' },
});
const { CompanionLink } = await import("data:text/javascript;base64," +
  Buffer.from(compiled.outputFiles[0].contents).toString("base64"));

test("companion URLs keep their href and open with the desktop bridge", async (t) => {
  const settings = await readFile(new URL("../src/renderer/src/features/settings/EvenG2Controls.tsx", import.meta.url), "utf8");
  assert.equal(settings.match(/<CompanionLink\s/g)?.length, 3);
  const opened = [];
  let fail = false;
  globalThis.window = { canvasTTY: { external: { openUrl: async (url) => {
    if (fail) throw new Error("Open failed");
    opened.push(url);
  } } } };
  t.after(() => { delete globalThis.window; });
  const errors = [];
  for (const origin of ["https://pc.tailnet.ts.net", "http://127.0.0.1:3481"]) {
    const link = CompanionLink({ origin, onError: (message) => errors.push(message) });
    assert.equal(link.props.href, origin + "/mobile/");
    const click = new Event("click", { cancelable: true });
    link.props.onClick(click);
    assert.ok(click.defaultPrevented);
    assert.equal(opened.at(-1), link.props.href);
  }
  fail = true;
  CompanionLink({ origin: "http://127.0.0.1:3481", onError: (message) => errors.push(message) })
    .props.onClick(new Event("click", { cancelable: true }));
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual(errors, ["Open failed"]);
});
