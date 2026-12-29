import type { SettingsDestination } from "./features/settings/settingsNavigation";
import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type {
  GitRiskReport,
  AgentProviderId,
  AgentChatHistoryItem,
  AgentCliAvailability,
  AppSettings,
  BrowserCanvasState,
  BrowserSnapshot,
  CameraState,
  CanvasRegion,
  FileCard,
  FileRootDescriptor,
  GithubPluginSearchResult,
  HermesProfileSummary,
  HomeAccentColors,
  HomeGridSize,
  HomeWidgetPlacement,
  InstalledPlugin,
  MascotProjectSummary,
  LaunchProfileId,
  MaterialsAddResult,
  LaunchRole,
  MaterialRemark,
  PluginLaunchValues,
  SessionEnvironmentChoice,
  LimitsSnapshot,
  Point,
  PluginContribution,
  PluginGridSize,
  PluginInstallPreview,
  PluginManifest,
  PluginUpdateStatus,
  ProviderId,
  RemarkDraft,
  RemarkPatch,
  RemarkResult,
  SessionBounds,
  SessionSnapshot,
  StickyNote,
  UpdateStatus,
  WindowState
} from "../../shared/contracts";
import {
  DEFAULT_BROWSER_OVERLAP_SNAPSHOT_FPS,
  DEFAULT_HOME_ACCENT_COLORS,
  DEFAULT_HOME_GRID_SIZE,
  DEFAULT_HOME_LAYOUT,
  DEFAULT_CANVAS_LAUNCHER_ITEMS,
  DEFAULT_RADIAL_LAUNCHER_ITEMS,
  DEFAULT_UI_SCALE,
  keyboardPresetShortcuts
} from "../../shared/contracts";
import { normalizeExternalUrl } from "../../shared/externalUrl";
import { filterUnavailableProviders } from "../../shared/providerSelections";
import { CANVAS_WINDOW_TYPES, transparencyFor } from "../../shared/windowTransparency";
import { containerChoice, isContainerEnvironment } from "../../shared/containerTargets";
import type { TerminalBackgroundId } from "../../shared/terminalBackground";
import type { TerminalBackgroundAppearance } from "../../shared/terminalBackgroundAppearance";
import {
  createTerminalBorderSkinStyleController,
  type TerminalBorderSkinStyleController
} from "./lib/skinStyles";
import { TitleBar } from "./components/TitleBar";
import { openHudDialog } from "./features/workspace/browserHudFocus";
import { UiIcon } from "./components/UiIcon";
import { Toast } from "./components/Toast";
import { pluginServiceNoticeKind, pluginServiceNoticeSection, pluginServiceNoticeText } from "../../shared/pluginServiceNotice.ts";
import { environmentOptions } from "./features/launcher/LaunchOptionsSection";
import { UpdateNotice } from "./components/UpdateNotice";
import { resolveAppearanceSettings, resolveDisplaySettings } from "./features/settings/appearanceSettings";
import { persistSettingsUpdate } from "./features/settings/persistSettings";
import { PluginBrowserOpenQueue } from "./features/plugins/PluginBrowserOpenQueue";
import {
  EMPTY_FILE_CARD_RUNTIME,
  type FileCardRuntimeState
} from "./features/files/fileCardRuntime";
import { fileCardToRootReference, isFileRootUsable, registerSharedFolderForFileCard } from "./features/files/fileCardRestore";
import { matchQuickOpen } from "./features/files/fileTree";
import { GitRiskNotice } from "./features/terminal/GitRiskNotice";
import { UsageHistoryPanel } from "./features/usage/UsageHistoryPanel";
import { WorkspaceCanvas } from "./features/workspace/WorkspaceCanvas";
import { canvasTitlebarHeight } from "../../shared/browserCanvasHud";
import type { BrowserHudCoverage, WorkspaceBrowserHud } from "./features/workspace/BrowserCanvasHud";
import { CanvasHudPanel } from "./features/workspace/CanvasHudPanel";
import { bindHudInputWindows } from "./features/workspace/browserHudInputWindows";
import { createCameraStore } from "./features/workspace/cameraStore";
import { boundsEqual } from "./features/workspace/canvasStacking";
import { isPixelSkinThemeId } from "./features/skins/skinCatalog";
import { isPixelSkinPackId } from "./features/skins/SkinAssets";
import { expandedPixelSkinCardBounds, PIXEL_SKIN_CARD_SIZE } from "./features/skins/pixelSkinCardGeometry";
import type { LimitsLoadState } from "./features/home/homeModel";
import { markBootOnce } from "./lib/bootMarks";
import { afterNextPaint, loadCriticalSnapshot } from "./lib/bootSequence";
import { t } from "./lib/i18n";
import { AGENT_PROVIDERS, LIMIT_PROVIDERS, hasConfiguredAccountCli } from "./lib/providers";
import { updateNoticeForStatus, updateNoticeKey, type UpdateNoticeAction } from "./lib/updateNotice";
import {
  mergeSessionSnapshots,
  upsertSession,
  upsertSnapshot
} from "./lib/sessionReconciliation";
import {
  handleMacNativeSelectAll,
  isRenameInputTarget,
  isShortcutCaptureTarget,
  matchesPointerShortcut,
  matchesShortcut,
  shouldKeepNativeKeyboardInput,
  trackTerminalEditFocus
} from "./lib/shortcuts";
import { homeGridPixelSize, homeLayoutFitsGrid, placeHomeWidget } from "./features/home/homeLayout";
import { boundsInsideRegion, fitSessionInRegion, type SessionLaunchPoint, translateBounds } from "./features/workspace/canvasRegions";
import { DEFAULT_SESSION_SIZE, findNearHomeSessionPosition } from "./features/workspace/sessionPlacement";
import { useMaterials } from "./features/materials/useMaterials";
const HandoffDialog = lazy(() =>
  import("./features/materials/HandoffDialog").then((module) => ({ default: module.HandoffDialog })));
import {
  addResultNeedsNotice,
  materialFailureKey,
  materialRejectionKey,
  type MaterialCommand
} from "./features/materials/materialCardModel";
import { remarkNeedsWork } from "./features/materials/materialRemarksModel";

import { duoWorkspace, duoTerminalTransport, duoSession, useDuoWorkspace } from "./features/duo/duoWorkspaceRuntime";

const BrowserCanvasHud = lazy(() => import("./features/workspace/BrowserCanvasHud"));
const DuoCanvasSurface = lazy(() => import("./features/duo/DuoCanvasSurface"));
const CanvasDuo = lazy(() => import("./features/duo/CanvasDuo"));

interface HomeEditDraft {
  homeGridSize: HomeGridSize;
  homeLayout: HomeWidgetPlacement[];
}

// Settings and the modal dialogs are not needed for the first paint of the canvas, so their code
// (and everything they alone pull in, like the plugin browser and shortcut editors) is split into
// separate chunks instead of shipping in the app's single startup bundle.
const AgentLaunchDialog = lazy(() =>
  import("./features/launcher/AgentLaunchDialog").then((module) => ({ default: module.AgentLaunchDialog })));
const ContainerLauncher = lazy(() => import("./features/launcher/ContainerLauncher"));
const TerminalLinkDialog = lazy(() =>
  import("./features/terminal/TerminalLinkDialog").then((module) => ({ default: module.TerminalLinkDialog })));
const SettingsPanel = lazy(() =>
  import("./features/settings/SettingsPanel").then((module) => ({ default: module.SettingsPanel })));
const OnboardingWizard = lazy(() =>
  import("./features/onboarding/OnboardingWizard").then((module) => ({ default: module.OnboardingWizard })));
const ShortcutReference = lazy(() =>
  import("./components/ShortcutReference").then((module) => ({ default: module.ShortcutReference })));

const FALLBACK_SETTINGS: AppSettings = {
  locale: "ru",
  lastHermesProfile: "default",
  sessionRestoreMode: "off",
  persistCanvasRegions: true,
  persistStickyNotes: true,
  persistMaterials: true,
  palette: "sage",
  homeAccentPreset: "classic",
  homeAccentColors: { ...DEFAULT_HOME_ACCENT_COLORS },
  sessionRowColorMode: "status",
  homeLauncherProviders: [...AGENT_PROVIDERS],
  apiProfiles: [],
  homeLimitProviders: [...LIMIT_PROVIDERS],
  canvasLauncherItems: [...DEFAULT_CANVAS_LAUNCHER_ITEMS],
  radialLauncherItems: [...DEFAULT_RADIAL_LAUNCHER_ITEMS],
  radialLauncherEnabled: false,
  agentLifecycleHooksEnabled: true,
  claudeCodeMcpEnabled: false,
  grokAcpEnabled: false,
  kimiAcpEnabled: false,
  baseProtectionEnabled: false,
  confirmCloseWindow: true,
  expertSettingsEnabled: false,
  onboardingCompleted: true,
  openAniOsEnabled: true,
  systemWindowPosition: "center",
  terminalPadding: "comfortable",
  terminalPaddingPx: 16,
  uiScale: DEFAULT_UI_SCALE,
  uiFont: "",
  monoFont: "",
  canvasColor: "sage",
  windowTransparency: {},
  canvasBackground: "none",
    canvasBackgroundPaused: false,
    canvasBackgroundFit: "cover",
  pattern: "dots",
  terminalBorderSkin: "classic",
  terminalBackground: "none",
  terminalBackgroundBrightness: 45,
  terminalBackgroundContrast: 100,
  terminalBackgroundSaturation: 100,
  terminalBackgroundPaused: false,
  terminalBackgroundSpeed: 1,
  terminalBackgroundScale: 100,
  terminalBackgroundOffsetX: 0,
  terminalBackgroundOffsetY: 0,
  terminalBackgroundReadability: true,
  terminalBackgroundReadabilityStrength: 86,
  terminalBackgroundPauseOnOutput: false,
  terminalBackgroundFocusDimming: false,
  terminalBackgroundSynchronized: false,
  terminalBackgroundPauseInactive: false,
  terminalBackgroundOverrides: {},
  terminalBackgroundPresets: [],
  terminalBackgroundFavorites: [],
  terminalBackgroundDeleted: [],
  terminalSkinDetail: "detailed",
  terminalSkinAnimationEnabled: true,
  appSkin: "classic",
  snapToGrid: true,
  copyOnSelect: false,
  terminalEngine: "ghostty",
  terminalLinkOpenMode: "ask",
  invertTerminalWheel: false,
  invertCanvasWheel: false,
  edgePan: false,
  edgePanSpeed: "normal",
  zoomSensitivity: "normal",
  useScrollWheelToZoom: false,
  canvasWheelCaptureMode: "key",
  canvasWheelOverride: window.canvasTTY.window.isMacOS ? "Meta" : "Ctrl",
  canvasNavigationOverride: "Alt",
  focusActivation: "off",
  hoverFocus: false,
  hoverFocusSpeed: "normal",
  showShortcutHints: true,
  minimapPlacement: "top-right",
  minimapInteractionMode: "click",
  shortcutHintsPlacement: "bottom-right",
  canvasControlsPlacement: "bottom-left",
  keyboardPreset: window.canvasTTY.window.isMacOS ? "macos" : window.canvasTTY.window.platform === "win32" ? "windows" : "linux",
  shortcuts: keyboardPresetShortcuts(window.canvasTTY.window.isMacOS ? "macos" : window.canvasTTY.window.platform === "win32" ? "windows" : "linux"),
  homeAvatarWallpaper: null, mediaPath: null,
  mediaFit: "cover",
  lastDirectory: "/",
  projectHistory: [],
  acknowledgedDangerousProfiles: [],
  homeGridSize: { ...DEFAULT_HOME_GRID_SIZE },
  homeLayout: structuredClone(DEFAULT_HOME_LAYOUT),
  homeClockDesign: "new",
  canvasRegions: [],
  stickyNotes: [],
  pluginCanvas: [],
  fileCards: [],
  browserCanvas: null,
  browserSitePermissions: {},
  browserAgentAccess: true,
  browserShowAgentPresence: true,
  browserRestoreTabs: true,
  browserPauseHiddenTabs: true,
  browserOverlapSnapshotFps: DEFAULT_BROWSER_OVERLAP_SNAPSHOT_FPS,
  attentionNotifications: true,
  attentionQueueVisible: true,
  attentionQueuePlacement: "bottom-right",
  agentChatHistoryVisible: false,
  agentChatHistoryPlacement: "top-left",
  agentChatHistoryExpandMode: "click",
  agentChatHistorySearchAgents: "current",
  agentChatHistorySearchSessions: "filtered",
  agentControlEnabled: false,
  agentIsolation: "off",
  orchestrationMaxDepth: 2,
  orchestrationMaxSubagents: 8,
  defaultLaunchProfile: "auto",
  defaultLaunchProfiles: {},
  agentAccountProfiles: [],
  providerCliOverrides: {},
  containerTargets: []
};

const EMPTY_BROWSER_SNAPSHOT: BrowserSnapshot = {
  tabs: [],
  activeTabId: null,
  visible: false,
  agents: [],
  downloads: [],
  pendingDialog: null
};

const DEFAULT_FOCUS_ZOOM = 0.92;
const PLUGIN_CANVAS_FOCUS_ZOOM = 1;
const FILE_CARD_FOCUS_ZOOM = 1;

const HOME_MEDIA_RETRY_DELAYS_MS = [900, 2200, 4500] as const;

function startHomeMediaRead(
  path: string,
  read: (path: string) => Promise<string | null>,
  isCurrent: () => boolean,
  setMediaData: (data: string | null) => void,
  retryOnFailure = false
): () => void {
  let active = true;
  let attempt = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const run = (): void => {
    void read(path).then((data) => {
      if (!active || !isCurrent()) return;
      if (data || !retryOnFailure || attempt >= HOME_MEDIA_RETRY_DELAYS_MS.length) {
        setMediaData(data);
        return;
      }
      timer = setTimeout(run, HOME_MEDIA_RETRY_DELAYS_MS[attempt++]);
    }).catch(() => {
      if (!active || !isCurrent() || !retryOnFailure || attempt >= HOME_MEDIA_RETRY_DELAYS_MS.length) return;
      timer = setTimeout(run, HOME_MEDIA_RETRY_DELAYS_MS[attempt++]);
    });
  };
  run();
  return () => {
    active = false;
    if (timer) clearTimeout(timer);
  };
}

function consumeProvidedHomeMediaPath(
  path: string,
  providedPathRef: { current: { path: string } | null }
): boolean {
  const provided = providedPathRef.current;
  if (!provided) return false;
  providedPathRef.current = null;
  return provided.path === path;
}

function TerminalBorderSkinStyleHost({ skinId }: { skinId: AppSettings["terminalBorderSkin"] }): null {
  const controllerRef = useRef<TerminalBorderSkinStyleController | null>(null);
  const activeSkinIdRef = useRef(skinId);
  activeSkinIdRef.current = skinId;

  useEffect(() => {
    const controller = createTerminalBorderSkinStyleController(window.canvasTTY.skins, document);
    controllerRef.current = controller;
    controller.setActive(activeSkinIdRef.current);
    return () => {
      controller.dispose();
      if (controllerRef.current === controller) controllerRef.current = null;
    };
  }, []);

  useEffect(() => {
    controllerRef.current?.setActive(skinId);
  }, [skinId]);

  return null;
}

function customHomeAccentStyle(colors: HomeAccentColors): React.CSSProperties {
  const launcherTile = mixHexWithWhite(colors.launcher, 0.62);
  return {
    "--home-clock": colors.clock,
    "--home-clock-text": readableTextColor(colors.clock),
    "--home-launcher-dock": colors.launcher,
    "--home-launcher-tile": launcherTile,
    "--home-launcher-text": readableTextColor(launcherTile),
    "--home-browser": colors.browser,
    "--home-browser-text": readableTextColor(colors.browser),
    "--home-settings": colors.settings,
    "--home-settings-text": readableTextColor(colors.settings),
    "--home-media": colors.media,
    "--home-media-text": readableTextColor(colors.media)
  } as React.CSSProperties;
}

function mixHexWithWhite(hex: string, sourceWeight: number): string {
  const channels = [1, 3, 5].map((offset) => Number.parseInt(hex.slice(offset, offset + 2), 16));
  return `#${channels.map((channel) => (
    Math.round(channel * sourceWeight + 255 * (1 - sourceWeight)).toString(16).padStart(2, "0")
  )).join("")}`.toUpperCase();
}

function readableTextColor(hex: string): "#30313D" | "#FFFFFF" {
  const background = relativeLuminance(hex);
  const darkContrast = contrastRatio(background, relativeLuminance("#30313D"));
  const lightContrast = contrastRatio(background, 1);
  return darkContrast >= lightContrast ? "#30313D" : "#FFFFFF";
}

function relativeLuminance(hex: string): number {
  const channels = [1, 3, 5].map((offset) => {
    const value = Number.parseInt(hex.slice(offset, offset + 2), 16) / 255;
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  });
  return channels[0] * 0.2126 + channels[1] * 0.7152 + channels[2] * 0.0722;
}

function contrastRatio(left: number, right: number): number {
  const brightest = Math.max(left, right);
  const darkest = Math.min(left, right);
  return (brightest + 0.05) / (darkest + 0.05);
}

export function App(): React.JSX.Element {
  const [duoOpen, setDuoOpen] = useState(false);
  const [rawSettings, setSettings] = useState(FALLBACK_SETTINGS);
  const [localSessions, setSessions] = useState<SessionSnapshot[]>([]);
  const duoView = useDuoWorkspace();
  const duoFullCanvas = Boolean(duoView.reply?.state.fullCanvas);
  const duoDocument = Boolean(duoView.reply?.state.documentSync);
  const duoActive = Boolean(duoView.reply && duoView.reply.state.role !== "idle" && (!duoFullCanvas || duoDocument));
  const duoRestricted = duoActive && !duoDocument;
  const duoGuest = duoView.reply?.state.role === "guest";
  const documentId = duoGuest && duoDocument ? duoView.reply?.state.workspaceId ?? "" : "";
  const [settingsWorkspace, setSettingsWorkspace] = useState("");
  const settingsReady = settingsWorkspace === documentId;
  const duoDemo = Boolean(duoView.reply?.state.demo);
  const rawDuoSharedFolders = duoActive && duoView.reply?.state.sharedFolders !== undefined
    ? duoView.reply.state.sharedFolders
    : undefined;
  const duoSharedFoldersKey = rawDuoSharedFolders
    ? rawDuoSharedFolders.map(folder => `${folder.path}\t${folder.label}`).join("\n")
    : null;
  const duoSharedFolders = useMemo(
    () => rawDuoSharedFolders,
    // Keep a stable reference across Duo cursor/latency updates so open pickers never reset.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [duoSharedFoldersKey]
  );
  const canManageDuoFolders = Boolean(duoActive && (!duoGuest || duoDemo));
  const updateDuoSharedFolders = useCallback(async (nextFolders: string[]): Promise<void> => {
    const current = duoWorkspace.get().reply?.state;
    if (!current || current.role === "idle") return;
    if (current.demo) {
      await duoWorkspace.command({ action: "demo-switch", sharedFolders: nextFolders });
      return;
    }
    if (current.role === "host") {
      await duoWorkspace.command({
        action: "select",
        selected: current.selected,
        controlled: current.controlled,
        manage: current.manage === true,
        sharedFolders: nextFolders
      });
    }
  }, []);
  const terminalApi = useMemo(() => duoTerminalTransport(window.canvasTTY.terminal),
    [duoView.reply?.state.role, duoView.reply?.state.workspaceId, duoFullCanvas, duoDemo]);
  const sessions = useMemo(() => !duoActive || (duoDocument && !duoGuest) ? localSessions : (duoView.reply?.snapshot?.cards ?? []).map(card =>
    (!duoGuest && localSessions.find(s => s.id === card.id)) || duoSession(card)), [duoActive, duoDocument, duoGuest, duoView.reply, localSessions]);
  const sessionsRef = useRef(sessions);
  sessionsRef.current = sessions;
  const pendingSessionPlacements = useRef<SessionBounds[]>([]);
  const pendingSessionBoundsRef = useRef(new Map<string, { bounds: SessionBounds; expiresAt: number }>());
  const settingsSaveSequenceRef = useRef(0);
  const minFallbackSettingsSequenceRef = useRef(0);
  const inFlightSettingsSavesRef = useRef(0);
  const skippedSavedSettingsRef = useRef<{ sequence: number; settings: AppSettings } | null>(null);
  const latestSettingsSaveFailedRef = useRef(false);
  const dispatchingSettingsUpdateRef = useRef(false);
  const [limits, setLimits] = useState<LimitsSnapshot | null>(null);
  const [limitsLoadState, setLimitsLoadState] = useState<LimitsLoadState>("loading");
  const [limitsRevision, setLimitsRevision] = useState(0);
  const [agentAvailability, setAgentAvailability] = useState<AgentCliAvailability | null>(null);
  const [availabilityConfirmed, setAvailabilityConfirmed] = useState(false);
  const [pendingOverrideWrites, setPendingOverrideWrites] = useState(0);
  const availabilitySequenceRef = useRef(0);
  const availableProviders = useMemo(
    () => new Set(AGENT_PROVIDERS.filter((provider) => agentAvailability?.[provider])),
    [agentAvailability]
  );
  // Availability can lag a settings save. Keep the confirmed selections until it catches up.
  const settings = useMemo(
    () => filterUnavailableProviders(rawSettings, availableProviders),
    [rawSettings, availableProviders]
  );
  const editorSettings = availabilityConfirmed && pendingOverrideWrites === 0 ? settings : rawSettings;
  const [mediaData, setMediaData] = useState<string | null>(null);
  useLayoutEffect(() => {
    // A later override must not revive selections already pruned by main.
    if (editorSettings !== rawSettings) {
      setSettings((current) => current === rawSettings ? editorSettings : current);
    }
  }, [editorSettings, rawSettings]);
  const [plugins, setPlugins] = useState<InstalledPlugin[]>([]);
  const [mascotProjects, setMascotProjects] = useState<MascotProjectSummary[]>([]);
  useEffect(() => { let active=true; void window.canvasTTY.plugins.list().then(items=>{if(active)setPlugins(items);}).catch(()=>undefined); return()=>{active=false;}; }, [duoDocument, duoView.reply?.snapshot?.document?.plugins]);

  useEffect(() => {
    let active = true;
    const unsubscribe = window.canvasTTY.mascots.onChanged((projects) => {
      if (!active) return;
      setMascotProjects(projects);
      if (projects.some((project) => project.status === "ready")) {
        void window.canvasTTY.plugins.list().then((installed) => { if (active) setPlugins(installed); }).catch(() => undefined);
      }
    });
    void window.canvasTTY.mascots.list().then((projects) => { if (active) setMascotProjects(projects); }).catch(() => undefined);
    return () => { active = false; unsubscribe(); };
  }, []);
  const [browser, setBrowser] = useState<BrowserSnapshot>(EMPTY_BROWSER_SNAPSHOT);
  // The camera lives in a store, not in state: a pan or zoom must not render the application tree.
  const [cameraStore] = useState(() => createCameraStore(homeCamera(DEFAULT_HOME_GRID_SIZE)));
  const setCamera = cameraStore.set;
  const isHomeCamera = useRef(true);
  const focusedDuoWorkspace = useRef("");
  useEffect(() => {
    if (!duoActive || duoDocument) { focusedDuoWorkspace.current = ""; return; }
    const id = duoView.reply?.state.workspaceId;
    const first = sessions[0];
    if (id && first && focusedDuoWorkspace.current !== id) {
      focusedDuoWorkspace.current = id;
      isHomeCamera.current = false;
      setActiveSessionId(first.id);
      setCamera(focusCamera(first.position, first.size));
    }
  }, [duoActive, duoDocument, duoView.reply?.state.workspaceId, sessions, setCamera]);
  const browserCanvasRef = useRef<BrowserCanvasState | null>(null);
  const mediaReadGenerationRef = useRef(0);
  const providedMediaRef = useRef<{ path: string } | null>(null);
  /**
   * Latest settings, kept in step synchronously by the mutators below. A canvas gesture
   * can commit several windows in one tick; deriving each write from the render-captured
   * `settings` would map the same base array every time and keep only the last one.
   */
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const applySettingsSnapshot = useCallback((updated: AppSettings): void => {
    const profilesKey = JSON.stringify(updated.agentAccountProfiles ?? []);
    const accountsChanged = profilesKey !== JSON.stringify(settingsRef.current.agentAccountProfiles ?? []);
    if (accountsChanged) {
      // A stable profile id may now name another account home: never show its old quota under the new label.
      setLimits(null);
      setLimitsLoadState("loading");
      setLimitsRevision(current => current + 1);
    }
    settingsRef.current = updated;
    setSettings(updated);
  }, []);
  const pluginBrowserOpenQueueRef = useRef(new PluginBrowserOpenQueue());
  /** Non-persisted Files-card runtime (root handle + loaded listings), keyed by card id. */
  const [fileCardRuntime, setFileCardRuntime] = useState<Record<string, FileCardRuntimeState>>({});
  const fileCardRuntimeRef = useRef(fileCardRuntime);
  fileCardRuntimeRef.current = fileCardRuntime;
  /** Monotonic per-card quick-open sequence, so a stale search cannot overwrite a newer one. */
  const fileSearchSequence = useRef<Record<string, number>>({});
  /** Monotonic per-card read sequence, so a slow earlier read cannot overwrite a newer one. */
  const fileReadSequence = useRef<Record<string, number>>({});
  const fileRootRequests = useRef<Record<string, symbol>>({});
  const fileFolderPickers = useRef<Record<string, symbol>>({});
  const fileRuntimeSpecs = useRef(new Map<string,string>());
  const fileRuntimeWorkspace = useRef('');
  const [launcher, setLaunchProvider] = useState<ProviderId | "containers" | { provider: ProviderId; id: string } | null>(null);
  const launchProvider = typeof launcher === "string" ? launcher : launcher?.provider ?? null;
  const resumeTargetId = typeof launcher === "object" ? launcher?.id : undefined;
  const [launchPosition, setLaunchPosition] = useState<SessionLaunchPoint | null>(null);
  const personalCanvas = !duoView.reply?.state.role || duoView.reply.state.role === "idle";
  const closeLauncher = useCallback(() => {
    setLaunchProvider(null);
    setLaunchPosition(null);
  }, []);
  const openContainers = useCallback((position?: SessionLaunchPoint) => {
    setLaunchPosition(position ?? null);
    setLaunchProvider("containers");
  }, []);
  useEffect(() => {
    if (!personalCanvas && (launchProvider === "containers" || resumeTargetId)) closeLauncher();
  }, [launchProvider, resumeTargetId, personalCanvas, closeLauncher]);
  const [hermesProfiles, setHermesProfiles] = useState<HermesProfileSummary[] | null>(null);
  useEffect(() => {
    if (launchProvider !== "hermes") {
      setHermesProfiles(null);
      return;
    }
    let cancelled = false;
    setHermesProfiles(null);
    void window.canvasTTY.hermes.listProfiles()
      .then((profiles) => { if (!cancelled) setHermesProfiles(profiles); })
      .catch(() => { if (!cancelled) setHermesProfiles([]); });
    return () => { cancelled = true; };
  }, [launchProvider]);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsPresent, setSettingsPresent] = useState(false);
  const [onboardingOpen, setOnboardingOpen] = useState(false);
  const [onboardingPresent, setOnboardingPresent] = useState(false);
  const onboardingAutoShown = useRef(false);
  const [clockEditorPresent, setClockEditorPresent] = useState(false);
  const [closeConfirmOpen, setCloseConfirmOpen] = useState(false);
  const [settingsTarget, setSettingsTarget] = useState<SettingsDestination | null>(null);
  useEffect(() => {
    if (!settingsOpen) setSettingsTarget(null);
  }, [settingsOpen]);
  const [openUpdatesRequest, setOpenUpdatesRequest] = useState(0);
  const [shortcutReferenceOpen, setShortcutReferenceOpen] = useState(false);
  const [usageHistoryOpen, setUsageHistoryOpen] = useState(false);
  const settingsModal = settingsOpen || settingsPresent;
  const onboardingModal = onboardingOpen || onboardingPresent;
  const topLayerDialogOpen = clockEditorPresent || shortcutReferenceOpen || closeConfirmOpen || onboardingModal;
  /** App root outside the canvas transform; overlays portal here to inherit the theme tokens. */
  const [overlayHost, setOverlayHost] = useState<HTMLDivElement | null>(null);
  const [workspaceHud, setWorkspaceHud] = useState<WorkspaceBrowserHud | null>(null);
  const [hudCoverage, setHudCoverage] = useState<BrowserHudCoverage | null>(null);
  const hudSnapshotRects = hudCoverage && workspaceHud && hudCoverage.root === workspaceHud.root
    && hudCoverage.enabled === workspaceHud.enabled ? hudCoverage.rects : null;
  const [titlebarActions, setTitlebarActions] = useState<HTMLDivElement | null>(null);
  const [homeEditDraft, setHomeEditDraft] = useState<HomeEditDraft | null>(null);
  const [activeSessionId, setActiveSessionId] = useState<string | null>(null);
  const sharedFocus = duoView.reply?.snapshot?.cards.some(card => card.id === activeSessionId) ? activeSessionId : null;
  useEffect(() => {
    if (duoView.connected && duoActive) void window.canvasTTY.duo.command({ action: "focus", cardId: sharedFocus ?? undefined,
      design: settings.duoCursorDesign, nickname: settings.duoCursorNickname }).catch(() => undefined);
  }, [duoView.connected, duoActive, duoView.reply?.state.workspaceId, sharedFocus, settings.duoCursorDesign, settings.duoCursorNickname]);
  const [browserSelected, setBrowserSelected] = useState(false);
  const [renamingSessionId, setRenamingSessionId] = useState<string | null>(null);
  const [closeRequestedSessionId, setCloseRequestedSessionId] = useState<string | null>(null);
  const [fullscreenSessionId, setFullscreenSessionId] = useState<string | null>(null);
  const sharedViewId = duoGuest || duoRestricted ? duoView.reply?.state.workspaceId ?? "" : "";
  const visibleViewId = useRef("");
  const savedViews = useRef(new Map<string, {
    camera: CameraState; home: boolean; active: string | null; fullscreen: string | null; browser: boolean;
  }>());
  useLayoutEffect(() => {
    const previous = visibleViewId.current;
    if (!settingsReady || previous === sharedViewId) return;
    const saved = savedViews.current.get(sharedViewId);
    // Keep only the personal view and the most recent shared view.
    if (!previous) savedViews.current.clear();
    savedViews.current.set(previous, { camera: cameraStore.get(), home: isHomeCamera.current,
      active: activeSessionId, fullscreen: fullscreenSessionId, browser: browserSelected });
    visibleViewId.current = sharedViewId;
    isHomeCamera.current = saved?.home ?? true;
    setCamera(saved?.camera ?? homeCamera(settings.homeGridSize));
    if (saved && sharedViewId) focusedDuoWorkspace.current = sharedViewId;
    setActiveSessionId(saved && sessions.some(s => s.id === saved.active) ? saved.active : null);
    setFullscreenSessionId(saved && sessions.some(s => s.id === saved.fullscreen) ? saved.fullscreen : null);
    setBrowserSelected(saved?.browser ?? false);
    setRenamingSessionId(null);
    setCloseRequestedSessionId(null);
  }, [sharedViewId, settingsReady, cameraStore, setCamera, activeSessionId, fullscreenSessionId, browserSelected, sessions, settings.homeGridSize]);
  const [pendingTerminalUrl, setPendingTerminalUrl] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [toastAction, setToastAction] = useState<{ label: string; run(): void } | null>(null);
  const [updateStatus, setUpdateStatus] = useState<UpdateStatus>({ type: "idle" });
  const [dismissedUpdateNotice, setDismissedUpdateNotice] = useState<string | null>(null);
  const [updateNoticePending, setUpdateNoticePending] = useState(false);
  const updateNoticePendingRef = useRef(false);
  /** Git risk reports about cards that were closed (GitRiskNotice): shown until the person answers them. */
  const [closedGitRisks, setClosedGitRisks] = useState<GitRiskReport[]>([]);
  // Boot phases (bootSequence.ts): `ready` once the critical snapshot (settings, CLI availability, session
  // metadata, installed plugins) is in and the canvas may mount; `surfacesMounted` once that first stable frame
  // was painted, when restored terminals, plugin and browser cards mount and deferred work (browser runtime,
  // HOME media, limits) starts.
  const [bootReady, setReady] = useState(false);
  // The external Duo store and settings events can commit in separate React renders.
  const ready = bootReady && settingsReady;
  const [surfacesMounted, setSurfacesMounted] = useState(false);
  const [windowState, setWindowState] = useState<WindowState>({
    isMacOS: window.canvasTTY.window.isMacOS,
    maximized: false,
    fullscreen: false
  });

  const showToast = useCallback((message: string): void => {
    setToastAction(null);
    setToast(message);
  }, []);
  const wasDuoGuestRef = useRef(false);
  useEffect(() => {
    if (!duoView.reply) return; // A background Duo session can still end while the personal canvas is open.
    if (wasDuoGuestRef.current && !duoGuest && duoView.error) {
      showToast(duoView.error);
    }
    wasDuoGuestRef.current = duoGuest;
  }, [duoGuest, duoView.error, duoView.reply?.state.role, showToast]);
  useEffect(() => {
    if (!ready || duoActive || onboardingAutoShown.current) return;
    if (settings.isNewProfile && !settings.onboardingCompleted) {
      onboardingAutoShown.current = true;
      setOnboardingOpen(true);
    }
  }, [ready, duoActive, settings.isNewProfile, settings.onboardingCompleted]);
  // A plugin page could not reach its service because its native code or module is off: say so with the way there.
  const showPluginError = useCallback((message: string): void => {
    const notice = pluginServiceNoticeKind(message);
    if (!notice) {
      showToast(message);
      return;
    }
    const section = pluginServiceNoticeSection(notice);
    setToast(pluginServiceNoticeText(notice, settings.locale));
    setToastAction({
      label: pluginServiceNoticeText("open", settings.locale),
      run: () => {
        setToast(null);
        setToastAction(null);
        // Agents: reveal Extension native code (the same destination mechanism the HOME links use).
        setSettingsTarget(section === "agents" ? { section, label: "pluginNativeCode" } : { section });
        setSettingsOpen(true);
      }
    });
  }, [settings.locale, showToast]);
  const materials = useMaterials(documentId);
  const materialsRef = useRef(materials.materials);
  materialsRef.current = materials.materials;
  const [handoffRemarkIds, setHandoffRemarkIds] = useState<string[] | null>(null);
  const [lastHandoffSessionId, setLastHandoffSessionId] = useState<string | null>(null);


  const openUpdates = useCallback((): void => {
    setSettingsOpen(true);
    setOpenUpdatesRequest(request => request + 1);
  }, []);

  const runUpdateNoticeAction = useCallback((action: UpdateNoticeAction): void => {
    if (updateNoticePendingRef.current) return;
    let operation: Promise<void>;
    if (action === "manual") {
      if (updateStatus.type !== "available" || !updateStatus.manualUrl) return;
      operation = window.canvasTTY.external.openUrl(updateStatus.manualUrl);
    } else {
      operation = action === "download" ? window.canvasTTY.update.download() : window.canvasTTY.update.install();
    }
    updateNoticePendingRef.current = true;
    setUpdateNoticePending(true);
    void operation.catch((error: unknown) => {
      showToast(error instanceof Error ? error.message : settings.locale === "ru" ? "Не удалось выполнить действие с обновлением" : "Update action failed");
      if (action !== "manual") openUpdates();
    }).finally(() => {
      updateNoticePendingRef.current = false;
      setUpdateNoticePending(false);
    });
  }, [openUpdates, settings.locale, showToast, updateStatus]);

  useEffect(() => window.canvasTTY.window.onOpenUpdates(openUpdates), [openUpdates]);

  useEffect(() => {
    let live = true;
    let eventSeen = false;
    const unsubscribe = window.canvasTTY.update.onStatus(status => {
      eventSeen = true;
      if (live) setUpdateStatus(status);
    });
    void window.canvasTTY.update.status().then(status => {
      if (live && !eventSeen) setUpdateStatus(status);
    }).catch(() => undefined);
    return () => { live = false; unsubscribe(); };
  }, []);

  const changeUsageHistoryOpen = useCallback((open: boolean): void => {
    if (open) setSettingsOpen(false);
    setUsageHistoryOpen(open);
  }, []);

  useEffect(() => {
    browserCanvasRef.current = settings.browserCanvas;
  }, [settings.browserCanvas]);

  useEffect(() => {
    // The first frame where the loading screen is gone and the workspace shows real data: the
    // point startup-latency measurements care about, not just "some DOM exists". Two frames: the
    // second callback runs after the first frame with this commit was produced. HOME is actionable in
    // that same frame when it is on screen: its data (settings, availability, sessions) is loaded and
    // the main process answered, so a launcher click reaches a live service.
    if (!bootReady) return;
    return afterNextPaint(() => {
      markBootOnce("firstStableFrame");
      if (document.querySelector(".home-zone") && !document.querySelector(".loading-screen")) markBootOnce("homeActionable");
      setSurfacesMounted(true);
    });
  }, [bootReady]);

  useEffect(() => {
    if (!toast) return;
    // A toast with a button stays long enough to reach it.
    const timer = window.setTimeout(() => {
      setToast(null);
      setToastAction(null);
    }, toastAction ? 8_000 : 2_600);
    return () => window.clearTimeout(timer);
  }, [toast, toastAction]);

  useEffect(() => {
    const unsubscribe = window.canvasTTY.window.onState(setWindowState);
    void window.canvasTTY.window.getState().then(setWindowState);
    return unsubscribe;
  }, []);

  useEffect(() => {
    let active = true;
    // A delayed startup or post-Duo list must never resurrect a closed card.
    const removedBeforeList = new Set<string>();
    const unsubscribeSession = window.canvasTTY.terminal.onSession(({ session, rejectedBounds }) => {
      if (!active) return;
      const pending = pendingSessionBoundsRef.current.get(session.id);
      let reconciled = session;
      if (pending) {
        if (boundsEqual(rejectedBounds ?? session, pending.bounds) || Date.now() > pending.expiresAt) {
          pendingSessionBoundsRef.current.delete(session.id);
        } else {
          reconciled = { ...session, position: pending.bounds.position, size: pending.bounds.size };
        }
      }
      setSessions((current) => upsertSession(current, reconciled));
    });
    const unsubscribeGitRisk = window.canvasTTY.terminal.onGitRisk((report) => {
      if (active) setClosedGitRisks((current) => [...current.filter((entry) => entry.id !== report.id), report].slice(-8));
    });
    const unsubscribeRemoved = window.canvasTTY.terminal.onRemoved(({ id }) => {
      if (!active) return;
      removedBeforeList.add(id);
      pendingSessionBoundsRef.current.delete(id);
      setSessions((current) => current.filter((session) => session.id !== id));
      setSettings((current) => {
        if (!current.terminalBackgroundOverrides[id]) return current;
        const { [id]: _, ...rest } = current.terminalBackgroundOverrides;
        return { ...current, terminalBackgroundOverrides: rest };
      });
      setActiveSessionId((current) => current === id ? null : current);
      setRenamingSessionId((current) => current === id ? null : current);
      setFullscreenSessionId((current) => current === id ? null : current);
    });

    let guest = duoWorkspace.get().reply?.state.role === "guest";
    const unsubscribeDuo = duoWorkspace.subscribe(() => {
      const wasGuest = guest;
      guest = duoWorkspace.get().reply?.state.role === "guest";
      if (!wasGuest || guest) return;
      void window.canvasTTY.terminal.list().then((local) => {
        if (!active) return;
        // Only backfill missing sessions. Live revisions and pending moves take precedence.
        setSessions((current) => mergeSessionSnapshots(current,
          local.filter(({ id }) => !current.some(session => session.id === id)), removedBeforeList));
      }).catch((error) => { if (active) showToast(String(error)); });
    });

    const unsubscribeSettings = window.canvasTTY.settings.onChanged((next, workspaceId) => {
      if (!active) return;
      if (workspaceId !== undefined) {
        // Retire pending saves from the previous document before installing this one.
        minFallbackSettingsSequenceRef.current = ++settingsSaveSequenceRef.current;
        skippedSavedSettingsRef.current = null;
        latestSettingsSaveFailedRef.current = false;
        setSettingsWorkspace(workspaceId);
        applySettingsSnapshot(next);
        return;
      }
      if (dispatchingSettingsUpdateRef.current) {
        applySettingsSnapshot(next);
        return;
      }
      if (
        inFlightSettingsSavesRef.current > 0
        && settingsSaveSequenceRef.current > minFallbackSettingsSequenceRef.current
      ) {
        skippedSavedSettingsRef.current = {
          sequence: skippedSavedSettingsRef.current?.sequence ?? minFallbackSettingsSequenceRef.current,
          settings: next
        };
        return;
      }
      minFallbackSettingsSequenceRef.current = settingsSaveSequenceRef.current;
      skippedSavedSettingsRef.current = null;
      latestSettingsSaveFailedRef.current = false;
      applySettingsSnapshot(next);
    });
    void loadCriticalSnapshot(window.canvasTTY)
      .then((snapshot) => {
        if (!active) return;
        applySettingsSnapshot(snapshot.settings);
        setAgentAvailability(snapshot.availability);
        setAvailabilityConfirmed(true);
        setSessions((current) => mergeSessionSnapshots(current, snapshot.sessions, removedBeforeList));
        setPlugins(snapshot.plugins);
        if (isHomeCamera.current) setCamera(homeCamera(snapshot.settings.homeGridSize));
      })
      .catch((error) => showToast(error instanceof Error ? error.message : "CanvasTTY initialization failed"))
      .finally(() => active && setReady(true));

    return () => {
      active = false;
      unsubscribeSession();
      unsubscribeRemoved();
      unsubscribeDuo();
      unsubscribeGitRisk();
      unsubscribeSettings();
    };
  }, [showToast, applySettingsSnapshot]);

  useEffect(() => {
    // Deferred until the first stable frame is on screen: the browser card's runtime (its WebContents and page
    // load) and the HOME media file are not part of that frame, and both cost main-process and IPC time.
    if (!surfacesMounted) return;
    let active = true;
    const current = settingsRef.current;
    const browserApi = window.canvasTTY.browser;
    if (current.browserCanvas && browserApi) {
      void browserApi.open().then((state) => { if (active) setBrowser(state); })
        .catch((error: unknown) => showToast(error instanceof Error ? error.message : t(current.locale, "browserActionFailed")));
    }
    return () => { active = false; };
  }, [showToast, surfacesMounted]);

  const duoMediaSource = documentId || "local";

  useEffect(() => {
    // HOME media remains deferred until after the first stable frame, then follows settings changes.
    if (!surfacesMounted) return;
    if (!settingsReady) return;
    const path = settings.mediaPath;
    if (!path) {
      setMediaData(null);
      return;
    }

    if (duoMediaSource === "local" && consumeProvidedHomeMediaPath(path, providedMediaRef)) return;

    const generation = ++mediaReadGenerationRef.current;
    return startHomeMediaRead(
      path,
      (mediaPath) => window.canvasTTY.media.read(mediaPath),
      () => mediaReadGenerationRef.current === generation && settingsRef.current.mediaPath === path,
      setMediaData,
      duoMediaSource !== "local"
    );
  }, [settings.mediaPath, surfacesMounted, duoMediaSource, settingsReady]);

  useEffect(() => {
    const browserApi = window.canvasTTY.browser;
    if (!browserApi) return;
    const unsubscribe = browserApi.onState(({ snapshot }) => setBrowser(snapshot));
    void browserApi.getState().then(setBrowser).catch(() => undefined);
    return unsubscribe;
  }, []);

  const homeLimitsWidgetEnabled = useMemo(
    () => settings.homeLayout.some((placement) => placement.widgetId === "core.limits"),
    [settings.homeLayout]
  );
  const homeLimitProvidersKey = `${settings.homeLimitProviders.join(",")}:${JSON.stringify(settings.agentAccountProfiles ?? [])}`;
  const homeLimitsActive = homeLimitsWidgetEnabled && settings.homeLimitProviders.length > 0;

  useEffect(() => {
    // Limits are not part of the first frame (HOME shows them as loading) and a read can start provider CLIs in
    // the main process: they wait for the first stable frame and skip polling entirely when limits are disabled.
    if (!surfacesMounted) return;
    if (duoGuest) return;
    if (!homeLimitsActive) {
      setLimits(null);
      setLimitsLoadState("ready");
      return;
    }
    let active = true;
    let requestRunning = false;
    let timer: number | null = null;

    const refreshLimits = async (): Promise<void> => {
      if (requestRunning) return;
      requestRunning = true;
      const profilesKey = JSON.stringify(settingsRef.current.agentAccountProfiles ?? []);
      try {
        const snapshot = await window.canvasTTY.limits.get();
        if (!active || profilesKey !== JSON.stringify(settingsRef.current.agentAccountProfiles ?? [])) return;
        setLimits(snapshot);
        setLimitsLoadState("ready");
      } catch {
        if (active && profilesKey === JSON.stringify(settingsRef.current.agentAccountProfiles ?? [])) setLimitsLoadState("error");
      } finally {
        requestRunning = false;
      }
    };

    const refreshAndSchedule = async (): Promise<void> => {
      // A hidden window reads no limits: nobody sees them, and CLI-backed reads spawn
      // helper processes in the main process. Reading resumes once the window is visible.
      if (document.visibilityState === "hidden") return;
      await refreshLimits();
      if (active && timer === null) {
        timer = window.setTimeout(() => {
          timer = null;
          void refreshAndSchedule();
        }, 180_000);
      }
    };
    const resumeWhenVisible = (): void => {
      if (active && timer === null && document.visibilityState === "visible") void refreshAndSchedule();
    };

    const hasMissingProvider = limits !== null
      && settings.homeLimitProviders.some((provider) => !limits.providers.some((entry) => entry.provider === provider));
    if (hasMissingProvider) {
      setLimitsLoadState("loading");
    }

    // Defer the initial limits poll briefly after startup so provider CLIs do not compete
    // with the first interactive frame; manual refreshes and newly enabled providers run immediately.
    const initialDelayMs = limitsRevision > 0 || hasMissingProvider ? 0 : 2_500;
    if (initialDelayMs > 0) {
      timer = window.setTimeout(() => {
        timer = null;
        void refreshAndSchedule();
      }, initialDelayMs);
    } else {
      void refreshAndSchedule();
    }
    document.addEventListener("visibilitychange", resumeWhenVisible);
    return () => {
      active = false;
      document.removeEventListener("visibilitychange", resumeWhenVisible);
      if (timer !== null) window.clearTimeout(timer);
    };
  }, [limitsRevision, surfacesMounted, homeLimitsActive, homeLimitProvidersKey, duoGuest]);

  useEffect(() => {
    const recenterHome = (): void => {
      if (isHomeCamera.current) setCamera(homeCamera(settings.homeGridSize));
    };
    window.addEventListener("resize", recenterHome);
    return () => window.removeEventListener("resize", recenterHome);
  }, [settings.homeGridSize]);

  const runSequencedSettingsOp = useCallback(async <T,>(
    run: (apply: (updated: AppSettings) => void) => Promise<T>
  ): Promise<T> => {
    const sequence = ++settingsSaveSequenceRef.current;
    inFlightSettingsSavesRef.current += 1;
    latestSettingsSaveFailedRef.current = false;
    try {
      return await run((updated) => {
        if (sequence === settingsSaveSequenceRef.current) {
          minFallbackSettingsSequenceRef.current = sequence;
          skippedSavedSettingsRef.current = null;
          latestSettingsSaveFailedRef.current = false;
          applySettingsSnapshot(updated);
        } else if (
          sequence > minFallbackSettingsSequenceRef.current
          && (skippedSavedSettingsRef.current === null || sequence > skippedSavedSettingsRef.current.sequence)
        ) {
          skippedSavedSettingsRef.current = { sequence, settings: updated };
        }
      });
    } catch (error) {
      if (sequence === settingsSaveSequenceRef.current) {
        latestSettingsSaveFailedRef.current = true;
      }
      throw error;
    } finally {
      inFlightSettingsSavesRef.current -= 1;
      if (inFlightSettingsSavesRef.current === 0) {
        const fallback = latestSettingsSaveFailedRef.current
          ? skippedSavedSettingsRef.current?.settings ?? null
          : null;
        skippedSavedSettingsRef.current = null;
        latestSettingsSaveFailedRef.current = false;
        if (fallback !== null) {
          applySettingsSnapshot(fallback);
        }
      }
    }
  }, [applySettingsSnapshot]);

  const persistSettings = useCallback(async (patch: Partial<AppSettings>): Promise<void> => {
    const changesOverrides = "providerCliOverrides" in patch;
    if (changesOverrides) setPendingOverrideWrites((count) => count + 1);
    const save = runSequencedSettingsOp((apply) =>
      persistSettingsUpdate(
        (nextPatch) => {
          dispatchingSettingsUpdateRef.current = true;
          try {
            return window.canvasTTY.settings.update(nextPatch);
          } finally {
            dispatchingSettingsUpdateRef.current = false;
          }
        },
        apply,
        patch
      )
    );
    const saveSequence = settingsSaveSequenceRef.current;
    if (!changesOverrides) return save;
    let saveFailed = false;
    let saveError: unknown;
    try {
      try {
        await save;
      } catch (error) {
        saveFailed = true;
        saveError = error;
      }

      setAvailabilityConfirmed(false);
      const sequence = ++availabilitySequenceRef.current;
      try {
        const availability = await window.canvasTTY.agents.availability();
        if (sequence === availabilitySequenceRef.current) {
          setAgentAvailability(availability);
          setAvailabilityConfirmed(true);
        }
      } catch {
        if (sequence === availabilitySequenceRef.current) showToast(t(settingsRef.current.locale, "agentCliRecheckFailed"));
      }

      if (saveFailed && settingsSaveSequenceRef.current === saveSequence && typeof window.canvasTTY.settings.get === "function") {
        try {
          await runSequencedSettingsOp(async (apply) => {
            const updated = await window.canvasTTY.settings.get();
            apply(updated);
          });
        } catch {
          // Preserve the original save error; this refresh is best-effort.
        }
      }

      setLimits(null);
      setLimitsLoadState("loading");
      setLimitsRevision((current) => current + 1);

      if (saveFailed) throw saveError;
    } finally {
      setPendingOverrideWrites((count) => count - 1);
    }
  }, [runSequencedSettingsOp, showToast]);

  const saveSettings = useCallback(async (patch: Partial<AppSettings>): Promise<void> => {
    try {
      await persistSettings(patch);
    } catch {
      showToast(t(settings.locale, "settingsFailed"));
    }
  }, [persistSettings, settings.locale, showToast]);

  const recheckAgentClis = useCallback(async (): Promise<void> => {
    const sequence = ++availabilitySequenceRef.current;
    // Main can already save newly detected providers while the recheck waits for limits.
    setAvailabilityConfirmed(false);
    const result = await runSequencedSettingsOp(async (apply) => {
      const next = await window.canvasTTY.agents.recheck();
      apply(next.settings);
      return next;
    });
    if (sequence === availabilitySequenceRef.current) {
      setAgentAvailability(result.availability);
      setAvailabilityConfirmed(true);
    }
    setLimits(null);
    setLimitsLoadState("loading");
    setLimitsRevision((current) => current + 1);
  }, [runSequencedSettingsOp]);

  const createSession = useCallback(async (
    provider: ProviderId,
    profile: LaunchProfileId,
    cwd: string,
    requestedCenter?: SessionLaunchPoint,
    role: LaunchRole = "agent",
    launchOptions?: Record<string, PluginLaunchValues>,
    environment?: SessionEnvironmentChoice,
    initial?: { initialPrompt: string; initialImagePath: string } | { resumeThreadId: string; forkConversation?: true },
    hermesProfile?: string | null,
    accountProfileId?: string,
    accountProfileRevision?: string
  ): Promise<SessionSnapshot> => {
    const currentSettings = settingsRef.current;
    const workspace = duoWorkspace.get().reply?.state;
    if ((workspace?.workspaceId ?? "") !== (duoView.reply?.state.workspaceId ?? "")
      || (workspace?.role ?? "idle") !== (duoView.reply?.state.role ?? "idle")) {
      throw new Error("Duo workspace changed.");
    }
    if (isContainerEnvironment(environment) && workspace && workspace.role !== "idle") {
      throw new Error(t(currentSettings.locale, "containerLocalOnly"));
    }
    const regionId = requestedCenter?.regionId;
    const region = regionId ? currentSettings.canvasRegions.find(item => item.id === regionId) : undefined;
    if (workspace && workspace.role !== "idle" && (workspace.role === "guest" || !workspace.fullCanvas || workspace.demo)) {
      const existing=duoWorkspace.get().reply?.snapshot?.cards ?? [];
      const cardSize = DEFAULT_SESSION_SIZE;
      const position = requestedCenter
        ? centeredWindowPosition(requestedCenter, cardSize, region)
        : workspace.documentSync
          ? findNearHomeSessionPosition(
              { position: { x: 0, y: 0 }, size: homeGridPixelSize(currentSettings.homeGridSize) },
              [
                ...existing,
                ...currentSettings.pluginCanvas,
                ...currentSettings.stickyNotes,
                ...currentSettings.fileCards,
                ...materialsRef.current,
                ...(currentSettings.browserCanvas ? [currentSettings.browserCanvas] : [])
              ],
              cardSize
            )
          : { x: existing.length ? Math.max(...existing.map(c=>c.position.x+c.size.width))+40 : 80, y: 80 };
      const shared=await terminalApi.create({provider,profile,cwd,position,role, ...(launchOptions ? { launchOptions } : {}), ...(accountProfileId ? { accountProfileId, accountProfileRevision } : {})});
      if (duoWorkspace.get().reply?.state.workspaceId !== workspace.workspaceId) return shared;
      setActiveSessionId(shared.id);isHomeCamera.current=false;setCamera(focusCamera(shared.position,shared.size));
      return shared;
    }
    const pixelSkin = isPixelSkinThemeId(currentSettings.terminalBorderSkin)
      || isPixelSkinPackId(currentSettings.terminalBorderSkin);
    const cardSize = pixelSkin ? PIXEL_SKIN_CARD_SIZE : DEFAULT_SESSION_SIZE;
    const position = requestedCenter
      ? centeredWindowPosition(requestedCenter, cardSize, region)
      : findNearHomeSessionPosition(
          { position: { x: 0, y: 0 }, size: homeGridPixelSize(currentSettings.homeGridSize) },
          [
            ...sessionsRef.current,
            ...currentSettings.pluginCanvas,
            ...currentSettings.stickyNotes,
            ...materialsRef.current,
            ...(currentSettings.browserCanvas ? [currentSettings.browserCanvas] : []),
            ...pendingSessionPlacements.current
          ],
          cardSize
        );
    // Reserve the slot until the async create finishes, so fast parallel launches
    // cannot both choose the same free position before React renders either card.
    const reservation: SessionBounds | null = requestedCenter
      ? null
      : { position, size: cardSize };
    if (reservation) pendingSessionPlacements.current.push(reservation);
    try {
      const session = await window.canvasTTY.terminal.create({
        provider, profile, cwd, position, role, ...(launchOptions ? { launchOptions } : {}),
        ...(environment ? { environment } : {}),
        ...(provider === "hermes" && hermesProfile ? { hermesProfile } : {}),
        ...(initial ?? {}),
        ...(accountProfileId ? { accountProfileId, accountProfileRevision } : {})
      });
      const sizedSession = pixelSkin ? { ...session, size: { ...cardSize } } : session;
      if (pixelSkin) window.canvasTTY.terminal.setBounds(session.id, { position, size: sizedSession.size });
      setSessions((current) => upsertSnapshot(current, sizedSession));
      if (duoWorkspace.get().reply?.state.role === "guest") return sizedSession;
      sessionsRef.current = upsertSnapshot(sessionsRef.current, sizedSession);
      setActiveSessionId(session.id);
      await saveSettings({
        lastDirectory: cwd,
        ...(provider === "hermes" && hermesProfile ? { lastHermesProfile: hermesProfile } : {})
      });
      if (duoWorkspace.get().reply?.state.role === "guest") return sizedSession;
      isHomeCamera.current = false;
      setCamera(focusCamera(position, sizedSession.size));
      return sizedSession;
    } finally {
      if (reservation) {
        pendingSessionPlacements.current = pendingSessionPlacements.current.filter((item) => item !== reservation);
      }
    }
  }, [duoView.reply?.state.role, duoView.reply?.state.workspaceId, saveSettings, terminalApi]);

  const openTerminal = useCallback(async (position?: SessionLaunchPoint): Promise<void> => {
    const state = duoWorkspace.get().reply?.state;
    if (state && state.role !== "idle" && (state.role === "guest" || state.demo)) {
      if (state.role === "guest" && !state.manage) {
        showToast(settings.locale === "ru" ? "Хост должен разрешить управление" : "Host control is required");
        return;
      }
      setLaunchPosition(position ?? null);
      setLaunchProvider("terminal");
      return;
    }
    if (state && state.role !== "idle" && !state.fullCanvas) {
      try { await createSession("terminal", "normal", settingsRef.current.lastDirectory, position); }
      catch (error) { showToast(String(error)); }
      return;
    }
    // With a trusted plugin environment for terminals, ask where it runs; otherwise open at once as always.
    const installed = await window.canvasTTY.plugins.list().catch(() => plugins);
    if (environmentOptions(installed, "terminal").length > 0
      || ((!state || state.role === "idle") && settingsRef.current.containerTargets.some(target => target.provider === "terminal"))) {
      setLaunchPosition(position ?? null);
      setLaunchProvider("terminal");
      return;
    }
    try {
      await createSession("terminal", "normal", settings.lastDirectory, position);
      showToast(t(settings.locale, "terminalStarted"));
    } catch (error) {
      showToast(error instanceof Error ? error.message : t(settings.locale, "launchFailed"));
    }
  }, [createSession, plugins, settings.lastDirectory, settings.locale, showToast]);

  const openAgent = useCallback((provider: AgentProviderId, position?: SessionLaunchPoint): void => {
    const state = duoWorkspace.get().reply?.state;
    if (state && state.role === "guest") {
      if (!state.manage) {
        showToast(settings.locale === "ru" ? "Хост должен разрешить управление" : "Host control is required");
        return;
      }
      if (state.availableProviders && !state.availableProviders.includes(provider)) {
        showToast(t(settings.locale, "agentCliNotFound"));
        return;
      }
      setLaunchPosition(position ?? null);
      setLaunchProvider(provider);
      return;
    }
    if (!agentAvailability?.[provider] && !hasConfiguredAccountCli(settings.agentAccountProfiles, provider, "launcher") && !((!state || state.role === "idle")
      && settingsRef.current.containerTargets?.some(target => target.provider === provider))) {
      showToast(t(settings.locale, "agentCliNotFound"));
      return;
    }
    setLaunchPosition(position ?? null);
    setLaunchProvider(provider);
  }, [agentAvailability, settings.locale, settings.agentAccountProfiles, showToast]);

  useEffect(() => window.canvasTTY.plugins.onOpenLauncher(({ provider }) => {
    if (provider === "terminal") void openTerminal();
    else openAgent(provider);
  }), [openAgent, openTerminal]);


  const launchAgent = useCallback(async (
    provider: ProviderId,
    profile: LaunchProfileId,
    cwd: string,
    hermesProfile: string | null,
    role: LaunchRole,
    launchOptions?: Record<string, PluginLaunchValues>,
    environment?: SessionEnvironmentChoice,
    resume?: { threadId: string; cardId?: string; fork?: true },
    accountProfileId?: string,
    accountProfileRevision?: string
  ): Promise<void> => {
    if (resume?.cardId && environment && isContainerEnvironment(environment)) {
      const state = duoWorkspace.get().reply?.state;
      if (state && state.role !== "idle") throw new Error(t(settings.locale, "containerLocalOnly"));
      const card = await window.canvasTTY.terminal.restart(resume.cardId, { resume: true, container: { target: environment.kind, threadId: resume.threadId } });
      if (duoWorkspace.get().reply?.state.role === "guest") return;
      setActiveSessionId(card.id);
      isHomeCamera.current = false;
      setCamera(focusCamera(card.position, card.size));
    } else {
      await createSession(provider, profile, cwd, launchPosition ?? undefined, role, launchOptions, environment,
        resume ? { resumeThreadId: resume.threadId, forkConversation: resume.fork } : undefined, hermesProfile, accountProfileId, accountProfileRevision);
    }
    setLaunchPosition(null);
    showToast(provider === "terminal" ? t(settings.locale, "terminalStarted") : `${t(settings.locale, "sessionStarted")}: ${provider}`);
  }, [createSession, launchPosition, settings.locale, showToast]);

  const restartSession = useCallback(async (id: string, resume = false): Promise<void> => {
    try {
      await terminalApi.restart(id, { resume });
      showToast(t(settings.locale, "sessionRestarted"));
    } catch (error) {
      showToast(error instanceof Error ? error.message : t(settings.locale, "restartFailed"));
    }
  }, [settings.locale, showToast, terminalApi]);

  const acknowledgeDanger = useCallback(async (provider: AgentProviderId): Promise<void> => {
    if (settings.acknowledgedDangerousProfiles.includes(provider)) return;
    await saveSettings({
      acknowledgedDangerousProfiles: [...settings.acknowledgedDangerousProfiles, provider]
    });
  }, [saveSettings, settings.acknowledgedDangerousProfiles]);

  const requestMedia = useCallback(async (): Promise<void> => {
    try {
      const selection = await window.canvasTTY.dialog.pickMedia();
      if (!selection) return;
      if (/^data:image\/(?:gif|png|webp);base64,/i.test(selection.dataUrl)) {
        const { installAvatarSelection } = await import("./features/home/avatarMedia");
        const saved = await installAvatarSelection(selection);
        try {
          await persistSettings({ homeAvatarWallpaper: saved.id, mediaPath: null });
          mediaReadGenerationRef.current += 1;
          providedMediaRef.current = null;
          setMediaData(null);
        } catch (error) { await window.canvasTTY.wallpapers.remove(saved.id); throw error; }
        return;
      }

      if (settingsRef.current.mediaPath === selection.path) {
        // A same-path deferred read may already be pending; its result must not replace this data URL.
        mediaReadGenerationRef.current += 1;
      } else {
        // Settings can notify before update() resolves, so suppress the path effect synchronously.
        providedMediaRef.current = { path: selection.path };
      }
      await persistSettings({ homeAvatarWallpaper: null, mediaPath: selection.path });
      setMediaData(selection.dataUrl);
    } catch {
      providedMediaRef.current = null;
      showToast(t(settings.locale, "mediaFailed"));
    }
  }, [persistSettings, settings.locale, showToast]);

  const removeMedia = useCallback(async (): Promise<void> => {
    try {
      await persistSettings({ homeAvatarWallpaper: null, mediaPath: null });
      mediaReadGenerationRef.current += 1;
      setMediaData(null);
    } catch {
      showToast(t(settings.locale, "mediaFailed"));
    }
  }, [persistSettings, settings.locale, showToast]);

  const changeSessionBounds = useCallback((id: string, bounds: SessionBounds): void => {
    pendingSessionBoundsRef.current.set(id, {
      bounds: { position: { ...bounds.position }, size: { ...bounds.size } },
      expiresAt: Date.now() + 2_000
    });
    setSessions((current) => current.map((session) => session.id === id
      ? { ...session, position: bounds.position, size: bounds.size }
      : session));
    terminalApi.setBounds(id, bounds);
  }, [terminalApi]);

  const toggleSessionFullscreen = useCallback((id: string): void => {
    if (fullscreenSessionId === id) {
      // Exit fullscreen: only update state, no bounds persistence
      // Note: Camera position is preserved intentionally (BUG 3 mitigation).
      // If the user panned/zoomed during fullscreen, the camera stays where they left it.
      setFullscreenSessionId(null);
    } else {
      // Enter fullscreen: exit current fullscreen first if switching sessions (BUG 2)
      if (fullscreenSessionId !== null) {
        setFullscreenSessionId(null);
      }
      setFullscreenSessionId(id);
    }
  }, [fullscreenSessionId]);

  useEffect(() => {
    if (fullscreenSessionId && !sessions.some((session) => session.id === fullscreenSessionId)) {
      setFullscreenSessionId(null);
    }
  }, [fullscreenSessionId, sessions]);

  const moveVisibleSession = duoGuest ? terminalApi.setBounds : changeSessionBounds;
  const previousBorderSkin = useRef<AppSettings["terminalBorderSkin"] | null>(null);
  useEffect(() => {
    if (!ready) return;
    if (duoGuest) { previousBorderSkin.current = null; return; }
    const previous = previousBorderSkin.current;
    previousBorderSkin.current = settings.terminalBorderSkin;
    // Expand only when entering pixel styling; preserve restored and manually resized bounds.
    if (previous === null || previous === settings.terminalBorderSkin
      || isPixelSkinThemeId(previous) || isPixelSkinPackId(previous)
      || !(isPixelSkinThemeId(settings.terminalBorderSkin)
      || isPixelSkinPackId(settings.terminalBorderSkin))) return;
    const expanded = expandedPixelSkinCardBounds(sessions);
    for (const { id, bounds } of expanded) changeSessionBounds(id, bounds);
    const active = expanded.find(({ id }) => id === activeSessionId);
    if (active && !isHomeCamera.current) setCamera(focusCamera(active.bounds.position, active.bounds.size));
  }, [activeSessionId, changeSessionBounds, duoGuest, ready, sessions, settings.terminalBorderSkin]);

  const changePluginCanvasBounds = useCallback((id: string, bounds: SessionBounds): void => {
    const pluginCanvas = settingsRef.current.pluginCanvas.map((instance) => instance.id === id
      ? { ...instance, position: bounds.position, size: bounds.size }
      : instance);
    settingsRef.current = { ...settingsRef.current, pluginCanvas };
    setSettings((current) => ({ ...current, pluginCanvas }));
    void saveSettings({ pluginCanvas });
  }, [saveSettings]);

  const changeBrowserBounds = useCallback((browserCanvas: BrowserCanvasState): void => {
    browserCanvasRef.current = browserCanvas;
    settingsRef.current = { ...settingsRef.current, browserCanvas };
    setSettings((current) => ({ ...current, browserCanvas }));
    void saveSettings({ browserCanvas });
  }, [saveSettings]);

  const createCanvasRegion = useCallback((region: CanvasRegion): void => {
    const canvasRegions = [...settingsRef.current.canvasRegions, region];
    settingsRef.current = { ...settingsRef.current, canvasRegions };
    setSettings((current) => ({ ...current, canvasRegions }));
    void saveSettings({ canvasRegions });
  }, [saveSettings]);

  const changeCanvasRegion = useCallback((region: CanvasRegion): void => {
    const canvasRegions = settingsRef.current.canvasRegions.map((candidate) => candidate.id === region.id ? region : candidate);
    settingsRef.current = { ...settingsRef.current, canvasRegions };
    setSettings((current) => ({ ...current, canvasRegions }));
    void saveSettings({ canvasRegions });
  }, [saveSettings]);

  const createStickyNote = useCallback((note: StickyNote): void => {
    const stickyNotes = [...settingsRef.current.stickyNotes, note];
    settingsRef.current = { ...settingsRef.current, stickyNotes };
    setSettings((current) => ({ ...current, stickyNotes }));
    void saveSettings({ stickyNotes });
  }, [saveSettings]);

  const changeStickyNoteBounds = useCallback((id: string, bounds: SessionBounds): void => {
    const stickyNotes = settingsRef.current.stickyNotes.map((note) => note.id === id
      ? { ...note, position: bounds.position, size: bounds.size }
      : note);
    settingsRef.current = { ...settingsRef.current, stickyNotes };
    setSettings((current) => ({ ...current, stickyNotes }));
    void saveSettings({ stickyNotes });
  }, [saveSettings]);

  const changeStickyNoteText = useCallback((id: string, text: string): void => {
    const stickyNotes = settingsRef.current.stickyNotes.map((note) => note.id === id ? { ...note, text } : note);
    settingsRef.current = { ...settingsRef.current, stickyNotes };
    setSettings((current) => ({ ...current, stickyNotes }));
    void saveSettings({ stickyNotes });
  }, [saveSettings]);

  const deleteStickyNote = useCallback((id: string): void => {
    const stickyNotes = settingsRef.current.stickyNotes.filter((note) => note.id !== id);
    settingsRef.current = { ...settingsRef.current, stickyNotes };
    setSettings((current) => ({ ...current, stickyNotes }));
    void saveSettings({ stickyNotes });
  }, [saveSettings]);

  const changeCanvasRegionBounds = useCallback((
    id: string,
    bounds: SessionBounds,
    interaction: "move" | "resize"
  ): void => {
    const previous = settingsRef.current.canvasRegions.find((region) => region.id === id);
    if (!previous) return;
    const canvasRegions = settingsRef.current.canvasRegions.map((region) => region.id === id
      ? { ...region, position: bounds.position, size: bounds.size }
      : region);
    const patch: Partial<AppSettings> = { canvasRegions };

    if (interaction === "move") {
      const delta = {
        x: bounds.position.x - previous.position.x,
        y: bounds.position.y - previous.position.y
      };
      if (delta.x !== 0 || delta.y !== 0) {
        // The visible cards may be a host's selection or an entirely different guest workspace.
        for (const session of sessions) {
          if (boundsInsideRegion(session, previous)) moveVisibleSession(session.id, translateBounds(session, delta));
        }
        const pluginCanvas = settingsRef.current.pluginCanvas.map((instance) => {
          if (!boundsInsideRegion(instance, previous)) return instance;
          const moved = translateBounds(instance, delta);
          return { ...instance, ...moved };
        });
        const currentBrowser = settingsRef.current.browserCanvas;
        const browserCanvas = currentBrowser && boundsInsideRegion(currentBrowser, previous)
          ? translateBounds(currentBrowser, delta)
          : currentBrowser;
        const stickyNotes = settingsRef.current.stickyNotes.map((note) => boundsInsideRegion(note, previous)
          ? { ...note, ...translateBounds(note, delta) }
          : note);
        const fileCards = settingsRef.current.fileCards.map((card) => boundsInsideRegion(card, previous)
          ? { ...card, ...translateBounds(card, delta) }
          : card);
        for (const material of materialsRef.current) {
          if (boundsInsideRegion(material, previous)) materials.setBounds(material.id, translateBounds(material, delta));
        }

        patch.pluginCanvas = pluginCanvas;
        patch.browserCanvas = browserCanvas;
        patch.stickyNotes = stickyNotes;
        patch.fileCards = fileCards;
        browserCanvasRef.current = browserCanvas;
      }
    }

    settingsRef.current = { ...settingsRef.current, ...patch };
    setSettings((current) => ({ ...current, ...patch }));
    void saveSettings(patch);
  }, [materials, moveVisibleSession, saveSettings, sessions]);

  const reportMaterialsAdded = useCallback((result: MaterialsAddResult): void => {
    if (!addResultNeedsNotice(result)) return;
    const locale = settingsRef.current.locale;
    if (result.rejected.length > 0) {
      const details = result.rejected
        .map((rejection) => `${rejection.name}: ${t(locale, materialRejectionKey(rejection.reason))}`)
        .join("; ");
      showToast(result.rejected.every((rejection) => rejection.reason === "empty-clipboard")
        ? t(locale, "materialsEmptyClipboard")
        : `${t(locale, "materialsNotAdded")} — ${details}`);
      return;
    }
    const existing = materialsRef.current.find((material) => material.id === result.existing[0]);
    showToast(t(locale, "materialsAlreadyOnCanvas"));
    if (existing) {
      isHomeCamera.current = false;
      setCamera(focusCamera(existing.position, existing.size));
    }
  }, [showToast]);

  const reportMaterialsFailure = useCallback((): void => {
    showToast(t(settingsRef.current.locale, "materialsFailed"));
  }, [showToast]);

  const addMaterialFiles = useCallback((files: File[], point: Point): void => {
    void materials.addFiles(files, point).then(reportMaterialsAdded, reportMaterialsFailure);
  }, [materials, reportMaterialsAdded, reportMaterialsFailure]);

  const pickMaterials = useCallback((point: Point): void => {
    void materials.pick(point).then(reportMaterialsAdded, reportMaterialsFailure);
  }, [materials, reportMaterialsAdded, reportMaterialsFailure]);

  const pasteMaterials = useCallback((point: Point): void => {
    void materials.paste(point).then(reportMaterialsAdded, reportMaterialsFailure);
  }, [materials, reportMaterialsAdded, reportMaterialsFailure]);

  const removeMaterial = useCallback((id: string): void => {
    void materials.remove(id).catch(reportMaterialsFailure);
  }, [materials, reportMaterialsFailure]);

  const runMaterialCommand = useCallback((id: string, command: MaterialCommand): void => {
    const locale = settingsRef.current.locale;
    const fail = (reason: Parameters<typeof materialFailureKey>[0]): void => {
      const key = materialFailureKey(reason);
      if (key) showToast(t(locale, key));
    };
    if (command === "reveal") {
      void materials.reveal(id).catch(reportMaterialsFailure);
    } else if (command === "copy-path") {
      const location = materialsRef.current.find((material) => material.id === id)?.location;
      if (!location) return;
      window.canvasTTY.clipboard.writeText(location);
      showToast(t(locale, "materialPathCopied"));
    } else if (command === "pin") {
      void materials.pinVersion(id).then((result) => {
        if (!result.ok) fail(result.reason);
      }, reportMaterialsFailure);
    } else {
      const request = command === "relink" ? materials.relink(id) : materials.acceptMove(id);
      void request.then((result) => {
        if (!result.ok) fail(result.reason);
      }, reportMaterialsFailure);
    }
  }, [materials, reportMaterialsFailure, showToast]);

  const addRemark = useCallback(async (draft: RemarkDraft): Promise<boolean> => {
    const locale = settingsRef.current.locale;
    const fail = (reason: Parameters<typeof materialFailureKey>[0]): void => {
      const key = materialFailureKey(reason);
      if (key) showToast(t(locale, key));
    };
    const result = await materials.addRemark(draft);
    if (!result.ok) {
      fail(result.reason);
      return false;
    }
    showToast(t(locale, "remarkAdded"));
    return true;
  }, [materials, showToast]);

  const updateRemark = useCallback(async (id: string, patch: RemarkPatch): Promise<RemarkResult> => {
    const locale = settingsRef.current.locale;
    const fail = (reason: Parameters<typeof materialFailureKey>[0]): void => {
      const key = materialFailureKey(reason);
      if (key) showToast(t(locale, key));
    };
    const result = await materials.updateRemark(id, patch);
    if (!result.ok) fail(result.reason);
    return result;
  }, [materials, showToast]);

  const deleteRemark = useCallback((id: string): Promise<void> => (
    materials.deleteRemark(id)
  ), [materials]);

  const remarkAction = useCallback((remarkId: string, action: "delete" | "send"): void => {
    if (action === "delete") {
      void deleteRemark(remarkId).catch(() => showToast(t(settingsRef.current.locale, "materialFailureUnavailable")));
    } else if (action === "send") {
      const remark = materials.snapshot.remarks.find((candidate) => candidate.id === remarkId);
      if (remark && remarkNeedsWork(remark)) setHandoffRemarkIds([remarkId]);
    }
  }, [deleteRemark, materials.snapshot.remarks, showToast]);

  const sendMaterialRemarks = useCallback((materialId: string): void => {
    setHandoffRemarkIds(materials.snapshot.remarks
      .filter((remark) => remark.target.materialId === materialId && remarkNeedsWork(remark))
      .map((remark) => remark.id));
  }, [materials.snapshot.remarks]);

  const sendAllRemarks = useCallback((): void => {
    setHandoffRemarkIds(materials.snapshot.remarks.filter(remarkNeedsWork).map((remark) => remark.id));
  }, [materials.snapshot.remarks]);

  const deleteCanvasRegion = useCallback((id: string): void => {
    const canvasRegions = settingsRef.current.canvasRegions.filter((region) => region.id !== id);
    settingsRef.current = { ...settingsRef.current, canvasRegions };
    setSettings((current) => ({ ...current, canvasRegions }));
    void saveSettings({ canvasRegions });
  }, [saveSettings]);

  const updateFileCardRuntime = useCallback((
    id: string,
    update: (state: FileCardRuntimeState) => Partial<FileCardRuntimeState>
  ): void => {
    setFileCardRuntime((current) => {
      const base = current[id] ?? EMPTY_FILE_CARD_RUNTIME;
      return { ...current, [id]: { ...base, ...update(base) } };
    });
  }, []);

  const writeFileCards = useCallback((fileCards: FileCard[]): void => {
    // Local navigation already owns its asynchronous read. Remote changes are
    // detected separately and must register a root on this participant too.
    for(const card of fileCards)fileRuntimeSpecs.current.set(card.id,JSON.stringify([card.root,card.folderPath,card.activeFile,card.expandedFolders]));
    settingsRef.current = { ...settingsRef.current, fileCards };
    setSettings((current) => ({ ...current, fileCards }));
    void saveSettings({ fileCards });
  }, [saveSettings]);

  const updateFileCard = useCallback((id: string, patch: Partial<FileCard>): void => {
    writeFileCards(settingsRef.current.fileCards.map((card) => (
      card.id === id ? { ...card, ...patch } : card
    )));
  }, [writeFileCards]);

  /** Releases a card's currently registered root, if any. Safe to call when none. */
  const releaseFileCardRoot = useCallback((id: string): void => {
    const rootId = fileCardRuntimeRef.current[id]?.root?.rootId ?? null;
    if (rootId) void window.canvasTTY.files.closeRoot(rootId).catch(() => undefined);
  }, []);

  const loadFileRoot = useCallback(async (id: string, descriptor: FileRootDescriptor, request: symbol): Promise<void> => {
    const stillOwned = (): boolean => fileRootRequests.current[id] === request
      && settingsRef.current.fileCards.some((card) => card.id === id);
    const releaseIfStale = (): boolean => {
      if (stillOwned()) return false;
      void window.canvasTTY.files.closeRoot(descriptor.rootId).catch(() => undefined);
      return true;
    };
    updateFileCardRuntime(id, () => ({
      root: descriptor,
      rootUnavailable: !descriptor.available,
      loading: descriptor.available,
      error: null,
      entries: [],
      childrenByDirectory: {},
      readResult: null,
      quickOpenQuery: "",
      quickOpenResults: []
    }));
    if (!descriptor.available) return;
    try {
      const entries = await window.canvasTTY.files.list(descriptor.rootId, "");
      if (releaseIfStale()) return;
      updateFileCardRuntime(id, () => ({ entries, loading: false }));
    } catch (error) {
      if (releaseIfStale()) return;
      updateFileCardRuntime(id, () => ({ loading: false, error: fileErrorMessage(error) }));
    }
  }, [updateFileCardRuntime]);

  const chooseFileFolder = useCallback((id: string): void => {
    const state = duoWorkspace.get().reply?.state;
    if (state && state.role !== "idle" && (state.role === "guest" || state.demo) && state.sharedFolders !== undefined) {
      return;
    }
    const request = Symbol();
    // A pending picker leaves the current registration, list and preview owned by the card.
    fileFolderPickers.current[id] = request;
    const ownsPicker = (): boolean => fileFolderPickers.current[id] === request
      && settingsRef.current.fileCards.some(card => card.id === id);
    void (async () => {
      try {
        const descriptor = await window.canvasTTY.files.openFolder();
        if (!descriptor) return;
        // A superseded or closed card no longer owns this newly registered root.
        if (!ownsPicker()) {
          void window.canvasTTY.files.closeRoot(descriptor.rootId).catch(() => undefined);
          return;
        }
        fileRootRequests.current[id] = request;
        releaseFileCardRoot(id);
        fileReadSequence.current[id] = (fileReadSequence.current[id] ?? 0) + 1;
        fileSearchSequence.current[id] = (fileSearchSequence.current[id] ?? 0) + 1;
        updateFileCard(id, {
          root: { rootType: "folder" },
          label: descriptor.label,
          folderPath: descriptor.folderPath ?? null,
          activeFile: null,
          expandedFolders: []
        });
        await loadFileRoot(id, descriptor, request);
      } catch (error) {
        if (ownsPicker()) updateFileCardRuntime(id, () => ({ error: fileErrorMessage(error) }));
      } finally {
        if (fileFolderPickers.current[id] === request) delete fileFolderPickers.current[id];
      }
    })();
  }, [loadFileRoot, releaseFileCardRoot, updateFileCard, updateFileCardRuntime]);

  const navigateFileFolder = useCallback((id: string, path: string, initialFolder = false): void => {
    if (!initialFolder) delete fileFolderPickers.current[id];
    const request = Symbol();
    fileRootRequests.current[id] = request;
    updateFileCardRuntime(id, () => ({ loading: true, error: null }));
    void (async () => {
      try {
        const descriptor = await window.canvasTTY.files.registerRoot({ rootType: "folder", folderPath: path });
        if (fileRootRequests.current[id] !== request || !settingsRef.current.fileCards.some(card => card.id === id)) {
          if (descriptor) void window.canvasTTY.files.closeRoot(descriptor.rootId);
          return;
        }
        if (!descriptor) throw new Error(settingsRef.current.locale === "ru" ? "Не удалось открыть папку. Проверьте путь и доступ." : "Cannot open folder. Check path and permissions.");
        releaseFileCardRoot(id);
        fileReadSequence.current[id] = (fileReadSequence.current[id] ?? 0) + 1;
        fileSearchSequence.current[id] = (fileSearchSequence.current[id] ?? 0) + 1;
        updateFileCard(id, { root: { rootType: "folder" }, label: descriptor.label, folderPath: descriptor.folderPath ?? path, activeFile: null, expandedFolders: [] });
        await loadFileRoot(id, descriptor, request);
      } catch (error) {
        if (fileRootRequests.current[id] === request
          && settingsRef.current.fileCards.some((card) => card.id === id)) {
          updateFileCardRuntime(id, () => ({ loading: false, error: fileErrorMessage(error) }));
        }
      }
    })();
  }, [loadFileRoot, releaseFileCardRoot, updateFileCard, updateFileCardRuntime]);

  const openFileDirectory = useCallback((id: string, relativePath: string): void => {
    const root = fileCardRuntimeRef.current[id]?.root;
    if (!root) return;
    void window.canvasTTY.files.resolvePath(root.rootId, relativePath).then(path => {
      if (fileCardRuntimeRef.current[id]?.root?.rootId === root.rootId) navigateFileFolder(id, path);
    }).catch(error => updateFileCardRuntime(id, () => ({ error: fileErrorMessage(error) })));
  }, [navigateFileFolder, updateFileCardRuntime]);

  const placeFileOnCanvas = useCallback((id: string, relativePath: string): void => {
    const root = fileCardRuntimeRef.current[id]?.root;
    const card = settingsRef.current.fileCards.find(card => card.id === id);
    if (!root || !card) return;
    void (async () => {
      const path = await window.canvasTTY.files.resolvePath(root.rootId, relativePath);
      const point = { x: card.position.x + card.size.width + 32, y: card.position.y + 120 };
      const result = await window.canvasTTY.materials.addPaths([path], point);
      if (result.rejected.length) throw new Error(settingsRef.current.locale === "ru" ? "Не удалось открыть файл на холсте." : "Could not open file on canvas.");
      const snapshot = await window.canvasTTY.materials.snapshot();
      const material = snapshot.materials.find(item => item.id === (result.added[0] ?? result.existing[0]));
      if (material) { isHomeCamera.current = false; setCamera(focusCamera(material.position, material.size, FILE_CARD_FOCUS_ZOOM)); }
    })().catch(error => showToast(fileErrorMessage(error)));
  }, [showToast]);

  const openFile = useCallback((id: string, relativePath: string): void => {
    const runtime = fileCardRuntimeRef.current[id];
    const root = runtime?.root ?? null;
    if (!root || runtime?.rootUnavailable) return;
    updateFileCard(id, { activeFile: relativePath });
    // Clear the binding so a still-in-flight read cannot render the previous file.
    updateFileCardRuntime(id, () => ({ readResult: null, loading: true, error: null }));
    const sequence = (fileReadSequence.current[id] ?? 0) + 1;
    fileReadSequence.current[id] = sequence;
    void window.canvasTTY.files.read(root.rootId, relativePath).then(
      (result) => {
        if (fileReadSequence.current[id] !== sequence) return;
        updateFileCardRuntime(id, () => ({
          loading: false,
          readResult: { relativePath, result }
        }));
      },
      (error: unknown) => {
        if (fileReadSequence.current[id] !== sequence) return;
        updateFileCardRuntime(id, () => ({
          loading: false,
          readResult: null,
          error: fileErrorMessage(error)
        }));
      }
    );
  }, [updateFileCard, updateFileCardRuntime]);

  const quickOpenFiles = useCallback((id: string, query: string): void => {
    updateFileCardRuntime(id, () => ({ quickOpenQuery: query }));
    const sequence = (fileSearchSequence.current[id] ?? 0) + 1;
    fileSearchSequence.current[id] = sequence;
    const runtime = fileCardRuntimeRef.current[id];
    const root = runtime?.root ?? null;
    if (query.trim() === "" || !root || runtime?.rootUnavailable) {
      updateFileCardRuntime(id, () => ({ quickOpenResults: [], loading: false }));
      return;
    }
    updateFileCardRuntime(id, () => ({ loading: true, quickOpenResults: [], error: null }));
    void window.canvasTTY.files.search(root.rootId, query).then(
      (result) => {
        if (fileSearchSequence.current[id] !== sequence) return;
        updateFileCardRuntime(id, () => ({
          loading: false,
          quickOpenResults: matchQuickOpen(result.relativePaths, query)
        }));
      },
      (error: unknown) => {
        if (fileSearchSequence.current[id] !== sequence) return;
        updateFileCardRuntime(id, () => ({ loading: false, error: fileErrorMessage(error) }));
      }
    );
  }, [updateFileCardRuntime]);

  /**
   * Re-registers one persisted Files card's root on launch. A session root is
   * resolved through its session id; a folder root is reopened by its persisted
   * canonical path. A null/unavailable registration shows the explicit
   * unavailable state and reads nothing; a card that never chose a root stays in
   * the root-selection state instead.
   */
  const restoreFileCard = useCallback(async (card: FileCard): Promise<void> => {
    const request = Symbol();
    delete fileFolderPickers.current[card.id];
    fileRootRequests.current[card.id] = request;
    const reference = fileCardToRootReference(card);
    if (!reference) {
      updateFileCardRuntime(card.id, () => ({ ...EMPTY_FILE_CARD_RUNTIME }));
      return;
    }
    const stillOpen = (): boolean => fileRootRequests.current[card.id] === request
      && settingsRef.current.fileCards.some((candidate) => candidate.id === card.id);
    const releaseRoot = (rootId: string): void => {
      void window.canvasTTY.files.closeRoot(rootId).catch(() => undefined);
    };
    let descriptor: FileRootDescriptor | null = null;
    try {
      descriptor = await window.canvasTTY.files.registerRoot(reference);
    } catch (error) {
      if (!stillOpen()) return;
      updateFileCardRuntime(card.id, () => ({
        ...EMPTY_FILE_CARD_RUNTIME,
        rootUnavailable: true,
        error: fileErrorMessage(error)
      }));
      return;
    }
    if (!stillOpen()) {
      if (descriptor) releaseRoot(descriptor.rootId);
      return;
    }
    if (!isFileRootUsable(descriptor)) {
      updateFileCardRuntime(card.id, () => ({ ...EMPTY_FILE_CARD_RUNTIME, rootUnavailable: true }));
      return;
    }
    const root = descriptor;
    updateFileCardRuntime(card.id, () => ({ ...EMPTY_FILE_CARD_RUNTIME, root, loading: true }));
    try {
      const entries = await window.canvasTTY.files.list(root.rootId, "");
      if (!stillOpen()) {
        releaseRoot(root.rootId);
        return;
      }
      updateFileCardRuntime(card.id, () => ({ entries, loading: false }));
    } catch (error) {
      if (!stillOpen()) {
        releaseRoot(root.rootId);
        return;
      }
      updateFileCardRuntime(card.id, () => ({ loading: false, error: fileErrorMessage(error) }));
      return;
    }
    for (const folder of card.expandedFolders) {
      try {
        const children = await window.canvasTTY.files.list(root.rootId, folder);
        if (!stillOpen()) {
          releaseRoot(root.rootId);
          return;
        }
        updateFileCardRuntime(card.id, (state) => ({
          childrenByDirectory: { ...state.childrenByDirectory, [folder]: children }
        }));
      } catch {
        if (!stillOpen()) {
          releaseRoot(root.rootId);
          return;
        }
        // A folder that disappeared stays unloaded; the rest of the tree restores.
      }
    }
    if (card.activeFile) {
      const relativePath = card.activeFile;
      updateFileCardRuntime(card.id, () => ({ loading: true }));
      try {
        const result = await window.canvasTTY.files.read(root.rootId, relativePath);
        if (!stillOpen()) {
          releaseRoot(root.rootId);
          return;
        }
        updateFileCardRuntime(card.id, () => ({
          loading: false,
          readResult: { relativePath, result }
        }));
      } catch (error) {
        if (!stillOpen()) {
          releaseRoot(root.rootId);
          return;
        }
        updateFileCardRuntime(card.id, () => ({
          loading: false,
          readResult: null,
          error: fileErrorMessage(error)
        }));
      }
    }
  }, [updateFileCardRuntime]);

  useEffect(() => {
    if (!ready) return;
    const workspace = documentId || "local";
    if(fileRuntimeWorkspace.current!==workspace){fileRuntimeWorkspace.current=workspace;fileRuntimeSpecs.current.clear();}
    const ids=new Set(settings.fileCards.map(card=>card.id));
    for(const id of fileRuntimeSpecs.current.keys())if(!ids.has(id)){
      fileRuntimeSpecs.current.delete(id);delete fileRootRequests.current[id];delete fileFolderPickers.current[id];releaseFileCardRoot(id);
      setFileCardRuntime(current=>{const next={...current};delete next[id];return next;});
    }
    for(const card of settings.fileCards){
      const spec=JSON.stringify([card.root,card.folderPath,card.activeFile,card.expandedFolders]);
      if(fileRuntimeSpecs.current.get(card.id)===spec)continue;
      fileRuntimeSpecs.current.set(card.id,spec);releaseFileCardRoot(card.id);void restoreFileCard(card);
    }
  }, [ready, settings.fileCards, documentId, releaseFileCardRoot, restoreFileCard]);

  const changeFileCardBounds = useCallback((id: string, bounds: SessionBounds): void => {
    updateFileCard(id, { position: bounds.position, size: bounds.size });
  }, [updateFileCard]);

  const closeFileCard = useCallback((id: string): void => {
    const rootId = fileCardRuntimeRef.current[id]?.root?.rootId ?? null;
    delete fileSearchSequence.current[id];
    delete fileReadSequence.current[id];
    delete fileRootRequests.current[id];
    delete fileFolderPickers.current[id];
    setFileCardRuntime((current) => {
      if (!(id in current)) return current;
      const next = { ...current };
      delete next[id];
      return next;
    });
    writeFileCards(settingsRef.current.fileCards.filter((card) => card.id !== id));
    if (rootId) void window.canvasTTY.files.closeRoot(rootId).catch(() => undefined);
  }, [writeFileCards]);

  const focusFileCard = useCallback((id: string): void => {
    const card = settingsRef.current.fileCards.find((candidate) => candidate.id === id);
    if (!card) return;
    setActiveSessionId(null);
    setBrowserSelected(false);
    isHomeCamera.current = false;
    setCamera(focusCamera(card.position, card.size, FILE_CARD_FOCUS_ZOOM));
  }, []);

  const openFilesCard = useCallback((position?: Point): void => {
    const id = crypto.randomUUID();
    const size = { width: 780, height: 520 };
    const homeSize = homeGridPixelSize(settings.homeGridSize);
    const addCard = (folder?: FileRootDescriptor & { folderPath: string }): void => {
      const current = settingsRef.current.fileCards;
      const index = current.length;
      const card: FileCard = {
        id,
        root: { rootType: "folder" },
        label: folder?.label ?? null,
        folderPath: folder?.folderPath ?? null,
        activeFile: null,
        expandedFolders: [],
        position: position
          ? centeredWindowPosition(position, size)
          : { x: homeSize.width + 160 + (index % 2) * 820, y: Math.floor(index / 2) * 560 + 20 },
        size
      };
      writeFileCards([...current, card]);
      if (folder) {
        const request = Symbol();
        fileRootRequests.current[id] = request;
        void loadFileRoot(id, folder, request);
      } else {
        setFileCardRuntime((previous) => ({ ...previous, [id]: EMPTY_FILE_CARD_RUNTIME }));
      }
      setActiveSessionId(null);
      setBrowserSelected(false);
      isHomeCamera.current = false;
      setCamera(focusCamera(card.position, card.size, FILE_CARD_FOCUS_ZOOM));
    };

    const duoState = duoWorkspace.get().reply?.state;
    if (duoState && duoState.role !== "idle" && (duoState.role === "guest" || duoState.demo) && duoState.sharedFolders !== undefined) {
      const firstShared = duoState.sharedFolders[0];
      if (!firstShared) {
        showToast(settingsRef.current.locale === "ru" ? "Хост не открыл ни одной папки" : "No host folders shared");
        return;
      }
      const stillShared = (): boolean => {
        const current = duoWorkspace.get().reply?.state;
        return current?.workspaceId === duoState.workspaceId && current?.role === duoState.role
          && current.demo === duoState.demo && current.manage === duoState.manage
          && current.sharedFolders?.some(folder => folder.path === firstShared.path) === true;
      };
      void registerSharedFolderForFileCard(firstShared.path, window.canvasTTY.files, stillShared).then(folder => {
        if (!stillShared()) {
          if (folder) void window.canvasTTY.files.closeRoot(folder.rootId).catch(() => undefined);
          return;
        }
        if (folder) addCard(folder);
        else showToast(settingsRef.current.locale === "ru" ? "Не удалось открыть общую папку." : "Cannot open the shared folder.");
      }).catch(error => {
        if (stillShared()) showToast(fileErrorMessage(error));
      });
      return;
    }
    addCard();
    void window.canvasTTY.files.locations().then(locations => {
      const home = locations.find(place => place.kind === "home") ?? locations[0];
      if (home && settingsRef.current.fileCards.some(card => card.id === id) && !fileRootRequests.current[id]) navigateFileFolder(id, home.path, true);
    }).catch(error => updateFileCardRuntime(id, () => ({ error: fileErrorMessage(error) })));
  }, [settings.homeGridSize, writeFileCards, loadFileRoot, navigateFileFolder, updateFileCardRuntime, showToast]);

  const disposePluginCanvas = useCallback((id: string): void => {
    void saveSettings({ pluginCanvas: settingsRef.current.pluginCanvas.filter((instance) => instance.id !== id) });
  }, [saveSettings]);

  const focusPluginCanvas = useCallback((id: string): void => {
    const instance = settings.pluginCanvas.find((candidate) => candidate.id === id);
    if (!instance) return;
    setActiveSessionId(null);
    setBrowserSelected(false);
    isHomeCamera.current = false;
    setCamera(focusCamera(instance.position, instance.size, PLUGIN_CANVAS_FOCUS_ZOOM));
  }, [settings.pluginCanvas]);

  const openBrowser = useCallback(async (url?: string, requestedCenter?: Point): Promise<void> => {
    const browserApi = window.canvasTTY.browser;
    if (!browserApi) throw new Error(t(settings.locale, "browserRestartRequired"));
    const existingBrowserCanvas = browserCanvasRef.current;
    const homeSize = homeGridPixelSize(settings.homeGridSize);
    const browserCanvas = existingBrowserCanvas ?? {
      position: requestedCenter
        ? centeredWindowPosition(requestedCenter, { width: 920, height: 620 })
        : {
            x: homeSize.width + 160 + ((sessions.length + settings.pluginCanvas.length) % 2) * 760,
            y: Math.floor((sessions.length + settings.pluginCanvas.length) / 2) * 500 + 20
          },
      size: { width: 920, height: 620 }
    };
    const snapshot = await browserApi.open(url);
    setBrowser(snapshot);
    if (!existingBrowserCanvas) {
      browserCanvasRef.current = browserCanvas;
      try {
        await persistSettings({ browserCanvas });
      } catch (error) {
        browserCanvasRef.current = existingBrowserCanvas;
        throw error;
      }
    }
    setSettingsOpen(false);
    setActiveSessionId(null);
    setBrowserSelected(true);
    isHomeCamera.current = false;
    setCamera(focusCamera(browserCanvas.position, browserCanvas.size));
  }, [persistSettings, sessions.length, settings.homeGridSize, settings.locale, settings.pluginCanvas.length]);

  const createMascot = useCallback(async (file: File): Promise<void> => {
    if (!agentAvailability?.codex) throw new Error(settings.locale === "ru" ? "Codex CLI недоступен." : "Codex CLI is unavailable.");
    // The creation button explicitly describes its YOLO launch to the person.
    await acknowledgeDanger("codex");
    if (!settingsRef.current.browserAgentAccess) await saveSettings({ browserAgentAccess: true });
    const launch = await window.canvasTTY.mascots.start(new Uint8Array(await file.arrayBuffer()));
    try {
      const session = await createSession("codex", "yolo", launch.cwd, undefined, "agent", undefined, undefined,
        { initialPrompt: launch.prompt, initialImagePath: launch.imagePath });
      if (session.status === "failed") throw new Error(session.failureDetails ?? "Codex did not start.");
      await window.canvasTTY.mascots.link(launch.project.id, session.id);
      setSettingsOpen(false);
    } catch (cause) {
      await window.canvasTTY.mascots.fail(launch.project.id, cause instanceof Error ? cause.message : String(cause));
      throw cause;
    }
    try { await openBrowser(launch.previewUrl); }
    catch (cause) { showToast(cause instanceof Error ? cause.message : String(cause)); }
  }, [agentAvailability?.codex, acknowledgeDanger, createSession, openBrowser, saveSettings, settings.locale, showToast]);

  useEffect(() => {
    return window.canvasTTY.plugins.onBrowserOpenRequested((request) => {
      void pluginBrowserOpenQueueRef.current.enqueue(() => openBrowser(request.url)).then(
        () => window.canvasTTY.plugins.completeBrowserOpen({ requestId: request.requestId, ok: true }),
        (error: unknown) => {
          const message = error instanceof Error ? error.message : t(settings.locale, "browserActionFailed");
          showToast(message);
          return window.canvasTTY.plugins.completeBrowserOpen({ requestId: request.requestId, ok: false, error: message });
        }
      ).catch(() => undefined);
    });
  }, [openBrowser, settings.locale, showToast]);

  useEffect(() => window.canvasTTY.evenG2.onOpenBrowser(requestId => {
    void openBrowser().then(
      () => window.canvasTTY.evenG2.completeOpenBrowser(requestId, true),
      () => window.canvasTTY.evenG2.completeOpenBrowser(requestId, false)
    );
  }), [openBrowser]);

  const openBrowserFromUi = useCallback((position?: Point): void => {
    void openBrowser(undefined, position).catch((error: unknown) => {
      showToast(error instanceof Error ? error.message : t(settings.locale, "browserActionFailed"));
    });
  }, [openBrowser, settings.locale, showToast]);

  const openTerminalUrl = useCallback(async (url: string): Promise<void> => {
    try {
      const safeUrl = normalizeExternalUrl(url);
      if (settings.terminalLinkOpenMode === "canvas") {
        await openBrowser(safeUrl);
      } else if (settings.terminalLinkOpenMode === "external") {
        await window.canvasTTY.external.openUrl(safeUrl);
      } else {
        setPendingTerminalUrl(safeUrl);
      }
    } catch (error) {
      showToast(error instanceof Error ? error.message : t(settings.locale, "browserActionFailed"));
    }
  }, [openBrowser, settings.locale, settings.terminalLinkOpenMode, showToast]);

  const closeBrowser = useCallback(async (): Promise<void> => {
    try {
      const browserApi = window.canvasTTY.browser;
      if (!browserApi) return;
      await browserApi.close();
      browserCanvasRef.current = null;
      await saveSettings({ browserCanvas: null });
      setBrowserSelected(false);
    } catch (error) {
      showToast(error instanceof Error ? error.message : t(settings.locale, "browserActionFailed"));
    }
  }, [saveSettings, settings.locale, showToast]);

  const focusBrowser = useCallback((): void => {
    if (!settings.browserCanvas) return;
    setActiveSessionId(null);
    setBrowserSelected(true);
    isHomeCamera.current = false;
    setCamera(focusCamera(settings.browserCanvas.position, settings.browserCanvas.size));
  }, [settings.browserCanvas]);

  const disposeSession = useCallback((id: string, keepEnvironmentData?: boolean): void => {
    void terminalApi.dispose(id, keepEnvironmentData === undefined ? undefined : { keepEnvironmentData }).catch(error => showToast(String(error)));
    setCloseRequestedSessionId((current) => current === id ? null : current);
    setFullscreenSessionId((current) => current === id ? null : current);
    if (duoGuest) return;
    setSessions((current) => current.filter((session) => session.id !== id));
    setSettings((current) => {
      if (!current.terminalBackgroundOverrides[id]) return current;
      const { [id]: _, ...rest } = current.terminalBackgroundOverrides;
      return { ...current, terminalBackgroundOverrides: rest };
    });
    setActiveSessionId((current) => current === id ? null : current);
    setRenamingSessionId((current) => current === id ? null : current);
  }, [duoGuest, showToast, terminalApi]);

  const focusSession = useCallback((session: Pick<SessionSnapshot, "id" | "position" | "size">): void => {
    setBrowserSelected(false);
    setActiveSessionId(session.id);
    isHomeCamera.current = false;
    setCamera(focusCamera(session.position, session.size));
  }, []);

  const resumeHistory = useCallback(async (item: AgentChatHistoryItem, center: Point): Promise<SessionSnapshot> => {
    const current = settingsRef.current;
    const pixelSkin = isPixelSkinThemeId(current.terminalBorderSkin) || isPixelSkinPackId(current.terminalBorderSkin);
    const size = pixelSkin ? PIXEL_SKIN_CARD_SIZE : DEFAULT_SESSION_SIZE;
    const position = centeredWindowPosition(center, size);
    const result = await window.canvasTTY.agentChatHistory.resume(item.provider, item.id, position);
    if ("error" in result) throw new Error(result.error.message);
    const { session, reused: alreadyOpen } = result;
    const sized = pixelSkin && !alreadyOpen ? { ...session, size: { ...size } } : session;
    if (pixelSkin && !alreadyOpen) window.canvasTTY.terminal.setBounds(session.id, { position: session.position, size });
    if (duoWorkspace.get().reply?.state.role !== "guest") sessionsRef.current = upsertSnapshot(sessionsRef.current, sized);
    setSessions((sessions) => upsertSnapshot(sessions, sized));
    if (!alreadyOpen && session.status === "failed") throw new Error(session.failureDetails || "The conversation could not be resumed. Check the terminal card.");
    return sized;
  }, []);

  const renameSession = useCallback(async (id: string, title: string): Promise<void> => {
    try {
      const metadata = await terminalApi.rename(id, title);
      if (duoGuest) return;
      setSessions((current) => upsertSession(current, metadata));
    } catch {
      showToast(t(settings.locale, "renameFailed"));
    }
  }, [duoGuest, settings.locale, showToast, terminalApi]);

  const changeCamera = useCallback((nextCamera: CameraState): void => {
    isHomeCamera.current = false;
    setCamera(nextCamera);
  }, []);

  const goHome = useCallback((): void => {
    isHomeCamera.current = true;
    setCamera(homeCamera(homeEditDraft?.homeGridSize ?? settings.homeGridSize));
  }, [homeEditDraft?.homeGridSize, settings.homeGridSize]);

  const changeHomeLayout = useCallback((homeLayout: HomeWidgetPlacement[]): void => {
    setHomeEditDraft((current) => current ? { ...current, homeLayout } : current);
  }, []);

  const changeHomeGridSize = useCallback((homeGridSize: HomeGridSize): void => {
    setHomeEditDraft((current) => current ? { ...current, homeGridSize } : current);
    isHomeCamera.current = true;
    setCamera(homeCamera(homeGridSize));
  }, []);

  const resetHomeLayout = useCallback((): void => {
    const homeGridSize = { ...DEFAULT_HOME_GRID_SIZE };
    setHomeEditDraft((current) => current ? {
      homeGridSize,
      homeLayout: structuredClone(DEFAULT_HOME_LAYOUT)
    } : current);
    isHomeCamera.current = true;
    setCamera(homeCamera(homeGridSize));
  }, []);

  const toggleHomeWidget = useCallback(async (
    widgetId: string,
    defaultSize: PluginGridSize
  ): Promise<void> => {
    const exists = settings.homeLayout.some((placement) => placement.widgetId === widgetId);
    if (exists) {
      if (widgetId === "core.settings") return;
      await saveSettings({
        homeLayout: settings.homeLayout.filter((placement) => placement.widgetId !== widgetId)
      });
      return;
    }

    const result = placeHomeWidget(
      settings.homeLayout,
      widgetId,
      defaultSize,
      settings.homeGridSize
    );
    if (!result) {
      showToast(t(settings.locale, "homeLayoutFull"));
      return;
    }
    await saveSettings({
      homeGridSize: result.gridSize,
      homeLayout: [...settings.homeLayout, result.placement]
    });
  }, [saveSettings, settings.homeGridSize, settings.homeLayout, settings.locale, showToast]);

  const previewPlugin = useCallback((sourceUrl: string): Promise<PluginInstallPreview> => (
    window.canvasTTY.plugins.previewInstall(sourceUrl)
  ), []);

  const installPlugin = useCallback(async (token: string, selectedModules: string[]): Promise<void> => {
    const installed = await window.canvasTTY.plugins.install(token, selectedModules);
    setPlugins((current) => [...current.filter((plugin) => plugin.manifest.id !== installed.manifest.id), installed]);

    let homeLayout = settings.homeLayout;
    let homeGridSize = settings.homeGridSize;
    for (const contribution of installed.manifest.contributions) {
      if (contribution.kind !== "home-widget") continue;
      const widgetId = `plugin:${installed.manifest.id}:${contribution.id}`;
      const result = placeHomeWidget(homeLayout, widgetId, contribution.defaultSize, homeGridSize);
      if (!result) continue;
      homeGridSize = result.gridSize;
      homeLayout = [...homeLayout, result.placement];
    }
    if (homeLayout !== settings.homeLayout) await saveSettings({ homeGridSize, homeLayout });
    showToast(`${t(settings.locale, "pluginInstalled")}: ${installed.manifest.name}`);
  }, [saveSettings, settings.homeGridSize, settings.homeLayout, settings.locale, showToast]);

  const refreshPlugins = useCallback(async (): Promise<void> => {
    setPlugins(await window.canvasTTY.plugins.list());
  }, []);

  const setPluginEnabled = useCallback(async (pluginId: string, enabled: boolean): Promise<void> => {
    try {
      const updated = await window.canvasTTY.plugins.setEnabled(pluginId, enabled);
      setPlugins((current) => current.map((plugin) => plugin.manifest.id === pluginId ? updated : plugin));
    } catch (error) {
      await refreshPlugins().catch(() => undefined);
      throw error;
    }
  }, [refreshPlugins]);

  const setPluginHookEnabled = useCallback(async (
    pluginId: string,
    hookId: string,
    enabled: boolean
  ): Promise<void> => {
    try {
      const updated = await window.canvasTTY.plugins.setHookEnabled(pluginId, hookId, enabled);
      setPlugins((current) => current.map((plugin) => plugin.manifest.id === pluginId ? updated : plugin));
    } catch (error) {
      await refreshPlugins().catch(() => undefined);
      throw error;
    }
  }, [refreshPlugins]);

  const setPluginNativeCodeTrusted = useCallback(async (pluginId: string, trusted: boolean): Promise<void> => {
    try {
      const updated = await window.canvasTTY.plugins.setNativeCodeTrusted(pluginId, trusted);
      setPlugins((current) => current.map((plugin) => plugin.manifest.id === pluginId ? updated : plugin));
    } catch (error) {
      await refreshPlugins().catch(() => undefined);
      throw error;
    }
  }, [refreshPlugins]);

  const setPluginDecisionsMayAllow = useCallback(async (pluginId: string, allowed: boolean): Promise<void> => {
    try {
      const updated = await window.canvasTTY.plugins.setDecisionsMayAllow(pluginId, allowed);
      setPlugins((current) => current.map((plugin) => plugin.manifest.id === pluginId ? updated : plugin));
    } catch (error) {
      await refreshPlugins().catch(() => undefined);
      throw error;
    }
  }, [refreshPlugins]);

  const setPluginModules = useCallback(async (pluginId: string, selectedModules: string[]): Promise<void> => {
    let updated: InstalledPlugin;
    try {
      updated = await window.canvasTTY.plugins.setModules(pluginId, selectedModules);
    } catch (error) {
      await refreshPlugins().catch(() => undefined);
      throw error;
    }
    setPlugins((current) => current.map((plugin) => plugin.manifest.id === pluginId ? updated : plugin));
    const contributions = new Set(updated.manifest.contributions.map((contribution) => contribution.id));
    await saveSettings({
      homeLayout: settings.homeLayout.filter((placement) => {
        const prefix = `plugin:${pluginId}:`;
        return !placement.widgetId.startsWith(prefix) || contributions.has(placement.widgetId.slice(prefix.length));
      }),
      pluginCanvas: settings.pluginCanvas.filter((instance) => (
        instance.pluginId !== pluginId || contributions.has(instance.contributionId)
      ))
    });
  }, [refreshPlugins, saveSettings, settings.homeLayout, settings.pluginCanvas]);

  const uninstallPlugin = useCallback(async (pluginId: string): Promise<void> => {
    try {
      await window.canvasTTY.plugins.uninstall(pluginId);
    } catch (error) {
      await refreshPlugins().catch(() => undefined);
      throw error;
    }
    setPlugins((current) => current.filter((plugin) => plugin.manifest.id !== pluginId));
    await saveSettings({
      homeLayout: settings.homeLayout.filter((placement) => !placement.widgetId.startsWith(`plugin:${pluginId}:`)),
      pluginCanvas: settings.pluginCanvas.filter((instance) => instance.pluginId !== pluginId)
    });
    showToast(t(settings.locale, "pluginRemoved"));
  }, [refreshPlugins, saveSettings, settings.homeLayout, settings.locale, settings.pluginCanvas, showToast]);

  const searchPlugins = useCallback((query: string): Promise<GithubPluginSearchResult[]> => (
    window.canvasTTY.plugins.search(query)
  ), []);

  const showcasePlugins = useCallback((): Promise<GithubPluginSearchResult[]> => (
    window.canvasTTY.plugins.showcase()
  ), []);

  const fetchPluginIcons = useCallback((sourceUrls: string[]): Promise<Record<string, string | null>> => (
    window.canvasTTY.plugins.icon(sourceUrls)
  ), []);

  const previewManifests = useCallback((sourceUrls: string[]): Promise<Record<string, PluginManifest>> => (
    window.canvasTTY.plugins.manifests(sourceUrls)
  ), []);

  const checkPluginUpdates = useCallback((): Promise<PluginUpdateStatus[]> => (
    window.canvasTTY.plugins.checkUpdates()
  ), []);

  const updatePlugin = useCallback(async (pluginId: string): Promise<void> => {
    let updated: InstalledPlugin;
    try {
      updated = await window.canvasTTY.plugins.update(pluginId);
    } catch (error) {
      await refreshPlugins().catch(() => undefined);
      throw error;
    }
    setPlugins((current) => current.map((plugin) => plugin.manifest.id === pluginId ? updated : plugin));
    showToast(`${t(settings.locale, "pluginUpdated")}: ${updated.manifest.name}`);
  }, [refreshPlugins, settings.locale, showToast]);

  const openPluginCanvasContribution = useCallback(async (
    plugin: InstalledPlugin,
    contribution: Extract<PluginContribution, { kind: "canvas-app" }>,
    sourceCanvasInstanceId?: string
  ): Promise<void> => {
    const existing = settings.pluginCanvas.find((instance) => (
      instance.pluginId === plugin.manifest.id && instance.contributionId === contribution.id
    ));
    if (existing) {
      setSettingsOpen(false);
      isHomeCamera.current = false;
      setCamera(focusCamera(existing.position, existing.size, PLUGIN_CANVAS_FOCUS_ZOOM));
      return;
    }
    const index = settings.pluginCanvas.length;
    const homeSize = homeGridPixelSize(settings.homeGridSize);
    const source = sourceCanvasInstanceId
      ? settings.pluginCanvas.find((instance) => instance.id === sourceCanvasInstanceId)
      : null;
    const instance = {
      id: crypto.randomUUID(),
      pluginId: plugin.manifest.id,
      contributionId: contribution.id,
      title: contribution.title,
      position: source ? {
        x: source.position.x + source.size.width + 40,
        y: source.position.y
      } : {
        x: homeSize.width + 160 + (index % 2) * 760,
        y: Math.floor(index / 2) * 500 + 20
      },
      size: contribution.defaultSize
    };
    await saveSettings({ pluginCanvas: [...settings.pluginCanvas, instance] });
    setSettingsOpen(false);
    isHomeCamera.current = false;
    setCamera(focusCamera(instance.position, instance.size, PLUGIN_CANVAS_FOCUS_ZOOM));
  }, [saveSettings, settings.homeGridSize, settings.pluginCanvas]);

  const openPluginContribution = useCallback(async (
    plugin: InstalledPlugin,
    contribution: PluginContribution
  ): Promise<void> => {
    if (contribution.kind === "window") {
      await window.canvasTTY.plugins.openWindow(plugin.manifest.id, contribution.id);
      return;
    }
    if (contribution.kind === "home-widget") {
      await toggleHomeWidget(`plugin:${plugin.manifest.id}:${contribution.id}`, contribution.defaultSize);
      return;
    }
    await openPluginCanvasContribution(plugin, contribution);
  }, [openPluginCanvasContribution, toggleHomeWidget]);

  const openMascot = useCallback(async (project: MascotProjectSummary): Promise<void> => {
    if (project.status === "ready" && project.pluginId) {
      const installed = await window.canvasTTY.plugins.list();
      setPlugins(installed);
      const plugin = installed.find((item) => item.manifest.id === project.pluginId);
      const contribution = plugin?.manifest.contributions.find((item) => item.kind === "canvas-app");
      if (!plugin || !contribution) throw new Error("Mascot plugin is unavailable.");
      await openPluginCanvasContribution(plugin, contribution);
      return;
    }
    const session = sessionsRef.current.find((item) => item.id === project.sessionId);
    if (!session) throw new Error(settings.locale === "ru" ? "Чат Codex больше не открыт." : "The Codex chat is no longer open.");
    setSettingsOpen(false);
    setActiveSessionId(session.id);
    isHomeCamera.current = false;
    setCamera(focusCamera(session.position, session.size));
  }, [openPluginCanvasContribution, settings.locale]);

  useEffect(() => window.canvasTTY.plugins.onOpenCanvas((request) => {
    void (async () => {
      const installed = plugins.find((candidate) => candidate.manifest.id === request.pluginId)
        ? plugins : await window.canvasTTY.plugins.list();
      if (installed !== plugins) setPlugins(installed);
      const plugin = installed.find((candidate) => candidate.manifest.id === request.pluginId);
      const contribution = plugin?.manifest.contributions.find((candidate) => candidate.id === request.contributionId);
      if (!plugin || !contribution || contribution.kind !== "canvas-app" || !plugin.enabled) throw new Error(t(settings.locale, "pluginActionFailed"));
      await openPluginCanvasContribution(plugin, contribution, request.sourceCanvasInstanceId);
    })().catch((error) => showToast(error instanceof Error ? error.message : t(settings.locale, "pluginActionFailed")));
  }), [openPluginCanvasContribution, plugins, settings.locale, showToast]);

  const openHomeExplorer = useCallback((): void => {
    const existing = settingsRef.current.fileCards[0];
    if (existing) focusFileCard(existing.id);
    else openFilesCard();
  }, [focusFileCard, openFilesCard]);

  const startHomeEditor = useCallback((): void => {
    setSettingsOpen(false);
    setHomeEditDraft({
      homeGridSize: { ...settings.homeGridSize },
      homeLayout: structuredClone(settings.homeLayout)
    });
    isHomeCamera.current = true;
    setCamera(homeCamera(settings.homeGridSize));
  }, [settings.homeGridSize, settings.homeLayout]);

  const finishHomeEditor = useCallback(async (): Promise<void> => {
    if (!homeEditDraft || !homeLayoutFitsGrid(homeEditDraft.homeLayout, homeEditDraft.homeGridSize)) return;
    try {
      await persistSettings(homeEditDraft);
      setHomeEditDraft(null);
    } catch {
      showToast(t(settings.locale, "settingsFailed"));
    }
  }, [homeEditDraft, persistSettings, settings.locale, showToast]);

  const [backgroundsSuspended, setBackgroundsSuspended] = useState(false);
  const [designDisabled, setDesignDisabled] = useState(false);

  const toggleBackgrounds = useCallback(() => {
    setBackgroundsSuspended(!backgroundsSuspended);
    showToast(t(settings.locale, backgroundsSuspended ? "backgroundsRestored" : "backgroundsHidden"));
  }, [settings.locale, backgroundsSuspended, showToast]);

  const toggleDesign = useCallback(() => {
    setDesignDisabled(!designDisabled);
    showToast(t(settings.locale, designDisabled ? "designRestored" : "designDisabled"));
  }, [settings.locale, designDisabled, showToast]);

  useEffect(() => {
    const performShortcut = (shortcut: "home" | "renameWindow" | "closeWindow" | "toggleFullscreen"): void => {
      if (shortcut === "toggleFullscreen") {
        if (settingsOpen || launchProvider !== null || pendingTerminalUrl !== null || homeEditDraft || handoffRemarkIds !== null) return;
        const id = fullscreenSessionId ?? activeSessionId;
        if (id) toggleSessionFullscreen(id);
        return;
      }
      if (shortcut === "closeWindow") {
        if (settingsOpen || launchProvider !== null || pendingTerminalUrl !== null || homeEditDraft || handoffRemarkIds !== null) return;
        const id = fullscreenSessionId ?? activeSessionId;
        if (!id) {
          showToast(t(settings.locale, "selectWindowToClose"));
          return;
        }
        setCloseRequestedSessionId(id);
        return;
      }
      if (shortcut === "home") {
        goHome();
        return;
      }
      if (!activeSessionId) {
        showToast(t(settings.locale, "selectWindowToRename"));
        return;
      }
      setRenamingSessionId(activeSessionId);
    };
    const handleShortcut = (event: KeyboardEvent): void => {
      if (shortcutReferenceOpen || closeConfirmOpen) return;
      if (handleMacNativeSelectAll(event, window.canvasTTY.window.isMacOS)) return;
      if (clockEditorPresent || launchProvider === "containers") return;
      if (handoffRemarkIds !== null) return;
      if (usageHistoryOpen) return;
      if (duoOpen) return;
      if (isShortcutCaptureTarget(event.target) || isRenameInputTarget(event.target)) return;
      if (matchesShortcut(event, settings.shortcuts.momEntered)) {
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat) toggleBackgrounds();
        return;
      }
      if (matchesShortcut(event, settings.shortcuts.disableDesign)) {
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat) toggleDesign();
        return;
      }
      if (settingsModal) return;
      const fullscreenBinding = settings.shortcuts.toggleFullscreen;
      if ((fullscreenBinding === "F11" || (window.canvasTTY.window.isMacOS && fullscreenBinding === "Meta+F"
        && event.target instanceof Element && event.target.closest(".xterm, .ghostty-terminal")))
        && matchesShortcut(event, fullscreenBinding)) {
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat) performShortcut("toggleFullscreen");
        return;
      }
      if (event.repeat) return;
      // A focused terminal textarea still belongs to the selected canvas window.
      if (event.target instanceof Element
        && event.target.closest(".xterm, .ghostty-terminal") && matchesShortcut(event, settings.shortcuts.renameWindow)) {
        event.preventDefault();
        event.stopPropagation();
        performShortcut("renameWindow");
        return;
      }
      if (event.target instanceof Element
        && event.target.closest(".xterm, .ghostty-terminal") && matchesShortcut(event, settings.shortcuts.closeWindow)) {
        event.preventDefault();
        event.stopPropagation();
        performShortcut("closeWindow");
        return;
      }
      if (shouldKeepNativeKeyboardInput(event.target, window.canvasTTY.window.isMacOS, event)) return;
      if (matchesShortcut(event, settings.shortcuts.toggleFullscreen)) {
        event.preventDefault();
        event.stopPropagation();
        performShortcut("toggleFullscreen");
        return;
      }
      if (matchesShortcut(event, settings.shortcuts.home)) {
        event.preventDefault();
        event.stopPropagation();
        performShortcut("home");
        return;
      }
      if (matchesShortcut(event, settings.shortcuts.renameWindow)) {
        event.preventDefault();
        event.stopPropagation();
        performShortcut("renameWindow");
        return;
      }
      if (matchesShortcut(event, settings.shortcuts.closeWindow)) {
        event.preventDefault();
        event.stopPropagation();
        performShortcut("closeWindow");
        return;
      }
    };

    const handlePointerShortcut = (event: PointerEvent): void => {
      if (topLayerDialogOpen || settingsModal || usageHistoryOpen || handoffRemarkIds !== null) return;
      if (duoOpen || launchProvider === "containers") return;
      if (isShortcutCaptureTarget(event.target) || isRenameInputTarget(event.target)) return;
      const action = matchesPointerShortcut(event, settings.shortcuts.home)
        ? "home"
        : matchesPointerShortcut(event, settings.shortcuts.renameWindow)
          ? "renameWindow"
          : matchesPointerShortcut(event, settings.shortcuts.closeWindow)
            ? "closeWindow"
            : matchesPointerShortcut(event, settings.shortcuts.toggleFullscreen)
              ? "toggleFullscreen"
              : null;
      if (!action) return;
      event.preventDefault();
      event.stopPropagation();
      performShortcut(action);
    };

    const routedShortcut = (event:KeyboardEvent):void => {
      if(duoWorkspace.get().reply?.state.role==='guest'&&duoWorkspace.get().reply?.state.fullCanvas&&event.target instanceof Element&&event.target.closest('.duo-surface'))return;
      handleShortcut(event);
    };
    const stopShortcutInputs = bindHudInputWindows((target) => {
      target.addEventListener("keydown", routedShortcut, true);
      target.addEventListener("pointerdown", handlePointerShortcut, true);
      return () => {
        if (target.closed) return;
        target.removeEventListener("keydown", routedShortcut, true);
        target.removeEventListener("pointerdown", handlePointerShortcut, true);
      };
    });
    const stopTerminalFocus = window.canvasTTY.window.isMacOS
      ? trackTerminalEditFocus(document, (focused) => window.canvasTTY.canvasNavigation.setTerminalEditFocus(focused))
      : () => undefined;
    return () => {
      stopShortcutInputs();
      stopTerminalFocus();
    };
  }, [closeConfirmOpen, duoOpen, activeSessionId, clockEditorPresent, fullscreenSessionId, goHome, handoffRemarkIds, homeEditDraft, launchProvider, pendingTerminalUrl, settings.locale, settings.shortcuts, settingsOpen, settingsModal, shortcutReferenceOpen, topLayerDialogOpen, showToast, usageHistoryOpen, toggleSessionFullscreen, toggleBackgrounds, toggleDesign]);

  const hostProviders = duoGuest ? duoView.reply?.state.availableProviders : undefined;
  const displaySettings = useMemo(
    () => resolveDisplaySettings(
      hostProviders ? filterUnavailableProviders({ ...rawSettings, containerTargets: [], agentAccountProfiles: [] }, new Set(hostProviders)) : settings,
      backgroundsSuspended,
      designDisabled
    ),
    [hostProviders, rawSettings, settings, backgroundsSuspended, designDisabled]
  );
  const appearance = resolveAppearanceSettings(displaySettings);
  useEffect(()=>{
    const action=(event:Event):void=>{
      const state=duoWorkspace.get().reply?.state;if(state?.role!=='host'||!state.fullCanvas||state.documentSync)return;
      const name=(event as CustomEvent).detail;
      if(name==='terminal'){void openTerminal();return;}
      if(name==='home'){goHome();return;}
      if(name==='note'){
        const camera=cameraStore.get(),size=canvasViewportSize();
        createStickyNote({id:crypto.randomUUID(),text:'',position:{x:(size.width/2-camera.x)/camera.zoom-150,y:(size.height/2-camera.y)/camera.zoom-110},size:{width:300,height:220}});
      }
    };
    window.addEventListener('canvas-duo-action',action);return()=>window.removeEventListener('canvas-duo-action',action);
  },[openTerminal,goHome,createStickyNote,cameraStore]);
  const fullscreenHud = windowState.isMacOS && windowState.fullscreen && !windowState.openAniConnected;
  const rootClasses = useMemo(
    () => [
      "app",
      `app--${settings.palette}`,
      `app--home-${appearance.homeAccentPreset}`,
      `app--canvas-${appearance.canvasColor}`,
      windowState.isMacOS ? "app--macos" : "",
      fullscreenHud ? "app--macos-fullscreen" : ""
    ].filter(Boolean).join(" "),
    [appearance.canvasColor, appearance.homeAccentPreset, settings.palette, fullscreenHud, windowState.isMacOS]
  );
  const closeDialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const dialog = closeDialog.current;
    if (!closeConfirmOpen || !dialog) return;
    dialog.showModal();
    // Leave Tab and Escape to the native dialog even when another panel is open underneath.
    const keepDialogKeys = (event: KeyboardEvent): void => {
      if (event.key === "Escape" || event.key === "Tab") event.stopPropagation();
    };
    window.addEventListener("keydown", keepDialogKeys, true);
    return () => {
      window.removeEventListener("keydown", keepDialogKeys, true);
      dialog.close();
    };
  }, [closeConfirmOpen]);

  const dismissCloseDialog = (): void => {
    // Chromium restores the titlebar slot only while the dialog is still mounted.
    closeDialog.current?.close();
    setCloseConfirmOpen(false);
  };

  const requestWindowClose = useCallback((trigger: HTMLButtonElement): void => {
    if (settingsRef.current.confirmCloseWindow !== false) {
      if (!closeDialog.current) void openHudDialog(trigger, () => setCloseConfirmOpen(true));
      return;
    }
    window.canvasTTY.window.close();
  }, []);

  const { windowTransparency } = displaySettings;
  const translucentWindows = CANVAS_WINDOW_TYPES.filter(type => transparencyFor(windowTransparency, type) > 0).join(" ");
  const rootStyle = useMemo(
    () => {
      const customPx = Math.max(0, Math.min(48, Math.round(settings.terminalPaddingPx ?? 16)));
      const padding = settings.terminalPadding === "none"
        ? { y: "0px", x: "0px" }
        : settings.terminalPadding === "spacious"
          ? { y: "14px", x: "20px" }
          : settings.terminalPadding === "custom"
            ? { y: `${Math.round(customPx * 0.65)}px`, x: `${customPx}px` }
            : { y: "8px", x: "12px" };
      return ({
        ...Object.fromEntries(CANVAS_WINDOW_TYPES.map(type => [
          `--window-${type}-alpha`, (100 - transparencyFor(windowTransparency, type)) / 100
        ])),
        ...(appearance.homeAccentPreset === "custom" ? customHomeAccentStyle(appearance.homeAccentColors) : {}),
        "--ui-scale": settings.uiScale,
        "--titlebar-height": `${canvasTitlebarHeight(windowState.isMacOS, fullscreenHud)}px`,
        "--terminal-padding-y": padding.y,
        "--terminal-padding-x": padding.x
      }) as React.CSSProperties;
    },
    [appearance.homeAccentColors, appearance.homeAccentPreset, settings.terminalPadding, settings.terminalPaddingPx, settings.uiScale, windowState.isMacOS, fullscreenHud, windowTransparency]
  );

  useEffect(() => {
    const position = settings.systemWindowPosition ?? "center";
    document.documentElement.dataset.systemWindowPosition = position;
    return () => {
      delete document.documentElement.dataset.systemWindowPosition;
    };
  }, [settings.systemWindowPosition]);

  useEffect(() => {
    const uiFontStack = settings.uiFont
      ? `"${settings.uiFont}", "Instrument Sans", "Trebuchet MS", "Segoe UI", sans-serif`
      : '"Instrument Sans", "Trebuchet MS", "Segoe UI", sans-serif';
    const monoFontStack = settings.monoFont
      ? `"${settings.monoFont}", "JetBrains Mono", "Cascadia Code", monospace`
      : '"JetBrains Mono", "Cascadia Code", monospace';
    document.documentElement.style.setProperty("--font-sans", uiFontStack);
    document.documentElement.style.setProperty("--font-mono", monoFontStack);
    window.dispatchEvent(new CustomEvent("canvastty-fonts-changed", { detail: { uiFontStack, monoFontStack } }));
  }, [settings.uiFont, settings.monoFont]);
  const workspaceSettings = useMemo(() => {
    return {
      ...displaySettings,
      ...(homeEditDraft ? { homeGridSize: homeEditDraft.homeGridSize, homeLayout: homeEditDraft.homeLayout } : {}),
      homeLauncherProviders: hostProviders ?? displaySettings.homeLauncherProviders,
      homeLimitProviders: duoGuest ? duoView.reply?.state.accounts?.limitProviders ?? [] : displaySettings.homeLimitProviders
    };
  }, [duoGuest, duoView.reply?.state.accounts?.limitProviders, hostProviders, homeEditDraft, displaySettings]);

  const duoCursorEnabled = duoActive
    && !duoOpen
    && !settingsOpen
    && !usageHistoryOpen
    && !shortcutReferenceOpen
    && launchProvider === null
    && pendingTerminalUrl === null
    && handoffRemarkIds === null;

  const otherWindowDialogOpen = topLayerDialogOpen || usageHistoryOpen || duoOpen
    || launchProvider !== null || pendingTerminalUrl !== null || handoffRemarkIds !== null;
  const windowDialogOpen = settingsModal || otherWindowDialogOpen;
  const updateNotice = updateNoticeForStatus(updateStatus, dismissedUpdateNotice);

  return (
    <div ref={setOverlayHost} className={`${rootClasses}${duoFullCanvas?" app--duo-full":""}`} style={rootStyle}
      data-translucent-windows={translucentWindows || undefined} data-app-skin={displaySettings.appSkin}
      data-appearance-font={displaySettings.appearanceFont} data-system-window-position={settings.systemWindowPosition ?? "center"}>
      <Suspense fallback={null}>
        <BrowserCanvasHud root={overlayHost} workspace={workspaceHud} topLayerDialogOpen={topLayerDialogOpen}
          onCoverageChange={setHudCoverage} />
      </Suspense>
      <TerminalBorderSkinStyleHost skinId={displaySettings.terminalBorderSkin} />
      <TitleBar actionsRef={setTitlebarActions} locale={settings.locale} windowState={windowState} onWindowStateChange={setWindowState} onRequestClose={requestWindowClose} />
      <UsageHistoryPanel
        locale={settings.locale}
        open={usageHistoryOpen}
        container={overlayHost}
        titlebarSlot={titlebarActions}
        fullscreenHud={fullscreenHud}
        windowDialogOpen={windowDialogOpen}
        onOpenChange={changeUsageHistoryOpen}
      />
      {bootReady && <Suspense fallback={null}><CanvasDuo titlebarSlot={titlebarActions} locale={settings.locale}
        fullscreenHud={fullscreenHud}
        windowDialogOpen={windowDialogOpen}
        defaultSharedFolder={settings.lastDirectory}
        cursorDesign={settings.duoCursorDesign} onCursorDesignChange={design => void saveSettings({ duoCursorDesign: design })}
        cursorNickname={settings.duoCursorNickname} onCursorNicknameChange={nickname => void saveSettings({ duoCursorNickname: nickname })}
        onVisibilityChange={setDuoOpen} /></Suspense>}
      <main className="app__content">
        {!ready && <div className="loading-screen"><span>{t(settings.locale, "loading")}</span></div>}
        {ready && duoFullCanvas && duoGuest && !duoDocument && <Suspense fallback={null}><DuoCanvasSurface locale={settings.locale} /></Suspense>}
        {ready && !(duoFullCanvas && duoGuest && !duoDocument) && <WorkspaceCanvas
          key={duoActive ? `duo-${duoView.reply?.state.role}-${duoView.reply?.state.workspaceId}` : "local-workspace"}
          sharedWorkspace={duoActive}
          onBrowserHudChange={setWorkspaceHud}
          onHomeTimeEditorPresenceChange={setClockEditorPresent}
          hudSnapshotRects={hudSnapshotRects}
          sharedDocument={duoDocument}
          duoSharedFolders={duoSharedFolders}
          duoCursorEnabled={duoCursorEnabled}
          terminalRuntime={duoGuest ? terminalApi : window.canvasTTY.terminal}
          surfacesMounted={surfacesMounted}
          settings={duoRestricted ? { ...workspaceSettings, browserCanvas:null, pluginCanvas:[], fileCards:[], stickyNotes:[], canvasRegions:[], homeLauncherProviders:[], canvasLauncherItems:["terminal"], radialLauncherItems:["terminal","settings"] } : workspaceSettings}
          backgroundsSuspended={backgroundsSuspended || designDisabled}
          mediaData={mediaData}
          sessions={sessions}
          limits={duoGuest ? duoView.reply?.state.accounts?.limits ?? null : limits}
          limitsLoadState={duoGuest ? (duoView.reply?.state.accounts?.limits ? "ready" : "loading") : limitsLoadState}
          limitAccountProfiles={duoGuest ? duoView.reply?.state.accounts?.profiles ?? [] : undefined}
          plugins={plugins}
          browser={browser}
          browserViewVisible={!duoRestricted && !windowDialogOpen}
          homeEditing={homeEditDraft !== null}
          camera={cameraStore}
          onCameraChange={changeCamera}
          onGoHome={goHome}
          onOpenSettings={(target) => { setSettingsTarget(target ?? null); setSettingsOpen(true); }}
          onOpenShortcutReference={() => setShortcutReferenceOpen(true)}
          onOpenAgent={openAgent}
          onOpenContainers={personalCanvas ? openContainers : undefined}
          onOpenTerminal={(position) => void openTerminal(position)}
          onOpenBrowser={openBrowserFromUi}
          onOpenExplorer={openHomeExplorer}
          onCancelHomeEdit={() => { setHomeEditDraft(null); isHomeCamera.current = true; setCamera(homeCamera(settings.homeGridSize)); }}
          onOpenTerminalUrl={(url) => void openTerminalUrl(url)}
          onRequestMedia={requestMedia}
          onRemoveMedia={removeMedia}
          onHomeSettingsChange={persistSettings}
          onHomeLayoutChange={changeHomeLayout}
          onHomeGridSizeChange={changeHomeGridSize}
          onFinishHomeEdit={() => void finishHomeEditor()}
          onResetHomeLayout={resetHomeLayout}
          onPluginError={showPluginError}
          onPluginCanvasBoundsChange={changePluginCanvasBounds}
          onDisposePluginCanvas={disposePluginCanvas}
          onFocusPluginCanvas={focusPluginCanvas}
          onFocusSession={focusSession}
          onResumeHistory={resumeHistory}
          activeSessionId={activeSessionId}
          browserSelected={browserSelected}
          renamingSessionId={renamingSessionId}
          closeRequestedSessionId={closeRequestedSessionId}
          fullscreenSessionId={fullscreenSessionId}
          onToggleFullscreen={toggleSessionFullscreen}
          onSelectSession={(id) => {
            setBrowserSelected(false);
            setActiveSessionId(id);
          }}
          onSelectBrowser={() => {
            setActiveSessionId(null);
            setBrowserSelected(true);
          }}
          onClearCanvasSelection={() => {
            setActiveSessionId(null);
            setBrowserSelected(false);
          }}
          onRenameSession={renameSession}
          onRenameEnd={() => setRenamingSessionId(null)}
          onCloseRequestHandled={() => setCloseRequestedSessionId(null)}
          onSessionBoundsChange={moveVisibleSession}
          onRestartSession={restartSession}
          onDisposeSession={disposeSession}
          onBrowserBoundsChange={changeBrowserBounds}
          onFocusBrowser={focusBrowser}
          onCloseBrowser={() => void closeBrowser()}
          onCreateCanvasRegion={createCanvasRegion}
          onChangeCanvasRegion={changeCanvasRegion}
          onCanvasRegionBoundsChange={changeCanvasRegionBounds}
          onDeleteCanvasRegion={deleteCanvasRegion}
          onCreateStickyNote={createStickyNote}
          onStickyNoteBoundsChange={changeStickyNoteBounds}
          onStickyNoteTextChange={changeStickyNoteText}
          onDeleteStickyNote={deleteStickyNote}
          fileCardState={fileCardRuntime}
          onOpenFiles={openFilesCard}
          onFocusFileCard={focusFileCard}
          onFileCardBoundsChange={changeFileCardBounds}
          onCloseFileCard={closeFileCard}
          onChooseFileFolder={chooseFileFolder}
          onOpenFileDirectory={openFileDirectory}
          onNavigateFileFolder={navigateFileFolder}
          onPlaceFile={placeFileOnCanvas}
          onOpenFile={openFile}
          onFileQuickOpen={quickOpenFiles}
          onOpenLink={(href) => {
            void openBrowser(href).catch((error: unknown) => {
              showToast(error instanceof Error ? error.message : t(settings.locale, "browserActionFailed"));
            });
          }}
          materials={duoRestricted ? [] : materials.materials}
          onAddMaterialFiles={addMaterialFiles}
          onPickMaterials={pickMaterials}
          onPasteMaterials={pasteMaterials}
          onMaterialBoundsChange={materials.setBounds}
          onMaterialBoundsChangeBatch={materials.setBoundsBatch}
          onRemoveMaterial={removeMaterial}
          onMaterialCommand={runMaterialCommand}
          remarks={duoRestricted ? [] : materials.remarks}
          handoffs={duoRestricted ? [] : materials.snapshot.handoffs}
          onAddRemark={addRemark}
          onRemarkAction={remarkAction}
          onSendMaterialRemarks={sendMaterialRemarks}
          onSendAllRemarks={sendAllRemarks}
        />}
      </main>

      <Suspense fallback={null}>
        {shortcutReferenceOpen && <ShortcutReference settings={settings}
          editor={sessions.find(({ id }) => id === (fullscreenSessionId ?? activeSessionId))?.nativeEditor}
          onClose={() => setShortcutReferenceOpen(false)} />}
        {launchProvider === "containers" ? personalCanvas && <ContainerLauncher
          settings={settings}
          onChange={persistSettings}
          onClose={closeLauncher}
          onContinue={({ provider, id }) => setLaunchProvider({ provider, id })}
          onLaunch={async target => {
            await launchAgent(target.provider, "normal", target.cwd, null, "agent", undefined, containerChoice(target.id));
            closeLauncher();
          }}
        /> : <AgentLaunchDialog
          provider={launchProvider}
          resumeTargetId={resumeTargetId}
          settings={settings}
          sessions={sessions}
          localAvailable={duoGuest || launchProvider === "terminal" || Boolean(launchProvider && agentAvailability?.[launchProvider])}
          projectsAvailable={personalCanvas}
          hostFolders={duoSharedFolders}
          duoAccounts={duoView.reply?.state.role && duoView.reply.state.role !== "idle" ? {
            workspaceId: duoView.reply.state.workspaceId ?? "", canManage: !duoGuest || duoView.reply.state.manage === true,
            catalog: duoView.reply.state.accounts
          } : undefined}
          onUpdateHostFolders={canManageDuoFolders ? updateDuoSharedFolders : undefined}
          hermesProfiles={hermesProfiles}
          onClose={closeLauncher}
          onAcknowledge={acknowledgeDanger}
          onEnableAgentControl={() => persistSettings({ agentControlEnabled: true })}
          onLaunch={launchAgent}
        />}
        <TerminalLinkDialog
          locale={settings.locale}
          url={pendingTerminalUrl}
          onClose={() => setPendingTerminalUrl(null)}
          onOpenCanvas={(url) => {
            setPendingTerminalUrl(null);
            void openBrowser(url).catch((error: unknown) => {
              showToast(error instanceof Error ? error.message : t(settings.locale, "browserActionFailed"));
            });
          }}
          onOpenExternal={(url) => {
            setPendingTerminalUrl(null);
            void window.canvasTTY.external.openUrl(url).catch((error: unknown) => {
              showToast(error instanceof Error ? error.message : t(settings.locale, "browserActionFailed"));
            });
          }}
          onCopyLink={(url) => {
            setPendingTerminalUrl(null);
            window.canvasTTY.clipboard.writeText(url);
            showToast(t(settings.locale, "terminalLinkCopied"));
          }}
        />
        <SettingsPanel
          openTarget={settingsTarget}
          windowState={windowState}
          sessions={sessions}
          open={settingsOpen}
          foreground={!otherWindowDialogOpen}
          onPresenceChange={setSettingsPresent}
          openUpdatesRequest={openUpdatesRequest}
          settings={settings}
          rawSettings={editorSettings}
          backgroundsSuspended={backgroundsSuspended}
          designDisabled={designDisabled}
          sharedCanvasGuest={duoGuest && duoFullCanvas && !duoView.reply?.state.manage}
          onToggleBackgrounds={toggleBackgrounds}
          onToggleDesign={toggleDesign}
          agentAvailability={agentAvailability}
          onRecheckAgentClis={recheckAgentClis}
          plugins={plugins}
          browser={browser}
          materialStorage={materials.snapshot.storage}
          onClose={() => setSettingsOpen(false)}
          onChange={saveSettings}
          onSaveCliOverrides={async (providerCliOverrides) => {
            try {
              await persistSettings({ providerCliOverrides });
              return true;
            } catch {
              showToast(t(settingsRef.current.locale, "settingsFailed"));
              return false;
            }
          }}
          onPersist={persistSettings}
          onPreviewPlugin={previewPlugin}
          onInstallPlugin={installPlugin}
          onSearchPlugins={searchPlugins}
          onShowcasePlugins={showcasePlugins}
          onFetchPluginIcons={fetchPluginIcons}
          onPreviewManifests={previewManifests}
          onCheckPluginUpdates={checkPluginUpdates}
          onUpdatePlugin={updatePlugin}
          onSetPluginModules={setPluginModules}
          onSetPluginEnabled={setPluginEnabled}
          onSetPluginHookEnabled={setPluginHookEnabled}
          onSetPluginNativeCodeTrusted={setPluginNativeCodeTrusted}
          onSetPluginDecisionsMayAllow={setPluginDecisionsMayAllow}
          onUninstallPlugin={uninstallPlugin}
          onOpenPluginContribution={openPluginContribution}
          onToggleHomeWidget={toggleHomeWidget}
          onEditHome={startHomeEditor}
          onOpenOnboarding={() => setOnboardingOpen(true)}
          onOpenBrowser={openBrowser}
          onCreateMascot={createMascot}
          mascotProjects={mascotProjects}
          onOpenMascot={openMascot}
          onRetryMascot={(projectId) => window.canvasTTY.mascots.retry(projectId)}
          onOpenMascotLog={(projectId) => window.canvasTTY.mascots.openLog(projectId)}
        />
        <OnboardingWizard
          open={onboardingOpen}
          settings={settings}
          rawSettings={editorSettings}
          agentAvailability={agentAvailability}
          onRecheckAgentClis={recheckAgentClis}
          onChange={saveSettings}
          onComplete={() => setOnboardingOpen(false)}
          onPresenceChange={setOnboardingPresent}
        />
        {handoffRemarkIds !== null && <HandoffDialog
          locale={settings.locale}
          initialRemarkIds={handoffRemarkIds}
          sessions={sessions}
          materials={materials.materials}
          remarks={materials.remarks}
          handoffs={materials.snapshot.handoffs}
          lastSessionId={lastHandoffSessionId}
          onClose={() => setHandoffRemarkIds(null)}
          onSent={(handoff) => setLastHandoffSessionId(handoff.sessionId)}
          onFocusSession={focusSession}
        />}
      </Suspense>
      {closedGitRisks.length > 0 && (
        <CanvasHudPanel id="git-risk" hidden={windowDialogOpen}>
          <div className="git-risk-panel">
            {closedGitRisks.map((report) => (
              <GitRiskNotice key={report.id} report={report} locale={settings.locale} closedTitle={report.title ?? report.cwd}
                onResolved={() => setClosedGitRisks((current) => current.filter((entry) => entry.id !== report.id))} />
            ))}
          </div>
        </CanvasHudPanel>
      )}
      {updateNotice && <CanvasHudPanel id="update-notice" hidden={windowDialogOpen}>
        <UpdateNotice
          status={updateNotice}
          locale={settings.locale}
          pending={updateNoticePending}
          onOpen={() => {
            if (updateStatus.type === "available" || updateStatus.type === "ready") setDismissedUpdateNotice(updateNoticeKey(updateStatus));
            openUpdates();
          }}
          onAction={runUpdateNoticeAction}
          onDismiss={() => {
            if (updateStatus.type === "available" || updateStatus.type === "ready") setDismissedUpdateNotice(updateNoticeKey(updateStatus));
          }}
        />
      </CanvasHudPanel>}
      {materials.snapshot.loadError && (
        <CanvasHudPanel id="materials-error" hidden={topLayerDialogOpen} tabStop={false}>
          <div className="materials-load-error" role="alert">{t(settings.locale, "materialsLoadFailed")}</div>
        </CanvasHudPanel>
      )}
      {closeConfirmOpen && (
        <dialog
          ref={closeDialog}
          className="dialog-backdrop close-confirm-backdrop"
          aria-label={t(settings.locale, "confirmCloseDialogTitle")}
          onCancel={(event) => {
            event.preventDefault();
            dismissCloseDialog();
          }}
          onMouseDown={(event) => {
            if (event.target === event.currentTarget) {
              event.preventDefault();
              dismissCloseDialog();
            }
          }}
        >
          <section className="terminal-link-dialog close-confirm-dialog">
            <button
              className="terminal-link-dialog__close"
              type="button"
              onClick={dismissCloseDialog}
              aria-label={t(settings.locale, "close")}
            >
              <UiIcon name="close" size={18} />
            </button>
            <span className="terminal-link-dialog__icon" aria-hidden="true">
              <UiIcon name="close" size={26} />
            </span>
            <div className="terminal-link-dialog__copy">
              <h2>{t(settings.locale, "confirmCloseDialogTitle")}</h2>
              <p>{t(settings.locale, "confirmCloseDialogDescription")}</p>
            </div>
            <div className="terminal-link-dialog__actions">
              <button type="button" onClick={dismissCloseDialog}>
                {t(settings.locale, "cancel")}
              </button>
              <button
                className="close-confirm-dialog__confirm"
                type="button"
                onClick={() => {
                  setCloseConfirmOpen(false);
                  window.canvasTTY.window.close();
                }}
              >
                {t(settings.locale, "confirmCloseDialogAction")}
              </button>
            </div>
          </section>
        </dialog>
      )}
      <div className="toast-announcement" role="status">{toast}{toast && toastAction ? ` ${toastAction.label}` : ""}</div>
      <CanvasHudPanel id="toast" hidden={!toast || topLayerDialogOpen} tabStop={Boolean(toastAction)}>
        <Toast message={toast} action={toastAction} />
      </CanvasHudPanel>
    </div>
  );
}

function fileErrorMessage(error: unknown): string {
  return error instanceof Error && error.message.length > 0 ? error.message : String(error);
}

function centeredWindowPosition(point: Point, size: { width: number; height: number }, region?: CanvasRegion): Point {
  const position = {
    x: point.x - size.width / 2,
    y: point.y - size.height / 2
  };
  return region ? fitSessionInRegion(position, size, region) : position;
}

function homeCamera(homeGridSize: HomeGridSize): CameraState {
  const { width: viewportWidth, height: viewportHeight } = canvasViewportSize();
  const homeSize = homeGridPixelSize(homeGridSize);
  const availableZoom = Math.min(
    1,
    (viewportWidth - 80) / homeSize.width,
    (viewportHeight - 72) / homeSize.height
  );
  const zoom = [1, 0.9, 0.8, 0.75, 2 / 3, 0.5, 0.4, 1 / 3, 0.28, 0.25, 0.2]
    .find((step) => step <= availableZoom) ?? 0.2;
  return {
    zoom,
    x: Math.round((viewportWidth - homeSize.width * zoom) / 2),
    y: Math.max(Math.ceil(43 * zoom + 8), Math.round((viewportHeight - homeSize.height * zoom) / 2))
  };
}

function focusCamera(
  position: Point,
  size: { width: number; height: number },
  zoom = DEFAULT_FOCUS_ZOOM
): CameraState {
  const { width: viewportWidth, height: viewportHeight } = canvasViewportSize();
  return {
    zoom,
    x: viewportWidth / 2 - (position.x + size.width / 2) * zoom,
    y: viewportHeight / 2 - (position.y + size.height / 2) * zoom
  };
}

function canvasViewportSize(): { width: number; height: number } {
  if (typeof window === "undefined") return { width: 1360, height: 820 };
  const content = document.querySelector<HTMLElement>(".app__content");
  return {
    width: content?.clientWidth || window.innerWidth,
    height: content?.clientHeight || window.innerHeight
  };
}
