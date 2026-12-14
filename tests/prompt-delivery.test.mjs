import assert from "node:assert/strict";
import test from "node:test";
import { TerminalManager } from "../src/main/services/TerminalManager.ts";
import { availableRegistry, fakeSpawner } from "./helpers/terminal.mjs";

const frame = (provider, text = "") => provider === "kimi"
  ? `\x1b[2J\x1b[H╭────────────────────────────────────────╮\r\n│ > ${text.padEnd(36)} │\r\n╰────────────────────────────────────────╯\x1b[2;5H`
  : `\x1b[2J\x1b[H${provider === "claude" ? "❯" : "›"} ${text}\x1b[1;${3 + text.length}H`;

function fixture(t, provider = "codex", waitMs = 150) {
  const calls = [], writes = [];
  const manager = new TerminalManager(() => {}, availableRegistry(), undefined, undefined, true,
    fakeSpawner(calls, { onWrite: (data) => writes.push(data) }));
  const session = manager.create({ provider, cwd: process.cwd(), profile: "normal", position: { x: 0, y: 0 } });
  const pty = calls.at(-1).process;
  const draw = (text = "") => pty.emitData(frame(provider, text));
  draw();
  t.after(() => manager.disposeAll());
  return { manager, session, pty, writes, draw,
    send: (text = "task", submit = true, signal) => manager.deliverPrompt(session.id, text, submit, signal, { waitMs }) };
}

const until = async (condition) => {
  for (let i = 0; i < 100; i++) {
    if (condition()) return;
    await new Promise(resolve => setTimeout(resolve, 2));
  }
  assert.fail("delivery did not reach the expected stage");
};

test("Codex, Claude and Kimi send Enter only after their active field acknowledges the paste", async t => {
  for (const provider of ["codex", "claude", "kimi"]) {
    // This checks acknowledgement ordering, not the short-deadline failure path below.
    const f = fixture(t, provider, 5_000);
    const pending = f.send("first task");
    await until(() => f.writes.length === 1);
    assert.deepEqual(f.writes, ["\x1b[200~first task\x1b[201~"]);
    // Transcript echoes and unrelated redraws cannot acknowledge this input field.
    f.pty.emitData(`\x1b[10;1Hfirst task\x1b[1;3H`);
    await new Promise(resolve => setTimeout(resolve, 30));
    assert.equal(f.writes.length, 1);
    f.draw("first task");
    await until(() => f.writes.length === 2);
    f.manager.applyProviderSignal(f.session.id, { kind: "lifecycle", state: "working", event: "UserPromptSubmit" });
    const result = await pending;
    assert.deepEqual(f.writes, ["\x1b[200~first task\x1b[201~", "\r"]);
    assert.equal(result.receipt.stage, "submitted");
    assert.equal(result.receipt.acceptance, "confirmed");
  }
});

test("missing paste acknowledgement returns a partial receipt and blocks a second task", async t => {
  const f = fixture(t, "claude");
  const result = await f.send();
  assert.equal(result.delivered, true);
  assert.equal(result.receipt.stage, "pasted");
  assert.match(result.receipt.reason, /Enter was not sent/);
  assert.equal((await f.send("second")).delivered, false);
  assert.equal(f.writes.length, 1);
});

test("a dim collapsed Claude paste is pending input, never an empty hint", async t => {
  const f = fixture(t, "claude");
  f.draw("\x1b[2m[Pasted text #1 +4 lines]\x1b[22m");
  assert.equal((await f.send()).delivered, false);
  assert.deepEqual(f.writes, []);
});

test("a written Enter remains unconfirmed until a native submission signal arrives", async t => {
  const f = fixture(t);
  const pending = f.send();
  await until(() => f.writes.length === 1);
  f.draw("task");
  const result = await pending;
  assert.equal(result.receipt.stage, "submitted");
  assert.equal(result.receipt.acceptance, "unconfirmed");
  f.manager.applyProviderSignal(f.session.id, { kind: "lifecycle", state: "working", event: "PostToolUse" });
  assert.equal(f.manager.lastPromptDelivery(f.session.id).acceptance, "unconfirmed");
  f.manager.applyProviderSignal(f.session.id, { kind: "lifecycle", state: "working", event: "UserPromptSubmit" });
  assert.equal(f.manager.lastPromptDelivery(f.session.id).acceptance, "confirmed");
});

test("a complete native Codex turn in one PTY chunk confirms acceptance without implying process exit", async t => {
  const f = fixture(t);
  const pending = f.send();
  await until(() => f.writes.length === 1);
  f.draw("task");
  await until(() => f.writes.length === 2);
  f.pty.emitData("\x1b]7501;state=working:app=codex\x07\x1b]7501;state=idle:app=codex\x07");
  const result = await pending;
  assert.equal(result.receipt.acceptance, "confirmed");
  assert.equal(result.receipt.evidence, "program-status");
  assert.equal(f.manager.getMetadata(f.session.id).exitCode, null);
  assert.equal(f.manager.getMetadata(f.session.id).status, "idle");
  assert.equal(f.manager.turnProgress(f.session.id).turnStartedSincePrompt, true);
});

test("an Enter write failure keeps the acknowledged paste and refuses another automatic task", async t => {
  const f = fixture(t);
  const write = f.pty.write;
  f.pty.write = data => { if (data === "\r") throw new Error("PTY closed"); write(data); };
  const pending = f.send();
  await until(() => f.writes.length === 1);
  f.draw("task");
  const result = await pending;
  assert.equal(result.receipt.stage, "pasted");
  assert.match(result.receipt.reason, /submit key could not be written/);
  assert.equal((await f.send("must not append")).delivered, false);
  assert.equal(f.writes.length, 1);
});

test("material handoff paste and Enter reserve their draft against other prompt senders", async t => {
  const f = fixture(t);
  assert.equal((await f.manager.deliverInput(f.session.id, "\x1b[200~material\x1b[201~", 0)).delivered, true);
  assert.equal((await f.send("must not interleave")).delivered, false);
  assert.equal((await f.manager.deliverInput(f.session.id, "\r", 0)).delivered, true);
  assert.deepEqual(f.writes, ["\x1b[200~material\x1b[201~", "\r"]);
});

test("manual input, cancellation and restart between paste and Enter never submit the staged task", async t => {
  for (const action of ["manual", "cancel", "restart"]) {
    const f = fixture(t), abort = new AbortController();
    const pending = f.send("task", true, abort.signal);
    await until(() => f.writes.length === 1);
    if (action === "manual") f.manager.input(f.session.id, "human edit");
    else if (action === "cancel") abort.abort();
    else { f.pty.emitExit(0); f.manager.restart(f.session.id); }
    f.draw("task");
    const result = await pending;
    assert.equal(result.receipt.stage, "pasted");
    assert.ok(!f.writes.includes("\r"), action);
  }
});

test("a terminal query reply between paste and Enter is not a manual edit", async t => {
  const f = fixture(t, "claude");
  const pending = f.send();
  await until(() => f.writes.length === 1);
  f.manager.input(f.session.id, "\x1b[1;3R", true);
  f.draw("task");
  const result = await pending;
  assert.equal(result.receipt.stage, "submitted");
  assert.deepEqual(f.writes, ["\x1b[200~task\x1b[201~", "\x1b[1;3R", "\r"]);
});

for (const hint of ['Try "create a util logging.py that..."', "Любая новая подсказка", "A different suggestion"])
test(`Claude's unstyled composer uses native idle and untouched input, not hint wording: ${hint}`, async t => {
  const archiveFrame = frame("claude", hint) + "\x1b[1;3H";
  const f = fixture(t, "claude");
  f.pty.emitData(archiveFrame);
  assert.equal((await f.send()).delivered, false, "an untrusted hint is not an empty composer");
  f.manager.applyProviderSignal(f.session.id, { state: "idle", event: "SessionStart" });
  f.pty.emitData(frame("claude", hint));
  assert.equal((await f.send()).delivered, false, "the cursor at the end indicates a draft");
  f.pty.emitData(archiveFrame);
  const pending = f.send();
  await until(() => f.writes.length === 1);
  f.draw("task");
  assert.equal((await pending).receipt.stage, "submitted");
  f.manager.input(f.session.id, hint);
  f.pty.emitData(archiveFrame);
  const count = f.writes.length;
  assert.equal((await f.send()).delivered, false, "manual input keeps ownership of the composer");
  assert.equal(f.writes.length, count);
});

test("the queue retains the entire paste/observe/Enter transaction and supports owned paste-only drafts", async t => {
  // The second task's deadline also covers its wait behind the first, so a 150 ms budget is
  // spent by a few 25 ms polling ticks on a coarse (Windows) timer. Ordering is under test here.
  const f = fixture(t, "codex", 5_000);
  const first = f.send("one"), second = f.send("two");
  await until(() => f.writes.length === 1);
  f.draw("one");
  await until(() => f.writes.includes("\r"));
  f.manager.applyProviderSignal(f.session.id, { kind: "lifecycle", state: "working", event: "UserPromptSubmit" });
  await first;
  f.draw();
  await until(() => f.writes.length === 3);
  assert.deepEqual(f.writes.slice(0, 3), ["\x1b[200~one\x1b[201~", "\r", "\x1b[200~two\x1b[201~"]);
  f.draw("two");
  await until(() => f.writes.length === 4);
  f.manager.applyProviderSignal(f.session.id, { kind: "lifecycle", state: "working", event: "UserPromptSubmit" });
  await second;
  assert.equal(f.manager.turnProgress(f.session.id).turnStartedSincePrompt, true, "a follow-up can start without an idle status between turns");
  f.draw();
  const draft = await f.send("draft", false);
  assert.equal(draft.receipt.stage, "pasted");
  f.draw("draft");
  const extension = f.send(" continued");
  await until(() => f.writes.length === 6);
  f.draw("draft continued");
  await until(() => f.writes.length === 7);
  f.manager.applyProviderSignal(f.session.id, { kind: "lifecycle", state: "working", event: "UserPromptSubmit" });
  assert.equal((await extension).receipt.acceptance, "confirmed");
  assert.deepEqual(f.writes.slice(-3), ["\x1b[200~draft\x1b[201~", "\x1b[200~ continued\x1b[201~", "\r"]);
});

test("the archive's unstyled Codex placeholder needs current native idle and untouched input", async t => {
  const f = fixture(t);
  const archiveFrame = "\x1b[2J\x1b[H\x1b[1m\x1b[97m›\x1b[m Ask Codex to do anything\x1b[1;3H";
  f.pty.emitData("\x1b]7501;state=idle:app=codex\x07" + archiveFrame);
  const pending = f.send("task");
  await until(() => f.writes.length === 1);
  f.draw("task");
  await pending;
  f.manager.input(f.session.id, "Ask Codex to do anything");
  f.pty.emitData(archiveFrame);
  const count = f.writes.length;
  assert.equal((await f.send("must not append")).delivered, false);
  assert.equal(f.writes.length, count);
});

test("an unstyled Ultra-effort Codex placeholder also needs native idle, untouched input and the cursor at its start", async t => {
  const f = fixture(t);
  const ultraFrame = "\x1b[2J\x1b[H\x1b[1m\x1b[95m»\x1b[m Ask Codex to do anything\x1b[1;3H";
  f.pty.emitData("\x1b]7501;state=idle:app=codex\x07" + ultraFrame);
  const pending = f.send("task");
  await until(() => f.writes.length === 1);
  f.pty.emitData("\x1b[2J\x1b[H\x1b[1m\x1b[95m»\x1b[m task\x1b[1;7H");
  assert.equal((await pending).delivered, true);
  assert.deepEqual(f.writes, ["\x1b[200~task\x1b[201~", "\r"]);
  for (const frame of [ultraFrame.replace("\x1b[1;3H", "\x1b[1;10H"), ultraFrame]) {
    if (frame === ultraFrame) f.manager.input(f.session.id, "Ask Codex to do anything");
    f.pty.emitData("\x1b]7501;state=idle:app=codex\x07" + frame);
    const count = f.writes.length;
    assert.equal((await f.send("must not append")).delivered, false);
    assert.equal(f.writes.length, count);
  }
});

test("a staged prompt clears the previous answer only once its Enter is written", async t => {
  for (const failure of ["veto", "enter-write", "none"]) {
    const calls = [], writes = [];
    const manager = new TerminalManager(() => {}, availableRegistry(), undefined, undefined, true,
      fakeSpawner(calls, { onWrite: (data) => writes.push(data) }));
    t.after(() => manager.disposeAll());
    const session = manager.create({ provider: "codex", cwd: process.cwd(), profile: "normal", position: { x: 0, y: 0 } }, { captureResult: true });
    const pty = calls.at(-1).process;
    pty.emitData(frame("codex"));
    manager.recordAnswer(session.id, { text: "previous answer", truncated: false });
    if (failure === "enter-write") {
      const write = pty.write;
      pty.write = data => { if (data === "\r") throw new Error("PTY closed"); write(data); };
    }
    const pending = manager.deliverPrompt(session.id, "task", true, undefined,
      { waitMs: 150, ...(failure === "veto" ? { beforeSubmit: () => false } : {}) });
    await until(() => writes.length === 1);
    pty.emitData(frame("codex", "task"));
    const result = await pending;
    assert.equal(result.receipt.stage, failure === "none" ? "submitted" : "pasted", failure);
    assert.equal(manager.answer(session.id)?.text, failure === "none" ? undefined : "previous answer", failure);
  }
});

test("Antigravity reports startup idle via OSC 7501 and confirms prompt acceptance on PreInvocation only when idle", async t => {
  const calls = [], writes = [];
  const manager = new TerminalManager(() => {}, availableRegistry(), undefined, undefined, true,
    fakeSpawner(calls, { onWrite: (data) => writes.push(data) }));
  t.after(() => manager.disposeAll());
  const session = manager.create({ provider: "antigravity", cwd: process.cwd(), profile: "normal", position: { x: 0, y: 0 } });
  const pty = calls.at(-1).process;
  assert.equal(manager.getMetadata(session.id).status, "unavailable");

  pty.emitData("\x1b]7501;?\x07");
  assert.ok(writes.some((chunk) => /^\x1b\]7501;\?:states=/u.test(chunk)));
  pty.emitData("\x1b]7501;state=idle:app=antigravity\x07");
  assert.equal(manager.getMetadata(session.id).status, "idle");

  const first = await manager.deliverPrompt(session.id, "first task", true, undefined, { waitMs: 150 });
  assert.equal(first.receipt.stage, "submitted");
  assert.equal(first.receipt.acceptance, "unconfirmed");
  manager.applyProviderSignal(session.id, { kind: "lifecycle", state: "working", event: "PreInvocation" });
  assert.equal(manager.lastPromptDelivery(session.id).acceptance, "confirmed");
  assert.equal(manager.lastPromptDelivery(session.id).evidence, "hook");

  const second = await manager.deliverPrompt(session.id, "queued task", true, undefined, { waitMs: 150 });
  assert.equal(second.receipt.stage, "submitted");
  assert.equal(second.receipt.acceptance, "unconfirmed");
  manager.applyProviderSignal(session.id, { kind: "lifecycle", state: "working", event: "PreInvocation" });
  assert.equal(manager.lastPromptDelivery(session.id).acceptance, "unconfirmed");
});
