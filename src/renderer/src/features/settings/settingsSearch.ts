import type { LocaleId } from "../../../../shared/contracts";
import { BROWSER_SITE_PERMISSIONS, type BrowserSitePermission } from "../../../../shared/browserPermissions.ts";
import { t, type TranslationKey } from "../../lib/i18n.ts";
import type { SettingsSection } from "./settingsNavigation";

export interface SettingsSearchEntry {
  section: SettingsSection;
  subtab?: string;
  label?: TranslationKey;
  rawLabel?: { ru: string; en: string };
  description?: TranslationKey;
  keywords?: readonly string[];
  expert?: boolean;
}

const permissionLabels = {
  pointerLock: "browserPointerLock",
  keyboardLock: "browserKeyboardLock",
  fullscreen: "browserFullscreen",
  camera: "browserCamera",
  microphone: "browserMicrophone",
  "speaker-selection": "browserSpeakerSelection",
  "clipboard-read": "browserClipboardRead",
  "clipboard-sanitized-write": "browserClipboardWrite",
  notifications: "browserNotifications",
  geolocation: "browserGeolocation",
  "idle-detection": "browserIdleDetection",
  "window-management": "browserWindowManagement",
  mediaKeySystem: "browserMediaKeySystem",
  midi: "browserMidi",
  midiSysex: "browserMidiSysex"
} as const satisfies Record<BrowserSitePermission, TranslationKey>;

export const BROWSER_PERMISSION_SETTINGS = BROWSER_SITE_PERMISSIONS.map((permission) => ({
  section: "browser" as const,
  subtab: "permissions",
  permission,
  label: permissionLabels[permission],
  description: `${permissionLabels[permission]}Description` as const,
  keywords: [permission],
  expert: true as const
}));

/** Keep destination labels in sync with SettingGroup labels; both locales are searchable. */
export const SETTINGS_SEARCH_ENTRIES: readonly SettingsSearchEntry[] = [
  { section: "general", label: "general" },
  { section: "general", label: "quickStartTitle", description: "quickStartDescription", keywords: ["onboarding", "wizard", "обучение", "мастер", "старт"] },
  { section: "general", label: "expertSettings", description: "expertSettingsDescription", keywords: ["expert", "advanced", "эксперт", "продвинутые"] },
  { section: "general", rawLabel: { ru: "Пресеты сессий", en: "Session presets" }, expert: true },
  { section: "general", label: "language" },
  { section: "general", label: "systemWindowPosition", description: "systemWindowPositionDescription", keywords: ["монитор", "monitor", "dual", "left", "right", "center", "слева", "справа", "центр"], expert: true },
  { section: "general", label: "confirmCloseWindow", description: "confirmCloseWindowDescription", keywords: ["close", "exit", "quit", "крестик", "закрыть", "выход", "подтверждение"] },
  { section: "general", label: "openAniOs", description: "openAniOsDescription", keywords: ["openani", "openanimates", "game", "stream", "игра", "игровым", "трансляция", "экран"] },
  { section: "general", label: "attentionNotifications", description: "attentionNotificationsDescription" },
  { section: "general", label: "terminalSessionRestore", description: "terminalSessionRestoreDescription" },
  { section: "general", label: "persistCanvasRegions", expert: true },
  { section: "general", label: "persistStickyNotes", expert: true },
  { section: "general", label: "persistMaterials", expert: true },

  { section: "appearance", subtab: "theme", label: "appearance" },
  { section: "appearance", subtab: "theme", label: "keyboardHideBackgrounds", expert: true },
  { section: "appearance", subtab: "theme", label: "keyboardDisableDesign", expert: true },
  { section: "appearance", subtab: "theme", label: "palette", description: "paletteDescription" },
  { section: "appearance", subtab: "theme", label: "canvasPattern" },
  { section: "appearance", subtab: "theme", label: "canvasColor" },
  { section: "appearance", subtab: "theme", label: "windowTransparency", description: "windowTransparencyDescription",
    keywords: ["alpha", "opacity", "translucent", "прозрачность", "подложка", "терминал", "виджеты", "браузер", "файлы", "материалы", "заметки", "плагины", "terminal", "widget", "browser", "files", "material", "note", "plugin"] },
  { section: "appearance", subtab: "theme", rawLabel: { ru: "Фоны и живые обои", en: "Backgrounds and live wallpapers" }, expert: true },
  { section: "appearance", subtab: "theme", label: "appSkin" },

  { section: "appearance", subtab: "terminals", label: "terminalEngine", description: "terminalEngineDescription", expert: true },
  { section: "appearance", subtab: "terminals", label: "terminalPadding", description: "terminalPaddingDescription", keywords: ["padding", "margin", "отступ", "край", "пространство"], expert: true },
  { section: "appearance", subtab: "terminals", label: "terminalBordersAndThemes" },
  { section: "appearance", subtab: "terminals", label: "terminalSkinDetail", expert: true },
  { section: "appearance", subtab: "terminals", rawLabel: { ru: "Каталог фонов", en: "Background catalog" }, expert: true },
  { section: "appearance", subtab: "terminals", rawLabel: { ru: "Настроить фон для", en: "Configure background for" }, expert: true },

  { section: "appearance", subtab: "interface", label: "uiScale", description: "uiScaleDescription" },
  { section: "appearance", subtab: "interface", label: "uiFont", description: "uiFontDescription" },
  { section: "appearance", subtab: "interface", label: "monoFont", description: "monoFontDescription" },
  { section: "appearance", subtab: "interface", label: "shortcutHints", expert: true },
  { section: "appearance", subtab: "interface", label: "shortcutHintsPlacement", expert: true },
  { section: "appearance", subtab: "interface", label: "minimapPlacement", expert: true },
  { section: "appearance", subtab: "interface", label: "canvasControlsPlacement", expert: true },
  { section: "appearance", subtab: "interface", label: "attentionQueue", description: "attentionQueueDescription", expert: true },
  { section: "appearance", subtab: "interface", label: "attentionQueuePlacement", expert: true },
  { section: "appearance", subtab: "interface", label: "agentChatHistory", description: "agentChatHistoryDescription", expert: true },
  { section: "appearance", subtab: "interface", label: "agentChatHistoryPlacement", keywords: ["положение", "угол", "corner", "placement"], expert: true },
  { section: "appearance", subtab: "interface", label: "agentChatHistoryExpandMode", keywords: ["автораскрытие", "по наведению", "по клику", "on hover", "on click"], expert: true },
  { section: "appearance", subtab: "interface", label: "agentChatHistorySearchAgents", expert: true },
  { section: "appearance", subtab: "interface", label: "agentChatHistorySearchSessions", expert: true },

  { section: "appearance", subtab: "home", label: "homeColors", description: "homeColorsDescription" },
  { section: "appearance", subtab: "home", label: "homeCustomColors", expert: true },
  { section: "appearance", subtab: "home", label: "sessionRowColors", description: "sessionRowColorsDescription", expert: true },
  { section: "appearance", subtab: "home", label: "homeClockDesign", keywords: ["шрифт", "пиксельный", "фон часов", "яркость", "контраст", "font", "pixel", "clock background", "brightness", "contrast"], expert: true },

  { section: "controls", label: "controls" },
  { section: "controls", label: "focusActivation", expert: true },
  { section: "controls", label: "hoverFocus", description: "hoverFocusDescription", expert: true },
  { section: "controls", label: "hoverFocusSpeed", expert: true },
  { section: "controls", label: "snapToGrid" },
  { section: "controls", label: "minimapInteractionMode", description: "minimapInteractionModeDescription", expert: true },
  { section: "controls", label: "edgePan", description: "edgePanDescription", expert: true },
  { section: "controls", label: "edgePanSpeed", expert: true },
  { section: "controls", label: "zoomSensitivity" },
  { section: "controls", label: "useScrollWheelToZoom", description: "useScrollWheelToZoomDescription" },
  { section: "controls", label: "canvasWheelCapture", description: "canvasWheelCaptureDescription", expert: true },
  { section: "controls", label: "canvasNavigationOverride", description: "canvasNavigationOverrideDescription", expert: true },
  { section: "controls", label: "copyOnSelect", description: "copyOnSelectDescription" },
  { section: "controls", label: "terminalLinkOpenMode", description: "terminalLinkOpenModeDescription" },
  { section: "controls", label: "terminalWheelDirection", expert: true },
  { section: "controls", label: "canvasWheelDirection", expert: true },

  { section: "keyboardShortcuts", label: "keyboardShortcuts", expert: true },
  { section: "controls", label: "keyboardPreset", description: "keyboardPresetDescription" },
  { section: "keyboardShortcuts", label: "closeWindow", description: "closeWindowDescription", keywords: ["close", "window", "закрыть", "окно", "shortcut", "хоткей"], expert: true },

  { section: "agents", subtab: "launch", label: "agents" },
  { section: "agents", subtab: "launch", label: "agentCliDetection", description: "agentCliDetectionDescription" },
  { section: "agents", subtab: "launch", label: "baseProtection", description: "baseProtectionDescription" },
  { section: "agents", subtab: "launch", label: "agentIsolation", description: "agentIsolationDescription", expert: true },
  { section: "agents", subtab: "launch", label: "defaultLaunchProfile", description: "defaultLaunchProfileDescription" },
  {
    section: "agents",
    subtab: "launch",
    label: "homeZoneAgentsAndLimits",
    description: "homeZoneAgentsAndLimitsDescription",
    keywords: [
      "home",
      "launcher",
      "limits",
      "limit display",
      "canvas launcher items",
      "agents in the launcher",
      "лаунчер",
      "лимиты",
      "отображение лимитов",
      "агенты в панели запуска",
      "пункты запуска на канвасе",
      "квоты",
      "quota"
    ]
  },
  { section: "agents", subtab: "launch", label: "quickLauncher", description: "quickLauncherDescription", keywords: ["radial", "круговое меню", "пкм"] },

  { section: "agents", subtab: "launchers", label: "agentDefaultLaunchProfiles", description: "agentDefaultLaunchProfilesDescription", expert: true },
  {
    section: "agents",
    subtab: "launch",
    label: "agentCliOverrides",
    description: "agentCliOverridesDescription",
    keywords: ["PATH", "proxy", "прокси", "туннель", "tunnel", "ярлык", "скрипт", "алиас", "alias", "патч", "патчи", "patch", "обёртка", "agy", "codex", "claude", "account", "аккаунты", "профили", "wrapper", "CODEX_HOME", "CLAUDE_CONFIG_DIR"]
  },
  { section: "agents", subtab: "launchers", rawLabel: { ru: "OpenShell · Podman", en: "OpenShell · Podman" }, keywords: ["openshell", "podman", "container", "sandbox", "контейнер", "песочница"], expert: true },
  { section: "agents", subtab: "launchers", label: "orchestrationMaxDepth", description: "orchestrationMaxDepthDescription", expert: true },
  { section: "agents", subtab: "launchers", label: "orchestrationMaxSubagents", description: "orchestrationMaxSubagentsDescription", expert: true },
  { section: "agents", subtab: "launchers", label: "agentControlEnabled", description: "agentControlEnabledDescription", expert: true },

  { section: "agents", subtab: "integrations", label: "claudeCodeMcp", description: "claudeCodeMcpDescription", expert: true },
  { section: "agents", subtab: "integrations", label: "grokAcp", description: "grokAcpDescription", expert: true },
  { section: "agents", subtab: "integrations", label: "kimiAcp", description: "kimiAcpDescription", expert: true },
  { section: "agents", subtab: "integrations", label: "providerApiKeys", description: "providerApiKeysDescription", expert: true },
  { section: "agents", subtab: "integrations", label: "apiProfiles", description: "apiProfilesDescription", expert: true },

  { section: "browser", label: "browser" },
  { section: "browser", label: "browserAgentAccess", description: "browserAgentAccessDescription" },
  { section: "browser", label: "browserAgentPresence", description: "browserAgentPresenceDescription" },
  { section: "browser", label: "browserRestoreTabs", description: "browserRestoreTabsDescription" },
  { section: "browser", label: "browserPauseHiddenTabs", description: "browserPauseHiddenTabsDescription", expert: true },
  { section: "browser", label: "browserOverlapSnapshotFps", description: "browserOverlapSnapshotFpsDescription", expert: true },
  { section: "browser", label: "browserDownloads", expert: true },
  { section: "browser", label: "browserActivity", expert: true },
  { section: "browser", label: "browserData", description: "browserDataDescription" },
  { section: "browser", subtab: "permissions", label: "browserSitePermissions", description: "browserSitePermissionsDescription", expert: true },
  ...BROWSER_PERMISSION_SETTINGS,

  { section: "devices", subtab: "canvasLink", label: "devices", expert: true },
  { section: "devices", subtab: "canvasLink", label: "canvasLink", expert: true },
  { section: "devices", subtab: "canvasLink", rawLabel: { ru: "Доступ с Android", en: "Android access" }, expert: true },
  { section: "devices", subtab: "canvasLink", rawLabel: { ru: "Установить на Android", en: "Install on Android" }, expert: true },
  { section: "devices", subtab: "canvasLink", rawLabel: { ru: "Управление с планшета", en: "Tablet controls" }, expert: true },
  { section: "devices", subtab: "canvasLink", label: "webCompanionUsbCardTitle", description: "webCompanionUsbCardDescription", expert: true },
  { section: "devices", subtab: "evenG2", label: "devicesTabEvenG2", description: "evenG2ReadResponsesSpeakToAn", expert: true },
  { section: "devices", subtab: "evenG2", label: "evenG2LocalNetwork", description: "evenG2CanvasTTYChoosesALocalNetwork", expert: true },
  { section: "devices", subtab: "evenG2", label: "externalIntegrations", expert: true },
  { section: "devices", subtab: "webCompanion", label: "webCompanion", description: "webCompanionOverview", expert: true },
  { section: "devices", subtab: "webCompanion", label: "webCompanionTailscaleTitle", description: "webCompanionTailscaleDescription", expert: true },

  { section: "plugins", label: "plugins" },
  { section: "plugins", label: "pluginNativeCode", description: "pluginNativeCodeDescription", expert: true },

  { section: "mascots", label: "mascots", expert: true },
  { section: "mascots", rawLabel: { ru: "Ваши маскоты", en: "Your mascots" }, expert: true },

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
