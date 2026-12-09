import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { parse as parseYaml } from "yaml";

import { ProviderRuntimeLaunchAdapters } from "../src/main/services/agent-runtime/ProviderRuntimeLaunch.ts";
import { AgentRuntimeBridge } from "../src/main/services/agent-runtime/AgentRuntimeBridge.ts";

const helper = Object.freeze({
  command: "/usr/bin/node",
  args: ["/app/hook-helper.mjs"]
});

async function fixture(t) {
  const root = await mkdtemp(join(tmpdir(), "canvastty-hermes-home-"));
  t.after(() => rm(root, { recursive: true, force: true }));
  return root;
}

function adaptersFor(root) {
  return new ProviderRuntimeLaunchAdapters({
    helper,
    runtimeDirectory: join(root, "lifecycle"),
    openCodePluginPath: "/app/opencode-plugin.mjs",
    hermesHomeDirectory: join(root, "hermes"),
    kimiHomeDirectory: join(root, "kimi"),
    grokHomeDirectory: join(root, "grok")
  });
}

test("a Hermes window's hooks are written into its own profile home", async (t) => {
  const root = await fixture(t);
  const adapters = adaptersFor(root);
  const profileHome = join(root, "hermes", "profiles", "yuta");

  const launch = adapters.prepare("hermes", "session-yuta", true, false, undefined, undefined, undefined, undefined, profileHome);
  const config = parseYaml(await readFile(join(profileHome, "config.yaml"), "utf8"));
  assert.match(config.hooks.on_session_end[0].command, /'idle' 'on_session_end'|"idle" "on_session_end"/u);
  // The root home must stay untouched: writing there would put hooks in a config this session
  // never reads, since `-p yuta` re-homed the process away from it.
  await assert.rejects(readFile(join(root, "hermes", "config.yaml"), "utf8"), /ENOENT/u);

  launch.releaseConfiguration();
  await assert.rejects(readFile(join(profileHome, "config.yaml"), "utf8"), /ENOENT/u);
});

test("two Hermes windows in different profiles keep their own hooks independently", async (t) => {
  const root = await fixture(t);
  const adapters = adaptersFor(root);
  const yuta = join(root, "hermes", "profiles", "yuta");
  const sol = join(root, "hermes", "profiles", "sol");

  const first = adapters.prepare("hermes", "session-yuta", true, false, undefined, undefined, undefined, undefined, yuta);
  const second = adapters.prepare("hermes", "session-sol", true, false, undefined, undefined, undefined, undefined, sol);
  await readFile(join(yuta, "config.yaml"), "utf8");
  await readFile(join(sol, "config.yaml"), "utf8");

  // Releasing one window must not strip the other profile's hooks — a single shared slot would.
  first.releaseConfiguration();
  await assert.rejects(readFile(join(yuta, "config.yaml"), "utf8"), /ENOENT/u);
  const sol_config = parseYaml(await readFile(join(sol, "config.yaml"), "utf8"));
  assert.match(sol_config.hooks.on_session_end[0].command, /'idle' 'on_session_end'/u);

  second.releaseConfiguration();
  await assert.rejects(readFile(join(sol, "config.yaml"), "utf8"), /ENOENT/u);
});

test("two windows in the same profile share one overlay until the last one leaves", async (t) => {
  const root = await fixture(t);
  const adapters = adaptersFor(root);
  const yuta = join(root, "hermes", "profiles", "yuta");

  const first = adapters.prepare("hermes", "session-a", true, false, undefined, undefined, undefined, undefined, yuta);
  const second = adapters.prepare("hermes", "session-b", true, false, undefined, undefined, undefined, undefined, yuta);
  await readFile(join(yuta, "config.yaml"), "utf8");

  first.releaseConfiguration();
  // The second window is still live, so the hooks must survive the first window's teardown.
  await readFile(join(yuta, "config.yaml"), "utf8");

  second.releaseConfiguration();
  await assert.rejects(readFile(join(yuta, "config.yaml"), "utf8"), /ENOENT/u);
});

test("omitting the profile home falls back to the configured Hermes root", async (t) => {
  const root = await fixture(t);
  const adapters = adaptersFor(root);
  const launch = adapters.prepare("hermes", "session-root", true);
  const config = parseYaml(await readFile(join(root, "hermes", "config.yaml"), "utf8"));
  assert.match(config.hooks.on_session_end[0].command, /'idle' 'on_session_end'|"idle" "on_session_end"/u);
  launch.releaseConfiguration();
});

test("revoking hooks clears the profile home the live session actually used", async (t) => {
  const root = await fixture(t);
  const profileHome = join(root, "hermes", "profiles", "yuta");

  // The bridge is what carries a window's own home from the manager down to the adapter chain.
  const bridge = new AgentRuntimeBridge(
    { registerSession: () => null, revokeTerminalSession() {}, currentStatus: () => null },
    {
      helper,
      runtimeDirectory: join(root, "lifecycle"),
      openCodePluginPath: "/app/opencode-plugin.mjs",
      hermesHomeDirectory: join(root, "hermes"),
      kimiHomeDirectory: join(root, "kimi"),
      grokHomeDirectory: join(root, "grok")
    }
  );

  const observed = bridge.prepareLaunch({
    terminalSessionId: "session-hooked",
    provider: "hermes",
    cwd: "/tmp/project",
    hermesHomeDirectory: profileHome
  });
  await readFile(join(profileHome, "config.yaml"), "utf8");

  observed.cleanup();
  await assert.rejects(readFile(join(profileHome, "config.yaml"), "utf8"), /ENOENT/u);
});