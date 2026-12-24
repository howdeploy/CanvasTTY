import { listProviderDirectory } from "../src/main/services/providerDirectory.ts";
import assert from "node:assert/strict";
import { chmod, mkdir, mkdtemp, readFile, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { LimitsService, withoutAccountScope } from "../src/main/services/LimitsService.ts";

async function fixture(run) {
  const root = await mkdtemp(join(tmpdir(), "canvastty-account-limits-"));
  const services = [];
  try {
    const script = join(root, "codex.mjs");
    await writeFile(script, `#!${process.execPath}
import { appendFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";
const home = process.env.CODEX_HOME;
appendFileSync(home + "/starts", "start\\n");
writeFileSync(home + "/ambient-overrides", JSON.stringify(["OPENAI_API_KEY", "OPENAI_BASE_URL"].filter(key => process.env[key])));
const reply = (id, result) => process.stdout.write(JSON.stringify({ id, result }) + "\\n");
createInterface({ input: process.stdin }).on("line", line => {
  const m = JSON.parse(line);
  if (typeof m.id !== "number") return;
  if (m.method === "initialize") return reply(m.id, {});
  if (m.method === "account/read") return reply(m.id, {
    requiresOpenaiAuth: true, account: existsSync(home + "/signed-out") ? null : { type: "chatgpt" }
  });
  if (m.method !== "account/rateLimits/read") return;
  appendFileSync(home + "/reads", "read\\n");
  writeFileSync(home + "/reading", "yes");
  const finish = () => {
    if (existsSync(home + "/hold") && !existsSync(home + "/release")) return setTimeout(finish, 5);
    if (existsSync(home + "/fail")) return process.stdout.write(JSON.stringify({ id: m.id, error: { code: -32603 } }) + "\\n");
    const percent = Number(readFileSync(home + "/percent", "utf8"));
    reply(m.id, { rateLimits: { limitId: "codex", primary: {
      usedPercent: percent, windowDurationMins: 300, resetsAt: 1900000000
    }, secondary: { usedPercent: percent / 2, windowDurationMins: 10080, resetsAt: 1900500000 } } });
  };
  finish();
});
`);
    await chmod(script, 0o755);
    let executable = script;
    if (process.platform === "win32") {
      executable = join(root, "codex.cmd");
      await writeFile(executable, `@echo off\r\n"${process.execPath}" "${script}" %*\r\n`);
    }
    const account = async (id, percent = 20) => {
      const homePath = join(root, id);
      await mkdir(homePath);
      await writeFile(join(homePath, "percent"), String(percent));
      await writeFile(join(homePath, "auth.json"), auth(id));
      return { id, name: `Account ${id.toUpperCase()}`, provider: "codex", homePath, launcherEnabled: true, limitsEnabled: true };
    };
    const defaultAccount = await account("default", 33);
    const registry = {
      get(provider) {
        return provider === "codex" || provider === "claude"
          ? { state: "available", provider, executable, launcher: process.platform === "win32" ? "batch" : "native",
              commandPrompt: process.env.ComSpec, environment: { PATH: process.env.PATH ?? "", CODEX_HOME: defaultAccount.homePath }, checked: [] }
          : { state: "unavailable", provider, reason: "cli-not-found", checked: [], diagnostic: "" };
      }, snapshot() { return {}; }
    };
    const service = (profiles, options = {}) => {
      const result = new LimitsService(registry, "test", {
        environment: { CODEX_HOME: defaultAccount.homePath }, cacheTtlMs: 0,
        ...(profiles ? { accountProfiles: profiles } : {}), ...options,
        claude: { homeDirectory: root, ...options.claude }
      });
      services.push(result);
      return result;
    };
    await run({ root, account, service, defaultAccount });
  } finally {
    services.forEach(service => service.dispose());
    await rm(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 20 });
  }
}

const auth = id => JSON.stringify({ tokens: { account_id: `fixture-${id}`, access_token: "fixture", refresh_token: "fixture", id_token: "fixture-id" } });
const count = async (home, file) => (await readFile(join(home, file), "utf8").catch(() => "")).trim().split("\n").filter(Boolean).length;
async function waitForFile(path) {
  const deadline = Date.now() + 5000;
  while (Date.now() < deadline) {
    if (await stat(path).then(() => true, () => false)) return;
    await new Promise(resolve => setTimeout(resolve, 5));
  }
  assert.fail(`Timed out waiting for fixture ${path}`);
}

function percent(snapshot) {
  assert.ok(snapshot.state === "available" || snapshot.state === "stale");
  return snapshot.windows[0].usedPercent;
}

test("named Codex accounts use distinct homes, labels and quotas without probing the default account", async () => {
  await fixture(async ({ account, service, defaultAccount }) => {
    const a = await account("a", 12), b = await account("b", 78);
    const limits = service(() => [a, b]);
    const { providers } = await limits.getProviders(["codex"]);
    assert.deepEqual(providers.map(p => [p.accountProfileId, p.accountProfileName, percent(p)]), [["a", "Account A", 12], ["b", "Account B", 78]]);
    assert.notEqual(providers[0].accountScope, providers[1].accountScope);
    assert.equal(await count(defaultAccount.homePath, "starts"), 0);
    const publicSnapshot = JSON.stringify(withoutAccountScope({ fetchedAt: 1, providers }));
    for (const secret of ["fixture-a", "fixture-b", "fixture", "fixture", "fixture-id"]) assert.equal(publicSnapshot.includes(secret), false);
    assert.equal(publicSnapshot.includes("accountScope"), false);
  });
});

test("disabling all named limits never starts a default or account CLI", async () => {
  await fixture(async ({ account, service, defaultAccount }) => {
    const a = { ...await account("a"), limitsEnabled: false };
    const limits = service(() => [a]);
    assert.deepEqual((await limits.getProviders(["codex"])).providers, []);
    assert.equal(await count(a.homePath, "starts"), 0);
    assert.equal(await count(defaultAccount.homePath, "starts"), 0);
  });
});

test("the default CLI keeps its existing behavior when no accounts are configured", async () => {
  await fixture(async ({ service }) => {
    for (const callback of [undefined, () => []]) {
      const snapshot = (await service(callback).getProviders(["codex"])).providers[0];
      assert.equal(percent(snapshot), 33);
      assert.equal(snapshot.accountProfileId, undefined);
    }
  });
});

test("one signed-out account does not hide another account's quota", async () => {
  await fixture(async ({ account, service }) => {
    const a = await account("a", 12), b = await account("b", 78);
    await writeFile(join(b.homePath, "signed-out"), "yes");
    const { providers } = await service(() => [a, b]).getProviders(["codex"]);
    assert.equal(percent(providers[0]), 12);
    assert.equal(providers[1].state, "unavailable");
    assert.equal(providers[1].reason, "not-authenticated");
    assert.equal(providers[1].accountProfileId, "b");
  });
});

test("stale quota and account changes stay isolated to their account", async () => {
  await fixture(async ({ account, service }) => {
    const a = await account("a", 12), b = await account("b", 78);
    const limits = service(() => [a, b]);
    await limits.getProviders(["codex"]);
    await writeFile(join(a.homePath, "fail"), "yes");
    await writeFile(join(b.homePath, "percent"), "64");
    let providers = (await limits.getProviders(["codex"])).providers;
    assert.equal(providers[0].state, "stale");
    assert.equal(percent(providers[0]), 12);
    assert.equal(providers[1].state, "available");
    assert.equal(percent(providers[1]), 64);
    await writeFile(join(a.homePath, "auth.json"), auth("replacement"));
    await writeFile(join(a.homePath, "signed-out"), "yes");
    providers = (await limits.getProviders(["codex"])).providers;
    assert.equal(providers[0].state, "unavailable");
    assert.equal(percent(providers[1]), 64);
  });
});

test("editing and deleting profiles invalidate the cached aggregate and account service", async () => {
  await fixture(async ({ account, service }) => {
    const a = await account("a", 12), b = await account("b", 78);
    let profiles = [a];
    const limits = service(() => profiles, { cacheTtlMs: 60_000 });
    let snapshot = await limits.get();
    assert.equal(percent(snapshot.providers.find(p => p.provider === "codex")), 12);
    profiles = [{ ...a, homePath: b.homePath, name: "Renamed" }];
    assert.equal(limits.peek(), null);
    snapshot = await limits.get();
    const updated = snapshot.providers.find(p => p.provider === "codex");
    assert.equal(updated.accountProfileName, "Renamed");
    assert.equal(percent(updated), 78);
    profiles = [{ ...profiles[0], limitsEnabled: false }];
    snapshot = await limits.get();
    assert.equal(snapshot.providers.some(p => p.provider === "codex"), false);
    profiles = [];
    snapshot = await limits.get();
    const native = snapshot.providers.find(p => p.provider === "codex");
    assert.equal(native.accountProfileId, undefined);
    assert.equal(percent(native), 33);
  });
});

test("a settings change during a probe cannot republish the previous account", async () => {
  await fixture(async ({ account, service }) => {
    const a = await account("a", 12), b = await account("b", 78);
    await writeFile(join(a.homePath, "hold"), "yes");
    let profiles = [a];
    const limits = service(() => profiles);
    const oldRequest = limits.getProviders(["codex"]);
    await waitForFile(join(a.homePath, "reading"));
    profiles = [b];
    const currentRequest = limits.getProviders(["codex"]);
    for (const snapshot of await Promise.all([oldRequest, currentRequest])) {
      assert.deepEqual(snapshot.providers.map(p => p.accountProfileId), ["b"]);
      assert.equal(percent(snapshot.providers[0]), 78);
    }
  });
});

test("at most two named account probes run at once", async () => {
  await fixture(async ({ account, service }) => {
    const profiles = await Promise.all([account("a"), account("b"), account("c")]);
    await Promise.all(profiles.map(profile => writeFile(join(profile.homePath, "hold"), "yes")));
    const limits = service(() => profiles);
    const result = limits.getProviders(["codex"]);
    await Promise.all(profiles.slice(0, 2).map(profile => waitForFile(join(profile.homePath, "reading"))));
    assert.equal(await stat(join(profiles[2].homePath, "reading")).then(() => true, () => false), false);
    await writeFile(join(profiles[0].homePath, "release"), "yes");
    await waitForFile(join(profiles[2].homePath, "reading"));
    await Promise.all(profiles.slice(1).map(profile => writeFile(join(profile.homePath, "release"), "yes")));
    assert.equal((await result).providers.length, 3);
  });
});

test("Claude profiles read independent credential roots and keep their own backoff", async () => {
  await fixture(async ({ account, service }) => {
    const a = { ...await account("a"), provider: "claude" }, b = { ...await account("b"), provider: "claude" };
    await writeFile(join(a.homePath, ".credentials.json"), JSON.stringify({ claudeAiOauth: { accessToken: "fixture-a" } }));
    await writeFile(join(b.homePath, ".credentials.json"), JSON.stringify({ claudeAiOauth: { accessToken: "fixture-b" } }));
    const calls = [];
    let failA = false;
    const originalFetch = globalThis.fetch;
    globalThis.fetch = async (_url, init) => {
      const token = init.headers.authorization.replace("Bearer ", "");
      calls.push(token);
      if (failA && token.endsWith("-a")) return new Response("{}", { status: 429, headers: { "retry-after": "60" } });
      return new Response(JSON.stringify({ five_hour: { utilization: token.endsWith("-a") ? 11 : 77, resets_at: "2030-01-01T00:00:00Z" } }));
    };
    try {
      const limits = service(() => [a, b], { claude: { platform: "linux" } });
      let providers = (await limits.getProviders(["claude"])).providers;
      assert.deepEqual(providers.map(percent), [11, 77]);
      failA = true;
      providers = (await limits.getProviders(["claude"])).providers;
      assert.equal(providers[0].state, "stale");
      assert.equal(providers[0].reason, "rate-limited");
      assert.equal(providers[1].state, "available");
      assert.deepEqual(providers.map(percent), [11, 77]);
      const countA = calls.filter(token => token.endsWith("-a")).length;
      const countB = calls.filter(token => token.endsWith("-b")).length;
      await limits.getProviders(["claude"]);
      assert.equal(calls.filter(token => token.endsWith("-a")).length, countA, "A is in its own backoff");
      assert.equal(calls.filter(token => token.endsWith("-b")).length, countB + 1, "B remains readable");
    } finally { globalThis.fetch = originalFetch; }
  });
});


test("refreshing provider CLIs drops each account cache", async () => {
  await fixture(async ({ account, service }) => {
    const a = await account("a", 12);
    const limits = service(() => [a], { cacheTtlMs: 60_000 });
    assert.equal(percent((await limits.getProviders(["codex"])).providers[0]), 12);
    await writeFile(join(a.homePath, "percent"), "55");
    await limits.providerClisRefreshed();
    assert.equal(percent((await limits.getProviders(["codex"])).providers[0]), 55);
  });
});


test("a named Codex account cannot inherit an ambient API key or backend", async () => {
  await fixture(async ({ account, service }) => {
    const a = await account("a", 12);
    const limits = service(() => [a], { environment: {
      ...process.env, OPENAI_API_KEY: "fixture", OPENAI_BASE_URL: "https://unrelated.example/v1"
    } });
    const snapshot = (await limits.getProviders(["codex"])).providers[0];
    assert.equal(percent(snapshot), 12);
    assert.deepEqual(JSON.parse(await readFile(join(a.homePath, "ambient-overrides"), "utf8")), []);
  });
});

for (const failure of ["401", "network"]) {
  test(`replacing a named Claude credential cannot reuse the previous quota after ${failure}`, async () => {
    await fixture(async ({ account, service }) => {
      const a = { ...await account("a"), provider: "claude" };
      const credentials = join(a.homePath, ".credentials.json");
      await writeFile(credentials, JSON.stringify({ claudeAiOauth: { accessToken: "fixture-one" } }));
      const originalFetch = globalThis.fetch;
      globalThis.fetch = async (_url, init) => {
        if (init.headers.authorization === "Bearer fixture-one") {
          return Response.json({ five_hour: { utilization: 11 } });
        }
        if (failure === "401") return new Response("{}", { status: 401 });
        throw new Error("fixture transport failure");
      };
      try {
        const limits = service(() => [a], { claude: { platform: "linux" } });
        const previous = (await limits.getProviders(["claude"])).providers[0];
        assert.equal(percent(previous), 11);
        await writeFile(credentials, JSON.stringify({ claudeAiOauth: { accessToken: "fixture-two" } }));
        const current = (await limits.getProviders(["claude"])).providers[0];
        assert.equal(current.state, "unavailable");
        assert.equal(current.reason, failure === "401" ? "not-authenticated" : "protocol-error");
        assert.equal(current.accountScope, undefined);
        assert.equal(current.windows, undefined);
      } finally { globalThis.fetch = originalFetch; }
    });
  });
}

test("renaming account A does not discard account B's throttle backoff", async () => {
  await fixture(async ({ account, service }) => {
    const a = { ...await account("a"), provider: "claude" }, b = { ...await account("b"), provider: "claude" };
    await writeFile(join(a.homePath, ".credentials.json"), JSON.stringify({ claudeAiOauth: { accessToken: "fixture-a" } }));
    await writeFile(join(b.homePath, ".credentials.json"), JSON.stringify({ claudeAiOauth: { accessToken: "fixture-b" } }));
    const calls = [];
    const originalFetch = globalThis.fetch;
    globalThis.fetch = async (_url, init) => {
      calls.push(init.headers.authorization);
      return init.headers.authorization.endsWith("-b")
        ? new Response("{}", { status: 429, headers: { "retry-after": "60" } })
        : Response.json({ five_hour: { utilization: 11 } });
    };
    try {
      let profiles = [a, b];
      const limits = service(() => profiles, { claude: { platform: "linux" } });
      assert.equal((await limits.getProviders(["claude"])).providers[1].reason, "rate-limited");
      profiles = [{ ...a, name: "Renamed A" }, b];
      const next = await limits.getProviders(["claude"]);
      assert.equal(next.providers[0].accountProfileName, "Renamed A");
      assert.equal(next.providers[1].reason, "rate-limited");
      assert.equal(calls.filter(token => token.endsWith("-b")).length, 1);
    } finally { globalThis.fetch = originalFetch; }
  });
});

test("legacy quota consumers keep the default account even when named profiles exist", async () => {
  await fixture(async ({ account, service, defaultAccount }) => {
    const a = await account("a", 12), b = await account("b", 78);
    const limits = service(() => [a, b], { cacheTtlMs: 60_000 });
    const legacy = (await limits.getDefaultProviders(["codex"])).providers;
    assert.equal(legacy.length, 1);
    assert.equal(legacy[0].accountProfileId, undefined);
    assert.equal(percent(legacy[0]), 33);
    assert.equal(await count(a.homePath, "starts"), 0);
    assert.equal(await count(b.homePath, "starts"), 0);
    assert.deepEqual((await limits.getProviders(["codex"])).providers.map(percent), [12, 78]);
    const aggregate = await limits.get();
    assert.equal(aggregate.providers.filter(profile => profile.provider === "codex").length, 2);
    const defaultAggregate = await limits.getDefault();
    const native = defaultAggregate.providers.filter(profile => profile.provider === "codex");
    assert.equal(native.length, 1);
    assert.equal(native[0].accountProfileId, undefined);
    assert.equal(percent(native[0]), 33);
    assert.equal(await count(defaultAccount.homePath, "reads"), 1, "default reads share the native cache");
  });
});

test("cached provider discovery follows the requesting account and never substitutes another profile", async () => {
  await fixture(async ({ account, service }) => {
    const a = await account("a", 12), b = await account("b", 78);
    const limits = service(() => [a, b]);
    await limits.getProviders(["codex"]);
    const cachedA = limits.peekForAccount(a)?.providers.find(p => p.provider === "codex");
    const cachedB = limits.peekForAccount(b)?.providers.find(p => p.provider === "codex");
    assert.deepEqual([cachedA.accountProfileId, percent(cachedA)], ["a", 12]);
    assert.deepEqual([cachedB.accountProfileId, percent(cachedB)], ["b", 78]);
    assert.equal(limits.peekForAccount()?.providers.find(p => p.provider === "codex"), undefined);
    assert.equal(limits.peekForAccount({ ...a, homePath: b.homePath })?.providers.find(p => p.provider === "codex"), undefined);
  });
});

for (const outcome of ["network failure", "success", "429"]) {
  test(`a Claude credential switch during ${outcome} discards the old request's quota and backoff`, async () => {
    await fixture(async ({ account, service }) => {
      const a = { ...await account("a"), provider: "claude" };
      const credentials = join(a.homePath, ".credentials.json");
      await writeFile(credentials, JSON.stringify({ claudeAiOauth: { accessToken: "fixture-one" } }));
      let release, entered, calls = 0;
      const held = new Promise(resolve => { release = resolve; });
      const started = new Promise(resolve => { entered = resolve; });
      const originalFetch = globalThis.fetch;
      globalThis.fetch = async (_url, init) => {
        calls += 1;
        if (calls === 1) return Response.json({ five_hour: { utilization: 11 } });
        if (calls === 2) {
          assert.equal(init.headers.authorization, "Bearer fixture-one");
          entered();
          await held;
          if (outcome === "network failure") throw new Error("fixture transport failure");
          if (outcome === "429") return new Response("{}", { status: 429, headers: { "retry-after": "60" } });
          return Response.json({ five_hour: { utilization: 12 } });
        }
        assert.equal(init.headers.authorization, "Bearer fixture-two");
        return Response.json({ five_hour: { utilization: 77 } });
      };
      try {
        const limits = service(() => [a], { claude: { platform: "linux" } });
        const previous = (await limits.getProviders(["claude"])).providers[0];
        assert.equal(percent(previous), 11);
        const pending = limits.getProviders(["claude"]);
        await started;
        await writeFile(credentials, JSON.stringify({ claudeAiOauth: { accessToken: "fixture-two" } }));
        release();
        const interrupted = (await pending).providers[0];
        assert.equal(interrupted.state, "unavailable");
        assert.equal(interrupted.windows, undefined);
        assert.equal(interrupted.accountScope, undefined);
        assert.equal(calls, 2, "scope recheck is local and never makes another usage request");
        const current = (await limits.getProviders(["claude"])).providers[0];
        assert.equal(current.state, "available");
        assert.equal(percent(current), 77);
        assert.notEqual(current.accountScope, previous.accountScope);
      } finally { release(); globalThis.fetch = originalFetch; }
    });
  });
}

test("renaming retains running-account sign-in and Claude retry backoff", async () => {
  await fixture(async ({ account, service }) => {
    const a = { ...await account("a"), provider: "claude" };
    await writeFile(join(a.homePath, ".credentials.json"), JSON.stringify({ claudeAiOauth: { accessToken: "fixture-a" } }));
    let profiles = [a], limited = false, calls = 0;
    const oldFetch = globalThis.fetch;
    globalThis.fetch = async () => {
      calls++;
      return limited ? new Response("{}", { status: 429, headers: { "retry-after": "60" } })
        : new Response(JSON.stringify({ five_hour: { utilization: 12, resets_at: "2030-01-01T00:00:00Z" } }));
    };
    try {
      const limits = service(() => profiles, { claude: { platform: "linux" } });
      await limits.getProviders(["claude"]);
      profiles = [{ ...a, name: "Renamed A" }];
      await limits.getProviders(["claude"]);
      const status = listProviderDirectory({ cli: () => "available", limits: () => limits.peekForAccount(a) }, [], a).providers.find(p => p.id === "claude").signIn;
      assert.equal(status, "ok");
      limited = true;
      await limits.getProviders(["claude"]);
      const before = calls;
      await limits.getProviders(["claude"]);
      assert.equal(calls, before, "confirmed 429 backoff is active");
      profiles = [{ ...profiles[0], name: "Renamed again", launcherEnabled: false }];
      await limits.getProviders(["claude"]);
      assert.equal(calls, before, "metadata edits retain backoff");
    } finally { globalThis.fetch = oldFetch; }
  });
});

test("Usage-off stays hidden after rename while another account remains enabled", async () => {
  await fixture(async ({ account, service }) => {
    const off = { ...await account('off'), limitsEnabled: false };
    const on = await account('on');
    let profiles = [off, on];
    const limits = service(() => profiles);
    await limits.getProviders(['codex']);
    profiles = [{ ...off, name: 'Renamed off' }, on];
    const snapshot = await limits.getProviders(['codex']);
    assert.deepEqual(snapshot.providers.map(row => row.accountProfileId), ['on']);
    assert.equal(await count(off.homePath, 'starts'), 0);
  });
});

test("rename during an account read reuses the connection and publishes the latest label", async () => {
  await fixture(async ({ account, service }) => {
    const a = await account('a'); let profiles = [a];
    const limits = service(() => profiles, { cacheTtlMs: 60_000 });
    await writeFile(join(a.homePath, 'hold'), 'yes');
    const reading = limits.getProviders(['codex']);
    await waitForFile(join(a.homePath, 'reading'));
    profiles = [{ ...a, name: 'Renamed while loading', launcherEnabled: false }];
    limits.peek();
    await writeFile(join(a.homePath, 'release'), 'yes');
    const snapshot = await reading;
    assert.equal(snapshot.providers[0].accountProfileName, 'Renamed while loading');
    assert.equal(await count(a.homePath, 'reads'), 1);
    assert.equal(limits.peekForAccount(a).providers[0].state, 'available');
  });
});
