import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

const dialogPath = new URL("../src/renderer/src/features/launcher/AgentLaunchDialog.tsx", import.meta.url);
const appPath = new URL("../src/renderer/src/App.tsx", import.meta.url);
const i18nPath = new URL("../src/renderer/src/lib/i18n.ts", import.meta.url);
const stylesPath = new URL("../src/renderer/src/styles/app.css", import.meta.url);

test("the Hermes launch dialog offers a profile picker and only for Hermes", async () => {
  const source = await readFile(dialogPath, "utf8");

  assert.match(source, /provider === "hermes" && \(/);
  assert.match(source, /hermesProfiles\?\.map\(/);
  assert.match(source, /role="listbox"/);
  assert.match(source, /aria-label=\{t\(locale, "hermesProfile"\)\}/);
  // Both states have to be explicit: an empty read looks identical to a slow one otherwise.
  assert.match(source, /hermesProfileLoading/);
  assert.match(source, /hermesProfileUnavailable/);
});

// A native <select> cannot render the two-line `label — description` entries the profile list is
// built from, and it drags the OS popup chrome into an otherwise fully themed card.
test("the profile picker is a listbox, not a native select", async () => {
  const source = await readFile(dialogPath, "utf8");
  const styles = await readFile(stylesPath, "utf8");

  assert.doesNotMatch(source, /<select/);
  assert.match(source, /aria-haspopup="listbox"/);
  assert.match(source, /aria-expanded=\{profilePickerOpen\}/);
  assert.match(source, /role="option"/);
  assert.match(source, /aria-selected=\{candidate\.name === hermesProfile\}/);
  // Keyboard: arrows move the highlight, Enter/Space commits, Escape closes.
  assert.match(source, /event\.key === "ArrowDown" \|\| event\.key === "ArrowUp"/);
  assert.match(source, /event\.key === "Enter" \|\| event\.key === " "/);
  assert.match(source, /setActiveProfileIndex\(\(index\) => \(index \+ step \+ profileOptions\.length\) % profileOptions\.length\)/);
  // The highlight follows the focused row, so the list is usable when it scrolls.
  assert.match(source, /querySelectorAll<HTMLButtonElement>\('\[role="option"\]'\)/);
  assert.match(styles, /\.profile-picker__option:focus-visible/);
});

test("the picker closes on an outside press", async () => {
  const source = await readFile(dialogPath, "utf8");

  assert.match(source, /document\.addEventListener\("pointerdown", onPointerDown, true\)/);
  assert.match(source, /profilePicker\.current\?\.contains\(event\.target as Node\)/);
});

test("the dialog sends the profile only for Hermes and remembers the pick", async () => {
  const dialog = await readFile(dialogPath, "utf8");
  const app = await readFile(appPath, "utf8");

  assert.match(dialog, /provider === "hermes" \? hermesProfile \|\| null : null/);
  assert.match(app, /lastHermesProfile/);
  // The profiles are re-read per dialog open, so a profile created meanwhile is offered.
  assert.match(app, /window\.canvasTTY\.hermes\.listProfiles\(\)/);
  assert.match(app, /if \(launchProvider !== "hermes"\) \{/);
});

test("a remembered profile that no longer exists falls back instead of launching into nothing", async () => {
  const source = await readFile(dialogPath, "utf8");
  assert.match(source, /hermesProfiles\.some\(\(candidate\) => candidate\.name === hermesProfile\)/);
  assert.match(source, /setHermesProfile\(hermesProfiles\[0\]\?\.name \?\? ""\)/);
});

test("the picker is translated in every locale", async () => {
  const source = await readFile(i18nPath, "utf8");
  const occurrences = source.match(/hermesProfile:/g) ?? [];
  assert.equal(occurrences.length, 2, "ru and en must both define hermesProfile");
  assert.equal((source.match(/hermesProfileLoading:/g) ?? []).length, 2);
  assert.equal((source.match(/hermesProfileUnavailable:/g) ?? []).length, 2);
});
