import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { runInNewContext } from "node:vm";
import { findAll, importWithFakeReact } from "./helpers/fake-react.mjs";
import {
  AGENT_PROVIDERS,
  hasConfiguredAccountCli,
  LIMIT_PROVIDERS,
  homeLauncherColumnCount,
  resolveHomeLimitProviders,
  resolveHomeLauncherProviders,
  setHomeLimitProviderEnabled,
  setHomeLauncherProviderEnabled
} from "../src/renderer/src/lib/providers.ts";

test("HOME terminal clicks do not pass mouse events as canvas positions", async () => {
  const source = await readFile(new URL("../src/renderer/src/features/home/HomeLauncherDock.tsx", import.meta.url), "utf8");
  const handler = source.match(/<button\b[^>]*className="launcher-button launcher-button--terminal"[^>]*onClick=\{([^}]+)\}/)?.[1];
  assert.ok(handler, "HOME terminal button has a click handler");
  const calls = [];
  const onClick = runInNewContext(`(${handler})`, {
    onOpenTerminal: (...args) => calls.push(args)
  });

  onClick({ type: "click", clientX: 500, clientY: 300 });

  assert.deepEqual(calls, [[]]);
});

test("HOME gives the personal canvas an independent OpenShell button and reserves exactly one column", async t => {
  const dock = await importWithFakeReact("src/renderer/src/features/home/HomeLauncherDock.tsx", "default");
  t.after(() => dock.__unmount());
  const settings = { locale: "en", homeLauncherProviders: [] };
  const calls = [];
  const personal = dock.__render(dock.default, { settings, onOpenContainers: (...args) => calls.push(args) });
  const button = node => node.type === "button" && node.props.title === "OpenShell · Podman";
  assert.equal(personal.props.style["--launcher-columns"], 4);
  findAll(personal, button)[0].props.onClick({ type: "click", clientX: 500, clientY: 300 });
  assert.deepEqual(calls, [[]]);
  const shared = dock.__render(dock.default, { settings });
  assert.equal(shared.props.style["--launcher-columns"], 3);
  assert.equal(findAll(shared, button).length, 0);
});

test("stale settings keep every current agent visible in the HOME launcher", () => {
  assert.deepEqual(resolveHomeLauncherProviders({}), AGENT_PROVIDERS);
});

test("the HOME launcher column count follows the buttons that are actually visible", () => {
  assert.equal(homeLauncherColumnCount([]), 3);
  assert.equal(homeLauncherColumnCount(["claude", "qwen", "kimi", "grok"]), 7);
  assert.equal(homeLauncherColumnCount(AGENT_PROVIDERS), AGENT_PROVIDERS.length + 3);
});

test("the HOME launcher follows the persisted provider subset in canonical order", () => {
  assert.deepEqual(
    resolveHomeLauncherProviders({ homeLauncherProviders: ["hermes", "codex"] }),
    ["codex", "hermes"]
  );
  assert.deepEqual(resolveHomeLauncherProviders({ homeLauncherProviders: [] }), []);
});

test("toggling one launcher provider preserves every unrelated choice", () => {
  assert.deepEqual(
    setHomeLauncherProviderEnabled(["codex", "kimi", "hermes"], "opencode", true),
    ["codex", "kimi", "opencode", "hermes"]
  );
  assert.deepEqual(
    setHomeLauncherProviderEnabled(["codex", "kimi", "opencode", "hermes"], "opencode", false),
    ["codex", "kimi", "hermes"]
  );
});

test("stale settings keep every real limit provider visible", () => {
  assert.deepEqual(resolveHomeLimitProviders({}), LIMIT_PROVIDERS);
});

test("HOME limit visibility is canonical and independent from launcher visibility", () => {
  assert.deepEqual(
    resolveHomeLimitProviders({
      homeLauncherProviders: ["grok"],
      homeLimitProviders: ["grok", "qwen", "kimi", "opencode", "codex"]
    }),
    ["codex", "qwen", "kimi", "opencode", "grok"]
  );
  assert.deepEqual(resolveHomeLimitProviders({ homeLimitProviders: [] }), []);
});

test("toggling a HOME limit provider preserves the other limit choices", () => {
  assert.deepEqual(
    setHomeLimitProviderEnabled(["codex", "kimi", "grok"], "opencode", true),
    ["codex", "kimi", "opencode", "grok"]
  );
  assert.deepEqual(
    setHomeLimitProviderEnabled(["codex", "kimi", "opencode", "grok"], "opencode", false),
    ["codex", "kimi", "grok"]
  );
});


test("custom account executables supply launcher and usage routes independently", () => {
  const profile = { id: "custom", name: "Custom", provider: "codex", homePath: "/accounts/custom", binaryPath: "/opt/codex", launcherEnabled: false, limitsEnabled: true };
  assert.equal(hasConfiguredAccountCli([profile], "codex", "launcher"), false, "usage-only profile cannot make Codex launchable");
  assert.equal(hasConfiguredAccountCli([profile], "codex", "limits"), true);
  assert.equal(hasConfiguredAccountCli([{ ...profile, launcherEnabled: true, limitsEnabled: false }], "codex", "launcher"), true);
  assert.equal(hasConfiguredAccountCli([{ ...profile, launcherEnabled: true, limitsEnabled: false }], "codex", "limits"), false);
  assert.equal(hasConfiguredAccountCli([{ ...profile, launcherEnabled: false, limitsEnabled: false }], "codex", "launcher"), false);
  assert.equal(hasConfiguredAccountCli([{ ...profile, launcherEnabled: false, limitsEnabled: false }], "codex", "limits"), false);
  assert.equal(hasConfiguredAccountCli([{ ...profile, binaryPath: undefined }], "codex", "limits"), false, "an account home alone is not proof of an installed default CLI");
  assert.equal(hasConfiguredAccountCli([profile], "claude", "limits"), false);
  assert.equal(hasConfiguredAccountCli(undefined, "codex", "launcher"), false);
});
