import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { parse as parseYaml } from "yaml";

import { ProviderLaunchAdapters } from "../src/main/services/agent-browser/ProviderLaunch.ts";

const helper = Object.freeze({ command: "/usr/bin/node", args: ["/app/mcp-helper.mjs"] });

const providerClis = Object.freeze({
  get(provider) {
    return Object.freeze({
      state: "available",
      provider,
      executable: `/resolved/${provider}`,
      launcher: "native",
      environment: Object.freeze({ PATH: "/resolved:/usr/bin" }),
      checked: Object.freeze([{ path: `/resolved/${provider}`, result: "selected" }])
    });
  },
  snapshot() {
    throw new Error("Provider launch tests do not need a complete snapshot.");
  }
});

async function fixture(t) {
  const root = await mkdtemp(join(tmpdir(), "canvastty-hermes-mcp-"));
  t.after(() => rm(root, { recursive: true, force: true }));
  return root;
}

function adaptersFor(root) {
  return new ProviderLaunchAdapters({
    helper,
    providerClis,
    runtimeDirectory: join(root, "runtime"),
    hermesHomeDirectory: join(root, "hermes"),
    kimiHomeDirectory: join(root, "kimi")
  });
}

test("the browser MCP entry lands in the Hermes profile home the window runs in", async (t) => {
  const root = await fixture(t);
  const adapters = adaptersFor(root);
  const yuta = join(root, "hermes", "profiles", "yuta");

  const launch = adapters.prepare("hermes", "connection-1", yuta);
  const config = parseYaml(await readFile(join(yuta, "config.yaml"), "utf8"));
  assert.ok(config.mcp_servers.canvastty_browser, "the bridge entry must exist in the profile");
  // The root home must not receive it: `-p yuta` means the root config is never read by this run.
  await assert.rejects(readFile(join(root, "hermes", "config.yaml"), "utf8"), /ENOENT/u);

  launch.releaseConfiguration();
  await assert.rejects(readFile(join(yuta, "config.yaml"), "utf8"), /ENOENT/u);
});

test("two Hermes profiles hold their own MCP overlay, and one teardown leaves the other", async (t) => {
  const root = await fixture(t);
  const adapters = adaptersFor(root);
  const yuta = join(root, "hermes", "profiles", "yuta");
  const sol = join(root, "hermes", "profiles", "sol");

  const first = adapters.prepare("hermes", "connection-yuta", yuta);
  const second = adapters.prepare("hermes", "connection-sol", sol);
  await readFile(join(yuta, "config.yaml"), "utf8");
  await readFile(join(sol, "config.yaml"), "utf8");

  first.releaseConfiguration();
  await assert.rejects(readFile(join(yuta, "config.yaml"), "utf8"), /ENOENT/u);
  assert.ok(parseYaml(await readFile(join(sol, "config.yaml"), "utf8")).mcp_servers.canvastty_browser);

  second.releaseConfiguration();
  await assert.rejects(readFile(join(sol, "config.yaml"), "utf8"), /ENOENT/u);
});

test("omitting the profile home keeps the previous root-home behavior", async (t) => {
  const root = await fixture(t);
  const adapters = adaptersFor(root);
  const launch = adapters.prepare("hermes", "connection-root");
  const config = parseYaml(await readFile(join(root, "hermes", "config.yaml"), "utf8"));
  assert.ok(config.mcp_servers.canvastty_browser);
  launch.releaseConfiguration();
});

test("startup recovery sweeps named-profile homes as well as the root", async (t) => {
  const root = await fixture(t);
  const adapters = adaptersFor(root);
  const yuta = join(root, "hermes", "profiles", "yuta");

  // Simulate an interrupted run: an owned overlay journal plus the mutated config it wrote.
  adapters.prepare("hermes", "connection-crashed", yuta);
  await readFile(join(yuta, "config.yaml"), "utf8");

  adapters.recoverHermesConfiguration([yuta]);
  // Recovery must have found the profile's artifacts where the launch wrote them.
  await assert.rejects(readFile(join(yuta, "config.yaml"), "utf8"), /ENOENT/u);
  await assert.rejects(
    readFile(join(yuta, ".canvastty-hermes-browser-recovery.json"), "utf8"),
    /ENOENT/u
  );
});