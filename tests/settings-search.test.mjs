import assert from "node:assert/strict";
import test from "node:test";
import { searchSettings, SETTINGS_SEARCH_ENTRIES } from "../src/renderer/src/features/settings/settingsSearch.ts";

test("settings search finds limit controls in either language and ignores whitespace/case", () => {
  for (const locale of ["ru", "en"]) {
    for (const query of ["  LIMIT   DISPLAY ", "отображение лимитов"]) {
      assert.ok(searchSettings(query, locale).some((result) => result.section === "agents" && result.label === "homeLimitProviders"));
    }
  }
});

test("settings search finds visible groups that were missing from the index, by actual UI label", () => {
  const cases = [
    { section: "appearance", subtab: "terminals", ru: "Читаемость текста", en: "Text readability" },
    { section: "appearance", subtab: "terminals", ru: "Пауза при выводе текста", en: "Pause during terminal output" },
    { section: "appearance", subtab: "terminals", ru: "Приглушение в фокусе (Focus Dimming)", en: "Focus dimming" },
    { section: "appearance", subtab: "terminals", ru: "Синхронизация анимаций фонов", en: "Synchronize background animations" },
    { section: "devices", subtab: "canvasLink", ru: "Установить на Android", en: "Install on Android" },
    { section: "devices", subtab: "canvasLink", ru: "Управление с планшета", en: "Tablet controls" },
  ];
  for (const { section, subtab, ru, en } of cases) {
    for (const locale of ["ru", "en"]) {
      for (const query of [ru, en]) {
        assert.ok(
          searchSettings(query, locale).some((result) => result.section === section && result.subtab === subtab && result.rawLabel?.en === en),
          `${locale} search for ${query} should find ${en} in ${section}/${subtab}`,
        );
      }
    }
  }
});

test("empty and unmatched searches produce no results; destinations are unique", () => {
  assert.deepEqual(searchSettings(" \n ", "en"), []);
  assert.deepEqual(searchSettings("no-such-setting-92745", "ru"), []);
  assert.equal(new Set(SETTINGS_SEARCH_ENTRIES.map((entry) => `${entry.section}:${entry.subtab ?? ""}:${entry.label ?? entry.rawLabel?.en}`)).size, SETTINGS_SEARCH_ENTRIES.length);
  for (const section of ["general", "appearance", "controls", "keyboardShortcuts", "agents", "browser", "devices", "plugins", "mascots", "about"]) {
    assert.ok(SETTINGS_SEARCH_ENTRIES.some((entry) => entry.section === section));
  }
});
