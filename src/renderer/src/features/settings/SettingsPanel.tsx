import { inspectSkinMedia, SKIN_MEDIA_MIME, type SkinMediaInfo } from "../../../../shared/skinMedia";
import { SkinMediaView } from "../skins/SkinMediaView";
import { CanvasLinkSettings } from "./CanvasLinkSettings";
import { EvenG2Controls } from "./EvenG2Controls";
import { BackgroundAppearanceManager } from "./BackgroundAppearanceManager";
import { TerminalBackgroundChoices } from "./TerminalBackgroundChoices";
import { Segmented, SettingFontSelect, SettingGroup, SettingSectionTabs, SettingSelect, SettingSlider, SlToggleSwitch, useSlidingIndicator } from "./SettingsControls";
import { browserOrigin, type BrowserSitePermission, type BrowserSitePermissions } from "../../../../shared/browserPermissions";
import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState } from "react";
import { useModalPresence } from "../../lib/useModalPresence";
import { useModalFocus } from "../../lib/useModalFocus";
import type {
  AppSettings,
  AppSkinId,
  AuthorThemeSummary,
  AgentCliAvailability,
  AgentProviderId,
  DefaultLaunchProfile,
  BrowserActivityEvent,
  BrowserCommandType,
  BrowserDownloadSnapshot,
  BrowserSnapshot,
  CanvasColorId,
  CanvasBackgroundId,
  CanvasOverlayPlacement,
  CanvasPatternId,
  CanvasWheelCaptureMode,
  CustomTerminalBorderSkinId,
  EdgePanSpeed,
  FocusActivation,
  GithubPluginSearchResult,
  HomeAccentColors,
  HomeAccentPresetId,
  InstalledPlugin,
  LimitProviderId,
  MascotProjectSummary,
  LocaleId,
  KeyboardPreset,
  MaterialStorageUsage,
  MinimapInteractionMode,
  PaletteId,
  PluginContribution,
  PluginGridSize,
  SystemWindowPosition,
  TerminalPadding,
  PluginManifest,
  PluginInstallPreview,
  PluginUpdateStatus,
  PixelSkinPackSummary,
  PixelSkinPreferredDetail,
  PixelSkinSlot,
  PixelTerminalBorderSkinId,
  RadialLauncherItemId,
  SessionRestoreMode,
  SessionRowColorMode,
  SessionStatus,
  ShortcutAction,
  TerminalBorderSkinListItem,
  TerminalLinkOpenMode,
  TerminalEngineId,
  TerminalBorderSkinId,
  ZoomSensitivity
} from "../../../../shared/contracts";
import {
  BROWSER_OVERLAP_SNAPSHOT_FPS_PRESETS,
  BROWSER_PROVIDER_COLORS,
  isBrowserOverlapSnapshotFps,
  keyboardPresetShortcuts,
  shortcutsShareContext,
  BUNDLED_CANVAS_BACKGROUND_IDS,
  DEFAULT_RADIAL_LAUNCHER_ITEMS,
  RADIAL_LAUNCHER_ITEMS,
  UI_SCALE_MAX,
  UI_SCALE_MIN,
  UI_SCALE_STEP
} from "../../../../shared/contracts";
import {
  canvasOverrideBindingConflicts,
  defaultCanvasWheelBinding
} from "../../../../shared/canvasNavigation";
import { ProviderIcon } from "../../components/ProviderIcon";
import { UiIcon, type UiIconName } from "../../components/UiIcon";
import {
  CanvasMenuDivider,
  CanvasMenuLabel,
  CanvasMenuRow
} from "../../components/CanvasMenuPrimitives";
import {
  AGENT_PROVIDERS,
  LIMIT_PROVIDERS,
  PROVIDERS,
  hasConfiguredAccountCli,
  resolveHomeLimitProviders,
  resolveHomeLauncherProviders,
  setHomeLimitProviderEnabled,
  setHomeLauncherProviderEnabled
} from "../../lib/providers";
import { displayShortcutBinding, shortcutFromKeyboardEvent, shortcutFromPointerEvent } from "../../lib/shortcuts";
import { t, type TranslationKey } from "../../lib/i18n";
import { CANVAS_WINDOW_TYPES, transparencyFor, type WindowTransparency } from "../../../../shared/windowTransparency";
import { formatBytes } from "../materials/materialCardModel";
import {
  createTerminalBorderSkinPreviewStyleController,
  isCustomTerminalBorderSkinId,
  normalizeTerminalBorderSkinList
} from "../../lib/skinStyles";
import { PluginSettingsSection } from "../plugins/PluginSettingsSection";
import { HomeClockAppearance } from "../home/HomeClockAppearance";
import { AuthorThemeApply, AuthorThemePreview } from "./AuthorThemePreview";
import { HomeAppearanceSettings } from "../home/HomeAppearanceSettings";
import {
  canvasColorPatch,
  homeAccentPresetPatch,
  resolveAppearanceSettings
} from "./appearanceSettings";
import { CanvasNavigationShortcutEditor } from "./CanvasNavigationShortcutEditor";
import { AgentHooksSettings } from "./AgentHooksSettings";
import { PluginServicesSettings } from "./PluginServicesSettings";
import { ProviderSecretsSettings } from "./ProviderSecretsSettings";
import { ApiProfilesSettings } from "./ApiProfilesSettings";
import { ContainerTargetSettings } from "./ContainerTargetSettings";
import { AgentAccountProfilesSettings } from "./AgentAccountProfilesSettings";
import { AboutSettings } from "./AboutSettings";
import { setCanvasLauncherItemEnabled } from "../launcher/canvasLauncher";
import { itemLabel } from "../launcher/QuickRadialMenu";
import { setRadialLauncherItemEnabled } from "../launcher/radialLauncher";
import { Canvas2DSkinView } from "../skins/Canvas2DSkinView";
import { isPixelSkinPackId, PILOT_SKIN_ASSETS } from "../skins/SkinAssets";
import { isPixelSkinThemeId, pixelSkinAssetFilename } from "../skins/skinCatalog";
import type { PixelSkinThemeId } from "../skins/skinCatalog";
import { pixelSkinSurfaceBounds, type SkinDetailLevel } from "../skins/SkinLayout";
import { PixelSkinPackCreator } from "./PixelSkinPackCreator";
import {
  availableProfiles,
  LAUNCH_PROFILES,
  isDefaultLaunchProfile,
  isolationAvailable,
  resolveDefaultLaunchProfile
} from "../../../../shared/autoMode";
import { PROFILE_LABELS } from "../../lib/launchProfiles";
import { MascotsSettings } from "./MascotsSettings";

import { BROWSER_PERMISSION_SETTINGS, searchSettings } from "./settingsSearch";
import type { SettingsDestination, SettingsSection } from "./settingsNavigation";

const WallpaperWorkshop = lazy(() => import("./WallpaperWorkshop"));
const WorkspacePresets = lazy(() => import("./WorkspacePresets"));

const SHORTCUT_LABELS = {
  home: "homeShortcut", renameWindow: "renameWindow", closeWindow: "closeWindow", toggleFullscreen: "toggleFullscreen",
  commandPalette: "keyboardPalette", openSettings: "settings", toggleDetail: "keyboardDetail",
  focusUp: "keyboardFocusUp", focusDown: "keyboardFocusDown", focusLeft: "keyboardFocusLeft", focusRight: "keyboardFocusRight",
  terminalCopy: "shortcutCopySelection", terminalPaste: "shortcutPaste", terminalSearch: "terminalSearch",
  terminalRestart: "shortcutRestartExited", terminalPageUp: "keyboardPageUp", terminalPageDown: "keyboardPageDown",
  codexSubmit: "keyboardSubmit", codexSubmitAlternate: "keyboardSubmitAlternate", codexSubmitSuper: "keyboardSubmitSuper",
  codexNewline: "shortcutLineBreak", codexSelectAll: "keyboardSelectAll",
  momEntered: "keyboardHideBackgrounds", disableDesign: "keyboardDisableDesign"
} as const;

const SETTINGS_SECTIONS: ReadonlyArray<{
  id: SettingsSection;
  icon: UiIconName;
}> = [
  { id: "general", icon: "app-window" },
  { id: "appearance", icon: "palette" },
  { id: "controls", icon: "sliders-horizontal" },
  { id: "keyboardShortcuts", icon: "wrench" },
  { id: "agents", icon: "terminal" },
  { id: "browser", icon: "browser" },
  { id: "devices", icon: "bring-to-front" },
  { id: "plugins", icon: "blocks" },
  { id: "mascots", icon: "image-plus" },
  { id: "about", icon: "info" }
];

const EXPERT_SECTIONS: ReadonlySet<SettingsSection> = new Set([
  "keyboardShortcuts",
  "devices",
  "mascots"
]);

type AppearanceSubtab = "theme" | "terminals" | "interface" | "home";
type AgentsSubtab = "launch" | "launchers" | "integrations";
type BrowserSubtab = "general" | "permissions";
type DevicesSubtab = "canvasLink" | "evenG2" | "webCompanion";

const CLASSIC_HOME_PREVIEW = ["#B8CF99", "#D8E1C5", "#9CC7DC", "#D5A2C9"];

const CANVAS_COLOR_PREVIEWS: Record<CanvasColorId, string> = {
  sage: "#AAA7A2",
  lilac: "#B8ADB9",
  night: "#222632",
  sand: "#B9AD96",
  mist: "#A9B9BD",
  rose: "#B9A6AD",
  slate: "#262B36"
};

function settingsFocusScope(panel: HTMLElement): HTMLElement {
  // The mascot and pixel pack dialogs share this body-level portal.
  return panel.ownerDocument.querySelector<HTMLElement>(".pixel-pack-dialog-backdrop > .pixel-pack-dialog") ?? panel;
}

interface SettingsPanelProps {
  sessions: import("../../../../shared/contracts").SessionSnapshot[];
  open: boolean;
  foreground?: boolean;
  openUpdatesRequest: number;
  openTarget?: SettingsDestination | null;
  windowState?: import("../../../../shared/contracts").WindowState;
  settings: AppSettings;
  rawSettings: AppSettings;
  backgroundsSuspended?: boolean;
  designDisabled?: boolean;
  sharedCanvasGuest?: boolean;
  onToggleBackgrounds?(): void;
  onToggleDesign?(): void;
  agentAvailability: AgentCliAvailability | null;
  onRecheckAgentClis(): Promise<void>;
  plugins: InstalledPlugin[];
  browser: BrowserSnapshot;
  materialStorage: MaterialStorageUsage | null;
  onClose(): void;
  onPresenceChange?(present: boolean): void;
  onChange(patch: Partial<AppSettings>): Promise<void>;
  onSaveCliOverrides?(providerCliOverrides: AppSettings["providerCliOverrides"]): Promise<boolean>;
  /** Explicit profile saves keep their form open when persistence fails. */
  onPersist?(patch: Partial<AppSettings>): Promise<void>;
  onPreviewPlugin(sourceUrl: string): Promise<PluginInstallPreview>;
  onInstallPlugin(token: string, selectedModules: string[]): Promise<void>;
  onSearchPlugins(query: string): Promise<GithubPluginSearchResult[]>;
  onShowcasePlugins(): Promise<GithubPluginSearchResult[]>;
  onFetchPluginIcons(sourceUrls: string[]): Promise<Record<string, string | null>>;
  onPreviewManifests(sourceUrls: string[]): Promise<Record<string, PluginManifest>>;
  onCheckPluginUpdates(): Promise<PluginUpdateStatus[]>;
  onUpdatePlugin(pluginId: string): Promise<void>;
  onSetPluginModules(pluginId: string, selectedModules: string[]): Promise<void>;
  onSetPluginEnabled(pluginId: string, enabled: boolean): Promise<void>;
  onSetPluginHookEnabled(pluginId: string, hookId: string, enabled: boolean): Promise<void>;
  onSetPluginNativeCodeTrusted(pluginId: string, trusted: boolean): Promise<void>;
  onSetPluginDecisionsMayAllow(pluginId: string, allowed: boolean): Promise<void>;
  onUninstallPlugin(pluginId: string): Promise<void>;
  onOpenPluginContribution(plugin: InstalledPlugin, contribution: PluginContribution): Promise<void>;
  onToggleHomeWidget(widgetId: string, size: PluginGridSize): Promise<void>;
  onEditHome(): void;
  onOpenOnboarding?(): void;
  onOpenBrowser(url?: string): Promise<void>;
  onCreateMascot(file: File): Promise<void>;
  mascotProjects: MascotProjectSummary[];
  onOpenMascot(project: MascotProjectSummary): Promise<void>;
  onRetryMascot(projectId: string): Promise<void>;
  onOpenMascotLog(projectId: string): Promise<void>;
}

export function SettingsPanel({
  sessions,
  open,
  windowState,
  foreground = true,
  openUpdatesRequest,
  openTarget,
  settings,
  rawSettings,
  backgroundsSuspended = false,
  designDisabled = false,
  sharedCanvasGuest = false,
  onToggleBackgrounds,
  onToggleDesign,
  agentAvailability,
  onRecheckAgentClis,
  plugins,
  browser,
  materialStorage,
  onClose,
  onPresenceChange,
  onChange,
  onSaveCliOverrides,
  onPersist,
  onPreviewPlugin,
  onInstallPlugin,
  onSearchPlugins,
  onShowcasePlugins,
  onFetchPluginIcons,
  onPreviewManifests,
  onCheckPluginUpdates,
  onUpdatePlugin,
  onSetPluginModules,
  onSetPluginEnabled,
  onSetPluginHookEnabled,
  onSetPluginNativeCodeTrusted,
  onSetPluginDecisionsMayAllow,
  onUninstallPlugin,
  onOpenPluginContribution,
  onToggleHomeWidget,
  onEditHome,
  onOpenOnboarding,
  onOpenBrowser,
  onCreateMascot,
  mascotProjects,
  onOpenMascot,
  onRetryMascot,
  onOpenMascotLog,
}: SettingsPanelProps): React.JSX.Element {
  const locale = settings.locale;
  const shortcutLabel = (action: ShortcutAction) =>
    displayShortcutBinding(settings.shortcuts[action], window.canvasTTY.window.isMacOS) || t(locale, "disabled");
  const agentListDisclosure = { expand: t(locale, "expand"), collapse: t(locale, "collapse") };
  const appearance = resolveAppearanceSettings(settings);
  const homeLauncherProviders = resolveHomeLauncherProviders(settings);
  const homeLimitProviders = resolveHomeLimitProviders(settings);
  const visibleRadialCount = settings.radialLauncherItems.length;
  const savedRadialCount = rawSettings.radialLauncherItems.length;
  const containmentAvailable = isolationAvailable(settings, window.canvasTTY?.window?.platform ?? "");
  const expertMode = settings.expertSettingsEnabled === true;
  const visibleSections = expertMode
    ? SETTINGS_SECTIONS
    : SETTINGS_SECTIONS.filter(({ id }) => !EXPERT_SECTIONS.has(id));
  const [section, setSection] = useState<SettingsSection>("general");
  const [appearanceTab, setAppearanceTab] = useState<AppearanceSubtab>("theme");
  const [agentsTab, setAgentsTab] = useState<AgentsSubtab>("launch");
  const [browserTab, setBrowserTab] = useState<BrowserSubtab>("general");
  const [devicesTab, setDevicesTab] = useState<DevicesSubtab>("canvasLink");

  const backdropRef = useRef<HTMLDivElement>(null);
  const panelRef = useRef<HTMLElement>(null);
  const [present, setPresent] = useState(false);
  const contentRef = useRef<HTMLDivElement>(null);
  const tabsRef = useRef<HTMLElement>(null);
  const tabsIndicator = useSlidingIndicator(tabsRef, section, [open, locale, expertMode]);
  const [searchQuery, setSearchQuery] = useState("");
  const [searchTarget, setSearchTarget] = useState<string | null>(null);
  const searchResults = searchSettings(searchQuery, locale);

  useEffect(() => {
    if (!expertMode && EXPERT_SECTIONS.has(section)) {
      setSection("general");
    }
    if (!expertMode && browserTab === "permissions") {
      setBrowserTab("general");
    }
    if (!expertMode && agentsTab !== "launch") {
      setAgentsTab("launch");
    }
  }, [expertMode, section, browserTab, agentsTab]);

  const applySubtab = (targetSection: SettingsSection, subtab?: string, label?: TranslationKey, rawLabel?: string): void => {
    if (targetSection === "appearance" && subtab && ["theme", "terminals", "interface", "home"].includes(subtab)) {
      setAppearanceTab(subtab as AppearanceSubtab);
    } else if (targetSection === "agents") {
      if (subtab && ["launch", "launchers", "integrations"].includes(subtab)) {
        setAgentsTab(subtab as AgentsSubtab);
      } else if (
        label === "agentDefaultLaunchProfiles"
        || label === "orchestrationMaxDepth"
        || label === "orchestrationMaxSubagents"
        || label === "agentControlEnabled"
        || rawLabel === "OpenShell · Podman"
      ) {
        setAgentsTab("launchers");
      } else if (
        label === "claudeCodeMcp"
        || label === "grokAcp"
        || label === "kimiAcp"
        || label === "providerApiKeys"
        || label === "apiProfiles"
      ) {
        setAgentsTab("integrations");
      } else {
        setAgentsTab("launch");
      }
    } else if (targetSection === "browser") {
      setBrowserTab(subtab === "permissions" ? "permissions" : "general");
    } else if (targetSection === "devices" && subtab && ["canvasLink", "evenG2", "webCompanion"].includes(subtab)) {
      setDevicesTab(subtab as DevicesSubtab);
    }
  };

  useModalPresence(open, () => [backdropRef.current, panelRef.current], (visible) => {
    setPresent(visible);
    onPresenceChange?.(visible);
  });
  const modalActive = open || present;
  useModalFocus(panelRef, modalActive && foreground, undefined, settingsFocusScope);

  useEffect(() => {
    if (!open || !openTarget) return;
    const needsExpert = (EXPERT_SECTIONS.has(openTarget.section) && openTarget.label !== "keyboardPreset")
      || (openTarget.section === "browser" && openTarget.subtab === "permissions")
      || (openTarget.section === "agents" && (
        openTarget.subtab === "launchers"
        || openTarget.subtab === "integrations"
        || openTarget.label === "agentIsolation"
        || openTarget.label === "agentDefaultLaunchProfiles"
        || openTarget.label === "orchestrationMaxDepth"
        || openTarget.label === "orchestrationMaxSubagents"
        || openTarget.label === "agentControlEnabled"
        || openTarget.rawLabel === "OpenShell · Podman"
      ))
      || (openTarget.section === "appearance" && ((openTarget.subtab === "terminals" && openTarget.label !== "terminalBordersAndThemes") || openTarget.label === "homeClockDesign"));
    const effectiveExpert = expertMode || needsExpert;
    if (needsExpert && !expertMode) {
      void onChange({ expertSettingsEnabled: true });
    }
    const targetSection: SettingsSection = openTarget.label === "keyboardPreset"
      ? (effectiveExpert ? "keyboardShortcuts" : "controls")
      : openTarget.section;
    setSection(targetSection);
    applySubtab(targetSection, openTarget.subtab, openTarget.label, openTarget.rawLabel);
    setSearchTarget(openTarget.rawLabel ?? (openTarget.label ? t(locale, openTarget.label) : null));
  }, [open, openTarget, locale, expertMode, onChange]);

  useLayoutEffect(() => {
    if (!open) return;
    if (!searchTarget) {
      if (contentRef.current) contentRef.current.scrollTop = 0;
      return;
    }
    const resolvedTarget =
      searchTarget === t(locale, "homeLimitProviders")
        || searchTarget === t(locale, "homeLauncherAgents")
        || searchTarget === t(locale, "canvasLauncherItems")
        ? t(locale, "homeZoneAgentsAndLimits")
        : searchTarget;
    const group = [...(contentRef.current?.querySelectorAll<HTMLElement>("[data-setting-label]") ?? []),
      ...(panelRef.current?.querySelectorAll<HTMLElement>(".settings-expert-toggle[data-setting-label]") ?? [])]
      .find((element) => element.dataset.settingLabel === resolvedTarget);
    if (group) {
      // Reveal collapsed ancestors before measuring the destination.
      for (let parent: HTMLElement | null = group; parent; parent = parent.parentElement) {
        if (parent instanceof HTMLDetailsElement) parent.open = true;
        if (parent.dataset.collapsible === "true") parent.dispatchEvent(new CustomEvent("canvastty:expand-collapsible"));
      }
      group.scrollIntoView({ block: "center" });
      group.dataset.settingHighlight = "true";
      group.focus({ preventScroll: true });
      const clearHighlight = (): void => { delete group.dataset.settingHighlight; };
      group.addEventListener("blur", clearHighlight);
      return () => {
        group.removeEventListener("blur", clearHighlight);
        clearHighlight();
      };
    }
  }, [open, section, appearanceTab, agentsTab, browserTab, devicesTab, searchTarget]);

  useEffect(() => {
    if (openUpdatesRequest > 0) {
      setSection("about");
      setSearchTarget(t(locale, "updates"));
    }
  }, [openUpdatesRequest, locale]);
  const [capturing, setCapturing] = useState<ShortcutAction | null>(null);
  const [shortcutError, setShortcutError] = useState<string | null>(null);
  const [activity, setActivity] = useState<BrowserActivityEvent[]>([]);
  const [activityState, setActivityState] = useState<"idle" | "loading" | "ready" | "error">("idle");
  const [clearConfirm, setClearConfirm] = useState(false);
  const [clearingBrowserData, setClearingBrowserData] = useState(false);
  const [browserDataMessage, setBrowserDataMessage] = useState<string | null>(null);
  const [pixelPacks, setPixelPacks] = useState<PixelSkinPackSummary[]>([]);
  const [pixelPacksState, setPixelPacksState] = useState<"loading" | "ready" | "error">("loading");
  const [defaultProfilesBusy, setDefaultProfilesBusy] = useState(false);
  const defaultProfilesBusyRef = useRef(false);

  useEffect(() => {
    let active = true;
    let revision = 0;
    const refresh = async (): Promise<void> => {
      const request = ++revision;
      try {
        const packs = await window.canvasTTY.pixelSkins.list();
        if (!active || request !== revision) return;
        setPixelPacks(packs);
        setPixelPacksState("ready");
      } catch {
        if (active && request === revision) setPixelPacksState("error");
      }
    };
    const unsubscribe = window.canvasTTY.pixelSkins.onChanged(() => void refresh());
    void refresh();
    return () => { active = false; unsubscribe(); };
  }, []);

  const [workshopOpen, setWorkshopOpen] = useState(false);
  const [systemFonts, setSystemFonts] = useState<string[]>([]);
  const [checkingAgentClis, setCheckingAgentClis] = useState(false);

  useEffect(() => {
    if (!open || systemFonts.length > 0) return;
    let active = true;
    void window.canvasTTY.systemFonts?.()
      .then((fonts) => { if (active && Array.isArray(fonts)) setSystemFonts(fonts); })
      .catch(() => undefined);
    return () => { active = false; };
  }, [open, systemFonts.length]);
  const [agentCliError, setAgentCliError] = useState<string | null>(null);

  const openAgentInstall = (provider: AgentProviderId): void => {
    const url = PROVIDERS[provider].installUrl;
    if (!url) return;
    void window.canvasTTY.external.openUrl(url).catch(() => setAgentCliError(t(locale, "agentInstallLinkFailed")));
  };

  const recheckAgentClis = async (): Promise<void> => {
    setCheckingAgentClis(true);
    setAgentCliError(null);
    try {
      await onRecheckAgentClis();
    } catch {
      setAgentCliError(t(locale, "agentCliRecheckFailed"));
    } finally {
      setCheckingAgentClis(false);
    }
  };

  const missingAgentRow = (provider: AgentProviderId, label = PROVIDERS[provider].label): React.JSX.Element => (
    <div className="agent-launcher-settings__row" key={provider}>
      <span className="agent-launcher-settings__identity">
        <ProviderIcon provider={provider} size="small" />
        <strong>{label}</strong>
        <small>{t(locale, "limitCliNotFound")}</small>
      </span>
      <button className="setting-inline-action" type="button" onClick={() => openAgentInstall(provider)}>
        {t(locale, "install")}
      </button>
    </div>
  );

  useEffect(() => {
    if (!open) {
      setSearchQuery("");
      setSearchTarget(null);
      setCapturing(null);
      setShortcutError(null);
      setClearConfirm(false);
      setBrowserDataMessage(null);
    }
  }, [open]);

  useEffect(() => {
    if (section === "keyboardShortcuts") return;
    setShortcutError(null);
    setCapturing(null);
  }, [section]);

  useEffect(() => {
    if (!open || section !== "browser" || browserTab !== "general") return;
    let active = true;
    setActivityState("loading");
    void window.canvasTTY.browser.getActivity()
      .then((events) => {
        if (!active) return;
        setActivity(events.slice(-40));
        setActivityState("ready");
      })
      .catch(() => {
        if (active) setActivityState("error");
      });
    const unsubscribe = window.canvasTTY.browser.onActivity(({ event }) => {
      if (!active) return;
      setActivity((current) => [...current.filter((candidate) => candidate.sequence !== event.sequence), event].slice(-40));
      setActivityState("ready");
    });
    return () => {
      active = false;
      unsubscribe();
    };
  }, [open, section, browserTab]);

  const clearBrowserData = async (): Promise<void> => {
    if (!clearConfirm) {
      setClearConfirm(true);
      setBrowserDataMessage(null);
      return;
    }
    setClearingBrowserData(true);
    try {
      await window.canvasTTY.browser.clearData();
      setBrowserDataMessage(t(locale, "browserDataCleared"));
      setClearConfirm(false);
    } catch {
      setBrowserDataMessage(t(locale, "browserDataClearFailed"));
    } finally {
      setClearingBrowserData(false);
    }
  };

  const saveShortcut = async (action: ShortcutAction, shortcut: string): Promise<void> => {
    if (!["home", "renameWindow", "closeWindow", "toggleFullscreen"].includes(action) && shortcut.includes("Mouse")) {
      setShortcutError(t(locale, "shortcutKeyboardOnly"));
      return;
    }
    const conflict = Object.entries(settings.shortcuts).find(
      ([candidateAction, value]) => candidateAction !== action
        && shortcutsShareContext(action, candidateAction as ShortcutAction)
        && value.toLowerCase() === shortcut.toLowerCase()
    );
    const conflictsWithNavigation = settings.canvasNavigationOverride !== null
      && canvasOverrideBindingConflicts(settings.canvasNavigationOverride, shortcut);
    const conflictsWithWheel = settings.canvasWheelCaptureMode === "key"
      && settings.canvasWheelOverride !== null
      && canvasOverrideBindingConflicts(settings.canvasWheelOverride, shortcut);
    if (conflict || conflictsWithNavigation || conflictsWithWheel) {
      setShortcutError(t(locale, "shortcutConflict"));
      return;
    }

    setShortcutError(null);
    await onChange({ keyboardPreset: "custom", shortcuts: { ...settings.shortcuts, [action]: shortcut } });
    setCapturing(null);
  };

  const captureShortcut = (
    action: ShortcutAction,
    event: React.KeyboardEvent<HTMLButtonElement>
  ): void => {
    event.preventDefault();
    event.stopPropagation();
    if (event.key === "Escape") {
      setCapturing(null);
      setShortcutError(null);
      return;
    }

    const shortcut = shortcutFromKeyboardEvent(event);
    if (!shortcut) return;
    void saveShortcut(action, shortcut);
  };

  const capturePointerShortcut = (
    action: ShortcutAction,
    event: React.PointerEvent<HTMLButtonElement>
  ): void => {
    const shortcut = shortcutFromPointerEvent(event);
    if (!shortcut) return;
    event.preventDefault();
    event.stopPropagation();
    void saveShortcut(action, shortcut);
  };

  const changeCanvasWheelCaptureMode = (mode: CanvasWheelCaptureMode): void => {
    if (mode === "key" && settings.canvasWheelOverride === null) {
      void onChange({
        canvasWheelCaptureMode: mode,
        canvasWheelOverride: defaultCanvasWheelBinding(window.canvasTTY.window.isMacOS ? "darwin" : "other")
      });
      return;
    }
    void onChange({ canvasWheelCaptureMode: mode });
  };

  const [cliOverrideDrafts, setCliOverrideDrafts] = useState<Partial<Record<AgentProviderId, string>>>(
    () => ({ ...(settings.providerCliOverrides ?? {}) })
  );

  const savedCliOverridesRef = useRef<Partial<Record<AgentProviderId, string>>>(settings.providerCliOverrides ?? {});
  const cliOverrideQueueRef = useRef(Promise.resolve());
  const pendingCliOverridesRef = useRef<Partial<Record<AgentProviderId, { value: string | null }>>>({});
  const dirtyCliOverrideProvidersRef = useRef(new Set<AgentProviderId>());

  useEffect(() => {
    const saved = settings.providerCliOverrides ?? {};
    savedCliOverridesRef.current = saved;
    setCliOverrideDrafts((prev) => {
      const next = { ...saved };
      for (const provider of AGENT_PROVIDERS) {
        if (dirtyCliOverrideProvidersRef.current.has(provider) || pendingCliOverridesRef.current[provider] !== undefined) {
          next[provider] = prev[provider] ?? "";
        }
      }
      return next;
    });
  }, [settings.providerCliOverrides]);

  const commitProviderCliOverride = (provider: AgentProviderId, rawValue: string): void => {
    const trimmed = rawValue.trim();
    dirtyCliOverrideProvidersRef.current.delete(provider);
    const pending = pendingCliOverridesRef.current[provider];
    const current = pending === undefined ? savedCliOverridesRef.current[provider] : pending.value;
    setCliOverrideDrafts((prev) => ({ ...prev, [provider]: trimmed }));
    if (trimmed === (current ?? "")) return;

    const target = trimmed || null;
    const pendingEntry = { value: target };
    pendingCliOverridesRef.current[provider] = pendingEntry;
    cliOverrideQueueRef.current = cliOverrideQueueRef.current.then(async () => {
      let ok = false;
      try {
        const merged = { ...savedCliOverridesRef.current };
        if (target === null) delete merged[provider];
        else merged[provider] = target;
        ok = onSaveCliOverrides
          ? await onSaveCliOverrides(merged)
          : (await onChange({ providerCliOverrides: merged }), true);
        if (ok) savedCliOverridesRef.current = merged;
      } catch {
        // Treat rejections as failed saves without breaking the queue.
      } finally {
        if (pendingCliOverridesRef.current[provider] === pendingEntry) {
          delete pendingCliOverridesRef.current[provider];
        }
        if (!ok && !dirtyCliOverrideProvidersRef.current.has(provider) && pendingCliOverridesRef.current[provider] === undefined) {
          const saved = savedCliOverridesRef.current[provider] ?? "";
          setCliOverrideDrafts((prev) => ({ ...prev, [provider]: saved }));
        }
      }
    });
  };

  const changeAgentDefaultProfile = (provider: AgentProviderId, profile: DefaultLaunchProfile | null): void => {
    if (defaultProfilesBusyRef.current) return;
    defaultProfilesBusyRef.current = true;
    setDefaultProfilesBusy(true);
    const defaultLaunchProfiles = { ...settings.defaultLaunchProfiles };
    if (profile === null) delete defaultLaunchProfiles[provider];
    else defaultLaunchProfiles[provider] = profile;
    void onChange({ defaultLaunchProfiles }).finally(() => {
      defaultProfilesBusyRef.current = false;
      setDefaultProfilesBusy(false);
    });
  };

  const canvasOverrideBindingsMatch = settings.canvasWheelCaptureMode === "key"
    && settings.canvasWheelOverride !== null
    && settings.canvasNavigationOverride !== null
    && settings.canvasWheelOverride === settings.canvasNavigationOverride;

  return (
    <div ref={backdropRef} className={`settings-backdrop ${open ? "settings-backdrop--open" : ""}`} onMouseDown={(event) => {
      if (open && event.target === event.currentTarget && !event.currentTarget.querySelector(".setting-dropdown__popover:popover-open")) onClose();
    }}>
      <aside
        ref={panelRef}
        className={`settings-panel ${open ? "settings-panel--open" : ""}`}
        role="dialog"
        aria-modal="true"
        aria-label={t(locale, "settings")}
        aria-hidden={!modalActive}
        tabIndex={-1}
        onKeyDownCapture={(event) => {
          if (open) return;
          event.preventDefault();
          event.stopPropagation();
        }}
        onKeyDown={(event) => {
          if (event.defaultPrevented || event.key !== "Escape" || settingsFocusScope(event.currentTarget) !== event.currentTarget) return;
          if (event.target instanceof HTMLInputElement && event.target.type === "search" && event.target.value) return;
          event.preventDefault();
          event.stopPropagation();
          onClose();
        }}
      >
        <div className="settings-panel__sidebar">
          <header className="settings-panel__brand">
            <span className="settings-panel__brand-icon"><UiIcon name="settings" size="1.05em" /></span>
            <h2>{t(locale, "settings")}</h2>
          </header>
          <div className="settings-search">
            <div className="settings-search__field">
              <span className="settings-search__icon" aria-hidden="true"><UiIcon name="search" size="0.95em" /></span>
              <input
                id="settings-search"
                className="settings-search__input"
                type="search"
                placeholder={t(locale, "settingsSearch")}
                aria-label={t(locale, "settingsSearch")}
                autoComplete="off"
                aria-controls="settings-search-results"
                value={searchQuery}
                onChange={(event) => { setSearchQuery(event.target.value); setSearchTarget(null); }}
              />
            </div>
            {searchQuery.trim() && <div id="settings-search-results" className="settings-search__results" aria-label={t(locale, "settingsSearchResults")}>
              {searchResults.length === 0 && <p role="status">{t(locale, "settingsSearchEmpty")}</p>}
              {searchResults.map((result) => {
                const labelText = result.rawLabel
                  ? (locale === "ru" ? result.rawLabel.ru : result.rawLabel.en)
                  : t(locale, result.label!);
                return (
                  <button
                    type="button"
                    key={`${result.section}:${result.subtab ?? ""}:${result.label ?? result.rawLabel?.en}`}
                    onClick={() => {
                      const effectiveExpert = expertMode || Boolean(result.expert);
                      if (result.expert && !expertMode) {
                        void onChange({ expertSettingsEnabled: true });
                      }
                      const targetSection: SettingsSection = result.label === "keyboardPreset"
                        ? (effectiveExpert ? "keyboardShortcuts" : "controls")
                        : result.section;
                      setSection(targetSection);
                      applySubtab(targetSection, result.subtab, result.label);
                      setSearchTarget(labelText);
                      setSearchQuery("");
                    }}
                  >
                    <span className="settings-search__row-title">
                      <strong>{labelText}</strong>
                      {result.expert && !expertMode && (
                        <span className="settings-search__badge">{t(locale, "expertBadge")}</span>
                      )}
                    </span>
                    <small>{t(locale, result.section)}</small>
                  </button>
                );
              })}
            </div>}
          </div>
          <nav
            ref={tabsRef}
            className={`settings-tabs${tabsIndicator.ready ? " settings-tabs--sliding" : ""}`}
            role="tablist"
            aria-label={t(locale, "settingsSections")}
          >
            {tabsIndicator.ready && (
              <span
                className={`settings-tabs__indicator${tabsIndicator.animated ? " settings-tabs__indicator--animated" : ""}`}
                aria-hidden="true"
                style={{
                  width: `${tabsIndicator.width}px`,
                  height: `${tabsIndicator.height}px`,
                  transform: `translate3d(${tabsIndicator.x}px, ${tabsIndicator.y}px, 0)`
                }}
              >
                <i className={tabsIndicator.stretch ? `jelly-${tabsIndicator.stretch}` : undefined} />
              </span>
            )}
            {visibleSections.map(({ id, icon }) => (
              <button
                id={`settings-tab-${id}`}
                key={id}
                data-slide-active={section === id ? "true" : undefined}
                className={section === id ? "settings-tabs__button settings-tabs__button--active" : "settings-tabs__button"}
                type="button"
                role="tab"
                aria-controls={`settings-panel-${id}`}
                aria-selected={section === id}
                title={t(locale, id)}
                onClick={() => {
                  setSearchTarget(null);
                  setCapturing(null);
                  setShortcutError(null);
                  setSection(id);
                }}
              >
                <span className="settings-tabs__icon"><UiIcon name={icon} size="1.05em" /></span>
                <span>{t(locale, id)}</span>
              </button>
            ))}
          </nav>
          <div
            className={`settings-expert-toggle${expertMode ? " settings-expert-toggle--active" : ""}`}
            data-setting-label={t(locale, "expertSettings")}
            tabIndex={-1}
          >
            <strong>{t(locale, "expertSettings")}</strong>
            <SlToggleSwitch
              checked={expertMode}
              ariaLabel={t(locale, "expertSettings")}
              title={t(locale, "expertSettings")}
              onChange={(checked) => void onChange({ expertSettingsEnabled: checked })}
            />
          </div>
        </div>

        <div className="settings-panel__main">
          <header className="settings-panel__header">
            <div>
              <span>{t(locale, "settings")}</span>
              <h2>{t(locale, section)}</h2>
            </div>
            <button
              className="settings-panel__close"
              type="button"
              onClick={onClose}
              aria-label={t(locale, "close")}
            ><UiIcon name="close" size="1.05em" /></button>
          </header>

          {expertMode && section === "appearance" && (
            <SettingSectionTabs
              value={appearanceTab}
              ariaLabel={t(locale, "appearance")}
              options={[
                ["theme", t(locale, "appearanceTabTheme")],
                ["terminals", t(locale, "appearanceTabTerminals")],
                ["interface", t(locale, "appearanceTabInterface")],
                ["home", t(locale, "appearanceTabHome")]
              ]}
              onChange={(value) => setAppearanceTab(value as AppearanceSubtab)}
            />
          )}

          {expertMode && section === "agents" && (
            <SettingSectionTabs
              value={agentsTab}
              ariaLabel={t(locale, "agents")}
              options={[
                ["launch", t(locale, "agentsTabLaunch")],
                ["launchers", t(locale, "agentsTabLaunchers")],
                ["integrations", t(locale, "agentsTabIntegrations")]
              ]}
              onChange={(value) => setAgentsTab(value as AgentsSubtab)}
            />
          )}

          {expertMode && section === "browser" && (
            <SettingSectionTabs
              value={browserTab}
              ariaLabel={t(locale, "browser")}
              options={[
                ["general", t(locale, "general")],
                ["permissions", t(locale, "browserSitePermissions")]
              ]}
              onChange={(value) => {
                setSearchTarget(null);
                setBrowserTab(value as BrowserSubtab);
              }}
            />
          )}

          {expertMode && section === "devices" && (
            <SettingSectionTabs
              value={devicesTab}
              ariaLabel={t(locale, "devices")}
              options={[
                ["canvasLink", t(locale, "devicesTabCanvasLink")],
                ["evenG2", t(locale, "devicesTabEvenG2")],
                ["webCompanion", t(locale, "devicesTabWebCompanion")]
              ]}
              onChange={(value) => setDevicesTab(value as DevicesSubtab)}
            />
          )}

          <div
            id={`settings-panel-${section}`}
            ref={contentRef}
            className="settings-panel__content"
            role="tabpanel"
            aria-labelledby={`settings-tab-${section}`}
          >
          {section === "general" && (
            <>
              {onOpenOnboarding && (
                <SettingGroup label={t(locale, "quickStartTitle")}>
                  <button
                    className="setting-inline-action"
                    type="button"
                    onClick={() => {
                      onClose();
                      onOpenOnboarding();
                    }}
                  >
                    {t(locale, "quickStartLaunch")}
                  </button>
                </SettingGroup>
              )}
              {expertMode && <Suspense fallback={null}><WorkspacePresets locale={locale} /></Suspense>}
              <SettingGroup label={t(locale, "language")}>
                <Segmented
                  value={settings.locale}
                  options={[["ru", "Русский"], ["en", "English"]]}
                  onChange={(value) => void onChange({ locale: value as LocaleId })}
                />
              </SettingGroup>
              {expertMode && (
                <SettingGroup
                  label={t(locale, "systemWindowPosition")}
                  description={t(locale, "systemWindowPositionDescription")}
                >
                  <Segmented
                    value={settings.systemWindowPosition ?? "center"}
                    options={[
                      ["center", t(locale, "systemWindowPositionCenter")],
                      ["left", t(locale, "systemWindowPositionLeft")],
                      ["right", t(locale, "systemWindowPositionRight")]
                    ]}
                    onChange={(value) => void onChange({ systemWindowPosition: value as SystemWindowPosition })}
                  />
                </SettingGroup>
              )}
              <SettingGroup
                label={t(locale, "confirmCloseWindow")}
                description={t(locale, "confirmCloseWindowDescription")}
              >
                <Segmented
                  value={settings.confirmCloseWindow !== false ? "on" : "off"}
                  options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                  onChange={(value) => void onChange({ confirmCloseWindow: value === "on" })}
                />
              </SettingGroup>
              {!sharedCanvasGuest && (
                <SettingGroup
                  label={t(locale, "openAniOs")}
                  description={t(locale, "openAniOsDescription")}
                >
                  <Segmented
                    value={settings.openAniOsEnabled !== false ? "on" : "off"}
                    options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                    onChange={(value) => void onChange({ openAniOsEnabled: value === "on" })}
                  />
                  {windowState?.openAniConnected && (
                    <button
                      className="setting-inline-action"
                      type="button"
                      onClick={() => window.canvasTTY.window.disconnectOpenAni()}
                    >
                      {t(locale, "openAniDisconnect")}
                    </button>
                  )}
                </SettingGroup>
              )}
              <SettingGroup
                label={t(locale, "attentionNotifications")}
                description={t(locale, "attentionNotificationsDescription")}
              >
                <Segmented
                  value={settings.attentionNotifications ? "on" : "off"}
                  options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                  onChange={(value) => void onChange({ attentionNotifications: value === "on" })}
                />
              </SettingGroup>
              <SettingGroup
                label={t(locale, "terminalSessionRestore")}
                description={t(locale, "terminalSessionRestoreDescription")}
              >
                <Segmented
                  value={settings.sessionRestoreMode}
                  options={[
                    ["off", t(locale, "doNotSave")],
                    ["reopen", t(locale, "sessionRestoreReopen")],
                    ["continue", t(locale, "sessionRestoreContinue")]
                  ]}
                  onChange={(value) => void onChange({ sessionRestoreMode: value as SessionRestoreMode })}
                />
              </SettingGroup>
              {expertMode && (
                <>
                  <SettingGroup label={t(locale, "persistCanvasRegions")}>
                    <Segmented
                      value={settings.persistCanvasRegions ? "save" : "discard"}
                      options={[["discard", t(locale, "doNotSave")], ["save", t(locale, "saveAndContinue")]]}
                      onChange={(value) => void onChange({ persistCanvasRegions: value === "save" })}
                    />
                  </SettingGroup>
                  <SettingGroup label={t(locale, "persistStickyNotes")}>
                    <Segmented
                      value={settings.persistStickyNotes ? "save" : "discard"}
                      options={[["discard", t(locale, "doNotSave")], ["save", t(locale, "saveAndContinue")]]}
                      onChange={(value) => void onChange({ persistStickyNotes: value === "save" })}
                    />
                  </SettingGroup>
                  <SettingGroup
                    label={t(locale, "persistMaterials")}
                    description={materialStorage ? `${t(locale, "materialStorageUsed")} ${formatBytes(materialStorage.usedBytes, locale)} / ${formatBytes(materialStorage.limitBytes, locale)}. ${t(locale, "materialStorageRetention")}` : undefined}
                  >
                    <Segmented
                      value={settings.persistMaterials ? "save" : "discard"}
                      options={[["discard", t(locale, "doNotSave")], ["save", t(locale, "saveAndContinue")]]}
                      onChange={(value) => void onChange({ persistMaterials: value === "save" })}
                    />
                  </SettingGroup>
                </>
              )}
            </>
          )}

          {section === "keyboardShortcuts" && (() => {
            const platformPreset: Exclude<KeyboardPreset, "custom"> = window.canvasTTY.window.isMacOS
              ? "macos"
              : window.canvasTTY.window.platform === "win32"
                ? "windows"
                : "linux";
            const defaultShortcuts = keyboardPresetShortcuts(
              settings.keyboardPreset === "custom" ? platformPreset : settings.keyboardPreset
            );
            const resetAllShortcuts = (): void => {
              setCapturing(null);
              setShortcutError(null);
              void onChange({
                keyboardPreset: platformPreset,
                shortcuts: keyboardPresetShortcuts(platformPreset),
                canvasWheelOverride: platformPreset === "macos" ? "Meta" : "Ctrl",
                canvasNavigationOverride: "Alt"
              });
            };
            const resetSingleShortcut = (action: ShortcutAction): void => {
              setCapturing(null);
              setShortcutError(null);
              const nextShortcuts = { ...settings.shortcuts, [action]: defaultShortcuts[action] };
              const matchesPlatform = (Object.keys(defaultShortcuts) as ShortcutAction[])
                .every((key) => nextShortcuts[key] === keyboardPresetShortcuts(platformPreset)[key]);
              void onChange({
                keyboardPreset: matchesPlatform ? platformPreset : "custom",
                shortcuts: nextShortcuts
              });
            };
            return (
            <>
              <SettingGroup label={t(locale, "keyboardPreset")} description={t(locale, "keyboardPresetDescription")}>
                <Segmented
                  value={settings.keyboardPreset}
                  options={[["macos", "macOS"], ["windows", "Windows"], ["linux", "Linux"], ["custom", t(locale, "keyboardCustom")]]}
                  onChange={(value) => {
                    const keyboardPreset = value as KeyboardPreset;
                    setCapturing(null);
                    setShortcutError(null);
                    void onChange({ keyboardPreset, ...(keyboardPreset === "custom" ? {} : {
                      shortcuts: keyboardPresetShortcuts(keyboardPreset),
                      canvasWheelOverride: keyboardPreset === "macos" ? "Meta" : "Ctrl",
                      canvasNavigationOverride: "Alt"
                    }) });
                  }}
                />
              </SettingGroup>
              <div className="keyboard-shortcuts">
                <div className="keyboard-shortcuts__toolbar">
                  <p>{t(locale, "keyboardCaptureHint")}</p>
                  <button
                    className="setting-inline-action"
                    type="button"
                    onClick={resetAllShortcuts}
                  >
                    <UiIcon name="reset" size="1em" />
                    {locale === "ru" ? "Сбросить по умолчанию" : "Reset to defaults"}
                  </button>
                </div>
                {([
                  ["keyboardCanvas", ["home", "renameWindow", "closeWindow", "toggleFullscreen", "commandPalette", "openSettings", "focusUp", "focusDown", "focusLeft", "focusRight", "toggleDetail", "momEntered", "disableDesign"]],
                  ["keyboardTerminal", ["terminalCopy", "terminalPaste", "terminalSearch", "terminalRestart", "terminalPageUp", "terminalPageDown"]],
                  ["keyboardCodex", ["codexSubmit", "codexSubmitAlternate", "codexSubmitSuper", "codexNewline", "codexSelectAll"]]
                ] as const).map(([group, actions]) => (
                  <div key={group}>
                    <h3>{t(locale, group)}</h3>
                    {actions.map((action) => (
                      <ShortcutRow
                        key={action}
                        label={t(locale, SHORTCUT_LABELS[action])}
                        value={shortcutLabel(action)}
                        capturing={capturing === action}
                        onStart={() => { setShortcutError(null); setCapturing(action); }}
                        onKeyDown={(event) => captureShortcut(action, event)}
                        onPointerDown={(event) => capturePointerShortcut(action, event)}
                        resetLabel={locale === "ru" ? "Сбросить по умолчанию" : "Reset to default"}
                        onReset={settings.shortcuts[action] !== defaultShortcuts[action]
                          ? () => resetSingleShortcut(action)
                          : undefined}
                        disableLabel={t(locale, "disabled")}
                        onDisable={["codexSubmit", "codexNewline", "codexSelectAll"].includes(action) ? undefined : () => {
                          setCapturing(null);
                          setShortcutError(null);
                          void onChange({ keyboardPreset: "custom", shortcuts: { ...settings.shortcuts, [action]: "" } });
                        }}
                      />
                    ))}
                  </div>
                ))}
                {shortcutError && <p className="shortcut-editor__error" role="alert">{shortcutError}</p>}
                <p>{t(locale, "keyboardCodexDescription")}</p>
              </div>
            </>
            );
          })()}

          {section === "appearance" && (
            <>
              {(!expertMode || appearanceTab === "theme") && (
                <>
                  {expertMode && (
                    <>
                      <SettingGroup label={t(locale, "keyboardHideBackgrounds")}
                        description={`${t(locale, "hideBackgroundsDescription")} ${shortcutLabel("momEntered")}`}>
                        <Segmented value={backgroundsSuspended ? "on" : "off"}
                          options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                          onChange={(value) => { if ((value === "on") !== backgroundsSuspended) onToggleBackgrounds?.(); }} />
                      </SettingGroup>
                      <SettingGroup label={t(locale, "keyboardDisableDesign")}
                        description={`${t(locale, "disableDesignDescription")} ${shortcutLabel("disableDesign")}`}>
                        <Segmented value={designDisabled ? "on" : "off"}
                          options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                          onChange={(value) => { if ((value === "on") !== designDisabled) onToggleDesign?.(); }} />
                      </SettingGroup>
                    </>
                  )}
                  <SettingGroup label={t(locale, "palette")} description={t(locale, "paletteDescription")}>
                    <Segmented
                      value={settings.palette}
                      options={( ["sage", "lilac", "night"] as PaletteId[]).map((value) => [value, t(locale, value)])}
                      onChange={(value) => void onChange({ palette: value as PaletteId })}
                    />
                  </SettingGroup>
                  <SettingGroup
                    label={t(locale, "canvasPattern")}
                    description={locale === "ru" ? "Если выбран фон-картинка, рисунок канваса не применяется." : "The canvas pattern is not applied when a background image is selected."}
                  >
                    <Segmented
                      value={settings.pattern}
                      options={(["dots", "grid", "waves", "diagonal", "rings", "none"] as CanvasPatternId[]).map((value) => [value, t(locale, value)])}
                      wrap
                      onChange={(value) => void onChange({ pattern: value as CanvasPatternId })}
                    />
                  </SettingGroup>
                  <SettingGroup label={t(locale, "canvasColor")}>
                    <SwatchChoices
                      value={settings.canvasBackground === "none" ? appearance.canvasColor : ""}
                      columns={4}
                      options={([
                        ["sage", t(locale, "sage")],
                        ["lilac", t(locale, "lilac")],
                        ["night", t(locale, "night")],
                        ["sand", t(locale, "canvasColorSand")],
                        ["mist", t(locale, "canvasColorMist")],
                        ["rose", t(locale, "canvasColorRose")],
                        ["slate", t(locale, "canvasColorSlate")]
                      ] as [CanvasColorId, string][]).map(([value, label]) => (
                        [value, label, [CANVAS_COLOR_PREVIEWS[value]]]
                      ))}
                      onChange={(value) => void onChange({ ...canvasColorPatch(value as CanvasColorId), canvasBackground: "none" })}
                    />
                  </SettingGroup>
                  {expertMode && (
                  <SettingGroup
                    label={locale === "ru" ? "Фоны и живые обои" : "Backgrounds and live wallpapers"}
                    description={locale === "ru" ? "Обои Canvas, аватарка и фон часов Home. Рамки терминалов выбираются во вкладке «Терминалы»." : "Canvas wallpapers, Home avatars and clock backgrounds. Choose terminal borders in the Terminals tab."}
                    layout="stacked"
                  >
                    <div className="settings-inline-controls">
                      <button className="setting-inline-action" type="button" aria-expanded={workshopOpen} onClick={() => setWorkshopOpen(value => !value)}>
                        {workshopOpen
                          ? (locale === "ru" ? "Скрыть мастерскую обоев" : "Hide wallpaper workshop")
                          : (locale === "ru" ? "Мастерская обоев и Home" : "Wallpaper and Home workshop")}
                      </button>
                      {settings.canvasBackground !== "none" && (
                        <button
                          className="setting-inline-action"
                          type="button"
                          aria-pressed={settings.canvasBackgroundPaused}
                          onClick={() => void onChange({ canvasBackgroundPaused: !settings.canvasBackgroundPaused })}
                        >
                          {settings.canvasBackgroundPaused
                            ? (locale === "ru" ? "Продолжить анимацию" : "Resume animation")
                            : (locale === "ru" ? "Приостановить анимацию" : "Pause animation")}
                        </button>
                      )}
                    </div>
                    {workshopOpen && <Suspense fallback={<small>…</small>}><WallpaperWorkshop settings={settings} onChange={onChange} /></Suspense>}
                    <CanvasBackgroundChoices locale={locale} value={settings.canvasBackground} pixelPacks={pixelPacks}
                      onChange={(canvasBackground) => void onChange({ canvasBackground })} />
                    {settings.canvasBackground !== "none" && !settings.canvasBackground.startsWith("wallpaper:") && (
                      <div className="canvas-background-fit-row">
                        <span className="setting-group__description">{locale === "ru" ? "Масштаб фона" : "Background fit"}</span>
                        <Segmented
                          value={settings.canvasBackgroundFit ?? "cover"}
                          options={[
                            ["contain", locale === "ru" ? "Показать целиком" : "Fit"],
                            ["cover", locale === "ru" ? "Заполнить экран" : "Fill"]
                          ]}
                          onChange={(value) => void onChange({ canvasBackgroundFit: value as "contain" | "cover" })}
                        />
                      </div>
                    )}
                    {pixelPacksState !== "ready" && <small role="status">{pixelPacksState === "loading"
                      ? (locale === "ru" ? "Загрузка пользовательских фонов…" : "Loading custom backgrounds…")
                      : (locale === "ru" ? "Не удалось загрузить пользовательские фоны." : "Custom backgrounds could not be loaded.")}</small>}
                  </SettingGroup>
                  )}
                  <WindowTransparencySettings locale={locale} values={settings.windowTransparency}
                    onChange={windowTransparency => onChange({ windowTransparency })} />
                  <SettingGroup label={t(locale, "appSkin")} layout="stacked">
                    <AppSkinChoices
                      locale={locale}
                      value={settings.appSkin}
                      onChange={(appSkin) => void onChange({ appSkin })}
                    />
                  </SettingGroup>
                </>
              )}

              {(!expertMode || appearanceTab === "terminals") && (
                <>
                  {expertMode && (
                    <>
                      <SettingGroup label={t(locale, "terminalEngine")} description={t(locale, "terminalEngineDescription")}>
                        <Segmented
                          value={settings.terminalEngine}
                          options={[
                            ["ghostty", t(locale, "terminalEngineGhostty")],
                            ["xterm", t(locale, "terminalEngineXterm")]
                          ]}
                          onChange={(value) => void onChange({ terminalEngine: value as TerminalEngineId })}
                        />
                      </SettingGroup>
                      <SettingGroup label={t(locale, "terminalPadding")} description={t(locale, "terminalPaddingDescription")}>
                        <Segmented
                          value={settings.terminalPadding ?? "comfortable"}
                          options={[
                            ["none", t(locale, "terminalPaddingNone")],
                            ["comfortable", t(locale, "terminalPaddingComfortable")],
                            ["spacious", t(locale, "terminalPaddingSpacious")],
                            ["custom", t(locale, "terminalPaddingCustom")]
                          ]}
                          onChange={(value) => void onChange({ terminalPadding: value as TerminalPadding })}
                        />
                        {(settings.terminalPadding ?? "comfortable") === "custom" && (
                          <div className="terminal-padding-slider">
                            <SettingSlider
                              ariaLabel={t(locale, "terminalPaddingCustomValue")}
                              min={0}
                              max={48}
                              step={1}
                              value={settings.terminalPaddingPx ?? 16}
                              output={`${settings.terminalPaddingPx ?? 16} px`}
                              onChange={(value) => void onChange({ terminalPadding: "custom", terminalPaddingPx: value })}
                            />
                          </div>
                        )}
                      </SettingGroup>
                    </>
                  )}
                  <SettingGroup label={t(locale, "terminalBordersAndThemes")} layout="stacked"
                    description={locale === "ru" ? "Выберите рамку терминала. Для авторских тем здесь же можно посмотреть фон, аватар и часы и применить весь комплект." : "Select a terminal border. For bundled themes you can also preview the wallpaper, avatar and clock and apply the full theme."}>
                    <BorderSkinChoices
                      locale={locale}
                      value={settings.terminalBorderSkin}
                      paused={backgroundsSuspended || designDisabled}
                      terminalAnimationEnabled={settings.terminalSkinAnimationEnabled}
                      readOnly={sharedCanvasGuest}
                      pixelPacks={pixelPacks}
                      onPackCreated={(pack) => setPixelPacks((current) => current.some((item) => item.id === pack.id) ? current : [...current, pack])}
                      onChange={(terminalBorderSkin) => void onChange({ terminalBorderSkin })}
                    />
                  </SettingGroup>
                  {expertMode && (
                    <>
                  <SettingGroup label={t(locale, "terminalSkinDetail")}>
                    <Segmented
                      value={settings.terminalSkinDetail}
                      options={[
                        ["minimal", t(locale, "terminalSkinDetailMinimal")],
                        ["detailed", t(locale, "terminalSkinDetailDetailed")]
                      ]}
                      onChange={(terminalSkinDetail) => void onChange({ terminalSkinDetail: terminalSkinDetail as PixelSkinPreferredDetail })}
                    />
                  </SettingGroup>
                  <BackgroundAppearanceManager settings={settings} sessions={sessions} onChange={onChange} active={open}>
                    {(bgAppearance, change, tab, disableAll) => tab === "catalog" ? <>
                  <SettingGroup label={locale === "ru" ? "Каталог фонов" : "Background catalog"}
                    layout="stacked"
                    description={locale === "ru" ? "Выберите категорию. Наведите курсор на карточку для анимации и нажмите, чтобы выбрать фон." : "Choose a category. Hover or focus a card to preview its animation; click to select."}>
                    <TerminalBackgroundChoices locale={locale} value={bgAppearance.terminalBackground} paused={bgAppearance.terminalBackgroundPaused}
                      favorites={settings.terminalBackgroundFavorites}
                      onFavoritesChange={(terminalBackgroundFavorites) => void onChange({ terminalBackgroundFavorites })}
                      deleted={settings.terminalBackgroundDeleted}
                      onDeletedChange={(terminalBackgroundDeleted) => void onChange({ terminalBackgroundDeleted })}
                      onChange={(terminalBackground) => change({ terminalBackground })}
                      onDisableAll={disableAll} />
                  </SettingGroup>
                  </> : <>
                  {bgAppearance.terminalBackground !== "none" ? <>
                    <h4 className="background-appearance-subheading">{locale === "ru" ? "Цвет и читаемость" : "Color and readability"}</h4>
                    <SettingGroup label={locale === "ru" ? "Читаемость текста" : "Text readability"}
                      description={locale === "ru" ? "Затемняет фон только под словами, сохраняя яркость остальной анимации." : "Darkens the background only behind words, preserving the rest of the animation's brightness."}>
                      <Segmented value={bgAppearance.terminalBackgroundReadability ? "on" : "off"}
                        options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                        onChange={(value) => change({ terminalBackgroundReadability: value === "on" })} />
                    </SettingGroup>
                    <SettingGroup label={locale === "ru" ? "Затемнение под текстом" : "Darkness behind text"}>
                      <SettingSlider
                        min={0}
                        max={100}
                        step={1}
                        ariaLabel={locale === "ru" ? "Сила затемнения под текстом" : "Text backdrop strength"}
                        disabled={!bgAppearance.terminalBackgroundReadability}
                        value={bgAppearance.terminalBackgroundReadabilityStrength}
                        output={`${bgAppearance.terminalBackgroundReadabilityStrength}%`}
                        onChange={(value) => change({ terminalBackgroundReadabilityStrength: value })}
                      />
                    </SettingGroup>
                    <SettingGroup label={locale === "ru" ? "Яркость фона терминалов" : "Terminal background brightness"}>
                      <SettingSlider
                        min={10}
                        max={100}
                        step={5}
                        ariaLabel={locale === "ru" ? "Яркость фона терминалов" : "Terminal background brightness"}
                        value={bgAppearance.terminalBackgroundBrightness}
                        output={`${bgAppearance.terminalBackgroundBrightness}%`}
                        onChange={(value) => change({ terminalBackgroundBrightness: value })}
                      />
                    </SettingGroup>
                    {([
                      ["terminalBackgroundContrast", "Контраст фона", "Background contrast"],
                      ["terminalBackgroundSaturation", "Насыщенность фона", "Background saturation"],
                    ] as const).map(([key, ru, en]) => (
                      <SettingGroup key={key} label={locale === "ru" ? ru : en}>
                        <SettingSlider
                          min={0}
                          max={200}
                          step={5}
                          ariaLabel={locale === "ru" ? ru : en}
                          value={bgAppearance[key]}
                          output={`${bgAppearance[key]}%`}
                          onChange={(value) => change({ [key]: value })}
                        />
                      </SettingGroup>
                    ))}
                    <button className="setting-inline-action terminal-background-reset" type="button"
                      disabled={bgAppearance.terminalBackgroundContrast === 100 && bgAppearance.terminalBackgroundSaturation === 100}
                      onClick={() => change({ terminalBackgroundContrast: 100, terminalBackgroundSaturation: 100 })}>
                      <UiIcon name="reset" size="1.2em" />
                      {locale === "ru" ? "Сбросить контраст и насыщенность" : "Reset contrast and saturation"}
                    </button>
                    <h4 className="background-appearance-subheading">{locale === "ru" ? "Масштаб и положение" : "Scale and position"}</h4>
                    {([
                      ["terminalBackgroundScale", "Масштаб фона", "Background scale", 25, 300, 5],
                      ["terminalBackgroundOffsetX", "Смещение по горизонтали", "Horizontal offset", -50, 50, 1],
                      ["terminalBackgroundOffsetY", "Смещение по вертикали", "Vertical offset", -50, 50, 1],
                    ] as const).map(([key, ru, en, min, max, step]) => (
                      <SettingGroup key={key} label={locale === "ru" ? ru : en}>
                        <SettingSlider
                          min={min}
                          max={max}
                          step={step}
                          ariaLabel={locale === "ru" ? ru : en}
                          value={bgAppearance[key]}
                          output={`${bgAppearance[key]}%`}
                          onChange={(value) => change({ [key]: value })}
                        />
                      </SettingGroup>
                    ))}
                    <button className="setting-inline-action terminal-background-reset" type="button"
                      disabled={bgAppearance.terminalBackgroundScale === 100 && bgAppearance.terminalBackgroundOffsetX === 0 && bgAppearance.terminalBackgroundOffsetY === 0}
                      onClick={() => change({ terminalBackgroundScale: 100, terminalBackgroundOffsetX: 0, terminalBackgroundOffsetY: 0 })}>
                      <UiIcon name="reset" size="1.2em" />
                      {locale === "ru" ? "Сбросить масштаб и положение" : "Reset scale and position"}
                    </button>
                    <h4 className="background-appearance-subheading">{locale === "ru" ? "Воспроизведение" : "Playback"}</h4>
                    <SettingGroup label={locale === "ru" ? "Анимация фона терминалов" : "Terminal background animation"}>
                      <Segmented value={bgAppearance.terminalBackgroundPaused ? "off" : "on"}
                        options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                        onChange={(value) => change({ terminalBackgroundPaused: value === "off" })} />
                    </SettingGroup>
                    <SettingGroup label={locale === "ru" ? "Скорость анимации фона" : "Background animation speed"}>
                      <SettingSlider
                        min={0.25}
                        max={2}
                        step={0.25}
                        ariaLabel={locale === "ru" ? "Скорость анимации фона" : "Background animation speed"}
                        disabled={bgAppearance.terminalBackgroundPaused}
                        value={bgAppearance.terminalBackgroundSpeed}
                        output={`${bgAppearance.terminalBackgroundSpeed.toLocaleString(locale, { maximumFractionDigits: 2 })}×`}
                        onChange={(value) => change({ terminalBackgroundSpeed: value })}
                      />
                    </SettingGroup>
                  </> : <p className="setting-group__description">{locale === "ru" ? "Выберите фон во вкладке «Каталог», чтобы настроить его оформление." : "Choose a background in the Catalog tab to adjust its appearance."}</p>}
                    </>}
                  </BackgroundAppearanceManager>
                    </>
                  )}
                </>
              )}

              {(!expertMode || appearanceTab === "interface") && (
                <>
                  <SettingGroup label={t(locale, "uiScale")} description={t(locale, "uiScaleDescription")}>
                    <SettingSlider
                      min={UI_SCALE_MIN}
                      max={UI_SCALE_MAX}
                      step={UI_SCALE_STEP}
                      value={settings.uiScale}
                      output={`${settings.uiScale.toFixed(2)}×`}
                      onChange={(value) => void onChange({ uiScale: value })}
                    />
                  </SettingGroup>
                  <SettingGroup label={t(locale, "uiFont")} description={t(locale, "uiFontDescription")}>
                    <div className="setting-font-picker">
                      <div className="setting-font-picker__row">
                        <SettingFontSelect
                          ariaLabel={t(locale, "uiFont")}
                          value={settings.uiFont}
                          fonts={systemFonts}
                          defaultLabel={`${t(locale, "fontDefault")} (Instrument Sans)`}
                          fallbackStack='"Instrument Sans", "Trebuchet MS", "Segoe UI", sans-serif'
                          searchPlaceholder={locale === "ru" ? "Поиск шрифта…" : "Search fonts…"}
                          emptyLabel={locale === "ru" ? "Шрифт не найден" : "No fonts found"}
                          onChange={(uiFont) => void onChange({ uiFont })}
                        />
                        {settings.uiFont && (
                          <button className="setting-inline-action" type="button" onClick={() => void onChange({ uiFont: "" })}>
                            {locale === "ru" ? "Сбросить" : "Reset"}
                          </button>
                        )}
                      </div>
                      <p
                        className="setting-font-picker__preview"
                        style={{ fontFamily: settings.uiFont ? `"${settings.uiFont}", var(--font-sans)` : "var(--font-sans)" }}
                      >
                        {locale === "ru"
                          ? "Съешь ещё этих мягких французских булок · CanvasTTY 1234567890"
                          : "The quick brown fox jumps over the lazy dog · CanvasTTY 1234567890"}
                      </p>
                    </div>
                  </SettingGroup>
                  <SettingGroup label={t(locale, "monoFont")} description={t(locale, "monoFontDescription")}>
                    <div className="setting-font-picker">
                      <div className="setting-font-picker__row">
                        <SettingFontSelect
                          ariaLabel={t(locale, "monoFont")}
                          value={settings.monoFont}
                          fonts={systemFonts}
                          defaultLabel={`${t(locale, "fontDefault")} (JetBrains Mono)`}
                          fallbackStack='"JetBrains Mono", "Cascadia Code", monospace'
                          searchPlaceholder={locale === "ru" ? "Поиск шрифта…" : "Search fonts…"}
                          emptyLabel={locale === "ru" ? "Шрифт не найден" : "No fonts found"}
                          onChange={(monoFont) => void onChange({ monoFont })}
                        />
                        {settings.monoFont && (
                          <button className="setting-inline-action" type="button" onClick={() => void onChange({ monoFont: "" })}>
                            {locale === "ru" ? "Сбросить" : "Reset"}
                          </button>
                        )}
                      </div>
                      <p
                        className="setting-font-picker__preview setting-font-picker__preview--mono"
                        style={{ fontFamily: settings.monoFont ? `"${settings.monoFont}", var(--font-mono)` : "var(--font-mono)" }}
                      >
                        {"const tty = 0x1F4 -> [\"JetBrains\", '0O1lI'] // 12:34"}
                      </p>
                    </div>
                  </SettingGroup>
                  {expertMode && (
                    <>
                  <SettingGroup label={t(locale, "shortcutHints")}>
                    <Segmented
                      value={settings.showShortcutHints ? "on" : "off"}
                      options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                      onChange={(value) => void onChange({ showShortcutHints: value === "on" })}
                    />
                  </SettingGroup>
                  {settings.showShortcutHints && (
                    <SettingGroup label={t(locale, "shortcutHintsPlacement")}>
                      <PlacementChoices
                        value={settings.shortcutHintsPlacement}
                        locale={locale}
                        onChange={(shortcutHintsPlacement) => void onChange({ shortcutHintsPlacement })}
                      />
                    </SettingGroup>
                  )}
                  <SettingGroup label={t(locale, "minimapPlacement")}>
                    <PlacementChoices
                      value={settings.minimapPlacement}
                      locale={locale}
                      onChange={(minimapPlacement) => void onChange({ minimapPlacement })}
                    />
                  </SettingGroup>
                  <SettingGroup label={t(locale, "canvasControlsPlacement")}>
                    <PlacementChoices
                      value={settings.canvasControlsPlacement}
                      locale={locale}
                      onChange={(canvasControlsPlacement) => void onChange({ canvasControlsPlacement })}
                    />
                  </SettingGroup>
                  <SettingGroup
                    label={t(locale, "attentionQueue")}
                    description={t(locale, "attentionQueueDescription")}
                  >
                    <Segmented
                      value={settings.attentionQueueVisible ? "on" : "off"}
                      options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                      onChange={(value) => void onChange({ attentionQueueVisible: value === "on" })}
                    />
                  </SettingGroup>
                  {settings.attentionQueueVisible && (
                    <SettingGroup layout="stacked" label={t(locale, "attentionQueuePlacement")}>
                      <PlacementChoices
                        value={settings.attentionQueuePlacement}
                        locale={locale}
                        onChange={(attentionQueuePlacement) => void onChange({ attentionQueuePlacement })}
                      />
                    </SettingGroup>
                  )}
                  <SettingGroup label={t(locale, "agentChatHistory")} description={t(locale, "agentChatHistoryDescription")}>
                    <Segmented
                      value={settings.agentChatHistoryVisible ? "on" : "off"}
                      options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                      onChange={(value) => void onChange({ agentChatHistoryVisible: value === "on" })}
                    />
                  </SettingGroup>
                  <SettingGroup label={t(locale, "agentChatHistoryPlacement")} layout="stacked">
                    <PlacementChoices value={settings.agentChatHistoryPlacement} locale={locale}
                      onChange={(agentChatHistoryPlacement) => void onChange({ agentChatHistoryPlacement })} />
                  </SettingGroup>
                  <SettingGroup label={t(locale, "agentChatHistoryExpandMode")}>
                    <Segmented value={settings.agentChatHistoryExpandMode}
                      options={[["click", t(locale, "agentChatHistoryExpandClick")], ["hover", t(locale, "agentChatHistoryExpandHover")]]}
                      onChange={(agentChatHistoryExpandMode: AppSettings["agentChatHistoryExpandMode"]) => void onChange({ agentChatHistoryExpandMode })} />
                  </SettingGroup>
                  {settings.agentChatHistoryVisible && (
                    <>
                      <SettingGroup label={t(locale, "agentChatHistorySearchAgents")} layout="stacked">
                        <Segmented value={settings.agentChatHistorySearchAgents}
                          options={[["current", t(locale, "agentChatHistorySearchCurrentAgent")], ["all", t(locale, "agentChatHistorySearchAllAgents")]]}
                          onChange={(agentChatHistorySearchAgents: AppSettings["agentChatHistorySearchAgents"]) => void onChange({ agentChatHistorySearchAgents })} />
                      </SettingGroup>
                      <SettingGroup label={t(locale, "agentChatHistorySearchSessions")} layout="stacked">
                        <Segmented value={settings.agentChatHistorySearchSessions}
                          options={[["filtered", t(locale, "agentChatHistorySearchFiltered")], ["all", t(locale, "agentChatHistoryActivityAll")]]}
                          onChange={(agentChatHistorySearchSessions: AppSettings["agentChatHistorySearchSessions"]) => void onChange({ agentChatHistorySearchSessions })} />
                      </SettingGroup>
                    </>
                  )}
                    </>
                  )}
                </>
              )}

              {(!expertMode || appearanceTab === "home") && (
                <>
                  <SettingGroup label={t(locale, "homeColors")} description={t(locale, "homeColorsDescription")}>
                    <SwatchChoices
                      value={appearance.homeAccentPreset}
                      options={[
                        ["classic", t(locale, "homePresetClassic"), CLASSIC_HOME_PREVIEW],
                        ["warm", t(locale, "homePresetWarm"), ["#D99872", "#F1D4A8", "#A9CAD6", "#D99AA6"]],
                        ["cool", t(locale, "homePresetCool"), ["#8AB7C5", "#C4DCE2", "#A9B9E3", "#C3A9D9"]],
                        ["mono", t(locale, "homePresetMono"), ["#89919E", "#D8DCE1", "#AAB2BE", "#C3C7CE"]],
                        ["custom", t(locale, "homePresetCustom"), Object.values(appearance.homeAccentColors)]
                      ]}
                      onChange={(value) => void onChange(homeAccentPresetPatch(value as HomeAccentPresetId))}
                    />
                  </SettingGroup>
                  {appearance.homeAccentPreset === "custom" && (
                    <SettingGroup label={t(locale, "homeCustomColors")}>
                      <div className="color-editor">
                        {([
                          ["clock", t(locale, "homeColorClock")],
                          ["launcher", t(locale, "homeColorLauncher")],
                          ["browser", t(locale, "homeColorBrowser")],
                          ["settings", t(locale, "homeColorSettings")],
                          ["media", t(locale, "homeColorMedia")]
                        ] as [keyof HomeAccentColors, string][]).map(([key, label]) => (
                          <ColorField
                            key={key}
                            label={label}
                            value={appearance.homeAccentColors[key]}
                            onChange={(value) => void onChange({
                              homeAccentColors: { ...appearance.homeAccentColors, [key]: value }
                            })}
                          />
                        ))}
                      </div>
                    </SettingGroup>
                  )}
                  {expertMode && (
                    <>
                      <SettingGroup
                        label={t(locale, "sessionRowColors")}
                        description={t(locale, "sessionRowColorsDescription")}
                      >
                        <Segmented
                          value={settings.sessionRowColorMode}
                          options={([
                            ["status", t(locale, "sessionRowColorsByStatus")],
                            ["monochrome", t(locale, "sessionRowColorsMonochrome")]
                          ] as [SessionRowColorMode, string][])}
                          onChange={(value) => void onChange({ sessionRowColorMode: value as SessionRowColorMode })}
                        />
                      </SettingGroup>
                      <HomeClockAppearance settings={settings} onChange={onChange} />
                      <HomeAppearanceSettings
                        settings={settings}
                        plugins={plugins}
                        onToggleHomeWidget={onToggleHomeWidget}
                        onEditHome={onEditHome}
                      />
                    </>
                  )}
                </>
              )}
            </>
          )}

          {section === "agents" && (
            <>
              {(!expertMode || agentsTab === "launch") && (
                <>
                  <SettingGroup layout="stacked" label={t(locale, "agentCliDetection")} description={t(locale, "agentCliDetectionDescription")}>
                    <div className="agent-cli-recheck">
                      <button className="setting-inline-action" type="button" disabled={checkingAgentClis} onClick={() => void recheckAgentClis()}>
                        {t(locale, checkingAgentClis ? "agentCliRechecking" : "agentCliRecheck")}
                      </button>
                      {agentCliError && <span role="alert">{agentCliError}</span>}
                    </div>
                  </SettingGroup>
                  <SettingGroup
                    label={t(locale, "baseProtection")}
                    description={t(locale, "baseProtectionDescription")}
                  >
                    <Segmented
                      value={settings.baseProtectionEnabled ? "on" : "off"}
                      options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                      onChange={(value) => void onChange({ baseProtectionEnabled: value === "on" })}
                    />
                  </SettingGroup>
                  {expertMode && (
                    <SettingGroup label={t(locale, "agentIsolation")} description={t(locale, "agentIsolationDescription")}>
                      <Segmented
                        value={settings.agentIsolation === "on" ? "on" : "off"}
                        options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                        onChange={(value) => void onChange({ agentIsolation: value === "on" ? "on" : "off" })}
                      />
                    </SettingGroup>
                  )}
                  <SettingGroup label={t(locale, "defaultLaunchProfile")} description={t(locale, "defaultLaunchProfileDescription")}>
                    <Segmented
                      value={settings.defaultLaunchProfile ?? "auto"}
                      wrap
                      options={LAUNCH_PROFILES.filter(isDefaultLaunchProfile).map((profile) => [profile, t(locale, PROFILE_LABELS[profile])] as [string, string])}
                      onChange={(value) => void onChange({ defaultLaunchProfile: value as AppSettings["defaultLaunchProfile"] })}
                    />
                  </SettingGroup>
                  {!sharedCanvasGuest && (
                    <SettingGroup layout="stacked" label={t(locale, "agentCliOverrides")}
                      description={t(locale, "agentCliOverridesDescription")} disclosure={agentListDisclosure}>
                      <AgentAccountProfilesSettings settings={settings} availability={agentAvailability} expertMode={expertMode}
                        onChange={onPersist ?? onChange} cliDrafts={cliOverrideDrafts}
                        onEditCli={(provider, value) => {
                          dirtyCliOverrideProvidersRef.current.add(provider);
                          setCliOverrideDrafts(prev => ({ ...prev, [provider]: value }));
                        }}
                        onCommitCli={commitProviderCliOverride} />
                    </SettingGroup>
                  )}
                  <SettingGroup
                    layout="stacked"
                    label={t(locale, "homeZoneAgentsAndLimits")}
                    description={t(locale, "homeZoneAgentsAndLimitsDescription")}
                    disclosure={agentListDisclosure}
                  >
                    <div className="agent-launcher-settings agent-launcher-settings--home-matrix">
                      <div className="agent-launcher-settings__header" aria-hidden="true">
                        <span />
                        <span>{t(locale, "homeLauncherColumn")}</span>
                        <span>{t(locale, "homeLimitsColumn")}</span>
                      </div>
                      {AGENT_PROVIDERS.map((provider) => {
                        const defaultCliAvailable = Boolean(agentAvailability?.[provider]);
                        const launcherAvailable = defaultCliAvailable || settings.containerTargets?.some(target => target.provider === provider) || hasConfiguredAccountCli(settings.agentAccountProfiles, provider, "launcher");
                        const limitsAvailable = defaultCliAvailable || hasConfiguredAccountCli(settings.agentAccountProfiles, provider, "limits");
                        if (!launcherAvailable && !limitsAvailable) return missingAgentRow(provider);
                        const launcherEnabled = homeLauncherProviders.includes(provider);
                        const supportsLimits = limitsAvailable && (LIMIT_PROVIDERS as readonly string[]).includes(provider);
                        const limitProvider = provider as LimitProviderId;
                        const limitsEnabled = supportsLimits && homeLimitProviders.includes(limitProvider);
                        return (
                          <div className="agent-launcher-settings__row agent-launcher-settings__row--home" key={provider}>
                            <span className="agent-launcher-settings__identity">
                              <ProviderIcon provider={provider} size="small" />
                              <strong>{PROVIDERS[provider].label}</strong>
                              {!defaultCliAvailable && (limitsAvailable || hasConfiguredAccountCli(settings.agentAccountProfiles, provider, "launcher")) && <small>{t(locale, "accountProfileConfiguredCli")}</small>}
                            </span>
                            <SlToggleSwitch
                              checked={launcherEnabled}
                              disabled={!launcherAvailable}
                              ariaLabel={`${PROVIDERS[provider].label} — ${t(locale, "homeLauncherColumn")}`}
                              title={launcherEnabled ? t(locale, "on") : t(locale, "off")}
                              onChange={(next) => void onChange({
                                homeLauncherProviders: setHomeLauncherProviderEnabled(
                                  rawSettings.homeLauncherProviders,
                                  provider,
                                  next
                                ),
                                canvasLauncherItems: setCanvasLauncherItemEnabled(
                                  rawSettings.canvasLauncherItems,
                                  provider,
                                  next
                                )
                              })}
                            />
                            {supportsLimits ? (
                              <SlToggleSwitch
                                checked={limitsEnabled}
                                disabled={!limitsAvailable}
                                ariaLabel={`${PROVIDERS[provider].limitsLabel ?? PROVIDERS[provider].label} — ${t(locale, "homeLimitsColumn")}`}
                                title={limitsEnabled ? t(locale, "on") : t(locale, "off")}
                                onChange={(next) => void onChange({
                                  homeLimitProviders: setHomeLimitProviderEnabled(
                                    rawSettings.homeLimitProviders,
                                    limitProvider,
                                    next
                                  )
                                })}
                              />
                            ) : (
                              <span className="agent-launcher-settings__na" aria-hidden="true">—</span>
                            )}
                          </div>
                        );
                      })}
                    </div>
                  </SettingGroup>
                  <SettingGroup
                    layout="stacked"
                    label={t(locale, "quickLauncher")}
                    description={t(locale, "quickLauncherDescription")}
                    disclosure={agentListDisclosure}
                  >
                    <div className="quick-launcher-settings">
                    <Segmented
                      value={settings.radialLauncherEnabled ? "on" : "off"}
                      options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                      onChange={(value) => void onChange({ radialLauncherEnabled: value === "on" })}
                    />
                    <div className="canvas-menu canvas-launcher-settings-menu">
                      <CanvasMenuLabel>
                        {t(locale, "quickLauncherCount").replace("{count}", String(savedRadialCount))}
                        {visibleRadialCount < savedRadialCount && (locale === "ru"
                          ? ` · Видно: ${visibleRadialCount}`
                          : ` · Visible: ${visibleRadialCount}`)}
                      </CanvasMenuLabel>
                      {RADIAL_LAUNCHER_ITEMS.map((item: RadialLauncherItemId) => {
                        if (item !== "terminal" && item !== "note" && item !== "browser" && item !== "settings"
                          && !agentAvailability?.[item] && !hasConfiguredAccountCli(settings.agentAccountProfiles, item, "launcher") && !settings.containerTargets?.some(target => target.provider === item)) {
                          return missingAgentRow(item);
                        }
                        const enabled = settings.radialLauncherItems.includes(item);
                        return (
                          <CanvasMenuRow
                            icon={enabled ? "minus" : "plus"}
                            muted={!enabled}
                            disabled={enabled ? visibleRadialCount <= 1 : savedRadialCount >= 8}
                            aria-pressed={enabled}
                            aria-label={`${t(locale, enabled ? "disable" : "enable")}: ${itemLabel(locale, item)}`}
                            title={`${t(locale, enabled ? "disable" : "enable")}: ${itemLabel(locale, item)}`}
                            key={item}
                            onClick={() => void onChange({
                              radialLauncherItems: setRadialLauncherItemEnabled(
                                rawSettings.radialLauncherItems,
                                item,
                                !enabled
                              )
                            })}
                          >{item === "note" || item === "browser" || item === "settings"
                            ? itemLabel(locale, item)
                            : <span className="canvas-menu__provider"><ProviderIcon provider={item} size="small" />{itemLabel(locale, item)}</span>}</CanvasMenuRow>
                        );
                      })}
                      <CanvasMenuDivider />
                      <CanvasMenuRow
                        icon="home"
                        muted
                        onClick={() => void onChange({ radialLauncherItems: [...DEFAULT_RADIAL_LAUNCHER_ITEMS] })}
                      >{t(locale, "useDefaults")}</CanvasMenuRow>
                    </div>
                    </div>
                  </SettingGroup>
                </>
              )}

              {expertMode && agentsTab === "launchers" && (
                <>
                  <SettingGroup
                    layout="stacked"
                    label={t(locale, "agentDefaultLaunchProfiles")}
                    description={t(locale, "agentDefaultLaunchProfilesDescription")}
                    disclosure={agentListDisclosure}
                  >
                    <div className="agent-launcher-settings">
                      {AGENT_PROVIDERS.map((provider) => {
                        const savedProfile = settings.defaultLaunchProfiles?.[provider];
                        const available = availableProfiles(provider, containmentAvailable)
                          .filter(isDefaultLaunchProfile);
                        const actualProfile = resolveDefaultLaunchProfile(provider, settings, containmentAvailable);
                        const desiredProfile = isDefaultLaunchProfile(savedProfile)
                          ? savedProfile
                          : settings.defaultLaunchProfile;
                        const fallback = !available.includes(desiredProfile);
                        const selected = isDefaultLaunchProfile(savedProfile)
                          ? (available.includes(savedProfile) ? savedProfile : actualProfile)
                          : "inherit";
                        return (
                          <div className="agent-launcher-settings__row" key={provider}>
                            <span className="agent-launcher-settings__identity">
                              <ProviderIcon provider={provider} size="small" />
                              <strong>{PROVIDERS[provider].label}</strong>
                              {fallback && <small>{t(locale, "defaultLaunchProfileFallback").replace("{profile}", t(locale, PROFILE_LABELS[actualProfile]))}</small>}
                            </span>
                            <Segmented
                              value={selected}
                              wrap
                              disabled={defaultProfilesBusy}
                              options={[
                                ["inherit", t(locale, "inheritDefaultLaunchProfile")],
                                ...available.map((profile) => [profile, t(locale, PROFILE_LABELS[profile])] as [string, string])
                              ]}
                              onChange={(value) => changeAgentDefaultProfile(
                                provider,
                                value === "inherit" ? null : value as DefaultLaunchProfile
                              )}
                            />
                          </div>
                        );
                      })}
                    </div>
                  </SettingGroup>
                  {!sharedCanvasGuest && <SettingGroup layout="stacked" label="OpenShell · Podman"
                    description={locale === "ru"
                      ? "Запускайте агентов в существующей песочнице или контейнере. Для восстановления диалогов выберите «Продолжить» в настройках сессий."
                      : "Run agents in an existing sandbox or container. Choose Continue in session settings to restore conversations."}
                    disclosure={agentListDisclosure}>
                    <ContainerTargetSettings settings={settings} onChange={onPersist ?? onChange} />
                  </SettingGroup>}
                  <SettingGroup label={t(locale, "orchestrationMaxDepth")} description={t(locale, "orchestrationMaxDepthDescription")}>
                    <Segmented
                      value={String(settings.orchestrationMaxDepth ?? 2)}
                      options={[["1", "1"], ["2", "2"], ["3", "3"], ["4", "4"]]}
                      onChange={(value) => void onChange({ orchestrationMaxDepth: Number(value) })}
                    />
                  </SettingGroup>
                  <SettingGroup label={t(locale, "orchestrationMaxSubagents")} description={t(locale, "orchestrationMaxSubagentsDescription")}>
                    <Segmented
                      value={String(settings.orchestrationMaxSubagents ?? 8)}
                      options={[...new Set([2, 4, 8, 16, 32, settings.orchestrationMaxSubagents ?? 8])].sort((a, b) => a - b).map((count) => [String(count), String(count)] as [string, string])}
                      onChange={(value) => void onChange({ orchestrationMaxSubagents: Number(value) })}
                    />
                  </SettingGroup>
                  <SettingGroup
                    label={t(locale, "agentControlEnabled")}
                    description={t(locale, "agentControlEnabledDescription")}
                  >
                    <Segmented
                      value={settings.agentControlEnabled ? "on" : "off"}
                      options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                      onChange={(value) => void onChange({ agentControlEnabled: value === "on" })}
                    />
                  </SettingGroup>
                </>
              )}

              {expertMode && agentsTab === "integrations" && (
                <>
                  <AgentHooksSettings
                    settings={settings}
                    plugins={plugins}
                    onChange={onChange}
                    onSetPluginHookEnabled={onSetPluginHookEnabled}
                  />
                  <SettingGroup
                    layout="stacked"
                    label={t(locale, "providerApiKeys")}
                    description={t(locale, "providerApiKeysDescription")}
                    disclosure={agentListDisclosure}
                  >
                    <ProviderSecretsSettings locale={locale} />
                  </SettingGroup>
                  <SettingGroup
                    layout="stacked"
                    label={t(locale, "apiProfiles")}
                    description={t(locale, "apiProfilesDescription")}
                  >
                    <ApiProfilesSettings settings={settings} onChange={onChange} />
                  </SettingGroup>
                </>
              )}
            </>
          )}

          {section === "devices" && (
            <>
              {devicesTab === "canvasLink" && (
                <>
                  <CanvasLinkSettings locale={locale} open={open && devicesTab === "canvasLink"} />
                  <EvenG2Controls key="canvasLinkUsb" locale={locale} mode="usb" open={open && devicesTab === "canvasLink"} />
                </>
              )}
              {devicesTab === "evenG2" && <EvenG2Controls key="evenG2" locale={locale} mode="glasses" open={open && devicesTab === "evenG2"} />}
              {devicesTab === "webCompanion" && <EvenG2Controls key="webCompanion" locale={locale} mode="web" open={open && devicesTab === "webCompanion"} />}
            </>
          )}

          {section === "controls" && (
            <>
              {!expertMode && (
                <SettingGroup label={t(locale, "keyboardPreset")} description={t(locale, "keyboardPresetDescription")}>
                  <Segmented
                    value={settings.keyboardPreset}
                    options={[["macos", "macOS"], ["windows", "Windows"], ["linux", "Linux"], ["custom", t(locale, "keyboardCustom")]]}
                    onChange={(value) => {
                      const keyboardPreset = value as KeyboardPreset;
                      void onChange({ keyboardPreset, ...(keyboardPreset === "custom" ? {} : {
                        shortcuts: keyboardPresetShortcuts(keyboardPreset),
                        canvasWheelOverride: keyboardPreset === "macos" ? "Meta" : "Ctrl",
                        canvasNavigationOverride: "Alt"
                      }) });
                    }}
                  />
                </SettingGroup>
              )}
              {expertMode && (
                <>
                  <SettingGroup label={t(locale, "focusActivation")}>
                    <Segmented
                      value={settings.focusActivation}
                      options={(["off", "single", "double"] as FocusActivation[]).map((value) => [value, t(locale, value)])}
                      onChange={(value) => void onChange({ focusActivation: value as FocusActivation })}
                    />
                  </SettingGroup>
                  <SettingGroup label={t(locale, "hoverFocus")} description={t(locale, "hoverFocusDescription")}>
                    <Segmented
                      value={settings.hoverFocus ? "on" : "off"}
                      options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                      onChange={(value) => void onChange({ hoverFocus: value === "on" })}
                    />
                  </SettingGroup>
                  {settings.hoverFocus && (
                    <SettingGroup label={t(locale, "hoverFocusSpeed")}>
                      <Segmented
                        value={settings.hoverFocusSpeed}
                        options={(["slow", "normal", "fast"] as EdgePanSpeed[]).map((value) => [value, t(locale, value)])}
                        onChange={(value) => void onChange({ hoverFocusSpeed: value as EdgePanSpeed })}
                      />
                    </SettingGroup>
                  )}
                </>
              )}
              <SettingGroup label={t(locale, "snapToGrid")}>
                <Segmented
                  value={settings.snapToGrid ? "on" : "off"}
                  options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                  onChange={(value) => void onChange({ snapToGrid: value === "on" })}
                />
              </SettingGroup>
              {expertMode && (
                <>
                  <SettingGroup
                    label={t(locale, "minimapInteractionMode")}
                    description={t(locale, "minimapInteractionModeDescription")}
                  >
                    <Segmented
                      value={settings.minimapInteractionMode}
                      options={([
                        ["click", t(locale, "minimapInteractionClick")],
                        ["drag", t(locale, "minimapInteractionDrag")]
                      ] as [MinimapInteractionMode, string][])}
                      onChange={(value) => void onChange({
                        minimapInteractionMode: value as MinimapInteractionMode
                      })}
                    />
                  </SettingGroup>
                  <SettingGroup label={t(locale, "edgePan")} description={t(locale, "edgePanDescription")}>
                    <Segmented
                      value={settings.edgePan ? "on" : "off"}
                      options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                      onChange={(value) => void onChange({ edgePan: value === "on" })}
                    />
                  </SettingGroup>
                  {settings.edgePan && (
                    <SettingGroup label={t(locale, "edgePanSpeed")}>
                      <Segmented
                        value={settings.edgePanSpeed}
                        options={(["slow", "normal", "fast"] as EdgePanSpeed[]).map((value) => [value, t(locale, value)])}
                        onChange={(value) => void onChange({ edgePanSpeed: value as EdgePanSpeed })}
                      />
                    </SettingGroup>
                  )}
                </>
              )}
              <SettingGroup label={t(locale, "zoomSensitivity")}>
                <Segmented
                  value={settings.zoomSensitivity}
                  options={(["slow", "normal", "fast"] as ZoomSensitivity[]).map((value) => [value, t(locale, value)])}
                  onChange={(value) => void onChange({ zoomSensitivity: value as ZoomSensitivity })}
                />
              </SettingGroup>
              <SettingGroup
                label={t(locale, "useScrollWheelToZoom")}
                description={t(locale, "useScrollWheelToZoomDescription")}
              >
                <Segmented
                  value={settings.useScrollWheelToZoom ? "on" : "off"}
                  options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                  onChange={(value) => void onChange({ useScrollWheelToZoom: value === "on" })}
                />
              </SettingGroup>
              {expertMode && (
                <>
                  <SettingGroup label={t(locale, "canvasWheelCapture")} description={t(locale, "canvasWheelCaptureDescription")}>
                    <Segmented value={settings.canvasWheelCaptureMode}
                      options={[["off", t(locale, "off")], ["always", t(locale, "on")], ["key", t(locale, "canvasWheelCaptureKey")]]}
                      onChange={(value) => changeCanvasWheelCaptureMode(value as CanvasWheelCaptureMode)} />
                    {settings.canvasWheelCaptureMode === "key" && (
                      <CanvasNavigationShortcutEditor open={open} locale={locale}
                        label={t(locale, "canvasWheelOverride")} binding={settings.canvasWheelOverride}
                        actionShortcuts={Object.values(settings.shortcuts)} allowDisable={false}
                        onCaptureStart={() => { setCapturing(null); setShortcutError(null); }}
                        onChange={(canvasWheelOverride) => onChange({ keyboardPreset: "custom", canvasWheelOverride })} />
                    )}
                    {canvasOverrideBindingsMatch && <p className="shortcut-editor__warning">{t(locale, "canvasOverrideBindingsMatch")}</p>}
                  </SettingGroup>
                  <SettingGroup label={t(locale, "canvasNavigationOverride")} description={t(locale, "canvasNavigationOverrideDescription")}>
                    <CanvasNavigationShortcutEditor open={open} locale={locale}
                      label={t(locale, "canvasNavigationOverride")} binding={settings.canvasNavigationOverride}
                      actionShortcuts={Object.values(settings.shortcuts)} allowDisable
                      onCaptureStart={() => { setCapturing(null); setShortcutError(null); }}
                      onChange={(canvasNavigationOverride) => onChange({ keyboardPreset: "custom", canvasNavigationOverride })} />
                  </SettingGroup>
                </>
              )}
              <SettingGroup label={t(locale, "copyOnSelect")} description={t(locale, "copyOnSelectDescription")}>
                <Segmented
                  value={settings.copyOnSelect ? "on" : "off"}
                  options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                  onChange={(value) => void onChange({ copyOnSelect: value === "on" })}
                />
              </SettingGroup>
              <SettingGroup label={t(locale, "terminalLinkOpenMode")} description={t(locale, "terminalLinkOpenModeDescription")}>
                <Segmented
                  value={settings.terminalLinkOpenMode}
                  options={[
                    ["canvas", "CanvasTTY"],
                    ["external", t(locale, "terminalLinkOpenExternal")],
                    ["ask", t(locale, "terminalLinkOpenAsk")]
                  ]}
                  onChange={(value) => void onChange({ terminalLinkOpenMode: value as TerminalLinkOpenMode })}
                />
              </SettingGroup>
              {expertMode && (
                <>
                  <SettingGroup label={t(locale, "terminalWheelDirection")}>
                    <Segmented
                      value={settings.invertTerminalWheel ? "inverted" : "normal"}
                      options={[["inverted", t(locale, "wheelInverted")], ["normal", t(locale, "wheelNormal")]]}
                      onChange={(value) => void onChange({ invertTerminalWheel: value === "inverted" })}
                    />
                  </SettingGroup>
                  <SettingGroup label={t(locale, "canvasWheelDirection")}>
                    <Segmented
                      value={settings.invertCanvasWheel ? "inverted" : "normal"}
                      options={[["normal", t(locale, "wheelNormal")], ["inverted", t(locale, "wheelInverted")]]}
                      onChange={(value) => void onChange({ invertCanvasWheel: value === "inverted" })}
                    />
                  </SettingGroup>
                </>
              )}
            </>
          )}

          {expertMode && section === "browser" && browserTab === "permissions" && modalActive && (
            <BrowserPermissionSettings
              locale={locale}
              browser={browser}
              permissions={settings.browserSitePermissions}
              onChange={onChange}
            />
          )}

          {section === "browser" && (!expertMode || browserTab === "general") && (
            <>
              <SettingGroup
                label={t(locale, "browserAgentAccess")}
                description={t(locale, "browserAgentAccessDescription")}
              >
                <Segmented
                  value={settings.browserAgentAccess ? "on" : "off"}
                  options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                  onChange={(value) => void onChange({ browserAgentAccess: value === "on" })}
                />
              </SettingGroup>
              <SettingGroup
                label={t(locale, "browserAgentPresence")}
                description={t(locale, "browserAgentPresenceDescription")}
              >
                <Segmented
                  value={settings.browserShowAgentPresence ? "on" : "off"}
                  options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                  onChange={(value) => void onChange({ browserShowAgentPresence: value === "on" })}
                />
              </SettingGroup>
              <SettingGroup
                label={t(locale, "browserRestoreTabs")}
                description={t(locale, "browserRestoreTabsDescription")}
              >
                <Segmented
                  value={settings.browserRestoreTabs ? "on" : "off"}
                  options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                  onChange={(value) => void onChange({ browserRestoreTabs: value === "on" })}
                />
              </SettingGroup>
              {expertMode && (
                <>
                  <SettingGroup
                    label={t(locale, "browserPauseHiddenTabs")}
                    description={t(locale, "browserPauseHiddenTabsDescription")}
                  >
                    <Segmented
                      value={settings.browserPauseHiddenTabs ? "on" : "off"}
                      options={[["on", t(locale, "on")], ["off", t(locale, "off")]]}
                      onChange={(value) => void onChange({ browserPauseHiddenTabs: value === "on" })}
                    />
                  </SettingGroup>
                  <SettingGroup
                    label={t(locale, "browserOverlapSnapshotFps")}
                    description={t(locale, "browserOverlapSnapshotFpsDescription")}
                  >
                    <Segmented
                      value={String(settings.browserOverlapSnapshotFps)}
                      options={BROWSER_OVERLAP_SNAPSHOT_FPS_PRESETS.map((fps) => [String(fps), String(fps)])}
                      wrap
                      onChange={(value) => {
                        const fps = Number(value);
                        if (isBrowserOverlapSnapshotFps(fps)) void onChange({ browserOverlapSnapshotFps: fps });
                      }}
                    />
                  </SettingGroup>
                  <SettingGroup label={t(locale, "browserDownloads")}>
                    <BrowserDownloadList downloads={browser.downloads} locale={locale} />
                  </SettingGroup>
                  <SettingGroup label={t(locale, "browserActivity")}>
                    <BrowserActivityList activity={activity} state={activityState} locale={locale} />
                  </SettingGroup>
                </>
              )}
              <SettingGroup
                label={t(locale, "browserData")}
                description={t(locale, "browserDataDescription")}
              >
                <div className="browser-settings__data-actions">
                  <button
                    className={clearConfirm ? "browser-settings__clear browser-settings__clear--confirm" : "browser-settings__clear"}
                    type="button"
                    disabled={clearingBrowserData}
                    onClick={() => void clearBrowserData()}
                  >
                    {clearingBrowserData
                      ? t(locale, "browserDataClearing")
                      : clearConfirm
                        ? t(locale, "browserDataClearConfirm")
                        : t(locale, "browserDataClear")}
                  </button>
                  {clearConfirm && !clearingBrowserData && (
                    <button className="browser-settings__cancel" type="button" onClick={() => setClearConfirm(false)}>
                      {t(locale, "cancel")}
                    </button>
                  )}
                </div>
                {browserDataMessage && <p className="browser-settings__message" role="status">{browserDataMessage}</p>}
              </SettingGroup>
            </>
          )}

          {section === "plugins" && (
            <>
              <PluginSettingsSection
                open={open}
                settings={settings}
                plugins={plugins}
                onPreviewPlugin={onPreviewPlugin}
                onInstallPlugin={onInstallPlugin}
                onSearchPlugins={onSearchPlugins}
                onShowcasePlugins={onShowcasePlugins}
                onFetchPluginIcons={onFetchPluginIcons}
                onPreviewManifests={onPreviewManifests}
                onOpenBrowser={onOpenBrowser}
                onCheckPluginUpdates={onCheckPluginUpdates}
                onUpdatePlugin={onUpdatePlugin}
                onSetPluginModules={onSetPluginModules}
                onSetPluginEnabled={onSetPluginEnabled}
                onUninstallPlugin={onUninstallPlugin}
                onOpenPluginContribution={onOpenPluginContribution}
              />
              <PluginServicesSettings
                locale={locale}
                plugins={plugins}
                open={open}
                onSetNativeCodeTrusted={onSetPluginNativeCodeTrusted}
                onSetDecisionsMayAllow={onSetPluginDecisionsMayAllow}
              />
            </>
          )}

          {section === "mascots" && (
            <MascotsSettings locale={locale} projects={mascotProjects} onCreate={onCreateMascot} onOpen={onOpenMascot} onRetry={onRetryMascot} onOpenLog={onOpenMascotLog} />
          )}

          {section === "about" && <AboutSettings locale={locale} />}
          </div>
        </div>
      </aside>
    </div>
  );
}

function BrowserPermissionSettings({ locale, browser, permissions, onChange }: {
  locale: LocaleId;
  browser: BrowserSnapshot;
  permissions: BrowserSitePermissions;
  onChange: SettingsPanelProps["onChange"];
}): React.JSX.Element {
  const origins = new Set<string>();
  let activeOrigin = "";
  for (const tab of browser.tabs) {
    if (tab.engine) continue;
    const origin = browserOrigin(tab.url);
    if (!origin) continue;
    origins.add(origin);
    if (tab.id === browser.activeTabId) activeOrigin = origin;
  }
  for (const origin of Object.keys(permissions)) origins.add(origin);

  // Keep the choice stable if a tab navigates while the user is changing a permission.
  const [selected, setSelected] = useState(activeOrigin);
  const [saving, setSaving] = useState(false);
  const origin = origins.has(selected) ? selected : "";
  const grants = permissions[origin] ?? [];
  const toggle = async (permission: BrowserSitePermission, enabled: boolean): Promise<void> => {
    if (!origin || saving) return;
    const next = enabled ? [...grants, permission] : grants.filter((entry) => entry !== permission);
    setSaving(true);
    try {
      await onChange({ browserSitePermissions: { ...permissions, [origin]: next } });
    } finally {
      setSaving(false);
    }
  };

  return (
    <>
      <div className="browser-settings__origin">
        <SettingGroup label={t(locale, "browserSitePermissions")}>
          <SettingSelect
            value={origin}
            ariaLabel={t(locale, "browserPermissionSite")}
            disabled={!origins.size || saving}
            onChange={setSelected}
          >
            {!origin && <option value="">{t(locale, origins.size ? "browserPermissionSite" : "browserPermissionNoSites")}</option>}
            {[...origins].map((site) => <option key={site} value={site}>{site}</option>)}
          </SettingSelect>
        </SettingGroup>
      </div>
      <div className="browser-settings__permissions">
        <p className="setting-group__description">{t(locale, "browserSitePermissionsDescription")}</p>
        {BROWSER_PERMISSION_SETTINGS.map(({ permission, label, description }) => (
          <SettingGroup key={permission} label={t(locale, label)} description={t(locale, description)}>
            <SlToggleSwitch
              ariaLabel={t(locale, label)}
              checked={grants.includes(permission)}
              disabled={!origin || saving}
              onChange={(checked) => void toggle(permission, checked)}
            />
          </SettingGroup>
        ))}
      </div>
    </>
  );
}

function BrowserDownloadList({
  downloads,
  locale
}: {
  downloads: BrowserDownloadSnapshot[];
  locale: LocaleId;
}): React.JSX.Element {
  const recent = [...downloads]
    .sort((left, right) => right.startedAt - left.startedAt)
    .slice(0, 6);
  if (recent.length === 0) return <p className="browser-settings__empty">{t(locale, "browserNoDownloads")}</p>;

  return (
    <div className="browser-settings__list" data-wheel-owner="local">
      {recent.map((download) => {
        const percent = download.totalBytes > 0
          ? Math.min(100, Math.round(download.receivedBytes / download.totalBytes * 100))
          : null;
        return (
          <div className="browser-settings__download" key={download.id}>
            <span className="browser-settings__download-icon"><UiIcon name="download" size={15} /></span>
            <span className="browser-settings__row-copy">
              <strong title={download.fileName}>{download.fileName}</strong>
              <small>{downloadStatusLabel(locale, download.status)}{percent === null ? "" : `, ${percent}%`}</small>
            </span>
            {download.status === "progressing" && percent !== null && (
              <span className="browser-settings__progress" aria-label={`${percent}%`}>
                <span style={{ width: `${percent}%` }} />
              </span>
            )}
          </div>
        );
      })}
    </div>
  );
}

function BrowserActivityList({
  activity,
  state,
  locale
}: {
  activity: BrowserActivityEvent[];
  state: "idle" | "loading" | "ready" | "error";
  locale: LocaleId;
}): React.JSX.Element {
  if (state === "loading" || state === "idle") {
    return <p className="browser-settings__empty">{t(locale, "browserActivityLoading")}</p>;
  }
  if (state === "error") return <p className="browser-settings__empty browser-settings__empty--error">{t(locale, "browserActivityFailed")}</p>;
  const recent = [...activity].sort((left, right) => right.sequence - left.sequence).slice(0, 10);
  if (recent.length === 0) return <p className="browser-settings__empty">{t(locale, "browserNoActivity")}</p>;

  return (
    <div className="browser-settings__list" data-wheel-owner="local">
      {recent.map((event) => {
        const provider = event.provider ?? "unknown";
        return (
          <div className={`browser-settings__activity ${event.ok ? "" : "browser-settings__activity--failed"}`} key={event.sequence}>
            <span
              className="browser-settings__agent-mark"
              style={{ "--agent-color": BROWSER_PROVIDER_COLORS[provider] } as React.CSSProperties}
              aria-hidden="true"
            />
            <span className="browser-settings__row-copy">
              <strong title={event.agentId ?? t(locale, "browserYou")}>{event.agentId ?? t(locale, "browserYou")}</strong>
              <small>{activityOperationLabel(locale, event.operation)}</small>
            </span>
            <time dateTime={new Date(event.timestamp).toISOString()}>
              {new Date(event.timestamp).toLocaleTimeString(locale === "ru" ? "ru-RU" : "en-GB", {
                hour: "2-digit",
                minute: "2-digit"
              })}
            </time>
          </div>
        );
      })}
    </div>
  );
}

function downloadStatusLabel(locale: LocaleId, status: BrowserDownloadSnapshot["status"]): string {
  const keys = {
    pending: "browserDownloadPending",
    progressing: "browserDownloadProgressing",
    completed: "browserDownloadCompleted",
    canceled: "browserDownloadCanceled",
    interrupted: "browserDownloadInterrupted"
  } as const;
  return t(locale, keys[status]);
}

const ACTIVITY_LABELS: Record<LocaleId, Record<BrowserCommandType, string>> = {
  ru: {
    browser_list_tabs: "Просмотрел вкладки",
    browser_new_tab: "Открыл вкладку",
    browser_close_tab: "Закрыл вкладку",
    browser_activate_tab: "Выбрал вкладку",
    browser_navigate: "Перешёл по адресу",
    browser_back: "Вернулся назад",
    browser_forward: "Перешёл вперёд",
    browser_reload: "Обновил страницу",
    browser_observe: "Осмотрел страницу",
    browser_read_page: "Прочитал страницу",
    browser_screenshot: "Сделал снимок",
    browser_click: "Нажал на странице",
    browser_hover: "Навёл курсор",
    browser_type: "Ввёл текст",
    browser_select: "Выбрал значение",
    browser_press: "Нажал клавишу",
    browser_scroll: "Прокрутил страницу",
    browser_drag: "Перетащил элемент",
    browser_wait_for: "Ждал изменения",
    browser_handle_dialog: "Ответил сайту",
    browser_download_wait: "Ждал загрузку",
    browser_upload: "Передал файл",
    browser_get_activity: "Проверил историю"
  },
  en: {
    browser_list_tabs: "Viewed tabs",
    browser_new_tab: "Opened a tab",
    browser_close_tab: "Closed a tab",
    browser_activate_tab: "Selected a tab",
    browser_navigate: "Opened an address",
    browser_back: "Went back",
    browser_forward: "Went forward",
    browser_reload: "Reloaded the page",
    browser_observe: "Inspected the page",
    browser_read_page: "Read the page",
    browser_screenshot: "Took a screenshot",
    browser_click: "Clicked the page",
    browser_hover: "Moved the pointer",
    browser_type: "Entered text",
    browser_select: "Selected a value",
    browser_press: "Pressed a key",
    browser_scroll: "Scrolled the page",
    browser_drag: "Dragged an item",
    browser_wait_for: "Waited for a change",
    browser_handle_dialog: "Answered the site",
    browser_download_wait: "Waited for a download",
    browser_upload: "Uploaded a file",
    browser_get_activity: "Checked activity"
  }
};

function activityOperationLabel(locale: LocaleId, operation: BrowserCommandType): string {
  return ACTIVITY_LABELS[locale][operation];
}

function ShortcutRow({
  label,
  value,
  capturing,
  onStart,
  onKeyDown,
  onPointerDown,
  onReset,
  resetLabel,
  onDisable,
  disableLabel
}: {
  label: string;
  value: string;
  capturing: boolean;
  onStart(): void;
  onKeyDown(event: React.KeyboardEvent<HTMLButtonElement>): void;
  onPointerDown(event: React.PointerEvent<HTMLButtonElement>): void;
  onReset?(): void;
  resetLabel?: string;
  onDisable?(): void;
  disableLabel?: string;
}): React.JSX.Element {
  return (
    <div className="shortcut-editor__row" data-setting-label={label} tabIndex={-1}>
      <span>{label}</span>
      <div className="shortcut-editor__actions">
        <button
          className={capturing ? "shortcut-editor__key shortcut-editor__key--capturing" : "shortcut-editor__key"}
          type="button"
          data-shortcut-capture="true"
          onClick={onStart}
          onPointerDown={(event) => {
            if (capturing) onPointerDown(event);
          }}
          onKeyDown={(event) => {
            if (capturing) onKeyDown(event);
          }}
        >{capturing ? "…" : value}</button>
        {onReset && <button className="shortcut-editor__key shortcut-editor__disable" type="button"
          aria-label={`${resetLabel}: ${label}`} title={resetLabel} onClick={onReset}>
          <UiIcon name="reset" size="1em" />
        </button>}
        {onDisable && <button className="shortcut-editor__key shortcut-editor__disable" type="button"
          aria-label={`${disableLabel}: ${label}`} title={disableLabel} onClick={onDisable}>
          <UiIcon name="close" size="1em" />
        </button>}
      </div>
    </div>
  );
}

function PlacementChoices({
  value,
  locale,
  onChange
}: {
  value: CanvasOverlayPlacement;
  locale: LocaleId;
  onChange(value: CanvasOverlayPlacement): void;
}): React.JSX.Element {
  const options: Array<[CanvasOverlayPlacement, string]> = [
    ["top-left", t(locale, "topLeft")],
    ["top-right", t(locale, "topRight")],
    ["bottom-left", t(locale, "bottomLeft")],
    ["bottom-right", t(locale, "bottomRight")]
  ];
  return (
    <div className="segmented segmented--placement">
      {options.map(([optionValue, label]) => (
        <button
          className={value === optionValue ? "segmented__button segmented__button--active" : "segmented__button"}
          type="button"
          key={optionValue}
          onClick={() => onChange(optionValue)}
        >{label}</button>
      ))}
    </div>
  );
}



const WINDOW_TILES: Record<keyof WindowTransparency, [TranslationKey, UiIconName]> = {
  all: ["windowAll", "sliders-horizontal"],
  terminal: ["appearanceTabTerminals", "terminal"],
  widget: ["windowWidgets", "home"],
  browser: ["browser", "browser"],
  files: ["files", "folder"],
  material: ["windowMaterials", "file-text"],
  note: ["windowNotes", "sticky-note"],
  plugin: ["plugins", "blocks"]
};

function WindowTransparencySettings({ locale, values = {}, onChange }: {
  locale: LocaleId;
  values: WindowTransparency;
  onChange(next: WindowTransparency): Promise<void>;
}): React.JSX.Element {
  const [preview, setPreview] = useState<WindowTransparency | null>(null);
  const pending = useRef<WindowTransparency | null>(null);
  const current = preview ?? values;

  const save = async (next: WindowTransparency): Promise<void> => {
    const saving = pending.current !== null;
    pending.current = next;
    setPreview(next);
    if (saving) return;
    try {
      // The settings store replaces the whole map. Keep changes from every slider during a write.
      while (pending.current) {
        const snapshot: WindowTransparency = pending.current;
        await onChange(snapshot);
        if (pending.current === snapshot) break;
      }
    } finally {
      pending.current = null;
      setPreview(null);
    }
  };

  const change = (type: keyof WindowTransparency, percent: number): void => {
    const next = { ...(pending.current ?? values) };
    const inherited = type === "all" ? 0 : transparencyFor(next, "all");
    if (percent === inherited) delete next[type];
    else next[type] = percent;
    void save(next);
  };

  return (
    <SettingGroup layout="stacked" label={t(locale, "windowTransparency")} description={t(locale, "windowTransparencyDescription")}>
      <div className="window-transparency">
        {(["all", ...CANVAS_WINDOW_TYPES] as const).map(type => {
          const [labelKey, icon] = WINDOW_TILES[type];
          const label = t(locale, labelKey);
          const percent = transparencyFor(current, type);
          const resetLabel = t(locale, type === "all" ? "windowReset" : "windowResetDefault");
          return (
            <div key={type} className="window-transparency__tile" data-window-type={type} role="group" aria-label={label}>
              <div className="window-transparency__header">
                <strong><UiIcon name={icon} size="1.2em" />{label}</strong>
                <button type="button" className="window-transparency__reset" aria-label={`${label} · ${resetLabel}`}
                  disabled={type === "all" ? !Object.keys(current).length : percent === 0}
                  onClick={() => type === "all" ? void save({}) : change(type, 0)}>
                  <UiIcon name="reset" size="1.1em" />{resetLabel}
                </button>
              </div>
              <SettingSlider min={0} max={100} value={percent} output={`${percent}%`}
                ariaLabel={`${t(locale, "windowTransparency")} · ${label}`}
                onChange={value => change(type, value)} />
            </div>
          );
        })}
      </div>
    </SettingGroup>
  );
}

const BACKGROUND_ASSETS = import.meta.glob<string>("../../assets/theme-backgrounds/*.avif", {
  eager: true, query: "?url", import: "default"
});

function CanvasBackgroundChoices({ locale, value, pixelPacks, onChange }: {
  locale: LocaleId;
  value: CanvasBackgroundId;
  pixelPacks: PixelSkinPackSummary[];
  onChange(value: CanvasBackgroundId): void;
}): React.JSX.Element {
  const labelKeys = {
    sakura: "borderSkinSakura", matrix: "borderSkinMatrix", "forest-cabin": "borderSkinForestCabin",
    "gold-black": "borderSkinGoldBlack", cat: "borderSkinCat", "gothic-eclipse": "borderSkinGothicEclipse"
  } as const;
  return <div className="border-skin-choices" role="group" aria-label={locale === "ru" ? "Фоны и живые обои" : "Backgrounds and live wallpapers"}>
    <button type="button" className="pixel-pack-create" aria-pressed={value === "none"} onClick={() => onChange("none")}>
      {locale === "ru" ? "Без картинки — выбранный цвет и узор" : "No image — selected color and pattern"}
    </button>
    {BUNDLED_CANVAS_BACKGROUND_IDS.map((id) => <button key={id} type="button" className="border-skin-choice"
      aria-pressed={value === id} onClick={() => onChange(id)}>
      <span className="border-skin-preview border-skin-preview--pixel canvas-background-preview" aria-hidden="true">
        <img src={BACKGROUND_ASSETS[`../../assets/theme-backgrounds/${id}.avif`]} alt="" loading="lazy" />
      </span>
      <span className="border-skin-choice__label">{t(locale, labelKeys[id])}</span>
    </button>)}
    {pixelPacks.map((pack) => <button key={pack.id} type="button" className="border-skin-choice"
      aria-pressed={value === pack.id} onClick={() => onChange(pack.id)}>
      <span className="border-skin-preview border-skin-preview--pixel canvas-background-preview" aria-hidden="true">
        <PixelSkinPackThumbnail id={pack.id} slot="background" />
      </span>
      <span className="border-skin-choice__label">{pack.name}</span>
    </button>)}
    {isPixelSkinPackId(value) && !pixelPacks.some((pack) => pack.id === value) && <small role="status">
      {locale === "ru" ? "Выбранный пользовательский фон недоступен." : "The selected custom background is unavailable."}
    </small>}
  </div>;
}

function BorderSkinChoices({
  locale,
  value,
  paused,
  terminalAnimationEnabled,
  readOnly,
  pixelPacks,
  onPackCreated,
  onChange
}: {
  locale: LocaleId;
  value: TerminalBorderSkinId;
  paused: boolean;
  terminalAnimationEnabled: boolean;
  readOnly: boolean;
  pixelPacks: PixelSkinPackSummary[];
  onPackCreated(pack: PixelSkinPackSummary): void;
  onChange(value: TerminalBorderSkinId): void;
}): React.JSX.Element {
  const [catalog, setCatalog] = useState<AuthorThemeSummary[]>([]);
  useEffect(() => {
    let active = true;
    void window.canvasTTY.authorThemes.list().then(items => { if (active) setCatalog(items); }).catch(() => {});
    return () => { active = false; };
  }, []);
  const [customSkins, setCustomSkins] = useState<TerminalBorderSkinListItem[]>([]);
  const [customSkinsLoadState, setCustomSkinsLoadState] = useState<"loading" | "ready" | "error">("loading");
  useEffect(() => {
    let active = true;
    let requestRevision = 0;
    const refresh = async (): Promise<void> => {
      const revision = ++requestRevision;
      try {
        const response: unknown = await window.canvasTTY.skins.list();
        if (!Array.isArray(response) || response.some((item) => item && typeof item === "object"
          && (item as Record<string, unknown>).id === "custom:skin-registry"
          && (item as Record<string, unknown>).status === "error")) throw new Error("Skin registry unavailable.");
        const items = normalizeTerminalBorderSkinList(response);
        if (!active || revision !== requestRevision) return;
        setCustomSkins(items);
        setCustomSkinsLoadState("ready");
      } catch {
        if (!active || revision !== requestRevision) return;
        setCustomSkins([]);
        setCustomSkinsLoadState("error");
      }
    };

    let unsubscribe = (): void => undefined;
    try {
      unsubscribe = window.canvasTTY.skins.onChanged(() => void refresh());
    } catch {
      setCustomSkinsLoadState("error");
    }
    void refresh();
    return () => {
      active = false;
      requestRevision += 1;
      unsubscribe();
    };
  }, []);

  const choices: readonly [TerminalBorderSkinId, Parameters<typeof t>[1]][] = [
    ["classic", "borderSkinClassic"],
    ["minimal", "borderSkinMinimal"],
    ["glass", "borderSkinGlass"],
    ["cyber", "borderSkinCyber"],
    ["nord", "borderSkinNord"],
    ["gradient", "borderSkinGradient"],
    ["cybercore", "borderSkinCybercore"],
    ["titanium", "borderSkinTitanium"],
    ["retro", "borderSkinRetro"],
    ["sakura", "borderSkinSakura"],
    ["matrix", "borderSkinMatrix"],
    ["forest-cabin", "borderSkinForestCabin"],
    ["gold-black", "borderSkinGoldBlack"],
    ["cat", "borderSkinCat"],
    ["gothic-eclipse", "borderSkinGothicEclipse"]
  ];
  const selectedCustomSkinId = isCustomTerminalBorderSkinId(value) ? value : null;
  const selectedCustomSkin = customSkins.find((skin) => skin.id === selectedCustomSkinId);
  const previewStyleController = useRef<ReturnType<typeof createTerminalBorderSkinPreviewStyleController> | null>(null);
  useEffect(() => {
    const controller = createTerminalBorderSkinPreviewStyleController(window.canvasTTY.skins, document);
    previewStyleController.current = controller;
    return () => {
      controller.dispose();
      previewStyleController.current = null;
    };
  }, []);
  useEffect(() => {
    const previewIds = customSkins.map((skin) => skin.id);
    if (selectedCustomSkinId && !previewIds.includes(selectedCustomSkinId)) previewIds.push(selectedCustomSkinId);
    previewStyleController.current?.setActive(previewIds);
  }, [customSkins, selectedCustomSkinId]);
  const customSkinStatus = (skin: TerminalBorderSkinListItem): string => skin.status === "ready"
    ? t(locale, "borderSkinReady")
    : t(locale, "borderSkinError");

  return (
    <div className="border-skin-choices" role="group" aria-label={t(locale, "terminalBorderSkin")}>
      {choices.map(([skin, labelKey]) => {
        const pixelTheme = isPixelSkinThemeId(skin) ? skin : null;
        return (
          <button
            key={skin}
            type="button"
            className="border-skin-choice"
            aria-pressed={value === skin}
            onClick={() => onChange(skin)}
          >
            <span className={`border-skin-preview${pixelTheme ? " border-skin-preview--pixel" : ""}`} data-border-skin={skin} aria-hidden="true">
              {pixelTheme
                ? <PixelBorderSkinThumbnail theme={pixelTheme} />
                : <>
                    <span className="border-skin-preview__header"><i /><i /><i /></span>
                    <span className="border-skin-preview__body"><i /><i /></span>
                  </>}
            </span>
            <span className="border-skin-choice__label">{t(locale, labelKey)}</span>
          </button>
        );
      })}
      {customSkins.map((skin) => {
        const label = skin.status === "ready" ? skin.name : (skin.name || skin.id.slice("custom:".length));
        const status = customSkinStatus(skin);
        return (
          <button
            key={skin.id}
            type="button"
            className="border-skin-choice border-skin-choice--custom"
            aria-label={`${label}, ${status}`}
            aria-pressed={value === skin.id}
            disabled={skin.status === "error"}
            onClick={() => skin.status === "ready" && onChange(skin.id)}
          >
            <CustomTerminalBorderSkinPreview skinId={skin.id} selected={value === skin.id} />
            <span className="border-skin-choice__label">{label}</span>
            <small role="status">{skin.status === "ready" ? status : `${status}: ${skin.error}`}</small>
          </button>
        );
      })}
      {pixelPacks.map(pack => {
        const theme = catalog.find(item => item.skin === pack.id);
        return <div className="theme-pack-choice" key={pack.id}>
        <button
          type="button"
          className="border-skin-choice"
          aria-pressed={value === pack.id}
          onClick={() => onChange(pack.id)}
        >
          <span className="border-skin-preview border-skin-preview--pixel" aria-hidden="true">
            <PixelSkinPackThumbnail id={pack.id} />
          </span>
          <span className="border-skin-choice__label">{pack.name}</span>
        </button>
          {theme && <AuthorThemeApply theme={theme} locale={locale} readOnly={readOnly} />}
        </div>;
      })}
      <PixelSkinPackCreator locale={locale} onCreated={(pack) => {
        onPackCreated(pack);
        onChange(pack.id);
      }} />
      {selectedCustomSkinId && !selectedCustomSkin && (
        <button
          type="button"
          className="border-skin-choice border-skin-choice--custom"
          aria-label={`${selectedCustomSkinId}, ${t(locale, "borderSkinUnavailable")}`}
          aria-pressed="true"
          disabled
        >
          <CustomTerminalBorderSkinPreview skinId={selectedCustomSkinId} selected />
          <span className="border-skin-choice__label">{selectedCustomSkinId.slice("custom:".length)}</span>
          <small role="status">
            {customSkinsLoadState === "loading"
              ? t(locale, "borderSkinLoading")
              : customSkinsLoadState === "error"
                ? t(locale, "borderSkinListError")
                : t(locale, "borderSkinUnavailable")}
          </small>
        </button>
      )}
      {(isPixelSkinThemeId(value) || isPixelSkinPackId(value)) && (
        <AuthorThemePreview key={value} skin={value} locale={locale} paused={paused} readOnly={readOnly}>
          <PixelBorderSkinPreview
            locale={locale} theme={value} paused={paused || !terminalAnimationEnabled}
            apertures={pixelPacks.find(pack => pack.id === value)?.apertures} />
        </AuthorThemePreview>
      )}
    </div>
  );
}

const themePosters = import.meta.glob<string>("./theme-posters/*.png", { eager: true, import: "default", query: "?url" });

function PixelSkinPackThumbnail({ id, slot = "detailed_idle" }: { id: PixelTerminalBorderSkinId; slot?: PixelSkinSlot }): React.JSX.Element {
  const poster = themePosters[`./theme-posters/${id.slice(6)}-${slot}.png`];
  if (poster) return <img src={poster} loading="lazy" alt="" />;
  return <CustomPackThumbnail id={id} slot={slot} />;
}

function CustomPackThumbnail({ id, slot }: { id: PixelTerminalBorderSkinId; slot: PixelSkinSlot }) {
  const [url, setUrl] = useState<string | null>(null);
  const [media, setMedia] = useState<SkinMediaInfo | null>(null);
  useEffect(() => {
    let active = true;
    let objectUrl: string | null = null;
    setUrl(null);
    void window.canvasTTY.pixelSkins.readAsset(id, slot).then((bytes) => {
      if (!active || !bytes) return;
      const info = inspectSkinMedia(new Uint8Array(bytes));
      setMedia(info);
      objectUrl = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: SKIN_MEDIA_MIME[info.format] }));
      setUrl(objectUrl);
    }).catch(() => { if (active) setUrl(null); });
    return () => {
      active = false;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [id, slot]);
  return url && media ? <SkinMediaView key={url} src={url} media={media} className="skin-media-preview" paused /> : <span className="border-skin-preview__fallback" />;
}

function PixelBorderSkinThumbnail({ theme }: { theme: PixelSkinThemeId }): React.JSX.Element {
  const filename = pixelSkinAssetFilename(theme, "detailed", "idle");
  const url = filename ? PILOT_SKIN_ASSETS[filename] : undefined;
  return url
    ? <img src={url} alt="" loading="lazy" />
    : <span className="border-skin-preview__fallback"><i /><i /></span>;
}

function PixelBorderSkinPreview({
  locale,
  theme,
  apertures,
  paused,
}: {
  locale: LocaleId;
  theme: PixelSkinThemeId | PixelTerminalBorderSkinId;
  apertures?: PixelSkinPackSummary["apertures"];
  paused: boolean;
}): React.JSX.Element {
  const previewRef = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  const [detail, setDetail] = useState<Exclude<SkinDetailLevel, "overview">>("detailed");
  const [status, setStatus] = useState<Extract<SessionStatus, "idle" | "working" | "done">>("idle");
  const isRussian = locale === "ru";
  const details: readonly [Exclude<SkinDetailLevel, "overview">, string, string][] = [
    ["minimal", isRussian ? "Минимал" : "Minimal", isRussian ? "Минимал" : "Minimal"],
    ["detailed", isRussian ? "Детальная" : "Detailed", isRussian ? "Детальная" : "Detailed"],
    ["master", "Master", isRussian ? "Master — оформление оркестратора" : "Master — orchestrator appearance"]
  ];
  const states: readonly [Extract<SessionStatus, "idle" | "working" | "done">, string, string][] = [
    ["idle", isRussian ? "Ожидание" : "Idle", isRussian ? "Ожидание" : "Idle"],
    ["working", isRussian ? "Работа" : "Working", isRussian ? "Работа" : "Working"],
    ["done", isRussian ? "Готово" : "Done", isRussian ? "Готово" : "Done"]
  ];

  useLayoutEffect(() => {
    const element = previewRef.current;
    if (!element) return;
    const measure = (): void => {
      const bounds = element.getBoundingClientRect();
      setSize({ width: Math.round(bounds.width), height: Math.round(bounds.height) });
    };
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    measure();
    return () => observer.disconnect();
  }, []);

  return (
    <div className="pixel-skin-preview-tools">
      <div className="pixel-skin-preview-tools__heading">
        <strong>{isRussian ? "Режим предпросмотра" : "Preview mode"}</strong>
        <p>{isRussian ? "Переключатели ниже меняют только пример. Детализация рабочих окон задаётся в настройке «Детализация терминалов»." : "The controls below change only this example. Set live window detail in “Terminal detail”."}</p>
        <p>{isRussian ? "Minimal — простая рамка, Detailed — детальная, Master — вариант для оформления оркестратора." : "Minimal is a simple border, Detailed adds decoration, and Master is the variant for an orchestrator window."}</p>
      </div>
      <div className="pixel-skin-preview-tools__groups">
        <div className="pixel-skin-preview-tools__group" role="group" aria-label={isRussian ? "Детализация рамки" : "Border detail"}>
          {details.map(([value, label, accessibleLabel]) => (
            <button
              key={value}
              type="button"
              aria-label={accessibleLabel}
              aria-pressed={detail === value}
              className={detail === value ? "pixel-skin-preview-tools__button pixel-skin-preview-tools__button--active" : "pixel-skin-preview-tools__button"}
              onClick={() => setDetail(value)}
            >{label}</button>
          ))}
        </div>
        <div className="pixel-skin-preview-tools__group" role="group" aria-label={isRussian ? "Состояние предпросмотра" : "Preview state"}>
          {states.map(([value, label, accessibleLabel]) => (
            <button
              key={value}
              type="button"
              aria-label={accessibleLabel}
              aria-pressed={status === value}
              className={status === value ? "pixel-skin-preview-tools__button pixel-skin-preview-tools__button--active" : "pixel-skin-preview-tools__button"}
              onClick={() => setStatus(value)}
            >{label}</button>
          ))}
        </div>
      </div>
      <div
        ref={previewRef}
        className="pixel-skin-preview-stage"
        data-border-skin={theme}
        data-detail={detail}
        data-preview-state={status}
        aria-label={`${theme}, ${details.find(([value]) => value === detail)?.[2]}, ${states.find(([value]) => value === status)?.[2]}`}
      >
        <div className="pixel-skin-preview-stage__screen" aria-hidden="true">
          <span>user@canvas:~$</span><i />
          {status === "working" && <span className="pixel-skin-preview-stage__activity">&gt; {isRussian ? "Работает…" : "Working…"}</span>}
        </div>
        {size.width > 0 && size.height > 0 && (
          <Canvas2DSkinView
            theme={theme}
            status={status}
            width={size.width}
            height={size.height}
            detail={detail}
            paused={paused}
            surfaceBounds={pixelSkinSurfaceBounds(theme, detail, size.width, size.height, 26, apertures?.[detail])}
          />
        )}
      </div>
    </div>
  );
}

function CustomTerminalBorderSkinPreview({
  skinId,
  selected = false
}: {
  skinId: CustomTerminalBorderSkinId;
  selected?: boolean;
}): React.JSX.Element {
  return (
    <span
      className={`border-skin-preview border-skin-preview--custom${selected ? " border-skin-preview--selected" : ""}`}
      data-border-skin="classic"
      data-custom-border-skin={skinId}
      aria-hidden="true"
    >
      <span className="border-skin-preview__header">
        <span className="border-skin-preview__controls"><i /><i /><i /></span>
        <span className="border-skin-preview__actions" style={{ marginLeft: "auto", display: "flex", alignItems: "center", gap: ".2em" }}>
          <i className="border-skin-preview__action" />
          <i className="border-skin-preview__action" />
        </span>
      </span>
      <span className="border-skin-preview__body border-skin-preview__surface"><i /><i /><i /></span>
    </span>
  );
}

function AppSkinChoices({
  locale,
  value,
  onChange
}: {
  locale: LocaleId;
  value: AppSkinId;
  onChange(value: AppSkinId): void;
}): React.JSX.Element {
  const choices: readonly [AppSkinId, Parameters<typeof t>[1]][] = [
    ["classic", "appSkinClassic"],
    ["atelier", "appSkinAtelier"],
    ["signal", "appSkinSignal"],
    ["greenhouse", "appSkinGreenhouse"],
    ["midnight", "appSkinMidnight"]
  ];

  return (
    <div className="app-skin-choices">
      {choices.map(([skin, labelKey]) => (
        <button
          key={skin}
          type="button"
          className="app-skin-choice"
          aria-pressed={value === skin}
          onClick={() => onChange(skin)}
        >
          <span className="app-skin-preview" data-preview-skin={skin} aria-hidden="true">
            <span className="app-skin-preview__chrome"><i className="app-skin-preview__dot" /></span>
            <span className="app-skin-preview__body">
              <i className="app-skin-preview__sidebar" />
              <span className="app-skin-preview__content">
                <i className="app-skin-preview__line app-skin-preview__line--accent" />
                <i className="app-skin-preview__line" />
              </span>
            </span>
          </span>
          <span className="app-skin-choice__label">{t(locale, labelKey)}</span>
        </button>
      ))}
    </div>
  );
}

function SwatchChoices({
  value,
  options,
  columns = 5,
  onChange
}: {
  value: string;
  options: [string, string, string[]][];
  columns?: 4 | 5;
  onChange(value: string): void;
}): React.JSX.Element {
  return (
    <div className={`swatch-choices ${columns === 4 ? "swatch-choices--four" : ""}`}>
      {options.map(([optionValue, label, colors]) => (
        <button
          className={value === optionValue ? "swatch-choice swatch-choice--active" : "swatch-choice"}
          type="button"
          key={optionValue}
          aria-pressed={value === optionValue}
          onClick={() => onChange(optionValue)}
        >
          <span className="swatch-choice__preview" aria-hidden="true">
            {colors.map((color, index) => (
              <i key={`${color}-${index}`} style={{ background: color }} />
            ))}
          </span>
          <span>{label}</span>
        </button>
      ))}
    </div>
  );
}

function ColorField({
  label,
  value,
  onChange
}: {
  label: string;
  value: string;
  onChange(value: string): void;
}): React.JSX.Element {
  const [draft, setDraft] = useState(value);

  useEffect(() => setDraft(value), [value]);

  const commit = (): void => {
    if (/^#[0-9A-F]{6}$/i.test(draft)) {
      onChange(draft.toUpperCase());
      return;
    }
    setDraft(value);
  };

  return (
    <label className="color-field">
      <span className="color-field__label">{label}</span>
      <span className="color-field__controls">
        <span className="color-field__swatch" style={{ background: value }}>
          <input
            type="color"
            value={value}
            aria-label={label}
            onChange={(event) => onChange(event.currentTarget.value.toUpperCase())}
          />
        </span>
        <input
          className="color-field__hex"
          type="text"
          value={draft}
          maxLength={7}
          spellCheck={false}
          aria-label={`${label} HEX`}
          onChange={(event) => setDraft(event.currentTarget.value)}
          onBlur={commit}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              commit();
              event.currentTarget.blur();
            } else if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              setDraft(value);
              event.currentTarget.blur();
            }
          }}
        />
      </span>
    </label>
  );
}

export { SettingGroup, Segmented } from "./SettingsControls";
