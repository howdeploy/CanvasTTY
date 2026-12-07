import type { LocaleId } from "../../../../shared/contracts";
import { t, type TranslationKey } from "../../lib/i18n.ts";
import type { SettingsSection } from "./settingsNavigation";

export interface SettingsSearchEntry {
  section: SettingsSection;
  subtab?: string;
  label?: TranslationKey;
  rawLabel?: { ru: string; en: string };
  description?: TranslationKey;
  keywords?: readonly string[];
}

/** Keep destination labels in sync with SettingGroup labels; both locales are searchable. */
export const SETTINGS_SEARCH_ENTRIES: readonly SettingsSearchEntry[] = [
  { section: "general", label: "general" },
  { section: "general", rawLabel: { ru: "Пресеты сессий", en: "Session presets" } },
  { section: "general", label: "language" },
  { section: "general", label: "systemWindowPosition", description: "systemWindowPositionDescription", keywords: ["монитор", "monitor", "dual", "left", "right", "center", "слева", "справа", "центр"] },
  { section: "general", label: "confirmCloseWindow", description: "confirmCloseWindowDescription", keywords: ["close", "exit", "quit", "крестик", "закрыть", "выход", "подтверждение"] },
  { section: "general", label: "attentionNotifications", description: "attentionNotificationsDescription" },
  { section: "general", label: "terminalSessionRestore", description: "terminalSessionRestoreDescription" },
  { section: "general", label: "persistCanvasRegions" },
  { section: "general", label: "persistStickyNotes" },
  { section: "general", label: "persistMaterials" },

  { section: "appearance", subtab: "theme", label: "appearance" },
  { section: "appearance", subtab: "theme", label: "keyboardHideBackgrounds" },
  { section: "appearance", subtab: "theme", label: "keyboardDisableDesign" },
  { section: "appearance", subtab: "theme", label: "palette", description: "paletteDescription" },
  { section: "appearance", subtab: "theme", label: "canvasPattern" },
  { section: "appearance", subtab: "theme", label: "canvasColor" },
  { section: "appearance", subtab: "theme", rawLabel: { ru: "Фоны и живые обои", en: "Backgrounds and live wallpapers" } },
  { section: "appearance", subtab: "theme", label: "appSkin" },

  { section: "appearance", subtab: "terminals", label: "terminalEngine", description: "terminalEngineDescription" },
  { section: "appearance", subtab: "terminals", label: "terminalPadding", description: "terminalPaddingDescription", keywords: ["padding", "margin", "отступ", "край", "пространство"] },
  { section: "appearance", subtab: "terminals", label: "terminalBordersAndThemes" },
  { section: "appearance", subtab: "terminals", label: "terminalSkinDetail" },
  { section: "appearance", subtab: "terminals", rawLabel: { ru: "Каталог фонов", en: "Background catalog" } },
  { section: "appearance", subtab: "terminals", rawLabel: { ru: "Настроить фон для", en: "Configure background for" } },
  { section: "appearance", subtab: "terminals", rawLabel: { ru: "Читаемость текста", en: "Text readability" } },
  { section: "appearance", subtab: "terminals", rawLabel: { ru: "Пауза при выводе текста", en: "Pause during terminal output" } },
  { section: "appearance", subtab: "terminals", rawLabel: { ru: "Приглушение в фокусе (Focus Dimming)", en: "Focus dimming" } },
  { section: "appearance", subtab: "terminals", rawLabel: { ru: "Синхронизация анимаций фонов", en: "Synchronize background animations" } },

  { section: "appearance", subtab: "interface", label: "uiScale", description: "uiScaleDescription" },
  { section: "appearance", subtab: "interface", label: "uiFont", description: "uiFontDescription" },
  { section: "appearance", subtab: "interface", label: "monoFont", description: "monoFontDescription" },
  { section: "appearance", subtab: "interface", label: "shortcutHints" },
  { section: "appearance", subtab: "interface", label: "shortcutHintsPlacement" },
  { section: "appearance", subtab: "interface", label: "minimapPlacement" },
  { section: "appearance", subtab: "interface", label: "canvasControlsPlacement" },
  { section: "appearance", subtab: "interface", label: "attentionQueue", description: "attentionQueueDescription" },
  { section: "appearance", subtab: "interface", label: "attentionQueuePlacement" },
  { section: "appearance", subtab: "interface", label: "agentChatHistory", description: "agentChatHistoryDescription" },
  { section: "appearance", subtab: "interface", label: "agentChatHistoryExpandMode" },
  { section: "appearance", subtab: "interface", label: "agentChatHistoryPlacement" },
  { section: "appearance", subtab: "interface", label: "agentChatHistorySearchAgents" },
  { section: "appearance", subtab: "interface", label: "agentChatHistorySearchSessions" },

  { section: "appearance", subtab: "home", label: "homeColors", description: "homeColorsDescription" },
  { section: "appearance", subtab: "home", label: "homeCustomColors" },
  { section: "appearance", subtab: "home", label: "sessionRowColors", description: "sessionRowColorsDescription" },
  { section: "appearance", subtab: "home", label: "homeClockDesign" },

  { section: "controls", label: "controls" },
  { section: "controls", label: "focusActivation" },
  { section: "controls", label: "hoverFocus", description: "hoverFocusDescription" },
  { section: "controls", label: "hoverFocusSpeed" },
  { section: "controls", label: "snapToGrid" },
  { section: "controls", label: "minimapInteractionMode", description: "minimapInteractionModeDescription" },
  { section: "controls", label: "edgePan", description: "edgePanDescription" },
  { section: "controls", label: "edgePanSpeed" },
  { section: "controls", label: "zoomSensitivity" },
  { section: "controls", label: "useScrollWheelToZoom", description: "useScrollWheelToZoomDescription" },
  { section: "controls", label: "canvasWheelCapture", description: "canvasWheelCaptureDescription" },
  { section: "controls", label: "canvasNavigationOverride", description: "canvasNavigationOverrideDescription" },
  { section: "controls", label: "copyOnSelect", description: "copyOnSelectDescription" },
  { section: "controls", label: "terminalLinkOpenMode", description: "terminalLinkOpenModeDescription" },
  { section: "controls", label: "terminalWheelDirection" },
  { section: "controls", label: "canvasWheelDirection" },

  { section: "keyboardShortcuts", label: "keyboardShortcuts" },
  { section: "keyboardShortcuts", label: "keyboardPreset", description: "keyboardPresetDescription" },

  { section: "agents", subtab: "launch", label: "agents" },
  { section: "agents", subtab: "launch", label: "agentCliDetection", description: "agentCliDetectionDescription" },
  { section: "agents", subtab: "launch", label: "baseProtection", description: "baseProtectionDescription" },
  { section: "agents", subtab: "launch", label: "agentIsolation", description: "agentIsolationDescription" },
  { section: "agents", subtab: "launch", label: "defaultLaunchProfile", description: "defaultLaunchProfileDescription" },
  { section: "agents", subtab: "launch", label: "agentDefaultLaunchProfiles", description: "agentDefaultLaunchProfilesDescription" },
  {
    section: "agents",
    subtab: "launch",
    label: "agentCliOverrides",
    description: "agentCliOverridesDescription",
    keywords: ["PATH", "proxy", "прокси", "туннель", "tunnel", "ярлык", "скрипт", "алиас", "alias", "agy", "codex", "claude"]
  },
  { section: "agents", subtab: "launch", label: "orchestrationMaxDepth", description: "orchestrationMaxDepthDescription" },
  { section: "agents", subtab: "launch", label: "orchestrationMaxSubagents", description: "orchestrationMaxSubagentsDescription" },
  { section: "agents", subtab: "launch", label: "agentControlEnabled", description: "agentControlEnabledDescription" },

  { section: "agents", subtab: "launchers", label: "canvasLauncherItems", description: "canvasLauncherItemsDescription" },
  { section: "agents", subtab: "launchers", label: "quickLauncher", description: "quickLauncherDescription" },
  { section: "agents", subtab: "launchers", label: "homeLauncherAgents", description: "homeLauncherAgentsDescription" },
  { section: "agents", subtab: "launchers", label: "homeLimitProviders", description: "homeLimitProvidersDescription" },

  { section: "agents", subtab: "integrations", label: "claudeCodeMcp", description: "claudeCodeMcpDescription" },
  { section: "agents", subtab: "integrations", label: "grokAcp", description: "grokAcpDescription" },
  { section: "agents", subtab: "integrations", label: "kimiAcp", description: "kimiAcpDescription" },
  { section: "agents", subtab: "integrations", label: "providerApiKeys", description: "providerApiKeysDescription" },
  { section: "agents", subtab: "integrations", label: "apiProfiles", description: "apiProfilesDescription" },

  { section: "browser", label: "browser" },
  { section: "browser", label: "browserAgentAccess", description: "browserAgentAccessDescription" },
  { section: "browser", label: "browserAgentPresence", description: "browserAgentPresenceDescription" },
  { section: "browser", label: "browserRestoreTabs", description: "browserRestoreTabsDescription" },
  { section: "browser", label: "browserPauseHiddenTabs", description: "browserPauseHiddenTabsDescription" },
  { section: "browser", label: "browserOverlapSnapshotFps", description: "browserOverlapSnapshotFpsDescription" },
  { section: "browser", label: "browserDownloads" },
  { section: "browser", label: "browserActivity" },
  { section: "browser", label: "browserData", description: "browserDataDescription" },

  { section: "devices", subtab: "canvasLink", label: "devices" },
  { section: "devices", subtab: "canvasLink", label: "canvasLink" },
  { section: "devices", subtab: "canvasLink", rawLabel: { ru: "Доступ с Android", en: "Android access" } },
  { section: "devices", subtab: "canvasLink", rawLabel: { ru: "Установить на Android", en: "Install on Android" } },
  { section: "devices", subtab: "canvasLink", rawLabel: { ru: "Управление с планшета", en: "Tablet controls" } },
  { section: "devices", subtab: "canvasLink", label: "webCompanionUsbCardTitle", description: "webCompanionUsbCardDescription" },
  { section: "devices", subtab: "evenG2", label: "devicesTabEvenG2", description: "evenG2ReadResponsesSpeakToAn" },
  { section: "devices", subtab: "evenG2", label: "evenG2LocalNetwork", description: "evenG2CanvasTTYChoosesALocalNetwork" },
  { section: "devices", subtab: "evenG2", label: "externalIntegrations" },
  { section: "devices", subtab: "webCompanion", label: "webCompanion", description: "webCompanionOverview" },
  { section: "devices", subtab: "webCompanion", label: "webCompanionTailscaleTitle", description: "webCompanionTailscaleDescription" },

  { section: "plugins", label: "plugins" },
  { section: "plugins", label: "pluginNativeCode", description: "pluginNativeCodeDescription" },

  { section: "mascots", label: "mascots" },
  { section: "mascots", rawLabel: { ru: "Ваши маскоты", en: "Your mascots" } },

  { section: "about", label: "about" },
  { section: "about", label: "updates" }
];

export function searchSettings(query: string, locale: LocaleId): SettingsSearchEntry[] {
  const words = query.trim().toLocaleLowerCase().split(/\s+/u).filter(Boolean);
  if (!words.length) return [];
  return SETTINGS_SEARCH_ENTRIES.filter((entry) => {
    const text = [
      ...[locale, locale === "ru" ? "en" : "ru"].flatMap((language) => [
        t(language as LocaleId, entry.section),
        entry.label ? t(language as LocaleId, entry.label) : "",
        entry.rawLabel ? `${entry.rawLabel.ru} ${entry.rawLabel.en}` : "",
        entry.description ? t(language as LocaleId, entry.description) : ""
      ]),
      ...(entry.keywords ?? [])
    ].join(" ").toLocaleLowerCase();
    return words.every((word) => text.includes(word));
  });
}
