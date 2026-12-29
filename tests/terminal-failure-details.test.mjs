import assert from "node:assert/strict";
import test from "node:test";
import { terminalFailureDetails } from "../src/main/services/terminalFailureDetails.ts";

test("keeps a traceback-sized final PTY excerpt and removes terminal control sequences", () => {
  const details = terminalFailureDetails([
    "\u001b[?25lstarting\u001b[?25h",
    "first context",
    "second context",
    "third context",
    "fourth context",
    "fifth context",
    "sixth context",
    "error: Codex executable was not found\r\n"
  ].join("\n"));

  assert.equal(details, [
    "starting",
    "first context",
    "second context",
    "third context",
    "fourth context",
    "fifth context",
    "sixth context",
    "error: Codex executable was not found"
  ].join("\n"));
});

test("returns no details when the failed PTY wrote no visible output", () => {
  assert.equal(terminalFailureDetails("\u001b[2J\u0007"), null);
});

test("bounds the tooltip payload to the final 8,000 characters", () => {
  const details = terminalFailureDetails("x".repeat(9_000));

  assert.equal(details?.length, 8_000);
  assert.ok(details?.startsWith("…"));
});

test("preserves traceback indentation", () => {
  const details = terminalFailureDetails("Traceback (most recent call last):\n  File \"agent.py\", line 8, in <module>\n    run()\nRuntimeError: launch failed");

  assert.equal(details, "Traceback (most recent call last):\n  File \"agent.py\", line 8, in <module>\n    run()\nRuntimeError: launch failed");
});

test("starts at the final traceback instead of showing the echoed launch command", () => {
  const details = terminalFailureDetails([
    "> printf 'Traceback (most recent call last):\\n...'; exit 1",
    "Traceback (most recent call last):",
    "  File \"agent.py\", line 8, in <module>",
    "    run()",
    "RuntimeError: launch failed"
  ].join("\n"));

  assert.equal(details, [
    "Traceback (most recent call last):",
    "  File \"agent.py\", line 8, in <module>",
    "    run()",
    "RuntimeError: launch failed"
  ].join("\n"));
});

test("removes two- and three-byte escapes whole without eating the text after them", () => {
  // tput sgr0 (`ESC ( B`), DECSC/DECRC, keypad modes, and a reverse index right before text.
  assert.equal(terminalFailureDetails("\u001b7\u001b[31mfatal\u001b(B\u001b[m: no such file\u001b8\u001b=\u001b>\n\u001bMError: exit"),
    "fatal: no such file\nError: exit");
});

test("preserves a redaction marker immediately after a standalone escape", () => {
  assert.equal(terminalFailureDetails("exit: \u001b<redacted:secret>"), "exit: <redacted:secret>");
  assert.equal(terminalFailureDetails("exit: \u001b <redacted:secret>"), "exit:  <redacted:secret>");
  assert.equal(terminalFailureDetails("exit: \u001b(<redacted:secret>"), "exit: (<redacted:secret>");
});

test("re-redacts secrets reconstructed by escape stripping before truncating", () => {
  const redact = (text) => text.replaceAll("purple-otter-value", "<redacted:secret>");
  assert.equal(
    terminalFailureDetails("fatal: purple-\u001b(Botter-value", redact),
    "fatal: <redacted:secret>"
  );
  const details = terminalFailureDetails(`purple-\u001b(Botter-value${"x".repeat(7_990)}`, redact);
  assert.equal(details?.length, 8_000);
  assert.ok(!details?.includes("otter"));
  assert.ok(!details?.includes("value"));
});
