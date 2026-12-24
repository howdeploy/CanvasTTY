import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdtemp, readFile, realpath, rename, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { setImmediate } from "node:timers/promises";
import { promisify } from "node:util";
import test from "node:test";
import { containerChoice, normalizeContainerTargets } from "../src/shared/containerTargets.ts";
import { ContainerRuntime } from "../src/main/services/ContainerRuntime.ts";
import { AgentControlService } from "../src/main/services/AgentControlService.ts";
import { ScopedOrchestrationHandler } from "../src/main/services/agent-browser/OrchestrationTools.ts";
import { validateOrchestrationArguments } from "../src/agent-browser/orchestration-catalog.mjs";
import { SettingsStore } from "../src/main/services/SettingsStore.ts";
import { TerminalManager } from "../src/main/services/TerminalManager.ts";
import { TerminalSessionStore } from "../src/main/services/TerminalSessionStore.ts";
import { listProviderDirectory } from "../src/main/services/providerDirectory.ts";
import { availableRegistry, fakeSpawner } from "./helpers/terminal.mjs";

const position = { x: 123, y: 456 };
const local = { provider: "pi", profile: "normal", position };
const sandbox = { id: "box1", name: "test-pi", engine: "openshell", provider: "pi", gateway: "test",
  workspace: "work", agentHome: "/sandbox/home", workdir: "/sandbox/home/Два слова ' $x", piProvider: "example", model: "example-1" };
const response = (phase = "Ready", id = "sandbox-123") => JSON.stringify({ phase, id, name: sandbox.name, workspace: sandbox.workspace });
const getArg = (call, flag) => {
  const index = call.args.indexOf(flag);
  assert.notEqual(index, -1, `missing ${flag}`);
  return call.args[index + 1];
};
const piFrame = (call, id, state = "idle", empty = false) => {
  const app = call.args.join(" ").match(/app=(canvastty-pi-[0-9a-f-]+)/)?.[1];
  assert.ok(app);
  return `\x1b]7501;app=${app}:state=${state}:session=${id}:empty=${empty ? 1 : 0}\x07`;
};

async function fixture(t, run = async () => response()) {
  const cwd = await realpath(await mkdtemp(join(tmpdir(), "ctty-container-")));
  const oldPath = process.env.PATH;
  const calls = [], probes = [];
  let manager;
  t.after(async () => {
    process.env.PATH = oldPath;
    await manager?.shutdown();
    await rm(cwd, { force: true, recursive: true });
  });
  // Only resolution sees these placeholders. Neither probes nor PTY launches run an executable.
  for (const cli of ["openshell", "podman"]) {
    await writeFile(join(cwd, cli + (process.platform === "win32" ? ".exe" : "")), "", { mode: 0o700 });
  }
  process.env.PATH = [cwd, oldPath].join(delimiter);
  const targets = [{ ...sandbox, cwd, runtimeDir: join(cwd, "runtime") }];
  const runtime = new ContainerRuntime(() => targets, async (client, args) => {
    probes.push({ client, args });
    return run(client, args);
  });
  const open = async (mode = "continue") => {
    await manager?.shutdown();
    const registry = { get: provider => ({ provider, state: "unavailable", diagnostic: "no host CLI" }) };
    manager = new TerminalManager(() => {}, registry, undefined, {
      prepareLaunch() { assert.fail("host hooks must not run"); }, currentStatus() { return null; }
    }, true, fakeSpawner(calls));
    manager.configureContainers(runtime);
    manager.configureSessionPersistence(new TerminalSessionStore(cwd), mode);
    await manager.restorePersistedSessions();
    await setImmediate();
    return manager;
  };
  const saved = async () => JSON.parse(await readFile(join(cwd, "terminal-sessions.json"), "utf8")).sessions;
  const request = { ...local, cwd, environment: containerChoice(sandbox.id) };
  return { cwd, calls, probes, targets, runtime, request, open, saved };
}

test("OpenShell discovery lists only the selected workspace, including stopped sandboxes, without starting anything", async t => {
  const f = await fixture(t, async (client, args) => {
    assert.equal(args[1], "list");
    if (args[0] === "gateway") return JSON.stringify([{ name: "test", active: true, endpoint: "private" }, { name: "alt" }]);
    if (args[0] === "workspace") return JSON.stringify([{ name: "work" }]);
    if (args.at(-1) === "0") return JSON.stringify(Array.from({ length: 100 }, (_, i) =>
      ({ name: `agent-${i}`, phase: "Ready", workspace: "work" })));
    return JSON.stringify([{ name: "pi", phase: "Stopped", workspace: "work", policy: "private" },
      { name: "other", phase: "Ready", workspace: "elsewhere" }, { name: "--help", workspace: "work" }]);
  });
  const manager = await f.open();
  const { runtimeDir } = f.targets[0];
  const result = await manager.containerInventory({ engine: "openshell", runtimeDir });
  assert.deepEqual(result.gateways, ["test", "alt"]);
  assert.deepEqual(result.workspaces, ["work"]);
  assert.equal(result.gateway, "test");
  assert.equal(result.workspace, "work");
  assert.equal(result.containers.length, 101);
  assert.deepEqual(result.containers.at(-1), { name: "pi", state: "Stopped" });
  assert.equal(JSON.stringify(result).includes("private"), false);
  assert.deepEqual(f.probes.map(({ client, args }) => [...client.args, ...args]), [
    ["gateway", "list", "-o", "json"],
    ["--gateway", "test", "workspace", "list", "-o", "json", "--limit", "100", "--offset", "0"],
    ...["0", "100"].map(offset => ["--gateway", "test", "--workspace", "work", "sandbox", "list",
      "-o", "json", "--limit", "100", "--offset", offset])
  ]);
  assert.equal(f.probes[0].client.env.OPENSHELL_LOCAL_TLS_DIR, join(runtimeDir, "tls"));
  assert.equal(f.calls.length, 0);
});

test("discovery waits for a workspace choice and never runs a profile or forwards a raw CLI error", async t => {
  const f = await fixture(t, async (_, args) => {
    if (args[0] === "gateway") return '[{"name":"a","active":true},{"name":"b"}]';
    if (args[0] === "workspace") return '[{"name":"dev"},{"name":"prod"}]';
    throw new Error("private");
  });
  const read = query => f.runtime.inventory({ engine: "openshell", ...query }, { PATH: process.env.PATH });
  for (const query of [{ engine: "bash" }, { gateway: "--help" }, { runtimeDir: "relative" }, { workspace: "unscoped" },
    { startup: "/untrusted/program" }, { allowAgents: true }, { engine: "podman", gateway: "a" }]) {
    await assert.rejects(read(query), /Invalid container connection/);
  }
  assert.equal(f.probes.length, 0);
  const choice = await read({ gateway: "b" });
  assert.deepEqual(choice.workspaces, ["dev", "prod"]);
  assert.equal(choice.workspace, undefined);
  assert.equal(f.probes.length, 2);
  const result = await read({ gateway: "b", workspace: "dev" });
  assert.deepEqual(f.probes.at(-1).client.args, ["--gateway", "b", "--workspace", "dev"]);
  assert.equal(result.problem, "unavailable");
  assert.equal(JSON.stringify(result).includes("private"), false);
});

test("a known workspace can list its sandboxes without gateway-wide workspace access", async t => {
  const f = await fixture(t, async (_, args) => {
    if (args[0] === "gateway") return '[{"name":"test","active":true}]';
    if (args[0] === "workspace") throw new Error("access denied");
    return JSON.stringify([JSON.parse(response("Stopped"))]);
  });
  const result = await f.runtime.inventory({ engine: "openshell", gateway: "test", workspace: "work" }, { PATH: process.env.PATH });
  assert.deepEqual(result.containers, [{ name: sandbox.name, state: "Stopped" }]);
  assert.deepEqual(result.workspaces, []);
  assert.equal(result.problem, undefined);
  assert.deepEqual(f.probes.at(-1).client.args, ["--gateway", "test", "--workspace", "work"]);
});

test("Podman discovery reads all containers and returns just their names and states", async t => {
  const f = await fixture(t, async () => JSON.stringify([
    { Names: ["worker"], State: "exited", Labels: { owner: "private" } }, { Names: "studio", State: "running" }
  ]));
  const path = process.platform === "win32" ? { Path: process.env.PATH } : { PATH: process.env.PATH };
  const result = await f.runtime.inventory({ engine: "podman", runtimeDir: f.cwd }, { ...path, API_KEY: "private" });
  assert.deepEqual(result, { gateways: [], workspaces: [], containers: [{ name: "worker", state: "exited" }, { name: "studio", state: "running" }] });
  assert.equal(f.probes.length, 1);
  assert.deepEqual(f.probes[0].args, ["ps", "--all", "--format", "json"]);
  assert.equal(f.probes[0].client.env.PATH, process.env.PATH);
  assert.equal(f.probes[0].client.env.API_KEY, undefined);
  assert.equal(getArg(f.probes[0].client, "--root"), join(f.cwd, "podman", "storage"));
});

test("only explicitly enabled targets are offered to controllers, and the launcher needs no host CLI", async t => {
  const { cwd, targets } = await fixture(t);
  const target = targets[0];
  const bad = [{ name: "--help" }, { id: "../bad" }, { gateway: "-g" }, { provider: "unknown" },
    { workdir: "relative" }, { runtimeDir: "relative" }, { startup: "sh -c echo" }, { cwd: "a\0b" }, { model: "--flag" }];
  assert.deepEqual(normalizeContainerTargets(bad.map(entry => ({ ...target, ...entry }))), []);
  const store = new SettingsStore(cwd, "en", process.platform, { pi: false });
  assert.deepEqual(store.get().containerTargets, []);
  await store.update({ containerTargets: [target], homeLauncherProviders: ["pi"], canvasLauncherItems: ["pi"] });
  const loaded = await new SettingsStore(cwd, "en", process.platform, { pi: false }).load();
  assert.deepEqual(loaded.containerTargets, [target]);
  assert.deepEqual(loaded.homeLauncherProviders, ["pi"]);
  const provider = () => listProviderDirectory({ cli: () => "unavailable", limits: () => null,
    containerTargets: () => targets }).providers.find(entry => entry.id === "pi");
  assert.equal(provider().available, false);
  assert.equal(provider().containerTargets, undefined);
  targets[0].allowAgents = true;
  assert.equal(provider().available, true);
  assert.equal(provider().installed, false);
  assert.deepEqual(provider().containerTargets, ["box1"]);
  assert.ok(!JSON.stringify(provider()).includes(cwd));
});

test("OpenShell shares a stopped sandbox start and restores two Pi cards to distinct exact ids", async t => {
  let stage = "Stopped";
  const f = await fixture(t, async (_client, args) => {
    if (args[1] === "start") stage = "Ready";
    return response(stage);
  });
  const first = await f.open();
  const cards = [first.create(f.request), first.create(f.request)];
  await setImmediate();
  assert.equal(f.calls.length, 2);
  assert.equal(f.probes.filter(probe => probe.args[1] === "start").length, 1);
  const ids = f.calls.map(call => getArg(call, "--session-id"));
  assert.notEqual(ids[0], ids[1]);
  for (const [index, call] of f.calls.entries()) {
    assert.equal(first.getMetadata(cards[index].id).threadId, ids[index]);
    assert.deepEqual(call.args.slice(0, 12), ["--gateway", "test", "--workspace", "work", "sandbox", "exec",
      "--name", "test-pi", "--tty", "--workdir", sandbox.workdir, "--"]);
    assert.ok(call.args.includes(sandbox.agentHome));
    assert.ok(!call.args.some(arg => arg.includes("cd -- " + sandbox.workdir)));
    assert.equal(getArg(call, "--provider"), sandbox.piProvider);
    assert.equal(getArg(call, "--model"), sandbox.model);
    assert.equal(call.options.env.OPENSHELL_LOCAL_TLS_DIR, join(f.cwd, "runtime", "tls"));
    assert.equal(call.options.env.XDG_CONFIG_HOME, join(f.cwd, "runtime", "config"));
    assert.equal(call.options.env.XDG_STATE_HOME, join(f.cwd, "runtime", "state"));
    assert.ok(!call.args.some(arg => arg.includes("/omp-extension.mjs")));
    call.process.emitData(piFrame(call, ids[index]));
    assert.equal(first.findLocalConversation("pi", ids[index]), null);
  }
  const restored = await f.open();
  assert.equal(f.calls.length, 4);
  assert.deepEqual(f.calls.slice(2).map(call => getArg(call, "--session")), ids);
  assert.ok(f.calls.every(call => !call.args.includes("--continue")));
  const saved = await f.saved();
  assert.equal(saved[0].environment.ref.instance, "sandbox-123");
  assert.equal(saved[0].environment.kind, "box1");
  f.calls[2].process.emitExit(0);
  restored.restart(cards[0].id, { resume: true });
  await setImmediate();
  assert.equal(getArg(f.calls[4], "--session"), ids[0]);
  f.calls[4].process.emitExit(0);
  restored.restart(cards[0].id);
  await setImmediate();
  assert.notEqual(getArg(f.calls[5], "--session-id"), ids[0]);
  await f.open("reopen");
  assert.ok(f.calls.slice(6).every(call => !ids.includes(getArg(call, "--session-id"))));
});

test("Pi switches, a split lifecycle frame and early shutdown keep the selected project id", async t => {
  const f = await fixture(t);
  const first = await f.open();
  const { id } = first.create(f.request);
  await setImmediate();
  const original = getArg(f.calls[0], "--session-id");
  const manager = await f.open();
  const call = f.calls[1];
  assert.equal(getArg(call, "--session-id"), original);
  const next = randomUUID();
  call.process.emitData(piFrame(f.calls[0], next, "working") + piFrame(call, "not-an-id", "working"));
  assert.equal(manager.getMetadata(id).threadId, original);
  const switched = piFrame(call, next, "idle", true);
  call.process.emitData(switched.slice(0, -4));
  assert.equal(manager.getMetadata(id).threadId, original);
  call.process.emitData(switched.slice(-4));
  assert.equal(manager.getMetadata(id).threadId, next);
  call.process.emitData(piFrame(call, next, "working", true));
  assert.equal(manager.getMetadata(id).status, "working");
  call.process.emitData(piFrame(call, next, "idle"));
  assert.equal(manager.getMetadata(id).turnCompleted, true);
  assert.throws(() => manager.create({ ...f.request, resumeThreadId: next }), /already open/);
  await f.open();
  assert.equal(getArg(f.calls[2], "--session"), next);
  assert.equal((await f.saved())[0].threadId, next);
  f.calls[2].process.emitExit(1);
  await f.open();
  assert.equal(getArg(f.calls[3], "--session"), next);
});

test("a legacy Pi can stay alive while a copy continues under a new id, without forking again on restore", async t => {
  const f = await fixture(t);
  const manager = await f.open();
  const source = randomUUID();
  const options = { ...f.request, resumeThreadId: source, forkConversation: true };
  assert.throws(() => manager.create({ ...options, environment: undefined }), /copy/);
  assert.throws(() => manager.create({ ...options, resumeThreadId: undefined }), /copy/);
  assert.throws(() => manager.create(options, { origin: "control" }));
  manager.create({ ...f.request, resumeThreadId: source });
  const copy = manager.create(options);
  await setImmediate();
  const next = getArg(f.calls[1], "--session-id");
  assert.notEqual(source, next);
  assert.equal(manager.getMetadata(copy.id).threadId, next);
  assert.equal(getArg(f.calls[1], "--fork"), source);
  assert.ok(!f.calls[1].args.includes("--session"));
  await f.open();
  assert.equal(getArg(f.calls[2], "--session"), source);
  assert.equal(getArg(f.calls[3], "--session"), next);
  assert.ok(!f.calls[3].args.includes("--fork"));
  assert.ok(!f.calls[3].args.includes(source));
});

test("the sandbox shell forwards argv to a Pi stand-in and loads the ephemeral extension", {
  skip: process.platform === "win32"
}, async t => {
  const f = await fixture(t);
  const target = f.targets[0];
  target.agentHome = f.cwd;
  target.workdir = f.cwd;
  await writeFile(join(f.cwd, ".bashrc"), 'export PI_TEST="sourced"\n');
  (await f.open()).create(f.request);
  await setImmediate();
  const call = f.calls[0];
  const inner = call.args.slice(call.args.indexOf("--") + 1);
  assert.equal(inner[0], "bash");
  const stub = `
    import assert from "node:assert/strict";
    import { pathToFileURL } from "node:url";
    assert.equal(process.env.PI_TEST, "sourced");
    assert.equal(process.cwd(), process.env.HOME);
    assert.equal(process.argv.at(-2), "--extension");
    const handlers = {};
    const file = process.argv.at(-1);
    const mod = await import(pathToFileURL(file));
    mod.default({ on: (name, fn) => handlers[name] = fn });
    const id = process.argv[process.argv.indexOf("--session-id") + 1];
    assert.match(id, /^[0-9a-f-]{36}$/i);
    const ctx = { sessionManager: { getSessionId: () => id, getSessionFile: () => file } };
    handlers.agent_start({}, { ...ctx, agent: { kind: "sub" } });
    handlers.session_start({}, ctx);
    handlers.agent_start({}, ctx);
    handlers.agent_end({}, ctx);
  `;
  const index = inner.indexOf("pi");
  assert.ok(index > 0);
  const standIn = join(f.cwd, "pi.mjs");
  await writeFile(standIn, stub);
  inner.splice(index, 1, process.execPath, standIn);
  const { stdout, stderr } = await promisify(execFile)(inner[0], inner.slice(1), { env: { PATH: process.env.PATH, HOME: join(f.cwd, "host-home") } });
  assert.equal(stderr, "");
  const thread = getArg(call, "--session-id");
  assert.equal(stdout, piFrame(call, thread) + piFrame(call, thread, "working") + piFrame(call, thread));
});

test("a missing host Pi card can be linked explicitly without changing its id, title or position", async t => {
  const f = await fixture(t);
  const before = await f.open();
  const failed = before.create({ ...local, cwd: f.cwd, title: "Existing" });
  assert.equal(failed.exitCode, 127);
  const manager = await f.open();
  const threadId = randomUUID();
  const options = { resume: true, container: { target: "box1", threadId } };
  assert.throws(() => manager.restart(failed.id, { resume: true, container: { target: "box1", threadId: "../bad" } }));
  assert.equal(manager.getMetadata(failed.id).environment, undefined);
  manager.restart(failed.id, options);
  await setImmediate();
  const card = manager.getMetadata(failed.id);
  assert.equal(card.title, "Existing");
  assert.deepEqual(card.position, position);
  assert.equal(getArg(f.calls[0], "--session"), threadId);
  assert.throws(() => manager.restart(failed.id, options), /running/);
  f.calls[0].process.emitExit(1);
  const corrected = randomUUID();
  assert.throws(() => manager.restart(failed.id, { resume: true, container: { target: "other", threadId: corrected } }));
  manager.restart(failed.id, { resume: true, container: { target: "box1", threadId: corrected } });
  await setImmediate();
  assert.equal(getArg(f.calls[1], "--session"), corrected);
  await f.open();
  assert.equal(getArg(f.calls[2], "--session"), corrected);
});

test("a replacement, missing or edited target is held for retry and never launched locally", async t => {
  let id = "original";
  const f = await fixture(t, async () => response("Ready", id));
  const first = await f.open();
  const threadId = randomUUID();
  const card = first.create({ ...f.request, resumeThreadId: threadId });
  await setImmediate();
  id = "other";
  const replaced = await f.open();
  assert.match(replaced.getMetadata(card.id).failureDetails, /replaced/);
  const target = f.targets.pop();
  const missing = await f.open();
  assert.match(missing.getMetadata(card.id).failureDetails, /unavailable/);
  f.targets.push({ ...target, workdir: "/different" });
  const edited = await f.open();
  assert.match(edited.getMetadata(card.id).failureDetails, /changed/);
  assert.equal(f.calls.length, 1);
  assert.equal((await f.saved())[0].threadId, threadId);
  id = "original";
  f.targets[0] = target;
  await f.open();
  assert.equal(getArg(f.calls[1], "--session"), threadId);
});

test("a host project missing during startup keeps the container binding for the next run", async t => {
  const f = await fixture(t);
  const cwd = await mkdtemp(join(f.cwd, "project-"));
  f.targets[0].cwd = cwd;
  const threadId = randomUUID();
  const first = await f.open();
  const card = first.create({ ...f.request, cwd, resumeThreadId: threadId });
  await setImmediate();
  await rename(cwd, cwd + "-offline");
  const offline = await f.open();
  assert.equal(offline.getMetadata(card.id).status, "failed");
  assert.equal(f.calls.length, 1);
  await rename(cwd + "-offline", cwd);
  await f.open();
  assert.equal(getArg(f.calls[1], "--session"), threadId);
});

test("explicit service startup is shared and the host environment is not forwarded", async t => {
  const f = await fixture(t, async (_client, args) => {
    if (args[0] === "gateway") throw new Error("offline");
    return response();
  });
  const target = f.targets[0];
  target.startup = join(f.cwd, "start-services.sh");
  const env = { PATH: process.env.PATH, CANVASTTY_RUNTIME_KEY: randomUUID(), OPENAI_API_KEY: randomUUID(), OPENSHELL_GATEWAY_ENDPOINT: randomUUID() };
  const plan = () => f.runtime.plan(f.runtime.bind(target.id, "pi", f.cwd, false), f.request, null, randomUUID(), env);
  const launches = await Promise.all([plan(), plan()]);
  assert.equal(f.probes.filter(probe => probe.client.command === target.startup).length, 1);
  assert.equal(f.probes.filter(probe => probe.args[1] === "get").length, 1);
  const forwarded = JSON.stringify([f.probes, launches]);
  for (const key of ["CANVASTTY_RUNTIME_KEY", "OPENAI_API_KEY", "OPENSHELL_GATEWAY_ENDPOINT"]) {
    assert.ok(!forwarded.includes(env[key]), key);
  }
});

test("revoking a target while inspecting it also blocks starts and host fallback", async t => {
  let release;
  const f = await fixture(t, () => new Promise(resolve => { release = resolve; }));
  const manager = await f.open();
  f.targets[0].allowAgents = true;
  const card = manager.create(f.request, { origin: "control" });
  f.targets[0].allowAgents = false;
  release(response("Stopped"));
  await setImmediate();
  assert.match(manager.getMetadata(card.id).failureDetails, /unavailable/);
  assert.equal(f.calls.length, 0);
  assert.equal(f.probes.length, 1);
});

test("separate remote projects use their own provider's continue flag despite a shared host folder", async t => {
  const f = await fixture(t, async () => "abc123 running");
  f.targets.splice(0, 1, ...["one", "two"].map(id => ({
    id, engine: "podman", provider: "claude", cwd: f.cwd, name: "work", workdir: "/" + id
  })));
  const manager = await f.open();
  for (const { id } of f.targets) manager.create({ ...f.request, provider: "claude", environment: containerChoice(id) });
  await setImmediate();
  await f.open();
  assert.equal(f.calls.length, 4);
  assert.deepEqual(f.calls.slice(2).map(call => getArg(call, "--workdir")), ["/one", "/two"]);
  assert.ok(f.calls.slice(2).every(call => call.args.includes("--continue")));
});

test("Podman starts the inspected container id and uses the selected CLI's resume arguments", async t => {
  let state = "exited";
  const f = await fixture(t, async (_client, args) => {
    if (args[0] === "start") state = "running";
    return "abc123 " + state;
  });
  f.targets[0] = { id: "box1", engine: "podman", provider: "claude", cwd: f.cwd, name: "work", workdir: "/app" };
  const manager = await f.open();
  const threadId = randomUUID();
  manager.create({ ...f.request, provider: "claude", resumeThreadId: threadId });
  await setImmediate();
  assert.deepEqual(f.probes[1].args, ["start", "abc123"]);
  assert.deepEqual(f.calls[0].args, ["exec", "-it", "--workdir", "/app", "abc123", "claude", "--resume", threadId]);
  await f.open();
  assert.deepEqual(f.calls[1].args, f.calls[0].args);
});

test("controllers cannot supply paths or arbitrary environments, and closing a pending card never starts a PTY", async t => {
  let finish;
  const f = await fixture(t, () => new Promise(resolve => { finish = resolve; }));
  const manager = await f.open();
  const control = { origin: "control" };
  assert.throws(() => manager.create(f.request, control), /unavailable/);
  f.targets[0].allowAgents = true;
  assert.throws(() => manager.create({ ...f.request, cwd: tmpdir() }, control), /does not match/);
  assert.throws(() => manager.create({ ...f.request, environment: { ...f.request.environment, options: { command: "something" } } }, control));
  assert.throws(() => manager.create({ ...f.request, profile: "yolo" }, control));
  assert.throws(() => manager.create(f.request, { origin: "plugin" }));
  const card = manager.create(f.request, control);
  manager.dispose(card.id);
  finish(response());
  await setImmediate();
  assert.equal(f.calls.length, 0);
  assert.equal(f.probes.length, 1);
});

test("spawn_agent binds to a permitted target and rechecks access on restart", async t => {
  const f = await fixture(t);
  const registry = availableRegistry();
  const manager = new TerminalManager(() => {}, registry, undefined, undefined, true, fakeSpawner(f.calls));
  t.after(() => manager.shutdown());
  manager.configureContainers(f.runtime);
  const parent = manager.create({ ...local, provider: "codex", cwd: f.cwd, role: "orchestrator" });
  const handler = new ScopedOrchestrationHandler(new AgentControlService(manager), null, {
    cli: () => "unavailable", limits: () => null, containerTargets: () => f.targets
  });
  const args = { provider: "pi", cwd: f.cwd, target: sandbox.id };
  assert.ok(validateOrchestrationArguments("spawn_agent", args).ok);
  assert.ok(validateOrchestrationArguments("spawn_agent", { target: sandbox.id }).ok);
  assert.equal(validateOrchestrationArguments("spawn_agent", { provider: "pi" }).ok, false);
  assert.equal(validateOrchestrationArguments("spawn_agent", { cwd: f.cwd }).ok, false);
  assert.equal(validateOrchestrationArguments("spawn_agent", { ...args, command: "something" }).ok, false);
  const spawn = (options = { target: sandbox.id }) => handler.execute(parent.id, { id: "1", tool: "spawn_agent", arguments: options });
  await assert.rejects(spawn(), /unavailable/);
  f.targets[0].allowAgents = true;
  await assert.rejects(spawn({ ...args, provider: "codex" }), /unavailable/);
  f.targets[0].cwd = tmpdir();
  await assert.rejects(spawn(), /project/);
  f.targets[0].cwd = f.cwd;
  const { sessionId } = await spawn();
  await setImmediate();
  const child = manager.getMetadata(sessionId);
  assert.equal(child.cwd, f.cwd);
  assert.equal(child.provider, "pi");
  assert.equal(child.parentSessionId, parent.id);
  assert.equal(child.profile, "normal");
  assert.equal(child.environment.kind, sandbox.id);
  assert.equal(getArg(f.calls[1], "--session-id"), child.threadId);
  f.calls[1].process.emitExit(0);
  f.targets[0].allowAgents = false;
  manager.restart(child.id, { resume: true });
  await setImmediate();
  assert.match(manager.getMetadata(sessionId).failureDetails, /unavailable/);
  assert.equal(f.calls.length, 2);
});
