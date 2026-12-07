import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtemp, mkdir, writeFile, rm } from "node:fs/promises";
import { join } from "node:path";
import { tmpdir } from "node:os";
import test from "node:test";
import { accountProfileBaseEnvironment, assertAccountProfileContribution } from "../src/main/services/agentAccountProfiles.ts";
import { isolationPaths } from "../src/main/services/isolation/isolationPaths.ts";
import { AgentIsolation } from "../src/main/services/isolation/AgentIsolation.ts";
import { listProviderDirectory } from "../src/main/services/providerDirectory.ts";
const profile = (provider = "codex") => ({ id: "a", name: "A", provider, homePath: join(tmpdir(), "native-a"), launcherEnabled: true, limitsEnabled: true });

test("Windows named-account environments remove alternate-case credentials, endpoints and old homes", () => {
  const p = profile();
  const env = accountProfileBaseEnvironment(p, { Openai_Api_Key: "fixture", Openai_Base_Url: "https://example.test", Codex_Home: "old", Http_Proxy: "http://proxy.test" }, "win32");
  assert.deepEqual(env, { CODEX_HOME: p.homePath, Http_Proxy: "http://proxy.test" });
  const claude = accountProfileBaseEnvironment(profile("claude"), { Anthropic_Auth_Token: "fixture", Claude_Config_Dir: "old", CLAUDE_CODE_OAUTH_TOKEN: "fixture" }, "win32");
  assert.deepEqual(Object.keys(claude).sort(), ["CLAUDE_CONFIG_DIR", "CLAUDE_SECURESTORAGE_CONFIG_DIR"]);
  const nativeClaude = accountProfileBaseEnvironment(profile("claude"), { CLAUDE_CODE_USE_BEDROCK: "1", CLAUDE_CODE_USE_VERTEX: "1", CLAUDE_CODE_USE_FOUNDRY: "1" });
  assert.deepEqual(Object.keys(nativeClaude).sort(), ["CLAUDE_CONFIG_DIR", "CLAUDE_SECURESTORAGE_CONFIG_DIR"]);
});

test("plugins cannot override a selected subscription through environment or inline settings", () => {
  for (const [provider, args, env] of [
    ["codex", [], { OPENAI_API_KEY: "fixture" }],
    ["codex", ["-c", 'model_provider="other"'], {}],
    ["codex", ['--config=model_providers.openai.base_url="https://example.test"'], {}],
    ["codex", ["--profile=other"], {}],
    ["codex", ["-pother"], {}],
    ["codex", ["-p=other"], {}],
    ["codex", ["--oss"], {}],
    ["codex", ["--oss=true"], {}],
    ["codex", ["--local-provider", "ollama"], {}],
    ["codex", ["--local-provider=ollama"], {}],
    ["codex", ["--remote", "unix:///another.sock"], {}],
    ["codex", ["--remote=unix:///another.sock"], {}],
    ["codex", ["--remote-auth-token-env", "OTHER_TOKEN"], {}],
    ["codex", ["--remote-auth-token-env=OTHER_TOKEN"], {}],
    ["codex", ["--cloud"], {}],
    ["codex", ["--cloud=true"], {}],
    ["codex", ["cloud"], {}],
    ["codex", ["-c", '"model_provider"="other"'], {}],
    ["claude", [], { ANTHROPIC_AUTH_TOKEN: "fixture" }],
    ["claude", [], { CLAUDE_CODE_USE_BEDROCK: "1" }],
    ["claude", ["--settings", JSON.stringify({ env: { CLAUDE_CODE_USE_VERTEX: "1" } })], {}],
    ["claude", ["--settings", JSON.stringify({ env: { ANTHROPIC_BASE_URL: "https://example.test" } })], {}],
    ["claude", ["--settings", JSON.stringify({ apiKeyHelper: "echo fixture" })], {}],
    ["claude", ["--settings", "/tmp/settings.json"], {}]
  ]) assert.throws(() => assertAccountProfileContribution(profile(provider), { args, env }), /cannot replace/);
  assert.throws(() => assertAccountProfileContribution(profile(), { args: [], env: { Openai_Api_Key: "fixture" } }, "win32"), /cannot replace/);
  assert.doesNotThrow(() => assertAccountProfileContribution(profile("claude"), { args: ["--settings", JSON.stringify({ permissions: { allow: ["Read"] } })], env: {} }));
  assert.doesNotThrow(() => assertAccountProfileContribution(profile(), { args: ["-c", "model_reasoning_effort=high"], env: { ACCOUNT_LABEL: "safe" } }));
});

test("configured homes outside default directories remain private to their selected account", () => {
  const root = join(tmpdir(), "account-isolation-fixture"), home = join(root, "home"), a = join(root, "accounts", "a"), b = join(root, "accounts", "b");
  const paths = isolationPaths({ provider: "codex", cwd: join(root, "work"), sessionTemp: join(root, "temp"), env: { HOME: home, CODEX_HOME: a }, userDataPath: join(root, "app"), sessionId: "s", accountHomes: [a, b], namedAccount: true });
  assert.ok(paths.unreadable.includes(b));
  assert.ok(paths.unreadable.includes(join(home, ".codex")));
  assert.ok(!paths.unreadable.includes(a));
  assert.ok(paths.writable.includes(a));
  assert.ok(!paths.readableAgain.includes(b));
  const defaultPaths = isolationPaths({ provider: "codex", cwd: join(root, "work"), sessionTemp: join(root, "temp"), env: { HOME: home }, userDataPath: join(root, "app"), sessionId: "s", accountHomes: [a, b] });
  assert.ok(defaultPaths.unreadable.includes(a) && defaultPaths.unreadable.includes(b));
});

test("legacy isolated launches retain nested CLI homes without named accounts", () => {
  const root = join(tmpdir(), "legacy-account-isolation-fixture"), home = join(root, "home");
  const accountHome = join(home, ".codex", "work");
  const paths = isolationPaths({ provider: "codex", cwd: join(root, "work"), sessionTemp: join(root, "temp"),
    env: { HOME: home, CODEX_HOME: accountHome }, hostEnvironment: { HOME: home, CODEX_HOME: accountHome },
    userDataPath: join(root, "app"), sessionId: "legacy", accountHomes: [] });
  assert.ok(paths.writable.includes(accountHome));
  assert.ok(!paths.unreadable.includes(join(home, ".codex")));
});

test("the real isolation layer permits the selected home and denies the other account", async (t) => {
  const root = await mkdtemp(join(tmpdir(), "native-account-sandbox-"));
  try {
    const home = join(root, "home"), a = join(root, "a"), b = join(root, "b"), work = join(root, "work");
    for (const path of [home, a, b, work]) await mkdir(path);
    const defaultHome = join(home, ".codex"); await mkdir(defaultHome);
    await writeFile(join(defaultHome, "marker"), "default-account");
    await writeFile(join(a, "marker"), "account-a"); await writeFile(join(b, "marker"), "account-b");
    const env = { HOME: home, PATH: "/usr/bin:/bin", CODEX_HOME: a, OTHER_ACCOUNT: b, DEFAULT_ACCOUNT: defaultHome };
    const isolation = new AgentIsolation({ userDataPath: join(root, "app"), enabled: () => true, hostEnvironment: env, accountHomes: () => [a, b] });
    const capability = isolation.availability();
    if (!("layer" in capability)) { t.skip(capability.reason); return; }
    const wrapped = isolation.wrap({ sessionId: "account-proof", provider: "codex", cwd: work, command: "/bin/sh", args: ["-c", 'cat "$CODEX_HOME/marker"; if cat "$OTHER_ACCOUNT/marker" 2>/dev/null; then exit 7; fi; if cat "$DEFAULT_ACCOUNT/marker" 2>/dev/null; then exit 8; fi'], env, namedAccount: true });
    try {
      const result = spawnSync(wrapped.command, wrapped.args, { env: wrapped.env, encoding: "utf8", timeout: 10000 });
      assert.equal(result.status, 0, result.stderr);
      assert.equal(result.stdout, "account-a");
    } finally { wrapped.cleanup(); }
  } finally { await rm(root, { recursive: true, force: true }); }
});

test("provider directory resolves sign-in and CLI for the requesting session's account", () => {
  const p = profile(), seen = [];
  const directory = listProviderDirectory({
    cli: (provider, account) => { if (provider === "codex") seen.push(account?.id); return account?.provider === provider ? "available" : "unavailable"; },
    limits: account => ({ fetchedAt: 1, providers: [{ provider: "codex", accountProfileId: account.id, state: "available", source: "codex-app-server", fetchedAt: 1, windows: [] }] })
  }, [], p);
  const codex = directory.providers.find(entry => entry.id === "codex");
  assert.equal(codex.available, true); assert.equal(codex.signIn, "ok"); assert.deepEqual(seen, ["a"]);
});
