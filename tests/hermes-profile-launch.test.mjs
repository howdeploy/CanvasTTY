import assert from "node:assert/strict";
import test from "node:test";

import { resolveTerminalLaunch } from "../src/main/services/terminalLaunch.ts";

function available(provider, executable, options = {}) {
  return {
    state: "available",
    provider,
    executable,
    launcher: options.launcher ?? "native",
    environment: options.environment ?? { PATH: "/resolved/bin:/usr/bin" },
    checked: [{ path: executable, result: "selected" }]
  };
}

test("a Hermes profile becomes -p before every other argument", () => {
  const launch = resolveTerminalLaunch("hermes", "normal", [], {
    providerCli: available("hermes", "/resolved/hermes"),
    hermesProfile: "yuta"
  });
  assert.deepEqual(launch.args, ["-p", "yuta"]);
});

test("the profile flag precedes dangerous, browser, and resume arguments", () => {
  const launch = resolveTerminalLaunch("hermes", "yolo", ["--bridge"], {
    providerCli: available("hermes", "/resolved/hermes"),
    hermesProfile: "visor-coder",
    resumePrevious: true
  });
  // Order matters to argparse only in that `-p` must be scannable; keeping it first also makes the
  // resolved command line readable when a session's failure diagnostic is copied for support.
  assert.deepEqual(launch.args, ["-p", "visor-coder", "--yolo", "--bridge", "sessions", "browse"]);
});

test("default is passed explicitly so the launch does not inherit a sticky active profile", () => {
  const launch = resolveTerminalLaunch("hermes", "normal", [], {
    providerCli: available("hermes", "/resolved/hermes"),
    hermesProfile: "default"
  });
  assert.deepEqual(launch.args, ["-p", "default"]);
});

test("no profile selection adds no flag, leaving the environment's own meaning intact", () => {
  for (const hermesProfile of [null, undefined, ""]) {
    const launch = resolveTerminalLaunch("hermes", "normal", ["--bridge"], {
      providerCli: available("hermes", "/resolved/hermes"),
      hermesProfile
    });
    assert.deepEqual(launch.args, ["--bridge"], String(hermesProfile));
  }
});

test("only Hermes ever receives a profile flag", () => {
  for (const provider of ["codex", "claude", "qwen", "kimi", "opencode", "grok", "omp", "pi"]) {
    const launch = resolveTerminalLaunch(provider, "normal", [], {
      providerCli: available(provider, `/resolved/${provider}`),
      hermesProfile: "yuta"
    });
    assert.deepEqual(launch.args, [], provider);
  }
});

test("a malformed profile name is refused instead of reaching the CLI", () => {
  for (const hermesProfile of ["has space", "-p", "sudo", ".hidden", "../escape"]) {
    assert.throws(
      () => resolveTerminalLaunch("hermes", "normal", [], {
        providerCli: available("hermes", "/resolved/hermes"),
        hermesProfile
      }),
      /Unknown Hermes profile/u,
      hermesProfile
    );
  }
});